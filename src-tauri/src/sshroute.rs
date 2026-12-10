//! How `ssh` would reach a host, for the sidebar's country flags (geoip.rs). The authority is ssh itself: `ssh -G`
//! prints the configuration it would use (HostName, ProxyJump, ProxyCommand, AddressFamily) after evaluating every Host
//! and Match block and Include, and exits without connecting.
//!
//! `ssh -G` does run the commands of `Match exec` lines, and with `CanonicalizeHostname` it makes DNS queries of its own.
//! So before it is ever run, `scan` reads the user's and the system's config files and EVERY file they could include: a
//! superset of what ssh reads (Includes in inactive blocks too, globs matched case-insensitively and with dotfiles,
//! symlinks followed, files read lossily, BOM stripped). If any `Match` line mentions `exec`, any `CanonicalizeHostname`
//! is not `no`, `CanonicalizePermittedCNAMEs` appears at all (alone it makes `ssh -G` resolve the name: measured with
//! OpenSSH 9.5p2), or an Include can't be expanded safely, `ssh -G` is not run and nothing is looked up, for any host. The
//! scan is cached until one of the files (or folders) it looked at changes size or modification time.
//!
//! sshcfg.rs is the other reader: it lists the concrete aliases for the sidebar.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::SystemTime;

use parking_lot::Mutex;

/// ssh's own limit for nested Include.
const MAX_DEPTH: usize = 16;
/// Files and folders looked at by one scan; more = an odd Include fan-out, so unsure.
const MAX_READS: usize = 512;
/// Time cap for one `ssh -G`, in seconds.
pub const SSH_G_SECS: u64 = 3;

/// Where the ssh config files are.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConfigPaths {
    /// `~/.ssh/config`, or the test file in ORCHESTRA_SSH_CONFIG (then also given to `ssh -G -F`).
    pub user: PathBuf,
    /// Folders a relative Include of the user file may be taken from (ssh: ~/.ssh; with a test file, its folder too).
    pub user_bases: Vec<PathBuf>,
    /// `%PROGRAMDATA%\ssh\ssh_config` (`/etc/ssh/ssh_config` elsewhere), or ORCHESTRA_SSH_SYSTEM_CONFIG.
    pub system: PathBuf,
    pub system_bases: Vec<PathBuf>,
    /// For `~/` in Include.
    pub home: PathBuf,
    /// The user file is not the real one: `ssh -G` has to be told with `-F`.
    pub explicit_user: bool,
}

impl ConfigPaths {
    /// `-F` file for `ssh -G`, if any.
    pub fn ssh_f(&self) -> Option<&Path> {
        self.explicit_user.then_some(self.user.as_path())
    }
}

/// ORCHESTRA_SSH_CONFIG / ORCHESTRA_SSH_SYSTEM_CONFIG: isolated test profiles (user file, system file). Only in debug
/// builds or with the `e2e-ssh-config` feature: scripts/release.mjs refuses an exe that contains these names.
#[cfg(any(debug_assertions, feature = "e2e-ssh-config"))]
fn test_overrides() -> (Option<PathBuf>, Option<PathBuf>) {
    let var = |v: &str| std::env::var_os(v).filter(|v| !v.is_empty()).map(PathBuf::from);
    (var("ORCHESTRA_SSH_CONFIG"), var("ORCHESTRA_SSH_SYSTEM_CONFIG"))
}
#[cfg(not(any(debug_assertions, feature = "e2e-ssh-config")))]
fn test_overrides() -> (Option<PathBuf>, Option<PathBuf>) {
    (None, None)
}

/// The config files ssh reads for this user.
pub fn config_paths() -> Option<ConfigPaths> {
    let home: PathBuf = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?.into();
    let (user_override, system_override) = test_overrides();
    let system = system_override.or_else(|| {
        if cfg!(windows) {
            std::env::var_os("PROGRAMDATA").map(|d| PathBuf::from(d).join("ssh").join("ssh_config"))
        } else {
            Some(PathBuf::from("/etc/ssh/ssh_config"))
        }
    })?;
    Some(paths_for(home, user_override, system))
}

