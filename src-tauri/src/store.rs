//! Persistence of the UI state (opaque JSON for the backend).

use std::path::PathBuf;
use tauri::{AppHandle, Manager};

/// Alternative folder requested with `ORCHESTRA_DATA_DIR` (isolated tests, portable mode). Empty = no change.
fn override_dir(var: Option<std::ffi::OsString>) -> Option<PathBuf> {
    var.filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// App data folder: `ORCHESTRA_DATA_DIR` if set, otherwise the Windows one
/// (`%APPDATA%\dev.orchestra.app`). Everything (state, quotas, MCP, helpers) hangs from here.
/// Note: Tauri uses the Windows API, so changing the `APPDATA` variable does NOT isolate anything.
pub fn base_dir(app: &AppHandle) -> Result<PathBuf, String> {
    if let Some(d) = override_dir(std::env::var_os("ORCHESTRA_DATA_DIR")) {
        return Ok(d);
    }
    app.path().app_data_dir().map_err(|e| e.to_string())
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
    use super::{is_account_dir, norm_dir, override_dir};
    use std::ffi::OsString;
    use std::path::PathBuf;

    #[test]
    fn an_empty_or_missing_variable_changes_nothing() {
        assert_eq!(override_dir(None), None);
        assert_eq!(override_dir(Some(OsString::new())), None);
    }

    #[test]
    fn a_set_path_is_used_as_is() {
        let p = r"E:\tmp\orch isolated (1)";
        assert_eq!(override_dir(Some(OsString::from(p))), Some(PathBuf::from(p)));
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

    #[test]
    fn normalization_strips_trailing_slash_and_case() {
        assert_eq!(norm_dir(" C:/A/B/ "), r"c:\a\b");
    }
}
