//! This exe run as a Claude Code hook: `orchestra.exe --guard-hook <data dir>` (like the askpass mode: no window, it
//! answers on stdout and exits). One entry point for three events, all decided by deterministic code:
//!
//! - `PreToolUse` (any tool): the user's guard rules. `block` → `permissionDecision: "deny"` with the reason;
//!   `warn` → `additionalContext` with the note. Also refuses agent writes to the rules folder.
//! - `PostToolUse` of `Agent`/`Task`: the receipt of the subagent that just returned, as `additionalContext` for the
//!   parent (verified with Claude Code 2.1.339: the parent model reads it right after the tool result).
//! - `UserPromptSubmit` whose prompt is a `<task-notification>` of a background subagent: its receipt, same way.
//!   (`SubagentStop` is NOT used: its context goes to the subagent, not to the parent, and makes it run again.)
//!
//! Fail OPEN: on any error, odd input or panic the hook prints nothing and exits 0, so the tool call goes on as if
//! Orchestra were not there. It never writes outside `<data>/guard`.

use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::guard::{self, Event, Hit};
use crate::receipt;

const STDIN_MAX: u64 = 8 * 1024 * 1024;
const DIFF_MAX: usize = 4 * 1024 * 1024;

pub fn is_hook_invocation(args: &[String]) -> bool {
    args.get(1).map(String::as_str) == Some(guard::HOOK_FLAG)
}

/// Entry point from `main`. Always exit code 0.
pub fn run(args: &[String]) -> i32 {
    std::panic::set_hook(Box::new(|_| {}));
    let _ = std::panic::catch_unwind(|| {
        use std::io::{Read, Write};
        let Some(data) = args.get(2).filter(|d| !d.is_empty()) else { return };
        let mut input = String::new();
        if std::io::stdin().take(STDIN_MAX).read_to_string(&mut input).is_err() {
            return;
        }
        if let Some(out) = handle(&input, Path::new(data), &staged_diff) {
            let _ = std::io::stdout().write_all(out.as_bytes());
        }
    });
    0
}

/// The hook's answer (JSON for stdout) or `None` = say nothing. `diff(cwd, all)` gives the staged diff.
pub fn handle(input: &str, data: &Path, diff: &dyn Fn(&str, bool) -> Option<String>) -> Option<String> {
    let v: Value = serde_json::from_str(input).ok()?;
    match v["hook_event_name"].as_str()? {
        "PreToolUse" => pre_tool_use(&v, data, diff),
        "PostToolUse" => {
            if !matches!(v["tool_name"].as_str()?, "Agent" | "Task") {
                return None;
            }
            let resp = &v["tool_response"];
            if resp["isAsync"].as_bool() == Some(true) || resp["status"].as_str() == Some("async_launched") {
                // A background agent: its receipt goes with the task notification (UserPromptSubmit).
                return None;
            }
            receipt_context(&v, resp["agentId"].as_str()?, data, "PostToolUse", resp["status"].as_str() == Some("completed"))
        }
        "UserPromptSubmit" => {
            let prompt = v["prompt"].as_str()?;
            if !prompt.trim_start().starts_with("<task-notification>") {
                return None;
            }
            static R: OnceLock<Regex> = OnceLock::new();
            let r = R.get_or_init(|| Regex::new(r"<task-id>([A-Za-z0-9_-]{1,64})</task-id>").expect("static regex"));
            let head: String = prompt.chars().take(2000).collect();
            let id = r.captures(&head)?.get(1)?.as_str().to_string();
            receipt_context(&v, &id, data, "UserPromptSubmit", head.contains("<status>completed</status>"))
        }
        _ => None,
    }
}

/// Entry point for the adapters of other agents (`agent_hook.rs`): a Claude-Code-shaped hook input in, the
/// Claude-Code-shaped hook output out (`None` = say nothing). `dir` = the data folder `--guard-hook` takes.
pub fn hook_decide(input: &Value, dir: &Path) -> Option<Value> {
    serde_json::from_str(&handle(&input.to_string(), dir, &staged_diff)?).ok()
}

/// `finished`: the harness reported a normal end of the subagent.
fn receipt_context(v: &Value, agent: &str, data: &Path, event: &str, finished: bool) -> Option<String> {
    let cfg = guard::load_config(data);
    if !cfg.receipts {
        return None;
    }
    let file = receipt::sub_file(Path::new(v["transcript_path"].as_str()?), v["session_id"].as_str()?, agent).ok()?;
    if !file.is_file() {
        return None;
    }
    let mut ctx = receipt::machine_ctx();
    ctx.extra_tests = cfg.test_patterns;
    ctx.ignore_edits = cfg.ignore_edits;
    ctx.finished = finished;
    let r = receipt::for_file(&file, agent, ctx)?;
    Some(json!({ "hookSpecificOutput": { "hookEventName": event, "additionalContext": receipt::render(&r) } }).to_string())
}

