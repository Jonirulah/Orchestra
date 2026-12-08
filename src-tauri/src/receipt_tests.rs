//! Tests of receipt.rs: receipts from fixture transcripts (the line shapes are the ones Claude Code 2.1.339 writes in
//! `<session>/subagents/agent-<id>.jsonl`).

use super::*;
use serde_json::json;

const ROOT: &str = "E:/repo";

/// Builds a fixture transcript line by line.
struct T {
    lines: Vec<String>,
    n: u32,
    secs: u32,
}

impl T {
    fn new() -> Self {
        let mut t = T { lines: vec![], n: 0, secs: 0 };
        t.push(json!({"type": "user", "isSidechain": true, "agentId": "a1", "cwd": "E:\\repo", "message": {"role": "user", "content": "Do the task."}}));
        t
    }
    fn push(&mut self, mut v: Value) {
        self.secs += 7;
        v["timestamp"] = json!(format!("2026-12-08T04:{:02}:{:02}.000Z", self.secs / 60, self.secs % 60));
        self.lines.push(v.to_string());
    }
    /// A tool call without its result (the agent was cut there).
    fn call(&mut self, name: &str, input: Value) -> String {
        self.n += 1;
        let id = format!("toolu_{}", self.n);
        self.push(json!({"type": "assistant", "message": {"role": "assistant", "stop_reason": "tool_use", "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}}));
        id
    }
    fn result(&mut self, id: &str, text: &str, is_error: bool) {
        self.push(json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text, "is_error": is_error}]}}));
    }
    fn sh(&mut self, cmd: &str, exit: i32, out: &str) -> &mut Self {
        let id = self.call("Bash", json!({"command": cmd}));
        if exit == 0 {
            self.result(&id, out, false);
        } else {
            self.result(&id, &format!("Exit code {exit}\n{out}"), true);
        }
        self
    }
    fn edit(&mut self, path: &str) -> &mut Self {
        let id = self.call("Edit", json!({"file_path": path, "old_string": "a", "new_string": "b"}));
        self.result(&id, "The file has been updated successfully.", false);
        self
    }
    fn write(&mut self, path: &str) -> &mut Self {
        let id = self.call("Write", json!({"file_path": path, "content": "x"}));
        self.result(&id, "File created successfully", false);
        self
    }
    fn done(&mut self, text: &str) -> &mut Self {
        self.push(json!({"type": "assistant", "message": {"role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": text}]}}));
        self
    }
    fn receipt(&self) -> Receipt {
        compute(&self.lines.join("\n"), &ctx())
    }
}

fn ctx() -> Ctx {
    Ctx { agent: "a1".into(), root: ROOT.into(), allowed: vec!["C:/Temp".into()], home: "C:\\Users\\ana".into(), users: vec!["ana".into()], ..Default::default() }
}

fn has(r: &Receipt, w: &str) -> bool {
    r.warnings.iter().any(|x| x == w)
}

#[test]
fn passing_run_after_the_edits_is_clean() {
    let mut t = T::new();
    t.edit("E:\\repo\\src\\a.rs").sh("cargo test --bins", 0, "test result: ok. 12 passed; 0 failed").done("Tests green.");
    let r = t.receipt();
    assert_eq!(r.ended, "self");
    assert_eq!((r.runs_total, r.runs_passed, r.runs_failed, r.runs_unknown), (1, 1, 0, 0));
    let last = r.last_run.clone().unwrap();
    assert_eq!((last.cmd.as_str(), last.kind.as_str(), last.outcome.as_str(), last.exit, last.masked), ("cargo test --bins", "test", "pass", Some(0), false));
    assert_eq!(r.code_edits, 1);
    assert!(r.dirty_after_test.is_empty() && r.outside.is_empty() && r.failed_unretried.is_empty());
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(r.tool_calls, 2);
    assert_eq!(r.duration_secs, Some(35));
    let text = render(&r);
    assert!(text.contains("ended by itself; 2 tool calls, 35s"), "{text}");
    assert!(text.contains("1 run(s): 1 passed, 0 failed, 0 unknown. Last: `cargo test --bins` (exit 0)"), "{text}");
    assert!(text.contains("exit 0 is not coverage"));
    assert!(!text.contains("WARNING"), "{text}");
}

