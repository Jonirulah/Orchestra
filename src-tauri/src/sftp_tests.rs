// SFTP client tests against a FAKE in-memory server (same v3 protocol as OpenSSH sftp-server):
// out-of-order responses, short reads, paged directories, status errors and cancellation.
// The test against a REAL server (`ssh` + sshd) is `real_server` (ignored: needs ORCH_SFTP_TEST).
use super::*;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

struct PipeR {
    rx: Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}
impl PipeR {
    /// Is there data ready without blocking?
    fn ready(&mut self) -> bool {
        if self.pos < self.buf.len() {
            return true;
        }
        match self.rx.try_recv() {
            Ok(b) => {
                self.buf = b;
                self.pos = 0;
                true
            }
            Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => false,
        }
    }
}
impl Read for PipeR {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(b) => {
                    self.buf = b;
                    self.pos = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}
struct PipeW(Sender<Vec<u8>>);
impl Write for PipeW {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.send(b.to_vec()).map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Clone)]
enum Node {
    Dir,
    File(Vec<u8>),
    /// A symbolic link (only its own lstat is served; it is never followed).
    Link,
}

/// Behaviour switches of the fake server.
#[derive(Clone, Copy)]
struct Fake {
    /// Offers `posix-rename@openssh.com` in VERSION (OpenSSH does).
    posix_rename: bool,
    /// Owner of the files the client creates (the existing ones belong to 1000).
    new_uid: u32,
}
impl Default for Fake {
    fn default() -> Self {
        Fake { posix_rename: false, new_uid: 1000 }
    }
}

/// Fake server. `short` = max bytes per DATA (short reads). The responses of each burst go out IN REVERSE.
/// Creating a file under a folder named `ro` is denied (folder not writable); existing files there can be written.
fn fake_server(fs: HashMap<String, Node>, short: usize, page: usize) -> (Client<PipeR, PipeW>, std::thread::JoinHandle<HashMap<String, Node>>) {
    fake_server_with(fs, short, page, Fake::default())
}

fn fake_server_with(mut fs: HashMap<String, Node>, short: usize, page: usize, opts: Fake) -> (Client<PipeR, PipeW>, std::thread::JoinHandle<HashMap<String, Node>>) {
    let (ctx, srx) = channel::<Vec<u8>>();
    let (stx, crx) = channel::<Vec<u8>>();
    let h = std::thread::spawn(move || {
        let mut r = PipeR { rx: srx, buf: vec![], pos: 0 };
        let mut w = PipeW(stx);
        let mut handles: HashMap<Vec<u8>, (String, usize)> = HashMap::new(); // path, readdir position
        let mut nh = 0u32;
        let mut queued: Vec<Vec<u8>> = vec![];
        // Mode and owner of files that differ from the defaults (0o100644, uid 1000).
        let mut modes: HashMap<String, u32> = HashMap::new();
        let mut owners: HashMap<String, u32> = HashMap::new();
        let send = |q: &mut Vec<Vec<u8>>, t: u8, body: Vec<u8>| {
            let mut b = ((body.len() + 1) as u32).to_be_bytes().to_vec();
            b.push(t);
            b.extend(body);
            q.push(b);
        };
        let status = |id: u32, code: u32, msg: &str| -> Vec<u8> {
            let mut b = id.to_be_bytes().to_vec();
            b.extend(code.to_be_bytes());
            b.extend((msg.len() as u32).to_be_bytes());
            b.extend(msg.as_bytes());
            b.extend(0u32.to_be_bytes());
            b
        };
        // Paths whose last part starts with `drop-2020` are old (2020); everything else is "now" (late 2023).
        let mtime_of = |path: &str| -> u32 { if path.rsplit('/').next().unwrap_or("").starts_with("drop-2020") { 1_600_000_000 } else { 1_700_000_000 } };
        let attrs = |n: &Node, mode: Option<&u32>, uid: Option<&u32>, path: &str| -> Vec<u8> {
            let mut b = (ATTR_SIZE | ATTR_UIDGID | ATTR_PERM | ATTR_TIME).to_be_bytes().to_vec();
            let (size, perm) = match n {
                Node::Dir => (4096u64, *mode.unwrap_or(&(S_IFDIR | 0o755))),
                Node::File(d) => (d.len() as u64, *mode.unwrap_or(&0o100644)),
                Node::Link => (10u64, S_IFLNK | 0o777),
            };
            b.extend(size.to_be_bytes());
            b.extend(uid.copied().unwrap_or(1000).to_be_bytes());
            b.extend(1000u32.to_be_bytes());
            b.extend(perm.to_be_bytes());
            b.extend(mtime_of(path).to_be_bytes());
            b.extend(mtime_of(path).to_be_bytes());
            b
        };
        let s = |x: &str| -> Vec<u8> {
            let mut b = (x.len() as u32).to_be_bytes().to_vec();
            b.extend(x.as_bytes());
            b
        };
        loop {
            let mut hdr = [0u8; 4];
            if r.read_exact(&mut hdr).is_err() {
                break;
            }
            let n = u32::from_be_bytes(hdr) as usize;
            let mut p = vec![0u8; n];
            if r.read_exact(&mut p).is_err() {
                break;
            }
            let t = p[0];
            if t == FXP_INIT {
                let mut b = 3u32.to_be_bytes().to_vec();
                if opts.posix_rename {
                    b.extend(s("posix-rename@openssh.com"));
                    b.extend(s("1"));
                }
                send(&mut queued, FXP_VERSION, b);
            } else {
                let mut rd = Rd::new(&p[1..]);
                let id = rd.u32().unwrap();
                let idb = id.to_be_bytes().to_vec();
                match t {
                    FXP_REALPATH => {
                        let path = rd.string().unwrap();
                        let real = if path == "." { "/home/u".to_string() } else { path.trim_end_matches('/').to_string() };
                        if fs.contains_key(&real) {
                            let mut b = idb.clone();
                            b.extend(1u32.to_be_bytes());
                            b.extend(s(&real));
                            b.extend(s(&real));
                            b.extend(0u32.to_be_bytes());
                            send(&mut queued, FXP_NAME, b);
                        } else {
                            send(&mut queued, FXP_STATUS, status(id, ST_NO_SUCH_FILE, "No such file"));
                        }
                    }
                    FXP_STAT | FXP_LSTAT => {
                        let path = rd.string().unwrap();
                        // A `ghost` file appears between a check and the write: the first stat says there is none, an exclusive
                        // open (and a later lstat) finds it.
                        // A `dangling` path is a symlink to nothing (until something is written through it, i.e. while it holds
                        // "old"): lstat sees the link, stat finds no file.
                        let dangling = path.contains("dangling") && matches!(fs.get(&path), Some(Node::File(d)) if d == b"old");
                        match fs.get(&path).filter(|_| !(t == FXP_STAT && (path.contains("ghost") || dangling))) {
                            Some(nd) => {
                                let mut b = idb.clone();
                                // A `swapped` file was replaced by a symlink to a file: lstat sees the link, stat the file.
                                let nd = if t == FXP_LSTAT && (path.contains("swapped") || path.contains("dangling")) { &Node::Link } else { nd };
                                b.extend(attrs(nd, modes.get(&path), owners.get(&path), &path));
                                send(&mut queued, FXP_ATTRS, b);
                            }
                            None => send(&mut queued, FXP_STATUS, status(id, ST_NO_SUCH_FILE, "No such file")),
                        }
                    }
                    FXP_OPENDIR | FXP_OPEN => {
                        let path = rd.string().unwrap();
                        let ok = if t == FXP_OPENDIR {
                            matches!(fs.get(&path), Some(Node::Dir))
                        } else {
                            let fl = rd.u32().unwrap();
                            let a = rd.attrs().unwrap();
                            let ro = path.contains("/ro/") && !fs.contains_key(&path);
                            if fl & FLAG_WRITE != 0 {
                                if (fl & FLAG_EXCL != 0 && fs.contains_key(&path)) || ro {
                                    false
                                } else {
                                    if !fs.contains_key(&path) {
                                        if let Some(m) = a.perm {
                                            modes.insert(path.clone(), 0o100000 | (m & 0o7777));
                                        }
                                        if opts.new_uid != 1000 {
                                            owners.insert(path.clone(), opts.new_uid);
                                        }
                                    }
                                    if fl & FLAG_TRUNC != 0 || !fs.contains_key(&path) {
                                        fs.insert(path.clone(), Node::File(vec![]));
                                    }
                                    true
                                }
                            } else {
                                matches!(fs.get(&path), Some(Node::File(_)))
                            }
                        };
                        if t == FXP_OPEN && path.contains("quota") {
                            send(&mut queued, FXP_STATUS, status(id, 4, "Disk quota exceeded"));
                        } else if !ok && t == FXP_OPEN && path.contains("/ro/") {
                            send(&mut queued, FXP_STATUS, status(id, ST_PERMISSION_DENIED, "Permission denied"));
                        } else if ok {
                            nh += 1;
                            let hd = format!("h{nh}").into_bytes();
                            handles.insert(hd.clone(), (path, 0));
                            let mut b = idb.clone();
                            b.extend((hd.len() as u32).to_be_bytes());
                            b.extend(hd);
                            send(&mut queued, FXP_HANDLE, b);
                        } else {
                            send(&mut queued, FXP_STATUS, status(id, ST_NO_SUCH_FILE, "No such file"));
                        }
                    }
                    FXP_READDIR => {
                        let hd = rd.bytes().unwrap().to_vec();
                        let (dir, pos) = handles.get(&hd).cloned().unwrap();
                        let mut kids: Vec<(String, Node)> = fs
                            .iter()
                            .filter(|(k, _)| k.starts_with(&format!("{dir}/")) && !k[dir.len() + 1..].contains('/'))
                            .map(|(k, v)| (k[dir.len() + 1..].to_string(), v.clone()))
                            .collect();
                        kids.sort_by(|a, b| a.0.cmp(&b.0));
                        if pos == 0 {
                            kids.insert(0, (".".into(), Node::Dir));
                            kids.insert(1, ("..".into(), Node::Dir));
                        } else {
                            kids.insert(0, (".".into(), Node::Dir));
                            kids.insert(1, ("..".into(), Node::Dir));
                        }
                        let slice: Vec<_> = kids.iter().skip(pos).take(page).cloned().collect();
                        if slice.is_empty() {
                            send(&mut queued, FXP_STATUS, status(id, ST_EOF, "EOF"));
                        } else {
                            handles.get_mut(&hd).unwrap().1 = pos + slice.len();
                            let mut b = idb.clone();
                            b.extend((slice.len() as u32).to_be_bytes());
                            for (name, nd) in &slice {
                                let full = format!("{dir}/{name}");
                                b.extend(s(name));
                                b.extend(s(&format!("-rw-r--r-- 1 u u 0 Jan 1 00:00 {name}")));
                                b.extend(attrs(nd, modes.get(&full), owners.get(&full), &full));
                            }
                            send(&mut queued, FXP_NAME, b);
                        }
                    }
                    FXP_READ => {
                        let hd = rd.bytes().unwrap().to_vec();
                        let off = rd.u64().unwrap() as usize;
                        let len = rd.u32().unwrap() as usize;
                        let path = handles[&hd].0.clone();
                        let Some(Node::File(d)) = fs.get(&path) else { panic!() };
                        if off >= d.len() {
                            send(&mut queued, FXP_STATUS, status(id, ST_EOF, "EOF"));
                        } else {
                            let end = d.len().min(off + len.min(short));
                            let mut b = idb.clone();
                            b.extend(((end - off) as u32).to_be_bytes());
                            b.extend(&d[off..end]);
                            send(&mut queued, FXP_DATA, b);
                        }
                    }
                    FXP_WRITE => {
                        let hd = rd.bytes().unwrap().to_vec();
                        let off = rd.u64().unwrap() as usize;
                        let data = rd.bytes().unwrap().to_vec();
                        let path = handles[&hd].0.clone();
                        if path.contains("full") {
                            send(&mut queued, FXP_STATUS, status(id, 4, "No space left on device"));
                        } else if let Some(Node::File(d)) = fs.get_mut(&path) {
                            if d.len() < off + data.len() {
                                d.resize(off + data.len(), 0);
                            }
                            d[off..off + data.len()].copy_from_slice(&data);
                            send(&mut queued, FXP_STATUS, status(id, ST_OK, ""));
                        } else {
                            send(&mut queued, FXP_STATUS, status(id, ST_OK, ""));
                        }
                    }
                    FXP_CLOSE => {
                        let hd = rd.bytes().unwrap().to_vec();
                        handles.remove(&hd);
                        send(&mut queued, FXP_STATUS, status(id, ST_OK, ""));
                    }
                    FXP_MKDIR => {
                        let path = rd.string().unwrap();
                        let a = rd.attrs().unwrap();
                        if fs.contains_key(&path) {
                            send(&mut queued, FXP_STATUS, status(id, 4, "Failure"));
                        } else {
                            if let Some(m) = a.perm {
                                modes.insert(path.clone(), S_IFDIR | (m & 0o7777));
                            }
                            if opts.new_uid != 1000 {
                                owners.insert(path.clone(), opts.new_uid);
                            }
                            fs.insert(path, Node::Dir);
                            send(&mut queued, FXP_STATUS, status(id, ST_OK, ""));
                        }
                    }
                    FXP_REMOVE | FXP_RMDIR => {
                        let path = rd.string().unwrap();
                        let has_kids = fs.keys().any(|k| k.starts_with(&format!("{path}/")));
                        let ok = match fs.get(&path) {
                            Some(Node::Dir) => t == FXP_RMDIR && !has_kids,
                            Some(Node::File(_)) | Some(Node::Link) => t == FXP_REMOVE,
                            None => false,
                        };
                        if ok {
                            fs.remove(&path);
                            modes.remove(&path);
                            owners.remove(&path);
                            send(&mut queued, FXP_STATUS, status(id, ST_OK, ""));
                        } else if path.contains("locked") {
                            send(&mut queued, FXP_STATUS, status(id, ST_PERMISSION_DENIED, "Permission denied"));
                        } else {
                            send(&mut queued, FXP_STATUS, status(id, 4, "Failure"));
                        }
                    }
                    FXP_RENAME | FXP_EXTENDED => {
                        // Plain RENAME refuses an existing target (OpenSSH: link + unlink); posix-rename replaces it.
                        let posix = t == FXP_EXTENDED;
                        if posix && rd.string().unwrap() != "posix-rename@openssh.com" {
                            send(&mut queued, FXP_STATUS, status(id, 8, "Unsupported"));
                        } else {
                            let a = rd.string().unwrap();
                            let b2 = rd.string().unwrap();
                            if !fs.contains_key(&a) {
                                send(&mut queued, FXP_STATUS, status(id, ST_NO_SUCH_FILE, "No such file"));
                            } else if (!posix && fs.contains_key(&b2)) || b2.contains("locked") {
                                send(&mut queued, FXP_STATUS, status(id, 4, "Failure"));
                            } else {
                                let nd = fs.remove(&a).unwrap();
                                fs.insert(b2.clone(), nd);
                                modes.remove(&b2);
                                owners.remove(&b2);
                                if let Some(m) = modes.remove(&a) {
                                    modes.insert(b2.clone(), m);
                                }
                                if let Some(u) = owners.remove(&a) {
                                    owners.insert(b2, u);
                                }
                                send(&mut queued, FXP_STATUS, status(id, ST_OK, ""));
                            }
                        }
                    }
                    FXP_FSTAT | FXP_FSETSTAT => {
                        let hd = rd.bytes().unwrap().to_vec();
                        let path = handles[&hd].0.clone();
                        if t == FXP_FSTAT {
                            let mut b = idb.clone();
                            b.extend(attrs(&fs[&path], modes.get(&path), owners.get(&path), &path));
                            send(&mut queued, FXP_ATTRS, b);
                        } else if path.contains("nochmod") {
                            send(&mut queued, FXP_STATUS, status(id, ST_PERMISSION_DENIED, "Operation not permitted"));
                        } else {
                            if let Some(m) = rd.attrs().unwrap().perm {
                                modes.insert(path, 0o100000 | (m & 0o7777));
                            }
                            send(&mut queued, FXP_STATUS, status(id, ST_OK, ""));
                        }
                    }
                    FXP_SETSTAT => {
                        let path = rd.string().unwrap();
                        let a = rd.attrs().unwrap();
                        match (fs.get(&path), a.perm) {
                            (Some(Node::File(_)), Some(m)) => {
                                modes.insert(path, 0o100000 | (m & 0o7777));
                                send(&mut queued, FXP_STATUS, status(id, ST_OK, ""));
                            }
                            (Some(Node::Dir), Some(m)) if !path.contains("nochmod") => {
                                modes.insert(path, S_IFDIR | (m & 0o7777));
                                send(&mut queued, FXP_STATUS, status(id, ST_OK, ""));
                            }
                            (Some(_), _) => send(&mut queued, FXP_STATUS, status(id, ST_OK, "")),
                            (None, _) => send(&mut queued, FXP_STATUS, status(id, ST_NO_SUCH_FILE, "No such file")),
                        }
                    }
                    _ => send(&mut queued, FXP_STATUS, status(id, 8, "Unsupported")),
                }
            }
            if !r.ready() {
                for b in queued.drain(..).rev() {
                    if w.write_all(&b).is_err() {
                        return fs;
                    }
                }
            }
        }
        fs
    });
    (Client::new(PipeR { rx: crx, buf: vec![], pos: 0 }, PipeW(ctx)), h)
}

