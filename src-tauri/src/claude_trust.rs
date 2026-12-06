//! Confianza de carpeta de Claude Code («Do you trust the files in this folder?»).
//!
//! Con el ajuste «No preguntar si confías en la carpeta» encendido, Orchestra marca
//! `projects[<carpeta>].hasTrustDialogAccepted = true` en el `.claude.json` de la cuenta del panel
//! justo antes de lanzarlo (probado con Claude Code 2.1.331, también en la carpeta personal:
//! ver docs/dev-notes/_estado_claude_arranque.md).
//!
//! El archivo lo reescriben a la vez varios Claude vivos, así que:
//! - se usa el mismo candado que Claude (proper-lockfile: carpeta `<archivo>.lock`, caduca a los ~10 s);
//! - el cambio es un EMPALME de texto: o «false» → «true», o se inserta la entrada; el resto del
//!   archivo queda byte a byte igual (orden de claves, formato);
//! - se escribe en un temporal y se renombra;
//! - si el archivo no existe, no se lee o no es JSON, no se escribe nada.

use serde_json::value::RawValue;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const FLAG: &str = "hasTrustDialogAccepted";
/// Cuánto se espera el candado de Claude antes de rendirse (el panel se lanza igual).
const LOCK_WAIT: Duration = Duration::from_millis(1500);
/// proper-lockfile da por muerto un candado sin tocar en 10 s; damos margen.
const LOCK_STALE: Duration = Duration::from_secs(15);

/// Clave de `projects` tal como la calcula Claude a partir de su carpeta de trabajo: `\\` → `/`,
/// sin barra final (salvo la raíz `C:/`), `.` y `..` resueltos y SIN tocar mayúsculas (Claude compara
/// el texto exacto: `c:/users/x` no vale por `C:/Users/x`). None si no es una ruta absoluta.
pub fn trust_key(cwd: &str) -> Option<String> {
    let s = cwd.trim().replace('\\', "/");
    let s = s.strip_prefix("//?/").map(str::to_string).unwrap_or(s);
    let (prefix, rest) = if s.len() >= 2 && s.as_bytes()[1] == b':' && s.as_bytes()[0].is_ascii_alphabetic() {
        (s[..2].to_string(), &s[2..])
    } else if let Some(r) = s.strip_prefix("//") {
        // UNC: //servidor/recurso/...
        let mut it = r.splitn(3, '/');
        let (host, share) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        if host.is_empty() || share.is_empty() {
            return None;
        }
        let tail = it.next().unwrap_or("");
        return Some(join(&format!("//{host}/{share}"), tail));
    } else {
        return None;
    };
    if !rest.starts_with('/') && !rest.is_empty() {
        return None; // «C:carpeta» es relativa a la carpeta actual de esa unidad
    }
    Some(join(&prefix, rest))
}

fn join(prefix: &str, rest: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in rest.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        format!("{prefix}/")
    } else {
        format!("{prefix}/{}", parts.join("/"))
    }
}

/// Posición de `sub` (un trozo de `base`) dentro de `base`.
fn off(base: &str, sub: &str) -> usize {
    sub.as_ptr() as usize - base.as_ptr() as usize
}

type Obj<'a> = HashMap<String, &'a RawValue>;

fn object(raw: &str) -> Result<Obj<'_>, String> {
    serde_json::from_str::<Obj>(raw).map_err(|e| format!("no es un objeto JSON: {e}"))
}

/// Inserta `"key": value` en el objeto `obj` (trozo de `text`) con sangría de `depth` niveles de 2 espacios.
fn insert_prop(text: &str, obj: &str, children: &Obj, depth: usize, key: &str, value: &str) -> String {
    let ind = "  ".repeat(depth);
    let k = serde_json::to_string(key).unwrap_or_default();
    let start = off(text, obj);
    if children.is_empty() {
        let close = "  ".repeat(depth.saturating_sub(1));
        return format!("{}{{\n{ind}{k}: {value}\n{close}}}{}", &text[..start], &text[start + obj.len()..]);
    }
    let end = children.values().map(|v| off(text, v.get()) + v.get().len()).max().unwrap_or(start + 1);
    format!("{},\n{ind}{k}: {value}{}", &text[..end], &text[end..])
}

