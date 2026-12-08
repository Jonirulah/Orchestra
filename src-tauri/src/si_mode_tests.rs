use super::*;
use serde_json::json;

const SO_ASK: &str = "mcp__second-opinion__ask";
const SO_PANEL: &str = "mcp__second-opinion__ask_panel";

fn prompt(id: &str, text: &str) -> String {
    json!({ "type": "user", "promptId": id, "message": { "role": "user", "content": text } }).to_string()
}
fn tool(id: &str, name: &str, input: Value) -> String {
    json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } }).to_string()
}
fn result(id: &str, text: &str, is_error: bool) -> String {
    json!({ "type": "user", "promptId": "p1", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": text, "is_error": is_error }] } }).to_string()
}
fn stop_feedback(text: &str) -> String {
    json!({ "type": "user", "promptId": "p1", "isMeta": true, "message": { "role": "user", "content": format!("Stop hook feedback:\n{text}") } }).to_string()
}
fn edit(id: &str, path: &str, lines: usize) -> String {
    tool(id, "Edit", json!({ "file_path": path, "old_string": "a", "new_string": vec!["x"; lines].join("\n") }))
}
fn turn_of(lines: &[String]) -> Turn {
    let mut t = Turn::default();
    t.feed_text(&lines.join("\n"));
    t
}
fn cfg_with(pane: &str, level: Level) -> Config {
    let mut c = Config::default();
    c.panes.insert(pane.into(), level);
    c
}
fn stop(active: bool) -> Value {
    json!({ "hook_event_name": "Stop", "stop_hook_active": active, "prompt_id": "p1" })
}
fn launch(kind: &str) -> Value {
    json!({ "hook_event_name": "PreToolUse", "tool_name": "Agent", "tool_input": { "subagent_type": kind, "prompt": "do it" } })
}
fn tmpdir(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orchestra-si-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

// ---------- level store ----------

#[test]
fn levels_parse_and_round_trip() {
    for l in [Level::Off, Level::Consult, Level::Debate, Level::Max] {
        assert_eq!(Level::parse(l.as_str()), Some(l));
    }
    for bad in ["", "MAX", "ultra", "consult ", "1"] {
        assert_eq!(Level::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn config_drops_what_is_odd() {
    let c = Config::from_value(&json!({
        "panes": { "p-abc123": "debate", "p_ok": "max", "../../evil": "max", "p-off": "off", "p-bad": "ultra", "p-num": 3, "": "max" },
        "trigger": "sometimes",
        "globs": ["**/net/**", "", 7, "a\u{0}b", "  **/pay/**  ", "*********x"],
        "maxLines": 0,
        "maxFiles": "many",
    }));
    assert_eq!(c.panes.len(), 2);
    assert_eq!(c.level_of("p-abc123"), Level::Debate);
    assert_eq!(c.level_of("p_ok"), Level::Max);
    assert_eq!(c.level_of("p-off"), Level::Off);
    assert_eq!(c.level_of("nobody"), Level::Off);
    assert_eq!(c.trigger, Trigger::Risk);
    assert_eq!(c.globs, vec!["**/net/**".to_string(), "**/pay/**".to_string()]);
    assert_eq!((c.max_lines, c.max_files), (DEFAULT_MAX_LINES, DEFAULT_MAX_FILES));
    // Not an object at all: the defaults, nobody in the mode.
    for junk in [json!(null), json!([1, 2]), json!("x"), json!({ "panes": [] })] {
        let c = Config::from_value(&junk);
        assert!(c.panes.is_empty());
        assert_eq!(c.globs.len(), DEFAULT_GLOBS.len());
    }
}

#[test]
fn config_store_round_trips_and_survives_garbage() {
    let d = tmpdir("store");
    assert_eq!(read_config(&d), Config::default()); // no file
    let mut c = cfg_with("p-1", Level::Consult);
    c.trigger = Trigger::Always;
    c.globs = vec!["**/money/**".into()];
    c.max_lines = 40;
    c.max_files = 3;
    write_config(&d, &c).unwrap();
    assert_eq!(read_config(&d), c);
    // Turning the pane off removes it from the file.
    c.panes.clear();
    write_config(&d, &c).unwrap();
    assert!(!std::fs::read_to_string(d.join("config.json")).unwrap().contains("p-1"));
    std::fs::write(d.join("config.json"), "{ not json").unwrap();
    assert_eq!(read_config(&d), Config::default());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn pane_ids_are_never_paths() {
    assert!(valid_pane_id("p-k3j2h1_x"));
    for bad in ["", "a/b", "..", "a b", "p\\x", "é", &"x".repeat(65)] {
        assert!(!valid_pane_id(bad), "{bad:?}");
    }
}

// ---------- globs ----------

#[test]
fn sensitive_paths() {
    let g: Vec<String> = DEFAULT_GLOBS.iter().map(|s| s.to_string()).collect();
    for p in [
        "E:\\Game\\src\\net\\socket.rs",
        "net/socket.rs",
        "/home/u/proj/server/AntiCheat/scan.cpp",
        "src/vault.rs",
        "C:/x/core/physics/body.gd",
        "app/auth/login.ts",
        "app/oauth_client.py",
        "db/migrations/0042_add.sql",
        "scripts/release.mjs",
        ".github/workflows/ci.yml",
    ] {
        assert!(sensitive_glob(p, &g).is_some(), "{p}");
    }
    for p in ["src/internet.rs", "docs/README.md", "src/ui/Button.svelte", "notes/author", "src/planet/x.rs"] {
        assert!(sensitive_glob(p, &g).is_none(), "{p}");
    }
    assert!(sensitive_glob("a/b.rs", &["*.rs".to_string()]).is_none()); // `*` does not cross folders
    assert!(sensitive_glob("a/b.rs", &["a/?.rs".to_string()]).is_some());
}

// ---------- the turn ----------

#[test]
fn turn_collects_edits_launches_and_consults() {
    let mut lines = vec![
        prompt("p0", "earlier"),
        edit("e0", "old.rs", 500),
        tool("c0", SO_ASK, json!({ "question": "earlier consult" })),
        result("c0", "Fine.", false),
        prompt("p1", "do the thing"),
        tool("r1", "Read", json!({ "file_path": "a.rs" })),
        edit("e1", "src/a.rs", 3),
        edit("e2", "src/a.rs", 2),
        tool("w1", "Write", json!({ "file_path": "src/b.rs", "content": "1\n2\n3\n4" })),
        tool("a1", "Agent", json!({ "subagent_type": "obrero", "prompt": "x" })),
        tool("a2", "Agent", json!({ "subagent_type": "Explore", "prompt": "x" })),
        tool("c1", SO_PANEL, json!({ "question": "q", "rounds": 1, "context": "blind" })),
        tool("c2", SO_ASK, json!({ "question": "q", "dry_run": true })),
        tool("x", "mcp__github__ask", json!({ "question": "q" })),
    ];
    let t = turn_of(&lines);
    assert_eq!(t.prompt_id.as_deref(), Some("p1"));
    assert_eq!(t.files, vec!["src/a.rs".to_string(), "src/b.rs".to_string()]);
    assert_eq!(t.lines, 3 + 2 + 4);
    assert_eq!(t.agents, 1); // Explore only reads
    // One consult in this turn (a dry run and another server's `ask` are not consults), still without an answer.
    assert_eq!(t.consults.len(), 1);
    let c = &t.consults[0];
    assert_eq!((c.panel, c.follow_up, c.cross, c.rounds, c.cold, c.picked), (true, false, false, 1, true, false));
    assert!(c.answer.is_none() && !c.answered());
    // A1: only consults that ANSWERED are counted. The earlier turn's one still counts for the session; the one of
    // this turn does not until its answer is there.
    assert_eq!(t.session_consults, 1);
    lines.push(result("c1", "Looks right.", false));
    let t = turn_of(&lines);
    assert_eq!((t.session_consults, t.consults[0].answered()), (2, true));
}

#[test]
fn hook_feedback_and_tool_results_do_not_start_a_turn() {
    let t = turn_of(&[
        prompt("p1", "go"),
        edit("e1", "src/a.rs", 1),
        result("e1", "ok", false),
        stop_feedback(&format!("{MARKER} consult first")),
        // A notice with the same prompt id is still the same turn.
        prompt("p1", "<task-notification>done</task-notification>"),
    ]);
    assert_eq!(t.files.len(), 1);
    assert!(t.stop_blocked);
    // Somebody else's Stop hook is not ours.
    let t = turn_of(&[prompt("p1", "go"), stop_feedback("run the tests")]);
    assert!(!t.stop_blocked);
}

#[test]
fn same_test_failing_twice_in_a_row() {
    let run = |id: &str, cmd: &str| tool(id, "Bash", json!({ "command": cmd }));
    let t = turn_of(&[
        prompt("p1", "fix it"),
        run("b1", "cargo test --bins 2>&1 | tail -5"),
        result("b1", "Exit code 101", true),
        run("b2", "cargo  test --bins"),
        result("b2", "Exit code 101", true),
    ]);
    assert_eq!(t.failed_twice.as_deref(), Some("cargo test --bins"));
    // A pass in between, another command, or a command that is not a test/build: no signal.
    let t = turn_of(&[
        prompt("p1", "fix it"),
        run("b1", "npm test"),
        result("b1", "Exit code 1", true),
        run("b2", "npm test"),
        result("b2", "ok", false),
        run("b3", "npm test"),
        result("b3", "Exit code 1", true),
        run("b4", "npm run build"),
        result("b4", "Exit code 1", true),
        run("b5", "ls nope"),
        result("b5", "Exit code 2", true),
        run("b6", "ls nope"),
        result("b6", "Exit code 2", true),
    ]);
    assert_eq!(t.failed_twice, None);
}

#[test]
fn malformed_transcript_is_an_empty_turn() {
    let mut t = Turn::default();
    t.feed_text("not json\n{\"type\":\"user\"\n\n{\"type\":\"assistant\",\"message\":7}\n[1,2]\n{\"type\":\"user\",\"message\":{\"content\":{\"a\":1}}}\n\u{0}\u{1}");
    assert!(t.files.is_empty() && t.consults.is_empty() && t.agents == 0);
    assert_eq!(decide(&stop(false), Level::Max, &Config::default(), &t), Decision::Allow);
}

// ---------- risk ----------

#[test]
fn risk_signals_in_order() {
    let cfg = Config::default();
    let small = turn_of(&[prompt("p1", "x"), edit("e1", "src/ui/a.ts", 5)]);
    assert_eq!(risk(&small, &cfg), None); // a small edit to an ordinary file: no consult under `risk`
    let always = Config { trigger: Trigger::Always, ..Config::default() };
    assert_eq!(risk(&small, &always), Some(Reason::Edits(1)));

    let path = turn_of(&[prompt("p1", "x"), edit("e1", "E:\\g\\src\\net\\sock.rs", 1)]);
    assert_eq!(risk(&path, &cfg), Some(Reason::Path("E:/g/src/net/sock.rs".into())));

    let lines = turn_of(&[prompt("p1", "x"), edit("e1", "src/ui/a.ts", 150)]);
    assert_eq!(risk(&lines, &cfg), Some(Reason::Diff { lines: 150, files: 1 }));
    let files: Vec<String> = std::iter::once(prompt("p1", "x")).chain((0..6).map(|i| edit(&format!("e{i}"), &format!("src/ui/f{i}.ts"), 1))).collect();
    assert_eq!(risk(&turn_of(&files), &cfg), Some(Reason::Diff { lines: 6, files: 6 }));
    let tight = Config { max_lines: 5, ..Config::default() };
    assert_eq!(risk(&small, &tight).map(|r| r.code()), Some("diff"));

    let agents = turn_of(&[prompt("p1", "x"), tool("a1", "Task", json!({ "subagent_type": "obrero" }))]);
    assert_eq!(risk(&agents, &cfg), Some(Reason::Agents(1)));
    let explore = turn_of(&[prompt("p1", "x"), tool("a1", "Agent", json!({ "subagent_type": "Explore" }))]);
    assert_eq!(risk(&explore, &cfg), None);

    let long: Vec<String> = std::iter::once(prompt("p1", "x")).chain((0..LONG_WORK_CALLS).map(|i| tool(&format!("b{i}"), "Bash", json!({ "command": "echo hi" })))).collect();
    assert_eq!(risk(&turn_of(&long), &cfg), Some(Reason::Long(LONG_WORK_CALLS)));
    // Reads never add up to long work.
    let reads: Vec<String> = std::iter::once(prompt("p1", "x")).chain((0..80).map(|i| tool(&format!("r{i}"), "Read", json!({ "file_path": "a" })))).collect();
    assert_eq!(risk(&turn_of(&reads), &cfg), None);
}

/// What each level asks of the consults of a turn. A consult is a call AND its answer (A1); a debate is answers from
/// two model families, whatever the tool and the arguments were (A4); cold is blind (A2).
#[test]
fn requirement_per_level() {
    const TWO: &str = "(context continue (default) [context_used=continue by=default] families=2 answered=2 failed=0 cross=1 truncated=0 · thread panel-1)\n\nFine.";
    const ONE: &str = "(context continue (default) [context_used=continue by=default] families=1 answered=1 failed=0 cross=0 truncated=0 · thread ask-1)\n\nFine.";
    const BLIND: &str = "(context blind (chosen by the agent) [context_used=blind by=agent] families=1 answered=1 failed=0 cross=0 truncated=0 · thread ask-2)\n\nFine.";
    let cfg = Config::default();
    let unmet = |level: Level, calls: &[(&str, Value, &str)]| {
        let mut lines = vec![prompt("p1", "x"), edit("e1", "src/net/sock.rs", 2), result("e1", "ok", false)];
        for (i, (name, input, answer)) in calls.iter().enumerate() {
            lines.push(tool(&format!("c{i}"), name, input.clone()));
            lines.push(result(&format!("c{i}"), answer, false));
        }
        standing(level, &turn_of(&lines), &cfg).unmet
    };
    let ask = (SO_ASK, json!({ "question": "q" }), ONE);
    let panel = (SO_PANEL, json!({ "question": "q", "rounds": 1 }), TWO);
    let cross = (SO_ASK, json!({ "follow_up": "panel-1", "cross": true, "question": "q" }), TWO);
    let cold = (SO_ASK, json!({ "question": "q", "context": "blind" }), BLIND);
    let answer = (SO_PANEL, json!({ "follow_up": "panel-1", "question": "my answers" }), TWO);
    assert_eq!(unmet(Level::Off, &[]), None);
    assert_eq!(unmet(Level::Consult, &[]), Some(Unmet::NoConsult));
    assert_eq!(unmet(Level::Consult, std::slice::from_ref(&ask)), None);
    // One advisor is not a debate, however often it is asked.
    assert_eq!(unmet(Level::Debate, std::slice::from_ref(&ask)), Some(Unmet::Families));
    assert_eq!(unmet(Level::Debate, &[ask.clone(), cold.clone()]), Some(Unmet::Families));
    assert_eq!(unmet(Level::Debate, std::slice::from_ref(&panel)), None);
    assert_eq!(unmet(Level::Debate, &[ask.clone(), cross]), None);
    assert_eq!(unmet(Level::Max, std::slice::from_ref(&panel)), Some(Unmet::Cold));
    assert_eq!(unmet(Level::Max, &[panel.clone(), cold.clone()]), Some(Unmet::FollowUp)); // no answer back yet
    assert_eq!(unmet(Level::Max, &[panel, cold, answer]), None);
}

// ---------- decisions ----------

#[test]
fn stop_blocks_once_when_a_risky_turn_has_no_consult() {
    let cfg = Config::default();
    let risky = [prompt("p1", "x"), edit("e1", "src/net/sock.rs", 2), result("e1", "ok", false)];
    let t = turn_of(&risky);
    let Decision::Block(reason) = decide(&stop(false), Level::Consult, &cfg, &t) else { panic!("expected a block") };
    assert!(reason.starts_with(MARKER) && reason.contains("sensitive path") && reason.contains("`ask`"), "{reason}");
    // Level off: allow.
    assert_eq!(decide(&stop(false), Level::Off, &cfg, &t), Decision::Allow);
    // Already blocked in this turn (flag or transcript): the hook says nothing more, and that it let go is kept (A8).
    let yielded = Decision::Yield(Unvalidated { reason: "path".into(), detail: "src/net/sock.rs".into(), unmet: "none" });
    assert_eq!(decide(&stop(true), Level::Consult, &cfg, &t), yielded);
    assert_eq!(render(&yielded), None);
    let mut again = risky.to_vec();
    again.push(stop_feedback(&reason));
    assert_eq!(decide(&stop(false), Level::Consult, &cfg, &turn_of(&again)), yielded);
    // The consult happened: allow. A call without its answer is not a consult yet (A1).
    let mut done = risky.to_vec();
    done.push(tool("c1", SO_ASK, json!({ "question": "review" })));
    assert!(matches!(decide(&stop(false), Level::Consult, &cfg, &turn_of(&done)), Decision::Block(_)));
    done.push(result("c1", "Looks right.", false));
    assert_eq!(decide(&stop(false), Level::Consult, &cfg, &turn_of(&done)), Decision::Allow);
    // …but one advisor is not a debate.
    let Decision::Block(reason) = decide(&stop(false), Level::Debate, &cfg, &turn_of(&done)) else { panic!("expected a block") };
    assert!(reason.contains("ask_panel") && reason.contains("do not meet"), "{reason}");
    let Decision::Block(reason) = decide(&stop(false), Level::Max, &cfg, &t) else { panic!("expected a block") };
    assert!(reason.contains("COLD") && reason.contains("EVERY objection"), "{reason}");
}

#[test]
fn trivial_turns_are_not_blocked() {
    let cfg = Config::default();
    for lines in [
        vec![prompt("p1", "what time is it?")],
        vec![prompt("p1", "look"), tool("r", "Read", json!({ "file_path": "src/net/sock.rs" })), tool("g", "Grep", json!({ "pattern": "x" }))],
        vec![prompt("p1", "tweak"), edit("e1", "src/ui/a.ts", 4)], // a small ordinary edit under `risk`
    ] {
        assert_eq!(decide(&stop(false), Level::Max, &cfg, &turn_of(&lines)), Decision::Allow);
    }
    // With `always`, the small edit does call for a consult.
    let always = Config { trigger: Trigger::Always, ..Config::default() };
    let t = turn_of(&[prompt("p1", "tweak"), edit("e1", "src/ui/a.ts", 4)]);
    assert!(matches!(decide(&stop(false), Level::Consult, &always, &t), Decision::Block(_)));
    // Edits of an EARLIER turn do not count against this one.
    let t = turn_of(&[prompt("p0", "x"), edit("e0", "src/net/sock.rs", 400), prompt("p1", "thanks!")]);
    assert_eq!(decide(&stop(false), Level::Max, &cfg, &t), Decision::Allow);
}

#[test]
fn launching_work_needs_a_consulted_plan() {
    let cfg = Config::default();
    let none = turn_of(&[prompt("p1", "x")]);
    let Decision::Deny(reason) = decide(&launch("obrero"), Level::Consult, &cfg, &none) else { panic!("expected a deny") };
    assert!(reason.starts_with(MARKER) && reason.contains("PLAN"), "{reason}");
    // Read-only kinds, another tool, level off, a subagent's own call: allow.
    assert_eq!(decide(&launch("Explore"), Level::Consult, &cfg, &none), Decision::Allow);
    assert_eq!(decide(&json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {} }), Level::Max, &cfg, &none), Decision::Allow);
    assert_eq!(decide(&launch("obrero"), Level::Off, &cfg, &none), Decision::Allow);
    let mut sub = launch("obrero");
    sub["agent_id"] = json!("a1b2");
    assert_eq!(decide(&sub, Level::Max, &cfg, &none), Decision::Allow);
    // A consult answered earlier in the turn: allow.
    let asked = turn_of(&[prompt("p1", "x"), tool("c1", SO_ASK, json!({ "question": "plan" })), result("c1", "Go ahead.", false)]);
    assert_eq!(decide(&launch("obrero"), Level::Consult, &cfg, &asked), Decision::Allow);
    // Already denied once in this turn: the launch goes through (never loops), and that it was let go is kept (A8).
    let yielded = Decision::Yield(Unvalidated { reason: "agents".into(), detail: "Agent".into(), unmet: "none" });
    assert_eq!(render(&yielded), None);
    let denied = turn_of(&[
        prompt("p1", "x"),
        tool("a1", "Agent", json!({ "subagent_type": "obrero" })),
        result("a1", &format!("PreToolUse:Agent hook error: {reason}"), true),
    ]);
    assert!(denied.launch_denied);
    assert_eq!(decide(&launch("obrero"), Level::Consult, &cfg, &denied), yielded);
    // What Claude Code 2.1.339 really writes for a `permissionDecision: "deny"`: the bare reason as an error result
    // (shape captured in a real run with the guard hook). Without this the launch was denied again and again.
    let denied = turn_of(&[prompt("p1", "x"), tool("a1", "Agent", json!({ "subagent_type": "obrero" })), result("a1", &reason, true)]);
    assert!(denied.launch_denied);
    assert_eq!(decide(&launch("obrero"), Level::Consult, &cfg, &denied), yielded);
    // A launch refused by something else (a guard rule of the user, a failure) is not our deny: ours still comes.
    let other = turn_of(&[
        prompt("p1", "x"),
        tool("a1", "Agent", json!({ "subagent_type": "obrero" })),
        result("a1", "Blocked by Orchestra guard rule \"no-agents\": no agents today.", true),
    ]);
    assert!(!other.launch_denied);
    assert!(matches!(decide(&launch("obrero"), Level::Consult, &cfg, &other), Decision::Deny(_)));
    // Nor a shell command that prints our marker.
    let echo = turn_of(&[prompt("p1", "x"), tool("b1", "Bash", json!({ "command": "echo" })), result("b1", &format!("Exit code 1\n{reason}"), true)]);
    assert!(!echo.launch_denied);
}

#[test]
fn prompt_gets_one_line_with_the_level() {
    let input = json!({ "hook_event_name": "UserPromptSubmit", "prompt": "hi" });
    let Decision::Context(text) = decide(&input, Level::Debate, &Config::default(), &Turn::default()) else { panic!("expected context") };
    assert!(text.starts_with(MARKER) && text.contains("\"debate\"") && !text.contains('\n'), "{text}");
    assert_eq!(decide(&input, Level::Off, &Config::default(), &Turn::default()), Decision::Allow);
    assert_eq!(decide(&json!({ "hook_event_name": "SessionStart" }), Level::Max, &Config::default(), &Turn::default()), Decision::Allow);
}

#[test]
fn rendered_output_is_the_contract() {
    assert_eq!(render(&Decision::Allow), None);
    let v: Value = serde_json::from_str(&render(&Decision::Block("r".into())).unwrap()).unwrap();
    assert_eq!(v, json!({ "decision": "block", "reason": "r" }));
    let v: Value = serde_json::from_str(&render(&Decision::Deny("r".into())).unwrap()).unwrap();
    assert_eq!(v["hookSpecificOutput"], json!({ "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "r" }));
    let v: Value = serde_json::from_str(&render(&Decision::Context("c".into())).unwrap()).unwrap();
    assert_eq!(v["hookSpecificOutput"], json!({ "hookEventName": "UserPromptSubmit", "additionalContext": "c" }));
}

// ---------- the hook end to end (files) ----------

#[test]
fn hook_reads_config_and_transcript_and_fails_open() {
    let d = tmpdir("hook");
    let si = d.join("si");
    write_config(&si, &cfg_with("p-1", Level::Consult)).unwrap();
    let tp = d.join("t.jsonl");
    std::fs::write(&tp, [prompt("p1", "x"), edit("e1", "src/vault.rs", 2)].join("\n")).unwrap();
    let input = |path: &str| json!({ "hook_event_name": "Stop", "stop_hook_active": false, "transcript_path": path }).to_string();
    let good = input(&tp.to_string_lossy());
    assert!(matches!(hook_decision(&si, Some("p-1"), &good), (Decision::Block(_), Level::Consult)));
    // Another pane, no pane, a pane id that is a path: not in the mode.
    assert_eq!(hook_decision(&si, Some("p-2"), &good).0, Decision::Allow);
    assert_eq!(hook_decision(&si, None, &good).0, Decision::Allow);
    assert_eq!(hook_decision(&si, Some("../p-1"), &good).0, Decision::Allow);
    // Missing transcript, no transcript field, garbage on stdin, no config folder: allow.
    assert_eq!(hook_decision(&si, Some("p-1"), &input(&d.join("nope.jsonl").to_string_lossy())).0, Decision::Allow);
    assert_eq!(hook_decision(&si, Some("p-1"), r#"{"hook_event_name":"Stop"}"#).0, Decision::Allow);
    assert_eq!(hook_decision(&si, Some("p-1"), "garbage").0, Decision::Allow);
    assert_eq!(hook_decision(&d.join("nowhere"), Some("p-1"), &good).0, Decision::Allow);
    // The prompt hook needs no transcript.
    assert!(matches!(hook_decision(&si, Some("p-1"), r#"{"hook_event_name":"UserPromptSubmit","prompt":"x"}"#).0, Decision::Context(_)));
    let _ = std::fs::remove_dir_all(&d);
}

// ---------- install / remove ----------

#[test]
fn hooks_install_is_reversible() {
    let d = tmpdir("install");
    let bin = d.join("bin");
    let si = d.join("si");
    let exe = Path::new("C:\\Program Files\\Orchestra\\orchestra.exe");
    // The usual settings file (statusline only) exists first.
    let usual = crate::quota::prepare_in(&bin, true).unwrap();
    let before = std::fs::read_to_string(&usual).unwrap();
    assert!(!before.contains("--si-hook"));

    let with = prepare_in(&bin, &si, exe, true, true).unwrap();
    assert_ne!(with, usual);
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&with).unwrap()).unwrap();
    // Same statusline and bypass setting as the usual file, plus the three hooks in exec form.
    let u: Value = serde_json::from_str(&before).unwrap();
    assert_eq!(v["statusLine"], u["statusLine"]);
    assert_eq!(v["skipDangerousModePermissionPrompt"], json!(true));
    for ev in ["Stop", "UserPromptSubmit", "PreToolUse"] {
        let h = &si_entries(&v, ev)[0]["hooks"][0];
        assert_eq!(h["type"], "command");
        assert_eq!(h["command"], "C:/Program Files/Orchestra/orchestra.exe");
        assert_eq!(h["args"][0], "--si-hook");
        assert!(h["args"][1].as_str().unwrap().ends_with("/si"));
    }
    assert_eq!(si_entries(&v, "PreToolUse")[0]["matcher"], PRE_TOOL_MATCHER);
    assert!(si_entries(&v, "Stop")[0].get("matcher").is_none());
    // The usual file was not touched, and removing leaves exactly what there was.
    assert_eq!(std::fs::read_to_string(&usual).unwrap(), before);
    remove_in(&bin);
    assert!(!with.exists());
    assert_eq!(std::fs::read_to_string(&usual).unwrap(), before);
    let mut names: Vec<String> = std::fs::read_dir(&bin).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, vec!["orchestra-settings.json".to_string(), "orchestra-statusline.ps1".to_string()]);

    // Without the statusline capture: hooks only, and no statusline file is created.
    let d2 = tmpdir("install-plain");
    let plain = prepare_in(&d2.join("bin"), &d2.join("si"), exe, false, false).unwrap();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&plain).unwrap()).unwrap();
    assert!(v.get("statusLine").is_none() && v.get("skipDangerousModePermissionPrompt").is_none());
    assert!(v["hooks"]["Stop"].is_array());
    assert_eq!(std::fs::read_dir(d2.join("bin")).unwrap().count(), 1);
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::remove_dir_all(&d2);
}

#[test]
fn hook_invocation_is_only_the_flag() {
    let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(is_hook_invocation(&a(&["orchestra.exe", "--si-hook", "C:/d/si"])));
    assert!(!is_hook_invocation(&a(&["orchestra.exe"])));
    assert!(!is_hook_invocation(&a(&["orchestra.exe", "x", "--si-hook"])));
}

// ---------- indicator ----------

#[test]
fn indicator_states() {
    let cfg = Config::default();
    let idle = turn_of(&[prompt("p1", "hi")]);
    let i = info_of(Level::Debate, &cfg, &idle, 0);
    assert_eq!((i.level.as_str(), i.state.as_str(), i.turn, i.session, i.reason.clone()), ("debate", "idle", 0, 0, None));

    let due = turn_of(&[prompt("p1", "x"), edit("e1", "src/ui/a.ts", 300)]);
    let i = info_of(Level::Debate, &cfg, &due, 0);
    assert_eq!((i.state.as_str(), i.reason.as_deref(), i.reason_detail.as_deref()), ("due", Some("diff"), Some("300 lines, 1 files")));

    let blocked = turn_of(&[prompt("p1", "x"), edit("e1", "src/ui/a.ts", 300), stop_feedback(&format!("{MARKER} …"))]);
    assert_eq!(info_of(Level::Debate, &cfg, &blocked, 0).state, "blocked");

    let two = "(context continue (default) [context_used=continue by=default] families=2 answered=2 failed=0 cross=1 truncated=0 · thread panel-1)\n\nLooks right.";
    let ok = turn_of(&[prompt("p1", "x"), edit("e1", "src/ui/a.ts", 300), tool("c1", SO_PANEL, json!({ "rounds": 1 })), result("c1", two, false)]);
    let i = info_of(Level::Debate, &cfg, &ok, 7);
    assert_eq!((i.state.as_str(), i.turn, i.session, i.reason.as_deref(), i.unmet.as_deref(), i.one_family), ("ok", 1, 7, Some("diff"), None, false));
    // What is still missing is said while the consult is due (the tooltip explains it).
    let i = info_of(Level::Max, &cfg, &ok, 0);
    assert_eq!((i.state.as_str(), i.unmet.as_deref()), ("due", Some("cold")));
    let i = info_of(Level::Debate, &cfg, &due, 0);
    assert_eq!((i.turn, i.unmet.as_deref()), (0, Some("none")));

    // The advisor asked for something: objections pending until a follow-up is answered.
    let mut lines = vec![prompt("p1", "x"), tool("c1", SO_ASK, json!({})), result("c1", "No.\n\nWhat I need from the agent:\n- the test log", false)];
    assert_eq!(info_of(Level::Consult, &cfg, &turn_of(&lines), 0).state, "pending");
    lines.push(tool("c2", SO_ASK, json!({ "follow_up": "ask-1a2b3c", "question": "here is the log" })));
    assert_eq!(info_of(Level::Consult, &cfg, &turn_of(&lines), 0).state, "pending"); // sent, not answered yet
    lines.push(result("c2", "Thread ask-1a2b3c, round 2\nThat settles it.", false));
    let i = info_of(Level::Consult, &cfg, &turn_of(&lines), 0);
    assert_eq!((i.state.as_str(), i.turn), ("ok", 2));
}

#[test]
fn google_quota_from_the_addon_cache() {
    let now = 10_000_000_000u64;
    let fresh = now - 60_000;
    let q = json!({
        "agy:a": { "t": fresh, "buckets": { "pro": { "f": 0.05 }, "flash": { "f": 0.9 } } },
        "agy:b": { "t": fresh, "buckets": { "pro": { "f": 0.4 } } },
        "agy:old": { "t": 1, "buckets": { "pro": { "f": 1.0 } } },
        "other": { "t": fresh, "buckets": { "x": { "f": 1.0 } } },
    })
    .to_string();
    assert_eq!(google_quota_left(&q, now), Some(0.4)); // the best account's lowest bucket
    assert_eq!(google_quota_left("{}", now), None);
    assert_eq!(google_quota_left("nope", now), None);
}

// ---------- composed with the rest of the release (guard rules, receipts, Second Opinion threads) ----------

fn si_entries(v: &Value, event: &str) -> Vec<Value> {
    v["hooks"][event].as_array().into_iter().flatten().filter(|e| e["hooks"][0]["args"][0] == "--si-hook").cloned().collect()
}
fn guard_entries(v: &Value, event: &str) -> Vec<Value> {
    v["hooks"][event].as_array().into_iter().flatten().filter(|e| e["hooks"][0]["args"][0] == "--guard-hook").cloned().collect()
}
fn guard_rules(data: &Path, rules: Value) {
    let dir = crate::guard::guard_dir(data);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("rules.json"), json!({ "version": 1, "rules": rules }).to_string()).unwrap();
}
fn guard_config(data: &Path, receipts: bool, rules: bool) {
    let dir = crate::guard::guard_dir(data);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), json!({ "receipts": receipts, "rules": rules }).to_string()).unwrap();
}
fn read_json(p: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// A pane takes ONE `--settings` file: the files of the mode must carry the guard hooks too (they used to be replaced).
#[test]
fn the_si_settings_files_carry_both_hook_families() {
    let d = tmpdir("both");
    let (bin, si) = (d.join("bin"), d.join("si"));
    let exe = std::env::current_exe().unwrap();
    guard_rules(&d, json!([{ "id": "no-rm", "enabled": true, "action": "block", "when": { "tool": "Bash", "command": "rm -rf" }, "message": "no" }]));
    let both = |f: &Path| {
        let v = read_json(f);
        // Every hook of both families, each on its event, guard first.
        assert_eq!((guard_entries(&v, "PreToolUse").len(), si_entries(&v, "PreToolUse").len()), (1, 2), "{v}");
        assert_eq!((guard_entries(&v, "UserPromptSubmit").len(), si_entries(&v, "UserPromptSubmit").len()), (1, 1), "{v}");
        assert_eq!((guard_entries(&v, "PostToolUse").len(), si_entries(&v, "PostToolUse").len()), (1, 0), "{v}");
        assert_eq!((guard_entries(&v, "Stop").len(), si_entries(&v, "Stop").len()), (0, 1), "{v}");
        assert_eq!(v["hooks"].as_object().unwrap().len(), 4);
        assert!(guard_entries(&v, "PreToolUse")[0].get("matcher").is_none()); // the rules see every tool
        assert_eq!(guard_entries(&v, "PostToolUse")[0]["matcher"], "Agent|Task");
        assert_eq!(si_entries(&v, "PreToolUse")[0]["matcher"], PRE_TOOL_MATCHER);
        assert_eq!(si_entries(&v, "PreToolUse")[1]["matcher"], CONSULT_MATCHER);
        for ev in ["PreToolUse", "UserPromptSubmit"] {
            assert_eq!(v["hooks"][ev][0]["hooks"][0]["args"][0], "--guard-hook");
            assert_eq!(v["hooks"][ev][1]["hooks"][0]["args"][0], "--si-hook");
        }
        // Every entry is one command with a timeout: none can hang the session.
        for list in v["hooks"].as_object().unwrap().values() {
            for e in list.as_array().unwrap() {
                assert_eq!(e["hooks"].as_array().unwrap().len(), 1);
                assert_eq!(e["hooks"][0]["timeout"], 10);
            }
        }
    };
    let with = prepare_in(&bin, &si, &exe, true, false).unwrap();
    let plain = prepare_in(&bin, &si, &exe, false, false).unwrap();
    both(&with);
    both(&plain);
    assert!(read_json(&with)["statusLine"].is_object() && read_json(&plain).get("statusLine").is_none());
    // Idempotent: preparing again writes the same bytes.
    let (a, b) = (std::fs::read_to_string(&with).unwrap(), std::fs::read_to_string(&plain).unwrap());
    prepare_in(&bin, &si, &exe, true, false).unwrap();
    prepare_in(&bin, &si, &exe, false, false).unwrap();
    assert_eq!((std::fs::read_to_string(&with).unwrap(), std::fs::read_to_string(&plain).unwrap()), (a.clone(), b.clone()));

    // Receipts and rules switched off in Settings: the guard hooks leave EVERY file, ours stay.
    guard_config(&d, false, false);
    assert!(crate::guard::refresh_settings(&d).is_none());
    for f in [&with, &plain] {
        let v = read_json(f);
        assert_eq!(v["hooks"].as_object().unwrap().len(), 3, "{v}");
        for (ev, ours) in [("PreToolUse", 2), ("UserPromptSubmit", 1), ("Stop", 1)] {
            assert_eq!((guard_entries(&v, ev).len(), si_entries(&v, ev).len()), (0, ours), "{v}");
        }
    }
    assert!(read_json(&bin.join("orchestra-settings.json")).get("hooks").is_none());
    // Switched on again: back to the same bytes (same order), without preparing the mode again.
    guard_config(&d, true, true);
    assert!(crate::guard::refresh_settings(&d).is_some());
    assert_eq!((std::fs::read_to_string(&with).unwrap(), std::fs::read_to_string(&plain).unwrap()), (a, b));
    both(&with);
    // The usual file never gets our hooks; a refresh does not create the files of the mode.
    assert!(!std::fs::read_to_string(bin.join("orchestra-settings.json")).unwrap().contains("--si-hook"));
    remove_in(&bin);
    crate::guard::refresh_settings(&d);
    assert!(!with.exists() && !plain.exists());
    let _ = std::fs::remove_dir_all(&d);
}

/// Claude Code runs every hook of an event and merges their answers. Each of ours answers with its own object for its
/// own event and nothing that would silence the other one (`continue`, `suppressOutput`, a top-level decision on an
/// event the other one also answers), and each says nothing (= allow) on input it does not understand.
#[test]
fn both_hooks_answer_the_same_event_side_by_side_and_fail_open() {
    let d = tmpdir("side");
    let si = d.join("si");
    write_config(&si, &cfg_with("p-1", Level::Debate)).unwrap();
    guard_rules(&d, json!([{ "id": "no-agents", "enabled": true, "action": "block", "when": { "tool": "Agent" }, "message": "No agents today." }]));
    let tp = d.join("t.jsonl");
    std::fs::write(&tp, [prompt("p1", "x"), edit("e1", "src/vault.rs", 2)].join("\n")).unwrap();
    let input = |event: &str, extra: Value| {
        let mut v = json!({ "hook_event_name": event, "session_id": "s1", "cwd": "E:\\work\\repo", "transcript_path": tp.to_string_lossy() });
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v.to_string()
    };
    let guard = |stdin: &str| crate::guard_hook::handle(stdin, &d, &|_, _| None).map(|s| serde_json::from_str::<Value>(&s).unwrap());
    let ours = |stdin: &str| render(&hook_decision(&si, Some("p-1"), stdin).0).map(|s| serde_json::from_str::<Value>(&s).unwrap());
    let only_specific = |v: &Value, event: &str| {
        assert_eq!(v.as_object().unwrap().keys().collect::<Vec<_>>(), vec!["hookSpecificOutput"], "{v}");
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], event);
    };

    // PreToolUse of a launch: the user's rule denies AND the mode denies; two separate answers, each with its reason.
    let launch = input("PreToolUse", json!({ "tool_name": "Agent", "tool_input": { "subagent_type": "obrero", "prompt": "do it" } }));
    let (g, s) = (guard(&launch).expect("guard answers"), ours(&launch).expect("si answers"));
    only_specific(&g, "PreToolUse");
    only_specific(&s, "PreToolUse");
    assert!(g["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().starts_with(crate::guard_hook::DENY_PREFIX));
    assert!(s["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().starts_with(MARKER));
    // PreToolUse of another tool: the mode is silent, so the guard's answer is the only one.
    let bash = input("PreToolUse", json!({ "tool_name": "Bash", "tool_input": { "command": "ls" } }));
    assert!(guard(&bash).is_none() && ours(&bash).is_none());
    // UserPromptSubmit: the mode adds its line as additionalContext (the channel receipts use too: they add up).
    let up = input("UserPromptSubmit", json!({ "prompt": "hello" }));
    only_specific(&ours(&up).expect("si context"), "UserPromptSubmit");
    if let Some(g) = guard(&up) {
        only_specific(&g, "UserPromptSubmit");
    }
    // Stop is only ours, PostToolUse only the guard's: the other one says nothing.
    let stop = input("Stop", json!({ "stop_hook_active": false }));
    assert!(guard(&stop).is_none());
    let s = ours(&stop).expect("si blocks");
    assert_eq!(s.as_object().unwrap().keys().collect::<Vec<_>>(), vec!["decision", "reason"]);
    let post = input("PostToolUse", json!({ "tool_name": "Agent", "tool_input": {}, "tool_response": { "status": "completed", "agentId": "zzz" } }));
    assert!(ours(&post).is_none());
    // Fail open, both: garbage, an empty object, an unknown event, a missing data folder.
    for bad in ["", "garbage", "{}", r#"{"hook_event_name":"Nope"}"#, r#"{"hook_event_name":"PreToolUse"}"#] {
        assert!(guard(bad).is_none() && ours(bad).is_none(), "{bad}");
    }
    let nowhere = d.join("nowhere");
    assert!(crate::guard_hook::handle(&bash, &nowhere, &|_, _| None).is_none());
    assert_eq!(hook_decision(&nowhere.join("si"), Some("p-1"), &stop).0, Decision::Allow);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn context_used_tag_is_read_from_the_first_line_only() {
    assert_eq!(context_used_cold("context continue (default): session thread argon-1a2b3c, 1 new transcript blocks since the last consult [context_used=continue by=default] · thread argon-1a2b3c\nanswer"), Some(false));
    // A2: a fresh thread is not cold. Only blind is.
    assert_eq!(context_used_cold("(context continue (default): no session transcript to follow, new thread [context_used=fresh by=default] · thread argon-1a2b3c · no transcript)\n\nanswer"), Some(false));
    assert_eq!(context_used_cold("context blind (chosen by the agent) [context_used=blind by=agent]"), Some(true));
    assert_eq!(context_used_cold("context fresh (effort max: an independent answer, one member blind) [context_used=fresh+blind_one by=default] · neon blind"), Some(true));
    assert_eq!(context_used_cold("x [context_used=continue+blind_one by=default]"), Some(true));
    // No tag (a follow_up, an older bundle), a tag the advisor wrote further down, odd values: nothing is claimed.
    assert_eq!(context_used_cold("Thread argon-1a2b3c, round 2\nanswer"), None);
    assert_eq!(context_used_cold("answer\n[context_used=blind by=agent]"), None);
    assert_eq!(context_used_cold("[context_used=blind by=advisor]"), None);
    assert_eq!(context_used_cold("[context_used=cold by=default]"), None);
    assert_eq!(context_used_cold("[context_used=blind by=agent"), None);
    assert_eq!(context_used_cold(""), None);
}

/// Level max wants one advisor asked BLIND (A2). Second Opinion may pick that on its own (effort max asks one member of
/// the panel blind): it counts, and only the answer says it. A fresh thread is not blind.
#[test]
fn a_blind_consult_picked_by_default_counts_for_max() {
    const ALL: &str = " families=2 answered=2 failed=0 cross=1 truncated=0";
    let panel_result = |tag: &str, counts: &str| format!("(context fresh (effort max: an independent answer, one member blind) [context_used={tag} by=default]{counts} · neon blind)\n\n## argon\nfine");
    let lines = |tag: &str, counts: &str, failed: bool| {
        vec![
            prompt("p1", "x"),
            edit("e1", "src/vault.rs", 2),
            // No `context` argument at all.
            tool("c1", SO_PANEL, json!({ "question": "review", "rounds": 1 })),
            result("c1", &panel_result(tag, counts), failed),
            tool("c2", SO_PANEL, json!({ "follow_up": "argon-1a2b3c", "question": "my answers" })),
            result("c2", &format!("(Thread argon-1a2b3c, round 2 [context_used=continue by=default]{ALL})\nok"), false),
        ]
    };
    let cfg = cfg_with("p-1", Level::Max);
    let t = turn_of(&lines("fresh+blind_one", ALL, false));
    assert!(t.consults[0].is_cold() && !t.consults[1].is_cold());
    assert_eq!(standing(Level::Max, &t, &cfg).unmet, None);
    assert_eq!(decide(&stop(false), Level::Max, &cfg, &t), Decision::Allow);
    // A fresh thread, or the session's own thread: not blind, the hook still asks.
    for tag in ["fresh", "continue"] {
        let t = turn_of(&lines(tag, ALL, false));
        assert!(!t.consults[0].is_cold(), "{tag}");
        assert_eq!(standing(Level::Max, &t, &cfg).unmet, Some(Unmet::Cold), "{tag}");
        assert!(matches!(decide(&stop(false), Level::Max, &cfg, &t), Decision::Block(_)), "{tag}");
    }
    // One member was asked blind, but a member failed (or the answer does not say): the blind one may be the one that
    // did not answer.
    assert!(!turn_of(&lines("fresh+blind_one", " families=1 answered=1 failed=1 cross=0 truncated=0", false)).consults[0].is_cold());
    assert!(!turn_of(&lines("fresh+blind_one", "", false)).consults[0].is_cold());
    // A failed call proves nothing, whatever its text says.
    assert!(!turn_of(&lines("blind", ALL, true)).consults[0].is_cold());
    // The tag in the advisor's own text (not the first line) proves nothing either.
    let mut l = lines("continue", ALL, false);
    l[3] = result("c1", "context continue (default) [context_used=continue by=default]\n## argon\n[context_used=blind by=agent]", false);
    assert!(!turn_of(&l).consults[0].is_cold());
    // The explicit argument counts when the answer has no tag (an older Second Opinion), never before there is an answer.
    let asked = [prompt("p1", "x"), tool("c1", SO_ASK, json!({ "question": "q", "context": "blind" }))];
    assert!(!turn_of(&asked).consults[0].is_cold());
    let mut answered = asked.to_vec();
    answered.push(result("c1", "Looks right.", false));
    assert!(turn_of(&answered).consults[0].is_cold());
    // …and what the answer says wins over what was asked for.
    answered[2] = result("c1", "(context fresh [context_used=fresh by=default] · thread t)\nok", false);
    assert!(!turn_of(&answered).consults[0].is_cold());
    // Results in another order than the calls: each tag lands on its own call.
    let t = turn_of(&[
        prompt("p1", "x"),
        tool("c1", SO_ASK, json!({ "question": "q" })),
        tool("c2", SO_ASK, json!({ "question": "q", "model": "neon" })),
        result("c2", "context blind (default) [context_used=blind by=default]\nok", false),
        result("c1", "context continue (default) [context_used=continue by=default]\nok", false),
    ]);
    assert_eq!((t.consults[0].is_cold(), t.consults[1].is_cold()), (false, true));
    assert_eq!((t.consults[0].picked, t.consults[1].picked), (false, true));
}

/// The counters are Second Opinion's own words only where it writes them: right after the tag, on the first line.
#[test]
fn counters_are_read_right_after_the_tag_only() {
    let counts = |s: &str| answer_head(s).1;
    let c = counts("(context continue [context_used=continue by=default] families=2 answered=3 failed=1 cross=1 truncated=0 · thread t)\nx").unwrap();
    assert_eq!((c.families, c.answered, c.failed, c.cross, c.truncated), (2, 3, 1, 1, 0));
    // The run may end the line or close the parenthesis; `cross` and `truncated` may be missing, the other three may not.
    assert_eq!(counts("[context_used=blind by=agent] families=1 answered=1 failed=0").map(|c| c.families), Some(1));
    assert_eq!(counts("(x [context_used=blind by=agent] families=1 answered=1 failed=0)\nbody").map(|c| c.answered), Some(1));
    assert_eq!(counts("[context_used=blind by=agent] families=2 answered=2"), None);
    // Anywhere else they are somebody's text: before the tag, after other words, on another line, glued to the tag…
    for odd in [
        "families=2 answered=2 failed=0 [context_used=continue by=default]",
        "[context_used=continue by=default] · thread t families=2 answered=2 failed=0",
        "[context_used=continue by=default]\n families=2 answered=2 failed=0",
        "[context_used=continue by=default]families=2 answered=2 failed=0",
        "[context_used=continue by=default]  families=2 answered=2 failed=0",
        "[context_used=continue by=default] families=two answered=2 failed=0",
        "[context_used=continue by=default] families=-2 answered=2 failed=0",
        "[context_used=continue by=default] families=2 answered=2 failed=",
        "[context_used=continue by=default] families=2 advisors=9 answered=2 failed=0",
        "[context_used=continue by=default] families=99999999999 answered=2 failed=0",
        "families=2 answered=2 failed=0",
    ] {
        assert_eq!(counts(odd), None, "{odd}");
    }
    // A tag without counters (an older Second Opinion): the context is known, the families are not.
    assert_eq!(answer_head("(context blind [context_used=blind by=agent] · thread t)"), (Some(ContextUsed { mode: ContextMode::Blind, blind_one: false }), None));
    // A second tag further along the line changes nothing: the first one is Second Opinion's.
    let (ctx, c) = answer_head("[context_used=continue by=default] families=1 answered=1 failed=0 … [context_used=blind by=agent] families=2 answered=2 failed=0");
    assert_eq!((ctx.map(|c| c.mode), c.map(|c| c.families)), (Some(ContextMode::Continue), Some(1)));
}

/// What a subagent receipt says about code edits is read only where the receipt itself states it (the start of its
/// own lines), never from the commands and file names it quotes.
#[test]
fn receipt_verdicts() {
    let v = |lines: &[&str]| receipt_verdict(&format!("a1b2 - facts computed from its transcript by code, not by a model]\n{}", lines.join("\n")));
    assert_eq!(v(&["- finished; 4 tool calls, 12 s", "- no test or build command recognised"]), Verdict::Clean);
    assert_eq!(v(&["- finished; 9 tool calls, 40 s", "- WARNING: no test or build command recognised, and 2 code file(s) were edited"]), Verdict::Edited);
    assert_eq!(v(&["- tests/builds: 1 run(s): `cargo test`. Last: passed", "- WARNING dirty-after-test: 1 code file(s) edited after the last passing run: src/a.rs"]), Verdict::Edited);
    assert_eq!(v(&["- UNVALIDATED risky-edits: 2 file(s) under sensitive paths were edited and no test ran after: src/net/a.rs"]), Verdict::Risky);
    assert_eq!(v(&["- UNVALIDATED risky-edits"]), Verdict::Risky);
    assert_eq!(v(&["- UNVALIDATED risky-edits: 0 file(s)", "- no test or build command recognised"]), Verdict::Clean);
    // Tests ran and the receipt does not say whether code was edited: unknown (the caller takes that as a change).
    assert_eq!(v(&["- finished; 9 tool calls, 40 s", "- tests/builds: 2 run(s): `npm test`. Last: passed"]), Verdict::Unknown);
    assert_eq!(v(&[]), Verdict::Unknown);
    // A stated count of 0 is clean. Counts inside a quoted command, or on lines that are not the receipt's own, are not read.
    assert_eq!(v(&["- tests/builds: 1 run(s): `npm test`. Last: passed", "- edits: 0 code file(s)"]), Verdict::Clean);
    assert_eq!(v(&["- tests/builds: 1 run(s): `echo edits: 0 code file(s)`. Last: passed"]), Verdict::Unknown);
    assert_eq!(v(&["- tests/builds: 1 run(s): `echo`. Last: passed", "  - edits: 0 code file(s)", "edits: 0 code file(s)"]), Verdict::Unknown);
    // The larger count wins when the receipt states several.
    assert_eq!(v(&["- edits: 0 code file(s)", "- WARNING dirty-after-test: 3 code file(s) edited after the last passing run: a.rs"]), Verdict::Edited);
}

/// What Claude Code itself says a subagent used (the `toolUseResult` of the Agent call).
#[test]
fn subagent_tool_stats() {
    let v = |r: Value| stats_verdict(&r);
    assert_eq!(v(json!({ "status": "completed", "toolsUsed": ["Read", "Grep"], "toolStats": { "readCount": 3, "searchCount": 1, "bashCount": 0, "editFileCount": 0, "otherToolCount": 0 } })), Verdict::Clean);
    assert_eq!(v(json!({ "toolsUsed": [] })), Verdict::Clean);
    assert_eq!(v(json!({ "toolsUsed": ["Read", "Edit"] })), Verdict::Edited);
    assert_eq!(v(json!({ "toolsUsed": ["Read"], "toolStats": { "editFileCount": 2 } })), Verdict::Edited);
    // A shell, or a tool this code does not know, may have written anything.
    assert_eq!(v(json!({ "toolsUsed": ["Read", "Bash"] })), Verdict::Unknown);
    assert_eq!(v(json!({ "toolsUsed": ["Read"], "toolStats": { "bashCount": 1 } })), Verdict::Unknown);
    assert_eq!(v(json!({ "toolsUsed": ["Read", "mcp__files__write"] })), Verdict::Unknown);
    assert_eq!(v(json!({ "toolsUsed": ["Read", 7] })), Verdict::Unknown);
    // No list of tools: only stats that say outright that nothing but reads happened.
    assert_eq!(v(json!({ "toolStats": { "readCount": 2, "editFileCount": 0, "bashCount": 0, "otherToolCount": 0 } })), Verdict::Clean);
    assert_eq!(v(json!({ "toolStats": { "readCount": 2, "editFileCount": 0, "bashCount": 0 } })), Verdict::Unknown);
    for odd in [json!(null), json!("done"), json!([1]), json!({}), json!({ "status": "completed" })] {
        assert_eq!(v(odd.clone()), Verdict::Unknown, "{odd}");
    }
}

#[test]
fn notes_are_not_code() {
    for p in ["notes.txt", "docs/README.md", "E:\\w\\_estado.md", "_state_run.json", "estado.json", "state.yaml", "a/b/CHANGELOG.rst", "run.log"] {
        assert!(is_note(p), "{p}");
    }
    for p in ["src/a.rs", "state_machine.rs", "estado_juego.gd", "Makefile", ".env", "a.txt/b.rs", "notes.txt.rs", ""] {
        assert!(!is_note(p), "{p}");
    }
}

/// `<si>/unvalidated/<pane>.json`: what the indicator shows "unvalidated" from.
#[test]
fn unvalidated_marks_round_trip_and_drop_what_is_odd() {
    let d = tmpdir("marks");
    let si = d.join("si");
    assert_eq!(read_mark(&si, "p-1"), None);
    let m = Mark { t: 1_700_000_000, session: "00000000-0000-4000-8000-0000000000aa".into(), event: "Stop".into(), level: "debate".into(), reason: "path".into(), detail: "src/net/sock.rs".into(), unmet: "stale".into() };
    write_mark(&si, "p-1", &m);
    assert_eq!(read_mark(&si, "p-1"), Some(m.clone()));
    // A pane id that is a path writes and reads nothing.
    write_mark(&si, "../p-9", &m);
    assert!(!si.join("p-9.json").exists() && read_mark(&si, "../p-1").is_none());
    // What is odd in the file is dropped, not shown: unknown codes, control characters, a session that is not an id.
    let odd = json!({ "t": 5, "session": "../x", "event": "Boo", "level": "ultra", "reason": "<b>", "detail": "a\u{1b}[31mb\nc", "unmet": 7 });
    std::fs::write(si.join("unvalidated").join("p-2.json"), odd.to_string()).unwrap();
    assert_eq!(read_mark(&si, "p-2"), Some(Mark { t: 5, detail: "a[31mbc".into(), ..Default::default() }));
    for junk in ["", "{", "[]", r#"{"t":"soon"}"#] {
        std::fs::write(si.join("unvalidated").join("p-3.json"), junk).unwrap();
        assert_eq!(read_mark(&si, "p-3"), None, "{junk}");
    }
    // Saving the config drops the marks of panes that left the mode; the others stay.
    let cfg = cfg_with("p-1", Level::Debate);
    sync_in(&si, &cfg).unwrap();
    assert!(read_mark(&si, "p-1").is_some() && read_mark(&si, "p-2").is_none() && !si.join("unvalidated").join("p-3.json").exists());
    assert_eq!(read_config(&si), cfg);
    sync_in(&si, &Config::default()).unwrap();
    assert!(read_mark(&si, "p-1").is_none());
    clear_mark(&si, "p-1"); // nothing there: no error
    let _ = std::fs::remove_dir_all(&d);
}

/// One family is all Second Opinion had: the level is met (A4), and the hook log says with what.
#[test]
fn the_hook_log_says_when_one_family_was_all_there_was() {
    const ONE: &str = "(context continue (default) [context_used=continue by=default] families=1 answered=2 failed=0 cross=1 truncated=0 · thread panel-1)\n\nFine.";
    let d = tmpdir("onefam");
    let si = d.join("si");
    write_config(&si, &cfg_with("p-1", Level::Debate)).unwrap();
    let tp = d.join("t.jsonl");
    let stop_at = |models: Value| {
        let mut input = json!({ "question": "review", "rounds": 1 });
        if !models.is_null() {
            input["models"] = models;
        }
        let lines = [prompt("p1", "x"), edit("e1", "src/vault.rs", 2), result("e1", "ok", false), tool("c1", SO_PANEL, input), result("c1", ONE, false)];
        std::fs::write(&tp, lines.join("\n")).unwrap();
        let out = hook_decide(&json!({ "hook_event_name": "Stop", "stop_hook_active": false, "transcript_path": tp.to_string_lossy(), "orchestra_pane": "p-1" }), &si);
        let log = std::fs::read_to_string(si.join("hook.log")).unwrap();
        (out, serde_json::from_str::<Value>(log.lines().last().unwrap()).unwrap())
    };
    // Second Opinion chose the panel and one family is what answered: allowed, and said.
    let (out, log) = stop_at(Value::Null);
    assert_eq!(out, None);
    assert_eq!((log["decision"].as_str(), log["oneFamily"].as_bool(), log.get("unvalidated")), (Some("allow"), Some(true), None), "{log}");
    // The agent chose two models of one family itself: that is not "all there is".
    let (out, log) = stop_at(json!(["argon", "neon"]));
    assert!(out.is_some_and(|o| o["decision"] == "block" && o["reason"].as_str().unwrap().contains("families")));
    assert_eq!((log["decision"].as_str(), log.get("oneFamily")), (Some("block"), None), "{log}");
    let _ = std::fs::remove_dir_all(&d);
}

/// Claude Code writes what a Stop hook said twice: as a meta user line and as an attachment. Either one shows whose
/// hook held the agent (ours holds once per turn; somebody else's does not use up ours).
#[test]
fn a_stop_hook_that_held_the_agent_is_seen_in_the_attachment_too() {
    let held = |text: &str, event: &str| json!({ "type": "attachment", "attachment": { "type": "hook_blocking_error", "hookName": event, "hookEvent": event, "blockingError": { "blockingError": text, "command": "x" } } }).to_string();
    let ours = turn_of(&[prompt("p1", "x"), held(&format!("{MARKER} consult first"), "Stop")]);
    assert!(ours.stop_blocked && !ours.foreign_stop);
    let theirs = turn_of(&[prompt("p1", "x"), held("run the tests first", "Stop")]);
    assert!(!theirs.stop_blocked && theirs.foreign_stop);
    // Another event, or no text: nothing is claimed.
    for l in [held("run the tests first", "PreToolUse"), held("", "Stop"), held("  ", "Stop")] {
        let t = turn_of(&[prompt("p1", "x"), l]);
        assert!(!t.stop_blocked && !t.foreign_stop);
    }
    // A new prompt is a new turn: what was held before does not count against it.
    let next = turn_of(&[prompt("p1", "x"), held(&format!("{MARKER} consult first"), "Stop"), prompt("p2", "y")]);
    assert!(!next.stop_blocked);
}

/// Every code the indicator can get has a text in both languages (the UI shows nothing for a code it does not know),
/// and the lists a mark file is checked against are the codes the hook really writes.
#[test]
fn every_code_the_indicator_gets_has_a_text_in_both_languages() {
    let reasons = [Reason::Path(String::new()), Reason::Subagent(1), Reason::Diff { lines: 1, files: 1 }, Reason::Failures(String::new()), Reason::Agents(1), Reason::Long(1), Reason::Edits(1)];
    let unmet = [Unmet::NoConsult, Unmet::Failed, Unmet::Stale, Unmet::Families, Unmet::Counts, Unmet::Cold, Unmet::FollowUp];
    assert_eq!(reasons.iter().map(Reason::code).collect::<Vec<_>>(), REASON_CODES);
    assert_eq!(unmet.iter().map(|u| u.code()).collect::<Vec<_>>(), UNMET_CODES);
    for (lang, text) in [("en", include_str!("../../src/lib/locales/en/simode.ts")), ("es", include_str!("../../src/lib/locales/es/simode.ts"))] {
        let has = |key: String| assert!(text.contains(&format!("'{key}':")), "{lang}: no text for {key}");
        REASON_CODES.iter().for_each(|c| has(format!("simode.reason.{c}")));
        UNMET_CODES.iter().for_each(|c| has(format!("simode.unmet.{c}")));
        // "idle" is the one state that shows nothing.
        ["due", "blocked", "pending", "ok", "unvalidated"].iter().for_each(|s| has(format!("simode.state.{s}")));
    }
}

/// The advisor's calls reach the hook (the snapshot of the work tree a consult is checked against): Claude Code reads
/// this matcher as a JavaScript regular expression; it must take exactly the names `consult_of` takes.
#[test]
fn the_consult_matcher_takes_the_advisor_calls_only() {
    let re = regex::Regex::new(CONSULT_MATCHER).unwrap();
    for name in ["mcp__second-opinion__ask", "mcp__second-opinion__ask_panel", "mcp__plugin_x_second-opinion__ask", "mcp__second_opinion__ask_panel"] {
        assert!(re.is_match(name) && consult_of(name, &json!({})).is_some(), "{name}");
    }
    for name in ["mcp__second-opinion__list_models", "mcp__second-opinion__ask_panelx", "xmcp__second-opinion__ask", "mcp__other__ask", "TodoWrite", "Agent"] {
        assert!(!re.is_match(name) && consult_of(name, &json!({})).is_none(), "{name}");
    }
}
