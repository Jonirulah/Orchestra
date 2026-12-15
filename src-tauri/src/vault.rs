//! Secrets vault (Windows Credential Manager) and SSH key manager.
//!
//! Security rules:
//! - No command returns a secret to the UI: only write, ask whether it exists, and delete.
//! - A secret only leaves the vault through `run_askpass` (stdout to the `ssh` that asked for it), the opt-in encrypted
//!   backup (`encbackup.rs`), which encrypts the allowlisted entries into a file it writes itself, or, for an account token
//!   (`claude-token:<id>`, opt-in remote Claude), through `pty::send_token`: typed into that pane's own PTY after the
//!   server's handshake marker, for the remote `claude` (see `remote_launch.rs`). The askpass never answers with a token,
//!   and the encrypted backup carries one only with its own export opt-in (encrypted, `encbackup.rs`).
//! - Environment variables of local processes carry the key's NAME, never the value.
//! - None of this writes secrets to logs or error messages.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

/// Credential Manager service of this instance: exactly `dev.orchestra.app` for the normal one, `dev.orchestra.app-<name>`
/// for a separate instance (instance.rs), so a QA copy never reads or writes the real secrets.
pub fn service() -> String {
    crate::instance::current().vault_service()
}
/// Variable with the name of the vault key the askpass must return.
pub const ENV_KEY: &str = "ORCHESTRA_ASKPASS_KEY";
/// Marker that identifies our exe acting as askpass (ssh invokes it with just the prompt).
pub const ENV_MODE: &str = "ORCHESTRA_ASKPASS_MODE";

const MAX_SECRET_CHARS: usize = 1000; // a Windows credential blob accepts 2560 bytes (UTF-16)

// ---------- vault ----------

fn valid_key(key: &str) -> Result<(), String> {
    let ok = !key.is_empty()
        && key.len() <= 160
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '.' | '_' | '-' | '@'));
    if ok {
        Ok(())
    } else {
        Err("Invalid secret name".into())
    }
}

fn entry(key: &str) -> Result<keyring::Entry, String> {
    valid_key(key)?;
    keyring::Entry::new(&service(), key).map_err(|e| format!("Credential store unavailable: {e}"))
}

pub fn set(key: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err("The secret is empty".into());
    }
    if value.chars().count() > MAX_SECRET_CHARS {
        return Err("The secret is too long".into());
    }
    entry(key)?
        .set_password(value)
        .map_err(|e| format!("Could not save to Windows Credential Manager: {e}"))
}

/// Only for the askpass, the remote Claude handshake (`pty::send_token`) and tests: the UI has no command that calls this.
pub(crate) fn get(key: &str) -> Option<String> {
    entry(key).ok()?.get_password().ok()
}

/// What a read of a vault entry says about it: there, explicitly not there, or unknown (Credential Manager could not be read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Present,
    Missing,
    Unavailable,
}

/// Only `NoEntry` means "missing". An entry that is there but can't be decoded (or matches twice) is `Present`: it exists, and
/// removing the account deletes it. Every other error (locked or unreachable Credential Manager, a platform failure) is
/// `Unavailable`: the caller must not take it for a deleted entry (ACC-06: a transient error used to make startup drop an
/// account's token flag for good).
pub fn presence_of<T>(r: Result<T, keyring::Error>) -> Presence {
    match r {
        Ok(_) | Err(keyring::Error::BadEncoding(_)) | Err(keyring::Error::Ambiguous(_)) => Presence::Present,
        Err(keyring::Error::NoEntry) => Presence::Missing,
        Err(_) => Presence::Unavailable,
    }
}

pub fn presence(key: &str) -> Presence {
    match entry(key) {
        Ok(e) => presence_of(e.get_password()),
        Err(_) => Presence::Unavailable,
    }
}

pub fn exists(key: &str) -> bool {
    presence(key) == Presence::Present
}

pub fn delete(key: &str) -> Result<(), String> {
    match entry(key)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("Could not delete from Windows Credential Manager: {e}")),
    }
}

#[tauri::command]
pub fn secret_set(key: String, value: String) -> Result<(), String> {
    if crate::remote_launch::names_token_entry(&key) {
        if !crate::remote_launch::is_token_key(&key) {
            return Err("Invalid secret name".into());
        }
        // Only something shaped like a `claude setup-token` token: it is later typed into a remote shell.
        crate::remote_launch::validate_token(value.trim())?;
        return set(&key, value.trim());
    }
    set(&key, &value)
}

