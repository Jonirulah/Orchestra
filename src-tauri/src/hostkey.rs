//! Checking an SSH server's fingerprint before connecting (hosts with a saved secret).
//!
//! The askpass cannot answer ssh's "yes/no", so, with the "confirm" policy, Orchestra
//! checks the fingerprint BEFORE opening the pane: `ssh-keygen -F` (is it trusted already?), otherwise
//! `ssh-keyscan` + `ssh-keygen -lf -` (SHA256 fingerprints) and, only if the user accepts, the line is
//! APPENDED to `~/.ssh/known_hosts`. Then the pane is launched with `StrictHostKeyChecking=yes`.
//!
//! Rules: nothing goes through a shell (always `Command` with an argument list); known_hosts is only
//! extended (append), never rewritten; there is only public data here (public keys and fingerprints).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

/// Types requested from the server (the same ones ssh can verify today).
const KEY_TYPES: &str = "ed25519,ecdsa,rsa";

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProbeStatus {
    /// The host key is already in known_hosts: connect without asking.
    Known,
    /// Unknown and scanned: the fingerprints must be shown.
    Unknown,
    /// Unknown and reached through a jump (ProxyJump/ProxyCommand): it cannot be scanned.
    Jump,
    /// The host uses HostKeyAlias: we do not know under which name ssh would record it.
    Alias,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScannedKey {
    /// "ED25519", "RSA"…
    pub key_type: String,
    /// "ssh-ed25519"…
    pub algo: String,
    /// "SHA256:…"
    pub fingerprint: String,
    /// "ssh-ed25519 AAAA…" (no host name): this is what comes back in `hostkey_trust`.
    pub line: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyProbe {
    pub status: ProbeStatus,
    /// Real name connected to (after `ssh -G`), lowercase and without a trailing dot.
    pub host: String,
    pub port: u16,
    /// Name as known_hosts writes it (`host` or `[host]:port`).
    pub pattern: String,
    pub keys: Vec<ScannedKey>,
}

// ---------- names ----------

/// Host name safe to pass as an argument: no brackets, lowercase, no trailing dot
/// and nothing ssh could take for an option.
pub fn normalize_host(raw: &str) -> Result<String, String> {
    let mut h = raw.trim().to_string();
    if h.starts_with('[') && h.ends_with(']') && h.len() >= 2 {
        h = h[1..h.len() - 1].to_string();
    }
    while h.ends_with('.') {
        h.pop();
    }
    let h = h.to_ascii_lowercase();
    let ok = !h.is_empty()
        && h.len() <= 253
        && !h.starts_with('-')
        && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'));
    if ok {
        Ok(h)
    } else {
        Err("That host name cannot be checked (unexpected characters)".into())
    }
}

/// Name in known_hosts: `host` for port 22 and `[host]:port` for the rest
/// (IPv6 without brackets on 22: `::1`; with a port: `[::1]:2222`).
pub fn known_hosts_pattern(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    }
}

// ---------- parsing outputs ----------

fn is_b64(s: &str) -> bool {
    !s.is_empty() && s.len() <= 8192 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

fn is_key_algo(s: &str) -> bool {
    s.starts_with("ssh-") || s.starts_with("ecdsa-sha2-")
}

/// `ssh-keyscan` output: `host type base64` per line; `#…` and empty lines are ignored.
/// Returns (algorithm, base64) without repeating an algorithm.
pub fn parse_keyscan(out: &str) -> Vec<(String, String)> {
    let mut keys: Vec<(String, String)> = Vec::new();
    for line in out.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 3 || !is_key_algo(f[1]) || !is_b64(f[2]) {
            continue;
        }
        if keys.iter().any(|(a, _)| a == f[1]) {
            continue;
        }
        keys.push((f[1].to_string(), f[2].to_string()));
    }
    keys
}

/// "256 SHA256:abc comment (ED25519)" -> "SHA256:abc".
pub fn parse_fingerprint(line: &str) -> Option<String> {
    let fp = line.split_whitespace().nth(1)?;
    (fp.starts_with("SHA256:") && fp.len() > 10 && fp[7..].bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))).then(|| fp.to_string())
}

/// `key value` lines of `ssh -G`.
fn ssh_g_value<'a>(out: &'a str, key: &str) -> Option<&'a str> {
    out.lines().find_map(|l| {
        let (k, v) = l.split_once(' ')?;
        (k == key).then_some(v.trim())
    })
}

/// Validates what comes back from the UI: "type base64" with no line breaks and no host name.
fn valid_pub_line(line: &str) -> Result<(String, String), String> {
    let f: Vec<&str> = line.split_whitespace().collect();
    if f.len() != 2 || line.contains(['\n', '\r']) || !is_key_algo(f[0]) || !is_b64(f[1]) {
        return Err("Invalid host key data".into());
    }
    Ok((f[0].to_string(), f[1].to_string()))
}

/// Text to append to known_hosts: one `pattern type base64\n` line per key.
/// Refused if there is no key or any of them is invalid.
pub fn format_known_hosts(pattern: &str, lines: &[String]) -> Result<String, String> {
    if lines.is_empty() {
        return Err("No host key to trust".into());
    }
    if pattern.is_empty() || pattern.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, ',' | '|' | '*' | '?' | '!')) {
        return Err("Invalid host name".into());
    }
    let mut out = String::new();
    for l in lines {
        let (a, b) = valid_pub_line(l)?;
        out.push_str(&format!("{pattern} {a} {b}\n"));
    }
    Ok(out)
}

// ---------- processes ----------

