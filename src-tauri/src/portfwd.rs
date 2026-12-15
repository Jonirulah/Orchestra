//! SSH port forwarding (`-L` tunnels, VS Code style): a server started on the remote at `localhost:3000`
//! opens in the local browser at `http://localhost:<local port>`.
//!
//! One `ssh -N` process PER TUNNEL (not one per host with several `-L`): with `ExitOnForwardFailure=yes` one busy local
//! port would take down all of the host's; adding or removing one doesn't cut the others; and if one drops, only it
//! recovers. The cost is one more authentication per tunnel, which with a key or the vault is invisible.
//!
//! Security: the local end is ALWAYS `127.0.0.1` (never 0.0.0.0: nobody on the network gets in through the tunnel); the
//! arguments are an ARRAY (no shell) and come from `remote_metrics::base_args` (strict fingerprint, vault askpass with no
//! secret in arguments or environment, `-J` jump), removing only `ClearAllForwardings=yes`, which would also erase our `-L`.
//! The remote target is `localhost`: that way it works whether the server listens on 127.0.0.1 or only on ::1 (Vite with Node ≥ 17).

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::remote_metrics::{base_args, build_env, classify, Dest, Kind};

/// How many consecutive ports are tried starting from the preferred one before giving up.
pub const PORT_SPAN: u16 = 200;
/// Cap on the error text kept from stderr.
const MAX_ERR: usize = 2048;

// ---------- pure logic ----------

/// Picks the local port: the preferred one if free; otherwise the next free one (not past 65535 and not one
/// already used by another of our tunnels). Below 1024 it starts the same (Windows doesn't reserve them), but never at 0.
pub fn pick_port(pref: u16, taken: &HashSet<u16>, is_free: impl Fn(u16) -> bool) -> Option<u16> {
    let start = pref.max(1) as u32;
    (start..(start + PORT_SPAN as u32).min(65536)).map(|p| p as u16).find(|p| !taken.contains(p) && is_free(*p))
}

/// Is the local port free? Both 127.0.0.1 and [::1] are checked: the browser tries `localhost` over IPv6 first and another
/// local server on [::1]:port would take the request.
pub fn local_free(p: u16) -> bool {
    if TcpListener::bind(("127.0.0.1", p)).is_err() {
        return false;
    }
    match TcpListener::bind(("::1", p)) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::AddrInUse,
    }
}

/// Is someone already listening on 127.0.0.1:p? (the tunnel's ssh, once up).
fn local_bound(p: u16) -> bool {
    TcpListener::bind(("127.0.0.1", p)).is_err()
}

/// `ssh` arguments for a tunnel `127.0.0.1:local -> localhost:remote`. Array, no shell.
pub fn tunnel_args(d: &Dest, local: u16, remote: u16) -> Vec<String> {
    let mut a = base_args(d);
    // `ClearAllForwardings=yes` also erases the -L from the command line: drop it.
    if let Some(i) = a.windows(2).position(|w| w[0] == "-o" && w[1] == "ClearAllForwardings=yes") {
        a.drain(i..i + 2);
    }
    let dd = a.iter().position(|x| x == "--").unwrap_or(a.len());
    let extra = [
        "-N".to_string(),
        "-o".into(),
        "ExitOnForwardFailure=yes".into(),
        "-o".into(),
        "GatewayPorts=no".into(),
        "-L".into(),
        format!("127.0.0.1:{local}:localhost:{remote}"),
    ];
    a.splice(dd..dd, extra);
    a
}

/// ssh couldn't open the local port (another program grabbed it between our pick and ssh opening it): try another.
pub fn is_bind_failure(stderr: &str) -> bool {
    let e = stderr.to_ascii_lowercase();
    e.contains("cannot listen to port") || e.contains("could not request local forwarding") || e.contains("address already in use") || e.contains("bind [127.0.0.1]")
}

/// Wait before attempt `n` (1 = first): 1, 2, 4, 8, 16, 30, 30… (like `backoff` in reconnect.ts), capped.
pub fn backoff(n: u32, first: Duration, max: Duration) -> Duration {
    let k = n.max(1).min(16) - 1;
    first.saturating_mul(1u32 << k).min(max)
}

