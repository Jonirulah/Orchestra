//! Files dropped on an SSH pane (see src/lib/dropupload.ts): uploaded over SFTP into a private folder per drop on the
//! server, whose paths the frontend then types into the pane.
//!
//! - Same transport as the Files drawer (`ssh <base_args> -s sftp`, `StrictHostKeyChecking=yes`, the vault askpass by name):
//!   one dedicated connection per drop, cancelled like a transfer (`sftp_cancel(id)` kills its `ssh`).
//! - Layout: `$HOME/.cache/orchestra-paste/drop-YYYYMMDD-HHMMSS-xxxx/<original name>`. `~/.cache` and `orchestra-paste` are
//!   created with mode 0700 when missing. The drop folder must not exist yet (MKDIR fails otherwise), is created 0700 and set
//!   to 0700 again (SETSTAT) in case the server ignores the MKDIR mode. Then the parent is checked: a real folder (not a link),
//!   with the same owner as the new drop folder; if group or others may write in it, it is set to 0700 (it is Orchestra's own
//!   folder) and checked again. Anything else fails closed: the drop folder is removed and nothing is uploaded or swept.
//! - Files are created with CREAT|EXCL (nothing already there is ever written through) in mode 0600 and set to 0600 through
//!   their open handle (FSETSTAT).
//! - Rust decides what goes, not the page: regular files only (folders and anything else are reported, not uploaded), at
//!   most `MAX_FILE_BYTES` each, `MAX_TOTAL_BYTES` and `MAX_FILES` per drop, and never more bytes than were checked. Names
//!   keep the original name with control, bidi and invisible characters replaced by `_`, cut to 255 bytes (extension kept),
//!   and made unique ignoring case (`name (2).ext`).
//! - All or nothing: if anything fails (or it is cancelled) the new drop folder is deleted whole.
//! - Old drop folders are deleted by age: `sweep` (on each drop and each cleanup on that server) removes the ones older than
//!   `SWEEP_AGE`, measured with the server's clock (the new folder's mtime). Only names `drop-<date>-<time>-<hex>` that are
//!   real folders (READDIR gives lstat: links are never followed or deleted), and only inside a parent that passed the checks.
//! - Closing a pane deletes what it uploaded (`ssh_drop_cleanup`): only the files it uploaded (same name, a regular file of the
//!   same size), then the folder with RMDIR, which fails if anything else was put there. That is left to the age sweep.

use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

/// Largest file a drop uploads (bigger ones are reported; the Files drawer has no cap).
pub const MAX_FILE_BYTES: u64 = 200 * 1024 * 1024;
/// Largest total per drop.
pub const MAX_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
/// Files per drop (the WebView2 drop bridge passes at most 64 paths anyway).
pub const MAX_FILES: usize = 64;
/// Drop folders older than this are deleted by the next drop or cleanup on that server.
pub const SWEEP_AGE: u64 = 3 * 24 * 3600;
/// Remote folder, relative to HOME (the same one as pasted images).
pub const REMOTE_DIR: &str = crate::clipimg::REMOTE_DIR;
const PREFIX: &str = "drop-";

/// `drop-YYYYMMDD-HHMMSS-xxxx` (UTC time and 4 random hex digits).
pub fn drop_dir_name(secs: u64, rand: u16) -> String {
    let (y, mo, d, h, mi, s) = crate::clipimg::civil(secs);
    format!("{PREFIX}{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}-{rand:04x}")
}

/// Exactly a name `drop_dir_name` makes: the only remote folders this module ever deletes.
pub fn is_drop_dir_name(n: &str) -> bool {
    let Some(rest) = n.strip_prefix(PREFIX) else { return false };
    let b = rest.as_bytes();
    b.len() == 20
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'-'
        && b[16..].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

/// Characters that never go into a remote name: control, bidi controls and invisible ones (they would hide what is typed).
fn bad_char(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{2028}' | '\u{2029}')
}

/// Cuts `s` to at most `max` bytes on a char boundary.
fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut i = max;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    &s[..i]
}

