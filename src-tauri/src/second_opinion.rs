//! Addon «Second Opinion»: un servidor MCP (stdio, Node) que deja a un agente pedir opinión a modelos de otra familia
//! (Gemini por Antigravity CLI, GPT por Codex CLI, OpenRouter, un servidor local) pasándoles la conversación.
//!
//! - El servidor es un solo .mjs empaquetado (scripts/build-second-opinion.mjs), incrustado en el exe como el ConPTY
//!   (conpty_bundle.rs) y extraído a `<datos>/addons/second-opinion.mjs` al activarlo o al abrir la tarjeta.
//! - Se registra como MCP `second-opinion` a nivel usuario en las cuentas que el usuario marque, con el gestor MCP
//!   (mcp_manager::write) para Claude, Codex y opencode, y con `agy mcp add/remove` para Antigravity. Así funciona en
//!   cualquier sesión de esa cuenta aunque Orchestra esté cerrado.
//! - Solo se quita o se reemplaza una entrada que puso Orchestra: la marca es la variable SECOND_OPINION_DATA_DIR en su
//!   `env`. Una `second-opinion` ajena se deja y se avisa.
//! - Su configuración (modelos.json: modelos, cuentas de Google/Codex que usa, topes), el log y la caché de cuota
//!   viven en `<datos>/addons/second-opinion/`, no junto al script. El servidor la relee en cada llamada.

use crate::mcp_manager::write::{self, Change, CliOp, DefInput, Env, Kv};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const MCP_NAME: &str = "second-opinion";
/// Clave de OpenRouter en la bóveda (opcional).
pub const KEY_OPENROUTER: &str = "addon.second-opinion.openrouter";
/// Variable que marca una entrada como puesta por Orchestra (y dice al servidor dónde están sus datos).
const MARKER: &str = "SECOND_OPINION_DATA_DIR";
const SCRIPT: &[u8] = include_bytes!("../addons/second-opinion.mjs");
const TEMPLATE: &str = include_str!("../../addons/second-opinion/modelos.default.json");
const AGY_TIMEOUT: Duration = Duration::from_secs(45);
/// `agy usage` como mucho una vez por minuto y cuenta, salvo que se pida a mano.
const USAGE_EVERY: Duration = Duration::from_secs(60);

// ---------- rutas y archivos ----------

#[derive(Debug, Clone)]
pub(crate) struct Paths {
    pub base: PathBuf,
    pub script: PathBuf,
    pub data: PathBuf,
}

pub(crate) fn paths(base: &Path) -> Paths {
    let addons = base.join("addons");
    Paths { base: base.to_path_buf(), script: addons.join("second-opinion.mjs"), data: addons.join(MCP_NAME) }
}

fn config_file(p: &Paths) -> PathBuf {
    p.data.join("modelos.json")
}

/// Extrae el script si falta o cambió (tras actualizar Orchestra) y copia la plantilla de modelos si no hay ninguna.
pub(crate) fn ensure_files(p: &Paths) -> Result<(), String> {
    std::fs::create_dir_all(&p.data).map_err(|e| format!("could not create {}: {e}", p.data.display()))?;
    if std::fs::read(&p.script).ok().as_deref() != Some(SCRIPT) {
        write_atomic(&p.script, SCRIPT)?;
    }
    let cfg = config_file(p);
    if !cfg.exists() {
        write_atomic(&cfg, TEMPLATE.as_bytes())?;
    }
    Ok(())
}

fn write_atomic(f: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = f.with_extension("tmp-orchestra");
    std::fs::write(&tmp, bytes).map_err(|e| format!("could not write {}: {e}", f.display()))?;
    std::fs::rename(&tmp, f).map_err(|e| format!("could not write {}: {e}", f.display()))
}

// ---------- programas ----------

/// Primer `<nombre>` de `names` en alguna carpeta de `path`.
pub(crate) fn find_on_path(path: Option<&OsStr>, names: &[&str]) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path).find_map(|d| names.iter().map(|n| d.join(n)).find(|f| f.is_file()))
}

pub(crate) fn find_node(path: Option<&OsStr>) -> Option<PathBuf> {
    find_on_path(path, &["node.exe", "node"])
}

