//! Cuentas de Codex, opencode y Antigravity (crear carpeta, detectar y saber si hay sesión).
//!
//! Qué se lee y qué no (ver docs/SECURITY.md): NUNCA se abre el fichero de credenciales de ningún proveedor ni el
//! llavero. El estado de sesión sale de los comandos del propio proveedor, ejecutados con el entorno de esa cuenta
//! (`codex login status`, `opencode auth list --format json`, `agy usage --json`); de su salida solo se conserva un veredicto
//! (`signedIn` / `notSignedIn` / `unknown`) y, como mucho, el método (ChatGPT / clave API) o un recuento. El texto de
//! la salida se descarta; no se registra ni se devuelve. De `agy usage --json` se guardan además, tras lista blanca, las
//! barras de cuota (grupo, ventana, fracción restante y hora de reinicio).
//!
//! Dónde se escribe: solo en carpetas NUEVAS de cuenta (`~/.codex-<x>`, `~/.opencode-<x>`, `~/.antigravity-<x>`), nunca en
//! `~/.codex`, `~/.config/opencode`, `~/.local/share/opencode`, `~/.gemini` ni `~/.claude*`.
//!
//! Antigravity (`agy`): una cuenta propia = `USERPROFILE=<carpeta>` + `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` en el proceso de
//! agy (la sesión va a `<carpeta>\.gemini\antigravity-cli\...` y no al llavero compartido). `HOME` se deja en la carpeta real
//! del usuario (git, bash y ssh de Git for Windows la siguen viendo). La «Default» no lleva ninguna variable (llavero).

use serde::Serialize;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

const CODEX_PREFIX: &str = ".codex-";
const OPENCODE_PREFIX: &str = ".opencode-";
const ANTIGRAVITY_PREFIX: &str = ".antigravity-";
/// Variable de agy que guarda la sesión en un fichero de SU USERPROFILE en vez del llavero de Windows.
pub(crate) const AGY_FILE_TOKEN_ENV: &str = "AGY_CLI_FORCE_FILE_TOKEN_STORAGE";
/// Línea que se escribe en el config.toml de una carpeta de Codex NUEVA: la sesión vive en esa carpeta
/// (fichero) y no en el llavero compartido de Windows.
const CODEX_CONFIG_LINE: &str = "cli_auth_credentials_store = \"file\"\n";
/// Tope de lo que se lee de la salida de un comando de estado.
const OUTPUT_CAP: u64 = 64 * 1024;

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(Into::into)
}

// ---------- detección ----------

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDetect {
    pub codex_installed: bool,
    /// `~/.codex` si existe (candidata a «Default Codex»).
    pub codex_dir: Option<String>,
    pub opencode_installed: bool,
    /// `~/.local/share/opencode` si existe.
    pub opencode_dir: Option<String>,
    pub antigravity_installed: bool,
    /// Ruta absoluta de `agy.exe` (PATH o `%LOCALAPPDATA%\agy\bin\agy.exe`): la usan el panel y el comando de estado.
    pub antigravity_exe: Option<String>,
    /// `~/.gemini` si existe `~/.gemini/antigravity-cli` (candidata a «Default Antigravity», la del llavero).
    pub antigravity_dir: Option<String>,
}

/// ¿Hay algún `<nombre>` (con alguna de las extensiones) en alguna carpeta de `path`?
pub(crate) fn on_path(path: Option<&OsStr>, names: &[&str]) -> bool {
    let Some(path) = path else { return false };
    std::env::split_paths(path).any(|d| names.iter().any(|n| d.join(n).is_file()))
}

/// `agy.exe`: primero el PATH, si no la instalación por usuario (`%LOCALAPPDATA%\agy\bin\agy.exe`).
pub(crate) fn agy_exe_in(path: Option<&OsStr>, local_app_data: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = path {
        if let Some(p) = std::env::split_paths(path).map(|d| d.join("agy.exe")).find(|p| p.is_file()) {
            return Some(p);
        }
    }
    local_app_data.map(|l| l.join("agy").join("bin").join("agy.exe")).filter(|p| p.is_file())
}

pub(crate) fn agy_exe() -> Option<PathBuf> {
    let lad = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    agy_exe_in(std::env::var_os("PATH").as_deref(), lad.as_deref())
}