/// `ConfigPaths` from explicit locations (tests pass their own; nothing is read from the environment).
pub fn paths_for(home: PathBuf, user_file: Option<PathBuf>, system: PathBuf) -> ConfigPaths {
    let ssh_dir = home.join(".ssh");
    let explicit_user = user_file.is_some();
    let user = user_file.unwrap_or_else(|| ssh_dir.join("config"));
    let mut user_bases = vec![ssh_dir];
    if let Some(d) = user.parent().map(Path::to_path_buf) {
        if !user_bases.contains(&d) {
            user_bases.push(d);
        }
    }
    let system_bases = system.parent().map(Path::to_path_buf).into_iter().collect();
    ConfigPaths { user, user_bases, system, system_bases, home, explicit_user }
}

// ---------- the scan ----------

/// Size and modification time of a file or folder; None = not there (or no metadata).
type Stamp = Option<(u64, SystemTime)>;

fn stamp_of(p: &Path) -> Stamp {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()?))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scan {
    /// Why `ssh -G` must not run ("exec" | "canonicalize" | "include" | "unreadable" | "depth"); None = safe.
    pub unsure: Option<&'static str>,
    /// Every file and folder looked at, with its stamp (missing ones too: creating one can change the answer).
    pub stamps: Vec<(PathBuf, Stamp)>,
    /// Hash of the stamps and the verdict: changes whenever one of the config files does.
    pub fingerprint: String,
}

impl Scan {
    fn still_valid(&self) -> bool {
        self.stamps.iter().all(|(p, s)| stamp_of(p) == *s)
    }
}

struct Walk<'a> {
    home: &'a Path,
    stamps: Vec<(PathBuf, Stamp)>,
    unsure: Option<&'static str>,
}

impl Walk<'_> {
    fn fail(&mut self, why: &'static str) {
        self.unsure.get_or_insert(why);
    }
    /// Records a file or folder about to be read; false = too many already.
    fn note(&mut self, p: &Path) -> bool {
        if self.stamps.len() >= MAX_READS {
            self.fail("depth");
            return false;
        }
        self.stamps.push((p.to_path_buf(), stamp_of(p)));
        true
    }
}

/// Reads the user's and the system's config files and everything they could include.
pub fn scan(p: &ConfigPaths) -> Scan {
    let mut w = Walk { home: &p.home, stamps: vec![], unsure: None };
    scan_file(&mut w, &p.user, &p.user_bases, 0);
    if w.unsure.is_none() {
        scan_file(&mut w, &p.system, &p.system_bases, 0);
    }
    let mut h = DefaultHasher::new();
    for (path, s) in &w.stamps {
        path.hash(&mut h);
        s.map(|(len, t)| (len, t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0))).hash(&mut h);
    }
    w.unsure.hash(&mut h);
    Scan { unsure: w.unsure, stamps: w.stamps, fingerprint: format!("{:016x}", h.finish()) }
}

/// `scan`, reused while none of the files and folders it looked at changed.
pub fn scan_cached(p: &ConfigPaths) -> Arc<Scan> {
    static CACHE: Mutex<Option<(ConfigPaths, Arc<Scan>)>> = Mutex::new(None);
    let mut c = CACHE.lock();
    if let Some((paths, s)) = c.as_ref() {
        if paths == p && s.still_valid() {
            return s.clone();
        }
    }
    let s = Arc::new(scan(p));
    *c = Some((p.clone(), s.clone()));
    s
}