/// `stem` + `suffix` + `ext` within 255 bytes (the stem is what gets cut).
fn fit(stem: &str, suffix: &str, ext: &str) -> String {
    let ext = cut(ext, 40);
    let room = 255usize.saturating_sub(suffix.len() + ext.len()).max(1);
    format!("{}{suffix}{ext}", cut(stem, room))
}

/// Remote name for a local file name: bad characters replaced by `_`, `/` and `\` too, cut to 255 bytes keeping the extension,
/// `file` if nothing valid is left; then unique among `taken` ignoring case (`name (2).ext`, `name (3).ext`…).
pub fn remote_name(original: &str, taken: &[String]) -> String {
    let clean: String = original.chars().map(|c| if bad_char(c) || c == '/' || c == '\\' { '_' } else { c }).collect();
    let clean = clean.trim();
    let (stem, ext) = match clean.rfind('.') {
        Some(i) if i > 0 => (&clean[..i], &clean[i..]),
        _ => (clean, ""),
    };
    let mut base = fit(stem, "", ext);
    if !valid_name(&base) {
        base = "file".into();
    }
    let free = |n: &str| !taken.iter().any(|t| t.to_lowercase() == n.to_lowercase());
    if free(&base) {
        return base;
    }
    let (stem, ext) = match base.rfind('.') {
        Some(i) if i > 0 => (base[..i].to_string(), base[i..].to_string()),
        _ => (base.clone(), String::new()),
    };
    (2..).map(|k| fit(&stem, &format!(" ({k})"), &ext)).find(|n| free(n)).unwrap_or(base)
}

/// What a drop will upload, decided before connecting.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// (local path, remote name, size).
    pub files: Vec<(PathBuf, String, u64)>,
    /// Folders (not uploaded by dropping: the Files drawer does that).
    pub folders: Vec<String>,
    /// Over `MAX_FILE_BYTES`.
    pub too_big: Vec<String>,
    /// Missing, unreadable or not a regular file.
    pub unreadable: Vec<String>,
    /// Past `MAX_FILES` or `MAX_TOTAL_BYTES`.
    pub over_limit: Vec<String>,
}

/// Local view of a dropped path: (is a folder, is a regular file, size). None = can't be read.
pub type LocalStat = dyn Fn(&Path) -> Option<(bool, bool, u64)>;

pub fn plan(paths: &[String], stat: &LocalStat, max_file: u64, max_total: u64) -> Plan {
    let mut p = Plan::default();
    let mut taken: Vec<String> = Vec::new();
    let mut total = 0u64;
    for raw in paths {
        let path = PathBuf::from(raw);
        let shown = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| raw.clone());
        match stat(&path) {
            Some((true, _, _)) => p.folders.push(shown),
            Some((false, true, size)) => {
                if size > max_file {
                    p.too_big.push(shown);
                } else if p.files.len() >= MAX_FILES || total + size > max_total {
                    p.over_limit.push(shown);
                } else {
                    total += size;
                    let name = remote_name(&shown, &taken);
                    taken.push(name.clone());
                    p.files.push((path, name, size));
                }
            }
            _ => p.unreadable.push(shown),
        }
    }
    p
}

fn local_stat(p: &Path) -> Option<(bool, bool, u64)> {
    let md = std::fs::metadata(p).ok()?;
    Some((md.is_dir(), md.is_file(), md.len()))
}

/// One uploaded file as the frontend keeps it for the cleanup.
#[derive(Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DropFile {
    pub name: String,
    pub size: u64,
}

/// A drop folder and what was uploaded into it.
#[derive(Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DropDir {
    pub dir: String,
    pub files: Vec<DropFile>,
}

impl<R: Read, W: Write> Client<R, W> {
    fn mkdir_mode(&mut self, p: &str, perm: u32) -> Result<(), String> {
        self.expect_ok(FXP_MKDIR, Pkt::new().str(p).attrs(&Attrs { perm: Some(perm), ..Default::default() }))
    }