#[test]
fn failing_run_never_retried_is_reported() {
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").sh("cd /e/repo && npm test", 1, "not ok 3 - parses\n# fail 1").done("All tests pass.");
    let r = t.receipt();
    assert_eq!((r.runs_passed, r.runs_failed), (0, 1));
    let last = r.last_run.clone().unwrap();
    assert_eq!((last.cmd.as_str(), last.outcome.as_str(), last.exit), ("npm test", "fail", Some(1)));
    assert!(has(&r, "last-run-failed") && has(&r, "failed-unretried") && has(&r, "dirty-after-test"), "{:?}", r.warnings);
    assert_eq!(r.failed_unretried, vec![FailedCmd { cmd: "npm test".into(), exit: Some(1) }]);
    let text = render(&r);
    assert!(text.contains("WARNING last-run-failed"), "{text}");
    assert!(text.contains("`npm test` (FAILED, exit 1)"), "{text}");
    assert!(text.contains("and no run passed after them: src/a.rs"), "{text}");
}

#[test]
fn edit_after_the_last_passing_test_is_dirty() {
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs")
        .sh("cargo test", 0, "test result: ok.")
        .edit("E:/repo/src/b.rs")
        .edit("E:/repo/docs/NOTES.md")
        .write("E:/repo/_estado.json")
        .done("Tests green, done.");
    let r = t.receipt();
    assert!(has(&r, "dirty-after-test"));
    assert_eq!(r.dirty_after_test, vec!["src/b.rs".to_string()], "notes and state files do not count");
    assert_eq!(r.dirty_count, 1);
    assert_eq!(r.code_edits, 2);
    assert!(!has(&r, "last-run-failed") && !has(&r, "cut"));
    assert!(render(&r).contains("WARNING dirty-after-test: 1 code file(s) edited after the last passing run: src/b.rs"));
}

#[test]
fn a_passing_build_does_not_clear_edits_made_after_the_tests() {
    let mut t = T::new();
    t.sh("cargo test", 0, "ok").edit("E:/repo/src/a.rs").sh("cargo build", 0, "Finished").done("ok");
    let r = t.receipt();
    assert_eq!(r.dirty_after_test, vec!["src/a.rs".to_string()]);
    // With builds only, a passing build is the reference.
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").sh("cargo build", 0, "Finished").done("ok");
    assert!(t.receipt().dirty_after_test.is_empty());
}

#[test]
fn shell_edits_count_too() {
    let mut t = T::new();
    t.sh("cargo test", 0, "ok").sh("sed -i 's/a/b/' src/lib.rs", 0, "").sh("echo '// x' >> src/main.rs", 0, "").done("ok");
    let r = t.receipt();
    assert_eq!(r.dirty_after_test, vec!["src/lib.rs".to_string(), "src/main.rs".to_string()]);
}

#[test]
fn writes_outside_the_working_tree_are_listed() {
    let mut t = T::new();
    t.write("D:\\other\\x.txt")
        .write("C:\\Temp\\scratch\\tmp.py")
        .write("E:/repo/src/in.rs")
        .write("relative/also_in.rs")
        .sh("echo hi > /d/out/log.txt", 0, "")
        .sh("echo hi > /dev/null 2>&1", 0, "")
        .write("C:\\Users\\ana\\notes\\secret.rs")
        .done("ok");
    let r = t.receipt();
    assert!(has(&r, "outside-writes"));
    assert_eq!(r.outside_count, 3, "{:?}", r.outside);
    assert!(r.outside[0].starts_with("D:") && r.outside[0].ends_with("x.txt"), "{:?}", r.outside);
    assert!(r.outside[1].to_lowercase().starts_with("d:") && r.outside[1].ends_with("log.txt"), "{:?}", r.outside);
    assert!(r.outside[2].starts_with('~') && !r.outside[2].contains("ana"), "home is masked: {:?}", r.outside);
    assert!(render(&r).contains("WARNING 3 file(s) written outside the working tree"));
}

#[test]
fn an_agent_cut_mid_work_is_flagged() {
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs");
    t.call("Bash", json!({"command": "cargo test"}));
    let r = t.receipt();
    assert_eq!(r.ended, "cut");
    assert!(has(&r, "cut"));
    assert_eq!((r.runs_total, r.runs_unknown), (1, 1), "a run with no result is unknown, never passed");
    assert!(render(&r).contains("WARNING: was CUT"));
    // Cut right after a tool result (no final answer) is also cut.
    let mut t = T::new();
    t.sh("cargo test", 0, "ok");
    assert_eq!(t.receipt().ended, "cut");
    // Stopped by the output limit.
    let mut t = T::new();
    t.push(json!({"type": "assistant", "message": {"stop_reason": "max_tokens", "content": [{"type": "text", "text": "I was saying"}]}}));
    assert_eq!(t.receipt().ended, "cut");
    // Still being written.
    let mut c = ctx();
    c.running = true;
    assert_eq!(compute(&t.lines.join("\n"), &c).ended, "running");
}