/// Como el servidor (exeAgy): `%LOCALAPPDATA%\agy\bin`, `~\.local\bin` y PATH.
pub(crate) fn find_agy(path: Option<&OsStr>, local_app_data: Option<&Path>, home: &Path) -> Option<PathBuf> {
    let fixed = [local_app_data.map(|l| l.join("agy").join("bin").join("agy.exe")), Some(home.join(".local").join("bin").join("agy.exe"))];
    fixed.into_iter().flatten().find(|f| f.is_file()).or_else(|| find_on_path(path, &["agy.exe", "agy"]))
}

pub(crate) fn find_codex(path: Option<&OsStr>, local_app_data: Option<&Path>) -> Option<PathBuf> {
    find_on_path(path, &["codex.exe", "codex.cmd", "codex"])
        .or_else(|| local_app_data.map(|l| l.join("Programs").join("OpenAI").join("Codex").join("bin").join("codex.exe")).filter(|f| f.is_file()))
}

// ---------- cuentas de Antigravity (Google) y de Codex ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LlmAccount {
    /// "default" o el nombre de la carpeta (sin el punto inicial).
    pub id: String,
    pub label: String,
    /// None = la cuenta por defecto (agy: la del llavero; Codex: ~/.codex).
    pub dir: Option<String>,
    /// Encontrada al escanear el home (si no, añadida a mano en la config).
    pub detected: bool,
}

/// ¿Es una carpeta de cuenta de agy? (lo que deja `agy` con USERPROFILE=<carpeta>).
pub(crate) fn agy_dir_valid(d: &Path) -> bool {
    d.join(".gemini").join("antigravity-cli").is_dir()
}

pub(crate) fn codex_dir_valid(d: &Path) -> bool {
    d.join("auth.json").is_file() || d.join("config.toml").is_file()
}

pub(crate) fn account_id(dir: &Path) -> String {
    let n = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let n = n.trim_start_matches('.');
    let id: String = n.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' }).collect();
    if id.is_empty() || id == "default" { format!("dir-{id}") } else { id }
}

/// Default + cada `~\.antigravity-<nombre>` con `.gemini\antigravity-cli\` (formato de las cuentas de Orchestra).
/// No lee tokens: solo mira que exista la carpeta.
pub(crate) fn agy_accounts(home: &Path) -> Vec<LlmAccount> {
    let mut out = vec![LlmAccount { id: "default".into(), label: "Default".into(), dir: None, detected: true }];
    if let Ok(rd) = std::fs::read_dir(home) {
        let mut dirs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(".antigravity-")) && agy_dir_valid(p))
            .collect();
        dirs.sort();
        for d in dirs {
            let id = account_id(&d);
            out.push(LlmAccount { label: id.trim_start_matches("antigravity-").to_string(), id, dir: Some(d.to_string_lossy().into_owned()), detected: true });
        }
    }
    out
}

pub(crate) fn codex_accounts(home: &Path) -> Vec<LlmAccount> {
    crate::mcp_manager::codex_dirs(home)
        .into_iter()
        .map(|(d, def)| {
            if def {
                LlmAccount { id: "default".into(), label: "Default".into(), dir: None, detected: true }
            } else {
                let id = account_id(&d);
                LlmAccount { label: id.clone(), id, dir: Some(d.to_string_lossy().into_owned()), detected: true }
            }
        })
        .collect()
}

/// Cuentas añadidas a mano en la config (`accounts` con carpeta que no salió al escanear).
fn manual_accounts(cfg: &Value, tipo: &str, detected: &[LlmAccount]) -> Vec<LlmAccount> {
    let mut out = Vec::new();
    for a in cfg["accounts"].as_array().into_iter().flatten() {
        if a["tipo"].as_str().unwrap_or("agy") != tipo {
            continue;
        }
        let Some(dir) = a["dir"].as_str() else { continue };
        if detected.iter().chain(out.iter()).any(|d: &LlmAccount| d.dir.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(dir))) {
            continue;
        }
        out.push(LlmAccount {
            id: a["id"].as_str().map(str::to_string).unwrap_or_else(|| account_id(Path::new(dir))),
            label: a["label"].as_str().unwrap_or(dir).to_string(),
            dir: Some(dir.to_string()),
            detected: false,
        });
    }
    out
}

