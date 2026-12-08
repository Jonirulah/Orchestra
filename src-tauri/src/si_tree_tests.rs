//! Snapshots of the work tree against real temporary git repositories (no network). git must be on PATH: a missing git
//! FAILS these tests (it is not a skip).

use super::*;
use std::time::Instant;

/// A temporary repository, isolated from the user's and the system's git config (no signing, no global hooks), with a
/// throwaway identity.
pub(crate) struct Repo {
    pub dir: PathBuf,
    cfg: PathBuf,
}

impl Repo {
    pub(crate) fn new(tag: &str) -> Repo {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let base = std::env::temp_dir().join(format!("orchestra-si-tree-{tag}-{}-{n}", std::process::id()));
        let dir = base.join("repo");
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = base.join("empty.gitconfig");
        std::fs::write(&cfg, "").unwrap();
        let r = Repo { dir, cfg };
        r.git(&["init", "-q"]);
        r
    }
    pub(crate) fn path(&self) -> String {
        self.dir.to_string_lossy().into_owned()
    }
    pub(crate) fn git(&self, args: &[&str]) {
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
    /// Writes a file (its size changes with the text, so the test does not hang on the clock's resolution).
    pub(crate) fn write(&self, rel: &str, text: &str) {
        let p = self.dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    pub(crate) fn commit_all(&self, msg: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", msg]);
    }
    pub(crate) fn snap(&self) -> Snapshot {
        take(&self.path(), &Git::default()).expect("a snapshot")
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        if let Some(base) = self.dir.parent() {
            let _ = std::fs::remove_dir_all(base);
        }
    }
}

fn since(a: &Snapshot, b: &Snapshot) -> Vec<String> {
    changed_since(a, b, &Git::default()).expect("comparable")
}

#[test]
fn status_v2_records_of_each_kind() {
    let raw = b"# branch.oid 0123abcd\0# branch.head main\x001 .M N... 100644 100644 100644 aa bb src/a b.rs\x002 R. N... 100644 100644 100644 aa bb R100 new.rs\0old.rs\0u UU N... 100644 100644 100644 100644 aa bb cc both.rs\0? notes/x y.md\0";
    let (head, paths) = parse_status_v2(raw).unwrap();
    assert_eq!(head.as_deref(), Some("0123abcd"));
    assert_eq!(paths, vec!["src/a b.rs", "new.rs", "old.rs", "both.rs", "notes/x y.md"]);
    assert_eq!(parse_status_v2(b"# branch.oid (initial)\0").unwrap().0, None);
    assert!(parse_status_v2(b"garbage line\0").is_none());
}

#[test]
fn changed_is_stat_then_commits() {
    let st = |n: u64| Some(Stat { size: n, mtime_ns: n });
    let snap = |head: &str, files: &[(&str, Option<Stat>)]| Snapshot { root: "R".into(), head: Some(head.into()), files: files.iter().map(|(p, s)| (p.to_string(), *s)).collect() };
    let then = snap("h1", &[("a.rs", st(1)), ("b.rs", st(2))]);
    // a.rs changed again, c.rs appeared; b.rs is clean now and still the same on disk (committed unchanged).
    let now = snap("h2", &[("a.rs", st(5)), ("c.rs", st(3))]);
    let disk = |p: &str| if p == "b.rs" { st(2) } else { None };
    assert_eq!(changed(&then, &now, &["b.rs".into(), "d.rs".into()], disk), vec!["a.rs", "c.rs", "d.rs"]);
    // Same HEAD: what a commit list says is not looked at.
    let now = snap("h1", &[("a.rs", st(1)), ("b.rs", st(2))]);
    assert!(changed(&then, &now, &["d.rs".into()], disk).is_empty());
}

#[test]
fn a_real_repo_shell_edits_commits_and_untracked_files() {
    let r = Repo::new("real");
    r.write("src/lib.rs", "fn a() {}\n");
    r.write("NOTES.md", "n\n");
    r.commit_all("one");
    let clean = r.snap();
    assert!(clean.files.is_empty() && clean.head.is_some());
    // Edited with no edit tool, plus an untracked file.
    r.write("src/lib.rs", "fn a() { 1 }\n");
    r.write("src/new.rs", "fn n() {}\n");
    let dirty = r.snap();
    assert_eq!(since(&clean, &dirty), vec!["src/lib.rs", "src/new.rs"]);
    // A plain commit of the same content: nothing changed since `dirty`.
    r.commit_all("two");
    let committed = r.snap();
    assert!(committed.files.is_empty());
    assert!(since(&dirty, &committed).is_empty(), "{:?}", since(&dirty, &committed));
    // ... but everything since `clean` (the commit is in between).
    assert_eq!(since(&clean, &committed), vec!["src/lib.rs", "src/new.rs"]);
    // Edit + commit of a file that was clean: seen through the commit.
    r.write("src/lib.rs", "fn a() { 22 }\n");
    r.commit_all("three");
    assert_eq!(since(&committed, &r.snap()), vec!["src/lib.rs"]);
    // Lines since a commit, work tree and untracked included.
    r.write("src/new.rs", "fn n() {}\nfn m() {}\n");
    r.write("src/u.rs", "a\nb\nc");
    let n = lines_since(&r.path(), dirty.head.as_deref(), &["src/lib.rs".into(), "src/new.rs".into(), "src/u.rs".into()], &Git::default());
    // lib.rs: 1 out 1 in; new.rs: 2 added (untracked at `dirty`'s HEAD... it is in the diff against it); u.rs: 3.
    assert_eq!(n, Some(2 + 2 + 3));
}

#[test]
fn unborn_head_then_a_first_commit() {
    let r = Repo::new("unborn");
    r.write("a.rs", "x\n");
    let s0 = r.snap();
    assert_eq!(s0.head, None);
    r.commit_all("first");
    let s1 = r.snap();
    // a.rs was untracked then and committed unchanged: not a change. b.rs never existed in s0 and was committed later.
    assert!(since(&s0, &s1).is_empty());
    r.write("b.rs", "y\n");
    r.commit_all("second");
    assert_eq!(since(&s0, &r.snap()), vec!["b.rs"]);
}

#[test]
fn no_snapshot_without_git_a_repo_or_time() {
    let r = Repo::new("fallback");
    r.write("a.rs", "x\n");
    // Not a repository.
    let plain = r.dir.parent().unwrap().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(take(&plain.to_string_lossy(), &Git::default()), Err("notrepo"));
    // No git program.
    let missing = Git { program: "git-that-does-not-exist-7c1f".into(), timeout: GIT_TIMEOUT };
    assert_eq!(take(&r.path(), &missing), Err("nogit"));
    // A timeout.
    let slow = Git { program: "git".into(), timeout: Duration::ZERO };
    assert_eq!(take(&r.path(), &slow), Err("timeout"));
    // No cwd, a relative one.
    assert_eq!(take("", &Git::default()), Err("nocwd"));
    assert_eq!(take("relative/dir", &Git::default()), Err("nocwd"));
}

#[test]
fn a_big_dirty_tree_stays_under_the_bound() {
    let r = Repo::new("big");
    r.write("seed.rs", "x\n");
    r.commit_all("seed");
    for i in 0..(MAX_ENTRIES - 1) {
        r.write(&format!("gen/d{}/f{i}.rs", i % 50), "x\n");
    }
    let t = Instant::now();
    let s = take(&r.path(), &Git::default()).expect("under the cap");
    let ms = t.elapsed().as_millis();
    assert_eq!(s.files.len(), MAX_ENTRIES - 1);
    let t2 = Instant::now();
    let again = r.snap();
    let cmp = since(&s, &again);
    let ms2 = t2.elapsed().as_millis();
    eprintln!("TIMING big dirty tree: {} entries, snapshot {ms} ms, snapshot + compare {ms2} ms", s.files.len());
    assert!(cmp.is_empty());
    assert!(ms < 2 * GIT_TIMEOUT.as_millis() + 1000, "{ms} ms");
    // One more than the cap: no snapshot.
    r.write("gen/over1.rs", "x\n");
    r.write("gen/over2.rs", "x\n");
    assert_eq!(take(&r.path(), &Git::default()), Err("cap"));
}

#[test]
fn snapshots_are_kept_per_pane_and_reset_by_a_new_turn() {
    let r = Repo::new("store");
    let si = r.dir.parent().unwrap().join("si");
    let s = r.snap();
    store_turn(&si, "p-1", Some(&s));
    assert!(store_consult(&si, "p-1", "toolu_01", &s));
    assert!(!store_consult(&si, "p-1", "../escape", &s), "an id that is not a tool_use id is not a file name");
    assert_eq!(load_consult(&si, "p-1", "toolu_01").as_ref(), Some(&s));
    assert_eq!(load_turn(&si, "p-1").as_ref(), Some(&s));
    store_turn(&si, "p-1", None);
    assert!(load_consult(&si, "p-1", "toolu_01").is_none() && load_turn(&si, "p-1").is_none());
}

/// Read-only timing on a large real repository (`SI_TREE_REPO` = its path). Run by hand.
#[test]
#[ignore]
fn timing_on_a_real_repo() {
    let Ok(repo) = std::env::var("SI_TREE_REPO") else { return };
    for i in 0..5 {
        let t = Instant::now();
        let s = take(&repo, &Git::default());
        let ms = t.elapsed().as_millis();
        let t2 = Instant::now();
        let cmp = s.as_ref().ok().map(|s| changed_since(s, s, &Git::default()));
        eprintln!("TIMING real repo run {i}: take {ms} ms ({:?} entries, {:?}), compare {} ms {:?}", s.as_ref().map(|s| s.files.len()).ok(), s.as_ref().err(), t2.elapsed().as_millis(), cmp.map(|c| c.map(|v| v.len())));
    }
}

#[test]
fn the_root_is_found_from_a_subfolder_and_in_a_linked_worktree() {
    let r = Repo::new("root");
    r.write("src/deep/a.rs", "x\n");
    r.commit_all("one");
    r.write("src/deep/a.rs", "xy\n");
    let top = r.snap();
    let sub = take(&r.dir.join("src").join("deep").to_string_lossy(), &Git::default()).unwrap();
    assert_eq!((sub.root.as_str(), sub.files.keys().map(String::as_str).collect::<Vec<_>>()), (top.root.as_str(), vec!["src/deep/a.rs"]));
    // A linked worktree has a `.git` FILE.
    let wt = r.dir.parent().unwrap().join("wt");
    r.git(&["worktree", "add", "-q", &wt.to_string_lossy(), "-b", "side"]);
    std::fs::write(wt.join("src").join("deep").join("b.rs"), "new\n").unwrap();
    let s = take(&wt.to_string_lossy(), &Git::default()).unwrap();
    assert!(s.root.to_lowercase().ends_with("/wt") && s.files.contains_key("src/deep/b.rs"), "{s:?}");
}
