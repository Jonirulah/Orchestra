//! SERVER metrics for the status bar of SSH panes (MobaXterm style).
//!
//! A small, separate `ssh` connection without a terminal per TARGET (user@host:port + jump), shared by all
//! the panes of that host (reference counted). It lives while there is any live SSH pane of that host (the
//! frontend counts them with `rmetrics_start`/`rmetrics_stop`), stops ~10 s after the last one and on app exit.
//! With the window hidden for more than 60 s the link is released and resumed on return.
//!
//! Security (see docs/SECURITY.md): the remote command is a constant (`sh -s`; the script travels over stdin and only
//! a validated integer changes); arguments are an ARRAY (no shell) and are validated; the fingerprint is NEVER accepted
//! on its own (`StrictHostKeyChecking=yes`); the secret never goes in arguments or the environment (only the vault NAME);
//! what comes from the server is DATA: parsed with a strict format and never executed or rendered as HTML.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use crate::history::{now_secs, Point, Ring};
use crate::metrics::rate_per_sec;

/// Cap on a server line (bytes): longer ones are discarded.
pub const MAX_LINE: usize = 4096;
/// At most one line every 500 ms is processed.
pub const MIN_GAP: Duration = Duration::from_millis(500);
pub const INTERVAL_MIN: u64 = 2;
pub const INTERVAL_MAX: u64 = 10;
pub const REASON_HOSTKEY: &str = "host key not trusted yet: connect with a normal pane first";
pub const REASON_AUTH: &str = "needs interactive login";
pub const REASON_UNSUPPORTED: &str = "Remote metrics need a Linux server";

pub fn clamp_interval(v: u64) -> u64 {
    v.clamp(INTERVAL_MIN, INTERVAL_MAX)
}

// ---------- target ----------

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Dest {
    pub user: Option<String>,
    pub host: String,
    pub port: u16,
    pub identity: Option<String>,
    pub identities_only: bool,
    pub jump: Option<String>,
    /// NAME of the vault entry (never the secret).
    pub secret_key: Option<String>,
    /// Orchestra's id of the saved host, only to label a login dialog and let the UI offer to save the password there
    /// (sshprompt.rs). Not part of the target: `key()` ignores it.
    pub host_id: Option<String>,
}

fn word_ok(s: &str, max: usize, extra: &[char]) -> bool {
    !s.is_empty() && s.len() <= max && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') || extra.contains(&c))
}

impl Dest {
    /// Rejects anything that isn't a normal target: nothing starting with `-` (ssh would read it as an option), no spaces or control characters.
    pub fn validate(&self) -> Result<(), String> {
        if !word_ok(&self.host, 255, &[':', '%']) {
            return Err("invalid host".into());
        }
        if let Some(u) = &self.user {
            if !word_ok(u, 64, &[]) {
                return Err("invalid user".into());
            }
        }
        if self.port == 0 {
            return Err("invalid port".into());
        }
        if let Some(i) = &self.identity {
            if i.is_empty() || i.len() > 512 || i.starts_with('-') || i.chars().any(|c| c.is_control()) {
                return Err("invalid identity file".into());
            }
        }
        if let Some(j) = &self.jump {
            if j.len() > 512 || j.split(',').any(|p| !word_ok(p, 255, &['@', ':', '%'])) {
                return Err("invalid jump host".into());
            }
        }
        if let Some(h) = &self.host_id {
            if h.is_empty() || h.len() > 64 || !h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')) {
                return Err("invalid host id".into());
            }
        }
        if let Some(k) = &self.secret_key {
            if k.len() > 200 || !k.starts_with("host:") || !k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '.' | '_' | '-')) {
                return Err("invalid credential name".into());
            }
        }
        Ok(())
    }

    /// Monitor identity: a single link per target (the secret doesn't count: it's the same server).
    pub fn key(&self) -> String {
        format!("{}@{}:{}|{}", self.user.as_deref().unwrap_or(""), self.host, self.port, self.jump.as_deref().unwrap_or(""))
    }
}

/// `ssh` arguments (array, no shell). The target goes after `--`. `BatchMode=yes` only if there is NO stored secret.
/// `StrictHostKeyChecking` is always `yes`: the fingerprint is not accepted on its own.
pub fn build_args(d: &Dest) -> Vec<String> {
    let mut a = base_args(d);
    // Constant remote command: the script arrives over stdin.
    a.push("sh".into());
    a.push("-s".into());
    a
}

/// Everything from `build_args` except the remote command (the caller adds it: `sh -s` here, the agent's command in `mcp`).
pub fn base_args(d: &Dest) -> Vec<String> {
    base_args_with(d, false)
}

/// `login` = the call has an in-app login channel (sshprompt.rs): ssh may ask, so no BatchMode, and a typo can be retried
/// (2 tries with a saved secret: the vault's answer, then the user's; 3 without).
pub fn base_args_with(d: &Dest, login: bool) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut o = |k: &str| {
        a.push("-o".into());
        a.push(k.into());
    };
    o(if d.secret_key.is_some() || login { "BatchMode=no" } else { "BatchMode=yes" });
    o("ConnectTimeout=8");
    o("ServerAliveInterval=5");
    o("ServerAliveCountMax=2");
    o("StrictHostKeyChecking=yes");
    o("LogLevel=ERROR");
    o("ControlPath=none");
    o("RemoteCommand=none");
    o("ClearAllForwardings=yes");
    o("ForwardAgent=no");
    o("ForwardX11=no");
    match (login, d.secret_key.is_some()) {
        (false, true) => o("NumberOfPasswordPrompts=1"),
        (true, true) => o("NumberOfPasswordPrompts=2"),
        (true, false) => o("NumberOfPasswordPrompts=3"),
        (false, false) => {}
    }
    if d.identities_only && d.identity.is_some() {
        o("IdentitiesOnly=yes");
    }
    a.insert(0, "-T".into());
    a.push("-p".into());
    a.push(d.port.to_string());
    if let Some(i) = &d.identity {
        a.push("-i".into());
        a.push(i.clone());
    }
    if let Some(j) = &d.jump {
        a.push("-J".into());
        a.push(j.clone());
    }
    a.push("--".into());
    a.push(match &d.user {
        Some(u) => format!("{u}@{}", d.host),
        None => d.host.clone(),
    });
    a
}

/// Extra child environment: only the vault askpass (with the secret's NAME), never the secret.
pub fn build_env(d: &Dest) -> Vec<(String, String)> {
    match &d.secret_key {
        Some(k) => crate::vault::askpass_env(k),
        None => vec![],
    }
}

/// POSIX script sent over stdin to `sh -s`: one `key=value;…;end=1` line per tick. Constant except for the integer.
pub fn remote_script(interval: u64) -> String {
    let n = clamp_interval(interval);
    format!(
        r#"[ -r /proc/stat ] || {{ echo unsupported; exit 0; }}
H=$(hostname 2>/dev/null | tr -cd 'A-Za-z0-9._-')
C=$(grep -c '^processor' /proc/cpuinfo 2>/dev/null)
N=$(command -v nvidia-smi 2>/dev/null)
T=$(command -v timeout 2>/dev/null)
while :; do
G=
[ -n "$N" ] && G=$(${{T:+$T 2}} "$N" --query-gpu=utilization.gpu,memory.used,memory.total,name --format=csv,noheader,nounits </dev/null 2>/dev/null | awk -F', *' 'NF>=4 && $1 ~ /^[0-9]+$/ && $3 ~ /^[0-9]+$/ {{ if($1+0>u)u=$1+0; mu+=$2; mt+=$3; if(n=="")n=$4; c++ }} END {{ if(c){{ gsub(/[^A-Za-z0-9 ._-]/,"",n); printf ";gpu=%.0f,%.0f,%.0f;gn=%s", u, mu, mt, substr(n,1,60) }} }}')
awk -v H="$H" -v C="$C" -v G="$G" '
FILENAME=="/proc/stat" && $1=="cpu" {{ cpu=sprintf("%.0f,%.0f,%.0f,%.0f,%.0f,%.0f,%.0f,%.0f",$2+0,$3+0,$4+0,$5+0,$6+0,$7+0,$8+0,$9+0) }}
FILENAME=="/proc/meminfo" {{ if($1=="MemTotal:")mt=$2; else if($1=="MemAvailable:")ma=$2; else if($1=="MemFree:")mf=$2; else if($1=="Buffers:")bu=$2; else if($1=="Cached:")ca=$2; else if($1=="SwapTotal:")st=$2; else if($1=="SwapFree:")sf=$2 }}
FILENAME=="/proc/net/dev" {{ i=index($0,":"); if(i>0){{ n=substr($0,1,i-1); gsub(/ /,"",n); if(n!="lo"){{ split(substr($0,i+1),a," "); ni+=a[1]; no+=a[9] }} }} }}
FILENAME=="/proc/diskstats" {{ d=$3; if(d ~ /^(sd|vd|xvd|hd)[a-z]+$/ || d ~ /^nvme[0-9]+n[0-9]+$/ || d ~ /^mmcblk[0-9]+$/) {{ dr+=$6; dw+=$10 }} }}
FILENAME=="/proc/uptime" {{ up=$1 }}
FILENAME=="/proc/loadavg" {{ la=$1 }}
END {{ if(ma=="") ma=mf+bu+ca; printf "cpu=%s;mt=%.0f;ma=%.0f;st=%.0f;sf=%.0f;ni=%.0f;no=%.0f;dr=%.0f;dw=%.0f;up=%.0f;la=%s;nc=%.0f;h=%s%s;end=1\n", cpu, mt+0, ma+0, st+0, sf+0, ni+0, no+0, dr+0, dw+0, up+0, la+0, C+0, H, G }}
' /proc/stat /proc/meminfo /proc/net/dev /proc/diskstats /proc/uptime /proc/loadavg </dev/null 2>/dev/null
sleep {n} </dev/null
done
"#
    )
}

