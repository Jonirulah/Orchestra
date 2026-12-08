//! "A consult after the last change", checked against the git work tree (si-tree): edits made with a shell, a script,
//! a formatter or a subagent count, a plain `git commit` does not. Black-box like the formality tests (a child module
//! of them, sharing their transcript builder): the hook is called the way Claude Code calls it (UserPromptSubmit at the
//! prompt, PreToolUse when an advisor is asked, Stop at the end), each with the `cwd` of a real temporary repository.
//! These compile against the code before the change, where the ones about shell edits fail. git must be installed.

use super::*;

/// A temporary repository, isolated from the user's and the system's git config, with a throwaway identity.
struct Repo {
    dir: PathBuf,
    cfg: PathBuf,
}

impl Repo {
    fn new(tag: &str) -> Repo {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let base = std::env::temp_dir().join(format!("orchestra-si-treehook-{tag}-{}-{n}", std::process::id()));
        let dir = base.join("repo");
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = base.join("empty.gitconfig");
        std::fs::write(&cfg, "").unwrap();
        let r = Repo { dir, cfg };
        r.git(&["init", "-q"]);
        r
    }
    fn git(&self, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .current_dir(&self.dir)
            .env("GIT_CONFIG_GLOBAL", &self.cfg)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("git must be installed for these tests");
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }
    /// Writes a file; the size changes with the text, so nothing hangs on the clock's resolution.
    fn write(&self, rel: &str, text: &str) {
        let p = self.dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn commit_all(&self, msg: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", msg]);
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        if let Some(base) = self.dir.parent() {
            let _ = std::fs::remove_dir_all(base);
        }
    }
}

/// A turn played against a real repository: the transcript, the data folder and the work tree move together.
struct Play {
    repo: Repo,
    base: PathBuf,
    tx: Tx,
    cwd: String,
    n: u32,
}

impl Play {
    fn new(tag: &str, level: Level) -> Play {
        let repo = Repo::new(tag);
        repo.write("src/net/proto.rs", "pub fn a() {}\n");
        repo.write("src/lib.rs", "pub mod net;\n");
        repo.write("NOTES.md", "notes\n");
        repo.commit_all("start");
        let cwd = repo.dir.to_string_lossy().into_owned();
        let mut p = Play { repo, base: base_with(tag, level), tx: Tx::new(), cwd, n: 0 };
        p.event(json!({ "hook_event_name": "UserPromptSubmit", "prompt": "do the work" }));
        p
    }
    /// Starts without a repository behind `cwd` (a plain folder).
    fn in_plain_folder(mut self) -> Play {
        let plain = self.base.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        self.cwd = plain.to_string_lossy().into_owned();
        self.event(json!({ "hook_event_name": "UserPromptSubmit", "prompt": "do the work" }));
        self
    }
    /// Works through a junction to the repository (the form the agent's tools then use).
    fn through_junction(mut self) -> Play {
        let link = self.base.join("link");
        let out = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&self.repo.dir).output().unwrap();
        assert!(out.status.success(), "mklink /J: {}", String::from_utf8_lossy(&out.stdout));
        self.cwd = link.to_string_lossy().into_owned();
        self.event(json!({ "hook_event_name": "UserPromptSubmit", "prompt": "do the work" }));
        self
    }
    fn event(&mut self, mut v: Value) -> Option<Value> {
        v["cwd"] = json!(self.cwd);
        hook(&self.base, v, &self.tx)
    }
    fn id(&mut self, k: &str) -> String {
        self.n += 1;
        format!("toolu_{k}{}", self.n)
    }
    /// An edit with the Edit tool (the transcript shows it), made on disk too.
    fn edit(&mut self, rel: &str, text: &str) -> &mut Play {
        let id = self.id("e");
        self.repo.write(rel, text);
        let path = format!("{}/{rel}", self.cwd.replace('\\', "/"));
        self.tx.edit(&id, &path);
        self
    }
    /// A shell command the transcript cannot read as a write (a script, a formatter), and what it really did.
    fn shell(&mut self, cmd: &str, effect: impl FnOnce(&Repo)) -> &mut Play {
        let id = self.id("b");
        effect(&self.repo);
        self.tx.call(&id, "Bash", json!({ "command": cmd })).ok(&id, "done");
        self
    }
    /// An advisor is asked (the PreToolUse hook sees the call first) and answers.
    fn consult(&mut self) -> &mut Play {
        let id = self.id("c");
        let input = json!({ "question": "is this right?" });
        self.event(json!({ "hook_event_name": "PreToolUse", "tool_name": ASK, "tool_input": input, "tool_use_id": id }));
        self.tx.consult(&id, ASK, input, &answer("continue by=agent", ONE));
        self
    }
    fn stop(&mut self) -> Option<Value> {
        self.tx.say("Done.");
        self.event(stop_input(false))
    }
    /// An advisor call the way an adapter that passes only the answer sends it (Codex: PostToolUse), with `during`
    /// happening while the advisor works.
    fn consult_answer_only(&mut self, pre: bool, during: impl FnOnce(&Repo)) -> &mut Play {
        let id = self.id("c");
        let input = json!({ "question": "is this right?" });
        if pre {
            self.event(json!({ "hook_event_name": "PreToolUse", "tool_name": ASK, "tool_input": input, "tool_use_id": id }));
        }
        during(&self.repo);
        let text = answer("continue by=agent", ONE);
        self.tx.consult(&id, ASK, input.clone(), &text);
        self.event(json!({ "hook_event_name": "PostToolUse", "tool_name": ASK, "tool_input": input, "tool_use_id": id, "tool_response": text }));
        self
    }
}

