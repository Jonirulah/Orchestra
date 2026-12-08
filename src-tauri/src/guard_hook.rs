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
//!
//! `hook_decide` is the same decision without stdin and stdout: the adapters of other agents (Codex, Antigravity)
//! translate their hook payload to Claude Code's shape, call it and translate the answer back. The receipt is made
//! only from a transcript in Claude Code's format: for any other file the hook says nothing.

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
    let _ = std::panic::catch_unwind(|| run_io(args, &mut std::io::stdin(), &mut std::io::stdout()));
    0
}

/// `run` over any reader and writer (the tests drive the same path the exe takes): a thin wrapper of `hook_decide`.
pub fn run_io(args: &[String], stdin: &mut dyn std::io::Read, stdout: &mut dyn std::io::Write) {
    use std::io::Read;
    let Some(data) = args.get(2).filter(|d| !d.is_empty()) else { return };
    let mut input = String::new();
    if stdin.take(STDIN_MAX).read_to_string(&mut input).is_err() {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(&input) else { return };
    if let Some(out) = hook_decide(&v, Path::new(data)) {
        let _ = stdout.write_all(out.to_string().as_bytes());
    }
}

/// The pure entry point, also for the adapters of other agents (Codex, Antigravity): a hook input in Claude Code's
/// shape in, the hook output in Claude Code's shape out; `None` = say nothing. `dir` is Orchestra's DATA folder (what
/// the exe gets after `--guard-hook`), not a folder inside it.
///
/// The pane of the calling agent is read from `orchestra_pane` of the input or, without it, from `ORCHESTRA_PANE` of
/// the environment. Fails open: any error, odd input or panic gives `None`.
pub fn hook_decide(input: &Value, dir: &Path) -> Option<Value> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decide(input, dir, &staged_diff, pane_of(input).as_deref()))).ok().flatten()
}

/// The pane of the agent whose hook this is.
fn pane_of(input: &Value) -> Option<String> {
    input["orchestra_pane"].as_str().map(str::to_string).or_else(|| std::env::var(crate::si_mode::PANE_ENV).ok())
}

/// `hook_decide` over the text of the input, with any source of the staged diff: the answer as JSON text.
#[cfg(test)]
pub fn handle(input: &str, data: &Path, diff: &dyn Fn(&str, bool) -> Option<String>) -> Option<String> {
    let v: Value = serde_json::from_str(input).ok()?;
    decide(&v, data, diff, pane_of(&v).as_deref()).map(|out| out.to_string())
}

/// The one decision core. `diff(cwd, all)` gives the staged diff; `pane` is the pane of the agent whose hook this is,
/// when it is known.
fn decide(v: &Value, data: &Path, diff: &dyn Fn(&str, bool) -> Option<String>, pane: Option<&str>) -> Option<Value> {
    match v["hook_event_name"].as_str()? {
        "PreToolUse" => pre_tool_use(v, data, diff),
        "PostToolUse" => {
            if !matches!(v["tool_name"].as_str()?, "Agent" | "Task") {
                return None;
            }
            let resp = &v["tool_response"];
            if resp["isAsync"].as_bool() == Some(true) || resp["status"].as_str() == Some("async_launched") {
                // A background agent: its receipt goes with the task notification (UserPromptSubmit).
                return None;
            }
            receipt_context(v, resp["agentId"].as_str()?, data, "PostToolUse", resp["status"].as_str() == Some("completed"), pane)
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
            receipt_context(v, &id, data, "UserPromptSubmit", head.contains("<status>completed</status>"), pane)
        }
        _ => None,
    }
}

/// The receipt of subagent `agent` as context for its parent. `finished`: the harness reported a normal end of the
/// subagent. Nothing when the subagent's transcript is missing or is not in Claude Code's format (another agent's
/// adapter may call this with its own session file).
fn receipt_context(v: &Value, agent: &str, data: &Path, event: &str, finished: bool, pane: Option<&str>) -> Option<Value> {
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
    // The owner's test patterns of the project are read from the data folder.
    ctx.data_dir = Some(data.to_path_buf());
    // Risky edits are looked at when the agent that launched the subagent is in the Super Intelligence mode.
    ctx.risk = pane.and_then(|p| receipt::risk_for(data, Some(p)));
    let r = receipt::for_file(&file, agent, ctx)?;
    Some(json!({ "hookSpecificOutput": { "hookEventName": event, "additionalContext": receipt::render(&r) } }))
}