/// Valor nuevo de una entrada de `projects` a `depth` niveles.
fn entry_value(depth: usize) -> String {
    format!("{{\n{}\"{FLAG}\": true\n{}}}", "  ".repeat(depth + 1), "  ".repeat(depth))
}

/// Texto con `projects[key].hasTrustDialogAccepted = true`. `Ok(None)` = ya lo estaba (no hay que escribir).
pub fn set_trusted(text: &str, key: &str) -> Result<Option<String>, String> {
    let top = object(text)?;
    let out = match top.get("projects") {
        None => {
            let projects = format!("{{\n    {}: {}\n  }}", serde_json::to_string(key).unwrap_or_default(), entry_value(2));
            insert_prop(text, text.trim(), &top, 1, "projects", &projects)
        }
        Some(praw) => {
            let projects = object(praw.get())?;
            match projects.get(key) {
                None => insert_prop(text, praw.get(), &projects, 2, key, &entry_value(2)),
                Some(eraw) => {
                    let entry = object(eraw.get())?;
                    match entry.get(FLAG) {
                        Some(v) if v.get() == "true" => return Ok(None),
                        Some(v) => {
                            let at = off(text, v.get());
                            format!("{}true{}", &text[..at], &text[at + v.get().len()..])
                        }
                        None => insert_prop(text, eraw.get(), &entry, 3, FLAG, "true"),
                    }
                }
            }
        }
    };
    // Red de seguridad: lo que se va a escribir tiene que seguir siendo JSON y decir lo que queremos.
    let v: serde_json::Value = serde_json::from_str(&out).map_err(|e| format!("empalme inválido: {e}"))?;
    if v["projects"][key][FLAG] != serde_json::Value::Bool(true) {
        return Err("empalme sin efecto".into());
    }
    Ok(Some(out))
}

/// Candado de Claude (proper-lockfile): existir la carpeta `<archivo>.lock` = alguien escribe.
struct Lock(PathBuf);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn lock(path: &Path, wait: Duration) -> Result<Lock, String> {
    let dir = PathBuf::from(format!("{}.lock", path.display()));
    let until = Instant::now() + wait;
    loop {
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(Lock(dir)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let old = std::fs::metadata(&dir)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .is_some_and(|age| age > LOCK_STALE);
                // Abandonado: se quita, lo mismo que hace proper-lockfile. Si no se puede quitar (no es una carpeta vacía, sin
                // permiso…), se espera como con uno vivo: nunca un bucle sin pausa ni sin plazo.
                if old && std::fs::remove_dir(&dir).is_ok() {
                    continue;
                }
            }
            Err(e) => return Err(format!("candado: {e}")),
        }
        if Instant::now() >= until {
            return Err("el .claude.json está bloqueado por otro Claude".into());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Already,
    Written,
}

/// Marca la carpeta `key` como de confianza en el `.claude.json` `path`.
pub fn trust_in_file(path: &Path, key: &str, wait: Duration) -> Result<Outcome, String> {
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("no se pudo leer {}: {e}", p.display()));
    // Lo normal es que ya esté: se mira sin candado.
    if set_trusted(&read(path)?, key)?.is_none() {
        return Ok(Outcome::Already);
    }
    let _guard = lock(path, wait)?;
    let text = read(path)?; // releído con el candado puesto
    let Some(next) = set_trusted(&text, key)? else { return Ok(Outcome::Already) };
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(".claude.json");
    let tmp = path.with_file_name(format!("{name}.orchestra.{}.tmp", std::process::id()));
    std::fs::write(&tmp, next).map_err(|e| format!("no se pudo escribir: {e}"))?;
    let mut last = String::new();
    for _ in 0..6 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(Outcome::Written),
            Err(e) => last = e.to_string(), // otro proceso lo tiene abierto un instante
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let _ = std::fs::remove_file(&tmp);
    Err(format!("no se pudo reemplazar el archivo: {last}"))
}

/// `.claude.json` de una cuenta: `<CLAUDE_CONFIG_DIR>\.claude.json`, o `~\.claude.json` para la de siempre.
pub fn config_json(config_dir: Option<&str>) -> Option<PathBuf> {
    let from_env = std::env::var("CLAUDE_CONFIG_DIR").ok();
    match config_dir.filter(|d| !d.trim().is_empty()).map(str::to_string).or(from_env.filter(|d| !d.trim().is_empty())) {
        Some(d) => Some(PathBuf::from(d).join(".claude.json")),
        None => std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".claude.json")),
    }
}

