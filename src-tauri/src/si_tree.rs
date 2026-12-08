//! Snapshots of the git work tree for the Super Intelligence hook: "a consult after the last change" checked against
//! the files themselves, whatever changed them (an edit tool, a shell, a script, an MCP tool, a subagent, a formatter).
//!
//! A [`Snapshot`] is `HEAD` plus, for every path `git status` lists (modified, added, deleted, untracked and not
//! ignored), its size and modification time as the file system has them (`None` = the file is gone). Two snapshots are
//! compared by [`changed`]: a path counts as changed when its stat differs, when it appears, or, for a path that was
//! dirty then and is clean now, when its stat on disk differs from then; when `HEAD` moved, the files the commits in
//! between changed and that were clean at the time count too. A file that was dirty and then committed unchanged keeps
//! its stat: a plain `git commit` changes nothing.
//!
//! The top level is the nearest folder up from `cwd` with a `.git` (as git finds it, without a call). git is run like
//! `git.rs` runs it (fixed argument array, no shell, `--no-optional-locks`, `core.fsmonitor=false`, no prompts, a
//! timeout and an output cap): `status --porcelain=v2 --branch -z` (v2 rather
//! than v1 so that `HEAD` comes in the same call; `--no-renames`, `--no-ahead-behind`, untracked files listed one by
//! one), `diff --name-only` / `--numstat` between commits (`--no-ext-diff --no-textconv`) and, for an unborn `HEAD`,
//! `hash-object -t tree --stdin` (the empty tree). Nothing is written into the repository.
//!
//! Bounded: each git call has [`GIT_TIMEOUT`]; a tree with more than [`MAX_ENTRIES`] listed paths has no snapshot.
//! Every failure (no git, not a repository, a timeout, too many entries) is `Err(code)`: the caller then keeps the
//! transcript's logic. Nothing here ever holds anything by itself.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::git::{run_capped, validate_cwd, RunError};

pub const GIT_TIMEOUT: Duration = Duration::from_millis(2000);
pub const MAX_ENTRIES: usize = 5000;
const OUTPUT_CAP: usize = 4 << 20;
/// Untracked files longer than this are not read to count their lines (the count is then unknown).
const MAX_COUNT_BYTES: u64 = 1 << 20;
/// Snapshots kept per pane and turn (one per consult); past it, a consult simply has none.
pub const MAX_CONSULT_SNAPSHOTS: usize = 64;

/// Size and modification time (nanoseconds since the epoch) of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stat {
    pub size: u64,
    pub mtime_ns: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    /// The work tree's top level (forward slashes).
    pub root: String,
    /// `None` = no commit yet.
    pub head: Option<String>,
    /// Path relative to the root -> its stat (`None` = gone).
    pub files: BTreeMap<String, Option<Stat>>,
}

/// How git is run (the program and the timeout are parameters so that "git missing" and "timeout" can be tested).
#[derive(Debug, Clone)]
pub struct Git {
    pub program: OsString,
    pub timeout: Duration,
}

impl Default for Git {
    fn default() -> Self {
        Git { program: "git".into(), timeout: GIT_TIMEOUT }
    }
}

impl Git {
    fn cmd(&self, dir: &Path) -> Command {
        let mut c = Command::new(&self.program);
        c.arg("--no-optional-locks")
            .arg("-c")
            .arg("core.fsmonitor=false")
            .arg("-c")
            .arg("core.quotePath=false")
            .arg("-c")
            .arg("status.submoduleSummary=false")
            .arg("-C")
            .arg(dir);
        c.env("GIT_TERMINAL_PROMPT", "0").env("GIT_OPTIONAL_LOCKS", "0").env("LC_ALL", "C").env("GIT_PAGER", "cat");
        for k in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY"] {
            c.env_remove(k);
        }
        c
    }

    fn run(&self, dir: &Path, args: &[&str]) -> Result<Vec<u8>, &'static str> {
        let mut c = self.cmd(dir);
        c.args(args);
        run_capped(c, self.timeout, OUTPUT_CAP).map_err(|e| match e {
            RunError::Spawn(_) => "nogit",
            RunError::Timeout => "timeout",
            RunError::TooMuchOutput => "cap",
            RunError::Failed(_) => "notrepo",
        })
    }
}

/// The stat of a path under `root` (`None` = it does not exist).
pub fn stat_of(root: &str, rel: &str) -> Option<Stat> {
    let m = std::fs::symlink_metadata(Path::new(root).join(rel)).ok()?;
    let mtime_ns = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
    Some(Stat { size: m.len(), mtime_ns })
}