fn scan_file(w: &mut Walk, path: &Path, bases: &[PathBuf], depth: usize) {
    if depth > MAX_DEPTH {
        return w.fail("depth");
    }
    if !w.note(path) {
        return;
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(_) => return w.fail("unreadable"),
    };
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    for raw in text.split('\n') {
        // ssh skips leading spaces, tabs and CRs; a line that then starts with '#' is a comment.
        let line = raw.trim_start_matches([' ', '\t', '\r']);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let lc = line.to_ascii_lowercase();
        // Wider than ssh on purpose: any line with both words, wherever they are and however they are quoted.
        if lc.contains("match") && lc.contains("exec") {
            return w.fail("exec");
        }
        if let Some(at) = lc.find("canonicalizehostname") {
            let v = lc[at + "canonicalizehostname".len()..].trim_matches(|c: char| c.is_whitespace() || matches!(c, '=' | '"' | '\''));
            if v != "no" && v != "false" {
                return w.fail("canonicalize");
            }
        }
        if lc.contains("canonicalizepermittedcnames") {
            return w.fail("canonicalize");
        }
        let (key, rest) = keyword(line);
        if key == "include" {
            for pat in include_patterns(rest) {
                include(w, &pat, bases, depth + 1);
                if w.unsure.is_some() {
                    return;
                }
            }
        }
    }
}

/// First word of a line (quotes removed, lowercased) and the rest, split at whitespace or '=' like ssh.
fn keyword(line: &str) -> (String, &str) {
    let line = line.trim_start();
    let idx = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
    let key = line[..idx].trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase();
    (key, line[idx..].trim_start_matches(|c: char| c.is_whitespace() || c == '='))
}