/// Entorno de una cuenta de agy: la Default sin variables; una carpeta con el formato de Orchestra.
/// Si la carpeta de usuario del addon no es la del proceso (e2e aislado), la Default es esa carpeta, con tokens en archivo.
pub(crate) fn agy_env(dir: Option<&str>, home: &Path) -> Vec<(String, String)> {
    let proc_home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    match dir {
        None if proc_home.as_deref() == Some(home) => vec![],
        None => agy_env(Some(&home.to_string_lossy()), home),
        Some(d) => vec![
            ("USERPROFILE".into(), d.to_string()),
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into()),
        ],
    }
}

/// Carpeta en la que agy guarda su config (la de mcp_config.json) para una cuenta.
fn agy_home(dir: Option<&str>, home: &Path) -> PathBuf {
    dir.map(PathBuf::from).unwrap_or_else(|| home.to_path_buf())
}

// ---------- dónde está disponible (cuentas de agente) ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentTarget {
    /// "claude:<dir>" | "codex:<dir>" | "opencode:global" | "agy:<id>"
    pub id: String,
    pub provider: &'static str,
    pub label: String,
    pub dir: String,
    pub is_default: bool,
    /// "off" | "ours" | "foreign"
    pub state: &'static str,
    pub error: Option<String>,
}

fn is_ours(env: &[(String, String)]) -> bool {
    env.iter().any(|(k, _)| k == MARKER)
}

/// Sección `[mcp_servers.second-opinion]` (y sus subtablas) de un config.toml de Codex.
pub(crate) fn codex_state(toml: &str) -> &'static str {
    let mut inside = false;
    let mut found = false;
    let mut ours = false;
    for line in toml.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            let h = l.trim_start_matches('[').trim_end_matches(']').replace('"', "");
            inside = h == format!("mcp_servers.{MCP_NAME}") || h.starts_with(&format!("mcp_servers.{MCP_NAME}."));
            found |= inside;
            continue;
        }
        if inside && l.contains(MARKER) {
            ours = true;
        }
    }
    match (found, ours) {
        (false, _) => "off",
        (true, true) => "ours",
        _ => "foreign",
    }
}

/// `mcpServers.second-opinion` del mcp_config.json de agy.
pub(crate) fn agy_state(text: &str) -> &'static str {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let e = &v["mcpServers"][MCP_NAME];
    if e.is_null() {
        "off"
    } else if e["env"].get(MARKER).is_some() {
        "ours"
    } else {
        "foreign"
    }
}

fn agy_config(dir: Option<&str>, home: &Path) -> PathBuf {
    agy_home(dir, home).join(".gemini").join("config").join("mcp_config.json")
}

fn state_of(env: &Env, id: &str) -> Result<&'static str, String> {
    if id.starts_with("codex:") {
        let t = write::resolve_target(env, id)?;
        return Ok(codex_state(&std::fs::read_to_string(&t.file).unwrap_or_default()));
    }
    Ok(match write::existing_def(env, id, MCP_NAME)? {
        None => "off",
        Some(d) if is_ours(&d.env) => "ours",
        Some(_) => "foreign",
    })
}

pub(crate) fn agent_targets(env: &Env, cfg: &Value, codex_installed: bool, opencode: bool) -> Vec<AgentTarget> {
    let mut out = Vec::new();
    let mut push = |id: String, provider: &'static str, label: String, dir: String, is_default: bool| {
        let (state, error) = match state_of(env, &id) {
            Ok(s) => (s, None),
            Err(e) => ("off", Some(e)),
        };
        out.push(AgentTarget { id, provider, label, dir, state, error, is_default });
    };
    for (d, f, def) in crate::mcp_manager::claude_dirs(env.home) {
        let label = crate::mcp_manager::parse_claude_json(&std::fs::read_to_string(&f).unwrap_or_default()).ok().and_then(|(_, e)| e);
        let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        push(format!("claude:{}", d.to_string_lossy()), "claude", label.unwrap_or(name), d.to_string_lossy().into_owned(), def);
    }
    if codex_installed {
        for (d, def) in crate::mcp_manager::codex_dirs(env.home) {
            let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            push(format!("codex:{}", d.to_string_lossy()), "codex", name, d.to_string_lossy().into_owned(), def);
        }
    }
    if opencode {
        push("opencode:global".into(), "opencode", "opencode".into(), env.opencode_dir.to_string_lossy().into_owned(), true);
    }
    let detected = agy_accounts(env.home);
    let manual = manual_accounts(cfg, "agy", &detected);
    for a in detected.into_iter().chain(manual) {
        let f = agy_config(a.dir.as_deref(), env.home);
        let state = agy_state(&std::fs::read_to_string(&f).unwrap_or_default());
        out.push(AgentTarget {
            id: format!("agy:{}", a.id),
            provider: "agy",
            label: a.label,
            dir: agy_home(a.dir.as_deref(), env.home).to_string_lossy().into_owned(),
            is_default: a.dir.is_none(),
            state,
            error: None,
        });
    }
    out
}

