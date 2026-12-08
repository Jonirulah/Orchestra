//! Tests of guard.rs and of the hook decisions (guard_hook.rs `handle`): rule matching, expiry, once per session,
//! fail-open on malformed input, reversible hook install, and that agents cannot modify the rules.

use super::*;
use crate::guard_hook::handle;

fn tmp(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orchestra-guard-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rules_of(v: Value) -> Vec<Loaded> {
    let (r, e) = parse_rules_file(&json!({ "rules": v }).to_string(), Path::new("rules.json"), "global");
    assert!(e.is_empty(), "{e:?}");
    r
}

fn no_diff() -> Option<String> {
    None
}

fn eval(rules: &[Loaded], tool: &str, input: Value, cwd: &str) -> Decision {
    evaluate(rules, &Event { tool, input: &input, cwd }, &HashSet::new(), "2026-12-08", &no_diff)
}

fn write_rules(data: &Path, v: Value) {
    let dir = guard_dir(data);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("rules.json"), json!({ "version": 1, "rules": v }).to_string()).unwrap();
}

fn pre(tool: &str, input: Value, session: &str) -> String {
    json!({"hook_event_name": "PreToolUse", "session_id": session, "cwd": "E:\\work\\repo", "tool_name": tool, "tool_input": input, "transcript_path": "C:\\x\\projects\\p\\s.jsonl"}).to_string()
}

fn hook(data: &Path, input: &str) -> Option<Value> {
    handle(input, data, &|_, _| None).map(|s| serde_json::from_str(&s).unwrap())
}

const S1: &str = "49e11760-8aa3-4639-8473-af7129a4b08c";

// ───────────────────────────── samples and parsing ─────────────────────────────

#[test]
fn shipped_samples_are_valid_generic_and_all_disabled() {
    let (rules, errs) = parse_rules_file(SAMPLE_RULES, Path::new("rules.json"), "global");
    assert!(errs.is_empty(), "{errs:?}");
    assert_eq!(rules.len(), 3);
    assert!(rules.iter().all(|l| !l.rule.enabled && l.rule.source == "sample"));
    // Disabled: nothing fires, whatever the call.
    let d = eval(&rules, "Write", json!({"file_path": "D:\\x.txt"}), "E:/r");
    assert_eq!(d, Decision::default());
    for word in ["Jonirulah", "Backseat", "WIPED", "alpire"] {
        assert!(!SAMPLE_RULES.contains(word), "samples must carry no user data");
    }
}

#[test]
fn enabled_samples_do_what_they_say() {
    let mut rules = parse_rules_file(SAMPLE_RULES, Path::new("rules.json"), "global").0;
    for l in &mut rules {
        l.rule.enabled = true;
    }
    let blocked = |tool: &str, input: Value, cwd: &str| eval(&rules, tool, input, cwd).block.map(|h| h.id);
    // 1. Nothing written under D:\.
    assert_eq!(blocked("Write", json!({"file_path": "D:\\builds\\x.txt"}), "E:/r").as_deref(), Some("sample-no-writes-on-drive"));
    assert_eq!(blocked("Bash", json!({"command": "echo hi > /d/out.txt"}), "E:/r").as_deref(), Some("sample-no-writes-on-drive"));
    assert_eq!(blocked("Bash", json!({"command": "cp -r dist D:/backup"}), "E:/r").as_deref(), Some("sample-no-writes-on-drive"));
    assert_eq!(blocked("PowerShell", json!({"command": "Copy-Item .\\a -Destination D:\\b"}), "E:/r").as_deref(), Some("sample-no-writes-on-drive"));
    assert_eq!(blocked("Write", json!({"file_path": "E:\\d\\x.txt"}), "E:/r"), None);
    assert_eq!(blocked("Read", json!({"file_path": "D:\\x.txt"}), "E:/r"), None, "reading is not writing");
    assert_eq!(blocked("Bash", json!({"command": "ls D:/"}), "E:/r"), None);
    // 2. The repo's pinned engine.
    assert_eq!(blocked("Bash", json!({"command": "C:/Godot/Godot_v4.7.2.exe --headless -s t.gd"}), "C:/Projects/MyGame/tools").as_deref(), Some("sample-repo-engine"));
    assert_eq!(blocked("Bash", json!({"command": "C:/engine_4.8/godot.exe --headless -s t.gd"}), "C:/Projects/MyGame"), None);
    assert_eq!(blocked("Bash", json!({"command": "C:/Godot/Godot_v4.7.2.exe --headless"}), "C:/Projects/Other"), None, "another repo");
    // 3. Forbidden words in the commit message, or in the staged diff.
    let d = eval(&rules, "Bash", json!({"command": "git commit -m \"WIP: half done\""}), "E:/r");
    assert_eq!(d.warns.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), vec!["sample-forbidden-words-in-commit"]);
    let input = json!({"command": "git commit -m \"feat: x\""});
    let ev = Event { tool: "Bash", input: &input, cwd: "E:/r" };
    let with = |diff: &'static str| evaluate(&rules, &ev, &HashSet::new(), "2026-12-08", &move || Some(diff.to_string())).warns.len();
    assert_eq!(with("+++ b/a.js\n+  console.log(x)\n"), 1);
    assert_eq!(with("+++ b/a.js\n-  console.log(x)\n+  ok()\n"), 0, "only ADDED lines count");
    assert_eq!(eval(&rules, "Bash", json!({"command": "git commit -m \"feat: x\""}), "E:/r").warns.len(), 0, "no diff available: no match (fail open)");
}

