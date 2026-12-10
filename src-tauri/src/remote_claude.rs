//! Claude Code running on an SSH host: the two things that need the server itself (everything else comes from the pane's
//! terminal output, see src/lib/remoteclaude.ts).
//!
//! 1. Reading and writing `~/.claude/settings.json` for the explicit "Show Claude status from this host" action. The
//!    frontend decides WHAT to write (src/lib/remotestatusline.ts) and the user confirms it; this module only moves bytes.
//!    The write is a compare-and-swap in ONE remote script: the file must still be exactly what the user saw, then the new
//!    content goes to a temporary file in the same folder that replaces it with `mv` (the old mode is kept). A symlinked
//!    settings.json (dotfiles managers) is never replaced.
//! 2. The tail of a session transcript for the agent card (`tail -c`), located by its session UUID only.
//! 3. Orchestra's kept-alive tmux sessions on the host (`tmux -L orchestra ls`, plan F3) and the visible screen of one of them
//!    (`capture-pane`, for the usage-limit notice of a kept-alive pane).
//! 4. "Sign out on this server" for an account's own login there (plan F6.1, `remote_launch::logout_script`).
//!
//! Transport (same as remote_metrics.rs / sftp.rs): the system `ssh` with `remote_metrics::base_args` (StrictHostKeyChecking=yes,
//! BatchMode unless the vault has a secret, which travels by NAME through askpass), one process per call, arguments as an
//! array, and the remote command is the constant `sh -s`: the script goes over stdin. The only variable parts of a script
//! are a validated UUID, base64 text, a validated kept-alive session name (`orch-[a-z0-9]{8}`) and a validated account id
//! (`remote_launch::is_account_id`), so nothing the server or the
//! user typed can become shell syntax. Server output is
//! data: size-capped and parsed, never executed.

use std::process::Command;
use std::time::Duration;

use serde::Serialize;

use crate::mcp_exec::run_process_input;
use crate::remote_metrics::{build_env, classify, Dest, Kind};

/// Largest settings.json Orchestra will read or write.
pub const MAX_SETTINGS: usize = 256 * 1024;
/// Bytes of transcript read from the end of the file on the server, and the local cap (a bit more, never less).
pub const TAIL_BYTES: usize = 900_000;
const MAX_TAIL_OUT: usize = TAIL_BYTES + 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(25);
/// Heredoc delimiter of the base64 blocks; base64 can never contain `_`, so it cannot appear inside them.
const EOF_MARK: &str = "ORCHESTRA_B64_END";

const READ_SCRIPT: &str = r#"f="$HOME/.claude/settings.json"
if [ -L "$f" ]; then echo 'orchestra:link'
elif [ -f "$f" ]; then echo 'orchestra:file'; cat -- "$f"
elif [ -e "$f" ]; then echo 'orchestra:other'
else echo 'orchestra:none'; fi
"#;

fn ssh_command(dest: &Dest, ticket: Option<&crate::sshprompt::Ticket>) -> Command {
    let mut a = crate::remote_metrics::base_args_with(dest, ticket.is_some());
    a.push("sh".into());
    a.push("-s".into());
    let mut c = Command::new("ssh");
    c.args(a);
    let env = match ticket {
        Some(t) => t.env(),
        None => build_env(dest),
    };
    for (k, v) in env {
        c.env(k, v);
    }
    c
}

/// Runs `script` on the host. `Err` carries a short reason: `hostkey`, `auth`, `network: …`, `timeout`, `cancelled`,
/// `ssh: …`. `login` = the user started it (the settings read/write): a password or 2FA prompt is answered in the app
/// (sshprompt.rs). The agent card refreshes on its own and never asks.
pub(crate) fn run(dest: &Dest, script: &str, cap: usize, login: bool) -> Result<(Vec<u8>, bool), String> {
    dest.validate()?;
    let ticket = if login { crate::sshprompt::ticket_for(dest) } else { None };
    let out = match &ticket {
        Some(t) => crate::mcp_exec::run_process_login(ssh_command(dest, Some(t)), std::process::Stdio::piped(), Some(script.as_bytes().to_vec()), TIMEOUT, cap, t),
        None => run_process_input(ssh_command(dest, None), script.as_bytes().to_vec(), TIMEOUT, cap),
    };
    if let Some(e) = out.spawn_error {
        return Err(e);
    }
    match ticket.as_ref().and_then(|t| t.stop_reason()) {
        Some("refused") => return Err("auth".into()),
        Some("closed") | None => {}
        Some(_) => return Err("cancelled".into()),
    }
    if out.timed_out {
        return Err("timeout".into());
    }
    if let (Some(t), Some(0)) = (&ticket, out.exit_code) {
        t.succeeded();
    }
    if out.exit_code == Some(255) || out.exit_code.is_none() {
        let (kind, msg) = classify(&String::from_utf8_lossy(&out.stderr), out.exit_code, false);
        return Err(match kind {
            Kind::HostKey => "hostkey".into(),
            Kind::Auth => "auth".into(),
            Kind::Network => format!("network: {msg}"),
            _ => format!("ssh: {msg}"),
        });
    }
    Ok((out.stdout, out.truncated))
}