#[cfg(windows)]
fn quiet(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
}
#[cfg(not(windows))]
fn quiet(cmd: &mut Command) -> &mut Command {
    cmd
}

pub(crate) struct Ran {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

/// Runs with optional stdin and a hard time limit (kills the process if it overruns).
pub(crate) fn run(mut cmd: Command, stdin: Option<&str>, secs: u64) -> Result<Ran, String> {
    quiet(&mut cmd);
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.spawn().map_err(|e| format!("Could not run {name}: {e}. Is the OpenSSH client installed?"))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes());
    }
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let t_out = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let t_err = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut timed_out = false;
    let code = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code(),
            Ok(None) => {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let stdout = String::from_utf8_lossy(&t_out.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&t_err.join().unwrap_or_default()).into_owned();
    Ok(Ran { code, stdout, stderr, timed_out })
}

/// Is that host's key already in known_hosts? (`ssh-keygen -F` understands hashed files.)
pub fn is_known(host: &str, port: u16, known_hosts: Option<&Path>) -> Result<bool, String> {
    let mut c = Command::new("ssh-keygen");
    c.arg("-F").arg(known_hosts_pattern(host, port));
    if let Some(f) = known_hosts {
        c.arg("-f").arg(f);
    }
    let r = run(c, None, 10)?;
    if r.timed_out {
        return Err("ssh-keygen did not answer".into());
    }
    Ok(r.code == Some(0))
}

/// SHA256 fingerprint of a public key (`ssh-keygen -lf -`, the key goes in through stdin).
pub fn fingerprint_of(algo: &str, b64: &str) -> Result<String, String> {
    let mut c = Command::new("ssh-keygen");
    c.args(["-l", "-f", "-"]);
    let r = run(c, Some(&format!("{algo} {b64}\n")), 10)?;
    if r.code != Some(0) {
        return Err(format!("ssh-keygen could not read the key: {}", r.stderr.lines().next().unwrap_or("unknown error")));
    }
    r.stdout.lines().find_map(parse_fingerprint).ok_or_else(|| "Unexpected ssh-keygen output".to_string())
}

/// Is it worth retrying with `ssh` itself? Yes when `ssh-keyscan` got to see the server's
/// banner (there is network) but got no key: it happens with the Windows 9.5 ssh-keyscan, which
/// offers KEX `sntrup761x25519` and then cannot use it ("choose_kex: unsupported KEX method").
pub fn keyscan_needs_ssh_fallback(stdout: &str, stderr: &str) -> bool {
    parse_keyscan(stdout).is_empty()
        && stdout.lines().chain(stderr.lines()).any(|l| l.starts_with("# ") && l.contains(" SSH-"))
}

/// `ssh-keyscan` capped at 5 s per connection (and 15 s in total). If it reaches the server but
/// gets no keys, it retries with ssh itself (see `scan_via_ssh`).
pub fn scan(host: &str, port: u16) -> Result<Vec<(String, String)>, String> {
    let mut c = Command::new("ssh-keyscan");
    c.args(["-T", "5", "-p", &port.to_string(), "-t", KEY_TYPES, "--", host]);
    let r = run(c, None, 15)?;
    let keys = parse_keyscan(&r.stdout);
    if !keys.is_empty() {
        return Ok(keys);
    }
    if keyscan_needs_ssh_fallback(&r.stdout, &r.stderr) {
        let keys = scan_via_ssh(host, port)?;
        if !keys.is_empty() {
            return Ok(keys);
        }
    }
    let why = if r.timed_out { "timed out" } else { "no answer" };
    Err(format!(
        "Could not read the host key of {host}:{port} ({why}). Check the address and port, and that the server is reachable."
    ))
}

/// Gets the server keys with `ssh` itself: it connects WITHOUT authenticating (no keys, no
/// password), with a TEMPORARY known_hosts and config, and reads what ssh learned.
/// ssh learns the host key during the key exchange, before authenticating, so
/// no secret is sent. One call per key family (ssh only negotiates one).
pub fn scan_via_ssh(host: &str, port: u16) -> Result<Vec<(String, String)>, String> {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("orch-scan-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create a temporary folder: {e}"))?;
    let out = scan_via_ssh_in(&dir, host, port);
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn scan_via_ssh_in(dir: &Path, host: &str, port: u16) -> Result<Vec<(String, String)>, String> {
    // RELATIVE paths (cwd = temp folder): `-o Key=value` is split on spaces and the user's temp
    // folder may contain them.
    std::fs::write(dir.join("cfg"), "").map_err(|e| e.to_string())?;
    let mut keys: Vec<(String, String)> = Vec::new();
    for (i, algos) in ["ssh-ed25519", "ecdsa-sha2-nistp256,ecdsa-sha2-nistp384,ecdsa-sha2-nistp521", "rsa-sha2-512,rsa-sha2-256,ssh-rsa"].into_iter().enumerate() {
        // A new known_hosts per family: with a key already learned, ssh would reject keys of another type as "changed".
        let kh = format!("kh{i}");
        let mut c = Command::new("ssh");
        c.current_dir(dir)
            .args(["-F", "cfg", "-o", &format!("UserKnownHostsFile={kh}"), "-o", "GlobalKnownHostsFile=kh_global"])
            .args(["-o", "StrictHostKeyChecking=accept-new", "-o", "HashKnownHosts=no", "-o", "CheckHostIP=no"])
            .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=5", "-o", "LogLevel=ERROR"])
            .args(["-o", "PubkeyAuthentication=no", "-o", "PasswordAuthentication=no", "-o", "KbdInteractiveAuthentication=no"])
            .args(["-o", "GSSAPIAuthentication=no", "-o", "NumberOfPasswordPrompts=0", "-o", "IdentitiesOnly=yes"])
            .args(["-o", &format!("HostKeyAlgorithms={algos}"), "-p", &port.to_string(), "-l", "orchestra-hostkey-check", "--", host, "exit"]);
        let r = run(c, None, 15)?;
        if let Ok(text) = std::fs::read_to_string(dir.join(&kh)) {
            for (a, b) in parse_keyscan(&text) {
                if !keys.iter().any(|(x, _)| *x == a) {
                    keys.push((a, b));
                }
            }
        }
        // No network / no server: no point trying the other families.
        if !r.stderr.contains("no matching host key type") && keys.is_empty() {
            break;
        }
    }
    Ok(keys)
}

