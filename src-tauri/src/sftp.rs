//! SFTP file explorer for the saved hosts.
//!
//! Choice: our own SFTP v3 client speaking the binary protocol over the `sftp` SUBSYSTEM of the same `ssh` the rest of
//! the app uses (`ssh <base_args> -s -- user@host sftp`). That way it inherits everything from `remote_metrics::base_args`:
//! the security `-o` options, `StrictHostKeyChecking=yes` (the fingerprint is never accepted on its own), the `-J` jump and
//! the vault askpass via the ENVIRONMENT (the secret never goes in arguments). It works on SFTP-only accounts (no remote
//! shell) and there's no text to parse: READDIR returns structured size, date and permissions. Progress is counted in
//! confirmed bytes and cancelling closes the file, deletes the partial one and, if it doesn't respond, kills the child.
//!
//! One live connection per target to list and operate (released after 5 min unused) and a dedicated connection per transfer
//! (they run in parallel without blocking the listing and are cancelled by killing only their own).
//!
//! What comes from the server is DATA: names shown as text, never executed.

use parking_lot::Mutex;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::remote_metrics::{build_env, classify, Dest, Kind};

// ---------- protocol (draft-ietf-secsh-filexfer-02, version 3) ----------

const FXP_INIT: u8 = 1;
const FXP_VERSION: u8 = 2;
const FXP_OPEN: u8 = 3;
const FXP_CLOSE: u8 = 4;
const FXP_READ: u8 = 5;
const FXP_WRITE: u8 = 6;
const FXP_LSTAT: u8 = 7;
const FXP_FSTAT: u8 = 8;
const FXP_SETSTAT: u8 = 9;
const FXP_FSETSTAT: u8 = 10;
const FXP_OPENDIR: u8 = 11;
const FXP_READDIR: u8 = 12;
const FXP_REMOVE: u8 = 13;
const FXP_MKDIR: u8 = 14;
const FXP_RMDIR: u8 = 15;
const FXP_REALPATH: u8 = 16;
const FXP_STAT: u8 = 17;
const FXP_RENAME: u8 = 18;
const FXP_EXTENDED: u8 = 200;
const FXP_STATUS: u8 = 101;
const FXP_HANDLE: u8 = 102;
const FXP_DATA: u8 = 103;
const FXP_NAME: u8 = 104;
const FXP_ATTRS: u8 = 105;

pub const FLAG_READ: u32 = 0x01;
pub const FLAG_WRITE: u32 = 0x02;
pub const FLAG_CREAT: u32 = 0x08;
pub const FLAG_TRUNC: u32 = 0x10;
pub const FLAG_EXCL: u32 = 0x20;

const ATTR_SIZE: u32 = 0x01;
const ATTR_UIDGID: u32 = 0x02;
const ATTR_PERM: u32 = 0x04;
const ATTR_TIME: u32 = 0x08;
const ATTR_EXT: u32 = 0x8000_0000;

const ST_OK: u32 = 0;
const ST_EOF: u32 = 1;
const ST_NO_SUCH_FILE: u32 = 2;
const ST_PERMISSION_DENIED: u32 = 3;

const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFLNK: u32 = 0o120000;
const S_IFREG: u32 = 0o100000;

/// OpenSSH extension that renames over an existing target (POSIX `rename(2)`): plain v3 RENAME refuses to.
const EXT_POSIX_RENAME: &str = "posix-rename@openssh.com";

/// Size of each chunk and requests in flight (32 KiB × 64 = 2 MiB per transfer).
pub const CHUNK: u32 = 32 * 1024;
pub const WINDOW: usize = 64;
/// Cap on a received packet (OpenSSH sends at most 256 KiB of data).
const MAX_PACKET: usize = 512 * 1024;
/// Cap on the directory entries returned (avoids hanging the UI with huge folders).
pub const MAX_ENTRIES: usize = 20_000;
/// Cap on the entries deleted or uploaded in a recursive folder.
pub const MAX_TREE: usize = 50_000;

/// Errors with a stable prefix: the frontend translates them (sftp.ts `errorKey`).
pub const E_NOFILE: &str = "E_NOFILE";
pub const E_DENIED: &str = "E_DENIED";
pub const E_CANCEL: &str = "E_CANCEL";
pub const E_HOSTKEY: &str = "E_HOSTKEY";
/// The server's key is DIFFERENT from the one in known_hosts (possible man in the middle): never "open a terminal to accept".
pub const E_HOSTCHANGED: &str = "E_HOSTCHANGED";
pub const E_AUTH: &str = "E_AUTH";
pub const E_NET: &str = "E_NET";
pub const E_EXISTS: &str = "E_EXISTS";
/// Text editor: the file is bigger than `MAX_TEXT`.
pub const E_TOOBIG: &str = "E_TOOBIG";
/// Text editor: the file has NUL bytes (binary).
pub const E_BINARY: &str = "E_BINARY";
/// Text editor: the file is not valid UTF-8.
pub const E_NOTUTF8: &str = "E_NOTUTF8";
/// Text editor: not a regular file (folder, device, FIFO...).
pub const E_NOTFILE: &str = "E_NOTFILE";
/// Text editor: the file changed on the server since it was opened.
pub const E_CHANGED: &str = "E_CHANGED";
/// Text editor: the file was deleted on the server since it was opened.
pub const E_GONE: &str = "E_GONE";
/// Text editor: the save can't be atomic and the caller did not allow writing in place (detail: sftp_text.rs `NotAtomic`).
pub const E_NOTATOMIC: &str = "E_NOTATOMIC";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attrs {
    pub size: Option<u64>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub perm: Option<u32>,
    pub mtime: Option<u32>,
}
impl Attrs {
    pub fn is_dir(&self) -> bool {
        self.perm.map(|p| p & S_IFMT == S_IFDIR).unwrap_or(false)
    }
    pub fn is_link(&self) -> bool {
        self.perm.map(|p| p & S_IFMT == S_IFLNK).unwrap_or(false)
    }
    pub fn is_file(&self) -> bool {
        self.perm.map(|p| p & S_IFMT == S_IFREG).unwrap_or(false)
    }
}