// ---------- parsing (pure) ----------

/// Counters as they come from the server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Raw {
    pub cpu: [u64; 8],
    pub mem_total_kb: u64,
    pub mem_avail_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
    pub net_in: u64,
    pub net_out: u64,
    pub disk_read_sectors: u64,
    pub disk_write_sectors: u64,
    pub uptime: u64,
    pub load: f64,
    pub cores: u32,
    pub host: String,
    /// NVIDIA GPU via `nvidia-smi` (only if the server has one): utilisation %, memory used / total (MiB), name.
    pub gpu: Option<(f64, u64, u64, String)>,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    /// `false` on the first line of a connection: no reference for CPU and rates.
    pub ready: bool,
    pub cpu: f64,
    pub ram_used: u64,
    pub ram_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub disk_read: f64,
    pub disk_write: f64,
    pub net_in: f64,
    pub net_out: f64,
    pub uptime: u64,
    pub hostname: String,
    pub cores: u32,
    pub load: f64,
    /// Same shape as the local bar's GPU (no per-process list). `None` = no NVIDIA GPU: the bar hides GPU and VRAM.
    pub gpu: Option<crate::machine::BarGpu>,
}

fn num(v: &str) -> Option<u64> {
    if v.is_empty() || v.len() > 20 || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse().ok()
}

/// A server line -> counters. Strict: every key present exactly once, unsigned numbers, `end=1` at the end
/// (a line cut in half isn't accepted) and at most 4 KB. Anything else: `None`.
pub fn parse_line(line: &str) -> Option<Raw> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.len() > MAX_LINE || !line.ends_with(";end=1") {
        return None;
    }
    let mut m: HashMap<&str, &str> = HashMap::new();
    for part in line.split(';') {
        let (k, v) = part.split_once('=')?;
        if m.insert(k, v).is_some() {
            return None;
        }
    }
    // 14 keys; 16 with an NVIDIA GPU (`gpu` and `gn` together).
    let with_gpu = m.contains_key("gpu") || m.contains_key("gn");
    if m.len() != if with_gpu { 16 } else { 14 } {
        return None;
    }
    let g = |k: &str| m.get(k).copied();
    let n = |k: &str| g(k).and_then(num);
    let mut cpu = [0u64; 8];
    let parts: Vec<&str> = g("cpu")?.split(',').collect();
    if parts.len() != 8 {
        return None;
    }
    for (i, p) in parts.iter().enumerate() {
        cpu[i] = num(p)?;
    }
    let load: f64 = g("la")?.parse().ok().filter(|l: &f64| l.is_finite() && *l >= 0.0)?;
    let host: String = g("h")?.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')).take(255).collect();
    Some(Raw {
        cpu,
        mem_total_kb: n("mt")?,
        mem_avail_kb: n("ma")?,
        swap_total_kb: n("st")?,
        swap_free_kb: n("sf")?,
        net_in: n("ni")?,
        net_out: n("no")?,
        disk_read_sectors: n("dr")?,
        disk_write_sectors: n("dw")?,
        uptime: n("up")?,
        load,
        cores: n("nc")?.min(100_000) as u32,
        host,
        gpu: if with_gpu { Some(parse_gpu(g("gpu")?, g("gn")?)?) } else { None },
    })
}

/// `gpu=util,used_mib,total_mib` + `gn=name`. Strict like the rest: 3 unsigned numbers, used ≤ total, util ≤ 100.
fn parse_gpu(v: &str, name: &str) -> Option<(f64, u64, u64, String)> {
    let p: Vec<&str> = v.split(',').collect();
    if p.len() != 3 {
        return None;
    }
    let (u, used, total) = (num(p[0])?, num(p[1])?, num(p[2])?);
    if u > 100 || total == 0 || used > total || total > 16 << 20 {
        return None;
    }
    let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-')).take(60).collect();
    Some((u as f64, used, total, if name.trim().is_empty() { "GPU".into() } else { name.trim().to_string() }))
}

/// (busy, total) from /proc/stat: busy = user+nice+system+irq+softirq; idle = idle+iowait+steal.
fn busy_total(c: &[u64; 8]) -> (u64, u64) {
    let busy = c[0].saturating_add(c[1]).saturating_add(c[2]).saturating_add(c[5]).saturating_add(c[6]);
    let idle = c[3].saturating_add(c[4]).saturating_add(c[7]);
    (busy, busy.saturating_add(idle))
}

/// CPU % between two readings. Counters that go down or don't advance: 0.
pub fn cpu_pct(prev: &[u64; 8], cur: &[u64; 8]) -> f64 {
    let (pb, pt) = busy_total(prev);
    let (cb, ct) = busy_total(cur);
    if ct <= pt || cb < pb {
        return 0.0;
    }
    ((cb - pb) as f64 / (ct - pt) as f64 * 100.0).clamp(0.0, 100.0)
}

/// Sample from the current and previous reading. `elapsed` = REAL time (local receive timestamps) between them.
pub fn compute(prev: Option<&Raw>, cur: &Raw, elapsed: f64) -> Sample {
    let ram_total = cur.mem_total_kb.saturating_mul(1024);
    let swap_total = cur.swap_total_kb.saturating_mul(1024);
    let mut s = Sample {
        ready: false,
        ram_total,
        ram_used: ram_total.saturating_sub(cur.mem_avail_kb.saturating_mul(1024)),
        swap_total,
        swap_used: swap_total.saturating_sub(cur.swap_free_kb.saturating_mul(1024)),
        uptime: cur.uptime,
        hostname: cur.host.clone(),
        cores: cur.cores,
        load: cur.load,
        gpu: cur.gpu.as_ref().map(|(u, used, total, name)| crate::machine::BarGpu {
            name: name.clone(),
            util: *u,
            vram_used: used.saturating_mul(1 << 20),
            vram_total: Some(total.saturating_mul(1 << 20)),
            top: vec![],
        }),
        ..Default::default()
    };
    if let Some(p) = prev {
        if elapsed > 0.0 && elapsed.is_finite() {
            s.ready = true;
            s.cpu = cpu_pct(&p.cpu, &cur.cpu);
            s.net_in = rate_per_sec(p.net_in, cur.net_in, elapsed);
            s.net_out = rate_per_sec(p.net_out, cur.net_out, elapsed);
            s.disk_read = rate_per_sec(p.disk_read_sectors.saturating_mul(512), cur.disk_read_sectors.saturating_mul(512), elapsed);
            s.disk_write = rate_per_sec(p.disk_write_sectors.saturating_mul(512), cur.disk_write_sectors.saturating_mul(512), elapsed);
        }
    }
    s
}

