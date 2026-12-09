//! A click on a Windows notification of Orchestra (an agent waiting for you): bring the window to the front and tell the
//! frontend which pane the notification was about, so it can switch to that tab and focus the pane.
//!
//! tauri-plugin-notification (2.6+) reports a click on the toast itself as the action `tap`, with the notification's data
//! (including `extra`) it was shown with. Windows reports it only while the toast is on screen, not once it moved to the
//! Action Center. The pane id comes back from our own notification, but it is still checked like any input: a short id
//! of the characters Orchestra's ids use, or nothing.

use tauri::{AppHandle, Emitter};
use tauri_plugin_notification::{ActionPerformed, NotificationExt};

/// Event the frontend listens to (backend.ts `onNotificationTap`).
pub const EVENT: &str = "orchestra-notification-tap";
/// Key of the pane id in the notification's `extra` (backend.ts `notify`).
pub const EXTRA_PANE: &str = "pane";
const MAX_ID: usize = 64;

/// The pane a click on a notification points to: only a `tap` (a click on the toast itself), only a well-formed id.
pub fn tapped_pane(a: &ActionPerformed) -> Option<String> {
    if a.action_id() != "tap" {
        return None;
    }
    let id = a.notification()?.extra().get(EXTRA_PANE)?.as_str()?;
    let ok = !id.is_empty() && id.len() <= MAX_ID && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    ok.then(|| id.to_owned())
}

/// Registers the handler. Every notification shown afterwards waits on a thread of its own while it is on screen
/// (the plugin's `show_tracked`), so a click can be reported.
pub fn install(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.notification().on_action(move |a| {
        // Any click on the toast brings Orchestra to the front, even when the pane id is missing or gone.
        if a.action_id() != "tap" {
            return;
        }
        crate::show_main(&handle);
        if let Some(pane) = tapped_pane(a) {
            let _ = handle.emit(EVENT, pane);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn performed(action: &str, extra: serde_json::Value) -> ActionPerformed {
        serde_json::from_value(serde_json::json!({
            "actionId": action,
            "inputValue": null,
            "notification": { "id": 7, "title": "x needs you", "extra": extra },
        }))
        .unwrap()
    }

    #[test]
    fn a_tap_gives_the_pane_of_the_notification() {
        assert_eq!(tapped_pane(&performed("tap", serde_json::json!({ "pane": "p-mk3x_9a" }))).as_deref(), Some("p-mk3x_9a"));
    }

    #[test]
    fn other_actions_and_missing_or_bad_ids_give_nothing() {
        assert_eq!(tapped_pane(&performed("snooze", serde_json::json!({ "pane": "p1" }))), None);
        assert_eq!(tapped_pane(&performed("tap", serde_json::json!({}))), None);
        assert_eq!(tapped_pane(&performed("tap", serde_json::json!({ "pane": 5 }))), None);
        assert_eq!(tapped_pane(&performed("tap", serde_json::json!({ "pane": "" }))), None);
        assert_eq!(tapped_pane(&performed("tap", serde_json::json!({ "pane": "a b" }))), None);
        assert_eq!(tapped_pane(&performed("tap", serde_json::json!({ "pane": "../x" }))), None);
        assert_eq!(tapped_pane(&performed("tap", serde_json::json!({ "pane": "x".repeat(65) }))), None);
        assert_eq!(tapped_pane(&performed("tap", serde_json::json!({ "pane": "x".repeat(64) }))).map(|s| s.len()), Some(64));
    }

    #[test]
    fn an_unreadable_notification_gives_nothing() {
        let a: ActionPerformed = serde_json::from_value(serde_json::json!({ "actionId": "tap", "notification": { "id": "nan" } })).unwrap();
        assert_eq!(tapped_pane(&a), None);
    }
}
