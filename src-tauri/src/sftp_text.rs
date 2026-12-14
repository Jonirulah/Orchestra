//! Text editor of the Files drawer: read a small remote text file and save it back without clobbering.
//!
//! Reading: only regular files up to `MAX_TEXT`, never more than that many bytes even if the file grows meanwhile; NUL
//! bytes (binary) and invalid UTF-8 are refused with a stable error. A UTF-8 BOM is stripped and reported so that saving
//! puts it back.
//!
//! Saving:
//! - Conflict check by content, not by date: the file is read again and its SHA-256 compared with the one that was read
//!   (SFTP v3 dates have 1 s granularity and `touch` would give false alarms). If the server already has exactly the bytes
//!   being saved, it is a success: that also makes a retry after a lost reply (`Manager::with`) harmless.
//! - Atomic replace when possible: a temporary file in the same folder (created 0600, so it is never more readable than
//!   the original), written, checked and given the original mode through its handle (FSTAT/FSETSTAT), and renamed
//!   over the target with `posix-rename@openssh.com`. A symlink is never replaced: the path is the one `realpath` gave
//!   when reading, and a path that became a link is written through. The temporary name is fixed per path, so the next
//!   save removes whatever a cut attempt left.
//! - In-place write (truncate + write) when the atomic route can't keep the file as it was: the server has no
//!   `posix-rename`, the folder refuses new files (permission denied), the new file would get another owner (editing a
//!   file of another user that you may write), or the path is a symlink. That route keeps owner, mode and hard links,
//!   but is not atomic. Any other failure of the atomic route (quota, full disk) is an error: the original is untouched.
//! - The in-place route is never taken silently (audit P-21): unless the caller says it may (`SaveOpts::in_place_ok`, the
//!   user accepted it for this server and "atomic saves only" is off), the save stops with `E_NOTATOMIC: <reason>` before
//!   a byte of the file is written. The conflict check runs first, so a changed or deleted file still says so, and a path
//!   that became a symlink after opening is a change too (written through only when the user overwrites). Recreating a
//!   deleted file is an exclusive create (there is nothing to truncate, and anything that appeared there meanwhile is a
//!   change) and is not refused. `Saved::in_place` says which route a save took.

use super::*;
use sha2::{Digest, Sha256};
use std::cell::Cell;

/// Largest file the editor opens or saves (bytes, BOM included).
pub const MAX_TEXT: u64 = 2 * 1024 * 1024;
const BOM: &[u8] = b"\xEF\xBB\xBF";

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TextFile {
    /// Resolved path (symlinks followed): the one to save to.
    pub path: String,
    /// Content without the BOM.
    pub text: String,
    pub bom: bool,
    pub size: u64,
    pub mtime: u64,
    /// Permission bits (`& 0o7777`): sent back on save to recreate the file if it was deleted.
    pub perm: u32,
    /// SHA-256 (hex) of the bytes read, BOM included: what saving compares with.
    pub sha256: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub size: u64,
    pub mtime: u64,
    pub sha256: String,
    /// Written in place over an existing file (not atomic). `false` for the atomic route, an unchanged file, or a recreation.
    pub in_place: bool,
}

/// Why a save can't be atomic (the detail of `E_NOTATOMIC`; the frontend translates it, sftpedit.ts `notAtomicReason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotAtomic {
    /// The server has no `posix-rename@openssh.com` (plain RENAME never overwrites).
    NoRename,
    /// The path is a symlink: it is written through, never replaced.
    Link,
    /// The folder refuses new files.
    Denied,
    /// The new file would get another owner, or the server refuses the original mode on it.
    Owner,
}

impl NotAtomic {
    pub fn code(self) -> &'static str {
        match self {
            NotAtomic::NoRename => "norename",
            NotAtomic::Link => "link",
            NotAtomic::Denied => "denied",
            NotAtomic::Owner => "owner",
        }
    }
}

pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// Bytes -> (text without BOM, had a BOM). Binary (a NUL byte) and invalid UTF-8 are refused.
pub fn decode_text(bytes: &[u8]) -> Result<(String, bool), String> {
    let (body, bom) = match bytes.strip_prefix(BOM) {
        Some(rest) => (rest, true),
        None => (bytes, false),
    };
    if body.contains(&0) {
        return Err(format!("{E_BINARY}: NUL byte"));
    }
    match std::str::from_utf8(body) {
        Ok(s) => Ok((s.to_string(), bom)),
        Err(e) => Err(format!("{E_NOTUTF8}: byte {}", e.valid_up_to() + if bom { 3 } else { 0 })),
    }
}

