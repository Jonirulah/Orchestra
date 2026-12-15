use super::*;
use serde_json::json;
use std::sync::Mutex;

/// For the one test that changes the process environment.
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
}

impl Rig {
    fn new(tag: &str, level: Level) -> Rig {
        let data = tmpdir(tag);
        let pane = format!("p-{tag}");
        let mut cfg = si_mode::Config::default();
        if level != Level::Off {
            cfg.panes.insert(pane.clone(), level);
        }
        si_mode::write_config(&data.join("si"), &cfg).unwrap();
        // The pane reaches the core inside the input the adapter builds: nothing is set in this process's environment.
        let env = HookEnv { marker: Some(KIND.into()), pane: Some(pane.clone()), advisor: false };
        Rig { data, pane, env }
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
// What agy 1.5.26 puts in `result` (copied from the live run in fixtures/agy_hook_probe.jsonl).
const RESULT_WRITE: &str = "Created file.";
const RESULT_CMD_OK: &str = "Command exited with code 0.\n\nCommand output:\nprobe-shell\r\n";
const RESULT_CMD_FAILED: &str = "Command exited with code 1.\n\nNo output from the command.";
const RESULT_ADVISOR: &str = "(context continue (default): no session transcript to follow, new thread [context_used=fresh by=default] · thread hydrogen-22a0b7 · session not found (pass session_id or files) · no folder (pass folder))\n\n## hydrogen (gemini-4-hydrogen-xhigh) — 0.2 s · 10→5 tokens · Google subscription\n\nanswer from default with gemini-4-hydrogen-xhigh (2267 bytes, saw 0 images)";
const MCP_ERROR: &str = "MCP error -32602: Input validation error: Invalid arguments for tool ask: Invalid input: expected string, received undefined at question";

/// PostToolUse as agy sends it: always both `error` ("" when there was none) and `result` ("" when the call failed).
fn post_tool(id: &str, name: &str, args: Value, error: Option<&str>) -> Value {
    let result = match name {
        _ if error.is_some() => "",
        "call_mcp_tool" => RESULT_ADVISOR,
        "run_command" => RESULT_CMD_OK,
        _ => RESULT_WRITE,
    };
    post_tool_with(id, name, args, error.unwrap_or(""), Some(result))
}
fn post_tool_with(id: &str, name: &str, args: Value, error: &str, result: Option<&str>) -> Value {
    let mut v = pre_tool(id, name, args);
    v["hookEventName"] = json!("PostToolUse");
    v["error"] = json!(error);
    if let Some(r) = result {
        v["result"] = json!(r);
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
    // After a "continue" agy calls the model again. Whether it numbers that call 0 again or goes on counting, it
    // is the same turn: both are played here.
    for restart in [0u64, 2] {
        let r = Rig::new(&format!("hold{restart}"), Level::Consult);
        let ctx = r.call("PreInvocation", &pre_inv(0)).expect("the mode says it is on");
        assert!(ctx["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap().starts_with(si_mode::MARKER));
        r.tool("c1", "replace_file_content", json!({ "TargetFile": "C:\\work\\repo\\net\\proto.txt", "TargetContent": "version = 1", "ReplacementContent": "version = 2" }));
        assert_eq!(r.call("PreInvocation", &pre_inv(1)), None);

        let held = r.call("Stop", &stop()).expect("a turn that touched net/ with no consult is held");
        assert_eq!(held["decision"], "continue");
        let reason = held["reason"].as_str().unwrap();
        assert!(reason.starts_with(si_mode::MARKER) && reason.contains("second opinion") && reason.contains("net/proto.txt"), "{reason}");
        assert_eq!(held.as_object().unwrap().len(), 2, "only decision and reason: {held}");

        // agy re-enters the loop (a new model call, not a new turn) and stops again without consulting: released,
        // even though the live run showed `continuationActive` false on that second Stop.
        assert_eq!(r.call("PreInvocation", &pre_inv(restart)), None, "no second notice of the mode: it is the same turn");
        assert_eq!(r.call("Stop", &stop()), None);
        assert_eq!(r.call("Stop", &stop_with("NO_TOOL_CALL", true, "")), None);
        // One line per decision, written by the core itself (the adapter adds none of its own for these).
        assert_eq!(r.log(), ["UserPromptSubmit:context", "Stop:block", "Stop:allow", "Stop:allow"], "restart {restart}");
        // Let go without a consult: said in the log and on the pane's line, as for Claude Code.
        let log = std::fs::read_to_string(r.data.join("si").join("hook.log")).unwrap();
        assert!(log.lines().nth(2).unwrap().contains("\"unvalidated\":true"), "{log}");
        assert_eq!(pane_si(&r.data, &r.pane).expect("in the mode").state, "unvalidated");
        assert_eq!(r.journal().matches("\"promptId\"").count(), 1, "one turn in the journal");
    }
}

#[test]
fn a_consulted_turn_ends_and_the_next_turn_starts_clean() {
    for restart in [0u64, 2] {
        let r = Rig::new(&format!("consult{restart}"), Level::Consult);
        r.call("PreInvocation", &pre_inv(0));
        r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "version = 2\n"));
        r.call("PreInvocation", &pre_inv(1));
        assert_eq!(r.call("Stop", &stop()).expect("held")["decision"], "continue");
        r.call("PreInvocation", &pre_inv(restart));
        r.tool("c2", "call_mcp_tool", so_ask(json!({})));
        r.call("PreInvocation", &pre_inv(restart + 1));
        assert_eq!(r.call("Stop", &stop()), None, "consulted: the turn ends");
        // Ended because the consult counts, not because the hook gave up.
        let log = std::fs::read_to_string(r.data.join("si").join("hook.log")).unwrap();
        assert!(!log.contains("unvalidated"), "{log}");
        assert_eq!(pane_si(&r.data, &r.pane).unwrap().state, "ok");

        // Next user turn, nothing risky: not held, and the risk of the turn before does not carry over.
        r.call("PreInvocation", &pre_inv(0));
        assert_eq!(pane_si(&r.data, &r.pane).unwrap().state, "idle");
        assert_eq!(r.call("Stop", &stop()), None);
        // And a turn that consults BEFORE stopping (in a later model answer than its last change) is never held.
        r.call("PreInvocation", &pre_inv(0));
        r.tool("c3", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "version = 3\n"));
        r.call("PreInvocation", &pre_inv(1));
        r.tool("c4", "call_mcp_tool", so_ask(json!({})));
        r.call("PreInvocation", &pre_inv(2));
        assert_eq!(r.call("Stop", &stop()), None);
        assert_eq!(r.log().iter().filter(|l| *l == "Stop:block").count(), 1);
        assert!(!std::fs::read_to_string(r.data.join("si").join("hook.log")).unwrap().contains("unvalidated"));
    }
}

/// A consult sent in the same model answer as the change it should review was not shown that change (the calls of
/// one answer are one message for the core, as in Claude Code): it does not count.
#[test]
fn a_consult_sent_with_the_change_does_not_count() {
    let r = Rig::new("same", Level::Consult);
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "version = 3\n"));
    r.tool("c2", "call_mcp_tool", so_ask(json!({})));
    r.call("PreInvocation", &pre_inv(1));
    let held = r.call("Stop", &stop()).expect("held: nobody saw the change");
    assert!(held["reason"].as_str().unwrap().contains("before your last code change"), "{held}");
}

