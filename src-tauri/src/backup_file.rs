//! Backups written to a fixed file (Settings → Data → "Export now"): the plain JSON backup and the encrypted one, to a path the
//! user picked once in a native save dialog (for example a Google Drive folder, which uploads it by itself).
//!
//! Security rules:
//! - The path is only ever chosen in the native save dialog (`backup_pick_path`) and kept here, in `backup-targets.json` in the
//!   data folder. The page never sends a path to write to: it only asks to export to "the plain file" or "the encrypted file",
//!   so neither the page nor an imported backup or setting can choose where Orchestra writes.
//! - The path is validated again on every write (`check_export_path`): an absolute local or UNC path to a file with the right
//!   extension (`.json` / `.orchbak`), in a folder that exists, never a device, a `\\?\` / `\\.\` path, `.` / `..`, an
//!   alternate data stream or a credential folder (`.ssh`, `.claude*`… the list of `mcp/host_ops/paths.rs`).
//! - Only a plain Orchestra backup (`app: "orchestra-backup"`) or an encrypted backup made by `encbackup.rs` is written.
//! - The file is written to a new temporary file in the same folder and renamed over the target, so a failed write never
//!   leaves half a backup under the chosen name. The file it replaces is kept once as `<name>.previous.<ext>`, so an export
//!   made by mistake (another profile, a passphrase typed wrong twice) does not destroy the only good copy.

use std::io::Write;
use std::path::{Component, Path, PathBuf, Prefix};

/// Which backup a fixed path is for (each has its own extension).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Plain,
    Encrypted,
}

impl Kind {
    pub fn extension(self) -> &'static str {
        match self {
            Kind::Plain => "json",
            Kind::Encrypted => crate::encbackup::FILE_EXTENSION,
        }
    }
}

/// Error codes (encbackup.ts `encErrorKey` maps them to messages). Never the OS error text: it can quote the path back.
pub mod err {
    pub const PATH: &str = "backupfile:path";
    pub const FOLDER: &str = "backupfile:folder";
    pub const WRITE: &str = "backupfile:write";
    /// No fixed file chosen (or the remembered one is no longer a valid path).
    pub const NONE: &str = "backupfile:none";
    /// The plain backup the page built is not one (or is over the size cap).
    pub const CONTENT: &str = "backupfile:content";
}

/// Longest path accepted (Windows' classic limit; a backup folder never needs more).
const MAX_PATH_CHARS: usize = 260;

/// Windows device names: `NUL.json` or `con.orchbak` open the device, not a file.
fn reserved_stem(stem: &str) -> bool {
    let s = stem.split('.').next().unwrap_or("").trim_end_matches([' ', '.']).to_ascii_uppercase();
    matches!(s.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((s.starts_with("COM") || s.starts_with("LPT"))
            && s.len() == 4
            && s.as_bytes()[3].is_ascii_digit())
}

/// The shape of the path, without touching the disk: absolute (drive letter or `\\server\share`), no `\\?\` / `\\.\` prefix,
/// no `.` / `..` part, a file name with the kind's extension that is not a device name, no stream (`:`) or wildcard.
pub fn check_shape(path: &str, kind: Kind) -> Result<PathBuf, &'static str> {
    if path.is_empty() || path.chars().count() > MAX_PATH_CHARS || path.chars().any(|c| c.is_control()) {
        return Err(err::PATH);
    }
    // Forward slashes are fine on Windows, but `//?/` is the same verbatim prefix: compare on backslashes.
    let bs = path.replace('/', "\\");
    if bs.starts_with("\\\\?\\") || bs.starts_with("\\\\.\\") || bs.starts_with("\\??\\") {
        return Err(err::PATH);
    }
    // `Path::components` drops a `.` in the middle: look at the raw parts.
    if bs.split('\\').any(|part| part == "." || part == "..") {
        return Err(err::PATH);
    }
    let p = PathBuf::from(&bs);
    let mut comps = p.components();
    match comps.next() {
        Some(Component::Prefix(pre)) => match pre.kind() {
            Prefix::Disk(_) | Prefix::UNC(_, _) => {}
            _ => return Err(err::PATH),
        },
        _ => return Err(err::PATH),
    }
    if comps.next() != Some(Component::RootDir) {
        return Err(err::PATH); // "C:foo.json" is relative to the drive's current folder
    }
    for c in comps {
        match c {
            Component::Normal(n) => {
                let n = n.to_str().ok_or(err::PATH)?;
                if n.contains([':', '*', '?', '"', '<', '>', '|']) || n.ends_with([' ', '.']) {
                    return Err(err::PATH);
                }
                // Never into a credential folder (`.ssh`, `.claude-work`, `.aws`…).
                if crate::mcp::host_ops::paths::denied_name(n) {
                    return Err(err::PATH);
                }
            }
            _ => return Err(err::PATH),
        }
    }
    let name = p.file_name().and_then(|n| n.to_str()).ok_or(err::PATH)?;
    let ext = p.extension().and_then(|e| e.to_str()).ok_or(err::PATH)?;
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if !ext.eq_ignore_ascii_case(kind.extension()) || stem.is_empty() || name.starts_with('.') || reserved_stem(stem) {
        return Err(err::PATH);
    }
    Ok(p)
}

