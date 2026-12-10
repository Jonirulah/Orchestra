//! How `ssh` would reach a host name, as far as the sidebar's country flags need to know (geoip.rs): the effective
//! `HostName`, whether a `ProxyJump` / `ProxyCommand` applies and the `AddressFamily`, taken from `~/.ssh/config` (then the system-wide ssh_config) the
//! way ssh reads it: `Host` patterns (with `*`, `?` and `!negation`), first value wins, `Include` files followed.
//!
//! Conservative on purpose: whatever cannot be evaluated without running something (`Match exec`, `Match user`,
//! canonicalisation, unknown `%` tokens, an `Include` that can't be read) marks the name `unsure`, and the caller then
//! does not resolve it at all. `ssh -G` is never run (a `Match exec` line would run a command).
//! sshcfg.rs is the other reader: it lists the concrete aliases for the sidebar and is left as it is.

use std::path::{Path, PathBuf};

/// One parsed line of an ssh config (Include already read, recursively).
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// `Host` patterns, lowercased.
    Host(Vec<String>),
    /// `Match` arguments, as written.
    Match(String),
    /// keyword (lowercased) and value.
    Kv(String, String),
    /// `Include`: each file's lines, or `Err` for one that exists but could not be read or listed.
    Include(Vec<Result<Vec<Item>, ()>>),
}

/// What applies to a name. `unsure` = something that could change the route could not be evaluated.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Route {
    pub hostname: Option<String>,
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    pub address_family: Option<String>,
    pub unsure: bool,
}

impl Route {
    /// A jump host or a proxy command is in the way ("none" switches them off, as in ssh).
    pub fn via_proxy(&self) -> bool {
        let set = |v: &Option<String>| v.as_deref().is_some_and(|x| !x.trim().eq_ignore_ascii_case("none"));
        set(&self.proxy_jump) || set(&self.proxy_command)
    }
}

/// ssh's own limit for nested Include.
const MAX_DEPTH: usize = 16;

fn split_kv(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let idx = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
    let key = line[..idx].to_ascii_lowercase();
    let rest = line[idx..].trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    Some((key, rest.trim().to_string()))
}

fn unquote(s: &str) -> &str {
    s.trim().trim_matches('"')
}

/// Arguments of a line as ssh splits them: whitespace, except inside double quotes (which are removed).
fn words(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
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

/// Parses a config text. `include(path pattern)` returns the text of each file the pattern names (`Err` = exists
/// but unreadable); it is called with the depth so a loop of Includes ends.
pub fn parse_with(text: &str, depth: usize, include: &dyn Fn(&str, usize) -> Vec<Result<String, ()>>) -> Vec<Item> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let Some((key, val)) = split_kv(raw) else { continue };
        match key.as_str() {
            "host" => out.push(Item::Host(words(&val).iter().map(|p| p.to_ascii_lowercase()).collect())),
            "match" => out.push(Item::Match(val)),
            "include" => {
                let mut files = Vec::new();
                for pat in words(&val).iter().map(String::as_str) {
                    if depth >= MAX_DEPTH {
                        files.push(Err(()));
                        continue;
                    }
                    for f in include(pat, depth + 1) {
                        files.push(f.map(|t| parse_with(&t, depth + 1, include)));
                    }
                }
                out.push(Item::Include(files));
            }
            _ => out.push(Item::Kv(key, unquote(&val).to_string())),
        }
    }
    out
}

/// The ssh config file Orchestra reads: `~/.ssh/config` (USERPROFILE, else HOME), or the file in `ORCHESTRA_SSH_CONFIG`
/// (isolated test profiles, like ORCHESTRA_DATA_DIR). Returns (file, home, folder for relative Includes).
pub fn user_config_path() -> Option<(PathBuf, PathBuf, PathBuf)> {
    let home: PathBuf = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?.into();
    if let Some(f) = std::env::var_os("ORCHESTRA_SSH_CONFIG").filter(|v| !v.is_empty()).map(PathBuf::from) {
        let dir = f.parent().map(Path::to_path_buf).unwrap_or_else(|| home.join(".ssh"));
        return Some((f, home, dir));
    }
    let dir = home.join(".ssh");
    Some((dir.join("config"), home, dir))
}

