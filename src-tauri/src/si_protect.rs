//! A barrier against the obvious write into Orchestra's own folders (`<data>/si`, `<data>/bin`, `<data>/guard`): the
//! settings of the Super Intelligence mode, the programs the hooks run and the guard rules. An agent that could write
//! there could switch its own checks off with one file write.
//!
//! Decided from one tool call alone (no transcript, no disk access): the file tools by the path they write, a shell
//! command by what it obviously writes or removes (redirections, `tee`, `rm`/`del`/`Remove-Item`, `mv`/`Move-Item`, the
//! destination of `cp`/`Copy-Item`, `Set-Content`/`Out-File`/`Add-Content`, `sed -i`, `New-Item`, `truncate`,
//! `git checkout|restore|clean` …). Reading, listing, searching or copying FROM those folders is never refused, and a
//! command that merely names them (`rg … guard/`, a commit message) is not a write.
//!
//! What it does NOT stop (it is not a sandbox): a `cd` in one call and a relative write in the next, paths built from
//! variables, encoded commands (base64), a script or program that writes the file itself (`python x.py`, `node -e`),
//! 8.3 short names, junctions and links that point into the folders, and tools other than the shell and file tools.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The code the agent gets with a refusal (the detail goes to the hook log only).
pub(crate) const DENY_CODE: &str = "SI-P1";

const FILE_TOOLS: &[&str] = &["Write", "Edit", "MultiEdit", "NotebookEdit"];
const SHELL_TOOLS: &[&str] = &["Bash", "PowerShell"];

/// The folders that home-relative forms (`~`, `$HOME`, `%APPDATA%` …) stand for.
#[derive(Debug, Clone, Default)]
pub(crate) struct Homes {
    pub home: Option<String>,
    pub appdata: Option<String>,
    pub localappdata: Option<String>,
}

impl Homes {
    pub fn from_env() -> Homes {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        Homes { home: var("USERPROFILE").or_else(|| var("HOME")), appdata: var("APPDATA"), localappdata: var("LOCALAPPDATA") }
    }
}

/// What a refused call would have written: the path relative to the data folder (for the hook log).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hit {
    pub target: String,
}

/// Does this tool call write into (or remove) one of `dirs`? (For the guard hook, which switches to it at the merge.) `cwd` = the agent's working folder (relative paths are
/// resolved against it). Fails open: whatever cannot be read is not a write.
#[allow(dead_code)]
pub(crate) fn writes_into(tool: &str, input: &Value, cwd: &str, dirs: &[PathBuf]) -> bool {
    write_hit(tool, input, cwd, dirs, &Homes::from_env()).is_some()
}

/// [`writes_into`] with the home folders given, and what it hit.
pub(crate) fn write_hit(tool: &str, input: &Value, cwd: &str, dirs: &[PathBuf], homes: &Homes) -> Option<Hit> {
    let dirs: Vec<String> = dirs.iter().filter_map(|d| norm(&d.to_string_lossy(), None, homes).map(|(p, _)| p)).filter(|d| !d.is_empty()).collect();
    if dirs.is_empty() {
        return None;
    }
    let cwd = norm(cwd, None, homes).map(|(p, _)| p);
    let ctx = Ctx { dirs: &dirs, homes };
    if FILE_TOOLS.contains(&tool) {
        let p = input["file_path"].as_str().or_else(|| input["notebook_path"].as_str())?;
        return ctx.check(p, cwd.as_deref(), false);
    }
    if SHELL_TOOLS.contains(&tool) {
        let cmd = input["command"].as_str()?;
        if cmd.len() > 64 * 1024 {
            return None;
        }
        return ctx.command(cmd, cwd, 0);
    }
    None
}

struct Ctx<'a> {
    dirs: &'a [String],
    homes: &'a Homes,
}