/// `git status --porcelain=v2 --branch -z`: the `HEAD` commit (`None` = unborn) and the listed paths, or `None` when the
/// output is not that format.
pub fn parse_status_v2(raw: &[u8]) -> Option<(Option<String>, Vec<String>)> {
    let text = String::from_utf8_lossy(raw);
    let mut head = None;
    let mut paths = Vec::new();
    let mut records = text.split('\0').filter(|r| !r.is_empty());
    while let Some(r) = records.next() {
        let path = match r.as_bytes()[0] {
            b'#' => {
                if let Some(oid) = r.strip_prefix("# branch.oid ") {
                    head = Some(oid.trim().to_string()).filter(|o| o != "(initial)");
                }
                continue;
            }
            b'1' => r.splitn(9, ' ').nth(8),
            // A rename (only without --no-renames): its original path is the next record.
            b'2' => {
                paths.push(r.splitn(10, ' ').nth(9)?.to_string());
                if let Some(orig) = records.next() {
                    paths.push(orig.to_string());
                }
                continue;
            }
            b'u' => r.splitn(11, ' ').nth(10),
            b'?' | b'!' => r.get(2..),
            _ => return None,
        };
        paths.push(path?.to_string());
    }
    Some((head, paths))
}

/// The snapshot of the work tree `cwd` belongs to. `Err(code)`: `nocwd`, `nogit`, `notrepo`, `timeout`, `cap`, `parse`.
pub fn take(cwd: &str, git: &Git) -> Result<Snapshot, &'static str> {
    validate_cwd(cwd).map_err(|_| "nocwd")?;
    // The top level as git finds it: the nearest folder up with a `.git` (a folder, or a file for a linked worktree or
    // a submodule). Found without a git call (each costs ~40 ms on Windows); git itself then says whether it is one.
    // Walked up `cwd` as given, NOT its canonical form: through a junction or a `subst` drive the paths must keep the
    // form the agent's tools use, or the same file would count twice.
    let root = Path::new(cwd).ancestors().find(|d| d.join(".git").exists()).ok_or("notrepo")?.to_string_lossy().replace('\\', "/");
    let root = if root.len() > 3 { root.trim_end_matches('/').to_string() } else { root };
    let raw = git.run(
        Path::new(&root),
        &["status", "--porcelain=v2", "--branch", "-z", "--no-renames", "--no-ahead-behind", "--untracked-files=all", "--ignore-submodules=dirty"],
    )?;
    let (head, paths) = parse_status_v2(&raw).ok_or("parse")?;
    if paths.len() > MAX_ENTRIES {
        return Err("cap");
    }
    let files = paths.into_iter().map(|p| {
        let s = stat_of(&root, &p);
        (p, s)
    });
    let files = files.collect();
    Ok(Snapshot { root, head, files })
}

/// Paths the commits between `from` (`None` = no commit then) and `to` changed.
pub fn committed_between(root: &str, from: Option<&str>, to: &str, git: &Git) -> Result<Vec<String>, &'static str> {
    let dir = Path::new(root);
    let from = match from {
        Some(f) => f.to_string(),
        None => String::from_utf8_lossy(&git.run(dir, &["hash-object", "-t", "tree", "--stdin"])?).trim().to_string(),
    };
    for id in [from.as_str(), to] {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("parse");
        }
    }
    let raw = git.run(dir, &["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff", "--no-textconv", &from, to, "--"])?;
    Ok(String::from_utf8_lossy(&raw).split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect())
}

/// What changed between two snapshots of the same tree (pure). `committed` = what the commits between their `HEAD`s
/// changed (ignored when the `HEAD`s are equal); `stat_now` = the stat of a path on disk now.
pub fn changed(then: &Snapshot, now: &Snapshot, committed: &[String], stat_now: impl Fn(&str) -> Option<Stat>) -> Vec<String> {
    let mut out = BTreeSet::new();
    for (p, s) in &now.files {
        if then.files.get(p) != Some(s) {
            out.insert(p.clone());
        }
    }
    for (p, s) in &then.files {
        if !now.files.contains_key(p) && stat_now(p) != *s {
            out.insert(p.clone());
        }
    }
    if then.head != now.head {
        for p in committed {
            if !then.files.contains_key(p) {
                out.insert(p.clone());
            }
        }
    }
    out.into_iter().collect()
}

/// [`changed`] with git: `Err` when the two snapshots are of different trees, or the commits in between cannot be read.
/// (The hook does the same with a cache of the commits per `HEAD`.)
#[cfg(test)]
pub fn changed_since(then: &Snapshot, now: &Snapshot, git: &Git) -> Result<Vec<String>, &'static str> {
    if !then.root.eq_ignore_ascii_case(&now.root) {
        return Err("root");
    }
    let committed = match (&then.head, &now.head) {
        (a, b) if a == b => Vec::new(),
        (_, None) => return Err("head"),
        (a, Some(b)) => committed_between(&now.root, a.as_deref(), b, git)?,
    };
    Ok(changed(then, now, &committed, |p| stat_of(&now.root, p)))
}