/// The system-wide ssh config, read by ssh after the user's (first value still wins): `%PROGRAMDATA%\ssh\ssh_config` on
/// Windows, `/etc/ssh/ssh_config` elsewhere; `ORCHESTRA_SSH_SYSTEM_CONFIG` points elsewhere (tests). Returns (file, folder
/// for relative Includes).
pub fn system_config_path() -> Option<(PathBuf, PathBuf)> {
    let f: PathBuf = match std::env::var_os("ORCHESTRA_SSH_SYSTEM_CONFIG").filter(|v| !v.is_empty()) {
        Some(f) => f.into(),
        None if cfg!(windows) => PathBuf::from(std::env::var_os("PROGRAMDATA")?).join("ssh").join("ssh_config"),
        None => PathBuf::from("/etc/ssh/ssh_config"),
    };
    let dir = f.parent()?.to_path_buf();
    Some((f, dir))
}

/// One config file, Includes followed. Missing = nothing; there but unreadable = a marker that makes every name unsure.
fn load_file(file: &Path, home: &Path, dir: &Path) -> Vec<Item> {
    match std::fs::read_to_string(file) {
        Ok(text) => parse_with(&text, 0, &|pat, _| read_include(home, dir, pat)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(_) => vec![Item::Include(vec![Err(())])],
    }
}

/// The user's ssh config and then the system-wide one, Includes followed. Empty when there is none.
pub fn load_user() -> Vec<Item> {
    let Some((file, home, ssh_dir)) = user_config_path() else { return vec![] };
    let mut items = load_file(&file, &home, &ssh_dir);
    if let Some((sys, sys_dir)) = system_config_path() {
        // Lines of the system file come after the user's and start with no Host block open, like ssh's second file.
        items.push(Item::Host(vec!["*".into()]));
        items.extend(load_file(&sys, &home, &sys_dir));
    }
    items
}

/// Files of an `Include` pattern: `~/` = home, relative = in ~/.ssh; `*` / `?` only in the file name (a wildcard in a
/// folder name is not followed: `Err`, so the names it could cover are not resolved). No match = nothing, like ssh.
fn read_include(home: &Path, ssh_dir: &Path, pat: &str) -> Vec<Result<String, ()>> {
    let p = if let Some(rest) = pat.strip_prefix("~/").or_else(|| pat.strip_prefix("~\\")) {
        home.join(rest)
    } else if Path::new(pat).is_absolute() {
        PathBuf::from(pat)
    } else {
        ssh_dir.join(pat)
    };
    let (Some(dir), Some(file)) = (p.parent(), p.file_name().and_then(|f| f.to_str())) else { return vec![Err(())] };
    if dir.to_string_lossy().contains(['*', '?']) || pat.contains(['%', '$']) {
        return vec![Err(())];
    }
    if !file.contains(['*', '?']) {
        return match std::fs::read_to_string(&p) {
            Ok(t) => vec![Ok(t)],
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(_) => vec![Err(())],
        };
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut names: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.file_name().to_str().is_some_and(|n| glob(&file.to_ascii_lowercase(), &n.to_ascii_lowercase())))
        .map(|e| e.path())
        .collect();
    names.sort();
    names.iter().map(|f| std::fs::read_to_string(f).map_err(|_| ())).collect()
}

/// `*` and `?` wildcards (ssh's match_pattern), on already-lowercased text.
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

/// ssh's pattern lists: no negated pattern matches and at least one plain one does.
fn list_matches<'a>(name: &str, pats: impl IntoIterator<Item = &'a str>) -> bool {
    let mut hit = false;
    for p in pats {
        let p = p.to_ascii_lowercase();
        if let Some(neg) = p.strip_prefix('!') {
            if glob(neg, name) {
                return false;
            }
        } else if glob(&p, name) {
            hit = true;
        }
    }
    hit
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    No,
    Maybe,
    Yes,
}

/// A block can't be more active than the Include it sits in.
fn cap(a: Act, ceiling: Act) -> Act {
    match (a, ceiling) {
        (Act::No, _) | (_, Act::No) => Act::No,
        (Act::Maybe, _) | (_, Act::Maybe) => Act::Maybe,
        _ => Act::Yes,
    }
}

