//! The mode cannot be met as a formality. Black-box tests (transcript in, hook answer and indicator out): they only
//! use the hook's entry points, so they also run against the code before the change, where they fail.
//!
//! Transcript lines have the shape Claude Code 2.1.339 writes (see `fixtures/si_live_run.jsonl`, a real run).

use super::*;
use serde_json::json;

const ASK: &str = "mcp__second-opinion__ask";
const PANEL: &str = "mcp__second-opinion__ask_panel";
const PANE: &str = "p-1";
const SESSION: &str = "00000000-0000-4000-8000-0000000000aa";
/// What Second Opinion states after the context tag: two families answered.
const TWO: &str = " families=2 answered=2 failed=0 cross=0 truncated=0";
const ONE: &str = " families=1 answered=1 failed=0 cross=0 truncated=0";

/// First line of a Second Opinion answer: the context tag and, right after it, the counters.
fn answer(tag: &str, counts: &str) -> String {
    format!("(context note [context_used={tag}]{counts} · thread t-1 · folder C:/work/repo)\n\n## advisor (model) — 6.2 s\n\nLooks right.")
}
/// An answer of a Second Opinion from before the counters (and before the tag).
fn old_answer() -> String {
    "thread t-1\n\n## advisor\n\nLooks right.".to_string()
}

/// A transcript under construction. Lines are dated in 2020 unless `later()` was called (then 2099): the hook's own
/// clock is the real one, so "after the hook yielded" needs a date in the future.
struct Tx {
    lines: Vec<String>,
    prompt: String,
    sec: u32,
    year: u32,
    msg: u32,
}

