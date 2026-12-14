//! MCP manager, phase F2: WRITING (add, remove, copy to other accounts) with preview, backup and
//! undo.
//!
//! - Secret values never go on a command line (process-creation logs, EDR and admin tools record it; any process of the
//!   user can read it while the CLI runs), and no CLI takes them on stdin or from a file (checked: `claude mcp add-json`
//!   2.1.312 refuses `-` and `@file`; `codex mcp add` and `agy mcp add` only have `--env K=V`). So:
//!   - Claude: adding (and replacing) writes the entry itself, `mcpServers.<name>` of `.claude.json` (user),
//!     `projects[<folder>].mcpServers.<name>` (local) or `<project>/.mcp.json` (project), the same JSON `add-json` stores,
//!     with a minimal text edit under Claude's own lock. Removing still uses `claude mcp remove` (no values).
//!   - Codex stdio servers: `codex mcp add` creates the entry with a random placeholder in place of every env value and
//!     argument (`seal_codex`); Orchestra then writes the real values into that entry of config.toml (`codex_fill`,
//!     structural with toml_edit). If that fails, or the CLI fails after writing, the entry is put back as it was before the
//!     change (or removed if it was new): no placeholder is left behind.
//!   - Codex HTTP servers: Orchestra writes `[mcp_servers.<name>]` itself (`codex_http_set`: `url`, `bearer_token_env_var`,
//!     as `codex mcp add` writes them). `codex mcp add --url` contacts the server to detect OAuth and, when it finds it, starts
//!     an interactive sign-in (seen in codex 0.13x: "Detected OAuth support. Starting OAuth flow"): from Orchestra's hidden
//!     window and with a placeholder in the URL that would sign in for the wrong address. Signing in stays the MCP view's
//!     *Sign in* action, in a terminal you see, against the URL written in config.toml.
//!   - CLIs run WITHOUT a shell (arguments as is), hidden window, the account's environment and a deadline.
//! - opencode: its `mcp add` (2.2.5) writes `mcp.servers.<name>`, which its own `mcp list` sometimes doesn't see, and it has no
//!   `remove`; so Orchestra edits the `mcp.<name>` key of `opencode.json(c)` with a minimal edit that
//!   preserves comments and formatting (see `jsonc`).
//! - Before each change a copy of the file the tool is going to modify is saved (rotation of 10 per
//!   file) along with the content left afterwards: «Undo» only restores if the file is still the same as after the change.
//! - Secret values (env, headers, URL query) never go back to the UI: the preview shows them
//!   as `•••` and, when copying from one account to another, they are read here from the source account.

use super::*;
use serde::Deserialize;

#[cfg(test)]
#[path = "write_tests.rs"]
mod tests;

const CLI_TIMEOUT: Duration = Duration::from_secs(60);
const KEEP_SNAPSHOTS: usize = 10;

// ---------- input ----------

#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
pub struct Kv {
    pub key: String,
    pub value: String,
}

