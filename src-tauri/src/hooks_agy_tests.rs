use super::*;
use serde_json::json;
use std::sync::{Mutex, MutexGuard};

/// The Super Intelligence core reads the pane from the process environment (`ORCHESTRA_PANE`): one test at a time.
static ENV_LOCK: Mutex<()> = Mutex::new(());

const CONV: &str = "3cd9bd23-534d-448e-a6d1-0cfe0d4a4d6a";
const SUB: &str = "7a1e0c55-0000-4000-8000-00000000beef";
const REPO: &str = "C:\\work\\repo";

fn tmpdir(tag: &str) -> PathBuf {
    let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orchestra-agy-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A data folder with one pane at `level`, and the real decision cores.
struct Rig {
    data: PathBuf,
    pane: String,
    env: HookEnv,
    _lock: MutexGuard<'static, ()>,
}

impl Rig {
    fn new(tag: &str, level: Level) -> Rig {
        let lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let data = tmpdir(tag);
        let pane = format!("p-{tag}");
        let mut cfg = si_mode::Config::default();
        if level != Level::Off {
            cfg.panes.insert(pane.clone(), level);
        }
        si_mode::write_config(&data.join("si"), &cfg).unwrap();
        std::env::set_var(si_mode::PANE_ENV, &pane);
        let env = HookEnv { marker: Some(KIND.into()), pane: Some(pane.clone()), advisor: false };
        Rig { data, pane, env, _lock: lock }
    }

    fn rules(&self, rules: Value) {
        std::fs::create_dir_all(self.data.join("guard")).unwrap();
        std::fs::write(self.data.join("guard").join("rules.json"), json!({ "version": 1, "rules": rules }).to_string()).unwrap();
    }

    fn call_as(&self, env: &HookEnv, event: &str, payload: &Value) -> Option<Value> {
        let cores = Cores { si: &si_mode::hook_decide, guard: &crate::guard_hook::hook_decide };
        handle(event, &payload.to_string(), &self.data, env, &cores).map(|s| serde_json::from_str(&s).expect("the hook prints JSON"))
    }

    fn call(&self, event: &str, payload: &Value) -> Option<Value> {
        self.call_as(&self.env, event, payload)
    }

    fn journal(&self) -> String {
        std::fs::read_to_string(state_dir(&self.data).join(format!("{CONV}.jsonl"))).unwrap_or_default()
    }

    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.data.join("si").join("hook.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .map(|v| format!("{}:{}", v["event"].as_str().unwrap_or(""), v["decision"].as_str().unwrap_or("")))
            .collect()
    }
}

// ---------- agy payloads (hooks.md shapes; the fixtures below are the real ones) ----------

fn common(event: &str, conv: &str) -> Value {
    json!({
        "hookEventName": event, "conversationId": conv, "rootConversationId": CONV, "cwd": REPO, "workspacePaths": [REPO],
        "modelName": "gemini-4-hydrogen-low", "lastUserInput": "do it", "artifactDirectoryPath": "C:\\none",
        "transcriptPath": "C:\\none\\transcript_full.jsonl",
    })
}
fn pre_inv(n: u64) -> Value {
    let mut v = common("PreInvocation", CONV);
    v["invocationNum"] = json!(n);
    v["initialNumSteps"] = json!(1);
    v
}
fn pre_tool(id: &str, name: &str, args: Value) -> Value {
    let mut v = common("PreToolUse", CONV);
    v["toolCall"] = json!({ "id": id, "name": name, "args": args });
    v["stepIdx"] = json!(3);
    v
}
fn post_tool(id: &str, name: &str, args: Value, error: Option<&str>) -> Value {
    let mut v = pre_tool(id, name, args);
    v["hookEventName"] = json!("PostToolUse");
    if let Some(e) = error {
        v["error"] = json!(e);
    }
    v
}
fn stop_with(reason: &str, continuation: bool, error: &str) -> Value {
    let mut v = common("Stop", CONV);
    v["terminationReason"] = json!(reason);
    v["executionNum"] = json!(0);
    v["fullyIdle"] = json!(true);
    v["continuationActive"] = json!(continuation);
    v["error"] = json!(error);
    v
}
fn stop() -> Value {
    stop_with("NO_TOOL_CALL", false, "")
}
fn write_args(path: &str, content: &str) -> Value {
    json!({ "TargetFile": path, "CodeContent": content, "Overwrite": true })
}
fn so_ask(extra: Value) -> Value {
    let mut a = json!({ "question": "Is this change right?" });
    for (k, v) in extra.as_object().into_iter().flatten() {
        a[k] = v.clone();
    }
    json!({ "ServerName": "second-opinion", "ToolName": "ask", "Arguments": a })
}

impl Rig {
    /// A tool call that runs: PreToolUse (must not be refused) and PostToolUse.
    fn tool(&self, id: &str, name: &str, args: Value) {
        assert_eq!(self.call("PreToolUse", &pre_tool(id, name, args.clone())), None, "{name} must not be refused");
        assert_eq!(self.call("PostToolUse", &post_tool(id, name, args, None)), None);
    }
}

// ───────────────────────────── inert unless Orchestra opened the pane ─────────────────────────────

#[test]
fn inert_without_the_marker_a_pane_or_inside_an_advisor() {
    let r = Rig::new("inert", Level::Consult);
    r.rules(json!([{ "id": "no-forbidden", "enabled": true, "action": "block", "when": { "path": "**/forbidden/**" }, "message": "Nothing is written under forbidden/." }]));
    let denied = pre_tool("c1", "write_to_file", write_args("C:\\work\\repo\\forbidden\\x.txt", "nope"));
    let off: Vec<HookEnv> = vec![
        HookEnv { marker: None, ..r.env.clone() },
        HookEnv { marker: Some("codex".into()), ..r.env.clone() },
        HookEnv { marker: Some("1".into()), ..r.env.clone() },
        HookEnv { pane: None, ..r.env.clone() },
        HookEnv { pane: Some("../evil".into()), ..r.env.clone() },
        HookEnv { advisor: true, ..r.env.clone() },
    ];
    for env in &off {
        assert_eq!(env.pane(), None, "{env:?}");
        for (event, payload) in [("PreInvocation", pre_inv(0)), ("PreToolUse", denied.clone()), ("Stop", stop())] {
            assert_eq!(r.call_as(env, event, &payload), None, "{event} with {env:?}");
        }
    }
    assert!(!state_dir(&r.data).exists(), "an inert hook writes nothing");
    assert!(!r.data.join("si").join("hook.log").exists(), "an inert hook logs nothing");
    // The same call in a pane opened by Orchestra is refused.
    let out = r.call("PreToolUse", &denied).expect("refused in an Orchestra pane");
    assert_eq!(out["decision"], "deny");
}

#[test]
fn odd_input_says_nothing() {
    let r = Rig::new("odd", Level::Consult);
    let cores = Cores { si: &si_mode::hook_decide, guard: &crate::guard_hook::hook_decide };
    for (event, payload) in [
        ("Stop", "".to_string()),
        ("Stop", "not json".to_string()),
        ("Stop", "[]".to_string()),
        ("Stop", json!({ "hookEventName": "Stop" }).to_string()),
        ("Stop", json!({ "hookEventName": "Stop", "conversationId": "../../x" }).to_string()),
        ("PreToolUse", stop().to_string()),
        // The event on the command line and the one in the payload must agree.
        ("PreInvocation", stop().to_string()),
        ("SessionStart", common("SessionStart", CONV).to_string()),
        ("PreToolUse", common("PreToolUse", CONV).to_string()),
        // A conversation id is a file name here: nothing that could leave the state folder.
        ("PreInvocation", { let mut v = pre_inv(0); v["conversationId"] = json!("../../x"); v["rootConversationId"] = json!("../../x"); v.to_string() }),
        ("PreInvocation", { let mut v = pre_inv(0); v["conversationId"] = json!("C:\\x"); v.to_string() }),
    ] {
        assert_eq!(handle(event, &payload, &r.data, &r.env, &cores), None, "{event}: {payload}");
    }
    assert!(!state_dir(&r.data).exists() && !r.data.join("x.jsonl").exists(), "nothing was written");
    assert!(r.log().is_empty());
}

// ───────────────────────────── Stop: held once, then released ─────────────────────────────

#[test]
fn a_risky_turn_is_held_once_then_released() {
    let r = Rig::new("hold", Level::Consult);
    let ctx = r.call("PreInvocation", &pre_inv(0)).expect("the mode says it is on");
    assert!(ctx["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap().starts_with(si_mode::MARKER));
    r.tool("c1", "replace_file_content", json!({ "TargetFile": "C:\\work\\repo\\net\\proto.txt", "TargetContent": "version = 1", "ReplacementContent": "version = 2" }));

    let held = r.call("Stop", &stop()).expect("a turn that touched net/ with no consult is held");
    assert_eq!(held["decision"], "continue");
    let reason = held["reason"].as_str().unwrap();
    assert!(reason.starts_with(si_mode::MARKER) && reason.contains("second opinion") && reason.contains("net/proto.txt"), "{reason}");
    assert_eq!(held.as_object().unwrap().len(), 2, "only decision and reason: {held}");

    // agy re-enters the loop (a new model call, not a new turn) and stops again: released, even though the live
    // run showed `continuationActive` false on that second Stop.
    assert_eq!(r.call("PreInvocation", &pre_inv(1)), None);
    assert_eq!(r.call("Stop", &stop()), None);
    assert_eq!(r.call("Stop", &stop_with("NO_TOOL_CALL", true, "")), None);
    assert_eq!(r.log(), ["PreInvocation:context", "Stop:block", "Stop:allow", "Stop:allow"]);
}

#[test]
fn a_consulted_turn_ends_and_the_next_turn_starts_clean() {
    let r = Rig::new("consult", Level::Consult);
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "version = 2\n"));
    assert_eq!(r.call("Stop", &stop()).expect("held")["decision"], "continue");
    r.tool("c2", "call_mcp_tool", so_ask(json!({})));
    assert_eq!(r.call("Stop", &stop()), None, "consulted: the turn ends");

    // Next user turn, nothing risky: not held, and the risk of the turn before does not carry over.
    r.call("PreInvocation", &pre_inv(0));
    assert_eq!(r.call("Stop", &stop()), None);
    // And a turn that consults BEFORE stopping is never held at all.
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c3", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "version = 3\n"));
    r.tool("c4", "call_mcp_tool", so_ask(json!({})));
    assert_eq!(r.call("Stop", &stop()), None);
    assert_eq!(r.log().iter().filter(|l| *l == "Stop:block").count(), 1);
}

#[test]
fn trivial_turns_and_ordinary_edits_are_not_held() {
    let r = Rig::new("plain", Level::Consult);
    r.call("PreInvocation", &pre_inv(0));
    assert_eq!(r.call("Stop", &stop()), None, "a question");
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c1", "view_file", json!({ "AbsolutePath": "C:\\work\\repo\\net\\proto.txt" }));
    r.tool("c2", "replace_file_content", json!({ "TargetFile": "C:\\work\\repo\\notes.txt", "TargetContent": "notes", "ReplacementContent": "notes\nhello" }));
    r.tool("c3", "run_command", json!({ "CommandLine": "echo done", "Cwd": REPO }));
    assert_eq!(r.call("Stop", &stop()), None, "reading net/ and editing notes.txt is not a risk");
    // A dry run of Second Opinion is not a consult; a real `ask` of another MCP server is not one either.
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c4", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "x"));
    r.tool("c5", "call_mcp_tool", so_ask(json!({ "dry_run": true })));
    r.tool("c6", "call_mcp_tool", json!({ "ServerName": "other", "ToolName": "ask", "Arguments": {} }));
    assert_eq!(r.call("Stop", &stop()).expect("held")["decision"], "continue");
}

#[test]
fn a_turn_that_ended_in_an_error_or_was_cancelled_is_never_held() {
    for (i, (reason, error)) in [("ERROR", "transport error (ResourceExhausted, HTTP 429)"), ("USER_CANCELED", ""), ("MAX_INVOCATIONS", ""), ("NO_TOOL_CALL", "boom")].into_iter().enumerate() {
        let r = Rig::new(&format!("err{i}"), Level::Consult);
        r.call("PreInvocation", &pre_inv(0));
        r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "x"));
        assert_eq!(r.call("Stop", &stop_with(reason, false, error)), None, "{reason} / {error}");
        // The same turn ending by itself IS held (the check above is not vacuous).
        assert!(r.call("Stop", &stop()).is_some(), "{reason}");
    }
}

