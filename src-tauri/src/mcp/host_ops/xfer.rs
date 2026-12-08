//! File transfers for `upload_file` / `download_file` over the existing SFTP client (`crate::sftp`): same `ssh` base
//! arguments as everything else (`StrictHostKeyChecking=yes`, jump hosts, vault askpass by NAME).
//!
//! Both directions write to a temporary name first and only rename when the whole file arrived, so an interrupted
//! transfer never leaves a truncated file under the final name. The SHA-256 of the bytes read (upload) or written
//! (download) is computed locally and returned.

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::remote_metrics::Dest;
use crate::sftp::{expand_home, Conn, E_EXISTS, E_NOFILE};

pub const MAX_REMOTE_PATH: usize = 4096;

/// A remote file as seen before a transfer.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteFile {
    /// Path with `~` expanded (what is shown to the user and audited).
    pub path: String,
    pub size: Option<u64>,
    pub exists: bool,
    pub is_dir: bool,
}

/// Moves bytes; the real one speaks SFTP, tests use a fake.
pub trait Mover: Send + Sync {
    /// Looks at the remote path (expanding `~`).
    fn probe(&self, d: &Dest, remote: &str) -> Result<RemoteFile, String>;
    /// Uploads `local` to `remote` (already expanded). Returns the SHA-256 (hex) of what was sent.
    fn upload(&self, d: &Dest, local: &Path, remote: &str, overwrite: bool, cancel: &AtomicBool, tick: &mut dyn FnMut(u64)) -> Result<String, String>;
    /// Downloads `remote` into the NEW file `tmp` (created by the caller). Returns the bytes written.
    fn download(&self, d: &Dest, remote: &str, tmp: &mut std::fs::File, cancel: &AtomicBool, tick: &mut dyn FnMut(u64)) -> Result<u64, String>;
}

/// The agent's remote path: absolute or `~/...`, no control characters.
pub fn valid_remote(p: &str) -> Result<(), String> {
    if p.is_empty() || p.len() > MAX_REMOTE_PATH {
        return Err("'remote_path' must be 1-4096 bytes".into());
    }
    if p.chars().any(|c| c.is_control()) {
        return Err("'remote_path' contains control characters".into());
    }
    if !(p.starts_with('/') || p.starts_with("~/")) {
        return Err("'remote_path' must be absolute (/...) or start with ~/".into());
    }
    if p.ends_with('/') {
        return Err("'remote_path' must name a file, not a folder".into());
    }
    Ok(())
}

/// Shell word for a remote path (used only by the optional `sha256sum` check): `~/x` → `"$HOME"/'x'`.
pub fn remote_shell_word(p: &str) -> String {
    match p.strip_prefix("~/") {
        Some(rest) => format!("\"$HOME\"/{}", super::jobs::sq(rest)),
        None => super::jobs::sq(p),
    }
}

/// Parses `sha256sum` output: the first 64 hex characters of the first line.
pub fn parse_sha256sum(out: &str) -> Option<String> {
    let first = out.lines().next()?.trim_start_matches('\\');
    let h: String = first.chars().take(64).collect();
    (h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit())).then(|| h.to_ascii_lowercase())
}

pub fn sha256_file(p: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Reader that hashes what passes through it.
pub struct HashingReader<R: Read> {
    pub inner: R,
    pub hasher: Sha256,
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }
}

/// Temporary local name next to the target: `<name>.orchestra-part`, or with a suffix if that exists.
pub fn local_tmp(target: &Path, rand: u32) -> PathBuf {
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let first = target.with_file_name(format!("{name}.orchestra-part"));
    if !first.exists() {
        return first;
    }
    target.with_file_name(format!("{name}.{rand:08x}.orchestra-part"))
}

/// The real mover: one dedicated SFTP connection per call.
pub struct SftpMover;

impl Mover for SftpMover {
    fn probe(&self, d: &Dest, remote: &str) -> Result<RemoteFile, String> {
        let mut c = Conn::open(d)?;
        let path = expand_home(remote, &c.home);
        let a = c.cli.stat(&path).map_err(|e| c.explain(e))?;
        Ok(RemoteFile { exists: a.is_some(), is_dir: a.as_ref().is_some_and(|a| a.is_dir()), size: a.and_then(|a| a.size), path })
    }

