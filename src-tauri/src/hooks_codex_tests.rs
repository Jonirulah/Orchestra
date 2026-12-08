//! Tests of the Codex adapter (hooks_codex.rs).
//!
//! The payloads are fixtures written from Codex's official schemas and source at rust-v0.174.0 (each file names its
//! sources). They were NOT captured from a live run: Codex CLI is not installed where this was built. What these
//! tests prove is Orchestra's side (the translation, the decisions, what is printed); `scripts/e2e-si-codex.mjs` is
//! the check against a real Codex.

use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::si_mode::{Config, MARKER};

const PANE: &str = "p-codex1";
const SESSION: &str = "019b2c4e-7a10-7d43-9c1e-5f2a6b7c8d90";
const CWD: &str = r"C:\work\repo";

const FIXTURES: &[(&str, &str)] = &[
    ("user_prompt_submit", include_str!("fixtures/codex_hook_user_prompt_submit.json")),
    ("pre_bash", include_str!("fixtures/codex_hook_pre_bash.json")),
    ("post_bash", include_str!("fixtures/codex_hook_post_bash.json")),
    ("pre_apply_patch", include_str!("fixtures/codex_hook_pre_apply_patch.json")),
    ("post_apply_patch", include_str!("fixtures/codex_hook_post_apply_patch.json")),
    ("pre_mcp", include_str!("fixtures/codex_hook_pre_mcp.json")),
    ("post_mcp", include_str!("fixtures/codex_hook_post_mcp.json")),
    ("pre_spawn_agent", include_str!("fixtures/codex_hook_pre_spawn_agent.json")),
    ("stop", include_str!("fixtures/codex_hook_stop.json")),
    ("pre_model_request", include_str!("fixtures/codex_hook_pre_model_request.json")),
];

fn fixture_file(name: &str) -> Value {
    let text = FIXTURES.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("no fixture {name}")).1;
    serde_json::from_str(text).unwrap()
}

/// The hook payload of a fixture.
fn fixture(name: &str) -> Value {
    fixture_file(name)["payload"].clone()
}

/// `v` with the top-level keys of `patch` set.
fn with(mut v: Value, patch: Value) -> Value {
    for (k, val) in patch.as_object().unwrap() {
        v[k.as_str()] = val.clone();
    }
    v
}