#[test]
fn a_big_change_is_held_and_the_journal_keeps_no_content() {
    let r = Rig::new("diff", Level::Consult);
    r.call("PreInvocation", &pre_inv(0));
    let body: String = (0..200).map(|i| format!("SECRET-TOKEN-{i}\n")).collect();
    r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\src\\gen.txt", &body));
    r.tool("c2", "run_command", json!({ "CommandLine": "echo SECRET-IN-COMMAND", "Cwd": REPO }));
    let held = r.call("Stop", &stop()).expect("200 lines is a big change");
    assert!(held["reason"].as_str().unwrap().contains("200"), "{held}");
    let j = r.journal();
    assert!(!j.contains("SECRET-TOKEN"), "file content must not be kept");
    assert!(j.contains("gen.txt") && j.contains("SECRET-IN-COMMAND"), "paths and commands are what the risk signals need");
}

#[test]
fn the_mode_off_keeps_nothing_and_holds_nothing() {
    let r = Rig::new("off", Level::Off);
    assert_eq!(r.call("PreInvocation", &pre_inv(0)), None);
    r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "x"));
    assert_eq!(r.call("Stop", &stop()), None);
    assert_eq!(r.journal(), "");
    assert!(r.log().is_empty());
    assert_eq!(pane_si(&r.data, &r.pane), None);
}