/// The hook's own "continue" is what makes the next model call part of the held turn. A prompt the user types after
/// the turn ended starts a new one, also when agy numbers its first call 0 as it did the continuation's.
#[test]
fn a_prompt_after_a_released_turn_is_a_new_turn() {
    let r = Rig::new("after", Level::Consult);
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "version = 2\n"));
    assert!(r.call("Stop", &stop()).is_some());
    r.call("PreInvocation", &pre_inv(0));
    assert_eq!(r.call("Stop", &stop()), None, "released");
    assert_eq!(r.journal().matches("\"promptId\"").count(), 1);

    assert!(r.call("PreInvocation", &pre_inv(0)).is_some(), "a new turn: the mode's notice again");
    assert_eq!(r.journal().matches("\"promptId\"").count(), 2);
    assert_eq!(r.call("Stop", &stop()), None, "nothing risky in the new turn");
    assert_eq!(r.log().iter().filter(|l| *l == "Stop:block").count(), 1);

    // A hold that agy answered with an error or a cancel (no model call came of it) leaves nothing behind either.
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c2", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "version = 3\n"));
    assert!(r.call("Stop", &stop()).is_some());
    assert_eq!(r.call("Stop", &stop_with("USER_CANCELED", false, "")), None);
    assert!(r.call("PreInvocation", &pre_inv(0)).is_some(), "a new turn after the cancel");
    assert_eq!(r.journal().matches("\"promptId\"").count(), 4);
}

/// The pane is the one of the hook process's environment, handed to the core inside the input: a field of that name
/// in agy's payload changes nothing.
#[test]
fn the_pane_is_the_one_of_the_environment_whatever_the_payload_says() {
    let r = Rig::new("pane", Level::Consult);
    let hostile = |mut v: Value| {
        v["orchestra_pane"] = json!("p-somebody-else");
        v
    };
    r.call("PreInvocation", &hostile(pre_inv(0)));
    r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "version = 2\n"));
    assert_eq!(r.call("Stop", &hostile(stop())).expect("held for the real pane")["decision"], "continue");
    let log = std::fs::read_to_string(r.data.join("si").join("hook.log")).unwrap();
    assert!(log.contains(&format!("\"pane\":\"{}\"", r.pane)) && !log.contains("p-somebody-else"), "{log}");

    // A pane that is not in the mode stays out of it even when the payload names one that is.
    let out = Rig::new("pane-off", Level::Off);
    let mut cfg = si_mode::Config::default();
    cfg.panes.insert("p-in-the-mode".into(), Level::Consult);
    si_mode::write_config(&out.data.join("si"), &cfg).unwrap();
    let naming = |mut v: Value| {
        v["orchestra_pane"] = json!("p-in-the-mode");
        v
    };
    assert_eq!(out.call("PreInvocation", &naming(pre_inv(0))), None);
    assert_eq!(out.call("PreToolUse", &naming(pre_tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "x")))), None);
    assert_eq!(out.call("Stop", &naming(stop())), None);
    assert!(out.log().is_empty() && out.journal().is_empty());
}

/// Claude Code's transcript lines carry the time they were written; the core measures "a consult answered after the
/// hook let go" on it. The journal's lines carry one it can read.
#[test]
fn journal_lines_carry_a_time_the_core_reads() {
    for t in [0u64, 951_782_400, 1_796_715_630, 4_102_444_799] {
        assert_eq!(crate::agents::iso_to_epoch(&iso_of(t)), Some(t), "{}", iso_of(t));
    }
    assert_eq!(iso_of(951_782_400), "2000-02-29T00:00:00Z");
    let r = Rig::new("time", Level::Consult);
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c1", "call_mcp_tool", so_ask(json!({})));
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    for line in r.journal().lines() {
        let v: Value = serde_json::from_str(line).unwrap();
        let t = v["timestamp"].as_str().and_then(crate::agents::iso_to_epoch).unwrap_or_else(|| panic!("no time in {line}"));
        assert!(now.abs_diff(t) <= 5, "{line}");
    }
}

