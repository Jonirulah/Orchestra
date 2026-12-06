use super::*;
use std::time::Instant;

/// Carpeta temporal propia de cada prueba (se borra al final con `cleanup`).
fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("orch-prov-unit-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cleanup(d: &Path) {
    let _ = std::fs::remove_dir_all(d);
}

// ---------- parsers ----------

#[test]
fn codex_status_parsing() {
    let s = parse_codex_status(true, "Logged in using ChatGPT\n");
    assert_eq!((s.status, s.method), ("signedIn", Some("chatgpt")));
    let s = parse_codex_status(true, "Logged in using an API key - sk-***abcde");
    assert_eq!((s.status, s.method), ("signedIn", Some("apikey")));
    let s = parse_codex_status(true, "Logged in somehow");
    assert_eq!((s.status, s.method), ("signedIn", Some("other")));
    assert_eq!(parse_codex_status(false, "Not logged in\n").status, "notSignedIn");
    // Un error de configuración no es «sin sesión»: es «no sé».
    assert_eq!(parse_codex_status(false, "Error loading configuration: ...").status, "unknown");
    // Exit 0 con texto desconocido tampoco se da por válido.
    assert_eq!(parse_codex_status(true, "something else").status, "unknown");
    assert_eq!(parse_codex_status(true, "").status, "unknown");
}

#[test]
fn opencode_list_parsing() {
    let s = parse_opencode_list(true, "[]\n");
    assert_eq!((s.status, s.count), ("notSignedIn", Some(0)));
    let s = parse_opencode_list(true, "\n[{\"id\":\"a\"},{\"id\":\"b\"}]\n");
    assert_eq!((s.status, s.count), ("signedIn", Some(2)));
    assert_eq!(parse_opencode_list(true, "No authenticated integrations\n").status, "notSignedIn");
    assert_eq!(parse_opencode_list(false, "[{\"id\":1}]").status, "unknown", "exit != 0 = unknown");
    assert_eq!(parse_opencode_list(true, "{\"a\":1}").status, "unknown", "no es una lista");
    assert_eq!(parse_opencode_list(true, "garbage").status, "unknown");
}

#[test]
fn the_verdict_never_carries_text() {
    // Aunque la salida traiga algo que parezca una clave, el veredicto serializado solo tiene estos campos.
    let secret = "sk-proj-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let s = parse_codex_status(true, &format!("Logged in using an API key - {secret}"));
    let j = serde_json::to_string(&s).unwrap();
    assert!(!j.contains("sk-"), "{j}");
    assert_eq!(j, "{\"status\":\"signedIn\",\"method\":\"apikey\"}");
    let s = parse_opencode_list(true, &format!("[{{\"key\":\"{secret}\"}}]"));
    let j = serde_json::to_string(&s).unwrap();
    assert!(!j.contains("sk-"), "{j}");
    assert_eq!(j, "{\"status\":\"signedIn\",\"count\":1}");
}

// ---------- carpetas ----------

#[test]
fn account_dir_validation() {
    let home = tmp("home-v");
    let ok = |prov: &str, name: &str| valid_account_dir(prov, home.join(name).to_str().unwrap(), &home);
    assert!(ok("codex", ".codex-work").is_ok());
    assert!(ok("opencode", ".opencode-work.2_b").is_ok());
    // Prefijo equivocado, el de siempre, vacío, o de otro proveedor.
    assert!(ok("codex", ".codex").is_err());
    assert!(ok("codex", ".codex-").is_err());
    assert!(ok("codex", ".opencode-work").is_err());
    assert!(ok("opencode", ".codex-work").is_err());
    assert!(ok("codex", ".claude-work").is_err());
    assert!(ok("codex", ".codex-a b").is_err());
    assert!(ok("codex", ".codex-a&b").is_err());
    assert!(ok("claude", ".claude-x").is_err(), "proveedor no soportado aquí");
    // Fuera de la carpeta de usuario, relativa, con `..`.
    let other = tmp("other-v");
    assert!(valid_account_dir("codex", other.join(".codex-x").to_str().unwrap(), &home).is_err());
    assert!(valid_account_dir("codex", ".codex-x", &home).is_err());
    let tricky = format!("{}\\sub\\..\\.codex-x", home.display());
    assert!(valid_account_dir("codex", &tricky, &home).is_err());
    let nested = home.join("sub").join(".codex-x");
    assert!(valid_account_dir("codex", nested.to_str().unwrap(), &home).is_err());
    cleanup(&home);
    cleanup(&other);
}