/// Bytes to write: the BOM again if the file had it.
pub fn encode_text(text: &str, bom: bool) -> Vec<u8> {
    let mut v = Vec::with_capacity(text.len() + 3);
    if bom {
        v.extend_from_slice(BOM);
    }
    v.extend_from_slice(text.as_bytes());
    v
}

/// Name of the temporary file next to `base`: hidden, recognisable, tagged (see `path_tag`), and within 255 bytes.
pub fn temp_name(base: &str, rand: u32) -> String {
    let mut b = base;
    while b.len() > 200 {
        let mut i = 200.min(b.len() - 1);
        while !b.is_char_boundary(i) {
            i -= 1;
        }
        b = &b[..i];
    }
    format!(".{b}.orchestra-{rand:08x}.tmp")
}

/// Stable tag of a remote path for its temporary file name (first 4 bytes of its SHA-256).
pub fn path_tag(path: &str) -> u32 {
    let d = Sha256::digest(path.as_bytes());
    u32::from_be_bytes([d[0], d[1], d[2], d[3]])
}

impl<R: Read, W: Write> Client<R, W> {
    #[cfg(test)]
    pub(crate) fn setstat_perm(&mut self, p: &str, perm: u32) -> Result<(), String> {
        self.expect_ok(FXP_SETSTAT, Pkt::new().str(p).attrs(&Attrs { perm: Some(perm), ..Default::default() }))
    }