// ---------- state ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Launching ssh / waiting for it to open the local port.
    Connecting,
    /// The local port is listening: the tunnel works.
    Up,
    /// Dropped due to the network: retried automatically with a delay.
    Down,
    /// Not possible (fingerprint, password, no free port): not retried.
    Error,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snap {
    pub id: String,
    pub dest_key: String,
    pub remote_port: u16,
    pub local_port: u16,
    pub state: State,
    pub error: Option<String>,
    /// Retries in the current streak (0 = working or first attempt).
    pub attempt: u32,
    /// Seconds until the next attempt (only in `Down`).
    pub retry_in: Option<u64>,
    /// PID of the live ssh (for tests and diagnostics).
    pub pid: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FwdReq {
    #[serde(flatten)]
    pub dest: Dest,
    pub remote_port: u16,
    /// Preferred local port (by default, the same as the remote one).
    #[serde(default)]
    pub local_port: Option<u16>,
}

/// Identity of a tunnel: target + remote port (asking twice for the same one returns the existing one).
pub fn tunnel_id(d: &Dest, remote: u16) -> String {
    format!("{}#{remote}", d.key())
}

/// How ssh is launched. The real one is `ssh`; tests use another program.
pub trait Spawner: Send + Sync {
    fn spawn(&self, args: &[String], env: &[(String, String)]) -> std::io::Result<Child>;
}
pub struct SshSpawner;
impl Spawner for SshSpawner {
    fn spawn(&self, args: &[String], env: &[(String, String)]) -> std::io::Result<Child> {
        crate::lifecycle::refuse_if_closing()?; // no new ssh while Orchestra shuts down (a supervisor's restart included)
        let prog = std::env::var("ORCH_PFWD_SSH").unwrap_or_else(|_| "ssh".into());
        let mut c = Command::new(prog);
        c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        for (k, v) in env {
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

#[derive(Clone)]
pub struct Cfg {
    pub first_delay: Duration,
    pub max_delay: Duration,
    /// How long to wait for ssh to open the local port before considering it failed.
    pub up_timeout: Duration,
}
impl Default for Cfg {
    fn default() -> Self {
        Cfg { first_delay: Duration::from_secs(1), max_delay: Duration::from_secs(30), up_timeout: Duration::from_secs(20) }
    }
}

struct Tun {
    snap: Mutex<Snap>,
    stop: AtomicBool,
    child: Mutex<Option<Child>>,
}
impl Tun {
    fn kill(&self) {
        if let Some(mut c) = self.child.lock().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
impl Drop for Tun {
    fn drop(&mut self) {
        self.kill();
    }
}

pub struct Manager {
    tuns: Mutex<HashMap<String, Arc<Tun>>>,
    spawner: Arc<dyn Spawner>,
    cfg: Cfg,
}

impl Manager {
    pub fn new(spawner: Arc<dyn Spawner>, cfg: Cfg) -> Arc<Self> {
        Arc::new(Manager { tuns: Mutex::new(HashMap::new()), spawner, cfg })
    }

    fn taken_ports(&self, except: &str) -> HashSet<u16> {
        self.tuns.lock().iter().filter(|(k, _)| k.as_str() != except).map(|(_, t)| t.snap.lock().local_port).filter(|p| *p != 0).collect()
    }

    /// Creates the tunnel (or returns the existing one for that target and remote port) and starts watching it.
    pub fn start(self: &Arc<Self>, req: FwdReq) -> Result<Snap, String> {
        req.dest.validate()?;
        if req.remote_port == 0 {
            return Err("invalid remote port".into());
        }
        if req.local_port == Some(0) {
            return Err("invalid local port".into());
        }
        let id = tunnel_id(&req.dest, req.remote_port);
        if let Some(t) = self.tuns.lock().get(&id) {
            return Ok(t.snap.lock().clone());
        }
        let snap = Snap {
            id: id.clone(),
            dest_key: req.dest.key(),
            remote_port: req.remote_port,
            local_port: 0,
            state: State::Connecting,
            error: None,
            attempt: 0,
            retry_in: None,
            pid: None,
        };
        let t = Arc::new(Tun { snap: Mutex::new(snap.clone()), stop: AtomicBool::new(false), child: Mutex::new(None) });
        self.tuns.lock().insert(id, t.clone());
        let me = self.clone();
        std::thread::Builder::new().name("orch-pfwd".into()).spawn(move || me.supervise(t, req)).map_err(|e| e.to_string())?;
        Ok(snap)
    }

    pub fn stop(&self, id: &str) {
        let t = self.tuns.lock().remove(id);
        if let Some(t) = t {
            t.stop.store(true, Ordering::SeqCst);
            t.kill();
        }
    }

    pub fn list(&self) -> Vec<Snap> {
        let mut v: Vec<Snap> = self.tuns.lock().values().map(|t| t.snap.lock().clone()).collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    /// On app exit: stops and KILLS every ssh (no orphan processes).
    pub fn shutdown(&self) {
        let all: Vec<Arc<Tun>> = self.tuns.lock().drain().map(|(_, t)| t).collect();
        for t in all {
            t.stop.store(true, Ordering::SeqCst);
            t.kill();
        }
    }

    fn set(t: &Tun, f: impl FnOnce(&mut Snap)) {
        f(&mut t.snap.lock());
    }

    /// Sleeps `d` in short chunks; returns false if asked to stop.
    fn nap(t: &Tun, d: Duration, mut tick: impl FnMut(Duration)) -> bool {
        let end = Instant::now() + d;
        loop {
            if t.stop.load(Ordering::SeqCst) {
                return false;
            }
            let now = Instant::now();
            if now >= end {
                return true;
            }
            tick(end - now);
            std::thread::sleep((end - now).min(Duration::from_millis(100)));
        }
    }

    fn supervise(self: Arc<Self>, t: Arc<Tun>, req: FwdReq) {
        let pref = req.local_port.unwrap_or(req.remote_port);
        let mut last_local: Option<u16> = None;
        let mut avoid: HashSet<u16> = HashSet::new();
        let mut attempt: u32 = 0;
        let env = build_env(&req.dest);
        while !t.stop.load(Ordering::SeqCst) {
            // Local port: last time's if still free (the URL doesn't change on reconnect); otherwise the preferred or the next one.
            let id = t.snap.lock().id.clone();
            let mut taken = self.taken_ports(&id);
            taken.extend(avoid.iter().copied());
            let local = match last_local.filter(|p| !taken.contains(p) && local_free(*p)).or_else(|| pick_port(pref, &taken, local_free)) {
                Some(p) => p,
                None => {
                    Self::set(&t, |s| {
                        s.state = State::Error;
                        s.error = Some(format!("no free local port from {pref}"));
                    });
                    return;
                }
            };
            last_local = Some(local);
            Self::set(&t, |s| {
                s.local_port = local;
                s.state = State::Connecting;
                s.retry_in = None;
            });
            let args = tunnel_args(&req.dest, local, req.remote_port);
            let mut child = match self.spawner.spawn(&args, &env) {
                Ok(c) => c,
                Err(e) => {
                    Self::set(&t, |s| {
                        s.state = State::Error;
                        s.error = Some(format!("cannot run ssh: {e}"));
                    });
                    return;
                }
            };
            // stderr on a thread (doesn't block; with -N ssh barely writes).
            let err_buf = Arc::new(Mutex::new(String::new()));
            let err_done = Arc::new(AtomicBool::new(false));
            if let Some(mut se) = child.stderr.take() {
                let (b, done) = (err_buf.clone(), err_done.clone());
                let _ = std::thread::Builder::new().name("orch-pfwd-err".into()).spawn(move || {
                    let mut chunk = [0u8; 512];
                    while let Ok(n) = se.read(&mut chunk) {
                        if n == 0 {
                            break;
                        }
                        let mut g = b.lock();
                        if g.len() < MAX_ERR {
                            g.push_str(&String::from_utf8_lossy(&chunk[..n]));
                        }
                    }
                    done.store(true, Ordering::SeqCst);
                });
            } else {
                err_done.store(true, Ordering::SeqCst);
            }
            let pid = child.id();
            *t.child.lock() = Some(child);
            Self::set(&t, |s| s.pid = Some(pid));
            if t.stop.load(Ordering::SeqCst) {
                t.kill();
                return;
            }
            // Wait for the local port to listen (up) or for ssh to exit (failure).
            let t0 = Instant::now();
            let mut up = false;
            let code: Option<i32> = loop {
                if t.stop.load(Ordering::SeqCst) {
                    t.kill();
                    return;
                }
                let exited = match t.child.lock().as_mut() {
                    Some(c) => match c.try_wait() {
                        Ok(Some(st)) => Some(st.code()),
                        Ok(None) => None,
                        Err(_) => Some(None),
                    },
                    None => return, // stop() killed it
                };
                if let Some(c) = exited {
                    break c;
                }
                if !up && local_bound(local) {
                    up = true;
                    attempt = 0;
                    avoid.clear();
                    Self::set(&t, |s| {
                        s.state = State::Up;
                        s.error = None;
                        s.attempt = 0;
                    });
                }
                if !up && t0.elapsed() > self.cfg.up_timeout {
                    // Hung without opening the port (asks for a password without the vault, a jump host that doesn't answer…).
                    t.kill();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(if up { 250 } else { 50 }));
            };
            t.child.lock().take();
            if t.stop.load(Ordering::SeqCst) {
                return;
            }
            // Full stderr (≤ 1 s) to know why it exited.
            let w = Instant::now();
            while !err_done.load(Ordering::SeqCst) && w.elapsed() < Duration::from_secs(1) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let stderr = err_buf.lock().clone();
            let (kind, mut reason) = if is_bind_failure(&stderr) { (Kind::Network, format!("local port {local} busy")) } else { classify(&stderr, code, false) };
            if stderr.trim().is_empty() {
                reason = match code {
                    Some(c) => format!("ssh exited with code {c}"),
                    None => "ssh did not open the port in time".into(),
                };
            }
            // Port taken by someone else: avoid it. If it becomes free again (clash with our own probe), the same one is retried.
            if is_bind_failure(&stderr) && !local_free(local) {
                avoid.insert(local);
                last_local = None;
            }
            // If it ever worked, any exit is a drop (killed, network): retry. If not, only network failures.
            if !up && !kind.retriable() && !(code.is_none() && stderr.trim().is_empty()) {
                Self::set(&t, |s| {
                    s.state = State::Error;
                    s.error = Some(reason);
                    s.pid = None;
                });
                return;
            }
            attempt += 1;
            let wait = if is_bind_failure(&stderr) { Duration::from_millis(100) } else { backoff(attempt, self.cfg.first_delay, self.cfg.max_delay) };
            Self::set(&t, |s| {
                s.state = State::Down;
                s.error = Some(reason);
                s.attempt = attempt;
                s.pid = None;
                s.retry_in = Some(wait.as_secs().max(1));
            });
            let tt = t.clone();
            if !Self::nap(&t, wait, |left| Self::set(&tt, |s| s.retry_in = Some(left.as_secs().max(1)))) {
                return;
            }
        }
    }
}

// ---------- commands ----------

#[tauri::command(async)]
pub fn pfwd_start(m: tauri::State<'_, Arc<Manager>>, req: FwdReq) -> Result<Snap, String> {
    m.start(req)
}

#[tauri::command(async)]
pub fn pfwd_stop(m: tauri::State<'_, Arc<Manager>>, id: String) {
    m.stop(&id)
}

#[tauri::command(async)]
pub fn pfwd_list(m: tauri::State<'_, Arc<Manager>>) -> Vec<Snap> {
    m.list()
}

#[cfg(test)]
#[path = "portfwd_tests.rs"]
mod tests;