/// What ssh would really use (`ssh -G`): real name, port, jumps and key alias.
struct Resolved {
    host: String,
    port: u16,
    jump: bool,
    alias: bool,
    /// `ssh -G` answered (otherwise the rest is only what the user typed).
    checked: bool,
    /// The config names a known_hosts file other than the usual `~/.ssh/known_hosts(2)`: keys Orchestra reads or appends there
    /// are not the ones ssh checks.
    custom_files: bool,
}

/// `userknownhostsfile` of `ssh -G` names only the usual files (`…/.ssh/known_hosts` and `…/.ssh/known_hosts2`).
fn usual_known_files(v: &str) -> bool {
    v.split_whitespace().all(|f| {
        let f = f.replace('\\', "/");
        f.ends_with("/.ssh/known_hosts") || f.ends_with("/.ssh/known_hosts2")
    })
}

fn resolve(host: &str, port: Option<u16>, user: Option<&str>, proxy_jump: Option<&str>) -> Result<Resolved, String> {
    let given = normalize_host(host)?;
    let given_port = port.filter(|p| *p != 0).unwrap_or(22);
    let mut jump = proxy_jump.map(|j| !j.trim().is_empty()).unwrap_or(false);
    let mut r = Resolved { host: given.clone(), port: given_port, jump, alias: false, checked: false, custom_files: false };
    let mut c = Command::new("ssh");
    c.arg("-G");
    if let Some(p) = port.filter(|p| *p != 0) {
        c.arg("-p").arg(p.to_string());
    }
    if let Some(u) = user.map(str::trim).filter(|u| !u.is_empty() && !u.starts_with('-') && !u.contains(char::is_whitespace)) {
        c.arg("-l").arg(u);
    }
    c.arg("--").arg(&given);
    // If `ssh -G` fails (odd ssh, broken config) we go on with what the user typed.
    if let Ok(out) = run(c, None, 10) {
        if out.code == Some(0) {
            if let Some(h) = ssh_g_value(&out.stdout, "hostname").and_then(|h| normalize_host(h).ok()) {
                r.host = h;
            }
            if let Some(p) = ssh_g_value(&out.stdout, "port").and_then(|p| p.parse::<u16>().ok()) {
                r.port = p;
            }
            let none = |v: Option<&str>| v.map(|v| !v.is_empty() && !v.eq_ignore_ascii_case("none")).unwrap_or(false);
            jump = jump || none(ssh_g_value(&out.stdout, "proxyjump")) || none(ssh_g_value(&out.stdout, "proxycommand"));
            r.alias = none(ssh_g_value(&out.stdout, "hostkeyalias"));
            r.custom_files = !ssh_g_value(&out.stdout, "userknownhostsfile").is_some_and(usual_known_files);
            r.checked = true;
        }
    }
    r.jump = jump;
    Ok(r)
}

/// Full check. `known_hosts`: alternative file (tests only).
pub fn probe(host: &str, port: Option<u16>, user: Option<&str>, proxy_jump: Option<&str>, known_hosts: Option<&Path>) -> Result<HostKeyProbe, String> {
    let r = resolve(host, port, user, proxy_jump)?;
    let pattern = known_hosts_pattern(&r.host, r.port);
    let mk = |status, keys| HostKeyProbe { status, host: r.host.clone(), port: r.port, pattern: pattern.clone(), keys };
    if r.alias {
        return Ok(mk(ProbeStatus::Alias, vec![]));
    }
    if is_known(&r.host, r.port, known_hosts)? {
        return Ok(mk(ProbeStatus::Known, vec![]));
    }
    if r.jump {
        return Ok(mk(ProbeStatus::Jump, vec![]));
    }
    let mut keys = Vec::new();
    for (algo, b64) in scan(&r.host, r.port)? {
        let fingerprint = fingerprint_of(&algo, &b64)?;
        keys.push(ScannedKey { key_type: crate::vault::friendly_type(&algo), line: format!("{algo} {b64}"), algo, fingerprint });
    }
    Ok(mk(ProbeStatus::Unknown, keys))
}

// ---------- trusting ----------

fn default_known_hosts() -> Result<PathBuf, String> {
    Ok(crate::vault::ssh_dir()?.join("known_hosts"))
}

/// Appends the keys to known_hosts (creates the folder if missing). Never rewrites what is there;
/// if it was already there (another pane got there first) it does not duplicate.
pub fn trust(host: &str, port: u16, lines: &[String], known_hosts: Option<&Path>) -> Result<(), String> {
    let host = normalize_host(host)?;
    let text = format_known_hosts(&known_hosts_pattern(&host, port), lines)?;
    let path = match known_hosts {
        Some(p) => p.to_path_buf(),
        None => default_known_hosts()?,
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    }
    if path.exists() && is_known(&host, port, Some(&path)).unwrap_or(false) {
        return Ok(());
    }
    // If the file does not end with a line break, the first one goes in front so it does not stick to the last entry.
    let lead = match std::fs::read(&path) {
        Ok(b) if !b.is_empty() && *b.last().unwrap() != b'\n' => "\n",
        _ => "",
    };
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("Cannot write {}: {e}. Check that the .ssh folder is writable.", path.display()))?;
    f.write_all(format!("{lead}{text}").as_bytes())
        .and_then(|_| f.flush())
        .map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