/// Definition coming from the form (the values were typed by the user).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DefInput {
    pub name: String,
    /// "stdio" | "http" | "sse"
    pub transport: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub env: Vec<Kv>,
    pub headers: Vec<Kv>,
    /// Environment variable with the token (header `Authorization: Bearer <value>`).
    pub bearer_env_var: Option<String>,
    /// Claude: "user" (default), "local" (only you, in `project_path`) or "project" (`.mcp.json` of `project_path`).
    /// Codex and opencode only have global scope: with another one, that step is blocked (the preview says so).
    pub scope: Option<String>,
    pub project_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRef {
    pub account_id: String,
    pub scope: String,
    pub name: String,
    pub project_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Change {
    /// Add from the form. `replace`: if it already exists with that name, replace it.
    #[serde(rename_all = "camelCase")]
    Add { def: DefInput, targets: Vec<String>, #[serde(default)] replace: bool },
    /// «Apply to…» (replace = false) and «Match this one» (replace = true): the definition is read from the source account.
    #[serde(rename_all = "camelCase")]
    /// `include_local`: Claude, also removes the local-scope copies (of each project) that have a DIFFERENT definition:
    /// otherwise, in that folder the local one keeps being used (it wins over the user one).
    Copy { from: SourceRef, targets: Vec<String>, #[serde(default)] replace: bool, #[serde(default)] include_local: bool },
    /// `include_local`: Claude, also removes the local-scope copies (`claude mcp remove --scope local` in that folder).
    #[serde(rename_all = "camelCase")]
    Remove { name: String, targets: Vec<String>, #[serde(default)] include_local: bool },
    /// Approve a `.mcp.json` MCP in a project. Like Claude Code 2.1.319 when pressing «Use this MCP server»: adds the
    /// name to `enabledMcpjsonServers` of `<project>/.claude/settings.local.json` (applies to every Claude account
    /// in that folder) and removes it from `disabledMcpjsonServers` if it was rejected.
    #[serde(rename_all = "camelCase")]
    Approve { account_id: String, name: String, project_path: String },
    /// Turn on / off. Claude: `projects[<folder>].disabledMcpServers` of the account's `.claude.json` (what
    /// `/mcp` → enable/disable does); a rejected `.mcp.json` MCP is turned on by approving it. opencode: the server's
    /// `enabled`. Codex: no (blocked with the reason).
    #[serde(rename_all = "camelCase")]
    SetEnabled { account_id: String, name: String, scope: String, #[serde(default)] project_path: Option<String>, on: bool },
}

// ---------- output ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanStep {
    pub account_id: String,
    pub provider: &'static str,
    /// "add" | "replace" | "remove" | "skip"
    pub action: &'static str,
    /// File that is going to be modified (and backed up).
    pub file: String,
    /// Exact commands (secrets as •••) or file change, one per line.
    pub lines: Vec<String>,
    /// If it can't be done (and why). Nothing from this step is applied.
    pub blocked: Option<String>,
    /// Warning or reason for `skip`.
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StepResult {
    pub account_id: String,
    /// "ok" | "failed" | "skipped"
    pub status: &'static str,
    pub msg: String,
    /// After applying, with the file re-read: it appears (add/replace) or is gone (remove). `None` if not applied.
    pub verified: Option<bool>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    pub steps: Vec<StepResult>,
    /// Id of the change saved for «Undo» (None if no file was touched).
    pub undo_id: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UndoInfo {
    pub id: u64,
    pub summary: String,
    pub files: Vec<String>,
}

// ---------- internal operations ----------

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CliOp {
    pub program: &'static str,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Folder it is launched from (Claude local and project scopes: the CLI uses the current folder).
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Op {
    Cli(CliOp),
    OcSet { name: String, value: Value },
    OcRemove { name: String },
    /// Sets `value` at the key path `path` of a JSON (only that piece of the text changes). `.claude.json`: under Claude's lock.
    JsonSet { path: Vec<String>, value: Value },
    /// Codex: writes the real values over the placeholders of entry `name` that the previous `codex mcp add` wrote.
    CodexFill { name: String, fills: Vec<(String, String)> },
    /// Codex HTTP server: `[mcp_servers.<name>]` written by Orchestra (`url`, `bearer_token_env_var`), no CLI.
    CodexHttpSet { name: String, url: String, bearer: Option<String> },
}

#[derive(Debug, Clone)]
pub(crate) struct Step {
    pub public: PlanStep,
    pub ops: Vec<Op>,
    pub file: PathBuf,
    pub secrets: Vec<String>,
    /// What must remain: `Some(def)` present, `None` absent.
    pub expect: Option<RawDef>,
    pub target: Target,
    /// State actions: what must end up written in the file (key path → value), to verify it.
    pub check: Vec<(Vec<String>, Value)>,
}

#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub id: String,
    pub provider: &'static str,
    pub file: PathBuf,
    pub env: Vec<(String, String)>,
    /// Scope written to: "user" (Claude, Codex), "global" (opencode), "local" or "project" (Claude).
    pub scope: &'static str,
    /// Project folder (local and project scopes).
    pub project: Option<String>,
}

/// Where each thing lives (in tests, fake folders).
pub(crate) struct Env<'a> {
    pub home: &'a Path,
    pub opencode_dir: PathBuf,
}

impl<'a> Env<'a> {
    pub fn real(home: &'a Path) -> Self {
        Env { home, opencode_dir: opencode_config_dir(home) }
    }
}

// ---------- validation ----------

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && !n.starts_with(['-', '.']) && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn valid_var(n: &str) -> bool {
    !n.is_empty() && !n.starts_with(|c: char| c.is_ascii_digit()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn valid_header(n: &str) -> bool {
    !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c))
}

/// Form → real definition. `Err` with the first problem.
pub(crate) fn def_from_input(d: &DefInput) -> Result<RawDef, String> {
    let name = d.name.trim();
    if !valid_name(name) {
        return Err("Invalid name: use letters, digits, '-', '_' or '.' (max 64)".into());
    }
    let transport: &'static str = match d.transport.as_str() {
        "stdio" => "stdio",
        "http" => "http",
        "sse" => "sse",
        _ => return Err("Unknown transport".into()),
    };
    let mut r = RawDef { name: name.to_string(), transport, scope: "user", raw_kind: transport.to_string(), ..Default::default() };
    for kv in &d.env {
        if !valid_var(kv.key.trim()) {
            return Err(format!("Invalid variable name: {}", kv.key));
        }
        r.env.push((kv.key.trim().to_string(), kv.value.clone()));
    }
    if transport == "stdio" {
        let cmd = d.command.as_deref().map(str::trim).filter(|c| !c.is_empty()).ok_or("A stdio server needs a command")?;
        r.command = Some(cmd.to_string());
        r.args = d.args.clone();
        if !d.headers.is_empty() || d.bearer_env_var.as_deref().is_some_and(|v| !v.trim().is_empty()) {
            return Err("Headers only apply to HTTP servers".into());
        }
    } else {
        let url = d.url.as_deref().map(str::trim).filter(|u| !u.is_empty()).ok_or("An HTTP server needs a URL")?;
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err("The URL must start with http:// or https://".into());
        }
        if !d.env.is_empty() {
            return Err("Environment variables only apply to stdio servers".into());
        }
        r.url = Some(url.to_string());
        for kv in &d.headers {
            if !valid_header(kv.key.trim()) {
                return Err(format!("Invalid header name: {}", kv.key));
            }
            r.headers.push((kv.key.trim().to_string(), kv.value.clone()));
        }
        if let Some(v) = d.bearer_env_var.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            if !valid_var(v) {
                return Err(format!("Invalid variable name: {v}"));
            }
            r.env_passthrough.push(v.to_string());
            r.env_headers.push(("Authorization".into(), v.to_string()));
        }
    }
    Ok(r)
}

// ---------- per-tool translation ----------

/// `${VAR}` (Claude) ↔ `{env:VAR}` (opencode).
fn claude_to_opencode_refs(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("${") {
        let after = &rest[i + 2..];
        match after.find('}') {
            Some(j) if valid_var(&after[..j]) => {
                out.push_str(&rest[..i]);
                out.push_str(&format!("{{env:{}}}", &after[..j]));
                rest = &after[j + 1..];
            }
            _ => {
                out.push_str(&rest[..i + 2]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn opencode_to_claude_refs(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("{env:") {
        let after = &rest[i + 5..];
        match after.find('}') {
            Some(j) if valid_var(&after[..j]) => {
                out.push_str(&rest[..i]);
                out.push_str(&format!("${{{}}}", &after[..j]));
                rest = &after[j + 1..];
            }
            _ => {
                out.push_str(&rest[..i + 5]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Header value `Bearer ${VAR}` / `Bearer {env:VAR}` → `VAR`.
fn bearer_var(v: &str) -> Option<String> {
    let t = v.trim();
    let rest = t.strip_prefix("Bearer ").or_else(|| t.strip_prefix("bearer "))?.trim();
    let var = rest.strip_prefix("${").and_then(|r| r.strip_suffix('}')).or_else(|| rest.strip_prefix("{env:").and_then(|r| r.strip_suffix('}')))?;
    valid_var(var).then(|| var.to_string())
}

fn header_ref(h: &str, var: &str, style: &str) -> String {
    let r = if style == "claude" { format!("${{{var}}}") } else { format!("{{env:{var}}}") };
    if h.eq_ignore_ascii_case("authorization") {
        format!("Bearer {r}")
    } else {
        r
    }
}

/// Generic definition → how that tool will store it. `Err` = can't be expressed there (nothing is half-applied).
pub(crate) fn translate(src: &RawDef, provider: &str) -> Result<RawDef, String> {
    if src.cwd.as_deref().is_some_and(|c| !c.is_empty()) {
        return Err("It sets a working directory (cwd), which the CLI cannot write; copy it by hand".into());
    }
    let header_vars: Vec<&str> = src.env_headers.iter().map(|(_, v)| v.as_str()).collect();
    let plain_pass: Vec<&String> = src.env_passthrough.iter().filter(|v| !header_vars.contains(&v.as_str())).collect();
    let mut d = RawDef {
        name: src.name.clone(),
        transport: src.transport,
        command: src.command.clone(),
        args: src.args.clone(),
        url: src.url.clone(),
        scope: if provider == "opencode" { "global" } else { "user" },
        ..Default::default()
    };
    match provider {
        "claude" => {
            d.raw_kind = src.transport.to_string();
            d.env = src.env.iter().map(|(k, v)| (k.clone(), opencode_to_claude_refs(v))).collect();
            for v in &plain_pass {
                d.env.push(((*v).clone(), format!("${{{v}}}")));
            }
            d.headers = src.headers.iter().map(|(k, v)| (k.clone(), opencode_to_claude_refs(v))).collect();
            for (h, var) in &src.env_headers {
                d.headers.push((h.clone(), header_ref(h, var, "claude")));
            }
        }
        "codex" => {
            if src.transport == "sse" {
                return Err("Codex only supports stdio and streamable HTTP servers, not SSE".into());
            }
            if !plain_pass.is_empty() {
                return Err("Codex CLI cannot set pass-through variables (env_vars); add them by hand in config.toml".into());
            }
            d.raw_kind = if src.transport == "stdio" { "stdio".into() } else { "streamable_http".into() };
            d.env = src.env.clone();
            if d.env.iter().any(|(_, v)| v.contains("${") || v.contains("{env:")) {
                return Err("Codex does not expand ${VAR} in env values".into());
            }
            let mut bearer: Option<String> = None;
            for (h, var) in &src.env_headers {
                if h.eq_ignore_ascii_case("authorization") && bearer.is_none() {
                    bearer = Some(var.clone());
                } else {
                    return Err(format!("Codex CLI can only take a bearer token from a variable; header {h} cannot be written"));
                }
            }
            for (h, v) in &src.headers {
                match bearer_var(v) {
                    Some(var) if h.eq_ignore_ascii_case("authorization") && bearer.is_none() => bearer = Some(var),
                    _ => {
                        return Err(format!(
                            "Codex CLI cannot set HTTP headers ({h}); use a bearer-token variable or add it by hand in config.toml"
                        ))
                    }
                }
            }
            if let Some(var) = bearer {
                d.env_passthrough.push(var.clone());
                d.env_headers.push(("Authorization".into(), var));
            }
        }
        "opencode" => {
            d.raw_kind = if src.transport == "stdio" { "local".into() } else { "remote".into() };
            d.transport = if src.transport == "stdio" { "stdio" } else { "http" };
            d.env = src.env.iter().map(|(k, v)| (k.clone(), claude_to_opencode_refs(v))).collect();
            for v in &plain_pass {
                d.env.push(((*v).clone(), format!("{{env:{v}}}")));
            }
            d.headers = src.headers.iter().map(|(k, v)| (k.clone(), claude_to_opencode_refs(v))).collect();
            for (h, var) in &src.env_headers {
                d.headers.push((h.clone(), header_ref(h, var, "opencode")));
            }
        }
        _ => return Err("Unknown tool".into()),
    }
    Ok(d)
}

// ---------- per-tool commands (not executed) ----------

pub(crate) fn claude_json_of(d: &RawDef) -> Value {
    let mut o = serde_json::Map::new();
    o.insert("type".into(), json!(d.transport));
    if d.transport == "stdio" {
        o.insert("command".into(), json!(d.command.clone().unwrap_or_default()));
        o.insert("args".into(), json!(d.args));
        if !d.env.is_empty() {
            o.insert("env".into(), Value::Object(d.env.iter().map(|(k, v)| (k.clone(), json!(v))).collect()));
        }
    } else {
        o.insert("url".into(), json!(d.url.clone().unwrap_or_default()));
        if !d.headers.is_empty() {
            o.insert("headers".into(), Value::Object(d.headers.iter().map(|(k, v)| (k.clone(), json!(v))).collect()));
        }
    }
    Value::Object(o)
}

pub(crate) fn claude_remove_args(name: &str) -> Vec<String> {
    vec!["mcp".into(), "remove".into(), name.to_string(), "--scope".into(), "user".into()]
}

pub(crate) fn codex_add_args(d: &RawDef) -> Vec<String> {
    let mut a: Vec<String> = vec!["mcp".into(), "add".into(), d.name.clone()];
    if d.transport == "stdio" {
        for (k, v) in &d.env {
            a.push("--env".into());
            a.push(format!("{k}={v}"));
        }
        a.push("--".into());
        a.push(d.command.clone().unwrap_or_default());
        a.extend(d.args.iter().cloned());
    } else {
        a.push("--url".into());
        a.push(d.url.clone().unwrap_or_default());
        if let Some((_, var)) = d.env_headers.first() {
            a.push("--bearer-token-env-var".into());
            a.push(var.clone());
        }
    }
    a
}

pub(crate) fn codex_remove_args(name: &str) -> Vec<String> {
    vec!["mcp".into(), "remove".into(), name.to_string()]
}

pub(crate) fn opencode_value_of(d: &RawDef) -> Value {
    let mut o = serde_json::Map::new();
    if d.transport == "stdio" {
        o.insert("type".into(), json!("local"));
        let mut cmd = vec![d.command.clone().unwrap_or_default()];
        cmd.extend(d.args.iter().cloned());
        o.insert("command".into(), json!(cmd));
        if !d.env.is_empty() {
            o.insert("environment".into(), Value::Object(d.env.iter().map(|(k, v)| (k.clone(), json!(v))).collect()));
        }
    } else {
        o.insert("type".into(), json!("remote"));
        o.insert("url".into(), json!(d.url.clone().unwrap_or_default()));
        if !d.headers.is_empty() {
            o.insert("headers".into(), Value::Object(d.headers.iter().map(|(k, v)| (k.clone(), json!(v))).collect()));
        }
    }
    o.insert("enabled".into(), json!(true));
    Value::Object(o)
}

/// The same definition with the secrets as `•••` (to show the command).
pub(crate) fn masked(d: &RawDef) -> RawDef {
    let mut m = d.clone();
    let keep_ref = |v: &str| v.contains("${") || v.contains("{env:");
    m.env = d.env.iter().map(|(k, v)| (k.clone(), if keep_ref(v) { v.clone() } else { MASK.to_string() })).collect();
    m.headers = d
        .headers
        .iter()
        .map(|(k, v)| (k.clone(), if bearer_var(v).is_some() { v.clone() } else { MASK.to_string() }))
        .collect();
    m.url = d.url.as_deref().map(mask_url);
    m.args = mask_args(&d.args);
    m
}

/// Quotes an argument for display (it's not run through a shell: it's only for reading).
pub(crate) fn show_arg(a: &str) -> String {
    if !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=\\@,+%".contains(c) || c == '•') {
        a.to_string()
    } else {
        format!("'{}'", a.replace('\'', "'\\''"))
    }
}

pub(crate) fn show_cli(op: &CliOp) -> String {
    let mut s = String::new();
    if let Some(c) = &op.cwd {
        s.push_str(&format!("cd {} && ", show_arg(c)));
    }
    for (k, v) in &op.env {
        s.push_str(&format!("{k}={} ", show_arg(v)));
    }
    s.push_str(op.program);
    for a in &op.args {
        s.push(' ');
        s.push_str(&show_arg(a));
    }
    s
}

// ---------- target accounts ----------

fn opencode_file(dir: &Path) -> PathBuf {
    let jsonc = dir.join("opencode.jsonc");
    if jsonc.is_file() {
        jsonc
    } else {
        dir.join("opencode.json")
    }
}

pub(crate) fn resolve_target(env: &Env, id: &str) -> Result<Target, String> {
    let (provider, dir) = id.split_once(':').ok_or("Unknown account")?;
    match provider {
        "claude" => {
            let (d, f, def) = claude_dirs(env.home)
                .into_iter()
                .find(|(d, _, _)| d.to_string_lossy().eq_ignore_ascii_case(dir))
                .ok_or("Unknown account")?;
            let e = if def { vec![] } else { vec![("CLAUDE_CONFIG_DIR".into(), d.to_string_lossy().into_owned())] };
            Ok(Target { id: id.to_string(), provider: "claude", file: f, env: e, scope: "user", project: None })
        }
        "codex" => {
            let (d, def) = codex_dirs(env.home)
                .into_iter()
                .find(|(d, _)| d.to_string_lossy().eq_ignore_ascii_case(dir))
                .ok_or("Unknown account")?;
            Ok(Target { id: id.to_string(), provider: "codex", file: d.join("config.toml"), env: codex_env(&d, def), scope: "user", project: None })
        }
        "opencode" if dir == "global" => Ok(Target {
            id: id.to_string(),
            provider: "opencode",
            file: opencode_file(&env.opencode_dir),
            env: vec![],
            scope: "global",
            project: None,
        }),
        _ => Err("Unknown account".into()),
    }
}

/// Changes the write scope of a target account («Add» form). Only Claude has «local» and «project».
pub(crate) fn with_scope(mut t: Target, scope: Option<&str>, project: Option<&str>) -> Result<Target, String> {
    let scope = match scope.unwrap_or("user") {
        "user" | "" => return Ok(t),
        "local" => "local",
        "project" => "project",
        _ => return Err("Unknown scope".into()),
    };
    if t.provider != "claude" {
        return Err(format!("Only Claude Code has a {scope} scope; {} only has a global one", if t.provider == "codex" { "Codex" } else { "opencode" }));
    }
    let p = project.map(str::trim).filter(|p| !p.is_empty()).ok_or("Choose the project folder")?;
    if !Path::new(p).is_dir() {
        return Err(format!("The project folder does not exist: {p}"));
    }
    if scope == "project" {
        t.file = Path::new(p).join(".mcp.json");
    }
    t.scope = scope;
    t.project = Some(p.to_string());
    Ok(t)
}

/// `[mcp_servers.<name>]` (or `."name"`) in Codex's config.toml: enough to know whether it exists.
pub(crate) fn codex_toml_has(text: &str, name: &str) -> bool {
    text.lines().any(|l| {
        let Some(rest) = l.trim().strip_prefix("[mcp_servers.") else { return false };
        let table = if let Some(q) = rest.strip_prefix('"') {
            q.split('"').next().unwrap_or("")
        } else {
            rest.split(['.', ']']).next().unwrap_or("").trim()
        };
        table == name
    })
}

/// What there is now with that name in the account (the scope Orchestra edits). Codex: only whether it exists (no values).
fn existing(t: &Target, name: &str) -> Result<Option<RawDef>, String> {
    match t.provider {
        "claude" => {
            let text = match std::fs::read_to_string(&t.file) {
                Ok(s) => s,
                Err(_) => return Ok(None),
            };
            if t.scope == "project" {
                let v: Value = serde_json::from_str(&text).map_err(|e| format!("malformed .mcp.json (line {})", e.line()))?;
                return Ok(v["mcpServers"].get(name).map(|d| claude_entry(name, d, "project", t.project.as_deref())));
            }
            let cf = parse_claude_file(&text)?;
            let here = |d: &RawDef| match t.scope {
                "local" => d.scope == "local" && d.project_path.as_deref().map(norm_path) == t.project.as_deref().map(norm_path),
                _ => d.scope == "user",
            };
            Ok(cf.defs.into_iter().find(|d| here(d) && d.name == name))
        }
        "codex" => {
            let text = std::fs::read_to_string(&t.file).unwrap_or_default();
            Ok(codex_toml_has(&text, name).then(|| RawDef { name: name.to_string(), ..Default::default() }))
        }
        _ => {
            let text = match std::fs::read_to_string(&t.file) {
                Ok(s) => s,
                Err(_) => return Ok(None),
            };
            Ok(parse_opencode(&text)?.into_iter().find(|d| d.name == name))
        }
    }
}

/// The definition `name` currently in account `id` (user / global scope). For the Second Opinion addon.
pub(crate) fn existing_def(env: &Env, id: &str, name: &str) -> Result<Option<RawDef>, String> {
    existing(&resolve_target(env, id)?, name)
}

fn claude_local_only(t: &Target, name: &str) -> bool {
    !claude_locals(t, name).is_empty()
}

/// Copies with that name in some project's local scope (`projects.<folder>.mcpServers` of `.claude.json`).
fn claude_locals(t: &Target, name: &str) -> Vec<RawDef> {
    std::fs::read_to_string(&t.file)
        .ok()
        .and_then(|s| parse_claude_file(&s).ok())
        .map(|cf| cf.defs.into_iter().filter(|d| d.name == name && d.scope == "local" && d.project_path.is_some()).collect())
        .unwrap_or_default()
}

/// Remove the local-scope copies: `claude mcp remove <name> --scope local`, launched in each project's folder
/// (Claude's CLI decides the project from the current folder). Same file as the user one: the «Undo» backup applies.
fn local_remove_ops(t: &Target, locals: &[RawDef]) -> (Vec<Op>, Vec<String>) {
    let mut ops = Vec::new();
    let mut lines = Vec::new();
    for d in locals {
        let op = CliOp {
            program: "claude",
            args: vec!["mcp".into(), "remove".into(), d.name.clone(), "--scope".into(), "local".into()],
            env: t.env.clone(),
            cwd: d.project_path.clone(),
        };
        lines.push(show_cli(&op));
        ops.push(Op::Cli(op));
    }
    (ops, lines)
}

// ---------- plan ----------

fn file_label(t: &Target) -> String {
    t.file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Key path of entry `name` in the file Claude keeps that scope in: `mcpServers.<name>` (user, and `.mcp.json` for project)
/// or `projects[<folder>].mcpServers.<name>` (local; the folder key as it already is in the file, else as Claude writes it).
pub(crate) fn claude_entry_path(t: &Target, name: &str) -> Vec<String> {
    match (t.scope, t.project.as_deref()) {
        ("local", Some(p)) => {
            let found = read_json_file(&t.file)
                .ok()
                .and_then(|v| v["projects"].as_object().and_then(|m| m.keys().find(|k| norm_path(k) == norm_path(p)).cloned()));
            let key = found.or_else(|| crate::claude_trust::trust_key(p)).unwrap_or_else(|| p.replace('\\', "/"));
            vec!["projects".into(), key, "mcpServers".into(), name.into()]
        }
        _ => vec!["mcpServers".into(), name.into()],
    }
}

/// A key path for the preview: `mcpServers.github`, `projects["C:/p"].mcpServers.github`.
fn show_path(path: &[String]) -> String {
    let mut out = String::new();
    for (i, k) in path.iter().enumerate() {
        if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            if i > 0 {
                out.push('.');
            }
            out.push_str(k);
        } else {
            out.push_str(&format!("[{}]", json!(k)));
        }
    }
    out
}

/// Prefix of the placeholders `seal_codex` puts on Codex's command line (then 32 hex characters from the OS CSPRNG).
pub(crate) const PLACEHOLDER: &str = "orchsec";

/// Codex's command line can only carry values, so each one that may be secret goes as a fresh random placeholder:
/// every env value, every argument and the URL's user part, path, query values and fragment. Returns the
/// definition to pass to `codex mcp add` and (placeholder, real value) to write into config.toml afterwards.
/// The command and the URL's scheme, host and port stay as they are. Empty values need no placeholder.
pub(crate) fn seal_codex(d: &RawDef) -> Result<(RawDef, Vec<(String, String)>), String> {
    let mut fills: Vec<(String, String)> = Vec::new();
    let mut tok = |v: &str| -> Result<String, String> {
        if v.is_empty() {
            return Ok(String::new());
        }
        let t = format!("{PLACEHOLDER}{}", crate::remote_launch::new_nonce()?);
        fills.push((t.clone(), v.to_string()));
        Ok(t)
    };
    let mut s = d.clone();
    // One value per name (the last, as Codex keeps): two placeholders for one key could not both be written back.
    let mut env: Vec<(String, String)> = Vec::new();
    for (k, v) in &d.env {
        env.retain(|(x, _)| x != k);
        env.push((k.clone(), v.clone()));
    }
    s.env = env.iter().map(|(k, v)| Ok((k.clone(), tok(v)?))).collect::<Result<_, String>>()?;
    s.args = d.args.iter().map(|a| tok(a)).collect::<Result<_, String>>()?;
    s.url = match d.url.as_deref() {
        Some(u) => Some(seal_url(u, &mut tok)?),
        None => None,
    };
    Ok((s, fills))
}

/// The URL with its password (or the whole user part when there is none), every path segment, every query value (a
/// parameter without `=`: whole) and the fragment replaced. Only the scheme, host and port stay.
fn seal_url(url: &str, tok: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<String, String> {
    let (no_frag, frag) = match url.split_once('#') {
        Some((a, f)) => (a, Some(f)),
        None => (url, None),
    };
    let (base, query) = match no_frag.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (no_frag, None),
    };
    let mut out = base.to_string();
    if let Some(scheme_end) = base.find("://") {
        let rest = scheme_end + 3;
        let auth_end = base[rest..].find(['/', '\\']).map(|i| rest + i).unwrap_or(base.len());
        if let Some(at) = base[rest..auth_end].rfind('@') {
            let userinfo = &base[rest..rest + at];
            let sealed = match userinfo.split_once(':') {
                Some((user, pass)) => format!("{user}:{}", tok(pass)?),
                None => tok(userinfo)?,
            };
            out = format!("{}{}{}", &base[..rest], sealed, &base[rest + at..]);
        }
        // Path segments (an API key in the path, as some hosted MCP servers use).
        let path_start = out[rest..].find('/').map(|i| rest + i);
        if let Some(ps) = path_start {
            let segs = out[ps..].split('/').map(|seg| tok(seg)).collect::<Result<Vec<_>, String>>()?;
            out = format!("{}{}", &out[..ps], segs.join("/"));
        }
    }
    if let Some(q) = query {
        let parts = q
            .split('&')
            .map(|p| match p.split_once('=') {
                Some((k, v)) => Ok(format!("{k}={}", tok(v)?)),
                None => tok(p),
            })
            .collect::<Result<Vec<_>, String>>()?;
        out = format!("{out}?{}", parts.join("&"));
    }
    if let Some(f) = frag {
        out = format!("{out}#{}", tok(f)?);
    }
    Ok(out)
}

/// Writes the real values over the placeholders of `[mcp_servers.<name>]` (every string in it, nested arrays and tables
/// included). Every placeholder must be found and none may be left; the result must parse. Errors never quote the file.
pub(crate) fn codex_fill(text: &str, name: &str, fills: &[(String, String)]) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|_| "config.toml does not parse after `codex mcp add`".to_string())?;
    let entry = doc.get_mut("mcp_servers").and_then(|t| t.get_mut(name)).ok_or("the new entry is not in config.toml")?;
    let mut seen = vec![false; fills.len()];
    fill_item(entry, fills, &mut seen);
    if seen.iter().any(|x| !x) {
        return Err("a value Codex was given is not in its entry of config.toml".into());
    }
    let out = doc.to_string();
    if fills.iter().any(|(t, _)| out.contains(t.as_str())) {
        return Err("a placeholder is still in config.toml".into());
    }
    out.parse::<toml_edit::DocumentMut>().map_err(|_| "config.toml would not parse with the values written".to_string())?;
    Ok(out)
}

fn fill_item(item: &mut toml_edit::Item, fills: &[(String, String)], seen: &mut [bool]) {
    match item {
        toml_edit::Item::Value(v) => fill_value(v, fills, seen),
        toml_edit::Item::Table(t) => {
            for (_, i) in t.iter_mut() {
                fill_item(i, fills, seen);
            }
        }
        toml_edit::Item::ArrayOfTables(a) => {
            for t in a.iter_mut() {
                for (_, i) in t.iter_mut() {
                    fill_item(i, fills, seen);
                }
            }
        }
        toml_edit::Item::None => {}
    }
}

fn fill_value(v: &mut toml_edit::Value, fills: &[(String, String)], seen: &mut [bool]) {
    match v {
        toml_edit::Value::String(s) => {
            let mut text = s.value().clone();
            let mut hit = false;
            for (i, (t, real)) in fills.iter().enumerate() {
                if text.contains(t.as_str()) {
                    seen[i] = true;
                    hit = true;
                    text = text.replace(t.as_str(), real);
                }
            }
            if hit {
                let decor = s.decor().clone();
                *v = toml_edit::Value::from(text);
                *v.decor_mut() = decor;
            }
        }
        toml_edit::Value::Array(a) => {
            for x in a.iter_mut() {
                fill_value(x, fills, seen);
            }
        }
        toml_edit::Value::InlineTable(t) => {
            for (_, x) in t.iter_mut() {
                fill_value(x, fills, seen);
            }
        }
        _ => {}
    }
}

/// After a Codex add that could not be completed: `[mcp_servers.<name>]` goes back to what it was in `before` (the file
/// before the change), or is removed if it was not there. The rest of the file stays as it is now.
pub(crate) fn codex_restore(current: &str, before: Option<&str>, name: &str) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = current.parse().map_err(|_| "config.toml does not parse".to_string())?;
    let prev = before
        .and_then(|b| b.parse::<toml_edit::DocumentMut>().ok())
        .and_then(|d| d.get("mcp_servers").and_then(|t| t.get(name)).cloned());
    match (doc.get_mut("mcp_servers").and_then(|i| i.as_table_like_mut()), prev) {
        (Some(t), Some(p)) => {
            t.insert(name, p);
        }
        (Some(t), None) => {
            t.remove(name);
        }
        (None, Some(p)) => {
            let mut t = toml_edit::Table::new();
            t.set_implicit(true);
            t.insert(name, p);
            doc.insert("mcp_servers", toml_edit::Item::Table(t));
        }
        (None, None) => {}
    }
    Ok(doc.to_string())
}

/// `[mcp_servers.<name>]` exists, however it is written (table, dotted keys or inline table).
fn codex_entry_in(text: &str, name: &str) -> bool {
    text.parse::<toml_edit::DocumentMut>().ok().is_some_and(|d| d.get("mcp_servers").and_then(|t| t.get(name)).is_some())
}

/// `[mcp_servers.<name>]` replaced by an HTTP entry with exactly `url` and, if given, `bearer_token_env_var`; the rest of the
/// file stays as it is.
pub(crate) fn codex_http_set(text: &str, name: &str, url: &str, bearer: Option<&str>) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|_| "config.toml does not parse; nothing written".to_string())?;
    if doc.get("mcp_servers").and_then(|i| i.as_table_like()).is_none() {
        if doc.get("mcp_servers").is_some() {
            return Err("mcp_servers in config.toml is not a table; nothing written".into());
        }
        let mut t = toml_edit::Table::new();
        t.set_implicit(true);
        doc.insert("mcp_servers", toml_edit::Item::Table(t));
    }
    let mut e = toml_edit::Table::new();
    e.insert("url", toml_edit::value(url));
    if let Some(b) = bearer {
        e.insert("bearer_token_env_var", toml_edit::value(b));
    }
    doc["mcp_servers"].as_table_like_mut().ok_or("mcp_servers is not a table")?.insert(name, toml_edit::Item::Table(e));
    let out = doc.to_string();
    out.parse::<toml_edit::DocumentMut>().map_err(|_| "config.toml would not parse; nothing written".to_string())?;
    Ok(out)
}

/// Codex entry `d.name` in config.toml has exactly the command, arguments and env (stdio) or URL (http) of `d`.
pub(crate) fn codex_entry_matches(text: &str, d: &RawDef) -> bool {
    let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else { return false };
    let Some(e) = doc.get("mcp_servers").and_then(|t| t.get(&d.name)) else { return false };
    let s = |k: &str| e.get(k).and_then(|v| v.as_str()).map(str::to_string);
    if d.transport == "stdio" {
        let args: Vec<String> = e.get("args").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let env: BTreeMap<String, String> = e
            .get("env")
            .and_then(|v| v.as_table_like())
            .map(|t| t.iter().filter_map(|(k, v)| v.as_str().map(|x| (k.to_string(), x.to_string()))).collect())
            .unwrap_or_default();
        s("command") == d.command && args == d.args && env == d.env.iter().cloned().collect::<BTreeMap<_, _>>()
    } else {
        s("url") == d.url
    }
}

fn add_ops(t: &Target, d: &RawDef) -> Result<(Vec<Op>, Vec<String>), String> {
    let mut ops = Vec::new();
    let mut lines = Vec::new();
    let m = masked(d);
    match t.provider {
        "claude" => {
            // Written by Orchestra (no `add-json`: its only input is a command-line argument). Replaces in place.
            let path = claude_entry_path(t, &d.name);
            lines.push(format!("{}: {} = {}", file_label(t), show_path(&path), claude_json_of(&m)));
            ops.push(Op::JsonSet { path, value: claude_json_of(d) });
        }
        "codex" if d.transport != "stdio" => {
            // Written by Orchestra: `codex mcp add --url` would probe the URL and may start a hidden sign-in (see the top).
            let bearer = d.env_headers.first().map(|(_, var)| var.clone());
            let mut shown = serde_json::Map::new();
            shown.insert("url".into(), json!(m.url.clone().unwrap_or_default()));
            if let Some(b) = &bearer {
                shown.insert("bearer_token_env_var".into(), json!(b));
            }
            lines.push(format!("{}: mcp_servers.{} = {}", file_label(t), d.name, Value::Object(shown)));
            ops.push(Op::CodexHttpSet { name: d.name.clone(), url: d.url.clone().unwrap_or_default(), bearer });
        }
        "codex" => {
            // `codex mcp add` replaces if it already exists: no need to remove first. It gets placeholders only.
            let (sealed, fills) = seal_codex(d)?;
            let op = CliOp { program: "codex", args: codex_add_args(&sealed), env: t.env.clone(), cwd: t.project.clone() };
            lines.push(show_cli(&CliOp { args: codex_add_args(&m), ..op.clone() }));
            ops.push(Op::Cli(op));
            if !fills.is_empty() {
                lines.push(format!(
                    "{}: Orchestra writes the values into [mcp_servers.{}] (the command above only carries placeholders)",
                    file_label(t),
                    d.name
                ));
                ops.push(Op::CodexFill { name: d.name.clone(), fills });
            }
        }
        _ => {
            let v = opencode_value_of(d);
            lines.push(format!("{}: mcp.{} = {}", file_label(t), d.name, opencode_value_of(&m)));
            ops.push(Op::OcSet { name: d.name.clone(), value: v });
        }
    }
    Ok((ops, lines))
}

fn remove_ops(t: &Target, name: &str) -> (Vec<Op>, Vec<String>) {
    match t.provider {
        "claude" => {
            let op = CliOp { program: "claude", args: claude_remove_args(name), env: t.env.clone(), cwd: t.project.clone() };
            (vec![Op::Cli(op.clone())], vec![show_cli(&op)])
        }
        "codex" => {
            let op = CliOp { program: "codex", args: codex_remove_args(name), env: t.env.clone(), cwd: t.project.clone() };
            (vec![Op::Cli(op.clone())], vec![show_cli(&op)])
        }
        _ => (vec![Op::OcRemove { name: name.to_string() }], vec![format!("{}: remove mcp.{name}", file_label(t))]),
    }
}

fn secrets_of(d: &RawDef) -> Vec<String> {
    let mut v: Vec<String> = d.env.iter().chain(d.headers.iter()).map(|(_, x)| x.clone()).collect();
    if let Some(u) = &d.url {
        if let Some((_, q)) = u.split_once('?') {
            v.extend(q.split('&').filter_map(|p| p.split_once('=').map(|(_, x)| x.to_string())));
        }
    }
    v.retain(|x| x.len() >= 4);
    v
}

fn step(t: &Target, action: &'static str) -> Step {
    Step {
        public: PlanStep {
            account_id: t.id.clone(),
            provider: t.provider,
            action,
            file: t.file.to_string_lossy().into_owned(),
            lines: vec![],
            blocked: None,
            note: None,
        },
        ops: vec![],
        file: t.file.clone(),
        secrets: vec![],
        expect: None,
        target: t.clone(),
        check: vec![],
    }
}

fn plan_add(t: &Target, src: &RawDef, replace: bool, include_local: bool) -> Step {
    let mut s = step(t, "add");
    let d = match translate(src, t.provider) {
        Ok(d) => d,
        Err(e) => {
            s.public.blocked = Some(e);
            return s;
        }
    };
    s.secrets = secrets_of(&d);
    let cur = match existing(t, &d.name) {
        Ok(c) => c,
        Err(e) => {
            s.public.blocked = Some(e);
            return s;
        }
    };
    if let Some(c) = &cur {
        // Codex: the value isn't known without listing; the others: same fingerprint = already there.
        if t.provider != "codex" && fingerprint(c) == fingerprint(&d) {
            // Already the same in user; with `include_local`, there may still be different local copies to remove.
            let other = other_locals(t, &d, include_local);
            if other.is_empty() {
                s.public.action = "skip";
                s.public.note = Some("Already there with the same definition".into());
                return s;
            }
            let (ops, lines) = local_remove_ops(t, &other);
            s.public.action = "remove";
            s.ops = ops;
            s.public.lines = lines;
            s.public.note = Some("Already there with the same definition; removes the local-scope copies that differ".into());
            return s;
        }
        if !replace {
            s.public.blocked = Some("An MCP with this name already exists in this account".into());
            return s;
        }
        s.public.action = "replace";
    }
    let (mut ops, mut lines) = match add_ops(t, &d) {
        Ok(x) => x,
        Err(e) => {
            s.public.blocked = Some(e);
            return s;
        }
    };
    let other = other_locals(t, &d, include_local);
    if !other.is_empty() {
        let (o, l) = local_remove_ops(t, &other);
        ops.extend(o);
        lines.extend(l);
        s.public.note = Some("Also removes the local-scope copies that differ".into());
    }
    s.ops = ops;
    s.public.lines = lines;
    s.expect = Some(d);
    s
}

/// Local copies (Claude, when writing to user) with a DIFFERENT definition: the ones that would keep winning in their folder.
fn other_locals(t: &Target, d: &RawDef, include_local: bool) -> Vec<RawDef> {
    if !include_local || t.provider != "claude" || t.scope != "user" {
        return vec![];
    }
    claude_locals(t, &d.name).into_iter().filter(|l| fingerprint(l) != fingerprint(d)).collect()
}

fn plan_remove(t: &Target, name: &str, include_local: bool) -> Step {
    let mut s = step(t, "remove");
    let locals = if t.provider == "claude" { claude_locals(t, name) } else { vec![] };
    match existing(t, name) {
        Ok(Some(_)) => {
            let (mut ops, mut lines) = remove_ops(t, name);
            // Same name also in a project (local scope): without `include_local` only the user one is removed.
            if !locals.is_empty() {
                if include_local {
                    let (o, l) = local_remove_ops(t, &locals);
                    ops.extend(o);
                    lines.extend(l);
                    s.public.note = Some("Also removes the copies in the local scope of its projects".into());
                } else {
                    s.public.note = Some("Also in the local scope of a project: that one stays".into());
                }
            }
            s.ops = ops;
            s.public.lines = lines;
        }
        Ok(None) if include_local && !locals.is_empty() => {
            let (ops, lines) = local_remove_ops(t, &locals);
            s.ops = ops;
            s.public.lines = lines;
            s.public.note = Some("Only in the local scope of its projects: removes those".into());
        }
        Ok(None) => {
            s.public.action = "skip";
            s.public.note = Some(if t.provider == "claude" && claude_local_only(t, name) {
                "Only in a project (local scope): Orchestra only edits the user scope".into()
            } else {
                "Not in this account".into()
            });
        }
        Err(e) => s.public.blocked = Some(e),
    }
    s
}

/// Reads the real definition from the source account (with its secrets; it doesn't leave Rust).
pub(crate) type SourceReader<'a> = &'a dyn Fn(&SourceRef) -> Result<RawDef, String>;

pub(crate) fn real_source(home: &Path) -> impl Fn(&SourceRef) -> Result<RawDef, String> + '_ {
    move |s: &SourceRef| {
        if s.scope == "claudeai" || s.scope == "plugin" {
            return Err("Managed outside the account config: it cannot be copied".into());
        }
        find_def(home, &s.account_id, &s.scope, &s.name, s.project_path.as_deref()).map(|(d, _)| d)
    }
}

/// List of names at path `path` of a JSON (empty if missing).
fn json_list(v: &Value, path: &[String]) -> Vec<String> {
    let mut cur = v;
    for k in path {
        cur = &cur[k.as_str()];
    }
    cur.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

pub(crate) fn read_json_file(f: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(f) {
        Ok(t) if t.trim().is_empty() => Ok(Value::Object(Default::default())),
        Ok(t) => serde_json::from_str(&strip_jsonc(t.trim_start_matches('\u{feff}'))).map_err(|e| format!("malformed {} (line {})", f.display(), e.line())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Object(Default::default())),
        Err(e) => Err(format!("{}: {e}", f.display())),
    }
}

/// Adds or removes `name` from the list at `path` (no duplicates); `None` if nothing changes.
fn list_op(cur: &Value, path: &[&str], name: &str, add: bool) -> Option<(Vec<String>, Value)> {
    let path: Vec<String> = path.iter().map(|x| x.to_string()).collect();
    let mut l = json_list(cur, &path);
    let has = l.iter().any(|x| x == name);
    if has == add {
        return None;
    }
    if add {
        l.push(name.to_string());
    } else {
        l.retain(|x| x != name);
    }
    Some((path, Value::from(l)))
}

/// Puts the changes to a JSON in one step (preview = each path with its new value).
fn set_edits(s: &mut Step, file: &Path, edits: Vec<(Vec<String>, Value)>) {
    s.file = file.to_path_buf();
    s.public.file = file.to_string_lossy().into_owned();
    for (path, value) in edits {
        s.public.lines.push(format!("{} = {}", path.iter().map(|k| format!("[{}]", serde_json::to_string(k).unwrap_or_default())).collect::<String>(), value));
        s.check.push((path.clone(), value.clone()));
        s.ops.push(Op::JsonSet { path, value });
    }
}

/// Approve in a project: `enabledMcpjsonServers` += name, `disabledMcpjsonServers` -= name (settings.local.json).
fn approve_edits(project: &str, name: &str, on: bool) -> Result<(PathBuf, Vec<(Vec<String>, Value)>), String> {
    let f = Path::new(project).join(".claude").join("settings.local.json");
    let cur = read_json_file(&f)?;
    let edits = [list_op(&cur, &["enabledMcpjsonServers"], name, on), list_op(&cur, &["disabledMcpjsonServers"], name, !on)].into_iter().flatten().collect();
    Ok((f, edits))
}

/// Steps of the state actions (Approve / Turn on / Turn off): list changes in a JSON, with an exact preview.
fn plan_state(env: &Env, change: &Change) -> Result<Vec<Step>, String> {
    let (account_id, name) = match change {
        Change::Approve { account_id, name, .. } | Change::SetEnabled { account_id, name, .. } => (account_id, name),
        _ => unreachable!(),
    };
    let t = resolve_target(env, account_id)?;
    let mut s = step(&t, "state");
    match change {
        Change::Approve { project_path, .. } => {
            if t.provider != "claude" {
                return Err("Only Claude Code asks to approve .mcp.json servers".into());
            }
            let (f, edits) = approve_edits(project_path, name, true)?;
            set_edits(&mut s, &f, edits);
            if s.ops.is_empty() {
                s.public.note = Some("already approved".into());
            }
        }
        Change::SetEnabled { scope, project_path, on, .. } => match t.provider {
            "claude" if scope == "project" => {
                let p = project_path.as_deref().ok_or("Missing project folder")?;
                let (f, edits) = approve_edits(p, name, *on)?;
                set_edits(&mut s, &f, edits);
            }
            "claude" => {
                let p = project_path.as_deref().ok_or("Claude turns servers on and off per project folder: choose one")?;
                let cur = read_json_file(&t.file)?;
                // The project key as Claude writes it (if it already exists with other slashes or case).
                let key = cur["projects"].as_object().and_then(|m| m.keys().find(|k| norm_path(k) == norm_path(p)).cloned()).unwrap_or_else(|| p.replace('\\', "/"));
                let edits = list_op(&cur, &["projects", key.as_str(), "disabledMcpServers"], name, !*on).into_iter().collect();
                let f = t.file.clone();
                set_edits(&mut s, &f, edits);
            }
            "opencode" => {
                let f = t.file.clone();
                let cur = read_json_file(&f)?;
                if !cur["mcp"][name.as_str()].is_object() {
                    return Err(format!("{name} is not in {}", f.display()));
                }
                if cur["mcp"][name.as_str()]["enabled"].as_bool().unwrap_or(true) != *on {
                    set_edits(&mut s, &f, vec![(vec!["mcp".into(), name.clone(), "enabled".into()], Value::Bool(*on))]);
                }
            }
            _ => s.public.blocked = Some(format!("Codex has no command to turn a server on or off: change `enabled` under [mcp_servers.{name}] in {}", t.file.display())),
        },
        _ => unreachable!(),
    }
    if s.ops.is_empty() && s.public.blocked.is_none() && s.public.note.is_none() {
        s.public.note = Some(if matches!(change, Change::SetEnabled { on: false, .. }) { "already off".into() } else { "already on".into() });
    }
    Ok(vec![s])
}

pub(crate) fn plan(env: &Env, change: &Change, source: SourceReader) -> Result<Vec<Step>, String> {
    if matches!(change, Change::Approve { .. } | Change::SetEnabled { .. }) {
        return plan_state(env, change);
    }
    let include_local = matches!(change, Change::Copy { include_local: true, .. } | Change::Remove { include_local: true, .. });
    let (targets, src, replace): (&Vec<String>, Option<RawDef>, bool) = match change {
        Change::Add { def, targets, replace } => (targets, Some(def_from_input(def)?), *replace),
        Change::Copy { from, targets, replace, .. } => {
            let mut d = source(from)?;
            if d.managed_by.is_some() {
                return Err("Managed outside the account config: it cannot be copied".into());
            }
            d.name = from.name.clone();
            (targets, Some(d), *replace)
        }
        Change::Remove { name: _, targets, .. } => (targets, None, false),
        Change::Approve { .. } | Change::SetEnabled { .. } => unreachable!(),
    };
    if targets.is_empty() {
        return Err("Choose at least one account".into());
    }
    let mut out = Vec::new();
    for id in targets {
        let t = match resolve_target(env, id) {
            Ok(t) => t,
            Err(e) => {
                let mut s = step(&Target { id: id.clone(), provider: "claude", file: PathBuf::new(), env: vec![], scope: "user", project: None }, "skip");
                s.public.blocked = Some(e);
                out.push(s);
                continue;
            }
        };
        let t = match change {
            Change::Add { def, .. } => match with_scope(t.clone(), def.scope.as_deref(), def.project_path.as_deref()) {
                Ok(t) => t,
                Err(e) => {
                    let mut s = step(&t, "add");
                    s.public.blocked = Some(e);
                    out.push(s);
                    continue;
                }
            },
            _ => t,
        };
        out.push(match (&src, change) {
            (Some(d), _) => plan_add(&t, d, replace, include_local),
            (None, Change::Remove { name, .. }) => plan_remove(&t, name, include_local),
            _ => unreachable!(),
        });
    }
    Ok(out)
}

// ---------- running the CLI without a shell ----------

/// `npm` leaves `.cmd` shims; if the shim only calls an `.exe` (opencode) or `node script.js`, that is launched
/// directly so the arguments (JSON with quotes) don't go through cmd.exe.
pub(crate) fn unwrap_cmd_shim(cmd_path: &Path, text: &str) -> Option<(PathBuf, Vec<String>)> {
    let dir = cmd_path.parent()?;
    let quoted: Vec<&str> = text.split('"').skip(1).step_by(2).collect();
    let expand = |q: &str| -> Option<PathBuf> {
        let rest = q.strip_prefix("%dp0%").or_else(|| q.strip_prefix("%~dp0"))?;
        let rel = rest.trim_start_matches(['\\', '/']);
        Some(dir.join(rel.replace('/', "\\")))
    };
    for q in &quoted {
        let l = q.to_ascii_lowercase();
        if l.ends_with(".exe") && !l.ends_with("node.exe") {
            if let Some(p) = expand(q).filter(|p| p.is_file()) {
                return Some((p, vec![]));
            }
        }
    }
    for q in &quoted {
        let l = q.to_ascii_lowercase();
        if l.ends_with(".js") || l.ends_with(".mjs") || l.ends_with(".cjs") {
            if let Some(js) = expand(q).filter(|p| p.is_file()) {
                let local_node = dir.join("node.exe");
                let node = if local_node.is_file() { local_node } else { resolve_command("node", std::env::var_os("PATH").as_deref(), None) };
                return Some((node, vec![js.to_string_lossy().into_owned()]));
            }
        }
    }
    None
}

fn launcher(program: &str, path: Option<&std::ffi::OsStr>) -> (PathBuf, Vec<String>) {
    let exe = resolve_command(program, path, None);
    let ext = exe.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if ext == "cmd" || ext == "bat" {
        if let Some(r) = std::fs::read_to_string(&exe).ok().and_then(|t| unwrap_cmd_shim(&exe, &t)) {
            return r;
        }
    }
    // Direct .exe; if it's a .cmd that isn't understood, Rust escapes the arguments for cmd (or refuses if it can't).
    (exe, vec![])
}

pub(crate) fn run_cli(op: &CliOp) -> Result<(bool, String), String> {
    let path = op.env.iter().find(|(k, _)| k.eq_ignore_ascii_case("PATH")).map(|(_, v)| std::ffi::OsString::from(v)).or_else(|| std::env::var_os("PATH"));
    let (exe, pre) = launcher(op.program, path.as_deref());
    let mut cmd = Command::new(&exe);
    cmd.args(&pre).args(&op.args);
    for (k, v) in &op.env {
        cmd.env(k, v);
    }
    if let Some(c) = &op.cwd {
        cmd.current_dir(c);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | job::CREATE_SUSPENDED); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("could not start {}: {e}", op.program))?;
    #[cfg(windows)]
    let _job = job::Job::adopt(&child);
    let reader = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = (&mut r).take(64 * 1024).read_to_end(&mut buf);
                let _ = std::io::copy(&mut r, &mut std::io::sink());
            }
            buf
        })
    };
    let out = reader(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = reader(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let deadline = Instant::now() + CLI_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{}: timed out", op.program));
            }
        }
    };
    let mut text = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&err.join().unwrap_or_default()));
    Ok((status.success(), text))
}