    fn posix_rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        self.expect_ok(FXP_EXTENDED, Pkt::new().str(EXT_POSIX_RENAME).str(from).str(to))
    }

    /// Content of a regular file, at most `cap` bytes (`E_TOOBIG` if it has more).
    pub(crate) fn read_capped(&mut self, path: &str, cap: u64) -> Result<Vec<u8>, String> {
        let mut out = std::io::Cursor::new(Vec::new());
        // One byte over the cap tells "exactly the cap" from "bigger".
        let n = self.download_upto(path, &mut out, cap + 1, &AtomicBool::new(false), &mut |_| {})?;
        if n > cap {
            return Err(format!("{E_TOOBIG}: {path}"));
        }
        let mut v = out.into_inner();
        v.truncate(n as usize);
        Ok(v)
    }

    /// Opens `path` for the editor (see the module notes).
    pub fn read_text(&mut self, path: &str) -> Result<TextFile, String> {
        let real = self.realpath(path)?;
        let a = self.stat(&real)?.ok_or_else(|| format!("{E_NOFILE}: {real}"))?;
        if !a.is_file() {
            return Err(format!("{E_NOTFILE}: {real}"));
        }
        if a.size.unwrap_or(0) > MAX_TEXT {
            return Err(format!("{E_TOOBIG}: {real}"));
        }
        let bytes = self.read_capped(&real, MAX_TEXT)?;
        let (text, bom) = decode_text(&bytes)?;
        Ok(TextFile { path: real, text, bom, size: bytes.len() as u64, mtime: a.mtime.unwrap_or(0) as u64, perm: a.perm.unwrap_or(0) & 0o7777, sha256: sha256_hex(&bytes) })
    }

    /// Saves `data` to `path` (see the module notes). `expect` = SHA-256 of what was read (`None`: the file did not
    /// exist); `force` skips the conflict check (the user chose to overwrite). `tmp` is the temporary file's NAME.
    #[cfg(test)]
    pub fn write_text(&mut self, path: &str, data: &[u8], expect: Option<&str>, force: bool, tmp: &str) -> Result<Saved, String> {
        self.write_text_with(path, data, &SaveOpts { expect, force, tmp, mode: None, in_place_ok: true }, &Cell::new(false))
    }

    /// `write_text` for the command: `started` lives outside `Manager::with`'s retried closure. Once an in-place write
    /// has truncated the file, a retry after a lost connection must not call the half-written file "changed on the
    /// server" (the user would then keep a truncated file): it overwrites, as the first attempt was doing.
    pub fn write_text_with(&mut self, path: &str, data: &[u8], o: &SaveOpts, started: &Cell<bool>) -> Result<Saved, String> {
        if data.len() as u64 > MAX_TEXT {
            return Err(format!("{E_TOOBIG}: {path}"));
        }
        if !valid_name(o.tmp) {
            return Err("invalid name".into());
        }
        let force = o.force || started.get();
        let new_hash = sha256_hex(data);
        let tmp = join(&parent_dir(path), o.tmp);
        // What an earlier attempt left (the name is the same for every save of this path).
        let _ = self.remove(&tmp);
        let link = self.lstat(path)?.is_some_and(|a| a.is_link());
        let cur = self.stat(path)?;
        if let Some(a) = &cur {
            if !a.is_file() {
                return Err(format!("{E_NOTFILE}: {path}"));
            }
        }
        // The editor saves to the path `realpath` gave when reading: one that is a link now was swapped after opening. That is a
        // change on the server like any other (never written through behind the user's back, audit P-21).
        if link && !force {
            return Err(format!("{E_CHANGED}: {path}"));
        }
        if !force {
            match (&cur, o.expect) {
                (None, Some(_)) => return Err(format!("{E_GONE}: {path}")),
                (None, None) => {}
                (Some(_), _) => {
                    let now = match self.read_capped(path, MAX_TEXT) {
                        Ok(b) => Some(sha256_hex(&b)),
                        Err(e) if e.starts_with(E_TOOBIG) => None,
                        Err(e) => return Err(e),
                    };
                    if now.as_deref() == Some(new_hash.as_str()) {
                        return self.saved(path, new_hash, false);
                    }
                    if now.as_deref() != o.expect {
                        return Err(format!("{E_CHANGED}: {path}"));
                    }
                }
            }
        }
        // A retry after an in-place write that was cut (`started`) finishes that write: it was already accepted.
        let in_place_ok = o.in_place_ok || started.get();
        let Some(a) = &cur else {
            // Recreating a deleted file (with the mode it had when opened): an exclusive create, so a file (or a dangling link)
            // that appeared there since the check above is never truncated or followed; it is a change. A retry after a cut
            // create (`started`) overwrites its own half-written file.
            // A dangling symlink there now (the save only gets this far with `force`: the user chose to overwrite it) is
            // written through like any other link: allowed only as an in-place save, and never with an exclusive create
            // (which would refuse the link every time, and Overwrite would loop on "changed").
            if link && !in_place_ok {
                return Err(format!("{E_NOTATOMIC}: {}", NotAtomic::Link.code()));
            }
            let excl = !started.get() && !link;
            let h = match self.open_write(path, o.mode.map(|m| m & 0o777), excl) {
                Ok(h) => h,
                // Something (a file, or a link even dangling) is there now: a change on the server. Any other failure (no
                // such folder, quota, permissions, the connection) is reported as it is.
                Err(e) if excl && !e.starts_with("io:") && self.lstat(path).ok().flatten().is_some() => return Err(format!("{E_CHANGED}: {path}")),
                Err(e) => return Err(e),
            };
            started.set(true);
            self.write_close(&h, data)?;
            return self.saved(path, new_hash, link);
        };
        // A link (it became one after opening) is written through, never replaced.
        let why = if link {
            Some(NotAtomic::Link)
        } else if !self.posix_rename {
            Some(NotAtomic::NoRename)
        } else {
            self.replace_atomic(path, &tmp, data, a)?
        };
        let Some(why) = why else { return self.saved(path, new_hash, false) };
        if !in_place_ok {
            // Nothing of the file was written (replace_atomic removed its temporary file).
            return Err(format!("{E_NOTATOMIC}: {}", why.code()));
        }
        started.set(true);
        let h = self.open_write(path, None, false)?;
        self.write_close(&h, data)?;
        self.saved(path, new_hash, true)
    }

    fn saved(&mut self, path: &str, sha256: String, in_place: bool) -> Result<Saved, String> {
        let a = self.stat(path)?.ok_or_else(|| format!("{E_NOFILE}: {path}"))?;
        Ok(Saved { size: a.size.unwrap_or(0), mtime: a.mtime.unwrap_or(0) as u64, sha256, in_place })
    }

    /// Temporary file + rename. `Ok(None)` = replaced; `Ok(Some(why))` = this route can't keep the file as it was (nothing
    /// changed on the server, the temporary file is removed); the caller may write in place. Only a folder that refuses new
    /// files or a file that can't keep its owner or mode falls back: any other failure (quota, full disk, a failed write) is
    /// an error, since writing in place could then truncate the original.
    fn replace_atomic(&mut self, path: &str, tmp: &str, data: &[u8], orig: &Attrs) -> Result<Option<NotAtomic>, String> {
        let open = Pkt::new().str(tmp).u32(FLAG_WRITE | FLAG_CREAT | FLAG_EXCL).attrs(&Attrs { perm: Some(0o600), ..Default::default() });
        let h = match self.handle(FXP_OPEN, open) {
            Ok(h) => h,
            Err(e) if e.starts_with(E_DENIED) => return Ok(Some(NotAtomic::Denied)),
            Err(e) => return Err(e),
        };
        // Owner and mode through the open handle (FSTAT/FSETSTAT): a path could be swapped for a link meanwhile.
        let res = self.write_handle(&h, &mut &data[..], &AtomicBool::new(false), &mut |_| {}).and_then(|_| self.adopt(&h, orig));
        let closed = self.close(&h);
        let res = res.and_then(|keep| closed.map(|_| keep)).and_then(|keep| {
            if keep {
                self.posix_rename(tmp, path)?;
            }
            Ok(keep)
        });
        if !matches!(res, Ok(true)) {
            let _ = self.remove(tmp);
        }
        res.map(|kept| if kept { None } else { Some(NotAtomic::Owner) })
    }

    /// Gives the written temporary file the original's mode. `Ok(false)` if it can't be the same file: another owner, or
    /// the server refuses the mode.
    fn adopt(&mut self, h: &[u8], orig: &Attrs) -> Result<bool, String> {
        let (t, b) = self.request(FXP_FSTAT, Pkt::new().bytes(h))?;
        if t != FXP_ATTRS {
            return Err(status_of(t, &b));
        }
        let a = Rd::new(&b).attrs()?;
        if (a.uid, a.gid) != (orig.uid, orig.gid) {
            return Ok(false);
        }
        // After writing: a write would clear setuid/setgid bits.
        let mode = Attrs { perm: Some(orig.perm.unwrap_or(0o644) & 0o7777), ..Default::default() };
        match self.expect_ok(FXP_FSETSTAT, Pkt::new().bytes(h).attrs(&mode)) {
            Ok(()) => Ok(true),
            Err(e) if e.starts_with("io:") => Err(e),
            Err(_) => Ok(false),
        }
    }

    /// Opens `path` for an in-place write: truncating it, or with `excl` creating it only (refused if anything, a link
    /// included, is there).
    fn open_write(&mut self, path: &str, mode: Option<u32>, excl: bool) -> Result<Vec<u8>, String> {
        let flags = FLAG_WRITE | FLAG_CREAT | if excl { FLAG_EXCL } else { FLAG_TRUNC };
        self.handle(FXP_OPEN, Pkt::new().str(path).u32(flags).attrs(&Attrs { perm: mode, ..Default::default() }))
    }

    fn write_close(&mut self, h: &[u8], data: &[u8]) -> Result<(), String> {
        let wrote = self.write_handle(h, &mut &data[..], &AtomicBool::new(false), &mut |_| {});
        let closed = self.close(h);
        wrote.and(closed)
    }
}

