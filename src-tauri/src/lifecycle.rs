//! Closing and quitting Orchestra (audit P-07, P-25: UI-06, ENG-02, ENG-10, SEC-I05, TERM-09).
//!
//! **The close path.** Everything that closes the window or quits goes through [`request_exit`]:
//! - `WindowEvent::CloseRequested` (the native X, Alt+F4, the taskbar's Close, and `getCurrentWindow().close()` from page code such
//!   as a custom title bar): with *close to tray* on and terminals running the window only hides (nothing is lost: the page and
//!   its open editors stay); otherwise the close is prevented and [`request_exit`] runs;
//! - the tray's Quit.
//!
//! UI code never calls `destroy()` or `exit()` to quit: it calls `getCurrentWindow().close()` (the same as the X) or the store's
//! `requestExit`. [`request_exit`] asks the page (`orchestra-exit-request`), which saves or discards its unsaved editors with the
//! user, awaits its final state write and then calls `app_quit`. A page that never said it listens (`exit_listening`: the boot
//! screen before the store is up), or that does not acknowledge within [`ACK_WAIT`] (hung, reloading), does not keep Orchestra
//! alive: it quits without it.
//!
//! **The shutdown.** [`shutdown`] is the one backend shutdown, idempotent, run by `RunEvent::Exit` (Quit, `boot_quit`, any
//! `app.exit`) and by the updater just before its installer takes over (`on_before_exit`, which exits the process itself). Order:
//! 1. mark the instance as exiting (a new launch waits for the lock instead of "showing" this copy; no new terminal is admitted
//!    and no new ssh is started by SFTP, tunnels or metrics);
//! 2. seal the state file (a late save is refused) and let a save on its way finish (bounded);
//! 3. stop MCP (approvals denied, server stopped, config emptied), server metrics, login prompts, SFTP and port forwards;
//! 4. close every terminal: each tree killed in parallel, then a bounded wait for their exits (the pseudo-consoles close);
//! 5. release the single-instance lock and its `instance.json`.
//!
//! Remote tmux sessions (kept-alive Claude) are not ended: only their local ssh goes, and the next start reattaches them.
//! No Job Objects (decision D13: measure first): a crash still leaves what Windows leaves.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

/// How long the page has to acknowledge an exit request before Orchestra quits without it.
pub const ACK_WAIT: Duration = Duration::from_secs(5);
/// How long a state write already on its way may take at exit.
const SETTLE_SAVES: Duration = Duration::from_secs(3);
/// How long the terminals' exits are waited for (each tree is killed first).
const PTY_WAIT: Duration = Duration::from_secs(3);

/// Set by [`shutdown`] step 1: new work is refused from then on.
static CLOSING: AtomicBool = AtomicBool::new(false);
/// [`shutdown`] ran (it runs once; a second caller waits for the first to finish).
static SHUT: Mutex<bool> = Mutex::new(false);
/// `app_quit` / [`quit_now`] started: the window's close is no longer intercepted.
static QUITTING: AtomicBool = AtomicBool::new(false);
/// The page has its exit listener up (`exit_listening`).
static PAGE_LISTENS: AtomicBool = AtomicBool::new(false);
/// Serial of the last exit request sent to the page, and the last one it acknowledged.
static ASKED: AtomicU64 = AtomicU64::new(0);
static ACKED: AtomicU64 = AtomicU64::new(0);

/// Is Orchestra shutting down? Spawners refuse new processes then.
fn closing() -> bool {
    CLOSING.load(Ordering::SeqCst)
}

/// For spawners that return `io::Result`: refuses a new process while shutting down.
pub fn refuse_if_closing() -> std::io::Result<()> {
    if closing() {
        return Err(std::io::Error::other("Orchestra is closing"));
    }
    Ok(())
}

/// Is a quit under way (the window's close must not be intercepted again)?
pub fn quitting() -> bool {
    QUITTING.load(Ordering::SeqCst)
}

#[derive(Clone, serde::Serialize)]
struct ExitRequest {
    reason: &'static str,
    serial: u64,
}

/// What the page should do with an exit request: ask it, or quit without it.
#[derive(Debug, PartialEq)]
pub enum Route {
    AskPage(u64),
    QuitNow,
    /// A quit is already under way.
    Nothing,
}

/// Pure part of [`request_exit`] (tested): who decides.
pub fn route(quitting: bool, page_listens: bool, next_serial: u64) -> Route {
    if quitting {
        Route::Nothing
    } else if page_listens {
        Route::AskPage(next_serial)
    } else {
        Route::QuitNow
    }
}

