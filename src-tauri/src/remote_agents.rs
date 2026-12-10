//! Codex and opencode on a saved SSH host (plan F6.2), on the remote Claude machinery of `remote_launch.rs`: the same `ssh`
//! argument check, known host key, `sh -c` → interactive shell wrapper, nonce handshake (it carries nothing for them: no token,
//! no agent variables) and kept-alive tmux script. Nothing is installed on the server and nothing secret is sent: each CLI runs
//! with its own login on the server (`codex login` → `~/.codex/auth.json`, `opencode auth login`).
//!
//! **Their conversations.** Neither CLI lets Orchestra choose the id of a new conversation, so a pane starts without one and
//! learns it afterwards from the server (`remote_agent_sessions`: the conversations of the pane's folder over the no-terminal
//! `sh -s` transport of remote_claude.rs; the frontend picks the one that pane started: `remoteagents.ts`). A pane that knows its
//! id resumes it: `codex resume <id>` when that rollout exists on the server, `opencode --session <id>`. Ported from Whip
//! (`whip_ssh::codex`, `whip_agent::{codex, opencode}`, the same author's app).
//!
//! **No residual processes.** `codex` gets `--no-daemon` when its `--help` lists it (codex-cli 0.175 does; older ones have no
//! background server to leave). Closing, hibernating or ending the pane ends the TUI as for Claude (the ssh goes, or the tmux
//! session is killed).

use base64::Engine;
use serde::{Deserialize, Serialize};

/// The agents a remote pane can run besides Claude.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoteAgent {
    Codex,
    Opencode,
}

impl RemoteAgent {
    /// The program run on the server (also the kept-alive session's `ORCHESTRA_AGENT` mark).
    pub fn bin(self) -> &'static str {
        match self {
            RemoteAgent::Codex => "codex",
            RemoteAgent::Opencode => "opencode",
        }
    }
}

/// A conversation id the agent can resume: Codex uses lowercase UUIDs, opencode `ses_` and letters/digits.
pub fn is_agent_session(agent: RemoteAgent, id: &str) -> bool {
    match agent {
        RemoteAgent::Codex => crate::remote_launch::is_session_id(id),
        RemoteAgent::Opencode => {
            id.strip_prefix("ses_").is_some_and(|r| (10..=60).contains(&r.len()) && r.chars().all(|c| c.is_ascii_alphanumeric()))
        }
    }
}

/// Flags Orchestra manages for each agent (the conversation, the folder, a server or another mode), or that would change what
/// the pane runs (a profile or config file, which can name commands; codex's sandbox and approval bypass is allowed only by
/// its own flag below, like Claude's `--dangerously-skip-permissions`). Compared on the part before `=`.
pub const CODEX_RESERVED: &[&str] = &[
    "--", "--help", "-h", "--version", "-V", "resume", "--last", "--all", "--no-daemon", "-C", "--cd", "--remote", "-c", "--config",
    "-p", "--profile", "--oss", "--local-provider", "-i", "--image", "--add-dir",
];
pub const OPENCODE_RESERVED: &[&str] = &[
    "--", "--help", "-h", "--version", "-v", "-c", "--continue", "-s", "--session", "--fork", "--prompt", "--port", "--hostname",
    "--mdns", "--mdns-domain", "--cors", "--print-logs", "--log-level",
];

/// Extra arguments of a remote Codex or opencode pane: the same allowlist as `validate_claude_args` (at most 32, safe
/// characters only, each a flag with its value after `=`, a single-dash flag on its own), with the agent's own reserved flags.
pub fn validate_agent_args(agent: RemoteAgent, args: &[String]) -> Result<(), String> {
    if args.len() > 32 {
        return Err("Too many arguments (32 at most).".into());
    }
    let reserved = match agent {
        RemoteAgent::Codex => CODEX_RESERVED,
        RemoteAgent::Opencode => OPENCODE_RESERVED,
    };
    for a in args {
        let chars_ok = a.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ',' | ':' | '/' | '=' | '@' | '+' | '-'));
        if a.is_empty() || a.len() > 200 || !chars_ok {
            return Err("An argument has a character that is not allowed (letters, digits and . _ , : / = @ + - only).".into());
        }
        if !a.starts_with('-') {
            return Err("Each argument must be a flag, with its value after = (--model=gpt-5).".into());
        }
        let flag = a.split('=').next().unwrap_or(a);
        if reserved.contains(&flag) {
            return Err(format!("{flag} is managed by Orchestra (the conversation, the folder and the mode): remove it from the arguments."));
        }
        if !a.starts_with("--") && a.len() != 2 {
            return Err("Give each short flag on its own (-m, not -mx).".into());
        }
    }
    Ok(())
}