    fn setstat_mode(&mut self, p: &str, perm: u32) -> Result<(), String> {
        self.expect_ok(FXP_SETSTAT, Pkt::new().str(p).attrs(&Attrs { perm: Some(perm), ..Default::default() }))
    }

    #[cfg(test)]
    pub(crate) fn setstat_mode_for_test(&mut self, p: &str, perm: u32) {
        self.setstat_mode(p, perm).unwrap();
    }

    /// `p` is a folder (following links: `~/.cache` may be one). Created with mode 0700 when missing.
    fn ensure_dir(&mut self, p: &str) -> Result<(), String> {
        match self.stat(p)? {
            Some(a) if a.is_dir() => Ok(()),
            Some(_) => Err(format!("{E_EXISTS}: {p}")),
            None => {
                self.mkdir_mode(p, 0o700)?;
                let _ = self.setstat_mode(p, 0o700);
                Ok(())
            }
        }
    }

    /// The parent of the drop folders is safe to create in and sweep: a real folder (lstat), owned by `uid`, and nobody else
    /// may write in it (it is set to 0700 if group or others could, and checked again).
    fn check_parent(&mut self, parent: &str, uid: Option<u32>) -> Result<(), String> {
        let unsafe_parent = || format!("{E_DENIED}: {parent} is not a private folder of this user");
        for attempt in 0..2 {
            let a = self.lstat(parent)?.ok_or_else(|| format!("{E_NOFILE}: {parent}"))?;
            if !a.is_dir() || a.is_link() || uid.is_none() || a.uid != uid {
                return Err(unsafe_parent());
            }
            if a.perm.unwrap_or(0o777) & 0o022 == 0 {
                return Ok(());
            }
            if attempt == 0 {
                let _ = self.setstat_mode(parent, 0o700);
            }
        }
        Err(unsafe_parent())
    }

    /// A new file with mode 0600: CREAT|EXCL (nothing already there is ever written through), written, set to 0600 through
    /// its handle. A cancelled or failed write leaves the partial file (the caller deletes the whole drop folder).
    fn upload_private(&mut self, src: &mut dyn Read, remote: &str, cancel: &AtomicBool, tick: &mut dyn FnMut(u64)) -> Result<(), String> {
        let mode = Attrs { perm: Some(0o600), ..Default::default() };
        let h = self.handle(FXP_OPEN, Pkt::new().str(remote).u32(FLAG_WRITE | FLAG_CREAT | FLAG_EXCL).attrs(&mode))?;
        let res = self.write_handle(&h, src, cancel, tick).and_then(|_| self.expect_ok(FXP_FSETSTAT, Pkt::new().bytes(&h).attrs(&mode)));
        let closed = self.close(&h);
        res.and(closed)
    }

    /// Deletes the drop folders in `parent` older than `max_age` (seconds before `now`, the server's clock). Only names of
    /// `is_drop_dir_name` that are real folders (READDIR gives lstat: a link is never followed nor deleted). Best effort:
    /// returns how many went. Call it only after `check_parent`.
    fn sweep_drops(&mut self, parent: &str, now: u64, max_age: u64) -> usize {
        let Ok(entries) = self.readdir(parent) else { return 0 };
        let mut n = 0;
        for e in entries {
            // No date (mtime 0: the server didn't say) is never "old".
            if !is_drop_dir_name(&e.name) || !e.is_dir || e.is_link || e.mtime == 0 || now.saturating_sub(e.mtime) <= max_age {
                continue;
            }
            let mut count = 0;
            if self.remove_tree(&join(parent, &e.name), &mut count).is_ok() {
                n += 1;
            }
        }
        n
    }

