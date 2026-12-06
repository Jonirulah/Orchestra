//! User inactivity on the system (no mouse or keyboard), for auto-compact.
//! Windows: `GetLastInputInfo` (user32) + `GetTickCount` (kernel32), declared by hand: no new crates.

/// Milliseconds between two `GetTickCount` marks (u32, wraps to 0 every ~49.7 days).
pub fn tick_delta_ms(now: u32, last: u32) -> u32 {
    now.wrapping_sub(last)
}

#[cfg(windows)]
mod sys {
    #[repr(C)]
    pub struct LastInputInfo {
        pub cb_size: u32,
        pub dw_time: u32,
    }
    #[link(name = "user32")]
    extern "system" {
        pub fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetTickCount() -> u32;
    }
}

/// Seconds since the user's last input. If the API fails it returns 0 ("active"): that is the safe side,
/// because auto-compact only acts when the user has been away for a while.
#[cfg(windows)]
pub fn idle_seconds() -> u64 {
    let mut info = sys::LastInputInfo {
        cb_size: std::mem::size_of::<sys::LastInputInfo>() as u32,
        dw_time: 0,
    };
    // SAFETY: `info` is a valid LASTINPUTINFO with cbSize filled in; neither call keeps the pointer.
    unsafe {
        if sys::GetLastInputInfo(&mut info) == 0 {
            return 0;
        }
        u64::from(tick_delta_ms(sys::GetTickCount(), info.dw_time)) / 1000
    }
}

#[cfg(not(windows))]
pub fn idle_seconds() -> u64 {
    0
}

#[tauri::command]
pub fn system_idle_seconds() -> u64 {
    idle_seconds()
}

/// Development only: `ORCHESTRA_DEV_AUTOCOMPACT=ctxK=1,afterSec=30,idleSec=0` bypasses the Settings limits
/// to test auto-compact for real without waiting 50 min (see docs/ARCHITECTURE.md, "Auto-compact").
const DEV_VAR: &str = "ORCHESTRA_DEV_AUTOCOMPACT";

fn dev_value(v: Option<std::ffi::OsString>) -> Option<String> {
    v.map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.trim().is_empty())
}

#[tauri::command]
pub fn dev_autocompact_override() -> Option<String> {
    dev_value(std::env::var_os(DEV_VAR))
}

/// With the dev variable set, appends a line to `autocompact-dev.log` in the data folder
/// (decisions and `/compact` writes). Without the variable it does nothing.
#[tauri::command]
pub fn dev_autocompact_log(app: tauri::AppHandle, line: String) -> Result<(), String> {
    if dev_value(std::env::var_os(DEV_VAR)).is_none() {
        return Ok(());
    }
    use std::io::Write;
    let dir = crate::store::base_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("autocompact-dev.log"))
        .map_err(|e| e.to_string())?;
    let line: String = line.chars().filter(|c| !c.is_control()).take(500).collect();
    writeln!(f, "{line}").map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_override_empty_is_none() {
        assert_eq!(dev_value(None), None);
        assert_eq!(dev_value(Some("  ".into())), None);
        assert_eq!(dev_value(Some("ctxK=1".into())).as_deref(), Some("ctxK=1"));
    }

    #[test]
    fn tick_delta_plain() {
        assert_eq!(tick_delta_ms(10_000, 4_000), 6_000);
        assert_eq!(tick_delta_ms(5, 5), 0);
    }

    #[test]
    fn tick_delta_wraps_around() {
        // GetTickCount wrapped around: now is small and last is close to u32::MAX.
        assert_eq!(tick_delta_ms(1_000, u32::MAX - 999), 2_000);
        assert_eq!(tick_delta_ms(0, u32::MAX), 1);
    }

    /// Real reading: `cargo test real_idle -- --ignored --nocapture` (with the user active it should give a small value).
    #[test]
    #[ignore]
    fn real_idle_seconds_prints() {
        let v = idle_seconds();
        println!("IDLE_SECONDS={v}");
        #[cfg(windows)]
        {
            let mut info = sys::LastInputInfo { cb_size: std::mem::size_of::<sys::LastInputInfo>() as u32, dw_time: 0 };
            // SAFETY: same as in idle_seconds.
            let (ok, tick) = unsafe { (sys::GetLastInputInfo(&mut info), sys::GetTickCount()) };
            println!("API_OK={ok} last_input_tick={} now_tick={tick} idle_ms={}", info.dw_time, tick_delta_ms(tick, info.dw_time));
        }
        assert!(v < 86_400 * 30);
    }
}
