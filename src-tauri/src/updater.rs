//! Automatic updates from GitHub releases (tauri-plugin-updater).
//!
//! The frontend calls `update_check` (at startup and every 6 h) and, if the user accepts,
//! `update_install`, which downloads the NSIS installer, verifies its minisign signature with the
//! public key in tauri.conf.json and launches it in «passive» mode. On Windows the plugin
//! closes Orchestra with `std::process::exit(0)` and the installer reopens it.
//!
//! The endpoint is the one in tauri.conf.json (GitHub). Only in debug builds can it be
//! changed with `ORCHESTRA_UPDATER_ENDPOINT`; the full-cycle test builds change it
//! at compile time with `tauri build --config`.

use std::path::Path;

use parking_lot::Mutex;
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

/// Update found in the last check, waiting for the user to accept it.
#[derive(Default)]
pub struct Pending(Mutex<Option<Update>>);

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current: String,
    pub notes: String,
    pub date: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEnv {
    pub current: String,
    /// Standalone exe (portable): it isn't installed in place, only the download is offered.
    pub portable: bool,
}

/// Download progress sent to the frontend over a `Channel`.
#[derive(Serialize, Clone)]
#[serde(tag = "event", rename_all = "camelCase", content = "data")]
pub enum Progress {
    Started { total: Option<u64> },
    Chunk { got: u64 },
    /// Downloaded with the signature verified; now the installer is launched.
    Verified,
}

/// Installed with the per-user NSIS: the installer leaves `uninstall.exe` next to the exe.
/// An exe copied by hand (the release's portable one) doesn't have it.
pub fn is_installed_layout(exe_dir: &Path) -> bool {
    exe_dir.join("uninstall.exe").is_file()
}

fn is_portable() -> bool {
    match std::env::current_exe() {
        Ok(exe) => exe.parent().map(|d| !is_installed_layout(d)).unwrap_or(true),
        Err(_) => true,
    }
}

/// Classifies the error so the UI can translate it: `signature:…`, `network:…` or other.
fn classify(e: &tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error as E;
    match e {
        // Bad signature, from another key, or signed for another version (manifest tampered with to sneak in another release).
        E::Minisign(_) | E::Base64(_) | E::SignatureUtf8(_) | E::SignedVersionMismatch { .. } | E::MissingSignedVersion => {
            format!("signature:{e}")
        }
        E::Reqwest(_) | E::Network(_) | E::ReleaseNotFound => format!("network:{e}"),
        _ => e.to_string(),
    }
}

fn updater(app: &AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    #[allow(unused_mut)]
    let mut b = app.updater_builder();
    // Debug only: test against a local latest.json without recompiling in release.
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("ORCHESTRA_UPDATER_ENDPOINT") {
        let url = url.parse().map_err(|e| format!("ORCHESTRA_UPDATER_ENDPOINT: {e}"))?;
        b = b.endpoints(vec![url]).map_err(|e| e.to_string())?;
    }
    let handle = app.clone();
    b.on_before_exit(move || shutdown_services(&handle))
        .build()
        .map_err(|e| e.to_string())
}

/// The same as `RunEvent::Exit` does, which never runs because the plugin exits with `exit(0)`.
fn shutdown_services(app: &AppHandle) {
    // A state write on its way finishes before the installer takes over (bounded; the write is atomic anyway).
    crate::store::settle_saves(std::time::Duration::from_secs(3));
    if let Some(m) = app.try_state::<crate::mcp::McpManager>() {
        m.shutdown();
    }
    if let Some(m) = app.try_state::<std::sync::Arc<crate::remote_metrics::Manager>>() {
        m.shutdown();
    }
}

#[tauri::command]
pub fn update_env(app: AppHandle) -> UpdateEnv {
    UpdateEnv { current: app.package_info().version.to_string(), portable: is_portable() }
}

/// Looks for a new version. `None` = already the latest.
#[tauri::command]
pub async fn update_check(app: AppHandle, pending: State<'_, Pending>) -> Result<Option<UpdateInfo>, String> {
    let found = updater(&app)?.check().await.map_err(|e| classify(&e))?;
    let info = found.as_ref().map(|u| UpdateInfo {
        version: u.version.clone(),
        current: u.current_version.clone(),
        notes: u.body.clone().unwrap_or_default(),
        // RFC 3339 exactly as it comes in latest.json (the frontend's `new Date()` understands it).
        date: u.raw_json.get("pub_date").and_then(|d| d.as_str()).map(str::to_string),
    });
    *pending.0.lock() = found;
    Ok(info)
}

/// Downloads, verifies the signature and installs the version found by `update_check`.
/// On Windows it doesn't return: the installer closes and reopens Orchestra.
#[tauri::command]
pub async fn update_install(app: AppHandle, pending: State<'_, Pending>, on_event: Channel<Progress>) -> Result<(), String> {
    if is_portable() {
        return Err("portable".into());
    }
    let update = pending.0.lock().take().ok_or_else(|| "no-update".to_string())?;
    let mut started = false;
    let mut got: u64 = 0;
    let bytes = update
        .download(
            |chunk, total| {
                if !started {
                    started = true;
                    let _ = on_event.send(Progress::Started { total });
                }
                got += chunk as u64;
                let _ = on_event.send(Progress::Chunk { got });
            },
            || {},
        )
        .await
        .map_err(|e| classify(&e))?;
    // `download` only returns the bytes if the signature is valid.
    let _ = on_event.send(Progress::Verified);
    update.install(bytes).map_err(|e| classify(&e))?;
    // Outside Windows the plugin doesn't exit by itself: restart (tauri-plugin-process does the same). The new copy must
    // wait for this one's lock, not ask it to show itself (single.rs).
    crate::single::set_exiting();
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_without_uninstall() {
        let dir = std::env::temp_dir().join(format!("orch-upd-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!is_installed_layout(&dir));
        std::fs::write(dir.join("uninstall.exe"), b"").unwrap();
        assert!(is_installed_layout(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