/// `Ok(true)` / `Ok(false)` only when Credential Manager answered; an error when it could not be read (the UI keeps what it
/// knew and checks again later).
#[tauri::command]
pub fn secret_exists(key: String) -> Result<bool, String> {
    if valid_key(&key).is_err() {
        return Ok(false);
    }
    match presence(&key) {
        Presence::Present => Ok(true),
        Presence::Missing => Ok(false),
        Presence::Unavailable => Err("Windows Credential Manager could not be read".into()),
    }
}

#[tauri::command]
pub fn secret_delete(key: String) -> Result<(), String> {
    delete(&key)
}

/// Copies a secret from one key to another without going through the UI. Never an account token, in either direction: copied
/// into `host:<id>:password` the askpass would hand it to a server as a password.
#[tauri::command]
pub fn secret_copy(from: String, to: String) -> Result<(), String> {
    if crate::remote_launch::names_token_entry(&from) || crate::remote_launch::names_token_entry(&to) {
        return Err("Account tokens can't be copied".into());
    }
    valid_key(&to)?;
    let v = get(&from).ok_or("There is no saved secret to copy")?;
    set(&to, &v)
}

// ---------- askpass ----------

/// Should the askpass answer this prompt with the secret of `key`? It only answers what matches
/// the secret type: never a fingerprint «yes/no» nor 2-factor codes.
pub fn prompt_matches(prompt: &str, key: &str) -> bool {
    // An account token is never an ssh password, whatever its name ends with.
    if crate::remote_launch::names_token_entry(key) {
        return false;
    }
    let p = prompt.to_ascii_lowercase();
    if p.contains("yes/no") || p.contains("fingerprint") || p.contains("[y/n]") {
        return false;
    }
    if key.ends_with(":password") {
        p.is_empty() || p.contains("password")
    } else if key.ends_with(":passphrase") {
        // A keyboard-interactive prompt (`(user@host) …`, OpenSSH 8.5+) is the SERVER's text: a server that imitates ssh's
        // "Enter passphrase for key" must not receive the key's passphrase.
        !is_server_prompt(prompt) && (p.is_empty() || p.contains("passphrase"))
    } else {
        false
    }
}

/// `(user@host) …`: how OpenSSH 8.5+ marks a keyboard-interactive prompt, whose text comes from the server.
pub fn is_server_prompt(prompt: &str) -> bool {
    prompt.starts_with('(') && prompt.find(") ").is_some_and(|i| prompt[1..i].contains('@') && !prompt[1..i].contains(' '))
}

/// Is this an ssh invocation using our exe as SSH_ASKPASS? With the marker variable set, ANY argument list is one: a prompt
/// the spawn layer split in two (server text with quotes) must never fall through and start the app.
pub fn is_askpass_invocation(args: &[String]) -> bool {
    is_askpass_args(args, std::env::var_os(ENV_MODE).is_some_and(|v| v == "1"))
}

/// `is_askpass_invocation` with the marker variable given (testable without touching the process environment).
pub fn is_askpass_args(args: &[String], marker: bool) -> bool {
    args.get(1).map(String::as_str) == Some("--askpass") || (args.len() >= 2 && marker)
}

/// Askpass body: prints the secret on stdout and returns the exit code.
/// No window, no logging. Code 1 if there's no key, no secret, or the prompt doesn't match.
pub fn run_askpass(args: &[String]) -> i32 {
    let from = if args.get(1).map(String::as_str) == Some("--askpass") { 2 } else { 1 };
    let prompt = args.get(from..).map(|a| a.join(" ")).unwrap_or_default();
    let prompt = prompt.as_str();
    // A user-started background call (sshprompt.rs): the broker decides, over this call's own loopback channel.
    let channel = std::env::var(crate::sshprompt::ENV_CHANNEL).ok().zip(std::env::var(crate::sshprompt::ENV_TICKET).ok());
    if let Some((ch, t)) = &channel {
        let mode = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
        match crate::sshprompt::ask_broker(ch, t, prompt, &mode) {
            crate::sshprompt::HelperReply::Vault => {} // below, exactly as without a channel
            crate::sshprompt::HelperReply::Text(v) => return print_answer(&v),
            // The broker already stopped this ssh: nothing reaches the server.
            crate::sshprompt::HelperReply::No => return 1,
            // No decision (Orchestra gone, channel full, garbled reply): exiting now would make ssh send an EMPTY password.
            crate::sshprompt::HelperReply::Lost => return crate::sshprompt::stall(),
        }
    }
    let answer = std::env::var(ENV_KEY).ok().filter(|k| prompt_matches(prompt, k)).and_then(|k| get(&k));
    match answer {
        Some(secret) => print_answer(&zeroize::Zeroizing::new(secret)),
        // With a channel, the broker said the vault has it: a credential deleted in between must not become an empty password.
        None if channel.is_some() => crate::sshprompt::stall(),
        None => 1,
    }
}