fn base_fs() -> HashMap<String, Node> {
    let mut fs = HashMap::new();
    fs.insert("/home/u".into(), Node::Dir);
    fs.insert("/home/u/docs".into(), Node::Dir);
    fs.insert("/home/u/docs/a b.txt".into(), Node::File(b"data".to_vec()));
    fs.insert("/home/u/z.bin".into(), Node::File(vec![7; 100]));
    fs.insert("/home/u/.hidden".into(), Node::File(vec![]));
    fs
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 31 % 251) as u8).collect()
}

#[test]
fn init_realpath_and_readdir_in_pages() {
    let (mut c, _h) = fake_server(base_fs(), usize::MAX, 2);
    assert_eq!(c.init().unwrap(), 3);
    assert_eq!(c.realpath(".").unwrap(), "/home/u");
    let mut e = c.readdir("/home/u").unwrap();
    e.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<_> = e.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, [".hidden", "docs", "z.bin"]);
    assert!(e[1].is_dir);
    assert_eq!(e[2].size, 100);
    assert_eq!(e[2].perm & 0o777, 0o644);
    assert_eq!(e[2].mtime, 1_700_000_000);
}

#[test]
fn stat_missing_is_none_and_errors_are_prefixed() {
    let (mut c, _h) = fake_server(base_fs(), usize::MAX, 50);
    c.init().unwrap();
    assert!(c.stat("/nope").unwrap().is_none());
    assert!(c.stat("/home/u/docs").unwrap().unwrap().is_dir());
    let e = c.readdir("/nope").unwrap_err();
    assert!(e.starts_with(E_NOFILE), "{e}");
    let mut fs = base_fs();
    fs.insert("/home/u/locked".into(), Node::Dir);
    fs.insert("/home/u/locked/x".into(), Node::File(vec![]));
    let (mut c, _h) = fake_server(fs, usize::MAX, 50);
    c.init().unwrap();
    let e = c.rmdir("/home/u/locked").unwrap_err();
    assert!(e.starts_with(E_DENIED), "{e}");
}

#[test]
fn upload_pipelined_roundtrip_out_of_order() {
    let (mut c, h) = fake_server(base_fs(), usize::MAX, 50);
    c.init().unwrap();
    let data = pattern(CHUNK as usize * 70 + 123); // more than the window: several bursts
    let mut acked = 0u64;
    let cancel = AtomicBool::new(false);
    c.upload(&mut &data[..], "/home/u/up.bin", false, &cancel, &mut |n| acked += n).unwrap();
    assert_eq!(acked, data.len() as u64);
    // Without overwriting: it already exists.
    let e = c.upload(&mut &b"x"[..], "/home/u/up.bin", false, &cancel, &mut |_| {}).unwrap_err();
    assert!(e.starts_with(E_EXISTS), "{e}");
    // Overwriting truncates.
    c.upload(&mut &b"short"[..], "/home/u/z.bin", true, &cancel, &mut |_| {}).unwrap();
    drop(c);
    let fs = h.join().unwrap();
    match &fs["/home/u/up.bin"] {
        Node::File(d) => assert!(d == &data),
        _ => panic!(),
    }
    match &fs["/home/u/z.bin"] {
        Node::File(d) => assert_eq!(d, b"short"),
        _ => panic!(),
    }
}

