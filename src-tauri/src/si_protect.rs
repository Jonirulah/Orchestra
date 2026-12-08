//! A barrier against the obvious write into Orchestra's own folders (`<data>/si`, `<data>/bin`, `<data>/guard`,
//! `<data>/agent-hooks`): the settings of the Super Intelligence mode, the programs the hooks run, the guard rules and the
//! shadow transcripts the Codex and Antigravity adapters keep for the mode. An agent that could write there could switch
//! its own checks off with one file write.
//!
//! Decided from one tool call alone (no transcript, no disk access): the file tools by the path they write, a shell
//! command by what it obviously writes or removes: redirections, `tee`, `rm`/`del`/`Remove-Item`, the source of
//! `mv`/`Move-Item`, the destination of `cp`/`Copy-Item`/`mv`/`ln`/`install`/`rsync`, `Set-Content`/`Out-File`/
//! `Add-Content`/`Export-Csv`, `sed -i`/`perl -i`, `New-Item`, `truncate`, `dd of=`, `curl -o`, archive extraction
//! (`tar -x -C`, `unzip -d`, `7z x -o`, `Expand-Archive`), `find -delete`, `xargs rm`, `git checkout|restore|clean|apply|
//! reset --hard …`, .NET file calls (`[IO.File]::…`, `StreamWriter`). Inner commands are judged too: `bash -c`,
//! `powershell -Command`, `cmd /c`, `$(…)`, Bash backticks, `( … )`, `{ …; }`, script blocks, `if/for/while` bodies,
//! `env`/`sudo`/`xargs`. Shell comments and heredoc bodies are not commands. A wildcard counts only where it can match:
//! `rm ~/*.tmp` is fine, `rm -rf ~/*` is not. Reading, listing, searching or copying FROM those folders is never refused,
//! and a command that merely names them (`rg … guard/`, a commit message) is not a write.
//!
//! What it does NOT stop (it is not a sandbox): a `cd` in one call and a relative write in the next, paths built from
//! variables or subexpressions, encoded commands (base64), a script or program that writes the file itself (`python x.py`,
//! `node -e`), 8.3 short names, junctions and links that point into the folders, abbreviated PowerShell parameter names,
//! `$(…)` inside double quotes, `env -S`, commands piped or fed as a heredoc into a shell (`… | pwsh -c -`,
//! `bash <<EOF`), .NET calls after an unclosed `(`, and tools other than the shell and file tools.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The code the agent gets with a refusal (the detail goes to the hook log only).
pub(crate) const DENY_CODE: &str = "SI-P1";

const FILE_TOOLS: &[&str] = &["Write", "Edit", "MultiEdit", "NotebookEdit"];
const SHELL_TOOLS: &[&str] = &["Bash", "PowerShell"];

/// Verbs that remove every path they are given.
const REMOVERS: &[&str] = &["rm", "rmdir", "rd", "del", "erase", "unlink", "shred", "srm", "remove-item", "ri"];
/// Verbs that write every path they are given.
const WRITERS: &[&str] = &[
    "touch", "truncate", "mkdir", "md", "new-item", "ni", "tee", "tee-object", "chmod", "chown", "chgrp", "out-file", "clear-content", "clc",
    "export-csv", "epcsv", "export-clixml", "set-acl",
];
/// Verbs whose destination (`-t`, `-Destination`, else the last argument) is the only path written.
const COPIERS: &[&str] = &["cp", "copy", "copy-item", "cpi", "xcopy", "rsync", "scp", "ln", "install"];
/// Verbs that remove their sources and write their destination.
const MOVERS: &[&str] = &["mv", "move", "move-item", "mi"];
/// Commands that only search or print text: a .NET call in their arguments is a pattern or a message, not a call.
const READERS: &[&str] = &[
    "rg", "grep", "egrep", "fgrep", "findstr", "select-string", "sls", "ag", "ack", "git", "echo", "printf", "write-host", "write-output",
];
/// cmd.exe verbs whose `/x` switches are not paths.
const CMD_VERBS: &[&str] = &["del", "erase", "rd", "rmdir", "move", "copy", "xcopy", "ren", "md", "mkdir", "type", "robocopy", "cd", "chdir"];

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

/// Does this tool call write into (or remove) one of `dirs`? (Used by the guard hook.) `cwd` = the agent's working folder (relative paths are
/// resolved against it). Fails open: whatever cannot be read is not a write.
pub(crate) fn writes_into(tool: &str, input: &Value, cwd: &str, dirs: &[PathBuf]) -> bool {
    write_hit(tool, input, cwd, dirs, &Homes::from_env()).is_some()
}

