//! Theme chosen in Claude Code without going through /theme: Orchestra puts `"theme": "custom:orchestra-terminal"` in the
//! `settings.json` of each account ("Use the terminal theme in Claude" setting).
//!
//! Claude Code 2.1.322 reads the theme with `resolveSetting("theme", "dark")` (the user settings: `<CLAUDE_CONFIG_DIR>/
//! settings.json`) and accepts the built-in ones (`auto`, `dark`, `light`, `*-daltonized`, `*-ansi`) or `custom:<slug>`, loaded from
//! `<CLAUDE_CONFIG_DIR>/themes/<slug>.json`. It reads it when the session starts (initial `useState`): an open session does not change
//! theme until it is restarted; the contents of the theme files are hot-reloaded, though.
//!
//! Rules:
//! - ONLY the value of the `theme` key is edited in the text (no re-serializing): the rest of the JSON stays byte-for-byte identical, and
//!   that is checked by parsing before writing. Atomic write (temp file + rename).
//! - Only a built-in Claude theme or a `custom:orchestra-*` one is changed; a custom theme picked by hand is left alone.
//! - The previous value is saved in `<account>/.orchestra-theme.json` to restore it when the option is turned off. If the user changes
//!   the theme later (with /theme), Orchestra respects it: it neither sets it again nor restores it.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

const BACKUP: &str = ".orchestra-theme.json";
const MAX_SETTINGS: u64 = 4 * 1024 * 1024;

/// Built-in themes of Claude Code 2.1.322 (`M4e` in its binary).
const BUILTIN: [&str; 7] = ["auto", "dark", "light", "light-daltonized", "dark-daltonized", "light-ansi", "dark-ansi"];

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Backup {
    /// Value `theme` had before (None = there was no key).
    previous: Option<String>,
    /// Value set by Orchestra.
    applied: String,
    /// The user changed the theme by hand later: Orchestra no longer touches it.
    #[serde(default)]
    released: bool,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceResult {
    pub dir: String,
    pub ok: bool,
    /// `set` (set now), `kept` (already there), `manual` (theme picked by hand: left alone), `restored`, `none`.
    pub action: String,
    pub error: Option<String>,
}

fn overwritable(v: Option<&str>) -> bool {
    match v {
        None => true,
        Some(v) => BUILTIN.contains(&v) || v.starts_with("custom:orchestra-"),
    }
}

fn valid_target(t: &str) -> bool {
    t.strip_prefix("custom:orchestra-")
        .is_some_and(|s| !s.is_empty() && s.len() <= 90 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
}

// ---------- editing the JSON text ----------

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | b'\r') {
        i += 1;
    }
    i
}

