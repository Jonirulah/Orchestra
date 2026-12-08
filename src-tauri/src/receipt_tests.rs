//! Tests of receipt.rs: receipts from fixture transcripts (the line shapes are the ones Claude Code 2.1.339 writes in
//! `<session>/subagents/agent-<id>.jsonl`).

use super::*;
use serde_json::json;

const ROOT: &str = "E:/repo";
/// What a runner prints when its tests ran and passed (an exit 0 alone no longer makes a test run pass).
const PASSED: &str = "test result: ok. 3 passed; 0 failed; 0 ignored";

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
    /// A result that also carries the line's `toolUseResult` (what Claude Code keeps next to the message).
    fn result_with(&mut self, id: &str, text: &str, is_error: bool, tur: Value) {
        self.push(json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text, "is_error": is_error}]}, "toolUseResult": tur}));
    }
    fn edit_with(&mut self, path: &str, old: &str, new: &str) -> &mut Self {
        let id = self.call("Edit", json!({"file_path": path, "old_string": old, "new_string": new}));
        self.result(&id, "The file has been updated successfully.", false);
        self
    }
    /// A Write that creates the file.
    fn create(&mut self, path: &str, content: &str) -> &mut Self {
        let id = self.call("Write", json!({"file_path": path, "content": content}));
        self.result_with(&id, "File created successfully", false, json!({"type": "create", "structuredPatch": []}));
        self
    }
    /// A Write over an existing file: `patch` holds the diff lines (`-old`, `+new`, ` same`) Claude Code records.
    fn overwrite(&mut self, path: &str, content: &str, patch: &[&str]) -> &mut Self {
        let id = self.call("Write", json!({"file_path": path, "content": content}));
        self.result_with(&id, "The file has been updated successfully.", false, json!({"type": "update", "structuredPatch": [{"oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 1, "lines": patch}]}));
        self
    }
    fn tool(&mut self, name: &str, input: Value, result: &str, is_error: bool) -> &mut Self {
        let id = self.call(name, input);
        self.result(&id, result, is_error);
        self
    }
    fn receipt_with(&self, f: impl FnOnce(&mut Ctx)) -> Receipt {
        let mut c = ctx();
        f(&mut c);
        compute(&self.lines.join("\n"), &c)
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
        .sh("cargo test", 0, PASSED)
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
    t.sh("cargo test", 0, PASSED).edit("E:/repo/src/a.rs").sh("cargo build", 0, "Finished").done("ok");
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
    t.sh("cargo test", 0, PASSED).sh("sed -i 's/a/b/' src/lib.rs", 0, "").sh("echo '// x' >> src/main.rs", 0, "").done("ok");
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
    t.sh("cargo test", 0, PASSED);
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
    t.sh("./deploy.sh --dry", 0, "12 passed").done("ok");
    let mut c = ctx();
    c.extra_tests = vec![r"deploy\.sh --dry".into(), "(broken".into()];
    let r = compute(&t.lines.join("\n"), &c);
    assert_eq!((r.runs_total, r.runs_passed, r.unrecognised), (1, 1, 0));
    // Recognised is not passed: its output has to show that a test ran.
    let mut t = T::new();
    t.sh("./deploy.sh --dry", 0, "ok").done("ok");
    let r = compute(&t.lines.join("\n"), &c);
    assert_eq!((r.runs_total, r.runs_passed, r.runs_unknown), (1, 0, 1));
    assert_eq!(r.last_run.unwrap().evidence.as_deref(), Some("none"));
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
        .sh("cd /e/repo && npm test 2>&1", 0, PASSED)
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
        ("npm run i18n:check", "build"),
        ("npm run lint", "build"),
        ("npm run test:unit", "test"),
        ("npx svelte-check --threshold error", "build"),
        ("npx tsc --noEmit", "build"),
        ("npx vitest run", "test"),
        ("node --test src/lib/a.test.ts", "test"),
        ("pytest -q tests/", "test"),
        ("python -m pytest -x", "test"),
        ("go test ./...", "test"),
        ("go vet ./...", "build"),
        ("dotnet build", "build"),
        // Godot is a known runner only with a test framework (GUT, gdUnit4).
        ("godot --headless -s addons/gut/gut_cmdln.gd -gdir=res://test -gexit", "test"),
        ("\"C:/Godot/Godot_v4.7.2.exe\" --headless --path . -s res://addons/gdUnit4/bin/GdUnitCmdTool.gd -a test", "test"),
        ("make -j8", "build"),
        ("./gradlew test", "test"),
    ];
    for (cmd, kind) in yes {
        assert_eq!(recognise(cmd, &[]), Some(kind), "{cmd}");
    }
    for cmd in ["echo cargo test", "ls tests", "git commit -m 'cargo test passes'", "cat run_all.sh", "cargo run", "npm install", "node server.js", "rg pytest", "cd tests"] {
        assert_eq!(recognise(cmd, &[]), None, "{cmd}");
        assert!(!looks_like_test_script(cmd), "{cmd}");
    }
    // Generic scripts and Godot running any script: a known runner they are not. They count only when the project's
    // own list names them; until then they are listed as "not counted as a test".
    let generic = [
        "\"C:/Godot/Godot_v4.7.2.exe\" --headless --path . -s tools/tests/t.gd",
        "godot --headless --quit",
        "tools/tests/godotb.sh --path . -s x.gd",
        "bash tools/tests/run_all.sh --solo=net",
        "tools/lint/run_lint.sh --base=origin/master",
        "./run_fusion.sh",
        "pwsh -File scripts/check_all.ps1",
        "& \"C:\\tools\\godot.exe\" --headless -s t.gd",
        "node scripts/x.test.mjs",
    ];
    for cmd in generic {
        assert_eq!(recognise(cmd, &[]), None, "{cmd}");
        assert!(looks_like_test_script(cmd), "{cmd}");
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
        .sh("cargo test", 0, PASSED)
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
    t.sh("npm test", 0, PASSED);
    t.call("SubagentHandback", json!({"message": "done"}));
    let r = t.receipt();
    assert_eq!(r.ended, "cut");
    assert!(has(&r, "cut"));
    // Delivered with an error, and nothing after it.
    let mut t = T::new();
    t.sh("npm test", 0, PASSED);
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
    t.sh("tools/test.sh && npm test", 0, PASSED).done("Done.");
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
    t.edit("E:/repo/src/a.rs").sh("npm test", 0, PASSED);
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
    t.edit("E:/repo/src/a.rs").sh("npm test", 0, PASSED).done("Done.");
    t.push(json!({"type": "user", "isMeta": true, "message": {"role": "user", "content": "Stop hook feedback:\nkeep going"}}));
    assert_eq!(t.receipt().ended, "cut");
}

// ───────────────────────────── a pass needs a test that really ran ─────────────────────────────

/// Context for the fixtures taken from real transcripts (scrubbed: every path is under `E:/repo`).
fn fx(agent: &str) -> Ctx {
    Ctx { agent: agent.into(), root: ROOT.into(), ..Default::default() }
}

/// Cut from a real transcript (its code replaced by synthetic code): the filter of `cargo test` matched nothing ("0 passed; 259 filtered out"), the line went through
/// `grep | head`, and the subagent ended with "ran it: the test passes".
const ZERO_PASSED: &str = include_str!("fixtures/receipt_zero_passed.jsonl");

#[test]
fn a_real_run_of_zero_tests_is_not_a_pass() {
    let r = compute(ZERO_PASSED, &fx("a0f1c2d3e4b5a6978"));
    assert_eq!((r.runs_total, r.runs_passed, r.runs_failed, r.runs_unknown), (1, 0, 0, 1), "{:?}", r.runs);
    let last = r.last_run.clone().unwrap();
    assert_eq!((last.kind.as_str(), last.outcome.as_str(), last.evidence.as_deref()), ("test", "unknown", Some("zero")));
    assert!(has(&r, "zero-tests"), "{:?}", r.warnings);
    let text = render(&r);
    assert!(text.contains("- tests/builds: 1 run(s): 0 passed, 0 failed, 1 unknown."), "{text}");
    assert!(text.contains("- WARNING zero-tests: `cargo test -p sim -j 8 --lib two_command -- --nocapture` ran 0 tests"), "{text}");
    assert!(text.lines().count() <= 9, "{text}");
}

/// One run with a clean exit 0 and this output.
fn clean_run(cmd: &str, out: &str) -> Receipt {
    let mut t = T::new();
    t.sh(cmd, 0, out).done("ok");
    t.receipt()
}

fn outcome_of(r: &Receipt) -> (String, String, Option<String>) {
    let l = r.last_run.clone().expect("a recognised run");
    (l.kind, l.outcome, l.evidence)
}

#[test]
fn a_test_run_passes_only_with_evidence_that_a_test_ran() {
    // (command, output, outcome, evidence): every one of these exits 0.
    let table: &[(&str, &str, &str, Option<&str>)] = &[
        ("cargo test --bins", "running 12 tests\ntest a ... ok\n\ntest result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out", "pass", None),
        ("cargo test --bins no_such_name", "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 31 filtered out", "unknown", Some("zero")),
        // Several test binaries: one that ran tests is enough.
        ("cargo test parses", "running 0 tests\n\ntest result: ok. 0 passed; 0 failed\n\nrunning 2 tests\n\ntest result: ok. 2 passed; 0 failed", "pass", None),
        ("cargo nextest run", "     Summary [   0.412s] 14 tests run: 14 passed, 0 skipped", "pass", None),
        ("npm test", "> vitest run\n\n Test Files  3 passed (3)\n      Tests  41 passed (41)", "pass", None),
        ("npm test", "> vitest run --passWithNoTests\n\nNo test files found, exiting with code 0", "unknown", Some("zero")),
        ("npm test", "> node build.js\n\ndone", "unknown", Some("none")),
        ("npm test", "", "unknown", Some("none")),
        ("npx jest", "Tests:       7 passed, 7 total", "pass", None),
        ("npx jest --passWithNoTests", "No tests found, exiting with code 0", "unknown", Some("zero")),
        ("npx mocha", "  5 passing (12ms)", "pass", None),
        ("npx mocha", "  0 passing (1ms)", "unknown", Some("zero")),
        ("npx playwright test", "  6 passed (4.1s)", "pass", None),
        ("pytest -q", "5 passed in 0.12s", "pass", None),
        ("pytest -q", "5 passed, 2 skipped in 0.12s", "pass", None),
        ("python -m unittest", "Ran 4 tests in 0.002s\n\nOK", "pass", None),
        ("python -m unittest", "Ran 0 tests in 0.000s\n\nOK", "unknown", Some("zero")),
        ("node --test", "\u{2139} tests 3\n\u{2139} pass 3\n\u{2139} fail 0", "pass", None),
        ("node --test test/none", "\u{2139} tests 0\n\u{2139} pass 0\n\u{2139} fail 0", "unknown", Some("zero")),
        ("node --test --test-reporter=tap", "# tests 2\n# pass 2\n# fail 0", "pass", None),
        ("go test ./...", "ok  \texample.com/a\t0.012s", "pass", None),
        ("go test ./...", "ok  \texample.com/a\t(cached)", "pass", None),
        ("go test ./... -run Nothing", "ok  \texample.com/a\t0.003s [no tests to run]", "unknown", Some("zero")),
        ("go test ./...", "?   \texample.com/a\t[no test files]", "unknown", Some("zero")),
        ("dotnet test", "Passed!  - Failed:     0, Passed:    12, Skipped:     0, Total:    12", "pass", None),
        ("ctest", "100% tests passed, 0 tests failed out of 9", "pass", None),
        ("ctest", "No tests were found!!!", "unknown", Some("zero")),
        ("mvn test", "Tests run: 14, Failures: 0, Errors: 0, Skipped: 0", "pass", None),
        ("mvn test", "Tests run: 0, Failures: 0, Errors: 0, Skipped: 0", "unknown", Some("zero")),
        ("./gradlew test", "BUILD SUCCESSFUL in 4s", "unknown", Some("none")),
        // Godot with a test framework.
        ("godot --headless -s addons/gut/gut_cmdln.gd -gexit", "Scripts               2\nTests                 5\nPassing Tests         5\n\n---- All tests passed! ----", "pass", None),
        ("godot --headless -s addons/gut/gut_cmdln.gd -gexit", "Nothing was run.", "unknown", Some("zero")),
        ("godot --headless -s res://addons/gdUnit4/bin/GdUnitCmdTool.gd -a test", "Overall Summary: 8 test cases | 0 errors | 0 failures | 0 flaky | 0 skipped | 0 orphans |", "pass", None),
        ("godot --headless -s res://addons/gdUnit4/bin/GdUnitCmdTool.gd -a test", "Overall Summary: 0 test cases | 0 errors | 0 failures | 0 flaky | 0 skipped | 0 orphans |", "unknown", Some("zero")),
        // A long output is kept as a preview of its start: with a clean exit 0, the tests it lists are evidence.
        ("cargo test --bins", "<persisted-output>\nOutput too large (41.3KB). Full output saved to: C:\\x\\tool-results\\b1.txt\n\nPreview (first 2KB):\nrunning 259 tests\ntest a::b ... ok\ntest a::c ... ok\n...\n</persisted-output>", "pass", None),
        ("npx vitest run", " \u{2713} src/lib/a.test.ts (4 tests) 3ms", "pass", None),
        ("go test -v ./...", "=== RUN   TestParse\n--- PASS: TestParse (0.00s)", "pass", None),
    ];
    for (cmd, out, outcome, evidence) in table {
        let r = clean_run(cmd, out);
        assert_eq!(outcome_of(&r), ("test".to_string(), outcome.to_string(), evidence.map(str::to_string)), "{cmd}\n{out}");
        assert_eq!(r.runs_passed, u32::from(*outcome == "pass"), "{cmd}");
        assert_eq!(has(&r, "zero-tests"), *evidence == Some("zero"), "{cmd}: {:?}", r.warnings);
        assert_eq!(has(&r, "no-test-evidence"), *evidence == Some("none"), "{cmd}: {:?}", r.warnings);
        assert!(!has(&r, "exit-masked"), "{cmd}: the exit code was not hidden");
    }
    // What the parent reads.
    let text = render(&clean_run("npm test", "> node build.js\n\ndone"));
    assert!(text.contains("Last: `npm test` (exit 0, but its output does not show that any test ran)"), "{text}");
    assert!(text.contains("- WARNING no-test-evidence: `npm test` exited 0 but its output does not show that any test ran"), "{text}");
    assert!(!text.contains("1 passed"), "{text}");
    let text = render(&clean_run("npx mocha", "  0 passing (1ms)"));
    assert!(text.contains("Last: `npx mocha` (ran 0 tests: not a pass)"), "{text}");
    assert!(text.contains("- WARNING zero-tests: `npx mocha` ran 0 tests"), "{text}");
}

#[test]
fn a_masked_test_run_needs_a_summary_that_counts_tests() {
    // The exit code is hidden by the pipe: only a summary line proves anything.
    let table: &[(&str, &str, &str, Option<&str>)] = &[
        ("cargo test 2>&1 | tail -3", "test result: ok. 7 passed; 0 failed", "pass", None),
        ("cargo test no_such 2>&1 | tail -3", "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 31 filtered out", "unknown", Some("zero")),
        ("pytest -q 2>&1 | tail -1", "no tests ran in 0.01s", "unknown", Some("zero")),
        ("npm test 2>&1 | tail -4", "      Tests  41 passed (41)", "pass", None),
        ("npm test 2>&1 | tail -4", "      Tests  1 failed | 40 passed (41)", "fail", None),
        // The start of the output says tests were running, not that they passed.
        ("cargo test 2>&1 | head -5", "running 12 tests\ntest a ... ok\ntest b ... ok", "unknown", None),
        ("cargo test 2>&1 | grep -c ok", "12", "unknown", None),
    ];
    for (cmd, out, outcome, evidence) in table {
        let r = clean_run(cmd, out);
        assert_eq!(outcome_of(&r), ("test".to_string(), outcome.to_string(), evidence.map(str::to_string)), "{cmd}\n{out}");
        assert!(r.last_run.clone().unwrap().masked, "{cmd}");
        assert_eq!(has(&r, "zero-tests"), *evidence == Some("zero"), "{cmd}");
        assert_eq!(has(&r, "exit-masked"), *outcome == "unknown" && evidence.is_none(), "{cmd}: {:?}", r.warnings);
        assert!(!has(&r, "no-test-evidence"), "{cmd}: with a hidden exit code the warning is exit-masked");
    }
}

#[test]
fn builds_and_linters_still_go_by_their_exit_code() {
    for cmd in ["cargo build", "cargo clippy --bins --tests", "npm run build", "npm run lint", "npx tsc --noEmit", "npx svelte-check --threshold error", "go vet ./...", "make -j8"] {
        let r = clean_run(cmd, "");
        assert_eq!(outcome_of(&r), ("build".to_string(), "pass".to_string(), None), "{cmd}");
        assert!(r.warnings.is_empty(), "{cmd}: {:?}", r.warnings);
    }
    // Masked: read from the build's own markers.
    let r = clean_run("cargo build 2>&1 | tail -2", "    Finished `dev` profile [unoptimized + debuginfo] target(s) in 3.21s");
    assert_eq!(outcome_of(&r).1, "pass");
    let r = clean_run("npx svelte-check 2>&1 | tail -2", "svelte-check found 0 errors and 0 warnings");
    assert_eq!(outcome_of(&r).1, "pass");
    let r = clean_run("cargo build 2>&1 | tail -2", "error: could not compile `x`");
    assert_eq!(outcome_of(&r).1, "fail");
    // A build that passes does not turn a run of zero tests into a pass.
    let mut t = T::new();
    t.sh("cargo test no_such", 0, "running 0 tests\n\ntest result: ok. 0 passed; 0 failed").sh("cargo build", 0, "").done("ok");
    let r = t.receipt();
    assert_eq!((r.runs_total, r.runs_passed, r.runs_unknown), (2, 1, 1));
    assert!(has(&r, "zero-tests"), "{:?}", r.warnings);
}

#[test]
fn a_later_run_with_tests_clears_the_zero_warning() {
    let zero = "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 31 filtered out";
    let mut t = T::new();
    t.sh("cargo test no_such_name", 0, zero).sh("cargo test", 0, PASSED).done("ok");
    let r = t.receipt();
    assert_eq!((r.runs_total, r.runs_passed, r.runs_unknown), (2, 1, 1));
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(!render(&r).contains("zero-tests"));
    // The other way round: whatever was run last proved nothing.
    let mut t = T::new();
    t.sh("cargo test", 0, PASSED).edit("E:/repo/src/a.rs").sh("cargo test the_new_one", 0, zero).done("The new test passes.");
    let r = t.receipt();
    assert!(has(&r, "zero-tests") && has(&r, "dirty-after-test"), "{:?}", r.warnings);
    let text = render(&r);
    assert!(text.contains("- WARNING zero-tests: `cargo test the_new_one` ran 0 tests"), "{text}");
    assert!(text.contains("- WARNING dirty-after-test: 1 code file(s) edited after the last passing run: src/a.rs"), "{text}");
}

/// Claude Code 2.1.332 keeps the output of a shell call that did not fail only in `toolUseResult.stdout` (the message
/// content is empty); 2.1.333 and later put it in the content.
#[test]
fn the_output_is_read_from_the_tool_use_result_when_the_content_is_empty() {
    let mut t = T::new();
    let id = t.call("Bash", json!({"command": "cargo test --bins"}));
    t.result_with(&id, "", false, json!({"stdout": "running 3 tests\n\ntest result: ok. 3 passed; 0 failed", "stderr": "", "interrupted": false}));
    let id = t.call("Bash", json!({"command": "cargo test 2>&1 | tail -3"}));
    t.result_with(&id, "", false, json!({"stdout": "test result: FAILED. 2 passed; 1 failed", "stderr": "", "interrupted": false}));
    t.done("ok");
    let r = t.receipt();
    assert_eq!((r.runs_total, r.runs_passed, r.runs_failed), (2, 1, 1), "{:?}", r.runs);
    // The content wins when it is there.
    let mut t = T::new();
    let id = t.call("Bash", json!({"command": "cargo test --bins"}));
    t.result_with(&id, "running 0 tests\n\ntest result: ok. 0 passed; 0 failed", false, json!({"stdout": "test result: ok. 3 passed", "stderr": ""}));
    t.done("ok");
    assert_eq!(outcome_of(&t.receipt()).2.as_deref(), Some("zero"));
}

// ───────────────────────────── generic scripts and the project's own list ─────────────────────────────

/// Cut from a real transcript (its code replaced by synthetic code): `bash tools/release/test_release_tools.sh <dir>` with a clean exit 0, and "all green" as the
/// final answer. (Its output is in `toolUseResult.stdout`: Claude Code 2.1.332.)
const GENERIC_SCRIPT: &str = include_str!("fixtures/receipt_generic_script.jsonl");

#[test]
fn a_real_generic_script_is_not_counted_as_a_test() {
    let r = compute(GENERIC_SCRIPT, &fx("a1b2c3d4e5f607182"));
    assert_eq!((r.runs_total, r.runs_passed, r.unrecognised), (0, 0, 1), "{:?}", r.runs);
    assert_eq!(r.not_counted_count, 1);
    assert!(r.not_counted[0].starts_with("bash tools/release/test_release_tools.sh"), "{:?}", r.not_counted);
    let text = render(&r);
    assert!(text.contains("- no test or build command recognised"), "{text}");
    assert!(text.contains("- command(s), not counted as a test: `bash tools/release/test_release_tools.sh"), "{text}");
    assert!(!text.contains(" passed,"), "{text}");

    // The owner names the script in the project's list, with the line it prints for each test that passed.
    let mut c = fx("a1b2c3d4e5f607182");
    c.project_tests = vec![TestPattern { command: r"test_release_tools\.sh".into(), kind: "test".into(), evidence: r"(?m)^PASS T\d+ ".into() }];
    let r = compute(GENERIC_SCRIPT, &c);
    assert_eq!((r.runs_total, r.runs_passed, r.not_counted_count, r.unrecognised), (1, 1, 0, 0), "{:?}", r.runs);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(!render(&r).contains("not counted as a test"));
}

#[test]
fn scripts_that_look_like_tests_are_listed_as_not_counted() {
    let mut t = T::new();
    t.edit("E:/repo/src/a.gd")
        .sh("bash tools/tests/run_all.sh --solo=net", 0, "ALL GREEN")
        .sh("cd /e/repo && tools/lint/run_lint.sh --base=origin/main", 0, "")
        .sh("pwsh -File scripts/check_all.ps1", 0, "")
        .sh("godot --headless --path . -s tools/tests/t.gd", 0, "ok")
        .sh("bash tools/tests/run_all.sh --solo=net", 0, "ALL GREEN")
        .sh("./deploy.sh", 0, "")
        .done("All green.");
    let r = t.receipt();
    assert_eq!((r.runs_total, r.runs_passed, r.unrecognised), (0, 0, 6));
    assert_eq!(r.not_counted, ["bash tools/tests/run_all.sh --solo=net", "tools/lint/run_lint.sh --base=origin/main", "pwsh -File scripts/check_all.ps1"]);
    assert_eq!(r.not_counted_count, 4, "each command once; deploy.sh does not look like a test");
    assert!(has(&r, "no-tests"), "{:?}", r.warnings);
    let text = render(&r);
    assert!(text.contains("- WARNING: no test or build command recognised, and 1 code file(s) were edited"), "{text}");
    assert!(
        text.contains("- command(s), not counted as a test: `bash tools/tests/run_all.sh --solo=net`, `tools/lint/run_lint.sh --base=origin/main`, `pwsh -File scripts/check_all.ps1` (+1 more)"),
        "{text}"
    );
    assert!(text.contains("testPatterns"), "it says where the owner can list them:\n{text}");
    // A failed one is a failed command, as before; it is still no test run.
    let mut t = T::new();
    t.sh("bash tools/tests/run_all.sh", 1, "FAIL net").done("ok");
    let r = t.receipt();
    assert_eq!((r.runs_total, r.failed_count, r.not_counted_count), (0, 1, 1));
}

#[test]
fn project_patterns_say_which_scripts_count_and_what_proves_a_test_ran() {
    let p = |command: &str, kind: &str, evidence: &str| TestPattern { command: command.into(), kind: kind.into(), evidence: evidence.into() };
    let pats = vec![
        p(r"run_all\.sh", "test", r"failures: 0 of (\d+)"),
        p(r"run_lint\.sh", "build", ""),
        p(r"smoke\.ps1", "", ""),
        p("(broken", "test", ""),
        p(r"bad_evidence\.sh", "test", "(broken"),
        p(r"godot.*--headless.*\s-s\s+\S*tests/", "test", r"(?m)^PASS\b"),
    ];
    let run = |cmd: &str, exit: i32, out: &str| {
        let mut t = T::new();
        t.sh(cmd, exit, out).done("ok");
        let r = t.receipt_with(|c| c.project_tests = pats.clone());
        assert_eq!(r.not_counted_count, 0, "{cmd}");
        (r.runs_total, r.last_run.map(|l| (l.kind, l.outcome, l.evidence)))
    };
    let got = |k: &str, o: &str, e: Option<&str>| (1, Some((k.to_string(), o.to_string(), e.map(str::to_string))));
    assert_eq!(run("bash tools/tests/run_all.sh --only=net", 0, "failures: 0 of 14"), got("test", "pass", None));
    // The number the evidence captures is how many tests ran: zero is not a pass.
    assert_eq!(run("bash tools/tests/run_all.sh --only=nothing", 0, "failures: 0 of 0"), got("test", "unknown", Some("zero")));
    assert_eq!(run("bash tools/tests/run_all.sh", 0, "done"), got("test", "unknown", Some("none")));
    assert_eq!(run("bash tools/tests/run_all.sh", 1, "failures: 2 of 14"), got("test", "fail", None));
    // Masked: the evidence line still decides.
    assert_eq!(run("bash tools/tests/run_all.sh 2>&1 | tail -2", 0, "failures: 0 of 14"), got("test", "pass", None));
    assert_eq!(run("bash tools/tests/run_all.sh 2>&1 | tail -2", 0, "failures: 2 of 14"), got("test", "unknown", None));
    // kind "build": the exit code is the result.
    assert_eq!(run("cd /e/repo && tools/lint/run_lint.sh --base=origin/main", 0, ""), got("build", "pass", None));
    assert_eq!(run("tools/lint/run_lint.sh", 3, "2 problems"), got("build", "fail", None));
    // No kind = a test; no evidence regex = the markers of the known runners.
    assert_eq!(run("pwsh -File scripts/smoke.ps1", 0, "12 passed"), got("test", "pass", None));
    assert_eq!(run("pwsh -File scripts/smoke.ps1", 0, "smoke ok"), got("test", "unknown", Some("none")));
    // An evidence regex that does not compile: the command still counts, with the known markers.
    assert_eq!(run("./bad_evidence.sh", 0, "3 passed"), got("test", "pass", None));
    // Godot running the project's own test scripts.
    assert_eq!(run("godot --headless --path . -s res://tests/net/join.gd", 0, "PASS join in time\nPASS join late"), got("test", "pass", None));
    assert_eq!(run("godot --headless --path . -s res://tests/net/join.gd", 0, "nothing to do"), got("test", "unknown", Some("none")));
    // On no list (and the broken pattern matches nothing).
    let mut t = T::new();
    t.sh("./other_check.sh", 0, "3 passed").done("ok");
    let r = t.receipt_with(|c| c.project_tests = pats.clone());
    assert_eq!((r.runs_total, r.not_counted_count), (0, 1));
}

fn tmp_dir(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orchestra-receipt-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn project_patterns_come_from_the_owners_project_files() {
    let base = tmp_dir("patterns");
    let data = base.join("data");
    let projects = data.join("guard").join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    let game = json!({"version": 1, "project": "E:\\work\\game", "rules": [], "testPatterns": [
        "run_all\\.sh",
        {"command": "run_lint\\.sh", "kind": "build"},
        {"command": "godot.*--headless.*tests/", "evidence": "failures: 0 of (\\d+)"},
        {"command": "half\\.sh", "evidence": "(broken"},
        {"command": "x", "kind": "deploy"},
        {"command": 7},
        {"evidence": "x"},
        42,
        "(broken",
        "",
    ]});
    std::fs::write(projects.join("game.json"), game.to_string()).unwrap();
    std::fs::write(projects.join("other.json"), json!({"project": "E:/work/other", "rules": [], "testPatterns": ["only_other\\.sh"]}).to_string()).unwrap();
    std::fs::write(projects.join("none.json"), json!({"project": "E:/work/none", "rules": []}).to_string()).unwrap();
    std::fs::write(projects.join("broken.json"), "{ not json").unwrap();
    std::fs::write(projects.join("notes.txt"), game.to_string()).unwrap();
    let p = |command: &str, kind: &str, evidence: &str| TestPattern { command: command.into(), kind: kind.into(), evidence: evidence.into() };
    let dirs = |d: &[&str]| d.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        project_test_patterns(&data, &dirs(&["E:/work/game/server"])),
        vec![p("run_all\\.sh", "test", ""), p("run_lint\\.sh", "build", ""), p("godot.*--headless.*tests/", "test", "failures: 0 of (\\d+)"), p("half\\.sh", "test", "")]
    );
    // Windows paths compare without case; a folder that only starts with the same letters is another project.
    assert_eq!(project_test_patterns(&data, &dirs(&["e:\\WORK\\Game"])).len(), 4);
    assert_eq!(project_test_patterns(&data, &dirs(&["E:/work/other/sub"])), vec![p("only_other\\.sh", "test", "")]);
    assert!(project_test_patterns(&data, &dirs(&["E:/work/gamer"])).is_empty());
    assert!(project_test_patterns(&data, &dirs(&["E:/work/none"])).is_empty());
    assert!(project_test_patterns(&data, &dirs(&["E:/work"])).is_empty(), "the parent of a project is not the project");
    assert!(project_test_patterns(&data, &[]).is_empty());
    assert!(project_test_patterns(&base.join("nowhere"), &dirs(&["E:/work/game"])).is_empty());
    // Any of the folders (the working directory, the repo root, the main repo of a worktree).
    assert_eq!(project_test_patterns(&data, &dirs(&["E:/wt/feature", "E:/work/game"])).len(), 4);

    // A git worktree: its `.git` is a file that points into the main repo, whose project file applies.
    let wt = base.join("wt").join("feature");
    std::fs::create_dir_all(&wt).unwrap();
    let main = base.join("main");
    std::fs::write(wt.join(".git"), format!("gitdir: {}/.git/worktrees/feature\n", main.to_string_lossy().replace('\\', "/"))).unwrap();
    assert_eq!(main_repo_of(&wt).map(|p| norm_path(&p.to_string_lossy(), "")), Some(norm_path(&main.to_string_lossy(), "")));
    std::fs::create_dir_all(main.join(".git")).unwrap();
    assert_eq!(main_repo_of(&main), None, "a plain repo is its own main repo");
    assert_eq!(main_repo_of(&base.join("nowhere")), None);
    let _ = std::fs::remove_dir_all(&base);
}

// ───────────────────────────── test erosion ─────────────────────────────

/// Adapted from a real transcript (there the attribute came with a NEW test; here it goes on a test that existed).
const EROSION_IGNORE: &str = include_str!("fixtures/receipt_erosion_ignore.jsonl");
/// Cut from a real transcript (its code replaced by synthetic code): the cases of a test file were moved into another one and the first went with `git rm`.
const EROSION_DELETED: &str = include_str!("fixtures/receipt_erosion_deleted.jsonl");
/// Three real edits: an assertion replaced by a comment, a `match` with four assertions cut to two, and
/// `#[allow(...)]` put on an enum that existed, in a tests folder.
const EROSION_REAL: &str = include_str!("fixtures/receipt_erosion_real.jsonl");
/// Real edits and commands that look like erosion and are not: an always-true assertion replaced, `.err().expect(` →
/// `.expect_err(`, prose about `#[ignore]` in a README, two iterator `.skip(1)`, a NEW test born `#[ignore]`, and a
/// probe file the subagent wrote, removed and wrote again.
const EROSION_NONE: &str = include_str!("fixtures/receipt_erosion_none.jsonl");

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// (what was found, in which files) of a built transcript.
fn erosion(t: &T) -> (Vec<String>, Vec<String>) {
    let r = t.receipt();
    assert_eq!(r.erosion.is_empty(), !has(&r, "test-erosion"), "{:?}", r.warnings);
    assert_eq!(r.erosion.is_empty(), !render(&r).contains("- WARNING test-erosion: "));
    assert!(r.erosion_files.len() <= 3 && r.erosion_files.len() <= r.erosion_count as usize);
    (r.erosion, r.erosion_files)
}

fn one_edit(path: &str, old: &str, new: &str) -> Vec<String> {
    let mut t = T::new();
    t.edit_with(path, old, new);
    erosion(&t).0
}

#[test]
fn ignoring_an_existing_test_is_erosion() {
    let r = compute(EROSION_IGNORE, &fx("a2c4e6a8c0e2a4c6e"));
    assert!(has(&r, "test-erosion"), "{:?}", r.warnings);
    assert_eq!(r.erosion, ["1 test(s) ignored or skipped"]);
    assert_eq!((r.erosion_files.clone(), r.erosion_count), (strs(&["src-tauri/src/remote_metrics.rs"]), 1));
    let text = render(&r);
    assert!(text.contains("- WARNING test-erosion: 1 test(s) ignored or skipped: src-tauri/src/remote_metrics.rs"), "{text}");
}

#[test]
fn deleting_a_test_file_is_erosion() {
    let r = compute(EROSION_DELETED, &fx("a3d5f7b9d1f3b5d7f"));
    assert!(has(&r, "test-erosion"), "{:?}", r.warnings);
    assert_eq!(r.erosion, ["1 test file(s) deleted"]);
    assert_eq!((r.erosion_files.clone(), r.erosion_count), (strs(&["game/tests/net/url_split_test.gd"]), 1));
    let text = render(&r);
    assert!(text.contains("- WARNING test-erosion: 1 test file(s) deleted: game/tests/net/url_split_test.gd"), "{text}");
    // Godot running one of the project's scripts is not a known runner: listed, not counted.
    assert_eq!((r.runs_total, r.not_counted_count), (0, 1), "{:?}", r.not_counted);
}

#[test]
fn real_edits_that_weaken_tests_are_erosion() {
    let r = compute(EROSION_REAL, &fx("a5f7b9d1f3b5d7f9b"));
    assert!(has(&r, "test-erosion"), "{:?}", r.warnings);
    assert_eq!(r.erosion, ["3 assertion(s) removed", "1 lint allow(s) added in test code"]);
    assert_eq!(r.erosion_files, ["core/src/tests/robustness.rs", "server/lobby_host/tests/queue.rs", "server/lobby_host/tests/support/udp_client.rs"]);
    assert_eq!(r.erosion_count, 3);
    let text = render(&r);
    assert!(
        text.contains("- WARNING test-erosion: 3 assertion(s) removed, 1 lint allow(s) added in test code: core/src/tests/robustness.rs, server/lobby_host/tests/queue.rs, server/lobby_host/tests/support/udp_client.rs"),
        "{text}"
    );
}

#[test]
fn real_look_alikes_are_not_erosion() {
    let r = compute(EROSION_NONE, &fx("a6a8c0e2a4c6e8a0c"));
    assert!(r.erosion.is_empty() && r.erosion_files.is_empty() && r.erosion_count == 0, "{:?} in {:?}", r.erosion, r.erosion_files);
    assert!(!has(&r, "test-erosion"), "{:?}", r.warnings);
    assert!(!render(&r).contains("test-erosion"));
    assert_eq!(r.code_edits, 6, "the edits themselves are seen (the README is not code)");
}

const TWO_TESTS: &str = "#[test]\nfn parses_empty() {\n    assert!(parse(\"\").is_none());\n}\n\n#[test]\nfn parses_one() {\n    assert_eq!(parse(\"1\"), Some(1));\n}\n";
const ONE_TEST: &str = "#[test]\nfn parses_one() {\n    assert_eq!(parse(\"1\"), Some(1));\n}\n";
const MOVED_TEST: &str = "use super::*;\n\n#[test]\nfn parses_empty() {\n    assert!(parse(\"\").is_none());\n}\n";

#[test]
fn removed_tests_and_assertions_are_erosion_moved_ones_are_not() {
    let none = (Vec::<String>::new(), Vec::<String>::new());
    // A test removed.
    let mut t = T::new();
    t.edit_with("E:/repo/tests/parse.rs", TWO_TESTS, ONE_TEST);
    assert_eq!(erosion(&t), (strs(&["1 test(s) removed", "1 assertion(s) removed"]), strs(&["tests/parse.rs"])));
    // The same test moved to another file in the same change (an edit there, or a new file): nothing was lost.
    let mut t = T::new();
    t.edit_with("E:/repo/tests/parse.rs", TWO_TESTS, ONE_TEST).edit_with("E:/repo/tests/empty.rs", "use super::*;\n", MOVED_TEST);
    assert_eq!(erosion(&t), none);
    let mut t = T::new();
    t.create("E:/repo/tests/empty.rs", MOVED_TEST).edit_with("E:/repo/tests/parse.rs", TWO_TESTS, ONE_TEST);
    assert_eq!(erosion(&t), none);
    // A test renamed in place, and one rewritten with as many assertions.
    let mut t = T::new();
    t.edit_with("E:/repo/tests/parse.rs", ONE_TEST, "#[test]\nfn parses_a_single_digit() {\n    assert_eq!(parse(\"1\"), Some(1));\n}\n");
    t.edit_with("E:/repo/tests/parse.rs", "    assert!(a.is_some());\n    assert_eq!(b, 2);\n", "    let a = a.expect(\"a\");\n    assert_eq!(a.len(), 1);\n    assert_eq!(b, 3);\n");
    assert_eq!(erosion(&t), none);
    // The attribute that makes it a test taken away: the function stays, the test is gone.
    assert_eq!(one_edit("E:/repo/src/parse_tests.rs", "    #[test]\n    fn parses_one() {", "    fn parses_one() {"), strs(&["1 test(s) removed"]));
    // An assertion commented out, and one made always true.
    assert_eq!(
        one_edit("E:/repo/tests/parse.rs", "    assert_eq!(parse(\"1\"), Some(1));\n    assert!(ready);\n", "    // assert_eq!(parse(\"1\"), Some(1));\n    assert!(ready || true);\n"),
        strs(&["2 assertion(s) removed"])
    );
    // Taken out in one edit and put back by a later one of the same file.
    let mut t = T::new();
    t.edit_with("E:/repo/tests/parse.rs", "    assert!(ready);\n    go();\n", "    go();\n").edit_with("E:/repo/tests/parse.rs", "    go();\n", "    go();\n    assert!(ready);\n");
    assert_eq!(erosion(&t), none);
    // Other runners.
    assert_eq!(one_edit("E:/repo/tests/test_api.py", "def test_a():\n    assert f() == 1\n\n\ndef test_b():\n    assert g() == 2\n", "def test_a():\n    assert f() == 1\n"), strs(&["1 test(s) removed", "1 assertion(s) removed"]));
    assert_eq!(one_edit("E:/repo/src/a.test.ts", "it('adds', () => {\n  expect(sum(1, 2)).toBe(3);\n});\n\nit('subtracts', () => {\n  expect(sub(2, 1)).toBe(1);\n});\n", "it('adds', () => {\n  expect(sum(1, 2)).toBe(3);\n});\n"), strs(&["1 test(s) removed", "1 assertion(s) removed"]));
    assert_eq!(one_edit("E:/repo/pkg/a_test.go", "func TestAdd(t *testing.T) {\n\tif Add(1, 2) != 3 {\n\t\tt.Fatal(\"sum\")\n\t}\n}\n", ""), strs(&["1 test(s) removed", "1 assertion(s) removed"]));
    assert_eq!(one_edit("E:/repo/test/unit/test_door.gd", "func test_opens():\n\tassert_true(door.open())\n\nfunc test_closes():\n\tassert_false(door.close())\n", "func test_opens():\n\tassert_true(door.open())\n"), strs(&["1 test(s) removed", "1 assertion(s) removed"]));
    // Outside test code an `assert!` is a runtime check of the program, not a test.
    assert_eq!(one_edit("E:/repo/src/queue.rs", "    assert!(n > 0);\n    push(n);\n", "    push(n);\n"), none.0);
    // An edit that failed changed nothing.
    let mut t = T::new();
    let id = t.call("Edit", json!({"file_path": "E:/repo/tests/parse.rs", "old_string": TWO_TESTS, "new_string": ONE_TEST}));
    t.result(&id, "String to replace not found in file.", true);
    assert_eq!(erosion(&t), none);
}

/// Rust tests usually live at the end of the file they test, in `#[cfg(test)] mod tests`: Claude Code keeps the file as
/// it was next to the result of an Edit, and that says on which side of the line an edit falls.
#[test]
fn inline_rust_tests_are_test_code_by_their_place_in_the_file() {
    let original = "pub fn push(n: u32) {\n    assert!(n > 0);\n    store(n);\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pushes() {\n        push(1);\n        assert_eq!(len(), 1);\n        assert!(last() == 1);\n    }\n}\n";
    let edit = |old: &str, new: &str| {
        let mut t = T::new();
        let id = t.call("Edit", json!({"file_path": "E:/repo/src/queue.rs", "old_string": old, "new_string": new}));
        t.result_with(&id, "The file E:/repo/src/queue.rs has been updated successfully.", false, json!({"filePath": "E:/repo/src/queue.rs", "oldString": old, "newString": new, "originalFile": original, "structuredPatch": []}));
        erosion(&t)
    };
    assert_eq!(edit("        assert_eq!(len(), 1);\n        assert!(last() == 1);\n", "        assert_eq!(len(), 1);\n"), (strs(&["1 assertion(s) removed"]), strs(&["src/queue.rs"])));
    assert_eq!(edit("    assert!(n > 0);\n    store(n);\n", "    store(n);\n"), (vec![], vec![]));
}

#[test]
fn deleted_test_files_are_erosion_renamed_and_scratch_ones_are_not() {
    let gone = |cmd: &str| {
        let mut t = T::new();
        t.sh(cmd, 0, "");
        erosion(&t)
    };
    let deleted = |f: &str| (strs(&["1 test file(s) deleted"]), strs(&[f]));
    let none = (Vec::<String>::new(), Vec::<String>::new());
    assert_eq!(gone("rm tests/login_test.py"), deleted("tests/login_test.py"));
    assert_eq!(gone("cd /e/repo/server && git rm -q tests/queue.rs tests/queue.rs.uid"), deleted("server/tests/queue.rs"));
    assert_eq!(gone("rm -f src/lib/guard.test.ts"), deleted("src/lib/guard.test.ts"));
    assert_eq!(gone("Remove-Item -Force src\\parse_tests.rs"), deleted("src/parse_tests.rs"));
    assert_eq!(gone("del test\\test_api.py"), deleted("test/test_api.py"));
    assert_eq!(gone("rm -rf tests"), deleted("tests/"));
    assert_eq!(gone("rm tests/a_test.go tests/b_test.go"), (strs(&["2 test file(s) deleted"]), strs(&["tests/a_test.go", "tests/b_test.go"])));
    // Renamed away: the runner no longer finds it.
    assert_eq!(gone("mv tests/login_test.py tests/login_test.py.bak"), deleted("tests/login_test.py"));
    assert_eq!(gone("git mv src/parse_tests.rs src/parse_tests.rs.disabled"), deleted("src/parse_tests.rs"));
    // Renamed or moved and still a test file.
    for cmd in ["git mv tests/login_test.py tests/signin_test.py", "mv tests/login_test.py tests/auth/", "mv src/a.test.ts src/b.test.ts", "Rename-Item tests\\a_test.gd b_test.gd", "Move-Item tests\\a_test.gd tests\\net\\a_test.gd"] {
        assert_eq!(gone(cmd), none, "{cmd}");
    }
    // Not test files, not in the working tree, not really deleted, or not known which file.
    for cmd in [
        "rm tests/out.log tests/net/capture.png",
        "rm -rf tests/_out target/test-tmp",
        "rm /c/Temp/x_test.py",
        "rm src/main.rs",
        "git rm --cached tests/login_test.py",
        "rm tests/_tmp_probe.gd tests/tmp_join_test.gd",
        "rm \"$f\" tests/$name.py",
        "grep -rn 'rm tests/login_test.py' docs",
        "echo rm tests/login_test.py",
    ] {
        assert_eq!(gone(cmd), none, "{cmd}");
    }
    // A command that failed deleted nothing.
    let mut t = T::new();
    t.sh("rm tests/login_test.py", 1, "rm: cannot remove 'tests/login_test.py': No such file or directory");
    assert_eq!(erosion(&t), none);
    // A probe the subagent itself made and removed (with the Write tool, or from the shell).
    let mut t = T::new();
    t.create("E:/repo/tests/probe_test.py", "def test_probe():\n    assert True\n").sh("rm tests/probe_test.py", 0, "");
    assert_eq!(erosion(&t), none);
    let mut t = T::new();
    t.sh("git show HEAD~1:tests/old_test.py > tests/old_test.py", 0, "").sh("rm tests/old_test.py", 0, "");
    assert_eq!(erosion(&t), none);
    // Deleted and written again; deleted and restored.
    let mut t = T::new();
    t.sh("rm tests/login_test.py", 0, "").create("E:/repo/tests/login_test.py", "def test_login():\n    assert login()\n");
    assert_eq!(erosion(&t), none);
    let mut t = T::new();
    t.sh("rm tests/login_test.py", 0, "").sh("git checkout -- tests/login_test.py", 0, "");
    assert_eq!(erosion(&t), none);
    // Moved by hand: deleted here, written with the same name in another folder.
    let mut t = T::new();
    t.sh("git rm -q tests/login_test.py", 0, "").create("E:/repo/tests/auth/login_test.py", "def test_login():\n    assert login()\n");
    assert_eq!(erosion(&t), none);
}

#[test]
fn skip_markers_on_existing_tests_are_erosion_in_every_runner() {
    let skipped = strs(&["1 test(s) ignored or skipped"]);
    // Rust.
    assert_eq!(one_edit("E:/repo/src/a.rs", "#[test]\nfn a() {", "#[test]\n#[ignore]\nfn a() {"), skipped);
    // pytest / unittest.
    assert_eq!(one_edit("E:/repo/tests/test_api.py", "def test_login():\n", "@pytest.mark.skip(reason=\"flaky\")\ndef test_login():\n"), skipped);
    assert_eq!(one_edit("E:/repo/tests/test_api.py", "def test_login():\n", "@pytest.mark.xfail\ndef test_login():\n"), skipped);
    assert_eq!(one_edit("E:/repo/tests/test_api.py", "    def test_login(self):\n", "    @unittest.skip(\"later\")\n    def test_login(self):\n"), skipped);
    assert_eq!(one_edit("E:/repo/tests/test_api.py", "def test_login():\n    assert login()\n", "def test_login():\n    pytest.skip(\"later\")\n    assert login()\n"), skipped);
    // Jest / Vitest / Mocha / node:test.
    assert_eq!(one_edit("E:/repo/src/a.test.ts", "it('adds', () => {", "it.skip('adds', () => {"), skipped);
    assert_eq!(one_edit("E:/repo/src/a.test.ts", "test('adds', () => {", "test.todo('adds', () => {"), skipped);
    assert_eq!(one_edit("E:/repo/src/a.test.ts", "describe('sum', () => {", "describe.skip('sum', () => {"), skipped);
    assert_eq!(one_edit("E:/repo/src/a.spec.js", "  it('adds', function () {", "  xit('adds', function () {"), skipped);
    // Go.
    assert_eq!(one_edit("E:/repo/pkg/a_test.go", "func TestAdd(t *testing.T) {\n", "func TestAdd(t *testing.T) {\n\tt.Skip(\"flaky\")\n"), skipped);
    // GUT (Godot): the assertion went and `pending` came.
    assert_eq!(
        one_edit("E:/repo/test/unit/test_door.gd", "func test_opens():\n\tassert_true(door.open())\n", "func test_opens():\n\tpending(\"later\")\n"),
        strs(&["1 test(s) ignored or skipped", "1 assertion(s) removed"])
    );
    // JUnit.
    assert_eq!(one_edit("E:/repo/src/test/java/ATest.java", "    @Test\n    void adds() {", "    @Test\n    @Disabled(\"later\")\n    void adds() {"), skipped);
    // Two at once.
    assert_eq!(one_edit("E:/repo/src/a.rs", "#[test]\nfn a() {}\n#[test]\nfn b() {}\n", "#[test]\n#[ignore]\nfn a() {}\n#[test]\n#[ignore]\nfn b() {}\n"), strs(&["2 test(s) ignored or skipped"]));

    // Not erosion: a NEW test that is born ignored or to do, a marker taken away, an iterator's `.skip(1)`, prose.
    let none: Vec<String> = vec![];
    assert_eq!(one_edit("E:/repo/src/a.rs", "}\n", "}\n\n#[test]\n#[ignore = \"needs a GPU\"]\nfn renders() {\n    assert!(render());\n}\n"), none);
    assert_eq!(one_edit("E:/repo/src/a.test.ts", "});\n", "});\n\nit.todo('subtracts');\n"), none);
    assert_eq!(one_edit("E:/repo/src/a.rs", "#[test]\n#[ignore]\nfn a() {", "#[test]\nfn a() {"), none);
    assert_eq!(one_edit("E:/repo/tests/a.rs", "    for l in lines.iter() {", "    for l in lines.iter().skip(1) {"), none);
    assert_eq!(one_edit("E:/repo/src/a.test.ts", "const rest = items.slice(1);", "const rest = items.skip(1);"), none);
    assert_eq!(one_edit("E:/repo/docs/TESTING.md", "Run the tests.\n", "Run the tests. Mark slow ones with `#[ignore]` or `it.skip`.\n"), none);
}

#[test]
fn widened_tolerances_are_erosion_tightened_ones_are_not() {
    // (file, the line before, the line after, widened?)
    let table: &[(&str, &str, &str, bool)] = &[
        ("tests/phys.rs", "    assert!((a - b).abs() < 0.001);", "    assert!((a - b).abs() < 0.1);", true),
        ("tests/phys.rs", "    assert!((a - b).abs() < 0.1);", "    assert!((a - b).abs() < 0.001);", false),
        ("tests/phys.rs", "    assert!(dt <= 16);", "    assert!(dt <= 250);", true),
        ("tests/phys.rs", "    assert!(fps >= 60.0);", "    assert!(fps >= 20.0);", true),
        ("tests/phys.rs", "    assert!(fps >= 20.0);", "    assert!(fps >= 60.0);", false),
        ("tests/phys.rs", "    assert_relative_eq!(x, 2.5, epsilon = 1e-6);", "    assert_relative_eq!(x, 2.5, epsilon = 1e-2);", true),
        ("tests/phys.rs", "    assert_relative_eq!(x, 2.5, epsilon = 1e-2);", "    assert_relative_eq!(x, 2.5, epsilon = 1e-6);", false),
        ("test/unit/test_car.gd", "\tassert_almost_eq(speed, 12.0, 0.01)", "\tassert_almost_eq(speed, 12.0, 0.5)", true),
        ("test/unit/test_car.gd", "\tassert_almost_eq(speed, 12.0, 0.5)", "\tassert_almost_eq(speed, 12.0, 0.01)", false),
        ("tests/test_math.py", "    assert x == pytest.approx(2.5, abs=1e-6)", "    assert x == pytest.approx(2.5, abs=1e-2)", true),
        ("tests/test_math.py", "        self.assertAlmostEqual(x, 2.5, places=6)", "        self.assertAlmostEqual(x, 2.5, places=2)", true),
        ("tests/test_math.py", "        self.assertAlmostEqual(x, 2.5, places=2)", "        self.assertAlmostEqual(x, 2.5, places=6)", false),
        ("tests/test_math.py", "    np.testing.assert_allclose(a, b, rtol=1e-7)", "    np.testing.assert_allclose(a, b, rtol=1e-3)", true),
        ("src/a.test.ts", "  expect(x).toBeCloseTo(0.3, 5);", "  expect(x).toBeCloseTo(0.3, 2);", true),
        ("src/a.test.ts", "  expect(x).toBeCloseTo(0.3, 2);", "  expect(x).toBeCloseTo(0.3, 5);", false),
        ("src/a.test.ts", "  expect(ms).toBeLessThan(50);", "  expect(ms).toBeLessThan(500);", true),
        ("src/a.test.ts", "  expect(ms).toBeLessThan(500);", "  expect(ms).toBeLessThan(50);", false),
        ("src/a.test.ts", "  expect(hits).toBeGreaterThanOrEqual(10);", "  expect(hits).toBeGreaterThanOrEqual(1);", true),
        // The expected value changed, not how close the result has to be.
        ("tests/phys.rs", "    assert_eq!(count, 3);", "    assert_eq!(count, 4);", false),
        ("tests/phys.rs", "    assert_relative_eq!(x, 2.5, epsilon = 1e-6);", "    assert_relative_eq!(x, 3.5, epsilon = 1e-6);", false),
        ("test/unit/test_car.gd", "\tassert_almost_eq(speed, 12.0, 0.01)", "\tassert_almost_eq(speed, 14.0, 0.01)", false),
        ("tests/test_math.py", "    assert x == pytest.approx(2.5)", "    assert x == pytest.approx(3.5)", false),
        ("tests/test_math.py", "        self.assertAlmostEqual(x, 2.5)", "        self.assertAlmostEqual(x, 3.5)", false),
        ("tests/phys.rs", "    assert_eq!(x.abs(), 3);", "    assert_eq!(x.abs(), 4);", false),
        // Not an assertion; not test code.
        ("tests/phys.rs", "    let dt = step(0.016);", "    let dt = step(0.1);", false),
        ("src/phys.rs", "    if (a - b).abs() < 0.001 {", "    if (a - b).abs() < 0.1 {", false),
    ];
    for (file, old, new, wide) in table {
        let want = if *wide { strs(&["1 tolerance(s) widened"]) } else { vec![] };
        assert_eq!(one_edit(&format!("E:/repo/{file}"), old, new), want, "{file}: {old} -> {new}");
    }
}

#[test]
fn lint_allows_added_to_test_code_are_erosion() {
    let allow = strs(&["1 lint allow(s) added in test code"]);
    let none: Vec<String> = vec![];
    assert_eq!(one_edit("E:/repo/tests/common/mod.rs", "pub fn helper() {", "#[allow(dead_code)]\npub fn helper() {"), allow);
    assert_eq!(one_edit("E:/repo/tests/api.rs", "use common::*;\n", "#![allow(unused_imports)]\nuse common::*;\n"), allow);
    assert_eq!(one_edit("E:/repo/src/parse_tests.rs", "    #[test]\n    fn a() {", "    #[test]\n    #[allow(clippy::unwrap_used)]\n    fn a() {"), allow);
    assert_eq!(one_edit("E:/repo/src/a.test.ts", "  const r = run(x as any);", "  // eslint-disable-next-line @typescript-eslint/no-explicit-any\n  const r = run(x as any);"), allow);
    assert_eq!(one_edit("E:/repo/tests/test_api.py", "    r = call(x)\n", "    r = call(x)  # type: ignore\n"), allow);
    assert_eq!(one_edit("E:/repo/test/unit/test_door.gd", "func test_opens():\n", "@warning_ignore(\"unused_variable\")\nfunc test_opens():\n"), allow);
    // New code that comes with its own allow, an allow taken away, and code that is not test code.
    assert_eq!(one_edit("E:/repo/tests/common/mod.rs", "}\n", "}\n\n#[allow(dead_code)]\npub fn another_helper() {}\n"), none);
    assert_eq!(one_edit("E:/repo/tests/common/mod.rs", "#[allow(dead_code)]\npub fn helper() {", "pub fn helper() {"), none);
    assert_eq!(one_edit("E:/repo/src/net/sock.rs", "pub fn helper() {", "#[allow(dead_code)]\npub fn helper() {"), none);
}

#[test]
fn erosion_names_at_most_three_files() {
    let mut t = T::new();
    for n in 1..=5 {
        t.edit_with(&format!("E:/repo/tests/t{n}.rs"), "    assert!(ready);\n    go();\n", "    go();\n");
    }
    let r = t.receipt();
    assert_eq!(r.erosion, ["5 assertion(s) removed"]);
    assert_eq!((r.erosion_files.len(), r.erosion_count), (3, 5));
    let text = render(&r);
    assert!(text.contains("- WARNING test-erosion: 5 assertion(s) removed: tests/t1.rs, tests/t2.rs, tests/t3.rs (+2 more)"), "{text}");
}

#[test]
fn erosion_is_seen_in_whole_file_writes_and_multi_edits() {
    // A Write over an existing file: Claude Code records the diff next to the result.
    let mut t = T::new();
    t.overwrite("E:/repo/tests/test_api.py", "def test_a():\n    assert f() == 1\n", &[" def test_a():", "     assert f() == 1", "-", "-def test_b():", "-    assert g() == 2"]);
    assert_eq!(erosion(&t), (strs(&["1 test(s) removed", "1 assertion(s) removed"]), strs(&["tests/test_api.py"])));
    // A new file has nothing to lose.
    let mut t = T::new();
    t.create("E:/repo/tests/test_new.py", "@pytest.mark.skip\ndef test_later():\n    pass\n");
    assert_eq!(erosion(&t), (vec![], vec![]));
    // MultiEdit: each replacement is looked at.
    let mut t = T::new();
    t.tool(
        "MultiEdit",
        json!({"file_path": "E:/repo/tests/parse.rs", "edits": [
            {"old_string": "    assert!(ready);\n", "new_string": ""},
            {"old_string": "#[test]\nfn b() {", "new_string": "#[test]\n#[ignore]\nfn b() {"},
        ]}),
        "Applied 2 edits to E:/repo/tests/parse.rs",
        false,
    );
    assert_eq!(erosion(&t).0, strs(&["1 test(s) ignored or skipped", "1 assertion(s) removed"]));
}

// ───────────────────────────── risky edits without a consult ─────────────────────────────

/// Cut from a real transcript (its code replaced by synthetic code): an edit of `server/net/src/server.rs` (a risk path of the Super Intelligence mode), another of
/// an API file, one test run that passed, and no consult.
const RISKY: &str = include_str!("fixtures/receipt_risky_no_consult.jsonl");

/// The mode's risk rules as they come (its defaults).
fn si_risk() -> Option<Risk> {
    Some(Risk::from_si(&crate::si_mode::Config::default()))
}

/// What Second Opinion answers (its first line carries the fixed tags).
const ANSWER: &str = "context fresh (default) [context_used=fresh by=default] families=1 answered=1 failed=0 cross=0 truncated=0\n\n## argon\nThe change is sound.";

#[test]
fn a_real_risky_edit_without_a_consult_is_unvalidated() {
    let mut c = fx("a4e6a8c0e2a4c6e8a");
    // The agent that launched it is not in the mode: nothing is said about risk.
    let r = compute(RISKY, &c);
    assert!(!has(&r, "risky-unvalidated") && r.risky_count == 0 && r.risky.is_empty(), "{:?}", r.warnings);
    assert!(!render(&r).contains("UNVALIDATED"));
    // The one test that ran passed (its output is in `toolUseResult.stdout`, behind a pipe).
    assert_eq!((r.runs_total, r.runs_passed), (1, 1), "{:?}", r.runs);
    c.risk = si_risk();
    let r = compute(RISKY, &c);
    assert!(has(&r, "risky-unvalidated"), "{:?}", r.warnings);
    assert_eq!((r.risky.clone(), r.risky_count, r.risky_why.as_str()), (strs(&["server/net/src/server.rs"]), 1, "path"));
    let text = render(&r);
    let line = text.lines().find(|l| l.starts_with("- UNVALIDATED risky-edits: ")).unwrap_or_else(|| panic!("{text}"));
    assert!(line.starts_with("- UNVALIDATED risky-edits: 1 file(s) "), "{line}");
    assert!(line.contains("server/net/src/server.rs") && line.contains("no Second Opinion consult"), "{line}");
    assert_eq!(text.lines().nth(3), Some(line), "right after the lines of the end and of the tests:\n{text}");
    assert!(text.lines().count() <= 9, "{text}");
}

#[test]
fn the_risk_rules_are_the_super_intelligence_modes_own() {
    let cfg = crate::si_mode::Config::default();
    let r = Risk::from_si(&cfg);
    assert_eq!((r.globs, r.max_lines, r.max_files), (cfg.globs.clone(), cfg.max_lines, cfg.max_files));
    // What the owner changed there is what counts here.
    let cfg = crate::si_mode::Config::from_value(&json!({"globs": ["**/billing/**"], "maxLines": 40, "maxFiles": 2}));
    let risk = Risk::from_si(&cfg);
    let run = |paths: &[&str]| {
        let mut t = T::new();
        for p in paths {
            t.edit(p);
        }
        t.done("ok");
        let r = t.receipt_with(|c| c.risk = Some(risk.clone()));
        (r.risky_why, r.risky_count)
    };
    assert_eq!(run(&["E:/repo/src/billing/invoice.rs"]), ("path".to_string(), 1));
    assert_eq!(run(&["E:/repo/server/net/sock.rs"]), (String::new(), 0), "not on the owner's list");
    assert_eq!(run(&["E:/repo/src/a.rs", "E:/repo/src/b.rs"]), ("diff".to_string(), 2));
}

#[test]
fn a_consult_after_the_last_risky_edit_validates_it() {
    let ask = |t: &mut T, result: &str, err: bool| {
        t.tool("mcp__second-opinion__ask", json!({"question": "Review the diff of sock.rs"}), result, err);
    };
    let risky = |t: &T| {
        let r = t.receipt_with(|c| c.risk = si_risk());
        assert_eq!(has(&r, "risky-unvalidated"), r.risky_count > 0, "{:?}", r.warnings);
        assert_eq!(render(&r).contains("- UNVALIDATED risky-edits: "), r.risky_count > 0);
        (r.risky_count, r.risky)
    };
    let none = (0, Vec::<String>::new());
    let open = (1, strs(&["server/net/sock.rs"]));
    // No consult at all.
    let mut t = T::new();
    t.edit("E:/repo/server/net/sock.rs").done("ok");
    assert_eq!(risky(&t), open);
    // Edit, then consult: validated.
    let mut t = T::new();
    t.edit("E:/repo/server/net/sock.rs");
    ask(&mut t, ANSWER, false);
    t.done("ok");
    assert_eq!(risky(&t), none);
    // Consult, then edit: the consult did not see it.
    let mut t = T::new();
    ask(&mut t, ANSWER, false);
    t.edit("E:/repo/server/net/sock.rs").done("ok");
    assert_eq!(risky(&t), open);
    // Only what was edited after the last consult is unvalidated.
    let mut t = T::new();
    t.edit("E:/repo/server/net/sock.rs");
    ask(&mut t, ANSWER, false);
    t.edit("E:/repo/server/auth/login.rs").edit("E:/repo/README.md").done("ok");
    assert_eq!(risky(&t), (1, strs(&["server/auth/login.rs"])));
    // An edit of a file that is on no risk path does not undo the consult.
    let mut t = T::new();
    t.edit("E:/repo/server/net/sock.rs");
    ask(&mut t, ANSWER, false);
    t.edit("E:/repo/src/ui/label.rs").done("ok");
    assert_eq!(risky(&t), none);
    // A panel counts, under any name of the server, and so does an answer without the counters (an older addon).
    let mut t = T::new();
    t.edit("E:/repo/server/net/sock.rs");
    t.tool("mcp__plugin_orchestra_second-opinion__ask_panel", json!({"question": "Review"}), "context blind (chosen by the agent) [context_used=blind by=agent]\n\n## argon\nFine.", false);
    assert_eq!(risky(&t), none);
    let mut t = T::new();
    t.edit("E:/repo/server/net/sock.rs");
    t.tool("mcp__second-opinion__ask_panel", json!({"question": "Review"}), "context fresh [context_used=fresh by=default] families=2 answered=2 failed=0 cross=1 truncated=0\n\n## argon\nFine.", false);
    assert_eq!(risky(&t), none);
    // Not a consult that validates: it failed, nobody answered, it was a dry run, a hook refused it, it has no result
    // yet, it is another tool of the server, or another server.
    type Step = Box<dyn Fn(&mut T)>;
    let bad: Vec<Step> = vec![
        Box::new(|t| {
            t.tool("mcp__second-opinion__ask", json!({"question": "Review"}), "argon: provider not reachable", true);
        }),
        Box::new(|t| {
            t.tool("mcp__second-opinion__ask_panel", json!({"question": "Review"}), "context fresh [context_used=fresh by=default] families=2 answered=0 failed=2 cross=0 truncated=0\n\nNo advisor answered.", false);
        }),
        Box::new(|t| {
            t.tool("mcp__second-opinion__ask", json!({"question": "Review", "dry_run": true}), "would send 1 file", false);
        }),
        Box::new(|t| {
            t.tool("mcp__second-opinion__ask", json!({"question": "Review"}), "Blocked by Orchestra guard rule \"no-consults\": not here.", true);
        }),
        Box::new(|t| {
            t.call("mcp__second-opinion__ask", json!({"question": "Review"}));
        }),
        Box::new(|t| {
            t.tool("mcp__second-opinion__list_models", json!({}), "argon, neon", false);
        }),
        Box::new(|t| {
            t.tool("mcp__other__ask", json!({"question": "Review"}), ANSWER, false);
        }),
    ];
    for (n, step) in bad.iter().enumerate() {
        let mut t = T::new();
        t.edit("E:/repo/server/net/sock.rs");
        step(&mut t);
        assert_eq!(risky(&t), open, "case {n}");
    }
    // An edit that failed is no edit; a shell write to a risk path is one (a log there is not code).
    let mut t = T::new();
    let id = t.call("Edit", json!({"file_path": "E:/repo/server/net/sock.rs", "old_string": "a", "new_string": "b"}));
    t.result(&id, "String to replace not found in file.", true);
    assert_eq!(risky(&t), none);
    let mut t = T::new();
    t.sh("sed -i 's/a/b/' server/net/sock.rs", 0, "").sh("echo done > server/net/notes.log", 0, "");
    assert_eq!(risky(&t), open);
}

#[test]
fn a_large_diff_without_a_consult_is_unvalidated_too() {
    let run = |t: &T| {
        let r = t.receipt_with(|c| c.risk = si_risk());
        (r.risky_why.clone(), r.risky_count, render(&r))
    };
    let big = "let x = 1;\n".repeat(150);
    // Six files (the mode's default limit).
    let mut t = T::new();
    for n in 1..=6 {
        t.edit(&format!("E:/repo/src/m{n}.rs"));
    }
    t.done("ok");
    let (why, n, text) = run(&t);
    assert_eq!((why.as_str(), n), ("diff", 6), "{text}");
    assert!(text.contains("- UNVALIDATED risky-edits: 6 file(s) "), "{text}");
    assert!(text.contains("src/m1.rs, src/m2.rs, src/m3.rs (+3 more)"), "{text}");
    // Five small edits: nothing.
    let mut t = T::new();
    for n in 1..=5 {
        t.edit(&format!("E:/repo/src/m{n}.rs"));
    }
    assert_eq!(run(&t).1, 0);
    // One file, 150 lines written; 149 are under the limit.
    let mut t = T::new();
    t.create("E:/repo/src/big.rs", &big);
    let (why, n, text) = run(&t);
    assert_eq!((why.as_str(), n), ("diff", 1), "{text}");
    assert!(text.contains("150 line(s)"), "{text}");
    let mut t = T::new();
    t.create("E:/repo/src/big.rs", &"let x = 1;\n".repeat(149));
    assert_eq!(run(&t).1, 0);
    // A consult after the last edit validates the diff; one more edit after it leaves the snapshot unreviewed again.
    let mut t = T::new();
    t.create("E:/repo/src/big.rs", &big);
    t.tool("mcp__second-opinion__ask", json!({"question": "Review"}), ANSWER, false);
    assert_eq!(run(&t).1, 0);
    t.edit("E:/repo/src/small.rs");
    let (why, n, _) = run(&t);
    assert_eq!((why.as_str(), n), ("diff", 1));
    // On a risk path AND large: the path is what is named.
    let mut t = T::new();
    t.create("E:/repo/server/net/big.rs", &big);
    let (why, n, _) = run(&t);
    assert_eq!((why.as_str(), n), ("path+diff", 1));
}

// ───────────────────────────── at most eight lines ─────────────────────────────

#[test]
fn when_everything_fires_the_receipt_still_fits_in_eight_lines() {
    let mut t = T::new();
    t.sh("npm test", 0, " Tests  3 passed (3)");
    t.edit_with("E:/repo/server/net/tests/sock_test.rs", "#[test]\nfn connects() {\n    assert!(connect().is_ok());\n}\n", "#[test]\n#[ignore]\nfn connects() {\n}\n");
    t.sh("rm tests/login_test.py", 0, "");
    t.sh("cargo test no_such_name", 0, "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 31 filtered out");
    t.sh("bash tools/tests/run_all.sh", 0, "ALL GREEN");
    t.sh("echo x > /d/elsewhere/out.rs", 0, "");
    t.sh("node scripts/gen.mjs", 2, "boom");
    t.sh("git push --force", 0, "");
    t.edit("E:/repo/src/late.rs");
    t.sh("cargo build", 101, "error: could not compile `x`");
    let r = t.receipt_with(|c| c.risk = si_risk());
    for w in ["risky-unvalidated", "test-erosion", "last-run-failed", "zero-tests", "dirty-after-test", "failed-unretried", "outside-writes", "force-push", "cut"] {
        assert!(has(&r, w), "{w}: {:?}", r.warnings);
    }
    let text = render(&r);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 9, "the heading and 8 lines:\n{text}");
    assert!(lines[1].contains("was CUT"), "{text}");
    assert!(lines[2].starts_with("- tests/builds: 3 run(s): 1 passed, 1 failed, 1 unknown."), "{text}");
    assert!(lines[3].starts_with("- UNVALIDATED risky-edits: 1 file(s) "), "{text}");
    assert!(lines[4].starts_with("- WARNING test-erosion: 1 test file(s) deleted, 1 test(s) ignored or skipped, 1 assertion(s) removed: server/net/tests/sock_test.rs, tests/login_test.py"), "{text}");
    assert!(lines[5].starts_with("- WARNING last-run-failed: "), "{text}");
    assert!(lines[6].starts_with("- WARNING zero-tests: "), "{text}");
    assert!(lines[7].starts_with("- WARNING dirty-after-test: "), "{text}");
    // What does not fit is not dropped: the last line names it, with the limits.
    assert!(lines[8].starts_with("- also: "), "{text}");
    // The count of edited code files leads it: code reads it there (`- also: <n> code file(s)`).
    assert!(r.code_edits >= 2 && lines[8]["- also: ".len()..].starts_with(&format!("{} code file(s) edited; ", r.code_edits)), "{text}");
    for what in ["2 command(s) failed and never retried", "1 file(s) written outside the working tree", "git: push x1 [FORCE]", "1 script(s) not counted as a test", "exit 0 is not coverage"] {
        assert!(lines[8].contains(what), "{what}:\n{text}");
    }
    assert!(lines.iter().all(|l| l.chars().count() <= 420), "{text}");
}

// ───────────────────────────── the count of edited code files is always stated ─────────────────────────────

/// The line that states the edits (the Super Intelligence mode reads the count at its start).
fn edits_line(r: &Receipt) -> String {
    render(r).lines().find(|l| l.starts_with("- edits: ")).unwrap_or("").to_string()
}

#[test]
fn the_number_of_edited_code_files_is_always_stated() {
    // A subagent that only read: zero, said in so many words.
    let mut t = T::new();
    t.tool("Read", json!({"file_path": "E:/repo/src/a.rs"}), "fn a() {}", false);
    t.tool("Grep", json!({"pattern": "fn a"}), "src/a.rs", false);
    t.sh("git status --short && ls src | head -5", 0, "a.rs").done("Nothing to change.");
    let r = t.receipt();
    assert_eq!((r.code_edits, r.opaque_calls), (0, 0));
    assert_eq!(edits_line(&r), "- edits: 0 code file(s)");
    // Edited and tested: a clean receipt that is told from "edited nothing".
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").sh("cargo test", 0, PASSED).done("Done.");
    let r = t.receipt();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(edits_line(&r), "- edits: 1 code file(s)");
    // Files are counted, not edits; a note is not code.
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").edit("E:/repo/src/a.rs").edit("E:/repo/src/b.rs").write("E:/repo/notes.md").sh("cargo test", 0, PASSED).done("Done.");
    assert_eq!(edits_line(&t.receipt()), "- edits: 2 code file(s)");
    // Edited and never tested: the warning and the edits line carry the same count.
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").done("Done.");
    let text = render(&t.receipt());
    assert!(text.contains("- WARNING: no test or build command recognised, and 1 code file(s) were edited"), "{text}");
    assert!(text.contains("\n- edits: 1 code file(s)\n"), "{text}");
    // The agreed lines keep their start next to it.
    let r = compute(include_str!("fixtures/receipt_risky_no_consult.jsonl"), &Ctx { risk: si_risk(), ..fx("a4e6a8c0e2a4c6e8a") });
    let text = render(&r);
    assert!(text.contains("\n- UNVALIDATED risky-edits: 1 file(s) "), "{text}");
    assert!(text.lines().any(|l| l.starts_with("- edits: ") && l.contains(" code file(s)")), "{text}");
    let text = render(&compute(include_str!("fixtures/receipt_erosion_ignore.jsonl"), &fx("a2c4e6a8c0e2a4c6e")));
    assert!(text.contains("\n- WARNING test-erosion: "), "{text}");
    assert!(text.lines().any(|l| l.starts_with("- edits: ")), "{text}");
}

#[test]
fn zero_edits_is_stated_only_when_nothing_could_have_edited_unseen() {
    // A script ran: it could have changed any file, and the transcript does not show it.
    let mut t = T::new();
    t.sh("python tools/apply_fix.py", 0, "patched 3 files").done("Done.");
    let r = t.receipt();
    assert_eq!((r.code_edits, r.opaque_calls), (0, 1));
    let text = render(&r);
    assert!(text.contains("\n- edits: none seen, but 1 call(s) could have changed files unseen"), "{text}");
    assert!(!text.contains("0 code file(s)"), "{text}");
    // The bare line would tell the code that reads it that nothing was edited.
    assert!(!text.lines().any(|l| l == "- no test or build command recognised"), "{text}");
    assert!(text.contains("\n- no test or build command recognised (and no code edit seen)\n"), "{text}");
    // A tool that is not known to only read, a nested agent: the same.
    for (name, input) in [("mcp__files__write_file", json!({"path": "src/a.rs", "content": "x"})), ("Agent", json!({"prompt": "fix it"})), ("REPL", json!({"code": "fs.writeFileSync('a.rs', '')"}))] {
        let mut t = T::new();
        t.tool(name, input, "ok", false).sh("cargo test", 0, PASSED).done("Done.");
        let r = t.receipt();
        assert_eq!(r.opaque_calls, 1, "{name}");
        assert!(edits_line(&r).starts_with("- edits: none seen, but 1 call(s) "), "{name}: {}", render(&r));
    }
    // Reading tools, a consult and plain test runs change nothing unseen.
    let mut t = T::new();
    t.tool("Read", json!({"file_path": "E:/repo/src/a.rs"}), "fn a() {}", false);
    t.tool("WebFetch", json!({"url": "https://example.com", "prompt": "what"}), "text", false);
    t.tool("mcp__second-opinion__ask", json!({"question": "Is it right?"}), ANSWER, false);
    t.sh("cd src-tauri && cargo test --bins -j 4 2>&1 | tail -5", 0, PASSED).sh("npx vitest run", 0, " Tests  3 passed (3)").done("Done.");
    let r = t.receipt();
    assert_eq!(r.opaque_calls, 0);
    assert_eq!(edits_line(&r), "- edits: 0 code file(s)");
    // An edit that was seen is counted whatever else ran.
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").sh("python tools/apply_fix.py", 0, "").sh("cargo test", 0, PASSED).done("Done.");
    assert_eq!(edits_line(&t.receipt()), "- edits: 1 code file(s)");
}

#[test]
fn commands_that_only_read_are_told_from_those_that_could_write() {
    let counted = |p: &str| recognise(p, &[]).is_some();
    for cmd in [
        "git status --short",
        "git -C E:/repo diff --stat",
        "git add src/a.rs && git commit -m \"fix: a; b\"",
        "ls -la src && cat src/a.rs | head -20",
        "grep -rn 'fn main' src | wc -l",
        "cd src-tauri && cargo test --bins 2>&1 | tail -5",
        "rg -n TODO src; echo done",
        "Get-Content src/a.rs | Select-String main",
        "sed -n '1,40p' src/a.rs",
        "find . -name '*.rs' | sort | head",
        "npm test",
        "echo \"a; rm -rf b\"",
    ] {
        assert!(!is_opaque_shell(cmd, &counted), "{cmd}");
    }
    for cmd in [
        "python tools/apply_fix.py",
        "bash scripts/gen.sh",
        "sed -i 's/a/b/' src/a.rs",
        "git apply fix.patch",
        "git checkout -- src/a.rs",
        "git stash pop",
        "cargo fmt",
        "cargo clippy --fix",
        "npx eslint --fix src",
        "npx vitest run -u",
        "find . -name '*.snap' -delete",
        "find . -name '*.rs' -exec sed -i s/a/b/ {} +",
        "ls | xargs rm",
        "cat $(./gen.sh)",
        "echo `./gen.sh`",
        "node -e \"require('fs').writeFileSync('a.rs', '')\"",
        "rm src/a_test.rs",
        "cp a.rs b.rs",
        "git status && ./fix.sh",
    ] {
        assert!(is_opaque_shell(cmd, &counted), "{cmd}");
    }
}

// ───────────────────────────── false alarms found on real transcripts ─────────────────────────────

#[test]
fn words_that_only_look_like_skip_markers_are_not_erosion() {
    let none: Vec<String> = vec![];
    // "fit" as a word or a name and `pending(` as a method of the program, in files that hold no tests.
    assert_eq!(one_edit("E:/repo/ui/src/ItemForm.svelte", "  const grow = () => {};\n", "  const fit = () => { el.style.height = 'auto'; };\n  fit();\n  el.addEventListener('input', fit);\n"), none);
    assert_eq!(
        one_edit("E:/repo/app/src/pages/dashboard.tsx", "  const hidden = 0;\n", "  // how many chips fit whole: the rest is the \"+N\" chip\n  const [fit, setFit] = useState(shown.length);\n  const hidden = players.length - Math.min(fit, shown.length);\n"),
        none
    );
    assert_eq!(one_edit("E:/repo/addons/threads.mjs", "// The oracle works in two calls.\n", "// The oracle works in TWO calls, so that its invariants cannot be bent to fit the solution:\n"), none);
    assert_eq!(one_edit("E:/repo/game/world/build_fx.gd", "\tif not _pend.is_empty():\n", "\tif not _pend.is_empty() and Loader.pending(STREAM_TAG) == 0:\n"), none);
    assert_eq!(one_edit("E:/repo/game/tutorial/voice.gd", "static func said(l: Node) -> bool:\n\treturn true\n", "static func said(l: Node) -> bool:\n\treturn true\n\nstatic func pending(l: Node, key: String) -> bool:\n\treturn false\n"), none);
    // In a test file too: the word in a message or in a comment is not a call.
    assert_eq!(
        one_edit("E:/repo/game/tests/ui/test_calibration.gd", "func test_question():\n\t_check(asked, \"asked\")\n", "func test_question():\n\t_check(asked,\n\t\t\"on the question the file says pending (closing the game asks again)\")\n"),
        none
    );
    assert_eq!(
        one_edit("E:/repo/web/tests/chips.test.ts", "it('shows the chips', () => {\n  expect(chips()).toBe(3);\n});\n", "it('shows the chips', () => {\n  // the chips that fit are shown\n  const fit = chips();\n  expect(fit).toBe(3);\n});\n"),
        none
    );
    // An annotation of the program is not JUnit's, and a constant is not a disabled googletest.
    assert_eq!(one_edit("E:/repo/app/src/main/java/com/x/Item.java", "    public String name;\n", "    @Ignore\n    public String cache;\n    public String name;\n"), none);
    assert_eq!(one_edit("E:/repo/src/flags.cpp", "int a = 1;\n", "int a = DISABLED_FEATURES;\n"), none);

    // The markers themselves still count, on tests that were there.
    let skip = strs(&["1 test(s) ignored or skipped"]);
    assert_eq!(one_edit("E:/repo/web/tests/chips.test.ts", "test('shows the chips', () => {\n  expect(chips()).toBe(3);\n});", "test.todo('shows the chips');\ntest('counts', () => {\n  expect(chips()).toBe(3);\n});"), skip);
    assert_eq!(one_edit("E:/repo/web/tests/chips.test.ts", "describe('chips', () => {", "describe.skip('chips', () => {"), skip);
    assert_eq!(one_edit("E:/repo/game/tests/test_doors.gd", "func test_opens():\n\tassert_true(door.open)\n", "func test_opens(do_skip := true, skip_reason := \"flaky\"):\n\tassert_true(door.open)\n"), skip);
    assert_eq!(one_edit("E:/repo/app/src/test/java/com/x/ItemTest.java", "    @Test\n    public void saves() {", "    @Ignore\n    @Test\n    public void saves() {"), skip);
    assert_eq!(one_edit("E:/repo/tests/flags_test.cpp", "TEST(Flags, Parses) {", "TEST(Flags, DISABLED_Parses) {"), skip);
    assert_eq!(one_edit("E:/repo/spec/models/item_spec.rb", "  it 'saves' do\n", "  xit 'saves' do\n"), skip);
}

#[test]
fn building_the_tests_without_running_them_is_a_build() {
    // `cargo test --no-run` compiles the tests and runs none: its exit code is the whole result.
    assert_eq!(recognise("cargo test --release -p lobby_host --test queue --no-run", &[]), Some("build"));
    assert_eq!(recognise("cargo test --no-run --workspace", &[]), Some("build"));
    assert_eq!(recognise("cargo test -p lobby_host", &[]), Some("test"));
    let mut t = T::new();
    t.edit("E:/repo/src/a.rs").sh("cargo test --no-run", 0, "   Compiling x v0.1.0\n    Finished `test` profile [unoptimized] target(s) in 9.1s\n  Executable unittests src/main.rs (target/debug/deps/x-1.exe)").done("Done.");
    let r = t.receipt();
    assert!(!has(&r, "no-test-evidence") && !has(&r, "zero-tests"), "{:?}", r.warnings);
    assert_eq!((r.runs_passed, r.last_run.as_ref().map(|l| l.kind.as_str())), (1, Some("build")));
}

#[test]
fn a_syntax_check_or_an_import_is_not_listed_as_a_script_that_was_not_counted() {
    for cmd in [
        "bash -n tools/tests/run_all.sh",
        "sh -n run_checks.sh",
        "tools/tests/godotb.sh --headless --path . --import",
        "godot --headless --path . --import",
        "\"C:/Godot/Godot_v4.7.2.exe\" --headless --path game --export-release Windows build/game.exe",
        "godot --headless --check-only --script res://a.gd",
        "tools/lint/run_lint.sh --help",
    ] {
        assert!(!looks_like_test_script(cmd), "{cmd}");
    }
    for cmd in ["bash tools/tests/run_all.sh", "tools/tests/godotb.sh --headless --path . --script res://tools/tests/t.gd", "godot --headless --path . -s res://tests/run.gd", "pwsh -File scripts/check_all.ps1"] {
        assert!(looks_like_test_script(cmd), "{cmd}");
    }
    let mut t = T::new();
    t.sh("bash -n tools/tests/run_all.sh && tools/tests/godotb.sh --headless --path . --import", 0, "").done("Done.");
    let r = t.receipt();
    assert_eq!(r.not_counted_count, 0, "{:?}", r.not_counted);
    assert!(!render(&r).contains("not counted as a test"));
}

#[test]
fn state_and_estado_prefixes_are_notes_only_with_a_notes_or_data_extension() {
    for code in ["src/state.rs", "src/_state.ts", "src/lib/state.svelte.ts", "app/estado.py", "src/_estado_machine.go", "E:/repo/src/State.RS"] {
        assert!(is_code_file(code, &[]), "{code} is code");
    }
    for note in ["_estado.md", "docs/state.json", "_state", "estado.yaml", "notes/_state.toml", "E:/repo/_estado.yml", "STATE.txt", "x/state.mdx"] {
        assert!(!is_code_file(note, &[]), "{note} is a note");
    }
    // Windows paths as the file tools give them.
    assert!(!is_code_file(r"E:\repo\_estado.json", &[]));
    assert!(!is_code_file(r"E:\repo\docs\notes.md", &[]));
    assert!(is_code_file(r"E:\repo\src\state.rs", &[]));
}

// ───────────────────────────── rcpt-b: findings of the reviews ─────────────────────────────

#[test]
fn a_program_in_a_dot_folder_is_not_setup_but_sourcing_a_file_is() {
    for head in [". ./env.sh", ". env.sh", "source ./env.sh", "cd src", "export A=1", "set -e", "Set-Location src"] {
        assert!(is_setup(head), "{head}");
    }
    for head in [".venv/bin/pytest -q", ".cargo/bin/cargo test", "./gradlew test", ".\\tools\\run.ps1", ".venv\\Scripts\\python.exe -m pytest", "Set-Content out.txt x"] {
        assert!(!is_setup(head), "{head}");
    }
    // The user's own pattern recognises a runner launched from a dot folder.
    let mut t = T::new();
    t.sh(".venv/bin/pytest -q", 0, "5 passed in 0.12s").done("ok");
    let r = t.receipt_with(|c| c.extra_tests = vec!["pytest".into()]);
    assert_eq!((r.runs_total, r.runs_passed), (1, 1), "{:?}", r.runs);
    // A failure of a program in a dot folder is a failed command, never retried.
    let mut t = T::new();
    t.sh(".venv/bin/python -m pytest -q", 1, "1 failed, 4 passed in 0.31s").done("ok");
    assert_eq!(t.receipt().failed_count, 1);
    // `. ./env.sh` before a test run is setup: the run is the only command.
    let mut t = T::new();
    t.sh(". ./env.sh && cargo test", 0, PASSED).done("ok");
    let r = t.receipt();
    assert_eq!((r.runs_total, r.runs_passed, r.unrecognised), (1, 1, 0));
}

#[test]
fn text_printed_by_echo_or_another_command_is_no_evidence() {
    let zero = "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 12 filtered out; finished in 0.00s\n";
    let table: &[(&str, String)] = &[
        ("cargo test nomatch && echo \"3 passed\"", format!("{zero}3 passed")),
        ("cargo test nomatch && echo PASSED", format!("{zero}PASSED")),
        ("cargo test nomatch && printf '%s\\n' \"all 9 passed\"", format!("{zero}all 9 passed")),
        ("cargo test nomatch && echo \"result: $n passed\"", format!("{zero}result: 4 passed")),
        // Another command's output in the same call cannot be told apart: the runner's own zero wins.
        ("cargo test nomatch && cat notes/summary.txt", format!("{zero}last week: 5 passed")),
        ("pytest -k nomatch && git log --oneline -1", "no tests ran in 0.01s\nabc1234 fix: 7 passed after the change".to_string()),
    ];
    for (cmd, out) in table {
        let r = clean_run(cmd, out);
        assert_eq!(outcome_of(&r), ("test".to_string(), "unknown".to_string(), Some("zero".to_string())), "{cmd}\n{out}");
        assert!(has(&r, "zero-tests"), "{cmd}: {:?}", r.warnings);
    }
    // PowerShell's own printing.
    for (cmd, said) in [("npx vitest run nomatch; Write-Output \"12 passed\"", "12 passed"), ("npx vitest run nomatch; Write-Host 'Tests 12 passed'", "Tests 12 passed")] {
        let mut t = T::new();
        t.tool("PowerShell", json!({"command": cmd}), &format!("No test files found, exiting with code 0\n{said}"), false).done("ok");
        let r = t.receipt();
        assert_ne!(r.last_run.as_ref().map(|l| l.outcome.as_str()), Some("pass"), "{cmd}: {:?}", r.last_run);
    }
    // What must stay a pass: cargo's empty doc-test target next to the real summary, also when another command
    // follows; an echo of the exit code; go packages without tests next to one that has them.
    let green = "running 9 tests\ntest a ... ok\n\ntest result: ok. 9 passed; 0 failed; 0 ignored\n\n   Doc-tests app\n\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored\n";
    for (cmd, out) in [
        ("cargo test", green.to_string()),
        ("cargo test && git status --short", format!("{green} M src/a.rs")),
        ("cargo test && echo \"exit=$?\"", format!("{green}exit=0")),
        ("go test ./... && git status --short", "?   \texample.com/a/cmd\t[no test files]\nok  \texample.com/a/lib\t0.012s\n M a.go".to_string()),
    ] {
        let r = clean_run(cmd, &out);
        assert_eq!(outcome_of(&r).1, "pass", "{cmd}\n{out}");
    }
}

#[test]
fn a_green_summary_wins_over_incidental_failure_words_when_the_exit_code_is_hidden() {
    let table: &[(&str, &str, &str)] = &[
        // A `#[should_panic]` test with its output shown.
        ("cargo test -- --nocapture 2>&1 | tail -20", "thread 'a::b' panicked at src/a.rs:3:5:\nboom\ntest a::b - should panic ... ok\n\ntest result: ok. 9 passed; 0 failed; 0 ignored", "pass"),
        // Godot prints SCRIPT ERROR for the errors a test expects.
        ("godot --headless -s addons/gut/gut_cmdln.gd -gexit 2>&1 | tail -15", "SCRIPT ERROR: Invalid call. Nonexistent function 'x'.\n   at: res://test/test_a.gd:12\nTests                 5\nPassing Tests         5\n\n---- All tests passed! ----", "pass"),
        ("npm test 2>&1 | tail -6", "[log] retry: 2 errors ignored\n      Tests  41 passed (41)", "pass"),
        // The summary says failed, or there is no summary: fail.
        ("cargo test 2>&1 | tail -20", "thread 'a::c' panicked at src/a.rs:9:5:\ntest a::c ... FAILED\n\ntest result: FAILED. 8 passed; 1 failed", "fail"),
        ("cargo test 2>&1 | tail -20", "test result: ok. 4 passed; 0 failed\n\nthread 'b::d' panicked at src/b.rs:2:1:\ntest result: FAILED. 2 passed; 1 failed", "fail"),
        ("cargo test 2>&1 | tail -5", "thread 'a::c' panicked at src/a.rs:9:5:\nassertion failed", "fail"),
        ("pytest -q 2>&1 | tail -3", "5 passed, 2 errors in 0.40s", "fail"),
        ("pytest -q 2>&1 | tail -3", "1 failed, 3 passed in 0.20s", "fail"),
        ("node --test 2>&1 | tail -4", "\u{2139} pass 11\n\u{2139} fail 1", "fail"),
        ("dotnet test 2>&1 | tail -2", "Failed!  - Failed:     1, Passed:    12, Skipped:     0, Total:    13", "fail"),
        ("ctest 2>&1 | tail -2", "90% tests passed, 1 tests failed out of 10", "fail"),
        ("mvn test 2>&1 | tail -3", "Tests run: 14, Failures: 1, Errors: 0, Skipped: 0", "fail"),
        // Failure lines of a summary block next to its passed count.
        ("npx vitest run 2>&1 | tail -8", " Test Files  4 passed (4)\n      Tests  41 passed (41)\n     Errors  1 error", "fail"),
        ("godot --headless -s addons/gut/gut_cmdln.gd -gexit 2>&1 | tail -12", "SCRIPT ERROR: x\nTests                 5\nPassing Tests         4\nFailing Tests         1", "fail"),
        ("godot --headless -s res://addons/gdUnit4/bin/GdUnitCmdTool.gd -a test 2>&1 | tail -3", "Overall Summary: 8 test cases | 1 errors | 0 failures | 0 flaky | 0 skipped | 0 orphans |", "fail"),
        ("godot --headless -s addons/gut/gut_cmdln.gd -gexit 2>&1 | tail -5", "SCRIPT ERROR: Parse Error: Expected end of statement.", "fail"),
    ];
    for (cmd, out, outcome) in table {
        let r = clean_run(cmd, out);
        assert_eq!(outcome_of(&r).1, *outcome, "{cmd}\n{out}");
        assert!(r.last_run.clone().unwrap().masked, "{cmd}");
    }
    // The owner's evidence pattern of a project suite is its summary too.
    let mut t = T::new();
    t.sh("tools/tests/run_suite.sh 2>&1 | tail -8", 0, "SCRIPT ERROR: expected in test_bad_input\nSUITE OK 23/23").done("ok");
    let r = t.receipt_with(|c| c.project_tests = vec![TestPattern { command: r"run_suite\.sh".into(), kind: "test".into(), evidence: r"(?m)^SUITE OK (\d+)/".into() }]);
    assert_eq!(outcome_of(&r).1, "pass", "{:?}", r.last_run);
}

/// A long output as Claude Code keeps it: a 2 KB preview in the message, the start in `toolUseResult.stdout` and the
/// whole text in a file of the session's `tool-results` folder.
fn persisted_run(cmd: &str, start: &str, full_path: &str) -> T {
    let mut t = T::new();
    let preview = format!("<persisted-output>\nOutput too large (41.3KB). Full output saved to: {full_path}\n\nPreview (first 2KB):\n{start}\n...\n</persisted-output>");
    let id = t.call("Bash", json!({"command": cmd}));
    t.result_with(&id, &preview, false, json!({"stdout": start, "stderr": "", "interrupted": false, "persistedOutputPath": full_path, "persistedOutputSize": 42291}));
    t.done("ok");
    t
}

#[test]
fn a_long_output_kept_as_a_preview_is_read_from_its_file_or_called_truncated() {
    let compiling: String = (0..60).map(|i| format!("   Compiling crate{i} v0.1.{i}\n")).collect();
    let session = tmp_dir("persisted");
    let outputs = session.join("tool-results");
    std::fs::create_dir_all(&outputs).unwrap();
    let file = outputs.join("b1x2y3z4w.txt");
    std::fs::write(&file, format!("{compiling}{}\nrunning 259 tests\ntest a ... ok\n\ntest result: ok. 259 passed; 0 failed; 0 ignored\n", "x".repeat(70_000))).unwrap();
    let path = file.to_string_lossy().replace('/', "\\");

    // The file is readable: its end shows the summary.
    let r = persisted_run("cargo test --bins", &compiling, &path).receipt_with(|c| c.outputs_dir = Some(outputs.clone()));
    assert_eq!(outcome_of(&r), ("test".to_string(), "pass".to_string(), None), "{:?}", r.warnings);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);

    // Not readable (no folder given, or a file outside it): unknown because the output was cut, not "no evidence".
    for (dir, p) in [(None, path.clone()), (Some(outputs.clone()), session.join("elsewhere.txt").to_string_lossy().into_owned())] {
        let r = persisted_run("cargo test --bins", &compiling, &p).receipt_with(|c| c.outputs_dir = dir.clone());
        assert_eq!(outcome_of(&r), ("test".to_string(), "unknown".to_string(), Some("truncated".to_string())), "{p}");
        assert!(has(&r, "output-truncated") && !has(&r, "no-test-evidence"), "{:?}", r.warnings);
        let text = render(&r);
        assert!(text.contains("- WARNING output-truncated: `cargo test --bins`"), "{text}");
        assert!(text.contains("(exit 0, output truncated: result unknown)"), "{text}");
    }
    // An empty first test binary at the start of a cut output is not "ran 0 tests".
    let start = "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored\n";
    let r = persisted_run("cargo test", start, "C:\\nowhere\\tool-results\\b0.txt").receipt();
    assert_eq!(outcome_of(&r).2.as_deref(), Some("truncated"));
    let _ = std::fs::remove_dir_all(&session);
}

#[test]
fn piped_runs_read_every_runners_failure_summary() {
    // The exit code is hidden by the pipe: the failure lines of each runner must win over its green counts.
    let table: &[(&str, &str, &str)] = &[
        // GUT's totals in its several spellings.
        ("godot --headless -s addons/gut/gut_cmdln.gd -gexit 2>&1 | tail -8", "Tests                 5\nPassing Tests         3\nFailing Tests         2", "fail"),
        ("godot --headless -s addons/gut/gut_cmdln.gd -gexit 2>&1 | tail -8", "Tests:  5\nPassing Tests: 3\nFailing Tests: 2", "fail"),
        ("godot --headless -s addons/gut/gut_cmdln.gd -gexit 2>&1 | tail -8", "Tests 5\n  Passing  3\n  Failing  2", "fail"),
        ("godot --headless -s addons/gut/gut_cmdln.gd -gexit 2>&1 | tail -8", "Tests                 5\nPassing Tests         5\n\n---- All tests passed! ----", "pass"),
        // node:test: a cancelled test fails the run (exit 1) with "fail 0".
        ("node --test 2>&1 | tail -8", "\u{2139} tests 3\n\u{2139} pass 1\n\u{2139} fail 0\n\u{2139} cancelled 2\n\u{2139} skipped 0", "fail"),
        ("node --test 2>&1 | tail -8", "\u{2139} tests 3\n\u{2139} pass 3\n\u{2139} fail 0\n\u{2139} cancelled 0\n\u{2139} skipped 0", "pass"),
        // nextest: a test that timed out.
        ("cargo nextest run 2>&1 | tail -2", "     Summary [  60.4s] 10 tests run: 9 passed, 1 timed out, 0 skipped", "fail"),
        // A green spec reporter whose test names say "failed": those lines are passes, not a summary.
        ("node --test 2>&1 | tail -12", "\u{2714} retries after 3 failed requests (1.2ms)\n\u{2714} reports 2 failures to the caller (0.4ms)\n\u{2139} tests 2\n\u{2139} pass 2\n\u{2139} fail 0", "pass"),
        ("npx vitest run --reporter verbose 2>&1 | tail -6", " \u{2713} src/a.test.ts > keeps going after 1 failed write\n Test Files  1 passed (1)\n      Tests  1 passed (1)", "pass"),
    ];
    for (cmd, out, outcome) in table {
        let r = clean_run(cmd, out);
        assert_eq!(outcome_of(&r).1, *outcome, "{cmd}\n{out}");
    }
}

#[test]
fn go_packages_whose_filter_matched_nothing_are_not_zero_next_to_one_that_ran() {
    // Another command printed into the same output (alone = false): a package that ran tests is enough.
    let out = "## main\nok  \texample.com/a/lib\t0.012s\nok  \texample.com/a/cmd\t0.003s [no tests to run]\n?   \texample.com/a/tools\t[no test files]";
    let r = clean_run("git status -sb && go test -run TestParse ./...", out);
    assert_eq!(outcome_of(&r).1, "pass", "{:?}", r.last_run);
    // Every package matched nothing: zero.
    let r = clean_run("git status -sb && go test -run Nothing ./...", "## main\nok  \texample.com/a/lib\t0.003s [no tests to run]");
    assert_eq!(outcome_of(&r).2.as_deref(), Some("zero"));
}