/// Tool calls of ONE model answer are one message for the core: a consult asked in the same answer as the launch was
/// not read before launching, so it does not count as the plan having been consulted.
#[test]
fn calls_of_one_model_answer_are_one_message() {
    let launch = json!({ "Subagents": [{ "TypeName": "coder", "Role": "Fixer", "Prompt": "fix y" }] });
    let r = Rig::new("batch", Level::Consult);
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c1", "call_mcp_tool", so_ask(json!({})));
    let out = r.call("PreToolUse", &pre_tool("c2", "invoke_subagent", launch.clone())).expect("the consult came with the launch: refused");
    assert_eq!(out["decision"], "deny");
    assert!(out["reason"].as_str().unwrap().starts_with(si_mode::MARKER), "{out}");

    // Asked in one answer, launched in the next: the plan was consulted.
    let r = Rig::new("batch-next", Level::Consult);
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c1", "call_mcp_tool", so_ask(json!({})));
    r.call("PreInvocation", &pre_inv(1));
    assert_eq!(r.call("PreToolUse", &pre_tool("c2", "invoke_subagent", launch)), None);
    // The consult's question (its work-tree snapshot) and the launch were put to the core; nothing else left a line.
    assert_eq!(r.log(), ["UserPromptSubmit:context", "PreToolUse:allow", "PreToolUse:allow"]);
}

/// The "unvalidated" mark belongs to the conversation it was made in: a pane that moved on to another one shows none.
#[test]
fn the_pane_line_of_a_new_conversation_starts_clean() {
    let r = Rig::new("moved", Level::Consult);
    r.call("PreInvocation", &pre_inv(0));
    r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "version = 2\n"));
    assert!(r.call("Stop", &stop()).is_some());
    assert_eq!(r.call("Stop", &stop()), None);
    assert_eq!(pane_si(&r.data, &r.pane).unwrap().state, "unvalidated");

    let mut next = pre_inv(0);
    next["conversationId"] = json!(SUB);
    next["rootConversationId"] = json!(SUB);
    r.call("PreInvocation", &next);
    assert_eq!(pane_si(&r.data, &r.pane).unwrap().state, "idle");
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

/// The calls of the live run (agy 1.5.26, gemini-4-hydrogen-low): names and arguments as the hook got them.
#[test]
fn the_tool_calls_of_the_live_run_are_understood() {
    let shell = if cfg!(windows) { "PowerShell" } else { "Bash" };
    let m = map_tool("write_file", &json!({ "Content": "alpha\n", "Overwrite": true, "Path": "C:\\e2e\\repo\\probe_a.txt" }));
    assert_eq!((m.tool.as_str(), &m.input), ("Write", &json!({ "file_path": "C:\\e2e\\repo\\probe_a.txt", "content": "alpha\n" })));
    let m = map_tool("read_file", &json!({ "Path": "C:\\e2e\\repo\\notes.txt" }));
    assert_eq!((m.tool.as_str(), &m.input), ("Read", &json!({ "file_path": "C:\\e2e\\repo\\notes.txt" })));
    let m = map_tool("edit_file", &json!({ "Path": "C:\\e2e\\repo\\notes.txt", "Replacement": "done", "Target": "notes" }));
    assert_eq!((m.tool.as_str(), &m.input), ("Edit", &json!({ "file_path": "C:\\e2e\\repo\\notes.txt", "old_string": "notes", "new_string": "done" })));
    let m = map_tool("run_command", &json!({ "CommandLine": "echo probe-shell", "WaitMsBeforeAsync": 5000, "toolSummary": "Echo probe-shell" }));
    assert_eq!((m.tool.as_str(), &m.input, m.cwd), (shell, &json!({ "command": "echo probe-shell" }), None));
    let m = map_tool("call_mcp_tool", &json!({ "Arguments": { "question": "Please review" }, "ServerName": "second-opinion", "ToolName": "ask" }));
    assert_eq!((m.tool.as_str(), &m.input), ("mcp__second-opinion__ask", &json!({ "question": "Please review" })));
}

/// agy 1.5.26 hands the hook the tool's own result (seen live; its documentation says it does not, and its transcript
/// gets the step only after the hook has run). The mode needs two things from it. The first: did a test or build fail.
#[test]
fn a_failed_command_is_read_in_the_result_agy_gives() {
    assert!(command_failed(RESULT_CMD_FAILED));
    assert!(command_failed("The command exited with code 101."));
    assert!(command_failed("Exit code: 3\nOutput: boom"));
    assert!(!command_failed(RESULT_CMD_OK));
    // Only the first line is agy's: what the command printed can say anything.
    assert!(!command_failed("Command exited with code 0.\n\nCommand output:\nchild exited with code 7\n"));
    assert!(!command_failed("no code at all"));
    assert!(!command_failed(""));

    // The same test failing twice in a row is one of the core's risk signals: the failures must be in the journal.
    let args = json!({ "CommandLine": "cargo test", "WaitMsBeforeAsync": 5000, "toolSummary": "Run the tests" });
    let r = Rig::new("failed-cmd", Level::Consult);
    for (n, id) in ["c1", "c2"].into_iter().enumerate() {
        r.call("PreInvocation", &pre_inv(n as u64));
        assert_eq!(r.call("PreToolUse", &pre_tool(id, "run_command", args.clone())), None);
        assert_eq!(r.call("PostToolUse", &post_tool_with(id, "run_command", args.clone(), "", Some(RESULT_CMD_FAILED))), None);
    }
    let journal = r.journal();
    assert_eq!(journal.matches("\"is_error\":true").count(), 2, "{journal}");
    assert!(!journal.contains("No output from the command"), "what a command printed is not kept: {journal}");
    r.call("PreInvocation", &pre_inv(2));
    let held = r.call("Stop", &stop()).expect("held: the same test failed twice");
    assert!(held["reason"].as_str().unwrap().contains("failed twice in a row (`cargo test`)"), "{held}");

    // One that passed in between breaks the streak.
    let r = Rig::new("passed-cmd", Level::Consult);
    for (n, (id, result)) in [("c1", RESULT_CMD_FAILED), ("c2", RESULT_CMD_OK), ("c3", RESULT_CMD_FAILED)].into_iter().enumerate() {
        r.call("PreInvocation", &pre_inv(n as u64));
        r.call("PreToolUse", &pre_tool(id, "run_command", args.clone()));
        r.call("PostToolUse", &post_tool_with(id, "run_command", args.clone(), "", Some(result)));
    }
    r.call("PreInvocation", &pre_inv(3));
    assert_eq!(r.call("Stop", &stop()), None);
}