impl Ctx<'_> {
    /// `removal` = the path is removed or moved away: removing a folder ABOVE a protected one removes it too.
    fn check(&self, raw: &str, cwd: Option<&str>, removal: bool) -> Option<Hit> {
        let (p, glob) = norm(raw, cwd, self.homes)?;
        for d in self.dirs {
            let inside = p == *d || d.is_empty() || p.starts_with(&format!("{d}/"));
            let above = (removal || glob) && d.starts_with(&format!("{}/", p.trim_end_matches('/')));
            if inside || above {
                let data = d.rsplit_once('/').map_or("", |(a, _)| a);
                let target = match p.strip_prefix(&format!("{data}/")) {
                    Some(rel) if inside => rel.to_string(),
                    _ => "(a folder that holds them)".to_string(),
                };
                return Some(Hit { target });
            }
        }
        None
    }

    fn command(&self, cmd: &str, mut cwd: Option<String>, depth: u32) -> Option<Hit> {
        if depth > 3 {
            return None;
        }
        // .NET file calls from PowerShell: every quoted path in them.
        static NET: OnceLock<regex::Regex> = OnceLock::new();
        let net = NET.get_or_init(|| {
            regex::Regex::new(r#"(?i)\[(?:system\.)?io\.(?:file|directory)\]::(write\w*|append\w*|delete|move|copy|create\w*|replace|openwrite)\s*\(([^)]*)\)"#).expect("regex")
        });
        static STR: OnceLock<regex::Regex> = OnceLock::new();
        let strs = STR.get_or_init(|| regex::Regex::new(r#""([^"]*)"|'([^']*)'"#).expect("regex"));
        for c in net.captures_iter(cmd) {
            let args: Vec<String> = strs.captures_iter(&c[2]).map(|s| s.get(1).or_else(|| s.get(2)).map_or(String::new(), |m| m.as_str().to_string())).collect();
            let copy = c[1].eq_ignore_ascii_case("copy");
            for (i, a) in args.iter().enumerate() {
                if copy && i + 1 != args.len() {
                    continue;
                }
                if let Some(h) = self.check(a, cwd.as_deref(), true) {
                    return Some(h);
                }
            }
        }
        for seg in segments(&strip_heredocs(cmd)) {
            let (words, redirects) = tokens(&seg);
            for t in &redirects {
                if let Some(h) = self.check(t, cwd.as_deref(), false) {
                    return Some(h);
                }
            }
            // Wrappers and variable assignments in front of the command.
            let mut i = 0;
            while i < words.len() {
                let w = words[i].to_lowercase();
                let assign = w.find('=').is_some_and(|k| k > 0 && w[..k].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
                if assign || matches!(w.as_str(), "sudo" | "env" | "command" | "nohup" | "time" | "exec" | "&" | "builtin" | "doas") {
                    i += 1;
                } else {
                    break;
                }
            }
            let words = &words[i..];
            let Some(first) = words.first() else { continue };
            let verb = verb_of(first);
            let args = &words[1..];
            match verb.as_str() {
                "cd" | "set-location" | "sl" | "pushd" | "chdir" => {
                    if let Some(a) = args.iter().find(|a| !a.starts_with('-')) {
                        cwd = norm(a, cwd.as_deref(), self.homes).map(|(p, _)| p);
                    }
                    continue;
                }
                "bash" | "sh" | "zsh" | "dash" | "pwsh" | "powershell" | "cmd" => {
                    let k = args.iter().position(|a| matches!(a.to_lowercase().as_str(), "-c" | "-command" | "/c" | "/k" | "-lc"));
                    if let Some(k) = k {
                        let inner = args[k + 1..].join(" ");
                        if let Some(h) = self.command(&inner, cwd.clone(), depth + 1) {
                            return Some(h);
                        }
                    }
                    continue;
                }
                _ => {}
            }
            let a = Args::of(&verb, args);
            let removal_paths: Vec<&String>;
            let write_paths: Vec<&String>;
            match verb.as_str() {
                "rm" | "rmdir" | "rd" | "del" | "erase" | "unlink" | "shred" | "remove-item" | "ri" | "mv" | "move" | "move-item" | "mi" | "ren"
                | "rename" | "rename-item" | "rni" => {
                    removal_paths = a.all();
                    write_paths = vec![];
                }
                "touch" | "truncate" | "mkdir" | "md" | "new-item" | "ni" | "tee" | "tee-object" | "ln" | "chmod" | "chown" | "out-file" | "clear-content"
                | "clc" | "install" => {
                    removal_paths = vec![];
                    write_paths = a.all();
                }
                "set-content" | "sc" | "add-content" | "ac" => {
                    removal_paths = vec![];
                    write_paths = a.named.iter().chain(a.pos.first()).collect();
                }
                "cp" | "copy" | "copy-item" | "cpi" | "xcopy" | "rsync" | "scp" => {
                    removal_paths = vec![];
                    write_paths = match a.dest.as_ref() {
                        Some(d) => vec![d],
                        None if a.pos.len() >= 2 => a.pos.last().into_iter().collect(),
                        None => vec![],
                    };
                }
                "robocopy" => {
                    removal_paths = vec![];
                    write_paths = a.pos.get(1).into_iter().collect();
                }
                "sed" | "perl" => {
                    let in_place = args.iter().any(|x| x == "--in-place" || (x.starts_with('-') && !x.starts_with("--") && x.contains('i')));
                    removal_paths = vec![];
                    write_paths = if in_place { a.pos.iter().collect() } else { vec![] };
                }
                "dd" => {
                    removal_paths = vec![];
                    write_paths = args.iter().filter(|x| x.to_lowercase().starts_with("of=")).collect();
                }
                "git" => {
                    // `git -C <dir>` moves the base; the subcommand is the first word that is not an option.
                    let mut base = cwd.clone();
                    let mut k = 0;
                    while k < args.len() && args[k].starts_with('-') {
                        if args[k] == "-C" {
                            base = args.get(k + 1).and_then(|d| norm(d, cwd.as_deref(), self.homes)).map(|(p, _)| p);
                            k += 1;
                        } else if args[k] == "-c" {
                            k += 1;
                        }
                        k += 1;
                    }
                    let sub = args.get(k).map(|s| s.to_lowercase()).unwrap_or_default();
                    if matches!(sub.as_str(), "checkout" | "restore" | "clean" | "rm" | "mv") {
                        for p in args[k + 1..].iter().filter(|x| !x.starts_with('-')) {
                            if let Some(h) = self.check(p, base.as_deref(), true) {
                                return Some(h);
                            }
                        }
                    }
                    continue;
                }
                _ => {
                    removal_paths = vec![];
                    write_paths = vec![];
                }
            }
            for p in removal_paths {
                if let Some(h) = self.check(p, cwd.as_deref(), true) {
                    return Some(h);
                }
            }
            let dd_free: Vec<String> = write_paths.iter().map(|p| if verb == "dd" { p[3..].to_string() } else { (*p).clone() }).collect();
            for p in dd_free.iter().chain(a.out.iter()) {
                if let Some(h) = self.check(p, cwd.as_deref(), false) {
                    return Some(h);
                }
            }
        }
        None
    }
}

/// `C:\x\rm.exe` -> `rm`.
fn verb_of(w: &str) -> String {
    let w = w.replace('\\', "/");
    let base = w.rsplit('/').next().unwrap_or(&w).to_lowercase();
    base.strip_suffix(".exe").map(str::to_string).unwrap_or(base)
}

/// The arguments of one command: positionals, values of path options, the copy destination, output files.
#[derive(Default)]
struct Args {
    pos: Vec<String>,
    named: Vec<String>,
    dest: Option<String>,
    /// `-OutFile`, `curl -o`, `wget -O`: files written whatever the command.
    out: Vec<String>,
}

impl Args {
    fn of(verb: &str, args: &[String]) -> Args {
        const VALUE_OPTS: &[&str] = &[
            "-value", "-encoding", "-itemtype", "-type", "-inputobject", "-delimiter", "-filter", "-include", "-exclude", "-name", "-newname", "-stream",
            "-credential", "--expression", "--size", "--mode", "--reference",
        ];
        const PATH_OPTS: &[&str] = &["-path", "-literalpath", "-lp", "-filepath", "-target"];
        let mut a = Args::default();
        let mut i = 0;
        while i < args.len() {
            let w = &args[i];
            let l = w.to_lowercase();
            let next = args.get(i + 1).cloned();
            if l == "--" {
                a.pos.extend(args[i + 1..].iter().cloned());
                break;
            }
            if l.starts_with('-') && l.len() > 1 {
                let curl_out = (verb == "curl" && (w == "-o" || l == "--output")) || (verb == "wget" && (w == "-O" || l == "--output-document"));
                if l == "-outfile" || curl_out {
                    a.out.extend(next);
                    i += 2;
                } else if l == "-destination" || l == "-t" || l == "--target-directory" {
                    a.dest = next;
                    i += 2;
                } else if PATH_OPTS.contains(&l.as_str()) {
                    a.named.extend(next);
                    i += 2;
                } else if VALUE_OPTS.contains(&l.as_str()) {
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            a.pos.push(w.clone());
            i += 1;
        }
        a
    }

    fn all(&self) -> Vec<&String> {
        self.named.iter().chain(self.pos.iter()).chain(self.dest.iter()).collect()
    }
}

/// Removes heredoc bodies (`<<'EOF' … EOF`): their lines are data, not commands.
fn strip_heredocs(cmd: &str) -> String {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    let r = R.get_or_init(|| regex::Regex::new(r#"<<-?\s*["']?([A-Za-z_][A-Za-z0-9_]*)["']?"#).expect("regex"));
    let mut out: Vec<&str> = Vec::new();
    let mut delim: Option<String> = None;
    for line in cmd.split('\n') {
        if let Some(d) = &delim {
            if line.trim() == d {
                delim = None;
            }
            continue;
        }
        out.push(line);
        if let Some(c) = r.captures(line) {
            delim = Some(c[1].to_string());
        }
    }
    out.join("\n")
}

/// Pieces of a command line: split on `;`, `&&`, `||`, `|`, `&` and newlines outside quotes (`2>&1`, `&>` are kept).
fn segments(cmd: &str) -> Vec<String> {
    let c: Vec<char> = cmd.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for i in 0..c.len() {
        let ch = c[i];
        if let Some(q) = quote {
            cur.push(ch);
            if ch == q && !(q == '"' && i > 0 && c[i - 1] == '\\' && cur.len() > 1) {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                cur.push(ch);
            }
            '&' if (i > 0 && matches!(c[i - 1], '>' | '<')) || c.get(i + 1) == Some(&'>') => cur.push(ch),
            ';' | '|' | '&' | '\n' => {
                if !cur.trim().is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

/// Words of one piece (quotes removed) and the targets of its output redirections.
fn tokens(seg: &str) -> (Vec<String>, Vec<String>) {
    let c: Vec<char> = seg.chars().collect();
    let mut words = Vec::new();
    let mut redirects = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut redirect_next = false;
    let mut i = 0;
    let flush = |cur: &mut String, started: &mut bool, redirect_next: &mut bool, words: &mut Vec<String>, redirects: &mut Vec<String>| {
        if *started {
            if *redirect_next {
                redirects.push(std::mem::take(cur));
                *redirect_next = false;
            } else {
                words.push(std::mem::take(cur));
            }
        }
        cur.clear();
        *started = false;
    };
    while i < c.len() {
        let ch = c[i];
        match ch {
            '\'' => {
                started = true;
                i += 1;
                while i < c.len() && c[i] != '\'' {
                    cur.push(c[i]);
                    i += 1;
                }
            }
            '"' => {
                started = true;
                i += 1;
                while i < c.len() && c[i] != '"' {
                    if c[i] == '\\' && c.get(i + 1) == Some(&'"') {
                        i += 1;
                    }
                    cur.push(c[i]);
                    i += 1;
                }
            }
            '\\' if c.get(i + 1) == Some(&' ') => {
                started = true;
                cur.push(' ');
                i += 1;
            }
            ' ' | '\t' | '\r' => flush(&mut cur, &mut started, &mut redirect_next, &mut words, &mut redirects),
            '>' => {
                // A descriptor number or `&`/`*` right before belongs to the operator (`2>`, `&>`, `*>`).
                if started && !redirect_next && (cur.chars().all(|x| x.is_ascii_digit()) || cur == "&" || cur == "*") {
                    cur.clear();
                    started = false;
                } else {
                    flush(&mut cur, &mut started, &mut redirect_next, &mut words, &mut redirects);
                }
                let mut j = i + 1;
                if matches!(c.get(j), Some('>') | Some('|')) {
                    j += 1;
                }
                // `>&2`, `>&-`: a descriptor, not a file.
                if c.get(j) == Some(&'&') {
                    j += 1;
                    while j < c.len() && (c[j].is_ascii_digit() || c[j] == '-') {
                        j += 1;
                    }
                    i = j;
                    continue;
                }
                redirect_next = true;
                i = j;
                continue;
            }
            _ => {
                started = true;
                cur.push(ch);
            }
        }
        i += 1;
    }
    flush(&mut cur, &mut started, &mut redirect_next, &mut words, &mut redirects);
    (words, redirects)
}

/// A path in one canonical spelling: home forms expanded, `\` -> `/`, `\\?\` and Git Bash `/c/` forms undone, resolved
/// against `cwd`, `.`/`..` folded, lower case. The flag says a wildcard cut it short (the folder before it is kept).
/// `None` = it cannot be known (an unknown variable, a relative path without a cwd).
pub(crate) fn norm(raw: &str, cwd: Option<&str>, homes: &Homes) -> Option<(String, bool)> {
    let mut s = raw.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
    if s.is_empty() {
        return None;
    }
    // Home forms, only at the start.
    let lower = s.to_lowercase();
    let forms: [(&[&str], &Option<String>); 3] = [
        (&["~", "$home", "${home}", "$env:home", "$env:userprofile", "%userprofile%", "$userprofile", "${userprofile}", "%home%"], &homes.home),
        (&["$env:appdata", "%appdata%", "$appdata", "${appdata}"], &homes.appdata),
        (&["$env:localappdata", "%localappdata%", "$localappdata", "${localappdata}"], &homes.localappdata),
    ];
    let mut expanded = false;
    'outer: for (names, value) in forms {
        for n in names {
            if lower.starts_with(n) && matches!(lower.as_bytes().get(n.len()), None | Some(b'/') | Some(b'\\')) {
                let v = value.as_ref()?;
                s = format!("{v}{}", &s[n.len()..]);
                expanded = true;
                break 'outer;
            }
        }
    }
    if !expanded && (s.starts_with('$') || s.starts_with('%') || s.starts_with('~')) {
        return None;
    }
    let mut p = s.replace('\\', "/");
    let pl = p.to_lowercase();
    if pl.starts_with("//?/unc/") {
        p = format!("//{}", &p[8..]);
    } else if pl.starts_with("//?/") || pl.starts_with("//./") {
        p = p[4..].to_string();
    }
    // Git Bash / Cygwin / WSL drive forms.
    for pre in ["/cygdrive/", "/mnt/", "/"] {
        if let Some(rest) = p.strip_prefix(pre) {
            let b = rest.as_bytes();
            if !b.is_empty() && b[0].is_ascii_alphabetic() && (b.len() == 1 || b[1] == b'/') {
                p = format!("{}:{}", (b[0] as char).to_ascii_lowercase(), &rest[1..]);
                if p.len() == 2 {
                    p.push('/');
                }
                break;
            }
        }
    }
    let b = p.as_bytes();
    let absolute = (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || p.starts_with('/');
    if !absolute {
        p = format!("{}/{p}", cwd?);
    }
    let unc = p.starts_with("//");
    let mut parts: Vec<&str> = Vec::new();
    let mut glob = false;
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.len() > 1 || (parts.len() == 1 && !parts[0].ends_with(':')) {
                    parts.pop();
                }
            }
            x if x.contains(['*', '?', '[']) => {
                glob = true;
                break;
            }
            x => parts.push(x),
        }
    }
    let joined = parts.join("/").to_lowercase();
    let out = if unc {
        format!("//{joined}")
    } else if p.starts_with('/') {
        format!("/{joined}")
    } else {
        joined
    };
    Some((out, glob))
}

/// The protected folders of a data folder (`si_dir` = `<data>/si`).
pub(crate) fn protected_dirs(si_dir: &Path) -> Vec<PathBuf> {
    let mut v = vec![si_dir.to_path_buf()];
    if let Some(data) = si_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
        v.push(data.join("bin"));
        v.push(data.join("guard"));
    }
    v
}

#[cfg(test)]
#[path = "si_protect_tests.rs"]
mod tests;