/// THE close path (see the module docs). `reason`: `window` (the window's close) or `tray` (the tray's Quit).
pub fn request_exit(app: &AppHandle, reason: &'static str) {
    let serial = ASKED.load(Ordering::SeqCst) + 1;
    match route(quitting(), PAGE_LISTENS.load(Ordering::SeqCst), serial) {
        Route::Nothing => {}
        Route::QuitNow => quit_now(app),
        Route::AskPage(n) => {
            ASKED.store(n, Ordering::SeqCst);
            if app.emit("orchestra-exit-request", ExitRequest { reason, serial: n }).is_err() {
                quit_now(app);
                return;
            }
            // A page that does not answer (hung, reloading) does not keep Orchestra alive.
            let h = app.clone();
            let _ = std::thread::Builder::new().name("exit-ack".into()).spawn(move || {
                let t0 = std::time::Instant::now();
                while t0.elapsed() < ACK_WAIT {
                    if ACKED.load(Ordering::SeqCst) >= n || quitting() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                quit_now(&h);
            });
        }
    }
}

/// Quits now: `RunEvent::Exit` runs [`shutdown`]. Only after the page has done its part, or when it cannot.
pub fn quit_now(app: &AppHandle) {
    if QUITTING.swap(true, Ordering::SeqCst) {
        return;
    }
    crate::single::set_exiting();
    // The shutdown holds the main thread for a few seconds (bounded waits): the window goes first, so it is never seen frozen.
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    app.exit(0);
}

/// An update is about to install (`update_apply`): from here the window's close and the tray's Quit no longer ask the page
/// (its exit is done), and the window goes, so nobody works in a page whose terminals the shutdown is about to stop.
pub fn begin_update(app: &AppHandle) {
    QUITTING.store(true, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
}

/// The installer could not even be prepared (the shutdown has not run): back to normal.
pub fn abort_update(app: &AppHandle) {
    QUITTING.store(false, Ordering::SeqCst);
    crate::show_main(app);
}

/// The page's exit listener is up (App.svelte, at mount).
#[tauri::command]
pub fn exit_listening() {
    PAGE_LISTENS.store(true, Ordering::SeqCst);
}

/// The page got exit request `serial` and is handling it (its dialog may take as long as the user wants).
#[tauri::command]
pub fn exit_ack(serial: u64) {
    ACKED.fetch_max(serial, Ordering::SeqCst);
}

/// The page is done (editors saved or discarded, state on disk): quit.
#[tauri::command]
pub fn app_quit(app: AppHandle) {
    quit_now(&app);
}

/// The page shows the window before asking (a Quit from the tray with the window hidden).
#[tauri::command]
pub fn app_show(app: AppHandle) {
    crate::show_main(&app);
}

/// The steps of [`shutdown`], in order. A trait so the order and the run-once rule are tested without Tauri.
pub trait Steps {
    fn mark_exiting(&self);
    fn seal_saves(&self);
    fn stop_services(&self);
    fn close_terminals(&self);
    fn release_instance(&self);
}

/// Runs the steps once, in order. False if they already ran (a second call, e.g. the updater's callback and then `Exit`). A
/// second caller that comes while the first is still running WAITS for it (the lock), so the process never ends half-shut.
pub fn run_once(done: &Mutex<bool>, s: &dyn Steps) -> bool {
    let mut g = done.lock().unwrap_or_else(|p| p.into_inner());
    if *g {
        return false;
    }
    *g = true;
    // A step that panics does not skip the ones after it (the lock release above all).
    let step = |f: &dyn Fn()| {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    };
    step(&|| s.mark_exiting());
    step(&|| s.seal_saves());
    step(&|| s.stop_services());
    step(&|| s.close_terminals());
    step(&|| s.release_instance());
    true
}

struct AppSteps<'a>(&'a AppHandle);

impl Steps for AppSteps<'_> {
    fn mark_exiting(&self) {
        CLOSING.store(true, Ordering::SeqCst);
        crate::single::set_exiting();
    }
    fn seal_saves(&self) {
        crate::store::seal_saves(SETTLE_SAVES);
    }
    fn stop_services(&self) {
        // Each one only if it was set up (a start that failed half-way still shuts down what exists).
        if let Some(m) = self.0.try_state::<crate::mcp::McpManager>() {
            m.shutdown(); // pending approvals denied, server stopped, claude-mcp.json no longer points to a dead port
        }
        if let Some(m) = self.0.try_state::<std::sync::Arc<crate::remote_metrics::Manager>>() {
            m.shutdown();
        }
        // Waiting login dialogs: their ssh is killed first, then the helpers are released.
        crate::sshprompt::shutdown();
        if let Some(m) = self.0.try_state::<std::sync::Arc<crate::sftp::Manager>>() {
            m.shutdown();
        }
        // SSH tunnels: all their ssh processes are killed (none is left orphaned).
        if let Some(m) = self.0.try_state::<std::sync::Arc<crate::portfwd::Manager>>() {
            m.shutdown();
        }
    }
    fn close_terminals(&self) {
        if let Some(m) = self.0.try_state::<crate::pty::PtyManager>() {
            let left = m.shutdown(PTY_WAIT);
            if left > 0 {
                eprintln!("shutdown: {left} terminal(s) had not exited after {PTY_WAIT:?}");
            }
        }
    }
    fn release_instance(&self) {
        crate::single::release();
    }
}

/// THE backend shutdown (see the module docs). Normal exit and the updater both call it; it runs once.
pub fn shutdown(app: &AppHandle) {
    run_once(&SHUT, &AppSteps(app));
}