fn tmpdir(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("orchestra-codexhook-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A data folder in which the test pane is at `level`.
fn data_at(tag: &str, level: Level) -> PathBuf {
    let d = tmpdir(tag);
    let mut cfg = Config::default();
    if level != Level::Off {
        cfg.panes.insert(PANE.into(), level);
    }
    std::fs::create_dir_all(d.join("si")).unwrap();
    si_mode::write_config(&d.join("si"), &cfg).unwrap();
    d
}

/// The user's guard rules of a data folder.
fn rules(data: &Path, rules: Value) {
    let dir = data.join("guard");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("rules.json"), json!({ "version": 1, "rules": rules }).to_string()).unwrap();
}

/// One hook call through the REAL decision cores, the same two `run` uses. The pane is the adapter's to give: it
/// passes the one of its environment (here, of the test) to the mode as `orchestra_pane`.
fn call_as(pane: Option<&str>, event: &str, payload: &str, data: &Path) -> Option<String> {
    let cores = Cores { si: &si_mode::hook_decide, guard: &crate::guard_hook::hook_decide };
    handle(event, payload, data, &HookEnv { pane: pane.map(str::to_string) }, &cores)
}

fn call(event: &str, payload: &Value, data: &Path) -> Option<String> {
    call_as(Some(PANE), event, &payload.to_string(), data)
}

fn prompt(data: &Path) -> Option<String> {
    call("UserPromptSubmit", &fixture("user_prompt_submit"), data)
}
fn pre(data: &Path, name: &str) -> Option<String> {
    call("PreToolUse", &fixture(name), data)
}
fn post(data: &Path, name: &str) -> Option<String> {
    call("PostToolUse", &fixture(name), data)
}
fn stop(data: &Path, active: bool) -> Option<String> {
    call("Stop", &with(fixture("stop"), json!({ "stop_hook_active": active })), data)
}

fn shadow_file(data: &Path) -> PathBuf {
    state_dir(data).join(format!("{SESSION}.jsonl"))
}

fn shadow(data: &Path) -> Vec<Value> {
    std::fs::read_to_string(shadow_file(data)).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn hook_log(data: &Path) -> Vec<Value> {
    std::fs::read_to_string(data.join("si").join("hook.log")).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// What Codex accepts on stdout, per event. Its output schemas have `additionalProperties: false`:
/// https://github.com/openai/codex/blob/rust-v0.174.0/codex-rs/hooks/schema/generated/<event>.command.output.schema.json
/// and the docs (https://learn.chatgpt.com/docs/hooks.md): "`permissionDecision: "ask"`, legacy `decision: "approve"`,
/// `continue: false`, `stopReason`, and `suppressOutput` are parsed but not supported yet".
fn codex_out(event: &str, out: &str) -> Value {
    assert!(out.is_ascii(), "stdout crosses a console code page, ASCII only: {out}");
    let v: Value = serde_json::from_str(out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
    let top: &[&str] = match event {
        "Stop" => &["continue", "decision", "reason", "stopReason", "suppressOutput", "systemMessage"],
        _ => &["continue", "decision", "hookSpecificOutput", "reason", "stopReason", "suppressOutput", "systemMessage"],
    };
    for k in v.as_object().expect("an object").keys() {
        assert!(top.contains(&k.as_str()), "{event}: `{k}` is not in Codex's output schema: {out}");
    }
    for k in ["continue", "stopReason", "suppressOutput"] {
        assert!(v.get(k).is_none(), "{event}: `{k}` is parsed but not supported by Codex: {out}");
    }
    if let Some(h) = v.get("hookSpecificOutput") {
        let inner: &[&str] = match event {
            "PreToolUse" => &["additionalContext", "hookEventName", "permissionDecision", "permissionDecisionReason", "updatedInput"],
            "PostToolUse" => &["additionalContext", "hookEventName", "updatedMCPToolOutput"],
            "UserPromptSubmit" => &["additionalContext", "hookEventName"],
            _ => panic!("{event} has no hookSpecificOutput: {out}"),
        };
        for k in h.as_object().expect("an object").keys() {
            assert!(inner.contains(&k.as_str()), "{event}: `hookSpecificOutput.{k}` is not in Codex's output schema: {out}");
        }
        assert_eq!(h["hookEventName"], event, "{out}");
        if let Some(d) = h.get("permissionDecision") {
            assert_eq!(d, "deny", "only `deny` is supported: {out}");
            assert!(h["permissionDecisionReason"].as_str().is_some_and(|r| !r.trim().is_empty()), "{out}");
        }
    }
    if let Some(d) = v.get("decision") {
        assert_eq!(event, "Stop", "{out}");
        assert_eq!(d, "block", "{out}");
        assert!(v["reason"].as_str().is_some_and(|r| !r.trim().is_empty()), "{out}");
    }
    v
}

// ───────────────────────────── the fixtures are what the schema says ─────────────────────────────

/// `required` and the other `properties` of each input schema (all `additionalProperties: false`):
/// https://github.com/openai/codex/blob/rust-v0.174.0/codex-rs/hooks/schema/generated/pre-tool-use.command.input.schema.json
/// (and post-tool-use, user-prompt-submit, stop, model-request in the same folder).
fn input_schema(event: &str) -> (Vec<&'static str>, Vec<&'static str>) {
    if event == "PreModelRequest" {
        let required = vec!["attempt_number", "cwd", "hook_event_name", "kind", "model", "request_id", "session_id", "thread_id", "transcript_path", "turn_id"];
        return (required, vec!["agent_id", "agent_type"]);
    }
    let mut required = vec!["cwd", "hook_event_name", "model", "permission_mode", "session_id", "transcript_path", "turn_id"];
    let optional = match event {
        "PreToolUse" => {
            required.extend(["tool_input", "tool_name", "tool_use_id"]);
            vec!["agent_id", "agent_type"]
        }
        "PostToolUse" => {
            required.extend(["tool_input", "tool_name", "tool_response", "tool_use_id"]);
            vec!["agent_id", "agent_type"]
        }
        "UserPromptSubmit" => {
            required.push("prompt");
            vec!["agent_id", "agent_type"]
        }
        "Stop" => {
            required.extend(["last_assistant_message", "stop_hook_active"]);
            vec![]
        }
        other => panic!("no schema for {other}"),
    };
    (required, optional)
}

#[test]
fn fixtures_match_the_official_input_schemas() {
    for (name, _) in FIXTURES {
        let file = fixture_file(name);
        let sources = file["_source"].as_array().unwrap_or_else(|| panic!("{name}: no _source"));
        assert!(sources.iter().any(|s| s.as_str().is_some_and(|s| s.contains("github.com/openai/codex/blob/rust-v0.174.0/"))), "{name}: no official source");
        assert!(file["_note"].as_str().is_some_and(|n| n.contains("NOT captured from a live run")), "{name}: must say it is not a capture");
        let p = &file["payload"];
        let event = p["hook_event_name"].as_str().unwrap();
        let (required, optional) = input_schema(event);
        for k in &required {
            assert!(p.get(*k).is_some(), "{name}: required `{k}` is missing");
        }
        for k in p.as_object().unwrap().keys() {
            assert!(required.contains(&k.as_str()) || optional.contains(&k.as_str()), "{name}: `{k}` is not in the schema of {event}");
        }
        assert!(event == "PreModelRequest" || ["default", "acceptEdits", "plan", "dontAsk", "bypassPermissions"].contains(&p["permission_mode"].as_str().unwrap()), "{name}");
        assert!(p["transcript_path"].is_null() || p["transcript_path"].is_string(), "{name}");
        assert_eq!(p["session_id"], SESSION, "{name}");
        assert_eq!(p["cwd"], CWD, "{name}");
    }
}

// ───────────────────────────── the mode ─────────────────────────────

#[test]
fn prompt_submit_carries_the_mode_line_as_context() {
    let data = data_at("prompt", Level::Consult);
    let out = prompt(&data).expect("context for a pane in the mode");
    let v = codex_out("UserPromptSubmit", &out);
    let text = v["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert!(text.starts_with(MARKER) && text.contains("level \"consult\""), "{text}");
    // The shadow transcript starts with the prompt: when, which turn, and not what was asked.
    let lines = shadow(&data);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["type"], "user");
    assert_eq!(lines[0]["promptId"], "turn-1");
    assert_eq!(lines[0]["message"]["content"], "");
    assert!(lines[0]["timestamp"].as_str().and_then(crate::agents::iso_to_epoch).is_some_and(|t| t > 1_700_000_000), "{}", lines[0]);
    assert!(!std::fs::read_to_string(shadow_file(&data)).unwrap().contains("change version"), "the prompt's text is not kept");
    // The mode's core writes the hook log itself, one line per decision, for the pane the adapter named.
    let log = hook_log(&data);
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!((log[0]["event"].as_str(), log[0]["decision"].as_str(), log[0]["pane"].as_str(), log[0]["level"].as_str()), (Some("UserPromptSubmit"), Some("context"), Some(PANE), Some("consult")));
}

#[test]
fn a_pane_out_of_the_mode_gets_nothing_and_leaves_no_transcript() {
    let data = data_at("off", Level::Off);
    assert_eq!(prompt(&data), None);
    assert_eq!(pre(&data, "pre_apply_patch"), None);
    assert_eq!(post(&data, "post_apply_patch"), None);
    assert_eq!(pre(&data, "pre_spawn_agent"), None);
    assert_eq!(stop(&data, false), None);
    // Only the stamp the doctor reads: nothing about the session.
    let names: Vec<String> = std::fs::read_dir(state_dir(&data)).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["last-run.json"]);
    assert!(matches!(last_hook(&data), Some((age, true)) if age < 60));
    assert!(hook_log(&data).is_empty(), "nothing decided, nothing logged");
}

#[test]
fn stop_blocks_once_then_allows() {
    let data = data_at("stop", Level::Consult);
    prompt(&data);
    assert_eq!(pre(&data, "pre_apply_patch"), None, "an edit is not refused: the consult is asked for at the end");
    assert_eq!(post(&data, "post_apply_patch"), None);

    let out = stop(&data, false).expect("a turn that changed net/ without a consult is held");
    let v = codex_out("Stop", &out);
    assert_eq!(v["decision"], "block");
    let reason = v["reason"].as_str().unwrap();
    assert!(reason.starts_with(MARKER) && reason.contains("net/proto.txt") && reason.contains("Second Opinion"), "{reason}");
    assert_eq!(v.as_object().unwrap().len(), 2, "decision and reason, nothing else: {out}");

    // Codex continues the turn with the reason as a prompt and says so on the next Stop.
    assert_eq!(stop(&data, true), None, "never twice in a turn (stop_hook_active)");
    // And should it not say so, the shadow transcript remembers that the hook already asked.
    assert_eq!(stop(&data, false), None, "never twice in a turn (recorded)");

    // The next turn starts clean.
    let turn2 = json!({ "turn_id": "turn-2" });
    call("UserPromptSubmit", &with(fixture("user_prompt_submit"), turn2.clone()), &data);
    assert_eq!(call("Stop", &with(fixture("stop"), turn2), &data), None);

    // What the core wrote down: it held once, then let go WITHOUT the level being met, and says so.
    let log = hook_log(&data);
    let stops: Vec<(&str, bool)> = log.iter().filter(|l| l["event"] == "Stop").map(|l| (l["decision"].as_str().unwrap(), l["unvalidated"] == true)).collect();
    assert_eq!(stops, [("block", false), ("allow", true), ("allow", true), ("allow", false)]);
    let let_go = log.iter().find(|l| l["unvalidated"] == true).unwrap();
    assert_eq!((let_go["reason"].as_str(), let_go["unmet"].as_str()), (Some("path"), Some("none")));
    assert!(log.iter().all(|l| l["pane"] == PANE && l["level"] == "consult"), "{log:?}");
    // The translated transcript is one the core can read: it never had to give up on it.
    assert!(log.iter().all(|l| l.get("transcript").is_none()), "{log:?}");
}

#[test]
fn a_turn_let_go_without_its_consult_shows_as_unvalidated() {
    let data = data_at("unvalidated", Level::Consult);
    prompt(&data);
    pre(&data, "pre_apply_patch");
    post(&data, "post_apply_patch");
    stop(&data, false).expect("held once");
    assert_eq!(stop(&data, true), None);
    let info = pane_info(&data, PANE, None).unwrap();
    assert_eq!((info.state.as_str(), info.reason.as_deref(), info.unmet.as_deref()), ("unvalidated", Some("path"), Some("none")));
}

#[test]
fn a_turn_without_risk_is_not_held() {
    let data = data_at("norisk", Level::Consult);
    prompt(&data);
    assert_eq!(pre(&data, "pre_bash"), None);
    assert_eq!(post(&data, "post_bash"), None);
    assert_eq!(stop(&data, false), None);
}

#[test]
fn a_turn_whose_prompt_was_not_seen_starts_at_its_first_event() {
    let data = data_at("lateturn", Level::Consult);
    prompt(&data);
    pre(&data, "pre_apply_patch");
    post(&data, "post_apply_patch");
    // Another turn ends (its prompt never reached the hooks): the edit above is not its own.
    assert_eq!(call("Stop", &with(fixture("stop"), json!({ "turn_id": "turn-9" })), &data), None);
    let prompts: Vec<Value> = shadow(&data).iter().filter(|l| l["promptId"].is_string()).map(|l| l["promptId"].clone()).collect();
    assert_eq!(prompts, [json!("turn-1"), json!("turn-9")]);
}

#[test]
fn a_consult_is_recorded_after_the_edit_and_meets_the_level() {
    let data = data_at("consult", Level::Consult);
    prompt(&data);
    pre(&data, "pre_apply_patch");
    post(&data, "post_apply_patch");
    assert_eq!(pre(&data, "pre_mcp"), None);
    assert_eq!(post(&data, "post_mcp"), None);
    assert_eq!(stop(&data, false), None, "consulted: the turn may end");

    // The order of the calls is the order of the lines: the cores decide what "after the last edit" means.
    let lines = shadow(&data);
    let at = |name: &str| lines.iter().position(|l| l["message"]["content"][0]["name"] == name).unwrap_or_else(|| panic!("no {name} in {lines:?}"));
    assert!(at("Edit") < at("mcp__second-opinion__ask"));
    // The consult as the core reads it: which tool, how it was asked, and the tag of the answer. Not the question,
    // not what the advisor said.
    let call = &lines[at("mcp__second-opinion__ask")]["message"]["content"][0];
    assert_eq!(call["input"], json!({ "context": "blind" }));
    assert_eq!(si_mode::consult_of(call["name"].as_str().unwrap(), &call["input"]).map(|c| c.cold), Some(true));
    let answer = &lines[at("mcp__second-opinion__ask") + 1]["message"]["content"][0];
    assert_eq!(answer["tool_use_id"], "call_mcp_1");
    assert_eq!(answer["is_error"], false);
    assert_eq!(answer["content"], "[context_used=blind by=agent] families=1 answered=1 failed=0 cross=0 truncated=0");
    let all = std::fs::read_to_string(shadow_file(&data)).unwrap();
    assert!(!all.contains("Review this change") && !all.contains("handshake"), "{all}");
}

#[test]
fn the_first_line_of_an_answer_is_kept_as_it_came() {
    let head = "[context_used=fresh+blind_one by=default] families=2 answered=2 failed=0 cross=1 truncated=0 avail=3 \u{b7} thread argon-1f2e";
    assert_eq!(consult_head(&format!("{head}\n\n## argon\nThe advisor goes on.")), head);
    // The older heading, with the tag inside a sentence.
    let old = "(context blind (chosen by the agent) [context_used=blind by=agent] \u{b7} thread haiku-9be05f \u{b7} blind: no transcript)";
    assert_eq!(consult_head(&format!("{old}\r\n\r\nLooks right.")), old);
    assert_eq!(consult_head("[context_used=continue by=agent]\nFine.\n## What I need from the agent\n- the log"), "[context_used=continue by=agent]\nWhat I need from the agent");
    // Without Second Opinion's tag the first line is the advisor's: not kept.
    assert_eq!(consult_head("No tag here.\nWhat I need from the agent: x"), "\nWhat I need from the agent");
    assert_eq!(consult_head("An answer without tag"), "");
    assert_eq!(consult_head("line one\n[context_used=blind by=agent] families=9 answered=9 failed=0"), "", "only the first line is Second Opinion's");
    assert_eq!(consult_head(""), "");
    let long = format!("[context_used=blind by=agent] {}", "x".repeat(5000));
    assert_eq!(consult_head(&long).chars().count(), 2000, "as far as the mode reads into the line");

    // Whatever comes back, the mode's own reader takes from the kept head exactly what it takes from the answer.
    for answer in [
        format!("{head}\n\ntext"),
        format!("{old}\n\ntext"),
        "[context_used=blind by=agent] families=1 answered=0 failed=2 cross=0 truncated=0\n\nNobody answered.".to_string(),
        "[context_used=blind by=agent] families=1 answered=x1 failed=0\ntext".to_string(),
        "[context_used=blind by=somebody] families=2 answered=2 failed=0".to_string(),
        "[context_used=<b>x</b> by=agent] families=1 answered=1 failed=0".to_string(),
        "  [context_used=continue by=default]  families=2 answered=2 failed=0".to_string(),
        "text\n[context_used=blind by=agent] families=2 answered=2 failed=0".to_string(),
        long.clone(),
        format!("{}[context_used=blind by=agent] families=2 answered=2 failed=0", "y".repeat(1990)),
        String::new(),
    ] {
        assert_eq!(si_mode::answer_head(&consult_head(&answer)), si_mode::answer_head(&answer), "{answer}");
    }
}

#[test]
fn launching_work_needs_the_plan_consulted_first() {
    let data = data_at("launch", Level::Debate);
    prompt(&data);
    let out = pre(&data, "pre_spawn_agent").expect("no consult yet: the launch is refused once");
    let v = codex_out("PreToolUse", &out);
    let reason = v["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.starts_with(MARKER) && reason.contains("PLAN"), "{reason}");

    // The refusal is in the shadow transcript as Claude Code would have it: the call and its error result.
    let lines = shadow(&data);
    let call = &lines[1]["message"]["content"][0];
    assert_eq!((call["name"].clone(), call["id"].clone(), call["input"].clone()), (json!("Agent"), json!("call_spawn_1"), json!({ "subagent_type": "worker" })));
    let result = &lines[2]["message"]["content"][0];
    assert_eq!((result["tool_use_id"].clone(), result["is_error"].clone()), (json!("call_spawn_1"), json!(true)));
    assert!(result["content"].as_str().unwrap().starts_with(MARKER));

    // Once per turn: the agent says why and launches again. The core lets it go and says the level was not met.
    assert_eq!(call_as(Some(PANE), "PreToolUse", &with(fixture("pre_spawn_agent"), json!({ "tool_use_id": "call_spawn_2" })).to_string(), &data), None);
    let log = hook_log(&data);
    let launches: Vec<(&str, bool)> = log.iter().filter(|l| l["event"] == "PreToolUse").map(|l| (l["decision"].as_str().unwrap(), l["unvalidated"] == true)).collect();
    assert_eq!(launches, [("deny", false), ("allow", true)], "{log:?}");
    assert!(log.iter().all(|l| l.get("transcript").is_none()), "{log:?}");

    // With the plan consulted first, the launch goes through.
    let data = data_at("launch-ok", Level::Consult);
    prompt(&data);
    pre(&data, "pre_mcp");
    post(&data, "post_mcp");
    assert_eq!(pre(&data, "pre_spawn_agent"), None);
    let log = hook_log(&data);
    assert_eq!(log.last().map(|l| (l["event"].as_str(), l["decision"].as_str(), l["unvalidated"] == true)), Some((Some("PreToolUse"), Some("allow"), false)), "{log:?}");
}

/// The same story as Claude Code's own transcript of a live run (fixtures/si_live_run.jsonl, third prompt: read
/// net/proto.txt, edit it, held at the end, ask one advisor blind), told by Codex's hooks: the mode's reader must take
/// the same turn from both.
#[test]
fn the_shadow_transcript_reads_like_claude_codes_own() {
    let mut claude = si_mode::Turn::default();
    claude.feed_text(include_str!("fixtures/si_live_run.jsonl"));
    assert!(claude.seen > 0 && claude.stop_blocked, "the fixture is the live run that was held: {claude:?}");

    let data = data_at("shape", Level::Consult);
    prompt(&data);
    let read = json!({ "tool_use_id": "call_read_1", "tool_input": { "command": "cat net/proto.txt" } });
    call("PreToolUse", &with(fixture("pre_bash"), read.clone()), &data);
    call("PostToolUse", &with(with(fixture("post_bash"), read), json!({ "tool_response": "version = 1\nport = 7777\n" })), &data);
    let patch = json!({ "tool_input": { "command": "*** Begin Patch\n*** Update File: net/proto.txt\n@@\n-version = 1\n+version = 2\n*** End Patch" } });
    call("PreToolUse", &with(fixture("pre_apply_patch"), patch.clone()), &data);
    call("PostToolUse", &with(fixture("post_apply_patch"), patch), &data);
    stop(&data, false).expect("held, as the live run was");
    // The answer of the live run, heading and all.
    let answer = include_str!("fixtures/si_live_run.jsonl").lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find_map(|l| l["message"]["content"][0]["content"][0]["text"].as_str().filter(|t| t.contains("[context_used=")).map(str::to_string)).expect("the consult's answer");
    pre(&data, "pre_mcp");
    call("PostToolUse", &with(fixture("post_mcp"), json!({ "tool_response": { "content": [{ "type": "text", "text": answer }] } })), &data);
    assert_eq!(stop(&data, true), None, "consulted after the edit: the turn ends");

    let mut codex = si_mode::Turn::default();
    codex.feed_text(&std::fs::read_to_string(shadow_file(&data)).unwrap());
    let view = |t: &si_mode::Turn| {
        let c: Vec<(bool, bool, bool, bool)> = t.consults.iter().map(|c| (c.panel, c.answered(), c.is_cold(), c.follow_up)).collect();
        (t.files.len(), t.lines, t.work_calls, t.agents, t.stop_blocked, t.launch_denied, t.needs_input, t.session_consults, c)
    };
    assert_eq!(view(&codex), view(&claude));
    // (the advisor of the live run asked the agent for something: that is read from the answer too)
    assert_eq!(view(&codex), (1, 1, 1, 0, true, false, true, 1, vec![(false, true, true, false)]));
    let cfg = Config::default();
    assert_eq!(si_mode::risk(&codex, &cfg).map(|r| r.code()), si_mode::risk(&claude, &cfg).map(|r| r.code()));
    assert_eq!(si_mode::standing(Level::Consult, &codex, &cfg), si_mode::standing(Level::Consult, &claude, &cfg));
    assert_eq!(si_mode::standing(Level::Consult, &codex, &cfg).unmet, None);

    // Line by line it is Claude Code's shape and nothing else: who speaks, when, and the tool blocks.
    for l in shadow(&data) {
        let keys: Vec<&str> = l.as_object().unwrap().keys().map(String::as_str).collect();
        assert!(keys.iter().all(|k| ["type", "message", "timestamp", "promptId", "isMeta"].contains(k)), "{l}");
        assert!(l["type"] == "user" || l["type"] == "assistant", "{l}");
        assert_eq!(l["message"]["role"], l["type"], "{l}");
        assert!(l["timestamp"].as_str().and_then(crate::agents::iso_to_epoch).is_some(), "{l}");
        for block in l["message"]["content"].as_array().into_iter().flatten() {
            let keys: Vec<&str> = block.as_object().unwrap().keys().map(String::as_str).collect();
            match block["type"].as_str() {
                Some("tool_use") => assert!(keys.iter().all(|k| ["type", "id", "name", "input"].contains(k)), "{l}"),
                Some("tool_result") => assert!(keys.iter().all(|k| ["type", "tool_use_id", "is_error", "content"].contains(k)), "{l}"),
                other => panic!("{other:?} in {l}"),
            }
        }
    }
    assert!(hook_log(&data).iter().all(|l| l.get("transcript").is_none()));
}

// ───────────────────────────── the guard rules ─────────────────────────────

fn block_net() -> Value {
    json!({ "id": "no-net", "enabled": true, "action": "block", "when": { "tool": ["Write", "Edit", "MultiEdit", "NotebookEdit"], "path": "**/net/**" }, "message": "The protocol is frozen until the release." })
}

#[test]
fn a_guard_rule_denies_with_the_owners_message() {
    // The rules do not need the mode: the pane is not in it.
    let data = data_at("deny", Level::Off);
    rules(&data, json!([block_net(), { "id": "no-push", "enabled": true, "action": "block", "when": { "tool": ["Bash", "PowerShell"], "command": "(?i)\\bgit\\s+push\\b" }, "message": "Pushing is the user's call." }]));

    let out = pre(&data, "pre_apply_patch").expect("the patch touches net/");
    let v = codex_out("PreToolUse", &out);
    let h = &v["hookSpecificOutput"];
    assert_eq!(h["permissionDecision"], "deny");
    let reason = h["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.starts_with("Blocked by Orchestra guard rule \"no-net\": The protocol is frozen until the release."), "{reason}");
    assert!(reason.contains("ask the user"), "{reason}");

    // A shell command, as the rule's author wrote it for Claude Code's Bash.
    let push = with(fixture("pre_bash"), json!({ "tool_input": { "command": "git push origin main" } }));
    let out = call("PreToolUse", &push, &data).expect("git push is blocked");
    assert!(codex_out("PreToolUse", &out)["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().contains("Pushing is the user's call."));

    // What no rule names goes through, in silence.
    assert_eq!(pre(&data, "pre_bash"), None);
    let docs_only = with(fixture("pre_apply_patch"), json!({ "tool_input": { "command": "*** Begin Patch\n*** Add File: docs/notes.md\n+hello\n*** End Patch" } }));
    assert_eq!(call("PreToolUse", &docs_only, &data), None);

    // A hook that does not know its pane (a shared daemon would not pass the variable on) still enforces the rules.
    let out = call_as(None, "PreToolUse", &fixture("pre_apply_patch").to_string(), &data).expect("rules hold without a pane");
    assert_eq!(codex_out("PreToolUse", &out)["hookSpecificOutput"]["permissionDecision"], "deny");

    let log = hook_log(&data);
    assert_eq!(log.len(), 3, "the three refusals: {log:?}");
    assert!(log.iter().all(|l| l["decision"] == "deny" && l["by"] == "guard" && l["agent"] == "codex" && l["level"] == "off"));
    assert_eq!(log[2]["pane"], Value::Null);
}

#[test]
fn the_built_in_protection_of_the_rules_folder_holds_for_patches() {
    let data = data_at("guardfiles", Level::Off);
    rules(&data, json!([block_net()]));
    let target = data.join("guard").join("rules.json").to_string_lossy().replace('\\', "/");
    let patch = with(fixture("pre_apply_patch"), json!({ "tool_input": { "command": format!("*** Begin Patch\n*** Update File: {target}\n@@\n-x\n+y\n*** End Patch") } }));
    let out = call("PreToolUse", &patch, &data).expect("agents do not edit the user's rules");
    assert!(codex_out("PreToolUse", &out)["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().contains("guard rules can only be changed by the user"));
}

#[test]
fn a_denied_edit_is_recorded_as_an_error_result() {
    let data = data_at("denied", Level::Consult);
    // The rule names the SECOND file of the patch.
    rules(&data, json!([{ "id": "no-docs", "enabled": true, "action": "block", "when": { "tool": ["Write", "Edit"], "path": "**/docs/**" }, "message": "Docs are generated." }]));
    prompt(&data);
    let out = pre(&data, "pre_apply_patch").expect("one file of the patch is blocked: the whole call is");
    assert!(codex_out("PreToolUse", &out)["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().contains("Docs are generated."));
    let lines = shadow(&data);
    assert_eq!(lines.len(), 3, "{lines:?}");
    let calls = lines[1]["message"]["content"].as_array().unwrap();
    assert_eq!(calls.iter().map(|c| (c["name"].as_str().unwrap(), c["id"].as_str().unwrap())).collect::<Vec<_>>(), [("Edit", "call_patch_1"), ("Write", "call_patch_1#1")]);
    let results = lines[2]["message"]["content"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    for (r, id) in results.iter().zip(["call_patch_1", "call_patch_1#1"]) {
        assert_eq!((r["type"].as_str(), r["tool_use_id"].as_str(), r["is_error"].as_bool()), (Some("tool_result"), Some(id), Some(true)));
        assert!(r["content"].as_str().unwrap().starts_with("Blocked by Orchestra guard rule"));
    }
}

#[test]
fn a_warn_rule_arrives_as_added_context() {
    let data = data_at("warn", Level::Off);
    rules(&data, json!([{ "id": "tests-note", "enabled": true, "action": "warn", "when": { "tool": ["Bash", "PowerShell"], "command": "(?i)\\bcargo\\s+test\\b" }, "message": "Se\u{f1}al \u{2014} run the full suite before pushing \u{1f600}." }]));
    let out = pre(&data, "pre_bash").expect("the note");
    let v = codex_out("PreToolUse", &out);
    let h = &v["hookSpecificOutput"];
    assert!(h.get("permissionDecision").is_none(), "a note refuses nothing: {out}");
    let text = h["additionalContext"].as_str().unwrap();
    assert!(text.contains("Orchestra guard rule \"tests-note\"") && text.contains("Se\u{f1}al \u{2014} run the full suite before pushing \u{1f600}."), "{text}");
    assert!(out.contains("\\u00f1") && out.contains("\\ud83d\\ude00"), "non-ASCII travels escaped: {out}");
    assert_eq!(hook_log(&data).last().map(|l| (l["decision"].clone(), l["by"].clone())), Some((json!("warn"), json!("guard"))));
    // A note is said once per session (the core's rule): Codex's session id is the session.
    assert_eq!(pre(&data, "pre_bash"), None);
}

#[test]
fn the_notes_of_a_patch_over_several_files_add_up() {
    let data = data_at("notes", Level::Off);
    rules(
        &data,
        json!([
            { "id": "net-note", "enabled": true, "action": "warn", "when": { "tool": "Edit", "path": "**/net/**" }, "message": "Bump the handshake test too." },
            { "id": "docs-note", "enabled": true, "action": "warn", "when": { "tool": "Write", "path": "**/docs/**" }, "message": "Docs are in English." },
        ]),
    );
    let out = pre(&data, "pre_apply_patch").expect("two notes");
    let text = codex_out("PreToolUse", &out)["hookSpecificOutput"]["additionalContext"].as_str().unwrap().to_string();
    let (first, second) = text.split_once('\n').expect("one note per line");
    assert!(first.contains("net-note") && first.contains("Bump the handshake test too."), "{text}");
    assert!(second.contains("docs-note") && second.contains("Docs are in English."), "{text}");
}

#[test]
fn subagent_events_are_judged_by_the_rules_and_not_recorded() {
    let data = data_at("sub", Level::Consult);
    rules(&data, json!([block_net()]));
    prompt(&data);
    let sub = json!({ "agent_id": "agent-7", "agent_type": "worker" });
    // The user's rules hold inside a subagent.
    let out = call("PreToolUse", &with(fixture("pre_apply_patch"), sub.clone()), &data).expect("rules hold inside subagents");
    assert_eq!(codex_out("PreToolUse", &out)["hookSpecificOutput"]["permissionDecision"], "deny");
    // The mode does not look inside it: nothing is asked of a subagent and nothing of it is written down.
    assert_eq!(call("PreToolUse", &with(fixture("pre_spawn_agent"), sub.clone()), &data), None);
    assert_eq!(call("PostToolUse", &with(fixture("post_bash"), sub.clone()), &data), None);
    assert_eq!(call("UserPromptSubmit", &with(fixture("user_prompt_submit"), sub), &data), None);
    assert_eq!(shadow(&data).len(), 1, "only the main agent's prompt");
}

// ───────────────────────────── fail open ─────────────────────────────

#[test]
fn odd_input_prints_nothing() {
    let data = data_at("odd", Level::Consult);
    rules(&data, json!([block_net()]));
    for event in EVENTS {
        for payload in ["", "not json", "[]", "null", "{}", "{\"hook_event_name\":7}", "{\"session_id\":{},\"turn_id\":[],\"cwd\":5,\"tool_name\":7,\"tool_input\":\"x\",\"tool_response\":null,\"stop_hook_active\":\"yes\"}"] {
            assert_eq!(call_as(Some(PANE), event, payload, &data), None, "{event} <- {payload}");
            assert_eq!(call_as(None, event, payload, &data), None, "{event} <- {payload}");
        }
    }
    // An event Orchestra does not register, and a payload of another event than the command line says.
    assert_eq!(call("SessionStart", &fixture("user_prompt_submit"), &data), None);
    assert_eq!(call("doctor", &fixture("stop"), &data), None);
    assert_eq!(call("Stop", &fixture("pre_apply_patch"), &data), None, "the rules are not run on a mismatched event");
    assert_eq!(call("PreToolUse", &fixture("stop"), &data), None);
    // A session id that is not an id names no file.
    let long = "s".repeat(65);
    for bad in ["../../x", "a/b", "C:\\x", "", long.as_str()] {
        assert_eq!(call("UserPromptSubmit", &with(fixture("user_prompt_submit"), json!({ "session_id": bad })), &data), None, "{bad}");
    }
    let files: Vec<String> = std::fs::read_dir(state_dir(&data)).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(files, vec!["last-run.json"], "nothing but the stamp was written");
    // A pane id that is not an id is no pane.
    assert_eq!(call_as(Some("../p"), "UserPromptSubmit", &fixture("user_prompt_submit").to_string(), &data), None);
    // A UTF-8 byte order mark in front (PowerShell pipes add one) is not garbage.
    assert!(call_as(Some(PANE), "UserPromptSubmit", &format!("\u{feff}{}", fixture("user_prompt_submit")), &data).is_some());
}

#[test]
fn without_its_pane_the_mode_stays_out() {
    let data = data_at("nopane", Level::Consult);
    let p = |name: &str| fixture(name).to_string();
    assert_eq!(call_as(None, "UserPromptSubmit", &p("user_prompt_submit"), &data), None);
    assert_eq!(call_as(None, "PreToolUse", &p("pre_apply_patch"), &data), None);
    assert_eq!(call_as(None, "PreToolUse", &p("pre_spawn_agent"), &data), None);
    assert_eq!(call_as(None, "Stop", &p("stop"), &data), None);
    assert!(!shadow_file(&data).exists());
    assert!(matches!(last_hook(&data), Some((_, false))), "the doctor can say the hooks run without their pane");

    // Which pane this is comes from the hook's own environment and from nowhere else: a pane named in the payload
    // (the one thing in a hook call that the agent's side writes) is not a pane.
    let forged = with(fixture("user_prompt_submit"), json!({ "orchestra_pane": PANE })).to_string();
    assert_eq!(call_as(None, "UserPromptSubmit", &forged, &data), None);
    assert_eq!(call_as(Some("p-out-of-the-mode"), "UserPromptSubmit", &forged, &data), None);
    assert!(!shadow_file(&data).exists());
    assert!(hook_log(&data).is_empty(), "the mode was never asked: {:?}", hook_log(&data));
    // And the pane of the environment is the one the mode is asked about, whatever the payload says.
    let other = with(fixture("user_prompt_submit"), json!({ "orchestra_pane": "p-out-of-the-mode" })).to_string();
    assert!(call_as(Some(PANE), "UserPromptSubmit", &other, &data).is_some());
    assert_eq!(hook_log(&data).last().map(|l| l["pane"].clone()), Some(json!(PANE)));
}

// ───────────────────────────── Codex tools as Claude Code tools ─────────────────────────────

fn names(m: &[Mapped]) -> Vec<(&str, &str)> {
    m.iter().map(|m| (m.tool.as_str(), m.shadow_tool.as_str())).collect()
}

#[test]
fn shell_calls_are_bash_for_the_rules_and_reads_do_not_count_as_work() {
    let m = map_tool("Bash", &json!({ "command": "cargo test -p net" }), CWD);
    assert_eq!(names(&m), [("Bash", "Bash")]);
    assert_eq!(m[0].input, json!({ "command": "cargo test -p net" }));
    assert_eq!(m[0].shadow_input, json!({ "command": "cargo test -p net" }));

    // A read: the rules still see Bash and the whole command; the mode does not count it.
    let m = map_tool("Bash", &json!({ "command": "rg -n \"foo|bar\" src | head -20" }), CWD);
    assert_eq!(names(&m), [("Bash", "Read")]);
    assert_eq!(m[0].input["command"], "rg -n \"foo|bar\" src | head -20");

    // Other names and shapes Codex has used for its shell tools.
    assert_eq!(names(&map_tool("exec_command", &json!({ "cmd": "ls -la" }), CWD)), [("Bash", "Read")]);
    let m = map_tool("shell", &json!({ "command": ["bash", "-lc", "rm -rf build"] }), CWD);
    assert_eq!((names(&m), m[0].input["command"].as_str()), (vec![("Bash", "Bash")], Some("bash -lc rm -rf build")));
    assert_eq!(names(&map_tool("Bash", &json!({}), CWD)), [("Bash", "Bash")], "no command: not a read");

    // The command the shadow keeps is one scrubbed line of at most 600 characters.
    let long = format!("python - <<'EOF'\n{}\nEOF", "print('x')\n".repeat(400));
    let kept = map_tool("Bash", &json!({ "command": long }), CWD)[0].shadow_input["command"].as_str().unwrap().to_string();
    assert!(kept.chars().count() <= 600 && !kept.contains('\n'), "{}", kept.len());

    // A file the cut hides is put back in the form the mode reads: a long script that ends by writing code is still
    // a change to the code (Codex on Windows writes files this way when it does not patch).
    let script = format!("@'\n{}'@ | Set-Content -Path src\\gen.rs", "let x = 1;\n".repeat(300));
    assert_eq!(crate::receipt::command_write_targets(&script), ["src\\gen.rs"]);
    let m = map_tool("Bash", &json!({ "command": script }), CWD);
    assert_eq!(names(&m), [("Bash", "Bash")]);
    let kept = m[0].shadow_input["command"].as_str().unwrap();
    assert!(kept.ends_with(" > \"src\\gen.rs\"") && kept.chars().count() < 700, "{kept}");
    let mut turn = si_mode::Turn::default();
    turn.feed_text(&format!("{}\n", tool_use_line(&m, "call_sh_1", None)));
    assert!(matches!(turn.last_change(&Config::default()), Some((_, si_mode::ChangeKind::Shell))), "{turn:?}");
    // One the kept text already shows is not said twice, and a command that writes nothing gains nothing.
    assert_eq!(map_tool("Bash", &json!({ "command": "echo 1 > src/a.rs" }), CWD)[0].shadow_input["command"], "echo 1 > src/a.rs");
    assert_eq!(map_tool("Bash", &json!({ "command": "cargo build 2>&1" }), CWD)[0].shadow_input["command"], "cargo build 2>&1");
}

#[test]
fn a_patch_is_one_edit_or_write_per_file() {
    let patch = fixture("pre_apply_patch")["tool_input"].clone();
    let m = map_tool("apply_patch", &patch, CWD);
    assert_eq!(names(&m), [("Edit", "Edit"), ("Write", "Write")]);
    assert_eq!(m[0].input, json!({ "file_path": r"C:\work\repo\net\proto.txt", "old_string": "version = 1\nport = 7777\n", "new_string": "version = 2\nport = 7777\n" }));
    assert_eq!(m[1].input, json!({ "file_path": r"C:\work\repo\docs\notes.md", "content": "# Notes\nhello\n" }));
    // The shadow keeps where and how much, never what: one blank line per line changed.
    assert_eq!(m[0].shadow_input, json!({ "file_path": r"C:\work\repo\net\proto.txt", "old_string": "\n", "new_string": "\n" }));
    assert_eq!(m[1].shadow_input, json!({ "file_path": r"C:\work\repo\docs\notes.md", "content": "\n\n" }));

    // The mode's own reader counts them as Claude Code's edits: two files, 1 + 2 lines.
    let line = tool_use_line(&m, "call_patch_1", None);
    let mut turn = si_mode::Turn::default();
    turn.feed_text(&format!("{}\n", line));
    assert_eq!((turn.files.len(), turn.lines, turn.work_calls), (2, 3, 2), "{turn:?}");
    assert!(si_mode::risk(&turn, &Config::default()).is_some_and(|r| r.code() == "path"));
}

#[test]
fn patches_with_moves_deletes_and_look_alike_lines() {
    let text = "*** Begin Patch\n*** Environment ID: env-1\n*** Update File: a/old.rs\n*** Move to: b/new.rs\n@@ fn main\n-one\n-two\n+three\n  *** Add File: fake.rs\n*** End of File\n*** Delete File: gone.txt\n*** Add File: ../outside/new.txt\n+x\n*** End Patch\n*** Add File: after-the-end.txt\n+y";
    let ops = parse_patch(text);
    assert_eq!(
        ops,
        vec![
            PatchOp::Update { path: "a/old.rs".into(), move_to: Some("b/new.rs".into()), old: "one\ntwo\n *** Add File: fake.rs\n".into(), new: "three\n *** Add File: fake.rs\n".into(), removed: 2, added: 1 },
            PatchOp::Delete { path: "gone.txt".into() },
            PatchOp::Add { path: "../outside/new.txt".into(), content: "x\n".into() },
        ]
    );
    let m = map_tool("apply_patch", &json!({ "command": text }), CWD);
    let paths: Vec<(&str, &str)> = m.iter().map(|m| (m.tool.as_str(), m.input["file_path"].as_str().unwrap())).collect();
    assert_eq!(paths, [("Edit", r"C:\work\repo\b\new.rs"), ("Edit", r"C:\work\repo\a\old.rs"), ("Edit", r"C:\work\repo\gone.txt"), ("Write", r"C:\work\outside\new.txt")]);
    assert_eq!(m[0].shadow_input["old_string"], "\n\n");
    assert_eq!(m[0].shadow_input["new_string"], "\n");
    assert_eq!((m[1].input["old_string"].as_str(), m[2].input["new_string"].as_str()), (Some(""), Some("")));

    // The patch can come as the last word of an argv, or under another key.
    assert_eq!(map_tool("apply_patch", &json!({ "command": ["apply_patch", "*** Begin Patch\n*** Delete File: x\n*** End Patch"] }), CWD).len(), 1);
    assert_eq!(map_tool("apply_patch", &json!({ "input": "*** Begin Patch\n*** Delete File: x\n*** End Patch" }), CWD)[0].tool, "Edit");
    // Not a patch this reader knows: the call stays whole, and it is work.
    for odd in [json!({ "command": "rm -rf /" }), json!({}), json!({ "command": "*** Update File: x\n-a\n+b" }), json!("text")] {
        let m = map_tool("apply_patch", &odd, CWD);
        assert_eq!(names(&m), [("apply_patch", "apply_patch")], "{odd}");
        assert_eq!(m[0].input, odd);
    }
}

#[test]
fn patch_paths_become_absolute() {
    assert_eq!(abs_path("net/proto.txt", CWD), r"C:\work\repo\net\proto.txt");
    assert_eq!(abs_path("./a/../b/c.rs", r"C:\work\repo\"), r"C:\work\repo\b\c.rs");
    assert_eq!(abs_path("../../../../x.txt", CWD), r"C:\x.txt", "it never climbs past the root");
    assert_eq!(abs_path("src/lib.rs", "/home/u/repo"), "/home/u/repo/src/lib.rs");
    assert_eq!(abs_path("../x", "/home/u/repo/"), "/home/u/x");
    for absolute in [r"C:\other\x.txt", "D:/x.txt", "/etc/hosts", r"\\server\share\x", "~/notes.md"] {
        assert_eq!(abs_path(absolute, CWD), absolute);
    }
    assert_eq!(abs_path("a/b", ""), "a/b", "no session folder: left as it came");
}

#[test]
fn mcp_agents_and_the_other_tools() {
    // MCP tools keep their name: a Second Opinion call is a consult for the mode as it is.
    let ask = fixture("pre_mcp");
    let m = map_tool("mcp__second-opinion__ask", &ask["tool_input"], CWD);
    assert_eq!(names(&m), [("mcp__second-opinion__ask", "mcp__second-opinion__ask")]);
    assert_eq!(m[0].input, ask["tool_input"], "the rules see the real input");
    assert_eq!(m[0].shadow_input, json!({ "context": "blind" }), "the shadow keeps how it was asked, not the question");
    assert!(si_mode::consult_of(&m[0].shadow_tool, &m[0].shadow_input).is_some());
    let panel = json!({ "question": "q", "rounds": 1, "cross": true, "follow_up": "thread-9", "include_session": false, "models": ["a", "b"], "dry_run": false, "context": "anything else" });
    let m = map_tool("mcp__orchestra-second-opinion__ask_panel", &panel, CWD);
    assert_eq!(m[0].shadow_input, json!({ "rounds": 1, "cross": true, "follow_up": "1", "models": ["1"], "dry_run": false }), "flags as they are; of the thread and the models, only that they were given");
    // The mode reads the same consult from what is kept as from the call itself.
    for (tool, input) in [
        ("mcp__orchestra-second-opinion__ask_panel", panel),
        ("mcp__second-opinion__ask", ask["tool_input"].clone()),
        ("mcp__second-opinion__ask", json!({ "question": "q", "model": "argon", "context": "fresh" })),
        ("mcp__second-opinion__ask_panel", json!({ "question": "q", "models": "argon, neon", "rounds": 2 })),
        ("mcp__second-opinion__ask_panel", json!({ "question": "q", "models": [], "model": ["x"], "cross": "yes", "rounds": -1, "follow_up": "  " })),
        ("mcp__second-opinion__ask", json!({ "question": "q", "dry_run": true })),
        ("mcp__second-opinion__list_models", json!({})),
    ] {
        let m = map_tool(tool, &input, CWD);
        assert_eq!(si_mode::consult_of(&m[0].shadow_tool, &m[0].shadow_input), si_mode::consult_of(tool, &input), "{tool} {input}");
        assert!(!m[0].shadow_input.to_string().contains("argon") && m[0].shadow_input.get("question").is_none(), "{}", m[0].shadow_input);
    }
    assert_eq!(map_tool("mcp__github__create_issue", &json!({ "title": "secret plan" }), CWD)[0].shadow_input, json!({}));

    // spawn_agent is Claude Code's Agent, and every role launches work (Codex's `explorer` is not read-only).
    for (name, input) in [("spawn_agent", fixture("pre_spawn_agent")["tool_input"].clone()), ("multi_agent__spawn_agent", json!({ "message": "look around", "agent_type": "explorer" })), ("spawn_agent", json!({ "message": "x" }))] {
        let m = map_tool(name, &input, CWD);
        assert_eq!(names(&m), [("Agent", "Agent")], "{name}");
        assert!(si_mode::is_work_launch(&m[0].tool, &m[0].input), "{name} {input}");
        assert_eq!(m[0].input["prompt"], input["message"]);
        assert!(m[0].shadow_input.get("prompt").is_none(), "the task's text is not kept");
    }
    assert_eq!(map_tool("spawn_agent", &json!({ "message": "x" }), CWD)[0].input["subagent_type"], "default");

    // Tools that only read or wait are not work for the mode; the rules see their own names.
    for (name, quiet) in [("update_plan", "TodoWrite"), ("view_image", "Read"), ("tool_search", "ToolSearch"), ("wait_agent", "TaskOutput"), ("read_mcp_resource", "Read")] {
        assert_eq!(names(&map_tool(name, &json!({ "x": 1 }), CWD)), [(name, quiet)]);
    }
    // Anything else keeps its name: a rule can match it, and it counts as work.
    assert_eq!(names(&map_tool("write_stdin", &json!({ "chars": "y\n" }), CWD)), [("write_stdin", "write_stdin")]);
    let mut turn = si_mode::Turn::default();
    for (i, name) in ["update_plan", "view_image", "wait_agent", "write_stdin", "frobnicate"].iter().enumerate() {
        turn.feed_text(&format!("{}\n", tool_use_line(&map_tool(name, &json!({}), CWD), &format!("c{i}"), None)));
    }
    assert_eq!(turn.work_calls, 2, "write_stdin and the unknown tool");
}

#[test]
fn commands_that_only_read() {
    for cmd in [
        "cat src/main.rs",
        "rg -n \"foo|bar\" src",
        "rg -n 'a|b; c' src | head -20",
        "sed -n '1,120p' src/lib.rs",
        "sed -n 5p f",
        "ls -la",
        "git status --short",
        "git diff --stat HEAD~1",
        "git -C sub log --oneline -5",
        "git --no-pager show HEAD:README.md",
        "git branch --show-current",
        "git remote -v",
        "git config --get user.name",
        "git stash list",
        "cd src && ls",
        "pwd; ls",
        "head -n 5 a | tail -n 2",
        "grep -rn \"a > b\" src",
        "cat a.txt 2>/dev/null",
        "ls > /dev/null 2>&1",
        "dir >nul",
        "wc -l src/*.rs",
        "find . -name '*.rs' -newer x",
        "sort names.txt | uniq -c",
        "type README.md",
        "findstr /s /n foo *.rs",
        r"Get-Content src\main.rs | Select-Object -First 40",
        "Get-ChildItem -Recurse -Filter *.rs",
        r"Select-String -Path src\*.rs -Pattern 'fn main'",
        r"Test-Path C:\work\repo\x.txt",
        "Get-ChildItem | Out-Null",
        "Get-Content a.txt 2>$null",
        "bash -lc 'rg -n foo src | head'",
        "powershell.exe -NoProfile -Command \"Get-Content a.txt | Select-Object -First 5\"",
        "RG.EXE foo",
    ] {
        assert!(read_only_shell(cmd), "a read counted as work: {cmd}");
    }
}

#[test]
fn a_command_that_writes_or_runs_something_is_never_a_read() {
    let long = format!("cat {}", "a".repeat(4000));
    let writes: Vec<&str> = vec![
        // redirections
        "echo hi > out.txt",
        "cat a >> b",
        "ls 2> err.txt",
        "ls &> all.txt",
        "ls >& all.txt",
        "ls >/dev/null.txt",
        "echo a 2>/dev/nullx",
        "ls > $nullx",
        "ls>/dev/null",
        // plain writers and runners
        "rm -rf build",
        "mv a b",
        "cp a b",
        "mkdir x",
        "touch x",
        "tee out.txt",
        "ls | tee out",
        "cat f | xargs rm",
        "curl -o x http://h",
        "npm test",
        "cargo build",
        "python script.py",
        "node x.js",
        "./run.sh",
        "make",
        "hostname new-name",
        "/usr/bin/cat x",
        // options of programs that otherwise read
        "sed -i s/a/b/ f",
        "sed -n '1p;w out' f",
        "sed 's/a/b/' f",
        "sed -n -e 1p f",
        "sed -n 1p f --in-place",
        "find . -name '*.tmp' -delete",
        "find . -type f -exec rm {} +",
        "find . -fprint out",
        "rg --pre ./x foo",
        "rg --hostname-bin ./x foo",
        "fd -x rm",
        "fd . -X rm",
        "fd --exec-batch rm",
        "sort -o f f",
        "sort -no out in",
        "sort in /o out",
        "sort --output=o f",
        "sort --compress-program=./x f",
        "tree -o out",
        "date -s 12:00",
        "uniq a b",
        // git
        "git commit -m x",
        "git checkout .",
        "git stash",
        "git stash pop",
        "git branch -D x",
        "git branch new",
        "git tag v1",
        "git config user.name x",
        "git -c core.pager=less log",
        "git log --output=x",
        "git grep -Ovim foo",
        "git push",
        "git apply p.diff",
        "git remote add o u",
        "git",
        // PowerShell
        "Set-Content f x",
        "Remove-Item f",
        "Get-Content f | Set-Content g",
        "Get-Content a | Out-File b",
        "Get-ChildItem | ForEach-Object { Remove-Item $_ }",
        "gc a | % name | sc b",
        "Invoke-Expression 'rm x'",
        "iex (gc a)",
        "New-Item x",
        "Copy-Item a b",
        "$x = Get-Content a",
        // several commands, substitutions, jobs
        "ls & rm x",
        "ls && rm x",
        "ls || rm x",
        "ls; rm x",
        "ls\nrm x",
        "ls |& tee x",
        "echo $(rm x)",
        "echo \"$(rm x)\"",
        "echo `rm x`",
        "echo \"`rm x`\"",
        "cat <(rm x)",
        "cat <<EOF\nx\nEOF",
        "FOO=1 rm x",
        "env rm x",
        "sudo ls",
        // another shell
        "bash -c 'rm x'",
        "bash -lc 'ls; rm x'",
        "bash script.sh",
        "bash -lc ls",
        "bash -l 'ls'",
        "bash -lc 'ls' 'x'",
        "bash -lc 'bash -lc \"bash -lc ls\"'",
        "powershell -Command \"Remove-Item x\"",
        "powershell -File x.ps1",
        "pwsh -c 'ri x'",
        "cmd /c del x",
        "cmd /c \"dir\"",
        // escapes and quotings that bash and PowerShell do not read alike
        "sort \\\ncat -o x",
        "cat x \\",
        "echo a \\> b",
        "cat \"a\\\" ; rm x ; \\\"b\"",
        "powershell -Command 'cat ''\"'' ; rm x ; echo ''\"'''",
        "cat \"a\"\"b\"",
        "cat 'unterminated",
        "echo a ^> b",
        "type a ^& del b",
        "cat x\u{a0}y",
        "cat x\u{7}",
        // nothing, or too much to judge
        "",
        "   ",
        "|",
        &long,
    ];
    for cmd in writes {
        assert!(!read_only_shell(cmd), "counted as a read: {cmd:?}");
        // What the shadow transcript calls it follows.
        assert_eq!(map_tool("Bash", &json!({ "command": cmd }), CWD)[0].shadow_tool, "Bash", "{cmd:?}");
    }
    // And a command the allowlist takes for a read is still work when the write detector of the rules sees a target.
    for cmd in ["echo 1 > a.txt", "Set-Content -Path C:\\x\\y.ps1 -Value 1"] {
        assert!(!crate::receipt::command_write_targets(cmd).is_empty(), "{cmd}");
    }
}

#[test]
fn what_a_tool_result_says_about_failure() {
    // Shapes that say so.
    for failed in [
        json!({ "isError": true, "content": [] }),
        json!({ "is_error": true }),
        json!({ "success": false }),
        json!({ "exit_code": 1, "output": "x" }),
        json!({ "exitCode": 101 }),
        json!({ "metadata": { "exit_code": 2 }, "output": "x" }),
        json!({ "output": "Exit code: 1\nWall time: 0 seconds\nOutput:\nboom" }),
        json!("Exit code: 2\nWall time: 1 seconds\nOutput:\nerror"),
        json!("Process exited with code 1\nOutput:\nx"),
    ] {
        assert!(response_failed(&failed), "{failed}");
    }
    // Shapes that do not: the text of a shell command says nothing by itself (no heuristics on output).
    for fine in [
        fixture("post_bash")["tool_response"].clone(),
        fixture("post_apply_patch")["tool_response"].clone(),
        fixture("post_mcp")["tool_response"].clone(),
        json!("test result: FAILED. 1 passed; 2 failed"),
        json!("error: could not compile\nExit code: 1"),
        json!({ "exit_code": 0 }),
        json!({ "isError": false }),
        json!(null),
        json!(7),
        json!([{ "text": "Exit code: 1" }]),
    ] {
        assert!(!response_failed(&fine), "{fine}");
    }
    assert_eq!(response_text(&fixture("post_mcp")["tool_response"]), "[context_used=blind by=agent] families=1 answered=1 failed=0 cross=0 truncated=0\n\n## argon\nThe change is consistent; bump the handshake test too.");
    assert_eq!(response_text(&json!("plain")), "plain");
    assert_eq!(response_text(&json!({ "output": "o" })), "o");
    assert_eq!(response_text(&json!(5)), "");
}

#[test]
fn a_failed_result_is_recorded_as_an_error() {
    let data = data_at("failed", Level::Consult);
    prompt(&data);
    pre(&data, "pre_apply_patch");
    call("PostToolUse", &with(fixture("post_apply_patch"), json!({ "tool_response": "Exit code: 1\nWall time: 0 seconds\nOutput:\nFailed to find expected lines" })), &data);
    let lines = shadow(&data);
    let results = lines[2]["message"]["content"].as_array().unwrap();
    assert_eq!(results.iter().map(|r| (r["tool_use_id"].as_str().unwrap(), r["is_error"].as_bool().unwrap(), r["content"].as_str().unwrap())).collect::<Vec<_>>(), [("call_patch_1", true, ""), ("call_patch_1#1", true, "")]);
}

// ───────────────────────────── the shadow transcript's housekeeping ─────────────────────────────

#[test]
fn a_big_shadow_transcript_starts_again_and_old_sessions_go() {
    let data = data_at("house", Level::Consult);
    let dir = state_dir(&data);
    std::fs::create_dir_all(&dir).unwrap();
    let age = |name: &str, days: u64| {
        let p = dir.join(name);
        std::fs::write(&p, "x").unwrap();
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(days * 86_400)).unwrap();
    };
    age("old-session.jsonl", 15);
    age("old-session.turn", 15);
    age("pane-p-old.json", 15);
    age("recent-session.jsonl", 13);
    age("notes.txt", 400);
    // The first prompt of a session clears what is older than two weeks, and only the adapter's own kinds of file.
    prompt(&data);
    let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, [format!("{SESSION}.jsonl"), format!("{SESSION}.turn"), "last-run.json".into(), "notes.txt".into(), format!("pane-{PANE}.json"), "recent-session.jsonl".into()]);

    // Past its cap the transcript starts again at the next prompt (the core reads only its tail anyway).
    let filler = format!("{}\n", json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": "x".repeat(1000) }] } }));
    std::fs::write(shadow_file(&data), filler.repeat(2200)).unwrap();
    assert!(std::fs::metadata(shadow_file(&data)).unwrap().len() > SHADOW_MAX);
    call("UserPromptSubmit", &with(fixture("user_prompt_submit"), json!({ "turn_id": "turn-2" })), &data);
    assert_eq!(shadow(&data).len(), 1);
}

// ───────────────────────────── the indicator ─────────────────────────────

#[test]
fn the_mode_line_of_a_codex_pane() {
    let data = data_at("line", Level::Consult);
    // In the mode, no session yet.
    let idle = pane_info(&data, PANE, None).expect("the pane is in the mode");
    assert_eq!((idle.level.as_str(), idle.state.as_str(), idle.turn), ("consult", "idle", 0));
    assert_eq!(pane_info(&data, "p-other", None), None, "a pane out of the mode has no line");
    assert_eq!(pane_info(&data, "../x", None), None);

    prompt(&data);
    pre(&data, "pre_apply_patch");
    post(&data, "post_apply_patch");
    let due = pane_info(&data, PANE, None).unwrap();
    assert_eq!((due.state.as_str(), due.reason.as_deref()), ("due", Some("path")));
    stop(&data, false).expect("held");
    assert_eq!(pane_info(&data, PANE, None).unwrap().state, "blocked");
    pre(&data, "pre_mcp");
    post(&data, "post_mcp");
    let ok = pane_info(&data, PANE, None).unwrap();
    assert_eq!((ok.state.as_str(), ok.turn), ("ok", 1));

    // A Codex started after that session was last seen is another session: its line starts empty.
    let later = now_secs() + 3600;
    assert_eq!(pane_info(&data, PANE, Some(later)).unwrap().state, "idle");
    assert_eq!(pane_info(&data, PANE, Some(now_secs().saturating_sub(3600))).unwrap().state, "ok");
}

// ───────────────────────────── the hook command ─────────────────────────────

#[test]
fn the_hook_command_reads_the_same_in_powershell_and_cmd() {
    // Plain paths go bare.
    assert_eq!(hook_command(r"C:\Apps\Orchestra\orchestra.exe", r"C:\Users\u\AppData\Roaming\Orchestra", "Stop").as_deref(), Some(r"C:\Apps\Orchestra\orchestra.exe --agent-hook codex Stop C:\Users\u\AppData\Roaming\Orchestra"));
    // As Windows gives them: verbatim prefix, forward slashes, a trailing separator.
    assert_eq!(hook_command(r"\\?\C:\Apps\orchestra.exe", "C:/data/orch/", "PreToolUse").as_deref(), Some(r"C:\Apps\orchestra.exe --agent-hook codex PreToolUse C:\data\orch"));
    // A path with spaces that has no short name (it does not exist): cmd runs it, called from either shell.
    assert_eq!(
        hook_command(r"C:\No Such Dir 9f3a\orchestra.exe", r"C:\data", "UserPromptSubmit").as_deref(),
        Some("cmd /c call \"C:\\No Such Dir 9f3a\\orchestra.exe\" --agent-hook codex UserPromptSubmit \"C:\\data\"")
    );
    assert_eq!(command_for(r"C:\a\orchestra.exe", r"C:\my data", "Stop").as_deref(), Some("cmd /c call \"C:\\a\\orchestra.exe\" --agent-hook codex Stop \"C:\\my data\""));
    // Letters outside ASCII are quoted too (a user folder with an accent).
    assert_eq!(command_for("C:\\Users\\Jos\u{e9}\\orchestra.exe", r"C:\data", "Stop").as_deref(), Some("cmd /c call \"C:\\Users\\Jos\u{e9}\\orchestra.exe\" --agent-hook codex Stop \"C:\\data\""));
    // Characters one of the two shells would read as something else, quoted or (PowerShell drops the quotes of a word
    // without spaces) bare: no command, and the UI says why. So does a path that is not a full one.
    let bad = [
        r"C:\100% sure\orchestra.exe",
        r"C:\a^b\orchestra.exe",
        r"C:\$HOME x\orchestra.exe",
        "C:\\a`b c\\orchestra.exe",
        "C:\\a\"b\\orchestra.exe",
        "C:\\a\u{201c}b c\\orchestra.exe",
        "C:\\a\nb\\orchestra.exe",
        r"C:\a&b\orchestra.exe",
        r"C:\a & b\orchestra.exe",
        r"C:\a(b) c\orchestra.exe",
        r"C:\a;b\orchestra.exe",
        r"C:\a,b c\orchestra.exe",
        r"C:\a=b\orchestra.exe",
        r"C:\a'b c\orchestra.exe",
        r"C:\a|b\orchestra.exe",
        r"C:\a\orchestra.exe --agent-hook codex Stop C:\x & calc",
        "relative dir\\orchestra.exe",
        r"..\orchestra.exe",
        r"C:orchestra.exe",
        r"C:\",
        "",
    ];
    for bad in bad {
        assert_eq!(hook_command(bad, r"C:\data", "Stop"), None, "{bad:?}");
        assert_eq!(hook_command(r"C:\a\orchestra.exe", bad, "Stop"), None, "{bad:?}");
        assert_eq!(command_for(bad, r"C:\data", "Stop"), None, "{bad:?}");
    }
    // Only the events Orchestra registers.
    assert_eq!(hook_command(r"C:\a\orchestra.exe", r"C:\data", "SessionStart"), None);
    assert_eq!(hook_command(r"C:\a\orchestra.exe", r"C:\data", "Stop; rm -rf x"), None);

    // What both shells need: the line never starts with a quote (an expression in PowerShell) nor with `&` (an error
    // in cmd.exe), and the pane is never in it (the text must be the same in every pane: Codex trusts it by its hash).
    let info = hooks_info(Path::new(r"C:\Program Files\Orchestra\orchestra.exe"), Path::new(r"C:\Users\some user\AppData\Roaming\Orchestra"));
    assert_eq!(info.commands.iter().map(|(e, _)| e.as_str()).collect::<Vec<_>>(), EVENTS);
    for (event, cmd) in &info.commands {
        assert!(!cmd.starts_with('"') && !cmd.starts_with('&') && !cmd.starts_with('\''), "{cmd}");
        assert!(cmd.contains(&format!(" --agent-hook codex {event} ")), "{cmd}");
        assert!(!cmd.contains("p-") && !cmd.contains('\n'), "{cmd}");
    }
    assert_eq!(info.timeout, TIMEOUT_SECS);
    assert!(hooks_info(Path::new(r"C:\50% off\orchestra.exe"), Path::new(r"C:\data")).commands.is_empty());
}

#[cfg(windows)]
#[test]
fn a_real_folder_with_spaces_uses_its_short_name_or_cmd() {
    let dir = tmpdir("short").join("with a space");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("orchestra.exe");
    std::fs::write(&exe, "x").unwrap();
    let data = tmpdir("shortdata");
    let cmd = hook_command(&exe.to_string_lossy(), &data.to_string_lossy(), "Stop").expect("a command for a folder with spaces");
    let named = match cmd.strip_prefix("cmd /c call \"") {
        // The volume keeps no 8.3 names (or another part of the paths needs quotes): cmd runs the quoted path.
        Some(rest) => rest.split('"').next().unwrap(),
        // The 8.3 name: no quotes needed.
        None => {
            let short = cmd.split(" --agent-hook ").next().unwrap();
            assert!(!short.contains(' ') && !short.contains('"'), "{cmd}");
            short
        }
    };
    // Either way it is the same file.
    assert_eq!(std::fs::canonicalize(named).unwrap(), std::fs::canonicalize(&exe).unwrap(), "{cmd}");
}

#[test]
fn capabilities_say_what_is_proven() {
    // The Codex line of the agent descriptor: hooks through this adapter, the mode and the rules wired, no receipts,
    // and nothing of it seen in a live run yet.
    let c = caps();
    assert_eq!((c.hooks, c.si_mode, c.guard_rules, c.receipts, c.verified), ("codex", true, true, false, "docs-only"));
    assert_eq!(doctor(&DoctorFacts::default()).verified, "docs-only");
    assert_eq!(serde_json::to_value(ascii_json(&json!({ "a": "\u{e9}\u{1f600}\"\\" }))).unwrap(), json!("{\"a\":\"\\u00e9\\ud83d\\ude00\\\"\\\\\"}"));
    assert_eq!(serde_json::from_str::<Value>(&ascii_json(&json!({ "a": "\u{e9}\u{1f600}\"\\" }))).unwrap(), json!({ "a": "\u{e9}\u{1f600}\"\\" }));
}

// ───────────────────────────── doctor ─────────────────────────────

#[test]
fn the_doctor_names_the_first_thing_missing() {
    let cli = Some(r"C:\tools\codex.exe".to_string());
    let on = Some("hooks                stable             true".to_string());
    let facts = |version: &str, features: Option<String>, last: Option<(u64, bool)>| DoctorFacts { cli: cli.clone(), version_text: Some(version.into()), features_text: features, last_hook: last };

    let d = doctor(&DoctorFacts::default());
    assert_eq!((d.state, d.cli.as_deref(), d.version.as_deref(), d.checked_version.as_str(), d.verified), ("no-cli", None, None, "0.174.0", "docs-only"));
    // A stamp left by an earlier install does not make up for a missing CLI.
    assert_eq!(doctor(&DoctorFacts { last_hook: Some((5, true)), ..Default::default() }).state, "no-cli");

    let d = doctor(&facts("codex-cli 0.100.3\n", None, None));
    assert_eq!((d.state, d.version.as_deref()), ("old", Some("0.100.3")));
    assert_eq!(doctor(&facts("codex-cli 0.173.9", on.clone(), Some((5, true)))).state, "old", "older than what was read: said first");

    let d = doctor(&facts("codex-cli 0.174.0", Some("apps  experimental  true\nhooks  stable  false\n".into()), Some((5, true))));
    assert_eq!((d.state, d.hooks_feature), ("hooks-off", Some(false)));

    assert_eq!(doctor(&facts("codex-cli 0.174.0", on.clone(), None)).state, "never-ran");
    assert_eq!(doctor(&facts("codex-cli 0.174.0", None, None)).state, "never-ran", "features unknown: not held against it");
    assert_eq!(doctor(&facts("garbage", None, None)).state, "never-ran", "an unreadable version is not an old one");
    assert_eq!(doctor(&facts("codex-cli 0.174.0", on.clone(), Some((5, false)))).state, "no-pane");

    let d = doctor(&facts("codex-cli 1.2.0", on, Some((42, true))));
    assert_eq!((d.state, d.version.as_deref(), d.hooks_feature, d.last_hook_secs, d.verified), ("ran", Some("1.2.0"), Some(true), Some(42), "docs-only"), "the hooks ran: the wiring works, the behaviour is still unverified");

    assert_eq!(parse_version("codex-cli 0.174.0"), Some([0, 174, 0]));
    assert_eq!(parse_version("codex 12.3.45-alpha.1 (abc)"), Some([12, 3, 45]));
    assert_eq!(parse_version("v1.2"), None);
    assert_eq!(parse_version(""), None);
    assert_eq!(parse_hooks_feature("hooks stable true"), Some(true));
    assert_eq!(parse_hooks_feature("codex_hooks\tunder development\tfalse"), Some(false));
    assert_eq!(parse_hooks_feature("plugin_hooks stable true\nother x"), None);
    assert_eq!(parse_hooks_feature("hooks stable maybe"), None);
    assert_eq!(serde_json::to_value(doctor(&DoctorFacts::default())).unwrap(), json!({ "state": "no-cli", "cli": null, "version": null, "checkedVersion": "0.174.0", "hooksFeature": null, "lastHookSecs": null, "verified": "docs-only" }));
}

// ───────────────────────────── the real exe, through the shells Codex uses ─────────────────────────────

#[cfg(windows)]
mod through_the_shells {
    use std::io::Write as _;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Output, Stdio};

    use super::*;

    const NO_WINDOW: u32 = 0x0800_0000;

    /// The real exe (`cargo build` makes it; the test binary cannot be run as a hook).
    fn bin() -> PathBuf {
        let me = std::env::current_exe().unwrap();
        let p = me.ancestors().skip(1).map(|d| d.join("orchestra.exe")).find(|p| p.is_file());
        p.unwrap_or_else(|| panic!("orchestra.exe missing above {me:?}: run `cargo build` first"))
    }

    fn finish(mut cmd: Command, stdin: &str, data: &Path) -> Output {
        // ORCHESTRA_DATA_DIR: should the exe be older than this code and open the app instead, it opens on the test's
        // folder, never on the user's.
        cmd.env(si_mode::PANE_ENV, PANE).env("ORCHESTRA_DATA_DIR", data).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(NO_WINDOW);
        let mut child = cmd.spawn().unwrap();
        let pid = child.id();
        child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(child.wait_with_output());
        });
        match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(out) => out.unwrap(),
            Err(_) => {
                let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &pid.to_string()]).creation_flags(NO_WINDOW).output();
                panic!("the hook did not exit: is target/debug/orchestra.exe older than this code? Run `cargo build`.");
            }
        }
    }

    /// Runs a hook command line the way Codex does (codex-rs/hooks/src/engine/command_runner.rs `build_command` at
    /// rust-v0.174.0): through PowerShell `-NoProfile -Command`, or through `cmd.exe /C` with the line as a raw argument.
    fn run_hook_line(powershell: bool, line: &str, stdin: &str, data: &Path) -> (i32, String, String) {
        let mut cmd;
        if powershell {
            cmd = Command::new("powershell.exe");
            cmd.arg("-NoProfile").arg("-Command").arg(format!("{line}\nif ($?) {{ exit 0 }}\nif ($LASTEXITCODE) {{ exit $LASTEXITCODE }}\nexit 1"));
        } else {
            cmd = Command::new(std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()));
            cmd.arg("/C").raw_arg(format!("\"{line}\""));
        }
        // Codex runs hooks in the session's folder.
        cmd.current_dir(std::env::temp_dir());
        let out = finish(cmd, stdin, data);
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    /// One turn through real processes: the prompt gets its context, the edit is recorded, the Stop is held.
    fn a_turn(powershell: bool, command: &dyn Fn(&str) -> String, data: &Path) {
        let shell = if powershell { "PowerShell" } else { "cmd.exe" };
        let mut cfg = Config::default();
        cfg.panes.insert(PANE.into(), Level::Consult);
        std::fs::create_dir_all(data.join("si")).unwrap();
        si_mode::write_config(&data.join("si"), &cfg).unwrap();

        let (code, out, err) = run_hook_line(powershell, &command("UserPromptSubmit"), &fixture("user_prompt_submit").to_string(), data);
        assert_eq!(code, 0, "{shell}: {} -> {err}", command("UserPromptSubmit"));
        let v = codex_out("UserPromptSubmit", out.trim());
        assert!(v["hookSpecificOutput"]["additionalContext"].as_str().unwrap().starts_with(MARKER), "{shell}: {out}");

        let (code, out, err) = run_hook_line(powershell, &command("PreToolUse"), &fixture("pre_apply_patch").to_string(), data);
        assert_eq!((code, out.trim()), (0, ""), "{shell}: {err}");
        let (code, out, err) = run_hook_line(powershell, &command("PostToolUse"), &fixture("post_apply_patch").to_string(), data);
        assert_eq!((code, out.trim()), (0, ""), "{shell}: {err}");

        let (code, out, err) = run_hook_line(powershell, &command("Stop"), &fixture("stop").to_string(), data);
        assert_eq!(code, 0, "{shell}: {err}");
        let v = codex_out("Stop", out.trim());
        assert!(v["reason"].as_str().unwrap().contains("net/proto.txt"), "{shell}: {out}");
        assert!(matches!(last_hook(data), Some((_, true))), "{shell}: the hook knew its pane from the environment");
    }

    #[test]
    fn the_exe_answers_as_a_codex_hook_through_powershell_and_cmd() {
        let exe = bin();
        // First of all, the exe must know the mode at all: the doctor answers at once and opens nothing.
        let probe_data = tmpdir("probe");
        let empty = tmpdir("emptypath");
        let mut probe = Command::new(&exe);
        probe.args(["--agent-hook", "codex", "doctor"]).arg(&probe_data).env("PATH", &empty).env("LOCALAPPDATA", &empty);
        let out = finish(probe, "", &probe_data);
        let d: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("doctor did not print JSON ({e}): {:?}", String::from_utf8_lossy(&out.stdout)));
        assert_eq!((out.status.code(), d["state"].as_str(), d["checkedVersion"].as_str(), d["verified"].as_str()), (Some(0), Some("no-cli"), Some("0.174.0"), Some("docs-only")));

        // The command this machine would register, through both shells.
        for powershell in [true, false] {
            let data = tmpdir(if powershell { "live-ps" } else { "live-cmd" });
            let (exe_s, data_s) = (exe.to_string_lossy().into_owned(), data.to_string_lossy().into_owned());
            a_turn(powershell, &|event| hook_command(&exe_s, &data_s, event).expect("a hook command for this machine"), &data);
        }

        // The form for paths with spaces (taken even when the volume has short names: `command_for` does not ask).
        let spaced = exe.parent().unwrap().join("codex hook e2e");
        std::fs::create_dir_all(&spaced).unwrap();
        let exe2 = spaced.join("orchestra.exe");
        let _ = std::fs::remove_file(&exe2);
        if std::fs::hard_link(&exe, &exe2).is_err() {
            std::fs::copy(&exe, &exe2).unwrap();
        }
        for powershell in [true, false] {
            let data = tmpdir(if powershell { "live-ps-b" } else { "live-cmd-b" }).join("data dir");
            std::fs::create_dir_all(&data).unwrap();
            let (exe_s, data_s) = (exe2.to_string_lossy().into_owned(), data.to_string_lossy().into_owned());
            let command = |event: &str| command_for(&exe_s, &data_s, event).expect("quotable paths");
            assert!(command("Stop").starts_with("cmd /c call \""), "{}", command("Stop"));
            a_turn(powershell, &command, &data);
        }
        let _ = std::fs::remove_file(&exe2);
        let _ = std::fs::remove_dir(&spaced);
    }
}

// ───────────────────────────── codex-b: what an independent review found ─────────────────────────────

fn model_request(data: &Path, request: &str) -> Option<String> {
    call("PreModelRequest", &with(fixture("pre_model_request"), json!({ "request_id": request })), data)
}

/// The turn the core would read from the shadow transcript now.
fn shadow_turn(data: &Path) -> si_mode::Turn {
    let mut t = si_mode::Turn::default();
    t.feed_text(&std::fs::read_to_string(shadow_file(data)).unwrap_or_default());
    t
}

#[test]
fn calls_of_one_model_response_are_one_message() {
    // Codex runs the calls of one response side by side (they start while the response still streams): a consult made
    // in the same response as an edit did not see the edit, so it does not count as made after it.
    let data = data_at("parallel", Level::Consult);
    prompt(&data);
    assert_eq!(model_request(&data, "req-1"), None, "nothing is printed for a model request");
    pre(&data, "pre_apply_patch");
    pre(&data, "pre_mcp");
    post(&data, "post_apply_patch");
    post(&data, "post_mcp");
    let out = stop(&data, false).expect("the consult went out with the edit: the turn is held");
    assert!(codex_out("Stop", &out)["reason"].as_str().unwrap().contains(MARKER));
    // Both calls carry the id of the request that made them, as Claude Code's lines carry `message.id`.
    let ids: Vec<Value> = shadow(&data).iter().filter(|l| l["type"] == "assistant").map(|l| l["message"]["id"].clone()).collect();
    assert_eq!(ids, [json!("req-1"), json!("req-1")]);

    // The same calls in two responses: the consult came after the edit's result, and counts.
    let data = data_at("sequential", Level::Consult);
    prompt(&data);
    model_request(&data, "req-1");
    pre(&data, "pre_apply_patch");
    post(&data, "post_apply_patch");
    model_request(&data, "req-2");
    // A retry of the same generation keeps its id (it is not a new message).
    call("PreModelRequest", &with(fixture("pre_model_request"), json!({ "request_id": "req-2", "attempt_number": 2 })), &data);
    pre(&data, "pre_mcp");
    post(&data, "post_mcp");
    assert_eq!(stop(&data, false), None, "consulted in a later response: the turn may end");

    // What does not set the message: a subagent's request, a compaction, a request id that is not a plain id, and the
    // request of a turn that is over.
    let data = data_at("notmsg", Level::Consult);
    prompt(&data);
    model_request(&data, "req-1");
    call("PreModelRequest", &with(fixture("pre_model_request"), json!({ "request_id": "sub-1", "agent_id": "a1" })), &data);
    call("PreModelRequest", &with(fixture("pre_model_request"), json!({ "request_id": "cmp-1", "kind": "foreground_compaction" })), &data);
    call("PreModelRequest", &with(fixture("pre_model_request"), json!({ "request_id": "x\ny" })), &data);
    pre(&data, "pre_apply_patch");
    assert_eq!(shadow(&data).last().unwrap()["message"]["id"], "req-1");
    call("UserPromptSubmit", &with(fixture("user_prompt_submit"), json!({ "turn_id": "turn-2" })), &data);
    call("PreToolUse", &with(fixture("pre_apply_patch"), json!({ "turn_id": "turn-2" })), &data);
    assert!(shadow(&data).last().unwrap()["message"].get("id").is_none(), "no request seen in this turn: no message id (each call its own message, as before)");
}

#[test]
fn a_shadow_transcript_past_its_cap_keeps_the_sessions_consults_and_the_last_turn() {
    let data = data_at("rotate", Level::Consult);
    prompt(&data);
    model_request(&data, "req-1");
    pre(&data, "pre_mcp");
    post(&data, "post_mcp");
    // A long first turn of filler lines (the transcript passes its cap).
    let filler = format!("{}\n", json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": "x".repeat(1000) }] } }));
    std::fs::OpenOptions::new().append(true).open(shadow_file(&data)).unwrap().write_all(filler.repeat(2200).as_bytes()).unwrap();
    let before = shadow_turn(&data);
    assert_eq!(before.session_consults, 1);
    assert!(before.last_answer_t > 0);
    assert!(std::fs::metadata(shadow_file(&data)).unwrap().len() > SHADOW_MAX);

    // Turn 2: the turn that just ended (turn 1, with the filler) is kept whole, as the tail from its prompt.
    let turn = |n: u32| json!({ "turn_id": format!("turn-{n}") });
    call("UserPromptSubmit", &with(fixture("user_prompt_submit"), turn(2)), &data);
    assert!(std::fs::metadata(shadow_file(&data)).unwrap().len() > SHADOW_MAX, "the last turn is never cut");
    call("PreToolUse", &with(fixture("pre_bash"), turn(2)), &data);
    call("PostToolUse", &with(fixture("post_bash"), turn(2)), &data);
    // Turn 3 starts with an edit: the transcript is rewritten, not deleted.
    call("UserPromptSubmit", &with(fixture("user_prompt_submit"), turn(3)), &data);
    call("PreToolUse", &with(fixture("pre_apply_patch"), turn(3)), &data);
    assert!(std::fs::metadata(shadow_file(&data)).unwrap().len() < 64 * 1024, "it got smaller");
    let after = shadow_turn(&data);
    assert_eq!((after.session_consults, after.last_answer_t), (before.session_consults, before.last_answer_t), "what the session knew survives");
    assert_eq!(after.prompt_id.as_deref(), Some("turn-3"));
    let lines = shadow(&data);
    assert_eq!(lines.iter().filter(|l| l["promptId"].is_string()).map(|l| l["promptId"].clone()).collect::<Vec<_>>(), [json!("turn-2"), json!("turn-3")]);
    assert!(lines.iter().all(|l| l["message"]["content"][0]["text"].as_str().is_none_or(|t| t.len() < 1000)), "the filler went");
    assert_eq!(lines.iter().filter(|l| l["message"]["content"][0]["name"] == "mcp__second-opinion__ask").count(), 1, "the consult's call is kept");
    assert!(!dir_has_tmp(&data), "no leftover of the rewrite");
    // And the turn is judged as before: the edit after the old consult needs a new one.
    call("PostToolUse", &with(fixture("post_apply_patch"), turn(3)), &data);
    assert!(call("Stop", &with(fixture("stop"), turn(3)), &data).is_some());
}

fn dir_has_tmp(data: &Path) -> bool {
    std::fs::read_dir(state_dir(data)).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
}

#[test]
fn a_test_that_fails_twice_is_seen_from_its_output() {
    // Codex gives a hook the output of a shell command and no exit code (core/src/tools/context.rs: the PostToolUse
    // response is the output alone): the output is read the way the receipts read a run whose exit code is hidden.
    let failed_run = |data: &Path| {
        pre(data, "pre_bash");
        call("PostToolUse", &with(fixture("post_bash"), json!({ "tool_response": "running 3 tests\ntest net::handshake ... FAILED\n\nfailures:\n\ntest result: FAILED. 2 passed; 1 failed; 0 ignored\n" })), data);
    };
    let data = data_at("failstwice", Level::Consult);
    prompt(&data);
    failed_run(&data);
    failed_run(&data);
    let out = stop(&data, false).expect("the same test failed twice: the turn is held");
    let reason = codex_out("Stop", &out)["reason"].as_str().unwrap().to_string();
    assert!(reason.contains("failed twice") && reason.contains("cargo test -p net"), "{reason}");
    let results: Vec<bool> = shadow(&data).iter().flat_map(|l| l["message"]["content"].as_array().cloned().unwrap_or_default()).filter(|c| c["type"] == "tool_result").map(|c| c["is_error"].as_bool().unwrap()).collect();
    assert_eq!(results, [true, true]);

    // Passing twice, or a failure in between two passes: nothing.
    let data = data_at("passestwice", Level::Consult);
    prompt(&data);
    for _ in 0..2 {
        pre(&data, "pre_bash");
        post(&data, "post_bash");
    }
    assert_eq!(stop(&data, false), None);
    // A command that is not a test or build may print `error:` (a grep, a log): it never makes "failed twice".
    let data = data_at("greperror", Level::Consult);
    prompt(&data);
    for _ in 0..2 {
        call("PreToolUse", &with(fixture("pre_bash"), json!({ "tool_input": { "command": "rg -n \"error:\" src" } })), &data);
        call("PostToolUse", &with(fixture("post_bash"), json!({ "tool_input": { "command": "rg -n \"error:\" src" }, "tool_response": "error: could not compile\n" })), &data);
    }
    assert_eq!(stop(&data, false), None);
    // Only the shell's output is read this way: an MCP answer or a patch result that quotes a failure is not one.
    assert!(!result_failed(false, &json!("test result: FAILED. 1 passed; 2 failed")));
    assert!(result_failed(true, &json!("test result: FAILED. 1 passed; 2 failed")));
    assert!(!result_failed(true, &fixture("post_bash")["tool_response"]));
}

type StubAnswer = dyn Fn(&Value) -> Option<Value>;

/// A decision core that answers what it is told to and remembers what it was asked.
struct Stub {
    asked: std::cell::RefCell<Vec<Value>>,
    answer: Box<StubAnswer>,
}

impl Stub {
    fn new(answer: impl Fn(&Value) -> Option<Value> + 'static) -> Stub {
        Stub { asked: std::cell::RefCell::new(Vec::new()), answer: Box::new(answer) }
    }
    fn decide(&self, input: &Value, _dir: &Path) -> Option<Value> {
        self.asked.borrow_mut().push(input.clone());
        (self.answer)(input)
    }
    /// `event tool` of each question.
    fn asked(&self) -> Vec<String> {
        self.asked.borrow().iter().map(|i| format!("{} {}", i["hook_event_name"].as_str().unwrap_or(""), i["tool_name"].as_str().unwrap_or("")).trim().to_string()).collect()
    }
}

fn call_stubs(si: &Stub, guard: &Stub, pane: Option<&str>, event: &str, payload: &Value, data: &Path) -> Option<String> {
    let si_fn = |i: &Value, d: &Path| si.decide(i, d);
    let guard_fn = |i: &Value, d: &Path| guard.decide(i, d);
    let cores = Cores { si: &si_fn, guard: &guard_fn };
    handle(event, &payload.to_string(), data, &HookEnv { pane: pane.map(str::to_string) }, &cores)
}

fn deny_of(reason: &str) -> Value {
    json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason } })
}