/// Prints an answer for ssh (one line) and returns the exit code.
fn print_answer(v: &str) -> i32 {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    if out.write_all(v.as_bytes()).and_then(|_| out.write_all(b"\n")).and_then(|_| out.flush()).is_err() {
        return 1;
    }
    0
}

/// Environment variables so a child `ssh`/`ssh-keygen` uses this exe as askpass.
pub fn askpass_env(key: &str) -> Vec<(String, String)> {
    let exe = std::env::current_exe().unwrap_or_default();
    askpass_env_with(&exe, key)
}

/// Same, with an explicit exe (unit tests don't run inside the real exe).
pub fn askpass_env_with(exe: &Path, key: &str) -> Vec<(String, String)> {
    let exe = exe.to_string_lossy().into_owned();
    vec![
        ("SSH_ASKPASS".into(), exe),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
        (ENV_MODE.into(), "1".into()),
        (ENV_KEY.into(), key.into()),
    ]
}

// ---------- SSH key manager ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SshKeyInfo {
    /// Base file name (without `.pub`).
    pub name: String,
    pub pub_path: String,
    pub private_path: Option<String>,
    pub has_private: bool,
    pub key_type: String,
    pub bits: Option<u32>,
    pub fingerprint: String,
    pub comment: String,
    /// PUBLIC key (can be copied and shown safely).
    pub public_key: String,
    /// Is there a passphrase stored in the vault for this key?
    pub has_saved_passphrase: bool,
}

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(Into::into)
}

pub(crate) fn ssh_dir() -> Result<PathBuf, String> {
    home().map(|h| h.join(".ssh")).ok_or_else(|| "Cannot locate the user folder".to_string())
}

/// Key file name: letters, digits, `.`, `_` and `-`; no paths.
pub fn valid_key_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && !name.ends_with(".pub")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err("Key name: only letters, numbers, . _ - (max 64), not starting with a dot".into())
    }
}

#[cfg(windows)]
fn quiet(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
}
#[cfg(not(windows))]
fn quiet(cmd: &mut Command) -> &mut Command {
    cmd
}

pub(crate) fn friendly_type(t: &str) -> String {
    match t {
        "ssh-ed25519" => "ED25519".into(),
        "ssh-rsa" => "RSA".into(),
        "ssh-dss" => "DSA".into(),
        s if s.starts_with("ecdsa-sha2-") => "ECDSA".into(),
        s if s.starts_with("sk-ssh-ed25519") => "ED25519-SK".into(),
        s if s.starts_with("sk-ecdsa") => "ECDSA-SK".into(),
        s => s.to_string(),
    }
}

/// Output of `ssh-keygen -lf`: «256 SHA256:abc... comment (ED25519)».
fn parse_lf(line: &str) -> (Option<u32>, String) {
    let mut it = line.split_whitespace();
    let bits = it.next().and_then(|b| b.parse().ok());
    let fp = it.next().unwrap_or("").to_string();
    (bits, fp)
}

fn describe(pub_path: &Path, dir: &Path) -> Option<SshKeyInfo> {
    let file = pub_path.file_name()?.to_str()?;
    let name = file.strip_suffix(".pub")?.to_string();
    let text = std::fs::read_to_string(pub_path).ok()?;
    let line = text.lines().find(|l| !l.trim().is_empty())?.trim().to_string();
    let mut f = line.splitn(3, char::is_whitespace);
    let ktype = f.next().unwrap_or("").to_string();
    let _blob = f.next()?;
    let comment = f.next().unwrap_or("").trim().to_string();
    let priv_path = dir.join(&name);
    let has_private = priv_path.is_file();
    let mut c = Command::new("ssh-keygen");
    c.arg("-l").arg("-f").arg(pub_path);
    quiet(&mut c);
    let (bits, fingerprint) = match c.output() {
        Ok(o) if o.status.success() => parse_lf(String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("")),
        _ => (None, String::new()),
    };
    let has_saved_passphrase = valid_key_name(&name).is_ok() && exists(&format!("key:{name}:passphrase"));
    Some(SshKeyInfo {
        name,
        pub_path: pub_path.to_string_lossy().into_owned(),
        private_path: has_private.then(|| priv_path.to_string_lossy().into_owned()),
        has_private,
        key_type: friendly_type(&ktype),
        bits,
        fingerprint,
        comment,
        public_key: line,
        has_saved_passphrase,
    })
}