// ---------- settings.json ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SettingsFile {
    /// `file`, `none` (no settings.json yet), `link` (a symlink: Orchestra won't replace it) or `other` (not a regular file).
    pub state: String,
    pub content: String,
}

/// Splits the read script's output: marker line, then the file.
pub fn parse_read(out: &[u8], truncated: bool) -> Result<SettingsFile, String> {
    if truncated || out.len() > MAX_SETTINGS + 64 {
        return Err("settings.json is too large".into());
    }
    let text = String::from_utf8(out.to_vec()).map_err(|_| "settings.json is not UTF-8 text".to_string())?;
    let (first, rest) = text.split_once('\n').unwrap_or((text.as_str(), ""));
    let state = match first.trim_end_matches('\r') {
        "orchestra:file" => "file",
        "orchestra:none" => "none",
        "orchestra:link" => "link",
        "orchestra:other" => "other",
        _ => return Err("unexpected answer from the server".into()),
    };
    Ok(SettingsFile { state: state.into(), content: if state == "file" { rest.to_string() } else { String::new() } })
}

fn valid_b64(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

/// Base64 text as heredoc lines of 76 characters (some `base64 -d` dislike very long lines).
fn b64_block(b64: &str) -> String {
    let mut s = String::new();
    for chunk in b64.as_bytes().chunks(76) {
        s.push_str(std::str::from_utf8(chunk).unwrap_or(""));
        s.push('\n');
    }
    s
}

/// The write script. `expected` = base64 of the content the user confirmed (`None`: the file must not exist).
/// Answers one line: `orchestra:ok`, `orchestra:changed`, `orchestra:link` or `orchestra:error`.
pub fn write_script(expected: Option<&str>, next: &str) -> Result<String, String> {
    if !valid_b64(next) || expected.is_some_and(|e| !valid_b64(e)) {
        return Err("invalid content".into());
    }
    if next.len() > MAX_SETTINGS * 4 / 3 + 8 || expected.is_some_and(|e| e.len() > MAX_SETTINGS * 4 / 3 + 8) {
        return Err("settings.json is too large".into());
    }
    let mut s = String::from(
        "umask 077\n\
         d=\"$HOME/.claude\"; f=\"$d/settings.json\"; t=\"$d/.settings.json.orchestra-$$\"\n\
         if [ -L \"$f\" ]; then echo 'orchestra:link'; exit 0; fi\n\
         mkdir -p \"$d\" || { echo 'orchestra:error'; exit 0; }\n\
         same() { if command -v cmp >/dev/null 2>&1; then cmp -s \"$1\" \"$2\"; else [ \"$(cksum < \"$1\")\" = \"$(cksum < \"$2\")\" ]; fi; }\n",
    );
    match expected {
        None => s.push_str("if [ -e \"$f\" ]; then echo 'orchestra:changed'; exit 0; fi\n"),
        Some(e) => {
            s.push_str(&format!("base64 -d > \"$t.old\" <<'{EOF_MARK}' || {{ rm -f \"$t.old\"; echo 'orchestra:error'; exit 0; }}\n"));
            s.push_str(&b64_block(e));
            s.push_str(&format!("{EOF_MARK}\n"));
            s.push_str("if [ ! -f \"$f\" ] || ! same \"$t.old\" \"$f\"; then rm -f \"$t.old\"; echo 'orchestra:changed'; exit 0; fi\nrm -f \"$t.old\"\n");
        }
    }
    s.push_str(&format!("base64 -d > \"$t\" <<'{EOF_MARK}' || {{ rm -f \"$t\"; echo 'orchestra:error'; exit 0; }}\n"));
    s.push_str(&b64_block(next));
    s.push_str(&format!("{EOF_MARK}\n"));
    s.push_str(
        "if [ -f \"$f\" ]; then m=$(stat -c %a \"$f\" 2>/dev/null) && chmod \"$m\" \"$t\" 2>/dev/null; fi\n\
         if mv -f \"$t\" \"$f\"; then echo 'orchestra:ok'; else rm -f \"$t\"; echo 'orchestra:error'; fi\n",
    );
    Ok(s)
}

pub fn parse_write(out: &[u8]) -> Result<String, String> {
    let text = String::from_utf8_lossy(out);
    match text.lines().map(str::trim).find(|l| l.starts_with("orchestra:")) {
        Some("orchestra:ok") => Ok("ok".into()),
        Some("orchestra:changed") => Ok("changed".into()),
        Some("orchestra:link") => Ok("link".into()),
        _ => Err("could not write settings.json".into()),
    }
}

/// Reads the host's `~/.claude/settings.json` (nothing is created).
#[tauri::command(async)]
pub fn remote_claude_settings_read(dest: Dest) -> Result<SettingsFile, String> {
    let (out, truncated) = run(&dest, READ_SCRIPT, MAX_SETTINGS + 4096, true)?;
    parse_read(&out, truncated)
}

/// Replaces the host's `~/.claude/settings.json` with `next` (base64) only if it still is `expected` (base64; `None` = it
/// must not exist). Returns `ok`, `changed` (someone edited it meanwhile: nothing written) or `link` (a symlink: nothing written).
#[tauri::command(async)]
pub fn remote_claude_settings_write(dest: Dest, expected: Option<String>, next: String) -> Result<String, String> {
    let script = write_script(expected.as_deref(), &next)?;
    let (out, _) = run(&dest, &script, 4096, true)?;
    parse_write(&out)
}

// ---------- transcript tail for the agent card ----------

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteCard {
    pub title: Option<String>,
    pub current: Option<String>,
    pub model: Option<String>,
    pub last_prompt: Option<String>,
    pub ctx_tokens: u64,
    pub last_request_at: Option<u64>,
    pub cache_ttl: u64,
    pub todos: Vec<crate::agents::Todo>,
}

/// The tail script for a session. `None` unless `id` is a lower-case session UUID (the only variable part).
pub fn tail_script(id: &str) -> Option<String> {
    if !crate::agents::is_session_id(id) {
        return None;
    }
    Some(format!(
        "for f in \"$HOME\"/.claude/projects/*/{id}.jsonl; do\n\
         if [ -f \"$f\" ]; then tail -c {TAIL_BYTES} -- \"$f\"; exit 0; fi\n\
         done\nexit 3\n"
    ))
}

/// Summary of a transcript tail. The first line is dropped when the tail may have cut it.
pub fn card_from_tail(out: &[u8]) -> RemoteCard {
    let mut text = String::from_utf8_lossy(out).into_owned();
    if out.len() >= TAIL_BYTES {
        if let Some(i) = text.find('\n') {
            text.drain(..=i);
        }
    }
    let p = crate::agents::parse_transcript(&text);
    RemoteCard {
        title: p.title,
        current: p.current,
        model: p.model,
        last_prompt: p.last_prompt,
        ctx_tokens: p.ctx_tokens,
        last_request_at: p.last_request_at,
        cache_ttl: if p.cache_ttl == 0 { 3600 } else { p.cache_ttl },
        todos: p.todos,
    }
}

/// The card of the Claude session `session_id` on the host, read from the end of its transcript under `~/.claude/projects`.
/// `Ok(None)` if the server has no such transcript (another config folder, a nested ssh, or a made-up id).
#[tauri::command(async)]
pub fn remote_agent_card(dest: Dest, session_id: String) -> Result<Option<RemoteCard>, String> {
    let script = tail_script(&session_id).ok_or("invalid session id")?;
    dest.validate()?;
    let out = run_process_input(ssh_command(&dest, None), script.into_bytes(), TIMEOUT, MAX_TAIL_OUT);
    if let Some(e) = out.spawn_error {
        return Err(e);
    }
    if out.timed_out {
        return Err("timeout".into());
    }
    match out.exit_code {
        Some(0) => Ok(Some(card_from_tail(&out.stdout))),
        Some(3) => Ok(None),
        code => {
            let (kind, msg) = classify(&String::from_utf8_lossy(&out.stderr), code, false);
            Err(match kind {
                Kind::HostKey => "hostkey".into(),
                Kind::Auth => "auth".into(),
                Kind::Network => format!("network: {msg}"),
                _ => format!("ssh: {msg}"),
            })
        }
    }
}

// ---------- Orchestra's kept-alive tmux sessions on a host ----------

/// Most sessions listed (newest activity first after parsing); a server with more is not Orchestra's normal use.
pub const MAX_SESSIONS: usize = 100;
const MAX_LIST_OUT: usize = 256 * 1024;
const MAX_FIELD: usize = 300;

/// Lists the sessions of Orchestra's own tmux server (`-L orchestra`, never the user's) with what each one recorded
/// (`ORCHESTRA_ACCOUNT`, `ORCHESTRA_SESSION`, `ORCHESTRA_READY`; never a token: the token is only in the `claude` process).
/// One line per field, each `printf`ed on its own line with newlines flattened, so a pane title can't fake another entry.
/// A constant script: nothing the user or the server wrote is interpolated.
pub const TMUX_LIST_SCRIPT: &str = r#"command -v tmux >/dev/null 2>&1 || { echo 'orchestra:notmux'; exit 0; }
echo "orchestra:tmux $(tmux -V 2>/dev/null | tr -cd 'a-z0-9. -' | head -c 40)"
T="tmux -L orchestra -f /dev/null -u"
one() { printf '%s %s\n' "$1" "$(printf '%s' "$2" | tr '\r\n' '  ' | head -c 600)"; }
$T list-sessions -F '#{session_name}' 2>/dev/null | head -n 200 | while IFS= read -r n; do
  case "$n" in orch-[a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9]) ;; *) continue;; esac
  echo "S $n"
  one A "$($T display-message -p -t "=$n:" '#{session_activity}' 2>/dev/null)"
  one P "$($T display-message -p -t "=$n:" '#{pane_current_path}' 2>/dev/null)"
  one T "$($T display-message -p -t "=$n:" '#{pane_title}' 2>/dev/null)"
  one X "$($T display-message -p -t "=$n:" '#{session_attached}' 2>/dev/null)"
  for v in ORCHESTRA_ACCOUNT ORCHESTRA_SESSION ORCHESTRA_READY ORCHESTRA_AGENT; do one E "$($T show-environment -t "=$n" "$v" 2>/dev/null)"; done