/// Lines added + removed in `paths` (relative to `root`) since commit `base` (`None` = no commit then), work tree
/// included; untracked files count their lines. `None` = not known (git failed, a file too big to read).
pub fn lines_since(root: &str, base: Option<&str>, paths: &[String], git: &Git) -> Option<u32> {
    if paths.is_empty() {
        return Some(0);
    }
    let base = match base {
        Some(b) => b.to_string(),
        None => String::from_utf8_lossy(&git.run(Path::new(root), &["hash-object", "-t", "tree", "--stdin"]).ok()?).trim().to_string(),
    };
    if base.is_empty() || !base.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut args = vec!["diff", "--numstat", "-z", "--no-renames", "--no-ext-diff", "--no-textconv", base.as_str(), "--"];
    args.extend(paths.iter().map(String::as_str));
    let raw = git.run(Path::new(root), &args).ok()?;
    let mut total = 0u32;
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let text = String::from_utf8_lossy(&raw).into_owned();
    for rec in text.split('\0').filter(|r| !r.is_empty()) {
        let mut f = rec.splitn(3, '\t');
        let (a, d, p) = (f.next()?, f.next()?, f.next()?);
        // Binary files show "-": no lines.
        total = total.saturating_add(a.parse().unwrap_or(0)).saturating_add(d.parse().unwrap_or(0));
        if let Some(k) = paths.iter().find(|x| x.as_str() == p) {
            seen.insert(k.as_str());
        }
    }
    // Not in the diff: untracked (or unchanged against base). Untracked ones count their lines.
    for p in paths.iter().filter(|p| !seen.contains(p.as_str())) {
        let full = Path::new(root).join(p);
        match std::fs::metadata(&full) {
            Ok(m) if m.is_file() && m.len() > MAX_COUNT_BYTES => return None,
            Ok(m) if m.is_file() => {
                let bytes = std::fs::read(&full).ok()?;
                let n = bytes.iter().filter(|b| **b == b'\n').count() + usize::from(bytes.last().is_some_and(|b| *b != b'\n'));
                total = total.saturating_add(n as u32);
            }
            _ => {}
        }
    }
    Some(total)
}

// ---------- where snapshots are kept: <si>/tree/<pane>/ ----------

pub const TREE_DIR: &str = "tree";
const TURN_NAME: &str = "turn.json";

fn pane_dir(si_dir: &Path, pane: &str) -> PathBuf {
    si_dir.join(TREE_DIR).join(pane)
}

/// A tool_use id as a file name (`None` = not one Claude Code makes).
fn consult_name(id: &str) -> Option<String> {
    (!id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')).then(|| format!("c-{id}.json"))
}

fn write_json(path: &Path, s: &Snapshot) -> bool {
    let Ok(text) = serde_json::to_string(s) else { return false };
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, path).is_ok()
}

fn read_json(path: &Path) -> Option<Snapshot> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// A new turn: the pane's snapshots of the last turn go, this one (or none) is kept.
pub fn store_turn(si_dir: &Path, pane: &str, s: Option<&Snapshot>) {
    let dir = pane_dir(si_dir, pane);
    let _ = std::fs::remove_dir_all(&dir);
    if let Some(s) = s {
        let _ = std::fs::create_dir_all(&dir);
        write_json(&dir.join(TURN_NAME), s);
    }
}

pub fn load_turn(si_dir: &Path, pane: &str) -> Option<Snapshot> {
    read_json(&pane_dir(si_dir, pane).join(TURN_NAME))
}

/// The snapshot taken when this consult was sent. Not kept past [`MAX_CONSULT_SNAPSHOTS`] in a turn.
pub fn store_consult(si_dir: &Path, pane: &str, id: &str, s: &Snapshot) -> bool {
    let Some(name) = consult_name(id) else { return false };
    let dir = pane_dir(si_dir, pane);
    let _ = std::fs::create_dir_all(&dir);
    let n = std::fs::read_dir(&dir).map_or(0, |r| r.filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().starts_with("c-")).count());
    n < MAX_CONSULT_SNAPSHOTS && write_json(&dir.join(name), s)
}

pub fn load_consult(si_dir: &Path, pane: &str, id: &str) -> Option<Snapshot> {
    read_json(&pane_dir(si_dir, pane).join(consult_name(id)?))
}

/// Panes whose last snapshot is older than a week: their folders go (called on a new turn).
pub fn prune(si_dir: &Path) {
    let Ok(rd) = std::fs::read_dir(si_dir.join(TREE_DIR)) else { return };
    let week = std::time::Duration::from_secs(7 * 24 * 3600);
    for e in rd.filter_map(Result::ok).take(4096) {
        let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > week);
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Paths relative to `root`, joined to it with `/` (what the transcript's absolute paths look like).
pub fn absolute(root: &str, rel: &[String]) -> Vec<String> {
    rel.iter().map(|p| format!("{}/{}", root.trim_end_matches('/'), p)).collect()
}

#[cfg(test)]
#[path = "si_tree_tests.rs"]
mod tests;