/// The second: what the advisor answered. A consult counts when what came back is a Second Opinion answer: the first
/// line of the result, kept as it is, carries the tag the core reads. An MCP error, a result that is not an answer, or
/// no result at all is no consult.
#[test]
fn an_advisors_answer_is_read_in_the_result_agy_gives() {
    // A change under net/, the hold, and the consult the agent makes because of it.
    let asked = |tag: &str| {
        let r = Rig::new(tag, Level::Consult);
        r.call("PreInvocation", &pre_inv(0));
        r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "x"));
        r.call("PreInvocation", &pre_inv(1));
        assert!(r.call("Stop", &stop()).is_some(), "held");
        r.call("PreInvocation", &pre_inv(2));
        assert_eq!(r.call("PreToolUse", &pre_tool("c2", "call_mcp_tool", so_ask(json!({})))), None);
        r
    };
    // The turn ends (it is never held twice); `true` = the hook log says it went on without its consult.
    let ends_unvalidated = |r: &Rig| {
        r.call("PreInvocation", &pre_inv(3));
        assert_eq!(r.call("Stop", &stop()), None, "never held twice");
        std::fs::read_to_string(r.data.join("si").join("hook.log")).unwrap().contains("\"unvalidated\":true")
    };
    let last = |r: &Rig| serde_json::from_str::<Value>(r.journal().lines().last().unwrap()).unwrap();

    // The answer: its first line reaches the core untouched.
    let r = asked("answer");
    r.call("PostToolUse", &post_tool_with("c2", "call_mcp_tool", so_ask(json!({})), "", Some(RESULT_ADVISOR)));
    let block = last(&r)["message"]["content"][0].clone();
    assert_eq!((block["type"].as_str(), block["is_error"].as_bool()), (Some("tool_result"), Some(false)), "{block}");
    assert_eq!(block["content"].as_str().unwrap().lines().next(), RESULT_ADVISOR.lines().next());
    assert_eq!(si_mode::answer_head(block["content"].as_str().unwrap()).0.map(|c| c.mode), Some(si_mode::ContextMode::Fresh));
    assert_eq!(pane_si(&r.data, &r.pane).unwrap().state, "ok");
    assert!(!ends_unvalidated(&r), "consulted: the turn ends validated");

    // An MCP error (the live run: the agent first sent `prompt` instead of `question`).
    let r = asked("mcp-error");
    r.call("PostToolUse", &post_tool_with("c2", "call_mcp_tool", so_ask(json!({})), MCP_ERROR, Some("")));
    let block = last(&r)["message"]["content"][0].clone();
    assert_eq!((block["is_error"].as_bool(), block["content"].as_str()), (Some(true), Some(MCP_ERROR)));
    assert!(ends_unvalidated(&r), "a failed consult is no consult: let go, and marked");

    // A result that is not a Second Opinion answer (the server's own refusal, shown as text).
    let r = asked("not-an-answer");
    r.call("PostToolUse", &post_tool_with("c2", "call_mcp_tool", so_ask(json!({})), "", Some("hydrogen: no agy account with quota left. Tried: none enabled")));
    assert_eq!(last(&r)["message"]["content"][0]["is_error"], true);
    assert!(ends_unvalidated(&r));

    // No result at all (an agy that does not hand it over): nothing is known about the answer, so nothing is claimed.
    let r = asked("no-result");
    r.call("PostToolUse", &post_tool_with("c2", "call_mcp_tool", so_ask(json!({})), "", None));
    assert_eq!(last(&r)["type"], "assistant", "no result line: {}", r.journal());
    assert!(ends_unvalidated(&r));
}

// ───────────────────────────── the live run, replayed ─────────────────────────────

/// Every hook payload of one real turn, scrubbed (agy 1.5.26 `-p`, gemini-4-hydrogen-low, 2026-12-08, an isolated
/// config home, the plugin files of this repository and this adapter answering). The turn creates and edits ordinary
/// files, tries to write under a folder a block rule protects, runs two commands (one fails), edits `net/proto.txt`,
/// is held, consults Second Opinion through `call_mcp_tool` (first with a wrong argument) and ends.
const LIVE_TURN: &str = include_str!("fixtures/agy_hook_probe.jsonl");
const LIVE_CONV: &str = "00000000-0000-4000-8000-000000000001";

/// The data folder of that run: the mode at "consult", one block rule.
fn live_rig(tag: &str) -> Rig {
    let r = Rig::new(tag, Level::Consult);
    r.rules(json!([{
        "id": "probe-no-forbidden", "enabled": true, "action": "block", "message": "Nothing is written under forbidden/ (the owner of this test said so).",
        "when": [{ "tool": ["Write", "Edit", "MultiEdit", "NotebookEdit"], "path": "C:/e2e/repo/forbidden/**" }, { "tool": ["Bash", "PowerShell"], "command": "(?i)forbidden[\\\\/]" }],
    }]));
    r
}