// ---------- entrada que se registra ----------

/// Lo que se escribe en cada cuenta: `node <script>` con las rutas ya resueltas (Orchestra puede estar cerrado).
pub(crate) fn def_for(t: &AgentTarget, p: &Paths, openrouter_key: Option<&str>) -> DefInput {
    let mut env = vec![
        Kv { key: MARKER.into(), value: p.data.to_string_lossy().into_owned() },
        Kv { key: "SECOND_OPINION_ORCHESTRA_DIR".into(), value: p.base.to_string_lossy().into_owned() },
    ];
    if t.provider != "claude" {
        env.push(Kv { key: "SECOND_OPINION_HOST".into(), value: t.provider.into() });
    }
    // Codex no pasa todo su entorno a los MCP: el servidor necesita saber de qué CODEX_HOME leer la sesión.
    if t.provider == "codex" {
        env.push(Kv { key: "CODEX_HOME".into(), value: t.dir.clone() });
    }
    if let Some(k) = openrouter_key.filter(|k| !k.is_empty()) {
        env.push(Kv { key: "OPENROUTER_API_KEY".into(), value: k.into() });
    }
    DefInput {
        name: MCP_NAME.into(),
        transport: "stdio".into(),
        command: Some("node".into()),
        args: vec![p.script.to_string_lossy().into_owned()],
        env,
        ..Default::default()
    }
}

pub(crate) fn agy_add_args(d: &DefInput) -> Vec<String> {
    let mut a: Vec<String> = vec!["mcp".into(), "add".into()];
    for kv in &d.env {
        a.push("--env".into());
        a.push(format!("{}={}", kv.key, kv.value));
    }
    a.push(d.name.clone());
    a.push("--".into());
    a.push(d.command.clone().unwrap_or_default());
    a.extend(d.args.iter().cloned());
    a
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RegResult {
    pub id: String,
    /// "ok" | "failed" | "skipped"
    pub status: &'static str,
    pub msg: String,
}

/// Lo que hay que hacer en una cuenta según lo que hay y lo pedido.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Action {
    Add,
    Replace,
    Remove,
    Nothing(&'static str),
}

pub(crate) fn decide(state: &str, on: bool) -> Action {
    match (state, on) {
        ("off", true) => Action::Add,
        ("ours", true) => Action::Replace,
        ("ours", false) => Action::Remove,
        ("off", false) => Action::Nothing("not registered"),
        // Una «second-opinion» que no puso Orchestra: ni se pisa ni se quita.
        _ => Action::Nothing("there is already a second-opinion entry that Orchestra did not add: left as it is"),
    }
}

pub(crate) struct Ctx<'a> {
    pub env: &'a Env<'a>,
    pub paths: &'a Paths,
    pub node: bool,
    pub key: Option<String>,
    pub agy_exe: Option<PathBuf>,
    pub backups: PathBuf,
    pub run: write::Runner<'a>,
}

pub(crate) fn register(ctx: &Ctx, targets: &[AgentTarget], ids: &[String], on: bool) -> Vec<RegResult> {
    let mut out = Vec::new();
    for id in ids {
        let Some(t) = targets.iter().find(|t| &t.id == id) else {
            out.push(RegResult { id: id.clone(), status: "failed", msg: "unknown account".into() });
            continue;
        };
        let action = decide(t.state, on);
        if on && !ctx.node && action != Action::Remove {
            out.push(RegResult { id: id.clone(), status: "skipped", msg: "Node.js is not on PATH".into() });
            continue;
        }
        let def = def_for(t, ctx.paths, ctx.key.as_deref());
        let r = match action {
            Action::Nothing(why) => RegResult { id: id.clone(), status: "skipped", msg: why.into() },
            _ if t.provider == "agy" => register_agy(ctx, t, &def, action),
            Action::Add | Action::Replace => via_manager(ctx, id, Change::Add { def, targets: vec![id.clone()], replace: action == Action::Replace }),
            Action::Remove => via_manager(ctx, id, Change::Remove { name: MCP_NAME.into(), targets: vec![id.clone()], include_local: false }),
        };
        out.push(r);
    }
    out
}

