//! `~/.ssh/config` reader: returns the concrete aliases (no wildcards) with their values resolved the way `ssh` resolves
//! them, for the sidebar list, the latency badge and the import dialog. The real connection is always made by the system
//! `ssh`, which reads its own configuration.
//!
//! - Only `Host` entries with a concrete name are hosts: patterns (`*`, `?`, `!`) are not, but their values do count for the
//!   hosts they match.
//! - Like `ssh`, for each key the FIRST value of the matching blocks wins, in file order: values before the first `Host` apply
//!   to every host, and a `Host *` at the end fills in what is missing.
//! - `Include` is followed (relative paths are under `~/.ssh`, `~/` is the home folder, `*` and `?` in the file name) up to 8
//!   levels and 64 files of at most 1 MB each. `Match` is not evaluated: its block is skipped.
//! - `~/` in `IdentityFile` is expanded; `%h` in `HostName` becomes the alias. `ProxyJump none` / `ProxyCommand none` = unset.
//!
//! Everything read here is shown as text or passed to `ssh` as one argument; nothing is executed.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshHost {
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
    /// ProxyCommand (kept only to know the host is not directly reachable: the latency badge doesn't measure it, and the
    /// import keeps the alias as the destination so `ssh` applies it).
    pub proxy_command: Option<String>,
    /// `identity_file` (or its `.pub`, as with 1Password) exists on this computer. The import only forces key authentication
    /// for a key that is there: a missing `IdentityFile` (typical in a `Host *`) would break a host that logs in with the agent.
    pub identity_exists: bool,
}

/// Include depth, number of files read and size of each one.
const MAX_DEPTH: u8 = 8;
const MAX_FILES: usize = 64;
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Hosts returned (a config with more is not a hand-written one).
const MAX_HOSTS: usize = 2000;

struct Block {
    /// None = before the first `Host` (applies to every host).
    patterns: Option<Vec<String>>,
    /// A `Match` block: not evaluated, so its values never apply.
    is_match: bool,
    entries: Vec<(String, String)>,
}

/// `key value`, `key=value` or `key = value`; surrounding quotes removed. Comments and empty values are skipped.
fn split_kv(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let idx = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = line[..idx].to_ascii_lowercase();
    let rest = line[idx..].trim_start_matches(|c: char| c.is_whitespace() || c == '=').trim();
    let val = rest.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(rest).to_string();
    if val.is_empty() {
        return None;
    }
    Some((key, val))
}

/// `*` and `?` glob, case-insensitive (as ssh matches host names).
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Does a `Host` pattern list match `alias`? A matching `!pattern` cancels the whole line.
fn patterns_match(patterns: &[String], alias: &str) -> bool {
    let mut hit = false;
    for p in patterns {
        if let Some(neg) = p.strip_prefix('!') {
            if wildcard_match(neg, alias) {
                return false;
            }
        } else if wildcard_match(p, alias) {
            hit = true;
        }
    }
    hit
}

fn is_concrete(pattern: &str) -> bool {
    !pattern.is_empty() && !pattern.contains(['*', '?', '!'])
}

/// `~/x` (or `~\x`) -> `<home>/x` with forward slashes; anything else as is.
fn expand_tilde(value: &str, home: &Path) -> String {
    match value.strip_prefix("~/").or_else(|| value.strip_prefix("~\\")) {
        Some(rest) => home.join(rest).to_string_lossy().replace('\\', "/"),
        None => value.to_string(),
    }
}

/// Files of an `Include` line: relative to `ssh_dir`, `~/` = home, `*` / `?` in the file name (sorted, like glob(3)).
fn include_paths(value: &str, ssh_dir: &Path, home: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for raw in value.split_whitespace() {
        let raw = raw.trim_matches('"');
        let path = if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
            home.join(rest)
        } else if Path::new(raw).is_absolute() {
            PathBuf::from(raw)
        } else {
            ssh_dir.join(raw)
        };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.contains(['*', '?']) {
            let Some(dir) = path.parent() else { continue };
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            let mut found: Vec<PathBuf> = rd
                .flatten()
                .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                .filter(|e| wildcard_match(&name, &e.file_name().to_string_lossy()))
                .map(|e| e.path())
                .collect();
            found.sort();
            out.extend(found);
        } else {
            out.push(path);
        }
    }
    out
}