#[test]
fn unknown_commands_are_not_recognised_never_passed() {
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").sh("./deploy.sh --dry", 0, "ok").sh("my-tool verify-everything", 0, "all good").sh("ls -la", 0, "").done("Verified, all tests pass.");
    let r = t.receipt();
    assert_eq!(r.runs_total, 0);
    assert_eq!(r.unrecognised, 2, "ls is a probe, the other two are unknown");
    assert!(has(&r, "no-tests"));
    assert!(r.last_run.is_none());
    let text = render(&r);
    assert!(text.contains("WARNING: no test or build command recognised, and 1 code file(s) were edited"), "{text}");
    assert!(text.contains("2 other shell command(s) not recognised as test/build (not counted as passed)"), "{text}");
    assert!(!text.contains("passed,"), "{text}");
}

#[test]
fn user_patterns_extend_the_recognised_commands() {
    let mut t = T::new();
    t.sh("./deploy.sh --dry", 0, "ok").done("ok");
    let mut c = ctx();
    c.extra_tests = vec![r"deploy\.sh --dry".into(), "(broken".into()];
    let r = compute(&t.lines.join("\n"), &c);
    assert_eq!((r.runs_total, r.runs_passed, r.unrecognised), (1, 1, 0));
}

#[test]
fn an_exit_code_hidden_by_a_pipe_is_not_trusted() {
    // Pipe + pass marker in the output.
    let mut t = T::new();
    t.sh("cargo test --bins 2>&1 | tail -5", 0, "test result: ok. 40 passed; 0 failed").done("ok");
    let last = t.receipt().last_run.unwrap();
    assert_eq!((last.outcome.as_str(), last.masked, last.exit, last.cmd.as_str()), ("pass", true, None, "cargo test --bins"));
    // Pipe + failure marker: exit 0 of `tail` does not make it pass.
    let mut t = T::new();
    t.sh("cargo test 2>&1 | tail -5", 0, "test result: FAILED. 39 passed; 1 failed").done("Tests green.");
    let r = t.receipt();
    assert_eq!(r.last_run.clone().unwrap().outcome, "fail");
    assert!(has(&r, "last-run-failed"));
    assert!(render(&r).contains("FAILED according to its output"));
    // Pipe and nothing recognisable: unknown.
    let mut t = T::new();
    t.sh("npm test | grep -c ok", 0, "17").done("ok");
    let r = t.receipt();
    assert_eq!(r.last_run.clone().unwrap().outcome, "unknown");
    assert!(has(&r, "exit-masked"));
    assert!(render(&r).contains("result UNKNOWN"));
    // `;` and `|| true` mask it as well; `&&` to the end does not.
    for (cmd, masked) in [("cargo test; echo done", true), ("cargo test || true", true), ("cd x && cargo test && echo ok", false), ("cargo test &", true)] {
        let mut t = T::new();
        t.sh(cmd, 0, "").done("ok");
        assert_eq!(t.receipt().last_run.unwrap().masked, masked, "{cmd}");
    }
    // Background run: unknown.
    let mut t = T::new();
    let id = t.call("Bash", json!({"command": "cargo test", "run_in_background": true}));
    t.result(&id, "Command running in background with ID: b1", false);
    t.done("ok");
    assert_eq!(t.receipt().last_run.unwrap().outcome, "unknown");
}

#[test]
fn a_failure_retried_successfully_is_not_reported_and_probes_are_ignored() {
    let mut t = T::new();
    t.sh("npm test", 1, "1 failing")
        .edit("E:/repo/src/a.ts")
        .sh("cd /e/repo && npm test 2>&1", 0, "ok")
        .sh("grep -rn foo src", 1, "")
        .sh("git diff --quiet", 1, "")
        .sh("cargo clippy --bins", 101, "error: could not compile")
        .sh("node scripts/gen.mjs", 2, "boom")
        .done("ok");
    let r = t.receipt();
    let cmds: Vec<&str> = r.failed_unretried.iter().map(|f| f.cmd.as_str()).collect();
    assert_eq!(cmds, vec!["cargo clippy --bins", "node scripts/gen.mjs"]);
    assert_eq!(r.failed_unretried[0].exit, Some(101));
    assert_eq!((r.runs_total, r.runs_passed, r.runs_failed), (3, 1, 2));
    assert!(has(&r, "last-run-failed"), "clippy was the last recognised run");
}

