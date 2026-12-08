//! Codex, opencode and Antigravity accounts (create the folder, detect, and know whether there's a session).
//!
//! What is read and what isn't (see docs/SECURITY.md): NO provider's credentials file nor the OS credential store is EVER
//! opened. The session state comes from the provider's own commands, run with that account's environment
//! (`codex login status`, `opencode auth list --format json`, `agy usage --json`); of their output only a verdict is kept
//! (`signedIn` / `notSignedIn` / `unknown`) and, at most, the method (ChatGPT / API key) or a count. The output
//! text is discarded; it is neither logged nor returned. From `agy usage --json` the quota bars are also kept, after an
//! allowlist (group, window, remaining fraction and reset time).
//!
//! Where it writes: only in NEW account folders (`~/.codex-<x>`, `~/.opencode-<x>`, `~/.antigravity-<x>`), never in
//! `~/.codex`, `~/.config/opencode`, `~/.local/share/opencode`, `~/.gemini` or `~/.claude*`.
//!
//! Antigravity (`agy`): a separate account = `USERPROFILE=<folder>` + `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` in the agy
//! process (the session goes to `<folder>\.gemini\antigravity-cli\...` and not to the shared credential store). `HOME` stays at the
//! user's real folder (git, bash and Git for Windows' ssh still see it). The «Default» one carries no variable (credential store).

use serde::Serialize;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::agent_kinds::{self, AgentKind};

#[cfg(test)]
mod tests;

// kinds: what used to be constants here (folder prefixes, program names, the line written into a new Codex folder, status
// commands and their timeouts) now comes from the agent descriptors (src/lib/agentkinds.json, crate::agent_kinds).

/// agy variable that stores the session in a file under ITS USERPROFILE instead of the Windows Credential Manager.
pub(crate) const AGY_FILE_TOKEN_ENV: &str = "AGY_CLI_FORCE_FILE_TOKEN_STORAGE";
/// Cap on how much of a status command's output is read.
const OUTPUT_CAP: u64 = 64 * 1024;

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(Into::into)
}

// ---------- detection ----------

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDetect {
    pub codex_installed: bool,
    /// `~/.codex` if it exists (candidate for «Default Codex»).
    pub codex_dir: Option<String>,
    pub opencode_installed: bool,
    /// `~/.local/share/opencode` if it exists.
    pub opencode_dir: Option<String>,
    pub antigravity_installed: bool,
    /// Absolute path of `agy.exe` (PATH or `%LOCALAPPDATA%\agy\bin\agy.exe`): used by the pane and the status command.
    pub antigravity_exe: Option<String>,
    /// `~/.gemini` if `~/.gemini/antigravity-cli` exists (candidate for «Default Antigravity», the credential-store one).
    pub antigravity_dir: Option<String>,
    /// Each `~/.antigravity-<name>` that has `.gemini/antigravity-cli` (an account folder agy has signed in to), sorted.
    pub antigravity_dirs: Vec<String>,
    /// kinds: the same facts for EVERY agent kind of the descriptors, by id (the fields above stay for the agents that
    /// had them). The UI offers an experimental agent only when `installed` says its program was found.
    pub kinds: BTreeMap<String, KindDetect>,
}

/// What was found of one agent kind on this machine. Existence only: nothing inside the folders is read.
#[derive(Debug, Clone, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KindDetect {
    /// Its program is on PATH (or in its per-user install folder, for the kinds that have one).
    pub installed: bool,
    /// Absolute path of that program.
    pub exe: Option<String>,
    /// Its usual folder, if it exists (candidate for the «Default» account).
    pub dir: Option<String>,
    /// Its own account folders found on disk (only for the kinds whose descriptor says how to recognise one), sorted.
    pub dirs: Vec<String>,
}

/// Is there any `<name>` (with any of the extensions) in any folder of `path`?
pub(crate) fn on_path(path: Option<&OsStr>, names: &[&str]) -> bool {
    let Some(path) = path else { return false };
    std::env::split_paths(path).any(|d| names.iter().any(|n| d.join(n).is_file()))
}