/// `check_shape` plus the disk: the folder exists and is a folder, and the target, if there, is not a folder.
pub fn check_export_path(path: &str, kind: Kind) -> Result<PathBuf, &'static str> {
    let p = check_shape(path, kind)?;
    let dir = p.parent().ok_or(err::PATH)?;
    if !std::fs::metadata(dir).map(|m| m.is_dir()).unwrap_or(false) {
        return Err(err::FOLDER);
    }
    if let Ok(m) = std::fs::symlink_metadata(&p) {
        if m.is_dir() {
            return Err(err::PATH);
        }
    }
    Ok(p)
}

fn rand_hex() -> String {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `<stem>.previous.<ext>` next to the target: the copy a fixed-file export keeps of what it replaces.
pub fn previous_of(target: &Path) -> Option<PathBuf> {
    let stem = target.file_stem()?.to_str()?;
    let ext = target.extension()?.to_str()?;
    Some(target.with_file_name(format!("{stem}.previous.{ext}")))
}

/// `write_atomic`, keeping what it replaces as `previous_of(target)` (one generation, copied before the new file is renamed
/// over the target, so the target always exists).
pub fn write_keeping_previous(target: &Path, text: &str) -> Result<(), &'static str> {
    let Some(prev) = previous_of(target) else { return write_atomic(target, text) };
    let had = std::fs::symlink_metadata(target).map(|m| m.is_file()).unwrap_or(false);
    if !had {
        return write_atomic(target, text);
    }
    let dir = target.parent().ok_or(err::PATH)?;
    let name = target.file_name().and_then(|n| n.to_str()).ok_or(err::PATH)?;
    let tmp = dir.join(format!(".{name}.{}.tmp", rand_hex()));
    write_new(&tmp, text)?;
    // A copy, not a rename: the target never stops existing, and if the copy fails nothing has changed yet.
    if std::fs::copy(target, &prev).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err(err::WRITE);
    }
    std::fs::rename(&tmp, target).map_err(|_| {
        let _ = std::fs::remove_file(&tmp);
        err::WRITE
    })
}

/// A new file (`create_new`: never through something already there), flushed to disk. Removed again if writing fails.
fn write_new(tmp: &Path, text: &str) -> Result<(), &'static str> {
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()).and_then(|_| f.sync_all()));
    if written.is_err() {
        let _ = std::fs::remove_file(tmp);
        return Err(err::WRITE);
    }
    Ok(())
}

/// Writes `text` to a new temporary file next to `target` and renames it over the target. On any failure the temporary file
/// is removed and the target is left as it was.
pub fn write_atomic(target: &Path, text: &str) -> Result<(), &'static str> {
    let dir = target.parent().ok_or(err::PATH)?;
    let name = target.file_name().and_then(|n| n.to_str()).ok_or(err::PATH)?;
    let tmp = dir.join(format!(".{name}.{}.tmp", rand_hex()));
    write_new(&tmp, text)?;
    std::fs::rename(&tmp, target).map_err(|_| {
        let _ = std::fs::remove_file(&tmp);
        err::WRITE
    })
}

