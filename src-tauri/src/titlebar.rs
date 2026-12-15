//! Window chrome. The main window is undecorated (tauri.conf.json): Orchestra's top bar carries the minimize, maximize and close
//! buttons (src/components/WindowControls.svelte). Settings → General → "Use the system title bar" brings Windows' own caption
//! back. The window is created hidden (tauri.conf.json `visible: false`): at start the saved setting is applied here first and
//! only then is the window shown, so it never appears with the wrong chrome while the page loads. The frontend switches it
//! live through `set_system_title_bar` (no webview permission to change the window's decorations is granted).

/// True only when the saved state says `settings.systemTitleBar: true`. A missing, damaged or odd file (or any other value)
/// keeps the default: Orchestra's own title bar.
pub(crate) fn wants_system_title_bar(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("settings")?.get("systemTitleBar")?.as_bool())
        .unwrap_or(false)
}

/// Applies the saved choice to the hidden main window, then shows it. Whatever happens reading the state, the window is shown.
pub(crate) fn apply_saved_and_show(app: &tauri::AppHandle) {
    use tauri::Manager;
    let Some(w) = app.get_webview_window("main") else { return };
    let saved = crate::store::base_dir(app).ok().map(|dir| crate::store::load_from(&dir));
    if let Some(crate::store::Loaded::Ok { json }) = saved {
        if wants_system_title_bar(&json) {
            // The configured size is the page's: adding the caption keeps it (the window grows by the caption's height).
            let inner = w.inner_size();
            let _ = w.set_decorations(true);
            if let Ok(size) = inner {
                let _ = w.set_size(size);
            }
        }
    }
    let _ = w.show();
}

/// Settings → General → "Use the system title bar", switched live. Only the main window, only its decorations.
#[tauri::command]
pub fn set_system_title_bar(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    use tauri::Manager;
    let w = app.get_webview_window("main").ok_or("no main window")?;
    if w.is_decorated().map_err(|e| e.to_string())? != enabled {
        w.set_decorations(enabled).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::wants_system_title_bar;

    #[test]
    fn only_a_literal_true_turns_the_system_title_bar_on() {
        assert!(wants_system_title_bar(r#"{"settings":{"systemTitleBar":true}}"#));
        assert!(!wants_system_title_bar(r#"{"settings":{"systemTitleBar":false}}"#));
        assert!(!wants_system_title_bar(r#"{"settings":{"systemTitleBar":"true"}}"#));
        assert!(!wants_system_title_bar(r#"{"settings":{"systemTitleBar":1}}"#));
        assert!(!wants_system_title_bar(r#"{"settings":{}}"#));
        assert!(!wants_system_title_bar(r#"{"systemTitleBar":true}"#));
        assert!(!wants_system_title_bar(r#"{"settings":null}"#));
    }

    #[test]
    fn a_damaged_state_keeps_the_default() {
        assert!(!wants_system_title_bar(""));
        assert!(!wants_system_title_bar("{not json"));
        assert!(!wants_system_title_bar("[1,2]"));
    }
}