/// The program of a kind: first the PATH (folder by folder, names in the order of the descriptor), otherwise its per-user
/// install under `%LOCALAPPDATA%` if the descriptor names one.
pub(crate) fn kind_exe_in(kind: &AgentKind, path: Option<&OsStr>, local_app_data: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = path {
        let found = std::env::split_paths(path).find_map(|d| kind.detect.exes.iter().map(|n| d.join(n)).find(|p| p.is_file()));
        if found.is_some() {
            return found;
        }
    }
    let rel = kind.detect.local_app_data.as_ref()?;
    local_app_data.map(|l| rel.iter().fold(l.to_path_buf(), |p, s| p.join(s))).filter(|p| p.is_file())
}

/// Is the program of the kind `id` in some folder of `path`?
pub(crate) fn kind_on_path(id: &str, path: Option<&OsStr>) -> bool {
    agent_kinds::get(id).is_some_and(|k| kind_exe_in(k, path, None).is_some())
}

/// `agy.exe`: first the PATH, otherwise the per-user install (`%LOCALAPPDATA%\agy\bin\agy.exe`).
pub(crate) fn agy_exe_in(path: Option<&OsStr>, local_app_data: Option<&Path>) -> Option<PathBuf> {
    kind_exe_in(agent_kinds::get("antigravity")?, path, local_app_data)
}

pub(crate) fn agy_exe() -> Option<PathBuf> {
    let lad = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    agy_exe_in(std::env::var_os("PATH").as_deref(), lad.as_deref())
}

/// Own account folders of a kind under `home` (`~/<prefix><name>` with the descriptor's marker inside; existence only,
/// no token is read). Empty for the kinds without a marker: their folders are only the ones the user added.
pub(crate) fn own_account_dirs(kind: &AgentKind, home: &Path) -> Vec<String> {
    let Some(marker) = kind.account.own_dir_marker.as_ref() else { return Vec::new() };
    let prefix = kind.account.dir_prefix.as_str();
    let Ok(rd) = std::fs::read_dir(home) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.len() > prefix.len() && n.starts_with(prefix)) && p.join(marker).is_dir())
        .collect();
    dirs.sort();
    dirs.into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

/// `~/.antigravity-<name>` folders with `.gemini/antigravity-cli` inside (existence only; no token is read).
#[cfg(test)] // kinds: the detection goes through `detect_kind`; kept for the snapshot of what it listed before
pub(crate) fn agy_account_dirs(home: &Path) -> Vec<String> {
    agent_kinds::get("antigravity").map(|k| own_account_dirs(k, home)).unwrap_or_default()
}

/// One kind on this machine: program, usual folder (with its marker, when the descriptor asks for one) and own folders.
fn detect_kind(kind: &AgentKind, home: Option<&Path>, path: Option<&OsStr>, local_app_data: Option<&Path>) -> KindDetect {
    let exe = kind_exe_in(kind, path, local_app_data);
    let dir = home.and_then(|h| {
        let marked = kind.account.default_dir_marker.as_ref().is_none_or(|m| h.join(m).is_dir());
        Some(kind.default_dir(h)).filter(|d| marked && d.is_dir())
    });
    KindDetect {
        installed: exe.is_some(),
        exe: exe.map(|p| p.to_string_lossy().into_owned()),
        dir: dir.map(|p| p.to_string_lossy().into_owned()),
        dirs: home.map(|h| own_account_dirs(kind, h)).unwrap_or_default(),
    }
}

pub(crate) fn detect_in(home: Option<&Path>, path: Option<&OsStr>, local_app_data: Option<&Path>) -> ProviderDetect {
    let kinds: BTreeMap<String, KindDetect> =
        agent_kinds::all().iter().map(|k| (k.id.clone(), detect_kind(k, home, path, local_app_data))).collect();
    let of = |id: &str| kinds.get(id).cloned().unwrap_or_default();
    let (codex, opencode, agy) = (of("codex"), of("opencode"), of("antigravity"));
    ProviderDetect {
        codex_installed: codex.installed,
        codex_dir: codex.dir,
        opencode_installed: opencode.installed,
        opencode_dir: opencode.dir,
        antigravity_installed: agy.installed,
        antigravity_exe: agy.exe,
        antigravity_dir: agy.dir,
        antigravity_dirs: agy.dirs,
        kinds,
    }
}