/// History point from a server sample. The script always sends the disk counters
/// (0 if there are no recognizable disks); with no swap configured, swap goes as `None` so the chart omits it.
pub fn point_of(s: &Sample, t: u64) -> Point {
    Point {
        t,
        cpu: s.cpu,
        ram_used: s.ram_used,
        ram_total: s.ram_total,
        swap_used: (s.swap_total > 0).then_some(s.swap_used),
        swap_total: (s.swap_total > 0).then_some(s.swap_total),
        net_in: s.net_in,
        net_out: s.net_out,
        disk_read: Some(s.disk_read),
        disk_write: Some(s.disk_write),
        gpu: s.gpu.as_ref().map(|g| g.util),
        vram_used: s.gpu.as_ref().map(|g| g.vram_used),
        vram_total: s.gpu.as_ref().and_then(|g| g.vram_total),
    }
}

/// At most one line every `MIN_GAP`.
#[derive(Default)]
pub struct Throttle {
    last: Option<Instant>,
}
impl Throttle {
    pub fn accept(&mut self, now: Instant) -> bool {
        if let Some(l) = self.last {
            if now.saturating_duration_since(l) < MIN_GAP {
                return false;
            }
        }
        self.last = Some(now);
        true
    }
}

#[derive(Debug, PartialEq)]
pub enum Line {
    Ok(String),
    TooLong,
    Eof,
}

/// Reads a line with a memory cap: a line longer than `cap` is consumed whole and discarded. A line without `\n` at EOF is discarded.
pub fn read_line_capped<R: BufRead>(r: &mut R, cap: usize) -> std::io::Result<Line> {
    let mut acc: Vec<u8> = Vec::new();
    let mut over = false;
    loop {
        let buf = r.fill_buf()?;
        if buf.is_empty() {
            return Ok(Line::Eof);
        }
        let (take, found) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buf.len(), false),
        };
        if !over {
            if acc.len() + take > cap + 1 {
                over = true;
                acc.clear();
            } else {
                acc.extend_from_slice(&buf[..take]);
            }
        }
        r.consume(take);
        if found {
            return Ok(if over { Line::TooLong } else { Line::Ok(String::from_utf8_lossy(&acc).into_owned()) });
        }
    }
}

// ---------- failures ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    HostKey,
    Auth,
    Unsupported,
    Network,
    Other,
}
impl Kind {
    pub fn retriable(self) -> bool {
        self == Kind::Network
    }
    fn name(self) -> &'static str {
        match self {
            Kind::HostKey => "hostkey",
            Kind::Auth => "auth",
            Kind::Unsupported => "unsupported",
            Kind::Network => "network",
            Kind::Other => "other",
        }
    }
}

/// What failed, looking at what ssh said on stderr and its exit code. Only network failures are retried.
pub fn classify(stderr: &str, code: Option<i32>, unsupported: bool) -> (Kind, String) {
    let e = stderr.to_ascii_lowercase();
    if unsupported {
        return (Kind::Unsupported, REASON_UNSUPPORTED.into());
    }
    if e.contains("host key verification failed") || e.contains("remote host identification has changed") || e.contains("no matching host key") {
        return (Kind::HostKey, REASON_HOSTKEY.into());
    }
    if e.contains("permission denied") || e.contains("authentication failed") || e.contains("too many authentication failures") || e.contains("no more authentication methods") {
        return (Kind::Auth, REASON_AUTH.into());
    }
    if e.contains("command not found") || e.contains("not recognized") || e.contains("sh: ") && e.contains("not found") {
        return (Kind::Unsupported, REASON_UNSUPPORTED.into());
    }
    let net = ["connection refused", "timed out", "no route to host", "could not resolve", "network is unreachable", "connection reset", "broken pipe", "closed by", "connection closed", "kex_exchange"];
    if net.iter().any(|n| e.contains(n)) || code == Some(255) || code.is_none() {
        let first: String = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("connection lost").chars().take(160).collect();
        return (Kind::Network, first);
    }
    let first: String = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("ssh failed").chars().take(160).collect();
    (Kind::Other, first)
}

// ---------- child ----------

