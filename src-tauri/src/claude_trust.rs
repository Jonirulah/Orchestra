//! Claude Code folder trust ("Do you trust the files in this folder?").
//!
//! With the "Don't ask whether you trust the folder" setting on, Orchestra sets
//! `projects[<folder>].hasTrustDialogAccepted = true` in the `.claude.json` of the pane's account
//! right before launching it (tested with Claude Code 2.1.331, also in the home folder).
//!
//!
//! Several live Claude instances rewrite the file at the same time, so:
//! - the same lock as Claude is used (proper-lockfile: folder `<file>.lock`, stale after ~10 s);
//! - the change is a text SPLICE: either "false" → "true", or the entry is inserted; the rest of the
//!   file stays byte-for-byte identical (key order, formatting);
//! - it is written to a temp file and renamed;
//! - if the file does not exist, cannot be read or is not JSON, nothing is written.

use serde_json::value::RawValue;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const FLAG: &str = "hasTrustDialogAccepted";
/// How long to wait for Claude's lock before giving up (the pane launches anyway).
const LOCK_WAIT: Duration = Duration::from_millis(1500);
/// proper-lockfile considers a lock untouched for 10 s dead; we leave some margin.
const LOCK_STALE: Duration = Duration::from_secs(15);

/// `projects` key as Claude computes it from its working folder: `\\` → `/`,
/// no trailing slash (except the root `C:/`), `.` and `..` resolved and case left UNTOUCHED (Claude compares
/// the exact text: `c:/users/x` does not match `C:/Users/x`). None if it is not an absolute path.
pub fn trust_key(cwd: &str) -> Option<String> {
    let s = cwd.trim().replace('\\', "/");
    let s = s.strip_prefix("//?/").map(str::to_string).unwrap_or(s);
    let (prefix, rest) = if s.len() >= 2 && s.as_bytes()[1] == b':' && s.as_bytes()[0].is_ascii_alphabetic() {
        (s[..2].to_string(), &s[2..])
    } else if let Some(r) = s.strip_prefix("//") {
        // UNC: //server/share/...
        let mut it = r.splitn(3, '/');
        let (host, share) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        if host.is_empty() || share.is_empty() {
            return None;
        }
        let tail = it.next().unwrap_or("");
        return Some(join(&format!("//{host}/{share}"), tail));
    } else {
        return None;
    };
    if !rest.starts_with('/') && !rest.is_empty() {
        return None; // "C:folder" is relative to the current folder of that drive
    }
    Some(join(&prefix, rest))
}

fn join(prefix: &str, rest: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in rest.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        format!("{prefix}/")
    } else {
        format!("{prefix}/{}", parts.join("/"))
    }
}

/// Offset of `sub` (a slice of `base`) inside `base`.
fn off(base: &str, sub: &str) -> usize {
    sub.as_ptr() as usize - base.as_ptr() as usize
}

type Obj<'a> = HashMap<String, &'a RawValue>;

fn object(raw: &str) -> Result<Obj<'_>, String> {
    serde_json::from_str::<Obj>(raw).map_err(|e| format!("not a JSON object: {e}"))
}

/// Inserts `"key": value` into the object `obj` (a slice of `text`) indented `depth` levels of 2 spaces.
fn insert_prop(text: &str, obj: &str, children: &Obj, depth: usize, key: &str, value: &str) -> String {
    let ind = "  ".repeat(depth);
    let k = serde_json::to_string(key).unwrap_or_default();
    let start = off(text, obj);
    if children.is_empty() {
        let close = "  ".repeat(depth.saturating_sub(1));
        return format!("{}{{\n{ind}{k}: {value}\n{close}}}{}", &text[..start], &text[start + obj.len()..]);
    }
    let end = children.values().map(|v| off(text, v.get()) + v.get().len()).max().unwrap_or(start + 1);
    format!("{},\n{ind}{k}: {value}{}", &text[..end], &text[end..])
}

/// New value of a `projects` entry at `depth` levels.
fn entry_value(depth: usize) -> String {
    format!("{{\n{}\"{FLAG}\": true\n{}}}", "  ".repeat(depth + 1), "  ".repeat(depth))
}