#[test]
fn conditions_and_or_and_laziness() {
    let rules = rules_of(json!([
        {"id": "a", "enabled": true, "action": "block", "message": "m",
         "when": [{"tool": "Write", "path": ["**/secrets/**", "*.pem"]}, {"tool": ["Bash", "PowerShell"], "command": "rm\\s+-rf", "commandNot": "node_modules"}]},
        {"id": "b", "enabled": true, "action": "warn", "message": "n", "when": {"tool": "mcp__*"}},
        {"id": "c", "enabled": true, "action": "warn", "message": "always"}
    ]));
    let ids = |d: Decision| (d.block.map(|h| h.id), d.warns.into_iter().map(|h| h.id).collect::<Vec<_>>());
    assert_eq!(ids(eval(&rules, "Write", json!({"file_path": "E:/r/secrets/k.txt"}), "E:/r")), (Some("a".into()), vec![]), "a block hides the warnings");
    assert_eq!(ids(eval(&rules, "Write", json!({"file_path": "key.pem"}), "E:/r")).0, None, "relative path is joined to cwd: *.pem does not cross folders");
    assert_eq!(ids(eval(&rules, "Edit", json!({"file_path": "E:/r/secrets/k.txt"}), "E:/r")), (None, vec!["c".into()]), "tool AND path");
    assert_eq!(ids(eval(&rules, "Bash", json!({"command": "rm -rf build"}), "E:/r")).0, Some("a".into()));
    assert_eq!(ids(eval(&rules, "Bash", json!({"command": "rm -rf node_modules"}), "E:/r")).0, None);
    assert_eq!(ids(eval(&rules, "mcp__orchestra__run_command", json!({"host": "x"}), "E:/r")), (None, vec!["b".into(), "c".into()]));
    assert_eq!(ids(eval(&rules, "Read", json!({}), "")), (None, vec!["c".into()]), "a warn rule without `when` fires on anything");

    // The diff is asked for only when the rest of the condition already matched.
    let rules = rules_of(json!([{"id": "d", "enabled": true, "action": "warn", "message": "m", "when": {"tool": "Bash", "command": "git commit", "diff": "TODO"}}]));
    let calls = std::cell::Cell::new(0);
    let diff = || {
        calls.set(calls.get() + 1);
        Some("+TODO later".to_string())
    };
    let input = json!({"command": "cargo test"});
    assert!(evaluate(&rules, &Event { tool: "Bash", input: &input, cwd: "" }, &HashSet::new(), "2026-12-08", &diff).warns.is_empty());
    assert_eq!(calls.get(), 0);
    let input = json!({"command": "git commit -m x"});
    assert_eq!(evaluate(&rules, &Event { tool: "Bash", input: &input, cwd: "" }, &HashSet::new(), "2026-12-08", &diff).warns.len(), 1);
    assert_eq!(calls.get(), 1);
}