/// End (exclusive) of the JSON string starting at `i` (a quote).
fn skip_string(b: &[u8], mut i: usize) -> Option<usize> {
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// End (exclusive) of the JSON value starting at `i`.
fn skip_value(b: &[u8], i: usize) -> Option<usize> {
    match *b.get(i)? {
        b'"' => skip_string(b, i),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut j = i;
            while j < b.len() {
                match b[j] {
                    b'"' => {
                        j = skip_string(b, j)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(j + 1);
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            None
        }
        _ => {
            let mut j = i;
            while j < b.len() && !matches!(b[j], b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r') {
                j += 1;
            }
            (j > i).then_some(j)
        }
    }
}

/// Keys of the root object: (key start, value start, value end, name). `brace` = position of `{`.
struct Member {
    key_start: usize,
    val_start: usize,
    val_end: usize,
    name: String,
}

fn members(text: &str) -> Option<(usize, Vec<Member>)> {
    let b = text.as_bytes();
    let brace = skip_ws(b, 0);
    if b.get(brace) != Some(&b'{') {
        return None;
    }
    let mut out = Vec::new();
    let mut i = skip_ws(b, brace + 1);
    if b.get(i) == Some(&b'}') {
        return Some((brace, out));
    }
    loop {
        if b.get(i) != Some(&b'"') {
            return None;
        }
        let key_end = skip_string(b, i)?;
        let name: String = serde_json::from_str(&text[i..key_end]).ok()?;
        let colon = skip_ws(b, key_end);
        if b.get(colon) != Some(&b':') {
            return None;
        }
        let val_start = skip_ws(b, colon + 1);
        let val_end = skip_value(b, val_start)?;
        out.push(Member { key_start: i, val_start, val_end, name });
        let next = skip_ws(b, val_end);
        match b.get(next) {
            Some(b',') => i = skip_ws(b, next + 1),
            Some(b'}') => return Some((brace, out)),
            _ => return None,
        }
    }
}

/// Text with `theme` = `value` (Some) or without the key (None). Only that slice of the text changes.
fn edit_theme(text: &str, value: Option<&str>) -> Result<String, String> {
    let bad = || "settings.json is not a valid JSON object".to_string();
    let (brace, ms) = members(text).ok_or_else(bad)?;
    let found = ms.iter().rposition(|m| m.name == "theme");
    let lit = value.map(|v| serde_json::to_string(v).unwrap());
    Ok(match (found, lit) {
        (Some(k), Some(lit)) => format!("{}{}{}", &text[..ms[k].val_start], lit, &text[ms[k].val_end..]),
        (None, Some(lit)) => match ms.first() {
            // Before the first key, with the same indentation.
            Some(first) => {
                let ws = &text[brace + 1..first.key_start];
                format!("{}\"theme\": {},{}{}", &text[..first.key_start], lit, ws, &text[first.key_start..])
            }
            None => {
                let close = text[brace..].find('}').map(|p| brace + p).ok_or_else(bad)?;
                format!("{}{{\n  \"theme\": {}\n}}{}", &text[..brace], lit, &text[close + 1..])
            }
        },
        (Some(k), None) => {
            let m = &ms[k];
            if k + 1 < ms.len() {
                // Up to the next key (takes its comma and the line break).
                format!("{}{}", &text[..m.key_start], &text[ms[k + 1].key_start..])
            } else if k > 0 {
                // Last one: from the end of the previous value (takes the comma before it).
                format!("{}{}", &text[..ms[k - 1].val_end], &text[m.val_end..])
            } else {
                // Only key.
                let close = skip_ws(text.as_bytes(), m.val_end);
                format!("{}{}{}", &text[..brace + 1], if text[brace..].contains('\n') { "\n" } else { "" }, &text[close..])
            }
        }
        (None, None) => text.to_string(),
    })
}

fn parse(text: &str) -> Option<serde_json::Map<String, Value>> {
    match serde_json::from_str::<Value>(text).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Edits the text and checks that the only thing that changes when parsed is the `theme` key.
fn checked_edit(text: &str, value: Option<&str>) -> Result<String, String> {
    let before = parse(text).ok_or("settings.json is not a valid JSON object")?;
    let out = edit_theme(text, value)?;
    let after = parse(&out).ok_or("the settings.json edit is not valid JSON")?;
    let mut expect = before;
    match value {
        Some(v) => {
            expect.insert("theme".into(), Value::String(v.into()));
        }
        None => {
            expect.remove("theme");
        }
    }
    if after != expect {
        return Err("the settings.json edit would change other keys".into());
    }
    Ok(out)
}

// ---------- files ----------

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("settings.json");
    let tmp = path.with_file_name(format!(".{name}.orchestra.tmp"));
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Reads settings.json: (text without BOM, BOM, current value of `theme`). No file = `{}`.
fn read_settings(path: &Path) -> Result<(String, &'static str, Option<String>), String> {
    let raw = match std::fs::metadata(path) {
        Ok(m) if m.len() > MAX_SETTINGS => return Err("settings.json too large".into()),
        Ok(_) => std::fs::read_to_string(path).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "{}\n".to_string(),
        Err(e) => return Err(e.to_string()),
    };
    let (bom, text) = match raw.strip_prefix('\u{feff}') {
        Some(t) => ("\u{feff}", t.to_string()),
        None => ("", raw),
    };
    let map = parse(&text).ok_or("settings.json is not a valid JSON object")?;
    let cur = match map.get("theme") {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => Some(String::new()), // odd value: counts as picked by hand
    };
    Ok((text, bom, cur))
}

fn read_backup(dir: &Path) -> Option<Backup> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(BACKUP)).ok()?).ok()
}

fn write_backup(dir: &Path, b: &Backup) -> Result<(), String> {
    write_atomic(&dir.join(BACKUP), &serde_json::to_string_pretty(b).unwrap())
}

/// Sets `target` as the account's theme if appropriate. Returns the action (`set`, `kept`, `manual`).
pub fn apply(dir: &Path, target: &str) -> Result<&'static str, String> {
    let path = dir.join("settings.json");
    let (text, bom, cur) = read_settings(&path)?;
    match read_backup(dir) {
        Some(b) if b.released => return Ok("manual"),
        Some(mut b) => {
            if cur.as_deref() == Some(b.applied.as_str()) {
                if b.applied == target {
                    return Ok("kept");
                }
                // Another Orchestra theme (the target changed): it is changed and the original previous value is kept.
                write_atomic(&path, &format!("{bom}{}", checked_edit(&text, Some(target))?))?;
                b.applied = target.into();
                write_backup(dir, &b)?;
                return Ok("set");
            }
            // The user changed it after Orchestra: from now on it is theirs.
            b.released = true;
            write_backup(dir, &b)?;
            return Ok("manual");
        }
        None => {}
    }
    if cur.as_deref() == Some(target) {
        return Ok("kept");
    }
    if !overwritable(cur.as_deref()) {
        return Ok("manual");
    }
    // The previous value is backed up first: if that fails, settings.json is not touched.
    write_backup(dir, &Backup { previous: cur, applied: target.into(), released: false })?;
    if let Err(e) = write_atomic(&path, &format!("{bom}{}", checked_edit(&text, Some(target))?)) {
        let _ = std::fs::remove_file(dir.join(BACKUP));
        return Err(e);
    }
    Ok("set")
}