#[test]
fn the_live_turn_replayed_gets_the_same_answers() {
    let r = live_rig("live");
    let mut said: Vec<String> = Vec::new();
    let mut states: Vec<String> = Vec::new();
    let mut events = 0;
    for line in LIVE_TURN.lines().filter(|l| !l.trim().is_empty()) {
        let v: Value = serde_json::from_str(line).expect("a fixture line");
        let event = v["event"].as_str().unwrap();
        events += 1;
        if let Some(out) = r.call(event, &v["payload"]) {
            let kind = if out["injectSteps"].is_array() { "context" } else { out["decision"].as_str().unwrap_or("?") };
            said.push(format!("{event}:{kind}"));
            let text = out["reason"].as_str().unwrap_or("");
            match kind {
                "deny" => assert!(text.contains("the owner of this test said so"), "{out}"),
                "continue" => assert!(text.starts_with(si_mode::MARKER) && text.contains("C:/e2e/repo/net/proto.txt") && text.ends_with(AGY_MCP_HINT), "{out}"),
                _ => assert!(out["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap().starts_with(si_mode::MARKER), "{out}"),
            }
        }
        let state = pane_si(&r.data, &r.pane).map(|i| i.state).unwrap_or_default();
        if states.last() != Some(&state) {
            states.push(state);
        }
    }
    assert_eq!(events, 45);
    // What the hook answered live (the rest of the 45 calls: nothing on stdout), and its log.
    assert_eq!(said, ["PreInvocation:context", "PreToolUse:deny", "Stop:continue"]);
    // The two consults after the hold each leave the line of their work-tree snapshot.
    assert_eq!(r.log(), ["UserPromptSubmit:context", "PreToolUse:deny", "Stop:block", "PreToolUse:allow", "PreToolUse:allow", "Stop:allow"]);
    let log = std::fs::read_to_string(r.data.join("si").join("hook.log")).unwrap();
    assert!(!log.contains("unvalidated") && !log.contains("unreadable"), "the consult counted and the journal was read: {log}");
    // What the indicator shows along the turn.
    assert_eq!(states, ["idle", "due", "blocked", "ok"]);
    let end = pane_si(&r.data, &r.pane).unwrap();
    assert_eq!((end.level.as_str(), end.turn, end.session, end.reason.as_deref()), ("consult", 1, 1, Some("path")));

    // The journal: one result per call, with what the mode needs and nothing of what was written.
    let journal = std::fs::read_to_string(state_dir(&r.data).join(format!("{LIVE_CONV}.jsonl"))).unwrap();
    let lines: Vec<Value> = journal.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let result_of = |id: &str| {
        let found: Vec<&Value> = lines.iter().flat_map(|l| l["message"]["content"].as_array().into_iter().flatten()).filter(|b| b["type"] == "tool_result" && b["tool_use_id"] == id).collect();
        assert_eq!(found.len(), 1, "one result for {id}");
        (found[0]["is_error"].as_bool().unwrap(), found[0]["content"].as_str().unwrap().to_string())
    };
    assert_eq!(result_of("call_6710643875303800412"), (false, String::new()), "echo probe-shell");
    assert_eq!(result_of("call_17248778072459408828"), (true, String::new()), "cmd /c exit 3");
    let (refused, why) = result_of("call_5023609060306731636");
    assert!(refused && why.contains("probe-no-forbidden"), "the refused write: {why}");
    let (failed, why) = result_of("call_5356378467665821780");
    assert!(failed && why.starts_with("MCP error -32602"), "the consult with the wrong argument: {why}");
    let (failed, answer) = result_of("call_13980599359006694511");
    assert!(!failed && answer.starts_with("(context continue (default)") && answer.lines().next().unwrap().contains("[context_used=fresh by=default]"), "{answer}");
    let writes: Vec<&Value> = lines.iter().flat_map(|l| l["message"]["content"].as_array().into_iter().flatten()).filter(|b| b["type"] == "tool_use" && b["name"] == "Write").collect();
    assert_eq!(writes.len(), 2);
    assert!(writes.iter().all(|w| w["input"]["content"] == "~\n"), "line counts only: {writes:?}");
    let edit = lines.iter().flat_map(|l| l["message"]["content"].as_array().into_iter().flatten()).find(|b| b["name"] == "Edit").unwrap();
    assert_eq!(edit["input"], json!({ "file_path": "C:\\e2e\\repo\\notes.txt", "old_string": "~\n", "new_string": "~\n" }));
}

/// The same payloads with the mode off: the rule still refuses, nothing else is said and nothing is kept.
#[test]
fn the_live_turn_with_the_mode_off_keeps_only_the_rule() {
    let r = live_rig("live-off");
    si_mode::write_config(&r.data.join("si"), &si_mode::Config::default()).unwrap();
    let mut said = Vec::new();
    for line in LIVE_TURN.lines().filter(|l| !l.trim().is_empty()) {
        let v: Value = serde_json::from_str(line).unwrap();
        if let Some(out) = r.call(v["event"].as_str().unwrap(), &v["payload"]) {
            said.push(format!("{}:{}", v["event"].as_str().unwrap(), out["decision"].as_str().unwrap_or("?")));
        }
    }
    assert_eq!(said, ["PreToolUse:deny"]);
    assert!(!state_dir(&r.data).join(format!("{LIVE_CONV}.jsonl")).exists(), "no journal with the mode off");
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
    r.call("PreInvocation", &pre_inv(1));
    r.call("Stop", &stop());
    assert_eq!(state(&r).unwrap().1, "blocked");
    r.call("PreInvocation", &pre_inv(0)); // the continuation the hook asked for
    r.tool("c2", "call_mcp_tool", so_ask(json!({})));
    assert_eq!(state(&r), Some(("consult".into(), "ok".into(), 1, Some("path".into()))));
    r.call("PreInvocation", &pre_inv(1));
    assert_eq!(r.call("Stop", &stop()), None);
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

        let st = install(&g, &bk(&g), false).expect("installed");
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
        assert_eq!(install(&g, &bk(&g), false).unwrap().state, "current");
        assert_eq!(snapshot(&g), after);
        // agy makes its own data folder for a plugin it loaded.
        std::fs::create_dir_all(g.join("antigravity-cli").join("plugin_data").join(PLUGIN_NAME)).unwrap();

        assert_eq!(remove(&g, &bk(&g), false).expect("removed").state, "absent");
        let mut end = snapshot(&g);
        end.retain(|(p, _)| p != "antigravity-cli/plugin_data");
        assert_eq!(end, before, "with_plugins={with_plugins}");
        assert_eq!(remove(&g, &bk(&g), false).unwrap().state, "absent", "removing twice is fine");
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
    assert!(install(&g, &bk(&g), false).is_err());
    assert!(remove(&g, &bk(&g), false).is_err());
    assert_eq!(snapshot(&g), before);

    // Not an Antigravity config home (never opened): nothing is created.
    let empty = tmpdir("nohome").join(".gemini");
    assert_eq!(status(&empty).state, "unavailable");
    assert!(install(&empty, &bk(&empty), false).is_err());
    assert!(!empty.exists());
}

#[test]
fn user_files_added_to_the_plugin_folder_survive_an_update_and_a_removal() {
    let g = gemini("added", false);
    install(&g, &bk(&g), false).unwrap();
    let dir = plugin_dir(&g);
    std::fs::write(dir.join("notes.txt"), "mine").unwrap();
    assert_eq!(status(&g).state, "current");
    assert_eq!(install(&g, &bk(&g), false).unwrap().state, "current");
    let st = remove(&g, &bk(&g), false).unwrap();
    assert_eq!(st.state, "foreign", "what the user added stays, and so does its folder");
    assert_eq!(std::fs::read_to_string(dir.join("notes.txt")).unwrap(), "mine");
    assert!(!dir.join("hooks.json").exists() && !dir.join("hook.cmd").exists());
}

/// Where a test keeps the copies of edited files: next to the config home, outside it.
fn bk(g: &Path) -> PathBuf {
    g.parent().unwrap().join("orchestra-data").join("agy-plugin-backups").join("acc")
}

/// The copies made so far: (file name, text).
fn backed_up(g: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for d in std::fs::read_dir(bk(g)).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(d.path()).unwrap().flatten() {
            out.push((f.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(f.path()).unwrap()));
        }
    }
    out.sort();
    out
}

const EDIT: &str = "@echo off\r\nrem my fix for a newer agy\r\n";

#[test]
fn an_edited_plugin_file_is_never_overwritten_or_deleted_without_asking() {
    let g = gemini("edited", false);
    install(&g, &bk(&g), false).unwrap();
    let dir = plugin_dir(&g);
    let record: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(RECORD)).unwrap()).unwrap();
    assert_eq!(record["version"], 2);
    assert_eq!(record["files"].as_object().map(|m| m.len()), Some(plugin_files().len()), "a hash per file written");
    std::fs::write(dir.join("hook.cmd"), EDIT).unwrap();
    let st = status(&g);
    assert_eq!((st.state.as_str(), st.modified.clone()), ("modified", vec!["hook.cmd".to_string()]));

    // Not asked: refused, and nothing moved.
    let before = snapshot(&g);
    let e = install(&g, &bk(&g), false).unwrap_err();
    assert!(e.contains("hook.cmd"), "{e}");
    assert!(remove(&g, &bk(&g), false).unwrap_err().contains("hook.cmd"));
    assert_eq!(snapshot(&g), before);
    assert!(!bk(&g).exists(), "no copy without a reason");

    // Asked: a copy first, then the update.
    let st = install(&g, &bk(&g), true).unwrap();
    assert_eq!(st.state, "current");
    let copy = st.backup.expect("where the copy is");
    assert_eq!(std::fs::read_to_string(Path::new(&copy).join("hook.cmd")).unwrap(), EDIT);
    assert!(!Path::new(&copy).starts_with(&g), "never inside agy's config, where it could load as a plugin");

    // Same for a removal.
    std::fs::write(dir.join("hooks.json"), "{ \"mine\": true }").unwrap();
    assert_eq!(status(&g).modified, vec!["hooks.json".to_string()]);
    let st = remove(&g, &bk(&g), true).unwrap();
    assert_eq!(st.state, "absent");
    assert!(backed_up(&g).contains(&("hooks.json".to_string(), "{ \"mine\": true }".to_string())));
    assert!(backed_up(&g).contains(&("hook.cmd".to_string(), EDIT.to_string())));
}