/// Text with `projects[key].hasTrustDialogAccepted = true`. `Ok(None)` = it already was (nothing to write).
pub fn set_trusted(text: &str, key: &str) -> Result<Option<String>, String> {
    let top = object(text)?;
    let out = match top.get("projects") {
        None => {
            let projects = format!("{{\n    {}: {}\n  }}", serde_json::to_string(key).unwrap_or_default(), entry_value(2));
            insert_prop(text, text.trim(), &top, 1, "projects", &projects)
        }
        Some(praw) => {
            let projects = object(praw.get())?;
            match projects.get(key) {
                None => insert_prop(text, praw.get(), &projects, 2, key, &entry_value(2)),
                Some(eraw) => {
                    let entry = object(eraw.get())?;
                    match entry.get(FLAG) {
                        Some(v) if v.get() == "true" => return Ok(None),
                        Some(v) => {
                            let at = off(text, v.get());
                            format!("{}true{}", &text[..at], &text[at + v.get().len()..])
                        }
                        None => insert_prop(text, eraw.get(), &entry, 3, FLAG, "true"),
                    }
                }
            }
        }
    };
    // Safety net: what is about to be written must still be JSON and say what we want.
    let v: serde_json::Value = serde_json::from_str(&out).map_err(|e| format!("invalid splice: {e}"))?;
    if v["projects"][key][FLAG] != serde_json::Value::Bool(true) {
        return Err("splice had no effect".into());
    }
    Ok(Some(out))
}

/// Claude's lock (proper-lockfile): the folder `<file>.lock` existing = someone is writing.
pub(crate) struct Lock(PathBuf);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

pub(crate) fn lock(path: &Path, wait: Duration) -> Result<Lock, String> {
    let dir = PathBuf::from(format!("{}.lock", path.display()));
    let until = Instant::now() + wait;
    loop {
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(Lock(dir)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let old = std::fs::metadata(&dir)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .is_some_and(|age| age > LOCK_STALE);
                // Abandoned: remove it, the same as proper-lockfile does. If it cannot be removed (not an empty folder, no
                // permission…), wait as with a live one: never a loop without a pause or without a deadline.
                if old && std::fs::remove_dir(&dir).is_ok() {
                    continue;
                }
            }
            Err(e) => return Err(format!("lock: {e}")),
        }
        if Instant::now() >= until {
            return Err("the .claude.json is locked by another Claude".into());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Already,
    Written,
}

/// Marks the folder `key` as trusted in the `.claude.json` at `path`.
pub fn trust_in_file(path: &Path, key: &str, wait: Duration) -> Result<Outcome, String> {
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("could not read {}: {e}", p.display()));
    // Usually it is already set: check without the lock.
    if set_trusted(&read(path)?, key)?.is_none() {
        return Ok(Outcome::Already);
    }
    let _guard = lock(path, wait)?;
    let text = read(path)?; // re-read with the lock held
    let Some(next) = set_trusted(&text, key)? else { return Ok(Outcome::Already) };
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(".claude.json");
    let tmp = path.with_file_name(format!("{name}.orchestra.{}.tmp", std::process::id()));
    std::fs::write(&tmp, next).map_err(|e| format!("could not write: {e}"))?;
    let mut last = String::new();
    for _ in 0..6 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(Outcome::Written),
            Err(e) => last = e.to_string(), // another process has it open for a moment
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let _ = std::fs::remove_file(&tmp);
    Err(format!("could not replace the file: {last}"))
}

/// `.claude.json` of an account: `<CLAUDE_CONFIG_DIR>\.claude.json`, or `~\.claude.json` for the default one.
pub fn config_json(config_dir: Option<&str>) -> Option<PathBuf> {
    let from_env = std::env::var("CLAUDE_CONFIG_DIR").ok();
    match config_dir.filter(|d| !d.trim().is_empty()).map(str::to_string).or(from_env.filter(|d| !d.trim().is_empty())) {
        Some(d) => Some(PathBuf::from(d).join(".claude.json")),
        None => std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".claude.json")),
    }
}