/// Restores the previous theme if the current one is still the one Orchestra set. Returns `restored` or `none`.
pub fn restore(dir: &Path) -> Result<&'static str, String> {
    let Some(b) = read_backup(dir) else { return Ok("none") };
    let path = dir.join("settings.json");
    let mut action = "none";
    if !b.released {
        let (text, bom, cur) = read_settings(&path)?;
        if cur.as_deref() == Some(b.applied.as_str()) {
            write_atomic(&path, &format!("{bom}{}", checked_edit(&text, b.previous.as_deref())?))?;
            action = "restored";
        }
    }
    std::fs::remove_file(dir.join(BACKUP)).map_err(|e| e.to_string())?;
    Ok(action)
}

/// `on` = set `target` in each account; `!on` = restore the previous theme. Only Claude account folders.
pub fn set_all(dirs: Vec<String>, on: bool, target: String) -> Result<Vec<ChoiceResult>, String> {
    if on && !valid_target(&target) {
        return Err(format!("invalid theme: {target}"));
    }
    Ok(dirs
        .into_iter()
        .take(50)
        .map(|d| {
            let p = Path::new(&d);
            let r = if !crate::claude_themes::valid_dir(p) {
                Err("not a Claude account folder".to_string())
            } else if on {
                apply(p, &target)
            } else {
                restore(p)
            };
            match r {
                Ok(a) => ChoiceResult { dir: d, ok: true, action: a.into(), error: None },
                Err(e) => ChoiceResult { dir: d, ok: false, action: "none".into(), error: Some(e) },
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "custom:orchestra-terminal";

    fn tmp_account(tag: &str) -> std::path::PathBuf {
        let base = std::env::temp_dir().join(format!("orch-tc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let acc = base.join(".claude-test");
        std::fs::create_dir_all(&acc).unwrap();
        acc
    }
    fn settings(acc: &Path) -> String {
        std::fs::read_to_string(acc.join("settings.json")).unwrap()
    }
    const USER: &str = "{\n  \"permissions\": {\n    \"allow\": [\"Bash(git:*)\"]\n  },\n  \"model\": \"opus\",\n  \"theme\": \"dark\",\n  \"tui\": \"fullscreen\",\n  \"hooks\": {\"Stop\": [{\"x\": \"a \\\"theme\\\": b\"}]}\n}\n";

    #[test]
    fn edits_only_the_theme_value_and_keeps_everything_else_byte_for_byte() {
        let out = checked_edit(USER, Some(T)).unwrap();
        assert_eq!(out, USER.replace("\"theme\": \"dark\"", "\"theme\": \"custom:orchestra-terminal\""));
        // No key: it is added before the first one with the same indentation.
        let no_key = "{\n  \"model\": \"opus\"\n}";
        assert_eq!(checked_edit(no_key, Some(T)).unwrap(), "{\n  \"theme\": \"custom:orchestra-terminal\",\n  \"model\": \"opus\"\n}");
        assert_eq!(checked_edit("{}", Some(T)).unwrap(), "{\n  \"theme\": \"custom:orchestra-terminal\"\n}");
        // Removing the key: in the middle, at the end and alone.
        assert_eq!(checked_edit(USER, None).unwrap(), USER.replace("  \"theme\": \"dark\",\n", ""));
        assert_eq!(checked_edit("{\n  \"a\": 1,\n  \"theme\": \"dark\"\n}", None).unwrap(), "{\n  \"a\": 1\n}");
        assert_eq!(checked_edit("{\n  \"theme\": \"dark\"\n}\n", None).unwrap(), "{\n}\n");
        assert_eq!(checked_edit("{\"theme\":\"dark\"}", None).unwrap(), "{}");
        // A "theme" key inside another object or inside a string does not count.
        let nested = "{\"hooks\": {\"theme\": \"x\"}, \"s\": \"\\\"theme\\\": 1\"}";
        assert_eq!(checked_edit(nested, Some(T)).unwrap(), format!("{{\"theme\": \"{T}\",\"hooks\": {{\"theme\": \"x\"}}, \"s\": \"\\\"theme\\\": 1\"}}"));
        assert!(checked_edit("[1]", Some(T)).is_err());
        assert!(checked_edit("{\"a\": }", Some(T)).is_err());
    }

    #[test]
    fn sets_the_theme_keeps_other_keys_and_restores_the_previous_value() {
        let acc = tmp_account("set");
        std::fs::write(acc.join("settings.json"), USER).unwrap();
        assert_eq!(apply(&acc, T).unwrap(), "set");
        assert_eq!(settings(&acc), USER.replace("\"dark\"", "\"custom:orchestra-terminal\""));
        assert_eq!(apply(&acc, T).unwrap(), "kept");
        assert_eq!(restore(&acc).unwrap(), "restored");
        assert_eq!(settings(&acc), USER, "vuelve byte a byte");
        assert!(!acc.join(BACKUP).exists());
        assert_eq!(restore(&acc).unwrap(), "none");
        let _ = std::fs::remove_dir_all(acc.parent().unwrap());
    }

    #[test]
    fn missing_key_or_file_is_restored_by_removing_the_key() {
        let acc = tmp_account("miss");
        assert_eq!(apply(&acc, T).unwrap(), "set");
        assert_eq!(parse(&settings(&acc)).unwrap()["theme"], T);
        assert_eq!(restore(&acc).unwrap(), "restored");
        assert!(parse(&settings(&acc)).unwrap().get("theme").is_none());
        std::fs::write(acc.join("settings.json"), "\u{feff}{\n  \"model\": \"opus\"\n}\n").unwrap();
        assert_eq!(apply(&acc, T).unwrap(), "set");
        assert!(settings(&acc).starts_with("\u{feff}{\n  \"theme\""), "keeps the BOM");
        assert_eq!(restore(&acc).unwrap(), "restored");
        assert_eq!(settings(&acc), "\u{feff}{\n  \"model\": \"opus\"\n}\n");
        let _ = std::fs::remove_dir_all(acc.parent().unwrap());
    }

    #[test]
    fn never_overwrites_a_theme_chosen_by_hand() {
        let acc = tmp_account("hand");
        // The user's own theme: left alone.
        let own = "{\"theme\": \"custom:my-theme\"}";
        std::fs::write(acc.join("settings.json"), own).unwrap();
        assert_eq!(apply(&acc, T).unwrap(), "manual");
        assert_eq!(settings(&acc), own);
        assert!(!acc.join(BACKUP).exists());
        assert_eq!(restore(&acc).unwrap(), "none");
        // Built-in and Orchestra themes are changed.
        for v in ["light-daltonized", "dark-ansi", "auto", "custom:orchestra-dracula"] {
            std::fs::write(acc.join("settings.json"), format!("{{\"theme\": \"{v}\"}}")).unwrap();
            assert_eq!(apply(&acc, T).unwrap(), "set", "{v}");
            assert_eq!(restore(&acc).unwrap(), "restored");
            assert_eq!(settings(&acc), format!("{{\"theme\": \"{v}\"}}"));
        }
        // The user changes it with /theme after Orchestra: it is neither set again nor "restored" on top.
        std::fs::write(acc.join("settings.json"), "{\"theme\": \"dark\"}").unwrap();
        assert_eq!(apply(&acc, T).unwrap(), "set");
        std::fs::write(acc.join("settings.json"), "{\"theme\": \"light\"}").unwrap();
        assert_eq!(apply(&acc, T).unwrap(), "manual");
        assert_eq!(apply(&acc, T).unwrap(), "manual", "it stays theirs on later startups");
        assert_eq!(settings(&acc), "{\"theme\": \"light\"}");
        assert_eq!(restore(&acc).unwrap(), "none");
        assert_eq!(settings(&acc), "{\"theme\": \"light\"}");
        assert!(!acc.join(BACKUP).exists());
        let _ = std::fs::remove_dir_all(acc.parent().unwrap());
    }

    #[test]
    fn invalid_json_is_never_touched_and_foreign_dirs_or_targets_are_rejected() {
        let acc = tmp_account("bad");
        std::fs::write(acc.join("settings.json"), "{ broken").unwrap();
        assert!(apply(&acc, T).is_err());
        assert_eq!(settings(&acc), "{ broken");
        assert!(!acc.join(BACKUP).exists());
        let dir = acc.to_string_lossy().into_owned();
        assert!(set_all(vec![dir.clone()], true, "custom:my-theme".into()).is_err());
        assert!(set_all(vec![dir.clone()], true, "dark".into()).is_err());
        let other = acc.parent().unwrap().join("Documents");
        std::fs::create_dir_all(&other).unwrap();
        let r = set_all(vec![other.to_string_lossy().into_owned()], true, T.into()).unwrap();
        assert!(!r[0].ok);
        assert!(!other.join("settings.json").exists());
        let _ = std::fs::remove_dir_all(acc.parent().unwrap());
    }
}