/// The part of the inner script that starts the agent (after the handshake). `$CL` is the program found before the marker.
/// Everything interpolated was validated: the session id ([`is_agent_session`]) and the arguments ([`validate_agent_args`]).
pub fn exec_line(agent: RemoteAgent, session: Option<&str>, args: &[String]) -> String {
    let extra: String = args.iter().map(|a| format!(" \"{a}\"")).collect();
    match agent {
        RemoteAgent::Codex => {
            // No background server left behind (`--no-daemon` when this codex has it); resume only a rollout that exists.
            let mut s = String::from("ND=; \"$CL\" --help </dev/null 2>/dev/null | command grep -q -- --no-daemon && ND=--no-daemon; ");
            match session {
                Some(id) => {
                    s.push_str(&format!(
                        "R=; command find \"${{CODEX_HOME:-$HOME/.codex}}/sessions\" -name \"rollout-*-{id}.jsonl\" 2>/dev/null | command grep -q . && R=1; "
                    ));
                    s.push_str(&format!("if [ -n \"$R\" ]; then exec \"$CL\" resume {id} $ND{extra}; else exec \"$CL\" $ND{extra}; fi"));
                }
                None => s.push_str(&format!("exec \"$CL\" $ND{extra}")),
            }
            s
        }
        RemoteAgent::Opencode => match session {
            Some(id) => format!("exec \"$CL\" --session {id}{extra}"),
            None => format!("exec \"$CL\"{extra}"),
        },
    }
}

// ---------- learning a pane's conversation (`remote_agent_sessions`) ----------

/// Most conversations listed (newest first).
pub const MAX_LISTED: usize = 60;
/// The answer's cap: 100 rollout heads of 2000 bytes, or opencode's list of at most 500 sessions, in base64.
const MAX_OUT: usize = 2 * 1024 * 1024;

/// The script that lists an agent's conversations of folder `cwd` on the server, for `sh -s` (not inside quotes). The folder
/// goes as base64 (its only variable part); every line taken from a server file goes back as base64. Answers `orchestra:nocwd`,
/// `orchestra:noagent` or `orchestra:ok`, then `C <resolved folder, base64>`, `N <server time, s>` and:
/// - Codex: per recent rollout (`${CODEX_HOME:-~/.codex}/sessions/*/*/*/rollout-*.jsonl`, 100 newest), `J <mtime s>` and
///   the start of its first line (`session_meta`: id, folder and start time come first; at most 2000 bytes), base64.
/// - opencode: `O` and the output of `opencode session list --format json --max-count 500` (stdin closed), base64.
///
/// It runs in `sh -s`, without the server's `.bashrc`: a `CODEX_HOME` or `XDG_DATA_HOME` exported only there is not seen.
pub fn sessions_script(agent: RemoteAgent, cwd: &str) -> Result<String, String> {
    let cwd = crate::remote_launch::validate_remote_cwd(cwd)?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(cwd.as_bytes());
    let mut s = format!(
        r#"c=$(printf '%s' '{b64}' | base64 -d 2>/dev/null) || {{ echo 'orchestra:error'; exit 0; }}
case "$c" in "~") c="$HOME";; "~/"*) c="$HOME/${{c#??}}";; esac
cd -- "$c" 2>/dev/null || {{ echo 'orchestra:nocwd'; exit 0; }}
b() {{ base64 | tr -d '\n'; echo; }}
echo 'orchestra:ok'
echo "C $(pwd -P | b)"
echo "N $(date +%s)"
"#
    );
    match agent {
        RemoteAgent::Codex => s.push_str(
            r#"H="${CODEX_HOME:-$HOME/.codex}/sessions"
[ -d "$H" ] && cd -- "$H" || exit 0
ls -1 -r */*/*/rollout-*.jsonl 2>/dev/null | head -n 100 | while IFS= read -r f; do
  echo "J $(stat -c %Y -- "$f" 2>/dev/null || date -r "$f" +%s 2>/dev/null || echo 0)"
  head -c 2000 -- "$f" 2>/dev/null | head -n 1 | b
done
"#,
        ),
        RemoteAgent::Opencode => s.push_str(
            r#"PATH="$PATH:$HOME/.local/bin:$HOME/.opencode/bin:$HOME/.npm-global/bin:$HOME/.bun/bin"
command -v opencode >/dev/null 2>&1 || { [ -s "$HOME/.nvm/nvm.sh" ] && . "$HOME/.nvm/nvm.sh" >/dev/null 2>&1; }
command -v opencode >/dev/null 2>&1 || { echo 'orchestra:noagent'; exit 0; }
echo O
opencode session list --format json --max-count 500 </dev/null 2>/dev/null | b
"#,
        ),
    }
    Ok(s)
}

/// One conversation of the pane's folder, as the server said (data only). Times in epoch milliseconds, server clock.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentSession {
    pub id: String,
    pub created: Option<i64>,
    pub updated: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentListing {
    /// The folder does not exist on the server.
    pub missing_folder: bool,
    /// The agent is not installed there (opencode; Codex simply has no rollouts).
    pub missing_agent: bool,
    /// The server's clock when it answered (epoch ms), to compare with this computer's.
    pub now: Option<i64>,
    /// Newest first, only the folder's, only valid ids, once each.
    pub sessions: Vec<AgentSession>,
}