// ---------- the remembered paths (backup-targets.json in the data folder) ----------

/// The fixed files, as kept in `backup-targets.json`. Unknown or bad entries read as "none".
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Targets {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypted: Option<String>,
}

impl Targets {
    pub fn get(&self, kind: Kind) -> Option<&str> {
        match kind {
            Kind::Plain => self.plain.as_deref(),
            Kind::Encrypted => self.encrypted.as_deref(),
        }
    }
    fn set(&mut self, kind: Kind, v: Option<String>) {
        match kind {
            Kind::Plain => self.plain = v,
            Kind::Encrypted => self.encrypted = v,
        }
    }
    /// Only entries with a valid shape survive reading (a hand-edited file cannot point anywhere odd).
    fn cleaned(self) -> Self {
        let ok = |v: Option<String>, k| v.filter(|p| check_shape(p, k).is_ok());
        Targets { plain: ok(self.plain, Kind::Plain), encrypted: ok(self.encrypted, Kind::Encrypted) }
    }
}

const TARGETS_FILE: &str = "backup-targets.json";

pub fn read_targets(data: &Path) -> Targets {
    std::fs::read_to_string(data.join(TARGETS_FILE))
        .ok()
        .filter(|t| t.len() < 16 * 1024)
        .and_then(|t| serde_json::from_str::<Targets>(&t).ok())
        .unwrap_or_default()
        .cleaned()
}

fn write_targets(data: &Path, t: &Targets) -> Result<(), &'static str> {
    std::fs::create_dir_all(data).map_err(|_| err::WRITE)?;
    let text = serde_json::to_string_pretty(t).map_err(|_| err::WRITE)?;
    write_atomic(&data.join(TARGETS_FILE), &text)
}

/// The remembered file of `kind`, validated for writing now. `err::NONE` when there is none.
pub fn target_for(data: &Path, kind: Kind) -> Result<PathBuf, &'static str> {
    let t = read_targets(data);
    let p = t.get(kind).ok_or(err::NONE)?;
    check_export_path(p, kind)
}

fn data_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    crate::store::base_dir(app)
}

// ---------- commands ----------

/// The remembered fixed files (paths only), for Settings → Data.
#[tauri::command]
pub fn backup_targets(app: tauri::AppHandle) -> Result<Targets, String> {
    Ok(read_targets(&data_dir(&app)?))
}

/// Native save dialog to pick the fixed file of a backup kind; the validated choice is remembered here. Returns the path, or
/// None when cancelled.
#[tauri::command]
pub async fn backup_pick_path(app: tauri::AppHandle, kind: Kind) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let data = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let ext = kind.extension();
        let mut dlg = app.dialog().file().add_filter(
            match kind {
                Kind::Plain => "Orchestra backup",                // i18n-ignore: file type name
                Kind::Encrypted => "Orchestra encrypted backup", // i18n-ignore: file type name
            },
            &[ext],
        );
        // Start where the current file is, if it is still a good path.
        let mut targets = read_targets(&data);
        match targets.get(kind).and_then(|c| check_shape(c, kind).ok()) {
            Some(p) => {
                if let Some(dir) = p.parent().filter(|d| d.is_dir()) {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(n) = p.file_name().and_then(|n| n.to_str()) {
                    dlg = dlg.set_file_name(n);
                }
            }
            None => dlg = dlg.set_file_name(format!("orchestra-backup.{ext}")),
        }
        let Some(path) = dlg.blocking_save_file().and_then(|p| p.into_path().ok()) else { return Ok(None) };
        let p = check_export_path(&path.to_string_lossy(), kind).map_err(str::to_string)?;
        let s = p.to_string_lossy().into_owned();
        targets.set(kind, Some(s.clone()));
        write_targets(&data, &targets).map_err(str::to_string)?;
        Ok(Some(s))
    })
    .await
    .map_err(|_| err::WRITE.to_string())?
}