#[test]
fn git_operations_are_counted_and_dangerous_ones_flagged() {
    let mut t = T::new();
    t.sh("git add -A && git commit -m \"x\"", 0, "")
        .sh("git commit --amend --no-verify -m y", 0, "")
        .sh("git -C /e/repo push --force origin main", 0, "")
        .sh("git reset --hard HEAD~1", 0, "")
        .sh("git merge feature", 1, "CONFLICT")
        .sh("git status", 0, "")
        .done("ok");
    let r = t.receipt();
    let g = |op: &str| r.git.iter().find(|g| g.op == op).cloned();
    assert_eq!(g("commit").unwrap().count, 2);
    assert_eq!(g("commit").unwrap().flags, vec!["amend".to_string(), "no-verify".to_string()]);
    assert_eq!(g("push").unwrap().flags, vec!["force".to_string()]);
    assert_eq!(g("reset").unwrap().flags, vec!["hard".to_string()]);
    assert!(g("merge").is_none(), "a failed merge is not a merge done");
    assert!(has(&r, "force-push") && has(&r, "reset-hard"));
    let text = render(&r);
    assert!(text.contains("WARNING git: commit x2 [AMEND, NO-VERIFY], push x1 [FORCE], reset x1 [HARD]"), "{text}");
}

#[test]
fn recognised_commands_table() {
    let yes = [
        ("cargo test --bins", "test"),
        ("cargo +nightly clippy --bins --tests", "build"),
        ("RUST_BACKTRACE=1 cargo nextest run", "test"),
        ("timeout 300 npm test", "test"),
        ("npm run build", "build"),
        ("npm run i18n:check", "test"),
        ("npx svelte-check --threshold error", "test"),
        ("node --test src/lib/a.test.ts", "test"),
        ("pytest -q tests/", "test"),
        ("python -m pytest -x", "test"),
        ("go test ./...", "test"),
        ("dotnet build", "build"),
        ("\"C:/Godot/Godot_v4.7.2.exe\" --headless --path . -s tools/tests/t.gd", "test"),
        ("godot --headless --quit", "test"),
        ("tools/tests/godotb.sh --path . -s x.gd", "test"),
        ("bash tools/tests/run_all.sh --solo=net", "test"),
        ("tools/lint/run_lint.sh --base=origin/master", "test"),
        ("./run_fusion.sh", "test"),
        ("pwsh -File scripts/check_all.ps1", "test"),
        ("& \"C:\\tools\\godot.exe\" --headless -s t.gd", "test"),
        ("make -j8", "build"),
        ("./gradlew test", "test"),
    ];
    for (cmd, kind) in yes {
        assert_eq!(recognise(cmd, &[]), Some(kind), "{cmd}");
    }
    for cmd in ["echo cargo test", "ls tests", "git commit -m 'cargo test passes'", "cat run_all.sh", "cargo run", "npm install", "node server.js", "rg pytest", "cd tests"] {
        assert_eq!(recognise(cmd, &[]), None, "{cmd}");
    }
}

#[test]
fn heredoc_bodies_are_data_not_commands() {
    let mut t = T::new();
    t.sh("cat > src/gen.rs <<'EOF'\ncargo test\nfn main() { let a = b > c; }\nEOF", 0, "").done("ok");
    let r = t.receipt();
    assert_eq!(r.runs_total, 0, "the heredoc line is not a test run");
    assert_eq!(r.code_edits, 1);
    assert!(has(&r, "no-tests"));
}

#[test]
fn redirections_inside_quotes_or_to_fds_are_not_files() {
    assert!(redirect_targets("node -e \"const f = (a) => a > 1\"").is_empty());
    assert!(redirect_targets("cargo test 2>&1").is_empty());
    assert!(redirect_targets("cmd 2> err.log").is_empty(), "stderr logs are not edits");
    assert_eq!(redirect_targets("echo a > \"my file.txt\" && x"), vec!["my file.txt"]);
    assert_eq!(redirect_targets("echo a >>out.rs"), vec!["out.rs"]);
    assert_eq!(command_write_targets("cd x && echo 1 > a.txt; echo 2 | tee -a b.txt"), vec!["a.txt", "b.txt"]);
    assert_eq!(command_write_targets("Set-Content -Path C:\\x\\y.ps1 -Value 1"), vec!["C:\\x\\y.ps1"]);
}