pub(crate) fn detect_in(home: Option<&Path>, path: Option<&OsStr>, local_app_data: Option<&Path>) -> ProviderDetect {
    let dir = |rel: &str| {
        home.map(|h| h.join(rel))
            .filter(|p| p.is_dir())
            .map(|p| p.to_string_lossy().into_owned())
    };
    let agy = agy_exe_in(path, local_app_data);
    ProviderDetect {
        codex_installed: on_path(path, &["codex.exe", "codex.cmd", "codex.bat"]),
        codex_dir: dir(".codex"),
        opencode_installed: on_path(path, &["opencode.exe", "opencode.cmd", "opencode.bat"]),
        opencode_dir: dir(".local/share/opencode"),
        antigravity_installed: agy.is_some(),
        antigravity_exe: agy.map(|p| p.to_string_lossy().into_owned()),
        antigravity_dir: dir(".gemini/antigravity-cli").and(dir(".gemini")),
    }
}

#[tauri::command]
pub fn provider_detect() -> ProviderDetect {
    let lad = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    detect_in(home().as_deref(), std::env::var_os("PATH").as_deref(), lad.as_deref())
}

// ---------- carpetas de cuenta ----------

fn norm(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// Carpeta de cuenta aceptable: ruta absoluta sin `..`, hija directa de `home` y con el prefijo del proveedor
/// (`.codex-x` / `.opencode-x` / `.antigravity-x`, solo letras, cifras, `.`, `_` y `-`). La interfaz fabrica el nombre; aquí se vuelve a comprobar.
pub(crate) fn valid_account_dir(provider: &str, dir: &str, home: &Path) -> Result<PathBuf, String> {
    let prefix = match provider {
        "codex" => CODEX_PREFIX,
        "opencode" => OPENCODE_PREFIX,
        "antigravity" => ANTIGRAVITY_PREFIX,
        _ => return Err("Unknown provider".into()),
    };
    let p = PathBuf::from(dir);
    if !p.is_absolute() {
        return Err("The folder must be an absolute path".into());
    }
    if p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return Err("The folder path must not contain . or ..".into());
    }
    if p.parent().map(norm) != Some(norm(home)) {
        return Err("The folder must be directly inside your user folder".into());
    }
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let rest = name.strip_prefix(prefix).unwrap_or("");
    if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) {
        return Err(format!("The folder name must look like {prefix}name"));
    }
    Ok(p)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderPrepared {
    pub created: bool,
    pub wrote_config: bool,
}

/// Crea la carpeta de una cuenta nueva.
/// - codex: si la carpeta era nueva o estaba vacía y no tiene `config.toml`, lo crea con `cli_auth_credentials_store = "file"`.
///   Si ya tenía contenido no se toca nada.
/// - opencode: crea `data/` y `state/` (XDG_DATA_HOME / XDG_STATE_HOME de esa cuenta).
/// - antigravity: solo la carpeta (agy crea su `.gemini\` dentro al iniciar sesión). Nada de uniones ni enlaces dentro.
pub(crate) fn prepare_in(provider: &str, dir: &str, home: &Path) -> Result<ProviderPrepared, String> {
    let p = valid_account_dir(provider, dir, home)?;
    let existed = p.exists();
    let empty = !existed || std::fs::read_dir(&p).map(|mut d| d.next().is_none()).unwrap_or(false);
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
    let mut wrote_config = false;
    if provider == "codex" {
        let cfg = p.join("config.toml");
        if empty && !cfg.exists() {
            std::fs::write(&cfg, CODEX_CONFIG_LINE).map_err(|e| e.to_string())?;
            wrote_config = true;
        }
    } else if provider == "opencode" {
        for sub in ["data", "state"] {
            std::fs::create_dir_all(p.join(sub)).map_err(|e| e.to_string())?;
        }
    }
    Ok(ProviderPrepared { created: !existed, wrote_config })
}

#[tauri::command]
pub fn provider_prepare(provider: String, dir: String) -> Result<ProviderPrepared, String> {
    let home = home().ok_or("No user folder")?;
    prepare_in(&provider, &dir, &home)
}

// ---------- estado de sesión ----------