/// Short message from the output: without Codex's alias warnings, without secrets, one or two lines.
fn short_msg(text: &str, secrets: &[String]) -> String {
    let refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("WARNING: proceeding, even though we could not create PATH aliases"))
        .collect();
    scrub_msg(&lines.join(" · "), &refs)
}

// ---------- backup and undo ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Snap {
    pub path: String,
    /// Copy from before (file name in that path's folder); None = the file didn't exist.
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Entry {
    pub id: u64,
    pub summary: String,
    pub files: Vec<Snap>,
}

/// Folder for a path's backups (stable FNV-1a hash of the normalized path).
fn key_dir(root: &Path, file: &Path) -> PathBuf {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in norm_path(&file.to_string_lossy()).bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    let base = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    root.join("files").join(format!("{base}-{h:016x}"))
}

fn journal_path(root: &Path) -> PathBuf {
    root.join("journal.json")
}

pub(crate) fn read_journal(root: &Path) -> Vec<Entry> {
    std::fs::read_to_string(journal_path(root)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn write_journal(root: &Path, j: &[Entry]) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let tmp = root.join("journal.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(j).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, journal_path(root)).map_err(|e| e.to_string())
}

/// Saves the current content (or its absence) of `file` as `<id>.<tag>`; returns the name.
fn snapshot(root: &Path, file: &Path, id: u64, tag: &str) -> Result<Option<String>, String> {
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        // Anything else (locked, no permission) must not be taken for "the file did not exist": Undo would delete it.
        Err(e) => return Err(format!("could not read {}: {e}", file.display())),
    };
    let dir = key_dir(root, file);
    std::fs::create_dir_all(&dir).map_err(|e| format!("backup folder: {e}"))?;
    let name = format!("{id}.{tag}");
    std::fs::write(dir.join(&name), bytes).map_err(|e| format!("backup: {e}"))?;
    Ok(Some(name))
}

/// Keeps the last `KEEP_SNAPSHOTS` copies of each file and removes from the journal what can no longer be undone.
fn rotate(root: &Path, journal: &mut Vec<Entry>) {
    let files_dir = root.join("files");
    if let Ok(rd) = std::fs::read_dir(&files_dir) {
        for d in rd.flatten() {
            let mut ids: Vec<u64> = std::fs::read_dir(d.path())
                .map(|r| r.flatten().filter_map(|f| f.file_name().to_string_lossy().split('.').next()?.parse().ok()).collect())
                .unwrap_or_default();
            ids.sort_unstable();
            ids.dedup();
            if ids.len() > KEEP_SNAPSHOTS {
                for old in &ids[..ids.len() - KEEP_SNAPSHOTS] {
                    for tag in ["before", "after"] {
                        let _ = std::fs::remove_file(d.path().join(format!("{old}.{tag}")));
                    }
                }
            }
        }
    }
    journal.retain(|e| {
        e.files.iter().all(|s| {
            let dir = key_dir(root, Path::new(&s.path));
            [&s.before, &s.after].iter().all(|n| n.as_ref().is_none_or(|n| dir.join(n).is_file()))
        })
    });
    if journal.len() > KEEP_SNAPSHOTS {
        let cut = journal.len() - KEEP_SNAPSHOTS;
        journal.drain(..cut);
    }
}

fn new_id(root: &Path) -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let last = read_journal(root).last().map(|e| e.id).unwrap_or(0);
    now.max(last + 1)
}