fn pre_tool_use(v: &Value, data: &Path, diff: &dyn Fn(&str, bool) -> Option<String>) -> Option<Value> {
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

    // The guard rules and the settings and programs agents start with (`<data>/bin`): writes only, judged by the path they
    // resolve to; reading them is never refused. The same barrier as the Super Intelligence hook, which also covers `<data>/si`.
    if crate::si_protect::writes_into(tool, &v["tool_input"], cwd, &[guard::guard_dir(data), data.join("bin")]) {
        let hit = Hit {
            key: "builtin/guard-files".into(),
            id: "guard-files".into(),
            action: "block".into(),
            message: "Orchestra's own settings and guard rules can only be changed by the user (Settings > Rules). Agents can read the rules with the list_rules tool.".into(),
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
    Some(json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "additionalContext": note } }))
}

/// How every refusal of this hook starts (receipt.rs tells a refused call from a failed one by it).
pub const DENY_PREFIX: &str = "Blocked by Orchestra guard rule";

fn deny(h: &Hit) -> Value {
    let reason = format!(
        "{DENY_PREFIX} \"{}\": {} (This rule was set by the user. Do not work around it; if the action is really needed, ask the user.)",
        h.id, h.message
    );
    json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason } })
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
    use std::path::PathBuf;

    const SESSION: &str = "49e11760-8aa3-4639-8473-af7129a4b08c";
    /// Every receipt fixture, as the subagent it was.
    const FIXTURES: [(&str, &str); 8] = [
        ("a0f1c2d3e4b5a6978", include_str!("fixtures/receipt_zero_passed.jsonl")),
        ("a1b2c3d4e5f607182", include_str!("fixtures/receipt_generic_script.jsonl")),
        ("a2c4e6a8c0e2a4c6e", include_str!("fixtures/receipt_erosion_ignore.jsonl")),
        ("a3d5f7b9d1f3b5d7f", include_str!("fixtures/receipt_erosion_deleted.jsonl")),
        ("a4e6a8c0e2a4c6e8a", include_str!("fixtures/receipt_risky_no_consult.jsonl")),
        ("a5f7b9d1f3b5d7f9b", include_str!("fixtures/receipt_erosion_real.jsonl")),
        ("a6a8c0e2a4c6e8a0c", include_str!("fixtures/receipt_erosion_none.jsonl")),
        ("af554b71f2fd5a09d", include_str!("fixtures/receipt_handback.jsonl")),
    ];

    /// A Claude Code config folder with one session whose subagents are the fixtures: (base, data dir, transcript,
    /// subagents folder).
    fn session(tag: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let base = std::env::temp_dir().join(format!("orchestra-hook-{tag}-{}-{n}", std::process::id()));
        let proj = base.join("cfg").join("projects").join("E--repo");
        let subs = proj.join(SESSION).join("subagents");
        std::fs::create_dir_all(&subs).unwrap();
        let transcript = proj.join(format!("{SESSION}.jsonl"));
        std::fs::write(&transcript, "").unwrap();
        for (agent, text) in FIXTURES {
            std::fs::write(subs.join(format!("agent-{agent}.jsonl")), text).unwrap();
        }
        (base.clone(), base.join("data"), transcript, subs)
    }

    /// The hook input when the Agent tool returns.
    fn post(transcript: &Path, agent: &str) -> Value {
        json!({"hook_event_name": "PostToolUse", "tool_name": "Agent", "session_id": SESSION, "transcript_path": transcript.to_string_lossy(),
            "cwd": "E:\\repo", "tool_response": {"status": "completed", "agentId": agent}})
    }

    /// The hook input of the notification that a background subagent ended.
    fn note(transcript: &Path, agent: &str) -> Value {
        json!({"hook_event_name": "UserPromptSubmit", "session_id": SESSION, "transcript_path": transcript.to_string_lossy(),
            "prompt": format!("<task-notification>\n<task-id>{agent}</task-id>\n<status>completed</status>\n</task-notification>")})
    }

    /// What the exe prints for `input` (the path `orchestra.exe --guard-hook <data>` takes, over a buffer).
    fn exe(data: &Path, input: &str) -> String {
        let args = vec!["orchestra.exe".to_string(), guard::HOOK_FLAG.to_string(), data.to_string_lossy().into_owned()];
        let mut out = Vec::new();
        run_io(&args, &mut input.as_bytes(), &mut out);
        String::from_utf8(out).unwrap()
    }

    fn context(v: &Value) -> &str {
        v["hookSpecificOutput"]["additionalContext"].as_str().unwrap_or("")
    }

    #[test]
    fn the_pure_entry_point_and_the_exe_give_the_same_answer_on_every_fixture() {
        let (base, data, transcript, _) = session("same");
        for (agent, _) in FIXTURES {
            for (input, event) in [(post(&transcript, agent), "PostToolUse"), (note(&transcript, agent), "UserPromptSubmit")] {
                let pure = hook_decide(&input, &data).unwrap_or_else(|| panic!("no answer for {agent} on {event}"));
                assert_eq!(pure["hookSpecificOutput"]["hookEventName"], event);
                assert!(context(&pure).starts_with(&format!("[Orchestra receipt for subagent {agent} ")), "{pure}");
                assert!(context(&pure).lines().count() <= 9, "{pure}");
                assert_eq!(exe(&data, &input.to_string()), pure.to_string(), "{agent} on {event}");
            }
        }
        // Guard rules: the same refusal through both.
        std::fs::create_dir_all(data.join("guard")).unwrap();
        let rules = json!({"rules": [{"id": "no-push", "enabled": true, "action": "block", "message": "No pushes from agents.", "when": {"tool": "Bash", "command": "git\\s+push"}}]});
        std::fs::write(data.join("guard").join("rules.json"), rules.to_string()).unwrap();
        let push = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "session_id": SESSION, "cwd": "E:\\repo", "tool_input": {"command": "git push origin main"}});
        // The owner's lists (rules, and the project's test patterns) are not for agents to write.
        let own = json!({"hook_event_name": "PreToolUse", "tool_name": "Write", "session_id": SESSION, "cwd": "E:\\repo",
            "tool_input": {"file_path": data.join("guard").join("projects").join("repo.json").to_string_lossy(), "content": "{\"testPatterns\": [\".\"]}"}});
        for input in [push, own] {
            let pure = hook_decide(&input, &data).unwrap_or_else(|| panic!("no answer for {input}"));
            assert_eq!(pure["hookSpecificOutput"]["permissionDecision"], "deny", "{pure}");
            assert!(pure["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().starts_with(DENY_PREFIX));
            assert_eq!(exe(&data, &input.to_string()), pure.to_string());
        }
        // Nothing to say: `None`, and not a byte on stdout.
        let read = json!({"hook_event_name": "PreToolUse", "tool_name": "Read", "session_id": SESSION, "cwd": "E:\\repo", "tool_input": {"file_path": "E:\\repo\\a.rs"}});
        for input in [read, json!({"hook_event_name": "Stop", "session_id": SESSION}), json!({}), json!(null), json!([1, 2]), json!("PreToolUse")] {
            assert_eq!(hook_decide(&input, &data), None, "{input}");
            assert_eq!(exe(&data, &input.to_string()), "", "{input}");
        }
        assert_eq!(exe(&data, "not json"), "");
        assert_eq!(exe(&data, ""), "");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Receipts are read from Claude Code's subagent transcripts. Whatever else sits at that path (another agent's
    /// session file handed over by an adapter, a file of something else): no receipt, no output, no error.
    #[test]
    fn a_transcript_that_is_not_claude_codes_gets_no_receipt() {
        let (base, data, transcript, subs) = session("foreign");
        let line = |v: Value| v.to_string();
        let codex = [
            line(json!({"timestamp": "2026-12-08T04:00:00.000Z", "type": "session_meta", "payload": {"id": "0199a", "cwd": "E:\\repo", "originator": "codex_cli_rs"}})),
            line(json!({"timestamp": "2026-12-08T04:00:01.000Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "Run the tests."}]}})),
            line(json!({"timestamp": "2026-12-08T04:00:02.000Z", "type": "response_item", "payload": {"type": "function_call", "name": "shell", "arguments": "{\"command\":[\"cargo\",\"test\"]}", "call_id": "call_1"}})),
            line(json!({"timestamp": "2026-12-08T04:00:09.000Z", "type": "response_item", "payload": {"type": "function_call_output", "call_id": "call_1", "output": "test result: ok. 3 passed; 0 failed"}})),
        ]
        .join("\n");
        let gemini = json!({"sessionId": "b7c1", "projectHash": "9f", "startTime": "2026-12-08T04:00:00.000Z", "messages": [
            {"id": "m1", "type": "user", "content": "Run the tests."},
            {"id": "m2", "type": "gemini", "content": "Done.", "toolCalls": [{"name": "run_shell_command", "args": {"command": "npm test"}, "status": "success"}]},
        ]})
        .to_string();
        let cases = [("codexlike", codex.as_str()), ("geminilike", gemini.as_str()), ("plaintext", "not a transcript\nat all"), ("emptyfile", ""), ("jsonarray", "[1, 2, 3]"), ("binary", "\u{0}\u{1}\u{2}{\"type\":")];
        for (agent, text) in cases {
            std::fs::write(subs.join(format!("agent-{agent}.jsonl")), text).unwrap();
            for input in [post(&transcript, agent), note(&transcript, agent)] {
                assert_eq!(hook_decide(&input, &data), None, "{agent}");
                assert_eq!(exe(&data, &input.to_string()), "", "{agent}");
            }
        }
        // The folder is right: a Claude Code transcript next to them gets its receipt.
        assert!(context(&hook_decide(&post(&transcript, "af554b71f2fd5a09d"), &data).unwrap()).starts_with("[Orchestra receipt for subagent af554b71f2fd5a09d "));
        // No transcript at that path, or no path at all.
        assert_eq!(hook_decide(&post(&base.join("nowhere").join("x.jsonl"), "af554b71f2fd5a09d"), &data), None);
        let mut no_path = post(&transcript, "af554b71f2fd5a09d");
        no_path.as_object_mut().unwrap().remove("transcript_path");
        assert_eq!(hook_decide(&no_path, &data), None);
        assert_eq!(exe(&data, &no_path.to_string()), "");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The owner's list in `guard/projects/<name>.json` says which of the project's scripts are test runs.
    #[test]
    fn the_owners_project_patterns_reach_the_receipt_of_the_hook() {
        let (base, data, transcript, _) = session("patterns");
        let text = || context(&hook_decide(&post(&transcript, "a1b2c3d4e5f607182"), &data).unwrap()).to_string();
        let before = text();
        assert!(before.contains("- no test or build command recognised"), "{before}");
        assert!(before.contains("not counted as a test: `bash tools/release/test_release_tools.sh"), "{before}");
        let projects = data.join("guard").join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let file = |project: &str| json!({"project": project, "rules": [], "testPatterns": [{"command": "test_release_tools\\.sh", "kind": "test", "evidence": "(?m)^PASS T\\d+ "}]}).to_string();
        std::fs::write(projects.join("repo.json"), file("E:/repo")).unwrap();
        let after = text();
        assert!(after.contains("- tests/builds: 1 run(s): 1 passed, 0 failed, 0 unknown."), "{after}");
        assert!(!after.contains("not counted as a test") && !after.contains("WARNING"), "{after}");
        // The list of another project says nothing about this one.
        std::fs::write(projects.join("repo.json"), file("E:/elsewhere")).unwrap();
        assert_eq!(text(), before);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Risky edits are a matter of the Super Intelligence mode: the line is there only when the agent that launched the
    /// subagent is in it, and the risk paths are the ones the mode's own config holds.
    #[test]
    fn the_risky_line_needs_the_launching_agent_in_the_super_intelligence_mode() {
        let (base, data, transcript, _) = session("si");
        let input = post(&transcript, "a4e6a8c0e2a4c6e8a");
        let text = |pane: Option<&str>| context(&decide(&input, &data, &|_, _| None, pane).unwrap()).to_string();
        // The mode is on for no pane.
        assert!(!text(Some("p-1")).contains("UNVALIDATED"));
        std::fs::create_dir_all(data.join("si")).unwrap();
        std::fs::write(data.join("si").join("config.json"), json!({"panes": {"p-1": "consult"}}).to_string()).unwrap();
        let on = text(Some("p-1"));
        assert!(on.contains("\n- UNVALIDATED risky-edits: 1 file(s) "), "{on}");
        assert!(on.contains("server/net/src/server.rs") && !on.contains("addon_api"), "{on}");
        assert!(on.lines().count() <= 9, "{on}");
        for pane in [Some("p-2"), None, Some(""), Some("../p-1"), Some("P-1")] {
            assert!(!text(pane).contains("UNVALIDATED"), "{pane:?}");
        }
        // An adapter names the pane in the input (the hook of Claude Code has it in its environment).
        let mut named = input.clone();
        named["orchestra_pane"] = json!("p-1");
        let pure = hook_decide(&named, &data).unwrap();
        assert!(context(&pure).contains("\n- UNVALIDATED risky-edits: 1 file(s) "), "{pure}");
        assert_eq!(exe(&data, &named.to_string()), pure.to_string());
        named["orchestra_pane"] = json!("p-2");
        assert!(!context(&hook_decide(&named, &data).unwrap()).contains("UNVALIDATED"));
        // The risk paths are the owner's, from the file the mode reads.
        std::fs::write(data.join("si").join("config.json"), json!({"panes": {"p-1": "max"}, "globs": ["**/addon_api/**"]}).to_string()).unwrap();
        let own = text(Some("p-1"));
        assert!(own.contains("- UNVALIDATED risky-edits: 1 file(s) ") && own.contains("server/addon_api/src/lib.rs") && !own.contains("server/net/src/server.rs"), "{own}");
        let _ = std::fs::remove_dir_all(&base);
    }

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