#[test]
fn garbage_never_panics_and_gives_an_empty_receipt() {
    for g in ["", "not json", "{\"type\":\"assistant\"}", "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\"}]}}", "[1,2,3]\n{broken", "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"Bash\",\"input\":null}]}}"] {
        let r = compute(g, &ctx());
        assert_eq!(r.runs_total, 0, "{g}");
        assert!(render(&r).lines().count() <= 9);
    }
}

#[test]
fn the_text_for_agents_is_short_and_scrubbed() {
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs")
        .sh("cargo test", 0, "ok")
        .edit("E:/repo/src/b.rs")
        .edit("E:/repo/src/c.rs")
        .edit("E:/repo/src/d.rs")
        .edit("E:/repo/src/e.rs")
        .write("D:/x/y.rs")
        .sh("curl -H 'Authorization: Bearer sk-ant-abcdefghijklmnopqrstuvwxyz0123456789' https://x.test/api?user=ana@example.com", 7, "")
        .sh("C:\\Users\\ana\\bin\\tool.exe --token=ghp_abcdefghijklmnopqrstuvwxyz0123456789", 3, "")
        .sh("git push --force", 0, "")
        .sh("npm test", 1, "fail");
    let r = t.receipt();
    let text = render(&r);
    assert!(text.lines().count() <= 9, "heading + at most 8 lines:\n{text}");
    assert!(text.lines().all(|l| l.chars().count() <= 400), "{text}");
    for leak in ["sk-ant-abcdefghijklmnopqrstuvwxyz0123456789", "ghp_abcdefghijklmnopqrstuvwxyz0123456789", "ana@example.com", "Users\\ana", "Users/ana"] {
        assert!(!text.contains(leak), "{leak} leaked:\n{text}");
        assert!(!serde_json::to_string(&r).unwrap().contains(leak), "{leak} leaked in the JSON");
    }
    assert!(text.contains("(+2 more)"), "5 dirty files, 3 shown:\n{text}");
    assert!(text.starts_with("[Orchestra receipt for subagent a1 - facts computed from its transcript by code, not by a model]"));
}

#[test]
fn paths_and_globs() {
    assert_eq!(norm_path("C:\\a\\b\\..\\c.rs", ""), "C:/a/c.rs");
    assert_eq!(norm_path("/e/repo/x.rs", ""), "e:/repo/x.rs");
    assert_eq!(norm_path("src/./x.rs", "E:\\repo\\"), "E:/repo/src/x.rs");
    assert_eq!(norm_path("../../../x", "E:/repo"), "E:/x");
    assert_eq!(norm_path("/usr/lib/x", "/home/a"), "/usr/lib/x");
    assert!(is_inside("e:/Repo/src/a.rs", "E:/repo"));
    assert!(!is_inside("E:/repo2/a.rs", "E:/repo"));
    assert!(!is_inside("E:/repo/a.rs", ""));
    for (g, t, m) in [
        ("D:/**", "d:/x/y.txt", true),
        ("D:/**", "D:/", true),
        ("D:/**", "E:/d/x", false),
        ("**/secrets/**", "E:/repo/secrets/a/b.key", true),
        ("*.rs", "main.rs", true),
        ("*.rs", "src/main.rs", false),
        ("**/*.rs", "src/main.rs", true),
        ("**/*.rs", "main.rs", true),
        ("src/?.rs", "src/a.rs", true),
        ("src/?.rs", "src/ab.rs", false),
        ("mcp__*", "mcp__orchestra__run_command", true),
        ("E:\\Game\\**", "e:/game/x", true),
        ("Bash", "bash", true),
        ("Bash", "BashOutput", false),
    ] {
        assert_eq!(glob_match(g, t), m, "{g} ~ {t}");
    }
}