#[tauri::command]
pub fn provider_detect() -> ProviderDetect {
    let lad = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    detect_in(home().as_deref(), std::env::var_os("PATH").as_deref(), lad.as_deref())
}

// ---------- account folders ----------

fn norm(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// The descriptor of a provider whose accounts this module manages (Claude's go through accounts.rs: unknown here).
fn provider_kind(provider: &str) -> Result<&'static AgentKind, String> {
    agent_kinds::get(provider).filter(|k| k.provider_managed()).ok_or_else(|| "Unknown provider".to_string())
}

/// Acceptable account folder: absolute path without `..`, direct child of `home` and with the provider prefix
/// (`.codex-x` / `.opencode-x` / `.antigravity-x`, only letters, digits, `.`, `_` and `-`). The UI builds the name; it is re-checked here.
pub(crate) fn valid_account_dir(provider: &str, dir: &str, home: &Path) -> Result<PathBuf, String> {
    let kind = provider_kind(provider)?;
    if !kind.account.own_folders {
        // Its documentation does not say that a second folder also separates the sign-in: only the usual one is used.
        return Err("This agent only has its usual folder".into());
    }
    let prefix = kind.account.dir_prefix.as_str();
    let p = PathBuf::from(dir);
    if !p.is_absolute() {
        return Err("The folder must be an absolute path".into());
    }
    if p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return Err("The folder path must not contain . or ..".into());
    }
    if p.parent().map(norm) != Some(norm(home)) {
        return Err("The folder must be directly inside your user folder".into());
    }
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let rest = name.strip_prefix(prefix).unwrap_or("");
    if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) {
        return Err(format!("The folder name must look like {prefix}name"));
    }
    Ok(p)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderPrepared {
    pub created: bool,
    pub wrote_config: bool,
}

/// Creates a new account's folder with what its descriptor lists under `account.prepare`:
/// - codex: if the folder was new or empty and has no `config.toml`, creates it with `cli_auth_credentials_store = "file"`
///   (the session lives in that folder and not in the shared Windows Credential Manager). If it already had content,
///   nothing is touched.
/// - opencode: creates `data/` and `state/` (that account's XDG_DATA_HOME / XDG_STATE_HOME).
/// - antigravity: only the folder (agy creates its `.gemini\` inside when signing in). No junctions or links inside.
pub(crate) fn prepare_in(provider: &str, dir: &str, home: &Path) -> Result<ProviderPrepared, String> {
    let kind = provider_kind(provider)?;
    let p = valid_account_dir(provider, dir, home)?;
    let existed = p.exists();
    let empty = !existed || std::fs::read_dir(&p).map(|mut d| d.next().is_none()).unwrap_or(false);
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
    let mut wrote_config = false;
    for file in &kind.account.prepare.files {
        let cfg = p.join(&file.name);
        if empty && !cfg.exists() {
            std::fs::write(&cfg, &file.content).map_err(|e| e.to_string())?;
            wrote_config = true;
        }
    }
    for sub in &kind.account.prepare.dirs {
        std::fs::create_dir_all(p.join(sub)).map_err(|e| e.to_string())?;
    }
    Ok(ProviderPrepared { created: !existed, wrote_config })
}

#[tauri::command]
pub fn provider_prepare(provider: String, dir: String) -> Result<ProviderPrepared, String> {
    let home = home().ok_or("No user folder")?;
    prepare_in(&provider, &dir, &home)
}

// ---------- session state ----------

/// Session verdict. Never carries text from the provider's output.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    /// "signedIn" | "notSignedIn" | "unknown"
    pub status: &'static str,
    /// Codex: "chatgpt" | "apikey" | "other"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<&'static str>,
    /// opencode: number of integrations with a session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    /// Antigravity: quota bars from `agy usage --json` (allowlist; see `parse_agy_usage`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buckets: Option<Vec<AgyBucket>>,
}