#[test]
fn codex_prepare_writes_config_only_into_a_new_or_empty_folder() {
    let home = tmp("home-c");
    let new = home.join(".codex-new");
    let r = prepare_in("codex", new.to_str().unwrap(), &home).unwrap();
    assert_eq!(r, ProviderPrepared { created: true, wrote_config: true });
    assert_eq!(std::fs::read_to_string(new.join("config.toml")).unwrap(), "cli_auth_credentials_store = \"file\"\n");

    // Vacía y ya existente: también se escribe.
    let empty = home.join(".codex-empty");
    std::fs::create_dir_all(&empty).unwrap();
    let r = prepare_in("codex", empty.to_str().unwrap(), &home).unwrap();
    assert_eq!(r, ProviderPrepared { created: false, wrote_config: true });

    // Con contenido: no se toca NADA (ni se crea config.toml).
    let used = home.join(".codex-used");
    std::fs::create_dir_all(&used).unwrap();
    std::fs::write(used.join("history.jsonl"), "x").unwrap();
    let r = prepare_in("codex", used.to_str().unwrap(), &home).unwrap();
    assert_eq!(r, ProviderPrepared { created: false, wrote_config: false });
    assert!(!used.join("config.toml").exists());

    // Con config.toml propio: se respeta.
    let own = home.join(".codex-own");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("config.toml"), "model = \"x\"\n").unwrap();
    prepare_in("codex", own.to_str().unwrap(), &home).unwrap();
    assert_eq!(std::fs::read_to_string(own.join("config.toml")).unwrap(), "model = \"x\"\n");

    // Rechaza carpetas que no son de cuenta y no crea nada fuera.
    assert!(prepare_in("codex", home.join(".codex").to_str().unwrap(), &home).is_err());
    assert!(!home.join(".codex").exists());
    cleanup(&home);
}

#[test]
fn opencode_prepare_makes_data_and_state() {
    let home = tmp("home-o");
    let d = home.join(".opencode-work");
    let r = prepare_in("opencode", d.to_str().unwrap(), &home).unwrap();
    assert_eq!(r, ProviderPrepared { created: true, wrote_config: false });
    assert!(d.join("data").is_dir() && d.join("state").is_dir());
    assert!(!d.join("config.toml").exists());
    cleanup(&home);
}

// ---------- detección ----------

#[test]
fn detection_uses_only_existence() {
    let home = tmp("home-d");
    let bin = tmp("bin-d");
    let path = std::env::join_paths([bin.as_path()]).unwrap();
    let d = detect_in(Some(&home), Some(&path), None);
    assert!(!d.codex_installed && !d.opencode_installed && d.codex_dir.is_none() && d.opencode_dir.is_none());
    std::fs::write(bin.join("codex.exe"), "").unwrap();
    std::fs::write(bin.join("opencode.cmd"), "").unwrap();
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    std::fs::create_dir_all(home.join(".local").join("share").join("opencode")).unwrap();
    let d = detect_in(Some(&home), Some(&path), None);
    assert!(d.codex_installed && d.opencode_installed);
    assert!(d.codex_dir.is_some() && d.opencode_dir.is_some());
    assert!(!detect_in(Some(&home), None, None).codex_installed);
    cleanup(&home);
    cleanup(&bin);
}

// ---------- entorno por proveedor y ejecución ----------

#[test]
fn status_command_env_per_provider() {
    let home = tmp("home-e");
    let c = home.join(".codex-a");
    let (p, a, env) = status_command("codex", c.to_str().unwrap(), false, &home).unwrap();
    assert_eq!((p, a), ("codex", vec!["login", "status"]));
    assert_eq!(env, vec![("CODEX_HOME".to_string(), c.to_string_lossy().into_owned())]);
    // La Default no lleva variable ni valida la ruta.
    let (_, _, env) = status_command("codex", "", true, &home).unwrap();
    assert!(env.is_empty());

    let o = home.join(".opencode-a");
    let (p, a, env) = status_command("opencode", o.to_str().unwrap(), false, &home).unwrap();
    assert_eq!(p, "opencode");
    assert!(a.contains(&"--standalone") && a.contains(&"json"), "{a:?}");
    let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["XDG_DATA_HOME", "XDG_STATE_HOME"]);
    assert!(env[0].1.ends_with("data") && env[1].1.ends_with("state"));
    let (_, a, env) = status_command("opencode", "", true, &home).unwrap();
    assert!(env.is_empty() && !a.contains(&"--standalone"), "la Default usa el servicio de siempre");
    assert!(status_command("opencode", "C:\\Windows", false, &home).is_err());
    cleanup(&home);
}