pub(crate) fn undo_info(root: &Path) -> Option<UndoInfo> {
    read_journal(root).pop().map(|e| UndoInfo { id: e.id, summary: e.summary, files: e.files.into_iter().map(|s| s.path).collect() })
}

/// Undoes the last change if ALL its files are still as they were left; if any changed another way, touches nothing.
pub(crate) fn undo_last(root: &Path) -> Result<UndoInfo, String> {
    ensure_private_backups(root);
    let mut j = read_journal(root);
    let e = j.last().cloned().ok_or("Nothing to undo")?;
    let mut changed = Vec::new();
    for s in &e.files {
        let dir = key_dir(root, Path::new(&s.path));
        let now = std::fs::read(&s.path).ok();
        let after = match &s.after {
            Some(n) => Some(std::fs::read(dir.join(n)).map_err(|_| "The backup is missing".to_string())?),
            None => None,
        };
        if now != after {
            changed.push(s.path.clone());
        }
    }
    if !changed.is_empty() {
        return Err(format!("Changed since by another program, not restored: {}", changed.join(", ")));
    }
    for s in &e.files {
        let dir = key_dir(root, Path::new(&s.path));
        match &s.before {
            Some(n) => {
                let bytes = std::fs::read(dir.join(n)).map_err(|_| "The backup is missing".to_string())?;
                std::fs::write(&s.path, bytes).map_err(|e| format!("{}: {e}", s.path))?;
            }
            None => {
                let _ = std::fs::remove_file(&s.path);
            }
        }
    }
    j.pop();
    write_journal(root, &j)?;
    Ok(UndoInfo { id: e.id, summary: e.summary, files: e.files.into_iter().map(|s| s.path).collect() })
}

