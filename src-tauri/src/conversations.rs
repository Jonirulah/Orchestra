//! The saved Claude Code conversations of one folder, on this computer or on an SSH host, for the conversation picker (plan F3.5).
//!
//! Claude Code keeps each conversation in `<config dir>/projects/<encoded folder>/<id>.jsonl`, where the encoded folder is the
//! absolute path with every character that is not an ASCII letter or digit turned into `-` (`/home/y/app` -> `-home-y-app`,
//! `C:\Users\y` -> `C--Users-y`). The picker shows, per conversation: its id (the file name, a session UUID), when it was last
//! written, the name `/rename` gave it (the last `custom-title` line), the title Claude gave it (the last `ai-title` line; older
//! versions wrote a `summary` line) and the first prompt.
//!
//! - **Here**: `dir` must be the folder of an account saved in `state.json` (same rule as `claude_session_exists`), so the window
//!   can't make the backend list arbitrary folders; the encoded folder name can only hold letters, digits and `-`, so it can't
//!   leave `<dir>/projects`. Only the head and the tail of each file are read (never the whole transcript), and only the newest
//!   [`MAX_LISTED`] files.
//! - **On a host**: the same no-terminal `ssh` as `remote_claude.rs` (constant remote command `sh -s`, script on stdin). The folder
//!   (checked like the launch's, `validate_remote_cwd`) travels base64-encoded and is decoded on the server; every line the script
//!   prints from a transcript is base64 too, so a transcript can't fake the framing. Parsed here as data, capped.
//!
//! Adapted from Whip's `conversations.rs` (same author); written fresh for Orchestra.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use base64::Engine as _;
use serde::Serialize;
use serde_json::Value;

use crate::remote_metrics::Dest;

/// Most conversations listed (the newest ones).
pub const MAX_LISTED: usize = 60;
/// Bytes read from the start and from the end of each transcript here.
const HEAD_BYTES: u64 = 256 * 1024;
const TAIL_BYTES: u64 = 128 * 1024;
/// Longest text shown (characters).
const MAX_TEXT: usize = 200;
const MAX_REMOTE_OUT: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    /// Session UUID (lowercase), the file name.
    pub id: String,
    /// Last written, epoch milliseconds.
    pub modified: Option<i64>,
    /// The name `/rename` gave it (the last one wins).
    pub custom_title: Option<String>,
    /// Claude's own summary line, when there is one.
    pub summary: Option<String>,
    /// The first prompt, cleaned and cut.
    pub first_prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub conversations: Vec<Conversation>,
    /// On a host: the folder does not exist there.
    pub missing_folder: bool,
}

/// The folder name Claude Code uses under `projects/`.
pub fn encode_project_path(path: &str) -> String {
    path.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Control characters out, whitespace collapsed, `<tag>…</tag>` blocks Claude adds to a prompt (IDE context, command output) out,
/// cut to [`MAX_TEXT`]. `None` when nothing is left.
fn clean_text(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = s;
    // Drop leading `<something>…</something>` blocks (system reminders, command wrappers) that hide the real prompt.
    loop {
        let t = rest.trim_start();
        let Some(inner) = t.strip_prefix('<') else { break };
        let Some(end) = inner.find('>') else { break };
        let tag = &inner[..end];
        if tag.is_empty() || !tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            break;
        }
        let close = format!("</{tag}>");
        match t.find(&close) {
            Some(i) => rest = &t[i + close.len()..],
            None => break,
        }
    }
    let invisible = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    for c in rest.chars() {
        if invisible(c) {
            continue;
        }
        let c = if c.is_control() { ' ' } else { c };
        if c == ' ' && out.ends_with(' ') {
            continue;
        }
        out.push(c);
    }
    let t = out.trim();
    if t.is_empty() {
        return None;
    }
    let cut: String = t.chars().take(MAX_TEXT).collect();
    Some(if t.chars().count() > MAX_TEXT { format!("{}…", cut.trim_end()) } else { cut })
}

/// The text of a user message line (`"type":"user"` with a string content or text parts). Tool results are not prompts.
fn user_text(v: &Value) -> Option<String> {
    if v.get("type")?.as_str()? != "user" || v.get("isMeta").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let content = v.get("message")?.get("content")?;
    if let Some(s) = content.as_str() {
        return clean_text(s);
    }
    content
        .as_array()?
        .iter()
        .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
        .find_map(|p| p.get("text").and_then(Value::as_str).and_then(clean_text))
}