/// How to save (see `write_text_with`).
pub struct SaveOpts<'a> {
    pub expect: Option<&'a str>,
    pub force: bool,
    /// Temporary file's name (see `temp_name`).
    pub tmp: &'a str,
    /// Mode the file had when opened; used only to recreate it if it was deleted.
    pub mode: Option<u32>,
    /// May the save write in place over the existing file when it can't be atomic? `false`: `E_NOTATOMIC` instead.
    pub in_place_ok: bool,
}

/// Folder of a remote file path: `/a/b` -> `/a`, `/b` -> `/`, `b` -> `.`.
pub fn parent_dir(p: &str) -> String {
    match p.trim_end_matches('/').rfind('/') {
        Some(0) => "/".into(),
        Some(i) => p[..i].to_string(),
        None => ".".into(),
    }
}

/// A path the editor may save to: absolute (as `realpath` returns it), no NUL, a valid last name.
pub fn valid_text_path(p: &str) -> bool {
    p.starts_with('/') && !p.contains('\0') && valid_name(p.rsplit('/').next().unwrap_or(""))
}

// ---------- Tauri commands ----------

#[tauri::command(async)]
pub fn sftp_read_text(m: tauri::State<'_, Arc<Manager>>, dest: Dest, path: String) -> Result<TextFile, String> {
    if path.trim().is_empty() || path.contains('\0') {
        return Err("invalid request".into());
    }
    m.with(&dest, |c| c.cli.read_text(&path))
}

#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub fn sftp_write_text(
    m: tauri::State<'_, Arc<Manager>>,
    dest: Dest,
    path: String,
    text: String,
    bom: bool,
    expect: Option<String>,
    force: bool,
    mode: Option<u32>,
    in_place_ok: bool,
) -> Result<Saved, String> {
    if !valid_text_path(&path) {
        return Err("invalid request".into());
    }
    if text.len() as u64 > MAX_TEXT {
        return Err(format!("{E_TOOBIG}: {path}"));
    }
    let data = encode_text(&text, bom);
    // The same name for every save of this path: whatever a cut attempt left is removed by the next save.
    let tmp = temp_name(path.rsplit('/').next().unwrap_or("file"), path_tag(&path));
    let started = Cell::new(false);
    let o = SaveOpts { expect: expect.as_deref(), force, tmp: &tmp, mode, in_place_ok };
    m.with(&dest, |c| c.cli.write_text_with(&path, &data, &o, &started))
}