/// Veredicto de sesión. Nunca lleva texto de la salida del proveedor.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    /// "signedIn" | "notSignedIn" | "unknown"
    pub status: &'static str,
    /// Codex: "chatgpt" | "apikey" | "other"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<&'static str>,
    /// opencode: nº de integraciones con sesión.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    /// Antigravity: barras de cuota de `agy usage --json` (lista blanca; ver `parse_agy_usage`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buckets: Option<Vec<AgyBucket>>,
}

impl ProviderStatus {
    fn new(status: &'static str) -> Self {
        Self { status, method: None, count: None, buckets: None }
    }
}

/// Una barra de cuota de Antigravity. Solo estos campos salen del JSON de agy.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgyBucket {
    /// Nombre del grupo («Gemini Models», «Claude and GPT models»), saneado y con tope.
    pub group: String,
    /// "5h" | "weekly"
    pub window: &'static str,
    /// 0..=1
    pub remaining: f64,
    /// Reinicio en segundos Unix; 0 = sin ventana (agy da 1970-01-01 si no hay uso).
    pub resets_at: i64,
}

/// Como mucho tantas barras por cuenta (2 grupos × 5 h / semanal hoy).
const MAX_AGY_BUCKETS: usize = 8;

/// Segundos Unix de una fecha RFC 3339 en UTC o con desfase (`2026-12-13T02:05:42Z`, `...42.5+01:00`). `None` si no lo es.
pub(crate) fn rfc3339_secs(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || b.len() > 40 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let t = s.get(r)?;
        if t.bytes().all(|c| c.is_ascii_digit()) { t.parse().ok() } else { None }
    };
    let (y, mo, d, h, mi, se) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let mut i = 19;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
    }
    let off = match b.get(i)? {
        b'Z' | b'z' if i + 1 == b.len() => 0,
        c @ (b'+' | b'-') if i + 6 == b.len() && b[i + 3] == b':' => {
            let v = num(i + 1..i + 3)? * 3600 + num(i + 4..i + 6)? * 60;
            if *c == b'+' { v } else { -v }
        }
        _ => return None,
    };
    // Días desde 1970-01-01 (algoritmo de Howard Hinnant, calendario gregoriano proléptico).
    let (yy, mm) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + se - off)
}

/// Nombre de grupo apto para enseñar: solo letras/cifras ASCII, espacio y `-._+/&`, máx. 40 caracteres.
fn clean_group(s: &str) -> Option<String> {
    let t: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '.' | '_' | '+' | '/' | '&'))
        .take(40)
        .collect();
    let t = t.trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// `agy usage --json` (stdout + stderr juntos, como los da `run_capture`).
/// - Sin sesión agy escribe texto: `Error: Please sign in to view account usage…` -> `notSignedIn`.
/// - Con sesión: `{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":..,"buckets":[..]}]}}}` -> `signedIn`
///   con las barras (lista blanca: grupo, ventana 5h/weekly, remaining_fraction, reset_time). Otros campos se ignoran.
/// - Otro `status`, JSON sin esa forma o basura -> `unknown`. El código de salida no decide.
pub(crate) fn parse_agy_usage(text: &str) -> ProviderStatus {
    let low = text.to_lowercase();
    let signin = low.contains("please sign in");
    let json = match (text.find('{'), text.rfind('}')) {
        (Some(a), Some(b)) if b > a => serde_json::from_str::<serde_json::Value>(&text[a..=b]).ok(),
        _ => None,
    };
    let Some(v) = json.filter(|v| v.get("status").and_then(|s| s.as_str()) == Some("SUCCESS")) else {
        return ProviderStatus::new(if signin { "notSignedIn" } else { "unknown" });
    };
    let Some(groups) = v.pointer("/command/data/groups").and_then(|g| g.as_array()) else {
        return ProviderStatus::new("unknown");
    };
    let mut out = Vec::new();
    'g: for g in groups {
        let Some(group) = g.get("name").and_then(|n| n.as_str()).and_then(clean_group) else { continue };
        for b in g.get("buckets").and_then(|b| b.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
            let window = match b.get("window").and_then(|w| w.as_str()) {
                Some("5h") => "5h",
                Some("weekly") => "weekly",
                _ => continue,
            };
            let Some(rem) = b.get("remaining_fraction").and_then(|r| r.as_f64()).filter(|r| r.is_finite()) else { continue };
            let resets_at = b.get("reset_time").and_then(|r| r.as_str()).and_then(rfc3339_secs).unwrap_or(0).max(0);
            out.push(AgyBucket { group: group.clone(), window, remaining: rem.clamp(0.0, 1.0), resets_at });
            if out.len() >= MAX_AGY_BUCKETS {
                break 'g;
            }
        }
    }
    let mut s = ProviderStatus::new("signedIn");
    s.buckets = Some(out);
    s
}

