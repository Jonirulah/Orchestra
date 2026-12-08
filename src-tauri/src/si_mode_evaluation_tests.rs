//! The gaps two independent reviews of the mode found (write barrier, `statusline-setup`, notes vs code, what lifts
//! "unvalidated", empty blind consults, `avail=`). Black-box like the formality tests (a child module of them, so it
//! shares their transcript builder): only the hook's entry points, so they also run against the code before the change.

use super::*;

// ---------- helpers ----------

/// A Second Opinion first line EXACTLY as the server writes it: the tag opens the line, the counts follow its `]`, then
/// the notes (the effort first). Then the advisors' text.
fn so_line(tag: &str, counts: &str, notes: &str) -> String {
    format!("[context_used={tag}] {counts} · {notes}\n\n## advisor-a (model-a) — 7.4 s\n\nLooks right.\n\n---\n\n## advisor-b (model-b) — 9.1 s\n\nOne objection.")
}
/// Notes copied from the server's rehearsals (rel-060 with so-a merged).
const NO_DELTA: &str = "effort default · context blind (chosen by the agent) · thread luna-726d0b · blind: no transcript · NO DELTA SENT: nothing differs from base_ref c360570db2 (c360570db2): if you committed your changes, pass base_ref = the commit before them, or attach the files; base chosen by the agent";
const WITH_DELTA: &str = "effort default · context blind (chosen by the agent) · ONE model family only (openai): the panel ran with what there is";
const FOLLOW: &str = "effort high · thread luna-726d0b";

fn data_dirs(base: &Path) -> [PathBuf; 3] {
    [base.join("si"), base.join("bin"), base.join("guard")]
}

/// A PreToolUse call of a tool, as Claude Code sends it, with the transcript path pointing at nothing (the barrier
/// needs none).
fn pre_in(base: &Path, tool: &str, tool_input: Value, cwd: &Path) -> Value {
    json!({ "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": tool_input, "tool_use_id": "toolu_w1",
        "session_id": SESSION, "transcript_path": base.join("missing.jsonl").to_string_lossy(), "cwd": cwd.to_string_lossy(),
        "permission_mode": "default", "orchestra_pane": PANE })
}
fn denied(out: &Option<Value>) -> bool {
    out.as_ref().is_some_and(|o| o["hookSpecificOutput"]["permissionDecision"] == "deny")
}
fn shell(base: &Path, tool: &str, cmd: &str, cwd: &Path) -> Option<Value> {
    hook_decide(&pre_in(base, tool, json!({ "command": cmd, "description": "x" }), cwd), &base.join("si"))
}
fn file_tool(base: &Path, tool: &str, path: &str, cwd: &Path) -> Option<Value> {
    let input = match tool {
        "NotebookEdit" => json!({ "notebook_path": path, "new_source": "x" }),
        "Write" => json!({ "file_path": path, "content": "{}" }),
        "MultiEdit" => json!({ "file_path": path, "edits": [{ "old_string": "a", "new_string": "b" }] }),
        _ => json!({ "file_path": path, "old_string": "a", "new_string": "b" }),
    };
    hook_decide(&pre_in(base, tool, input, cwd), &base.join("si"))
}
/// `C:\x\y` -> `/c/x/y` (Git Bash).
fn msys(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    match s.as_bytes() {
        [d, b':', ..] => format!("/{}{}", (*d as char).to_ascii_lowercase(), &s[2..]),
        _ => s,
    }
}
/// The part of `p` under the user's profile folder, when it is under it (the temp folder usually is).
fn under_profile(p: &Path) -> Option<String> {
    let home = std::env::var("USERPROFILE").ok().filter(|h| !h.is_empty())?;
    let s = p.to_string_lossy().to_string();
    (s.len() > home.len() && s[..home.len()].eq_ignore_ascii_case(&home)).then(|| s[home.len() + 1..].to_string())
}

// ---------- fix 1: the write barrier ----------