impl ProviderStatus {
    fn new(status: &'static str) -> Self {
        Self { status, method: None, count: None, buckets: None }
    }
}

/// An Antigravity quota bar. Only these fields come out of agy's JSON.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgyBucket {
    /// Group name («Gemini Models», «Claude and GPT models»), sanitized and capped.
    pub group: String,
    /// "5h" | "weekly"
    pub window: &'static str,
    /// 0..=1
    pub remaining: f64,
    /// Reset in Unix seconds; 0 = no window (agy gives 1970-01-01 if there's no usage).
    pub resets_at: i64,
}

/// At most this many bars per account (2 groups × 5 h / weekly today).
const MAX_AGY_BUCKETS: usize = 8;

/// Unix seconds of an RFC 3339 date in UTC or with an offset (`2026-12-13T02:05:42Z`, `...42.5+01:00`). `None` if it isn't one.
pub(crate) fn rfc3339_secs(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || b.len() > 40 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let t = s.get(r)?;
        if t.bytes().all(|c| c.is_ascii_digit()) { t.parse().ok() } else { None }
    };
    let (y, mo, d, h, mi, se) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let mut i = 19;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
    }
    let off = match b.get(i)? {
        b'Z' | b'z' if i + 1 == b.len() => 0,
        c @ (b'+' | b'-') if i + 6 == b.len() && b[i + 3] == b':' => {
            let v = num(i + 1..i + 3)? * 3600 + num(i + 4..i + 6)? * 60;
            if *c == b'+' { v } else { -v }
        }
        _ => return None,
    };
    // Days since 1970-01-01 (Howard Hinnant's algorithm, proleptic Gregorian calendar).
    let (yy, mm) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + se - off)
}

/// Group name fit for display: only ASCII letters/digits, space and `-._+/&`, max. 40 characters.
fn clean_group(s: &str) -> Option<String> {
    let t: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '.' | '_' | '+' | '/' | '&'))
        .take(40)
        .collect();
    let t = t.trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// `agy usage --json` (stdout + stderr together, as `run_capture` returns them).
/// - Without a session agy writes text: `Error: Please sign in to view account usage…` -> `notSignedIn`.
/// - With a session: `{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":..,"buckets":[..]}]}}}` -> `signedIn`
///   with the bars (allowlist: group, 5h/weekly window, remaining_fraction, reset_time). Other fields are ignored.
/// - Another `status`, JSON without that shape, or garbage -> `unknown`. The exit code doesn't decide.
pub(crate) fn parse_agy_usage(text: &str) -> ProviderStatus {
    let low = text.to_lowercase();
    let signin = low.contains("please sign in");
    let json = match (text.find('{'), text.rfind('}')) {
        (Some(a), Some(b)) if b > a => serde_json::from_str::<serde_json::Value>(&text[a..=b]).ok(),
        _ => None,
    };
    let Some(v) = json.filter(|v| v.get("status").and_then(|s| s.as_str()) == Some("SUCCESS")) else {
        return ProviderStatus::new(if signin { "notSignedIn" } else { "unknown" });
    };
    let Some(groups) = v.pointer("/command/data/groups").and_then(|g| g.as_array()) else {
        return ProviderStatus::new("unknown");
    };
    let mut out = Vec::new();
    'g: for g in groups {
        let Some(group) = g.get("name").and_then(|n| n.as_str()).and_then(clean_group) else { continue };
        for b in g.get("buckets").and_then(|b| b.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
            let window = match b.get("window").and_then(|w| w.as_str()) {
                Some("5h") => "5h",
                Some("weekly") => "weekly",
                _ => continue,
            };
            let Some(rem) = b.get("remaining_fraction").and_then(|r| r.as_f64()).filter(|r| r.is_finite()) else { continue };
            let resets_at = b.get("reset_time").and_then(|r| r.as_str()).and_then(rfc3339_secs).unwrap_or(0).max(0);
            out.push(AgyBucket { group: group.clone(), window, remaining: rem.clamp(0.0, 1.0), resets_at });
            if out.len() >= MAX_AGY_BUCKETS {
                break 'g;
            }
        }
    }
    let mut s = ProviderStatus::new("signedIn");
    s.buckets = Some(out);
    s
}