#[test]
fn a_file_of_a_newer_install_or_the_recorded_one_is_not_an_edit() {
    let g = gemini("versions", false);
    install(&g, &bk(&g), false).unwrap();
    let dir = plugin_dir(&g);
    // What an older Orchestra wrote (its hash is in the record): outdated, not edited.
    let older = "@echo off\r\nrem an older version\r\n";
    let mut record: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(RECORD)).unwrap()).unwrap();
    record["files"]["hook.cmd"] = json!(sha256_hex(older.as_bytes()));
    std::fs::write(dir.join(RECORD), record.to_string()).unwrap();
    std::fs::write(dir.join("hook.cmd"), older).unwrap();
    let st = status(&g);
    assert_eq!((st.state.as_str(), st.modified.len()), ("outdated", 0));
    assert_eq!(install(&g, &bk(&g), false).unwrap().state, "current", "an untouched older plugin updates without asking");
    assert!(!bk(&g).exists());
    // An update interrupted half-way: this version's file under the old record is not an edit either.
    std::fs::write(dir.join(RECORD), record.to_string()).unwrap();
    assert_eq!(status(&g).state, "current");
}

#[test]
fn a_record_from_before_the_hashes_treats_any_difference_as_an_edit() {
    let g = gemini("legacy", false);
    install(&g, &bk(&g), false).unwrap();
    let dir = plugin_dir(&g);
    // The record the first plugin version wrote: no `version`, no `files`.
    std::fs::write(dir.join(RECORD), "{\n  \"by\": \"Orchestra\",\n  \"created\": [\"config/plugins\"]\n}\n").unwrap();
    assert_eq!(status(&g).state, "current", "untouched files of the one version shipped before");
    std::fs::write(dir.join("plugin.json"), "{ \"name\": \"orchestra\", \"version\": \"mine\" }").unwrap();
    assert_eq!(status(&g).modified, vec!["plugin.json".to_string()]);
    assert!(remove(&g, &bk(&g), false).is_err());
    assert_eq!(remove(&g, &bk(&g), true).unwrap().state, "absent");
    assert!(!g.join("config").join("plugins").exists(), "the folders the legacy record says it made are still removed");
}