/// Lists the `*.pub` keys of a folder (never reads the private files, only checks that they exist).
pub fn list_in(dir: &Path) -> Vec<SshKeyInfo> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut v: Vec<SshKeyInfo> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "pub") && p.is_file())
        .filter_map(|p| describe(&p, dir))
        .collect();
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v
}

/// Generates an ed25519 key in `dir`. Overwrites nothing. The passphrase does NOT go on the command
/// line: it is stored in a temporary vault entry and `ssh-keygen` asks for it via
/// SSH_ASKPASS (this same exe), so it doesn't show up in the process list.
pub fn generate_in(dir: &Path, name: &str, comment: &str, passphrase: Option<&str>) -> Result<SshKeyInfo, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    generate_with(&exe, dir, name, comment, passphrase)
}

pub fn generate_with(
    askpass_exe: &Path,
    dir: &Path,
    name: &str,
    comment: &str,
    passphrase: Option<&str>,
) -> Result<SshKeyInfo, String> {
    valid_key_name(name)?;
    if comment.len() > 120 || comment.chars().any(|c| c.is_control()) {
        return Err("Comment: max 120 characters, no control characters".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create the key folder: {e}"))?;
    let priv_path = dir.join(name);
    let pub_path = dir.join(format!("{name}.pub"));
    if priv_path.exists() || pub_path.exists() {
        return Err(format!("A key named «{name}» already exists; pick another name"));
    }
    let pass = passphrase.filter(|p| !p.is_empty());
    let mut cmd = Command::new("ssh-keygen");
    cmd.args(["-q", "-t", "ed25519", "-C", comment, "-f"]).arg(&priv_path);
    let tmp_key = pass.map(|_| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("tmp:keygen-{}-{nanos}:passphrase", std::process::id())
    });
    match (&tmp_key, pass) {
        (Some(k), Some(p)) => {
            set(k, p)?;
            for (a, b) in askpass_env_with(askpass_exe, k) {
                cmd.env(a, b);
            }
            // ssh-keygen's askpass is used because there is no terminal: null stdin.
            cmd.stdin(std::process::Stdio::null());
        }
        _ => {
            cmd.args(["-N", ""]);
        }
    }
    quiet(&mut cmd);
    let out = cmd.output();
    if let Some(k) = &tmp_key {
        let _ = delete(k);
    }
    let out = out.map_err(|e| format!("Could not run ssh-keygen: {e}"))?;
    if !out.status.success() || !pub_path.is_file() {
        let _ = std::fs::remove_file(&priv_path);
        let _ = std::fs::remove_file(&pub_path);
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ssh-keygen failed: {}", err.lines().next().unwrap_or("unknown error")));
    }
    describe(&pub_path, dir).ok_or_else(|| "The key was created but could not be read".to_string())
}

#[tauri::command]
pub async fn ssh_keys_list() -> Result<Vec<SshKeyInfo>, String> {
    let dir = ssh_dir()?;
    tauri::async_runtime::spawn_blocking(move || list_in(&dir))
        .await
        .map_err(|e| e.to_string())
}

/// `save_passphrase`: stores the passphrase in the vault as `key:<name>:passphrase`.
#[tauri::command]
pub async fn ssh_keygen(
    name: String,
    comment: String,
    passphrase: Option<String>,
    save_passphrase: bool,
) -> Result<SshKeyInfo, String> {
    let dir = ssh_dir()?;
    tauri::async_runtime::spawn_blocking(move || {
        let info = generate_in(&dir, &name, &comment, passphrase.as_deref())?;
        if save_passphrase {
            if let Some(p) = passphrase.as_deref().filter(|p| !p.is_empty()) {
                set(&format!("key:{name}:passphrase"), p)?;
            }
        }
        describe(Path::new(&info.pub_path), &dir).ok_or_else(|| "Could not read the new key".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Opens Explorer with the key selected (no shell).
#[tauri::command]
pub fn ssh_key_reveal(name: String) -> Result<(), String> {
    valid_key_name(&name)?;
    let dir = ssh_dir()?;
    let pub_path = dir.join(format!("{name}.pub"));
    let target = if pub_path.is_file() { pub_path } else { dir.join(&name) };
    if !target.exists() {
        return Err("That key file does not exist".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The name is already validated (no quotes or separators); the path is under ~/.ssh.
        let arg = format!("/select,\"{}\"", target.to_string_lossy());
        Command::new("explorer.exe").raw_arg(arg).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open").arg(dir).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Deletes the stored passphrase of a manager key.
#[tauri::command]
pub fn ssh_key_forget_passphrase(name: String) -> Result<(), String> {
    valid_key_name(&name)?;
    delete(&format!("key:{name}:passphrase"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> String {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        format!("test:vault-{tag}-{}-{n}:password", std::process::id())
    }

    /// Credential Manager entries a test made, removed when it ends, also when an assertion fails (failed runs used to
    /// leave `test:vault-*` entries in the user's Credential Manager).
    struct Cleanup(Vec<String>);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            for k in &self.0 {
                let _ = delete(k);
            }
        }
    }

    /// The tests that use the real Credential Manager run one at a time: run in parallel they failed now and then.
    static CRED: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn only_no_entry_counts_as_missing() {
        assert_eq!(presence_of::<String>(Ok("x".into())), Presence::Present);
        assert_eq!(presence_of::<String>(Err(keyring::Error::NoEntry)), Presence::Missing);
        // Anything else is not "missing": the flag must survive a locked or unreachable Credential Manager.
        assert_eq!(presence_of::<String>(Err(keyring::Error::NoStorageAccess(Box::new(std::io::Error::other("locked"))))), Presence::Unavailable);
        assert_eq!(presence_of::<String>(Err(keyring::Error::PlatformFailure(Box::new(std::io::Error::other("rpc"))))), Presence::Unavailable);
        // There, but unreadable as text: it exists (its account's removal deletes it).
        assert_eq!(presence_of::<String>(Err(keyring::Error::BadEncoding(vec![0xff]))), Presence::Present);
        assert_eq!(presence_of::<String>(Err(keyring::Error::Ambiguous(vec![]))), Presence::Present);
    }

    #[test]
    fn round_trip_in_the_credential_manager() {
        let _one = CRED.lock().unwrap_or_else(|e| e.into_inner());
        let k = scratch("rt");
        let _cleanup = Cleanup(vec![k.clone()]);
        assert!(!exists(&k));
        set(&k, "p@ss wörd ñ 123").unwrap();
        assert!(exists(&k));
        assert_eq!(get(&k).as_deref(), Some("p@ss wörd ñ 123"));
        set(&k, "other").unwrap(); // overwrite
        assert_eq!(get(&k).as_deref(), Some("other"));
        delete(&k).unwrap();
        assert!(!exists(&k));
        delete(&k).unwrap(); // deleting twice doesn't fail
    }

    #[test]
    fn rejects_bad_names_and_values() {
        assert!(set("", "x").is_err());
        assert!(set("a b", "x").is_err());
        assert!(set("../x", "x").is_err());
        assert!(set("test:empty", "").is_err());
        assert!(set("test:long", &"x".repeat(MAX_SECRET_CHARS + 1)).is_err());
        assert_eq!(secret_exists("with space".into()), Ok(false));
    }

    #[test]
    fn copy_secret() {
        let _one = CRED.lock().unwrap_or_else(|e| e.into_inner());
        let a = scratch("ca");
        let b = scratch("cb");
        let _cleanup = Cleanup(vec![a.clone(), b.clone()]);
        set(&a, "value").unwrap();
        secret_copy(a.clone(), b.clone()).unwrap();
        assert_eq!(get(&b).as_deref(), Some("value"));
        delete(&a).unwrap();
        delete(&b).unwrap();
        assert!(secret_copy(a, b).is_err());
    }

    #[test]
    fn account_tokens_are_never_copied_never_askpass_answers_and_only_token_shaped() {
        // Copy, in either direction: refused before touching the store.
        assert!(secret_copy("claude-token:acc-1".into(), "host:h1:password".into()).is_err());
        assert!(secret_copy("host:h1:password".into(), "claude-token:acc-1".into()).is_err());
        // Credential Manager names are case-insensitive: another spelling is the same entry.
        assert!(secret_copy("Claude-Token:acc-1".into(), "host:h1:password".into()).is_err());
        assert!(secret_copy("CLAUDE-TOKEN:acc-1".into(), "host:h1:password".into()).is_err());
        assert!(!prompt_matches("dev@host's password:", "Claude-Token:x:password"));
        assert!(secret_set("Claude-Token:acc-test-never".into(), "hunter2".into()).is_err());
        // The askpass never types a token, even for a name crafted to end like a password entry.
        for p in ["", "dev@host's password:", "Enter passphrase for key:"] {
            assert!(!prompt_matches(p, "claude-token:acc-1"));
            assert!(!prompt_matches(p, "claude-token:x:password"));
        }
        // Saving: only a valid name and a token-shaped value (refused before the store, so no entry is created).
        assert!(secret_set("claude-token:a b".into(), "sk-ant-oat01-0123456789abcdef".into()).is_err());
        assert!(secret_set("claude-token:acc-test-never".into(), "hunter2".into()).is_err());
        assert!(secret_set("claude-token:acc-test-never".into(), "sk-ant-api03-0123456789abcdef".into()).is_err());
        assert!(secret_set("claude-token:acc-test-never".into(), "sk-ant-oat01-a b\nc0123456789".into()).is_err());
        assert!(!exists("claude-token:acc-test-never"));
    }

    #[test]
    fn a_token_round_trips_trimmed() {
        let _one = CRED.lock().unwrap_or_else(|e| e.into_inner());
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let k = format!("claude-token:test-{}-{n}", std::process::id());
        let _cleanup = Cleanup(vec![k.clone()]);
        secret_set(k.clone(), "  sk-ant-oat01-DUMMYnotREAL_0123456789\n".into()).unwrap();
        assert_eq!(get(&k).as_deref(), Some("sk-ant-oat01-DUMMYnotREAL_0123456789"));
    }

    #[test]
    fn the_askpass_only_answers_its_own_prompts() {
        let pw = "host:h1:password";
        let pp = "host:h1:passphrase";
        assert!(prompt_matches("user@10.0.0.1's password: ", pw));
        assert!(prompt_matches("Password:", pw));
        assert!(!prompt_matches("Enter passphrase for key 'x': ", pw));
        assert!(prompt_matches("Enter passphrase for key 'x': ", pp));
        assert!(prompt_matches("Enter same passphrase again: ", pp));
        assert!(!prompt_matches("user@h's password: ", pp));
        // Fingerprint and 2FA questions never receive the secret.
        assert!(!prompt_matches("Are you sure you want to continue connecting (yes/no/[fingerprint])? ", pw));
        assert!(!prompt_matches("Verification code: ", pw));
        assert!(!prompt_matches("password", "key:x:other"));
    }

    #[test]
    fn detects_the_askpass_invocation() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(is_askpass_invocation(&a(&["orchestra", "--askpass"])));
        assert!(is_askpass_invocation(&a(&["orchestra", "--askpass", "pw: "])));
        assert!(!is_askpass_invocation(&a(&["orchestra"])));
    }

    #[test]
    fn key_names() {
        for ok in ["id_ed25519", "work-2025", "a.b_c"] {
            assert!(valid_key_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", ".x", "a/b", "a\\b", "a b", "x.pub", "..", "a:b", &"x".repeat(65)] {
            assert!(valid_key_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_ssh_keygen_lf() {
        let (b, f) = parse_lf("256 SHA256:AbC/123+x me@pc (ED25519)");
        assert_eq!(b, Some(256));
        assert_eq!(f, "SHA256:AbC/123+x");
        assert_eq!(friendly_type("ssh-rsa"), "RSA");
        assert_eq!(friendly_type("ecdsa-sha2-nistp256"), "ECDSA");
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("orch-keys-{tag}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The real exe (the test one can't act as askpass). `cargo test` builds it because of tests/.
    fn bin() -> PathBuf {
        // Searched upwards from the test exe: up to Rust 1.99 it lived in target/debug/deps; since 1.100, deeper
        // (target/debug/build/orchestra/<hash>/…). The real exe is still in target/debug.
        let me = std::env::current_exe().unwrap();
        let p = me.ancestors().skip(1).map(|d| d.join("orchestra.exe")).find(|p| p.is_file());
        p.unwrap_or_else(|| panic!("orchestra.exe missing above {me:?}: run the full `cargo test` (it builds the real exe)"))
    }

    #[test]
    fn generates_and_lists_keys_in_a_temp_folder() {
        let d = tmp_dir("gen");
        // Without a passphrase.
        let k = generate_with(&bin(), &d, "test_a", "orchestra-test", None).unwrap();
        assert_eq!(k.name, "test_a");
        assert_eq!(k.key_type, "ED25519");
        assert_eq!(k.bits, Some(256));
        assert!(k.fingerprint.starts_with("SHA256:"), "{}", k.fingerprint);
        assert_eq!(k.comment, "orchestra-test");
        assert!(k.has_private);
        assert!(k.public_key.starts_with("ssh-ed25519 "));
        // Doesn't overwrite.
        let e = generate_with(&bin(), &d, "test_a", "x", None).unwrap_err();
        assert!(e.contains("already exists"), "{e}");
        // Dangerous names.
        assert!(generate_with(&bin(), &d, "../outside", "x", None).is_err());
        assert!(!d.parent().unwrap().join("outside").exists());
        // With a passphrase: the private key is encrypted (it can't be read without the passphrase).
        let k2 = generate_with(&bin(), &d, "test_b", "with-pass", Some("s3cr3t-pass")).unwrap();
        assert_eq!(k2.comment, "with-pass");
        let priv_b = d.join("test_b");
        let bad = Command::new("ssh-keygen").args(["-y", "-P", "wrong", "-f"]).arg(&priv_b).output().unwrap();
        assert!(!bad.status.success(), "the key is not encrypted");
        let good = Command::new("ssh-keygen").args(["-y", "-P", "s3cr3t-pass", "-f"]).arg(&priv_b).output().unwrap();
        assert!(good.status.success(), "doesn't open with the right passphrase: {}", String::from_utf8_lossy(&good.stderr));
        // Listing: sorted and with both pairs; a .pub without a private key is flagged.
        std::fs::remove_file(d.join("test_a")).unwrap();
        let l = list_in(&d);
        assert_eq!(l.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["test_a", "test_b"]);
        assert!(!l[0].has_private && l[0].private_path.is_none());
        assert!(l[1].has_private);
        // A corrupt .pub is ignored.
        std::fs::write(d.join("broken.pub"), "garbage").unwrap();
        assert_eq!(list_in(&d).len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// «Install on server»: runs the pane generated by sshInstallKeySpec (JSON in
    /// ORCHESTRA_E2E_INSTALL = path to the file; password in ORCHESTRA_E2E_PW) with askpass.
    /// Whoever runs the test checks the remote authorized_keys.
    #[test]
    #[ignore]
    fn ssh_e2e_install_key() {
        use crate::pty::{spawn, Sink, SpawnSpec};
        use std::collections::HashMap;
        use std::sync::{mpsc, Arc};
        use std::time::Duration;
        struct Collect(parking_lot::Mutex<Vec<u8>>);
        impl Sink for Collect {
            fn data(&self, b: Vec<u8>) -> bool {
                self.0.lock().extend(b);
                true
            }
        }
        let spec: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(std::env::var("ORCHESTRA_E2E_INSTALL").unwrap()).unwrap()).unwrap();
        let pw = std::env::var("ORCHESTRA_E2E_PW").unwrap();
        let key = spec["env"]["ORCHESTRA_ASKPASS_KEY"].as_str().unwrap().to_string();
        set(&key, &pw).unwrap();
        let mut env: HashMap<String, String> = askpass_env_with(&bin(), &key).into_iter().collect();
        env.insert("ORCHESTRA_ASKPASS_KEY".into(), key.clone());
        let args: Vec<String> = spec["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .filter(|a| a != "-NoExit")
            .collect();
        let (tx, rx) = mpsc::channel();
        let s = spawn(
            SpawnSpec { id: "e2e-inst".into(), program: "powershell.exe".into(), args, cwd: None, env, cols: 120, rows: 30, remote_claude: None },
            Box::new(move |_id, code| {
                let _ = tx.send(code);
            }),
        )
        .unwrap();
        let sink = Arc::new(Collect(parking_lot::Mutex::new(vec![])));
        s.attach(sink.clone());
        let t0 = std::time::Instant::now();
        let mut answered = 0;
        let code = loop {
            let seen = String::from_utf8_lossy(&sink.0.lock()).matches("[6n").count();
            while answered < seen {
                let _ = s.write(b"\x1b[1;1R");
                answered += 1;
            }
            if t0.elapsed() > Duration::from_secs(40) {
                s.kill();
                let _ = delete(&key);
                panic!("did not finish: {:?}", String::from_utf8_lossy(&sink.0.lock()));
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
        println!("--- output ---\n{out}");
        assert_eq!(code, 0);
        assert!(out.contains("Key installed."), "{out}");
        assert!(!out.contains(&pw));
    }

    /// Real end to end: SSH password login to a local sshd, inside a real ConPTY
    /// and with the Orchestra exe as SSH_ASKPASS (copied to a path WITH SPACES).
    /// `cargo test -- --ignored ssh_e2e` with ORCHESTRA_E2E_SSH=port:user:password
    /// (and optionally ORCHESTRA_E2E_SSHBIN=path of a specific ssh).
    #[test]
    #[ignore]
    fn ssh_e2e_password_login_with_askpass() {
        use crate::pty::{spawn, Sink, SpawnSpec};
        use std::collections::HashMap;
        use std::sync::{mpsc, Arc};
        use std::time::Duration;

        struct Collect(parking_lot::Mutex<Vec<u8>>);
        impl Sink for Collect {
            fn data(&self, b: Vec<u8>) -> bool {
                self.0.lock().extend(b);
                true
            }
        }
        let cfg = std::env::var("ORCHESTRA_E2E_SSH").expect("missing ORCHESTRA_E2E_SSH=port:user:password");
        let mut it = cfg.splitn(3, ':');
        let (port, user, good_pw) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
        let ssh = std::env::var("ORCHESTRA_E2E_SSHBIN").unwrap_or_else(|_| "ssh".into());

        // Real exe in a folder with spaces.
        let dir = tmp_dir("e2e").join("folder with spaces");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("orchestra.exe");
        std::fs::copy(bin(), &exe).unwrap();
        // (ssh splits `-o Key=value` on spaces: known_hosts goes in a path without them.)
        let known = dir.parent().unwrap().join("known_hosts");

        let run = |pw: &str, tag: &str| -> (i32, String) {
            // With ORCHESTRA_E2E_KEY=path of a private key with a passphrase: key login and the
            // «password» is the passphrase (the askpass answers the «Enter passphrase for key» prompt).
            let keyfile = std::env::var("ORCHESTRA_E2E_KEY").ok();
            let kind = if keyfile.is_some() { "passphrase" } else { "password" };
            let key = format!("test:e2e-{tag}-{}:{kind}", std::process::id());
            set(&key, pw).unwrap();
            let env: HashMap<String, String> = askpass_env_with(&exe, &key).into_iter().collect();
            // The same options sshArgs() generates for a host with a stored password.
            let dbg = std::env::var("ORCHESTRA_E2E_DEBUG").map(|_| "-vv").unwrap_or("-oLogLevel=INFO");
            let id_args: Vec<&str> = match &keyfile {
                Some(f) => vec!["-i", f.as_str(), "-o", "IdentitiesOnly=yes", "-o", "PreferredAuthentications=publickey"],
                None => vec![],
            };
            let args: Vec<String> = id_args
                .into_iter()
                .chain([
                dbg, "-o", "ServerAliveInterval=30", "-o", "ServerAliveCountMax=4", "-p", port,
                "-o", "NumberOfPasswordPrompts=1", "-o", "StrictHostKeyChecking=accept-new",
                "-o", &format!("UserKnownHostsFile={}", known.display()),
                "-t", &format!("{user}@127.0.0.1"), "echo LOGIN_OK_$(id -un)",
            ])
            .into_iter()
            .map(|s| s.to_string())
            .collect();
            let (tx, rx) = mpsc::channel();
            let s = spawn(
                SpawnSpec { id: format!("e2e-{tag}"), program: ssh.clone(), args, cwd: None, env, cols: 100, rows: 30, remote_claude: None },
                Box::new(move |_id, code| {
                    let _ = tx.send(code);
                }),
            )
            .unwrap();
            let sink = Arc::new(Collect(parking_lot::Mutex::new(vec![])));
            s.attach(sink.clone());
            let t0 = std::time::Instant::now();
            let mut answered = 0;
            let code = loop {
                // ConPTY asks for the cursor position: answered as xterm would.
                let seen = String::from_utf8_lossy(&sink.0.lock()).matches("[6n").count();
                while answered < seen {
                    let _ = s.write(b"\x1b[1;1R");
                    answered += 1;
                }
                if t0.elapsed() > Duration::from_secs(40) {
                    s.kill();
                    let out = String::from_utf8_lossy(&sink.0.lock()).into_owned();
                    panic!("ssh did not finish in 40 s; output: {out:?}");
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
            (code, out)
        };

        let (code, out) = run(good_pw, "ok");
        println!("--- output with the right password ---\n{out}");
        assert_eq!(code, 0, "ssh did not finish OK");
        assert!(out.contains("LOGIN_OK_") && out.contains(user), "no login happened: {out}");
        assert!(!out.contains(good_pw), "the password showed up on screen");
        assert!(!out.to_lowercase().contains("password:"), "ssh asked for the password on the terminal");

        let (code, out) = run("not-this-one-1", "bad");
        println!("--- output with the wrong password ---\n{out}");
        assert_ne!(code, 0);
        assert!(out.contains("Permission denied"), "{out}");
        assert!(!out.contains("LOGIN_OK_"));
        assert_eq!(out.matches("Permission denied").count(), 1, "more than one attempt: {out}");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
}