done
"#;

/// One of Orchestra's kept-alive sessions on a host, as the server describes it (untrusted: shown, never trusted for a token).
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KeptSession {
    /// `orch-` + 8 lowercase letters or digits.
    pub name: String,
    /// Last activity (epoch seconds), when tmux said.
    pub activity: Option<u64>,
    /// Folder of the session's pane (the `claude` running there).
    pub cwd: Option<String>,
    /// Title of the pane (what Claude set as the terminal title).
    pub title: Option<String>,
    /// The account the session was born with (`ORCHESTRA_ACCOUNT`): an account id or `@server`. Display only.
    pub account: Option<String>,
    /// The conversation id the session was started with (`ORCHESTRA_SESSION`), a lowercase UUID.
    pub session_id: Option<String>,
    /// The session got its handshake (`ORCHESTRA_READY=1`): reattaching it sends nothing.
    pub ready: bool,
    /// tmux clients attached to it right now (another Orchestra, another computer, a terminal): ending it cuts them off.
    pub attached: u32,
    /// The agent it runs (`ORCHESTRA_AGENT`): `codex` or `opencode`; absent = Claude (also sessions made before plan F6.2).
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TmuxListing {
    /// `tmux` is installed on the host.
    pub tmux: bool,
    /// Its version is 3.2 or later (what a kept-alive session needs), or it could not be read (`tmux next-…`, a fork): the
    /// launch then says so itself.
    pub version_ok: bool,
    pub sessions: Vec<KeptSession>,
}

/// A field from the server: control, bidi and zero-width characters out, trimmed, capped; empty = none.
fn field(s: &str) -> Option<String> {
    let invisible = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let t: String = s.chars().filter(|c| !c.is_control() && !invisible(*c)).take(MAX_FIELD).collect();
    let t = t.trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// Reads [`TMUX_LIST_SCRIPT`]'s answer. Strict: the first `orchestra:` line decides; session names must have Orchestra's
/// shape; account ids and conversation ids are checked like everywhere else; anything else is dropped.
pub fn parse_tmux_list(out: &[u8]) -> Result<TmuxListing, String> {
    let text = String::from_utf8_lossy(out);
    let mut lines = text.lines();
    let version_ok = loop {
        match lines.next().map(str::trim) {
            Some(l) if l == "orchestra:tmux" || l.starts_with("orchestra:tmux ") => break tmux_version_ok(&l["orchestra:tmux".len()..]),
            Some("orchestra:notmux") => return Ok(TmuxListing { tmux: false, version_ok: false, sessions: vec![] }),
            Some(_) => continue, // a banner printed by the login
            None => return Err("unexpected answer from the server".into()),
        }
    };
    let mut sessions: Vec<KeptSession> = Vec::new();
    // After a session line that is not taken (not ours, a duplicate, past the cap), its fields are skipped: they must not land
    // on the previous session.
    let mut skip = true;
    for line in lines {
        let (tag, rest) = line.split_once(' ').unwrap_or((line, ""));
        if tag == "S" {
            let name = rest.trim();
            skip = !(crate::remote_launch::is_tmux_name(name) && !sessions.iter().any(|s| s.name == name) && sessions.len() < MAX_SESSIONS);
            if !skip {
                sessions.push(KeptSession { name: name.to_string(), ..Default::default() });
            }
            continue;
        }
        if skip {
            continue;
        }
        let Some(cur) = sessions.last_mut() else { continue };
        match tag {
            "A" => cur.activity = rest.trim().parse::<u64>().ok().filter(|a| *a > 0),
            "X" => cur.attached = rest.trim().parse::<u32>().unwrap_or(0).min(999),
            "P" => cur.cwd = field(rest),
            "T" => cur.title = field(rest),
            "E" => {
                let v = rest.trim();
                if let Some(a) = v.strip_prefix("ORCHESTRA_ACCOUNT=") {
                    let ok = a == crate::remote_launch::SERVER_LOGIN
                        || crate::remote_launch::is_token_key(&format!("{}{a}", crate::remote_launch::TOKEN_KEY_PREFIX));
                    cur.account = ok.then(|| a.to_string());
                } else if let Some(id) = v.strip_prefix("ORCHESTRA_SESSION=") {
                    cur.session_id = crate::remote_launch::is_session_id(id).then(|| id.to_string());
                } else if v == "ORCHESTRA_READY=1" {
                    cur.ready = true;
                } else if let Some(a) = v.strip_prefix("ORCHESTRA_AGENT=") {
                    cur.agent = matches!(a, "codex" | "opencode").then(|| a.to_string());
                }
            }
            _ => {}
        }
    }
    sessions.sort_by(|a, b| b.activity.cmp(&a.activity).then_with(|| a.name.cmp(&b.name)));
    Ok(TmuxListing { tmux: true, version_ok, sessions })
}

/// `tmux 3.4`, `tmux 3.3a`, `tmux 2.9`: 3.2 or later? Anything it can't read counts as fine (the launch reports a failure).
pub fn tmux_version_ok(v: &str) -> bool {
    let Some(num) = v.split_whitespace().last() else { return true };
    let mut parts = num.split('.');
    let major = parts.next().and_then(|m| m.parse::<u32>().ok());
    let minor = parts.next().map(|m| m.chars().take_while(char::is_ascii_digit).collect::<String>()).and_then(|m| m.parse::<u32>().ok());
    match (major, minor) {
        (Some(a), Some(b)) => (a, b) >= (3, 2),
        (Some(a), None) => a > 3,
        _ => true,
    }
}

/// Lines of a kept-alive session's screen read for the usage-limit notice, and the output cap.
const CAPTURE_LINES: usize = 80;
const MAX_CAPTURE_OUT: usize = 64 * 1024;

/// The script that prints the visible screen of a kept-alive session (`capture-pane -p`, joined wrapped lines), on Orchestra's
/// own tmux server. `None` unless `name` is `orch-` + 8 lowercase letters or digits, the only variable part.
pub fn capture_script(name: &str) -> Option<String> {
    if !crate::remote_launch::is_tmux_name(name) {
        return None;
    }
    Some(format!(
        "tmux -L orchestra -f /dev/null -u capture-pane -p -J -t \"={name}:\" 2>/dev/null | tail -n {CAPTURE_LINES}\nexit 0\n"
    ))
}

/// The visible screen of the kept-alive session `name` on the host (text, at most [`CAPTURE_LINES`] lines). The rotation of
/// kept-alive panes reads it for the usage-limit notice (src/lib/remoterotate.ts): server output, data only.
#[tauri::command(async)]
pub fn remote_tmux_capture(dest: Dest, name: String) -> Result<String, String> {
    let script = capture_script(&name).ok_or("invalid tmux session name")?;
    let (out, _) = run(&dest, &script, MAX_CAPTURE_OUT, false)?; // automatic (a rotation): never asks for a login
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Whether the host has `tmux`, and the kept-alive sessions on Orchestra's own tmux server there (one `ssh`, no terminal).
#[tauri::command(async)]
pub fn remote_tmux_sessions(dest: Dest) -> Result<TmuxListing, String> {
    let (out, truncated) = run(&dest, TMUX_LIST_SCRIPT, MAX_LIST_OUT, true)?; // a click (make it live, the list): may ask
    if truncated {
        return Err("the server's answer is too large".into());
    }
    parse_tmux_list(&out)
}

/// "Sign out on this server" (plan F6.1): signs the account out of its own login on the host and removes its folder there
/// (`remote_launch::logout_script`; the account id is the only variable part). A click: may ask for the login in the app.
#[tauri::command(async)]
pub fn remote_claude_logout(dest: Dest, account: String) -> Result<crate::remote_launch::Logout, String> {
    let script = crate::remote_launch::logout_script(&account).ok_or("invalid account id")?;
    let (out, _) = run(&dest, &script, 16 * 1024, true)?;
    crate::remote_launch::parse_logout(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_output_is_split_and_checked() {
        let f = parse_read(b"orchestra:file\n{\"a\":1}\n", false).unwrap();
        assert_eq!(f, SettingsFile { state: "file".into(), content: "{\"a\":1}\n".into() });
        assert_eq!(parse_read(b"orchestra:none\n", false).unwrap().state, "none");
        assert_eq!(parse_read(b"orchestra:link\n", false).unwrap().state, "link");
        assert_eq!(parse_read(b"orchestra:link\nsecret", false).unwrap().content, "", "only a regular file has content");
        assert!(parse_read(b"motd banner\norchestra:file\n{}", false).is_err(), "the marker must be the first line");
        assert!(parse_read(b"orchestra:file\n{}", true).is_err(), "truncated = too large, never half a file");
        assert!(parse_read(b"orchestra:file\n\xff\xfe", false).is_err());
    }

    #[test]
    fn write_script_only_embeds_base64_and_compares_first() {
        let s = write_script(Some("e30K"), "eyJhIjoxfQo=").unwrap();
        // Compare-and-swap before writing; temp file + mv in the same folder; symlink refused first.
        let link = s.find("[ -L \"$f\" ]").unwrap();
        let cmp = s.find("same \"$t.old\" \"$f\"").unwrap();
        let mv = s.find("mv -f \"$t\" \"$f\"").unwrap();
        assert!(link < cmp && cmp < mv);
        assert!(s.contains("e30K\n") && s.contains("eyJhIjoxfQo=\n"));
        assert!(!s.contains("orchestra:ok'; exit"), "ok only after mv");
        // A missing file is expected: the script refuses if one appeared.
        let n = write_script(None, "e30K").unwrap();
        assert!(n.contains("if [ -e \"$f\" ]; then echo 'orchestra:changed'"));
        // Anything that is not base64 never reaches the script (a quote, a newline, the delimiter...).
        for bad in ["e30K'", "e30K\nrm -rf ~", "ORCHESTRA_B64_END", "$(id)", "a b"] {
            assert!(write_script(None, bad).is_err(), "{bad:?}");
            assert!(write_script(Some(bad), "e30K").is_err(), "{bad:?}");
        }
        let long = "A".repeat(MAX_SETTINGS * 2);
        assert!(write_script(None, &long).is_err());
    }

    #[test]
    fn base64_lines_are_short_and_never_the_delimiter() {
        let b = b64_block(&"A".repeat(200));
        assert!(b.lines().all(|l| l.len() <= 76 && l != EOF_MARK));
        assert_eq!(b.lines().collect::<String>(), "A".repeat(200));
    }

    #[test]
    fn write_answer_is_read_strictly() {
        assert_eq!(parse_write(b"orchestra:ok\n").unwrap(), "ok");
        assert_eq!(parse_write(b"banner\norchestra:changed\n").unwrap(), "changed");
        assert_eq!(parse_write(b"orchestra:link\n").unwrap(), "link");
        assert!(parse_write(b"orchestra:error\n").is_err());
        assert!(parse_write(b"").is_err());
        assert!(parse_write(b"orchestra:okay").is_err());
    }

    #[test]
    fn tail_script_takes_only_a_session_uuid() {
        let id = "0f5a2c3e-1b2d-4c5e-8f90-123456789abc";
        let s = tail_script(id).unwrap();
        assert!(s.contains(&format!("\"$HOME\"/.claude/projects/*/{id}.jsonl")));
        assert!(s.contains(&format!("tail -c {TAIL_BYTES} --")));
        for bad in ["../../etc/passwd", "0F5A2C3E-1B2D-4C5E-8F90-123456789ABC", "x; rm -rf ~", "", "0f5a2c3e-1b2d-4c5e-8f90-123456789ab*"] {
            assert!(tail_script(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn card_from_a_cut_tail_drops_the_partial_first_line() {
        let line = |v: serde_json::Value| v.to_string();
        let body = [
            line(serde_json::json!({"type":"user","message":{"role":"user","content":"fix the login bug"}})),
            line(serde_json::json!({"type":"assistant","timestamp":"2026-11-22T10:00:00Z","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":1000,"cache_creation_input_tokens":200},"content":[{"type":"tool_use","id":"t1","name":"TodoWrite","input":{"todos":[{"content":"a","status":"completed"},{"content":"b","status":"in_progress","activeForm":"Doing b"}]}}]}})),
            line(serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}})),
            line(serde_json::json!({"type":"assistant","message":{"id":"m2","model":"claude-opus-5-5","usage":{"input_tokens":3,"output_tokens":1},"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"npm test"}}]}})),
        ]
        .join("\n");
        let c = card_from_tail(body.as_bytes());
        assert_eq!(c.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(c.todos.len(), 2);
        assert!(c.current.as_deref().is_some_and(|x| x.contains("npm test")), "{:?}", c.current);
        assert_eq!(c.last_prompt.as_deref(), Some("fix the login bug"));
        assert!(c.ctx_tokens > 0);
        // A tail as long as the cap starts mid-line: that line is not parsed (it would be garbage or a wrong prompt).
        let mut cut = String::from("{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"CUT\"}}\n");
        cut.push_str(&" ".repeat(TAIL_BYTES));
        cut.push('\n');
        cut.push_str(&body);
        let c = card_from_tail(cut.as_bytes());
        assert_eq!(c.last_prompt.as_deref(), Some("fix the login bug"));
        let garbage = card_from_tail(b"\xff\xfe not json at all\n{");
        assert_eq!(garbage, RemoteCard { cache_ttl: 3600, ..Default::default() });
    }

    #[test]
    fn tmux_listing_is_parsed_strictly() {
        let sid = "0f5a2c3e-1b2d-4c5e-8f90-123456789abc";
        let out = format!(
            "Welcome banner\norchestra:tmux\nS orch-abcd1234\nA 1700000000\nX 2\nP /home/dev/app\nT \u{2733} Fix the login\n\
             E ORCHESTRA_ACCOUNT=acc-1\nE ORCHESTRA_SESSION={sid}\nE ORCHESTRA_READY=1\n\
             S orch-zzzz9999\nA 1700000500\nP \nT \nE -ORCHESTRA_ACCOUNT\nE ORCHESTRA_SESSION=NOT-A-UUID\nE \n\
             S other-session\nA 1800000000\nP /etc\nE ORCHESTRA_ACCOUNT=evil\n\
             S orch-srv00000\nE ORCHESTRA_ACCOUNT=@server\nE ORCHESTRA_ACCOUNT=../x\n"
        );
        let l = parse_tmux_list(out.as_bytes()).unwrap();
        assert!(l.tmux);
        let names: Vec<&str> = l.sessions.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["orch-zzzz9999", "orch-abcd1234", "orch-srv00000"], "newest first; a foreign name and its fields dropped");
        let a = &l.sessions[1];
        assert_eq!(a.activity, Some(1_700_000_000));
        assert_eq!(a.cwd.as_deref(), Some("/home/dev/app"));
        assert_eq!(a.title.as_deref(), Some("\u{2733} Fix the login"));
        assert_eq!(a.account.as_deref(), Some("acc-1"));
        assert_eq!(a.session_id.as_deref(), Some(sid));
        assert!(a.ready);
        assert_eq!(a.attached, 2);
        let z = &l.sessions[0];
        assert_eq!((z.cwd.as_deref(), z.title.as_deref(), z.account.as_deref(), z.session_id.as_deref(), z.ready), (None, None, None, None, false));
        // `@server` is a valid mark; a later invalid one replaces it with nothing (never kept half-valid).
        assert_eq!(l.sessions[2].account, None);
        let srv = parse_tmux_list(b"orchestra:tmux\nS orch-srv00000\nE ORCHESTRA_ACCOUNT=@server\n").unwrap();
        assert_eq!(srv.sessions[0].account.as_deref(), Some("@server"));
    }

    #[test]
    fn tmux_listing_without_tmux_or_marker() {
        assert_eq!(parse_tmux_list(b"orchestra:notmux\n").unwrap(), TmuxListing { tmux: false, version_ok: false, sessions: vec![] });
        assert!(parse_tmux_list(b"orchestra:tmux tmux 3.4\n").unwrap().version_ok);
        assert!(!parse_tmux_list(b"orchestra:tmux tmux 3.1c\n").unwrap().version_ok);
        for (v, ok) in [("tmux 3.2", true), ("tmux 3.3a", true), ("tmux 2.9", false), ("tmux 3.1", false), ("tmux 4.0", true), ("tmux next-3.6", true), ("", true), ("tmux 10", true)] {
            assert_eq!(tmux_version_ok(v), ok, "{v}");
        }
        assert!(parse_tmux_list(b"bash: tmux: not found\n").is_err(), "no marker = no answer");
        assert!(parse_tmux_list(b"").is_err());
        // A pane title can't inject a session: the script flattens newlines; even if a line looked like one, it must be ours.
        let l = parse_tmux_list("orchestra:tmux\nS orch-abcd1234\nT a\x1b]0;x\x07b\u{202e}c\u{200b}d\n".as_bytes()).unwrap();
        assert_eq!(l.sessions[0].title.as_deref(), Some("a]0;xbcd"), "control, bidi and zero-width characters out");
        let many: String = (0..150).map(|i| format!("S orch-{i:08}\n")).collect();
        let l = parse_tmux_list(format!("orchestra:tmux\n{many}").as_bytes()).unwrap();
        assert_eq!(l.sessions.len(), MAX_SESSIONS);
    }

    #[test]
    fn capture_script_takes_only_an_orchestra_session_name() {
        let s = capture_script("orch-ab12cd34").unwrap();
        assert!(s.starts_with("tmux -L orchestra -f /dev/null -u capture-pane -p -J -t \"=orch-ab12cd34:\""), "{s}");
        for bad in ["orch-AB12CD34", "orch-ab12cd3", "orch-ab12cd345", "x; rm -rf ~", "orch-ab12cd3$", "", "=orch-ab12cd34", "main"] {
            assert!(capture_script(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn tmux_list_script_is_constant_and_uses_orchestras_server() {
        assert!(TMUX_LIST_SCRIPT.contains("tmux -L orchestra -f /dev/null -u"));
        assert!(!TMUX_LIST_SCRIPT.contains("tmux ls") && !TMUX_LIST_SCRIPT.contains("$TMUX"), "never the user's tmux server");
        assert!(TMUX_LIST_SCRIPT.contains(r"tr '\r\n' '  '"), "fields flattened to one line");
        assert!(!TMUX_LIST_SCRIPT.contains("CLAUDE_CODE_OAUTH_TOKEN"));
    }

}