impl Tx {
    fn new() -> Tx {
        let mut t = Tx { lines: Vec::new(), prompt: String::new(), sec: 0, year: 2020, msg: 0 };
        t.prompt("p1", "do the work");
        t
    }
    fn ts(&mut self) -> String {
        self.sec += 1;
        format!("{}-01-01T10:{:02}:{:02}.000Z", self.year, self.sec / 60, self.sec % 60)
    }
    fn later(&mut self) -> &mut Tx {
        self.year = 2099;
        self
    }
    fn prompt(&mut self, id: &str, text: &str) -> &mut Tx {
        self.prompt = id.to_string();
        let ts = self.ts();
        self.lines.push(json!({ "type": "user", "isSidechain": false, "promptId": id, "timestamp": ts, "sessionId": SESSION, "message": { "role": "user", "content": text } }).to_string());
        self
    }
    /// ONE assistant message with these tool calls: a line per call, all with the same message id (parallel calls).
    fn calls(&mut self, items: &[(&str, &str, Value)]) -> &mut Tx {
        self.msg += 1;
        for (id, name, input) in items {
            let ts = self.ts();
            self.lines.push(
                json!({ "type": "assistant", "isSidechain": false, "timestamp": ts, "sessionId": SESSION,
                    "message": { "id": format!("msg_{}", self.msg), "role": "assistant", "stop_reason": "tool_use",
                        "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } })
                .to_string(),
            );
        }
        self
    }
    fn call(&mut self, id: &str, name: &str, input: Value) -> &mut Tx {
        self.calls(&[(id, name, input)])
    }
    fn say(&mut self, text: &str) -> &mut Tx {
        self.msg += 1;
        let ts = self.ts();
        self.lines.push(
            json!({ "type": "assistant", "isSidechain": false, "timestamp": ts, "sessionId": SESSION,
                "message": { "id": format!("msg_{}", self.msg), "role": "assistant", "stop_reason": "end_turn", "content": [{ "type": "text", "text": text }] } })
            .to_string(),
        );
        self
    }
    fn result_line(&mut self, id: &str, text: &str, error: bool, extra: Value) -> &mut Tx {
        let ts = self.ts();
        let mut item = json!({ "type": "tool_result", "tool_use_id": id, "content": [{ "type": "text", "text": text }] });
        if error {
            item["is_error"] = json!(true);
        }
        let mut line = json!({ "type": "user", "isSidechain": false, "promptId": self.prompt, "timestamp": ts, "sessionId": SESSION, "message": { "role": "user", "content": [item] } });
        if !extra.is_null() {
            line["toolUseResult"] = extra;
        }
        self.lines.push(line.to_string());
        self
    }
    fn ok(&mut self, id: &str, text: &str) -> &mut Tx {
        self.result_line(id, text, false, Value::Null)
    }
    fn err(&mut self, id: &str, text: &str) -> &mut Tx {
        self.result_line(id, text, true, Value::Null)
    }
    /// An Edit that worked.
    fn edit(&mut self, id: &str, path: &str) -> &mut Tx {
        self.call(id, "Edit", json!({ "file_path": path, "old_string": "a", "new_string": "b" })).ok(id, "The file has been updated.")
    }
    /// A consult that answered with this first line.
    fn consult(&mut self, id: &str, name: &str, input: Value, text: &str) -> &mut Tx {
        self.call(id, name, input).ok(id, text)
    }
    /// Our Stop hook's feedback, as Claude Code writes it into the transcript after a block.
    fn feedback(&mut self, text: &str) -> &mut Tx {
        let ts = self.ts();
        self.lines.push(
            json!({ "type": "user", "isSidechain": false, "promptId": self.prompt, "isMeta": true, "rowSource": "hook", "hookText": true, "timestamp": ts, "sessionId": SESSION,
                "message": { "role": "user", "content": format!("Stop hook feedback:\n{text}") } })
            .to_string(),
        );
        self
    }
    /// A foreground subagent that came back: the result of the Agent call, with what Claude Code says it used.
    fn agent_back(&mut self, id: &str, agent: &str, tools: &[&str], edits: u32) -> &mut Tx {
        let stats = json!({ "status": "completed", "agentId": agent, "agentType": "general-purpose", "toolsUsed": tools,
            "toolStats": { "readCount": 1, "searchCount": 0, "bashCount": tools.iter().filter(|t| **t == "Bash").count(), "editFileCount": edits, "linesAdded": 7, "linesRemoved": 3, "otherToolCount": 0 } });
        self.result_line(id, &format!("Done.\nagentId: {agent} (use SendMessage to continue this agent)"), false, stats)
    }
    /// What a hook added to the context (the subagent receipts arrive like this).
    fn hook_context(&mut self, event: &str, text: &str) -> &mut Tx {
        let ts = self.ts();
        self.lines.push(
            json!({ "type": "attachment", "isSidechain": false, "timestamp": ts, "sessionId": SESSION,
                "attachment": { "type": "hook_additional_context", "content": [text], "hookName": event, "toolUseID": "hook-1", "hookEvent": event } })
            .to_string(),
        );
        self
    }
    fn turn(&self) -> Turn {
        let mut t = Turn::default();
        t.feed_text(&self.lines.join("\n"));
        t
    }
    fn write(&self, dir: &Path) -> PathBuf {
        let p = dir.join("transcript.jsonl");
        std::fs::write(&p, self.lines.join("\n") + "\n").unwrap();
        p
    }
}

fn receipt(agent: &str, lines: &[&str]) -> String {
    format!("[Orchestra receipt for subagent {agent} - facts computed from its transcript by code, not by a model]\n{}", lines.join("\n"))
}

fn cfg(level: Level) -> Config {
    let mut c = Config::default();
    c.panes.insert(PANE.into(), level);
    c
}
fn stop_input(active: bool) -> Value {
    json!({ "hook_event_name": "Stop", "stop_hook_active": active })
}
fn launch_input() -> Value {
    json!({ "hook_event_name": "PreToolUse", "tool_name": "Agent", "tool_input": { "subagent_type": "general-purpose", "prompt": "do it" } })
}
fn at_stop(level: Level, tx: &Tx) -> Decision {
    decide(&stop_input(false), level, &cfg(level), &tx.turn())
}
fn at_launch(level: Level, tx: &Tx) -> Decision {
    decide(&launch_input(), level, &cfg(level), &tx.turn())
}
/// The hook holds the turn (Stop) or refuses the call (PreToolUse).
fn holds(d: &Decision) -> bool {
    matches!(d, Decision::Block(_) | Decision::Deny(_))
}
/// The hook says nothing: the turn ends, the call runs.
fn passes(d: &Decision) -> bool {
    render(d).is_none()
}
fn reason_text(d: &Decision) -> String {
    match d {
        Decision::Block(t) | Decision::Deny(t) => t.clone(),
        other => panic!("expected the hook to hold, got {other:?}"),
    }
}
/// The indicator of the turn, as the UI gets it.
fn shown(level: Level, tx: &Tx) -> Value {
    serde_json::to_value(info_of(level, &cfg(level), &tx.turn(), 0)).unwrap()
}

fn tmp(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orchestra-si-formality-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(d.join("si")).unwrap();
    d
}
/// A data folder with the pane at this level.
fn base_with(tag: &str, level: Level) -> PathBuf {
    let base = tmp(tag);
    write_config(&base.join("si"), &cfg(level)).unwrap();
    base
}
/// One hook call as Claude Code makes it (the pane travels in the input, as an adapter may pass it).
fn hook(base: &Path, event: Value, tx: &Tx) -> Option<Value> {
    let mut input = event;
    input["session_id"] = json!(SESSION);
    input["transcript_path"] = json!(tx.write(base).to_string_lossy());
    input["orchestra_pane"] = json!(PANE);
    hook_decide(&input, &base.join("si"))
}
fn log_lines(base: &Path) -> Vec<Value> {
    std::fs::read_to_string(base.join("si").join("hook.log")).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}
fn last_log(base: &Path) -> Value {
    log_lines(base).pop().expect("a line in the hook log")
}
/// What the agent scan shows for the pane.
fn scanned(base: &Path, tx: &Tx) -> Value {
    serde_json::to_value(pane_info(base, PANE, Some(SESSION), &tx.turn()).expect("pane in the mode")).unwrap()
}

// ---------- A1: a consult that failed is not a consult ----------

#[test]
fn a1_a_failed_consult_does_not_count() {
    // Error result (the advisor was down, the call was refused…).
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").call("c1", ASK, json!({ "question": "ok?" })).err("c1", "Second Opinion: every model failed (quota).");
    assert!(holds(&at_stop(Level::Consult, &tx)), "an error result is not a consult");
    let ui = shown(Level::Consult, &tx);
    assert_eq!((ui["state"].as_str(), ui["turn"].as_u64()), (Some("due"), Some(0)), "{ui}");
    assert_eq!(ui["unmet"], "failed", "{ui}");
    assert!(reason_text(&at_stop(Level::Consult, &tx)).contains("does not count"));

    // No error flag, but the answer itself says nobody answered.
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").consult("c1", ASK, json!({ "question": "ok?" }), &answer("blind by=agent", " families=0 answered=0 failed=1 cross=0 truncated=0"));
    assert!(holds(&at_stop(Level::Consult, &tx)), "answered=0 is not a consult");

    // The call is still running (no result yet): nothing to show for it.
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").call("c1", ASK, json!({ "question": "ok?" }));
    assert!(holds(&at_stop(Level::Consult, &tx)), "a consult without an answer is not a consult");

    // The retry answers: now it counts, once.
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").call("c1", ASK, json!({ "question": "ok?" })).err("c1", "failed").consult("c2", ASK, json!({ "question": "ok?" }), &answer("blind by=agent", ONE));
    assert!(passes(&at_stop(Level::Consult, &tx)));
    let ui = shown(Level::Consult, &tx);
    assert_eq!((ui["state"].as_str(), ui["turn"].as_u64()), (Some("ok"), Some(1)), "{ui}");
}

#[test]
fn a1_a_failed_consult_does_not_open_a_launch() {
    let mut tx = Tx::new();
    tx.call("c1", ASK, json!({ "question": "plan ok?" })).err("c1", "failed");
    assert!(holds(&at_launch(Level::Consult, &tx)), "a failed consult of the plan is not a consulted plan");
    // Asked in the same message as the launch: the answer is not back when the launch is checked.
    let mut tx = Tx::new();
    tx.call("c1", ASK, json!({ "question": "plan ok?" }));
    assert!(holds(&at_launch(Level::Consult, &tx)));
    tx.ok("c1", &answer("continue by=agent", ONE));
    assert!(passes(&at_launch(Level::Consult, &tx)));
}

// ---------- A2: cold = blind ----------

/// A turn that meets `max` but for how the first panel was asked: sensitive edit, panel (two families), follow-up.
fn max_turn(panel_args: Value, panel_tag: &str, counts: &str) -> Tx {
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs")
        .consult("c1", PANEL, panel_args, &answer(panel_tag, counts))
        .consult("c2", PANEL, json!({ "follow_up": "t-1", "question": "here is the evidence" }), &answer("continue by=agent", TWO));
    tx
}

#[test]
fn a2_cold_means_blind() {
    // Blind, said by the answer: chosen by the agent or picked by Second Opinion on its own.
    assert!(passes(&at_stop(Level::Max, &max_turn(json!({ "question": "q", "context": "blind" }), "blind by=agent", TWO))));
    assert!(passes(&at_stop(Level::Max, &max_turn(json!({ "question": "q" }), "blind by=default", TWO))));
    // One member of the panel was blind and every member answered.
    assert!(passes(&at_stop(Level::Max, &max_turn(json!({ "question": "q" }), "continue+blind_one by=default", TWO))));

    // Not cold: a fresh thread still gets the agent's own account of things.
    for (args, tag) in [
        (json!({ "question": "q", "context": "fresh" }), "fresh by=agent"),
        (json!({ "question": "q" }), "fresh by=default"),
        (json!({ "question": "q", "include_session": false }), "fresh by=agent"),
        (json!({ "question": "q" }), "continue by=default"),
        // Asked blind, but the answer says the session thread was used: the answer is what happened.
        (json!({ "question": "q", "context": "blind" }), "continue by=agent"),
    ] {
        let tx = max_turn(args.clone(), tag, TWO);
        let d = at_stop(Level::Max, &tx);
        assert!(holds(&d), "{args} / {tag} must not count as cold: {d:?}");
        assert_eq!(shown(Level::Max, &tx)["unmet"], "cold", "{args} / {tag}");
    }
    // One member was blind but a member failed: the blind one may be the one that did not answer.
    assert!(holds(&at_stop(Level::Max, &max_turn(json!({ "question": "q" }), "continue+blind_one by=default", " families=2 answered=2 failed=1 cross=0 truncated=0"))));
}

#[test]
fn a2_blind_asked_explicitly_counts_when_the_answer_has_no_tag() {
    // An older Second Opinion (no tag): the explicit argument is what there is.
    let turn_with = |first: Value| {
        let mut tx = Tx::new();
        tx.edit("e1", "src/net/proto.rs")
            .consult("c0", ASK, first, &old_answer())
            .consult("c1", PANEL, json!({ "question": "q" }), &answer("continue by=default", TWO))
            .consult("c2", PANEL, json!({ "follow_up": "t-1", "question": "evidence" }), &answer("continue by=agent", TWO));
        tx
    };
    assert!(passes(&at_stop(Level::Max, &turn_with(json!({ "question": "q", "context": "blind" })))));
    assert!(holds(&at_stop(Level::Max, &turn_with(json!({ "question": "q", "context": "fresh" })))));
    assert!(holds(&at_stop(Level::Max, &turn_with(json!({ "question": "q", "include_session": false })))));
    // A follow-up continues a thread: never cold, whatever it asks for.
    assert!(holds(&at_stop(Level::Max, &turn_with(json!({ "question": "q", "context": "blind", "follow_up": "t-0" })))));
}

// ---------- A3: the consult comes after the last code edit ----------

#[test]
fn a3_a_consult_before_the_last_code_edit_does_not_count() {
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").consult("c1", ASK, json!({ "question": "ok?" }), &answer("blind by=agent", ONE));
    assert!(passes(&at_stop(Level::Consult, &tx)), "consulted after the edit");
    tx.edit("e2", "src/net/proto.rs");
    let d = at_stop(Level::Consult, &tx);
    assert!(holds(&d), "an edit after the consult invalidates it: {d:?}");
    assert!(reason_text(&d).contains("before your last code change"), "{}", reason_text(&d));
    let ui = shown(Level::Consult, &tx);
    assert_eq!((ui["state"].as_str(), ui["unmet"].as_str()), (Some("due"), Some("stale")), "{ui}");
    // The agent was held and asked again (a follow-up is enough): done.
    tx.feedback(&reason_text(&d)).consult("c2", ASK, json!({ "follow_up": "t-1", "question": "and now?" }), &answer("continue by=agent", ONE));
    assert!(passes(&at_stop(Level::Consult, &tx)));
    assert_eq!(shown(Level::Consult, &tx)["state"], "ok");
}

#[test]
fn a3_what_is_not_a_code_edit_does_not_invalidate() {
    let consulted = || {
        let mut tx = Tx::new();
        tx.edit("e1", "src/net/proto.rs").consult("c1", ASK, json!({ "question": "ok?" }), &answer("blind by=agent", ONE));
        tx
    };
    // Notes and state files written after the consult.
    for note in ["E:/work/_estado.md", "docs/notes.txt", "state.json", "C:/Users/user/.claude/plans/plan.md"] {
        let mut tx = consulted();
        tx.call("w1", "Write", json!({ "file_path": note, "content": "done" })).ok("w1", "File created.");
        assert!(passes(&at_stop(Level::Consult, &tx)), "{note} is not code");
    }
    // …unless the note lives under a sensitive path.
    let mut tx = consulted();
    tx.call("w1", "Write", json!({ "file_path": "src/net/README.md", "content": "new protocol" })).ok("w1", "File created.");
    assert!(holds(&at_stop(Level::Consult, &tx)), "a sensitive path is a change whatever its extension");
    // An edit that failed (or was refused by a rule) changed nothing.
    let mut tx = consulted();
    tx.call("e2", "Edit", json!({ "file_path": "src/net/proto.rs", "old_string": "zz", "new_string": "b" })).err("e2", "String to replace not found in file.");
    assert!(passes(&at_stop(Level::Consult, &tx)), "a failed edit is not an edit");
    // Reads and shell commands that write nothing.
    let mut tx = consulted();
    tx.call("r1", "Read", json!({ "file_path": "src/net/proto.rs" })).ok("r1", "…").call("b1", "Bash", json!({ "command": "cargo test 2>&1 | tail -5" })).ok("b1", "test result: ok");
    assert!(passes(&at_stop(Level::Consult, &tx)));
}

#[test]
fn a3_an_edit_in_the_same_message_as_the_consult_is_not_before_it() {
    // Edit and consult sent together: the advisor may have read the file before the edit landed.
    let mut tx = Tx::new();
    tx.calls(&[("e1", "Edit", json!({ "file_path": "src/net/proto.rs", "old_string": "a", "new_string": "b" })), ("c1", ASK, json!({ "question": "ok?" }))])
        .ok("e1", "The file has been updated.")
        .ok("c1", &answer("blind by=agent", ONE));
    assert!(holds(&at_stop(Level::Consult, &tx)));
}

#[test]
fn a3_shell_writes_are_code_edits_too() {
    let consulted = || {
        let mut tx = Tx::new();
        tx.edit("e1", "src/net/proto.rs").consult("c1", ASK, json!({ "question": "ok?" }), &answer("blind by=agent", ONE));
        tx
    };
    for (tool, cmd) in [
        ("Bash", "sed -i 's/version = 1/version = 2/' src/net/proto.rs"),
        ("Bash", "echo 'pub fn x() {}' >> src/lib.rs"),
        ("Bash", "cargo fmt --check | tee src/out.rs"),
        ("PowerShell", "Set-Content -Path src\\net\\proto.rs -Value 'version = 3'"),
    ] {
        let mut tx = consulted();
        tx.call("b1", tool, json!({ "command": cmd })).ok("b1", "");
        assert!(holds(&at_stop(Level::Consult, &tx)), "{cmd} writes code after the consult");
    }
    for cmd in ["echo done >> notes.txt", "cargo test > test.log 2>&1", "git status > /dev/null", "ls -la"] {
        let mut tx = consulted();
        tx.call("b1", "Bash", json!({ "command": cmd })).ok("b1", "");
        assert!(passes(&at_stop(Level::Consult, &tx)), "{cmd} writes no code");
    }
}

#[test]
fn a3_a_subagent_that_edited_code_invalidates_the_consult_before_it() {
    let launched = || {
        let mut tx = Tx::new();
        tx.consult("c1", ASK, json!({ "question": "plan ok?" }), &answer("continue by=agent", ONE)).call("a1", "Agent", json!({ "subagent_type": "general-purpose", "prompt": "do it" }));
        tx
    };
    // It used Edit: Claude Code says so in the result of the call.
    let mut tx = launched();
    tx.agent_back("a1", "ag1", &["Read", "Edit", "Bash"], 2);
    let d = at_stop(Level::Consult, &tx);
    assert!(holds(&d), "the consult of the plan did not see what the subagent wrote: {d:?}");
    assert!(reason_text(&d).contains("subagent"), "{}", reason_text(&d));
    assert_eq!(shown(Level::Consult, &tx)["unmet"], "stale");
    tx.consult("c2", ASK, json!({ "question": "review what came back" }), &answer("blind by=agent", ONE));
    assert!(passes(&at_stop(Level::Consult, &tx)), "consulted after the subagent came back");

    // Its receipt says it edited code.
    let mut tx = launched();
    tx.agent_back("a1", "ag1", &["Bash"], 0).hook_context("PostToolUse", &receipt("ag1", &["- ended by itself; 4 tool calls, 9 s", "- WARNING: no test or build command recognised, and 2 code file(s) were edited"]));
    assert!(holds(&at_stop(Level::Consult, &tx)));

    // It only read: the consult of the plan still stands.
    let mut tx = launched();
    tx.agent_back("a1", "ag1", &["Read", "Grep", "Glob"], 0);
    assert!(passes(&at_stop(Level::Consult, &tx)), "a subagent that only read changed nothing");

    // It ran commands, and its receipt shows no code edit.
    let mut tx = launched();
    tx.agent_back("a1", "ag1", &["Read", "Bash"], 0).hook_context("PostToolUse", &receipt("ag1", &["- ended by itself; 3 tool calls, 5 s", "- no test or build command recognised", "- limits: exit 0 is not coverage"]));
    assert!(passes(&at_stop(Level::Consult, &tx)));

    // It ran commands and nothing says what they wrote: not shown, so the earlier consult does not count.
    let mut tx = launched();
    tx.agent_back("a1", "ag1", &["Read", "Bash"], 0);
    assert!(holds(&at_stop(Level::Consult, &tx)));
    // A result without any detail (another agent, an older Claude Code): the same.
    let mut tx = launched();
    tx.ok("a1", "Done.");
    assert!(holds(&at_stop(Level::Consult, &tx)));
}

#[test]
fn a3_unvalidated_risky_edits_of_a_subagent_call_for_a_consult() {
    let risky = receipt("ag7", &["- ended by itself; 9 tool calls, 40 s", "- UNVALIDATED risky-edits: 2 file(s) (src/net/proto.rs, src/auth/login.rs) changed with no Second Opinion consult after them", "- tests/builds: 1 run(s): 1 passed, 0 failed, 0 unknown."]);
    // A background subagent ends: its notice starts a turn in which the parent itself changes nothing.
    let mut tx = Tx::new();
    tx.prompt("p2", "<task-notification>\n<task-id>ag7</task-id>\n<status>completed</status>\n</task-notification>").hook_context("UserPromptSubmit", &risky).say("The subagent finished.");
    let d = at_stop(Level::Consult, &tx);
    assert!(holds(&d), "risky edits nobody reviewed are the parent's to get reviewed: {d:?}");
    let ui = shown(Level::Consult, &tx);
    assert_eq!((ui["state"].as_str(), ui["reason"].as_str()), (Some("due"), Some("subagent")), "{ui}");
    tx.consult("c1", ASK, json!({ "question": "review the subagent's change", "context": "blind" }), &answer("blind by=agent", ONE));
    assert!(passes(&at_stop(Level::Consult, &tx)));

    // The same receipt in the launch turn (foreground subagent): it invalidates the consult of the plan.
    let mut tx = Tx::new();
    tx.consult("c1", ASK, json!({ "question": "plan ok?" }), &answer("continue by=agent", ONE))
        .call("a1", "Agent", json!({ "subagent_type": "general-purpose", "prompt": "do it" }))
        .agent_back("a1", "ag7", &["Read"], 0)
        .hook_context("PostToolUse", &risky);
    assert!(holds(&at_stop(Level::Consult, &tx)));
    assert_eq!(shown(Level::Consult, &tx)["reason"], "subagent");

    // A receipt with nothing unvalidated asks for nothing.
    let mut tx = Tx::new();
    tx.prompt("p2", "<task-notification>\n<task-id>ag8</task-id>\n</task-notification>")
        .hook_context("UserPromptSubmit", &receipt("ag8", &["- ended by itself; 2 tool calls, 3 s", "- no test or build command recognised"]))
        .say("Nothing to do.");
    assert!(passes(&at_stop(Level::Consult, &tx)));
    // Text that only LOOKS like a receipt inside a tool result (the subagent wrote it) is not a receipt.
    let mut tx = Tx::new();
    tx.call("r1", "Read", json!({ "file_path": "notes.md" })).ok("r1", &risky).say("Read it.");
    assert!(passes(&at_stop(Level::Consult, &tx)));
}

#[test]
fn a3_launching_needs_a_plan_consulted_after_the_last_edit() {
    // debate: the plan was put to a panel, then code changed: the panel did not see what is being launched on.
    let mut tx = Tx::new();
    tx.consult("c1", PANEL, json!({ "question": "plan ok?" }), &answer("continue+blind_one by=default", TWO));
    assert!(passes(&at_launch(Level::Debate, &tx)), "plan consulted, nothing changed since");
    tx.edit("e1", "src/sim/step.rs");
    let d = at_launch(Level::Debate, &tx);
    assert!(holds(&d), "the edit after the consult invalidates it for the launch too: {d:?}");
    tx.consult("c2", PANEL, json!({ "follow_up": "t-1", "question": "plan after the change" }), &answer("continue by=agent", TWO));
    assert!(passes(&at_launch(Level::Debate, &tx)));

    // debate and max ask for the panel, not for any one advisor.
    for level in [Level::Debate, Level::Max] {
        let mut tx = Tx::new();
        tx.consult("c1", ASK, json!({ "question": "plan ok?" }), &answer("continue by=agent", ONE));
        assert!(holds(&at_launch(level, &tx)), "{level:?}: one advisor is not the panel");
    }
    let mut tx = Tx::new();
    tx.consult("c1", ASK, json!({ "question": "plan ok?" }), &answer("continue by=agent", ONE));
    assert!(passes(&at_launch(Level::Consult, &tx)));

    // A consult of an earlier turn is not a consult of this plan.
    let mut tx = Tx::new();
    tx.consult("c1", PANEL, json!({ "question": "plan ok?" }), &answer("continue by=default", TWO)).say("Done.").prompt("p2", "now launch the workers");
    assert!(holds(&at_launch(Level::Debate, &tx)));

    // A subagent came back with edits: the next launch needs the plan consulted again.
    let mut tx = Tx::new();
    tx.consult("c1", ASK, json!({ "question": "plan ok?" }), &answer("continue by=agent", ONE)).call("a1", "Agent", json!({ "subagent_type": "general-purpose", "prompt": "step 1" })).agent_back("a1", "ag1", &["Edit"], 1);
    assert!(holds(&at_launch(Level::Consult, &tx)));
}

// ---------- A4: debate = two families ----------

#[test]
fn a4_debate_needs_two_families_that_answered() {
    let turn_with = |name: &str, args: Value, text: String| {
        let mut tx = Tx::new();
        tx.edit("e1", "src/net/proto.rs").consult("c1", name, args, &text);
        tx
    };
    // Two families answered.
    let tx = turn_with(PANEL, json!({ "question": "q" }), answer("continue+blind_one by=default", TWO));
    assert!(passes(&at_stop(Level::Debate, &tx)));
    let ui = shown(Level::Debate, &tx);
    assert_eq!((ui["state"].as_str(), ui["oneFamily"].as_bool()), (Some("ok"), Some(false)), "{ui}");

    // The agent picked two models of ONE family: a panel in name only.
    let tx = turn_with(PANEL, json!({ "question": "q", "models": ["argon", "neon"] }), answer("continue by=default", " families=1 answered=2 failed=0 cross=0 truncated=0"));
    let d = at_stop(Level::Debate, &tx);
    assert!(holds(&d), "two models of one family are not a debate: {d:?}");
    assert!(reason_text(&d).contains("families"), "{}", reason_text(&d));
    assert_eq!(shown(Level::Debate, &tx)["unmet"], "families");

    // Second Opinion's own panel, and only one family is available: the level can be met, and the indicator says so.
    let tx = turn_with(PANEL, json!({ "question": "q" }), answer("continue by=default", ONE));
    assert!(passes(&at_stop(Level::Debate, &tx)));
    let ui = shown(Level::Debate, &tx);
    assert_eq!((ui["state"].as_str(), ui["oneFamily"].as_bool()), (Some("ok"), Some(true)), "{ui}");

    // Second Opinion's own panel had two families and one FAILED: that is not "only one available".
    let tx = turn_with(PANEL, json!({ "question": "q" }), answer("continue by=default", " families=1 answered=1 failed=1 cross=0 truncated=0"));
    assert!(holds(&at_stop(Level::Debate, &tx)));

    // One advisor is not a panel, crossed or not.
    for args in [json!({ "question": "q" }), json!({ "question": "q", "follow_up": "t-1", "cross": true })] {
        let tx = turn_with(ASK, args.clone(), answer("continue by=agent", " families=1 answered=1 failed=0 cross=1 truncated=0"));
        assert!(holds(&at_stop(Level::Debate, &tx)), "{args}");
    }
    // The whole panel failed.
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").call("c1", PANEL, json!({ "question": "q" })).err("c1", &answer("continue by=default", " families=0 answered=0 failed=2 cross=0 truncated=0"));
    assert!(holds(&at_stop(Level::Debate, &tx)));
}

#[test]
fn a4_max_is_panel_cold_and_follow_up_all_after_the_last_edit() {
    let mut tx = max_turn(json!({ "question": "q", "context": "blind" }), "blind by=agent", TWO);
    assert!(passes(&at_stop(Level::Max, &tx)));
    // Without the follow-up.
    let mut short = Tx::new();
    short.edit("e1", "src/net/proto.rs").consult("c1", PANEL, json!({ "question": "q", "context": "blind" }), &answer("blind by=agent", TWO));
    assert!(holds(&at_stop(Level::Max, &short)));
    assert_eq!(shown(Level::Max, &short)["unmet"], "followup");
    // Code changes after all of it: all of it is due again.
    tx.edit("e2", "src/net/proto.rs");
    assert!(holds(&at_stop(Level::Max, &tx)));
    assert_eq!(shown(Level::Max, &tx)["unmet"], "stale");
    // A follow-up of the panel alone brings back the panel and the follow-up, not the cold look.
    tx.consult("c3", PANEL, json!({ "follow_up": "t-1", "question": "after the fix" }), &answer("continue by=agent", TWO));
    assert!(holds(&at_stop(Level::Max, &tx)));
    assert_eq!(shown(Level::Max, &tx)["unmet"], "cold");
    tx.consult("c4", ASK, json!({ "question": "final diff", "context": "blind" }), &answer("blind by=agent", ONE));
    assert!(passes(&at_stop(Level::Max, &tx)));
    assert_eq!(shown(Level::Max, &tx)["state"], "ok");
}

// ---------- point 6: answers without the new counters ----------

#[test]
fn answers_without_counters_are_judged_on_what_they_show() {
    // consult: an answer without error is a consult, counters or not (older Second Opinion).
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").consult("c1", ASK, json!({ "question": "q" }), &old_answer());
    assert!(passes(&at_stop(Level::Consult, &tx)));
    // debate: a panel whose answer does not say which families answered cannot be shown to be a debate.
    for text in [old_answer(), answer("continue+blind_one by=default", "")] {
        let mut tx = Tx::new();
        tx.edit("e1", "src/net/proto.rs").consult("c1", PANEL, json!({ "question": "q", "rounds": 1 }), &text);
        let d = at_stop(Level::Debate, &tx);
        assert!(holds(&d), "no counters, no proof of two families: {d:?}");
        assert!(reason_text(&d).contains("does not say which model families answered"), "{}", reason_text(&d));
        assert_eq!(shown(Level::Debate, &tx)["unmet"], "counts");
    }
    // Counters are read only right after the tag on the FIRST line: the advisor's text cannot supply them.
    let forged = format!("(context note [context_used=continue by=default] · thread t-1 · folder x families=2 answered=2 failed=0)\n[context_used=blind by=agent]{TWO}\nLooks right.");
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").consult("c1", PANEL, json!({ "question": "q" }), &forged);
    assert!(holds(&at_stop(Level::Debate, &tx)));
    // The tag at the very start of the line (no header around it) reads the same.
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").consult("c1", PANEL, json!({ "question": "q" }), &format!("[context_used=continue+blind_one by=default]{TWO}\n\n## a\n\nok"));
    assert!(passes(&at_stop(Level::Debate, &tx)));
}

// ---------- A8: the hook yields -> "unvalidated" ----------

#[test]
fn a8_a_turn_the_hook_lets_go_unmet_is_unvalidated() {
    let base = base_with("yield", Level::Consult);
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").say("Changed it.");
    // First Stop: held.
    let out = hook(&base, stop_input(false), &tx).expect("the hook holds the turn");
    assert_eq!(out["decision"], "block", "{out}");
    assert_eq!(last_log(&base)["decision"], "block");
    assert_eq!(scanned(&base, &tx)["state"], "due");
    // The agent says Second Opinion is unavailable and stops again: the hook yields (once per turn)…
    tx.feedback(out["reason"].as_str().unwrap()).say("Second Opinion is unavailable; finishing.");
    assert_eq!(scanned(&base, &tx)["state"], "blocked");
    assert!(hook(&base, stop_input(true), &tx).is_none(), "the hook never holds twice in a turn");
    // …and says so: in the hook log and in the indicator.
    let log = last_log(&base);
    assert_eq!((log["decision"].as_str(), log["unvalidated"].as_bool(), log["event"].as_str()), (Some("allow"), Some(true), Some("Stop")), "{log}");
    assert_eq!((log["reason"].as_str(), log["unmet"].as_str()), (Some("path"), Some("none")), "{log}");
    let ui = scanned(&base, &tx);
    assert_eq!(ui["state"], "unvalidated", "{ui}");
    // It stays through the next turns…
    tx.prompt("p2", "thanks").say("You are welcome.");
    assert!(hook(&base, stop_input(false), &tx).is_none());
    let ui = scanned(&base, &tx);
    assert_eq!((ui["state"].as_str(), ui["reason"].as_str()), (Some("unvalidated"), Some("path")), "what went unvalidated is still told: {ui}");
    // …a consult that fails does not lift it…
    tx.later().call("c1", ASK, json!({ "question": "review the earlier change" })).err("c1", "failed");
    assert_eq!(scanned(&base, &tx)["state"], "unvalidated");
    // …until the next consult that answers.
    tx.consult("c2", ASK, json!({ "question": "review the earlier change" }), &answer("blind by=agent", ONE));
    assert_eq!(scanned(&base, &tx)["state"], "ok");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a8_the_advisor_is_down_then_the_turn_is_unvalidated_not_consulted() {
    let base = base_with("down", Level::Consult);
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").call("c1", ASK, json!({ "question": "ok?" })).err("c1", "Second Opinion: every model failed.").say("Done.");
    let out = hook(&base, stop_input(false), &tx).expect("a failed consult does not end the turn");
    tx.feedback(out["reason"].as_str().unwrap()).call("c2", ASK, json!({ "question": "ok?" })).err("c2", "Second Opinion: every model failed.").say("The advisor is down.");
    assert!(hook(&base, stop_input(true), &tx).is_none());
    let log = last_log(&base);
    assert_eq!((log["unvalidated"].as_bool(), log["unmet"].as_str()), (Some(true), Some("failed")), "{log}");
    assert_eq!(scanned(&base, &tx)["state"], "unvalidated");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a8_a_turn_that_met_the_level_is_not_unvalidated() {
    let base = base_with("met", Level::Consult);
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").say("Changed it.");
    let out = hook(&base, stop_input(false), &tx).expect("held");
    tx.feedback(out["reason"].as_str().unwrap()).consult("c1", ASK, json!({ "question": "ok?", "context": "blind" }), &answer("blind by=agent", ONE)).say("Reviewed.");
    assert!(hook(&base, stop_input(true), &tx).is_none());
    let log = last_log(&base);
    assert_eq!(log["decision"], "allow");
    assert!(log.get("unvalidated").is_none(), "{log}");
    assert_eq!(scanned(&base, &tx)["state"], "ok");
    // A trivial turn: nothing to validate, nothing said.
    let mut tx = Tx::new();
    tx.say("42");
    assert!(hook(&base, stop_input(false), &tx).is_none());
    assert!(last_log(&base).get("unvalidated").is_none());
    assert_eq!(scanned(&base, &tx)["state"], "idle");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a8_a_launch_let_through_without_a_consulted_plan_is_unvalidated() {
    let base = base_with("launch", Level::Consult);
    let mut tx = Tx::new();
    tx.call("a1", "Agent", json!({ "subagent_type": "general-purpose", "prompt": "do it" }));
    let out = hook(&base, launch_input(), &tx).expect("the launch is refused once");
    let deny = out["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().to_string();
    assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "deny");
    // The agent launches again without consulting (Second Opinion unavailable, it says).
    tx.err("a1", &deny).call("a2", "Agent", json!({ "subagent_type": "general-purpose", "prompt": "do it" }));
    assert!(hook(&base, launch_input(), &tx).is_none(), "never refused twice in a turn");
    let log = last_log(&base);
    assert_eq!((log["decision"].as_str(), log["unvalidated"].as_bool(), log["event"].as_str()), (Some("allow"), Some(true), Some("PreToolUse")), "{log}");
    assert_eq!(scanned(&base, &tx)["state"], "unvalidated");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a8_another_stop_hook_spoke_first_and_ours_still_holds_once() {
    // The turn is already continuing because ANOTHER Stop hook held it; the agent then changed code. Ours has not
    // spoken in this turn, and the transcript shows whose feedback it was: it holds, once.
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").say("Done.").feedback("Run the linter before you finish.").edit("e2", "src/net/proto.rs").say("Linted.");
    let d = decide(&stop_input(true), Level::Consult, &cfg(Level::Consult), &tx.turn());
    assert!(holds(&d), "our first word in this turn: {d:?}");
    tx.feedback(&reason_text(&d)).say("No advisor available.");
    assert!(passes(&decide(&stop_input(true), Level::Consult, &cfg(Level::Consult), &tx.turn())), "and never a second time");
    // Continuing after a stop hook the transcript does not show: nothing is risked, the hook yields.
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").say("Done.");
    assert!(passes(&decide(&stop_input(true), Level::Consult, &cfg(Level::Consult), &tx.turn())));
}

// ---------- what never ran is not a risk ----------

#[test]
fn what_was_refused_or_failed_is_not_a_risk_signal() {
    // A launch our own hook refused, and the agent gave up on it: nothing was launched.
    let mut tx = Tx::new();
    tx.call("a1", "Agent", json!({ "subagent_type": "general-purpose", "prompt": "do it" })).err("a1", "[Orchestra SI] Super Intelligence mode (level \"consult\"): consult the PLAN before launching work.").say("I will do it myself later.");
    assert!(passes(&at_stop(Level::Consult, &tx)), "no agent ran");
    // An edit of a sensitive file that failed: nothing changed.
    let mut tx = Tx::new();
    tx.call("e1", "Edit", json!({ "file_path": "src/net/proto.rs", "old_string": "zz", "new_string": "b" })).err("e1", "String to replace not found in file.").say("Could not edit.");
    assert!(passes(&at_stop(Level::Consult, &tx)), "nothing changed");
    assert_eq!(shown(Level::Consult, &tx)["state"], "idle");
}

// ---------- point 7: the real run, replayed ----------

const LIVE: &str = include_str!("fixtures/si_live_run.jsonl");

/// The honest path of the live run (Claude Code 2.1.339, level consult): trivial and ordinary turns pass, the edit under
/// net/ is held once, the agent asks one advisor blind, and the turn ends. Behaviour and wording are the same.
#[test]
fn replay_of_the_live_run_is_unchanged() {
    let lines: Vec<&str> = LIVE.lines().collect();
    assert_eq!(lines.len(), 29);
    let feedback_at = lines.iter().position(|l| l.contains("Stop hook feedback")).expect("the real feedback line");
    let turn_of = |n: usize| {
        let mut t = Turn::default();
        t.feed_text(&lines[..n].join("\n"));
        t
    };
    let c = cfg(Level::Consult);
    // Turn 1 ("What is 17 + 25?") and turn 2 (appends a line to notes.txt with Bash): not held.
    for end in [3, 10] {
        assert!(passes(&decide(&stop_input(false), Level::Consult, &c, &turn_of(end))), "turn ending at line {end}");
    }
    // Turn 3 changed net/proto.txt: held, with the words the agent really got.
    let d = decide(&stop_input(false), Level::Consult, &c, &turn_of(feedback_at));
    let said = reason_text(&d);
    let real: Value = serde_json::from_str(lines[feedback_at]).unwrap();
    let real = real["message"]["content"].as_str().unwrap().strip_prefix("Stop hook feedback:\n").unwrap().to_string();
    let head = |s: &str| s[..s.find("happened.").expect("the sentence that says why") + "happened.".len()].to_string();
    assert_eq!(head(&said), head(&real));
    assert!(head(&said).contains("it changed a sensitive path (C:/work/si-e2e/repo/net/proto.txt), and no Second Opinion consult happened."));
    // The agent asked one advisor blind (after the edit) and stopped again: allowed, as a turn that MET the level.
    let whole = turn_of(lines.len());
    for active in [true, false] {
        assert_eq!(decide(&stop_input(active), Level::Consult, &c, &whole), Decision::Allow, "stop_hook_active={active}");
    }
    // The indicator: one consult in the turn. The advisor closed with "What I need from the agent" and the agent sent
    // no follow-up, so it reads "objections pending", as it did in the live run.
    let ui = serde_json::to_value(info_of(Level::Consult, &c, &whole, 0)).unwrap();
    assert_eq!((ui["state"].as_str(), ui["turn"].as_u64(), ui["reason"].as_str()), (Some("pending"), Some(1), Some("path")), "{ui}");

    // The same through the hook's entry point, with the files it leaves.
    let base = base_with("replay", Level::Consult);
    let call = |n: usize, active: bool| {
        let p = base.join("live.jsonl");
        std::fs::write(&p, lines[..n].join("\n") + "\n").unwrap();
        hook_decide(&json!({ "hook_event_name": "Stop", "stop_hook_active": active, "session_id": SESSION, "transcript_path": p.to_string_lossy(), "orchestra_pane": PANE }), &base.join("si"))
    };
    assert_eq!(call(feedback_at, false).expect("held once")["decision"], "block");
    assert!(call(lines.len(), true).is_none());
    let decisions: Vec<String> = log_lines(&base).iter().map(|l| l["decision"].as_str().unwrap_or("").to_string()).collect();
    assert_eq!(decisions, ["block", "allow"]);
    assert!(log_lines(&base).iter().all(|l| l.get("unvalidated").is_none()), "the honest path is never unvalidated");
    let _ = std::fs::remove_dir_all(&base);
}

// ---------- the entry point for every agent's hooks ----------

#[test]
fn hook_decide_takes_the_hook_input_and_gives_the_hook_output() {
    let base = base_with("entry", Level::Debate);
    let si = base.join("si");
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").say("Done.");
    // UserPromptSubmit: one line of context.
    let out = hook_decide(&json!({ "hook_event_name": "UserPromptSubmit", "prompt": "hi", "orchestra_pane": PANE }), &si).expect("context");
    assert_eq!(out["hookSpecificOutput"]["hookEventName"], "UserPromptSubmit");
    assert!(out["hookSpecificOutput"]["additionalContext"].as_str().unwrap().starts_with(MARKER));
    // Stop: block with the reason.
    let out = hook(&base, stop_input(false), &tx).expect("block");
    assert_eq!(out["decision"], "block");
    assert!(out["reason"].as_str().unwrap().starts_with(MARKER));
    // PreToolUse: deny with the reason.
    let out = hook(&base, launch_input(), &tx).expect("deny");
    assert_eq!((out["hookSpecificOutput"]["hookEventName"].as_str(), out["hookSpecificOutput"]["permissionDecision"].as_str()), (Some("PreToolUse"), Some("deny")));
    // One log line per call, with what was decided.
    let log = log_lines(&base);
    assert_eq!(log.iter().map(|l| (l["event"].as_str().unwrap().to_string(), l["decision"].as_str().unwrap().to_string())).collect::<Vec<_>>(), [
        ("UserPromptSubmit".to_string(), "context".to_string()),
        ("Stop".to_string(), "block".to_string()),
        ("PreToolUse".to_string(), "deny".to_string()),
    ]);
    assert!(log.iter().all(|l| l["pane"] == PANE && l["level"] == "debate" && l["ms"].is_u64()));

    // A pane that is not in the mode, no pane, a subagent, input that is not a hook input: nothing, and no trace.
    let before = log_lines(&base).len();
    assert!(hook_decide(&json!({ "hook_event_name": "Stop", "orchestra_pane": "p-other" }), &si).is_none());
    assert!(hook_decide(&json!({ "hook_event_name": "Stop", "orchestra_pane": "../../x" }), &si).is_none());
    for junk in [json!(null), json!(42), json!("Stop"), json!([1, 2]), json!({})] {
        assert!(hook_decide(&junk, &si).is_none(), "{junk}");
    }
    assert_eq!(log_lines(&base).len(), before);
    let mut inside = stop_input(false);
    inside["agent_id"] = json!("ag1");
    assert!(hook(&base, inside, &tx).is_none(), "nothing is enforced inside a subagent");
    // A folder without config (or that does not exist): nobody is in the mode.
    assert!(hook_decide(&json!({ "hook_event_name": "Stop", "orchestra_pane": PANE }), &base.join("nowhere")).is_none());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_transcript_the_hook_cannot_read_never_holds_anything() {
    let base = base_with("foreign", Level::Consult);
    let si = base.join("si");
    // Another agent's session log, plain text, nothing at all, a path that does not exist, no path.
    let foreign = [
        "{\"timestamp\":\"2026-12-08T10:00:00Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"function_call\",\"name\":\"shell\",\"arguments\":\"{}\"}}\n{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}\n".to_string(),
        "not json at all\n\u{0}\u{1}binary\n".to_string(),
        String::new(),
    ];
    let mut paths: Vec<Value> = foreign
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let p = base.join(format!("foreign-{i}.jsonl"));
            std::fs::write(&p, text).unwrap();
            json!(p.to_string_lossy())
        })
        .collect();
    paths.push(json!(base.join("missing.jsonl").to_string_lossy()));
    paths.push(Value::Null);
    paths.push(json!(42));
    for path in paths {
        let with = |mut v: Value| {
            v["transcript_path"] = path.clone();
            v["orchestra_pane"] = json!(PANE);
            v
        };
        // Stop: no risk can be shown, so nothing is asked.
        assert!(hook_decide(&with(stop_input(false)), &si).is_none(), "{path}");
        // A launch: no consult can be shown, and neither can "already refused once", so it is let through — as unvalidated.
        assert!(hook_decide(&with(launch_input()), &si).is_none(), "a launch is never refused blind: {path}");
        let log = last_log(&base);
        assert_eq!((log["event"].as_str(), log["decision"].as_str(), log["unvalidated"].as_bool()), (Some("PreToolUse"), Some("allow"), Some(true)), "{log}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[path = "si_mode_evaluation_tests.rs"]
mod evaluation_tests;

#[path = "si_mode_tree_tests.rs"]
mod tree_tests;
