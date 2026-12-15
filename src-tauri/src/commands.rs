use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde::Serialize;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, State};

use crate::pty::{self, LaunchId, Previous, PtyManager, Sink, SpawnSpec};
use crate::{shells, sshcfg, Prefs};

struct ChanSink(Channel);

impl Sink for ChanSink {
    /// The send's result goes back to the session: a failed one revokes the token handshake (audit P-11).
    fn data(&self, bytes: Vec<u8>) -> bool {
        self.0.send(InvokeResponseBody::Raw(bytes)).is_ok()
    }
}

#[derive(Serialize, Clone)]
struct AccountEvent {
    id: String,
    account: Option<String>,
    /// The session runs that account's own login on the server (plan F6.1).
    login: bool,
}

#[derive(Serialize, Clone)]
struct ExitEvent {
    id: String,
    code: i32,
    /// The launch that started the process that ended (the window ignores the exit of a process that was replaced).
    launch: Option<LaunchId>,
}

/// Why `pty_spawn` did not start a process (the window's `spawnFailure` in panelaunch.ts reads it).
#[derive(Serialize, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SpawnError {
    /// A newer launch, a close or a kill of the pane came first: nothing was changed.
    Obsolete { message: String },
    /// Checked before anything was touched (a remote launch without its token, the feature off…): `previous` is as it was.
    Refused { message: String, previous: Previous },
    /// The pane's previous process was already replaced when the new one failed to start: nothing runs in the pane.
    Failed { message: String },
}

fn obsolete() -> SpawnError {
    SpawnError::Obsolete { message: "A newer launch of this pane took over.".into() }
}

/// Spawns a process in a new PTY for the window's `launch` (audit P-09: an obsolete one is refused, see `LaunchId`). Returns
/// the pid.
#[tauri::command]
pub fn pty_spawn(
    app: AppHandle,
    state: State<'_, PtyManager>,
    prefs: State<'_, Prefs>,
    spec: SpawnSpec,
    launch: Option<LaunchId>,
) -> Result<u32, SpawnError> {
    // Counted until it returns: the shutdown waits for it (a process `admit` refuses at exit is killed first).
    let _spawning = state.spawning();
    if state.is_closed() || state.is_obsolete(&spec.id, launch.as_ref()) {
        return Err(obsolete());
    }
    // A remote Claude spec is checked first: a refused launch leaves the pane's current process alone.
    let id = spec.id.clone();
    let (spec, mut handshake) = crate::remote_launch::launch(spec, prefs.remote_claude.load(Ordering::SeqCst), &crate::vault::exists)
        .map_err(|message| SpawnError::Refused { message, previous: state.previous(&id) })?;
    if let Some(hs) = handshake.as_mut() {
        // Kept-alive pane reattached: tell the window which account its session was born with (display only).
        let (app3, pane) = (app.clone(), spec.id.clone());
        hs.report = Some(Arc::new(move |account: Option<String>, login: bool| {
            let _ = app3.emit("remote-account", AccountEvent { id: pane.clone(), account, login });
        }));
    }
    // The floor goes up to this launch and the old process leaves in one step (a close can't slip in between).
    if let Some(old) = state.claim(&id, launch.as_ref()).map_err(|_| obsolete())? {
        // Intentional replacement (relaunch, account switch): its exit is not a pane failure.
        old.supersede();
        old.kill();
    }
    let app2 = app.clone();
    let exit_launch = launch.clone();
    let session = pty::spawn_with(
        spec,
        handshake,
        Box::new(move |id, code| {
            let _ = app2.emit("pty-exit", ExitEvent { id, code, launch: exit_launch.clone() });
        }),
        Arc::new(|k: &str| crate::vault::get(k)),
    )
    .map_err(|message| SpawnError::Failed { message })?;
    if let Some(l) = launch {
        session.set_launch(l);
    }
    let pid = session.pid.unwrap_or(0);
    // `claim` already removed the old process: `admit` can only fail here if a close or kill ran between the two, which
    // can't happen while `pty_spawn` and `pty_close` are synchronous (main thread) commands and `pty_kill` acts on the session
    // map only after it. Making `pty_spawn` async would need `Obsolete` to say whether the previous process was taken.
    if let Err(late) = state.admit(&id, session) {
        // Closed, put to sleep or launched again while this one was being spawned: nobody will ever attach to it.
        late.supersede();
        late.kill();
        return Err(obsolete());
    }
    Ok(pid)
}