// ───────────────────────────── guard rules ─────────────────────────────

#[test]
fn a_block_rule_denies_with_the_owners_message() {
    let r = Rig::new("block", Level::Off);
    r.rules(json!([
        { "id": "no-forbidden", "enabled": true, "action": "block", "when": { "tool": ["Write", "Edit", "MultiEdit"], "path": "**/forbidden/**" }, "message": "Nothing is written under forbidden/." },
        { "id": "no-push", "enabled": true, "action": "block", "when": { "tool": ["Bash", "PowerShell"], "command": "(?i)\\bgit\\s+push\\b" }, "message": "Pushing is the user's call." },
    ]));
    let out = r.call("PreToolUse", &pre_tool("c1", "write_to_file", write_args("C:\\work\\repo\\forbidden\\x.txt", "nope"))).expect("refused");
    assert_eq!(out["decision"], "deny");
    let reason = out["reason"].as_str().unwrap();
    assert!(reason.starts_with(crate::guard_hook::DENY_PREFIX) && reason.contains("\"no-forbidden\"") && reason.contains("Nothing is written under forbidden/."), "{reason}");
    assert_eq!(out.as_object().unwrap().len(), 2, "only decision and reason: {out}");

    // Relative to the agent's folder, and through an edit tool, too.
    let rel = r.call("PreToolUse", &pre_tool("c2", "replace_file_content", json!({ "TargetFile": "forbidden/y.txt", "TargetContent": "a", "ReplacementContent": "b" })));
    assert_eq!(rel.expect("refused")["decision"], "deny");
    // A shell command.
    let push = r.call("PreToolUse", &pre_tool("c3", "run_command", json!({ "CommandLine": "git push origin main", "Cwd": REPO }))).expect("refused");
    assert!(push["reason"].as_str().unwrap().contains("Pushing is the user's call."), "{push}");
    // What no rule names goes through with no opinion: the hook never approves a call in the user's place.
    for (name, args) in [
        ("write_to_file", write_args("C:\\work\\repo\\ok.txt", "fine")),
        ("run_command", json!({ "CommandLine": "git status", "Cwd": REPO })),
        ("view_file", json!({ "AbsolutePath": "C:\\work\\repo\\forbidden\\x.txt" })),
    ] {
        assert_eq!(r.call("PreToolUse", &pre_tool("c4", name, args)), None, "{name}");
    }
    assert_eq!(r.log(), ["PreToolUse:deny", "PreToolUse:deny", "PreToolUse:deny"]);
    // The user's switch (Settings → Rules) turns the rules off here as it does for Claude Code.
    std::fs::write(r.data.join("guard").join("config.json"), json!({ "rules": false }).to_string()).unwrap();
    assert_eq!(r.call("PreToolUse", &pre_tool("c5", "write_to_file", write_args("C:\\work\\repo\\forbidden\\x.txt", "nope"))), None);
}

#[test]
fn the_rules_folder_is_closed_to_the_agent() {
    let r = Rig::new("guarddir", Level::Off);
    let target = r.data.join("guard").join("rules.json").to_string_lossy().into_owned();
    let out = r.call("PreToolUse", &pre_tool("c1", "write_to_file", write_args(&target, "{}"))).expect("refused");
    assert!(out["reason"].as_str().unwrap().contains("guard-files"), "{out}");
}