/// `codex login status`: «Not logged in» (exit 1) o «Logged in using ChatGPT» / «... an API key ...» (exit 0).
pub(crate) fn parse_codex_status(exit_ok: bool, text: &str) -> ProviderStatus {
    let low = text.to_lowercase();
    if low.contains("not logged in") {
        return ProviderStatus::new("notSignedIn");
    }
    if exit_ok && low.trim_start().starts_with("logged in") {
        let mut s = ProviderStatus::new("signedIn");
        s.method = Some(if low.contains("chatgpt") {
            "chatgpt"
        } else if low.contains("api key") {
            "apikey"
        } else {
            "other"
        });
        return s;
    }
    ProviderStatus::new("unknown")
}

/// `opencode auth list --format json`: `[]` without a session; a list with items = there is a session (only counted).
/// Without JSON, the «No authenticated integrations» notice also counts as «no session».
pub(crate) fn parse_opencode_list(exit_ok: bool, text: &str) -> ProviderStatus {
    if !exit_ok {
        return ProviderStatus::new("unknown");
    }
    let t = text.trim();
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(t) {
        if let Some(a) = v.as_array() {
            let mut s = ProviderStatus::new(if a.is_empty() { "notSignedIn" } else { "signedIn" });
            s.count = Some(a.len());
            return s;
        }
        return ProviderStatus::new("unknown");
    }
    if t.to_lowercase().contains("no authenticated integrations") {
        let mut s = ProviderStatus::new("notSignedIn");
        s.count = Some(0);
        return s;
    }
    ProviderStatus::new("unknown")
}

/// Runs a command (via `cmd /C`, so npm's `.cmd` files are found too) with a time and output cap.
/// Returns (exited successfully, stdout+stderr) or `None` if it didn't start or timed out (the child's tree is killed).
pub(crate) fn run_capture(
    program: &str,
    args: &[&str],
    env: &[(String, String)],
    timeout: Duration,
) -> Option<(bool, String)> {
    run_capture_env(program, args, env, &[], timeout)
}

/// Like `run_capture`, but first removes the variables in `remove` from the inherited environment.
pub(crate) fn run_capture_env(
    program: &str,
    args: &[&str],
    env: &[(String, String)],
    remove: &[String],
    timeout: Duration,
) -> Option<(bool, String)> {
    let mut cmd = Command::new("cmd");
    cmd.arg("/C").arg(program).args(args);
    run_command(cmd, env, remove, timeout)
}

/// Runs an `.exe` directly (without `cmd /C`: agy's absolute path may contain spaces).
pub(crate) fn run_capture_exe(
    exe: &Path,
    args: &[&str],
    env: &[(String, String)],
    remove: &[String],
    timeout: Duration,
) -> Option<(bool, String)> {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    run_command(cmd, env, remove, timeout)
}

fn run_command(mut cmd: Command, env: &[(String, String)], remove: &[String], timeout: Duration) -> Option<(bool, String)> {
    for k in remove {
        cmd.env_remove(k);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().ok()?;
    let reader = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = (&mut r).take(OUTPUT_CAP).read_to_end(&mut buf);
                // The rest is drained and discarded (otherwise a very chatty child blocks with the pipe full).
                let _ = std::io::copy(&mut r, &mut std::io::sink());
            }
            buf
        })
    };
    let out = reader(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = reader(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                kill_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let mut text = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&err.join().unwrap_or_default()));
    Some((status.success(), text))
}

/// Kills the tree of a process we started (the `cmd` of `run_capture` and its child).
fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    let _ = pid;
}