#[test]
fn download_with_short_reads_and_reordering() {
    let mut fs = base_fs();
    let data = pattern(CHUNK as usize * 3 + 999);
    fs.insert("/home/u/big".into(), Node::File(data.clone()));
    // Each DATA carries at most 10 000 bytes: the client has to ask for the rest.
    let (mut c, _h) = fake_server(fs, 10_000, 50);
    c.init().unwrap();
    let mut out = std::io::Cursor::new(Vec::new());
    let mut ticks = 0u64;
    let cancel = AtomicBool::new(false);
    let n = c.download("/home/u/big", &mut out, &cancel, &mut |k| ticks += k).unwrap();
    assert_eq!(n, data.len() as u64);
    assert_eq!(ticks, n);
    assert!(out.into_inner() == data);
    // Empty file.
    let mut out = std::io::Cursor::new(Vec::new());
    assert_eq!(c.download("/home/u/.hidden", &mut out, &cancel, &mut |_| {}).unwrap(), 0);
}

#[test]
fn cancelled_upload_removes_partial_file() {
    let (mut c, h) = fake_server(base_fs(), usize::MAX, 50);
    c.init().unwrap();
    let data = pattern(CHUNK as usize * 200);
    let cancel = AtomicBool::new(false);
    let mut acked = 0u64;
    let e = c
        .upload(&mut &data[..], "/home/u/part.bin", true, &cancel, &mut |n| {
            acked += n;
            if acked > CHUNK as u64 * 10 {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap_err();
    assert_eq!(e, E_CANCEL);
    // The channel is still healthy after cancelling.
    assert!(c.stat("/home/u/part.bin").unwrap().is_none());
    drop(c);
    assert!(!h.join().unwrap().contains_key("/home/u/part.bin"));
}

#[test]
fn mkdir_rename_remove_tree() {
    let (mut c, h) = fake_server(base_fs(), usize::MAX, 1);
    c.init().unwrap();
    c.mkdir("/home/u/new folder").unwrap();
    c.upload(&mut &b"1"[..], "/home/u/new folder/año «1».txt", false, &AtomicBool::new(false), &mut |_| {}).unwrap();
    c.mkdir("/home/u/new folder/sub").unwrap();
    c.upload(&mut &b"2"[..], "/home/u/new folder/sub/x", false, &AtomicBool::new(false), &mut |_| {}).unwrap();
    c.rename("/home/u/docs/a b.txt", "/home/u/docs/c'd.txt").unwrap();
    let mut n = 0;
    c.remove_tree("/home/u/new folder", &mut n).unwrap();
    assert_eq!(n, 3);
    drop(c);
    let fs = h.join().unwrap();
    assert!(!fs.keys().any(|k| k.starts_with("/home/u/new")));
    assert!(fs.contains_key("/home/u/docs/c'd.txt"));
}

#[test]
fn pure_paths() {
    assert_eq!(join("/", "a"), "/a");
    assert_eq!(join("/home/u", "a b"), "/home/u/a b");
    assert_eq!(expand_home("", "/h"), "/h");
    assert_eq!(expand_home("~", "/h"), "/h");
    assert_eq!(expand_home("~/x y", "/h"), "/h/x y");
    assert_eq!(expand_home(" /etc ", "/h"), "/etc");
    assert!(valid_name("año «1».txt"));
    assert!(!valid_name("a/b") && !valid_name("..") && !valid_name("") && !valid_name("a\0"));
    assert_eq!(local_name("a:b?.txt"), "a_b_.txt");
    assert_eq!(local_name("con.txt"), "_con.txt");
    assert_eq!(local_name("x. "), "x");
    let taken = ["/d/f.txt", "/d/f (1).txt"];
    let p = unique_local(Path::new("/d"), "f.txt", &|p| taken.iter().any(|t| Path::new(t) == p));
    assert_eq!(p, Path::new("/d").join("f (2).txt"));
    let p = unique_local(Path::new("/d"), ".bashrc", &|p| p == Path::new("/d").join(".bashrc"));
    assert_eq!(p, Path::new("/d").join(".bashrc (1)"));
}

#[test]
fn ssh_args_use_subsystem_and_keep_security_options() {
    let d = Dest { user: Some("u".into()), host: "h.example".into(), port: 2222, jump: Some("j@bastion".into()), secret_key: Some("host:1".into()), ..Default::default() };
    let a = sftp_args(&d);
    let dd = a.iter().position(|x| x == "--").unwrap();
    assert_eq!(a[dd - 1], "-s");
    assert_eq!(&a[dd + 1..], ["u@h.example", "sftp"]);
    assert!(a.windows(2).any(|w| w[0] == "-o" && w[1] == "StrictHostKeyChecking=yes"));
    assert!(a.windows(2).any(|w| w[0] == "-J" && w[1] == "j@bastion"));
    assert!(a.windows(2).any(|w| w[0] == "-p" && w[1] == "2222"));
    // The secret never goes in the arguments.
    assert!(!a.iter().any(|x| x.contains("host:1")));
    assert!(ssh_error("Host key verification failed.", Some(255)).starts_with(E_HOSTKEY));
    // A CHANGED key is its own error: the drawer must not suggest opening a terminal to accept it.
    let changed = "@@@@@@@@@@@
@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @
@@@@@@@@@@@
Host key verification failed.";
    assert!(ssh_error(changed, Some(255)).starts_with(E_HOSTCHANGED));
    assert!(!ssh_error("Host key verification failed.", Some(255)).starts_with(E_HOSTCHANGED));
    assert!(ssh_error("u@h: Permission denied (publickey).", Some(255)).starts_with(E_AUTH));
    assert!(ssh_error("ssh: connect to host h port 22: Connection refused", Some(255)).starts_with(E_NET));
    assert_eq!(ssh_error("subsystem request failed on channel 0", Some(1)), "SFTP is not enabled on this server");
}

#[test]
fn walk_local_tree() {
    let root = std::env::temp_dir().join(format!("orch-sftp-walk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    std::fs::write(root.join("x.txt"), b"12").unwrap();
    std::fs::write(root.join("a/b/y"), b"345").unwrap();
    let (mut files, dirs) = walk_local(&root).unwrap();
    files.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(dirs, ["a", "a/b"]);
    assert_eq!(files.iter().map(|f| (f.1.as_str(), f.2)).collect::<Vec<_>>(), [("a/b/y", 3), ("x.txt", 2)]);
    let _ = std::fs::remove_dir_all(&root);
}

/// Test against a REAL server with the system `ssh`. `ORCH_SFTP_TEST=user@host:port:key_path`.
/// Lists, uploads 50 MB with progress, cancels an upload, downloads and compares bytes, renames, deletes, new folder and
/// names with spaces and accents.
#[test]
#[ignore]
fn real_server() {
    let spec = std::env::var("ORCH_SFTP_TEST").expect("ORCH_SFTP_TEST");
    let mut it = spec.splitn(4, ':');
    let (uh, port, key) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap().to_string() + &it.next().map(|r| format!(":{r}")).unwrap_or_default());
    let (user, host) = uh.split_once('@').unwrap();
    let d = Dest { user: Some(user.into()), host: host.into(), port: port.parse().unwrap(), identity: Some(key), identities_only: true, ..Default::default() };
    let t0 = Instant::now();
    let mut c = Conn::open(&d).expect("open");
    eprintln!("connected in {:?}; home={}", t0.elapsed(), c.home);
    let root = join(&c.home, "orch test ñandú");
    let mut n = 0;
    let _ = c.cli.remove_tree(&root, &mut n);
    c.cli.mkdir(&root).unwrap();
    let local = std::env::temp_dir().join("orch-sftp-50m.bin");
    let data = pattern(50 * 1024 * 1024 + 17);
    std::fs::write(&local, &data).unwrap();
    let cancel = AtomicBool::new(false);
    let mut events = 0;
    let t = Instant::now();
    run_upload(&mut c, &local, &root, "big año.bin", false, &cancel, &mut |_| events += 1, "t1").unwrap();
    let up = t.elapsed();
    eprintln!("uploaded 50 MB in {:?} ({:.1} MB/s), {events} progress notices", up, 50.0 / up.as_secs_f64());
    assert!(events > 3);
    // Cancel halfway.
    let cancel2 = AtomicBool::new(false);
    let mut seen = 0u64;
    let e = {
        let mut f = std::fs::File::open(&local).unwrap();
        c.cli.upload(&mut f, &join(&root, "cancelled.bin"), true, &cancel2, &mut |k| {
            seen += k;
            if seen > 5 * 1024 * 1024 {
                cancel2.store(true, Ordering::Relaxed);
            }
        })
    };
    assert_eq!(e.unwrap_err(), E_CANCEL);
    assert!(c.cli.stat(&join(&root, "cancelled.bin")).unwrap().is_none(), "the partial file is deleted");
    // Download and compare.
    let ddir = std::env::temp_dir().join("orch-sftp-dl");
    let _ = std::fs::remove_dir_all(&ddir);
    let t = Instant::now();
    let p = run_download(&mut c, &join(&root, "big año.bin"), &ddir, &cancel, &mut |_| {}, "t2").unwrap();
    eprintln!("downloaded 50 MB in {:?}", t.elapsed());
    assert!(std::fs::read(&p).unwrap() == data);
    // Operations.
    c.cli.mkdir(&join(&root, "new folder")).unwrap();
    c.cli.rename(&join(&root, "big año.bin"), &join(&root, "new folder/renamed 'with' quotes.bin")).unwrap();
    let ls = c.cli.readdir(&join(&root, "new folder")).unwrap();
    assert_eq!(ls.len(), 1);
    assert_eq!(ls[0].name, "renamed 'with' quotes.bin");
    assert_eq!(ls[0].size, data.len() as u64);
    let mut n = 0;
    c.cli.remove_tree(&root, &mut n).unwrap();
    assert!(c.cli.stat(&root).unwrap().is_none());
    // The same as the Tauri commands do (manager + thread + cancel from another thread), without AppHandle.
    let m = Arc::new(Manager::default());
    let events = Arc::new(Mutex::new(Vec::<Progress>::new()));
    let (ev2, local2, root2) = (events.clone(), local.clone(), root.clone());
    let outcome = run_xfer(&m, "x1", &d, Box::new(move |c, cancel, emit| {
        c.cli.mkdir(&root2)?;
        run_upload(c, &local2, &root2, "via manager.bin", false, cancel, emit, "x1").map(|_| None)
    }), &|p| ev2.lock().push(p.clone()));
    assert_eq!(outcome.state, "done", "{:?}", outcome.error);
    assert_eq!(outcome.done, data.len() as u64);
    assert!(events.lock().len() > 3);
    let m2 = m.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        m2.cancel("x2");
    });
    let local3 = local.clone();
    let root3 = root.clone();
    let outcome = run_xfer(&m, "x2", &d, Box::new(move |c, cancel, emit| run_upload(c, &local3, &root3, "cancelled2.bin", false, cancel, emit, "x2").map(|_| None)), &|_| {});
    canceller.join().unwrap();
    assert_eq!(outcome.state, "cancelled");
    assert!(m.xfers.lock().is_empty());
    let mut c = Conn::open(&d).unwrap();
    assert!(c.cli.stat(&join(&root, "cancelled2.bin")).unwrap().is_none());
    let mut n = 0;
    c.cli.remove_tree(&root, &mut n).unwrap();
    // Negative: a target without a server gives a readable error (doesn't hang).
    let bad = Dest { port: 1, ..d.clone() };
    let outcome = run_xfer(&m, "x3", &bad, Box::new(|_, _, _| Ok(None)), &|_| {});
    assert_eq!(outcome.state, "error");
    assert!(outcome.error.as_deref().unwrap_or("").starts_with(E_NET), "{:?}", outcome.error);
    let _ = std::fs::remove_file(&local);
    let _ = std::fs::remove_dir_all(&ddir);
}

// ---------- text editor (sftp_text.rs) ----------

use super::text::{decode_text, encode_text, parent_dir, path_tag, sha256_hex, temp_name, valid_text_path, SaveOpts, MAX_TEXT};
use std::cell::Cell;

fn text_fs() -> HashMap<String, Node> {
    let mut fs = base_fs();
    fs.insert("/home/u/conf.ini".into(), Node::File(b"a=1\r\nb=2\r\n".to_vec()));
    fs.insert("/home/u/bom.txt".into(), Node::File(b"\xEF\xBB\xBFhola".to_vec()));
    fs.insert("/home/u/ro".into(), Node::Dir);
    fs.insert("/home/u/ro/app.conf".into(), Node::File(b"old".to_vec()));
    fs.insert("/home/u/locked.txt".into(), Node::File(b"old".to_vec()));
    fs
}

fn file_of(fs: &HashMap<String, Node>, p: &str) -> Vec<u8> {
    match &fs[p] {
        Node::File(d) => d.clone(),
        _ => panic!("{p} is not a file"),
    }
}

fn no_temp_left(fs: &HashMap<String, Node>) {
    let left: Vec<_> = fs.keys().filter(|k| k.contains(".orchestra-")).collect();
    assert!(left.is_empty(), "temporary files left: {left:?}");
}

#[test]
fn text_read_decodes_and_refuses_what_it_cannot_edit() {
    let mut fs = text_fs();
    fs.insert("/home/u/bin".into(), Node::File(b"ab\0cd".to_vec()));
    fs.insert("/home/u/latin1.txt".into(), Node::File(b"caf\xE9".to_vec()));
    fs.insert("/home/u/exact".into(), Node::File(vec![b'a'; MAX_TEXT as usize]));
    fs.insert("/home/u/big".into(), Node::File(vec![b'a'; MAX_TEXT as usize + 1]));
    let (mut c, _h) = fake_server(fs, usize::MAX, 50);
    c.init().unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    assert_eq!((t.path.as_str(), t.text.as_str(), t.bom, t.size), ("/home/u/conf.ini", "a=1\r\nb=2\r\n", false, 10));
    assert_eq!(t.sha256, sha256_hex(b"a=1\r\nb=2\r\n"));
    let b = c.read_text("/home/u/bom.txt").unwrap();
    assert_eq!((b.text.as_str(), b.bom), ("hola", true));
    assert_eq!(b.sha256, sha256_hex(b"\xEF\xBB\xBFhola"), "the hash covers the bytes on disk, BOM included");
    assert_eq!(c.read_text("/home/u/exact").unwrap().size, MAX_TEXT);
    for (p, code) in [("/home/u/bin", E_BINARY), ("/home/u/latin1.txt", E_NOTUTF8), ("/home/u/big", E_TOOBIG), ("/home/u/docs", E_NOTFILE), ("/home/u/nope", E_NOFILE)] {
        let e = c.read_text(p).unwrap_err();
        assert!(e.starts_with(code), "{p}: {e}");
    }
}

#[test]
fn text_save_atomic_keeps_mode_and_leaves_no_temp() {
    let (mut c, h) = fake_server_with(text_fs(), usize::MAX, 50, Fake { posix_rename: true, ..Default::default() });
    c.init().unwrap();
    c.setstat_perm("/home/u/conf.ini", 0o4755).unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    let saved = c.write_text(&t.path, b"a=9\r\n", Some(&t.sha256), false, ".conf.ini.orchestra-00000001.tmp").unwrap();
    assert_eq!(saved.size, 5);
    assert_eq!(saved.sha256, sha256_hex(b"a=9\r\n"));
    let a = c.stat("/home/u/conf.ini").unwrap().unwrap();
    assert_eq!(a.perm.unwrap() & 0o7777, 0o4755, "the original mode (setuid included) is kept");
    drop(c);
    let fs = h.join().unwrap();
    assert_eq!(file_of(&fs, "/home/u/conf.ini"), b"a=9\r\n");
    no_temp_left(&fs);
}

#[test]
fn text_save_writes_in_place_without_posix_rename() {
    // Plain RENAME never overwrites (OpenSSH), so without the extension the only way is truncate + write.
    let (mut c, h) = fake_server(text_fs(), usize::MAX, 50);
    c.init().unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    c.write_text(&t.path, b"new", Some(&t.sha256), false, ".conf.ini.orchestra-00000002.tmp").unwrap();
    drop(c);
    let fs = h.join().unwrap();
    assert_eq!(file_of(&fs, "/home/u/conf.ini"), b"new");
    no_temp_left(&fs);
}

#[test]
fn text_save_falls_back_in_place_when_folder_is_read_only_or_owner_differs() {
    let (mut c, h) = fake_server_with(text_fs(), usize::MAX, 50, Fake { posix_rename: true, ..Default::default() });
    c.init().unwrap();
    let t = c.read_text("/home/u/ro/app.conf").unwrap();
    c.write_text(&t.path, b"new", Some(&t.sha256), false, ".app.conf.orchestra-00000003.tmp").unwrap();
    drop(c);
    let fs = h.join().unwrap();
    assert_eq!(file_of(&fs, "/home/u/ro/app.conf"), b"new");
    no_temp_left(&fs);
    // The temporary file would belong to someone else (uid 0 here): the file keeps its owner.
    let (mut c, h) = fake_server_with(text_fs(), usize::MAX, 50, Fake { posix_rename: true, new_uid: 0 });
    c.init().unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    c.write_text(&t.path, b"mine", Some(&t.sha256), false, ".conf.ini.orchestra-00000004.tmp").unwrap();
    assert_eq!(c.stat("/home/u/conf.ini").unwrap().unwrap().uid, Some(1000));
    drop(c);
    let fs = h.join().unwrap();
    assert_eq!(file_of(&fs, "/home/u/conf.ini"), b"mine");
    no_temp_left(&fs);
}

#[test]
fn text_save_detects_changes_and_deletion_and_force_overwrites() {
    let (mut c, h) = fake_server_with(text_fs(), usize::MAX, 50, Fake { posix_rename: true, ..Default::default() });
    c.init().unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    // Someone else changes it meanwhile (same size: only the content tells).
    c.upload(&mut &b"a=1\r\nb=3\r\n"[..], "/home/u/conf.ini", true, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let e = c.write_text(&t.path, b"mine", Some(&t.sha256), false, ".conf.ini.orchestra-00000005.tmp").unwrap_err();
    assert!(e.starts_with(E_CHANGED), "{e}");
    c.write_text(&t.path, b"mine", Some(&t.sha256), true, ".conf.ini.orchestra-00000005.tmp").unwrap();
    // Deleted meanwhile: E_GONE; forcing recreates it.
    let b = c.read_text("/home/u/bom.txt").unwrap();
    c.remove("/home/u/bom.txt").unwrap();
    let e = c.write_text(&b.path, &encode_text("x", true), Some(&b.sha256), false, ".bom.txt.orchestra-00000006.tmp").unwrap_err();
    assert!(e.starts_with(E_GONE), "{e}");
    c.write_text(&b.path, &encode_text("x", true), Some(&b.sha256), true, ".bom.txt.orchestra-00000006.tmp").unwrap();
    drop(c);
    let fs = h.join().unwrap();
    assert_eq!(file_of(&fs, "/home/u/conf.ini"), b"mine");
    assert_eq!(file_of(&fs, "/home/u/bom.txt"), b"\xEF\xBB\xBFx");
    no_temp_left(&fs);
}

#[test]
fn text_save_retry_after_a_lost_reply_is_not_a_conflict() {
    let (mut c, h) = fake_server_with(text_fs(), usize::MAX, 50, Fake { posix_rename: true, ..Default::default() });
    c.init().unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    let tmp = ".conf.ini.orchestra-00000007.tmp";
    c.write_text(&t.path, b"v2", Some(&t.sha256), false, tmp).unwrap();
    // A cut attempt left its temporary file; the retry (same name, same stale hash) succeeds and removes it.
    c.upload(&mut &b"partial"[..], &format!("/home/u/{tmp}"), false, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let again = c.write_text(&t.path, b"v2", Some(&t.sha256), false, tmp).unwrap();
    assert_eq!(again.sha256, sha256_hex(b"v2"));
    // Other content with the stale hash is still a conflict.
    let e = c.write_text(&t.path, b"v3", Some(&t.sha256), false, tmp).unwrap_err();
    assert!(e.starts_with(E_CHANGED), "{e}");
    drop(c);
    let fs = h.join().unwrap();
    assert_eq!(file_of(&fs, "/home/u/conf.ini"), b"v2");
    no_temp_left(&fs);
}

#[test]
fn text_save_failed_rename_keeps_original_and_removes_temp() {
    let (mut c, h) = fake_server_with(text_fs(), usize::MAX, 50, Fake { posix_rename: true, ..Default::default() });
    c.init().unwrap();
    let t = c.read_text("/home/u/locked.txt").unwrap();
    assert!(c.write_text(&t.path, b"new", Some(&t.sha256), false, ".locked.txt.orchestra-00000008.tmp").is_err());
    let e = c.write_text(&t.path, &vec![b'a'; MAX_TEXT as usize + 1], Some(&t.sha256), true, ".locked.txt.orchestra-00000008.tmp").unwrap_err();
    assert!(e.starts_with(E_TOOBIG), "{e}");
    drop(c);
    let fs = h.join().unwrap();
    assert_eq!(file_of(&fs, "/home/u/locked.txt"), b"old");
    no_temp_left(&fs);
}

#[test]
fn text_reads_never_go_past_the_cap() {
    // What the size check before reading can't see: a file that grows afterwards. The read stops at cap + 1.
    let mut fs = text_fs();
    fs.insert("/home/u/log".into(), Node::File(pattern(CHUNK as usize * 3)));
    let (mut c, _h) = fake_server(fs, 10_000, 50);
    c.init().unwrap();
    let mut out = std::io::Cursor::new(Vec::new());
    assert_eq!(c.download_upto("/home/u/log", &mut out, 100, &AtomicBool::new(false), &mut |_| {}).unwrap(), 100);
    assert_eq!(out.into_inner(), pattern(100));
    assert!(c.read_capped("/home/u/log", 99).unwrap_err().starts_with(E_TOOBIG));
    assert_eq!(c.read_capped("/home/u/log", 100_000).unwrap(), pattern(CHUNK as usize * 3));
}

#[test]
fn text_save_errors_other_than_denied_do_not_fall_back_in_place() {
    // A full disk while writing the temporary file: an error, and the original is left as it was (in place would
    // truncate it first).
    let (mut c, h) = fake_server_with(text_fs(), usize::MAX, 50, Fake { posix_rename: true, ..Default::default() });
    c.init().unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    let e = c.write_text(&t.path, b"new", Some(&t.sha256), false, ".conf.ini.full-1.tmp").unwrap_err();
    assert!(e.contains("No space left"), "{e}");
    // Over quota when creating it: an error too, not a fallback.
    let e = c.write_text(&t.path, b"new", Some(&t.sha256), false, ".conf.ini.quota-1.tmp").unwrap_err();
    assert!(e.contains("quota"), "{e}");
    assert_eq!(c.read_text("/home/u/conf.ini").unwrap().sha256, t.sha256, "the original is untouched");
    // The server refuses the mode on the temporary file: in place, which keeps the original's.
    c.write_text(&t.path, b"in place", Some(&t.sha256), false, ".conf.ini.nochmod-1.tmp").unwrap();
    drop(c);
    let fs = h.join().unwrap();
    assert_eq!(file_of(&fs, "/home/u/conf.ini"), b"in place");
    no_temp_left(&fs);
}

#[test]
fn text_save_retry_after_a_cut_in_place_write_overwrites() {
    // First attempt truncated the file in place and the connection dropped: the retry (same `started`) must not call
    // the half-written file a change on the server.
    let (mut c, h) = fake_server(text_fs(), usize::MAX, 50);
    c.init().unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    c.upload(&mut &b"a="[..], "/home/u/conf.ini", true, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let o = SaveOpts { expect: Some(&t.sha256), force: false, tmp: ".conf.ini.orchestra-0000000a.tmp", mode: None, in_place_ok: true };
    let e = c.write_text_with(&t.path, b"full text", &o, &Cell::new(false)).unwrap_err();
    assert!(e.starts_with(E_CHANGED), "without the flag it is a change: {e}");
    c.write_text_with(&t.path, b"full text", &o, &Cell::new(true)).unwrap();
    drop(c);
    assert_eq!(file_of(&h.join().unwrap(), "/home/u/conf.ini"), b"full text");
}

#[test]
fn text_save_recreates_a_deleted_file_with_its_mode() {
    let (mut c, _h) = fake_server_with(text_fs(), usize::MAX, 50, Fake { posix_rename: true, ..Default::default() });
    c.init().unwrap();
    c.setstat_perm("/home/u/conf.ini", 0o600).unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    assert_eq!(t.perm, 0o600);
    c.remove("/home/u/conf.ini").unwrap();
    let o = SaveOpts { expect: Some(&t.sha256), force: true, tmp: ".conf.ini.orchestra-0000000b.tmp", mode: Some(t.perm), in_place_ok: true };
    c.write_text_with(&t.path, b"back", &o, &Cell::new(false)).unwrap();
    assert_eq!(c.stat("/home/u/conf.ini").unwrap().unwrap().perm.unwrap() & 0o7777, 0o600);
}

/// A strict save (`in_place_ok: false`) of `path`: the error code and what the file holds afterwards.
fn strict_save(opts: Fake, path: &str, tmp: &str) -> (String, Vec<u8>, HashMap<String, Node>) {
    let (mut c, h) = fake_server_with(text_fs(), usize::MAX, 50, opts);
    c.init().unwrap();
    let t = c.read_text(path).unwrap();
    let o = SaveOpts { expect: Some(&t.sha256), force: false, tmp, mode: None, in_place_ok: false };
    let e = c.write_text_with(&t.path, b"new", &o, &Cell::new(false)).unwrap_err();
    drop(c);
    let fs = h.join().unwrap();
    let now = file_of(&fs, path);
    (e, now, fs)
}

#[test]
fn text_save_never_goes_in_place_unless_allowed() {
    // Audit P-21: every reason the atomic route can't be used stops the save before the file is touched.
    for (opts, path, tmp, why) in [
        (Fake::default(), "/home/u/conf.ini", ".conf.ini.orchestra-00000010.tmp", "norename"),
        (Fake { posix_rename: true, ..Default::default() }, "/home/u/ro/app.conf", ".app.conf.orchestra-00000011.tmp", "denied"),
        (Fake { posix_rename: true, new_uid: 0 }, "/home/u/conf.ini", ".conf.ini.orchestra-00000012.tmp", "owner"),
        (Fake { posix_rename: true, ..Default::default() }, "/home/u/conf.ini", ".conf.ini.nochmod-2.tmp", "owner"),
    ] {
        let before = file_of(&text_fs(), path);
        let (e, now, fs) = strict_save(opts, path, tmp);
        assert_eq!(e, format!("{E_NOTATOMIC}: {why}"), "{path} {tmp}");
        assert_eq!(now, before, "{why}: the file is untouched");
        no_temp_left(&fs);
    }
}

#[test]
fn text_save_strict_still_reports_conflicts_first_and_saves_atomically() {
    // A change on the server is still a conflict (it is checked before the route), not "not atomic".
    let (mut c, h) = fake_server(text_fs(), usize::MAX, 50);
    c.init().unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    c.upload(&mut &b"other"[..], "/home/u/conf.ini", true, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let o = SaveOpts { expect: Some(&t.sha256), force: false, tmp: ".conf.ini.orchestra-00000013.tmp", mode: None, in_place_ok: false };
    let e = c.write_text_with(&t.path, b"new", &o, &Cell::new(false)).unwrap_err();
    assert!(e.starts_with(E_CHANGED), "{e}");
    // Forcing past the conflict on a server without posix-rename is still refused in place.
    let o = SaveOpts { force: true, ..o };
    let e = c.write_text_with(&t.path, b"new", &o, &Cell::new(false)).unwrap_err();
    assert!(e.starts_with(E_NOTATOMIC), "{e}");
    // Allowed: in place, and the result says so.
    let o = SaveOpts { in_place_ok: true, ..o };
    assert!(c.write_text_with(&t.path, b"new", &o, &Cell::new(false)).unwrap().in_place);
    drop(c);
    assert_eq!(file_of(&h.join().unwrap(), "/home/u/conf.ini"), b"new");
    // With posix-rename the strict save is atomic, and says it was not in place.
    let (mut c, h) = fake_server_with(text_fs(), usize::MAX, 50, Fake { posix_rename: true, ..Default::default() });
    c.init().unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    let o = SaveOpts { expect: Some(&t.sha256), force: false, tmp: ".conf.ini.orchestra-00000014.tmp", mode: None, in_place_ok: false };
    assert!(!c.write_text_with(&t.path, b"atomic", &o, &Cell::new(false)).unwrap().in_place);
    // Recreating a deleted file is a plain create, allowed in strict mode.
    c.remove("/home/u/conf.ini").unwrap();
    let o = SaveOpts { force: true, mode: Some(0o640), ..o };
    let r = c.write_text_with(&t.path, b"back", &o, &Cell::new(false)).unwrap();
    assert!(!r.in_place);
    drop(c);
    let fs = h.join().unwrap();
    assert_eq!(file_of(&fs, "/home/u/conf.ini"), b"back");
    no_temp_left(&fs);
}

#[test]
fn text_save_recreate_never_truncates_a_file_that_appeared_meanwhile() {
    // Forcing the save of a deleted file creates it exclusively: if one appeared after the check, it is a change, untouched.
    let mut fs = text_fs();
    fs.insert("/home/u/ghost.txt".into(), Node::File(b"someone else's".to_vec()));
    let (mut c, h) = fake_server_with(fs, usize::MAX, 50, Fake { posix_rename: true, ..Default::default() });
    c.init().unwrap();
    let o = SaveOpts { expect: Some("x"), force: true, tmp: ".ghost.txt.orchestra-00000016.tmp", mode: Some(0o644), in_place_ok: true };
    let started = Cell::new(false);
    let e = c.write_text_with("/home/u/ghost.txt", b"mine", &o, &started).unwrap_err();
    assert!(e.starts_with(E_CHANGED), "{e}");
    assert!(!started.get(), "nothing of ours was written");
    // Any other failure of the exclusive create is reported as it is, not as a change (Overwrite would loop on it).
    let o = SaveOpts { tmp: ".new.txt.orchestra-00000019.tmp", ..o };
    let e = c.write_text_with("/home/u/ro/new.txt", b"mine", &o, &Cell::new(false)).unwrap_err();
    assert!(e.starts_with(E_DENIED), "{e}");
    drop(c);
    assert_eq!(file_of(&h.join().unwrap(), "/home/u/ghost.txt"), b"someone else's");
}

#[test]
fn text_save_to_a_path_that_became_a_link_is_a_change() {
    // The editor saves to the realpath it read; a symlink there now was put after opening: a conflict, even with the
    // same content and even when in-place saves are allowed. Overwriting (force) writes through it, in place.
    let mut fs = text_fs();
    fs.insert("/home/u/swapped.conf".into(), Node::File(b"same".to_vec()));
    let (mut c, h) = fake_server_with(fs, usize::MAX, 50, Fake { posix_rename: true, ..Default::default() });
    c.init().unwrap();
    let expect = sha256_hex(b"same");
    let o = SaveOpts { expect: Some(&expect), force: false, tmp: ".swapped.conf.orchestra-00000017.tmp", mode: None, in_place_ok: true };
    let e = c.write_text_with("/home/u/swapped.conf", b"new", &o, &Cell::new(false)).unwrap_err();
    assert!(e.starts_with(E_CHANGED), "{e}");
    let o = SaveOpts { force: true, in_place_ok: false, ..o };
    let e = c.write_text_with("/home/u/swapped.conf", b"new", &o, &Cell::new(false)).unwrap_err();
    assert_eq!(e, format!("{E_NOTATOMIC}: link"));
    let o = SaveOpts { in_place_ok: true, ..o };
    assert!(c.write_text_with("/home/u/swapped.conf", b"new", &o, &Cell::new(false)).unwrap().in_place);
    drop(c);
    let fs = h.join().unwrap();
    assert_eq!(file_of(&fs, "/home/u/swapped.conf"), b"new");
    no_temp_left(&fs);
}

#[test]
fn text_save_over_a_dangling_link_does_not_loop() {
    // The file was replaced by a symlink to nothing: a plain save is a change; Overwrite writes through it (as an in-place save,
    // asked like any link) instead of failing the exclusive create with "changed" every time.
    let mut fs = text_fs();
    fs.insert("/home/u/dangling.conf".into(), Node::File(b"old".to_vec()));
    let (mut c, h) = fake_server_with(fs, usize::MAX, 50, Fake { posix_rename: true, ..Default::default() });
    c.init().unwrap();
    let expect = sha256_hex(b"old");
    let o = SaveOpts { expect: Some(&expect), force: false, tmp: ".dangling.conf.orchestra-0000001a.tmp", mode: Some(0o644), in_place_ok: true };
    let e = c.write_text_with("/home/u/dangling.conf", b"new", &o, &Cell::new(false)).unwrap_err();
    assert!(e.starts_with(E_CHANGED), "{e}");
    let o = SaveOpts { force: true, in_place_ok: false, ..o };
    let e = c.write_text_with("/home/u/dangling.conf", b"new", &o, &Cell::new(false)).unwrap_err();
    assert_eq!(e, format!("{E_NOTATOMIC}: link"));
    let o = SaveOpts { in_place_ok: true, ..o };
    assert!(c.write_text_with("/home/u/dangling.conf", b"new", &o, &Cell::new(false)).unwrap().in_place);
    drop(c);
    assert_eq!(file_of(&h.join().unwrap(), "/home/u/dangling.conf"), b"new");
}

#[test]
fn text_save_strict_retry_of_a_cut_in_place_write_finishes_it() {
    // `started` means the user's in-place save was already under way: the retry completes it rather than refusing.
    let (mut c, h) = fake_server(text_fs(), usize::MAX, 50);
    c.init().unwrap();
    let t = c.read_text("/home/u/conf.ini").unwrap();
    c.upload(&mut &b"a="[..], "/home/u/conf.ini", true, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let o = SaveOpts { expect: Some(&t.sha256), force: false, tmp: ".conf.ini.orchestra-00000015.tmp", mode: None, in_place_ok: false };
    assert!(c.write_text_with(&t.path, b"full text", &o, &Cell::new(true)).unwrap().in_place);
    drop(c);
    assert_eq!(file_of(&h.join().unwrap(), "/home/u/conf.ini"), b"full text");
}

#[test]
fn text_pure_helpers() {
    assert_eq!(path_tag("/etc/hosts"), path_tag("/etc/hosts"));
    assert_ne!(path_tag("/etc/hosts"), path_tag("/etc/hostname"));
    assert_eq!(decode_text(b"\xEF\xBB\xBF").unwrap(), (String::new(), true));
    assert!(decode_text(b"\xEF\xBB\xBFa\xFF").unwrap_err().starts_with(E_NOTUTF8));
    assert_eq!(encode_text("é", true), b"\xEF\xBB\xBF\xC3\xA9");
    assert_eq!(parent_dir("/a/b"), "/a");
    assert_eq!(parent_dir("/b"), "/");
    assert_eq!(parent_dir("b"), ".");
    assert!(valid_text_path("/etc/hosts"));
    assert!(!valid_text_path("etc/hosts") && !valid_text_path("/etc/") && !valid_text_path("/a\0b") && !valid_text_path("/a/.."));
    let long = "ñ".repeat(127); // 254 bytes
    let n = temp_name(&long, 0xdead_beef);
    assert!(n.len() <= 255 && valid_name(&n) && n.ends_with(".orchestra-deadbeef.tmp"), "{n}");
    assert_eq!(temp_name("a.txt", 1), ".a.txt.orchestra-00000001.tmp");
}

/// Text editor against a REAL server (`ORCH_SFTP_TEST` as in `real_server`): through a symlink, keeping the mode, conflict,
/// and no temporary file left. Needs OpenSSH's `posix-rename@openssh.com` for the atomic route.
#[test]
#[ignore]
fn real_server_text_editor() {
    let spec = std::env::var("ORCH_SFTP_TEST").expect("ORCH_SFTP_TEST");
    let mut it = spec.splitn(4, ':');
    let (uh, port, key) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap().to_string() + &it.next().map(|r| format!(":{r}")).unwrap_or_default());
    let (user, host) = uh.split_once('@').unwrap();
    let d = Dest { user: Some(user.into()), host: host.into(), port: port.parse().unwrap(), identity: Some(key), identities_only: true, ..Default::default() };
    let mut c = Conn::open(&d).expect("open");
    assert!(c.cli.posix_rename, "OpenSSH offers posix-rename");
    let root = join(&c.home, "orch edit ñ");
    let mut n = 0;
    let _ = c.cli.remove_tree(&root, &mut n);
    c.cli.mkdir(&root).unwrap();
    let file = join(&root, "app.conf");
    c.cli.upload(&mut &b"\xEF\xBB\xBFa=1\r\n"[..], &file, false, &AtomicBool::new(false), &mut |_| {}).unwrap();
    c.cli.setstat_perm(&file, 0o640).unwrap();
    // SSH_FXP_SYMLINK (20); OpenSSH takes (target, link), the reverse of the draft.
    c.cli.expect_ok(20, Pkt::new().str(&file).str(&join(&root, "link.conf"))).unwrap();
    let t = c.cli.read_text(&join(&root, "link.conf")).unwrap();
    assert_eq!((t.path.as_str(), t.text.as_str(), t.bom), (file.as_str(), "a=1\r\n", true));
    c.cli.write_text(&t.path, &encode_text("a=2\r\n", t.bom), Some(&t.sha256), false, &temp_name("app.conf", 1)).unwrap();
    assert!(c.cli.lstat(&join(&root, "link.conf")).unwrap().unwrap().is_link(), "the link is still a link");
    let a = c.cli.stat(&file).unwrap().unwrap();
    assert_eq!(a.perm.unwrap() & 0o7777, 0o640);
    assert_eq!(c.cli.read_text(&file).unwrap().text, "a=2\r\n");
    let e = c.cli.write_text(&t.path, b"x", Some(&t.sha256), false, &temp_name("app.conf", 2)).unwrap_err();
    assert!(e.starts_with(E_CHANGED), "{e}");
    let names: Vec<_> = c.cli.readdir(&root).unwrap().into_iter().map(|e| e.name).collect();
    assert!(!names.iter().any(|n| n.contains(".orchestra-")), "{names:?}");
    let mut n = 0;
    c.cli.remove_tree(&root, &mut n).unwrap();
}

// ---------- files dropped on an SSH pane (sftp_drop.rs) ----------

use super::dropup::{drop_dir_name, is_drop_dir_name, plan, remote_name, DropDir, DropFile, MAX_FILES};

const DROP: &str = "drop-20231114-221320-0a1b";
const PASTE: &str = "/home/u/.cache/orchestra-paste";

fn readers(files: &[(&str, &[u8])]) -> Vec<(Box<dyn Read>, String)> {
    files.iter().map(|(n, d)| (Box::new(std::io::Cursor::new(d.to_vec())) as Box<dyn Read>, n.to_string())).collect()
}

fn perm_of(c: &mut Client<PipeR, PipeW>, p: &str) -> u32 {
    c.lstat(p).unwrap().unwrap().perm.unwrap() & 0o7777
}

#[test]
fn drop_creates_private_folders_and_files() {
    let (mut c, h) = fake_server(base_fs(), 1 << 20, 100);
    c.init().unwrap();
    let mut fs = readers(&[("a b.txt", b"hello"), ("it's.bin", &[1, 2, 3])]);
    let out = c.upload_drop("/home/u", DROP, &mut fs, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let dir = format!("{PASTE}/{DROP}");
    assert_eq!(out, vec![format!("{dir}/a b.txt"), format!("{dir}/it's.bin")]);
    assert_eq!(perm_of(&mut c, "/home/u/.cache"), 0o700, "created private when missing");
    assert_eq!(perm_of(&mut c, PASTE), 0o700);
    assert_eq!(perm_of(&mut c, &dir), 0o700);
    assert_eq!(perm_of(&mut c, &format!("{dir}/a b.txt")), 0o600);
    assert_eq!(perm_of(&mut c, &format!("{dir}/it's.bin")), 0o600);
    drop(c);
    let fs = h.join().unwrap();
    assert_eq!(file_of(&fs, &format!("{dir}/a b.txt")), b"hello");
}

#[test]
fn drop_leaves_an_existing_cache_alone_and_makes_its_own_folder_private() {
    let mut fs = base_fs();
    fs.insert("/home/u/.cache".into(), Node::Dir);
    fs.insert(PASTE.into(), Node::Dir);
    let (mut c, _h) = fake_server(fs, 1 << 20, 100);
    c.init().unwrap();
    c.setstat_mode_for_test(PASTE, 0o775);
    let mut files = readers(&[("x", b"1")]);
    c.upload_drop("/home/u", DROP, &mut files, &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(perm_of(&mut c, "/home/u/.cache"), 0o755, "an existing ~/.cache is not changed");
    assert_eq!(perm_of(&mut c, PASTE), 0o700, "group-writable orchestra-paste is made private before use");
}

#[test]
fn drop_fails_closed_on_a_foreign_or_linked_parent() {
    // Owned by someone else (the new folder belongs to 1001, the existing parent to 1000).
    let mut fs = base_fs();
    fs.insert("/home/u/.cache".into(), Node::Dir);
    fs.insert(PASTE.into(), Node::Dir);
    let (mut c, h) = fake_server_with(fs, 1 << 20, 100, Fake { new_uid: 1001, ..Fake::default() });
    c.init().unwrap();
    let mut files = readers(&[("x", b"1")]);
    let e = c.upload_drop("/home/u", DROP, &mut files, &AtomicBool::new(false), &mut |_| {}).unwrap_err();
    assert!(e.starts_with(E_DENIED), "{e}");
    drop(c);
    let fs = h.join().unwrap();
    assert!(!fs.keys().any(|k| k.contains(DROP)), "nothing is left behind");
    // A link in place of orchestra-paste.
    let mut fs = base_fs();
    fs.insert("/home/u/.cache".into(), Node::Dir);
    fs.insert(PASTE.into(), Node::Link);
    let (mut c, _h) = fake_server(fs, 1 << 20, 100);
    c.init().unwrap();
    let mut files = readers(&[("x", b"1")]);
    assert!(c.upload_drop("/home/u", DROP, &mut files, &AtomicBool::new(false), &mut |_| {}).is_err());
}

#[test]
fn drop_never_writes_through_an_existing_folder_and_is_all_or_nothing() {
    // The drop folder already exists: MKDIR fails, nothing is written there.
    let mut fs = base_fs();
    fs.insert("/home/u/.cache".into(), Node::Dir);
    fs.insert(PASTE.into(), Node::Dir);
    fs.insert(format!("{PASTE}/{DROP}"), Node::Dir);
    let (mut c, h) = fake_server(fs, 1 << 20, 100);
    c.init().unwrap();
    let mut files = readers(&[("x", b"1")]);
    assert!(c.upload_drop("/home/u", DROP, &mut files, &AtomicBool::new(false), &mut |_| {}).is_err());
    drop(c);
    let fs = h.join().unwrap();
    assert!(!fs.contains_key(&format!("{PASTE}/{DROP}/x")));
    // A write that fails half way (the fake refuses writes to paths with "full"): the whole drop folder goes.
    let (mut c, h) = fake_server(base_fs(), 1 << 20, 100);
    c.init().unwrap();
    let mut files = readers(&[("ok.txt", b"1"), ("full.bin", b"2")]);
    assert!(c.upload_drop("/home/u", DROP, &mut files, &AtomicBool::new(false), &mut |_| {}).is_err());
    drop(c);
    let fs = h.join().unwrap();
    assert!(!fs.keys().any(|k| k.contains(DROP)), "the partial drop is removed");
    // Cancelled: same.
    let (mut c, h) = fake_server(base_fs(), 1 << 20, 100);
    c.init().unwrap();
    let mut files = readers(&[("a", b"1")]);
    let e = c.upload_drop("/home/u", DROP, &mut files, &AtomicBool::new(true), &mut |_| {}).unwrap_err();
    assert_eq!(e, E_CANCEL);
    drop(c);
    assert!(!h.join().unwrap().keys().any(|k| k.contains(DROP)));
}

#[test]
fn drop_refuses_bad_names() {
    let (mut c, _h) = fake_server(base_fs(), 1 << 20, 100);
    c.init().unwrap();
    for (dir, file) in [("../x", "a"), ("drop-2023", "a"), (DROP, "../a"), (DROP, "a/b"), (DROP, "a\u{202e}b")] {
        let mut files = readers(&[(file, b"1")]);
        assert_eq!(c.upload_drop("/home/u", dir, &mut files, &AtomicBool::new(false), &mut |_| {}).unwrap_err(), "invalid request", "{dir} {file}");
    }
}

#[test]
fn sweep_removes_only_old_real_drop_folders() {
    let mut fs = base_fs();
    fs.insert("/home/u/.cache".into(), Node::Dir);
    fs.insert(PASTE.into(), Node::Dir);
    let old = format!("{PASTE}/drop-20200913-122640-00aa");
    fs.insert(old.clone(), Node::Dir);
    fs.insert(format!("{old}/f"), Node::File(b"x".to_vec()));
    let recent = format!("{PASTE}/drop-20231110-000000-00bb");
    fs.insert(recent.clone(), Node::Dir);
    let link = format!("{PASTE}/drop-20200913-122640-00cc");
    fs.insert(link.clone(), Node::Link);
    let other = format!("{PASTE}/drop-2020-notes");
    fs.insert(other.clone(), Node::Dir);
    let img = format!("{PASTE}/img-20200101-000000-0000.png");
    fs.insert(img.clone(), Node::File(b"p".to_vec()));
    let (mut c, h) = fake_server(fs, 1 << 20, 100);
    c.init().unwrap();
    let mut files = readers(&[("x", b"1")]);
    c.upload_drop("/home/u", DROP, &mut files, &AtomicBool::new(false), &mut |_| {}).unwrap();
    drop(c);
    let fs = h.join().unwrap();
    assert!(!fs.contains_key(&old) && !fs.contains_key(&format!("{old}/f")), "an old drop folder goes whole");
    assert!(fs.contains_key(&recent), "a recent one stays");
    assert!(matches!(fs.get(&link), Some(Node::Link)), "a link is never followed or deleted");
    assert!(fs.contains_key(&other), "names that are not exactly ours stay");
    assert!(fs.contains_key(&img), "pasted images are not the sweep's business");
}

#[test]
fn cleanup_removes_only_what_was_uploaded() {
    let (mut c, h) = fake_server(base_fs(), 1 << 20, 100);
    c.init().unwrap();
    let mut files = readers(&[("a.txt", b"hello"), ("b.txt", b"xy")]);
    c.upload_drop("/home/u", DROP, &mut files, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let second = "drop-20231114-221321-0a1c";
    let mut files = readers(&[("c.txt", b"zz")]);
    c.upload_drop("/home/u", second, &mut files, &AtomicBool::new(false), &mut |_| {}).unwrap();
    // The user made something in the second folder: it must survive.
    let mut f = std::io::Cursor::new(b"work".to_vec());
    c.upload(&mut f, &format!("{PASTE}/{second}/build.log"), false, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let dirs = vec![
        DropDir { dir: DROP.into(), files: vec![DropFile { name: "a.txt".into(), size: 5 }, DropFile { name: "b.txt".into(), size: 2 }] },
        DropDir { dir: second.into(), files: vec![DropFile { name: "c.txt".into(), size: 2 }] },
        DropDir { dir: "../../etc".into(), files: vec![DropFile { name: "passwd".into(), size: 1 }] },
    ];
    assert_eq!(c.cleanup_drops("/home/u", &dirs), 1);
    drop(c);
    let fs = h.join().unwrap();
    assert!(!fs.keys().any(|k| k.contains(DROP)), "the first folder is gone");
    assert!(!fs.contains_key(&format!("{PASTE}/{second}/c.txt")), "our file in the second one is gone");
    assert!(fs.contains_key(&format!("{PASTE}/{second}/build.log")), "the user's own file stays, and with it the folder");
    // A file that changed size is not ours any more.
    let (mut c, h) = fake_server(base_fs(), 1 << 20, 100);
    c.init().unwrap();
    let mut files = readers(&[("a.txt", b"hello")]);
    c.upload_drop("/home/u", DROP, &mut files, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let dirs = vec![DropDir { dir: DROP.into(), files: vec![DropFile { name: "a.txt".into(), size: 4 }] }];
    assert_eq!(c.cleanup_drops("/home/u", &dirs), 0);
    drop(c);
    assert!(h.join().unwrap().contains_key(&format!("{PASTE}/{DROP}/a.txt")));
}

#[test]
fn drop_names_and_plan() {
    assert_eq!(drop_dir_name(1_700_000_000, 0x0a1b), "drop-20231114-221320-0a1b");
    assert!(is_drop_dir_name(&drop_dir_name(1_793_454_309, 0xffff)));
    for bad in ["drop-20231114-221320-0A1B", "drop-20231114-221320-0a1", "drop-20231114-221320-0a1b/..", "x-20231114-221320-0a1b", "drop-2023111-2213200-0a1b", ""] {
        assert!(!is_drop_dir_name(bad), "{bad}");
    }
    assert_eq!(remote_name("a b.txt", &[]), "a b.txt");
    assert_eq!(remote_name("evil\u{202e}gpj.exe", &[]), "evil_gpj.exe", "bidi controls never reach the typed path");
    assert_eq!(remote_name("x\u{200b}y\u{7}", &[]), "x_y_");
    assert_eq!(remote_name("..", &[]), "file");
    assert_eq!(remote_name("A.txt", &["a.txt".into()]), "A (2).txt", "unique ignoring case");
    assert_eq!(remote_name("a.txt", &["a.txt".into(), "A (2).txt".into()]), "a (3).txt");
    let long = format!("{}.tar.gz", "ñ".repeat(200));
    let n = remote_name(&long, &[]);
    assert!(n.len() <= 255 && n.ends_with(".gz"), "{n}");
    let n2 = remote_name(&long, &[n.clone()]);
    assert!(n2.len() <= 255 && n2.ends_with(" (2).gz") && n2 != n, "{n2}");
    // plan: folders, too big, unreadable, the caps
    let stat = |p: &Path| -> Option<(bool, bool, u64)> {
        let s = p.to_string_lossy();
        if s.ends_with("dir") { Some((true, false, 0)) } else if s.ends_with("big") { Some((false, true, 500)) } else if s.ends_with("gone") { None } else if s.ends_with("dev") { Some((false, false, 0)) } else { Some((false, true, 100)) }
    };
    let paths: Vec<String> = ["C:\\x\\dir", "C:\\x\\big", "C:\\x\\gone", "C:\\x\\dev", "C:\\x\\a.txt", "C:\\y\\a.txt", "C:\\x\\b"].iter().map(|s| s.to_string()).collect();
    let p = plan(&paths, &stat, 400, 250);
    assert_eq!(p.folders, ["dir"]);
    assert_eq!(p.too_big, ["big"]);
    assert_eq!(p.unreadable, ["gone", "dev"]);
    assert_eq!(p.files.iter().map(|f| f.1.as_str()).collect::<Vec<_>>(), ["a.txt", "a (2).txt"]);
    assert_eq!(p.over_limit, ["b"], "past the total cap");
    let many: Vec<String> = (0..MAX_FILES + 3).map(|i| format!("C:\\f{i}")).collect();
    let p = plan(&many, &stat, 400, u64::MAX);
    assert_eq!((p.files.len(), p.over_limit.len()), (MAX_FILES, 3));
}

/// Strict editor saves (audit P-21) against a REAL OpenSSH sshd, with its own known_hosts (never the user's). Same spec as
/// `drop_real_server`: `ORCH_DROP_TEST=user@host:port:key_path:known_hosts_path`. `cargo test text_strict_real_server -- --ignored`
#[test]
#[ignore]
fn text_strict_real_server() {
    let spec = std::env::var("ORCH_DROP_TEST").expect("ORCH_DROP_TEST");
    let mut parts: Vec<&str> = spec.splitn(3, ':').collect();
    let rest = parts.pop().unwrap();
    let i = rest.rfind(":C:").or_else(|| rest.rfind(":c:")).expect("key:known_hosts");
    let (key, kh) = (rest[..i].to_string(), rest[i + 1..].to_string());
    let (user, host) = parts[0].split_once('@').unwrap();
    let d = Dest { user: Some(user.into()), host: host.into(), port: parts[1].parse().unwrap(), identity: Some(key), identities_only: true, ..Default::default() };
    let mut args = sftp_args(&d);
    let at = args.iter().position(|a| a == "--").unwrap();
    args.splice(at..at, ["-o".to_string(), format!("UserKnownHostsFile={kh}"), "-o".into(), "GlobalKnownHostsFile=none".into()]);
    let mut child = std::process::Command::new("ssh").args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
    let mut c = Client::new(child.stdout.take().unwrap(), child.stdin.take().unwrap());
    c.init().unwrap();
    assert!(c.posix_rename, "OpenSSH offers posix-rename");
    let root = join(&c.realpath(".").unwrap(), "orch strict ñ");
    let mut n = 0;
    let _ = c.remove_tree(&root, &mut n);
    c.mkdir(&root).unwrap();
    let file = join(&root, "app.conf");
    c.upload(&mut &b"a=1\n"[..], &file, false, &AtomicBool::new(false), &mut |_| {}).unwrap();
    c.setstat_perm(&file, 0o640).unwrap();
    fn strict<'a>(expect: &'a str, tmp: &'a str) -> SaveOpts<'a> {
        SaveOpts { expect: Some(expect), force: false, tmp, mode: None, in_place_ok: false }
    }
    // Atomic on OpenSSH: saved, not in place, mode kept.
    let t = c.read_text(&file).unwrap();
    let r = c.write_text_with(&file, b"a=2\n", &strict(&t.sha256, &temp_name("app.conf", 1)), &Cell::new(false)).unwrap();
    assert!(!r.in_place);
    assert_eq!(c.stat(&file).unwrap().unwrap().perm.unwrap() & 0o7777, 0o640);
    // A folder that refuses new files: stops before writing; the file keeps its content and no temporary file is left.
    let t = c.read_text(&file).unwrap();
    c.setstat_perm(&root, 0o555).unwrap();
    let e = c.write_text_with(&file, b"a=3\n", &strict(&t.sha256, &temp_name("app.conf", 2)), &Cell::new(false)).unwrap_err();
    assert_eq!(e, format!("{E_NOTATOMIC}: denied"));
    assert_eq!(c.read_text(&file).unwrap().text, "a=2\n");
    // Allowed: in place, and it says so.
    let tmp2 = temp_name("app.conf", 2);
    let o = SaveOpts { in_place_ok: true, ..strict(&t.sha256, &tmp2) };
    assert!(c.write_text_with(&file, b"a=3\n", &o, &Cell::new(false)).unwrap().in_place);
    assert_eq!(c.read_text(&file).unwrap().text, "a=3\n");
    // Replaced by a symlink after opening: a change, not written through.
    let t = c.read_text(&file).unwrap();
    c.setstat_perm(&root, 0o755).unwrap();
    let other = join(&root, "other.conf");
    c.upload(&mut &b"a=3\n"[..], &other, false, &AtomicBool::new(false), &mut |_| {}).unwrap();
    c.remove(&file).unwrap();
    c.expect_ok(20, Pkt::new().str(&other).str(&file)).unwrap(); // SSH_FXP_SYMLINK, OpenSSH order (target, link)
    let e = c.write_text_with(&file, b"a=4\n", &SaveOpts { in_place_ok: true, ..strict(&t.sha256, &temp_name("app.conf", 3)) }, &Cell::new(false)).unwrap_err();
    assert!(e.starts_with(E_CHANGED), "{e}");
    assert_eq!(c.read_text(&other).unwrap().text, "a=3\n");
    // A dangling link: a plain save is a change; Overwrite writes through it (creates the target), never loops on "changed".
    let target = join(&root, "missing.conf");
    let dl = join(&root, "dangling.conf");
    c.expect_ok(20, Pkt::new().str(&target).str(&dl)).unwrap();
    let e = c.write_text_with(&dl, b"x\n", &strict(&t.sha256, &temp_name("dangling.conf", 4)), &Cell::new(false)).unwrap_err();
    assert!(e.starts_with(E_CHANGED), "{e}");
    let tmp5 = temp_name("dangling.conf", 5);
    let forced = SaveOpts { force: true, ..strict(&t.sha256, &tmp5) };
    assert_eq!(c.write_text_with(&dl, b"x\n", &forced, &Cell::new(false)).unwrap_err(), format!("{E_NOTATOMIC}: link"));
    let r = c.write_text_with(&dl, b"x\n", &SaveOpts { in_place_ok: true, ..forced }, &Cell::new(false)).unwrap();
    assert!(r.in_place);
    assert_eq!(c.read_text(&target).unwrap().text, "x\n");
    assert!(c.lstat(&dl).unwrap().unwrap().is_link(), "the link stays a link");
    let names: Vec<_> = c.readdir(&root).unwrap().into_iter().map(|e| e.name).collect();
    assert!(!names.iter().any(|n| n.contains(".orchestra-")), "{names:?}");
    c.remove_tree(&root, &mut n).unwrap();
    drop(c);
    let _ = child.kill();
}

/// Drop upload and cleanup against a REAL sshd, with its own known_hosts (never the user's).
/// `ORCH_DROP_TEST=user@host:port:key_path:known_hosts_path`. `cargo test drop_real_server -- --ignored --nocapture`
#[test]
#[ignore]
fn drop_real_server() {
    let spec = std::env::var("ORCH_DROP_TEST").expect("ORCH_DROP_TEST");
    // key and known_hosts are Windows paths (C:\...): split from the right.
    let mut parts: Vec<&str> = spec.splitn(3, ':').collect();
    let rest = parts.pop().unwrap();
    let (key, kh) = {
        let i = rest.rfind(":C:").or_else(|| rest.rfind(":c:")).expect("key:known_hosts");
        (rest[..i].to_string(), rest[i + 1..].to_string())
    };
    let (uh, port) = (parts[0], parts[1]);
    let (user, host) = uh.split_once('@').unwrap();
    let d = Dest { user: Some(user.into()), host: host.into(), port: port.parse().unwrap(), identity: Some(key), identities_only: true, ..Default::default() };
    let mut args = sftp_args(&d);
    let at = args.iter().position(|a| a == "--").unwrap();
    args.splice(at..at, ["-o".to_string(), format!("UserKnownHostsFile={kh}"), "-o".into(), "GlobalKnownHostsFile=none".into()]);
    let mut child = std::process::Command::new("ssh").args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
    let mut c = Client::new(child.stdout.take().unwrap(), child.stdin.take().unwrap());
    c.init().unwrap();
    let home = c.realpath(".").unwrap();
    let name = drop_dir_name(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 0x00ab);
    let mut files = readers(&[("a b's.txt", b"hello"), ("dup.txt", b"1"), ("Dup (2).txt", b"22")]);
    let out = c.upload_drop(&home, &name, &mut files, &AtomicBool::new(false), &mut |_| {}).unwrap();
    eprintln!("uploaded: {out:?}");
    let dir = format!("{home}/.cache/orchestra-paste/{name}");
    assert_eq!(c.lstat(&dir).unwrap().unwrap().perm.unwrap() & 0o7777, 0o700);
    for p in &out {
        let a = c.lstat(p).unwrap().unwrap();
        assert_eq!(a.perm.unwrap() & 0o7777, 0o600, "{p}");
    }
    let dirs = vec![DropDir { dir: name.clone(), files: vec![
        DropFile { name: "a b's.txt".into(), size: 5 }, DropFile { name: "dup.txt".into(), size: 1 }, DropFile { name: "Dup (2).txt".into(), size: 2 },
    ] }];
    assert_eq!(c.cleanup_drops(&home, &dirs), 1);
    assert!(c.lstat(&dir).unwrap().is_none(), "removed on cleanup");
    drop(c);
    let _ = child.kill();
}