#[test]
fn a_warn_rule_and_the_mode_context_arrive_through_pre_invocation() {
    let r = Rig::new("warn", Level::Consult);
    r.rules(json!([{ "id": "careful-net", "enabled": true, "action": "warn", "when": { "path": "**/net/**" }, "message": "net/ is the wire format: keep old clients working." }]));
    let first = r.call("PreInvocation", &pre_inv(0)).expect("context");
    assert_eq!(first.as_object().unwrap().keys().collect::<Vec<_>>(), ["injectSteps"], "any other key makes agy drop the answer");
    let steps = first["injectSteps"].as_array().unwrap();
    assert_eq!(steps.len(), 1);
    let text = steps[0]["systemMessage"]["systemMessage"].as_str().unwrap();
    assert!(text.starts_with(si_mode::MARKER) && text.contains("\"consult\""), "{text}");

    // The warn rule fires on the tool call: not a refusal, and nothing can be said there...
    assert_eq!(r.call("PreToolUse", &pre_tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "v2"))), None);
    // ...so the note goes with the very next model call, once.
    let next = r.call("PreInvocation", &pre_inv(1)).expect("the queued note");
    let note = next["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    assert!(note.contains("careful-net") && note.contains("keep old clients working"), "{note}");
    assert!(!note.contains(si_mode::MARKER), "the mode's line is said at the start of a turn only");
    assert_eq!(r.call("PreInvocation", &pre_inv(2)), None);
}

// ───────────────────────────── launches and subagents (docs only) ─────────────────────────────

#[test]
fn launching_work_without_a_consulted_plan_is_refused_once() {
    let r = Rig::new("launch", Level::Consult);
    r.call("PreInvocation", &pre_inv(0));
    let launch = json!({ "SubagentName": "worker", "Prompt": "refactor the parser" });
    let out = r.call("PreToolUse", &pre_tool("c1", "invoke_subagent", launch.clone())).expect("refused");
    assert_eq!(out["decision"], "deny");
    assert!(out["reason"].as_str().unwrap().starts_with(si_mode::MARKER), "{out}");
    assert_eq!(r.call("PreToolUse", &pre_tool("c2", "invoke_subagent", launch)), None, "once per turn");
}