/// Forgets the fixed file of a kind (the file itself is not touched).
#[tauri::command]
pub fn backup_forget_path(app: tauri::AppHandle, kind: Kind) -> Result<(), String> {
    let data = data_dir(&app)?;
    let mut t = read_targets(&data);
    t.set(kind, None);
    write_targets(&data, &t).map_err(str::to_string)
}

/// Writes the plain backup the page built to the remembered plain file, keeping the one it replaces. Returns the path.
#[tauri::command]
pub async fn backup_write_plain(app: tauri::AppHandle, json: String) -> Result<String, String> {
    let data = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        // Not an Orchestra backup, or over the 5 MB cap: this row's own message, not the encrypted backup's.
        crate::encbackup::check_backup_json(&json).map_err(|_| err::CONTENT.to_string())?;
        let target = target_for(&data, Kind::Plain).map_err(str::to_string)?;
        write_keeping_previous(&target, &json).map_err(str::to_string)?;
        Ok(target.to_string_lossy().into_owned())
    })
    .await
    .map_err(|_| err::WRITE.to_string())?
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn good_paths() {
        for (p, k) in [
            (r"C:\Users\me\Backups\orchestra.json", Kind::Plain),
            (r"G:\My Drive\Orchestra\orchestra-backup.orchbak", Kind::Encrypted),
            (r"G:\My Drive\orchestra-backup.ORCHBAK", Kind::Encrypted),
            ("D:/backups/orchestra.json", Kind::Plain),
            (r"\\nas\share\orchestra.json", Kind::Plain),
            (r"C:\a\b.c\orch.backup.json", Kind::Plain),
            (r"C:\a\cons.json", Kind::Plain),
            (r"C:\a\com10.json", Kind::Plain),
        ] {
            assert!(check_shape(p, k).is_ok(), "{p} refused");
        }
    }

    #[test]
    fn bad_paths() {
        let long = format!(r"C:\{}\x.json", "a".repeat(300));
        for (p, k) in [
            ("", Kind::Plain),
            ("orchestra.json", Kind::Plain),                     // relative
            (r"backups\orchestra.json", Kind::Plain),            // relative
            (r"C:orchestra.json", Kind::Plain),                  // drive-relative
            (r"\orchestra.json", Kind::Plain),                   // root of the current drive
            (r"C:\a\..\Windows\orchestra.json", Kind::Plain),    // ..
            (r"C:\a\.\orchestra.json", Kind::Plain),             // .
            (r"\\?\C:\a\orchestra.json", Kind::Plain),           // verbatim
            ("//?/C:/a/orchestra.json", Kind::Plain),            // verbatim with slashes
            (r"\\.\C:\a\orchestra.json", Kind::Plain),           // device namespace
            (r"\\.\pipe\orchestra.json", Kind::Plain),           // a pipe
            (r"\??\C:\a\orchestra.json", Kind::Plain),           // NT namespace
            (r"C:\a\orchestra.json", Kind::Encrypted),           // wrong extension for the kind
            (r"C:\a\orchestra.orchbak", Kind::Plain),            // wrong extension for the kind
            (r"C:\a\orchestra.exe", Kind::Plain),
            (r"C:\a\orchestra.json.exe", Kind::Plain),
            (r"C:\a\orchestra", Kind::Plain),                    // no extension
            (r"C:\a\.json", Kind::Plain),                        // no name
            (r"C:\a\NUL.json", Kind::Plain),                     // device
            (r"C:\a\con.orchbak", Kind::Encrypted),
            (r"C:\a\COM1.json", Kind::Plain),
            (r"C:\a\lpt9.json", Kind::Plain),
            (r"C:\a\nul.tar.json", Kind::Plain),
            (r"C:\a\orchestra.json:stream", Kind::Plain),        // alternate data stream
            (r"C:\a\orchestra.json:stream.json", Kind::Plain),
            (r"C:\a\orch*.json", Kind::Plain),
            (r"C:\a\orchestra.json ", Kind::Plain),              // trailing space (Windows drops it)
            (r"C:\a\b \orchestra.json", Kind::Plain),
            (r"C:\Users\me\.ssh\orchestra.json", Kind::Plain),         // credential folders
            (r"C:\Users\me\.claude-work\orchestra.json", Kind::Plain),
            (r"C:\Users\me\.claude\settings.json", Kind::Plain),
            ("C:\\a\\orch\u{0007}.json", Kind::Plain),
            (long.as_str(), Kind::Plain),
        ] {
            assert!(check_shape(p, k).is_err(), "{p:?} accepted");
        }
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("orch-bkfile-{tag}-{}-{}", std::process::id(), rand_hex()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_folder_must_exist_and_the_target_must_not_be_a_folder() {
        let d = tmpdir("disk");
        let ok = d.join("orchestra.json");
        assert!(check_export_path(ok.to_str().unwrap(), Kind::Plain).is_ok());
        let missing = d.join("nope").join("orchestra.json");
        assert_eq!(check_export_path(missing.to_str().unwrap(), Kind::Plain).unwrap_err(), err::FOLDER);
        let as_dir = d.join("folder.json");
        std::fs::create_dir(&as_dir).unwrap();
        assert_eq!(check_export_path(as_dir.to_str().unwrap(), Kind::Plain).unwrap_err(), err::PATH);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn writing_replaces_the_file_and_leaves_no_temporary() {
        let d = tmpdir("write");
        let target = d.join("orchestra.json");
        write_atomic(&target, "first").unwrap();
        write_atomic(&target, "second").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "second");
        let names: Vec<String> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["orchestra.json"], "temporary files left behind");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_failed_write_keeps_the_old_file() {
        let d = tmpdir("fail");
        let target = d.join("orchestra.json");
        write_atomic(&target, "good").unwrap();
        // The rename cannot replace a target that is open without delete sharing on Windows; simplest portable failure:
        // a target whose folder vanished.
        let gone = d.join("gone").join("orchestra.json");
        assert_eq!(write_atomic(&gone, "x").unwrap_err(), err::WRITE);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "good");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_previous_file_is_kept_once() {
        let d = tmpdir("prev");
        let target = d.join("orchestra-backup.orchbak");
        assert_eq!(previous_of(&target).unwrap(), d.join("orchestra-backup.previous.orchbak"));
        write_keeping_previous(&target, "one").unwrap();
        assert!(!d.join("orchestra-backup.previous.orchbak").exists(), "nothing to keep the first time");
        write_keeping_previous(&target, "two").unwrap();
        write_keeping_previous(&target, "three").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "three");
        assert_eq!(std::fs::read_to_string(d.join("orchestra-backup.previous.orchbak")).unwrap(), "two");
        let mut names: Vec<String> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["orchestra-backup.orchbak", "orchestra-backup.previous.orchbak"]);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn remembered_paths_round_trip_and_bad_entries_read_as_none() {
        let d = tmpdir("targets");
        assert_eq!(read_targets(&d), Targets::default());
        assert_eq!(target_for(&d, Kind::Plain).unwrap_err(), err::NONE);
        let good = d.join("orchestra.json").to_string_lossy().into_owned();
        write_targets(&d, &Targets { plain: Some(good.clone()), encrypted: None }).unwrap();
        assert_eq!(read_targets(&d).plain.as_deref(), Some(good.as_str()));
        assert_eq!(target_for(&d, Kind::Plain).unwrap(), PathBuf::from(&good));
        assert_eq!(target_for(&d, Kind::Encrypted).unwrap_err(), err::NONE);
        // A hand-edited file pointing at a device, the wrong kind or a credential folder: as if nothing was chosen.
        std::fs::write(
            d.join(TARGETS_FILE),
            r#"{"plain":"C:\\a\\NUL.json","encrypted":"C:\\Users\\me\\.ssh\\x.orchbak","other":1}"#,
        )
        .unwrap();
        assert_eq!(read_targets(&d), Targets::default());
        std::fs::write(d.join(TARGETS_FILE), r#"{"plain":"C:\\a\\x.orchbak"}"#).unwrap();
        assert_eq!(read_targets(&d), Targets::default());
        std::fs::remove_dir_all(&d).ok();
    }
}