#[test]
fn expiry_and_once_per_session() {
    let rules = rules_of(json!([
        {"id": "old", "enabled": true, "action": "block", "message": "m", "when": {"tool": "Bash"}, "expires": "2026-12-07"},
        {"id": "today", "enabled": true, "action": "warn", "message": "m", "when": {"tool": "Bash"}, "expires": "2026-12-08"},
        {"id": "again", "enabled": true, "action": "warn", "message": "m", "when": {"tool": "Bash"}, "repeat": true},
        {"id": "stop-once", "enabled": true, "action": "block", "message": "m", "when": {"tool": "Write"}, "repeat": false},
        {"id": "stop", "enabled": true, "action": "block", "message": "m", "when": {"tool": "Edit"}}
    ]));
    let input = json!({"command": "x", "file_path": "E:/a"});
    let run = |tool: &str, fired: &[&str]| {
        let f: HashSet<String> = fired.iter().map(|s| format!("global/{s}")).collect();
        let d = evaluate(&rules, &Event { tool, input: &input, cwd: "" }, &f, "2026-12-08", &no_diff);
        (d.block.map(|h| h.id), d.warns.into_iter().map(|h| h.id).collect::<Vec<_>>())
    };
    assert_eq!(run("Bash", &[]), (None, vec!["today".into(), "again".into()]), "expired the day AFTER its date; the expired block is gone");
    assert_eq!(run("Bash", &["today", "again"]), (None, vec!["again".into()]), "a warning is said once per session unless repeat");
    assert_eq!(run("Edit", &["stop"]).0, Some("stop".into()), "a block enforces every time by default");
    assert_eq!(run("Write", &[]).0, Some("stop-once".into()));
    assert_eq!(run("Write", &["stop-once"]).0, None, "repeat:false makes a block a one-time stop");
}

#[test]
fn project_rules_apply_only_inside_their_folder() {
    let text = json!({"project": "E:\\Games\\Mine", "rules": [{"id": "p", "enabled": true, "action": "warn", "message": "m", "when": {"tool": "Bash"}}]}).to_string();
    let (rules, errs) = parse_rules_file(&text, Path::new("mine.json"), "mine");
    assert!(errs.is_empty());
    assert_eq!(rules[0].key(), "mine/p");
    assert_eq!(eval(&rules, "Bash", json!({"command": "x"}), "e:/games/mine/src").warns.len(), 1);
    assert_eq!(eval(&rules, "Bash", json!({"command": "x"}), "E:/Games/Mine").warns.len(), 1);
    assert_eq!(eval(&rules, "Bash", json!({"command": "x"}), "E:/Games/Mine2").warns.len(), 0);
    assert_eq!(eval(&rules, "Bash", json!({"command": "x"}), "").warns.len(), 0);
    // A project file without its folder is refused whole (it would apply everywhere).
    let (rules, errs) = parse_rules_file(&json!({"rules": []}).to_string(), Path::new("mine.json"), "mine");
    assert!(rules.is_empty() && errs.len() == 1);
}

#[test]
fn malformed_rules_are_skipped_and_reported_never_fatal() {
    for broken in ["", "{", "[]", "{\"rules\": 5}", "null", "\u{feff}{\"rules\": {}}"] {
        let (rules, errs) = parse_rules_file(broken, Path::new("rules.json"), "global");
        assert!(rules.is_empty(), "{broken}");
        assert_eq!(errs.len(), 1, "{broken}");
    }
    let text = json!({"rules": [
        {"id": "ok", "enabled": true, "action": "warn", "message": "fine", "when": {"tool": "Bash"}},
        {"id": "bad regex", "action": "warn", "message": "m"},
        {"id": "bad-regex", "enabled": true, "action": "block", "message": "m", "when": {"command": "(unclosed"}},
        {"id": "bad-action", "action": "delete", "message": "m"},
        {"id": "no-message", "action": "warn"},
        {"id": "block-everything", "enabled": true, "action": "block", "message": "m"},
        {"id": "block-empty-cond", "enabled": true, "action": "block", "message": "m", "when": [{}]},
        {"id": "typo", "action": "warn", "message": "m", "when": {"comand": "x"}},
        {"id": "bad-date", "action": "warn", "message": "m", "expires": "tomorrow"},
        {"id": "ok", "action": "warn", "message": "duplicate"},
        "not an object",
        {"id": "ok2", "enabled": true, "action": "block", "message": "fine", "when": {"path": "D:/**"}}
    ]})
    .to_string();
    let (rules, errs) = parse_rules_file(&text, Path::new("rules.json"), "global");
    assert_eq!(rules.iter().map(|l| l.rule.id.as_str()).collect::<Vec<_>>(), vec!["ok", "ok2"]);
    assert_eq!(errs.len(), 10, "{errs:?}");
    assert!(errs.iter().any(|e| e.rule == "bad-regex" && e.message.contains("bad regex")));
    assert!(errs.iter().any(|e| e.rule == "block-everything" && e.message.contains("needs a condition")));
    assert!(errs.iter().any(|e| e.rule == "typo" && e.message.contains("comand")));
    // The good ones still work.
    assert_eq!(eval(&rules, "Write", json!({"file_path": "D:/x"}), "").block.unwrap().id, "ok2");
}

// ───────────────────────────── the hook ─────────────────────────────