    fn upload(&self, d: &Dest, local: &Path, remote: &str, overwrite: bool, cancel: &AtomicBool, tick: &mut dyn FnMut(u64)) -> Result<String, String> {
        let mut c = Conn::open(d)?;
        let remote = &expand_home(remote, &c.home);
        let parent = match remote.rfind('/') {
            Some(0) => "/".to_string(),
            Some(i) => remote[..i].to_string(),
            None => c.home.clone(),
        };
        match c.cli.stat(&parent).map_err(|e| c.explain(e))? {
            Some(a) if a.is_dir() => {}
            _ => return Err(format!("{E_NOFILE}: remote folder {parent} does not exist (create it first, e.g. run_command mkdir -p)")),
        }
        let existing = c.cli.lstat(remote).map_err(|e| c.explain(e))?;
        if let Some(a) = &existing {
            if a.is_dir() {
                return Err(format!("{remote} is a folder on the host"));
            }
            if !overwrite {
                return Err(format!("{E_EXISTS}: {remote} (pass overwrite: true to replace it)"));
            }
        }
        let mut rnd = [0u8; 4];
        let _ = getrandom::fill(&mut rnd);
        let tmp = format!("{remote}.orchestra-part-{}", hex(&rnd));
        let f = std::fs::File::open(local).map_err(|e| format!("{}: {e}", local.display()))?;
        let mut r = HashingReader { inner: std::io::BufReader::with_capacity(1 << 20, f), hasher: Sha256::new() };
        let sent = c.cli.upload(&mut r, &tmp, false, cancel, tick);
        if let Err(e) = sent {
            let _ = c.cli.remove(&tmp);
            return Err(c.explain(e));
        }
        if existing.is_some() {
            if let Err(e) = c.cli.remove(remote) {
                let _ = c.cli.remove(&tmp);
                return Err(c.explain(e));
            }
        }
        if let Err(e) = c.cli.rename(&tmp, remote) {
            let _ = c.cli.remove(&tmp);
            return Err(c.explain(e));
        }
        Ok(hex(&r.hasher.finalize()))
    }

    fn download(&self, d: &Dest, remote: &str, tmp: &mut std::fs::File, cancel: &AtomicBool, tick: &mut dyn FnMut(u64)) -> Result<u64, String> {
        let mut c = Conn::open(d)?;
        let remote = &expand_home(remote, &c.home);
        let n = c.cli.download(remote, tmp, cancel, tick).map_err(|e| c.explain(e))?;
        tmp.flush().map_err(|e| e.to_string())?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_paths_are_validated() {
        for ok in ["/srv/x.bin", "~/a/b", "/a b/c"] {
            assert!(valid_remote(ok).is_ok(), "{ok}");
        }
        for bad in ["", "rel/x", "~x", "/srv/dir/", "/a\nb", "/a\u{0}b"] {
            assert!(valid_remote(bad).is_err(), "{bad:?}");
        }
        assert_eq!(remote_shell_word("~/a'b"), "\"$HOME\"/'a'\\''b'");
        assert_eq!(remote_shell_word("/srv/x y"), "'/srv/x y'");
    }

    #[test]
    fn sha256sum_output_is_parsed_strictly() {
        let h = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(parse_sha256sum(&format!("{h}  /srv/x\n")).as_deref(), Some(h));
        assert_eq!(parse_sha256sum(&format!("\\{h}  /srv/a\\nb\n")).as_deref(), Some(h));
        assert_eq!(parse_sha256sum(&format!("{}  x", h.to_uppercase())).as_deref(), Some(h));
        assert!(parse_sha256sum("sha256sum: command not found").is_none());
        assert!(parse_sha256sum("").is_none());
    }

    #[test]
    fn hashing_reader_and_file_hash_agree() {
        let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("host-ops-tests").join("hash");
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("f.bin");
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(&p, &data).unwrap();
        let mut r = HashingReader { inner: std::fs::File::open(&p).unwrap(), hasher: Sha256::new() };
        let mut sink = Vec::new();
        r.read_to_end(&mut sink).unwrap();
        assert_eq!(hex(&r.hasher.finalize()), sha256_file(&p).unwrap());
        assert!(sha256_file(&d.join("missing")).is_err());
        let t = local_tmp(&p, 0xab);
        assert!(t.to_string_lossy().ends_with("f.bin.orchestra-part"));
        std::fs::write(&t, b"").unwrap();
        assert!(local_tmp(&p, 0xab).to_string_lossy().ends_with("f.bin.000000ab.orchestra-part"));
        let _ = std::fs::remove_file(&t);
    }
}