// ---------- apply ----------

pub(crate) type Runner<'a> = &'a dyn Fn(&CliOp) -> Result<(bool, String), String>;

fn verify(t: &Target, expect: &Option<RawDef>, name: &str) -> Option<bool> {
    let cur = existing(t, name).ok()?;
    Some(match (expect, cur) {
        (None, c) => c.is_none(),
        (Some(_), None) => false,
        // Codex: `existing` only says that it exists; the values are compared in config.toml itself.
        (Some(d), Some(_)) if t.provider == "codex" => codex_entry_matches(&std::fs::read_to_string(&t.file).unwrap_or_default(), d),
        (Some(d), Some(c)) => fingerprint(d) == fingerprint(&c),
    })
}

/// How long to wait for Claude's lock on `.claude.json` before giving up (nothing is written then).
const CLAUDE_LOCK_WAIT: Duration = Duration::from_secs(5);

fn is_claude_json(file: &Path) -> bool {
    file.file_name().is_some_and(|n| n.eq_ignore_ascii_case(".claude.json"))
}

/// The file a config path really is: a symlinked config (dotfiles) resolves to the file it points to.
fn real_file(file: &Path) -> Result<PathBuf, String> {
    match std::fs::symlink_metadata(file) {
        Ok(m) if m.file_type().is_symlink() => std::fs::canonicalize(file).map_err(|e| e.to_string()),
        _ => Ok(file.to_path_buf()),
    }
}