#[test]
fn an_interrupted_install_is_still_ours_and_the_next_one_finishes_it() {
    let g = gemini("interrupted", false);
    let dir = plugin_dir(&g);
    // Died right after the record (written first in a fresh folder): ours, nothing to lose, finished by Install.
    install(&g, &bk(&g), false).unwrap();
    for (name, _) in plugin_files() {
        std::fs::remove_file(dir.join(name)).unwrap();
    }
    std::fs::write(dir.join(format!("hook.cmd{TMP_SUFFIX}")), "half").unwrap();
    let st = status(&g);
    assert_eq!((st.state.as_str(), st.modified.len()), ("incomplete", 0), "a missing file is not an edit, and agy would not load it");
    assert_eq!(install(&g, &bk(&g), false).unwrap().state, "current");
    assert!(!dir.join(format!("hook.cmd{TMP_SUFFIX}")).exists(), "the temporary copy is cleared");
    // And Remove takes the leftovers too, then the folders the record says it made.
    std::fs::write(dir.join(format!("plugin.json{TMP_SUFFIX}")), "half").unwrap();
    assert_eq!(remove(&g, &bk(&g), false).unwrap().state, "absent");
    assert!(!g.join("config").join("plugins").exists());

    // An install by an older Orchestra that died before its record: only our files, byte for byte (and maybe a
    // temporary copy of one). Finished by Install, which writes the record first.
    std::fs::create_dir_all(&dir).unwrap();
    let (name, text) = plugin_files().remove(0);
    std::fs::write(dir.join(name), &text).unwrap();
    std::fs::write(dir.join(format!("{name}{TMP_SUFFIX}")), "half").unwrap();
    assert_eq!(status(&g).state, "incomplete");
    assert_eq!(install(&g, &bk(&g), false).unwrap().state, "current");
    // Died right after making the folder (empty, or only a temporary copy of the record): ours too.
    remove(&g, &bk(&g), false).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(status(&g).state, "incomplete");
    std::fs::write(dir.join(format!("{RECORD}{TMP_SUFFIX}")), "half").unwrap();
    assert_eq!(status(&g).state, "incomplete");
    assert_eq!(install(&g, &bk(&g), false).unwrap().state, "current");
    // With anything else in it, it is somebody else's.
    remove(&g, &bk(&g), false).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), format!("{text} ")).unwrap();
    assert_eq!(status(&g).state, "foreign");
}