    /// Creates the drop folder `name` in `$HOME/.cache/orchestra-paste` and uploads `files` (reader, remote name) into it.
    /// Returns the remote paths in order. On any error the drop folder is deleted (if it was created here).
    pub fn upload_drop(
        &mut self,
        home: &str,
        name: &str,
        files: &mut [(Box<dyn Read>, String)],
        cancel: &AtomicBool,
        tick: &mut dyn FnMut(u64),
    ) -> Result<Vec<String>, String> {
        if !is_drop_dir_name(name) || files.is_empty() || files.iter().any(|(_, n)| !valid_name(n) || n.chars().any(bad_char)) {
            return Err("invalid request".into());
        }
        let cache = join(home, ".cache");
        let parent = join(home, REMOTE_DIR);
        self.ensure_dir(&cache)?;
        self.ensure_dir(&parent)?;
        let dir = join(&parent, name);
        self.mkdir_mode(&dir, 0o700)?;
        // Until the parent is known to be private, nothing that follows links runs in it (SETSTAT, remove_tree): its owner
        // could swap the new folder for a link. A failure there only removes the (empty) folder with RMDIR.
        let mine = match self.lstat(&dir).and_then(|a| a.ok_or_else(|| format!("{E_NOFILE}: {dir}"))) {
            Ok(a) if a.is_dir() && !a.is_link() => a,
            Ok(_) => return Err(format!("{E_DENIED}: {dir}")),
            Err(e) => {
                let _ = self.rmdir(&dir);
                return Err(e);
            }
        };
        if let Err(e) = self.check_parent(&parent, mine.uid) {
            let _ = self.rmdir(&dir);
            return Err(e);
        }
        let res = (|| -> Result<Vec<String>, String> {
            self.setstat_mode(&dir, 0o700)?;
            let a = self.lstat(&dir)?.ok_or_else(|| format!("{E_NOFILE}: {dir}"))?;
            if !a.is_dir() || a.is_link() || a.perm.unwrap_or(0o777) & 0o077 != 0 {
                return Err(format!("{E_DENIED}: {dir}"));
            }
            // The server's own clock: the folder was just created.
            if let Some(now) = mine.mtime {
                self.sweep_drops(&parent, now as u64, SWEEP_AGE);
            }
            let mut out = Vec::with_capacity(files.len());
            for (src, n) in files.iter_mut() {
                if cancel.load(Ordering::Relaxed) {
                    return Err(E_CANCEL.into());
                }
                let p = join(&dir, n);
                self.upload_private(src.as_mut(), &p, cancel, tick)?;
                out.push(p);
            }
            Ok(out)
        })();
        if res.is_err() {
            let mut count = 0;
            let _ = self.remove_tree(&dir, &mut count);
        }
        res
    }