/// Owner of the `ssh` process: kills it when dropped (no orphan ssh).
#[derive(Default)]
pub struct ChildGuard {
    child: Mutex<Option<Child>>,
}
impl ChildGuard {
    fn set(&self, c: Child) {
        *self.child.lock() = Some(c);
    }
    pub fn kill(&self) {
        if let Some(c) = self.child.lock().as_mut() {
            let _ = c.kill();
        }
    }
    /// Has it finished (or is there no child)?
    pub fn exited(&self) -> bool {
        match self.child.lock().as_mut() {
            Some(c) => matches!(c.try_wait(), Ok(Some(_))),
            None => true,
        }
    }
    /// Waits up to 2 s for it to finish; otherwise kills it. Returns the code.
    fn finish(&self) -> Option<i32> {
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            {
                let mut g = self.child.lock();
                match g.as_mut().map(|c| c.try_wait()) {
                    Some(Ok(Some(st))) => {
                        g.take();
                        return st.code();
                    }
                    None => return None,
                    _ => {}
                }
                if Instant::now() >= end {
                    if let Some(mut c) = g.take() {
                        let _ = c.kill();
                        return c.wait().ok().and_then(|s| s.code());
                    }
                    return None;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.lock().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// How the child is launched. The real one is `ssh`; tests plug in a substitute.
pub trait Launcher: Send + Sync {
    fn spawn(&self, d: &Dest) -> std::io::Result<Child>;
}

pub struct SshLauncher;
impl Launcher for SshLauncher {
    fn spawn(&self, d: &Dest) -> std::io::Result<Child> {
        crate::lifecycle::refuse_if_closing()?; // no new ssh while Orchestra shuts down
        let mut c = Command::new("ssh");
        c.args(build_args(d)).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        for (k, v) in build_env(d) {
            c.env(k, v);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        c.spawn()
    }
}

// ---------- monitor ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum St {
    Connecting,
    Ok,
    Unavailable,
}

struct Snap {
    st: St,
    reason: Option<String>,
    kind: Option<Kind>,
    sample: Option<Sample>,
    last_line: Option<Instant>,
}

struct Shared {
    stop: AtomicBool,
    suspend: AtomicBool,
    /// Reconnect now (the interval changed / retry requested).
    restart: AtomicBool,
    interval: AtomicU64,
    guard: ChildGuard,
    snap: Mutex<Snap>,
    spawns: AtomicU64,
    /// How many times a hidden window dropped the link (`reap`). The watcher compares it across one ssh run: a kill
    /// from a drop is not a failure, even when the window came back before the watcher saw the ssh exit.
    drops: AtomicU64,
    /// Last hour of valid server samples (charts panel). Dies with the monitor.
    hist: Mutex<Ring>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// `none` (unknown key) | `connecting` | `ok` | `unavailable` | `stale`.
    pub state: String,
    pub reason: Option<String>,
    /// `hostkey` | `auth` | `unsupported` | `network` | `other` (only with `unavailable`).
    pub kind: Option<String>,
    pub sample: Option<Sample>,
    pub age_ms: Option<u64>,
}

fn set_snap(sh: &Shared, st: St, kind: Option<Kind>, reason: Option<String>) {
    let mut s = sh.snap.lock();
    s.st = st;
    s.kind = kind;
    s.reason = reason;
    if st != St::Ok {
        s.sample = None;
    }
}

fn supervise(sh: Arc<Shared>, launcher: Arc<dyn Launcher>, dest: Dest) {
    let mut backoff: u64 = 5;
    'outer: loop {
        if sh.stop.load(Ordering::Relaxed) {
            return;
        }
        // Read before `suspend`: `reap` sets `suspend` before it counts the drop, so a count read here that already
        // includes a drop also sees `suspend` and waits.
        let drops = sh.drops.load(Ordering::SeqCst);
        if sh.suspend.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        sh.restart.store(false, Ordering::Relaxed);
        set_snap(&sh, St::Connecting, None, None);
        let interval = sh.interval.load(Ordering::Relaxed);
        let mut child = match launcher.spawn(&dest) {
            Ok(c) => c,
            Err(e) => {
                set_snap(&sh, St::Unavailable, Some(Kind::Other), Some(format!("could not run ssh: {e}")));
                // Permanent failure: wait until it's stopped or a retry is requested.
                while !sh.stop.load(Ordering::Relaxed) {
                    if sh.restart.swap(false, Ordering::Relaxed) {
                        continue 'outer;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                return;
            }
        };
        sh.spawns.fetch_add(1, Ordering::Relaxed);
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        sh.guard.set(child);
        // A drop that came while it started (its kill found no child) still ends this run.
        if sh.stop.load(Ordering::Relaxed) || sh.suspend.load(Ordering::Relaxed) || sh.drops.load(Ordering::SeqCst) != drops {
            sh.guard.kill();
        }
        // The script over stdin; the pipe stays open while the child lives.
        let mut stdin = stdin;
        if let Some(si) = stdin.as_mut() {
            let _ = si.write_all(remote_script(interval).as_bytes());
            let _ = si.flush();
        }
        let err_buf: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        if let Some(mut se) = stderr {
            let eb = err_buf.clone();
            std::thread::spawn(move || {
                let mut b = [0u8; 512];
                while let Ok(n) = se.read(&mut b) {
                    if n == 0 {
                        break;
                    }
                    let mut g = eb.lock();
                    if g.len() < 2048 {
                        g.push_str(&String::from_utf8_lossy(&b[..n]));
                    }
                }
            });
        }
        let mut unsupported = false;
        let mut got_sample = false;
        if let Some(so) = stdout {
            let mut rd = std::io::BufReader::new(so);
            let mut thr = Throttle::default();
            let mut prev: Option<(Raw, Instant)> = None;
            loop {
                match read_line_capped(&mut rd, MAX_LINE) {
                    Ok(Line::Ok(l)) => {
                        let now = Instant::now();
                        if l.trim() == "unsupported" {
                            unsupported = true;
                            break;
                        }
                        if !thr.accept(now) {
                            continue;
                        }
                        let Some(raw) = parse_line(&l) else { continue };
                        let s = compute(prev.as_ref().map(|p| &p.0), &raw, prev.as_ref().map(|p| now.duration_since(p.1).as_secs_f64()).unwrap_or(0.0));
                        if s.ready {
                            sh.hist.lock().push(point_of(&s, now_secs()));
                        }
                        {
                            let mut g = sh.snap.lock();
                            g.st = St::Ok;
                            g.kind = None;
                            g.reason = None;
                            g.sample = Some(s);
                            g.last_line = Some(now);
                        }
                        prev = Some((raw, now));
                        got_sample = true;
                        backoff = 5;
                    }
                    Ok(Line::TooLong) => continue,
                    Ok(Line::Eof) | Err(_) => break,
                }
            }
        }
        sh.guard.kill();
        let code = sh.guard.finish();
        drop(stdin);
        if sh.stop.load(Ordering::Relaxed) {
            return;
        }
        // A drop killed it: back to the top, which waits while hidden (`suspend` may already be clear again).
        if sh.suspend.load(Ordering::Relaxed) || sh.restart.load(Ordering::Relaxed) || sh.drops.load(Ordering::SeqCst) != drops {
            continue;
        }
        std::thread::sleep(Duration::from_millis(50)); // let the stderr thread drain the last bit
        let (kind, reason) = classify(&err_buf.lock(), code, unsupported);
        let _ = got_sample;
        set_snap(&sh, St::Unavailable, Some(kind), Some(reason));
        if kind.retriable() {
            let mut waited = 0;
            while waited < backoff * 1000 {
                if sh.stop.load(Ordering::Relaxed) || sh.restart.load(Ordering::Relaxed) || sh.suspend.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
                waited += 100;
            }
            backoff = (backoff * 2).min(60);
        } else {
            while !sh.stop.load(Ordering::Relaxed) {
                if sh.restart.swap(false, Ordering::Relaxed) {
                    continue 'outer;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            return;
        }
    }
}

struct Mon {
    refs: usize,
    stop_at: Option<Instant>,
    shared: Arc<Shared>,
    dest: Dest,
}

#[derive(Clone, Copy)]
pub struct Cfg {
    /// Grace period after the last pane before stopping the monitor.
    pub grace: Duration,
    /// Window hidden longer than this: the links are released.
    pub hidden_drop: Duration,
}
impl Default for Cfg {
    fn default() -> Self {
        Cfg { grace: Duration::from_secs(10), hidden_drop: Duration::from_secs(60) }
    }
}

#[derive(Default)]
struct Inner {
    mons: HashMap<String, Mon>,
    hidden_since: Option<Instant>,
    dropped: bool,
}

pub struct Manager {
    inner: Mutex<Inner>,
    launcher: Arc<dyn Launcher>,
    cfg: Cfg,
}

impl Manager {
    pub fn new(launcher: Arc<dyn Launcher>, cfg: Cfg) -> Arc<Self> {
        Arc::new(Manager { inner: Mutex::new(Inner::default()), launcher, cfg })
    }

    /// One more live SSH pane for this target. Creates the monitor if it doesn't exist (a single child per target); if it was
    /// in its stop grace period, cancels it. Returns the key.
    pub fn start(&self, d: Dest, interval: u64) -> Result<String, String> {
        d.validate()?;
        let interval = clamp_interval(interval);
        let key = d.key();
        let mut g = self.inner.lock();
        let dropped = g.dropped;
        if let Some(m) = g.mons.get_mut(&key) {
            m.refs += 1;
            m.stop_at = None;
            if m.shared.interval.swap(interval, Ordering::Relaxed) != interval {
                m.shared.restart.store(true, Ordering::Relaxed);
                m.shared.guard.kill();
            } else if m.refs == 1 && m.shared.snap.lock().st == St::Unavailable {
                // New pane after a permanent failure: one more attempt.
                m.shared.restart.store(true, Ordering::Relaxed);
            }
            return Ok(key);
        }
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            suspend: AtomicBool::new(dropped),
            restart: AtomicBool::new(false),
            interval: AtomicU64::new(interval),
            guard: ChildGuard::default(),
            snap: Mutex::new(Snap { st: St::Connecting, reason: None, kind: None, sample: None, last_line: None }),
            spawns: AtomicU64::new(0),
            drops: AtomicU64::new(0),
            hist: Mutex::new(Ring::new()),
        });
        let (sh, l, dd) = (shared.clone(), self.launcher.clone(), d.clone());
        std::thread::spawn(move || supervise(sh, l, dd));
        g.mons.insert(key.clone(), Mon { refs: 1, stop_at: None, shared, dest: d });
        Ok(key)
    }

    /// One pane fewer. At 0, the monitor stops after the grace period (`reap`).
    pub fn stop(&self, key: &str) {
        let mut g = self.inner.lock();
        if let Some(m) = g.mons.get_mut(key) {
            m.refs = m.refs.saturating_sub(1);
            if m.refs == 0 {
                m.stop_at = Some(Instant::now() + self.cfg.grace);
            }
        }
    }

    pub fn snapshot(&self, key: &str) -> Snapshot {
        let g = self.inner.lock();
        let Some(m) = g.mons.get(key) else {
            return Snapshot { state: "none".into(), reason: None, kind: None, sample: None, age_ms: None };
        };
        let s = m.shared.snap.lock();
        let interval = m.shared.interval.load(Ordering::Relaxed);
        let age = s.last_line.map(|l| l.elapsed());
        let stale = s.st == St::Ok && age.map(|a| a > Duration::from_secs(3 * interval)).unwrap_or(false);
        let state = match s.st {
            St::Connecting => "connecting",
            St::Ok if stale => "stale",
            St::Ok => "ok",
            St::Unavailable => "unavailable",
        };
        Snapshot {
            state: state.into(),
            reason: s.reason.clone(),
            kind: s.kind.map(|k| k.name().to_string()),
            sample: s.sample.clone(),
            age_ms: age.map(|a| a.as_millis() as u64),
        }
    }

    /// Last-hour history of this target; empty if there's no monitor (unknown key or already stopped).
    pub fn history(&self, key: &str) -> Vec<Point> {
        let Some(sh) = self.guard_of(key) else { return Vec::new() };
        let pts = sh.hist.lock().snapshot(now_secs());
        pts
    }

    /// Window hidden/visible. Hidden longer than `hidden_drop`: the links are released; on return they're resumed.
    pub fn set_hidden(&self, hidden: bool) {
        let mut g = self.inner.lock();
        if hidden {
            g.hidden_since.get_or_insert_with(Instant::now);
        } else {
            g.hidden_since = None;
            if g.dropped {
                g.dropped = false;
                for m in g.mons.values() {
                    m.shared.suspend.store(false, Ordering::Relaxed);
                }
            }
        }
    }

    /// Periodic tasks: grace expired -> stop and remove; window hidden for long -> release links.
    pub fn reap(&self, now: Instant) {
        let mut g = self.inner.lock();
        let due: Vec<String> = g.mons.iter().filter(|(_, m)| m.refs == 0 && m.stop_at.map(|t| now >= t).unwrap_or(false)).map(|(k, _)| k.clone()).collect();
        for k in due {
            if let Some(m) = g.mons.remove(&k) {
                m.shared.stop.store(true, Ordering::Relaxed);
                m.shared.guard.kill();
            }
        }
        if let Some(h) = g.hidden_since {
            if !g.dropped && now.saturating_duration_since(h) >= self.cfg.hidden_drop {
                g.dropped = true;
                for m in g.mons.values() {
                    m.shared.suspend.store(true, Ordering::Relaxed);
                    m.shared.drops.fetch_add(1, Ordering::SeqCst);
                    m.shared.guard.kill();
                }
            }
        }
    }

    /// On app exit: everything goes.
    pub fn shutdown(&self) {
        let mut g = self.inner.lock();
        for (_, m) in g.mons.drain() {
            m.shared.stop.store(true, Ordering::Relaxed);
            m.shared.guard.kill();
        }
    }

    /// For tests: how many monitors there are and how many children have been launched in total.
    pub fn counts(&self) -> (usize, u64) {
        let g = self.inner.lock();
        (g.mons.len(), g.mons.values().map(|m| m.shared.spawns.load(Ordering::Relaxed)).sum())
    }

    fn guard_of(&self, key: &str) -> Option<Arc<Shared>> {
        self.inner.lock().mons.get(key).map(|m| m.shared.clone())
    }
    #[allow(dead_code)]
    fn dest_of(&self, key: &str) -> Option<Dest> {
        self.inner.lock().mons.get(key).map(|m| m.dest.clone())
    }
}

/// Thread that calls `reap` every 500 ms while the manager exists.
pub fn spawn_reaper(m: &Arc<Manager>) {
    let w: Weak<Manager> = Arc::downgrade(m);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
        match w.upgrade() {
            Some(m) => m.reap(Instant::now()),
            None => return,
        }
    });
}

// ---------- commands ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartReq {
    #[serde(flatten)]
    pub dest: Dest,
    pub interval: u64,
}

#[tauri::command(async)]
pub fn rmetrics_start(m: tauri::State<'_, Arc<Manager>>, req: StartReq) -> Result<String, String> {
    m.start(req.dest, req.interval)
}

#[tauri::command(async)]
pub fn rmetrics_stop(m: tauri::State<'_, Arc<Manager>>, key: String) {
    m.stop(&key)
}

#[tauri::command(async)]
pub fn rmetrics_sample(m: tauri::State<'_, Arc<Manager>>, key: String) -> Snapshot {
    m.snapshot(&key)
}

#[tauri::command(async)]
pub fn rmetrics_history(m: tauri::State<'_, Arc<Manager>>, key: String) -> Vec<Point> {
    m.history(&key)
}

#[tauri::command(async)]
pub fn rmetrics_hidden(m: tauri::State<'_, Arc<Manager>>, hidden: bool) {
    m.set_hidden(hidden)
}

// ---------- tests ----------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn dest() -> Dest {
        Dest { user: Some("root".into()), host: "db.example.com".into(), port: 2222, ..Default::default() }
    }