/// Ends a kept-alive remote Claude session on its server (and the `claude` in it): one `ssh` with no terminal and no stdin,
/// the same strict argument shape and known host key as the pane, the host's askpass entry NAME only. Returns what came of it
/// (ended, absent, failed or unreachable). Works with the feature off too (cleaning up must always be possible).
#[tauri::command]
pub async fn remote_claude_end(spec: SpawnSpec) -> Result<crate::remote_launch::EndOutcome, String> {
    tauri::async_runtime::spawn_blocking(move || crate::remote_launch::end_session(&spec)).await.map_err(|e| e.to_string())?
}

/// Turns remote Claude panes on or off (the frontend sends its setting at startup and on every change). Off by default:
/// until the frontend says so, `pty_spawn` refuses any remote Claude spec.
#[tauri::command]
pub fn set_remote_claude(prefs: State<'_, Prefs>, enabled: bool) {
    prefs.remote_claude.store(enabled, Ordering::SeqCst);
}

/// Attaches the UI to a PTY (it receives the scrollback first). Returns the exit code
/// if the process had already finished. With `launch`, only to that launch's process: a launch that was replaced meanwhile
/// never takes the newer process's output.
#[tauri::command]
pub fn pty_attach(
    state: State<'_, PtyManager>,
    id: String,
    on_data: Channel,
    launch: Option<LaunchId>,
) -> Result<Option<i32>, String> {
    let s = state.get(&id).ok_or_else(|| format!("Terminal {id} does not exist"))?;
    if launch.is_some() && s.launch() != launch.as_ref() {
        return Err("A newer launch of this pane took over.".into());
    }
    s.attach(Arc::new(ChanSink(on_data)));
    Ok(s.exit_code())
}

#[tauri::command]
pub fn pty_write(state: State<'_, PtyManager>, id: String, data: String) -> Result<(), String> {
    state
        .get(&id)
        .ok_or_else(|| format!("Terminal {id} does not exist"))?
        .write(data.as_bytes())
}

#[tauri::command]
pub fn pty_resize(
    state: State<'_, PtyManager>,
    id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    match state.get(&id) {
        Some(s) => s.resize(cols, rows),
        None => Ok(()),
    }
}

/// Kills the process but keeps the session (to show "finished" and allow a restart). Off the main thread: on Windows the
/// kill waits for `taskkill` (hibernating several panes at once must not stall the window).
/// `upto`: the newest launch the window issued for the pane; no launch up to it may spawn afterwards, and a process of a newer
/// launch (a wake's spawn can run before this) is not killed.
/// Returns whether a live process was there to kill (the window settles a stopped pane itself when there was none).
#[tauri::command(async)]
pub fn pty_kill(state: State<'_, PtyManager>, id: String, upto: Option<LaunchId>) -> Result<bool, String> {
    Ok(match state.kill_target(&id, upto.as_ref()) {
        Some(s) => {
            let live = s.is_live();
            s.kill();
            live
        }
        None => false,
    })
}

/// A page of the window starts (`initTerminals`): it becomes the live page at once, so every token handshake of an older page
/// (a reloaded or crashed webview) is revoked now, not at the new page's first launch (audit P-11).
#[tauri::command]
pub fn pty_hello(state: State<'_, PtyManager>, page: String) {
    state.hello(&page);
}

/// Kills and forgets the session. `upto` as in `pty_kill`: a launch still preparing when the pane was closed can never spawn.
#[tauri::command]
pub fn pty_close(state: State<'_, PtyManager>, id: String, upto: Option<LaunchId>) {
    if let Some(s) = state.close_upto(&id, upto.as_ref()) {
        s.kill();
    }
}