fn pre_tool_use(v: &Value, data: &Path, diff: &dyn Fn(&str, bool) -> Option<String>) -> Option<String> {
    let cfg = guard::load_config(data);
    if !cfg.rules {
        return None;
    }
    let tool = v["tool_name"].as_str()?;
    let cwd = v["cwd"].as_str().unwrap_or("");
    let session = v["session_id"].as_str().unwrap_or("");
    let agent = v["agent_id"].as_str().unwrap_or("");
    let ev = Event { tool, input: &v["tool_input"], cwd };
    let what = || {
        let raw = ev.input["command"].as_str().or_else(|| ev.input["file_path"].as_str()).or_else(|| ev.input["notebook_path"].as_str()).unwrap_or("");
        receipt::scrub(raw, &receipt::machine_ctx(), 160)
    };

    if guard::touches_guard_dir(&ev, data) {
        let hit = Hit {
            key: "builtin/guard-files".into(),
            id: "guard-files".into(),
            action: "block".into(),
            message: "Orchestra's guard rules can only be changed by the user (Settings > Rules). Agents can read them with the list_rules tool.".into(),
            scope: "builtin".into(),
        };
        guard::record(data, session, agent, tool, &what(), &[&hit]);
        return Some(deny(&hit));
    }

    let (rules, _) = guard::load_rules(data);
    if rules.is_empty() {
        return None;
    }
    let fired = guard::fired_in_session(data, session, agent);
    let today = crate::mcp::rfc3339_utc(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis());
    let all = ev.input["command"].as_str().is_some_and(commit_all);
    let d = guard::evaluate(&rules, &ev, &fired, &today[..10], &|| diff(cwd, all));
    let hits = d.hits();
    if hits.is_empty() {
        return None;
    }
    guard::record(data, session, agent, tool, &what(), &hits);
    if let Some(b) = &d.block {
        return Some(deny(b));
    }
    let note = d.warns.iter().map(|h| format!("Orchestra guard rule \"{}\" (a note set by the user, fired by this tool call): {}", h.id, h.message)).collect::<Vec<_>>().join("\n");
    Some(json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "additionalContext": note } }).to_string())
}

/// How every refusal of this hook starts (receipt.rs tells a refused call from a failed one by it).
pub const DENY_PREFIX: &str = "Blocked by Orchestra guard rule";

fn deny(h: &Hit) -> String {
    let reason = format!(
        "{DENY_PREFIX} \"{}\": {} (This rule was set by the user. Do not work around it; if the action is really needed, ask the user.)",
        h.id, h.message
    );
    json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason } }).to_string()
}

/// `git commit -a` / `-am` / `--all`: the commit also takes unstaged changes of tracked files.
fn commit_all(cmd: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\bcommit\b.*\s(?:--all\b|-[a-zA-Z]*a[a-zA-Z]*\b)").expect("static regex")).is_match(cmd)
}

/// Staged diff of the repo at `cwd` (with `all`, also unstaged changes of tracked files). `None` on any problem or
/// after 3 s: the `diff` condition then does not match (fail open).
fn staged_diff(cwd: &str, all: bool) -> Option<String> {
    if cwd.is_empty() || !Path::new(cwd).is_dir() {
        return None;
    }
    let mut c = std::process::Command::new("git");
    c.arg("-C").arg(cwd).args(["diff", "--no-color", "--no-ext-diff", "-U0"]).arg(if all { "HEAD" } else { "--cached" });
    c.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(c.output());
    });
    let out = rx.recv_timeout(std::time::Duration::from_secs(3)).ok()?.ok()?;
    if !out.status.success() {
        return None;
    }
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.len() > DIFF_MAX {
        let mut cut = DIFF_MAX;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_all_flag_is_detected() {
        assert!(commit_all("git commit -am \"x\""));
        assert!(commit_all("git commit --all -m x"));
        assert!(commit_all("git commit -a"));
        assert!(!commit_all("git commit -m \"a b\""));
        assert!(!commit_all("git add -A"));
    }

    #[test]
    fn only_the_hook_flag_selects_hook_mode() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(is_hook_invocation(&a(&["orchestra.exe", "--guard-hook", "C:/data"])));
        assert!(!is_hook_invocation(&a(&["orchestra.exe"])));
        assert!(!is_hook_invocation(&a(&["orchestra.exe", "--askpass"])));
    }
}