fn via_manager(ctx: &Ctx, id: &str, change: Change) -> RegResult {
    let src = |_: &write::SourceRef| -> Result<crate::mcp_manager::RawDef, String> { Err("no source".into()) };
    match write::apply(ctx.env, &change, &src, &ctx.backups, ctx.run) {
        Ok(r) => match r.steps.into_iter().next() {
            Some(s) => RegResult { id: id.into(), status: s.status, msg: s.msg },
            None => RegResult { id: id.into(), status: "failed", msg: "nothing done".into() },
        },
        Err(e) => RegResult { id: id.into(), status: "failed", msg: e },
    }
}

fn register_agy(ctx: &Ctx, t: &AgentTarget, def: &DefInput, action: Action) -> RegResult {
    let Some(exe) = &ctx.agy_exe else {
        return RegResult { id: t.id.clone(), status: "failed", msg: "agy is not installed".into() };
    };
    let dir = (!t.is_default).then_some(t.dir.as_str());
    let mut env = agy_env(dir, ctx.env.home);
    // run_cli busca el programa en el PATH que se le da: la carpeta de agy primero.
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = exe.parent().map(|p| vec![p.to_path_buf()]).unwrap_or_default();
    dirs.extend(std::env::split_paths(&path));
    env.push(("PATH".into(), std::env::join_paths(dirs).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()));
    let args = match action {
        Action::Remove => vec!["mcp".into(), "remove".into(), MCP_NAME.into()],
        _ => agy_add_args(def),
    };
    let secrets: Vec<&str> = def.env.iter().filter(|kv| kv.key.contains("KEY")).map(|kv| kv.value.as_str()).collect();
    let op = CliOp { program: "agy", args, env, cwd: None };
    let file = agy_config(dir, ctx.env.home);
    match (ctx.run)(&op) {
        Ok((ok, text)) => {
            let now = agy_state(&std::fs::read_to_string(&file).unwrap_or_default());
            let want = if action == Action::Remove { "off" } else { "ours" };
            let msg = crate::mcp_manager::scrub_msg(text.trim().lines().last().unwrap_or(""), &secrets);
            if ok && now == want {
                RegResult { id: t.id.clone(), status: "ok", msg }
            } else {
                RegResult { id: t.id.clone(), status: "failed", msg: if msg.is_empty() { format!("{} not updated", file.display()) } else { msg } }
            }
        }
        Err(e) => RegResult { id: t.id.clone(), status: "failed", msg: e },
    }
}

// ---------- cuota y modelos de agy ----------

static LAST_USAGE: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

/// ¿Toca preguntar ya a `agy usage` por esta cuenta? (como mucho una vez por minuto salvo a mano).
pub(crate) fn usage_due(id: &str, force: bool, now: Instant) -> bool {
    let mut g = LAST_USAGE.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    if !force && m.get(id).is_some_and(|t| now.duration_since(*t) < USAGE_EVERY) {
        return false;
    }
    m.insert(id.to_string(), now);
    true
}

/// Del JSON de `agy usage --json` a { signedIn, buckets: { "<id>": { f, reset } } } (lo mismo que cachea el servidor).
pub(crate) fn parse_usage(text: &str) -> Value {
    let start = text.find('{').unwrap_or(0);
    let mut de = serde_json::Deserializer::from_str(&text[start..]).into_iter::<Value>();
    let v = de.next().and_then(Result::ok).unwrap_or(Value::Null);
    let mut buckets = serde_json::Map::new();
    for g in v["command"]["data"]["groups"].as_array().into_iter().flatten() {
        for b in g["buckets"].as_array().into_iter().flatten() {
            if let Some(id) = b["id"].as_str() {
                buckets.insert(id.into(), serde_json::json!({ "f": b["remaining_fraction"], "reset": b["reset_time"] }));
            }
        }
    }
    let signed = !buckets.is_empty();
    let err = if signed { Value::Null } else { v["error"].clone() };
    serde_json::json!({ "signedIn": signed, "buckets": buckets, "error": err })
}

fn run_agy(exe: &Path, args: &[&str], env: &[(String, String)]) -> Option<(bool, String)> {
    let mut path = vec![exe.parent()?.to_path_buf()];
    path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    let mut e = env.to_vec();
    e.push(("PATH".into(), std::env::join_paths(path).ok()?.to_string_lossy().into_owned()));
    e.push(("NO_COLOR".into(), "1".into()));
    crate::providers::run_capture("agy", args, &e, AGY_TIMEOUT)
}