#[test]
fn run_capture_passes_env_and_enforces_the_timeout() {
    let (ok, text) = run_capture("echo", &["%ORCH_PROV_T%"], &[("ORCH_PROV_T".into(), "hello-env".into())], Duration::from_secs(10)).unwrap();
    assert!(ok && text.contains("hello-env"), "{text:?}");

    let t0 = Instant::now();
    let r = run_capture("ping", &["-n", "20", "127.0.0.1"], &[], Duration::from_millis(400));
    assert!(r.is_none(), "debe vencer el tiempo");
    assert!(t0.elapsed() < Duration::from_secs(5), "tardó {:?}", t0.elapsed());
}

#[test]
fn run_capture_caps_the_output() {
    let d = tmp("cap");
    let f = d.join("big.txt");
    std::fs::write(&f, "a".repeat(300 * 1024)).unwrap();
    let (_, text) = run_capture("type", &[f.to_str().unwrap()], &[], Duration::from_secs(10)).unwrap();
    assert!(text.len() <= (OUTPUT_CAP as usize) + 8, "len {}", text.len()); // stderr vacío
    assert!(text.len() > 1000);
    cleanup(&d);
}

/// Un `codex.cmd` y un `opencode.cmd` falsos en el PATH del hijo, para recorrer `check_status` entero:
/// solo dicen «con sesión» si ven el entorno que esa cuenta debe llevar.
#[test]
fn check_status_end_to_end_with_fake_binaries() {
    let home = tmp("home-f");
    let bin = tmp("bin-f");
    std::fs::write(
        bin.join("codex.cmd"),
        "@echo off\r\nif \"%CODEX_HOME%\"==\"%ORCH_EXPECT_HOME%\" goto yes\r\necho Not logged in\r\nexit /b 1\r\n:yes\r\necho Logged in using ChatGPT\r\nexit /b 0\r\n",
    )
    .unwrap();
    std::fs::write(
        bin.join("opencode.cmd"),
        "@echo off\r\necho %* | findstr /C:\"--standalone\" >nul\r\nif errorlevel 1 goto plain\r\necho [{\"id\":\"a\"}]\r\nexit /b 0\r\n:plain\r\necho []\r\nexit /b 0\r\n",
    )
    .unwrap();

    let acc = home.join(".codex-w");
    let (prog, args, mut env) = status_command("codex", acc.to_str().unwrap(), false, &home).unwrap();
    let path = format!("{};{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    env.push(("PATH".into(), path.clone()));
    env.push(("ORCH_EXPECT_HOME".into(), acc.to_string_lossy().into_owned()));
    let (ok, text) = run_capture(prog, &args, &env, Duration::from_secs(10)).unwrap();
    assert_eq!(parse_codex_status(ok, &text).status, "signedIn", "{text:?}");
    // Otra carpeta = otra sesión: el mismo binario falso contesta «no».
    env.retain(|(k, _)| k != "CODEX_HOME");
    env.push(("CODEX_HOME".into(), home.join(".codex-other").to_string_lossy().into_owned()));
    let (ok, text) = run_capture(prog, &args, &env, Duration::from_secs(10)).unwrap();
    assert_eq!(parse_codex_status(ok, &text).status, "notSignedIn", "{text:?}");

    let oc = home.join(".opencode-w");
    let (prog, args, mut env) = status_command("opencode", oc.to_str().unwrap(), false, &home).unwrap();
    env.push(("PATH".into(), path.clone()));
    let (ok, text) = run_capture(prog, &args, &env, Duration::from_secs(10)).unwrap();
    let s = parse_opencode_list(ok, &text);
    assert_eq!((s.status, s.count), ("signedIn", Some(1)), "{text:?}");
    // Sin --standalone (cuenta Default) el falso contesta lista vacía: demuestra que el flag viaja.
    let (prog, args, mut env) = status_command("opencode", "", true, &home).unwrap();
    env.push(("PATH".into(), path));
    let (ok, text) = run_capture(prog, &args, &env, Duration::from_secs(10)).unwrap();
    assert_eq!(parse_opencode_list(ok, &text).status, "notSignedIn", "{text:?}");
    cleanup(&home);
    cleanup(&bin);
}

// ---------- el módulo no lee secretos ----------

#[test]
fn the_module_never_touches_credential_files() {
    // Todo el fichero salvo la declaración `mod tests;` (las pruebas viven en otro fichero).
    let src = include_str!("../providers.rs");
    let prod = src.replace("#[cfg(test)]
mod tests;", "").replace("#[cfg(test)]
mod tests;", "");
    assert!(prod.len() > 5000, "the scan must cover the whole production code");
    for bad in ["auth.json", "oauth-token", "read_to_string", "File::open", "println!", "eprintln!", "dbg!", "keyring"] {
        assert!(!prod.contains(bad), "providers.rs no debe contener `{bad}`");
    }
    // Nada de escribir en carpetas reales de los proveedores: las únicas rutas escritas salen de `valid_account_dir`.
    for bad in ["\".config\"", "\".claude\"", "\".local\"/", "XDG_CONFIG_HOME", "OPENCODE_CONFIG_DIR"] {
        assert!(!prod.contains(bad), "providers.rs no debe tocar `{bad}`");
    }
}

// ---------- Antigravity (agy) ----------

/// JSON real de `agy usage --json` (forma medida con agy 1.5.25; cifras de ejemplo).
const AGY_4: &str = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[
 {"name":"Gemini Models","buckets":[
  {"id":"gemini-weekly","window":"weekly","remaining_fraction":0.75,"reset_time":"2026-12-13T02:05:42Z"},
  {"id":"gemini-5h","window":"5h","remaining_fraction":0,"reset_time":"2026-12-06T18:00:00Z"}]},
 {"name":"Claude and GPT models","buckets":[
  {"id":"cg-weekly","window":"weekly","remaining_fraction":1,"reset_time":"1970-01-01T00:00:00Z"},
  {"id":"cg-5h","window":"5h","remaining_fraction":0.4,"reset_time":"2026-12-06T20:30:00.123+01:00","token":"SECRET-XYZ"}]}]}}}"#;

