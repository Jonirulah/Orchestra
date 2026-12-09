//! Persistence of the UI state (opaque JSON for the backend).

use std::path::PathBuf;
use tauri::{AppHandle, Manager};

/// App data folder: `ORCHESTRA_DATA_DIR` if set, `%APPDATA%\dev.orchestra.app-<name>` for an instance named with
/// `ORCHESTRA_INSTANCE`, otherwise the Windows one (`%APPDATA%\dev.orchestra.app`); see instance.rs. Everything (state,
/// quotas, MCP, helpers) hangs from here.
/// Note: Tauri uses the Windows API, so changing the `APPDATA` variable does NOT isolate anything.
pub fn base_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let inst = crate::instance::current();
    if let Some(d) = &inst.data_override {
        return Ok(d.clone());
    }
    app.path().app_data_dir().map(|d| inst.data_dir(&d)).map_err(|e| e.to_string())
}

pub(crate) fn state_path(app: &AppHandle) -> Result<PathBuf, String> {
    base_dir(app).map(|d| d.join("state.json"))
}

#[tauri::command]
pub fn load_state(app: AppHandle) -> Result<Option<String>, String> {
    match std::fs::read_to_string(state_path(&app)?) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
pub fn save_state(app: AppHandle, json: String) -> Result<(), String> {
    let path = state_path(&app)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // Atomic write: a half-written state.json is never left behind.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// How many safety copies `state_safety_copy` keeps in `<data dir>\backups`.
pub(crate) const SAFETY_COPIES_KEPT: usize = 5;
/// A state bigger than this is not a state Orchestra wrote: refused (`state.json` is a few hundred KB; this is far above any real one).
const SAFETY_COPY_MAX_BYTES: usize = 64 * 1024 * 1024;

/// Is `name` one of the files `write_safety_copy` creates (`state-<13 digits>-<2 digits>.json`)? Pruning only ever
/// touches these, never anything else the user puts in the folder.
fn is_safety_copy_name(name: &str) -> bool {
    let Some(mid) = name.strip_prefix("state-").and_then(|r| r.strip_suffix(".json")) else { return false };
    let b = mid.as_bytes();
    b.len() == 16 && b[13] == b'-' && b[..13].iter().chain(&b[14..]).all(u8::is_ascii_digit)
}

/// Writes `json` (the current state, already scrubbed by the frontend) as a new file in `dir`, atomically, and deletes the
/// oldest copies so `keep` remain. The name is chosen here, never by the caller. Returns the new file's path.
pub(crate) fn write_safety_copy(dir: &std::path::Path, json: &str, now_ms: u128, keep: usize) -> Result<PathBuf, String> {
    if json.len() > SAFETY_COPY_MAX_BYTES {
        return Err("The state is too big to copy".into());
    }
    match serde_json::from_str::<serde_json::Value>(json) {
        Ok(serde_json::Value::Object(_)) => {}
        _ => return Err("The state to copy is not a JSON object".into()),
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // Same millisecond (or a clock that went back): the next free sequence number, so a copy is never overwritten.
    let ms = now_ms % 10_000_000_000_000;
    let path = (0..100)
        .map(|n| dir.join(format!("state-{ms:013}-{n:02}.json")))
        .find(|p| !p.exists())
        .ok_or_else(|| "Too many safety copies in the same millisecond".to_string())?;
    let tmp = path.with_extension("json.tmp");
    if let Err(e) = std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, &path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    prune_safety_copies(dir, &path, keep);
    Ok(path)
}

/// Deletes the oldest safety copies so `keep` remain, never `newest` (the one just written: a clock that went back or a
/// future-dated file must not make it the "oldest"). Names sort by time (fixed width). Best effort: the new copy is already
/// written, so a folder that can't be listed or a file that can't be deleted is left as it is.
fn prune_safety_copies(dir: &std::path::Path, newest: &std::path::Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let newest_name = newest.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let mut others: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_safety_copy_name(n) && n != newest_name)
        .collect();
    others.sort();
    let room = keep.saturating_sub(1);
    if others.len() > room {
        for old in &others[..others.len() - room] {
            let _ = std::fs::remove_file(dir.join(old));
        }
    }
}

/// Safety copy of the state before a backup import changes it: `<data dir>\backups\state-….json`, the newest
/// `SAFETY_COPIES_KEPT` kept. The frontend sends the state it has in memory (what `state.json` is about to hold), faithfully:
/// as sensitive as `state.json`, next to it. Vault secrets are never in the state.
#[tauri::command]
pub fn state_safety_copy(app: AppHandle, json: String) -> Result<String, String> {
    let dir = base_dir(&app)?.join("backups");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    write_safety_copy(&dir, &json, now, SAFETY_COPIES_KEPT).map(|p| p.to_string_lossy().into_owned())
}

/// Folder where the state is stored (`state.json`).
#[tauri::command]
pub fn data_dir(app: AppHandle) -> Result<String, String> {
    base_dir(&app).map(|d| d.to_string_lossy().into_owned())
}

/// Opens the data folder in the file explorer (no shell in between).
#[tauri::command]
pub fn open_data_dir(app: AppHandle) -> Result<(), String> {
    let dir = base_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe").arg(&dir).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(&dir).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

/// Comparable form of a Windows path: forward slashes, no trailing slash, case-insensitive.
fn norm_dir(p: &str) -> String {
    p.trim().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// Is `dir` the folder of one of the accounts in the saved state (`accounts[].dir`)?
pub(crate) fn is_account_dir(state_json: &str, dir: &str) -> bool {
    let want = norm_dir(dir);
    if want.is_empty() {
        return false;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(state_json) else { return false };
    v.get("accounts")
        .and_then(|a| a.as_array())
        .map(|list| list.iter().filter_map(|a| a.get("dir")?.as_str()).any(|d| norm_dir(d) == want))
        .unwrap_or(false)
}

/// Opens an account's folder in the file explorer. Only a folder that is the `dir` of a saved account is accepted
/// (no arbitrary paths from the UI) and it must exist; no shell in between.
#[tauri::command]
pub fn open_account_dir(app: AppHandle, dir: String) -> Result<(), String> {
    let state = std::fs::read_to_string(state_path(&app)?).map_err(|e| e.to_string())?;
    if !is_account_dir(&state, &dir) {
        return Err("That folder is not an account folder".into());
    }
    let path = PathBuf::from(dir.trim());
    if !path.is_absolute() || !path.is_dir() {
        return Err("The folder does not exist".into());
    }
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe").arg(&path).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(&path).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::{is_account_dir, is_safety_copy_name, norm_dir, write_safety_copy};
    use std::path::PathBuf;

    #[test]
    fn an_empty_or_missing_variable_changes_nothing() {
        let def = PathBuf::from(r"C:\Users\me\AppData\Roaming\dev.orchestra.app");
        for v in [None, Some("")] {
            let (i, _) = crate::instance::resolve(None, v, Some(&def), &Default::default(), "abcdef").unwrap();
            assert_eq!(i.data_dir(&def), def);
        }
    }

    #[test]
    fn a_set_path_is_used_as_is() {
        let p = r"E:\tmp\orch isolated (1)";
        let def = PathBuf::from(r"C:\x\dev.orchestra.app");
        let (i, _) = crate::instance::resolve(None, Some(p), Some(&def), &Default::default(), "abcdef").unwrap();
        assert_eq!(i.data_dir(&def), PathBuf::from(p));
    }

    const STATE: &str = r#"{"accounts":[{"id":"a","dir":"C:\\Users\\me\\.claude"},{"id":"b","dir":"C:\\Users\\me\\.codex-work\\"}]}"#;

    #[test]
    fn only_a_saved_account_folder_is_opened() {
        assert!(is_account_dir(STATE, r"C:\Users\me\.claude"));
        assert!(is_account_dir(STATE, "c:/users/ME/.claude/"));
        assert!(is_account_dir(STATE, r"C:\Users\me\.codex-work"));
        assert!(!is_account_dir(STATE, r"C:\Users\me"));
        assert!(!is_account_dir(STATE, r"C:\Windows\System32"));
        assert!(!is_account_dir(STATE, r"C:\Users\me\.claude\..\.."));
        assert!(!is_account_dir(STATE, ""));
        assert!(!is_account_dir("no es json", r"C:\Users\me\.claude"));
        assert!(!is_account_dir("{}", r"C:\Users\me\.claude"));
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("orch-safety-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn names(dir: &std::path::Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }

    #[test]
    fn a_safety_copy_holds_the_state_and_only_the_newest_ones_stay() {
        let dir = scratch("keep");
        let first = write_safety_copy(&dir, r#"{"n":0}"#, 1_000, 5).unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), r#"{"n":0}"#);
        // Something of the user's in the same folder is never pruned.
        std::fs::write(dir.join("mine.json"), "{}").unwrap();
        std::fs::write(dir.join("state-notes.json"), "{}").unwrap();
        for i in 1..8u128 {
            write_safety_copy(&dir, &format!(r#"{{"n":{i}}}"#), 1_000 + i, 5).unwrap();
        }
        let copies: Vec<String> = names(&dir).into_iter().filter(|n| is_safety_copy_name(n)).collect();
        assert_eq!(copies.len(), 5);
        assert_eq!(copies[0], "state-0000000001003-00.json"); // the 3 oldest were deleted
        assert_eq!(copies[4], "state-0000000001007-00.json");
        assert!(dir.join("mine.json").exists() && dir.join("state-notes.json").exists());
        assert!(!names(&dir).iter().any(|n| n.ends_with(".tmp")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copies_in_the_same_millisecond_never_overwrite_each_other() {
        let dir = scratch("same");
        let a = write_safety_copy(&dir, r#"{"a":1}"#, 42, 5).unwrap();
        let b = write_safety_copy(&dir, r#"{"b":2}"#, 42, 5).unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), r#"{"a":1}"#);
        assert_eq!(std::fs::read_to_string(&b).unwrap(), r#"{"b":2}"#);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_copy_just_written_survives_even_if_its_name_sorts_first() {
        let dir = scratch("clock");
        for i in 0..5u128 {
            write_safety_copy(&dir, r#"{"later":1}"#, 9_000_000 + i, 5).unwrap();
        }
        // The clock went back: the new copy has the smallest name, but it is the one that stays.
        let new = write_safety_copy(&dir, r#"{"now":1}"#, 5, 5).unwrap();
        assert!(new.exists());
        let copies: Vec<String> = names(&dir).into_iter().filter(|n| is_safety_copy_name(n)).collect();
        assert_eq!(copies.len(), 5);
        assert!(copies.contains(&"state-0000000000005-00.json".to_string()));
        assert!(!copies.contains(&"state-0000009000000-00.json".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_safety_copy_refuses_what_is_not_a_state() {
        let dir = scratch("bad");
        assert!(write_safety_copy(&dir, "not json", 1, 5).is_err());
        assert!(write_safety_copy(&dir, "[1,2]", 1, 5).is_err());
        assert!(write_safety_copy(&dir, "\"x\"", 1, 5).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_copies_own_names_are_recognized() {
        assert!(is_safety_copy_name("state-0000000001000-00.json"));
        assert!(!is_safety_copy_name("state.json"));
        assert!(!is_safety_copy_name("state-0000000001000-00.json.tmp"));
        assert!(!is_safety_copy_name("state-000000000100a-00.json"));
        assert!(!is_safety_copy_name("state-0000000001000_00.json"));
        assert!(!is_safety_copy_name("state-0000000001000-000.json"));
        assert!(!is_safety_copy_name("orchestra-backup-2026-01-01.json"));
    }

    #[test]
    fn normalization_strips_trailing_slash_and_case() {
        assert_eq!(norm_dir(" C:/A/B/ "), r"c:\a\b");
    }
}
