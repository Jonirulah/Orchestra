//! Installed fonts (DirectWrite), for the terminal font list in Settings.
//!
//! WebView2 only sees the fonts that existed when its process started: a font installed while Orchestra is open
//! cannot be used until Orchestra is fully closed (Quit in the tray) and opened again. So the names are recorded at startup
//! and the ones that show up later are flagged as `new_since_start`.

use std::collections::HashSet;
use std::sync::OnceLock;

use serde::Serialize;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FontFamily {
    pub name: String,
    /// Installed after Orchestra started: the WebView does not see it yet.
    pub new_since_start: bool,
}

static AT_START: OnceLock<HashSet<String>> = OnceLock::new();

/// At startup, on a separate thread: the names the system sees now are the ones the WebView will see.
pub fn snapshot_at_start() {
    std::thread::spawn(|| {
        let names = families(false).into_iter().map(|n| n.to_lowercase()).collect();
        let _ = AT_START.set(names);
    });
}

/// All families installed right now, sorted alphabetically and without duplicates. Whether it is monospaced is measured
/// by the page (DirectWrite's `IsMonospacedFont` is wrong: it says no to Asterisk Mono and yes to JetBrainsMono Nerd Font Propo).
pub fn list() -> Vec<FontFamily> {
    mark(families(true), AT_START.get())
}

fn mark(found: Vec<String>, at_start: Option<&HashSet<String>>) -> Vec<FontFamily> {
    let mut out: Vec<FontFamily> = found
        .into_iter()
        .filter(|n| !n.is_empty() && !n.starts_with('@')) // "@Font" names are the vertical-text ones
        .map(|name| {
            let new_since_start = at_start.is_some_and(|s| !s.contains(&name.to_lowercase()));
            FontFamily { name, new_since_start }
        })
        .collect();
    out.sort_by_key(|f| f.name.to_lowercase());
    out.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    out
}

#[cfg(windows)]
fn families(check_updates: bool) -> Vec<String> {
    use windows::Win32::Graphics::DirectWrite::*;
    let mut out = Vec::new();
    unsafe {
        let Ok(factory) = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) else { return out };
        let mut coll: Option<IDWriteFontCollection> = None;
        // check_updates: without it, the system returns the list this process cached (the one from startup).
        if factory.GetSystemFontCollection(&mut coll, check_updates).is_err() {
            return out;
        }
        let Some(coll) = coll else { return out };
        for i in 0..coll.GetFontFamilyCount() {
            let Ok(fam) = coll.GetFontFamily(i) else { continue };
            let Some(name) = fam.GetFamilyNames().ok().and_then(|n| english_name(&n)) else { continue };
            out.push(name);
        }
    }
    out
}

/// The English name (the one CSS understands) or, if there is none, the first one.
#[cfg(windows)]
unsafe fn english_name(names: &windows::Win32::Graphics::DirectWrite::IDWriteLocalizedStrings) -> Option<String> {
    unsafe {
        if names.GetCount() == 0 {
            return None;
        }
        let mut idx = 0u32;
        let mut exists = windows_core::BOOL(0);
        let _ = names.FindLocaleName(windows::core::w!("en-us"), &mut idx, &mut exists);
        if !exists.as_bool() {
            idx = 0;
        }
        let len = names.GetStringLength(idx).ok()? as usize;
        let mut buf = vec![0u16; len + 1];
        names.GetString(idx, &mut buf).ok()?;
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

#[cfg(not(windows))]
fn families(_check_updates: bool) -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_fonts_installed_after_start_sorts_and_dedups() {
        let start: HashSet<String> = ["consolas", "cascadia code"].iter().map(|s| s.to_string()).collect();
        let got = mark(
            ["Consolas", "Asterisk Mono", "@MS Gothic", "cascadia code", "Cascadia Code", ""].iter().map(|s| s.to_string()).collect(),
            Some(&start),
        );
        let names: Vec<_> = got.iter().map(|f| (f.name.as_str(), f.new_since_start)).collect();
        assert_eq!(names, vec![("Asterisk Mono", true), ("cascadia code", false), ("Consolas", false)]);
    }

    #[test]
    fn without_snapshot_nothing_is_new() {
        let got = mark(vec!["Hack".into()], None);
        assert!(!got[0].new_since_start);
    }

    /// To check by hand what DirectWrite sees: `cargo test --bin orchestra print_installed_fonts -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_installed_fonts() {
        for f in list() {
            println!("{}{}", f.name, if f.new_since_start { "  [new]" } else { "" });
        }
    }

    /// Consolas and Arial are always present on Windows.
    #[cfg(windows)]
    #[test]
    fn real_system_fonts() {
        let all = list();
        for n in ["Consolas", "Arial"] {
            assert!(all.iter().any(|f| f.name.eq_ignore_ascii_case(n)), "missing {n}");
        }
    }
}