// ---------- encrypted backup: a saved host's keys to another PC ----------

/// At most this many keys of one host travel (one per type is what ssh-keyscan gives; a few more for rotations).
pub const MAX_KEYS_PER_HOST: usize = 8;

/// `ssh-keygen -F` output -> the `algo base64` of each key line. Comments and marker lines (`@revoked`, `@cert-authority`)
/// never count: a revoked key must not come back as a trusted one, and a CA line is not a host key.
pub fn parse_found(out: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for line in out.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
            continue;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 3 || !is_key_algo(f[1]) || !is_b64(f[2]) {
            continue;
        }
        let k = format!("{} {}", f[1], f[2]);
        if !keys.contains(&k) {
            keys.push(k);
        }
        if keys.len() >= MAX_KEYS_PER_HOST {
            break;
        }
    }
    keys
}

/// Where a host's keys are, as this PC's ssh sees it: the real name and port. None when ssh can't say, or when its keys are
/// not where Orchestra reads and writes them (a `HostKeyAlias`, another known_hosts file).
pub fn key_place(host: &str, port: Option<u16>, user: Option<&str>, proxy_jump: Option<&str>) -> Option<(String, u16)> {
    let r = resolve(host, port, user, proxy_jump).ok()?;
    (r.checked && !r.alias && !r.custom_files).then_some((r.host, r.port))
}

/// The keys known_hosts has for that place (`ssh-keygen -F`, hashed files too). `known_hosts`: another file (tests only).
pub fn known_keys(host: &str, port: u16, known_hosts: Option<&Path>) -> Vec<String> {
    let mut c = Command::new("ssh-keygen");
    c.arg("-F").arg(known_hosts_pattern(host, port));
    if let Some(f) = known_hosts {
        c.arg("-f").arg(f);
    }
    match run(c, None, 10) {
        Ok(r) if r.code == Some(0) && !r.timed_out => parse_found(&r.stdout),
        _ => vec![],
    }
}

/// SHA256 fingerprint of an `algo base64` key, computed here (no process): what the import screen shows.
pub fn line_fingerprint(line: &str) -> Option<String> {
    use base64::Engine as _;
    use sha2::{Digest, Sha256};
    let (_, b64) = valid_pub_line(line).ok()?;
    let raw = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    Some(format!("SHA256:{}", base64::engine::general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(&raw))))
}

// ---------- commands ----------

