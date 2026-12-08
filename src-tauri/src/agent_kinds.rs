//! Agent kinds: ONE descriptor per terminal agent Orchestra knows (Claude Code, Codex, opencode, Antigravity...).
//!
//! The data lives in `src/lib/agentkinds.json`, the single source for the UI (`src/lib/agentkinds.ts`) and for this
//! backend, which embeds the same file. Both sides parse it STRICTLY (an unknown, missing or mistyped field is an error
//! in both) and run the same list of accepted and rejected edits (`src/lib/fixtures/agentkinds_edits.json`), so a field
//! that only one side understands cannot exist.
//!
//! Adding a terminal agent = one entry in that file (see "Adding an agent" in USER_GUIDE.md). Code is only needed when
//! the agent brings something no other has: a new launch adapter, a transcript parser, an MCP reader, hooks.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};

#[cfg(test)]
mod legacy_tests;
#[cfg(test)]
mod tests;

pub(crate) const SOURCE: &str = include_str!("../../src/lib/agentkinds.json");

/// A field that may be `null` but must be PRESENT: without this, serde reads a missing `Option` as `None`.
fn required<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct KindsFile {
    version: u32,
    kinds: Vec<AgentKind>,
}

/// One agent kind. The meaning of each field is documented once, in `AgentKind` of `src/lib/agentkinds.ts`.
/// The backend keeps the whole entry, also the fields only the UI uses: that is what makes both sides read the same file.
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AgentKind {
    pub id: String,
    pub name: String,
    pub status: String,
    pub docs: Vec<String>,
    pub aliases: Vec<String>,
    pub detect: Detect,
    pub process: ProcessRule,
    pub launch: Launch,
    pub account: AccountRule,
    #[serde(deserialize_with = "required")]
    pub session_status: Option<SessionStatus>,
    #[serde(deserialize_with = "required")]
    pub transcripts: Option<Transcripts>,
    pub mcp: McpRule,
    pub pane_kind: String,
    pub usage: String,
    pub statusline: bool,
    pub auto_compact: bool,
    pub consumption: bool,
    pub hooks: String,
    pub capabilities: Capabilities,
    pub verified: String,
    pub second_opinion: SecondOpinion,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Detect {
    pub exes: Vec<String>,
    #[serde(deserialize_with = "required")]
    pub local_app_data: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProcessRule {
    pub exact: Vec<String>,
    pub prefix: Vec<String>,
    #[serde(deserialize_with = "required")]
    pub machine: Option<MachineRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct MachineRule {
    pub kind: String,
    pub exact: Vec<String>,
    pub prefix: Vec<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Launch {
    pub command: String,
    pub adapter: String,
    pub isolated_args: Vec<String>,
    #[serde(deserialize_with = "required")]
    pub login_args: Option<Vec<String>>,
    #[serde(deserialize_with = "required")]
    pub resume_args: Option<Vec<String>>,
    pub sessions: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AccountRule {
    pub manager: String,
    pub own_folders: bool,
    pub dir_prefix: String,
    pub default_dir: String,
    #[serde(deserialize_with = "required")]
    pub default_dir_marker: Option<String>,
    #[serde(deserialize_with = "required")]
    pub own_dir_marker: Option<String>,
    pub env: Vec<EnvRule>,
    pub process_env: Vec<EnvRule>,
    pub prepare: Prepare,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct EnvRule {
    pub var: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Prepare {
    pub dirs: Vec<String>,
    pub files: Vec<PrepareFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PrepareFile {
    pub name: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SessionStatus {
    pub args: Vec<String>,
    pub parser: String,
    pub timeout_secs: u64,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Transcripts {
    #[serde(deserialize_with = "required")]
    pub parser: Option<String>,
    pub location: String,
    #[serde(deserialize_with = "required")]
    pub env_home: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct McpRule {
    #[serde(deserialize_with = "required")]
    pub reader: Option<String>,
    pub writable: bool,
    pub shared: bool,
    #[serde(deserialize_with = "required")]
    pub login_args: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Capabilities {
    pub si_mode: bool,
    pub guard_rules: bool,
    pub receipts: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SecondOpinion {
    #[serde(deserialize_with = "required")]
    pub account: Option<String>,
    #[serde(deserialize_with = "required")]
    pub target: Option<String>,
}

// ---------- strict parser ----------

/// The same patterns, character for character, as `RE_*` in `src/lib/agentkinds.ts` (a test compares them): they decide
/// what may reach a command line or a path. Only explicit ASCII sets: `\s`, `\w` or `\b` do not mean the same in both
/// languages.
pub(crate) const PATTERNS: [(&str, &str); 14] = [
    ("RE_ID", r"^[a-z][a-z0-9-]{1,23}$"),
    ("RE_LABEL", r"^[A-Za-z0-9][A-Za-z0-9 ._()+-]*$"),
    ("RE_COMMAND", r"^[A-Za-z0-9][A-Za-z0-9._-]*$"),
    ("RE_ARG", r"^[A-Za-z0-9._=:/-]+$"),
    ("RE_EXE", r"^[A-Za-z0-9][A-Za-z0-9._-]*\.(exe|cmd|bat)$"),
    ("RE_NAME", r"^\.?[A-Za-z0-9][A-Za-z0-9._-]*$"),
    ("RE_PROC", r"^[a-z0-9][a-z0-9._-]*$"),
    ("RE_PREFIX", r"^\.[a-z0-9]+-$"),
    ("RE_REL", r"^\.?[A-Za-z0-9][A-Za-z0-9._-]*(/\.?[A-Za-z0-9][A-Za-z0-9._-]*)*$"),
    ("RE_VAR", r"^[A-Z][A-Z0-9_]*$"),
    ("RE_RESUME_ARG", r"^[A-Za-z0-9._=:/-]*(\{id\})?$"),
    ("RE_VALUE", r"^(\{dir\}(/\.?[A-Za-z0-9][A-Za-z0-9._-]*)*|\{parent\}|[A-Za-z0-9._-]*)$"),
    ("RE_LOCATION", r"^[A-Za-z0-9.<][A-Za-z0-9 ._<>/-]*$"),
    ("RE_URL", r"^https://[A-Za-z0-9.-]+(/[A-Za-z0-9._~/?#=&%+-]*)?$"),
];

/// The value lists of `src/lib/agentkinds.ts` (same names; a test compares them).
pub(crate) const LISTS: [(&str, &[&str]); 13] = [
    ("STATUSES", &["stable", "experimental"]),
    ("ADAPTERS", &["claude", "agy", "plain"]),
    ("SESSION_SOURCES", &["claude", "agy-log", "none"]),
    ("MANAGERS", &["claude", "provider"]),
    ("STATUS_PARSERS", &["codex-login-status", "opencode-auth-list", "agy-usage"]),
    ("TRANSCRIPT_PARSERS", &["claude", "codex", "agy"]),
    ("MCP_READERS", &["claude", "codex", "opencode", "agy"]),
    ("PANE_KINDS", &["claude", "codex", "shell"]),
    ("USAGE", &["claude", "agy", "none"]),
    ("HOOKS", &["claude", "codex", "agy-plugin", "none"]),
    ("VERIFIED", &["live", "docs-only"]),
    ("SO_ACCOUNTS", &["claude", "codex", "agy"]),
    ("SO_TARGETS", &["claude", "codex", "opencode", "agy"]),
];

struct Checker {
    res: Vec<(&'static str, Regex)>,
}

impl Checker {
    fn new() -> Checker {
        Checker { res: PATTERNS.iter().map(|(n, p)| (*n, Regex::new(p).expect("fixed pattern"))).collect() }
    }
    fn re(&self, name: &str, value: &str, path: &str) -> Result<(), String> {
        let re = &self.res.iter().find(|(n, _)| *n == name).expect("known pattern").1;
        if re.is_match(value) {
            Ok(())
        } else {
            Err(format!("{path} has an invalid value: {value:?}"))
        }
    }
    fn all(&self, name: &str, values: &[String], path: &str) -> Result<(), String> {
        values.iter().try_for_each(|v| self.re(name, v, path))
    }
    fn opt(&self, name: &str, value: &Option<String>, path: &str) -> Result<(), String> {
        value.as_ref().map_or(Ok(()), |v| self.re(name, v, path))
    }
    fn opt_all(&self, name: &str, values: &Option<Vec<String>>, path: &str) -> Result<(), String> {
        values.as_ref().map_or(Ok(()), |v| self.all(name, v, path))
    }
}

fn one_of(list: &str, value: &str, path: &str) -> Result<(), String> {
    let allowed = LISTS.iter().find(|(n, _)| *n == list).expect("known list").1;
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(format!("{path} must be one of {}", allowed.join(" | ")))
    }
}

fn opt_one_of(list: &str, value: &Option<String>, path: &str) -> Result<(), String> {
    value.as_ref().map_or(Ok(()), |v| one_of(list, v, path))
}

fn env_rules(c: &Checker, rules: &[EnvRule], path: &str) -> Result<(), String> {
    rules.iter().try_for_each(|r| c.re("RE_VAR", &r.var, path).and_then(|_| c.re("RE_VALUE", &r.value, path)))
}

/// The rules of one entry: the same ones as `parseKind` of agentkinds.ts.
fn check_kind(c: &Checker, k: &AgentKind, p: &str) -> Result<(), String> {
    c.re("RE_ID", &k.id, &format!("{p}.id"))?;
    c.re("RE_LABEL", &k.name, &format!("{p}.name"))?;
    one_of("STATUSES", &k.status, &format!("{p}.status"))?;
    c.all("RE_URL", &k.docs, &format!("{p}.docs"))?;
    c.all("RE_ID", &k.aliases, &format!("{p}.aliases"))?;
    c.all("RE_EXE", &k.detect.exes, &format!("{p}.detect.exes"))?;
    c.opt_all("RE_NAME", &k.detect.local_app_data, &format!("{p}.detect.localAppData"))?;
    c.all("RE_PROC", &k.process.exact, &format!("{p}.process.exact"))?;
    c.all("RE_PROC", &k.process.prefix, &format!("{p}.process.prefix"))?;
    if let Some(m) = &k.process.machine {
        c.re("RE_PROC", &m.kind, &format!("{p}.process.machine.kind"))?;
        c.all("RE_PROC", &m.exact, &format!("{p}.process.machine.exact"))?;
        c.all("RE_PROC", &m.prefix, &format!("{p}.process.machine.prefix"))?;
    }
    c.re("RE_COMMAND", &k.launch.command, &format!("{p}.launch.command"))?;
    one_of("ADAPTERS", &k.launch.adapter, &format!("{p}.launch.adapter"))?;
    c.all("RE_ARG", &k.launch.isolated_args, &format!("{p}.launch.isolatedArgs"))?;
    c.opt_all("RE_ARG", &k.launch.login_args, &format!("{p}.launch.loginArgs"))?;
    c.opt_all("RE_RESUME_ARG", &k.launch.resume_args, &format!("{p}.launch.resumeArgs"))?;
    one_of("SESSION_SOURCES", &k.launch.sessions, &format!("{p}.launch.sessions"))?;
    one_of("MANAGERS", &k.account.manager, &format!("{p}.account.manager"))?;
    c.re("RE_PREFIX", &k.account.dir_prefix, &format!("{p}.account.dirPrefix"))?;
    c.re("RE_REL", &k.account.default_dir, &format!("{p}.account.defaultDir"))?;
    c.opt("RE_REL", &k.account.default_dir_marker, &format!("{p}.account.defaultDirMarker"))?;
    c.opt("RE_REL", &k.account.own_dir_marker, &format!("{p}.account.ownDirMarker"))?;
    env_rules(c, &k.account.env, &format!("{p}.account.env"))?;
    env_rules(c, &k.account.process_env, &format!("{p}.account.processEnv"))?;
    c.all("RE_NAME", &k.account.prepare.dirs, &format!("{p}.account.prepare.dirs"))?;
    k.account.prepare.files.iter().try_for_each(|f| c.re("RE_NAME", &f.name, &format!("{p}.account.prepare.files")))?;
    if let Some(s) = &k.session_status {
        c.all("RE_ARG", &s.args, &format!("{p}.sessionStatus.args"))?;
        one_of("STATUS_PARSERS", &s.parser, &format!("{p}.sessionStatus.parser"))?;
        if !(1..=120).contains(&s.timeout_secs) {
            return Err(format!("{p}.sessionStatus.timeoutSecs must be a whole number from 1 to 120"));
        }
    }
    if let Some(t) = &k.transcripts {
        opt_one_of("TRANSCRIPT_PARSERS", &t.parser, &format!("{p}.transcripts.parser"))?;
        c.re("RE_LOCATION", &t.location, &format!("{p}.transcripts.location"))?;
        c.opt("RE_VAR", &t.env_home, &format!("{p}.transcripts.envHome"))?;
    }
    opt_one_of("MCP_READERS", &k.mcp.reader, &format!("{p}.mcp.reader"))?;
    c.opt_all("RE_ARG", &k.mcp.login_args, &format!("{p}.mcp.loginArgs"))?;
    one_of("PANE_KINDS", &k.pane_kind, &format!("{p}.paneKind"))?;
    one_of("USAGE", &k.usage, &format!("{p}.usage"))?;
    one_of("HOOKS", &k.hooks, &format!("{p}.hooks"))?;
    one_of("VERIFIED", &k.verified, &format!("{p}.verified"))?;
    opt_one_of("SO_ACCOUNTS", &k.second_opinion.account, &format!("{p}.secondOpinion.account"))?;
    opt_one_of("SO_TARGETS", &k.second_opinion.target, &format!("{p}.secondOpinion.target"))?;
    // Rules between fields.
    if let Some(args) = &k.launch.resume_args {
        if args.iter().filter(|a| a.ends_with("{id}")).count() != 1 {
            return Err(format!("{p}.launch.resumeArgs must contain {{id}} exactly once"));
        }
    }
    if k.launch.sessions != "none" && k.launch.resume_args.is_none() {
        return Err(format!("{p}.launch.sessions needs resumeArgs"));
    }
    if k.mcp.writable && k.mcp.reader.is_none() {
        return Err(format!("{p}.mcp.writable needs a reader"));
    }
    let any_cap = k.capabilities.si_mode || k.capabilities.guard_rules || k.capabilities.receipts;
    if k.hooks == "none" && (any_cap || k.verified == "live") {
        return Err(format!("{p}.hooks is none: capabilities must be false and verified docs-only"));
    }
    if k.status == "experimental" {
        if k.docs.is_empty() {
            return Err(format!("{p}.docs must list the official pages of an experimental agent"));
        }
        if k.hooks != "none" {
            return Err(format!("{p}.hooks must be none for an experimental agent"));
        }
        if k.detect.local_app_data.is_some() {
            return Err(format!("{p}.detect.localAppData must be null for an experimental agent (PATH only)"));
        }
        if k.launch.adapter != "plain" || k.account.manager != "provider" {
            return Err(format!("{p}.launch.adapter must be plain (with a provider account) for an experimental agent"));
        }
    }
    Ok(())
}

/// Strict parse of the descriptor file: the first unknown, missing or invalid field is an error.
pub fn parse(text: &str) -> Result<Vec<AgentKind>, String> {
    let file: KindsFile = serde_json::from_str(text).map_err(|e| format!("agentkinds.json: {e}"))?;
    if file.version != 1 {
        return Err("agentkinds.json: $.version must be 1".into());
    }
    let c = Checker::new();
    let mut seen = HashSet::new();
    let mut prefixes = HashSet::new();
    for (i, k) in file.kinds.iter().enumerate() {
        let p = format!("$.kinds[{i}]");
        check_kind(&c, k, &p).map_err(|e| format!("agentkinds.json: {e}"))?;
        for name in std::iter::once(&k.id).chain(k.aliases.iter()) {
            if !seen.insert(name.clone()) {
                return Err(format!("agentkinds.json: {p}.id repeats the id or alias {name:?}"));
            }
        }
        if !prefixes.insert(k.account.dir_prefix.clone()) {
            return Err(format!("agentkinds.json: {p}.account.dirPrefix repeats another agent's prefix"));
        }
    }
    if file.kinds.first().map(|k| k.id.as_str()) != Some("claude") {
        return Err("agentkinds.json: $.kinds[0].id must be claude (the agent of accounts saved without a provider)".into());
    }
    Ok(file.kinds)
}

// ---------- lookups ----------

/// Every kind, in the order of the file.
pub fn all() -> &'static [AgentKind] {
    static KINDS: OnceLock<Vec<AgentKind>> = OnceLock::new();
    // The embedded file is parsed by the tests of both languages: a broken one never gets built into a release.
    KINDS.get_or_init(|| parse(SOURCE).expect("agentkinds.json is valid"))
}

/// Descriptor of an id.
pub fn get(id: &str) -> Option<&'static AgentKind> {
    all().iter().find(|k| k.id == id)
}

/// Descriptor by id or alias, ignoring case (what people type in a search; the short names hook adapters use: `agy`).
pub fn find(name: &str) -> Option<&'static AgentKind> {
    let n = name.trim().to_ascii_lowercase();
    all().iter().find(|k| k.id == n || k.aliases.iter().any(|a| *a == n))
}

impl AgentKind {
    /// Is `name` (a process name, as the scanner gives it: lowercase) this agent?
    pub fn is_process(&self, name: &str) -> bool {
        self.process.exact.iter().any(|e| name.eq_ignore_ascii_case(e)) || self.process.prefix.iter().any(|p| name.starts_with(p.as_str()))
    }

    /// The user's usual folder of this agent under `home` (joined as given: `home\.local/share/opencode`).
    pub fn default_dir(&self, home: &Path) -> PathBuf {
        home.join(&self.account.default_dir)
    }

    /// Does the provider module manage its accounts (folder + optional session check)? Claude's go through accounts.rs.
    pub fn provider_managed(&self) -> bool {
        self.account.manager == "provider"
    }
}

/// Agents whose panes are recognised by process name only, in the order of the file (Claude has its own scan).
pub fn plain_process_kinds() -> impl Iterator<Item = &'static AgentKind> {
    all().iter().filter(|k| k.launch.sessions != "claude")
}

/// Coarse kind of `machine_status` for a process name already in lowercase and without `.exe`.
pub fn machine_kind(stem: &str) -> Option<&'static str> {
    all().iter().find_map(|k| {
        let m = k.process.machine.as_ref()?;
        (m.exact.iter().any(|e| e == stem) || m.prefix.iter().any(|p| stem.starts_with(p.as_str()))).then_some(m.kind.as_str())
    })
}

/// Value of an environment rule for an account folder: `{dir}`, `{dir}/sub`, `{parent}` or plain text.
pub fn env_value(value: &str, dir: &Path) -> String {
    if value == "{parent}" {
        return dir.parent().unwrap_or(dir).to_string_lossy().into_owned();
    }
    match value.strip_prefix("{dir}") {
        Some("") => dir.to_string_lossy().into_owned(),
        Some(rest) => rest.split('/').filter(|s| !s.is_empty()).fold(dir.to_path_buf(), |p, s| p.join(s)).to_string_lossy().into_owned(),
        None => value.to_string(),
    }
}

/// Environment of a list of rules for an account folder, in the order of the file.
pub fn env_of(rules: &[EnvRule], dir: &Path) -> Vec<(String, String)> {
    rules.iter().map(|r| (r.var.clone(), env_value(&r.value, dir))).collect()
}

/// What Orchestra can do with an agent through its hooks. The names are the ones the hook adapters agreed on.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    /// "claude" | "codex" | "agy-plugin" | "none"
    pub hooks: &'static str,
    pub si_mode: bool,
    pub guard_rules: bool,
    pub receipts: bool,
    /// "live" | "docs-only"
    pub verified: &'static str,
}

/// Capabilities of a kind, by id or alias. An unknown kind has none: nothing is promised for it.
#[allow(dead_code)]
pub fn caps(kind: &str) -> Caps {
    match find(kind) {
        Some(k) => Caps {
            hooks: k.hooks.as_str(),
            si_mode: k.capabilities.si_mode,
            guard_rules: k.capabilities.guard_rules,
            receipts: k.capabilities.receipts,
            verified: k.verified.as_str(),
        },
        None => Caps { hooks: "none", si_mode: false, guard_rules: false, receipts: false, verified: "docs-only" },
    }
}