#[test]
fn a_version_1_install_knows_the_files_that_version_shipped() {
    let g = gemini("v1", false);
    install(&g, &bk(&g), false).unwrap();
    let dir = plugin_dir(&g);
    std::fs::write(dir.join(RECORD), "{ \"by\": \"Orchestra\", \"created\": [] }").unwrap();
    // As if this version's plugin had changed since: the file on disk is version 1's, untouched.
    let newer: Vec<(&'static str, String)> = plugin_files().into_iter().map(|(n, t)| (n, format!("{t}\n"))).collect();
    assert!(edited_against(&dir, &newer, SHIPPED_V1).is_empty(), "a shipped version-1 file is not an edit");
    assert_eq!(edited_against(&dir, &newer, &[]), ["plugin.json", "hooks.json", "hook.cmd"], "without the table it would look edited");
    // The table is the one shipped: today's bundle is still version 1's (when it changes, keep these hashes).
    for (name, text) in plugin_files() {
        let pinned = SHIPPED_V1.iter().find(|(n, _)| *n == name).map(|(_, h)| *h);
        assert!(pinned.is_some(), "{name}");
        if pinned != Some(sha256_hex(text.as_bytes()).as_str()) {
            eprintln!("note: {name} changed since version 1; SHIPPED_V1 must keep the old hash");
        }
    }
}

#[test]
fn odd_or_huge_plugin_files_are_never_overwritten_without_asking() {
    let g = gemini("odd", false);
    install(&g, &bk(&g), false).unwrap();
    let dir = plugin_dir(&g);
    // A folder where a file was: not ours to replace without asking.
    std::fs::remove_file(dir.join("hooks.json")).unwrap();
    std::fs::create_dir(dir.join("hooks.json")).unwrap();
    assert_eq!(status(&g).modified, vec!["hooks.json".to_string()]);
    // Not copied, not replaced: the user moves it, and no empty backup folder is left behind.
    let e = install(&g, &bk(&g), true).unwrap_err();
    assert!(e.contains("not a file"), "{e}");
    assert!(!bk(&g).exists());
    std::fs::remove_dir(dir.join("hooks.json")).unwrap();
    // Too big to be ours: not even read.
    std::fs::write(dir.join("hook.cmd"), vec![b'x'; FILE_MAX as usize + 1]).unwrap();
    assert_eq!(status(&g).modified, vec!["hook.cmd".to_string()]);
}

#[test]
fn no_copy_no_change_when_the_copy_cannot_be_made() {
    let g = gemini("nocopy", false);
    install(&g, &bk(&g), false).unwrap();
    let dir = plugin_dir(&g);
    std::fs::write(dir.join("hook.cmd"), EDIT).unwrap();
    // The backups folder cannot be created (a file is in the way).
    std::fs::create_dir_all(bk(&g).parent().unwrap()).unwrap();
    std::fs::write(bk(&g), "in the way").unwrap();
    assert!(install(&g, &bk(&g), true).is_err());
    assert!(remove(&g, &bk(&g), true).is_err());
    assert_eq!(std::fs::read_to_string(dir.join("hook.cmd")).unwrap(), EDIT, "the edit is still there");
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
    install(&g, &bk(&g), false).unwrap();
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
        fn data(&self, b: Vec<u8>) -> bool {
            self.0.lock().unwrap().extend(b);
            true
        }
    }
    let run = |env: HashMap<String, String>| -> String {
        let (tx, rx) = mpsc::channel();
        let args = vec!["/c".to_string(), format!("echo M[%{MARKER_ENV}%] E[%{EXE_ENV}%] D[%{DIR_ENV}%]")];
        let spec = crate::pty::SpawnSpec { id: "t".into(), program: "cmd.exe".into(), args, cwd: None, env, cols: 200, rows: 24, remote_claude: None };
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

// ───────────────────────────── capability flags ─────────────────────────────

/// The agent descriptor (src/lib/agentkinds.json) is where the flags live; the adapter only adds which parts no live
/// run has shown.
#[test]
fn the_capability_flags_are_the_descriptors() {
    let c = caps();
    assert_eq!((c.hooks, c.si_mode, c.guard_rules, c.receipts), ("agy-plugin", true, true, false));
    assert_eq!(crate::agent_kinds::caps("agy").hooks, "agy-plugin", "by alias too");
    assert!(NOT_IN_THE_LIVE_RUN.iter().all(|p| PARTS.contains(p)));
    // Nothing is claimed as seen live beyond what the live run exercises.
    match c.verified {
        "live" => assert_eq!(c.experimental, NOT_IN_THE_LIVE_RUN),
        v => {
            assert_eq!(v, "docs-only");
            assert_eq!(c.experimental, PARTS);
        }
    }
}

/// The core names Second Opinion's tools as Claude Code shows them; agy reaches MCP tools through `call_mcp_tool`.
/// Everything the mode tells the agent says so, after the core's own text.
#[test]
fn the_modes_texts_say_how_the_tools_are_reached_in_agy() {
    let r = Rig::new("words", Level::Consult);
    let ctx = r.call("PreInvocation", &pre_inv(0)).expect("the notice of the mode");
    let ctx = ctx["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap().to_string();
    let launch = r.call("PreToolUse", &pre_tool("c0", "invoke_subagent", json!({ "Subagents": [{ "TypeName": "coder", "Prompt": "fix y" }] }))).expect("refused");
    r.tool("c1", "write_to_file", write_args("C:\\work\\repo\\net\\proto.txt", "x"));
    let held = r.call("Stop", &stop()).expect("held");
    for text in [ctx.as_str(), launch["reason"].as_str().unwrap(), held["reason"].as_str().unwrap()] {
        assert!(text.starts_with(si_mode::MARKER), "{text}");
        assert!(text.ends_with(AGY_MCP_HINT) && text.contains("`second-opinion`") && text.contains("`call_mcp_tool`"), "{text}");
        // The live run: told only the tool, the agent first sent `prompt` and got an MCP error. The argument is named.
        assert!(text.contains("ServerName") && text.contains("ToolName") && text.contains("Arguments") && text.contains("question"), "{text}");
    }
    // The core still tells its own hold and its own refusal apart in the journal: neither is asked twice.
    assert_eq!(r.call("Stop", &stop()), None);
    assert_eq!(r.call("PreToolUse", &pre_tool("c2", "invoke_subagent", json!({ "Subagents": [{ "TypeName": "coder", "Prompt": "fix y" }] }))), None);
}

#[test]
fn the_write_barrier_holds_in_antigravity_panes_at_every_level() {
    // As in Claude Code terminals: an agent may not change the mode's own files, its programs or the guard rules,
    // whatever the pane's level, and reading them stays allowed.
    for (tag, level) in [("barrier-on", Level::Consult), ("barrier-off", Level::Off)] {
        let r = Rig::new(tag, level);
        let config = r.data.join("si").join("config.json").to_string_lossy().into_owned();
        let out = r.call("PreToolUse", &pre_tool("w1", "write_to_file", write_args(&config, "{}"))).expect("a file write into the mode's folder is refused");
        assert_eq!(out["decision"], "deny", "{tag}: {out}");
        assert!(out["reason"].as_str().unwrap().contains(crate::si_protect::DENY_CODE), "{tag}: {out}");

        let rules = r.data.join("guard").join("rules.json").to_string_lossy().into_owned();
        let shell = format!("Set-Content -Path '{rules}' -Value '[]'");
        let out = r.call("PreToolUse", &pre_tool("w2", "run_command", json!({ "CommandLine": shell, "Cwd": REPO }))).expect("a shell write into the guard folder is refused");
        assert_eq!(out["decision"], "deny", "{tag}: {out}");

        let read = format!("Get-Content '{}'", r.data.join("si").join("hook.log").to_string_lossy());
        assert_eq!(r.call("PreToolUse", &pre_tool("r1", "run_command", json!({ "CommandLine": read, "Cwd": REPO }))), None, "{tag}: reading is allowed");
        assert_eq!(r.call("PreToolUse", &pre_tool("w3", "write_to_file", write_args("C:\\work\\repo\\src\\main.rs", "fn main() {}"))), None, "{tag}: the project's own files are the agent's");
    }
}

#[test]
fn the_advisors_question_gets_the_work_tree_snapshot() {
    // The mode keeps the work tree as it was when the advisor was asked (what it could see), under the journal's id
    // of the call, so that a change made while the advisor worked counts as unseen.
    for (tag, level, kept) in [("treesnap", Level::Consult, true), ("treesnap-off", Level::Off, false)] {
        let r = Rig::new(tag, level);
        let repo = r.data.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let out = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", r.data.join("empty.gitconfig"))
            .output()
            .expect("git must be installed for this test");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let mut ask = pre_tool("a1", "call_mcp_tool", so_ask(json!({})));
        ask["cwd"] = json!(repo.to_string_lossy());
        assert_eq!(r.call("PreToolUse", &ask), None, "{tag}: the question runs");
        assert_eq!(crate::si_tree::load_consult(&r.data.join("si"), &r.pane, "a1").is_some(), kept, "{tag}: {:?}", r.log());
    }
}