impl Drop for Play {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn blocked(out: &Option<Value>) -> bool {
    out.as_ref().is_some_and(|o| o["decision"] == "block")
}

#[test]
fn tree1_a_shell_edit_after_the_consult_makes_it_stale() {
    let mut p = Play::new("t1", Level::Consult);
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult();
    p.shell("python tools/fmt.py", |r| r.write("src/net/proto.rs", "pub fn a() {\n    1\n}\n"));
    let out = p.stop();
    assert!(blocked(&out), "the formatter changed the reviewed file after the consult: {out:?}");
    let why = out.unwrap()["reason"].as_str().unwrap().to_string();
    assert!(why.contains("came before your last code change"), "{why}");
    assert!(why.contains("Changed since the last consult: `src/net/proto.rs`."), "the agent is told what changed: {why}");
}

#[test]
fn tree2_a_plain_commit_after_the_consult_is_not_a_change() {
    let mut p = Play::new("t2", Level::Consult);
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult();
    p.shell("git commit -am wip", |r| r.commit_all("wip"));
    let out = p.stop();
    assert!(!blocked(&out), "committing what the advisor reviewed changes nothing: {out:?}");
}

#[test]
fn tree3_edit_and_commit_after_the_consult_is_a_change() {
    // The reviewed file, changed again and committed (clean now, but not what was reviewed).
    let mut p = Play::new("t3a", Level::Consult);
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult();
    p.shell("python gen.py && git commit -am gen", |r| {
        r.write("src/net/proto.rs", "pub fn a() { 12345 }\n");
        r.commit_all("gen");
    });
    assert!(blocked(&p.stop()), "edit + commit after the consult");
    for l in log_lines(&p.base) {
        eprintln!("TIMING hook {} tree={} {} ms", l["event"], l["tree"], l["ms"]);
    }
    // A file that was clean when the advisor was asked, changed and committed since.
    let mut p = Play::new("t3b", Level::Consult);
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult();
    p.shell("python gen.py && git commit -am gen", |r| {
        r.write("src/lib.rs", "pub mod net;\npub mod more;\n");
        r.commit_all("gen");
    });
    assert!(blocked(&p.stop()), "a clean file changed and committed after the consult");
}

#[test]
fn tree4_only_notes_changed_after_the_consult() {
    let mut p = Play::new("t4", Level::Consult);
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult();
    p.shell("python log.py", |r| {
        r.write("NOTES.md", "notes\nmore notes\n");
        r.write("_estado.md", "state\n");
    });
    let out = p.stop();
    assert!(!blocked(&out), "notes and state files are not code: {out:?}");
}

#[test]
fn tree5_an_untracked_code_file_after_the_consult_is_a_change() {
    let mut p = Play::new("t5", Level::Consult);
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult();
    p.shell("python gen.py", |r| r.write("src/gen/out.rs", "pub fn g() {}\n"));
    assert!(blocked(&p.stop()), "a new code file the advisor never saw");
}

#[test]
fn tree6_without_a_repository_the_transcript_decides() {
    // Not a repository: the shell edit is invisible, nothing is held for it (today's logic, never fails closed).
    let mut p = Play::new("t6a", Level::Consult).in_plain_folder();
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult();
    p.shell("python tools/fmt.py", |r| r.write("src/net/proto.rs", "pub fn a() {\n    1\n}\n"));
    assert!(!blocked(&p.stop()), "no snapshot: the transcript shows a consult after the last change it knows");
    // ... and what the transcript shows still counts.
    let mut p = Play::new("t6b", Level::Consult).in_plain_folder();
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult().edit("src/net/proto.rs", "pub fn a() { 2 }\n");
    assert!(blocked(&p.stop()), "an edit tool's change after the consult");
    // A consult without a snapshot (taken before this version, or its PreToolUse never came): transcript order.
    let mut p = Play::new("t6c", Level::Consult);
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n");
    p.tx.consult("toolu_old", ASK, json!({ "question": "ok?" }), &answer("continue by=agent", ONE));
    assert!(!blocked(&p.stop()), "no snapshot for this consult: the transcript decides");
}

#[test]
fn tree6_an_edit_tool_change_after_the_consult_outside_the_repository_still_counts() {
    // The snapshot cannot see a file outside its repository: what the transcript SHOWS still makes the consult stale.
    let mut p = Play::new("t6d", Level::Consult);
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult();
    let outside = p.base.join("elsewhere").join("net").join("x.rs");
    std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
    std::fs::write(&outside, "x").unwrap();
    p.tx.edit("toolu_out", &outside.to_string_lossy());
    assert!(blocked(&p.stop()));
}

#[test]
fn tree7_a_shell_only_turn_on_a_risk_path_is_held() {
    let mut p = Play::new("t7", Level::Consult);
    p.shell("python codegen.py", |r| {
        r.write("src/net/proto.rs", "pub fn a() { 7 }\n");
        r.write("src/net/wire.rs", "pub fn w() {}\n");
        r.write("src/net/codec.rs", "pub fn c() {}\n");
    });
    let out = p.stop();
    assert!(blocked(&out), "three code files on a sensitive path, changed by a script: {out:?}");
    let why = out.unwrap()["reason"].as_str().unwrap().to_string();
    assert!(why.contains("sensitive path") && why.contains("src/net/"), "{why}");
    // The same turn writing only notes: nothing.
    let mut p = Play::new("t7n", Level::Consult);
    p.shell("python log.py", |r| {
        r.write("NOTES.md", "a\nb\n");
        r.write("docs/net/plan.md", "plan\n");
    });
    // docs/net/plan.md is a note under a sensitive glob: it is a change on a risk path (as an Edit of it would be).
    assert!(blocked(&p.stop()), "a note on a sensitive path is a risk path, as with the edit tools");
    let mut p = Play::new("t7m", Level::Consult);
    p.shell("python log.py", |r| r.write("NOTES.md", "a\nb\n"));
    assert!(!blocked(&p.stop()), "only notes outside risk paths: nothing to hold");
}

#[test]
fn tree7_a_large_shell_change_counts_its_lines() {
    let mut cfgd = cfg(Level::Consult);
    cfgd.globs.clear();
    let mut p = Play::new("t7l", Level::Consult);
    write_config(&p.base.join("si"), &cfgd).unwrap();
    let body: String = (0..200).map(|i| format!("pub fn f{i}() {{}}\n")).collect();
    p.shell("python codegen.py", move |r| r.write("src/big.rs", &body));
    let out = p.stop();
    assert!(blocked(&out), "{out:?}");
    assert!(out.unwrap()["reason"].as_str().unwrap().contains("200 lines"));
}

#[test]
fn tree8_the_launch_check_sees_a_script_change_after_the_plan_consult() {
    let mut p = Play::new("t8", Level::Consult);
    p.consult();
    p.shell("python codegen.py", |r| {
        for i in 0..5 {
            r.write(&format!("src/net/gen{i}.rs"), "pub fn g() {}\n");
        }
    });
    let id = p.id("a");
    let launch = json!({ "subagent_type": "general-purpose", "prompt": "build it" });
    p.tx.call(&id, "Agent", launch.clone());
    let out = p.event(json!({ "hook_event_name": "PreToolUse", "tool_name": "Agent", "tool_input": launch, "tool_use_id": id }));
    let why = out.as_ref().and_then(|o| o["hookSpecificOutput"]["permissionDecisionReason"].as_str()).unwrap_or_default().to_string();
    assert!(why.contains("came before your last code change"), "the plan consult did not see what the script wrote: {out:?}");
    assert!(why.contains("`src/net/gen0.rs`, `src/net/gen1.rs`, `src/net/gen2.rs` (+2 more)."), "{why}");
}

#[cfg(windows)]
#[test]
fn tree9_through_a_junction_a_file_counts_once() {
    let mut cfgd = cfg(Level::Consult);
    cfgd.globs.clear();
    cfgd.max_files = 2;
    let mut p = Play::new("t9", Level::Consult).through_junction();
    write_config(&p.base.join("si"), &cfgd).unwrap();
    p.edit("src/lib.rs", "pub mod net;\npub mod a;\n");
    p.shell("cargo fmt", |r| r.write("src/lib.rs", "pub mod net;\npub mod a;\npub mod b;\n"));
    let out = p.stop();
    assert!(!blocked(&out), "one file, edited by a tool and by a shell, is one file: {out:?}");
}

#[test]
fn tree10_an_answer_only_adapter_still_gets_a_snapshot_and_the_question_one_wins() {
    // Only the answer reaches the hook (Codex): a snapshot is taken then, and a script change after it counts.
    let mut p = Play::new("t10a", Level::Consult);
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult_answer_only(false, |_| {});
    p.shell("python tools/fmt.py", |r| r.write("src/net/proto.rs", "pub fn a() {\n    1\n}\n"));
    assert!(blocked(&p.stop()), "a change after the answer, with the snapshot taken at the answer");
    // Both events: the snapshot of the question is kept, so a change made while the advisor worked counts.
    let mut p = Play::new("t10b", Level::Consult);
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult_answer_only(true, |r| r.write("src/net/proto.rs", "pub fn a() { 1 } // while asked\n"));
    assert!(blocked(&p.stop()), "the advisor did not see what changed while it worked");
    // Nothing changed after the answer: it counts.
    let mut p = Play::new("t10c", Level::Consult);
    p.edit("src/net/proto.rs", "pub fn a() { 1 }\n").consult_answer_only(false, |_| {});
    assert!(!blocked(&p.stop()));
}