/// The words of an Include line, under every reading ssh might apply: quotes (both kinds) with and without backslash
/// escapes, and a plain split on whitespace. A `# comment` is not cut off. More files, never fewer.
fn include_patterns(rest: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for escapes in [true, false] {
        for w in split_words(rest, escapes) {
            if !out.contains(&w) {
                out.push(w);
            }
        }
    }
    for word in rest.split_whitespace() {
        let w = word.trim_matches(|c| c == '"' || c == '\'').to_string();
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

fn split_words(s: &str, escapes: bool) -> Vec<String> {
    let mut out = Vec::new();
    let (mut cur, mut quote, mut any) = (String::new(), None::<char>, false);
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if escapes && c == '\\' {
            if let Some(&n) = it.peek() {
                if n == '"' || n == '\'' || n == '\\' || (quote.is_none() && n == ' ') {
                    cur.push(n);
                    it.next();
                    any = true;
                    continue;
                }
            }
        }
        match (c, quote) {
            ('"' | '\'', None) => {
                quote = Some(c);
                any = true;
            }
            (q, Some(open)) if q == open => quote = None,
            (c, None) if c.is_whitespace() => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            (c, _) => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

fn include(w: &mut Walk, pat: &str, bases: &[PathBuf], depth: usize) {
    if pat.contains(['[', ']', '{', '}', '%', '$']) {
        return w.fail("include");
    }
    let candidates: Vec<PathBuf> = if let Some(rest) = pat.strip_prefix("~/").or_else(|| pat.strip_prefix("~\\")) {
        vec![w.home.join(rest)]
    } else if pat.starts_with('~') {
        return w.fail("include"); // ~user
    } else if cfg!(windows) && pat.starts_with(['/', '\\']) {
        // \\server\share (the scan itself would open an SMB connection), \\?\ and \\.\ device paths, or rooted
        // without a drive: not read.
        return w.fail("include");
    } else if Path::new(pat).is_absolute() {
        vec![PathBuf::from(pat)]
    } else if pat.starts_with(['/', '\\']) || pat.contains(':') {
        return w.fail("include"); // rooted without a drive, or drive-relative: not worth guessing
    } else {
        bases.iter().map(|b| b.join(pat)).collect()
    };
    for c in candidates {
        let Some(files) = expand(w, &c) else { return w.fail("include") };
        for f in files {
            scan_file(w, &f, bases, depth);
            if w.unsure.is_some() {
                return;
            }
        }
    }
}

/// Files a path with `*` / `?` (in any component) names: case-insensitive, dotfiles included, symlinks followed.
/// None = a folder that exists could not be listed.
fn expand(w: &mut Walk, p: &Path) -> Option<Vec<PathBuf>> {
    let wild = |s: &str| s.contains(['*', '?']);
    if !wild(&p.to_string_lossy()) {
        return Some(vec![p.to_path_buf()]);
    }
    let comps: Vec<Component> = p.components().collect();
    let mut current: Vec<PathBuf> = vec![PathBuf::new()];
    for (i, comp) in comps.iter().enumerate() {
        let name = comp.as_os_str().to_string_lossy();
        if !matches!(comp, Component::Normal(_)) || !wild(&name) {
            current = current.into_iter().map(|c| c.join(comp.as_os_str())).collect();
            continue;
        }
        let last = i + 1 == comps.len();
        let pat = name.to_lowercase();
        let mut next = Vec::new();
        for dir in &current {
            if !w.note(dir) {
                return Some(vec![]);
            }
            let rd = match std::fs::read_dir(dir) {
                Ok(rd) => rd,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return None,
            };
            let mut found: Vec<PathBuf> = Vec::new();
            for e in rd {
                let Ok(e) = e else { return None };
                if glob(&pat, &e.file_name().to_string_lossy().to_lowercase()) {
                    let full = e.path();
                    // is_dir / is_file follow symlinks. Last component: anything that isn't a folder (a broken link
                    // then reads as NotFound); before that, folders only.
                    if if last { !full.is_dir() } else { full.is_dir() } {
                        found.push(full);
                    }
                }
            }
            found.sort();
            next.extend(found);
        }
        current = next;
    }
    Some(current)
}

/// `*` and `?` wildcards.
pub fn glob(pat: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pat.chars().collect(), s.chars().collect());
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None::<usize>, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

// ---------- ssh -G ----------

/// What `ssh -G` says about a target.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SshG {
    pub hostname: Option<String>,
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    pub address_family: Option<String>,
}

impl SshG {
    /// A jump host or a proxy command is in the way (absent or "none" = not).
    pub fn via_proxy(&self) -> bool {
        let set = |v: &Option<String>| v.as_deref().is_some_and(|x| !x.trim().is_empty() && !x.trim().eq_ignore_ascii_case("none"));
        set(&self.proxy_jump) || set(&self.proxy_command)
    }
}

/// `ssh -G` output: one `keyword value` line per option, keywords in lowercase.
pub fn parse_ssh_g(out: &str) -> SshG {
    let mut g = SshG::default();
    for line in out.lines() {
        let Some((k, v)) = line.trim_end_matches('\r').split_once(' ') else { continue };
        let slot = match k {
            "hostname" => &mut g.hostname,
            "proxyjump" => &mut g.proxy_jump,
            "proxycommand" => &mut g.proxy_command,
            "addressfamily" => &mut g.address_family,
            _ => continue,
        };
        if slot.is_none() {
            *slot = Some(v.trim().to_string());
        }
    }
    g
}

/// A target as Orchestra passes it to ssh (`host` or `user@host`) that is safe as an argument: ≤ 255 chars, no leading
/// '-', no whitespace or control characters.
pub fn safe_target(t: &str) -> bool {
    !t.is_empty() && t.chars().count() <= 255 && !t.starts_with('-') && !t.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// `ssh -G [-F file] -- target`, no window, `SSH_G_SECS` cap. Err = not a safe target, or ssh missing, failed or slow.
pub fn ssh_g(ssh: &Path, config: Option<&Path>, target: &str) -> Result<SshG, ()> {
    if !safe_target(target) {
        return Err(());
    }
    let mut c = Command::new(ssh);
    c.arg("-G");
    if let Some(f) = config {
        c.arg("-F").arg(f);
    }
    c.arg("--").arg(target);
    let r = crate::hostkey::run(c, None, SSH_G_SECS).map_err(|_| ())?;
    if r.timed_out || r.code != Some(0) {
        return Err(());
    }
    Ok(parse_ssh_g(&r.stdout))
}

#[cfg(test)]
#[path = "sshroute_tests.rs"]
mod tests;