/// Before launching a Claude: marks its folder as trusted in its account's `.claude.json`.
/// Empty `cwd` = the folder the PTY would be launched in (Orchestra's). Returns "already" or "written".
#[tauri::command]
pub async fn claude_trust_folder(config_dir: Option<String>, cwd: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = match cwd.filter(|c| !c.trim().is_empty()) {
            Some(c) => c,
            None => std::env::current_dir().map_err(|e| e.to_string())?.to_string_lossy().into_owned(),
        };
        let key = trust_key(&dir).ok_or_else(|| format!("folder is not absolute: {dir}"))?;
        let path = config_json(config_dir.as_deref()).ok_or("no account folder")?;
        match trust_in_file(&path, &key, LOCK_WAIT)? {
            Outcome::Already => Ok("already".to_string()),
            Outcome::Written => Ok("written".to_string()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("orch-trust-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    // As Claude writes it: JSON.stringify(c, null, 2), no trailing newline.
    const CLAUDE: &str = "{\n  \"numStartups\": 3,\n  \"projects\": {\n    \"C:/Users/Jonirulah\": {\n      \"allowedTools\": [],\n      \"hasTrustDialogAccepted\": false,\n      \"lastCost\": 0\n    },\n    \"E:/Orchestra\": {\n      \"hasTrustDialogAccepted\": true\n    }\n  },\n  \"zLast\": \"\u{f1}\"\n}";

    #[test]
    fn keys_like_claude() {
        assert_eq!(trust_key(r"C:\Users\Jonirulah").as_deref(), Some("C:/Users/Jonirulah"));
        assert_eq!(trust_key(r"C:\Users\Jonirulah\").as_deref(), Some("C:/Users/Jonirulah"));
        assert_eq!(trust_key(r"c:\users\x\.\y\..\z").as_deref(), Some("c:/users/x/z")); // case left intact
        assert_eq!(trust_key(r"C:\").as_deref(), Some("C:/"));
        assert_eq!(trust_key("E:/Orchestra-wt//a/").as_deref(), Some("E:/Orchestra-wt/a"));
        assert_eq!(trust_key(r"\\srv\share\dir\").as_deref(), Some("//srv/share/dir"));
        assert_eq!(trust_key(r"\\?\C:\x").as_deref(), Some("C:/x"));
        assert_eq!(trust_key("relativa\\x"), None);
        assert_eq!(trust_key("C:relativa"), None);
        assert_eq!(trust_key(""), None);
    }

    #[test]
    fn flips_false_and_leaves_the_rest_byte_for_byte() {
        let out = set_trusted(CLAUDE, "C:/Users/Jonirulah").unwrap().unwrap();
        assert_eq!(out, CLAUDE.replacen("\"hasTrustDialogAccepted\": false", "\"hasTrustDialogAccepted\": true", 1));
        assert_eq!(set_trusted(&out, "C:/Users/Jonirulah").unwrap(), None);
        assert_eq!(set_trusted(CLAUDE, "E:/Orchestra").unwrap(), None);
    }

    #[test]
    fn adds_a_missing_entry_at_the_end_of_projects() {
        let out = set_trusted(CLAUDE, "E:/new folder \"x\"").unwrap().unwrap();
        let want = CLAUDE.replacen(
            "\"hasTrustDialogAccepted\": true\n    }\n  },",
            "\"hasTrustDialogAccepted\": true\n    },\n    \"E:/new folder \\\"x\\\"\": {\n      \"hasTrustDialogAccepted\": true\n    }\n  },",
            1,
        );
        assert_eq!(out, want);
        // The other keys, in their order.
        let i = |k: &str| out.find(k).unwrap();
        assert!(i("numStartups") < i("projects") && i("projects") < i("zLast"));
    }

    #[test]
    fn adds_the_flag_to_an_entry_without_it_and_projects_when_missing() {
        let t = "{\n  \"projects\": {\n    \"C:/a\": {\n      \"lastCost\": 0\n    }\n  }\n}";
        let out = set_trusted(t, "C:/a").unwrap().unwrap();
        assert_eq!(out, "{\n  \"projects\": {\n    \"C:/a\": {\n      \"lastCost\": 0,\n      \"hasTrustDialogAccepted\": true\n    }\n  }\n}");
        let out = set_trusted("{\n  \"a\": 1\n}", "C:/b").unwrap().unwrap();
        assert_eq!(out, "{\n  \"a\": 1,\n  \"projects\": {\n    \"C:/b\": {\n      \"hasTrustDialogAccepted\": true\n    }\n  }\n}");
        let out = set_trusted("{}", "C:/b").unwrap().unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["projects"]["C:/b"][FLAG], true);
        let out = set_trusted("{\"projects\":{}}", "C:/b").unwrap().unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap()["projects"]["C:/b"][FLAG], true);
    }

    #[test]
    fn refuses_garbage() {
        assert!(set_trusted("", "C:/a").is_err());
        assert!(set_trusted("{\"projects\": [] }", "C:/a").is_err());
        assert!(set_trusted("{\"projects\": {\"C:/a\": 3}}", "C:/a").is_err());
        assert!(set_trusted("[1]", "C:/a").is_err());
        assert!(set_trusted("{\"a\": 1", "C:/a").is_err());
    }

    #[test]
    fn writes_atomically_and_respects_claudes_lock() {
        let d = tmpdir("file");
        let p = d.join(".claude.json");
        std::fs::write(&p, CLAUDE).unwrap();
        // Live lock from another Claude: nothing is written.
        let lockdir = d.join(".claude.json.lock");
        std::fs::create_dir(&lockdir).unwrap();
        assert!(trust_in_file(&p, "C:/Users/Jonirulah", Duration::from_millis(150)).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), CLAUDE);
        std::fs::remove_dir(&lockdir).unwrap();
        assert_eq!(trust_in_file(&p, "C:/Users/Jonirulah", Duration::from_millis(150)), Ok(Outcome::Written));
        assert!(!lockdir.exists(), "the lock is released");
        assert_eq!(trust_in_file(&p, "C:/Users/Jonirulah", Duration::from_millis(150)), Ok(Outcome::Already));
        let left: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left.len(), 1, "no temp files and no lock: {left:?}");
        // File that does not exist or is not JSON: left alone.
        assert!(trust_in_file(&d.join("no.json"), "C:/a", Duration::from_millis(50)).is_err());
        std::fs::write(&p, "{broken").unwrap();
        assert!(trust_in_file(&p, "C:/a", Duration::from_millis(50)).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{broken");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_lock_that_cannot_be_removed_gives_up_in_time() {
        let d = tmpdir("stuck");
        let p = d.join(".claude.json");
        std::fs::write(&p, CLAUDE).unwrap();
        // Stale ".claude.json.lock" that remove_dir cannot remove (it is a file): it used to spin forever.
        let lockfile = d.join(".claude.json.lock");
        let f = std::fs::File::create(&lockfile).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(60)).unwrap();
        drop(f);
        let t0 = Instant::now();
        assert!(trust_in_file(&p, "C:/Users/Jonirulah", Duration::from_millis(200)).is_err());
        assert!(t0.elapsed() < Duration::from_secs(3), "took {:?}", t0.elapsed());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), CLAUDE);
        // A really stale one (empty folder of a Claude that died) is removed and the write goes through.
        std::fs::remove_file(&lockfile).unwrap();
        std::fs::create_dir(&lockfile).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000; // to open a folder
            let dirf = std::fs::OpenOptions::new().write(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(&lockfile).unwrap();
            dirf.set_modified(SystemTime::now() - Duration::from_secs(60)).unwrap();
            drop(dirf);
            assert_eq!(trust_in_file(&p, "C:/Users/Jonirulah", Duration::from_millis(200)), Ok(Outcome::Written));
            assert!(!lockfile.exists());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn config_path_per_account() {
        assert_eq!(config_json(Some(r"C:\Users\x\.claude-a")).unwrap(), PathBuf::from(r"C:\Users\x\.claude-a").join(".claude.json"));
    }
}
