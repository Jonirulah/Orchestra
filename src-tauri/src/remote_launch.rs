//! Claude Code on a saved SSH host, with an Orchestra account's `claude setup-token` token (opt-in, off by default).
//!
//! Nothing is installed on the server: the pane runs the system `ssh` with one remote command, a `sh -c '<script>'` built
//! here. The script runs `claude` in the requested folder, resuming the pane's conversation if its transcript exists.
//!
//! **How the token reaches the server.** Never through `ssh`'s arguments, never through the local environment of `ssh`
//! (so `SendEnv`/`SetEnv` cannot carry it), never in a file on the server, never through the frontend:
//!
//! 1. Rust makes a fresh nonce (16 bytes from the OS CSPRNG) for each launch and puts it in the script. `ssh` only sends
//!    the remote command after authentication, so nothing before the login (banner, password prompt) can know it.
//! 2. On the server the script first does what can fail without the token (PATH, `claude` installed, `cd` to the folder),
//!    turns the terminal echo off (and stops, without a marker, if it cannot), then prints the ready marker `ORCH-<nonce>`
//!    (written in two pieces in the script, so the command line never contains it whole) and reads lines until `<nonce>.`. A line `<nonce>:T:<token>` is the token; anything else (keys typed during the login) is
//!    skipped. Then the echo comes back, the marker line is erased, and the token is exported ONLY into the environment of
//!    the `claude` that the script `exec`s.
//! 3. The pane's PTY reader (`pty.rs`) watches the output for that exact marker ([`MarkerWatch`]), for at most
//!    [`WATCH_WINDOW`]. On the first hit, and only if that same session is still the pane's live process, it reads the token
//!    from the vault (Windows Credential Manager) and writes [`handshake_payload`] into the PTY. The watch fires once.
//!
//! The protocol (ready marker with a per-launch nonce, `<nonce>:T:` line, read until `<nonce>.`, echo off) is adapted from
//! Agentrium's `ssh_session.rs` (MIT, see THIRD_PARTY_NOTICES.md). This file is a fresh implementation for Orchestra.

use std::time::Duration;

use serde::Deserialize;

/// Environment variable Claude Code reads a `claude setup-token` token from.
pub const TOKEN_ENV: &str = "CLAUDE_CODE_OAUTH_TOKEN";
/// Vault entries holding an account token: `claude-token:<account id>`.
pub const TOKEN_KEY_PREFIX: &str = "claude-token:";
/// How long a launch waits for the ready marker (password, 2FA and a slow `.bashrc` included). After that the token is never sent.
pub const WATCH_WINDOW: Duration = Duration::from_secs(10 * 60);

/// Characters that never go into anything interpolated in the remote script (quotes, expansions, history `!`, newlines).
const REMOTE_FORBIDDEN: &[char] = &['\'', '"', '$', '\\', '`', '!', '\0', '\n', '\r'];

/// What the frontend asks for, inside the pane's spawn spec. Only the vault entry NAME travels, never the token.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteClaude {
    /// Vault entry name, `claude-token:<account id>`.
    pub token_key: String,
    /// Folder on the server (`~`, `~/rel` or `/abs`).
    pub cwd: String,
    /// Conversation id (lowercase UUID) chosen by Orchestra: resumed if its transcript exists on the server, created otherwise.
    pub session_id: String,
}

/// Any vault entry name that IS an account token, whatever its case (Windows Credential Manager matches target names
/// case-insensitively): the guards in vault.rs use this, never a plain `starts_with`.
pub fn names_token_entry(key: &str) -> bool {
    key.len() >= TOKEN_KEY_PREFIX.len() && key[..TOKEN_KEY_PREFIX.len()].eq_ignore_ascii_case(TOKEN_KEY_PREFIX)
}

/// `claude-token:` followed by a simple id.
pub fn is_token_key(key: &str) -> bool {
    key.strip_prefix(TOKEN_KEY_PREFIX).is_some_and(|id| {
        (1..=80).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    })
}