/// A user line cut by a byte cap is no longer JSON: its first `"content":"…` string is read by hand (JSON escapes undone).
/// Only for a line known to be a user message (the remote script's first `"type":"user"` line).
fn loose_user_text(line: &str) -> Option<String> {
    // Claude writes `"message":{"role":"user","content":"…"`: anchored there, never on a tool result's content.
    const ANCHOR: &str = "\"role\":\"user\",\"content\":\"";
    let start = line.find(ANCHOR)? + ANCHOR.len();
    let mut out = String::new();
    let mut chars = line[start..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n' | 'r' | 't') => out.push(' '),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                }
                Some(other) => out.push(other),
                None => break,
            },
            c => out.push(c),
        }
        if out.len() > 4 * MAX_TEXT {
            break;
        }
    }
    clean_text(&out)
}

/// What one transcript line tells: a summary, a `/rename`, the first prompt.
#[derive(Default)]
struct Scan {
    summary: Option<String>,
    /// The title Claude gives the conversation (`ai-title`, rewritten as it goes: the last one wins).
    ai_title: Option<String>,
    custom_title: Option<String>,
    first_prompt: Option<String>,
}

impl Scan {
    /// `user`: the line is known to be a user message (then a line cut by a cap is still read).
    fn line(&mut self, line: &str, user: bool) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            if user && self.first_prompt.is_none() {
                self.first_prompt = loose_user_text(line);
            }
            return;
        };
        match v.get("type").and_then(Value::as_str) {
            Some("summary") if self.summary.is_none() => self.summary = v.get("summary").and_then(Value::as_str).and_then(clean_text),
            Some("ai-title") => {
                if let Some(t) = v.get("aiTitle").and_then(Value::as_str).and_then(clean_text) {
                    self.ai_title = Some(t);
                }
            }
            Some("custom-title") => {
                if let Some(t) = v.get("customTitle").and_then(Value::as_str).and_then(clean_text) {
                    self.custom_title = Some(t);
                }
            }
            Some("user") if self.first_prompt.is_none() => self.first_prompt = user_text(&v),
            _ => {}
        }
    }
}

/// Head and tail of a transcript here: the first prompt and summary are near the start, the last `/rename` may be anywhere
/// (the tail is read too, after the head, so the later one wins). A line cut at either edge is dropped.
fn scan_file(path: &Path) -> Scan {
    let mut scan = Scan::default();
    let Ok(mut f) = std::fs::File::open(path) else { return scan };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut head = Vec::new();
    let _ = (&mut f).take(HEAD_BYTES).read_to_end(&mut head);
    let head = String::from_utf8_lossy(&head);
    let mut lines: Vec<&str> = head.split('\n').collect();
    if len > HEAD_BYTES {
        lines.pop(); // cut by the cap
    }
    for l in lines {
        scan.line(l, false);
    }
    if len > HEAD_BYTES {
        let from = len.saturating_sub(TAIL_BYTES).max(HEAD_BYTES);
        let mut tail = Vec::new();
        if f.seek(SeekFrom::Start(from)).is_ok() && f.take(TAIL_BYTES).read_to_end(&mut tail).is_ok() {
            let tail = String::from_utf8_lossy(&tail);
            // The first line may be cut; only the title lines (`/rename`, Claude's own) matter here.
            for l in tail.split('\n').skip(1).filter(|l| l.contains("\"custom-title\"") || l.contains("\"ai-title\"")) {
                scan.line(l, false);
            }
        }
    }
    scan
}

/// The conversations of `cwd` in the account folder `dir` (already checked to be an account's).
pub fn list_local(dir: &Path, cwd: &str) -> Listing {
    let folder = dir.join("projects").join(encode_project_path(cwd.trim().trim_end_matches(['\\', '/'])));
    let Ok(entries) = std::fs::read_dir(&folder) else { return Listing::default() };
    let mut files: Vec<(std::path::PathBuf, String, Option<i64>)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let path = e.path();
            let id = path.file_name()?.to_str()?.strip_suffix(".jsonl")?.to_string();
            if !crate::agents::is_session_id(&id) || !e.file_type().ok()?.is_file() {
                return None;
            }
            let modified = e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as i64);
            Some((path, id, modified))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.2));
    files.truncate(MAX_LISTED);
    let conversations = files
        .into_iter()
        .map(|(path, id, modified)| {
            let s = scan_file(&path);
            Conversation { id, modified, custom_title: s.custom_title, summary: s.ai_title.or(s.summary), first_prompt: s.first_prompt }
        })
        .collect();
    Listing { conversations, missing_folder: false }
}

/// Saved conversations of a folder of this computer, in the folder of a saved Claude account.
#[tauri::command]
pub async fn claude_conversations(app: tauri::AppHandle, dir: String, cwd: String) -> Result<Listing, String> {
    let state = std::fs::read_to_string(crate::store::state_path(&app)?).unwrap_or_default();
    if !crate::store::is_account_dir(&state, &dir) || !Path::new(dir.trim()).is_absolute() {
        return Err("not an account folder".into());
    }
    let cwd = cwd.trim().to_string();
    if cwd.is_empty() || cwd.len() > 1024 || cwd.chars().any(char::is_control) {
        return Err("invalid folder".into());
    }
    tauri::async_runtime::spawn_blocking(move || list_local(Path::new(dir.trim()), &cwd)).await.map_err(|e| e.to_string())
}

