//! Window transparency (Settings → General → Opacity / Effect), like in Windows Terminal.
//!
//! By default the window is opaque and nothing is touched: the window is created WITHOUT `transparent` in
//! tauri.conf.json. When glass is requested (opacity < 100 %) we do live what tao does with
//! `transparent: true` when creating the window:
//!   1. DWM "blur behind" with an empty region: the window becomes composited with per-pixel alpha
//!      (whatever the page paints with alpha shows the desktop through).
//!   2. WebView2 default background set to (0,0,0,0): whatever the page does not paint stays transparent.
//!   3. Optional: system backdrop (Acrylic or Mica) with window-vibrancy. Mica only exists on
//!      Windows 11: if it fails Acrylic is tried and, if that fails too, no effect is left.
//! Going back to opaque undoes everything and the background returns to the tauri.conf.json color.
//! The opacity itself is set by the page (CSS variables in store.applyAppearance): only the glass lives here.

/// Effect requested by the UI (the value of the `windowEffect` setting).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    None,
    Acrylic,
    Mica,
}

impl Effect {
    pub fn parse(s: &str) -> Effect {
        match s {
            "acrylic" => Effect::Acrylic,
            "mica" => Effect::Mica,
            _ => Effect::None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Effect::None => "none",
            Effect::Acrylic => "acrylic",
            Effect::Mica => "mica",
        }
    }
}

/// What is tried, in order, for a requested effect (the first one that works stays).
pub fn fallback_chain(e: Effect) -> &'static [Effect] {
    match e {
        Effect::Mica => &[Effect::Mica, Effect::Acrylic],
        Effect::Acrylic => &[Effect::Acrylic],
        Effect::None => &[],
    }
}

/// Background of the opaque window (the `backgroundColor` of tauri.conf.json).
#[cfg(windows)]
const OPAQUE_BG: tauri::window::Color = tauri::window::Color(0x0d, 0x0f, 0x12, 255);

/// Sets or removes the glass. Returns the effect left in place ("none" | "acrylic" | "mica").
#[tauri::command]
pub fn set_window_glass(window: tauri::WebviewWindow, glass: bool, effect: String) -> Result<String, String> {
    #[cfg(windows)]
    {
        apply(&window, glass, Effect::parse(&effect)).map(|e| e.as_str().to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = (window, glass, effect);
        Ok("none".into())
    }
}

#[cfg(windows)]
fn apply(window: &tauri::WebviewWindow, glass: bool, effect: Effect) -> Result<Effect, String> {
    use window_vibrancy::{apply_acrylic, apply_mica, clear_acrylic, clear_mica};

    let hwnd = window.hwnd().map_err(|e| e.to_string())?;
    let hwnd = windows::Win32::Foundation::HWND(hwnd.0 as _);
    // Always remove the previous effect (on Windows 11 22H2+ both are the same DWM attribute).
    let _ = clear_mica(window);
    let _ = clear_acrylic(window);
    if !glass {
        blur_behind(hwnd, false);
        window.set_background_color(Some(OPAQUE_BG)).map_err(|e| e.to_string())?;
        return Ok(Effect::None);
    }
    // Alpha 0: the WebView2 layer becomes transparent; the window layer ignores alpha and paints black,
    // which DWM treats as transparent with "blur behind".
    window
        .set_background_color(Some(tauri::window::Color(0, 0, 0, 0)))
        .map_err(|e| e.to_string())?;
    blur_behind(hwnd, true);
    for &e in fallback_chain(effect) {
        let ok = match e {
            Effect::Mica => apply_mica(window, Some(true)).is_ok(),
            // The color only matters on Windows 10 (on 11 the system backdrop ignores it): a soft tint of the background.
            Effect::Acrylic => apply_acrylic(window, Some((13, 15, 18, 40))).is_ok(),
            Effect::None => true,
        };
        if ok {
            return Ok(e);
        }
    }
    Ok(Effect::None)
}

/// DwmEnableBlurBehindWindow with an empty region: enables (or removes) per-pixel alpha composition without blur.
#[cfg(windows)]
fn blur_behind(hwnd: windows::Win32::Foundation::HWND, on: bool) {
    use windows::Win32::Graphics::Dwm::{DwmEnableBlurBehindWindow, DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND};
    use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject};
    unsafe {
        let region = if on { CreateRectRgn(0, 0, -1, -1) } else { Default::default() };
        let bb = DWM_BLURBEHIND {
            dwFlags: if on { DWM_BB_ENABLE | DWM_BB_BLURREGION } else { DWM_BB_ENABLE },
            fEnable: on.into(),
            hRgnBlur: region,
            fTransitionOnMaximized: false.into(),
        };
        let _ = DwmEnableBlurBehindWindow(hwnd, &bb);
        if on {
            let _ = DeleteObject(region.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_round_trip() {
        for e in [Effect::None, Effect::Acrylic, Effect::Mica] {
            assert_eq!(Effect::parse(e.as_str()), e);
        }
        assert_eq!(Effect::parse("blur"), Effect::None);
        assert_eq!(Effect::parse(""), Effect::None);
    }

    #[test]
    fn mica_falls_back_to_acrylic() {
        assert_eq!(fallback_chain(Effect::Mica), &[Effect::Mica, Effect::Acrylic]);
        assert_eq!(fallback_chain(Effect::Acrylic), &[Effect::Acrylic]);
        assert!(fallback_chain(Effect::None).is_empty());
    }
}