#[tauri::command]
pub fn pty_list(state: State<'_, PtyManager>) -> Vec<String> {
    state.ids()
}

#[tauri::command]
pub async fn detect_shells() -> Vec<shells::ShellProfile> {
    tauri::async_runtime::spawn_blocking(shells::detect)
        .await
        .unwrap_or_default()
}

/// Writes the Claude themes generated by Orchestra into the `themes` folder of each account.
#[tauri::command]
pub async fn claude_themes_write(
    dirs: Vec<String>,
    files: Vec<crate::claude_themes::ThemeFile>,
) -> Result<Vec<crate::claude_themes::DirResult>, String> {
    tauri::async_runtime::spawn_blocking(move || crate::claude_themes::write_all(dirs, files))
        .await
        .map_err(|e| e.to_string())?
}

/// Sets (`on`) or restores (`!on`) the Claude theme in the `settings.json` of each account (see claude_theme_choice.rs).
#[tauri::command]
pub async fn claude_theme_set(
    dirs: Vec<String>,
    on: bool,
    theme: String,
) -> Result<Vec<crate::claude_theme_choice::ChoiceResult>, String> {
    tauri::async_runtime::spawn_blocking(move || crate::claude_theme_choice::set_all(dirs, on, theme))
        .await
        .map_err(|e| e.to_string())?
}

/// Installed fonts (for the Settings → Terminal list).
#[tauri::command]
pub async fn list_fonts() -> Vec<crate::fonts::FontFamily> {
    tauri::async_runtime::spawn_blocking(crate::fonts::list)
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub fn ssh_config_hosts() -> Vec<sshcfg::SshHost> {
    let Some(paths) = crate::sshroute::config_paths() else {
        return vec![];
    };
    // The test profile (debug or e2e-ssh-config builds only) lists its own file; otherwise ~/.ssh/config.
    if paths.explicit_user {
        sshcfg::read_file(&paths.user, &paths.home)
    } else {
        sshcfg::read_default(&paths.home)
    }
}

fn home() -> Option<std::path::PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(Into::into)
}

#[tauri::command]
pub fn home_dir() -> String {
    home()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Is `path` an existing folder, given as a full path? The New session dialog asks before opening a pane there (a typed or
/// remembered folder may be gone). Only answers yes or no: nothing is read or created. Off the main thread: a network path that
/// doesn't answer must not freeze the window.
#[tauri::command]
pub async fn dir_exists(path: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || is_full_dir(&path)).await.unwrap_or(false)
}

fn is_full_dir(path: &str) -> bool {
    let p = std::path::Path::new(path);
    path.len() <= 1024 && !path.chars().any(char::is_control) && p.is_absolute() && p.is_dir()
}

/// Opens an http(s) URL in the default browser. No shell in between.
#[tauri::command]
pub fn open_url(url: String) -> Result<(), String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("Only http(s) links can be opened".into());
    }
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe").arg(&url).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(&url).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_close_to_tray(prefs: State<'_, Prefs>, enabled: bool) {
    prefs.close_to_tray.store(enabled, Ordering::Relaxed);
}

#[cfg(test)]
mod dir_exists_tests {
    use super::is_full_dir;

    #[test]
    fn only_full_paths_of_existing_folders() {
        let tmp = std::env::temp_dir();
        let dir = tmp.to_string_lossy().into_owned();
        assert!(is_full_dir(&dir));
        // A file is not a folder; a missing folder, a relative path or one with a control character are refused.
        let file = tmp.join(format!("orchestra-dir-exists-{}.txt", std::process::id()));
        std::fs::write(&file, b"x").unwrap();
        assert!(!is_full_dir(&file.to_string_lossy()));
        let _ = std::fs::remove_file(&file);
        assert!(!is_full_dir(&tmp.join("orchestra-no-such-folder-x9").to_string_lossy()));
        assert!(!is_full_dir("."));
        assert!(!is_full_dir("src"));
        assert!(!is_full_dir(""));
        assert!(!is_full_dir(&format!("{dir}\n")));
        assert!(!is_full_dir(&format!("{dir}\u{7}")));
    }
}