/// Packet builder.
struct Pkt(Vec<u8>);
impl Pkt {
    fn new() -> Self {
        Pkt(Vec::with_capacity(64))
    }
    fn u32(mut self, v: u32) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u64(mut self, v: u64) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn bytes(mut self, b: &[u8]) -> Self {
        self = self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
        self
    }
    fn str(self, s: &str) -> Self {
        self.bytes(s.as_bytes())
    }
    fn attrs(self, a: &Attrs) -> Self {
        let mut f = 0;
        if a.perm.is_some() {
            f |= ATTR_PERM;
        }
        let mut p = self.u32(f);
        if let Some(m) = a.perm {
            p = p.u32(m);
        }
        p
    }
}

/// Reader of a received packet.
pub struct Rd<'a> {
    b: &'a [u8],
    i: usize,
}
impl<'a> Rd<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Rd { b, i: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.i + n > self.b.len() {
            return Err("sftp: short packet".into());
        }
        let s = &self.b[self.i..self.i + n];
        self.i += n;
        Ok(s)
    }
    pub fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn bytes(&mut self) -> Result<&'a [u8], String> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    pub fn string(&mut self) -> Result<String, String> {
        Ok(String::from_utf8_lossy(self.bytes()?).into_owned())
    }
    fn at_end(&self) -> bool {
        self.i >= self.b.len()
    }
    pub fn attrs(&mut self) -> Result<Attrs, String> {
        let f = self.u32()?;
        let mut a = Attrs::default();
        if f & ATTR_SIZE != 0 {
            a.size = Some(self.u64()?);
        }
        if f & ATTR_UIDGID != 0 {
            a.uid = Some(self.u32()?);
            a.gid = Some(self.u32()?);
        }
        if f & ATTR_PERM != 0 {
            a.perm = Some(self.u32()?);
        }
        if f & ATTR_TIME != 0 {
            self.u32()?; // atime
            a.mtime = Some(self.u32()?);
        }
        if f & ATTR_EXT != 0 {
            let n = self.u32()?;
            for _ in 0..n.min(1024) {
                self.bytes()?;
                self.bytes()?;
            }
        }
        Ok(a)
    }
}

