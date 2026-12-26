//! Keeps WebView2's compositor from slowing down over the hours.
//!
//! **The engine bug** (measured on WebView2 159.0.4402.78, a window open for 43 h on a 279 Hz monitor). For its smoothness metrics
//! the compositor keeps a queue of frames waiting for their result (`cc::FrameSorter`, 300 at most) and one tracker per
//! animation. Once the head of that queue is lost, the queue never empties again: the trackers of finished animations wait for
//! it forever, about 26 more per second with one busy Claude pane, and every frame walks all of them. That window had 560,000:
//! its compositor thread took 100 % of a core and everything on screen lagged, while the page's own thread was at 6 %.
//!
//! **What clears it.** Hiding the webview resets that queue (`LayerTreeHostImpl::SetVisible(false)`), which ends the waiting
//! trackers. Hiding and showing it in the same call is enough. With the queue stuck on purpose in a test host: 300 frames and 61
//! trackers before, 1 and 0 after, with a 12 ms gap between two frames. The page sees `visibilitychange` twice, which only
//! refreshes its readings. Neither the page nor Rust can ask whether the queue is stuck, so it is done every [`EVERY`].

use std::time::Duration;

/// Time between resets. At 26 trackers per second the list stays under 16,000, about 3 % of a frame at 279 Hz.
const EVERY: Duration = Duration::from_secs(10 * 60);
/// How often to look whether a reset is due.
const LOOK: Duration = Duration::from_secs(5);
/// It waits for a pause this long in the keyboard and mouse…
const QUIET_SECS: u64 = 3;
/// …but no longer than this past its time.
const PATIENCE: Duration = Duration::from_secs(5 * 60);

/// Time between resets; `ORCHESTRA_COMPOSITOR_RESET_SEC` (at least 10) shortens it for tests.
fn every(var: Option<&str>) -> Duration {
    var.and_then(|v| v.trim().parse::<u64>().ok()).map_or(EVERY, |s| Duration::from_secs(s.max(10)))
}

/// Reset now? `in_front`: Orchestra is the window being used (typing in another program is no reason to wait). `waited`: how
/// long it has been due with the window on screen (time hidden or minimised does not count, so coming back to the window never
/// resets it under the user's hands).
fn go(waited: Duration, in_front: bool, idle_secs: u64) -> bool {
    !in_front || idle_secs >= QUIET_SECS || waited >= PATIENCE
}

/// The last show failed: the page is still hidden and is shown again at the next look.
#[cfg(windows)]
static HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// A reset was done since the thread last looked.
static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Starts the periodic reset (main.rs, at setup). The thread decides when; the page has the last word (`compositor-reset-due`,
/// compositorreset.ts), because only it knows of a field being edited or an open menu. If it declines, it is asked again.
#[cfg(windows)]
pub fn start(app: &tauri::AppHandle) {
    use std::sync::atomic::Ordering;
    use tauri::{Emitter, Manager};
    let app = app.clone();
    let _ = std::thread::Builder::new().name("compositor-reset".into()).spawn(move || {
        let every = every(std::env::var("ORCHESTRA_COMPOSITOR_RESET_SEC").ok().as_deref());
        let mut last = std::time::Instant::now();
        let mut waited = Duration::ZERO;
        loop {
            std::thread::sleep(LOOK);
            if crate::lifecycle::quitting() {
                continue; // not `return`: an update that could not start goes back to normal
            }
            let Some(w) = app.get_webview_window("main") else { continue };
            if HIDDEN.load(Ordering::SeqCst) {
                show_again(&w);
            }
            if DONE.swap(false, Ordering::SeqCst) {
                last = std::time::Instant::now();
                waited = Duration::ZERO;
            }
            if last.elapsed() < every || !w.is_visible().unwrap_or(false) || w.is_minimized().unwrap_or(true) {
                continue;
            }
            if go(waited, in_front(&w), crate::idle::system_idle_seconds()) {
                let _ = app.emit("compositor-reset-due", ());
            }
            waited += LOOK;
        }
    });
}

/// Is Orchestra's window the one in front?
#[cfg(windows)]
fn in_front(w: &tauri::WebviewWindow) -> bool {
    let front = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    w.hwnd().is_ok_and(|h| h.0 as isize == front.0 as isize)
}

#[cfg(not(windows))]
pub fn start(_app: &tauri::AppHandle) {}

/// The page agrees: reset now.
#[tauri::command]
pub fn compositor_reset(app: tauri::AppHandle) {
    use tauri::Manager;
    if crate::lifecycle::quitting() {
        return;
    }
    if let Some(w) = app.get_webview_window("main") {
        reset(&w);
    }
}

/// Hides and shows the webview in one go. The keyboard focus goes back to the page if the window is the one in front.
#[cfg(windows)]
fn reset(w: &tauri::WebviewWindow) {
    use std::sync::atomic::Ordering;
    let front = in_front(w);
    let _ = w.with_webview(move |wv| unsafe {
        use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC;
        let c = wv.controller();
        if c.SetIsVisible(false).is_err() {
            return;
        }
        if let Err(e) = c.SetIsVisible(true) {
            eprintln!("compositor reset: the webview could not be shown again: {e}");
            HIDDEN.store(true, Ordering::SeqCst);
        }
        DONE.store(true, Ordering::SeqCst);
        if front {
            let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    });
}

#[cfg(not(windows))]
fn reset(_w: &tauri::WebviewWindow) {}

#[cfg(windows)]
fn show_again(w: &tauri::WebviewWindow) {
    let _ = w.with_webview(|wv| unsafe {
        if wv.controller().SetIsVisible(true).is_ok() {
            HIDDEN.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_a_pause_but_not_for_ever() {
        assert!(!go(Duration::ZERO, true, 0), "the user is typing (also right after coming back to the window)");
        assert!(go(Duration::ZERO, true, QUIET_SECS));
        assert!(!go(PATIENCE - LOOK, true, 0));
        assert!(go(PATIENCE, true, 0));
        assert!(go(Duration::ZERO, false, 0), "typing in another program");
    }

    #[test]
    fn the_test_interval_has_a_floor_and_ignores_garbage() {
        assert_eq!(every(None), EVERY);
        assert_eq!(every(Some("nope")), EVERY);
        assert_eq!(every(Some("1")), Duration::from_secs(10));
        assert_eq!(every(Some("30")), Duration::from_secs(30));
    }
}