/// `Match` line: `all`, `host` and `originalhost` are evaluated; anything else (exec, user, localuser, localnetwork,
/// canonical, final, tagged…) is "maybe". All criteria must hold, so one that surely fails makes the block inactive.
fn match_line(args: &str, name: &str, route: &Route) -> Act {
    let toks = words(args);
    let mut result = Act::Yes;
    let mut i = 0;
    while i < toks.len() {
        let (neg, kw) = match toks[i].strip_prefix('!') {
            Some(k) => (true, k.to_ascii_lowercase()),
            None => (false, toks[i].to_ascii_lowercase()),
        };
        i += 1;
        let one = match kw.as_str() {
            "all" => Act::Yes,
            "canonical" | "final" => Act::Maybe,
            "host" | "originalhost" => {
                let Some(arg) = toks.get(i) else { return Act::Maybe };
                i += 1;
                let pats: Vec<&str> = arg.split(',').collect();
                let orig = list_matches(name, pats.iter().copied());
                // `host` is matched against the name ssh is about to use; before or after HostName depends on the pass,
                // so both must agree.
                let r = if kw == "host" {
                    let after = route.hostname.as_deref().map(|h| list_matches(&h.to_ascii_lowercase(), pats.iter().copied()));
                    match after {
                        Some(a) if a != orig => None,
                        _ => Some(orig),
                    }
                } else {
                    Some(orig)
                };
                match r {
                    Some(m) if m != neg => Act::Yes,
                    Some(_) => Act::No,
                    None => Act::Maybe,
                }
            }
            _ => {
                if toks.get(i).is_some() {
                    i += 1;
                }
                Act::Maybe
            }
        };
        result = match (result, one) {
            (Act::No, _) | (_, Act::No) => Act::No,
            (Act::Maybe, _) | (_, Act::Maybe) => Act::Maybe,
            _ => Act::Yes,
        };
    }
    result
}

/// Keywords that change where the connection goes.
fn routing_key(k: &str) -> bool {
    matches!(k, "hostname" | "proxyjump" | "proxycommand" | "addressfamily" | "canonicalizehostname")
}

fn walk(items: &[Item], name: &str, act: &mut Act, ceiling: Act, r: &mut Route) {
    for it in items {
        match it {
            Item::Host(p) => *act = cap(if list_matches(name, p.iter().map(String::as_str)) { Act::Yes } else { Act::No }, ceiling),
            Item::Match(args) => *act = cap(match_line(args, name, r), ceiling),
            Item::Kv(k, v) if routing_key(k) => match *act {
                Act::No => {}
                Act::Maybe => r.unsure = true,
                Act::Yes => {
                    let slot = match k.as_str() {
                        "hostname" => &mut r.hostname,
                        "proxyjump" => &mut r.proxy_jump,
                        "proxycommand" => &mut r.proxy_command,
                        "addressfamily" => &mut r.address_family,
                        _ => {
                            // CanonicalizeHostname yes/always: ssh may rewrite the name and read the config again.
                            if !v.eq_ignore_ascii_case("no") {
                                r.unsure = true;
                            }
                            continue;
                        }
                    };
                    if slot.is_none() {
                        *slot = Some(v.clone());
                    }
                }
            },
            Item::Kv(..) => {}
            Item::Include(files) => {
                if *act == Act::No {
                    continue;
                }
                let outer = *act;
                for f in files {
                    match f {
                        Ok(sub) => {
                            let mut a = outer;
                            walk(sub, name, &mut a, outer, r);
                        }
                        Err(()) => r.unsure = true,
                    }
                }
                *act = outer;
            }
        }
    }
}

/// The route ssh would take for `name` (as typed: an alias, a host name or an address).
pub fn route(items: &[Item], name: &str) -> Route {
    let mut r = Route::default();
    let mut act = Act::Yes; // lines before the first Host / Match apply to every host
    walk(items, &name.to_ascii_lowercase(), &mut act, Act::Yes, &mut r);
    r
}

/// `HostName` with its tokens: `%h` = the name as typed, `%%` = `%`. Any other token → None (not evaluated).
pub fn expand_hostname(hostname: &str, name: &str) -> Option<String> {
    let mut out = String::new();
    let mut it = hostname.chars();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('h') => out.push_str(name),
            Some('%') => out.push('%'),
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
#[path = "sshroute_tests.rs"]
mod tests;