#[tauri::command]
pub async fn hostkey_probe(host: String, port: Option<u16>, user: Option<String>, proxy_jump: Option<String>) -> Result<HostKeyProbe, String> {
    tauri::async_runtime::spawn_blocking(move || probe(&host, port, user.as_deref(), proxy_jump.as_deref(), None))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn hostkey_trust(host: String, port: u16, lines: Vec<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || trust(&host, port, &lines, None))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    const ED: &str = "AAAAC3NzaC1lZDI1NTE5AAAAICJy3qGYqCp4bYB37rkEwXEAUblilFvFT/OoUF69RCDZ";

    #[test]
    fn parses_keyscan_output() {
        let out = format!(
            "# 10.0.0.5:22 SSH-2.0-OpenSSH_9.6\n\n10.0.0.5 ssh-ed25519 {ED}\n# other\n10.0.0.5 ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTY=\n10.0.0.5 ssh-rsa AAAAB3NzaC1yc2E=\n10.0.0.5 ssh-rsa AAAAB3NzaC1yc2EOTRA\n"
        );
        let k = parse_keyscan(&out);
        let algos: Vec<&str> = k.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(algos, ["ssh-ed25519", "ecdsa-sha2-nistp256", "ssh-rsa"], "no repeated type, in order");
        assert_eq!(k[0].1, ED);
        assert_eq!(k[2].1, "AAAAB3NzaC1yc2E=", "keeps the first of each type");
    }

    #[test]
    fn keyscan_ignores_garbage() {
        assert!(parse_keyscan("").is_empty());
        assert!(parse_keyscan("# only comments\n   \n#x").is_empty());
        assert!(parse_keyscan("host ssh-ed25519\nhost foo AAAA\nhost ssh-ed25519 not*base64").is_empty());
        // Line with an IPv6 host and with brackets.
        let k = parse_keyscan(&format!("[::1]:2222 ssh-ed25519 {ED}\r\n"));
        assert_eq!(k.len(), 1);
    }

    #[test]
    fn fingerprint_line() {
        assert_eq!(
            parse_fingerprint("256 SHA256:QdmizYy61MB96NGyVJthrCS+ez63ogtKD+yCvF/Dbl8 jon@pc (ED25519)").as_deref(),
            Some("SHA256:QdmizYy61MB96NGyVJthrCS+ez63ogtKD+yCvF/Dbl8")
        );
        assert_eq!(parse_fingerprint("256 MD5:aa:bb x (ED25519)"), None);
        assert_eq!(parse_fingerprint(""), None);
        assert_eq!(parse_fingerprint("(stdin) is not a public key file."), None);
    }

    #[test]
    fn host_names() {
        assert_eq!(normalize_host("  Example.COM. ").unwrap(), "example.com");
        assert_eq!(normalize_host("[::1]").unwrap(), "::1");
        assert_eq!(normalize_host("2001:DB8::1").unwrap(), "2001:db8::1");
        for bad in ["", "-oProxyCommand=x", "a b", "a;b", "a/b", "$(x)", "..."] {
            assert!(normalize_host(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn known_hosts_name_by_port() {
        assert_eq!(known_hosts_pattern("srv.example.com", 22), "srv.example.com");
        assert_eq!(known_hosts_pattern("srv.example.com", 2222), "[srv.example.com]:2222");
        assert_eq!(known_hosts_pattern("::1", 22), "::1");
        assert_eq!(known_hosts_pattern("::1", 2222), "[::1]:2222");
        assert_eq!(known_hosts_pattern("127.0.0.1", 2222), "[127.0.0.1]:2222");
    }

    #[test]
    fn formats_lines_and_refuses_when_empty() {
        let l = vec![format!("ssh-ed25519 {ED}"), "ssh-rsa AAAAB3NzaC1yc2E=".to_string()];
        assert_eq!(
            format_known_hosts("[h]:2222", &l).unwrap(),
            format!("[h]:2222 ssh-ed25519 {ED}\n[h]:2222 ssh-rsa AAAAB3NzaC1yc2E=\n")
        );
        assert!(format_known_hosts("h", &[]).is_err(), "empty input: nothing is written");
        assert!(format_known_hosts("", &l).is_err());
        assert!(format_known_hosts("h h2", &l).is_err(), "name with a space");
        assert!(format_known_hosts("*", &l).is_err(), "wildcard: it would trust every host");
        // A line with a line break or with another host inside is rejected.
        assert!(format_known_hosts("h", &[format!("ssh-ed25519 {ED}\nevil ssh-ed25519 {ED}")]).is_err());
        assert!(format_known_hosts("h", &[format!("evil ssh-ed25519 {ED}")]).is_err());
        assert!(format_known_hosts("h", &["ssh-ed25519".to_string()]).is_err());
    }

    fn tmp(tag: &str) -> PathBuf {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("orch-hk-{tag}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn found_lines_never_bring_a_revoked_key_or_a_ca() {
        let out = format!(
            "# Host srv found: line 3\n|1|salt=|hash= ssh-ed25519 {ED}\n@revoked srv ssh-rsa AAAAB3NzaC1yc2E=\n@revoked ssh-rsa AAAAB3NzaC1yc2E=\n@cert-authority *.x ssh-ed25519 {ED}2\nsrv ssh-ed25519 {ED}\nsrv foo AAAA\n"
        );
        assert_eq!(parse_found(&out), vec![format!("ssh-ed25519 {ED}")], "hashed line taken once; marker lines and junk never");
        let many: String = (0..20).map(|i| format!("srv ssh-ed25519 AAAA{i}\n")).collect();
        assert_eq!(parse_found(&many).len(), MAX_KEYS_PER_HOST);
        assert_eq!(line_fingerprint(&format!("ssh-ed25519 {ED}")).as_deref(), Some("SHA256:QdmizYy61MB96NGyVJthrCS+ez63ogtKD+yCvF/Dbl8"));
        assert_eq!(line_fingerprint("@revoked ssh-ed25519 AAAA"), None);
    }

    #[test]
    fn only_the_usual_known_hosts_files_count() {
        assert!(usual_known_files("~/.ssh/known_hosts ~/.ssh/known_hosts2"));
        assert!(usual_known_files("C:\\Users\\me\\.ssh\\known_hosts C:\\Users\\me\\.ssh\\known_hosts2"));
        // What Windows OpenSSH (System32) prints, mixed separators included.
        assert!(usual_known_files(r"C:\Users\me/.ssh/known_hosts C:\Users\me/.ssh/known_hosts2"));
        assert!(!usual_known_files("~/.ssh/known_hosts /tmp/other_known_hosts"));
        assert!(!usual_known_files("/dev/null"));
    }

    #[test]
    fn known_keys_reads_a_known_hosts_file() {
        let d = tmp("known");
        let kh = d.join("known_hosts");
        std::fs::write(&kh, format!("other ssh-ed25519 {ED}\n[srv.example.com]:2222 ssh-ed25519 {ED}\n@revoked srv.example.com ssh-ed25519 {ED}\n")).unwrap();
        assert_eq!(known_keys("srv.example.com", 2222, Some(&kh)), vec![format!("ssh-ed25519 {ED}")]);
        assert!(known_keys("srv.example.com", 22, Some(&kh)).is_empty(), "port 22 is another place; the revoked line is never a key");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn trust_creates_the_folder_and_only_appends() {
        let d = tmp("trust");
        let kh = d.join("new").join(".ssh").join("known_hosts");
        let l = vec![format!("ssh-ed25519 {ED}")];
        trust("Example.com.", 22, &l, Some(&kh)).unwrap();
        assert_eq!(std::fs::read_to_string(&kh).unwrap(), format!("example.com ssh-ed25519 {ED}\n"));
        // Another host, another port: appended; what was there stays intact.
        trust("10.0.0.5", 2222, &l, Some(&kh)).unwrap();
        assert_eq!(
            std::fs::read_to_string(&kh).unwrap(),
            format!("example.com ssh-ed25519 {ED}\n[10.0.0.5]:2222 ssh-ed25519 {ED}\n")
        );
        // Already known: no duplicate.
        trust("10.0.0.5", 2222, &l, Some(&kh)).unwrap();
        assert_eq!(std::fs::read_to_string(&kh).unwrap().lines().count(), 2);
        // Empty input: refused and the file is not touched.
        let before = std::fs::read(&kh).unwrap();
        assert!(trust("10.0.0.9", 22, &[], Some(&kh)).is_err());
        assert_eq!(std::fs::read(&kh).unwrap(), before);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn trust_does_not_glue_the_line_to_an_entry_without_a_final_newline() {
        let d = tmp("nl");
        let kh = d.join("known_hosts");
        std::fs::write(&kh, format!("old ssh-ed25519 {ED}")).unwrap(); // no final \n
        trust("new.example", 22, &[format!("ssh-ed25519 {ED}")], Some(&kh)).unwrap();
        let t = std::fs::read_to_string(&kh).unwrap();
        assert_eq!(t, format!("old ssh-ed25519 {ED}\nnew.example ssh-ed25519 {ED}\n"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn trust_with_an_impossible_folder_gives_a_clear_error() {
        let d = tmp("ro");
        // A "folder" that is actually a file: neither creating the folder nor writing is possible.
        let blocker = d.join("ssh");
        std::fs::write(&blocker, "x").unwrap();
        let kh = blocker.join("known_hosts");
        let e = trust("h.example", 22, &[format!("ssh-ed25519 {ED}")], Some(&kh)).unwrap_err();
        assert!(e.contains("Cannot"), "{e}");
        assert!(!e.contains(ED), "the error does not dump key data");
        // Read-only file: a write error (on Windows and Unix).
        let kh2 = d.join("known_hosts");
        std::fs::write(&kh2, "").unwrap();
        let mut perm = std::fs::metadata(&kh2).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&kh2, perm.clone()).unwrap();
        let e = trust("h.example", 22, &[format!("ssh-ed25519 {ED}")], Some(&kh2)).unwrap_err();
        assert!(e.contains("Cannot write"), "{e}");
        #[allow(clippy::permissions_set_readonly_false)]
        {
            perm.set_readonly(false);
            let _ = std::fs::set_permissions(&kh2, perm);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn fingerprint_of_a_real_key_with_ssh_keygen() {
        // Key generated right here; the fingerprint must match `ssh-keygen -lf file.pub`.
        let d = tmp("fp");
        let k = d.join("k");
        let o = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "t", "-f"]).arg(&k).output().unwrap();
        assert!(o.status.success());
        let pubtxt = std::fs::read_to_string(d.join("k.pub")).unwrap();
        let f: Vec<&str> = pubtxt.split_whitespace().collect();
        let ours = fingerprint_of(f[0], f[1]).unwrap();
        let o = Command::new("ssh-keygen").arg("-lf").arg(d.join("k.pub")).output().unwrap();
        let theirs = parse_fingerprint(&String::from_utf8_lossy(&o.stdout)).unwrap();
        assert_eq!(ours, theirs);
        assert!(ours.starts_with("SHA256:"));
        // Garbage -> error, not a made-up fingerprint.
        assert!(fingerprint_of("ssh-ed25519", "AAAAnope").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn is_known_tells_ports_and_case_apart() {
        let d = tmp("known");
        let k = d.join("k");
        let o = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "t", "-f"]).arg(&k).output().unwrap();
        assert!(o.status.success());
        let pubtxt = std::fs::read_to_string(d.join("k.pub")).unwrap();
        let f: Vec<&str> = pubtxt.split_whitespace().collect();
        let line = vec![format!("{} {}", f[0], f[1])];
        let kh = d.join("known_hosts");
        // No file yet: unknown, no error.
        assert!(!is_known("srv.example.com", 22, Some(&kh)).unwrap());
        trust("srv.example.com", 2222, &line, Some(&kh)).unwrap();
        trust("::1", 22, &line, Some(&kh)).unwrap();
        trust("2001:db8::7", 2200, &line, Some(&kh)).unwrap();
        assert!(is_known("srv.example.com", 2222, Some(&kh)).unwrap());
        assert!(!is_known("srv.example.com", 22, Some(&kh)).unwrap(), "the entry is for another port");
        assert!(!is_known("srv.example.com", 2223, Some(&kh)).unwrap());
        assert!(is_known("::1", 22, Some(&kh)).unwrap());
        assert!(!is_known("::1", 2222, Some(&kh)).unwrap());
        assert!(is_known("2001:db8::7", 2200, Some(&kh)).unwrap());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn probe_with_a_jump_does_not_scan_and_a_known_host_does_not_ask() {
        let d = tmp("probe");
        let kh = d.join("known_hosts");
        // Unknown + ProxyJump: "jump" notice, without touching the network or the file.
        let p = probe("Intranet.Example.", Some(22), None, Some("user@bastion"), Some(&kh)).unwrap();
        assert_eq!(p.status, ProbeStatus::Jump);
        assert!(p.keys.is_empty());
        assert_eq!(p.host, "intranet.example");
        assert!(!kh.exists());
        // Known + ProxyJump: it can connect (the key is already there).
        std::fs::write(&kh, format!("intranet.example ssh-ed25519 {ED}\n")).unwrap();
        let p = probe("Intranet.Example.", Some(22), None, Some("user@bastion"), Some(&kh)).unwrap();
        assert_eq!(p.status, ProbeStatus::Known);
        // Name that looks like an option: rejected before running anything.
        assert!(probe("-oProxyCommand=calc", None, None, None, Some(&kh)).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_ssh_retry_only_when_there_was_a_banner_and_no_key() {
        // Windows OpenSSH 9.5: banner visible and then "choose_kex: unsupported KEX method".
        let err = "# 10.0.0.5:22 SSH-2.0-OpenSSH_10.2p1\nchoose_kex: unsupported KEX method sntrup761x25519-sha512@openssh.com\n";
        assert!(keyscan_needs_ssh_fallback("", err));
        assert!(keyscan_needs_ssh_fallback("# 10.0.0.5:22 SSH-2.0-OpenSSH_9.6\n", ""));
        // No banner (no network, refused, DNS): no retry.
        assert!(!keyscan_needs_ssh_fallback("", "getaddrinfo 10.0.0.5: Name or service not known\n"));
        assert!(!keyscan_needs_ssh_fallback("", ""));
        // With keys there is no need.
        assert!(!keyscan_needs_ssh_fallback(&format!("# x SSH-2.0\n10.0.0.5 ssh-ed25519 {ED}\n"), ""));
    }

    #[test]
    fn the_ssh_retry_to_a_closed_port_does_not_make_up_keys() {
        let keys = scan_via_ssh("127.0.0.1", 1).unwrap();
        assert!(keys.is_empty(), "{keys:?}");
    }

    #[test]
    fn keyscan_to_a_closed_port_gives_a_clear_error() {
        // Loopback port 1: connection refused at once, no network.
        let e = scan("127.0.0.1", 1).unwrap_err();
        assert!(e.contains("Could not read the host key of 127.0.0.1:1"), "{e}");
    }
}

/// End-to-end tests against a real sshd (temporary, in WSL). All `#[ignore]`.
/// Environment: `ORCHESTRA_E2E_HK=port:user:password` and `ORCHESTRA_E2E_HK_DIR=folder` with
/// `pubs/*.pub` (the server's CURRENT public keys). known_hosts ALWAYS temporary
/// (`UserKnownHostsFile=`): the real ~/.ssh is never touched. Order: a, c1, (change the server
/// key), b, c2:
///   `cargo test --bin orchestra hostkey::e2e -- --ignored --test-threads=1 <name>`
#[cfg(test)]
mod e2e {
    use super::*;
    use crate::pty::{spawn, Sink, SpawnSpec};
    use crate::vault::{askpass_env_with, delete, set};
    use std::collections::{BTreeSet, HashMap};
    use std::sync::{mpsc, Arc};

    struct Collect(parking_lot::Mutex<Vec<u8>>);
    impl Sink for Collect {
        fn data(&self, b: Vec<u8>) -> bool {
            self.0.lock().extend(b);
            true
        }
    }

    fn cfg() -> (u16, String, String, PathBuf) {
        let c = std::env::var("ORCHESTRA_E2E_HK").expect("missing ORCHESTRA_E2E_HK=port:user:password");
        let mut it = c.splitn(3, ':');
        let port = it.next().unwrap().parse().unwrap();
        let (user, pw) = (it.next().unwrap().to_string(), it.next().unwrap().to_string());
        let dir = PathBuf::from(std::env::var("ORCHESTRA_E2E_HK_DIR").expect("missing ORCHESTRA_E2E_HK_DIR"));
        (port, user, pw, dir)
    }

    /// The real exe (the test one cannot act as askpass).
    fn bin() -> PathBuf {
        // Searched upwards from the test exe: up to Rust 1.99 it lived in target/debug/deps; since 1.100, deeper
        // (target/debug/build/orchestra/<hash>/…). The real exe is still in target/debug.
        let me = std::env::current_exe().unwrap();
        let p = me.ancestors().skip(1).map(|d| d.join("orchestra.exe")).find(|p| p.is_file());
        p.unwrap_or_else(|| panic!("orchestra.exe missing above {me:?}: run the full `cargo test` (it builds the real exe)"))
    }

    /// What `sshArgs()` generates for a host with a saved password, with `StrictHostKeyChecking=<strict>`,
    /// inside a real ConPTY and with the Orchestra exe as SSH_ASKPASS. Returns (code, output).
    fn run_ssh(strict: &str, known: &Path, tag: &str) -> (i32, String) {
        let (port, user, pw, _) = cfg();
        let key = format!("test:e2e-hk-{tag}-{}:password", std::process::id());
        set(&key, &pw).unwrap();
        let env: HashMap<String, String> = askpass_env_with(&bin(), &key).into_iter().collect();
        let args: Vec<String> = [
            "-oLogLevel=INFO", "-o", "ServerAliveInterval=30", "-o", "ServerAliveCountMax=4", "-p", &port.to_string(),
            "-o", "NumberOfPasswordPrompts=1", "-o", &format!("StrictHostKeyChecking={strict}"),
            "-o", &format!("UserKnownHostsFile={}", known.display()),
            "-t", &format!("{user}@127.0.0.1"), "echo LOGIN_OK_$(id -un)",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let (tx, rx) = mpsc::channel();
        let s = spawn(
            SpawnSpec { id: format!("e2e-hk-{tag}"), program: "ssh".into(), args, cwd: None, env, cols: 120, rows: 30, remote_claude: None },
            Box::new(move |_id, code| {
                let _ = tx.send(code);
            }),
        )
        .unwrap();
        let sink = Arc::new(Collect(parking_lot::Mutex::new(vec![])));
        s.attach(sink.clone());
        let t0 = Instant::now();
        let mut answered = 0;
        let code = loop {
            let seen = String::from_utf8_lossy(&sink.0.lock()).matches("[6n").count();
            while answered < seen {
                let _ = s.write(b"\x1b[1;1R"); // ConPTY asks for the cursor position
                answered += 1;
            }
            if t0.elapsed() > Duration::from_secs(40) {
                s.kill();
                let _ = delete(&key);
                panic!("ssh did not finish in 40 s; output: {:?}", String::from_utf8_lossy(&sink.0.lock()));
            }
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(c) => break c,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(e) => panic!("{e}"),
            }
        };
        std::thread::sleep(Duration::from_millis(300));
        let _ = delete(&key);
        let out = String::from_utf8_lossy(&sink.0.lock()).into_owned();
        assert!(!out.contains(&pw), "the password showed up on screen");
        (code, out)
    }

    /// SHA256 fingerprints of the server's public keys (`ssh-keygen -lf` over its .pub files).
    fn server_fingerprints(dir: &Path) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        for e in std::fs::read_dir(dir.join("pubs")).unwrap() {
            let p = e.unwrap().path();
            if p.extension().map(|x| x == "pub").unwrap_or(false) {
                let o = Command::new("ssh-keygen").arg("-lf").arg(&p).output().unwrap();
                set.insert(parse_fingerprint(&String::from_utf8_lossy(&o.stdout)).expect("fingerprint of the .pub"));
            }
        }
        assert!(set.len() >= 2, "the pubs folder must hold several server keys");
        set
    }

    fn fresh(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        let _ = std::fs::remove_file(&p);
        p
    }

    /// (a) confirm + unknown host: the keyscan fingerprints are the server's; without trusting, ssh with
    /// `yes` refuses and writes nothing; after "Trust and connect" it logs in with the askpass password.
    #[test]
    #[ignore]
    fn e2e_a_confirm_unknown_fingerprints_match_and_after_trusting_connects() {
        let (port, user, _pw, dir) = cfg();
        let known = fresh(&dir, "known_a");
        let p = probe("127.0.0.1", Some(port), Some(&user), None, Some(&known)).unwrap();
        assert_eq!(p.status, ProbeStatus::Unknown);
        assert_eq!(p.pattern, format!("[127.0.0.1]:{port}"));
        let got: BTreeSet<String> = p.keys.iter().map(|k| k.fingerprint.clone()).collect();
        let want = server_fingerprints(&dir);
        println!("keyscan: {got:?}\nservidor: {want:?}");
        assert_eq!(got, want, "the scanned fingerprints are not the server's");
        assert!(p.keys.len() >= 2, "several server keys");
        assert!(!known.exists(), "probe does not write known_hosts");

        // Fail closed: without trusting, `yes` refuses and learns nothing.
        let (code, out) = run_ssh("yes", &known, "a-untrusted");
        println!("--- untrusted ---\n{out}");
        assert_ne!(code, 0);
        assert!(out.contains("Host key verification failed"), "{out}");
        assert!(!out.contains("LOGIN_OK_"));
        assert!(!known.exists(), "ssh with yes must not write known_hosts");

        // Trust and connect.
        let lines: Vec<String> = p.keys.iter().map(|k| k.line.clone()).collect();
        trust(&p.host, p.port, &lines, Some(&known)).unwrap();
        assert!(is_known("127.0.0.1", port, Some(&known)).unwrap());
        assert_eq!(probe("127.0.0.1", Some(port), Some(&user), None, Some(&known)).unwrap().status, ProbeStatus::Known);
        let (code, out) = run_ssh("yes", &known, "a-trusted");
        println!("--- after trusting ---\n{out}");
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("LOGIN_OK_") && out.contains(&user), "{out}");
        assert!(!out.to_lowercase().contains("password:"), "ssh asked for the password in the terminal");
        assert!(!out.contains("yes/no"), "ssh asked about the fingerprint in the terminal");
    }

    /// (b) after changing the server key, `yes` refuses (key changed), without auto-accepting;
    /// known_hosts stays intact. The probe says "known" (ssh-keygen -F finds it): it connects with
    /// `yes` and it is ssh that warns about the change.
    #[test]
    #[ignore]
    fn e2e_b_changed_key_is_rejected() {
        let (port, user, _pw, dir) = cfg();
        let known = dir.join("known_a");
        let before = std::fs::read(&known).expect("run test (a) first");
        assert_eq!(probe("127.0.0.1", Some(port), Some(&user), None, Some(&known)).unwrap().status, ProbeStatus::Known);
        let (code, out) = run_ssh("yes", &known, "b");
        println!("--- changed key (yes) ---\n{out}");
        assert_ne!(code, 0);
        assert!(out.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"), "{out}");
        assert!(!out.contains("LOGIN_OK_"));
        assert_eq!(std::fs::read(&known).unwrap(), before, "known_hosts is not rewritten");
    }

    /// (c1) accept-new: the first time it logs in without asking and learns the key.
    #[test]
    #[ignore]
    fn e2e_c1_accept_new_first_connection() {
        let (port, _user, _pw, dir) = cfg();
        let known = fresh(&dir, "known_c");
        let (code, out) = run_ssh("accept-new", &known, "c1");
        println!("--- accept-new, primera vez ---\n{out}");
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("LOGIN_OK_"), "{out}");
        assert!(is_known("127.0.0.1", port, Some(&known)).unwrap(), "it must have learned the key");
    }

    /// (c2) accept-new with the key already changed: ssh rejects it all the same.
    #[test]
    #[ignore]
    fn e2e_c2_accept_new_changed_key_is_rejected() {
        let (_port, _user, _pw, dir) = cfg();
        let known = dir.join("known_c");
        let before = std::fs::read(&known).expect("run test (c1) first");
        let (code, out) = run_ssh("accept-new", &known, "c2");
        println!("--- accept-new, changed key ---\n{out}");
        assert_ne!(code, 0);
        assert!(out.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"), "{out}");
        assert!(!out.contains("LOGIN_OK_"));
        assert_eq!(std::fs::read(&known).unwrap(), before);
    }
}