/// Prefix of the long-lived OAuth tokens `claude setup-token` prints (an API key, `sk-ant-api…`, is not one).
pub const TOKEN_PREFIX: &str = "sk-ant-oat";

/// A `claude setup-token` token: starts with [`TOKEN_PREFIX`], letters, digits, `-` and `_` only, so it can never break the
/// line protocol (no newline, no `<nonce>.`), the shell (no quotes or `$`) or a log line. Error texts never contain the value.
pub fn validate_token(token: &str) -> Result<(), String> {
    let ok = token.starts_with(TOKEN_PREFIX)
        && (20..=1000).contains(&token.len())
        && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err("That does not look like a `claude setup-token` token (sk-ant-oat...; paste it whole, without spaces).".into())
    }
}

/// Folder on the server. Only `~`, `~/<rel>` or `/<abs>`, without quotes, `$`, backslashes, backticks, `!` or control characters.
pub fn validate_remote_cwd(cwd: &str) -> Result<String, String> {
    let cwd = cwd.trim();
    let shape = cwd == "~" || cwd.starts_with("~/") || cwd.starts_with('/');
    if !shape || cwd.len() > 1024 || cwd.contains(REMOTE_FORBIDDEN) || cwd.chars().any(char::is_control) {
        return Err("Invalid folder on the server: use ~, ~/folder or /folder, without quotes, $, \\, ` or !.".into());
    }
    Ok(cwd.to_string())
}

/// Lowercase UUID (`8-4-4-4-12`), the only thing that becomes a `claude` argument.
pub fn is_session_id(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12].iter().zip(&parts).all(|(n, p)| p.len() == *n)
        && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)))
}