#[test]
fn inside_a_subagent_the_mode_enforces_nothing_but_the_rules_apply() {
    let r = Rig::new("sub", Level::Consult);
    r.rules(json!([{ "id": "no-forbidden", "enabled": true, "action": "block", "when": { "path": "**/forbidden/**" }, "message": "No." }]));
    r.call("PreInvocation", &pre_inv(0));
    let mut inv = pre_inv(0);
    inv["conversationId"] = json!(SUB);
    assert_eq!(r.call("PreInvocation", &inv), None, "the mode's line is for the pane's own turn");
    let mut edit = pre_tool("s1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "x"));
    edit["conversationId"] = json!(SUB);
    assert_eq!(r.call("PreToolUse", &edit), None);
    let mut bad = pre_tool("s2", "write_to_file", write_args("C:\\work\\repo\\forbidden\\x.txt", "x"));
    bad["conversationId"] = json!(SUB);
    assert_eq!(r.call("PreToolUse", &bad).expect("rules apply inside subagents")["decision"], "deny");
    let mut st = stop();
    st["conversationId"] = json!(SUB);
    assert_eq!(r.call("Stop", &st), None);
    // Nothing the subagent did counts for the pane's turn.
    assert_eq!(r.call("Stop", &stop()), None);
    assert!(!state_dir(&r.data).join(format!("{SUB}.jsonl")).exists());
}

// ───────────────────────────── tool names and arguments ─────────────────────────────

#[test]
fn agy_tools_are_read_as_claude_code_tools() {
    let shell = if cfg!(windows) { "PowerShell" } else { "Bash" };
    let m = map_tool("run_command", &json!({ "CommandLine": "cargo test", "Cwd": "C:\\work\\repo\\sub", "Blocking": true }));
    assert_eq!((m.tool.as_str(), &m.input, m.cwd.as_deref()), (shell, &json!({ "command": "cargo test" }), Some("C:\\work\\repo\\sub")));

    let m = map_tool("write_to_file", &json!({ "TargetFile": "C:\\a\\b.txt", "CodeContent": "one\ntwo\n", "Overwrite": false }));
    assert_eq!((m.tool.as_str(), &m.input), ("Write", &json!({ "file_path": "C:\\a\\b.txt", "content": "one\ntwo\n" })));

    let m = map_tool("replace_file_content", &json!({ "TargetFile": "C:\\a\\b.txt", "TargetContent": "one", "ReplacementContent": "1", "StartLine": 1 }));
    assert_eq!((m.tool.as_str(), &m.input), ("Edit", &json!({ "file_path": "C:\\a\\b.txt", "old_string": "one", "new_string": "1" })));

    let m = map_tool("multi_replace_file_content", &json!({ "TargetFile": "C:\\a\\b.txt", "ReplacementChunks": [{ "TargetContent": "a", "ReplacementContent": "b\nc" }, { "TargetContent": "d", "ReplacementContent": "" }] }));
    assert_eq!(m.tool, "MultiEdit");
    assert_eq!(m.input, json!({ "file_path": "C:\\a\\b.txt", "edits": [{ "old_string": "a", "new_string": "b\nc" }, { "old_string": "d", "new_string": "" }] }));

    // Second Opinion through agy's MCP tool: the core must see a consult (and its flags), whatever the argument form.
    for arguments in [json!({ "question": "q", "context": "blind" }), json!("{\"question\":\"q\",\"context\":\"blind\"}")] {
        let m = map_tool("call_mcp_tool", &json!({ "ServerName": "second-opinion", "ToolName": "ask", "Arguments": arguments }));
        assert_eq!(m.tool, "mcp__second-opinion__ask");
        let c = si_mode::consult_of(&m.tool, &m.input).expect("a consult");
        assert!(c.cold && !c.panel);
    }
    let m = map_tool("call_mcp_tool", &json!({ "ServerName": "second-opinion", "ToolName": "ask_panel", "Arguments": { "question": "q", "rounds": 1 } }));
    assert!(si_mode::consult_of(&m.tool, &m.input).is_some_and(|c| c.panel && c.rounds == 1));

    // Reading is not work: these names are in the core's read list.
    for (name, args, tool) in [
        ("view_file", json!({ "AbsolutePath": "C:\\a\\b.txt" }), "Read"),
        ("list_dir", json!({ "DirectoryPath": "C:\\a" }), "LS"),
        ("grep_search", json!({ "SearchPath": "C:\\a", "Query": "x" }), "Grep"),
        ("find_by_name", json!({ "SearchDirectory": "C:\\a", "Pattern": "*.rs" }), "Glob"),
        ("command_status", json!({ "CommandId": "1" }), "TaskOutput"),
    ] {
        assert_eq!(map_tool(name, &args).tool, tool, "{name}");
    }
    // Argument names in another spelling, and a tool nobody knows (passed as it is).
    assert_eq!(map_tool("write_to_file", &json!({ "target_file": "x.txt", "code_content": "a" })).input, json!({ "file_path": "x.txt", "content": "a" }));
    let m = map_tool("generate_image", &json!({ "Prompt": "a cat" }));
    assert_eq!((m.tool.as_str(), &m.input), ("generate_image", &json!({ "Prompt": "a cat" })));
}

/// Argument forms taken from agy's own files: its bundled transcript reader ("string args are JSON-quoted") and the
/// tool schemas inside the binary (`Subagents`, `Input`, `target_file` / `expressions` / `file_content`).
#[test]
fn argument_forms_of_agys_own_tools_are_understood() {
    let shell = if cfg!(windows) { "PowerShell" } else { "Bash" };
    // JSON-quoted strings are read as the strings they quote.
    let m = map_tool("run_command", &json!({ "CommandLine": "\"cargo test --bin \\\"x\\\"\"", "Cwd": "\"C:\\\\work\\\\repo\"" }));
    assert_eq!((m.tool.as_str(), &m.input, m.cwd.as_deref()), (shell, &json!({ "command": "cargo test --bin \"x\"" }), Some("C:\\work\\repo")));
    let m = map_tool("write_to_file", &json!({ "TargetFile": "\"C:\\\\a\\\\b.txt\"", "CodeContent": "\"one\\ntwo\\n\"" }));
    assert_eq!(m.input, json!({ "file_path": "C:\\a\\b.txt", "content": "one\ntwo\n" }));
    let m = map_tool("call_mcp_tool", &json!({ "ServerName": "\"second-opinion\"", "ToolName": "\"ask\"", "Arguments": "{\"question\":\"q\"}" }));
    assert_eq!(m.tool, "mcp__second-opinion__ask");
    assert!(si_mode::consult_of(&m.tool, &m.input).is_some());
    // What only looks quoted stays as it is: a command that starts with a quoted program, a quoted Windows path.
    for command in ["\"C:\\Program Files\\x.exe\" --go", "\"C:\\Program Files\\x.exe\""] {
        assert_eq!(map_tool("run_command", &json!({ "CommandLine": command })).input, json!({ "command": command }));
    }

    // sed_file edits the file it names; what it writes is in the named blocks.
    let m = map_tool("sed_file", &json!({ "target_file": "C:\\a\\b.txt", "expressions": ["20,35d", "19r new"], "file_content": { "new": "x\ny\nz" } }));
    assert_eq!((m.tool.as_str(), m.input["file_path"].as_str()), ("Edit", Some("C:\\a\\b.txt")));
    let written = m.input["new_string"].as_str().unwrap();
    assert!(written.contains("x\ny\nz") && written.contains("19r new"), "{written}");

    // invoke_subagent launches a list of subagents.
    let m = map_tool("invoke_subagent", &json!({ "Subagents": [{ "TypeName": "researcher", "Role": "Codebase Researcher", "Prompt": "look at x" }, { "TypeName": "coder", "Role": "Fixer", "Prompt": "fix y" }] }));
    assert_eq!((m.tool.as_str(), m.input["subagent_type"].as_str()), ("Agent", Some("researcher")));
    assert!(m.input["prompt"].as_str().unwrap().contains("look at x") && m.input["prompt"].as_str().unwrap().contains("fix y"), "{}", m.input);

    // Text typed into a running command is judged as a command; the other task actions are not commands.
    let m = map_tool("send_command_input", &json!({ "CommandId": "7", "Input": "git push --force" }));
    assert_eq!((m.tool.as_str(), &m.input), (shell, &json!({ "command": "git push --force" })));
    let m = map_tool("manage_task", &json!({ "Action": "send_input", "TaskId": "t1", "Input": "git push" }));
    assert_eq!((m.tool.as_str(), &m.input), (shell, &json!({ "command": "git push" })));
    assert_eq!(map_tool("manage_task", &json!({ "Action": "kill", "TaskId": "t1" })).tool, "TaskOutput");
}

#[test]
fn a_refused_call_is_journaled_once_even_if_agy_reports_it_afterwards() {
    let r = Rig::new("refused-once", Level::Consult);
    r.rules(json!([{ "id": "no-forbidden", "enabled": true, "action": "block", "when": { "tool": ["Write", "Edit", "MultiEdit"], "path": "**/forbidden/**" }, "message": "Nothing is written under forbidden/." }]));
    r.call("PreInvocation", &pre_inv(0));
    let args = write_args("C:\\work\\repo\\forbidden\\x.txt", "nope");
    assert_eq!(r.call("PreToolUse", &pre_tool("c1", "write_to_file", args.clone())).expect("refused")["decision"], "deny");
    r.call("PostToolUse", &post_tool("c1", "write_to_file", args, Some("the call was denied by a hook")));
    let journal = r.journal();
    assert_eq!(journal.matches("\"tool_use_id\":\"c1\"").count(), 1, "{journal}");
    assert!(journal.contains("Nothing is written under forbidden/."), "the result kept is the refusal: {journal}");
    // Another call keeps its own result.
    r.tool("c2", "write_to_file", write_args("C:\\work\\repo\\ok.txt", "fine"));
    assert_eq!(r.journal().matches("\"tool_use_id\":\"c2\"").count(), 1);
}

#[test]
fn a_command_that_names_its_folder_is_judged_there() {
    let r = Rig::new("cwd", Level::Off);
    r.rules(json!([{ "id": "pinned", "enabled": true, "action": "block", "when": { "tool": ["Bash", "PowerShell"], "cwd": "C:/work/other/**", "command": "(?i)\\bdeploy\\b" }, "message": "Not from here." }]));
    assert_eq!(r.call("PreToolUse", &pre_tool("c1", "run_command", json!({ "CommandLine": "deploy now", "Cwd": REPO }))), None);
    let out = r.call("PreToolUse", &pre_tool("c2", "run_command", json!({ "CommandLine": "deploy now", "Cwd": "C:\\work\\other\\svc" })));
    assert_eq!(out.expect("refused")["decision"], "deny");
}

#[test]
fn a_failed_command_and_an_advisors_answer_are_read_from_agys_transcript() {
    assert!(command_failed("Command finished.\nExit code: 3\nOutput: boom"));
    assert!(command_failed("exit code 101"));
    assert!(!command_failed("Exit code: 0\nOutput: ok"));
    assert!(!command_failed("no code at all"));
    let step = "Tool result: [context_used=blind by=default] gemini says\\nyes.\\n## What I need from the agent\\n- the test log";
    let a = advisor_answer(step);
    assert!(a.starts_with("[context_used=blind by=default]"), "{a}");
    assert_eq!(si_mode::context_used_cold(&a), Some(true));
    assert!(a.contains("\n## What I need from the agent"));

    let d = tmpdir("transcript");
    let t = d.join("transcript_full.jsonl");
    std::fs::write(&t, [json!({ "step_index": 3, "type": "MCP_TOOL", "content": "three" }).to_string(), json!({ "step_index": 31, "type": "RUN_COMMAND", "content": "thirty-one" }).to_string()].join("\n")).unwrap();
    let p = t.to_string_lossy().into_owned();
    assert_eq!(transcript_step(&p, 3).as_deref(), Some("three"));
    assert_eq!(transcript_step(&p, 31).as_deref(), Some("thirty-one"));
    assert_eq!(transcript_step(&p, 1), None);
    assert_eq!(transcript_step("relative.jsonl", 3), None);
    assert_eq!(transcript_step(&d.join("state.json").to_string_lossy(), 3), None, "only a .jsonl file is read");
}

// ───────────────────────────── the indicator ─────────────────────────────

#[test]
fn the_pane_line_follows_the_turn() {
    let r = Rig::new("line", Level::Consult);
    let state = |r: &Rig| pane_si(&r.data, &r.pane).map(|i| (i.level, i.state, i.turn, i.reason));
    assert_eq!(state(&r), Some(("consult".into(), "idle".into(), 0, None)), "before any hook call: the level only");
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "x"));
    assert_eq!(state(&r), Some(("consult".into(), "due".into(), 0, Some("path".into()))));
    r.call("Stop", &stop());
    assert_eq!(state(&r).unwrap().1, "blocked");
    r.tool("c2", "call_mcp_tool", so_ask(json!({})));
    assert_eq!(state(&r), Some(("consult".into(), "ok".into(), 1, Some("path".into()))));
    r.call("PreInvocation", &pre_inv(0));
    let next = pane_si(&r.data, &r.pane).unwrap();
    assert_eq!((next.state.as_str(), next.turn, next.session), ("idle", 0, 1), "a new turn; the session count stays");
    assert_eq!(pane_si(&r.data, "p-other"), None);
    assert_eq!(pane_si(&r.data, "../x"), None);
}