fn unb64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD
        .decode(s.trim().as_bytes())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// A JSON string field anywhere in `text` (`"key":"value"`), unescaped. Enough for the first line of a rollout.
fn json_string_field(text: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":\"");
    let start = text.find(&pat)? + pat.len() - 1;
    let bytes = text.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return serde_json::from_str::<String>(&text[start..=i]).ok(),
            _ => i += 1,
        }
    }
    None
}

/// A folder to compare: no trailing slash.
fn norm(p: &str) -> &str {
    let t = p.trim();
    if t.len() > 1 { t.trim_end_matches('/') } else { t }
}

fn finish(mut v: Vec<AgentSession>) -> Vec<AgentSession> {
    let mut seen = std::collections::HashSet::new();
    v.retain(|s| seen.insert(s.id.clone()));
    v.sort_by_key(|s| std::cmp::Reverse(s.updated.or(s.created).unwrap_or(0)));
    v.truncate(MAX_LISTED);
    v
}

/// Reads [`sessions_script`]'s answer strictly: the framing lines are Orchestra's, every server text is base64 and parsed as
/// data; ids are checked with [`is_agent_session`]; only conversations of the resolved folder are kept.
pub fn parse_sessions(agent: RemoteAgent, out: &[u8]) -> Result<AgentListing, String> {
    let text = String::from_utf8_lossy(out);
    let mut lines = text.lines().map(|l| l.trim_end_matches('\r'));
    let mut listing = AgentListing::default();
    loop {
        match lines.next() {
            None => return Err("the server did not answer".into()),
            Some("orchestra:nocwd") => {
                listing.missing_folder = true;
                return Ok(listing);
            }
            Some("orchestra:error") => return Err("the server could not read the folder".into()),
            Some("orchestra:ok") => break,
            Some(_) => {} // a banner before the script's own output
        }
    }
    let mut cwd = String::new();
    let mut found = Vec::new();
    while let Some(line) = lines.next() {
        if line == "orchestra:noagent" {
            listing.missing_agent = true;
        } else if let Some(c) = line.strip_prefix("C ") {
            cwd = unb64(c);
        } else if let Some(n) = line.strip_prefix("N ") {
            listing.now = n.trim().parse::<i64>().ok().filter(|n| *n > 0).map(|n| n * 1000);
        } else if let (RemoteAgent::Codex, Some(m)) = (agent, line.strip_prefix("J ")) {
            let meta = unb64(lines.next().unwrap_or(""));
            if !meta.contains("\"type\":\"session_meta\"") || meta.contains("\"originator\":\"codex_exec\"") || meta.contains("\"source\":\"exec\"") {
                continue;
            }
            let Some(id) = json_string_field(&meta, "id").filter(|i| is_agent_session(agent, i)) else { continue };
            if json_string_field(&meta, "cwd").is_none_or(|c| norm(&c) != norm(&cwd)) {
                continue;
            }
            let created = json_string_field(&meta, "timestamp")
                .and_then(|t| crate::agents::iso_to_epoch(&t))
                .and_then(|t| i64::try_from(t).ok())
                .map(|t| t * 1000);
            let updated = m.trim().parse::<i64>().ok().filter(|m| *m > 0).map(|m| m * 1000);
            found.push(AgentSession { id, created, updated });
        } else if agent == RemoteAgent::Opencode && line == "O" {
            let json = unb64(lines.next().unwrap_or(""));
            #[derive(Deserialize)]
            struct Raw {
                id: String,
                #[serde(default)]
                created: Option<i64>,
                #[serde(default)]
                updated: Option<i64>,
                #[serde(default)]
                directory: String,
            }
            let (Some(a), Some(b)) = (json.find('['), json.rfind(']')) else { continue };
            if b < a {
                continue;
            }
            let all: Vec<Raw> = serde_json::from_str(&json[a..=b]).map_err(|_| "the opencode session list could not be read".to_string())?;
            for r in all {
                if is_agent_session(agent, &r.id) && norm(&r.directory) == norm(&cwd) {
                    found.push(AgentSession { id: r.id, created: r.created.filter(|t| *t > 0), updated: r.updated.filter(|t| *t > 0) });
                }
            }
        }
    }
    listing.sessions = finish(found);
    Ok(listing)
}

/// The conversations of `agent` in folder `cwd` on the host (one `ssh` with no terminal, `sh -s`). `login`: a click of the
/// user's (hibernating by hand): a typed login may be asked for in the app; the automatic looks (after an Enter, before a
/// relaunch, at restore) never ask.
#[tauri::command(async)]
pub fn remote_agent_sessions(dest: crate::remote_metrics::Dest, agent: RemoteAgent, cwd: String, login: Option<bool>) -> Result<AgentListing, String> {
    let script = sessions_script(agent, &cwd)?;
    let (out, truncated) = crate::remote_claude::run(&dest, &script, MAX_OUT, login == Some(true))?;
    if truncated {
        return Err("the server's answer is too large".into());
    }
    parse_sessions(agent, &out)
}

#[cfg(test)]
#[path = "remote_agents_tests.rs"]
mod tests;