/// [`writes_into`] with the home folders given, and what it hit.
pub(crate) fn write_hit(tool: &str, input: &Value, cwd: &str, dirs: &[PathBuf], homes: &Homes) -> Option<Hit> {
    let dirs: Vec<String> = dirs.iter().filter_map(|d| norm_with(&d.to_string_lossy(), None, homes, true, true)).map(|n| n.path).filter(|d| !d.is_empty()).collect();
    if dirs.is_empty() {
        return None;
    }
    let cwd = norm_with(cwd, None, homes, true, true).map(|n| n.path);
    // The tool name does not tell the shell for sure (Codex sends PowerShell through its shell tool); `win` only makes a
    // leading `/` the root of the cwd's drive, which Git Bash reads as its own root instead.
    let sh = if tool == "PowerShell" { Sh::Ps } else { Sh::Posix };
    let ctx = Ctx { dirs: &dirs, homes, sh, win: tool != "Bash" };
    if FILE_TOOLS.contains(&tool) {
        let p = input["file_path"].as_str().or_else(|| input["notebook_path"].as_str())?;
        let n = norm_with(p, cwd.as_deref(), homes, true, true)?;
        return ctx.judge(&n, false);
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

/// The quoting rules of the shell that reads a command.
#[derive(Clone, Copy, PartialEq)]
enum Sh {
    /// Bash and the like: `\` escapes, `#` comments, heredocs, backticks.
    Posix,
    /// PowerShell: `` ` `` escapes, `#` and `<# #>` comments, `{ }` script blocks.
    Ps,
    /// cmd.exe: no escapes inside quotes, no comments.
    Cmd,
}

impl Sh {
    fn esc(self) -> Option<char> {
        match self {
            Sh::Posix => Some('\\'),
            Sh::Ps => Some('`'),
            Sh::Cmd => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Ctx<'a> {
    dirs: &'a [String],
    homes: &'a Homes,
    sh: Sh,
    /// A leading single `/` is the root of the cwd's drive (PowerShell, cmd, file tools).
    win: bool,
}

/// Where a wildcard path can reach a protected folder.
#[derive(PartialEq)]
enum Reach {
    No,
    Above,
    Inside,
}

impl Ctx<'_> {
    fn norm(&self, raw: &str, cwd: Option<&str>) -> Option<Norm> {
        norm_with(raw, cwd, self.homes, self.win, false)
    }

    /// `removal` = the path is removed or moved away: removing a folder ABOVE a protected one removes it too.
    fn check(&self, raw: &str, cwd: Option<&str>, removal: bool) -> Option<Hit> {
        self.judge(&self.norm(raw, cwd)?, removal)
    }

    fn judge(&self, n: &Norm, removal: bool) -> Option<Hit> {
        let p = n.path.as_str();
        for d in self.dirs {
            let data = d.rsplit_once('/').map_or("", |(a, _)| a);
            if p == d || p.starts_with(&format!("{d}/")) {
                let mut target = p.strip_prefix(&format!("{data}/")).unwrap_or(p).to_string();
                if !n.pat.is_empty() {
                    target = format!("{target}/{}", n.pat.join("/"));
                }
                return Some(Hit { target });
            }
            let Some(rest) = d.strip_prefix(&format!("{}/", p.trim_end_matches('/'))) else { continue };
            let reach = if n.pat.is_empty() { Reach::Above } else { pattern_reach(&n.pat, rest) };
            if reach == Reach::Inside {
                return Some(Hit { target: "(a pattern that matches them)".to_string() });
            }
            if reach == Reach::Above && removal {
                return Some(Hit { target: "(a folder that holds them)".to_string() });
            }
        }
        None
    }

    fn command(&self, cmd: &str, mut cwd: Option<String>, depth: u32) -> Option<Hit> {
        if depth > 3 {
            return None;
        }
        let text = clean(cmd, self.sh);
        // .NET calls, on whole statements (a call may span lines or hold nested calls), unless the statement only
        // searches or prints text. Relative paths: .NET resolves them against the process folder, which `cd` does not move.
        for st in statements(&text, self.sh) {
            let (all, _) = tokens(&st, self.sh);
            let (start, _) = self.wrappers(&all, &mut cwd.clone());
            if !all.get(start).is_some_and(|w| READERS.contains(&verb_of(w).as_str())) {
                if let Some(h) = self.dotnet(&st, cwd.as_deref()) {
                    return Some(h);
                }
            }
        }
        let mut prev: Vec<String> = Vec::new();
        for (seg, piped) in segments(&text, self.sh) {
            let (all, redirects) = tokens(&seg, self.sh);
            for t in &redirects {
                if let Some(h) = self.check(t, cwd.as_deref(), false) {
                    return Some(h);
                }
            }
            let (start, xargs) = self.wrappers(&all, &mut cwd);
            let words = &all[start..];
            let verb = words.first().map(|w| verb_of(w)).unwrap_or_default();
            // `… | xargs rm`: the paths printed before the pipe are what it removes (judged as written: inside only).
            let v = verb.as_str();
            if xargs && piped && (REMOVERS.contains(&v) || WRITERS.contains(&v) || MOVERS.contains(&v)) {
                if let Some(h) = self.listed(&prev, cwd.as_deref()) {
                    return Some(h);
                }
            }
            if let Some(h) = self.verb(v, words, &mut cwd, depth) {
                return Some(h);
            }
            prev = words.to_vec();
        }
        None
    }

    /// Skips variable assignments, wrappers (`sudo`, `env`, `xargs` …) and shell keywords in front of the command.
    /// Returns where the command starts and whether `xargs` runs it.
    fn wrappers(&self, words: &[String], cwd: &mut Option<String>) -> (usize, bool) {
        let mut i = 0;
        let mut xargs = false;
        let opt = |i: usize| words.get(i).is_some_and(|w| w.starts_with('-') && w.len() > 1);
        while i < words.len() {
            let w = words[i].to_lowercase();
            if w.find('=').is_some_and(|k| k > 0 && w[..k].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) {
                i += 1;
                continue;
            }
            match w.as_str() {
                "sudo" | "doas" => {
                    i += 1;
                    while opt(i) {
                        i += if matches!(words[i].as_str(), "-u" | "-g" | "-C" | "-h" | "-p" | "-U" | "-r" | "-t" | "-D") { 2 } else { 1 };
                    }
                }
                "env" => {
                    i += 1;
                    while opt(i) {
                        let o = words[i].as_str();
                        if o == "-C" || o == "--chdir" {
                            *cwd = words.get(i + 1).and_then(|d| self.norm(d, cwd.as_deref())).map(|n| n.path);
                            i += 2;
                        } else if let Some(d) = o.strip_prefix("--chdir=") {
                            *cwd = self.norm(d, cwd.as_deref()).map(|n| n.path);
                            i += 1;
                        } else {
                            i += if o == "-u" || o == "--unset" { 2 } else { 1 };
                        }
                    }
                }
                "nice" => {
                    i += 1;
                    while opt(i) {
                        i += if words[i] == "-n" { 2 } else { 1 };
                    }
                }
                "timeout" => {
                    i += 1;
                    while opt(i) {
                        i += if words[i] == "-s" || words[i] == "-k" { 2 } else { 1 };
                    }
                    i += 1; // the duration
                }
                "xargs" => {
                    xargs = true;
                    i += 1;
                    while opt(i) {
                        i += if matches!(words[i].as_str(), "-I" | "-n" | "-L" | "-P" | "-d" | "-E" | "-a" | "-s") { 2 } else { 1 };
                    }
                }
                "time" => {
                    i += 1;
                    while words.get(i).is_some_and(|w| w == "-p") {
                        i += 1;
                    }
                }
                "command" | "nohup" | "exec" | "builtin" | "&" | "!" | "then" | "do" | "else" | "elif" | "if" | "while" | "until" | "{" | "}"
                | "-not" | "call" => i += 1,
                _ => break,
            }
        }
        (i.min(words.len()), xargs)
    }

    /// The paths a pipe feeds to `xargs`: the arguments of `echo`/`printf`/`ls`, the start folders of `find`.
    fn listed(&self, prev: &[String], cwd: Option<&str>) -> Option<Hit> {
        let v = verb_of(prev.first()?);
        if !matches!(v.as_str(), "echo" | "printf" | "ls" | "find" | "dir" | "gci" | "get-childitem") {
            return None;
        }
        for w in &prev[1..] {
            if w.starts_with('-') {
                if v == "find" {
                    break;
                }
                continue;
            }
            if let Some(h) = self.check(w, cwd, false) {
                return Some(h);
            }
        }
        None
    }

    /// .NET file calls in one piece of PowerShell: `[IO.File]::WriteAllText('p', …)`, `[IO.StreamWriter]::new('p')`,
    /// `New-Object IO.StreamWriter 'p'` … Only quoted paths are read.
    fn dotnet(&self, seg: &str, cwd: Option<&str>) -> Option<Hit> {
        static NET: OnceLock<regex::Regex> = OnceLock::new();
        let net = NET.get_or_init(|| regex::Regex::new(r#"(?i)\[(?:system\.)?io\.(file|directory|streamwriter|filestream)\]::(\w+)\s*\(([^)]*)\)"#).expect("regex"));
        static NEW: OnceLock<regex::Regex> = OnceLock::new();
        let new = NEW.get_or_init(|| {
            regex::Regex::new(r#"(?i)\bnew-object\s+(?:-typename\s+)?['"]?(?:system\.)?io\.(streamwriter|filestream)['"]?\s*(?:-argumentlist\s*)?(?:@?\(\s*)?(.*)"#).expect("regex")
        });
        static STR: OnceLock<regex::Regex> = OnceLock::new();
        let strs = STR.get_or_init(|| regex::Regex::new(r#""([^"]*)"|'([^']*)'"#).expect("regex"));
        let quoted = |s: &str| -> Vec<String> { strs.captures_iter(s).map(|c| c.get(1).or_else(|| c.get(2)).map_or(String::new(), |m| m.as_str().to_string())).collect() };
        // `Open` and `FileStream` write only with a writing mode or access (after the path).
        let writes_mode = |s: &str| s.split_once(',').is_some_and(|(_, m)| ["create", "truncate", "append", "write"].iter().any(|w| m.to_lowercase().contains(w)));
        for c in net.captures_iter(seg) {
            let (class, method, inner) = (c[1].to_lowercase(), c[2].to_lowercase(), &c[3]);
            let args = quoted(inner);
            let first: Vec<&String> = args.first().into_iter().collect();
            let (removed, written): (Vec<&String>, Vec<&String>) = match (class.as_str(), method.as_str()) {
                ("streamwriter", "new") => (vec![], first),
                ("filestream", "new") | (_, "open") if writes_mode(inner) => (vec![], first),
                ("file" | "directory", "delete") => (first, vec![]),
                ("file" | "directory", "move") => (first, args.iter().skip(1).collect()),
                ("file" | "directory", "copy") => (vec![], args.iter().skip(1).collect()),
                ("file", "replace") => (args.iter().collect(), vec![]),
                ("file" | "directory", m) if m.starts_with("write") || m.starts_with("append") || m.starts_with("create") || m == "openwrite" => (vec![], first),
                _ => (vec![], vec![]),
            };
            for (p, removal) in removed.iter().map(|p| (p, true)).chain(written.iter().map(|p| (p, false))) {
                if let Some(h) = self.check(p, cwd, removal) {
                    return Some(h);
                }
            }
        }
        for c in new.captures_iter(seg) {
            let rest = c[2].trim_start();
            if c[1].eq_ignore_ascii_case("filestream") && !writes_mode(rest) {
                continue;
            }
            let first = match rest.chars().next() {
                Some(q @ ('\'' | '"')) => rest[1..].split(q).next().unwrap_or(""),
                _ => rest.split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ')').next().unwrap_or(""),
            };
            if let Some(h) = self.check(first, cwd, false) {
                return Some(h);
            }
        }
        None
    }

    /// One simple command: its verb and its words (the verb first).
    fn verb(&self, verb: &str, words: &[String], cwd: &mut Option<String>, depth: u32) -> Option<Hit> {
        let raw = words.get(1..).unwrap_or(&[]);
        // cmd.exe switches (`/q`, `/s`, `/d`) are not paths, unless nothing else is left (`cd /c` in Git Bash).
        let filtered: Vec<String> = if CMD_VERBS.contains(&verb) { raw.iter().filter(|a| !is_cmd_switch(a)).cloned().collect() } else { vec![] };
        let args: &[String] = if filtered.is_empty() { raw } else { &filtered };
        match verb {
            "cd" | "chdir" | "set-location" | "sl" | "pushd" => {
                let a = Args::of(verb, args);
                *cwd = match a.named.first().or(a.pos.first()) {
                    // A bare `cd` goes home in a POSIX shell (it changes nothing in cmd or Windows PowerShell).
                    None if args.is_empty() && !self.win => self.homes.home.as_deref().and_then(|h| self.norm(h, None)).map(|n| n.path),
                    None => cwd.clone(),
                    Some(t) if t == "-" => None,
                    Some(t) => norm_with(t, cwd.as_deref(), self.homes, self.win, true).map(|n| n.path),
                };
                return None;
            }
            "popd" => {
                *cwd = None;
                return None;
            }
            "bash" | "sh" | "zsh" | "dash" | "ksh" | "fish" => {
                // `-c`, `-ec`, `-xc`, `-lc` …: the next word is the command.
                let k = args.iter().position(|a| a.len() > 1 && a.starts_with('-') && !a.starts_with("--") && a[1..].bytes().all(|b| b.is_ascii_alphabetic()) && a.contains('c'))?;
                let inner = Ctx { sh: Sh::Posix, win: false, ..*self };
                return inner.command(&args[k + 1..].join(" "), cwd.clone(), depth + 1);
            }
            "pwsh" | "powershell" => {
                // `-Command x`, or the first word that is not an option (`powershell -NoProfile "…"`).
                let mut k = 0;
                let mut wd = cwd.clone();
                while k < args.len() {
                    let l = args[k].to_lowercase();
                    if matches!(l.as_str(), "-c" | "-command" | "/c" | "/command") {
                        k += 1;
                        break;
                    }
                    if matches!(l.as_str(), "-file" | "-f" | "-encodedcommand" | "-e" | "-ec" | "-enc") {
                        return None;
                    }
                    if matches!(l.as_str(), "-workingdirectory" | "-wd") {
                        wd = args.get(k + 1).and_then(|d| self.norm(d, cwd.as_deref())).map(|n| n.path);
                        k += 2;
                        continue;
                    }
                    if matches!(
                        l.as_str(),
                        "-executionpolicy" | "-ex" | "-ep" | "-windowstyle" | "-w" | "-inputformat" | "-if" | "-outputformat" | "-of" | "-o" | "-configurationname" | "-version" | "-v" | "-psconsolefile" | "-settingsfile"
                    ) {
                        k += 2;
                        continue;
                    }
                    if l.starts_with('-') {
                        k += 1;
                        continue;
                    }
                    if l.ends_with(".ps1") {
                        return None;
                    }
                    break;
                }
                let inner = Ctx { sh: Sh::Ps, win: true, ..*self };
                return inner.command(&args.get(k..).unwrap_or(&[]).join(" "), wd, depth + 1);
            }
            "cmd" => {
                let k = args.iter().position(|a| matches!(a.to_lowercase().as_str(), "/c" | "/k" | "//c" | "//k"))?;
                let inner = Ctx { sh: Sh::Cmd, win: true, ..*self };
                return inner.command(&args[k + 1..].join(" "), cwd.clone(), depth + 1);
            }
            "git" => return self.git(args, cwd.as_deref()),
            "find" => return self.find(args, cwd.as_deref()),
            "tar" | "bsdtar" => return self.tar(args, cwd.as_deref()),
            _ => {}
        }
        let a = Args::of(verb, args);
        let c = cwd.as_deref();
        let mut removed: Vec<&String> = vec![];
        let mut written: Vec<&String> = vec![];
        let v = verb;
        if REMOVERS.contains(&v) {
            removed = a.all();
        } else if MOVERS.contains(&v) {
            let (src, dst) = a.split_dest();
            if let Some(h) = self.replaces(&src, &dst, c) {
                return Some(h);
            }
            (removed, written) = (src, dst);
        } else if matches!(v, "ren" | "rename-item" | "rni") {
            removed = a.named.first().or(a.pos.first()).into_iter().collect();
        } else if v == "rename" {
            removed = a.pos.iter().collect();
        } else if WRITERS.contains(&v) || (v == "install" && args.iter().any(|x| x == "-d" || x == "--directory")) {
            written = a.all();
        } else if matches!(v, "set-content" | "sc" | "add-content" | "ac") {
            written = a.named.iter().chain(a.pos.first()).collect();
        } else if COPIERS.contains(&v) {
            let (src, dst) = a.split_dest();
            if !matches!(v, "ln" | "install") {
                if let Some(h) = self.replaces(&src, &dst, c) {
                    return Some(h);
                }
            }
            written = dst;
        } else if v == "robocopy" {
            written = a.pos.get(1).into_iter().collect();
        } else if matches!(v, "expand-archive" | "compress-archive") {
            // `-DestinationPath` is in `out`; else the second positional (the first when `-Path` is named).
            if a.out.is_empty() {
                written = if a.named.is_empty() { a.pos.get(1) } else { a.pos.first() }.into_iter().collect();
            }
        } else if matches!(v, "sed" | "perl") {
            if in_place(v, args) {
                written = a.pos.iter().collect();
            }
        } else if v == "unzip" {
            written = args.iter().position(|x| x == "-d").and_then(|k| args.get(k + 1)).into_iter().collect();
        } else if matches!(v, "7z" | "7za" | "7zr" | "7zz") && a.pos.first().is_some_and(|s| matches!(s.as_str(), "a" | "u" | "d" | "rn")) {
            written = a.pos.get(1).into_iter().collect();
        }
        let dd: Vec<String> = if v == "dd" { args.iter().filter(|x| x.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("of="))).map(|x| x[3..].to_string()).collect() } else { vec![] };
        for p in removed {
            if let Some(h) = self.check(p, c, true) {
                return Some(h);
            }
        }
        for p in written.into_iter().chain(a.out.iter()).chain(dd.iter()) {
            if let Some(h) = self.check(p, c, false) {
                return Some(h);
            }
        }
        None
    }

    /// `cp -r /tmp/si <data>/`: the copy or move would replace a protected folder by name.
    fn replaces(&self, src: &[&String], dst: &[&String], cwd: Option<&str>) -> Option<Hit> {
        for d in dst {
            let Some(n) = self.norm(d, cwd).filter(|n| n.pat.is_empty()) else { continue };
            for p in self.dirs {
                let Some(name) = p.strip_prefix(&format!("{}/", n.path.trim_end_matches('/'))).filter(|r| !r.contains('/')) else { continue };
                if src.iter().any(|s| s.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().is_some_and(|b| b.eq_ignore_ascii_case(name))) {
                    return Some(Hit { target: name.to_string() });
                }
            }
        }
        None
    }

    /// `git [-C dir] [--work-tree=dir] <sub> …`: path arguments of the subcommands that change the work tree, and the
    /// work tree itself for those that rewrite it whole (`apply`, `reset --hard`, `pull` …).
    fn git(&self, args: &[String], cwd: Option<&str>) -> Option<Hit> {
        let mut base = cwd.map(str::to_string);
        let mut k = 0;
        while k < args.len() && args[k].starts_with('-') {
            let a = args[k].as_str();
            if a == "-C" || a == "--work-tree" {
                base = args.get(k + 1).and_then(|d| self.norm(d, base.as_deref())).map(|n| n.path);
                k += 2;
                continue;
            }
            if let Some(d) = a.strip_prefix("--work-tree=") {
                base = self.norm(d, base.as_deref()).map(|n| n.path);
            } else if matches!(a, "-c" | "--git-dir" | "--namespace") {
                k += 1;
            }
            k += 1;
        }
        let sub = args.get(k).map(|s| s.to_lowercase()).unwrap_or_default();
        let rest = args.get(k + 1..).unwrap_or(&[]);
        let paths: Vec<&String> = rest.iter().filter(|x| !x.starts_with('-')).collect();
        let has = |o: &[&str]| rest.iter().any(|x| o.contains(&x.as_str()));
        let whole = |removal: bool| base.as_ref().and_then(|b| self.judge(&Norm { path: b.clone(), pat: vec![] }, removal));
        match sub.as_str() {
            "checkout" | "restore" | "rm" | "mv" => paths.iter().find_map(|p| self.check(p, base.as_deref(), true)),
            "clean" if !has(&["-n", "--dry-run"]) => {
                if paths.is_empty() {
                    whole(true)
                } else {
                    paths.iter().find_map(|p| self.check(p, base.as_deref(), true))
                }
            }
            "reset" if has(&["--hard", "--merge", "--keep"]) => whole(false),
            "apply" | "am" | "merge" | "pull" | "stash" | "switch" | "cherry-pick" | "revert" | "rebase" => whole(false),
            "clone" if paths.len() >= 2 => self.check(paths[paths.len() - 1], base.as_deref(), false),
            "init" => match paths.first() {
                Some(p) => self.check(p, base.as_deref(), false),
                None => whole(false),
            },
            _ => None,
        }
    }

    /// `find <dirs> … -delete` (or `-exec rm`): without a name or time filter it removes the folders themselves.
    fn find(&self, args: &[String], cwd: Option<&str>) -> Option<Hit> {
        let deletes = args.iter().enumerate().any(|(k, w)| {
            w == "-delete" || (matches!(w.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") && args.get(k + 1).is_some_and(|x| REMOVERS.contains(&verb_of(x).as_str())))
        });
        if !deletes {
            return None;
        }
        const FILTERS: &[&str] = &[
            "-name", "-iname", "-path", "-ipath", "-wholename", "-iwholename", "-regex", "-iregex", "-newer", "-mtime", "-mmin", "-atime", "-amin", "-ctime",
            "-cmin", "-size", "-user", "-group", "-empty", "-perm", "-links", "-inum", "-samefile",
        ];
        let removal = !args.iter().any(|w| FILTERS.contains(&w.as_str()));
        let mut k = 0;
        while k < args.len() && (matches!(args[k].as_str(), "-H" | "-L" | "-P") || args[k].starts_with("-O")) {
            k += 1;
        }
        let starts: Vec<&String> = args[k..].iter().take_while(|w| !w.starts_with('-') && !matches!(w.as_str(), "(" | "!" | ")" | "\\(")).collect();
        if starts.is_empty() {
            return self.check(".", cwd, removal);
        }
        starts.iter().find_map(|p| self.check(p, cwd, removal))
    }

    /// `tar`: extraction writes into `-C`/`--directory`; creation writes the archive (`-f`).
    fn tar(&self, args: &[String], cwd: Option<&str>) -> Option<Hit> {
        let (mut extract, mut create) = (false, false);
        let (mut archive, mut dir): (Option<String>, Option<String>) = (None, None);
        let mut k = 0;
        while k < args.len() {
            let w = args[k].as_str();
            if w.starts_with("--") {
                match w.split_once('=') {
                    Some(("--directory", v)) => dir = Some(v.to_string()),
                    Some(("--file", v)) => archive = Some(v.to_string()),
                    Some(_) => {}
                    None => match w {
                        "--extract" | "--get" => extract = true,
                        "--create" | "--append" | "--update" => create = true,
                        "--directory" => {
                            dir = args.get(k + 1).cloned();
                            k += 1;
                        }
                        "--file" => {
                            archive = args.get(k + 1).cloned();
                            k += 1;
                        }
                        _ => {}
                    },
                }
                k += 1;
                continue;
            }
            // `-xzf a.tar`, or the old form `xzf a.tar` as the first word: the letters that take a value take the next words in order.
            let cluster = match w.strip_prefix('-') {
                Some(c) => Some(c),
                None if k == 0 => Some(w),
                None => None,
            };
            let Some(cl) = cluster.filter(|c| !c.is_empty() && c.bytes().all(|b| b.is_ascii_alphabetic())) else {
                k += 1;
                continue;
            };
            let mut j = k + 1;
            for ch in cl.chars() {
                match ch {
                    'x' => extract = true,
                    'c' | 'r' | 'u' => create = true,
                    _ => {}
                }
                if matches!(ch, 'f' | 'C' | 'T' | 'X' | 'b' | 'g' | 'K' | 'N' | 'V' | 'L' | 'H' | 'F') {
                    match ch {
                        'f' => archive = args.get(j).cloned(),
                        'C' => dir = args.get(j).cloned(),
                        _ => {}
                    }
                    j += 1;
                }
            }
            k = j;
        }
        if extract {
            if let Some(h) = dir.as_deref().and_then(|d| self.check(d, cwd, false)) {
                return Some(h);
            }
        }
        if create {
            return archive.as_deref().and_then(|a| self.check(a, cwd, false));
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

/// `/q`, `/s`, `/a:h`: a cmd.exe switch, not a path.
fn is_cmd_switch(a: &str) -> bool {
    a.len() >= 2 && a.starts_with('/') && a.as_bytes()[1] != b'/' && a[1..].bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'?'))
}

/// `sed -i`, `-i.bak`, `-ni`, `-Ei`, `--in-place[=SUF]`, `perl -pi`: a real in-place flag, not an `i` inside another
/// flag's value (`perl -Ilib`, `-Mstrict`, `sed -e'/hi/p'`).
fn in_place(verb: &str, args: &[String]) -> bool {
    let takes: &[char] = if verb == "sed" { &['e', 'f', 'l'] } else { &['e', 'E', 'I', 'M', 'm', 'F', 'x', 'C', 'd', 'D', 'V'] };
    for x in args {
        if x == "--" {
            break;
        }
        if x == "--in-place" || x.starts_with("--in-place=") {
            return true;
        }
        let Some(cl) = x.strip_prefix('-').filter(|c| !c.starts_with('-')) else { continue };
        let mut chars = cl.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == 'i' {
                return true;
            }
            if takes.contains(&ch) || !ch.is_ascii_alphanumeric() {
                break;
            }
            if verb == "perl" && matches!(ch, 'l' | '0') {
                while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
                    chars.next();
                }
            }
        }
    }
    false
}

/// The arguments of one command: positionals, values of path options, the copy destination, output files.
#[derive(Default)]
struct Args {
    pos: Vec<String>,
    named: Vec<String>,
    dest: Option<String>,
    /// `-OutFile`, `-DestinationPath`, `curl -o`, `wget -O`, `7z -o`: files written whatever the command.
    out: Vec<String>,
}

impl Args {
    fn of(verb: &str, args: &[String]) -> Args {
        const VALUE_OPTS: &[&str] = &[
            "-value", "-encoding", "-itemtype", "-type", "-inputobject", "-delimiter", "-filter", "-include", "-exclude", "-name", "-newname", "-stream",
            "-credential", "--expression", "--size", "--mode", "--reference", "-ea", "-erroraction", "-wa", "-warningaction", "-ev", "-errorvariable", "-wv",
            "-warningvariable", "-ov", "-outvariable", "-ob", "-outbuffer", "-pv", "-pipelinevariable", "-iv", "-informationvariable", "-infa",
            "-informationaction", "-width", "-depth", "-as", "-property", "-header", "-culture", "-uiculture", "-totalcount", "-tail", "-readcount",
            "-compressionlevel", "-argumentlist", "-typename",
        ];
        const PATH_OPTS: &[&str] = &["-path", "-literalpath", "-lp", "-pspath", "-filepath", "-target"];
        let seven = matches!(verb, "7z" | "7za" | "7zr" | "7zz");
        let mut a = Args::default();
        let mut i = 0;
        while i < args.len() {
            let w = &args[i];
            let l = w.to_lowercase();
            if l == "--" {
                a.pos.extend(args[i + 1..].iter().cloned());
                break;
            }
            if !(l.starts_with('-') && l.len() > 1) {
                a.pos.push(w.clone());
                i += 1;
                continue;
            }
            let short = !l.starts_with("--");
            // Values glued to the option: `curl -o<p>`, `wget -O<p>`, `7z x -o<p>`; `curl -sSLo <p>`.
            let glued = (verb == "curl" && w.starts_with("-o")) || (verb == "wget" && w.starts_with("-O")) || (seven && w.starts_with("-o"));
            if short && glued && w.len() > 2 {
                a.out.push(w[2..].to_string());
                i += 1;
                continue;
            }
            if short && verb == "curl" && w.len() > 2 && w.ends_with('o') && w[1..].bytes().all(|b| b.is_ascii_alphabetic()) {
                a.out.extend(args.get(i + 1).cloned());
                i += 2;
                continue;
            }
            // Inline values: `--name=value`, PowerShell `-Name:value`.
            let (name, inline) = if !short {
                match w.split_once('=') {
                    Some((n, v)) => (n.to_lowercase(), Some(v.to_string())),
                    None => (l.clone(), None),
                }
            } else {
                match w.find(':').filter(|&k| k > 1 && w[1..k].bytes().all(|b| b.is_ascii_alphabetic())) {
                    Some(k) => (w[..k].to_lowercase(), Some(w[k + 1..].to_string())),
                    None => (l.clone(), None),
                }
            };
            let out = name == "-outfile"
                || name == "-destinationpath"
                || (verb == "curl" && (w == "-o" || name == "--output"))
                || (verb == "wget" && (w == "-O" || name == "--output-document"));
            let dest = name == "-destination" || w == "-t" || name == "--target-directory";
            let path = PATH_OPTS.contains(&name.as_str());
            if !(out || dest || path || VALUE_OPTS.contains(&name.as_str())) {
                i += 1; // a switch (`-Force`, `-Confirm:$false`)
                continue;
            }
            let value = match inline {
                Some(v) => v,
                None => {
                    i += 1;
                    match args.get(i) {
                        Some(v) => v.clone(),
                        None => break,
                    }
                }
            };
            if out {
                a.out.push(value);
            } else if dest {
                a.dest = Some(value);
            } else if path {
                a.named.push(value);
            }
            i += 1;
        }
        a
    }

    fn all(&self) -> Vec<&String> {
        self.named.iter().chain(self.pos.iter()).chain(self.dest.iter()).collect()
    }

    /// Sources and destination of a copy or move: `-t`/`-Destination`, else the last positional (with `-Path` named,
    /// a single positional is the destination).
    fn split_dest(&self) -> (Vec<&String>, Vec<&String>) {
        if let Some(d) = &self.dest {
            return (self.named.iter().chain(self.pos.iter()).collect(), vec![d]);
        }
        match self.pos.split_last() {
            Some((last, rest)) if !rest.is_empty() || !self.named.is_empty() => (self.named.iter().chain(rest.iter()).collect(), vec![last]),
            _ => (self.named.iter().chain(self.pos.iter()).collect(), vec![]),
        }
    }
}

/// The command with comments, heredoc bodies and line continuations taken out (quotes honoured; never fails).
fn clean(cmd: &str, sh: Sh) -> String {
    let c: Vec<char> = cmd.chars().collect();
    let esc = sh.esc();
    let mut out = String::with_capacity(cmd.len());
    let mut quote: Option<char> = None;
    let mut pending: Vec<String> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if let Some(q) = quote {
            out.push(ch);
            if q == '"' && Some(ch) == esc && i + 1 < c.len() {
                out.push(c[i + 1]);
                i += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        let word_start = i == 0 || c[i - 1].is_whitespace() || matches!(c[i - 1], ';' | '|' | '&' | '(' | ')');
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                out.push(ch);
            }
            '#' if word_start && sh != Sh::Cmd => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '<' if sh == Sh::Ps && word_start && c.get(i + 1) == Some(&'#') => {
                i += 2;
                while i < c.len() && !(c[i] == '#' && c.get(i + 1) == Some(&'>')) {
                    i += 1;
                }
                i += 2;
                out.push(' ');
                continue;
            }
            '<' if sh == Sh::Posix && c.get(i + 1) == Some(&'<') && c.get(i + 2) != Some(&'<') => {
                // `<<EOF`, `<<-EOF`, `<< 'EOF'`, `<<"EOF"`, `<<\EOF`: the body lines after this one are data.
                let mut j = i + 2;
                if c.get(j) == Some(&'-') {
                    j += 1;
                }
                while matches!(c.get(j), Some(' ') | Some('\t')) {
                    j += 1;
                }
                let q = c.get(j).copied().filter(|x| matches!(x, '\'' | '"' | '\\'));
                if q.is_some() {
                    j += 1;
                }
                let s = j;
                while c.get(j).is_some_and(|x| x.is_ascii_alphanumeric() || *x == '_') {
                    j += 1;
                }
                if j > s && !c[s].is_ascii_digit() {
                    pending.push(c[s..j].iter().collect());
                    if q.is_some_and(|q| q != '\\' && c.get(j) == Some(&q)) {
                        j += 1;
                    }
                }
                out.extend(c[i..j].iter());
                i = j;
                continue;
            }
            '\n' => {
                out.push('\n');
                i += 1;
                for d in std::mem::take(&mut pending) {
                    while i < c.len() {
                        let end = c[i..].iter().position(|x| *x == '\n').map_or(c.len(), |p| i + p);
                        let line: String = c[i..end].iter().collect();
                        i = end + 1;
                        if line.trim() == d {
                            break;
                        }
                    }
                }
                continue;
            }
            x if Some(x) == esc && c.get(i + 1) == Some(&'\n') => {
                out.push(' ');
                i += 2;
                continue;
            }
            x if Some(x) == esc && c.get(i + 1) == Some(&'\r') && c.get(i + 2) == Some(&'\n') => {
                out.push(' ');
                i += 3;
                continue;
            }
            x if Some(x) == esc && c.get(i + 1).is_some_and(|n| matches!(n, '\'' | '"' | '#' | '`' | ';' | '&' | '|' | '(' | ')' | '<' | '>' | '{' | '}')) => {
                out.push(x);
                out.push(c[i + 1]);
                i += 2;
                continue;
            }
            _ => out.push(ch),
        }
        i += 1;
    }
    out
}

/// Statements of a command line: split on `;`, `|`, `&` and newlines outside quotes and outside parentheses (a call's
/// arguments may span lines). An unclosed `(` keeps the rest in one statement.
fn statements(cmd: &str, sh: Sh) -> Vec<String> {
    let c: Vec<char> = cmd.chars().collect();
    let esc = sh.esc();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut depth = 0usize;
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if let Some(q) = quote {
            cur.push(ch);
            if q == '"' && Some(ch) == esc && i + 1 < c.len() {
                cur.push(c[i + 1]);
                i += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            x if Some(x) == esc && i + 1 < c.len() => {
                cur.push(x);
                cur.push(c[i + 1]);
                i += 2;
                continue;
            }
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '\n' | '\r' if depth > 0 => {
                cur.push(' ');
                i += 1;
                continue;
            }
            '&' if (i > 0 && matches!(c[i - 1], '>' | '<')) || c.get(i + 1) == Some(&'>') => {}
            ';' | '|' | '&' | '\n' if depth == 0 => {
                if !cur.trim().is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
                i += 1;
                continue;
            }
            _ => {}
        }
        cur.push(ch);
        i += 1;
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

/// Ends the current piece of a command line.
fn cut(cur: &mut String, piped: &mut bool, next: bool, out: &mut Vec<(String, bool)>) {
    if !cur.trim().is_empty() {
        out.push((std::mem::take(cur), *piped));
    }
    cur.clear();
    *piped = next;
}

/// Pieces of a command line: split on `;`, `&&`, `||`, `|`, `&` and newlines outside quotes (`2>&1`, `&>` are kept),
/// and around subshells and groups (`( … )`, `$( … )`, `{ …; }`, script blocks, Bash backticks). The flag says the
/// piece reads the previous one through a pipe.
fn segments(cmd: &str, sh: Sh) -> Vec<(String, bool)> {
    let c: Vec<char> = cmd.chars().collect();
    let esc = sh.esc();
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    // Open `(`/`{`: true = it split the line.
    let mut stack: Vec<bool> = Vec::new();
    let mut piped = false;
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if let Some(q) = quote {
            cur.push(ch);
            if q == '"' && Some(ch) == esc && i + 1 < c.len() {
                cur.push(c[i + 1]);
                i += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        let prev = if i > 0 { Some(c[i - 1]) } else { None };
        let sep_before = prev.is_none_or(|p| p.is_whitespace() || matches!(p, ';' | '|' | '&' | '(' | ')' | '{' | '}'));
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                cur.push(ch);
            }
            x if Some(x) == esc && i + 1 < c.len() => {
                cur.push(x);
                cur.push(c[i + 1]);
                i += 2;
                continue;
            }
            '`' if sh == Sh::Posix => cut(&mut cur, &mut piped, false, &mut out),
            '(' if sh != Sh::Cmd && prev.is_none_or(|p| !(p.is_alphanumeric() || matches!(p, '_' | ']' | '.' | ':'))) => {
                stack.push(true);
                cut(&mut cur, &mut piped, false, &mut out);
            }
            '{' if sep_before && (sh == Sh::Ps || (sh == Sh::Posix && c.get(i + 1).is_some_and(|n| n.is_whitespace()))) => {
                stack.push(true);
                cut(&mut cur, &mut piped, false, &mut out);
            }
            '(' | '{' => {
                stack.push(false);
                cur.push(ch);
            }
            ')' | '}' => {
                if stack.pop() == Some(true) {
                    cut(&mut cur, &mut piped, false, &mut out);
                } else {
                    cur.push(ch);
                }
            }
            '&' if (i > 0 && matches!(c[i - 1], '>' | '<')) || c.get(i + 1) == Some(&'>') => cur.push(ch),
            '|' => {
                let double = c.get(i + 1) == Some(&'|');
                cut(&mut cur, &mut piped, !double, &mut out);
                if double {
                    i += 2;
                    continue;
                }
            }
            ';' | '&' | '\n' => cut(&mut cur, &mut piped, false, &mut out),
            _ => cur.push(ch),
        }
        i += 1;
    }
    cut(&mut cur, &mut piped, false, &mut out);
    out
}

/// Words of one piece (quotes removed) and the targets of its output redirections.
fn tokens(seg: &str, sh: Sh) -> (Vec<String>, Vec<String>) {
    let c: Vec<char> = seg.chars().collect();
    let esc = sh.esc();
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
                    if Some(c[i]) == esc && c.get(i + 1) == Some(&'"') {
                        i += 1;
                    }
                    cur.push(c[i]);
                    i += 1;
                }
            }
            x if Some(x) == esc && c.get(i + 1).is_some_and(|n| matches!(n, ' ' | '\'' | '"')) => {
                started = true;
                cur.push(c[i + 1]);
                i += 1;
            }
            ' ' | '\t' | '\r' | '\n' => flush(&mut cur, &mut started, &mut redirect_next, &mut words, &mut redirects),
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

/// A path in canonical spelling, and the wildcard components from the first one on (lower case; empty = no wildcard).
struct Norm {
    path: String,
    pat: Vec<String>,
}

/// Can the wildcard components `pat`, under a folder above a protected one, reach it? `rest` = its components below that folder.
fn pattern_reach(pat: &[String], rest: &str) -> Reach {
    let rest: Vec<&str> = rest.split('/').collect();
    for (k, g) in pat.iter().enumerate() {
        if g == "**" || g == ".." || k >= rest.len() {
            return Reach::Inside;
        }
        let (gc, nc): (Vec<char>, Vec<char>) = (g.chars().collect(), rest[k].chars().collect());
        if !glob_match(&gc, &nc) {
            return Reach::No;
        }
    }
    if pat.len() >= rest.len() {
        Reach::Inside
    } else {
        Reach::Above
    }
}

/// `*`, `?` and `[…]` (`!`/`^` negation, ranges) against one name; both in lower case.
fn glob_match(p: &[char], n: &[char]) -> bool {
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
            continue;
        }
        if pi < p.len() {
            let (ok, len) = glob_one(&p[pi..], n[ni]);
            if ok {
                pi += len;
                ni += 1;
                continue;
            }
        }
        match star {
            Some((sp, sn)) => {
                pi = sp + 1;
                ni = sn + 1;
                star = Some((sp, sn + 1));
            }
            None => return false,
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Does the first element of the pattern `p` match `c`? With how many pattern characters it took.
fn glob_one(p: &[char], c: char) -> (bool, usize) {
    match p[0] {
        '?' => (true, 1),
        '[' => {
            let Some(end) = p.iter().skip(2).position(|x| *x == ']').map(|e| e + 2) else { return (c == '[', 1) };
            let mut body = &p[1..end];
            let neg = matches!(body.first(), Some('!') | Some('^'));
            if neg {
                body = &body[1..];
            }
            let mut hit = false;
            let mut k = 0;
            while k < body.len() {
                if k + 2 < body.len() && body[k + 1] == '-' {
                    hit |= body[k] <= c && c <= body[k + 2];
                    k += 3;
                } else {
                    hit |= body[k] == c;
                    k += 1;
                }
            }
            (hit != neg, end + 1)
        }
        x => (x == c, 1),
    }
}

/// A path in one canonical spelling: home forms expanded, `\` -> `/`, `\\?\`, PowerShell provider prefixes and Git Bash
/// `/c/` forms undone, resolved against `cwd`, `.`/`..` folded, lower case. The flag says a wildcard cut it short (the folder
/// before it is kept). `None` = it cannot be known (an unknown variable, a relative path without a cwd).
#[cfg(test)]
pub(crate) fn norm(raw: &str, cwd: Option<&str>, homes: &Homes) -> Option<(String, bool)> {
    norm_with(raw, cwd, homes, false, false).map(|n| (n.path, !n.pat.is_empty()))
}

/// [`norm`] in full. `win` = a leading single `/` is the root of the cwd's drive (when the cwd has one); a leading single
/// `\` always is. `literal` = no wildcards (file tools, folder names).
fn norm_with(raw: &str, cwd: Option<&str>, homes: &Homes, win: bool, literal: bool) -> Option<Norm> {
    let mut s = raw.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
    if s.is_empty() {
        return None;
    }
    let starts = |s: &str, p: &str| s.get(..p.len()).is_some_and(|x| x.eq_ignore_ascii_case(p));
    for pre in [r"microsoft.powershell.core\filesystem::", "microsoft.powershell.core/filesystem::", "filesystem::"] {
        if starts(&s, pre) {
            s = s[pre.len()..].to_string();
            break;
        }
    }
    // Home forms, only at the start.
    let forms: [(&[&str], &Option<String>); 3] = [
        (
            &["~", "$home", "${home}", "$env:home", "${env:home}", "$env:userprofile", "${env:userprofile}", "%userprofile%", "$userprofile", "${userprofile}", "%home%"],
            &homes.home,
        ),
        (&["$env:appdata", "${env:appdata}", "%appdata%", "$appdata", "${appdata}"], &homes.appdata),
        (&["$env:localappdata", "${env:localappdata}", "%localappdata%", "$localappdata", "${localappdata}"], &homes.localappdata),
    ];
    let mut expanded = false;
    'outer: for (names, value) in forms {
        for n in names {
            if starts(&s, n) && matches!(s.as_bytes().get(n.len()), None | Some(b'/') | Some(b'\\')) {
                let v = value.as_ref()?;
                s = format!("{v}{}", &s[n.len()..]);
                expanded = true;
                break 'outer;
            }
        }
    }
    if s.is_empty() || (!expanded && (s.starts_with('$') || s.starts_with('%') || s.starts_with('~'))) {
        return None;
    }
    // `\Users\…`: Windows reads a single leading backslash as the root of the current drive, whatever the shell.
    let lead_bs = s.starts_with('\\') && !matches!(s.as_bytes().get(1), Some(b'\\') | Some(b'/'));
    let mut p = s.replace('\\', "/");
    let pl = p.to_lowercase();
    if pl.starts_with("//?/unc/") {
        p = format!("//{}", &p[8..]);
    } else if pl.starts_with("//?/") || pl.starts_with("//./") {
        p = p[4..].to_string();
    }
    // Git Bash / Cygwin / WSL drive forms.
    let mut mapped = false;
    if !lead_bs {
        for pre in ["/cygdrive/", "/mnt/", "/"] {
            if let Some(rest) = p.strip_prefix(pre) {
                let b = rest.as_bytes();
                if !b.is_empty() && b[0].is_ascii_alphabetic() && (b.len() == 1 || b[1] == b'/') {
                    p = format!("{}:{}", (b[0] as char).to_ascii_lowercase(), &rest[1..]);
                    if p.len() == 2 {
                        p.push('/');
                    }
                    mapped = true;
                    break;
                }
            }
        }
    }
    // The root of the cwd's drive. Without a drive in the cwd (a POSIX system) a leading `/` stays absolute.
    if !mapped && (lead_bs || win) && p.starts_with('/') && !p.starts_with("//") {
        let drive = cwd.and_then(|c| c.get(..2)).filter(|d| d.as_bytes()[0].is_ascii_alphabetic() && d.as_bytes()[1] == b':');
        if let Some(d) = drive {
            p = format!("{d}{p}");
        }
    }
    let b = p.as_bytes();
    let absolute = (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || p.starts_with('/');
    if !absolute {
        p = format!("{}/{p}", cwd?);
    }
    let unc = p.starts_with("//");
    let mut parts: Vec<&str> = Vec::new();
    let mut pat: Vec<String> = Vec::new();
    for part in p.split('/') {
        if !pat.is_empty() {
            if !matches!(part, "" | ".") {
                pat.push(part.to_lowercase());
            }
            continue;
        }
        match part {
            "" | "." => {}
            ".." => {
                if parts.len() > 1 || (parts.len() == 1 && !parts[0].ends_with(':')) {
                    parts.pop();
                }
            }
            x if !literal && x.contains(['*', '?', '[']) => pat.push(x.to_lowercase()),
            x => parts.push(x),
        }
    }
    let joined = parts.join("/").to_lowercase();
    let path = if unc {
        format!("//{joined}")
    } else if p.starts_with('/') {
        format!("/{joined}")
    } else {
        joined
    };
    Some(Norm { path, pat })
}

/// The protected folders of a data folder (`si_dir` = `<data>/si`): the mode's folder, the hooks' programs, the guard
/// rules and the adapters' own files (the Codex and Antigravity shadow transcripts, `hooks_codex::state_dir`).
pub(crate) fn protected_dirs(si_dir: &Path) -> Vec<PathBuf> {
    let mut v = vec![si_dir.to_path_buf()];
    if let Some(data) = si_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
        v.push(data.join("bin"));
        v.push(data.join("guard"));
        v.push(data.join("agent-hooks"));
    }
    v
}

#[cfg(test)]
#[path = "si_protect_tests.rs"]
mod tests;