/// STATUS -> readable error with a stable prefix.
pub fn status_error(code: u32, msg: &str) -> String {
    match code {
        ST_NO_SUCH_FILE => format!("{E_NOFILE}: {msg}"),
        ST_PERMISSION_DENIED => format!("{E_DENIED}: {msg}"),
        _ => {
            if msg.is_empty() {
                format!("sftp error {code}")
            } else {
                msg.to_string()
            }
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub mtime: u64,
    /// Full mode (type + permissions), like `st_mode`.
    pub perm: u32,
    pub is_dir: bool,
    pub is_link: bool,
}

/// Synchronous client: one request at a time except in transfers (window of requests in flight).
pub struct Client<R: Read, W: Write> {
    r: R,
    w: W,
    next: u32,
    /// The server offered `posix-rename@openssh.com` in its VERSION reply.
    posix_rename: bool,
}

impl<R: Read, W: Write> Client<R, W> {
    pub fn new(r: R, w: W) -> Self {
        Client { r, w, next: 1, posix_rename: false }
    }

    fn send_raw(&mut self, typ: u8, body: &[u8]) -> Result<(), String> {
        let len = (body.len() + 1) as u32;
        let mut buf = Vec::with_capacity(body.len() + 5);
        buf.extend_from_slice(&len.to_be_bytes());
        buf.push(typ);
        buf.extend_from_slice(body);
        self.w.write_all(&buf).map_err(io_err)?;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        self.w.flush().map_err(io_err)
    }

    /// Sends a request with a new id and returns the id.
    fn send(&mut self, typ: u8, body: Pkt) -> Result<u32, String> {
        let id = self.next;
        self.next = self.next.wrapping_add(1);
        let mut b = id.to_be_bytes().to_vec();
        b.extend_from_slice(&body.0);
        self.send_raw(typ, &b)?;
        Ok(id)
    }

    /// Reads a packet: (type, payload without the length or the type).
    fn recv_raw(&mut self) -> Result<(u8, Vec<u8>), String> {
        let mut h = [0u8; 4];
        self.r.read_exact(&mut h).map_err(io_err)?;
        let n = u32::from_be_bytes(h) as usize;
        if n == 0 || n > MAX_PACKET {
            return Err("sftp: bad packet length".into());
        }
        let mut b = vec![0u8; n];
        self.r.read_exact(&mut b).map_err(io_err)?;
        let t = b[0];
        b.remove(0);
        Ok((t, b))
    }

    /// Reads the response to a request: (type, id, rest).
    fn recv(&mut self) -> Result<(u8, u32, Vec<u8>), String> {
        let (t, b) = self.recv_raw()?;
        if b.len() < 4 {
            return Err("sftp: short packet".into());
        }
        let id = u32::from_be_bytes(b[0..4].try_into().unwrap());
        Ok((t, id, b[4..].to_vec()))
    }

    fn request(&mut self, typ: u8, body: Pkt) -> Result<(u8, Vec<u8>), String> {
        let id = self.send(typ, body)?;
        self.flush()?;
        let (t, rid, b) = self.recv()?;
        if rid != id {
            return Err("sftp: out-of-order reply".into());
        }
        Ok((t, b))
    }

    fn expect_ok(&mut self, typ: u8, body: Pkt) -> Result<(), String> {
        let (t, b) = self.request(typ, body)?;
        check_status(t, &b)
    }

    pub fn init(&mut self) -> Result<u32, String> {
        self.send_raw(FXP_INIT, &3u32.to_be_bytes())?;
        self.flush()?;
        let (t, b) = self.recv_raw()?;
        if t != FXP_VERSION {
            return Err("sftp: bad version reply".into());
        }
        let mut r = Rd::new(&b);
        let v = r.u32()?;
        // Extension pairs (name, data) until the end; capped like ATTR_EXT.
        for _ in 0..1024 {
            if r.at_end() {
                break;
            }
            let (Ok(name), Ok(_data)) = (r.bytes(), r.bytes()) else { break };
            if name == EXT_POSIX_RENAME.as_bytes() {
                self.posix_rename = true;
            }
        }
        Ok(v)
    }

    pub fn realpath(&mut self, p: &str) -> Result<String, String> {
        let (t, b) = self.request(FXP_REALPATH, Pkt::new().str(p))?;
        if t == FXP_NAME {
            let mut r = Rd::new(&b);
            if r.u32()? >= 1 {
                return r.string();
            }
            return Err("sftp: empty realpath".into());
        }
        Err(status_of(t, &b))
    }

    fn stat_kind(&mut self, typ: u8, p: &str) -> Result<Option<Attrs>, String> {
        let (t, b) = self.request(typ, Pkt::new().str(p))?;
        if t == FXP_ATTRS {
            return Ok(Some(Rd::new(&b).attrs()?));
        }
        if t == FXP_STATUS {
            let mut r = Rd::new(&b);
            if r.u32()? == ST_NO_SUCH_FILE {
                return Ok(None);
            }
        }
        Err(status_of(t, &b))
    }
    pub fn stat(&mut self, p: &str) -> Result<Option<Attrs>, String> {
        self.stat_kind(FXP_STAT, p)
    }
    pub fn lstat(&mut self, p: &str) -> Result<Option<Attrs>, String> {
        self.stat_kind(FXP_LSTAT, p)
    }

    fn handle(&mut self, typ: u8, body: Pkt) -> Result<Vec<u8>, String> {
        let (t, b) = self.request(typ, body)?;
        if t == FXP_HANDLE {
            return Ok(Rd::new(&b).bytes()?.to_vec());
        }
        Err(status_of(t, &b))
    }

    pub fn close(&mut self, h: &[u8]) -> Result<(), String> {
        self.expect_ok(FXP_CLOSE, Pkt::new().bytes(h))
    }

    /// Lists a directory (without `.` or `..`). Symlinks are resolved with STAT to know whether they're folders.
    pub fn readdir(&mut self, dir: &str) -> Result<Vec<Entry>, String> {
        let h = self.handle(FXP_OPENDIR, Pkt::new().str(dir))?;
        let mut out = Vec::new();
        let res = (|| -> Result<(), String> {
            loop {
                let (t, b) = self.request(FXP_READDIR, Pkt::new().bytes(&h))?;
                if t == FXP_STATUS {
                    let mut r = Rd::new(&b);
                    let code = r.u32()?;
                    if code == ST_EOF {
                        return Ok(());
                    }
                    return Err(status_error(code, &r.string().unwrap_or_default()));
                }
                if t != FXP_NAME {
                    return Err("sftp: unexpected reply".into());
                }
                let mut r = Rd::new(&b);
                let n = r.u32()?;
                for _ in 0..n {
                    let name = r.string()?;
                    let _long = r.bytes()?;
                    let a = r.attrs()?;
                    if name == "." || name == ".." || name.is_empty() || name.contains('/') {
                        continue;
                    }
                    if out.len() < MAX_ENTRIES {
                        out.push(Entry {
                            name,
                            size: a.size.unwrap_or(0),
                            mtime: a.mtime.unwrap_or(0) as u64,
                            perm: a.perm.unwrap_or(0),
                            is_dir: a.is_dir(),
                            is_link: a.is_link(),
                        });
                    }
                }
            }
        })();
        let _ = self.close(&h);
        res?;
        for e in out.iter_mut().filter(|e| e.is_link) {
            if let Ok(Some(a)) = self.stat(&join(dir, &e.name)) {
                e.is_dir = a.is_dir();
            }
        }
        Ok(out)
    }

    pub fn mkdir(&mut self, p: &str) -> Result<(), String> {
        self.expect_ok(FXP_MKDIR, Pkt::new().str(p).attrs(&Attrs::default()))
    }
    pub fn rmdir(&mut self, p: &str) -> Result<(), String> {
        self.expect_ok(FXP_RMDIR, Pkt::new().str(p))
    }
    pub fn remove(&mut self, p: &str) -> Result<(), String> {
        self.expect_ok(FXP_REMOVE, Pkt::new().str(p))
    }
    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        self.expect_ok(FXP_RENAME, Pkt::new().str(from).str(to))
    }

    /// Deletes a file, a link or a whole folder (without following links: READDIR gives lstat). `count` limits the tree.
    pub fn remove_tree(&mut self, p: &str, count: &mut usize) -> Result<(), String> {
        let a = self.lstat(p)?.ok_or_else(|| format!("{E_NOFILE}: {p}"))?;
        if !a.is_dir() {
            return self.remove(p);
        }
        for e in self.readdir(p)? {
            *count += 1;
            if *count > MAX_TREE {
                return Err("too many files".into());
            }
            let child = join(p, &e.name);
            if e.is_dir && !e.is_link {
                self.remove_tree(&child, count)?;
            } else {
                self.remove(&child)?;
            }
        }
        self.rmdir(p)
    }

    /// Uploads `src` (of `total` bytes) to `remote` with requests in flight. `tick(bytes)` counts what is confirmed.
    /// If `cancel` turns on, it closes and deletes the partial file and returns `E_CANCEL`.
    pub fn upload(&mut self, src: &mut dyn Read, remote: &str, overwrite: bool, cancel: &AtomicBool, tick: &mut dyn FnMut(u64)) -> Result<(), String> {
        // No overwriting: checked beforehand (some servers' EXCL only says «Failure»).
        if !overwrite && self.lstat(remote)?.is_some() {
            return Err(format!("{E_EXISTS}: {remote}"));
        }
        let flags = FLAG_WRITE | FLAG_CREAT | if overwrite { FLAG_TRUNC } else { FLAG_EXCL };
        let h = self.handle(FXP_OPEN, Pkt::new().str(remote).u32(flags).attrs(&Attrs::default()))?;
        let res = self.write_handle(&h, src, cancel, tick);
        let closed = self.close(&h);
        match res {
            Ok(()) => closed,
            Err(e) => {
                if e == E_CANCEL {
                    let _ = self.remove(remote);
                }
                Err(e)
            }
        }
    }

    /// Writes all of `src` to an open handle from offset 0 with requests in flight. `tick(bytes)` counts what is confirmed.
    fn write_handle(&mut self, h: &[u8], src: &mut dyn Read, cancel: &AtomicBool, tick: &mut dyn FnMut(u64)) -> Result<(), String> {
        let mut inflight: HashMap<u32, u64> = HashMap::new();
        let mut off = 0u64;
        let mut eof = false;
        let mut buf = vec![0u8; CHUNK as usize];
        loop {
            if cancel.load(Ordering::Relaxed) {
                // Collect whatever is in flight to leave the channel clean before closing.
                while !inflight.is_empty() {
                    let (_, id, _) = self.recv()?;
                    inflight.remove(&id);
                }
                return Err(E_CANCEL.into());
            }
            let mut sent = false;
            while !eof && inflight.len() < WINDOW {
                let n = read_full(src, &mut buf).map_err(io_err)?;
                if n == 0 {
                    eof = true;
                    break;
                }
                let id = self.send(FXP_WRITE, Pkt::new().bytes(h).u64(off).bytes(&buf[..n]))?;
                inflight.insert(id, n as u64);
                off += n as u64;
                sent = true;
            }
            if sent {
                self.flush()?;
            }
            if inflight.is_empty() {
                return Ok(());
            }
            let (t, id, b) = self.recv()?;
            let n = inflight.remove(&id).ok_or("sftp: unexpected reply")?;
            check_status(t, &b)?;
            tick(n);
        }
    }

    /// Downloads `remote` into `dst` (already open) with requests in flight; supports short and out-of-order responses.
    pub fn download<F: Write + Seek>(&mut self, remote: &str, dst: &mut F, cancel: &AtomicBool, tick: &mut dyn FnMut(u64)) -> Result<u64, String> {
        self.download_upto(remote, dst, u64::MAX, cancel, tick)
    }

    /// Like `download`, but reads at most `limit` bytes (a file that grew after being checked can't make it read more).
    pub fn download_upto<F: Write + Seek>(&mut self, remote: &str, dst: &mut F, limit: u64, cancel: &AtomicBool, tick: &mut dyn FnMut(u64)) -> Result<u64, String> {
        let size = self.stat(remote)?.and_then(|a| a.size).ok_or_else(|| format!("{E_NOFILE}: {remote}"))?.min(limit);
        let h = self.handle(FXP_OPEN, Pkt::new().str(remote).u32(FLAG_READ).attrs(&Attrs::default()))?;
        let res = (|| -> Result<u64, String> {
            let mut inflight: HashMap<u32, (u64, u32)> = HashMap::new();
            let mut pending: VecDeque<(u64, u32)> = VecDeque::new();
            let mut next = 0u64;
            let mut got = 0u64;
            let mut end: Option<u64> = None;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    while !inflight.is_empty() {
                        let (_, id, _) = self.recv()?;
                        inflight.remove(&id);
                    }
                    return Err(E_CANCEL.into());
                }
                let mut sent = false;
                while inflight.len() < WINDOW {
                    let req = if let Some(p) = pending.pop_front() {
                        p
                    } else if next < size && end.is_none() {
                        let len = (size - next).min(CHUNK as u64) as u32;
                        let r = (next, len);
                        next += len as u64;
                        r
                    } else {
                        break;
                    };
                    let id = self.send(FXP_READ, Pkt::new().bytes(&h).u64(req.0).u32(req.1))?;
                    inflight.insert(id, req);
                    sent = true;
                }
                if sent {
                    self.flush()?;
                }
                if inflight.is_empty() {
                    return Ok(got);
                }
                let (t, id, b) = self.recv()?;
                let (off, len) = inflight.remove(&id).ok_or("sftp: unexpected reply")?;
                if t == FXP_DATA {
                    let data = Rd::new(&b).bytes()?;
                    let n = data.len().min(len as usize);
                    dst.seek(SeekFrom::Start(off)).map_err(io_err)?;
                    dst.write_all(&data[..n]).map_err(io_err)?;
                    got += n as u64;
                    tick(n as u64);
                    if n > 0 && (n as u32) < len {
                        pending.push_back((off + n as u64, len - n as u32));
                    }
                } else if t == FXP_STATUS {
                    let mut r = Rd::new(&b);
                    let code = r.u32()?;
                    if code == ST_EOF {
                        // The file shrank while being read: what's missing doesn't exist.
                        end = Some(end.map_or(off, |e| e.min(off)));
                        pending.retain(|p| p.0 < off);
                    } else {
                        return Err(status_error(code, &r.string().unwrap_or_default()));
                    }
                } else {
                    return Err("sftp: unexpected reply".into());
                }
            }
        })();
        let _ = self.close(&h);
        res
    }
}