#[test]
fn agy_usage_with_four_buckets() {
    let s = parse_agy_usage(&format!("{AGY_4}\n\n"));
    assert_eq!(s.status, "signedIn");
    let b = s.buckets.unwrap();
    assert_eq!(b.len(), 4);
    assert_eq!((b[0].group.as_str(), b[0].window, b[0].remaining), ("Gemini Models", "weekly", 0.75));
    assert_eq!(b[0].resets_at, 1_797_127_542); // 2026-12-13T02:05:42Z
    assert_eq!((b[1].window, b[1].remaining), ("5h", 0.0));
    assert_eq!((b[2].group.as_str(), b[2].resets_at), ("Claude and GPT models", 0), "1970 = sin ventana");
    assert_eq!(b[3].resets_at, rfc3339_secs("2026-12-06T19:30:00Z").unwrap(), "el desfase +01:00 se aplica");
    let json = serde_json::to_string(&b).unwrap();
    assert!(!json.contains("SECRET") && !json.contains("gemini-5h"), "solo campos de la lista blanca: {json}");
}

#[test]
fn agy_usage_with_one_bucket_and_odd_values() {
    let one = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.5,"reset_time":"2026-12-13T02:05:42Z"}]}]}}}"#;
    let s = parse_agy_usage(one);
    assert_eq!((s.status, s.buckets.as_ref().map(Vec::len)), ("signedIn", Some(1)));
    // Ventanas desconocidas, fracción fuera de rango o ausente: se descarta / se recorta.
    let odd = r#"{"status":"SUCCESS","command":{"data":{"groups":[{"name":"G<script>","buckets":[
      {"window":"monthly","remaining_fraction":0.5},{"window":"5h","remaining_fraction":7},{"window":"weekly"},
      {"window":"weekly","remaining_fraction":-1,"reset_time":"mañana"}]}]}}}"#;
    let b = parse_agy_usage(odd).buckets.unwrap();
    assert_eq!(b.len(), 2);
    assert_eq!((b[0].group.as_str(), b[0].remaining, b[1].remaining, b[1].resets_at), ("Gscript", 1.0, 0.0, 0));
    // Sesión iniciada sin barras: signedIn con lista vacía.
    let none = r#"{"status":"SUCCESS","command":{"data":{"groups":[]}}}"#;
    assert_eq!(parse_agy_usage(none).buckets, Some(vec![]));
}