/// A fresh nonce: 16 bytes from the OS CSPRNG, as 32 lowercase hex characters.
pub fn new_nonce() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| format!("No secure random source: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

pub fn is_nonce(s: &str) -> bool {
    s.len() == 32 && s.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// What the script prints when it is ready to read the token.
pub fn ready_marker(nonce: &str) -> String {
    format!("ORCH-{nonce}")
}

/// What Orchestra writes into the PTY after seeing [`ready_marker`]: a bare `\r` first (ends any half line typed during the
/// login, so it can't glue itself to the token line), the token line and the end line. One write: user keys can't land
/// in the middle.
pub fn handshake_payload(nonce: &str, token: &str) -> String {
    format!("\r{nonce}:T:{token}\r{nonce}.\r")
}

/// Destination of the `cd`: `~` unquoted so it expands, the rest in double quotes.
fn cd_arg(cwd: &str) -> String {
    if cwd == "~" {
        "~".into()
    } else if let Some(rest) = cwd.strip_prefix("~/") {
        format!("~/\"{rest}\"")
    } else {
        format!("\"{cwd}\"")
    }
}

/// Double-quoted literal of `s` for the outer script: escapes the only characters the shell reads inside double quotes.
fn dq(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`"))
}

/// The inner script (run by an interactive `bash`/`zsh` when there is one, so `.bashrc` PATH entries such as nvm count).
/// Everything that can fail without the token (PATH, `claude` missing, the folder, the transcript lookup) runs BEFORE the
/// marker, so a failed launch never receives it; the token is exported only on the line that `exec`s `claude`, so no other
/// program on the server inherits it.
fn inner_script(cwd: &str, session_id: &str, nonce: &str) -> String {
    let n = nonce;
    let mut s = String::new();
    // A `set -x` in `.bashrc` would trace `T=<token>` to the terminal; a `set -a` would export it to `stty`.
    s.push_str("set +xva 2>/dev/null; ");
    // `claude` from the native installer lives in ~/.local/bin, which a non-login shell may lack; npm under nvm needs nvm.sh.
    s.push_str("PATH=\"$PATH:$HOME/.local/bin:$HOME/.claude/local:$HOME/.npm-global/bin\"; ");
    // The real program, not an alias or function (`exec` ignores those): `type -P` (bash), `whence -p` (zsh), `command -v` (sh).
    let find_claude = "CL=$(type -P claude 2>/dev/null || whence -p claude 2>/dev/null || command -v claude 2>/dev/null); ";
    s.push_str(find_claude);
    s.push_str("case \"$CL\" in /*) ;; *) [ -s \"$HOME/.nvm/nvm.sh\" ] && . \"$HOME/.nvm/nvm.sh\" >/dev/null 2>&1; ");
    s.push_str(find_claude);
    s.push_str(";; esac; ");
    s.push_str("case \"$CL\" in /*) ;; *) echo \"orchestra: claude is not installed on this server (or it is not on its PATH).\"; exit 127;; esac; ");
    s.push_str(&format!("cd {} || exit 1; ", cd_arg(cwd)));
    // One id for both cases: resumed when its transcript exists, otherwise a new conversation with that id. No glob (zsh aborts
    // on a glob with no match) and `command` so an alias can't stand in.
    s.push_str(&format!(
        "R=; command find \"${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}/projects\" -mindepth 2 -maxdepth 2 -name \"{session_id}.jsonl\" 2>/dev/null | command grep -q . && R=1; "
    ));
    // Handshake. Echo off (again: `.bashrc` may have turned it on), and no marker (so no token) if it cannot be turned off.
    s.push_str("stty -echo 2>/dev/null || { echo \"orchestra: cannot turn the terminal echo off; the account token was not sent.\"; exit 1; }; ");
    s.push_str(&format!("printf \"orchestra: delivering the account token...\\r\\n%s%s\" \"ORCH-\" \"{n}\"; T=; "));
    s.push_str(&format!(
        "while IFS= read -r L; do case \"$L\" in {n}.) break;; {n}:T:*) T=\"${{L#{n}:T:}}\";; esac; done; "
    ));
    s.push_str("stty echo 2>/dev/null; printf \"\\r\\033[2K\"; unset L; ");
    s.push_str("[ -n \"$T\" ] || { echo \"orchestra: the account token did not reach the server.\"; exit 1; }; ");
    s.push_str(&format!(
        "if [ -n \"$R\" ]; then {TOKEN_ENV}=\"$T\" exec \"$CL\" --resume={session_id}; else {TOKEN_ENV}=\"$T\" exec \"$CL\" --session-id {session_id}; fi"
    ));
    s
}

/// The remote command: ONE single-quoted word for the user's login shell (bash, zsh, fish), `sh -c '<outer>'`. Everything
/// interpolated is validated so that it holds no quote, `$`, backslash, backtick or `!`. The outer `sh` turns the echo off
/// and refuses `write`/`wall` messages (`mesg n`) before anything else, so text from other users can't fake the marker
/// while the echo is on.
pub fn remote_command(rc: &RemoteClaude, nonce: &str) -> Result<String, String> {
    if !is_nonce(nonce) {
        return Err("Invalid handshake nonce.".into());
    }
    if !is_session_id(&rc.session_id) {
        return Err("Invalid conversation id.".into());
    }
    let cwd = validate_remote_cwd(&rc.cwd)?;
    let inner = inner_script(&cwd, &rc.session_id, nonce);
    let outer = format!(
        "stty -echo 2>/dev/null; mesg n 2>/dev/null; S={}; if command -v bash >/dev/null 2>&1; then exec bash -ic \"$S\"; elif command -v zsh >/dev/null 2>&1; then exec zsh -ic \"$S\"; fi; eval \"$S\"",
        dq(&inner)
    );
    if outer.contains('\'') {
        return Err("Internal error building the remote command.".into());
    }
    Ok(format!("sh -c '{outer}'"))
}

/// `-o` options the frontend may pass for a remote Claude pane (what `sshArgs` in model.ts builds), with their values.
fn allowed_option(o: &str) -> bool {
    let (k, v) = o.split_once('=').unwrap_or((o, ""));
    let digits = !v.is_empty() && v.len() <= 5 && v.chars().all(|c| c.is_ascii_digit());
    match k {
        "ServerAliveInterval" | "ServerAliveCountMax" => digits,
        "IdentitiesOnly" => v == "yes",
        "NumberOfPasswordPrompts" => v == "1",
        "StrictHostKeyChecking" => v == "yes" || v == "accept-new",
        _ => false,
    }
}

/// A word ssh must not read as an option or split: no leading `-`, no whitespace or control characters.
fn plain_word(w: &str) -> bool {
    !w.is_empty() && w.len() <= 300 && !w.starts_with('-') && !w.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Full `ssh` argument list for a remote Claude pane. The frontend's arguments must follow the exact shape `sshArgs`
/// builds from a saved host (allowed `-o` options, `-p`, `-i`, `-J`, the destination last); anything else (`-F`,
/// `-o ProxyCommand=`, `-v`, a remote command, extra words) is refused: no option can redirect the connection or the
/// command. (The destination itself comes from the frontend's saved host; the host key must already be trusted, below.)
/// Rust then puts `StrictHostKeyChecking=yes` FIRST (ssh keeps the first value: the host key must already be trusted, also
/// for hosts set to "trust on first use" and on automatic reconnections), a remote TTY (`-t`), and the remote command last.
pub fn ssh_args(pane_args: &[String], remote: String) -> Result<Vec<String>, String> {
    let bad = || Err::<Vec<String>, String>("A remote Claude pane only accepts the ssh arguments of a saved host.".into());
    let Some((dest, opts)) = pane_args.split_last() else { return bad() };
    if !plain_word(dest) {
        return bad();
    }
    let mut it = opts.iter();
    while let Some(flag) = it.next() {
        let Some(val) = it.next() else { return bad() };
        let ok = match flag.as_str() {
            "-o" => allowed_option(val),
            "-p" => val.parse::<u16>().is_ok_and(|p| p > 0),
            "-i" => !val.is_empty() && val.len() <= 500 && !val.starts_with('-') && !val.chars().any(char::is_control),
            "-J" => plain_word(val),
            _ => false,
        };
        if !ok {
            return bad();
        }
    }
    let mut a: Vec<String> = vec!["-o".into(), "StrictHostKeyChecking=yes".into(), "-t".into()];
    a.extend(pane_args.iter().cloned());
    a.push(remote);
    Ok(a)
}

/// The only environment a remote Claude pane keeps from the frontend: the NAME of the host's own askpass entry
/// (`host:<id>:password|passphrase`). Anything else (PATH, SSH_* overrides...) is dropped.
pub fn clean_env(env: &std::collections::HashMap<String, String>) -> std::collections::HashMap<String, String> {
    env.iter()
        .filter(|(k, v)| {
            k.as_str() == crate::vault::ENV_KEY
                && v.starts_with("host:")
                && (v.ends_with(":password") || v.ends_with(":passphrase"))
                && v.len() <= 160
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Remote Claude pane: checks everything BEFORE anything is spawned (feature on, plain `ssh`, a `claude-token:` vault entry
/// that exists, valid folder and conversation id), makes a fresh nonce, appends the remote command to the ssh arguments
/// (`remote_launch::ssh_args`) and returns the armed handshake. Any other spec passes through untouched. The token is only
/// looked up here (`exists`, nothing is kept); it is read to be sent only when the server prints the ready marker
/// (`pty::send_token`).
pub fn launch(
    mut spec: crate::pty::SpawnSpec,
    enabled: bool,
    exists: &dyn Fn(&str) -> bool,
) -> Result<(crate::pty::SpawnSpec, Option<crate::pty::Handshake>), String> {
    let Some(r) = spec.remote_claude.take() else {
        return Ok((spec, None));
    };
    if !enabled {
        return Err("Running Claude on SSH hosts is turned off (Settings -> Agents).".into());
    }
    if spec.program != "ssh" {
        return Err("A remote Claude pane must run ssh.".into());
    }
    if !is_token_key(&r.token_key) {
        return Err("Invalid account token name.".into());
    }
    if !exists(&r.token_key) {
        return Err("This account has no saved token: add one in Settings -> Accounts.".into());
    }
    let nonce = new_nonce()?;
    let remote = remote_command(&r, &nonce)?;
    spec.args = ssh_args(&spec.args, remote)?;
    // Nothing else from the frontend: no local folder, no environment but the host's own askpass entry NAME.
    spec.cwd = None;
    spec.env = clean_env(&spec.env);
    let hs = crate::pty::Handshake {
        watch: MarkerWatch::new(&nonce),
        nonce,
        token_key: r.token_key,
        deadline: std::time::Instant::now() + WATCH_WINDOW,
    };
    Ok((spec, Some(hs)))
}

// ---------- the marker watch ----------

/// Watches a PTY's output for the ready marker. Pure (no I/O): `pty.rs` feeds it and acts on [`MarkerWatch::feed`].
///
/// ConPTY output is a screen redraw: the comparison runs on the text without escape sequences and without CR/LF, so a cursor
/// move or a wrap in a narrow pane does not split the marker; a sequence cut between two reads is still skipped.
pub struct MarkerWatch {
    marker: Vec<u8>,
    /// Tail of the cleaned output (at most the marker's length), so a marker split between reads still matches.
    seen: Vec<u8>,
    esc: Esc,
    fired: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Esc {
    None,
    /// After ESC.
    Start,
    /// ESC followed by intermediate bytes (`ESC ( B` and the like): until a final byte 0x30..=0x7E.
    Inter,
    /// CSI: until a final byte 0x40..=0x7E.
    Csi,
    /// OSC/DCS/APC/PM/SOS string: until BEL or ESC \.
    Str,
    /// ESC inside a string (maybe the ST terminator).
    StrEsc,
}

impl MarkerWatch {
    pub fn new(nonce: &str) -> Self {
        Self { marker: ready_marker(nonce).into_bytes(), seen: Vec::new(), esc: Esc::None, fired: false }
    }

    /// Feeds a chunk of output. Returns `true` exactly once: the first time the marker appears.
    pub fn feed(&mut self, data: &[u8]) -> bool {
        if self.fired {
            return false;
        }
        for &b in data {
            self.esc = match (self.esc, b) {
                (Esc::None, 0x1b) => Esc::Start,
                (Esc::None, b'\r' | b'\n') => Esc::None,
                (Esc::None, _) => {
                    self.seen.push(b);
                    if self.seen.len() > self.marker.len() {
                        self.seen.remove(0);
                    }
                    if self.seen == self.marker {
                        self.fired = true;
                        self.seen.clear();
                        return true;
                    }
                    Esc::None
                }
                (Esc::Start, b'[') => Esc::Csi,
                (Esc::Start, b']' | b'P' | b'_' | b'^' | b'X') => Esc::Str,
                (Esc::Start, 0x20..=0x2f) | (Esc::Inter, 0x20..=0x2f) => Esc::Inter,
                (Esc::Start, _) | (Esc::Inter, _) => Esc::None,
                (Esc::Csi, 0x40..=0x7e) => Esc::None,
                (Esc::Csi, _) => Esc::Csi,
                (Esc::Str, 0x07) => Esc::None,
                (Esc::Str, 0x1b) => Esc::StrEsc,
                (Esc::Str, _) => Esc::Str,
                (Esc::StrEsc, b'\\') => Esc::None,
                (Esc::StrEsc, _) => Esc::Str,
            };
        }
        false
    }
}

#[cfg(test)]
#[path = "remote_launch_tests.rs"]
mod tests;