fn check_status(t: u8, b: &[u8]) -> Result<(), String> {
    if t != FXP_STATUS {
        return Err("sftp: unexpected reply".into());
    }
    let mut r = Rd::new(b);
    let code = r.u32()?;
    if code == ST_OK {
        return Ok(());
    }
    Err(status_error(code, &r.string().unwrap_or_default()))
}

fn status_of(t: u8, b: &[u8]) -> String {
    match check_status(t, b) {
        Err(e) => e,
        Ok(()) => "sftp: unexpected reply".into(),
    }
}

fn io_err(e: std::io::Error) -> String {
    format!("io: {e}")
}

/// `read` that fills the buffer except at the end (files and pipes return short chunks).
fn read_full(src: &mut dyn Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match src.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

// ---------- remote paths (POSIX, pure) ----------

/// Joins folder and name with a single `/`.
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        return name.to_string();
    }
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Valid name to create on the server: no `/`, no NUL, not `.` or `..`, ≤ 255 bytes.
pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 255 && n != "." && n != ".." && !n.contains('/') && !n.contains('\0')
}

/// Requested path -> path the server understands: empty or `~` = home; `~/x` = home/x.
pub fn expand_home(p: &str, home: &str) -> String {
    let p = p.trim();
    if p.is_empty() || p == "~" {
        return home.to_string();
    }
    if let Some(rest) = p.strip_prefix("~/") {
        return join(home, rest);
    }
    p.to_string()
}