/// Reads a config file; only a missing file reads as empty. Any other error (locked, not UTF-8…) is an error: an edit
/// must never start from "" and replace the whole file.
fn read_config(file: &Path) -> Result<String, String> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("could not read {} ({e}); nothing written", file.file_name().map(|n| n.to_string_lossy()).unwrap_or_default())),
    }
}

/// Replaces a config file through a temporary file in the same folder. A symlinked config (dotfiles) stays a link: the
/// file it points to is the one replaced.
fn write_config(file: &Path, text: &str) -> Result<(), String> {
    let target = real_file(file)?;
    if let Some(p) = target.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let tmp = target.with_extension(format!("orchestra-{}.tmp", crate::remote_launch::new_nonce()?.get(..8).unwrap_or("0")));
    std::fs::write(&tmp, text).map_err(|e| {
        let _ = std::fs::remove_file(&tmp); // a partial copy holds secrets too
        e.to_string()
    })?;
    std::fs::rename(&tmp, &target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Sets `value` at `path` of a JSON config file with the same minimal edit, lock and checks as the MCP view.
pub(crate) fn set_json_key(file: &Path, path: &[&str], value: &Value) -> Result<(), String> {
    oc_apply(file, &Op::JsonSet { path: path.iter().map(|s| s.to_string()).collect(), value: value.clone() })
}

fn oc_apply(file: &Path, op: &Op) -> Result<(), String> {
    // Several Claude instances rewrite `.claude.json`: take their lock (claude_trust; on the real file, as proper-lockfile
    // resolves links) and read it again under it.
    let _guard = if is_claude_json(file) && file.exists() {
        Some(crate::claude_trust::lock(&real_file(file)?, CLAUDE_LOCK_WAIT).map_err(|e| format!("{e}; nothing written"))?)
    } else {
        None
    };
    let text = read_config(file)?;
    let new = match op {
        Op::OcSet { name, value } => jsonc::set_mcp(&text, name, value)?,
        Op::OcRemove { name } => jsonc::remove_mcp(&text, name)?,
        Op::JsonSet { path, value } => jsonc::set_path(&text, &path.iter().map(String::as_str).collect::<Vec<_>>(), value)?,
        Op::Cli(_) | Op::CodexFill { .. } | Op::CodexHttpSet { .. } => unreachable!(),
    };
    // Check before writing: it must still be a readable config.
    if matches!(op, Op::JsonSet { .. }) {
        serde_json::from_str::<Value>(&strip_jsonc(new.trim_start_matches('\u{feff}'))).map_err(|e| format!("the edited file would not parse ({e}); nothing written"))?;
    } else {
        parse_opencode(&new).map_err(|e| format!("the edited file would not parse ({e}); nothing written"))?;
    }
    write_config(file, &new)
}

/// Codex step that could not be completed: the entry goes back to how it was before the change (or is removed) when
/// writing its values failed (`fill_failed`: it may hold placeholders or values that are not the real ones) or the file
/// holds any of its placeholders (the CLI failed or timed out after writing). Returns what to tell the user, if anything.
fn codex_cleanup(file: &Path, before: Option<&str>, name: &str, fills: &[(String, String)], fill_failed: bool) -> Option<String> {
    if !file.exists() {
        return None; // nothing was written: nothing to put back
    }
    let now = match read_config(file) {
        Ok(t) => t,
        Err(_) => return Some("config.toml could not be read to check this entry: use Undo or check it by hand".into()),
    };
    if !fill_failed && !fills.iter().any(|(t, _)| now.contains(t.as_str())) {
        return None;
    }
    let restored = codex_restore(&now, before, name).and_then(|t| {
        if fills.iter().any(|(p, _)| t.contains(p.as_str())) {
            Err("placeholders outside the entry".into())
        } else {
            Ok(t)
        }
    });
    Some(match restored.and_then(|t| write_config(file, &t)) {
        Ok(()) if before.is_some_and(|b| codex_entry_in(b, name)) => "the entry was put back as it was".into(),
        Ok(()) => "the incomplete entry was removed".into(),
        Err(_) => "config.toml still holds placeholders for this entry: use Undo or fix it by hand".into(),
    })
}

/// The backups hold whole config files, secrets included: their folder gets the same protection as the `mcp` folder
/// (only the current Windows user, inheritance removed, so the files written in it inherit that). Once per folder and
/// process; a failure is shown like the `mcp` folder's (Settings → MCP) and the change goes on.
/// What is already in the folder (copies made by an older Orchestra) goes back to inheriting only from it, also when it
/// has explicit entries of its own.
#[cfg(windows)]
fn reset_children(root: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    if std::fs::read_dir(root).map_err(|e| format!("could not list the folder: {e}"))?.next().is_none() {
        return Ok(());
    }
    let exe = std::env::var("SystemRoot").map(|r| PathBuf::from(r).join("System32").join("icacls.exe")).unwrap_or_else(|_| PathBuf::from("icacls.exe"));
    let out = std::process::Command::new(exe)
        .arg(root.join("*"))
        .args(["/reset", "/T", "/C", "/L", "/Q"])
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| format!("could not run icacls: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("icacls /reset failed: {} {}", String::from_utf8_lossy(&out.stdout).trim(), String::from_utf8_lossy(&out.stderr).trim()))
    }
}

#[cfg(not(windows))]
fn reset_children(_root: &Path) -> Result<(), String> {
    Ok(())
}

pub(crate) fn ensure_private_backups(root: &Path) {
    static DONE: LazyLock<parking_lot::Mutex<std::collections::HashSet<PathBuf>>> = LazyLock::new(Default::default);
    if DONE.lock().contains(root) && root.is_dir() {
        return;
    }
    if std::fs::create_dir_all(root).is_err() {
        return; // the snapshot reports it
    }
    match crate::mcp::restrict_to_current_user(root, true).and_then(|_| reset_children(root)) {
        Ok(()) => {
            crate::mcp::acl_warn("MCP backups", None);
            DONE.lock().insert(root.to_path_buf());
        }
        Err(e) => crate::mcp::acl_warn("MCP backups", Some(format!("Could not restrict the MCP backups folder to your Windows user ({e})."))),
    }
}

pub(crate) fn apply(env: &Env, change: &Change, source: SourceReader, root: &Path, run: Runner) -> Result<ApplyResult, String> {
    let steps = plan(env, change, source)?;
    ensure_private_backups(root);
    let id = new_id(root);
    let summary = match change {
        Change::Add { def, .. } => format!("add {}", def.name.trim()),
        Change::Copy { from, replace: false, .. } => format!("copy {}", from.name),
        Change::Copy { from, .. } => format!("make equal {}", from.name),
        Change::Remove { name, .. } => format!("remove {name}"),
        Change::Approve { name, .. } => format!("approve {name}"),
        Change::SetEnabled { name, on: true, .. } => format!("turn on {name}"),
        Change::SetEnabled { name, .. } => format!("turn off {name}"),
    };
    let mut snaps: Vec<Snap> = Vec::new();
    let mut results = Vec::new();
    for s in &steps {
        let acc = s.public.account_id.clone();
        if let Some(b) = &s.public.blocked {
            results.push(StepResult { account_id: acc, status: "skipped", msg: b.clone(), verified: None });
            continue;
        }
        if s.ops.is_empty() {
            results.push(StepResult { account_id: acc, status: "skipped", msg: s.public.note.clone().unwrap_or_default(), verified: None });
            continue;
        }
        let path = s.file.to_string_lossy().into_owned();
        if !snaps.iter().any(|x| x.path == path) {
            match snapshot(root, &s.file, id, "before") {
                Ok(before) => snaps.push(Snap { path: path.clone(), before, after: None }),
                Err(e) => {
                    results.push(StepResult { account_id: acc, status: "failed", msg: format!("no backup, nothing changed: {e}"), verified: None });
                    continue;
                }
            }
        }
        let mut ok = true;
        let mut fill_failed = false;
        let mut msgs = Vec::new();
        // Codex: the file before the change, to put the entry back if its values cannot be written.
        let codex_fill_of = s.ops.iter().find_map(|o| match o {
            Op::CodexFill { name, fills } => Some((name.clone(), fills.clone())),
            _ => None,
        });
        let before_text = match codex_fill_of.as_ref().map(|_| read_config(&s.file)) {
            Some(Err(e)) => {
                results.push(StepResult { account_id: acc, status: "failed", msg: e, verified: None });
                continue;
            }
            Some(Ok(t)) if !t.is_empty() || s.file.exists() => Some(t),
            _ => None,
        };
        for op in &s.ops {
            let r = match op {
                Op::Cli(c) => run(c).map(|(good, text)| (good, short_msg(&text, &s.secrets))),
                Op::CodexHttpSet { name, url, bearer } => read_config(&s.file)
                    .and_then(|t| codex_http_set(&t, name, url, bearer.as_deref()))
                    .and_then(|t| write_config(&s.file, &t))
                    .map(|_| (true, "written".to_string())),
                Op::CodexFill { name, fills } => read_config(&s.file)
                    .and_then(|t| codex_fill(&t, name, fills))
                    .and_then(|t| write_config(&s.file, &t))
                    .map(|_| (true, "values written into config.toml".to_string())),
                other => oc_apply(&s.file, other).map(|_| (true, "written".to_string())),
            };
            match r {
                Ok((true, m)) => msgs.push(m),
                Ok((false, m)) | Err(m) => {
                    ok = false;
                    fill_failed = matches!(op, Op::CodexFill { .. });
                    msgs.push(scrub_msg(&m, &s.secrets.iter().map(String::as_str).collect::<Vec<_>>()));
                    break;
                }
            }
        }
        if !ok {
            // Also when the CLI failed or timed out after writing: no placeholder is left in config.toml.
            if let Some((name, fills)) = &codex_fill_of {
                if let Some(m) = codex_cleanup(&s.file, before_text.as_deref(), name, fills, fill_failed) {
                    msgs.push(m);
                }
            }
        }
        let name = match change {
            Change::Remove { name, .. } => name.clone(),
            _ => s.expect.as_ref().map(|d| d.name.clone()).unwrap_or_default(),
        };
        let verified = if s.check.is_empty() {
            verify(&s.target, &s.expect, &name)
        } else {
            // Re-read: each path has what was meant to be written.
            read_json_file(&s.file).ok().map(|v| {
                s.check.iter().all(|(p, want)| {
                    let mut cur = &v;
                    for k in p {
                        cur = &cur[k.as_str()];
                    }
                    cur == want
                })
            })
        };
        results.push(StepResult {
            account_id: acc,
            status: if ok && verified != Some(false) { "ok" } else { "failed" },
            msg: msgs.into_iter().filter(|m| !m.is_empty()).collect::<Vec<_>>().join(" · "),
            verified,
        });
    }
    // Content afterwards, to know on undo whether someone changed it.
    let mut changed_any = false;
    for sn in &mut snaps {
        sn.after = snapshot(root, Path::new(&sn.path), id, "after")?;
        let dir = key_dir(root, Path::new(&sn.path));
        let read = |n: &Option<String>| n.as_ref().and_then(|n| std::fs::read(dir.join(n)).ok());
        if read(&sn.before) != read(&sn.after) {
            changed_any = true;
        }
    }
    snaps.retain(|sn| {
        let dir = key_dir(root, Path::new(&sn.path));
        let read = |n: &Option<String>| n.as_ref().and_then(|n| std::fs::read(dir.join(n)).ok());
        let differs = read(&sn.before) != read(&sn.after);
        if !differs {
            for n in [&sn.before, &sn.after].into_iter().flatten() {
                let _ = std::fs::remove_file(dir.join(n));
            }
        }
        differs
    });
    let undo_id = if changed_any && !snaps.is_empty() {
        let mut j = read_journal(root);
        j.push(Entry { id, summary, files: snaps });
        rotate(root, &mut j);
        write_journal(root, &j)?;
        Some(id)
    } else {
        None
    };
    Ok(ApplyResult { steps: results, undo_id })
}

// ---------- Tauri commands ----------

fn backup_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    crate::store::base_dir(app).map(|d| d.join("mcp-backups"))
}

#[tauri::command]
pub async fn mcpm_plan(change: Change) -> Result<Vec<PlanStep>, String> {
    let home = home().ok_or("No user folder")?;
    tauri::async_runtime::spawn_blocking(move || {
        let env = Env::real(&home);
        let src = real_source(&home);
        plan(&env, &change, &src).map(|v| v.into_iter().map(|s| s.public).collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn mcpm_apply(app: tauri::AppHandle, change: Change) -> Result<ApplyResult, String> {
    let home = home().ok_or("No user folder")?;
    let root = backup_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let env = Env::real(&home);
        let src = real_source(&home);
        apply(&env, &change, &src, &root, &run_cli)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// «Open file» from the result: shows that account's configuration file in Explorer. Only files that
/// come from a known account (`resolve_target`), never a path sent by the UI.
#[tauri::command]
pub fn mcpm_reveal(account_id: String) -> Result<(), String> {
    let home = home().ok_or("No user folder")?;
    let t = resolve_target(&Env::real(&home), &account_id)?;
    let target = if t.file.exists() { t.file.clone() } else { t.file.parent().map(Path::to_path_buf).ok_or("No folder")? };
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe").arg(format!("/select,{}", target.display())).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(target.parent().unwrap_or(&target)).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn mcpm_undo_info(app: tauri::AppHandle) -> Result<Option<UndoInfo>, String> {
    Ok(undo_info(&backup_root(&app)?))
}

#[tauri::command]
pub fn mcpm_undo(app: tauri::AppHandle) -> Result<UndoInfo, String> {
    undo_last(&backup_root(&app)?)
}

// ---------- minimal JSONC edit (opencode) ----------

pub(crate) mod jsonc {
    //! Changes or removes a member of `mcp` touching only that piece of the text: comments, order and indentation of
    //! the rest stay the same.
    use serde_json::Value;

    fn skip_ws(b: &[u8], mut i: usize) -> usize {
        while i < b.len() {
            match b[i] {
                b' ' | b'\t' | b'\r' | b'\n' => i += 1,
                b'/' if b.get(i + 1) == Some(&b'/') => {
                    while i < b.len() && b[i] != b'\n' {
                        i += 1;
                    }
                }
                b'/' if b.get(i + 1) == Some(&b'*') => {
                    i += 2;
                    while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                        i += 1;
                    }
                    i = (i + 2).min(b.len());
                }
                _ => break,
            }
        }
        i
    }

    fn str_end(b: &[u8], mut i: usize) -> Result<usize, String> {
        i += 1;
        while i < b.len() {
            match b[i] {
                b'\\' => i += 2,
                b'"' => return Ok(i + 1),
                _ => i += 1,
            }
        }
        Err("unterminated string".into())
    }

    fn value_end(b: &[u8], i: usize) -> Result<usize, String> {
        match b.get(i) {
            Some(b'"') => str_end(b, i),
            Some(b'{') | Some(b'[') => {
                let mut depth = 0usize;
                let mut j = i;
                while j < b.len() {
                    match b[j] {
                        b'"' => {
                            j = str_end(b, j)?;
                            continue;
                        }
                        b'/' if matches!(b.get(j + 1), Some(b'/') | Some(b'*')) => {
                            j = skip_ws(b, j);
                            continue;
                        }
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                return Ok(j + 1);
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                Err("unbalanced braces".into())
            }
            Some(_) => {
                let mut j = i;
                while j < b.len() && !matches!(b[j], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n' | b'/') {
                    j += 1;
                }
                Ok(j)
            }
            None => Err("unexpected end".into()),
        }
    }

    #[derive(Debug)]
    struct Member {
        key: String,
        start: usize,
        val_start: usize,
        val_end: usize,
    }

    /// Members of the object starting at `open` and the position of its `}`.
    fn members(t: &str, open: usize) -> Result<(Vec<Member>, usize), String> {
        let b = t.as_bytes();
        let mut v = Vec::new();
        let mut i = open + 1;
        loop {
            i = skip_ws(b, i);
            match b.get(i) {
                Some(b'}') => return Ok((v, i)),
                Some(b',') => i += 1,
                Some(b'"') => {
                    let ke = str_end(b, i)?;
                    let key: String = serde_json::from_str(&t[i..ke]).map_err(|_| "bad key")?;
                    let c = skip_ws(b, ke);
                    if b.get(c) != Some(&b':') {
                        return Err("expected ':'".into());
                    }
                    let vs = skip_ws(b, c + 1);
                    let ve = value_end(b, vs)?;
                    v.push(Member { key, start: i, val_start: vs, val_end: ve });
                    i = ve;
                }
                _ => return Err("malformed object".into()),
            }
        }
    }

    fn line_indent(t: &str, pos: usize) -> String {
        let ls = t[..pos].rfind('\n').map(|x| x + 1).unwrap_or(0);
        t[ls..].chars().take_while(|c| *c == ' ' || *c == '\t').collect()
    }

    fn pretty(v: &Value, indent: &str) -> String {
        serde_json::to_string_pretty(v).unwrap_or_default().replace('\n', &format!("\n{indent}"))
    }

    /// Inserts `"key": value` into the object `open..close`.
    fn insert(t: &str, open: usize, close: usize, ms: &[Member], key: &str, v: &Value) -> String {
        let b = t.as_bytes();
        let parent = line_indent(t, open);
        let ind = match ms.first() {
            Some(m) if t[..m.start].rsplit('\n').next().is_some_and(|l| l.trim().is_empty()) => line_indent(t, m.start),
            _ => format!("{parent}  "),
        };
        let member = format!("{}: {}", serde_json::to_string(key).unwrap_or_default(), pretty(v, &ind));
        match ms.last() {
            Some(last) => {
                let j = skip_ws(b, last.val_end);
                if b.get(j) == Some(&b',') {
                    format!("{}\n{ind}{member},{}", &t[..j + 1], &t[j + 1..])
                } else {
                    format!("{},\n{ind}{member}{}", &t[..last.val_end], &t[last.val_end..])
                }
            }
            None if t[open + 1..close].trim().is_empty() => format!("{}\n{ind}{member}\n{parent}{}", &t[..open + 1], &t[close..]),
            None => format!("{}\n{ind}{member}{}", &t[..open + 1], &t[open + 1..]),
        }
    }

    fn root(t: &str) -> Result<(usize, Vec<Member>, usize), String> {
        let b = t.as_bytes();
        let start = if t.starts_with('\u{feff}') { 3 } else { 0 };
        let o = skip_ws(b, start);
        if b.get(o) != Some(&b'{') {
            return Err("the config is not a JSON object".into());
        }
        let (ms, c) = members(t, o)?;
        Ok((o, ms, c))
    }

    /// Object where the server is (or will go): `mcp`, or `mcp.servers` if it's already there (`opencode mcp add` format).
    fn mcp_obj(t: &str, ms: &[Member], name: &str) -> Result<Option<(usize, Vec<Member>, usize)>, String> {
        let Some(m) = ms.iter().find(|m| m.key == "mcp") else { return Ok(None) };
        if t.as_bytes()[m.val_start] != b'{' {
            return Err("\"mcp\" is not an object".into());
        }
        let (inner, c) = members(t, m.val_start)?;
        if !inner.iter().any(|x| x.key == name) {
            // `servers` is a container if it doesn't look like a server (no type/command/url), as in `parse_opencode`.
            if let Some(s) = inner.iter().find(|x| x.key == "servers" && t.as_bytes()[x.val_start] == b'{') {
                let (sm, sc) = members(t, s.val_start)?;
                if !sm.iter().any(|x| matches!(x.key.as_str(), "type" | "command" | "url")) {
                    return Ok(Some((s.val_start, sm, sc)));
                }
            }
        }
        Ok(Some((m.val_start, inner, c)))
    }

    pub fn set_mcp(t: &str, name: &str, v: &Value) -> Result<String, String> {
        if t.trim().is_empty() {
            let doc = serde_json::json!({"$schema": "https://opencode.ai/config.json", "mcp": {name: v}});
            return Ok(serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n");
        }
        let (o, ms, c) = root(t)?;
        match mcp_obj(t, &ms, name)? {
            None => Ok(insert(t, o, c, &ms, "mcp", &serde_json::json!({ name: v }))),
            Some((mo, mm, mc)) => match mm.iter().find(|x| x.key == name) {
                Some(x) => {
                    let ind = line_indent(t, x.start);
                    Ok(format!("{}{}{}", &t[..x.val_start], pretty(v, &ind), &t[x.val_end..]))
                }
                None => Ok(insert(t, mo, mc, &mm, name, v)),
            },
        }
    }

    /// Sets `v` at the key path `path` (creates missing objects); the rest of the text stays the same.
    pub fn set_path(t: &str, path: &[&str], v: &Value) -> Result<String, String> {
        let nest = |from: usize| path[from..].iter().rev().fold(v.clone(), |acc, k| serde_json::json!({ *k: acc }));
        if t.trim().is_empty() {
            return Ok(serde_json::to_string_pretty(&nest(0)).unwrap_or_default() + "\n");
        }
        let (mut o, mut ms, mut c) = root(t)?;
        for (i, key) in path.iter().enumerate() {
            let Some(m) = ms.iter().find(|m| m.key == *key) else {
                return Ok(insert(t, o, c, &ms, key, &nest(i + 1)));
            };
            if i + 1 == path.len() {
                let ind = line_indent(t, m.start);
                return Ok(format!("{}{}{}", &t[..m.val_start], pretty(v, &ind), &t[m.val_end..]));
            }
            if t.as_bytes()[m.val_start] != b'{' {
                return Err(format!("\"{key}\" is not an object"));
            }
            let vs = m.val_start;
            let (mm, cc) = members(t, vs)?;
            o = vs;
            ms = mm;
            c = cc;
        }
        Err("empty path".into())
    }

    pub fn remove_mcp(t: &str, name: &str) -> Result<String, String> {
        let (_, ms, _) = root(t)?;
        let Some((_, mm, _)) = mcp_obj(t, &ms, name)? else { return Err("not found".into()) };
        let k = mm.iter().position(|x| x.key == name).ok_or("not found")?;
        let m = &mm[k];
        let b = t.as_bytes();
        let j = skip_ws(b, m.val_end);
        let (mut s, mut e) = if b.get(j) == Some(&b',') {
            (m.start, j + 1)
        } else if k > 0 {
            (mm[k - 1].val_end, m.val_end)
        } else {
            (m.start, m.val_end)
        };
        // If the member took up its own lines, remove them whole.
        if s == m.start {
            let ls = t[..s].rfind('\n').map(|x| x + 1).unwrap_or(0);
            if t[ls..s].trim().is_empty() {
                let le = t[e..].find('\n').map(|x| e + x + 1).unwrap_or(t.len());
                if t[e..le].trim().is_empty() {
                    s = ls;
                    e = le;
                }
            }
        }
        Ok(format!("{}{}", &t[..s], &t[e..]))
    }
}