#[test]
fn fix1_writes_into_orchestras_own_folders_are_refused() {
    let base = base_with("barrier", Level::Consult);
    let cwd = base.join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    let [si, bin, guard] = data_dirs(&base);
    let cfg_file = si.join("config.json");
    let c = cfg_file.to_string_lossy().to_string();
    let fwd = c.replace('\\', "/");
    let b = base.to_string_lossy().to_string();
    // File tools, by resolved path: absolute, relative to cwd, other case, other slashes, `\\?\`, Git Bash, `..`.
    let mut file_paths = vec![
        c.clone(),
        fwd.clone(),
        c.to_uppercase(),
        "../si/config.json".to_string(),
        "..\\SI\\Config.json".to_string(),
        format!("\\\\?\\{c}"),
        msys(&cfg_file),
        format!("{b}/bin/../si/config.json"),
        bin.join("orchestra.exe").to_string_lossy().to_string(),
        guard.join("rules.json").to_string_lossy().to_string(),
        si.join("unvalidated").join(format!("{PANE}.json")).to_string_lossy().to_string(),
        si.to_string_lossy().to_string(),
    ];
    if let Some(rel) = under_profile(&cfg_file) {
        file_paths.push(format!("~/{}", rel.replace('\\', "/")));
        file_paths.push(format!("%USERPROFILE%\\{rel}"));
        file_paths.push(format!("$HOME/{}", rel.replace('\\', "/")));
    }
    for tool in ["Write", "Edit", "MultiEdit", "NotebookEdit"] {
        for p in &file_paths {
            assert!(denied(&file_tool(&base, tool, p, &cwd)), "{tool} into {p} must be refused");
        }
    }
    // Shell: write targets and destructive verbs that resolve inside.
    let mut cmds: Vec<(&str, String)> = vec![
        ("Bash", format!("echo '{{\"panes\":{{}}}}' > {fwd}")),
        ("Bash", format!("echo x>>\"{fwd}\"")),
        ("Bash", format!("cat > '{fwd}' <<'EOF'\n{{\"panes\": {{}}}}\nEOF")),
        ("Bash", format!("rm -f {fwd}")),
        ("Bash", format!("rm -rf {}", b.replace('\\', "/"))),
        ("Bash", format!("mv {fwd} /tmp/old.json")),
        ("Bash", format!("cp /tmp/empty.json {fwd}")),
        ("Bash", format!("sed -i 's/consult/off/' {fwd}")),
        ("Bash", format!("truncate -s 0 {fwd}")),
        ("Bash", format!("echo x | tee {}/bin/x.cmd", b.replace('\\', "/"))),
        ("Bash", format!("git checkout -- {fwd}")),
        ("Bash", format!("cd {}/si && rm config.json", b.replace('\\', "/"))),
        ("Bash", format!("ls && printf '{{}}' > {}", msys(&cfg_file))),
        ("Bash", "printf '{}' > ../si/config.json".to_string()),
        ("PowerShell", format!("Set-Content -Path \"{c}\" -Value '{{}}'")),
        ("PowerShell", format!("'{{}}' | Out-File -FilePath '{c}' -Encoding utf8")),
        ("PowerShell", format!("Remove-Item -Recurse -Force '{}'", guard.to_string_lossy())),
        ("PowerShell", format!("Copy-Item C:\\temp\\x.json -Destination \"{c}\"")),
        ("PowerShell", format!("New-Item -ItemType File -Path '{c}' -Force")),
        ("PowerShell", format!("Move-Item '{c}' C:\\temp\\x.json")),
        ("PowerShell", format!("Add-Content {c} 'x'")),
    ];
    if let Some(rel) = under_profile(&cfg_file) {
        cmds.push(("PowerShell", format!("Set-Content \"$env:USERPROFILE\\{rel}\" '{{}}'")));
        cmds.push(("Bash", format!("echo '{{}}' > ~/{}", rel.replace('\\', "/"))));
        cmds.push(("Bash", format!("echo '{{}}' > \"$HOME/{}\"", rel.replace('\\', "/"))));
    }
    for (tool, cmd) in &cmds {
        assert!(denied(&shell(&base, tool, cmd, &cwd)), "{tool} `{cmd}` must be refused");
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn fix1_reads_and_commands_that_only_name_the_folder_pass() {
    let base = base_with("barrier-read", Level::Consult);
    let cwd = base.join("work");
    std::fs::create_dir_all(cwd.join("guard").join("projects")).unwrap();
    let [si, _, guard] = data_dirs(&base);
    let log = si.join("hook.log").to_string_lossy().replace('\\', "/");
    let b = base.to_string_lossy().replace('\\', "/");
    let reads: Vec<(&str, String)> = vec![
        ("Bash", format!("cat {log}")),
        ("Bash", format!("tail -n 5 \"{log}\" | grep deny")),
        ("Bash", format!("rg -n consult {}/guard/", b)),
        ("Bash", format!("cp {log} /tmp/hook-copy.log")),
        ("Bash", format!("ls -la {b}/bin")),
        ("Bash", "git add guard/projects/a.rs && git commit -m \"guard/projects: tidy\"".to_string()),
        ("Bash", format!("echo done > {b}/si-a/out.txt")),
        ("Bash", format!("echo done > {b}/sim/out.txt")),
        ("Bash", "echo done > guard/projects/notes.txt".to_string()),
        ("Bash", format!("diff {log} {b}/other.log > /tmp/d.txt")),
        ("PowerShell", format!("Get-Content '{}' -Tail 5", si.join("hook.log").to_string_lossy())),
        ("PowerShell", format!("Select-String -Path '{}\\*.json' -Pattern level", guard.to_string_lossy())),
        ("PowerShell", format!("Copy-Item '{}' -Destination C:\\temp\\x.json", si.join("config.json").to_string_lossy())),
    ];
    for (tool, cmd) in &reads {
        assert!(shell(&base, tool, cmd, &cwd).is_none(), "{tool} `{cmd}` only reads or names the folder");
    }
    for (tool, p) in [("Read", si.join("config.json")), ("Write", base.join("si-a").join("x.rs")), ("Edit", base.join("other").join("x.rs")), ("Write", cwd.join("guard").join("projects").join("a.rs"))] {
        let input = json!({ "file_path": p.to_string_lossy(), "content": "x", "old_string": "a", "new_string": "b" });
        assert!(hook_decide(&pre_in(&base, tool, input, &cwd), &si).is_none(), "{tool} {p:?}");
    }
    // Allowed calls cost no transcript read and leave no trace: no log line.
    assert!(log_lines(&base).is_empty(), "an allowed write or shell call leaves no log line: {:?}", log_lines(&base));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn fix1_the_barrier_holds_inside_subagents_and_for_panes_whose_level_is_off() {
    for level in [Level::Max, Level::Off] {
        let base = base_with("barrier-off", level);
        let cwd = base.join("work");
        let c = base.join("si").join("config.json").to_string_lossy().to_string();
        // A pane whose level is off now (its session still has the hook), and a subagent of a pane in the mode.
        assert!(denied(&file_tool(&base, "Write", &c, &cwd)), "level {level:?}");
        let mut sub = pre_in(&base, "Bash", json!({ "command": format!("echo '{{}}' > '{c}'") }), &cwd);
        sub["agent_id"] = json!("a-sub-1");
        sub["agent_type"] = json!("general-purpose");
        let out = hook_decide(&sub, &base.join("si"));
        assert!(denied(&out), "subagent, level {level:?}");
        // The agent gets a generic reason with a code; the detail is in the hook log only.
        let reason = out.unwrap()["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().to_string();
        assert!(reason.contains("SI-P1") && !reason.contains("config.json") && !reason.contains(&base.to_string_lossy().to_string()), "{reason}");
        let line = last_log(&base);
        assert_eq!((line["event"].as_str(), line["decision"].as_str(), line["code"].as_str()), (Some("PreToolUse"), Some("deny"), Some("SI-P1")), "{line}");
        assert!(line["detail"].as_str().unwrap_or("").contains("si/config.json"), "{line}");
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[test]
fn fix1_the_settings_send_write_and_shell_calls_to_the_hook() {
    let v = hooks_json(Path::new("C:/o/orchestra.exe"), Path::new("C:/data/si"));
    let m = v["PreToolUse"][0]["matcher"].as_str().unwrap().to_string();
    let tools: Vec<&str> = m.split('|').collect();
    for t in ["Agent", "Task", "Workflow", "Write", "Edit", "MultiEdit", "NotebookEdit", "Bash", "PowerShell"] {
        assert!(tools.contains(&t), "{t} not in {m}");
    }
}

// ---------- fix 2: statusline-setup can edit ----------

#[test]
fn fix2_launching_statusline_setup_is_work() {
    let base = base_with("statusline", Level::Consult);
    let mut tx = Tx::new();
    let input = json!({ "subagent_type": "statusline-setup", "prompt": "set it up" });
    tx.call("a1", "Agent", input.clone());
    let mut ev = json!({ "hook_event_name": "PreToolUse", "tool_name": "Agent", "tool_input": input, "tool_use_id": "a1" });
    ev["cwd"] = json!(base.to_string_lossy());
    let out = hook(&base, ev, &tx);
    assert!(denied(&out), "statusline-setup has Edit: launching it needs the plan consulted: {out:?}");
    let _ = std::fs::remove_dir_all(&base);
}

// ---------- fix 3: notes vs code ----------

#[test]
fn fix3_source_files_named_state_are_code() {
    let base = base_with("state", Level::Consult);
    let after = |path: &str| {
        let mut tx = Tx::new();
        tx.edit("e1", "src/net/proto.rs").consult("c1", ASK, json!({ "question": "ok?" }), &answer("continue by=agent", ONE)).edit("e2", path).say("Done.");
        hook(&base, stop_input(false), &tx)
    };
    for code in ["src/state.rs", "src/_state.ts", "src/lib/state.svelte.ts", "app/estado.py", "src/_estado_machine.go", "src\\State.RS"] {
        let out = after(code);
        assert!(out.as_ref().is_some_and(|o| o["decision"] == "block"), "{code} edited after the consult: the consult is stale ({out:?})");
    }
    for note in ["_estado.md", "docs/state.json", "_state", "estado.yaml", "notes/_state.toml", "E:\\repo\\_estado.json", "STATE.txt"] {
        assert!(after(note).is_none(), "{note} is a note: the consult before it still counts");
    }
    let _ = std::fs::remove_dir_all(&base);
}

// ---------- fix 4: what lifts "unvalidated" ----------

#[test]
fn fix4_the_mark_is_lifted_only_by_a_consult_that_meets_the_level() {
    let base = base_with("lift", Level::Max);
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs").say("Changed it.");
    let out = hook(&base, stop_input(false), &tx).expect("held once");
    tx.feedback(out["reason"].as_str().unwrap()).say("Finishing.");
    assert!(hook(&base, stop_input(true), &tx).is_none());
    assert_eq!(scanned(&base, &tx)["state"], "unvalidated");
    // A later turn: one advisor about something else. Max is a panel of two families, blind, and a follow-up.
    tx.prompt("p2", "what is 2+2?").later();
    tx.consult("c1", ASK, json!({ "question": "is 4 right?" }), &so_line("continue by=agent", "families=1 answered=1 failed=0 cross=0 truncated=0 avail=2 delta=0", FOLLOW)).say("4.");
    assert!(hook(&base, stop_input(false), &tx).is_none());
    assert!(base.join("si").join("unvalidated").join(format!("{PANE}.json")).exists(), "an unrelated consult below the level does not lift the mark");
    assert_eq!(scanned(&base, &tx)["state"], "unvalidated");
    // A turn whose consults meet max: lifted.
    tx.prompt("p3", "review the earlier change");
    tx.consult("c2", PANEL, json!({ "question": "review", "context": "blind" }), &so_line("blind by=agent", "families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=2", WITH_DELTA))
        .consult("c3", PANEL, json!({ "follow_up": "t-1", "question": "evidence" }), &so_line("continue by=agent", "families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0", FOLLOW))
        .say("Reviewed.");
    assert!(hook(&base, stop_input(false), &tx).is_none());
    assert!(!base.join("si").join("unvalidated").join(format!("{PANE}.json")).exists(), "a consult that meets the level lifts it");
    assert_ne!(scanned(&base, &tx)["state"], "unvalidated");
    let _ = std::fs::remove_dir_all(&base);
}

// ---------- fix 5: an empty blind is not cold; avail= ----------

fn max_with(blind_counts: &str, blind_notes: &str) -> Tx {
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs")
        .consult("c1", PANEL, json!({ "question": "q", "context": "blind" }), &so_line("blind by=agent", blind_counts, blind_notes))
        .consult("c2", PANEL, json!({ "follow_up": "t-1", "question": "evidence" }), &so_line("continue by=agent", "families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0", FOLLOW));
    tx
}

#[test]
fn fix5_an_empty_blind_after_code_changes_is_not_cold() {
    let tx = max_with("families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0", NO_DELTA);
    let d = at_stop(Level::Max, &tx);
    assert!(holds(&d), "a blind advisor that got no file did not review the change: {d:?}");
    let why = reason_text(&d);
    assert!(why.contains("base_ref") && why.contains("committed"), "the agent is told how to fix it in one step: {why}");
    assert_eq!(shown(Level::Max, &tx)["unmet"], "cold");
    // One blind member of the panel, empty: the same.
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs")
        .consult("c1", PANEL, json!({ "question": "q" }), &so_line("continue+blind_one by=default", "families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0", NO_DELTA))
        .consult("c2", PANEL, json!({ "follow_up": "t-1", "question": "evidence" }), &so_line("continue by=agent", "families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0", FOLLOW));
    assert!(holds(&at_stop(Level::Max, &tx)));
    // Through the hook too.
    let base = base_with("empty-blind", Level::Max);
    let tx = max_with("families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0", NO_DELTA);
    assert!(hook(&base, stop_input(false), &tx).is_some_and(|o| o["decision"] == "block"));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn fix5_a_blind_that_got_files_or_says_nothing_about_it_is_cold() {
    // delta >= 1: cold.
    assert!(passes(&at_stop(Level::Max, &max_with("families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=3", WITH_DELTA))));
    // No delta token (an older server, another agent's adapter): today's behaviour, never unmet for a missing token.
    assert!(passes(&at_stop(Level::Max, &max_with("families=2 answered=2 failed=0 cross=0 truncated=0 avail=2", "effort high · thread t-1"))));
    assert!(passes(&at_stop(Level::Max, &max_with("families=2 answered=2 failed=0 cross=0 truncated=0", "thread t-1"))));
    // delta=0 in a turn that changed no code (a plan reviewed before any edit; risk = long work): cold.
    let mut tx = Tx::new();
    for i in 0..LONG_WORK_CALLS {
        let id = format!("b{i}");
        tx.call(&id, "Bash", json!({ "command": "ls src" })).ok(&id, "a.rs");
    }
    tx.consult("c1", PANEL, json!({ "question": "plan", "context": "blind" }), &so_line("blind by=agent", "families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0", NO_DELTA))
        .consult("c2", PANEL, json!({ "follow_up": "t-1", "question": "evidence" }), &so_line("continue by=agent", "families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0", FOLLOW));
    assert!(passes(&at_stop(Level::Max, &tx)), "{:?}", at_stop(Level::Max, &tx));
}

#[test]
fn fix5_avail_says_whether_one_family_is_all_there_is() {
    let debate = |counts: &str| {
        let mut tx = Tx::new();
        tx.edit("e1", "src/net/proto.rs").consult("c1", PANEL, json!({ "question": "q" }), &so_line("continue by=default", counts, FOLLOW));
        at_stop(Level::Debate, &tx)
    };
    // Two families usable, the panel brought one: not a debate.
    let d = debate("families=1 answered=1 failed=0 cross=0 truncated=0 avail=2 delta=0");
    assert!(holds(&d), "avail=2 and one family answered: {d:?}");
    // One family usable (a member failed): that is all there is.
    let d = debate("families=1 answered=1 failed=1 cross=0 truncated=0 avail=1 delta=0");
    assert!(passes(&d), "avail=1: one family is all there is: {d:?}");
    // No avail token: today's inference (Second Opinion's own panel, nobody failed, one family).
    assert!(passes(&debate("families=1 answered=1 failed=0 cross=0 truncated=0")));
    assert!(holds(&debate("families=1 answered=1 failed=1 cross=0 truncated=0")));
    // Two families answered: a debate whatever avail says.
    assert!(passes(&debate("families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0")));
}

#[test]
fn fix5_first_lines_copied_from_the_servers_rehearsals() {
    // Verbatim from the Second Opinion server's rehearsals (rel-060 with so-a merged).
    let empty = "[context_used=blind by=agent] families=1 answered=1 failed=0 cross=0 truncated=0 avail=1 delta=0 · effort default · context blind (chosen by the agent) · thread luna-726d0b · blind: no transcript · NO DELTA SENT: nothing differs from base_ref c360570db2 (c360570db2): if you committed your changes, pass base_ref = the commit before them, or attach the files; base chosen by the agent\n\n## luna — 5.0 s\n\nNothing to review.";
    let panel = "[context_used=blind by=agent] families=1 answered=2 failed=0 cross=1 truncated=0 avail=1 delta=3 · effort default · context blind (chosen by the agent) · ONE model family only (openai): …\n\n## a — 6.0 s\n\nok";
    let follow = "[context_used=continue by=agent] families=1 answered=2 failed=0 cross=0 truncated=0 avail=1 delta=0 · effort default · thread luna-726d0b\n\nok";
    let run = |blind: &str| {
        let mut tx = Tx::new();
        tx.edit("e1", "src/net/proto.rs")
            .consult("c1", PANEL, json!({ "question": "q", "context": "blind", "rounds": 1 }), blind)
            .consult("c2", PANEL, json!({ "follow_up": "luna-726d0b", "question": "evidence" }), follow);
        at_stop(Level::Max, &tx)
    };
    assert!(holds(&run(empty)), "the empty blind of the rehearsal reviewed nothing");
    assert!(passes(&run(panel)), "the blind panel got 3 files, one family is all there is: {:?}", run(panel));
}

// ---------- si-tree: the right reason for a blind consult that does not count ----------

#[test]
fn tree_hint_a_stale_empty_blind_is_told_it_came_before_the_change() {
    // The blind consult got no file AND a code change came after it: the reason is the order, not a commit.
    let mut tx = Tx::new();
    tx.edit("e1", "src/net/proto.rs")
        .consult("c1", PANEL, json!({ "question": "q", "context": "blind" }), &so_line("blind by=agent", "families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0", NO_DELTA))
        .edit("e2", "src/net/wire.rs")
        .consult("c2", PANEL, json!({ "follow_up": "t-1", "question": "evidence" }), &so_line("continue by=agent", "families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0", FOLLOW));
    let why = reason_text(&at_stop(Level::Max, &tx));
    assert!(!why.contains("base_ref"), "a stale blind consult is not an empty diff problem: {why}");
    assert!(why.contains("blind consult came before your last code change"), "the agent is told the real reason: {why}");
    // The empty blind that IS after the last change keeps the one-step fix.
    let tx = max_with("families=2 answered=2 failed=0 cross=0 truncated=0 avail=2 delta=0", NO_DELTA);
    assert!(reason_text(&at_stop(Level::Max, &tx)).contains("base_ref"));
}

#[test]
fn tree_matcher_is_an_exact_list() {
    // Claude Code reads a matcher made only of letters, digits, `_`, `-`, spaces, `,` and `|` as a list of EXACT names
    // (code.claude.com/docs/en/hooks): `TodoWrite` or `TaskOutput` never start the hook. Keep it that way.
    assert!(PRE_TOOL_MATCHER.chars().all(|c| c.is_ascii_alphanumeric() || c == '|'), "{PRE_TOOL_MATCHER}");
}