    fn line(cpu: &str, ni: u64, dr: u64, up: u64) -> String {
        format!("cpu={cpu};mt=16000000;ma=4000000;st=2000000;sf=1500000;ni={ni};no=1000;dr={dr};dw=200;up={up};la=0.52;nc=8;h=web-01;end=1\n")
    }

    // ---- parsing ----

    #[test]
    fn parses_a_real_line() {
        let r = parse_line(&line("1000,10,500,8000,100,0,50,0", 123456, 5000, 90061)).unwrap();
        assert_eq!(r.cpu, [1000, 10, 500, 8000, 100, 0, 50, 0]);
        assert_eq!(r.mem_total_kb, 16000000);
        assert_eq!(r.host, "web-01");
        assert_eq!(r.cores, 8);
        assert!((r.load - 0.52).abs() < 1e-9);
    }

    #[test]
    fn partial_line_or_garbage_is_ignored() {
        let full = line("1,2,3,4,5,6,7,8", 1, 1, 1);
        // cut in half (no end=1)
        assert!(parse_line(&full[..full.len() - 10]).is_none());
        // cut inside the last value (all keys present but no `end=1`): rejected too
        assert!(parse_line(&full.replace("web-01;end=1
", "web-0")).is_none());
        assert!(parse_line("").is_none());
        assert!(parse_line("hello;world;end=1").is_none());
        assert!(parse_line("unsupported").is_none());
        // negative number / non-numeric / repeated key / missing key
        assert!(parse_line(&full.replace("ni=1", "ni=-1")).is_none());
        assert!(parse_line(&full.replace("mt=16000000", "mt=abc")).is_none());
        assert!(parse_line(&full.replace("la=0.52", "la=0.52;la=0.6")).is_none());
        assert!(parse_line(&full.replace("nc=8;", "")).is_none());
        // cpu with fewer fields
        assert!(parse_line(&line("1,2,3", 1, 1, 1)).is_none());
    }

    /// A server with an NVIDIA GPU adds `gpu` and `gn`; without one the line is the old 14 keys. Both parse.
    #[test]
    fn gpu_keys_are_optional_and_strict() {
        let base = line("1,2,3,4,5,6,7,8", 1, 1, 1);
        assert_eq!(parse_line(&base).unwrap().gpu, None);
        let g = base.replace(";end=1", ";gpu=34,3298,12288;gn=NVIDIA GeForce RTX 3060;end=1");
        let r = parse_line(&g).unwrap();
        assert_eq!(r.gpu, Some((34.0, 3298, 12288, "NVIDIA GeForce RTX 3060".into())));
        let s = compute(None, &r, 0.0);
        let bg = s.gpu.unwrap();
        assert_eq!((bg.vram_used, bg.vram_total, bg.util), (3298 << 20, Some(12288 << 20), 34.0));
        // Only one of the two keys, bad numbers, used > total, util > 100: the line is rejected.
        assert!(parse_line(&base.replace(";end=1", ";gpu=34,3298,12288;end=1")).is_none());
        assert!(parse_line(&base.replace(";end=1", ";gn=x;end=1")).is_none());
        for bad in ["34,3298", "34,x,12288", "101,1,2", "5,3,2", "5,0,0", "-1,1,2"] {
            assert!(parse_line(&base.replace(";end=1", &format!(";gpu={bad};gn=G;end=1"))).is_none(), "{bad}");
        }
        // The name is cleaned; empty -> "GPU".
        let r = parse_line(&base.replace(";end=1", ";gpu=1,1,2;gn=<b>X</b>;end=1")).unwrap();
        assert_eq!(r.gpu.unwrap().3, "bXb");
        let r = parse_line(&base.replace(";end=1", ";gpu=1,1,2;gn=;end=1")).unwrap();
        assert_eq!(r.gpu.unwrap().3, "GPU");
        // History point carries it.
        let p = point_of(&s_with_gpu(), 3);
        assert_eq!((p.gpu, p.vram_used), (Some(34.0), Some(3298 << 20)));
    }

    fn s_with_gpu() -> Sample {
        Sample { gpu: Some(crate::machine::BarGpu { util: 34.0, vram_used: 3298 << 20, vram_total: Some(12288 << 20), ..Default::default() }), ..Default::default() }
    }

    /// The script only calls nvidia-smi if it exists, with a 2 s `timeout` when available, and appends to the line.
    #[test]
    fn script_probes_nvidia_smi_once() {
        let sc = remote_script(3);
        assert!(sc.contains("N=$(command -v nvidia-smi"));
        assert!(sc.contains("${T:+$T 2}"));
        assert!(sc.contains("h=%s%s;end=1"));
        assert_eq!(sc.matches("command -v nvidia-smi").count(), 1);
    }

    /// Real run of the script in WSL (a Linux with the NVIDIA driver's `nvidia-smi`): the first line parses and carries the GPU.
    /// Run alone: `cargo test --bin orchestra -- --ignored --exact remote_metrics::tests::wsl_script_real`.
    #[test]
    #[ignore = "needs WSL with nvidia-smi"]
    fn wsl_script_real() {
        use std::io::{BufRead, Write};
        let mut c = std::process::Command::new("wsl")
            .args(["-e", "sh", "-s"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(remote_script(2).as_bytes()).unwrap();
        let mut line = String::new();
        std::io::BufReader::new(c.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let _ = c.kill();
        let _ = c.wait();
        eprintln!("line: {}", line.trim());
        let g = parse_line(line.trim()).expect("line parses").gpu.expect("gpu keys present");
        eprintln!("gpu: {g:?}");
        assert!(g.2 > 0 && g.1 <= g.2);
    }

    #[test]
    fn the_host_name_is_cleaned_and_is_not_html() {
        let l = line("1,2,3,4,5,6,7,8", 1, 1, 1).replace("h=web-01", "h=<img src=x onerror=1>");
        let r = parse_line(&l).unwrap();
        assert!(!r.host.contains('<') && !r.host.contains('>') && !r.host.contains(' '));
    }

    #[test]
    fn real_output_from_a_linux_wsl_ubuntu_dash() {
        // Captured by running remote_script(2) with `sh -s` (dash) on WSL2 Ubuntu.
        let a = parse_line("cpu=158,0,390,19136,8820,0,105,0;mt=22545028;ma=21823664;st=16777216;sf=16777216;ni=11560;no=7741;dr=696262;dw=9336;up=24;la=1.61;nc=12;h=DESKTOP-8J3DGI9;end=1
").unwrap();
        let b = parse_line("cpu=170,0,398,20802,9536,0,107,0;mt=22545028;ma=21786672;st=16777216;sf=16777216;ni=12520;no=8701;dr=714382;dw=9488;up=26;la=1.96;nc=12;h=DESKTOP-8J3DGI9;end=1
").unwrap();
        let s = compute(Some(&a), &b, 2.0);
        assert!(s.ready && s.cpu > 0.0 && s.cpu < 20.0, "{s:?}");
        assert_eq!(s.net_in, (12520.0 - 11560.0) / 2.0);
        assert_eq!(s.cores, 12);
        assert_eq!(s.hostname, "DESKTOP-8J3DGI9");
    }

    #[test]
    fn too_long_line_is_discarded() {
        let long = format!("{}{}", "a".repeat(MAX_LINE + 10), ";end=1");
        assert!(parse_line(&long).is_none());
        let mut c = Cursor::new(format!("{}\nok\n", "x".repeat(10_000)).into_bytes());
        assert_eq!(read_line_capped(&mut c, MAX_LINE).unwrap(), Line::TooLong);
        assert_eq!(read_line_capped(&mut c, MAX_LINE).unwrap(), Line::Ok("ok\n".into()));
        assert_eq!(read_line_capped(&mut c, MAX_LINE).unwrap(), Line::Eof);
    }

    #[test]
    fn line_without_newline_at_eof_does_not_count() {
        let mut c = Cursor::new(b"cpu=1;end=1".to_vec());
        assert_eq!(read_line_capped(&mut c, MAX_LINE).unwrap(), Line::Eof);
    }

    #[test]
    fn rates_use_real_time() {
        let a = parse_line(&line("1000,0,1000,8000,0,0,0,0", 1_000_000, 1000, 100)).unwrap();
        let b = parse_line(&line("1500,0,1500,8500,0,0,0,0", 3_000_000, 3000, 102)).unwrap();
        // 2 real seconds
        let s = compute(Some(&a), &b, 2.0);
        assert!(s.ready);
        assert_eq!(s.net_in, 1_000_000.0);
        assert_eq!(s.disk_read, 2000.0 * 512.0 / 2.0);
        // 4 real seconds: rates are spread over the REAL time
        let s4 = compute(Some(&a), &b, 4.0);
        assert_eq!(s4.net_in, 500_000.0);
        // CPU: busy +1000 out of +1500 total
        assert!((s.cpu - 100.0 * 1000.0 / 1500.0).abs() < 1e-9);
        assert_eq!(s.ram_used, (16000000 - 4000000) * 1024);
        assert_eq!(s.swap_used, 500000 * 1024);
    }

    #[test]
    fn first_line_has_no_rates_and_counters_that_go_down_give_zero() {
        let a = parse_line(&line("1000,0,1000,8000,0,0,0,0", 5_000_000, 9000, 100)).unwrap();
        let s0 = compute(None, &a, 0.0);
        assert!(!s0.ready);
        assert_eq!((s0.cpu, s0.net_in, s0.disk_read), (0.0, 0.0, 0.0));
        let reset = parse_line(&line("10,0,10,80,0,0,0,0", 100, 10, 5)).unwrap(); // reboot: everything goes down
        let s = compute(Some(&a), &reset, 2.0);
        assert!(s.ready);
        assert_eq!((s.cpu, s.net_in, s.net_out, s.disk_read), (0.0, 0.0, 0.0, 0.0));
        // non-positive time: no rates
        assert!(!compute(Some(&a), &a, 0.0).ready);
    }

    #[test]
    fn cpu_counts_steal_and_iowait_as_idle() {
        let p = [0u64; 8];
        // user=100, idle=0, iowait=100, steal=100 -> busy 100 out of 300
        let c = [100, 0, 0, 0, 100, 0, 0, 100];
        assert!((cpu_pct(&p, &c) - 100.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn at_most_one_line_every_500ms() {
        let mut t = Throttle::default();
        let t0 = Instant::now();
        assert!(t.accept(t0));
        assert!(!t.accept(t0 + Duration::from_millis(100)));
        assert!(!t.accept(t0 + Duration::from_millis(499)));
        assert!(t.accept(t0 + Duration::from_millis(600)));
    }

    #[test]
    fn classifies_failures() {
        assert_eq!(classify("Host key verification failed.", Some(255), false).0, Kind::HostKey);
        assert_eq!(classify("root@h: Permission denied (publickey,password).", Some(255), false).0, Kind::Auth);
        assert_eq!(classify("", Some(0), true).0, Kind::Unsupported);
        assert_eq!(classify("ssh: connect to host x port 22: Connection refused", Some(255), false).0, Kind::Network);
        assert_eq!(classify("ssh: Could not resolve hostname nope: No such host is known.", Some(255), false).0, Kind::Network);
        assert_eq!(classify("'sh' is not recognized as an internal or external command", Some(1), false).0, Kind::Unsupported);
        assert!(Kind::Network.retriable());
        for k in [Kind::HostKey, Kind::Auth, Kind::Unsupported, Kind::Other] {
            assert!(!k.retriable());
        }
    }

    // ---- argument builder ----

    #[test]
    fn the_fingerprint_is_never_accepted_on_its_own() {
        for d in [dest(), Dest { secret_key: Some("host:abc:password".into()), ..dest() }, Dest { jump: Some("bastion".into()), ..dest() }] {
            let a = build_args(&d);
            let joined = a.join(" ").to_ascii_lowercase();
            assert!(a.contains(&"StrictHostKeyChecking=yes".to_string()));
            assert!(!joined.contains("stricthostkeychecking=no"));
            assert!(!joined.contains("accept-new"));
            assert_eq!(a.iter().filter(|x| x.to_ascii_lowercase().starts_with("stricthostkeychecking")).count(), 1);
        }
    }

    #[test]
    fn args_array_without_shell_and_constant_command() {
        let a = build_args(&Dest { identity: Some("C:\\Users\\a b\\.ssh\\id".into()), identities_only: true, jump: Some("j@bastion:22".into()), ..dest() });
        // the target goes after `--` and the last item is the constant command
        let dd = a.iter().position(|x| x == "--").unwrap();
        assert_eq!(a[dd + 1], "root@db.example.com");
        assert_eq!(&a[dd + 2..], ["sh", "-s"]);
        assert_eq!(a[0], "-T");
        assert!(!a.iter().any(|x| x == "-N"));
        // a path with spaces travels as ONE argument
        assert!(a.iter().any(|x| x == "C:\\Users\\a b\\.ssh\\id"));
        assert!(a.windows(2).any(|w| w[0] == "-J" && w[1] == "j@bastion:22"));
        assert!(a.windows(2).any(|w| w[0] == "-p" && w[1] == "2222"));
        assert!(a.contains(&"IdentitiesOnly=yes".to_string()));
        for x in ["BatchMode=yes", "ConnectTimeout=8", "ServerAliveInterval=5", "ServerAliveCountMax=2", "LogLevel=ERROR"] {
            assert!(a.contains(&x.to_string()), "falta {x}");
        }
    }

    #[test]
    fn batchmode_only_without_secret_and_the_secret_is_not_in_args_or_env() {
        let no_secret = build_args(&dest());
        assert!(no_secret.contains(&"BatchMode=yes".to_string()) && !no_secret.contains(&"BatchMode=no".to_string()));
        let secret_dest = Dest { secret_key: Some("host:h1:password".into()), ..dest() };
        let with_secret = build_args(&secret_dest);
        assert!(with_secret.contains(&"BatchMode=no".to_string()) && !with_secret.contains(&"BatchMode=yes".to_string()));
        assert!(with_secret.contains(&"NumberOfPasswordPrompts=1".to_string()));
        // The real «secret» lives in the vault: here only its name exists. A sentinel value cannot show up.
        let env = build_env(&secret_dest);
        assert!(env.iter().any(|(k, v)| k == "SSH_ASKPASS_REQUIRE" && v == "force"));
        assert!(env.iter().any(|(k, v)| k == "ORCHESTRA_ASKPASS_KEY" && v == "host:h1:password"));
        for (_, v) in &env {
            assert!(!v.contains("hunter2"));
        }
        // Only the askpass and the entry NAME: nothing else travels through the environment.
        let exe = std::env::current_exe().unwrap_or_default().to_string_lossy().into_owned();
        for (k, v) in &env {
            assert!(matches!(k.as_str(), "SSH_ASKPASS" | "SSH_ASKPASS_REQUIRE" | "ORCHESTRA_ASKPASS_MODE" | "ORCHESTRA_ASKPASS_KEY") || k.starts_with("ORCHESTRA_"), "unexpected variable {k}");
            assert!(*v == exe || v == "force" || v == "1" || v == "host:h1:password", "unexpected value in {k}");
        }
        assert!(build_env(&dest()).is_empty());
        let all = format!("{with_secret:?}{env:?}");
        assert!(!all.contains("hunter2"));
    }

    #[test]
    fn dangerous_targets_are_rejected() {
        let ok = |d: Dest| d.validate().is_ok();
        assert!(ok(dest()));
        assert!(!ok(Dest { host: "-oProxyCommand=calc".into(), ..dest() }));
        assert!(!ok(Dest { host: "-x".into(), ..dest() }));
        assert!(!ok(Dest { host: "a b".into(), ..dest() }));
        assert!(!ok(Dest { host: "".into(), ..dest() }));
        assert!(!ok(Dest { host: "h;rm -rf /".into(), ..dest() }));
        assert!(!ok(Dest { host: "h\nx".into(), ..dest() }));
        assert!(!ok(Dest { user: Some("-l".into()), ..dest() }));
        assert!(!ok(Dest { user: Some("a b".into()), ..dest() }));
        assert!(!ok(Dest { user: Some("".into()), ..dest() }));
        assert!(!ok(Dest { port: 0, ..dest() }));
        assert!(!ok(Dest { jump: Some("-oProxyCommand=x".into()), ..dest() }));
        assert!(!ok(Dest { jump: Some("a, b".into()), ..dest() }));
        assert!(!ok(Dest { identity: Some("-oFoo".into()), ..dest() }));
        assert!(!ok(Dest { identity: Some("a\nb".into()), ..dest() }));
        assert!(!ok(Dest { secret_key: Some("ssh-agent".into()), ..dest() }));
        assert!(!ok(Dest { secret_key: Some("host:a b".into()), ..dest() }));
        assert!(ok(Dest { host: "::1".into(), ..dest() }));
        assert!(ok(Dest { jump: Some("u@j1:22,j2".into()), ..dest() }));
    }

    #[test]
    fn constant_script_with_validated_integer() {
        let s = remote_script(3);
        assert!(s.contains("sleep 3 "));
        assert!(remote_script(0).contains("sleep 2 "));
        assert!(remote_script(999).contains("sleep 10 "));
        assert!(s.contains("echo unsupported"));
        // Nothing in the script depends on user data: two identical calls are identical.
        assert_eq!(remote_script(5), remote_script(5));
    }

    // ---- the real script, in a local sh (Linux/WSL: see ignored tests) ----

    #[cfg(unix)]
    #[test]
    fn the_script_runs_on_linux_and_parses() {
        use std::process::Command;
        let mut c = Command::new("sh").args(["-c", "exit 0"]).spawn().unwrap();
        let _ = c.wait();
        // A single tick: the loop is cut with timeout.
        let script = remote_script(2);
        let mut child = Command::new("sh").arg("-s").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let mut rd = std::io::BufReader::new(child.stdout.take().unwrap());
        let Line::Ok(l) = read_line_capped(&mut rd, MAX_LINE).unwrap() else { panic!("no line") };
        let _ = child.kill();
        let _ = child.wait();
        let r = parse_line(&l).unwrap_or_else(|| panic!("doesn't parse: {l}"));
        assert!(r.mem_total_kb > 0);
    }

    // ---- manager with an ssh substitute ----

    /// Substitute: a long process that writes a valid line every 0.6 s. Counts the launches.
    struct Fake {
        n: std::sync::atomic::AtomicUsize,
    }
    impl Launcher for Fake {
        fn spawn(&self, _d: &Dest) -> std::io::Result<Child> {
            self.n.fetch_add(1, Ordering::SeqCst);
            let body = "cpu=10,0,10,80,0,0,0,0;mt=1000;ma=500;st=0;sf=0;ni=10;no=10;dr=1;dw=1;up=5;la=0.1;nc=2;h=fake;end=1";
            #[cfg(windows)]
            let mut c = {
                let mut c = Command::new("powershell.exe");
                c.args(["-NoProfile", "-Command", &format!("while($true){{ '{body}'; Start-Sleep -Milliseconds 600 }}")]);
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000);
                c
            };
            #[cfg(not(windows))]
            let mut c = {
                let mut c = Command::new("sh");
                c.args(["-c", &format!("while :; do echo '{body}'; sleep 0.6; done")]);
                c
            };
            c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        }
    }

    fn mgr(grace_ms: u64) -> (Arc<Manager>, Arc<Fake>) {
        let f = Arc::new(Fake { n: Default::default() });
        let m = Manager::new(f.clone(), Cfg { grace: Duration::from_millis(grace_ms), hidden_drop: Duration::from_millis(300) });
        (m, f)
    }

    fn wait_for(mut f: impl FnMut() -> bool, ms: u64) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        f()
    }

    #[test]
    fn several_panes_of_the_same_host_one_process_and_the_last_stops_it() {
        let (m, f) = mgr(200);
        let k1 = m.start(dest(), 3).unwrap();
        let k2 = m.start(dest(), 3).unwrap();
        let k3 = m.start(dest(), 3).unwrap();
        assert_eq!((k1.clone(), k2.clone()), (k2, k3));
        assert!(wait_for(|| m.snapshot(&k1).state == "ok", 15_000), "no sample: {:?}", m.snapshot(&k1));
        assert_eq!(f.n.load(Ordering::SeqCst), 1, "a single ssh for 3 panes");
        assert_eq!(m.counts().0, 1);
        let sh = m.guard_of(&k1).unwrap();
        // 2 of 3 are closed: still alive after the grace period
        m.stop(&k1);
        m.stop(&k1);
        m.reap(Instant::now() + Duration::from_secs(5));
        assert_eq!(m.counts().0, 1);
        assert!(!sh.guard.exited(), "still alive with one pane open");
        // close the last one: after the grace period it stops and the child dies
        m.stop(&k1);
        m.reap(Instant::now()); // still within the grace period
        assert_eq!(m.counts().0, 1);
        m.reap(Instant::now() + Duration::from_secs(1));
        assert_eq!(m.counts().0, 0);
        assert!(wait_for(|| sh.guard.exited(), 5000), "the child must be dead (no orphans)");
        assert_eq!(m.snapshot(&k1).state, "none");
    }

    #[test]
    fn another_host_another_monitor() {
        let (m, f) = mgr(200);
        let a = m.start(dest(), 3).unwrap();
        let b = m.start(Dest { host: "other.example.com".into(), ..dest() }, 3).unwrap();
        let c = m.start(Dest { port: 22, ..dest() }, 3).unwrap();
        assert!(a != b && a != c && b != c);
        assert!(wait_for(|| f.n.load(Ordering::SeqCst) == 3, 15_000));
        assert_eq!(m.counts().0, 3);
        m.shutdown();
        assert_eq!(m.counts().0, 0);
    }

    #[test]
    fn reopening_within_the_grace_period_does_not_reconnect() {
        let (m, f) = mgr(5000);
        let k = m.start(dest(), 3).unwrap();
        assert!(wait_for(|| m.snapshot(&k).state == "ok", 15_000));
        m.stop(&k);
        m.reap(Instant::now() + Duration::from_secs(1)); // within the grace period
        let k2 = m.start(dest(), 3).unwrap(); // a pane comes back
        m.reap(Instant::now() + Duration::from_secs(60)); // the cancelled grace period no longer expires
        assert_eq!(k, k2);
        assert_eq!(m.counts().0, 1);
        assert_eq!(f.n.load(Ordering::SeqCst), 1);
        m.shutdown();
    }

    #[test]
    fn shutdown_kills_the_children() {
        let (m, _f) = mgr(200);
        let k = m.start(dest(), 3).unwrap();
        assert!(wait_for(|| m.snapshot(&k).state == "ok", 15_000));
        let sh = m.guard_of(&k).unwrap();
        m.shutdown();
        assert!(wait_for(|| sh.guard.exited(), 5000));
    }

    #[test]
    fn dropping_the_guard_kills_the_child() {
        let f = Fake { n: Default::default() };
        let child = f.spawn(&dest()).unwrap();
        let g = ChildGuard::default();
        g.set(child);
        assert!(!g.exited());
        drop(g); // Drop: kill + wait; if it didn't kill, the process would be orphaned
    }

    #[test]
    fn hidden_window_releases_the_link_and_resumes_on_return() {
        let (m, f) = mgr(5000);
        let k = m.start(dest(), 3).unwrap();
        assert!(wait_for(|| m.snapshot(&k).state == "ok", 15_000));
        m.set_hidden(true);
        m.reap(Instant::now() + Duration::from_secs(1)); // exceeds hidden_drop (300 ms)
        let sh = m.guard_of(&k).unwrap();
        assert!(wait_for(|| sh.guard.exited(), 5000), "hidden: the link is released");
        m.set_hidden(false);
        assert!(wait_for(|| f.n.load(Ordering::SeqCst) >= 2, 15_000), "on return it reconnects");
        assert!(wait_for(|| m.snapshot(&k).state == "ok", 15_000));
        m.shutdown();
    }

    /// Back before the watcher noticed the drop's kill (the test above waited for the exit, which made this rare: it
    /// failed about once in 50 runs under load). The watcher must still see that the kill was the drop's, not a failure
    /// of ssh (a killed ssh exits with 1 and no stderr: "ssh failed", which is not retried).
    #[test]
    fn back_right_after_the_drop_still_reconnects() {
        let (m, f) = mgr(5000);
        let k = m.start(dest(), 3).unwrap();
        assert!(wait_for(|| m.snapshot(&k).state == "ok", 15_000));
        m.set_hidden(true);
        m.reap(Instant::now() + Duration::from_secs(1));
        m.set_hidden(false);
        assert!(wait_for(|| f.n.load(Ordering::SeqCst) >= 2, 15_000), "on return it reconnects: {:?}", m.snapshot(&k));
        assert!(wait_for(|| m.snapshot(&k).state == "ok", 15_000));
        m.shutdown();
    }

    #[test]
    fn history_per_key_and_cleared_on_stop() {
        let (m, _f) = mgr(200);
        // if an assertion fails, don't leave orphan substitutes hanging the suite
        struct StopOnDrop(Arc<Manager>);
        impl Drop for StopOnDrop {
            fn drop(&mut self) {
                self.0.shutdown();
            }
        }
        let _stop = StopOnDrop(m.clone());
        let a = m.start(dest(), 3).unwrap();
        let b = m.start(Dest { host: "other.example.com".into(), ..dest() }, 3).unwrap();
        assert!(m.history("nobody@nowhere:22|").is_empty(), "unknown key = empty");
        // the first line carries no rates (doesn't count); the second (0.6 s later) does
        assert!(wait_for(|| !m.history(&a).is_empty() && !m.history(&b).is_empty(), 15_000), "no points");
        let pa = m.history(&a);
        assert_eq!(pa.len(), 1, "minimum 4 s gap: one line every 0.6 s leaves a single point");
        let p = &pa[0];
        assert_eq!(p.cpu, 0.0, "the substitute repeats the counters: no load");
        assert_eq!(p.ram_total, 1000 * 1024);
        assert_eq!(p.ram_used, 500 * 1024);
        assert_eq!((p.swap_used, p.swap_total), (None, None), "no swap: omitted, not zero");
        assert!(p.disk_read.is_some());
        assert!(p.t > 1_600_000_000);
        // stopping one doesn't touch the other's
        m.stop(&a);
        m.reap(Instant::now() + Duration::from_secs(1));
        assert!(m.history(&a).is_empty(), "stopping the monitor clears its history");
        assert!(!m.history(&b).is_empty());
        m.shutdown();
        assert!(m.history(&b).is_empty());
    }

    #[test]
    fn remote_point_with_swap() {
        let s = Sample { ready: true, cpu: 50.0, ram_used: 1, ram_total: 2, swap_used: 3, swap_total: 4, disk_read: 5.0, disk_write: 6.0, net_in: 7.0, net_out: 8.0, ..Default::default() };
        let p = point_of(&s, 9);
        assert_eq!(p, Point { t: 9, cpu: 50.0, ram_used: 1, ram_total: 2, swap_used: Some(3), swap_total: Some(4), net_in: 7.0, net_out: 8.0, disk_read: Some(5.0), disk_write: Some(6.0), ..Default::default() });
    }

    #[test]
    fn invalid_target_starts_nothing() {
        let (m, f) = mgr(200);
        assert!(m.start(Dest { host: "-oProxyCommand=calc".into(), ..dest() }, 3).is_err());
        assert_eq!(m.counts(), (0, 0));
        assert_eq!(f.n.load(Ordering::SeqCst), 0);
    }

    // ---- real failure paths with the system ssh (without touching any server) ----

    fn real(grace_ms: u64) -> Arc<Manager> {
        Manager::new(Arc::new(SshLauncher), Cfg { grace: Duration::from_millis(grace_ms), ..Cfg::default() })
    }

    #[test]
    #[ignore = "uses the system ssh: 127.0.0.1:1 (refused) and a name that doesn't exist"]
    fn real_ssh_refused_and_unknown_name_and_no_orphans() {
        let m = real(100);
        let k1 = m.start(Dest { host: "127.0.0.1".into(), port: 1, user: Some("nobody".into()), ..Default::default() }, 2).unwrap();
        let k2 = m.start(Dest { host: "no-such-host.invalid".into(), port: 22, user: Some("nobody".into()), ..Default::default() }, 2).unwrap();
        for k in [&k1, &k2] {
            assert!(wait_for(|| m.snapshot(k).state == "unavailable", 30_000), "{k}: {:?}", m.snapshot(k));
            let s = m.snapshot(k);
            assert_eq!(s.kind.as_deref(), Some("network"), "{s:?}");
            assert!(s.sample.is_none(), "never fake zeros");
        }
        let sh = m.guard_of(&k1).unwrap();
        m.stop(&k1);
        m.stop(&k2);
        m.reap(Instant::now() + Duration::from_secs(1));
        assert_eq!(m.counts().0, 0);
        assert!(sh.guard.exited());
    }

    #[test]
    #[ignore = "uses the system ssh against 127.0.0.1:1"]
    fn real_ssh_unknown_fingerprint_is_not_accepted_on_its_own() {
        // A closed port never reaches the fingerprint; this test only checks that known_hosts is NOT written.
        let kh = dirs_known_hosts();
        let before = std::fs::metadata(&kh).map(|m| m.len()).ok();
        let m = real(100);
        let k = m.start(Dest { host: "127.0.0.1".into(), port: 1, user: Some("nobody".into()), ..Default::default() }, 2).unwrap();
        assert!(wait_for(|| m.snapshot(&k).state == "unavailable", 30_000));
        m.shutdown();
        assert_eq!(std::fs::metadata(&kh).map(|m| m.len()).ok(), before, "known_hosts untouched");
    }

    fn dirs_known_hosts() -> std::path::PathBuf {
        std::path::PathBuf::from(std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap_or_default()).join(".ssh").join("known_hosts")
    }
}