#[test]
fn hook_blocks_warns_once_logs_and_counts() {
    let data = tmp("hook");
    write_rules(&data, json!([
        {"id": "no-forbidden", "enabled": true, "action": "block", "message": "Nothing is written under forbidden/.", "when": {"tool": ["Write", "Edit"], "path": "**/forbidden/**"}},
        {"id": "push-note", "enabled": true, "action": "warn", "message": "Run the full suite before pushing.", "when": {"tool": "Bash", "command": "git\\s+push"}}
    ]));
    // Block.
    let out = hook(&data, &pre("Write", json!({"file_path": "E:\\work\\repo\\forbidden\\x.txt", "content": "c"}), S1)).unwrap();
    let h = &out["hookSpecificOutput"];
    assert_eq!(h["hookEventName"], "PreToolUse");
    assert_eq!(h["permissionDecision"], "deny");
    let reason = h["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.starts_with("Blocked by Orchestra guard rule \"no-forbidden\": Nothing is written under forbidden/."), "{reason}");
    // Not matching: silence.
    assert!(hook(&data, &pre("Write", json!({"file_path": "E:\\work\\repo\\ok\\x.txt"}), S1)).is_none());
    assert!(hook(&data, &pre("Bash", json!({"command": "git status"}), S1)).is_none());
    // Warn: a note, no decision; once per session.
    let out = hook(&data, &pre("Bash", json!({"command": "git push origin main"}), S1)).unwrap();
    assert!(out["hookSpecificOutput"]["permissionDecision"].is_null());
    let note = out["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert!(note.contains("\"push-note\"") && note.contains("Run the full suite before pushing."), "{note}");
    assert!(hook(&data, &pre("Bash", json!({"command": "git push"}), S1)).is_none(), "second time in the same session: silent");
    assert!(hook(&data, &pre("Bash", json!({"command": "git push"}), "11111111-2222-3333-4444-555555555555")).is_some(), "another session hears it");
    // A subagent of the same session has its own context: it hears it once too.
    let mut sub: Value = serde_json::from_str(&pre("Bash", json!({"command": "git push"}), S1)).unwrap();
    sub["agent_id"] = json!("aad581791f1d15056");
    assert!(hook(&data, &sub.to_string()).is_some());
    assert!(hook(&data, &sub.to_string()).is_none());
    // The block keeps blocking.
    assert!(hook(&data, &pre("Edit", json!({"file_path": "forbidden/y.rs"}), S1)).is_some());

    let log = read_log(&data, 10);
    assert_eq!(log.len(), 5);
    assert_eq!((log[0].rule.as_str(), log[0].action.as_str(), log[0].tool.as_str(), log[0].session.as_str()), ("no-forbidden", "block", "Edit", S1));
    assert!(log[4].what.contains("forbidden") && log[4].what.contains("x.txt"), "{:?}", log[4]);
    let stats = read_stats(&data);
    assert_eq!(stats["global/no-forbidden"].count, 2);
    assert_eq!(stats["global/push-note"].count, 3);
    assert!(stats["global/push-note"].last.starts_with("20"));
    let st = state_of(&data);
    assert_eq!(st.rules.iter().find(|r| r.id == "push-note").unwrap().count, 3);
    assert!(st.hook_rules);
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn hook_fails_open_on_anything_odd() {
    let data = tmp("open");
    write_rules(&data, json!([{"id": "b", "enabled": true, "action": "block", "message": "m", "when": {"tool": "*"}}]));
    for input in [
        "",
        "   ",
        "not json",
        "{",
        "[]",
        "null",
        "{\"hook_event_name\": 5}",
        "{\"hook_event_name\": \"PreToolUse\"}",
        "{\"hook_event_name\": \"PreToolUse\", \"tool_name\": 7}",
        "{\"hook_event_name\": \"PostToolUse\", \"tool_name\": \"Agent\"}",
        "{\"hook_event_name\": \"PostToolUse\", \"tool_name\": \"Agent\", \"tool_response\": {\"agentId\": \"../../x\"}, \"transcript_path\": \"C:/nope/a/b.jsonl\", \"session_id\": \"zz\"}",
        "{\"hook_event_name\": \"UserPromptSubmit\", \"prompt\": \"<task-notification><task-id>nope</task-id>\"}",
        "{\"hook_event_name\": \"UserPromptSubmit\", \"prompt\": 3}",
        "{\"hook_event_name\": \"Stop\"}",
    ] {
        assert!(handle(input, &data, &|_, _| None).is_none(), "{input}");
    }
    // Broken rules file, missing folder, or rules switched off: every call goes through.
    let call = pre("Write", json!({"file_path": "E:/x"}), S1);
    assert!(hook(&data, &call).is_some(), "the rule works when the file is fine");
    std::fs::write(guard_dir(&data).join("rules.json"), "{ broken").unwrap();
    assert!(hook(&data, &call).is_none());
    assert!(hook(&tmp("empty"), &call).is_none());
    write_rules(&data, json!([{"id": "b", "enabled": true, "action": "block", "message": "m", "when": {"tool": "*"}}]));
    std::fs::write(guard_dir(&data).join("config.json"), "{\"rules\": false}").unwrap();
    assert!(hook(&data, &call).is_none());
    std::fs::write(guard_dir(&data).join("config.json"), "garbage").unwrap();
    assert_eq!(load_config(&data), Config::default(), "a broken config is the defaults");
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn agents_cannot_modify_rules() {
    let data = tmp("ro");
    write_rules(&data, json!([{"id": "r", "enabled": true, "action": "warn", "message": "m", "when": {"tool": "Bash", "command": "never-matches-xyz"}}]));
    let dir = guard_dir(&data);
    let rules_file = dir.join("rules.json").to_string_lossy().into_owned();
    let before = std::fs::read_to_string(&rules_file).unwrap();
    let msys = {
        let n = rules_file.replace('\\', "/");
        format!("/{}{}", n[..1].to_lowercase(), &n[2..])
    };
    // 1. The hook refuses any agent write aimed at the rules folder, whatever the rules say.
    for (tool, input) in [
        ("Write", json!({"file_path": rules_file, "content": "{}"})),
        ("Edit", json!({"file_path": rules_file.replace('\\', "/"), "old_string": "true", "new_string": "false"})),
        ("Write", json!({"file_path": dir.join("config.json").to_string_lossy(), "content": "{\"rules\":false}"})),
        ("Write", json!({"file_path": dir.join("projects").join("x.json").to_string_lossy(), "content": "{}"})),
        ("Bash", json!({"command": format!("echo '{{}}' > '{msys}'")})),
        ("Bash", json!({"command": format!("sed -i 's/true/false/' \"{}\"", rules_file.replace('\\', "/"))})),
        ("PowerShell", json!({"command": format!("Remove-Item '{rules_file}'")})),
        ("Bash", json!({"command": format!("cd \"{}\" && rm guard/rules.json", data.to_string_lossy().replace('\\', "/"))})),
    ] {
        let out = hook(&data, &pre(tool, input.clone(), S1)).unwrap_or_else(|| panic!("not blocked: {tool} {input}"));
        assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "deny", "{tool} {input}");
        assert!(out["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().contains("can only be changed by the user"));
    }
    assert!(hook(&data, &pre("Read", json!({"file_path": rules_file}), S1)).is_none(), "reading is allowed");
    // Reading through a shell, or a command that merely names the folder, is not a write either.
    for cmd in [format!("cat '{}'", rules_file.replace('\\', "/")), "git add guard/projects/notes.md".to_string(), "rg -n deny guard/".to_string()] {
        assert!(hook(&data, &pre("Bash", json!({"command": cmd}), S1)).is_none(), "{cmd}");
    }
    assert!(hook(&data, &pre("Write", json!({"file_path": data.join("other.json").to_string_lossy()}), S1)).is_none());
    assert_eq!(read_log(&data, 1)[0].rule, "guard-files");

    // 2. The MCP surface is read-only: two tools, both marked read-only, no arguments that write, nothing else answers.
    let defs = mcp_tool_defs();
    let names: Vec<&str> = defs.iter().map(|d| d["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["agent_receipt", "list_rules"]);
    assert!(defs.iter().all(|d| d["annotations"]["readOnlyHint"] == true && d["inputSchema"]["additionalProperties"] == false));
    for name in ["set_rule", "add_rule", "edit_rule", "delete_rule", "enable_rule", "disable_rule", "guard_set_rule", "guard_set_config"] {
        assert_eq!(mcp_call(name, &json!({"key": "global/r", "enabled": false})), ("unknown tool".to_string(), true));
    }
    let (text, err) = mcp_call("list_rules", &json!({"enabled": false, "id": "r"}));
    assert!(err && text.contains("takes no arguments"), "{text}");
    let listed = list_rules_text(&data);
    assert!(listed.contains("- r [ENABLED | warn | global | once per session]") && listed.contains("read-only for agents"), "{listed}");
    assert_eq!(std::fs::read_to_string(&rules_file).unwrap(), before, "nothing above changed the file");
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn hook_delivers_the_receipt_to_the_parent() {
    let base = tmp("receipt");
    let data = base.join("data");
    let proj = base.join("cfg").join("projects").join("E--repo");
    let subs = proj.join(S1).join("subagents");
    std::fs::create_dir_all(&subs).unwrap();
    let transcript = proj.join(format!("{S1}.jsonl"));
    std::fs::write(&transcript, "").unwrap();
    let line = |v: Value| v.to_string();
    let lines = [
        line(json!({"type": "user", "cwd": "E:\\repo", "timestamp": "2026-12-08T04:00:00.000Z", "message": {"content": "go"}})),
        line(json!({"type": "assistant", "message": {"stop_reason": "tool_use", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "npm test"}}]}})),
        // Its output shows that tests ran: an exit 0 alone is no longer a passing test run (receipt.rs).
        line(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": " Tests  3 passed (3)", "is_error": false}]}})),
        line(json!({"type": "assistant", "message": {"stop_reason": "tool_use", "content": [{"type": "tool_use", "id": "t2", "name": "Edit", "input": {"file_path": "E:\\repo\\src\\a.ts"}}]}})),
        line(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t2", "content": "updated"}]}})),
        line(json!({"type": "assistant", "timestamp": "2026-12-08T04:01:05.000Z", "message": {"stop_reason": "end_turn", "content": [{"type": "text", "text": "All green."}]}})),
    ];
    std::fs::write(subs.join("agent-abc123.jsonl"), lines.join("\n")).unwrap();
    let post = |resp: Value| json!({"hook_event_name": "PostToolUse", "tool_name": "Agent", "session_id": S1, "transcript_path": transcript.to_string_lossy(), "cwd": "E:\\repo", "tool_response": resp}).to_string();

    let out = hook(&data, &post(json!({"status": "completed", "agentId": "abc123"}))).unwrap();
    assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PostToolUse");
    let text = out["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert!(text.contains("[Orchestra receipt for subagent abc123"), "{text}");
    assert!(text.contains("WARNING dirty-after-test: 1 code file(s) edited after the last passing run: src/a.ts"), "{text}");
    assert!(text.contains("ended by itself; 2 tool calls, 1m05s"), "{text}");
    assert!(text.lines().count() <= 9);

    // No final text in the transcript (the agent ended through its report tool, or the last line is not flushed yet):
    // "completed" from the harness is a normal end; any other status leaves what the transcript says.
    std::fs::write(subs.join("agent-nofinal.jsonl"), lines[..5].join("\n")).unwrap();
    let text_of = |resp: Value| hook(&data, &post(resp)).unwrap()["hookSpecificOutput"]["additionalContext"].as_str().unwrap().to_string();
    let done = text_of(json!({"status": "completed", "agentId": "nofinal"}));
    assert!(done.contains("ended by itself") && !done.contains("CUT"), "{done}");
    let killed = text_of(json!({"status": "killed", "agentId": "nofinal"}));
    assert!(killed.contains("was CUT"), "{killed}");
    let note_of = |status: &str| {
        let n = json!({"hook_event_name": "UserPromptSubmit", "session_id": S1, "transcript_path": transcript.to_string_lossy(),
            "prompt": format!("<task-notification>\n<task-id>nofinal</task-id>\n<status>{status}</status>\n</task-notification>")});
        hook(&data, &n.to_string()).unwrap()["hookSpecificOutput"]["additionalContext"].as_str().unwrap().to_string()
    };
    assert!(note_of("completed").contains("ended by itself"));
    assert!(note_of("killed").contains("was CUT"));

    // A background launch has no result yet; its receipt goes with the task notification.
    assert!(hook(&data, &post(json!({"isAsync": true, "status": "async_launched", "agentId": "abc123"}))).is_none());
    let note = json!({"hook_event_name": "UserPromptSubmit", "session_id": S1, "transcript_path": transcript.to_string_lossy(),
        "prompt": "<task-notification>\n<task-id>abc123</task-id>\n<status>completed</status>\n</task-notification>"})
    .to_string();
    let out = hook(&data, &note).unwrap();
    assert_eq!(out["hookSpecificOutput"]["hookEventName"], "UserPromptSubmit");
    assert!(out["hookSpecificOutput"]["additionalContext"].as_str().unwrap().contains("dirty-after-test"));
    // An ordinary prompt, another tool, an unknown agent: silence.
    assert!(hook(&data, &json!({"hook_event_name": "UserPromptSubmit", "session_id": S1, "transcript_path": transcript.to_string_lossy(), "prompt": "fix <task-id>abc123</task-id>"}).to_string()).is_none());
    assert!(hook(&data, &post(json!({"status": "completed", "agentId": "zzz"}))).is_none());
    let mut other: Value = serde_json::from_str(&post(json!({"status": "completed", "agentId": "abc123"}))).unwrap();
    other["tool_name"] = json!("Bash");
    assert!(hook(&data, &other.to_string()).is_none());
    // Receipts switched off by the user.
    std::fs::create_dir_all(guard_dir(&data)).unwrap();
    std::fs::write(guard_dir(&data).join("config.json"), "{\"receipts\": false}").unwrap();
    assert!(hook(&data, &post(json!({"status": "completed", "agentId": "abc123"}))).is_none());
    let _ = std::fs::remove_dir_all(&base);
}

// ───────────────────────────── install / remove ─────────────────────────────

#[test]
fn hooks_install_is_reversible_and_keeps_what_is_not_ours() {
    let foreign = json!({"matcher": "Agent|Task|Workflow", "hooks": [{"type": "command", "command": "C:/x/orchestra.exe", "args": ["--si-hook", "C:/data/si"]}]});
    let base = json!({"statusLine": {"type": "command", "command": "powershell x"}, "hooks": {"PreToolUse": [foreign.clone()], "Stop": [{"hooks": [{"type": "command", "command": "other"}]}]}});
    let mut v = base.clone();
    apply_hooks(&mut v, "C:\\Program Files\\Orchestra\\orchestra.exe", "C:\\Users\\a\\AppData\\Roaming\\dev.orchestra.app", true, true);
    let ours = &v["hooks"]["PreToolUse"][1];
    assert_eq!(v["hooks"]["PreToolUse"][0], foreign, "someone else's hook stays first and untouched");
    assert!(ours["matcher"].is_null(), "rules look at every tool");
    assert_eq!(ours["hooks"][0]["command"], "C:/Program Files/Orchestra/orchestra.exe");
    assert_eq!(ours["hooks"][0]["args"], json!(["--guard-hook", "C:/Users/a/AppData/Roaming/dev.orchestra.app"]));
    assert_eq!(v["hooks"]["PostToolUse"][0]["matcher"], "Agent|Task");
    assert_eq!(v["hooks"]["UserPromptSubmit"].as_array().unwrap().len(), 1);
    assert_eq!(v["statusLine"], base["statusLine"]);
    assert!(v["hooks"].get("SubagentStop").is_none(), "SubagentStop is never used: its context goes to the subagent");
    // Idempotent.
    let once = v.clone();
    apply_hooks(&mut v, "C:\\Program Files\\Orchestra\\orchestra.exe", "C:\\Users\\a\\AppData\\Roaming\\dev.orchestra.app", true, true);
    assert_eq!(v, once);
    // Only receipts (rules switch off): no PreToolUse of ours, no process per tool call.
    apply_hooks(&mut v, "o.exe", "d", true, false);
    assert_eq!(v["hooks"]["PreToolUse"], json!([foreign]));
    assert_eq!(v["hooks"]["PostToolUse"].as_array().unwrap().len(), 1);
    // Everything off: exactly what it was.
    apply_hooks(&mut v, "o.exe", "d", false, false);
    assert_eq!(v, base);
    // From nothing and back to nothing.
    let mut v = json!({"statusLine": {"type": "command"}});
    apply_hooks(&mut v, "o.exe", "d", false, true);
    assert_eq!(v["hooks"].as_object().unwrap().len(), 1);
    apply_hooks(&mut v, "o.exe", "d", false, false);
    assert_eq!(v, json!({"statusLine": {"type": "command"}}));
}

#[test]
fn settings_files_follow_the_switches() {
    let data = tmp("settings");
    let bin = data.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let main = bin.join("orchestra-settings.json");
    std::fs::write(&main, "{\n  \"statusLine\": { \"type\": \"command\", \"command\": \"x\" }\n}\n").unwrap();
    let read = |p: &Path| serde_json::from_str::<Value>(&std::fs::read_to_string(p).unwrap()).unwrap();

    // Defaults: receipts on, rules on with no rule yet → PreToolUse too: it keeps agents out of the guard folder
    // before the first rule exists.
    assert_eq!(wanted(&data), (true, true));
    let only = refresh_settings(&data).expect("hooks-only file");
    assert!(read(&main)["hooks"]["PostToolUse"].is_array() && read(&main)["hooks"]["PreToolUse"].is_array());
    assert_eq!(read(&main)["statusLine"]["command"], "x");
    assert!(read(&only)["hooks"]["UserPromptSubmit"].is_array() && read(&only).get("statusLine").is_none());

    // The rules switch off: no PreToolUse.
    save_config(&data, |c| c.rules = false).unwrap();
    assert_eq!(wanted(&data), (true, false));
    refresh_settings(&data);
    assert!(read(&main)["hooks"].get("PreToolUse").is_none());
    save_config(&data, |c| c.rules = true).unwrap();

    // The samples are disabled (or expired): PreToolUse stays, for the guard folder.
    ensure_samples(&data);
    assert_eq!(wanted(&data), (true, true));
    set_rule_enabled(&data, "global/sample-repo-engine", true).unwrap();
    assert_eq!(wanted(&data), (true, true));
    refresh_settings(&data);
    assert!(read(&main)["hooks"]["PreToolUse"].is_array());
    let kept = read(&guard_dir(&data).join("rules.json"));
    assert_eq!(kept["rules"][1]["enabled"], true);
    assert_eq!(kept["rules"][0]["enabled"], false);
    assert_eq!(kept["rules"][1]["message"], serde_json::from_str::<Value>(SAMPLE_RULES).unwrap()["rules"][1]["message"], "the rest of the file is kept");
    assert!(kept["help"].is_string());
    assert!(set_rule_enabled(&data, "global/nope", true).is_err());

    // Both switches off: the hooks are gone from the main file and no hooks-only file is offered.
    save_config(&data, |c| {
        c.receipts = false;
        c.rules = false;
    })
    .unwrap();
    assert_eq!(refresh_settings(&data), None);
    assert_eq!(read(&main), json!({"statusLine": {"type": "command", "command": "x"}}));
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn project_files_are_created_once_per_folder() {
    let data = tmp("proj");
    let folder = data.join("My Game");
    std::fs::create_dir_all(&folder).unwrap();
    let f = add_project(&data, &folder.to_string_lossy()).unwrap();
    assert_eq!(f.file_name().unwrap().to_string_lossy(), "MyGame.json");
    assert_eq!(add_project(&data, &folder.to_string_lossy()).unwrap(), f, "same folder, same file");
    assert!(add_project(&data, "relative/path").is_err());
    assert!(add_project(&data, &data.join("missing").to_string_lossy()).is_err());
    let (rules, errs) = load_rules(&data);
    assert!(errs.is_empty(), "{errs:?}");
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].scope, "MyGame");
    assert!(!rules[0].rule.enabled);
    assert!(is_inside(&norm_path(&folder.join("src").to_string_lossy(), ""), &rules[0].project));
    let _ = std::fs::remove_dir_all(&data);
}

/// Seen in a live run: a note meant for `node --version` also fired on `node --test`. The matcher was right: `command`
/// is searched anywhere in the command line, so a narrow rule has to say what it wants.
#[test]
fn command_regex_is_a_search_and_anchors_narrow_it() {
    let rules = rules_of(json!([
        {"id": "loose", "enabled": true, "action": "warn", "repeat": true, "message": "m", "when": {"tool": "Bash", "command": "(^|[^a-z])node( |$)"}},
        {"id": "narrow", "enabled": true, "action": "warn", "repeat": true, "message": "m", "when": {"tool": "Bash", "command": "^node +--version$"}}
    ]));
    let ids = |cmd: &str| eval(&rules, "Bash", json!({"command": cmd}), "E:/r").warns.into_iter().map(|h| h.id).collect::<Vec<_>>();
    assert_eq!(ids("node --version"), ["loose", "narrow"]);
    assert_eq!(ids("node --test"), ["loose"]);
    assert_eq!(ids("cd x && node --test"), ["loose"]);
    assert_eq!(ids("npm test"), Vec::<String>::new());
}

#[test]
fn with_the_rules_switch_on_and_no_rule_the_hook_still_guards_its_folder_and_is_silent_otherwise() {
    let data = tmp("norules");
    assert!(load_rules(&data).0.is_empty());
    assert_eq!(wanted(&data), (true, true), "PreToolUse is installed with no rule yet");
    let rules_file = guard_dir(&data).join("rules.json").to_string_lossy().into_owned();
    let out = hook(&data, &pre("Write", json!({"file_path": rules_file, "content": "{\"rules\": []}"}), S1)).expect("refused");
    assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "deny");
    assert!(hook(&data, &pre("Bash", json!({"command": "cargo test"}), S1)).is_none(), "no rule: nothing to say");
    assert!(hook(&data, &pre("Read", json!({"file_path": rules_file}), S1)).is_none());
    let _ = std::fs::remove_dir_all(&data);
}