// ---------- on a host ----------

/// The listing script for a folder on the host. The folder (checked) is the only variable part, and only as base64.
pub fn remote_script(cwd: &str) -> Result<String, String> {
    let cwd = crate::remote_launch::validate_remote_cwd(cwd)?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(cwd.as_bytes());
    Ok(format!(
        r#"c=$(printf '%s' '{b64}' | base64 -d 2>/dev/null) || {{ echo 'orchestra:error'; exit 0; }}
case "$c" in "~") c="$HOME";; "~/"*) c="$HOME/${{c#??}}";; esac
cd -- "$c" 2>/dev/null || {{ echo 'orchestra:nocwd'; exit 0; }}
P=$(pwd -P | sed 's/[^A-Za-z0-9]/-/g'); D="$HOME/.claude/projects/$P"
echo 'orchestra:ok'
[ -d "$D" ] && cd -- "$D" || exit 0
b() {{ base64 | tr -d '\n'; echo; }}
ls -t 2>/dev/null | grep '^[0-9a-f-]*[.]jsonl$' | head -n {MAX_LISTED} | while IFS= read -r f; do
  echo "J ${{f%.jsonl}} $(stat -c %Y -- "$f" 2>/dev/null || date -r "$f" +%s 2>/dev/null || echo 0)"
  {{ head -c {HEAD_BYTES} -- "$f"; tail -c {TAIL_BYTES} -- "$f"; }} 2>/dev/null | grep -E '"type":"(summary|ai-title|custom-title)"' | tail -n 6 | head -c 12000 | b
  head -c {HEAD_BYTES} -- "$f" 2>/dev/null | grep -m1 -F '"type":"user"' | head -c 12000 | b
done
"#
    ))
}

fn unb64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD
        .decode(s.trim().as_bytes())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// Reads [`remote_script`]'s answer: `orchestra:ok` / `orchestra:nocwd`, then per conversation `J <id> <mtime s>` and two
/// base64 lines: the title lines (`summary`, `ai-title`, `custom-title`, from the head and the tail of the file, in order) and
/// the first user line.
pub fn parse_remote(out: &[u8]) -> Result<Listing, String> {
    let text = String::from_utf8_lossy(out);
    let mut lines = text.lines();
    loop {
        match lines.next().map(str::trim) {
            Some("orchestra:ok") => break,
            Some("orchestra:nocwd") => return Ok(Listing { conversations: vec![], missing_folder: true }),
            Some("orchestra:error") => return Err("unexpected answer from the server".into()),
            Some(_) => continue, // a login banner
            None => return Err("unexpected answer from the server".into()),
        }
    }
    let mut conversations: Vec<Conversation> = Vec::new();
    while let Some(line) = lines.next() {
        let Some(rest) = line.strip_prefix("J ") else { continue };
        let mut parts = rest.split_whitespace();
        let id = parts.next().unwrap_or("");
        let mtime = parts.next().and_then(|m| m.parse::<i64>().ok()).filter(|m| *m > 0);
        let fields: Vec<String> = (0..2).map(|_| lines.next().map(unb64).unwrap_or_default()).collect();
        if !crate::agents::is_session_id(id) || conversations.iter().any(|c| c.id == id) || conversations.len() >= MAX_LISTED {
            continue;
        }
        let mut s = Scan::default();
        for l in fields[0].split('\n') {
            s.line(l, false);
        }
        s.line(&fields[1], true);
        conversations.push(Conversation {
            id: id.to_string(),
            modified: mtime.map(|m| m * 1000),
            custom_title: s.custom_title,
            summary: s.ai_title.or(s.summary),
            first_prompt: s.first_prompt,
        });
    }
    conversations.sort_by_key(|c| std::cmp::Reverse(c.modified));
    Ok(Listing { conversations, missing_folder: false })
}

/// Saved conversations of a folder on a host (one `ssh`, no terminal).
#[tauri::command(async)]
pub fn remote_conversations(dest: Dest, cwd: String) -> Result<Listing, String> {
    let script = remote_script(&cwd)?;
    // A call the user started (the picker): a typed login may be asked for in the app, as for the card's reads.
    let (out, truncated) = crate::remote_claude::run(&dest, &script, MAX_REMOTE_OUT, true)?;
    if truncated {
        return Err("the server's answer is too large".into());
    }
    parse_remote(&out)
}

#[cfg(test)]
#[path = "conversations_tests.rs"]
mod tests;