#[test]
fn agy_usage_not_signed_in_and_garbage() {
    let s = parse_agy_usage("\nError: Please sign in to view account usage. Run `agy` to sign in.\n");
    assert_eq!((s.status, s.buckets.is_none()), ("notSignedIn", true));
    assert_eq!(parse_agy_usage("").status, "unknown");
    assert_eq!(parse_agy_usage("garbage {not json}").status, "unknown");
    assert_eq!(parse_agy_usage(r#"{"status":"ERROR","message":"boom"}"#).status, "unknown");
    assert_eq!(parse_agy_usage(r#"{"status":"SUCCESS","command":{}}"#).status, "unknown");
    // stdout con JSON + stderr con avisos (run_capture los junta): el JSON manda.
    assert_eq!(parse_agy_usage(&format!("{AGY_4}\nwarning: something\n")).status, "signedIn");
}

#[test]
fn rfc3339_parsing() {
    assert_eq!(rfc3339_secs("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(rfc3339_secs("2000-02-29T12:00:00Z"), Some(951_825_600));
    assert_eq!(rfc3339_secs("2026-12-13T03:05:42+01:00"), rfc3339_secs("2026-12-13T02:05:42Z"));
    assert_eq!(rfc3339_secs("2026-12-13T02:05:42.999999Z"), rfc3339_secs("2026-12-13T02:05:42Z"));
    for bad in ["", "2026-12-13", "2026-13-01T00:00:00Z", "2026-12-13T02:05:42", "x026-12-13T02:05:42Z", "2026-12-13T02:05:42.Z"] {
        assert_eq!(rfc3339_secs(bad), None, "{bad}");
    }
}

#[test]
fn antigravity_dirs_and_env() {
    let home = tmp("home-agy");
    let ok = |name: &str| valid_account_dir("antigravity", home.join(name).to_str().unwrap(), &home);
    assert!(ok(".antigravity-work").is_ok());
    assert!(ok(".antigravity").is_err());
    assert!(ok(".antigravity-").is_err());
    assert!(ok(".gemini").is_err());
    assert!(ok(".codex-work").is_err());
    assert!(valid_account_dir("codex", home.join(".antigravity-x").to_str().unwrap(), &home).is_err());
    assert!(valid_account_dir("antigravity", home.join("sub").join(".antigravity-x").to_str().unwrap(), &home).is_err());
    assert!(check_status("antigravity", "C:\\Windows", false, &home).is_err(), "carpeta fuera de casa = error, sin ejecutar nada");

    // prepare: solo la carpeta, sin subcarpetas ni config.
    let d = home.join(".antigravity-work");
    let r = prepare_in("antigravity", d.to_str().unwrap(), &home).unwrap();
    assert_eq!(r, ProviderPrepared { created: true, wrote_config: false });
    assert!(d.is_dir() && std::fs::read_dir(&d).unwrap().next().is_none());

    // Entorno: USERPROFILE = carpeta, HOME = casa real, almacenamiento en fichero. La Default no lleva nada.
    let env = agy_env(Some(&d), &home);
    let get = |k: &str| env.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
    assert_eq!(get("USERPROFILE"), Some(d.to_string_lossy().into_owned()));
    assert_eq!(get("HOME"), Some(home.to_string_lossy().into_owned()));
    assert_eq!(get(AGY_FILE_TOKEN_ENV).as_deref(), Some("1"));
    assert!(agy_env(None, &home).is_empty());
    cleanup(&home);
}

#[test]
fn antigravity_detection() {
    let home = tmp("home-agyd");
    let bin = tmp("bin-agyd");
    let lad = tmp("lad-agyd");
    let path = std::env::join_paths([bin.as_path()]).unwrap();
    let d = detect_in(Some(&home), Some(&path), Some(&lad));
    assert!(!d.antigravity_installed && d.antigravity_exe.is_none() && d.antigravity_dir.is_none());
    // Instalación por usuario (%LOCALAPPDATA%\agy\bin\agy.exe) sin PATH.
    std::fs::create_dir_all(lad.join("agy").join("bin")).unwrap();
    std::fs::write(lad.join("agy").join("bin").join("agy.exe"), "").unwrap();
    let d = detect_in(Some(&home), Some(&path), Some(&lad));
    assert!(d.antigravity_installed && d.antigravity_exe.as_deref().unwrap().ends_with("agy.exe"));
    // El PATH gana.
    std::fs::write(bin.join("agy.exe"), "").unwrap();
    assert_eq!(agy_exe_in(Some(&path), Some(&lad)), Some(bin.join("agy.exe")));
    // ~/.gemini solo cuenta si tiene antigravity-cli (Gemini CLI a secas usa ~/.gemini también).
    std::fs::create_dir_all(home.join(".gemini")).unwrap();
    assert!(detect_in(Some(&home), Some(&path), Some(&lad)).antigravity_dir.is_none());
    std::fs::create_dir_all(home.join(".gemini").join("antigravity-cli")).unwrap();
    let d = detect_in(Some(&home), Some(&path), Some(&lad));
    assert_eq!(d.antigravity_dir, Some(home.join(".gemini").to_string_lossy().into_owned()));
    cleanup(&home);
    cleanup(&bin);
    cleanup(&lad);
}

/// El entorno de la cuenta llega al proceso y `remove` quita lo heredado (se prueba con cmd.exe en lugar de agy).
#[test]
fn agy_env_reaches_the_process() {
    let home = tmp("home-agye");
    let d = home.join(".antigravity-e");
    let cmd = PathBuf::from(std::env::var_os("ComSpec").unwrap_or_else(|| r"C:\Windows\System32\cmd.exe".into()));
    let env = agy_env(Some(&d), &home);
    let (_, text) = run_capture_exe(&cmd, &["/C", "echo", "%USERPROFILE%;%HOME%;%AGY_CLI_FORCE_FILE_TOKEN_STORAGE%"], &env, &[], Duration::from_secs(10)).unwrap();
    assert!(text.contains(&format!("{};{};1", d.display(), home.display())), "{text:?}");
    let (_, text) = run_capture_exe(&cmd, &["/C", "echo", "[%USERNAME%]"], &[], &["USERNAME".to_string()], Duration::from_secs(10)).unwrap();
    assert!(text.contains("[%USERNAME%]"), "remove quita la variable heredada: {text:?}");
    cleanup(&home);
}

/// Contra agy REAL (sin GUI, no gasta cuota). Se lanza a mano:
/// `ORCH_AGY_SIGNED=<carpeta con sesión> cargo test --bin orchestra agy_real -- --ignored --nocapture`
/// Comprueba: carpeta con sesión -> signedIn con barras; carpeta nueva vacía -> notSignedIn; Default (llavero) -> signedIn.
#[test]
#[ignore]
fn agy_real() {
    let exe = agy_exe().expect("agy.exe no encontrado");
    let home = home().unwrap();
    let show = |tag: &str, s: &ProviderStatus| {
        let bars: Vec<String> = s.buckets.iter().flatten().map(|b| format!("{}/{} rem={} reset={}", b.group, b.window, b.remaining, b.resets_at)).collect();
        println!("AGY_REAL {tag}: {} {bars:?}", s.status);
    };
    if let Some(dir) = std::env::var_os("ORCH_AGY_SIGNED") {
        let s = agy_status_with(&exe, Some(Path::new(&dir)), &home);
        show("cuenta", &s);
        assert_eq!(s.status, "signedIn");
    }
    let empty = tmp("agy-empty");
    let s = agy_status_with(&exe, Some(&empty), &home);
    show("vacia", &s);
    assert_eq!(s.status, "notSignedIn");
    cleanup(&empty);
    let s = agy_status_with(&exe, None, &home);
    show("default", &s);
    assert_eq!(s.status, "signedIn");
}

/// HERRAMIENTA (prueba e2e): entorno de un proceso vivo (p. ej. el agy de un panel). Solo nombres de la lista; no imprime
/// nada más. `ORCH_ENV_PID=<pid> cargo test --bin orchestra env_of_pid -- --ignored --nocapture`
#[test]
#[ignore]
fn env_of_pid() {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let pid: usize = std::env::var("ORCH_ENV_PID").expect("ORCH_ENV_PID").parse().unwrap();
    let mut sys = System::new();
    let kind = ProcessRefreshKind::nothing().with_environ(UpdateKind::Always);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[Pid::from(pid)]), true, kind);
    let p = sys.process(Pid::from(pid)).expect("no existe el proceso");
    for kv in p.environ() {
        let kv = kv.to_string_lossy();
        let key = kv.split('=').next().unwrap_or("").to_ascii_uppercase();
        if ["USERPROFILE", "HOME", AGY_FILE_TOKEN_ENV, "ORCHESTRA_ACCOUNT"].contains(&key.as_str()) {
            println!("ENV_OF_PID {kv}");
        }
    }
    println!("ENV_OF_PID name={}", p.name().to_string_lossy());
}