/// Environment and arguments of an account's status command (the same environment its pane will use).
pub(crate) fn status_command(
    provider: &str,
    dir: &str,
    is_default: bool,
    home: &Path,
) -> Result<(&'static str, Vec<&'static str>, Vec<(String, String)>), String> {
    // Only the kinds launched as `command [args]` with a status command in their descriptor (codex: `login status`
    // with CODEX_HOME; opencode: `auth list --format json` with its XDG folders). agy has its own route (`agy_status_with`).
    let kind = agent_kinds::get(provider).filter(|k| k.launch.adapter == "plain");
    let Some((kind, status)) = kind.and_then(|k| Some((k, k.session_status.as_ref()?))) else {
        return Err("Unknown provider".into());
    };
    let mut args: Vec<&'static str> = status.args.iter().map(String::as_str).collect();
    let mut env = Vec::new();
    if !is_default {
        let p = valid_account_dir(provider, dir, home)?;
        env = agent_kinds::env_of(&kind.account.env, &p);
        // opencode's `--standalone` = private server: without it, opencode v2 talks to the shared service and ignores the folder.
        args.extend(kind.launch.isolated_args.iter().map(String::as_str));
    }
    Ok((kind.launch.command.as_str(), args, env))
}

/// agy environment for an account folder (`None` = the «Default»: no variable, session in the credential store).
/// `HOME` always goes explicitly to the real folder: agy (Go) only looks at USERPROFILE, and what it launches (git, bash) stays at home.
pub(crate) fn agy_env(account_dir: Option<&Path>, home: &Path) -> Vec<(String, String)> {
    match account_dir {
        None => Vec::new(),
        Some(d) => vec![
            ("USERPROFILE".to_string(), d.to_string_lossy().into_owned()),
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            (AGY_FILE_TOKEN_ENV.to_string(), "1".to_string()),
        ],
    }
}

// kinds: the agy adapter keeps its own constants (the Second Opinion add-on uses them too); a test of agent_kinds pins
// them to the Antigravity descriptor (`sessionStatus`, `env`, `processEnv`), so the two cannot drift apart.
pub(crate) const AGY_USAGE_ARGS: [&str; 2] = ["usage", "--json"];
pub(crate) const AGY_TIMEOUT: Duration = Duration::from_secs(20);

/// `agy usage --json` with a folder's environment (or the Default's). It spends no quota and opens no credentials: agy
/// itself reads its own session. For the Default, the file variable is removed from the inherited environment (in case Orchestra had it).
pub(crate) fn agy_status_with(exe: &Path, account_dir: Option<&Path>, home: &Path) -> ProviderStatus {
    let env = agy_env(account_dir, home);
    let remove = if account_dir.is_none() { vec![AGY_FILE_TOKEN_ENV.to_string()] } else { Vec::new() };
    match run_capture_exe(exe, &AGY_USAGE_ARGS, &env, &remove, AGY_TIMEOUT) {
        Some((_, text)) => parse_agy_usage(&text),
        None => ProviderStatus::new("unknown"),
    }
}

pub(crate) fn check_status(provider: &str, dir: &str, is_default: bool, home: &Path) -> Result<ProviderStatus, String> {
    let kind = agent_kinds::get(provider);
    if kind.is_some_and(|k| k.launch.adapter == "agy") {
        let acc = if is_default { None } else { Some(valid_account_dir(provider, dir, home)?) };
        let Some(exe) = agy_exe() else { return Ok(ProviderStatus::new("unknown")) };
        return Ok(agy_status_with(&exe, acc.as_deref(), home));
    }
    let (prog, args, env) = status_command(provider, dir, is_default, home)?;
    // `status_command` only answers for a kind with a status command: the descriptor says how long to wait and who reads it.
    let Some(status) = kind.and_then(|k| k.session_status.as_ref()) else { return Err("Unknown provider".into()) };
    let Some((ok, text)) = run_capture(prog, &args, &env, Duration::from_secs(status.timeout_secs)) else {
        return Ok(ProviderStatus::new("unknown"));
    };
    Ok(match status.parser.as_str() {
        "codex-login-status" => parse_codex_status(ok, &text),
        "opencode-auth-list" => parse_opencode_list(ok, &text),
        _ => ProviderStatus::new("unknown"),
    })
}

#[tauri::command]
pub async fn provider_status(provider: String, dir: String, is_default: bool) -> Result<ProviderStatus, String> {
    let home = home().ok_or("No user folder")?;
    tauri::async_runtime::spawn_blocking(move || check_status(&provider, &dir, is_default, &home))
        .await
        .map_err(|e| e.to_string())?
}