/// Reads a config file with the size cap (None if missing, unreadable or too big).
fn read_capped(p: &Path) -> Option<String> {
    let md = std::fs::metadata(p).ok()?;
    if !md.is_file() || md.len() > MAX_FILE_BYTES {
        return None;
    }
    // A UTF-8 BOM (Notepad) would hide the first line.
    std::fs::read_to_string(p).ok().map(|t| t.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(t))
}

struct Reader<'a> {
    ssh_dir: &'a Path,
    home: &'a Path,
    /// Files read through `Include` so far.
    files: usize,
    blocks: Vec<Block>,
}

impl Reader<'_> {
    fn collect(&mut self, text: &str, depth: u8) {
        for line in text.lines() {
            let Some((key, value)) = split_kv(line) else { continue };
            match key.as_str() {
                "host" => self.blocks.push(Block {
                    patterns: Some(value.split_whitespace().map(|s| s.trim_matches('"').to_string()).collect()),
                    is_match: false,
                    entries: Vec::new(),
                }),
                "match" => self.blocks.push(Block { patterns: None, is_match: true, entries: Vec::new() }),
                "include" => {
                    if depth >= MAX_DEPTH {
                        continue;
                    }
                    // The block the Include sits in: as in ssh, the lines after it still belong to that block even if the
                    // included files opened others.
                    let parent = self.blocks.last().map(|b| (b.patterns.clone(), b.is_match));
                    let before = self.blocks.len();
                    for p in include_paths(&value, self.ssh_dir, self.home) {
                        if self.files >= MAX_FILES {
                            break;
                        }
                        self.files += 1;
                        if let Some(t) = read_capped(&p) {
                            // What is included counts inside the current block (as in ssh); its `Host` lines open new blocks.
                            self.collect(&t, depth + 1);
                        }
                    }
                    if self.blocks.len() != before {
                        let (patterns, is_match) = parent.unwrap_or((None, false));
                        self.blocks.push(Block { patterns, is_match, entries: Vec::new() });
                    }
                }
                _ => {
                    if self.blocks.is_empty() {
                        self.blocks.push(Block { patterns: None, is_match: false, entries: Vec::new() });
                    }
                    if let Some(b) = self.blocks.last_mut() {
                        b.entries.push((key, value));
                    }
                }
            }
        }
    }
}

/// The concrete hosts of a config, in order, with their values resolved. `exists` says whether a local file is there.
pub fn parse_with(text: &str, ssh_dir: &Path, home: &Path, exists: &dyn Fn(&str) -> bool) -> Vec<SshHost> {
    let mut r = Reader { ssh_dir, home, files: 0, blocks: Vec::new() };
    r.collect(text, 0);
    let blocks = r.blocks;
    let mut aliases: Vec<String> = Vec::new();
    for b in &blocks {
        for p in b.patterns.iter().flatten() {
            if is_concrete(p) && !aliases.iter().any(|a| a.eq_ignore_ascii_case(p)) && aliases.len() < MAX_HOSTS {
                aliases.push(p.clone());
            }
        }
    }
    aliases
        .into_iter()
        .map(|alias| {
            let first = |key: &str| -> Option<String> {
                blocks
                    .iter()
                    .filter(|b| !b.is_match)
                    .filter(|b| b.patterns.as_ref().is_none_or(|p| patterns_match(p, &alias)))
                    .flat_map(|b| b.entries.iter())
                    .find(|(k, _)| k == key)
                    .map(|(_, v)| v.clone())
            };
            let unless_none = |v: Option<String>| v.filter(|v| !v.eq_ignore_ascii_case("none"));
            let identity_file = first("identityfile").filter(|f| !f.eq_ignore_ascii_case("none")).map(|f| expand_tilde(&f, home));
            let identity_exists = identity_file.as_deref().is_some_and(|f| exists(f) || exists(&format!("{f}.pub")));
            SshHost {
                hostname: first("hostname").map(|h| h.replace("%h", &alias)),
                user: first("user"),
                port: first("port").and_then(|p| p.parse().ok()).filter(|p| *p > 0),
                identity_file,
                proxy_jump: unless_none(first("proxyjump")),
                proxy_command: unless_none(first("proxycommand")),
                identity_exists,
                alias,
            }
        })
        .collect()
}

/// `<home>/.ssh/config` of this computer (empty if there is none).
pub fn read_default(home: &Path) -> Vec<SshHost> {
    read_file(&home.join(".ssh").join("config"), home)
}