/// Antes de lanzar un Claude: marca su carpeta como de confianza en el `.claude.json` de su cuenta.
/// `cwd` vacío = la carpeta en la que se lanzaría el PTY (la de Orchestra). Devuelve "already" o "written".
#[tauri::command]
pub async fn claude_trust_folder(config_dir: Option<String>, cwd: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = match cwd.filter(|c| !c.trim().is_empty()) {
            Some(c) => c,
            None => std::env::current_dir().map_err(|e| e.to_string())?.to_string_lossy().into_owned(),
        };
        let key = trust_key(&dir).ok_or_else(|| format!("carpeta no absoluta: {dir}"))?;
        let path = config_json(config_dir.as_deref()).ok_or("sin carpeta de la cuenta")?;
        match trust_in_file(&path, &key, LOCK_WAIT)? {
            Outcome::Already => Ok("already".to_string()),
            Outcome::Written => Ok("written".to_string()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("orch-trust-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    // Como lo escribe Claude: JSON.stringify(c, null, 2), sin salto final.
    const CLAUDE: &str = "{\n  \"numStartups\": 3,\n  \"projects\": {\n    \"C:/Users/Jonirulah\": {\n      \"allowedTools\": [],\n      \"hasTrustDialogAccepted\": false,\n      \"lastCost\": 0\n    },\n    \"E:/Orchestra\": {\n      \"hasTrustDialogAccepted\": true\n    }\n  },\n  \"zLast\": \"ñ\"\n}";

    #[test]
    fn keys_like_claude() {
        assert_eq!(trust_key(r"C:\Users\Jonirulah").as_deref(), Some("C:/Users/Jonirulah"));
        assert_eq!(trust_key(r"C:\Users\Jonirulah\").as_deref(), Some("C:/Users/Jonirulah"));
        assert_eq!(trust_key(r"c:\users\x\.\y\..\z").as_deref(), Some("c:/users/x/z")); // mayúsculas intactas
        assert_eq!(trust_key(r"C:\").as_deref(), Some("C:/"));
        assert_eq!(trust_key("E:/Orchestra-wt//a/").as_deref(), Some("E:/Orchestra-wt/a"));
        assert_eq!(trust_key(r"\\srv\share\dir\").as_deref(), Some("//srv/share/dir"));
        assert_eq!(trust_key(r"\\?\C:\x").as_deref(), Some("C:/x"));
        assert_eq!(trust_key("relativa\\x"), None);
        assert_eq!(trust_key("C:relativa"), None);
        assert_eq!(trust_key(""), None);
    }

    #[test]
    fn flips_false_and_leaves_the_rest_byte_for_byte() {
        let out = set_trusted(CLAUDE, "C:/Users/Jonirulah").unwrap().unwrap();
        assert_eq!(out, CLAUDE.replacen("\"hasTrustDialogAccepted\": false", "\"hasTrustDialogAccepted\": true", 1));
        assert_eq!(set_trusted(&out, "C:/Users/Jonirulah").unwrap(), None);
        assert_eq!(set_trusted(CLAUDE, "E:/Orchestra").unwrap(), None);
    }

    #[test]
    fn adds_a_missing_entry_at_the_end_of_projects() {
        let out = set_trusted(CLAUDE, "E:/nueva carpeta \"x\"").unwrap().unwrap();
        let want = CLAUDE.replacen(
            "\"hasTrustDialogAccepted\": true\n    }\n  },",
            "\"hasTrustDialogAccepted\": true\n    },\n    \"E:/nueva carpeta \\\"x\\\"\": {\n      \"hasTrustDialogAccepted\": true\n    }\n  },",
            1,
        );
        assert_eq!(out, want);
        // Las demás claves, en su orden.
        let i = |k: &str| out.find(k).unwrap();
        assert!(i("numStartups") < i("projects") && i("projects") < i("zLast"));
    }

    #[test]
    fn adds_the_flag_to_an_entry_without_it_and_projects_when_missing() {
        let t = "{\n  \"projects\": {\n    \"C:/a\": {\n      \"lastCost\": 0\n    }\n  }\n}";
        let out = set_trusted(t, "C:/a").unwrap().unwrap();
        assert_eq!(out, "{\n  \"projects\": {\n    \"C:/a\": {\n      \"lastCost\": 0,\n      \"hasTrustDialogAccepted\": true\n    }\n  }\n}");
        let out = set_trusted("{\n  \"a\": 1\n}", "C:/b").unwrap().unwrap();
        assert_eq!(out, "{\n  \"a\": 1,\n  \"projects\": {\n    \"C:/b\": {\n      \"hasTrustDialogAccepted\": true\n    }\n  }\n}");
        let out = set_trusted("{}", "C:/b").unwrap().unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["projects"]["C:/b"][FLAG], true);
        let out = set_trusted("{\"projects\":{}}", "C:/b").unwrap().unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap()["projects"]["C:/b"][FLAG], true);
    }

    #[test]
    fn refuses_garbage() {
        assert!(set_trusted("", "C:/a").is_err());
        assert!(set_trusted("{\"projects\": [] }", "C:/a").is_err());
        assert!(set_trusted("{\"projects\": {\"C:/a\": 3}}", "C:/a").is_err());
        assert!(set_trusted("[1]", "C:/a").is_err());
        assert!(set_trusted("{\"a\": 1", "C:/a").is_err());
    }

    #[test]
    fn writes_atomically_and_respects_claudes_lock() {
        let d = tmpdir("file");
        let p = d.join(".claude.json");
        std::fs::write(&p, CLAUDE).unwrap();
        // Candado vivo de otro Claude: no se escribe.
        let lockdir = d.join(".claude.json.lock");
        std::fs::create_dir(&lockdir).unwrap();
        assert!(trust_in_file(&p, "C:/Users/Jonirulah", Duration::from_millis(150)).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), CLAUDE);
        std::fs::remove_dir(&lockdir).unwrap();
        assert_eq!(trust_in_file(&p, "C:/Users/Jonirulah", Duration::from_millis(150)), Ok(Outcome::Written));
        assert!(!lockdir.exists(), "el candado se suelta");
        assert_eq!(trust_in_file(&p, "C:/Users/Jonirulah", Duration::from_millis(150)), Ok(Outcome::Already));
        let left: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left.len(), 1, "ni temporales ni candado: {left:?}");
        // Archivo que no existe o no es JSON: no se toca.
        assert!(trust_in_file(&d.join("no.json"), "C:/a", Duration::from_millis(50)).is_err());
        std::fs::write(&p, "{roto").unwrap();
        assert!(trust_in_file(&p, "C:/a", Duration::from_millis(50)).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{roto");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_lock_that_cannot_be_removed_gives_up_in_time() {
        let d = tmpdir("stuck");
        let p = d.join(".claude.json");
        std::fs::write(&p, CLAUDE).unwrap();
        // «.claude.json.lock» viejo pero que remove_dir no puede quitar (es un archivo): antes daba vueltas sin fin.
        let lockfile = d.join(".claude.json.lock");
        let f = std::fs::File::create(&lockfile).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(60)).unwrap();
        drop(f);
        let t0 = Instant::now();
        assert!(trust_in_file(&p, "C:/Users/Jonirulah", Duration::from_millis(200)).is_err());
        assert!(t0.elapsed() < Duration::from_secs(3), "tardó {:?}", t0.elapsed());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), CLAUDE);
        // Uno viejo de verdad (carpeta vacía de un Claude que murió) sí se quita y se escribe.
        std::fs::remove_file(&lockfile).unwrap();
        std::fs::create_dir(&lockfile).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000; // para abrir una carpeta
            let dirf = std::fs::OpenOptions::new().write(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(&lockfile).unwrap();
            dirf.set_modified(SystemTime::now() - Duration::from_secs(60)).unwrap();
            drop(dirf);
            assert_eq!(trust_in_file(&p, "C:/Users/Jonirulah", Duration::from_millis(200)), Ok(Outcome::Written));
            assert!(!lockfile.exists());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn config_path_per_account() {
        assert_eq!(config_json(Some(r"C:\Users\x\.claude-a")).unwrap(), PathBuf::from(r"C:\Users\x\.claude-a").join(".claude.json"));
    }
}