#[test]
fn writes_and_shell_calls_are_put_to_the_mode_core_too() {
    // The mode's core is gaining a write barrier for Orchestra's own folders, decided from the hook input alone: every
    // write or shell call goes to it, Claude-shaped, whether or not the pane is in the mode (here it is not).
    for (pane, level) in [(Some(PANE), Level::Off), (None, Level::Off), (Some(PANE), Level::Consult)] {
        let data = data_at("forward", level);
        let si = Stub::new(|_| None);
        let guard = Stub::new(|_| None);
        let go = |event: &str, payload: Value| call_stubs(&si, &guard, pane, event, &payload, &data);
        assert_eq!(go("UserPromptSubmit", fixture("user_prompt_submit")), None);
        assert_eq!(go("PreToolUse", fixture("pre_bash")), None);
        assert_eq!(go("PreToolUse", fixture("pre_apply_patch")), None);
        assert_eq!(go("PreToolUse", fixture("pre_spawn_agent")), None);
        assert_eq!(go("PreToolUse", with(fixture("pre_bash"), json!({ "tool_name": "update_plan", "tool_input": { "plan": [] } }))), None);
        assert_eq!(go("PreToolUse", with(fixture("pre_bash"), json!({ "tool_name": "view_image", "tool_input": { "path": "a.png" } }))), None);
        assert_eq!(go("PreToolUse", fixture("pre_mcp")), None);
        assert_eq!(go("PostToolUse", fixture("post_bash")), None);
        assert_eq!(go("PostToolUse", fixture("post_mcp")), None);
        // A subagent's write is put to it as well (the barrier holds there too), with its agent id.
        assert_eq!(go("PreToolUse", with(fixture("pre_bash"), json!({ "agent_id": "a1" }))), None);
        assert_eq!(
            si.asked(),
            ["UserPromptSubmit", "PreToolUse Bash", "PreToolUse Edit", "PreToolUse Write", "PreToolUse Agent", "PreToolUse mcp__second-opinion__ask", "PostToolUse mcp__second-opinion__ask", "PreToolUse Bash"],
            "pane {pane:?} at {level:?}"
        );
        let asked = si.asked.borrow();
        // Claude Code's names and keys: `command`, `file_path` (absolute), top-level `cwd`.
        assert_eq!(asked[1]["tool_input"], json!({ "command": "cargo test -p net" }));
        assert_eq!(asked[1]["cwd"], CWD);
        assert_eq!(asked[1]["tool_use_id"], "call_bash_1");
        assert!(asked[2]["tool_input"]["file_path"].as_str().unwrap().starts_with(r"C:\work\repo\"), "{}", asked[2]);
        assert_eq!(asked[5]["tool_use_id"], fixture("pre_mcp")["tool_use_id"], "the consult's question, with its id and cwd");
        assert_eq!(asked[5]["cwd"], CWD);
        assert_eq!(asked[6]["tool_response"], fixture("post_mcp")["tool_response"], "the consult's answer, in memory only");
        assert_eq!(asked[7]["agent_id"], "a1");
        assert_eq!(asked[0]["prompt"], fixture("user_prompt_submit")["prompt"]);
        // The guard rules still see every call, as before.
        assert_eq!(guard.asked().iter().filter(|a| a.starts_with("PreToolUse")).count(), 8);
    }
}

#[test]
fn when_both_cores_answer_a_refusal_wins() {
    let data = data_at("bothcores", Level::Off);
    let warn = |text: &'static str| move |_: &Value| Some(json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "additionalContext": text } }));
    // The mode's core refuses, a rule only warns: refused, with the core's reason, and the refusal is recorded.
    let si = Stub::new(|i| (i["tool_name"] == "Bash").then(|| deny_of("Writes to Orchestra's own folders are refused.")));
    let guard = Stub::new(warn("Careful with net/."));
    let out = call_stubs(&si, &guard, Some(PANE), "PreToolUse", &fixture("pre_bash"), &data).expect("refused");
    let v = codex_out("PreToolUse", &out);
    assert_eq!((v["hookSpecificOutput"]["permissionDecision"].as_str(), v["hookSpecificOutput"]["permissionDecisionReason"].as_str()), (Some("deny"), Some("Writes to Orchestra's own folders are refused.")));
    // A rule refuses: its refusal goes out, whatever the mode's core says.
    let si = Stub::new(|_| None);
    let guard = Stub::new(|_| Some(deny_of("No.")));
    let out = call_stubs(&si, &guard, Some(PANE), "PreToolUse", &fixture("pre_bash"), &data).expect("refused");
    assert_eq!(codex_out("PreToolUse", &out)["hookSpecificOutput"]["permissionDecisionReason"], "No.");
    // Neither refuses: their notes add up.
    let si = Stub::new(warn("From the mode."));
    let guard = Stub::new(warn("From a rule."));
    let out = call_stubs(&si, &guard, Some(PANE), "PreToolUse", &fixture("pre_bash"), &data).expect("notes");
    assert_eq!(codex_out("PreToolUse", &out)["hookSpecificOutput"]["additionalContext"], "From a rule.\nFrom the mode.");
    // What the core adds after a consult reaches the model.
    let si = Stub::new(|_| Some(json!({ "hookSpecificOutput": { "hookEventName": "PostToolUse", "additionalContext": "Snapshot taken." } })));
    let guard = Stub::new(|_| None);
    let out = call_stubs(&si, &guard, Some(PANE), "PostToolUse", &fixture("post_mcp"), &data).expect("context");
    assert_eq!(codex_out("PostToolUse", &out)["hookSpecificOutput"]["additionalContext"], "Snapshot taken.");
    // A refusal from a core on an event that cannot refuse is not passed on.
    let si = Stub::new(|_| Some(deny_of("x")));
    assert_eq!(call_stubs(&si, &guard, Some(PANE), "PostToolUse", &fixture("post_mcp"), &data), None);
}

#[test]
fn an_unc_path_and_why_a_path_cannot_carry_the_hooks() {
    // Windows' long form of a share is the share.
    assert_eq!(clean_path(r"\\?\UNC\srv\share\Orchestra\orchestra.exe"), r"\\srv\share\Orchestra\orchestra.exe");
    assert_eq!(hook_command(r"\\?\UNC\srv\share\o\orchestra.exe", r"C:\data", "Stop").as_deref(), Some(r"\\srv\share\o\orchestra.exe --agent-hook codex Stop C:\data"));
    // When there is no command, the UI is told why with a code (no path in it).
    let ok = hooks_info(Path::new(r"C:\Apps\orchestra.exe"), Path::new(r"C:\data"));
    assert_eq!((ok.commands.len(), ok.problem), (EVENTS.len(), None));
    let chars = hooks_info(Path::new(r"C:\No Such (x86) 9f3a\orchestra.exe"), Path::new(r"C:\data"));
    assert_eq!((chars.commands.len(), chars.problem), (0, Some("cx-path-chars")));
    let form = hooks_info(Path::new(r"C:\Apps\orchestra.exe"), Path::new(r"relative\data"));
    assert_eq!((form.commands.len(), form.problem), (0, Some("cx-path-form")));
    let v = serde_json::to_value(&chars).unwrap();
    assert_eq!(v["problem"], "cx-path-chars");
    assert!(!v.to_string().contains("9f3a"), "no path reaches the UI: {v}");
}

#[test]
fn a_subagent_that_came_back_may_have_changed_code() {
    // Codex gives no tool statistics and no receipt for `spawn_agent`: its return reads "cannot tell", which counts as
    // a change. A consult made before it no longer meets the level.
    let data = data_at("subagent", Level::Consult);
    prompt(&data);
    model_request(&data, "req-1");
    pre(&data, "pre_mcp");
    post(&data, "post_mcp");
    model_request(&data, "req-2");
    call("PreToolUse", &fixture("pre_spawn_agent"), &data);
    call("PostToolUse", &with(fixture("post_mcp"), json!({ "tool_name": "spawn_agent", "tool_input": fixture("pre_spawn_agent")["tool_input"], "tool_use_id": fixture("pre_spawn_agent")["tool_use_id"], "tool_response": { "agent_id": "a1", "nickname": "x" } })), &data);
    let t = shadow_turn(&data);
    assert_eq!(t.last_change(&Config::default()).map(|(_, k)| k), Some(si_mode::ChangeKind::Subagent));
}

#[test]
fn the_real_mode_core_refuses_writes_into_orchestras_own_folders() {
    // The write barrier of the mode's core (si_protect.rs), reached through this adapter with Codex's own tool names:
    // in the mode or not, with or without a pane, and inside a subagent.
    for (pane, level) in [(Some(PANE), Level::Off), (None, Level::Off), (Some(PANE), Level::Consult)] {
        let data = data_at("barrier", level);
        let si = data.join("si");
        let shell = |cmd: String| with(fixture("pre_bash"), json!({ "tool_input": { "command": cmd } }));
        let go = |payload: Value| call_as(pane, "PreToolUse", &payload.to_string(), &data);
        let refused = |out: Option<String>, what: &str| {
            let out = out.unwrap_or_else(|| panic!("{what}: not refused (pane {pane:?} at {level:?})"));
            let v = codex_out("PreToolUse", &out);
            assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny", "{what}");
            assert!(v["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().contains("SI-P1"), "{what}: {out}");
        };
        refused(go(shell(format!("echo x > {}", si.join("config.json").display()))), "a redirection");
        refused(go(shell(format!("Set-Content -Path {} -Value x", si.join("config.json").display()))), "PowerShell");
        refused(go(with(shell(format!("echo x > {}", si.join("config.json").display())), json!({ "agent_id": "a1" }))), "a subagent");
        let patch = format!("*** Begin Patch\n*** Add File: {}\n+x\n*** End Patch", si.join("config.json").display());
        refused(go(with(fixture("pre_apply_patch"), json!({ "tool_input": { "command": patch } }))), "a patch");
        // Relative to the call's folder (Codex puts the command's own workdir in the top-level `cwd`).
        let here = json!({ "cwd": data.display().to_string() });
        refused(go(with(shell(r"echo x > si\config.json".into()), here.clone())), "a relative redirection");
        refused(go(with(with(fixture("pre_bash"), json!({ "tool_input": { "command": ["powershell", "-Command", "Set-Content si/config.json x"] } })), here.clone())), "a command as a list of words");
        let si_file = si.join("config.json").display().to_string();
        for patch in [format!("*** Begin Patch\n*** Delete File: {si_file}\n*** End Patch"), "*** Begin Patch\n*** Update File: notes.txt\n*** Move to: si/config.json\n@@\n-a\n+b\n*** End Patch".to_string()] {
            refused(go(with(with(fixture("pre_apply_patch"), json!({ "tool_input": { "command": patch } })), here.clone())), "a patch that deletes or moves into it");
        }
        // Reading them is not writing them.
        assert_eq!(go(shell(format!("cat {}", si.join("hook.log").display()))), None, "a read (pane {pane:?})");
        assert_eq!(go(with(shell(r"type si\hook.log".into()), here.clone())), None, "a relative read (pane {pane:?})");
        assert_eq!(go(fixture("pre_bash")), None, "elsewhere (pane {pane:?})");
    }
}

/// A throwaway git repository (no commit) under `data`, isolated from the user's and the system's git config.
fn git_repo(data: &Path) -> String {
    let repo = data.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let out = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", data.join("empty.gitconfig"))
        .output()
        .expect("git must be installed for this test");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    repo.to_string_lossy().into_owned()
}

#[test]
fn the_advisors_question_gets_the_work_tree_snapshot() {
    // The mode keeps the work tree as it was when the advisor was asked (what it could see), not when it answered:
    // a change made while the advisor worked was not seen by it.
    let data = data_at("treesnap", Level::Consult);
    let repo = git_repo(&data);
    assert_eq!(call("PreToolUse", &with(fixture("pre_mcp"), json!({ "cwd": repo })), &data), None, "nothing is said to the model");
    assert!(crate::si_tree::load_consult(&data.join("si"), PANE, "call_mcp_1").is_some(), "no snapshot at the question: {:?}", hook_log(&data));
    // Out of the mode nothing is kept.
    let data = data_at("treesnap-off", Level::Off);
    let repo = git_repo(&data);
    assert_eq!(call("PreToolUse", &with(fixture("pre_mcp"), json!({ "cwd": repo })), &data), None);
    assert!(crate::si_tree::load_consult(&data.join("si"), PANE, "call_mcp_1").is_none());
}