/// Another config file read as the user's (the isolated test profile, sshroute::config_paths): Includes are still taken
/// from `~/.ssh`, as ssh does with `-F`.
pub fn read_file(config: &Path, home: &Path) -> Vec<SshHost> {
    let ssh_dir = home.join(".ssh");
    match read_capped(config) {
        Some(text) => parse_with(&text, &ssh_dir, home, &|f| Path::new(f).is_file()),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(text: &str) -> Vec<SshHost> {
        parse_with(text, Path::new("/h/.ssh"), Path::new("/h"), &|_| false)
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let mut b = [0u8; 4];
        let _ = getrandom::fill(&mut b);
        let d = std::env::temp_dir().join(format!("orchestra-sshcfg-{tag}-{:08x}", u32::from_le_bytes(b)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn parses_aliases_and_fields() {
        let cfg = r#"
# comment
Host *
    ServerAliveInterval 30

Host prod web1 web2
    HostName 10.0.0.5
    User deploy
    Port 2222
    IdentityFile ~/.ssh/id_prod
    ProxyJump bastion

Host bastion
    HostName=bastion.example.com
    User ops

Host *.internal !secret
    User nobody

Match host something
    User ignored
"#;
        let h = p(cfg);
        let names: Vec<_> = h.iter().map(|x| x.alias.as_str()).collect();
        assert_eq!(names, ["prod", "web1", "web2", "bastion"]);
        assert_eq!(h[0].hostname.as_deref(), Some("10.0.0.5"));
        assert_eq!(h[0].port, Some(2222));
        assert_eq!(h[0].proxy_jump.as_deref(), Some("bastion"));
        assert_eq!(h[0].identity_file.as_deref(), Some("/h/.ssh/id_prod"));
        assert_eq!(h[1].user.as_deref(), Some("deploy"));
        assert_eq!(h[3].hostname.as_deref(), Some("bastion.example.com"));
        assert_eq!(h[3].user.as_deref(), Some("ops"));
        assert_eq!(h[3].proxy_jump, None);
    }

    #[test]
    fn first_value_wins_and_host_star_fills_in() {
        let hosts = p("User root\n\nHost web db\n  HostName 10.0.0.%h\n  Port 2200\nHost web\n  User deploy\n  Port 9\n  IdentityFile ~/.ssh/web\nHost *\n  User nobody\n  IdentityFile ~/.ssh/id_rsa\n");
        assert_eq!(hosts.len(), 2);
        let web = &hosts[0];
        assert_eq!(web.hostname.as_deref(), Some("10.0.0.web"));
        assert_eq!(web.user.as_deref(), Some("root"), "what comes before the first Host wins");
        assert_eq!(web.port, Some(2200), "the first matching block wins over a later one");
        assert_eq!(web.identity_file.as_deref(), Some("/h/.ssh/web"));
        assert_eq!(hosts[1].identity_file.as_deref(), Some("/h/.ssh/id_rsa"), "Host * fills in what is missing");
    }

    #[test]
    fn patterns_are_not_hosts_and_negation_excludes() {
        let hosts = p("Host *.corp !bastion.corp\n  User c\nHost bastion.corp app.corp\n  Port 22\nMatch host x\n  User m\n");
        let names: Vec<&str> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(names, vec!["bastion.corp", "app.corp"]);
        assert_eq!(hosts[0].user, None, "the negation keeps bastion.corp out of *.corp");
        assert_eq!(hosts[1].user.as_deref(), Some("c"));
    }

    #[test]
    fn match_blocks_never_apply() {
        let hosts = p("Host a\n  HostName 1.1.1.1\nMatch all\n  User intruder\n  Port 1\n");
        assert_eq!(hosts[0].user, None);
        assert_eq!(hosts[0].port, None);
    }

    #[test]
    fn none_values_and_bad_ports() {
        let hosts = p("Host a\n  ProxyJump none\n  ProxyCommand NONE\n  Port 0\n  IdentityFile none\nHost *\n  ProxyJump hop\n");
        assert_eq!(hosts[0].proxy_jump, None, "ProxyJump none wins (first value) and means unset");
        assert_eq!(hosts[0].proxy_command, None);
        assert_eq!(hosts[0].port, None);
        assert_eq!(hosts[0].identity_file, None);
    }

    #[test]
    fn proxycommand_is_kept() {
        let h = p("Host viaprox\n    HostName 10.1.1.1\n    ProxyCommand nc -X 5 -x proxy:1080 %h %p\nHost direct\n    HostName 10.1.1.2\n");
        assert_eq!(h[0].proxy_command.as_deref(), Some("nc -X 5 -x proxy:1080 %h %p"));
        assert_eq!(h[1].proxy_command, None);
    }

    #[test]
    fn identity_exists_checks_the_key_or_its_pub() {
        let only_pub = |f: &str| f == "/h/.ssh/a.pub";
        let h = parse_with("Host a\n  IdentityFile ~/.ssh/a\nHost b\n  IdentityFile ~/.ssh/b\n", Path::new("/h/.ssh"), Path::new("/h"), &only_pub);
        assert!(h[0].identity_exists, "with only the .pub (1Password) too");
        assert!(!h[1].identity_exists);
    }

    #[test]
    fn includes_are_followed_with_globs_and_home() {
        let home = tmpdir("inc");
        let ssh = home.join(".ssh");
        std::fs::create_dir_all(ssh.join("conf.d")).unwrap();
        std::fs::write(ssh.join("conf.d").join("b.conf"), "Host incb\n  HostName 5.5.5.6\n").unwrap();
        std::fs::write(ssh.join("conf.d").join("a.conf"), "Host inca\n  HostName 5.5.5.5\n").unwrap();
        std::fs::write(ssh.join("conf.d").join("skip.txt"), "Host nope\n").unwrap();
        std::fs::write(home.join("extra"), "Host extra\n").unwrap();
        let hosts = parse_with("Include conf.d/*.conf ~/extra\nHost top\nHost *\n  User u\n", &ssh, &home, &|_| false);
        let names: Vec<&str> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(names, vec!["inca", "incb", "extra", "top"]);
        assert!(hosts.iter().all(|h| h.user.as_deref() == Some("u")));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn lines_after_an_include_stay_in_their_host_block() {
        let home = tmpdir("incblk");
        let ssh = home.join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        std::fs::write(ssh.join("more"), "Host other
  User o
").unwrap();
        let hosts = parse_with("Host web
  Include more
  User w
  Port 2200
", &ssh, &home, &|_| false);
        let web = hosts.iter().find(|h| h.alias == "web").unwrap();
        let other = hosts.iter().find(|h| h.alias == "other").unwrap();
        assert_eq!(web.user.as_deref(), Some("w"), "the parent block resumes after the Include");
        assert_eq!(web.port, Some(2200));
        assert_eq!(other.user.as_deref(), Some("o"));
        assert_eq!(other.port, None, "web's lines never leak into the included block");
        // At the top: global options after an Include are global again.
        let hosts = parse_with("Include more\nUser g\nHost a\n", &ssh, &home, &|_| false);
        assert_eq!(hosts.iter().find(|h| h.alias == "a").unwrap().user.as_deref(), Some("g"));
        assert_eq!(hosts.iter().find(|h| h.alias == "other").unwrap().user.as_deref(), Some("o"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn include_loops_and_floods_are_capped() {
        let home = tmpdir("loop");
        let ssh = home.join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        // Includes itself: stops at the depth / file cap instead of looping forever.
        std::fs::write(ssh.join("config"), "Host self\nInclude config\n").unwrap();
        let hosts = read_default(&home);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].alias, "self");
        // An oversized include is ignored.
        std::fs::write(ssh.join("big"), format!("Host huge\n{}", "#".repeat(MAX_FILE_BYTES as usize))).unwrap();
        assert_eq!(parse_with("Include big\nHost x\n", &ssh, &home, &|_| false).len(), 1);
        // At most MAX_FILES included files.
        for i in 0..MAX_FILES + 5 {
            std::fs::write(ssh.join(format!("f{i:03}.conf")), format!("Host f{i}\n")).unwrap();
        }
        assert_eq!(parse_with("Include f*.conf\n", &ssh, &home, &|_| false).len(), MAX_FILES);
        // A BOM does not hide the first line.
        std::fs::write(ssh.join("config"), "\u{feff}Host bom\n").unwrap();
        assert_eq!(read_default(&home)[0].alias, "bom");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn empty() {
        assert!(p("").is_empty());
        assert!(p("# only comments\n\n").is_empty());
        assert!(read_default(Path::new("Z:/does/not/exist")).is_empty());
    }
}