/// `codex login status`: «Not logged in» (exit 1) o «Logged in using ChatGPT» / «... an API key ...» (exit 0).
pub(crate) fn parse_codex_status(exit_ok: bool, text: &str) -> ProviderStatus {
    let low = text.to_lowercase();
    if low.contains("not logged in") {
        return ProviderStatus::new("notSignedIn");
    }
    if exit_ok && low.trim_start().starts_with("logged in") {
        let mut s = ProviderStatus::new("signedIn");
        s.method = Some(if low.contains("chatgpt") {
            "chatgpt"
        } else if low.contains("api key") {
            "apikey"
        } else {
            "other"
        });
        return s;
    }
    ProviderStatus::new("unknown")
}

/// `opencode auth list --format json`: `[]` sin sesión; una lista con elementos = hay sesión (solo se cuenta).
/// Sin JSON, el aviso «No authenticated integrations» también vale como «sin sesión».
pub(crate) fn parse_opencode_list(exit_ok: bool, text: &str) -> ProviderStatus {
    if !exit_ok {
        return ProviderStatus::new("unknown");
    }
    let t = text.trim();
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(t) {
        if let Some(a) = v.as_array() {
            let mut s = ProviderStatus::new(if a.is_empty() { "notSignedIn" } else { "signedIn" });
            s.count = Some(a.len());
            return s;
        }
        return ProviderStatus::new("unknown");
    }
    if t.to_lowercase().contains("no authenticated integrations") {
        let mut s = ProviderStatus::new("notSignedIn");
        s.count = Some(0);
        return s;
    }
    ProviderStatus::new("unknown")
}

/// Ejecuta un comando (por `cmd /C`, para encontrar también los `.cmd` de npm) con tope de tiempo y de salida.
/// Devuelve (salió con éxito, stdout+stderr) o `None` si no arrancó o pasó el tiempo (el árbol del hijo se mata).
pub(crate) fn run_capture(
    program: &str,
    args: &[&str],
    env: &[(String, String)],
    timeout: Duration,
) -> Option<(bool, String)> {
    run_capture_env(program, args, env, &[], timeout)
}

/// Como `run_capture`, pero antes quita del entorno heredado las variables de `remove`.
pub(crate) fn run_capture_env(
    program: &str,
    args: &[&str],
    env: &[(String, String)],
    remove: &[String],
    timeout: Duration,
) -> Option<(bool, String)> {
    let mut cmd = Command::new("cmd");
    cmd.arg("/C").arg(program).args(args);
    run_command(cmd, env, remove, timeout)
}

/// Ejecuta un `.exe` directamente (sin `cmd /C`: la ruta absoluta de agy puede llevar espacios).
pub(crate) fn run_capture_exe(
    exe: &Path,
    args: &[&str],
    env: &[(String, String)],
    remove: &[String],
    timeout: Duration,
) -> Option<(bool, String)> {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    run_command(cmd, env, remove, timeout)
}

fn run_command(mut cmd: Command, env: &[(String, String)], remove: &[String], timeout: Duration) -> Option<(bool, String)> {
    for k in remove {
        cmd.env_remove(k);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().ok()?;
    let reader = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = (&mut r).take(OUTPUT_CAP).read_to_end(&mut buf);
                // El resto se descarta leyendo (si no, un hijo muy hablador se queda bloqueado con la tubería llena).
                let _ = std::io::copy(&mut r, &mut std::io::sink());
            }
            buf
        })
    };
    let out = reader(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = reader(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                kill_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let mut text = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&err.join().unwrap_or_default()));
    Some((status.success(), text))
}