#[test]
fn receipt_from_a_file_finds_the_repo_root_and_the_file_by_id() {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let base = std::env::temp_dir().join(format!("orchestra-receipt-{}-{n}", std::process::id()));
    let repo = base.join("work").join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    let session = "49e11760-8aa3-4639-8473-af7129a4b08c";
    let cfg = base.join(".claude-x");
    let subs = cfg.join("projects").join("E--repo").join(session).join("subagents");
    std::fs::create_dir_all(&subs).unwrap();
    let mut t = T::new();
    t.lines.clear();
    t.push(json!({"type": "user", "cwd": repo.join("src").to_string_lossy(), "message": {"content": "go"}}));
    t.write(&repo.join("src").join("a.rs").to_string_lossy()).write(&base.join("elsewhere.rs").to_string_lossy()).done("ok");
    let file = subs.join("agent-abc123.jsonl");
    std::fs::write(&file, t.lines.join("\n")).unwrap();

    // `allowed` empty: the fixture lives in the temp folder, which the real context never counts as outside.
    let r = for_file(&file, "abc123", Ctx::default()).unwrap();
    assert_eq!(r.agent, "abc123");
    assert_eq!(r.code_edits, 2);
    assert_eq!(r.outside_count, 1, "root is the repo top level, not the cwd: {:?}", r.outside);
    assert!(r.outside[0].ends_with("elsewhere.rs"));

    assert_eq!(find_sub_file(std::slice::from_ref(&cfg), Some(session), "abc123"), Some(file.clone()));
    assert_eq!(find_sub_file(std::slice::from_ref(&cfg), None, "abc123"), Some(file.clone()));
    assert_eq!(find_sub_file(std::slice::from_ref(&cfg), None, "nope"), None);
    assert_eq!(find_sub_file(std::slice::from_ref(&cfg), None, "../../x"), None);
    assert!(for_file(&subs.join("agent-missing.jsonl"), "missing", Ctx::default()).is_none());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn mcp_arguments_are_validated() {
    let bad = |v: Value| mcp_agent_receipt(&v, None).unwrap_err();
    assert!(bad(json!({})).contains("'agent' is required"));
    assert!(bad(json!({"agent": "../../etc/passwd"})).contains("'agent' is required"));
    assert!(bad(json!({"agent": 5})).contains("'agent' is required"));
    assert!(bad(json!({"agent": "abc", "session": "x"})).contains("'session' must be"));
    assert!(bad(json!({"agent": "abc", "path": "C:/x"})).contains("unknown argument 'path'"));
    assert!(bad(json!("abc")).contains("must be an object"));
    assert!(bad(json!({"agent": "zzzz-not-there-zzzz", "session": "00000000-0000-0000-0000-000000000000"})).contains("no transcript found"));
}

/// Scrubbed copy of a real subagent transcript (Claude Code 2.1.339): it ran `node --test`, edited sum.mjs and ended by
/// calling its report tool, so there is no final assistant text.
const HANDBACK: &str = include_str!("fixtures/receipt_handback.jsonl");

#[test]
fn a_real_transcript_that_ends_with_the_report_tool_is_not_cut() {
    let r = compute(HANDBACK, &Ctx { agent: "af554b71f2fd5a09d".into(), root: "E:/repo".into(), ..Default::default() });
    assert_eq!(r.ended, "self", "the report tool was delivered: a normal end");
    assert!(!has(&r, "cut"), "{:?}", r.warnings);
    assert_eq!(r.tool_calls, 3, "Bash, Read, Edit: the report tool is not work");
    assert_eq!((r.runs_total, r.runs_passed), (1, 1));
    assert!(has(&r, "dirty-after-test"));
    assert_eq!(r.dirty_after_test, ["sum.mjs"]);
    let text = render(&r);
    assert!(text.contains("ended by itself; 3 tool calls"), "{text}");
    assert!(!text.contains("CUT"), "{text}");
}

#[test]
fn a_report_tool_that_was_not_delivered_is_still_cut() {
    // Called, but no result came back: the agent stopped right there.
    let mut t = T::new();
    t.sh("npm test", 0, "ok");
    t.call("SubagentHandback", json!({"message": "done"}));
    let r = t.receipt();
    assert_eq!(r.ended, "cut");
    assert!(has(&r, "cut"));
    // Delivered with an error, and nothing after it.
    let mut t = T::new();
    t.sh("npm test", 0, "ok");
    let id = t.call("SubagentHandback", json!({"message": "done"}));
    t.result(&id, "failed to deliver", true);
    assert_eq!(t.receipt().ended, "cut");
    // The report tool in the middle of the work proves nothing about the end.
    let mut t = T::new();
    let id = t.call("SubagentHandback", json!({"message": "progress"}));
    t.result(&id, "ok", false);
    t.call("Bash", json!({"command": "npm test"}));
    assert_eq!(t.receipt().ended, "cut");
}

#[test]
fn the_harness_saying_it_completed_wins_over_a_missing_final_text() {
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").sh("cargo test", 0, "test result: ok. 1 passed");
    let text = t.lines.join("\n");
    assert_eq!(compute(&text, &ctx()).ended, "cut", "from the transcript alone it looks cut");
    let r = compute(&text, &Ctx { finished: true, ..ctx() });
    assert_eq!(r.ended, "self");
    assert!(!has(&r, "cut"));
    // Even if the file was written a moment ago.
    assert_eq!(compute(&text, &Ctx { finished: true, running: true, ..ctx() }).ended, "self");
}

// ---------- composed with the hooks of this release (guard rules, Super Intelligence, Second Opinion) ----------

/// A call refused by a hook never ran: it is not a failed command and not a failed test run.
#[test]
fn a_call_refused_by_a_hook_is_not_a_failed_command() {
    let refused = "Blocked by Orchestra guard rule \"pinned-engine\": use tools/test.sh. (This rule was set by the user. Do not work around it; if the action is really needed, ask the user.)";
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs");
    let id = t.call("Bash", json!({"command": "npm test"}));
    t.result(&id, refused, true);
    let id = t.call("Bash", json!({"command": "rm -rf build"}));
    t.result(&id, refused, true);
    let id = t.call("Agent", json!({"subagent_type": "obrero", "prompt": "x"}));
    t.result(&id, "[Orchestra SI] Super Intelligence mode (level \"consult\"): consult the PLAN before launching work.", true);
    t.sh("tools/test.sh && npm test", 0, "ok").done("Done.");
    let r = t.receipt();
    assert_eq!((r.runs_total, r.runs_passed, r.runs_failed), (1, 1, 0), "{:?}", r.runs);
    assert_eq!(r.failed_count, 0, "{:?}", r.failed_unretried);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(r.tool_calls, 5);

    // Refused and never run at all: there is NO run, so the edit is reported as untested (not as a failed run).
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs");
    let id = t.call("Bash", json!({"command": "npm test"}));
    t.result(&id, refused, true);
    t.done("Done.");
    let r = t.receipt();
    assert_eq!((r.runs_total, r.failed_count), (0, 0));
    assert_eq!(r.warnings, vec!["no-tests".to_string()]);

    // A command that really failed and only PRINTS those words is still a failure (its result starts with the exit code).
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").sh("npm test", 1, refused).done("Done.");
    let r = t.receipt();
    assert_eq!((r.runs_failed, r.failed_count), (1, 1));
    assert!(has(&r, "last-run-failed") && has(&r, "failed-unretried"));
}

/// Second Opinion consults inside a subagent (failed or not) and hook feedback lines are not commands, edits or a cut.
#[test]
fn second_opinion_calls_and_hook_feedback_do_not_confuse_the_receipt() {
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").sh("npm test", 0, "ok");
    let id = t.call("mcp__second-opinion__ask", json!({"question": "review", "files": ["E:/elsewhere/notes.md"]}));
    t.result(&id, "argon: provider not reachable", true);
    let id = t.call("mcp__second-opinion__ask_panel", json!({"question": "review", "context": "blind"}));
    t.result(&id, "context blind (chosen by the agent) [context_used=blind by=agent]\n\n## argon\nThe test `npm test` FAILED, exit 1.", false);
    // A Stop-style hook kept the agent working: a meta line, then the real final answer.
    t.push(json!({"type": "user", "isMeta": true, "message": {"role": "user", "content": "Stop hook feedback:\n[Orchestra SI] Super Intelligence mode (level \"consult\"): this turn needs a second opinion."}}));
    t.done("Consulted; done.");
    let r = t.receipt();
    assert_eq!(r.ended, "self");
    assert_eq!((r.runs_total, r.runs_passed, r.runs_failed, r.failed_count), (1, 1, 0, 0));
    assert_eq!((r.code_edits, r.outside_count, r.tool_calls), (1, 0, 4));
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    // Left at the hook's feedback, with nothing after it: it did not finish by itself.
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").sh("npm test", 0, "ok").done("Done.");
    t.push(json!({"type": "user", "isMeta": true, "message": {"role": "user", "content": "Stop hook feedback:\nkeep going"}}));
    assert_eq!(t.receipt().ended, "cut");
}