/// `name (1).ext`, `name (2).ext`… the first one `exists` says doesn't exist (for local downloads).
pub fn unique_local(dir: &Path, name: &str, exists: &dyn Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(name);
    if !exists(&first) {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for k in 1..10_000 {
        let p = dir.join(format!("{stem} ({k}){ext}"));
        if !exists(&p) {
            return p;
        }
    }
    dir.join(format!("{stem} ({}){ext}", crate::history::now_secs()))
}

/// Safe local name for a remote file (Windows doesn't allow `<>:"/\|?*` or reserved names).
pub fn local_name(remote_name: &str) -> String {
    let mut s: String = remote_name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
    s = s.trim_end_matches([' ', '.']).to_string();
    if s.is_empty() {
        s = "download".into();
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "LPT1", "LPT2", "LPT3"];
    if reserved.contains(&stem.as_str()) {
        s = format!("_{s}");
    }
    s
}

// ---------- connection (ssh -s sftp) ----------

/// `ssh` arguments for the subsystem: those of `base_args` with `-s` before `--` and `sftp` after the target.
pub fn sftp_args(d: &Dest) -> Vec<String> {
    sftp_args_with(d, false)
}

/// Same, for a call with an in-app login channel (`login`, see sshprompt.rs).
pub fn sftp_args_with(d: &Dest, login: bool) -> Vec<String> {
    let mut a = crate::remote_metrics::base_args_with(d, login);
    let pos = a.iter().position(|x| x == "--").unwrap_or(a.len());
    a.insert(pos, "-s".into());
    a.push("sftp".into());
    a
}

/// ssh error (stderr + code) -> error with a stable prefix.
pub fn ssh_error(stderr: &str, code: Option<i32>) -> String {
    let (k, msg) = classify(stderr, code, false);
    match k {
        Kind::HostKey if stderr.to_ascii_lowercase().contains("remote host identification has changed") => format!("{E_HOSTCHANGED}: {msg}"),
        Kind::HostKey => format!("{E_HOSTKEY}: {msg}"),
        Kind::Auth => format!("{E_AUTH}: {msg}"),
        Kind::Network => format!("{E_NET}: {msg}"),
        _ => {
            let low = stderr.to_ascii_lowercase();
            if low.contains("subsystem request failed") {
                "SFTP is not enabled on this server".into()
            } else {
                msg
            }
        }
    }
}

pub type SshClient = Client<Box<dyn Read + Send>, Box<dyn Write + Send>>;

/// An `ssh` process with its client. Killing the child cuts any operation in progress.
pub struct Conn {
    pub cli: SshClient,
    child: Arc<Mutex<Child>>,
    stderr: Arc<Mutex<String>>,
    err_done: Arc<AtomicBool>,
    pub home: String,
    pub last: Instant,
}

impl Conn {
    /// A connection that never asks anything (BatchMode unless the vault has the secret). For calls nobody is watching:
    /// automatic clean-ups and agents (MCP).
    pub fn open(d: &Dest) -> Result<Conn, String> {
        Self::open_with(d, None)
    }

    /// A connection the user started: password, passphrase and 2FA prompts are answered in an in-app dialog when the
    /// host needs them (sshprompt.rs). Falls back to `open` when no login channel is possible (jump host, old ssh).
    pub fn open_login(d: &Dest) -> Result<Conn, String> {
        d.validate()?;
        Self::open_with(d, crate::sshprompt::ticket_for(d))
    }

    fn open_with(d: &Dest, ticket: Option<crate::sshprompt::Ticket>) -> Result<Conn, String> {
        d.validate()?;
        crate::lifecycle::refuse_if_closing().map_err(|e| e.to_string())?; // no new ssh while Orchestra shuts down
        let mut c = Command::new("ssh");
        match &ticket {
            Some(t) => {
                for (k, v) in t.env() {
                    c.env(k, v);
                }
            }
            None => {
                for (k, v) in build_env(d) {
                    c.env(k, v);
                }
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        c.args(sftp_args_with(d, ticket.is_some())).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(|e| format!("could not run ssh: {e}"))?;
        let stdin: Box<dyn Write + Send> = Box::new(child.stdin.take().ok_or("no stdin")?);
        let stdout: Box<dyn Read + Send> = Box::new(child.stdout.take().ok_or("no stdout")?);
        let err_buf = Arc::new(Mutex::new(String::new()));
        // Set when stderr closes (ssh finished): until then what was read may be partial.
        let err_done = Arc::new(AtomicBool::new(false));
        if let Some(mut se) = child.stderr.take() {
            let (eb, ed) = (err_buf.clone(), err_done.clone());
            std::thread::spawn(move || {
                let mut b = [0u8; 1024];
                while let Ok(n) = se.read(&mut b) {
                    if n == 0 {
                        break;
                    }
                    let mut g = eb.lock();
                    if g.len() < 8192 {
                        g.push_str(&String::from_utf8_lossy(&b[..n]));
                    }
                }
                ed.store(true, Ordering::Relaxed);
            });
        } else {
            err_done.store(true, Ordering::Relaxed);
        }
        let child = Arc::new(Mutex::new(child));
        let ticket = ticket.map(Arc::new);
        if let Some(t) = &ticket {
            let ch = child.clone();
            t.on_kill(move || {
                let _ = ch.lock().kill();
            });
        }
        // Watchdog: if there's no session within 40 s (hung login), the child is killed. Time spent on a login dialog
        // does not count (the dialog has its own timeout, which kills the child too).
        let ready = Arc::new(AtomicBool::new(false));
        {
            let (ch, rd, tk) = (child.clone(), ready.clone(), ticket.clone());
            std::thread::spawn(move || {
                let step = Duration::from_millis(200);
                let mut left = Duration::from_secs(40);
                while !left.is_zero() {
                    if rd.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(step);
                    if !tk.as_ref().is_some_and(|t| t.prompting()) {
                        left = left.saturating_sub(step);
                    }
                }
                let _ = ch.lock().kill();
            });
        }
        let mut cli = Client::new(stdout, stdin);
        let started = cli.init().and_then(|_| cli.realpath("."));
        ready.store(true, Ordering::Relaxed);
        match started {
            Ok(home) => {
                if let Some(t) = &ticket {
                    t.succeeded();
                }
                Ok(Conn { cli, child, stderr: err_buf, err_done, home, last: Instant::now() })
            }
            Err(e) if ticket.as_ref().is_some_and(|t| t.cancelled()) => {
                let _ = wait_code(&child);
                Err(match ticket.as_ref().and_then(|t| t.stop_reason()) {
                    // A question only a terminal answers (a PIN, an expired password…): not a Cancel, Retry would loop.
                    Some("refused") => format!("{E_AUTH}: the server asks for something Orchestra only answers in a terminal"),
                    Some("timeout") => format!("{E_CANCEL}: login timed out"),
                    Some("closed") => why_failed(&child, &err_buf, &err_done, e),
                    _ => format!("{E_CANCEL}: login cancelled"),
                })
            }
            Err(e) => Err(why_failed(&child, &err_buf, &err_done, e)),
        }
    }

    pub fn killer(&self) -> Arc<Mutex<Child>> {
        self.child.clone()
    }

    /// Error of an operation: if it was the pipe (ssh died), what ssh said explains better why.
    pub fn explain(&self, e: String) -> String {
        why_failed(&self.child, &self.stderr, &self.err_done, e)
    }
}

/// A pipe error (`io:`) says little: wait for ssh to finish and read all its stderr, which explains why.
fn why_failed(child: &Arc<Mutex<Child>>, stderr: &Mutex<String>, done: &AtomicBool, e: String) -> String {
    if !e.starts_with("io:") {
        return e;
    }
    let code = wait_code(child);
    let end = Instant::now() + Duration::from_secs(1);
    while !done.load(Ordering::Relaxed) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    let se = stderr.lock().clone();
    if !se.trim().is_empty() {
        return ssh_error(&se, code);
    }
    match code {
        Some(c) => format!("{E_NET}: ssh exited with code {c}"),
        None => format!("{E_NET}: connection lost"),
    }
}

fn wait_code(child: &Arc<Mutex<Child>>) -> Option<i32> {
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        if let Ok(Some(st)) = child.lock().try_wait() {
            return st.code();
        }
        if Instant::now() >= end {
            let _ = child.lock().kill();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        let mut c = self.child.lock();
        let _ = c.kill();
        let _ = c.wait();
    }
}

// ---------- manager (Tauri state) ----------

struct Xfer {
    cancel: Arc<AtomicBool>,
    child: Mutex<Option<Arc<Mutex<Child>>>>,
}

#[derive(Default)]
pub struct Manager {
    conns: Mutex<HashMap<String, Arc<Mutex<Option<Conn>>>>>,
    xfers: Mutex<HashMap<String, Arc<Xfer>>>,
    /// Servers where the user had to TYPE the login (sshprompt.rs): their transfers share one kept connection, one after
    /// another, instead of one new ssh (and one more password or 2FA prompt) per file. Other servers keep parallel transfers.
    lanes: Mutex<HashMap<String, Arc<Mutex<Option<Conn>>>>>,
}

/// A connection unused for longer than this is closed.
const IDLE: Duration = Duration::from_secs(300);

impl Manager {
    /// Runs `f` with the target's live connection (opens it if needed; if it died, retries once).
    pub fn with<T>(&self, d: &Dest, f: impl Fn(&mut Conn) -> Result<T, String>) -> Result<T, String> {
        d.validate()?;
        self.reap();
        let slot = self.conns.lock().entry(d.key()).or_default().clone();
        let mut g = slot.lock();
        for attempt in 0..2 {
            if g.is_none() {
                *g = Some(Conn::open_login(d)?);
            }
            let c = g.as_mut().unwrap();
            c.last = Instant::now();
            match f(c) {
                Ok(v) => return Ok(v),
                Err(e) if e.starts_with("io:") => {
                    let e = c.explain(e);
                    *g = None;
                    if attempt == 1 || !e.starts_with(E_NET) {
                        return Err(e);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Err(format!("{E_NET}: connection lost"))
    }

    fn reap(&self) {
        let now = Instant::now();
        for slot in self.lanes.lock().values() {
            if let Some(mut g) = slot.try_lock() {
                if g.as_ref().is_some_and(|c| now.duration_since(c.last) > IDLE) {
                    *g = None;
                }
            }
        }
        let m = self.conns.lock();
        for slot in m.values() {
            if let Some(mut g) = slot.try_lock() {
                if g.as_ref().is_some_and(|c| now.duration_since(c.last) > IDLE) {
                    *g = None;
                }
            }
        }
    }

    pub fn shutdown(&self) {
        for x in self.xfers.lock().values() {
            x.cancel.store(true, Ordering::Relaxed);
            if let Some(c) = x.child.lock().as_ref() {
                let _ = c.lock().kill();
            }
        }
        self.conns.lock().clear();
        self.lanes.lock().clear();
    }

    fn register(&self, id: &str) -> Arc<Xfer> {
        let x = Arc::new(Xfer { cancel: Arc::new(AtomicBool::new(false)), child: Mutex::new(None) });
        self.xfers.lock().insert(id.to_string(), x.clone());
        x
    }

    pub fn cancel(&self, id: &str) {
        let x = self.xfers.lock().get(id).cloned();
        if let Some(x) = x {
            x.cancel.store(true, Ordering::Relaxed);
            // If it hasn't closed by itself within 3 s (network down), its ssh is killed.
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                if let Some(c) = x.child.lock().as_ref() {
                    let _ = c.lock().kill();
                }
            });
        }
    }
}

// ---------- transfers ----------

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub id: String,
    pub done: u64,
    pub total: u64,
    /// `run` | `done` | `error` | `cancelled`
    pub state: String,
    pub error: Option<String>,
    /// When a download finishes: final local path.
    pub path: Option<String>,
}

/// List of files in a local folder (recursive): (local path, relative path with `/`, size) and relative folders.
pub fn walk_local(root: &Path) -> Result<(Vec<(PathBuf, String, u64)>, Vec<String>), String> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((p, rel)) = stack.pop() {
        let rd = std::fs::read_dir(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        for ent in rd.flatten() {
            if files.len() + dirs.len() > MAX_TREE {
                return Err("too many files".into());
            }
            let name = ent.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(ft) = ent.file_type() else { continue };
            if ft.is_symlink() {
                continue; // local links are not followed
            }
            if ft.is_dir() {
                dirs.push(r.clone());
                stack.push((ent.path(), r));
            } else if ft.is_file() {
                let len = ent.metadata().map(|m| m.len()).unwrap_or(0);
                files.push((ent.path(), r, len));
            }
        }
    }
    dirs.sort();
    Ok((files, dirs))
}

/// Throttled emitter: at most one progress notice every 120 ms (the last one always goes out).
struct Ticker<'a> {
    p: Progress,
    last: Instant,
    emit: &'a mut dyn FnMut(&Progress),
}
impl<'a> Ticker<'a> {
    fn add(&mut self, n: u64) {
        self.p.done += n;
        if self.last.elapsed() >= Duration::from_millis(120) {
            self.last = Instant::now();
            (self.emit)(&self.p);
        }
    }
}

/// Uploads `local` (file or folder) to `remote_dir/name` over a dedicated connection. Blocks until done.
pub fn run_upload(conn: &mut Conn, local: &Path, remote_dir: &str, name: &str, overwrite: bool, cancel: &AtomicBool, emit: &mut dyn FnMut(&Progress), id: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err("invalid name".into());
    }
    let target = join(remote_dir, name);
    let md = std::fs::metadata(local).map_err(|e| format!("{}: {e}", local.display()))?;
    if md.is_dir() {
        let (files, dirs) = walk_local(local)?;
        let total: u64 = files.iter().map(|f| f.2).sum();
        let mut tk = Ticker { p: Progress { id: id.into(), total, state: "run".into(), ..Default::default() }, last: Instant::now(), emit };
        (tk.emit)(&tk.p);
        match conn.cli.stat(&target)? {
            Some(a) if a.is_dir() => {}
            Some(_) => return Err(format!("{E_EXISTS}: {target}")),
            None => conn.cli.mkdir(&target)?,
        }
        for d in &dirs {
            let p = join(&target, d);
            if conn.cli.stat(&p)?.is_none() {
                conn.cli.mkdir(&p)?;
            }
        }
        for (lp, rel, _) in &files {
            let mut f = std::fs::File::open(lp).map_err(|e| format!("{}: {e}", lp.display()))?;
            conn.cli.upload(&mut f, &join(&target, rel), true, cancel, &mut |n| tk.add(n))?;
        }
        return Ok(());
    }
    let mut f = std::fs::File::open(local).map_err(|e| format!("{}: {e}", local.display()))?;
    let mut tk = Ticker { p: Progress { id: id.into(), total: md.len(), state: "run".into(), ..Default::default() }, last: Instant::now(), emit };
    (tk.emit)(&tk.p);
    conn.cli.upload(&mut f, &target, overwrite, cancel, &mut |n| tk.add(n))
}

/// Downloads `remote` to `local_dir` with a unique name. Returns the local path. If it fails or is cancelled, deletes the partial file.
pub fn run_download(conn: &mut Conn, remote: &str, local_dir: &Path, cancel: &AtomicBool, emit: &mut dyn FnMut(&Progress), id: &str) -> Result<PathBuf, String> {
    let a = conn.cli.stat(remote)?.ok_or_else(|| format!("{E_NOFILE}: {remote}"))?;
    if a.is_dir() {
        return Err("folders can't be downloaded yet".into());
    }
    let base = remote.rsplit('/').next().unwrap_or(remote);
    std::fs::create_dir_all(local_dir).map_err(|e| e.to_string())?;
    let path = unique_local(local_dir, &local_name(base), &|p| p.exists());
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut tk = Ticker { p: Progress { id: id.into(), total: a.size.unwrap_or(0), state: "run".into(), ..Default::default() }, last: Instant::now(), emit };
    (tk.emit)(&tk.p);
    let r = conn.cli.download(remote, &mut f, cancel, &mut |n| tk.add(n)).and_then(|_| f.flush().map_err(io_err));
    drop(f);
    match r {
        Ok(()) => Ok(path),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            Err(e)
        }
    }
}

// ---------- Tauri commands ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub path: String,
    pub home: String,
    pub entries: Vec<Entry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatInfo {
    pub exists: bool,
    pub is_dir: bool,
    pub size: u64,
}

#[tauri::command(async)]
pub fn sftp_list(m: tauri::State<'_, Arc<Manager>>, dest: Dest, path: String) -> Result<Listing, String> {
    m.with(&dest, |c| {
        let p = expand_home(&path, &c.home);
        let real = c.cli.realpath(&p)?;
        let entries = c.cli.readdir(&real)?;
        Ok(Listing { path: real, home: c.home.clone(), entries })
    })
}

#[tauri::command(async)]
pub fn sftp_stat(m: tauri::State<'_, Arc<Manager>>, dest: Dest, path: String) -> Result<StatInfo, String> {
    m.with(&dest, |c| {
        Ok(match c.cli.stat(&path)? {
            Some(a) => StatInfo { exists: true, is_dir: a.is_dir(), size: a.size.unwrap_or(0) },
            None => StatInfo { exists: false, is_dir: false, size: 0 },
        })
    })
}

#[tauri::command(async)]
pub fn sftp_mkdir(m: tauri::State<'_, Arc<Manager>>, dest: Dest, dir: String, name: String) -> Result<String, String> {
    if !valid_name(&name) {
        return Err("invalid name".into());
    }
    m.with(&dest, |c| {
        let p = join(&dir, &name);
        if c.cli.lstat(&p)?.is_some() {
            return Err(format!("{E_EXISTS}: {p}"));
        }
        c.cli.mkdir(&p)?;
        Ok(p)
    })
}

#[tauri::command(async)]
pub fn sftp_rename(m: tauri::State<'_, Arc<Manager>>, dest: Dest, dir: String, from: String, to: String) -> Result<(), String> {
    if !valid_name(&from) || !valid_name(&to) {
        return Err("invalid name".into());
    }
    m.with(&dest, |c| {
        let target = join(&dir, &to);
        if c.cli.lstat(&target)?.is_some() {
            return Err(format!("{E_EXISTS}: {target}"));
        }
        c.cli.rename(&join(&dir, &from), &target)
    })
}

#[tauri::command(async)]
pub fn sftp_remove(m: tauri::State<'_, Arc<Manager>>, dest: Dest, dir: String, names: Vec<String>) -> Result<(), String> {
    if names.is_empty() || names.iter().any(|n| !valid_name(n)) {
        return Err("invalid name".into());
    }
    m.with(&dest, |c| {
        let mut count = 0usize;
        for n in &names {
            c.cli.remove_tree(&join(&dir, n), &mut count)?;
        }
        Ok(())
    })
}

/// A complete transfer on the calling thread: dedicated connection, work, final state. `emit` receives every notice.
pub type Job = Box<dyn FnOnce(&mut Conn, &AtomicBool, &mut dyn FnMut(&Progress)) -> Result<Option<String>, String> + Send>;

pub fn run_xfer(m: &Manager, id: &str, dest: &Dest, job: Job, emit: &dyn Fn(&Progress)) -> Progress {
    let x = m.register(id);
    let mut last = Progress { id: id.to_string(), state: "run".into(), ..Default::default() };
    let mut track = |p: &Progress| {
        last = p.clone();
        emit(p);
    };
    let res = if crate::sshprompt::prompted(&dest.key()) {
        // A server with a typed login: the transfers wait their turn on one kept connection (see `lanes`).
        let lane = m.lanes.lock().entry(dest.key()).or_default().clone();
        let mut g = lane.lock();
        if x.cancel.load(Ordering::Relaxed) {
            Err(E_CANCEL.to_string())
        } else {
            let opened = match g.take() {
                Some(c) if !matches!(c.child.lock().try_wait(), Ok(Some(_))) => Ok(c),
                _ => Conn::open_login(dest),
            };
            match opened {
                Err(e) => Err(e),
                Ok(mut conn) => {
                    *x.child.lock() = Some(conn.killer());
                    conn.last = Instant::now();
                    let r = job(&mut conn, &x.cancel, &mut track).map_err(|e| conn.explain(e));
                    // Kept only if it is still good: a cancelled or failed transfer may have left it mid-request.
                    if r.is_ok() && !x.cancel.load(Ordering::Relaxed) {
                        // A late Cancel of THIS transfer must not kill the kept connection under the next one.
                        *x.child.lock() = None;
                        conn.last = Instant::now();
                        *g = Some(conn);
                    }
                    r
                }
            }
        }
    } else {
        match Conn::open_login(dest) {
            Err(e) => Err(e),
            Ok(mut conn) => {
                *x.child.lock() = Some(conn.killer());
                let r = job(&mut conn, &x.cancel, &mut track).map_err(|e| conn.explain(e));
                r
            }
        }
    };
    let cancelled = x.cancel.load(Ordering::Relaxed);
    let mut outcome = last;
    match res {
        Ok(path) => {
            outcome.state = "done".into();
            outcome.done = outcome.done.max(outcome.total);
            outcome.path = path;
        }
        Err(_) if cancelled => outcome.state = "cancelled".into(),
        Err(e) => {
            outcome.state = "error".into();
            outcome.error = Some(e);
        }
    }
    emit(&outcome);
    m.xfers.lock().remove(id);
    outcome
}

/// Launches a transfer on its own thread and connection. Progress arrives through the `sftp-progress` event.
fn spawn_xfer(app: tauri::AppHandle, m: Arc<Manager>, id: String, dest: Dest, job: Job) {
    use tauri::Emitter;
    std::thread::spawn(move || {
        run_xfer(&m, &id, &dest, job, &|p: &Progress| {
            let _ = app.emit("sftp-progress", p.clone());
        });
    });
}

fn xfer_id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[tauri::command]
pub fn sftp_upload(app: tauri::AppHandle, m: tauri::State<'_, Arc<Manager>>, id: String, dest: Dest, local: String, dir: String, name: String, overwrite: bool) -> Result<(), String> {
    dest.validate()?;
    if !xfer_id_ok(&id) || !valid_name(&name) {
        return Err("invalid request".into());
    }
    let id2 = id.clone();
    spawn_xfer(app, m.inner().clone(), id, dest, Box::new(move |c, cancel, emit| {
        run_upload(c, Path::new(&local), &dir, &name, overwrite, cancel, emit, &id2).map(|_| None)
    }));
    Ok(())
}

/// Default downloads folder.
fn downloads(app: &tauri::AppHandle) -> PathBuf {
    use tauri::Manager as _;
    app.path().download_dir().unwrap_or_else(|_| std::env::temp_dir())
}

#[tauri::command]
pub fn sftp_download(app: tauri::AppHandle, m: tauri::State<'_, Arc<Manager>>, id: String, dest: Dest, remote: String, local_dir: Option<String>) -> Result<(), String> {
    dest.validate()?;
    if !xfer_id_ok(&id) || remote.is_empty() {
        return Err("invalid request".into());
    }
    let dir = match local_dir.filter(|s| !s.trim().is_empty()) {
        Some(d) => PathBuf::from(d),
        None => downloads(&app),
    };
    let id2 = id.clone();
    spawn_xfer(app, m.inner().clone(), id, dest, Box::new(move |c, cancel, emit| {
        run_download(c, &remote, &dir, cancel, emit, &id2).map(|p| Some(p.to_string_lossy().into_owned()))
    }));
    Ok(())
}

#[tauri::command]
pub fn sftp_cancel(m: tauri::State<'_, Arc<Manager>>, id: String) {
    m.cancel(&id);
}

#[tauri::command]
pub fn sftp_downloads_dir(app: tauri::AppHandle) -> String {
    downloads(&app).to_string_lossy().into_owned()
}

/// Native dialog to pick files to upload (or a downloads folder with `folder`). Called from Rust: the
/// page needs no plugin permissions.
#[tauri::command(async)]
pub fn sftp_pick(app: tauri::AppHandle, folder: bool) -> Vec<String> {
    use tauri_plugin_dialog::DialogExt;
    let d = app.dialog().file();
    if folder {
        d.blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| vec![p.to_string_lossy().into_owned()]).unwrap_or_default()
    } else {
        d.blocking_pick_files()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    }
}

/// Opens Explorer with the downloaded file selected (or the folder).
#[tauri::command]
pub fn sftp_reveal(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    if !p.is_absolute() || !p.exists() {
        return Err("not found".into());
    }
    let mut c = Command::new("explorer.exe");
    if p.is_file() {
        c.arg(format!("/select,{}", p.display()));
    } else {
        c.arg(&p);
    }
    c.spawn().map(|_| ()).map_err(|e| e.to_string())
}

// ---------- text editor ----------

#[path = "sftp_text.rs"]
pub mod text;

// ---------- files dropped on an SSH pane ----------

#[path = "sftp_drop.rs"]
pub mod dropup;

#[cfg(test)]
#[path = "sftp_tests.rs"]
mod tests;