/// Pide la cuota y la guarda en la caché del servidor (`cuota.json`, clave `agy:<id>`), para que rote sin esperar.
fn usage_now(p: &Paths, exe: &Path, id: &str, dir: Option<&str>, home: &Path) -> Value {
    let r = run_agy(exe, &["usage", "--json"], &agy_env(dir, home));
    let v = match r {
        Some((_, text)) => parse_usage(&text),
        None => serde_json::json!({ "signedIn": false, "buckets": {}, "error": "agy usage: timed out" }),
    };
    if v["signedIn"].as_bool() == Some(true) {
        let f = p.data.join("cuota.json");
        let mut cache: Value = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| serde_json::json!({}));
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        cache[format!("agy:{id}")] = serde_json::json!({ "t": t, "buckets": v["buckets"] });
        let _ = write_atomic(&f, cache.to_string().as_bytes());
    }
    v
}

/// `agy models`: líneas «<id>\t<nombre>».
pub(crate) fn parse_models(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (id, name) = l.split_once('\t')?;
            let id = id.trim();
            (!id.is_empty() && !id.contains(' ')).then(|| (id.to_string(), name.trim().to_string()))
        })
        .collect()
}

// ---------- comandos de Tauri ----------

/// Carpeta de usuario en la que el addon busca y registra cuentas. `ORCHESTRA_SO_HOME` es solo para el e2e aislado:
/// cambiar USERPROFILE al proceso entero deja a WebView2 sin puerto de depuración (CDP).
fn home() -> Result<PathBuf, String> {
    std::env::var_os("ORCHESTRA_SO_HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE"))
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| "No user folder".into())
}

fn local_app_data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

fn read_config(p: &Paths) -> Value {
    std::fs::read_to_string(config_file(p)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| serde_json::from_str(TEMPLATE).unwrap_or(Value::Null))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub node: Option<String>,
    pub agy: Option<String>,
    pub codex: Option<String>,
    pub data_dir: String,
    pub has_key: bool,
    pub agents: Vec<AgentTarget>,
    pub google: Vec<LlmAccount>,
    pub codex_accounts: Vec<LlmAccount>,
}

fn status_in(base: &Path, home: &Path) -> Result<Status, String> {
    let p = paths(base);
    ensure_files(&p)?;
    let cfg = read_config(&p);
    let path = std::env::var_os("PATH");
    let env = Env::real(home);
    let codex = find_codex(path.as_deref(), local_app_data().as_deref());
    let opencode = crate::providers::on_path(path.as_deref(), &["opencode.exe", "opencode.cmd", "opencode.bat"]) || env.opencode_dir.is_dir();
    let agents = agent_targets(&env, &cfg, codex.is_some(), opencode);
    let mut google = agy_accounts(home);
    google.extend(manual_accounts(&cfg, "agy", &google.clone()));
    let mut cx = codex_accounts(home);
    if cx.first().is_none_or(|a| a.dir.is_some()) {
        cx.insert(0, LlmAccount { id: "default".into(), label: "Default".into(), dir: None, detected: false });
    }
    cx.extend(manual_accounts(&cfg, "codex", &cx.clone()));
    Ok(Status {
        node: find_node(path.as_deref()).map(|p| p.to_string_lossy().into_owned()),
        agy: find_agy(path.as_deref(), local_app_data().as_deref(), home).map(|p| p.to_string_lossy().into_owned()),
        codex: codex.map(|p| p.to_string_lossy().into_owned()),
        data_dir: p.data.to_string_lossy().into_owned(),
        has_key: crate::vault::exists(KEY_OPENROUTER),
        agents,
        google,
        codex_accounts: cx,
    })
}

#[tauri::command]
pub async fn so_status(app: tauri::AppHandle) -> Result<Status, String> {
    let base = crate::store::base_dir(&app)?;
    let home = home()?;
    tauri::async_runtime::spawn_blocking(move || status_in(&base, &home)).await.map_err(|e| e.to_string())?
}