/// Mata el árbol de un proceso que arrancamos nosotros (el `cmd` de `run_capture` y su hijo).
fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    let _ = pid;
}

/// Entorno y argumentos del comando de estado de una cuenta (el mismo entorno que usará su panel).
pub(crate) fn status_command(
    provider: &str,
    dir: &str,
    is_default: bool,
    home: &Path,
) -> Result<(&'static str, Vec<&'static str>, Vec<(String, String)>), String> {
    let mut env = Vec::new();
    match provider {
        "codex" => {
            if !is_default {
                let p = valid_account_dir("codex", dir, home)?;
                env.push(("CODEX_HOME".to_string(), p.to_string_lossy().into_owned()));
            }
            Ok(("codex", vec!["login", "status"], env))
        }
        "opencode" => {
            let mut args = vec!["auth", "list", "--format", "json"];
            if !is_default {
                let p = valid_account_dir("opencode", dir, home)?;
                env.push(("XDG_DATA_HOME".to_string(), p.join("data").to_string_lossy().into_owned()));
                env.push(("XDG_STATE_HOME".to_string(), p.join("state").to_string_lossy().into_owned()));
                // Servidor privado: sin esto, opencode v2 habla con el servicio compartido y no respeta la carpeta.
                args.push("--standalone");
            }
            Ok(("opencode", args, env))
        }
        _ => Err("Unknown provider".into()),
    }
}

/// Entorno de agy para una carpeta de cuenta (`None` = la «Default»: ninguna variable, sesión en el llavero).
/// `HOME` va siempre explícito a la carpeta real: agy (Go) solo mira USERPROFILE, y lo que lance (git, bash) sigue en casa.
pub(crate) fn agy_env(account_dir: Option<&Path>, home: &Path) -> Vec<(String, String)> {
    match account_dir {
        None => Vec::new(),
        Some(d) => vec![
            ("USERPROFILE".to_string(), d.to_string_lossy().into_owned()),
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            (AGY_FILE_TOKEN_ENV.to_string(), "1".to_string()),
        ],
    }
}

pub(crate) const AGY_USAGE_ARGS: [&str; 2] = ["usage", "--json"];
const AGY_TIMEOUT: Duration = Duration::from_secs(20);

/// `agy usage --json` con el entorno de una carpeta (o de la Default). No gasta cuota ni abre credenciales: es agy quien
/// lee su propia sesión. En la Default se quita del entorno heredado la variable de fichero (por si Orchestra la tuviera).
pub(crate) fn agy_status_with(exe: &Path, account_dir: Option<&Path>, home: &Path) -> ProviderStatus {
    let env = agy_env(account_dir, home);
    let remove = if account_dir.is_none() { vec![AGY_FILE_TOKEN_ENV.to_string()] } else { Vec::new() };
    match run_capture_exe(exe, &AGY_USAGE_ARGS, &env, &remove, AGY_TIMEOUT) {
        Some((_, text)) => parse_agy_usage(&text),
        None => ProviderStatus::new("unknown"),
    }
}

pub(crate) fn check_status(provider: &str, dir: &str, is_default: bool, home: &Path) -> Result<ProviderStatus, String> {
    if provider == "antigravity" {
        let acc = if is_default { None } else { Some(valid_account_dir("antigravity", dir, home)?) };
        let Some(exe) = agy_exe() else { return Ok(ProviderStatus::new("unknown")) };
        return Ok(agy_status_with(&exe, acc.as_deref(), home));
    }
    let (prog, args, env) = status_command(provider, dir, is_default, home)?;
    let timeout = Duration::from_secs(if provider == "opencode" { 20 } else { 10 });
    let Some((ok, text)) = run_capture(prog, &args, &env, timeout) else {
        return Ok(ProviderStatus::new("unknown"));
    };
    Ok(if provider == "codex" { parse_codex_status(ok, &text) } else { parse_opencode_list(ok, &text) })
}

#[tauri::command]
pub async fn provider_status(provider: String, dir: String, is_default: bool) -> Result<ProviderStatus, String> {
    let home = home().ok_or("No user folder")?;
    tauri::async_runtime::spawn_blocking(move || check_status(&provider, &dir, is_default, &home))
        .await
        .map_err(|e| e.to_string())?
}