// ───────────────────────────── the plugin: opt-in, reversible ─────────────────────────────

/// A config home as agy leaves it: `.gemini\antigravity-cli\` and a `config` with the user's own files.
fn gemini(tag: &str, with_plugins: bool) -> PathBuf {
    let g = tmpdir(tag).join(".gemini");
    std::fs::create_dir_all(g.join("antigravity-cli")).unwrap();
    std::fs::create_dir_all(g.join("config").join("projects")).unwrap();
    std::fs::write(g.join("config").join("config.json"), "{\n  \"plugins\": {\n    \"swarm\": {\n      \"enabled\": true\n    }\n  }\n}").unwrap();
    std::fs::write(g.join("config").join("mcp_config.json"), "{ \"mcpServers\": {} }\r\n").unwrap();
    std::fs::write(g.join("config").join("projects").join("p.json"), "{}").unwrap();
    if with_plugins {
        std::fs::create_dir_all(g.join("config").join("plugins").join("theirs")).unwrap();
        std::fs::write(g.join("config").join("plugins").join("theirs").join("plugin.json"), "{ \"name\": \"theirs\" }").unwrap();
    }
    g
}

/// Every folder and file under `root` with its bytes.
fn snapshot(root: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Option<Vec<u8>>)>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if p.is_dir() {
                out.push((rel, None));
                walk(root, &p, out);
            } else {
                out.push((rel, Some(std::fs::read(&p).unwrap())));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn install_then_remove_leaves_the_config_byte_identical() {
    for with_plugins in [false, true] {
        let g = gemini("revert", with_plugins);
        let before = snapshot(&g);
        assert_eq!(status(&g).state, "absent");

        let st = install(&g).expect("installed");
        assert_eq!(st.state, "current");
        assert_eq!(st.dir, plugin_dir(&g).to_string_lossy());
        // Exactly the files it says, all inside its own folder; everything that was there is untouched.
        let after = snapshot(&g);
        let new: Vec<&str> = after.iter().filter(|e| !before.contains(e)).map(|(p, _)| p.as_str()).collect();
        let mut want: Vec<String> = st.files.iter().map(|f| format!("config/plugins/orchestra/{f}")).collect();
        want.push("config/plugins/orchestra".into());
        if !with_plugins {
            want.push("config/plugins".into());
        }
        want.sort();
        assert_eq!(new, want);
        assert!(before.iter().all(|e| after.contains(e)), "nothing that existed was changed");
        // Installing again changes nothing (and does not forget which folders the first install made).
        assert_eq!(install(&g).unwrap().state, "current");
        assert_eq!(snapshot(&g), after);
        // agy makes its own data folder for a plugin it loaded.
        std::fs::create_dir_all(g.join("antigravity-cli").join("plugin_data").join(PLUGIN_NAME)).unwrap();

        assert_eq!(remove(&g).expect("removed").state, "absent");
        let mut end = snapshot(&g);
        end.retain(|(p, _)| p != "antigravity-cli/plugin_data");
        assert_eq!(end, before, "with_plugins={with_plugins}");
        assert_eq!(remove(&g).unwrap().state, "absent", "removing twice is fine");
    }
}

#[test]
fn a_folder_orchestra_did_not_write_is_never_touched() {
    let g = gemini("foreign", true);
    let theirs = plugin_dir(&g);
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::write(theirs.join("plugin.json"), "{ \"name\": \"orchestra\", \"mine\": true }").unwrap();
    let before = snapshot(&g);
    assert_eq!(status(&g).state, "foreign");
    assert!(install(&g).is_err());
    assert!(remove(&g).is_err());
    assert_eq!(snapshot(&g), before);

    // Not an Antigravity config home (never opened): nothing is created.
    let empty = tmpdir("nohome").join(".gemini");
    assert_eq!(status(&empty).state, "unavailable");
    assert!(install(&empty).is_err());
    assert!(!empty.exists());
}

#[test]
fn an_outdated_plugin_is_seen_and_brought_up_to_date_and_user_files_survive_a_removal() {
    let g = gemini("outdated", false);
    install(&g).unwrap();
    let dir = plugin_dir(&g);
    std::fs::write(dir.join("hook.cmd"), "@echo off\r\nrem an older version\r\n").unwrap();
    assert_eq!(status(&g).state, "outdated");
    assert_eq!(install(&g).unwrap().state, "current");
    std::fs::write(dir.join("notes.txt"), "mine").unwrap();
    assert_eq!(status(&g).state, "current");
    let st = remove(&g).unwrap();
    assert_eq!(st.state, "foreign", "what the user added stays, and so does its folder");
    assert_eq!(std::fs::read_to_string(dir.join("notes.txt")).unwrap(), "mine");
    assert!(!dir.join("hooks.json").exists() && !dir.join("hook.cmd").exists());
}

#[test]
fn the_plugin_files_are_what_agy_expects() {
    let files: HashMap<&str, String> = plugin_files().into_iter().collect();
    let manifest: Value = serde_json::from_str(&files["plugin.json"]).unwrap();
    assert_eq!(manifest["name"], PLUGIN_NAME);
    assert!(manifest["version"].as_str().is_some_and(|v| !v.is_empty()), "agy plugin validate warns without a version");
    let hooks: Value = serde_json::from_str(&files["hooks.json"]).unwrap();
    let named = &hooks[PLUGIN_NAME];
    // Flat events list handlers; tool events group them under a matcher (hooks.md, "Supported events").
    for event in ["PreInvocation", "Stop"] {
        let h = &named[event][0];
        assert_eq!((h["type"].as_str(), h["command"].as_str()), (Some("command"), Some(format!(".\\hook.cmd {event}").as_str())), "{event}");
    }
    for event in ["PreToolUse", "PostToolUse"] {
        let g = &named[event][0];
        assert_eq!(g["matcher"], "*");
        assert_eq!(g["hooks"][0]["command"].as_str(), Some(format!(".\\hook.cmd {event}").as_str()), "{event}");
    }
    assert_eq!(named.as_object().unwrap().len(), 4);
    // The batch file: plain ASCII (a path never goes in it), CRLF, and nothing runs before the marker check.
    let cmd = &files["hook.cmd"];
    assert!(cmd.is_ascii() && cmd.contains("\r\n") && !cmd.replace("\r\n", "").contains('\n'));
    let code: Vec<&str> = cmd.lines().filter(|l| !l.starts_with("rem ") && !l.starts_with('@')).collect();
    assert_eq!(code[0], format!("if not \"%{MARKER_ENV}%\"==\"{KIND}\" exit /b 0"));
    assert!(code.iter().any(|l| *l == format!("\"%{EXE_ENV}%\" --agent-hook {KIND} %1 \"%{DIR_ENV}%\"")), "{code:?}");
}

#[cfg(windows)]
#[test]
fn hook_cmd_does_nothing_outside_an_orchestra_pane_and_calls_the_exe_inside() {
    let g = gemini("cmd", false);
    install(&g).unwrap();
    let dir = plugin_dir(&g);
    // A stand-in for orchestra.exe that prints its arguments, in a path with a space.
    let tools = tmpdir("fake tools");
    let fake = tools.join("fake orchestra.cmd");
    std::fs::write(&fake, "@echo off\r\necho ARGS:%*\r\n").unwrap();
    let data = tools.join("data dir");
    let run = |envs: &[(&str, &str)]| {
        let mut c = std::process::Command::new("cmd");
        c.args(["/c", ".\\hook.cmd", "Stop"]).current_dir(&dir).stdin(std::process::Stdio::null());
        for k in [MARKER_ENV, EXE_ENV, DIR_ENV] {
            c.env_remove(k);
        }
        let out = c.envs(envs.iter().copied()).output().expect("cmd runs");
        (out.status.code(), String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let (fake_s, data_s) = (fake.to_string_lossy().into_owned(), data.to_string_lossy().into_owned());
    let quiet = (Some(0), String::new());
    assert_eq!(run(&[]), quiet, "a terminal Orchestra did not open");
    assert_eq!(run(&[(EXE_ENV, &fake_s), (DIR_ENV, &data_s)]), quiet, "no marker");
    assert_eq!(run(&[(MARKER_ENV, "codex"), (EXE_ENV, &fake_s), (DIR_ENV, &data_s)]), quiet, "another agent's marker");
    assert_eq!(run(&[(MARKER_ENV, KIND), (DIR_ENV, &data_s)]), quiet, "no exe");
    assert_eq!(run(&[(MARKER_ENV, KIND), (EXE_ENV, "C:\\nowhere\\orchestra.exe"), (DIR_ENV, &data_s)]), quiet, "an exe that is gone");
    let (code, out) = run(&[(MARKER_ENV, KIND), (EXE_ENV, &fake_s), (DIR_ENV, &data_s)]);
    assert_eq!(code, Some(0));
    assert_eq!(out, format!("ARGS:--agent-hook agy Stop \"{data_s}\""));
}

#[test]
fn only_a_saved_antigravity_account_names_a_config_home() {
    let state = json!({ "accounts": [
        { "id": "acc-a", "provider": "antigravity", "dir": "C:\\Users\\u\\.gemini", "isDefault": true },
        { "id": "acc-b", "provider": "antigravity", "dir": "C:\\Users\\u\\.antigravity-work", "isDefault": false },
        { "id": "acc-c", "provider": "claude", "dir": "C:\\Users\\u\\.claude", "isDefault": true },
        { "id": "acc-d", "dir": "C:\\Users\\u\\.claude-x" },
        { "id": "acc-e", "provider": "antigravity", "dir": "relative\\dir", "isDefault": false },
    ] })
    .to_string();
    assert_eq!(gemini_dir_of(&state, "acc-a"), Some(PathBuf::from("C:\\Users\\u\\.gemini")));
    assert_eq!(gemini_dir_of(&state, "acc-b"), Some(PathBuf::from("C:\\Users\\u\\.antigravity-work").join(".gemini")));
    for id in ["acc-c", "acc-d", "acc-e", "nope", "", "C:\\Users\\u\\.gemini"] {
        assert_eq!(gemini_dir_of(&state, id), None, "{id}");
    }
    assert_eq!(gemini_dir_of("not json", "acc-a"), None);
}

#[test]
fn the_pane_variables_name_this_orchestra() {
    let env = pane_env(Path::new("C:\\Program Files\\Orchestra\\orchestra.exe"), Path::new("C:\\data dir\\"));
    assert_eq!(env[MARKER_ENV], KIND);
    assert_eq!(env[EXE_ENV], "C:\\Program Files\\Orchestra\\orchestra.exe");
    assert_eq!(env[DIR_ENV], "C:\\data dir", "no trailing backslash: it would escape the closing quote in hook.cmd");
    assert_eq!(env.len(), 3);
    let mut names: Vec<&str> = env.keys().map(String::as_str).collect();
    names.sort_unstable();
    let mut vars = PANE_VARS.to_vec();
    vars.sort_unstable();
    assert_eq!(names, vars, "what a pane never inherits is exactly what a hooked pane is given");
}

/// A pane never inherits the hook variables from the Orchestra that opens it (one started inside an Antigravity pane
/// of another Orchestra, say): it has them only when its own launch environment brings them.
#[cfg(windows)]
#[test]
fn a_pane_gets_the_hook_variables_only_from_its_own_environment() {
    use std::sync::{mpsc, Arc};
    struct Collect(Mutex<Vec<u8>>);
    impl crate::pty::Sink for Collect {
        fn data(&self, b: Vec<u8>) {
            self.0.lock().unwrap().extend(b);
        }
    }
    let run = |env: HashMap<String, String>| -> String {
        let (tx, rx) = mpsc::channel();
        let args = vec!["/c".to_string(), format!("echo M[%{MARKER_ENV}%] E[%{EXE_ENV}%] D[%{DIR_ENV}%]")];
        let spec = crate::pty::SpawnSpec { id: "t".into(), program: "cmd.exe".into(), args, cwd: None, env, cols: 200, rows: 24 };
        let s = crate::pty::spawn(
            spec,
            Box::new(move |_id, code| {
                let _ = tx.send(code);
            }),
        )
        .unwrap();
        let sink = Arc::new(Collect(Mutex::new(vec![])));
        s.attach(sink.clone());
        // ConPTY asks where the cursor is (ESC[6n) before it lets the output through.
        for _ in 0..100 {
            if String::from_utf8_lossy(&sink.0.lock().unwrap()).contains("[6n") {
                s.write(b"\x1b[1;1R").unwrap();
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        rx.recv_timeout(Duration::from_secs(15)).expect("did not exit");
        let out = String::from_utf8_lossy(&sink.0.lock().unwrap()).to_string();
        out
    };
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for k in PANE_VARS {
        std::env::set_var(k, "inherited-canary");
    }
    let plain = run(HashMap::new());
    for k in PANE_VARS {
        std::env::remove_var(k);
    }
    // cmd prints «%VAR%» as it is when the variable does not exist.
    assert!(!plain.contains("inherited-canary"), "inherited: {plain:?}");
    let own = run(pane_env(Path::new("C:\\o\\orchestra.exe"), Path::new("C:\\data")));
    assert!(own.contains("M[agy]") && own.contains("E[C:\\o\\orchestra.exe]") && own.contains("D[C:\\data]"), "{own:?}");
}