/// Registra (on) o quita (off) `second-opinion` en esas cuentas de agente.
#[tauri::command]
pub async fn so_register(app: tauri::AppHandle, ids: Vec<String>, on: bool) -> Result<Vec<RegResult>, String> {
    let base = crate::store::base_dir(&app)?;
    let home = home()?;
    tauri::async_runtime::spawn_blocking(move || {
        let p = paths(&base);
        ensure_files(&p)?;
        let cfg = read_config(&p);
        let env = Env::real(&home);
        let path = std::env::var_os("PATH");
        let codex = find_codex(path.as_deref(), local_app_data().as_deref()).is_some();
        let opencode = crate::providers::on_path(path.as_deref(), &["opencode.exe", "opencode.cmd", "opencode.bat"]) || env.opencode_dir.is_dir();
        let targets = agent_targets(&env, &cfg, codex, opencode);
        let ctx = Ctx {
            env: &env,
            paths: &p,
            node: find_node(path.as_deref()).is_some(),
            key: crate::vault::get(KEY_OPENROUTER),
            agy_exe: find_agy(path.as_deref(), local_app_data().as_deref(), &home),
            backups: base.join("mcp-backups"),
            run: &write::run_cli,
        };
        Ok(register(&ctx, &targets, &ids, on))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn so_config_get(app: tauri::AppHandle) -> Result<String, String> {
    let p = paths(&crate::store::base_dir(&app)?);
    ensure_files(&p)?;
    std::fs::read_to_string(config_file(&p)).map_err(|e| e.to_string())
}

/// Guarda la config que edita la tarjeta (la valida la interfaz; aquí solo que sea JSON con `modelos`).
#[tauri::command]
pub fn so_config_set(app: tauri::AppHandle, text: String) -> Result<(), String> {
    let p = paths(&crate::store::base_dir(&app)?);
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("invalid JSON: {e}"))?;
    if !v["modelos"].is_object() || !v["proveedores"].is_object() {
        return Err("the config needs «modelos» and «proveedores»".into());
    }
    std::fs::create_dir_all(&p.data).map_err(|e| e.to_string())?;
    write_atomic(&config_file(&p), serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?.as_bytes())
}

/// Cuota de una cuenta de agy. `None` si se pidió hace menos de un minuto (y no es a mano).
#[tauri::command]
pub async fn so_agy_usage(app: tauri::AppHandle, id: String, dir: Option<String>, force: bool) -> Result<Option<Value>, String> {
    let base = crate::store::base_dir(&app)?;
    let home = home()?;
    if !usage_due(&id, force, Instant::now()) {
        return Ok(None);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let exe = find_agy(std::env::var_os("PATH").as_deref(), local_app_data().as_deref(), &home).ok_or("agy is not installed")?;
        Ok(Some(usage_now(&paths(&base), &exe, &id, dir.as_deref(), &home)))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn so_agy_models(dir: Option<String>) -> Result<Vec<(String, String)>, String> {
    let home = home()?;
    tauri::async_runtime::spawn_blocking(move || {
        let exe = find_agy(std::env::var_os("PATH").as_deref(), local_app_data().as_deref(), &home).ok_or("agy is not installed")?;
        match run_agy(&exe, &["models"], &agy_env(dir.as_deref(), &home)) {
            Some((true, text)) => Ok(parse_models(&text)),
            Some((false, text)) => Err(crate::mcp_manager::scrub_msg(text.trim().lines().last().unwrap_or("agy models failed"), &[])),
            None => Err("agy models: timed out".into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// ¿Vale esta carpeta como cuenta? kind = "agy" | "codex". Devuelve el id que tendría.
#[tauri::command]
pub fn so_check_dir(kind: String, dir: String) -> Result<String, String> {
    let d = Path::new(&dir);
    if !d.is_absolute() || !d.is_dir() {
        return Err("not an existing absolute folder".into());
    }
    let ok = if kind == "codex" { codex_dir_valid(d) } else { agy_dir_valid(d) };
    if !ok {
        return Err(if kind == "codex" { "no auth.json or config.toml inside (log in with Codex using CODEX_HOME=<folder>)".into() } else { "no .gemini\\antigravity-cli inside (log in with agy using USERPROFILE=<folder>)".into() });
    }
    Ok(account_id(d))
}

#[tauri::command]
pub fn so_reveal(app: tauri::AppHandle) -> Result<(), String> {
    let p = paths(&crate::store::base_dir(&app)?);
    ensure_files(&p)?;
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe").arg(&p.data).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(&p.data).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "second_opinion_tests.rs"]
mod tests;