    /// Deletes what a pane uploaded: in each of its drop folders only the files it put there (same name, a regular file of the
    /// same size), then the folder itself with RMDIR (fails, and stays for the age sweep, if anything else is in it). Then the
    /// old ones are swept. Names are validated again; a folder that is not a real one is left alone. Returns the folders removed.
    pub fn cleanup_drops(&mut self, home: &str, dirs: &[DropDir]) -> usize {
        let parent = join(home, REMOTE_DIR);
        // The user's own uid: the owner of their home folder (the parent must be theirs, not just anyone's).
        let Ok(Some(ha)) = self.stat(home) else { return 0 };
        let Ok(Some(pa)) = self.lstat(&parent) else { return 0 };
        if self.check_parent(&parent, ha.uid).is_err() {
            return 0;
        }
        let mut n = 0;
        let mut now: Option<u64> = None;
        for d in dirs.iter().filter(|d| is_drop_dir_name(&d.dir)) {
            let dir = join(&parent, &d.dir);
            let Ok(Some(a)) = self.lstat(&dir) else { continue };
            if !a.is_dir() || a.is_link() || a.uid != pa.uid {
                continue;
            }
            for f in d.files.iter().filter(|f| valid_name(&f.name)) {
                let p = join(&dir, &f.name);
                if matches!(self.lstat(&p), Ok(Some(fa)) if fa.is_file() && fa.size == Some(f.size)) {
                    let _ = self.remove(&p);
                }
            }
            if self.rmdir(&dir).is_ok() {
                n += 1;
            }
            now = now.max(a.mtime.map(u64::from));
        }
        // Server clock: the newest of those folders is at least that recent (none found = no sweep: no clock to trust).
        if let Some(now) = now {
            self.sweep_drops(&parent, now, SWEEP_AGE);
        }
        n
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn rand16() -> u16 {
    let mut b = [0u8; 2];
    let _ = getrandom::fill(&mut b);
    u16::from_le_bytes(b)
}

#[derive(Serialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DropResult {
    /// Name of the drop folder ('' if nothing was uploaded).
    pub dir: String,
    /// Absolute remote paths, in the order dropped.
    pub paths: Vec<String>,
    /// What was uploaded (remote name and size), for the cleanup.
    pub files: Vec<DropFile>,
    pub folders: Vec<String>,
    pub too_big: Vec<String>,
    pub unreadable: Vec<String>,
    pub over_limit: Vec<String>,
}

/// Uploads the dropped `paths` (see the module notes). `id`: transfer id, so `sftp_cancel(id)` stops it.
#[tauri::command(async)]
pub fn ssh_drop_upload(m: tauri::State<'_, Arc<Manager>>, id: String, dest: Dest, paths: Vec<String>) -> Result<DropResult, String> {
    dest.validate()?;
    if !xfer_id_ok(&id) || paths.len() > 256 {
        return Err("invalid request".into());
    }
    let p = plan(&paths, &local_stat, MAX_FILE_BYTES, MAX_TOTAL_BYTES);
    let mut out = DropResult { folders: p.folders, too_big: p.too_big, unreadable: p.unreadable, over_limit: p.over_limit, ..Default::default() };
    if p.files.is_empty() {
        return Ok(out);
    }
    let mut readers: Vec<(Box<dyn Read>, String)> = Vec::with_capacity(p.files.len());
    for (path, name, size) in &p.files {
        let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        // Never more than was checked, even if the file grows meanwhile.
        readers.push((Box::new(f.take(*size)), name.clone()));
    }
    let x = m.register(&id);
    let mut name = drop_dir_name(now_secs(), rand16());
    // The user dropped the files: a password or 2FA prompt is answered in the app (sshprompt.rs). The clean-up below is
    // automatic and never asks.
    let res = Conn::open_login(&dest).and_then(|mut conn| {
        *x.child.lock() = Some(conn.killer());
        let home = conn.home.clone();
        // Two drops in the same second with the same 16-bit suffix: one more try with another name.
        if conn.cli.lstat(&join(&join(&home, REMOTE_DIR), &name)).ok().flatten().is_some() {
            name = drop_dir_name(now_secs(), rand16());
        }
        let r = conn.cli.upload_drop(&home, &name, &mut readers, &x.cancel, &mut |_| {});
        r.map_err(|e| conn.explain(e))
    });
    let cancelled = x.cancel.load(Ordering::Relaxed);
    m.xfers.lock().remove(&id);
    match res {
        Ok(paths) => {
            out.dir = name;
            out.paths = paths;
            // The size that was sent: a file that shrank meanwhile would make the cleanup leave it (and the sweep take it).
            out.files = p.files.iter().map(|(_, n, s)| DropFile { name: n.clone(), size: *s }).collect();
            Ok(out)
        }
        Err(_) if cancelled => Err(E_CANCEL.into()),
        Err(e) => Err(e),
    }
}

/// Deletes what panes uploaded to one server (see `cleanup_drops`). Best effort: returns how many folders went.
#[tauri::command(async)]
pub fn ssh_drop_cleanup(dest: Dest, dirs: Vec<DropDir>) -> Result<usize, String> {
    dest.validate()?;
    if dirs.len() > 256 || dirs.iter().any(|d| d.files.len() > MAX_FILES) {
        return Err("invalid request".into());
    }
    let dirs: Vec<DropDir> = dirs.into_iter().filter(|d| is_drop_dir_name(&d.dir)).collect();
    if dirs.is_empty() {
        return Ok(0);
    }
    let mut conn = Conn::open(&dest)?;
    let home = conn.home.clone();
    Ok(conn.cli.cleanup_drops(&home, &dirs))
}