/// Did the shutdown run? (An update whose installer could not start after it must restart, not go on: updater.rs.)
pub fn has_shut_down() -> bool {
    *SHUT.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Rec(Mutex<Vec<&'static str>>);
    /// Slow steps: a second caller must wait for them.
    struct Slow<'a>(&'a Rec, std::sync::mpsc::Sender<()>);
    impl Steps for Slow<'_> {
        fn mark_exiting(&self) {
            self.0.mark_exiting();
        }
        fn seal_saves(&self) {
            let _ = self.1.send(()); // the first caller is inside the steps now
            std::thread::sleep(std::time::Duration::from_millis(150));
            self.0.seal_saves();
        }
        fn stop_services(&self) {
            self.0.stop_services();
        }
        fn close_terminals(&self) {
            self.0.close_terminals();
        }
        fn release_instance(&self) {
            self.0.release_instance();
        }
    }
    impl Steps for Rec {
        fn mark_exiting(&self) {
            self.0.lock().unwrap().push("exiting");
        }
        fn seal_saves(&self) {
            self.0.lock().unwrap().push("saves");
        }
        fn stop_services(&self) {
            self.0.lock().unwrap().push("services");
        }
        fn close_terminals(&self) {
            self.0.lock().unwrap().push("terminals");
        }
        fn release_instance(&self) {
            self.0.lock().unwrap().push("release");
        }
    }

    #[test]
    fn shutdown_runs_every_step_once_in_order() {
        let done = Mutex::new(false);
        let r = Rec::default();
        assert!(run_once(&done, &r));
        assert!(!run_once(&done, &r), "a second call (updater callback, then Exit) does nothing");
        assert_eq!(*r.0.lock().unwrap(), ["exiting", "saves", "services", "terminals", "release"]);
    }

    #[test]
    fn a_second_caller_waits_for_the_first_to_finish() {
        let done = Mutex::new(false);
        let r = Rec::default();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|sc| {
            sc.spawn(|| assert!(run_once(&done, &Slow(&r, tx))));
            rx.recv().unwrap(); // no timing guess: the first caller is mid-sweep
            assert!(!run_once(&done, &r));
            // When the second call returns, the first one has finished every step.
            assert_eq!(r.0.lock().unwrap().len(), 5, "returned while the first was still shutting down");
        });
    }

    /// A step that panics does not skip the release of the lock.
    #[test]
    fn a_panicking_step_does_not_skip_the_rest() {
        struct Boom<'a>(&'a Rec);
        impl Steps for Boom<'_> {
            fn mark_exiting(&self) { self.0.mark_exiting(); }
            fn seal_saves(&self) { self.0.seal_saves(); }
            fn stop_services(&self) { panic!("a service failed to stop"); }
            fn close_terminals(&self) { self.0.close_terminals(); }
            fn release_instance(&self) { self.0.release_instance(); }
        }
        let r = Rec::default();
        assert!(run_once(&Mutex::new(false), &Boom(&r)));
        assert_eq!(*r.0.lock().unwrap(), ["exiting", "saves", "terminals", "release"]);
    }

    #[test]
    fn route_asks_a_listening_page_and_never_waits_for_a_missing_one() {
        assert_eq!(route(false, true, 3), Route::AskPage(3));
        assert_eq!(route(false, false, 3), Route::QuitNow, "boot screen: nothing to ask");
        assert_eq!(route(true, true, 3), Route::Nothing, "already quitting: no second request");
    }

    /// The updater's callback and RunEvent::Exit call the same shutdown; neither runs its own subset of the steps (P-25).
    #[test]
    fn exit_and_updater_share_the_one_shutdown() {
        let upd = include_str!("updater.rs");
        let main = include_str!("main.rs");
        let code = |s: &str| s.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        let (upd, main) = (code(upd), code(main));
        assert!(upd.contains("on_before_exit(move || crate::lifecycle::shutdown(&handle))"), "updater");
        // A failed installer start after the shutdown restarts; it never returns to a page whose terminals are gone.
        let apply = &upd[upd.find("pub async fn update_apply").unwrap()..];
        let failed = &apply[apply.find("if let Err(e) = update.install(bytes)").unwrap()..apply.find("return Err(classify(&e));").unwrap()];
        assert!(failed.contains("if crate::lifecycle::has_shut_down() {") && failed.contains("app.restart();"), "{failed}");
        assert!(main.contains("lifecycle::shutdown(app)"), "RunEvent::Exit");
        for s in [&upd, &main] {
            for direct in ["m.shutdown()", "sshprompt::shutdown()", "seal_saves(", "set_exiting()", "single::release()"] {
                assert!(!s.contains(direct), "a direct `{direct}` outside lifecycle.rs");
            }
        }
        // Tray Quit and the window's close go through request_exit, never straight to exit.
        assert!(!main.contains("\"quit\" => app.exit(0)"));
        assert!(main.contains("\"quit\" => lifecycle::request_exit(app, \"tray\")"));
        assert!(main.contains("lifecycle::request_exit(&app, \"window\")") || main.contains("lifecycle::request_exit(window.app_handle(), \"window\")"));
    }
}
