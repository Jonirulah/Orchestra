//! Pasting images into terminals (see src/lib/imagepaste.ts).
//!
//! - `clipboard_image_info`: is there an image on the clipboard? (and its size). Used by Claude Code panes, which
//!   read the clipboard themselves with their shortcut (Alt+V on Windows).
//! - `clipboard_image_to_file`: saves the clipboard image as PNG in `<cache>/paste/img-YYYYMMDD-HHMMSS-xxxx.png`
//!   and returns the path, which the frontend pastes into the pane (Codex, opencode, shells).
//! - `ssh_upload_image`: uploads an image file to the remote (`~/.cache/orchestra-paste/`) over ssh with the same
//!   arguments and the same vault askpass as the server metrics; the file goes through stdin to `cat`.
//! - At startup, saved images older than 24 h are deleted.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::remote_metrics::{build_env, Dest};

/// Size cap of the saved PNG (and of the file uploaded over SSH).
pub const MAX_BYTES: u64 = 25 * 1024 * 1024;
/// Pixel cap before encoding (avoids reserving gigabytes for an absurd clipboard).
pub const MAX_PIXELS: u64 = 100_000_000;
/// Age after which saved images are deleted.
pub const MAX_AGE: Duration = Duration::from_secs(24 * 3600);
/// Prefix of our own files (cleanup only touches these).
const PREFIX: &str = "img-";
/// Remote folder (relative to HOME) where images are uploaded.
pub const REMOTE_DIR: &str = ".cache/orchestra-paste";
/// Extensions accepted as images when dragging or uploading.
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImgInfo {
    pub width: u32,
    pub height: u32,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

// ---------- names and dates (pure) ----------

/// Civil date (UTC) from seconds since 1970: (year, month, day, hour, minute, second). H. Hinnant's algorithm.
pub(crate) fn civil(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d, (rem / 3600) as u32, ((rem % 3600) / 60) as u32, (rem % 60) as u32)
}

/// `img-YYYYMMDD-HHMMSS-xxxx.<ext>` (UTC time; `xxxx` = 4 random hex digits so two in the same second don't collide).
pub fn file_name(secs: u64, rand: u16, ext: &str) -> String {
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{PREFIX}{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}-{rand:04x}.{ext}")
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn rand16() -> u16 {
    let mut b = [0u8; 2];
    let _ = getrandom::fill(&mut b);
    u16::from_le_bytes(b)
}

/// Supported image extension (lowercase) of a path, or `None`.
pub fn image_ext(path: &str) -> Option<String> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    IMAGE_EXTS.contains(&ext.as_str()).then_some(ext)
}

// ---------- saving (pure over a folder) ----------

/// Encodes RGBA8 as PNG.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Saves an RGBA image as PNG in `dir` with our own name. Fails (writing nothing) if the data does not add up or if the
/// PNG exceeds `max_bytes`. The size error starts with `too-large:` followed by the bytes, so the UI can translate it.
pub fn save_rgba(dir: &Path, width: u32, height: u32, rgba: &[u8], max_bytes: u64, secs: u64, rand: u16) -> Result<Saved, String> {
    if width == 0 || height == 0 {
        return Err("empty image".into());
    }
    let px = width as u64 * height as u64;
    if px > MAX_PIXELS {
        return Err(format!("too-large:{}", px * 4));
    }
    if rgba.len() as u64 != px * 4 {
        return Err("bad image data".into());
    }
    let png = encode_png(width, height, rgba)?;
    if png.len() as u64 > max_bytes {
        return Err(format!("too-large:{}", png.len()));
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(file_name(secs, rand, "png"));
    // Atomic write: the agent never sees a half-written PNG.
    let tmp = path.with_extension("png.tmp");
    std::fs::write(&tmp, &png).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(Saved { path: path.to_string_lossy().into_owned(), width, height, bytes: png.len() as u64 })
}

/// Deletes from `dir` our own files (`img-*`) modified more than `max_age` ago. Returns how many it deleted.
pub fn cleanup(dir: &Path, now: SystemTime, max_age: Duration) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    let mut n = 0;
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.starts_with(PREFIX) {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        if !md.is_file() {
            continue;
        }
        let old = md.modified().ok().and_then(|m| now.duration_since(m).ok()).is_some_and(|age| age > max_age);
        if old && std::fs::remove_file(e.path()).is_ok() {
            n += 1;
        }
    }
    n
}

/// Folder of pasted images: `<data dir>/cache/paste` with `ORCHESTRA_DATA_DIR` or in a separate instance (instance.rs);
/// otherwise the app cache (`%LOCALAPPDATA%\dev.orchestra.app\paste`).
pub fn paste_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let inst = crate::instance::current();
    if inst.data_override.is_some() || !inst.is_default() {
        return crate::store::base_dir(app).map(|d| d.join("cache").join("paste"));
    }
    app.path().app_cache_dir().map(|d| d.join("paste")).map_err(|e| e.to_string())
}

/// Cleanup at startup (on another thread: it does not delay the window).
pub fn cleanup_on_start(app: &AppHandle) {
    if let Ok(dir) = paste_dir(app) {
        std::thread::spawn(move || {
            cleanup(&dir, SystemTime::now(), MAX_AGE);
        });
    }
}

// ---------- clipboard ----------

fn read_clipboard_image() -> Option<arboard::ImageData<'static>> {
    let mut cb = arboard::Clipboard::new().ok()?;
    cb.get_image().ok()
}

#[tauri::command(async)]
pub fn clipboard_image_info() -> Option<ImgInfo> {
    read_clipboard_image().map(|i| ImgInfo { width: i.width as u32, height: i.height as u32 })
}

/// Copies text to the system clipboard (copying from the terminal and the other "Copy" actions in the app). Done from Rust
/// and not with `navigator.clipboard.writeText`, which depends on the WebView2 document focus and whose failures got lost.
#[tauri::command(async)]
pub fn clipboard_write_text(text: String) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_text(text).map_err(|e| e.to_string())
}

/// `Ok(None)` if the clipboard holds no image.
#[tauri::command(async)]
pub fn clipboard_image_to_file(app: AppHandle) -> Result<Option<Saved>, String> {
    let Some(img) = read_clipboard_image() else { return Ok(None) };
    let dir = paste_dir(&app)?;
    save_rgba(&dir, img.width as u32, img.height as u32, &img.bytes, MAX_BYTES, now_secs(), rand16()).map(Some)
}

// ---------- upload over SSH ----------

/// Remote command: cleans files older than 24 h, creates the folder, writes stdin to the file and returns its absolute path.
/// `name` is already sanitized (only `[A-Za-z0-9._-]`), so it needs no quoting. Works in sh, bash, zsh and fish ≥ 3.
pub fn remote_upload_cmd(name: &str) -> String {
    format!(
        "find ~/{REMOTE_DIR} -name '{PREFIX}*' -mmin +1440 -delete 2>/dev/null; \
         mkdir -p ~/{REMOTE_DIR} && cat > ~/{REMOTE_DIR}/{name} && printf '%s\\n' \"$HOME/{REMOTE_DIR}/{name}\""
    )
}

fn safe_name(n: &str) -> bool {
    !n.is_empty() && !n.starts_with('-') && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Full `ssh` command (no secrets: the askpass goes through the environment with the NAME of the vault entry).
pub fn upload_command(dest: &Dest, name: &str) -> std::process::Command {
    upload_command_with(dest, name, None)
}

/// Same, for a call with an in-app login channel (sshprompt.rs): the ticket's environment instead of the plain askpass.
pub fn upload_command_with(dest: &Dest, name: &str, ticket: Option<&crate::sshprompt::Ticket>) -> std::process::Command {
    let mut a = crate::remote_metrics::base_args_with(dest, ticket.is_some());
    a.push(remote_upload_cmd(name));
    let mut c = std::process::Command::new("ssh");
    c.args(a);
    let env = match ticket {
        Some(t) => t.env(),
        None => build_env(dest),
    };
    for (k, v) in env {
        c.env(k, v);
    }
    c
}

/// Uploads `path` (a local image of up to 25 MB) to the host's `~/.cache/orchestra-paste/` and returns the remote path.
#[tauri::command(async)]
pub fn ssh_upload_image(dest: Dest, path: String) -> Result<String, String> {
    dest.validate()?;
    let ext = image_ext(&path).ok_or_else(|| "not-image".to_string())?;
    let md = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if md.len() > MAX_BYTES {
        return Err(format!("too-large:{}", md.len()));
    }
    let name = file_name(now_secs(), rand16(), &ext);
    debug_assert!(safe_name(&name));
    let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    // The user pasted the image: a password or 2FA prompt is answered in the app (sshprompt.rs).
    let ticket = crate::sshprompt::ticket_for(&dest);
    let out = match &ticket {
        Some(t) => crate::mcp_exec::run_process_login(upload_command_with(&dest, &name, Some(t)), file.into(), None, Duration::from_secs(90), 16 * 1024, t),
        None => crate::mcp_exec::run_process_stdin(upload_command(&dest, &name), file.into(), Duration::from_secs(90), 16 * 1024),
    };
    match ticket.as_ref().and_then(|t| t.stop_reason()) {
        Some("refused") => return Err("auth".into()),
        Some("closed") | None => {}
        Some(_) => return Err("cancelled".into()),
    }
    if let (Some(t), Some(0)) = (&ticket, out.exit_code) {
        t.succeeded();
    }
    if let Some(e) = out.spawn_error {
        return Err(e);
    }
    if out.timed_out {
        return Err("timeout".into());
    }
    let remote = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.exit_code != Some(0) || !remote.ends_with(&name) {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { format!("ssh exit {:?}", out.exit_code) } else { err });
    }
    Ok(remote)
}

// ---------- dragging files from Explorer ----------
//
// With `dragDropEnabled: false` (needed for internal HTML5 drag on Windows) Tauri does not give the paths of what is
// dropped. WebView2 does: the page calls `chrome.webview.postMessageWithAdditionalObjects(msg, files)` and the
// `ICoreWebView2File` objects arrive here with their path. The `orchestra-file-drop` event is emitted with `{ pane, paths }`.
// The message MUST be a string: wry's IPC handler runs first and, with an object, returns an error and WebView2 then
// does not call the next ones (measured). With the string `orchestra-drop:<id>` wry passes it to Tauri, which does not
// understand it and only leaves a harmless console.error; then it arrives here.

#[derive(Serialize, Clone)]
struct DropPaths {
    pane: String,
    paths: Vec<String>,
}

/// `orchestra-drop:<pane id>` -> id (pure, so it can be tested).
pub fn drop_pane_of(msg: &str) -> Option<String> {
    let id = msg.strip_prefix("orchestra-drop:")?;
    (!id.is_empty() && id.len() <= 128).then(|| id.to_string())
}

#[cfg(windows)]
pub fn install_drop_bridge(app: &AppHandle) {
    use tauri::Emitter;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2File, ICoreWebView2WebMessageReceivedEventArgs2,
    };
    use webview2_com::WebMessageReceivedEventHandler;
    use windows_core::{Interface, PWSTR};

    let Some(win) = app.get_webview_window("main") else { return };
    let app2 = app.clone();
    let _ = win.with_webview(move |wv| unsafe {
        let Ok(core) = wv.controller().CoreWebView2() else { return };
        let handler = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut js = PWSTR::null();
            if args.TryGetWebMessageAsString(&mut js).is_err() {
                return Ok(());
            }
            let msg = take_pwstr(js);
            let Some(pane) = drop_pane_of(&msg) else { return Ok(()) };
            let Ok(args2) = args.cast::<ICoreWebView2WebMessageReceivedEventArgs2>() else { return Ok(()) };
            let objs = args2.AdditionalObjects()?;
            let mut n = 0u32;
            objs.Count(&mut n)?;
            let mut paths = Vec::new();
            for i in 0..n.min(64) {
                let Ok(obj) = objs.GetValueAtIndex(i) else { continue };
                let Ok(f) = obj.cast::<ICoreWebView2File>() else { continue };
                let mut p = PWSTR::null();
                if f.Path(&mut p).is_ok() {
                    let s = take_pwstr(p);
                    if !s.is_empty() {
                        paths.push(s);
                    }
                }
            }
            if !paths.is_empty() {
                let _ = app2.emit("orchestra-file-drop", DropPaths { pane, paths });
            }
            Ok(())
        }));
        let mut token = Default::default();
        let _ = core.add_WebMessageReceived(&handler, &mut token);
    });
}

#[cfg(not(windows))]
pub fn install_drop_bridge(_app: &AppHandle) {}

/// PWSTR allocated by WebView2 -> String (and freed).
#[cfg(windows)]
unsafe fn take_pwstr(p: windows_core::PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = p.to_string().unwrap_or_default();
    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
    s
}

// ---------- tests ----------

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("orchestra-clipimg-{tag}-{}", rand16()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn rgba(w: u32, h: u32) -> Vec<u8> {
        (0..w * h).flat_map(|i| [(i % 251) as u8, (i % 13) as u8 * 19, 200, 255]).collect()
    }

    #[test]
    fn file_name_has_date_time_and_random_suffix() {
        // 2026-10-31 13:45:09 UTC
        assert_eq!(file_name(1_793_454_309, 0x0a1b, "png"), "img-20261031-134509-0a1b.png");
        assert_eq!(file_name(0, 0, "jpg"), "img-19700101-000000-0000.jpg");
        // 29 February of a leap year
        assert_eq!(file_name(951_782_400, 0xffff, "png"), "img-20000229-000000-ffff.png");
        assert!(safe_name(&file_name(1_793_454_309, 7, "png")));
    }

    #[test]
    fn saves_a_valid_png_with_same_dimensions() {
        let d = tmpdir("save");
        let s = save_rgba(&d, 37, 21, &rgba(37, 21), MAX_BYTES, 1_793_454_309, 1).unwrap();
        assert!(s.path.ends_with("img-20261031-134509-0001.png"));
        assert_eq!((s.width, s.height), (37, 21));
        let bytes = std::fs::read(&s.path).unwrap();
        assert_eq!(bytes.len() as u64, s.bytes);
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let dec = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut r = dec.read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (37, 21));
        assert_eq!(&buf[..info.buffer_size()], &rgba(37, 21)[..]);
        // no leftovers from the atomic save
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rejects_bad_data_and_oversize_without_writing() {
        let d = tmpdir("cap");
        assert!(save_rgba(&d, 4, 4, &[0; 10], MAX_BYTES, 0, 0).is_err());
        assert!(save_rgba(&d, 0, 4, &[], MAX_BYTES, 0, 0).is_err());
        let e = save_rgba(&d, 64, 64, &rgba(64, 64), 100, 0, 0).unwrap_err();
        assert!(e.starts_with("too-large:"), "{e}");
        let e = save_rgba(&d, 20_000, 10_000, &[], MAX_BYTES, 0, 0).unwrap_err();
        assert!(e.starts_with("too-large:"), "{e}");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cleanup_only_removes_own_old_files() {
        let d = tmpdir("clean");
        let own = d.join("img-20200101-000000-0000.png");
        let other = d.join("notes.txt");
        std::fs::write(&own, b"x").unwrap();
        std::fs::write(&other, b"x").unwrap();
        // Just created: nothing to delete.
        assert_eq!(cleanup(&d, SystemTime::now(), MAX_AGE), 0);
        // "Now" 25 h later: ours goes, the foreign one stays.
        let later = SystemTime::now() + Duration::from_secs(25 * 3600);
        assert_eq!(cleanup(&d, later, MAX_AGE), 1);
        assert!(!own.exists());
        assert!(other.exists());
        assert_eq!(cleanup(&d.join("does-not-exist"), later, MAX_AGE), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn image_ext_only_accepts_images() {
        assert_eq!(image_ext(r"C:\a b\Shot.PNG").as_deref(), Some("png"));
        assert_eq!(image_ext("/x/y.jpeg").as_deref(), Some("jpeg"));
        assert_eq!(image_ext("/x/y.txt"), None);
        assert_eq!(image_ext("/x/png"), None);
    }

    #[test]
    fn upload_command_uses_strict_hostkey_and_no_secret_in_args() {
        let d = Dest { user: Some("me".into()), host: "srv.example.com".into(), port: 2222, secret_key: Some("host:h1:password".into()), ..Default::default() };
        let c = upload_command(&d, "img-20261031-134509-0001.png");
        let args: Vec<String> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.iter().any(|a| a == "StrictHostKeyChecking=yes"));
        assert!(args.iter().any(|a| a == "RemoteCommand=none"));
        let target = args.iter().position(|a| a == "me@srv.example.com").unwrap();
        assert_eq!(args[target - 1], "--");
        assert_eq!(args.len(), target + 2, "the remote command is ONE single argument at the end");
        let remote = &args[target + 1];
        assert!(remote.contains("cat > ~/.cache/orchestra-paste/img-20261031-134509-0001.png"));
        assert!(remote.contains("\"$HOME/.cache/orchestra-paste/img-20261031-134509-0001.png\""));
        assert!(!args.iter().any(|a| a.contains("password") && a != "host:h1:password"));
        assert!(!args.iter().any(|a| a == "host:h1:password"), "the secret name goes through the environment");
        let envs: Vec<(String, String)> = c.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()).unwrap_or_default())).collect();
        assert!(envs.iter().any(|(k, v)| k == "ORCHESTRA_ASKPASS_KEY" && v == "host:h1:password"));
    }

    #[test]
    fn drop_message_parsing() {
        assert_eq!(drop_pane_of("orchestra-drop:p-1").as_deref(), Some("p-1"));
        assert_eq!(drop_pane_of("orchestra-drop:"), None);
        assert_eq!(drop_pane_of(r#"{"cmd":"x"}"#), None);
        assert_eq!(drop_pane_of("p-1"), None);
        assert_eq!(drop_pane_of(&format!("orchestra-drop:{}", "x".repeat(200))), None);
    }

    /// Manual test with the REAL clipboard: saves whatever was there (text or image), sets a 123×45 image with
    /// PowerShell (System.Windows.Forms.Clipboard.SetImage), reads it the way the command does and restores it at the end.
    /// `cargo test --bin orchestra clipboard_real -- --ignored --nocapture`
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn clipboard_real_roundtrip_png_same_size() {
        let mut cb = arboard::Clipboard::new().unwrap();
        let saved_text = cb.get_text().ok();
        let saved_img = cb.get_image().ok().map(|i| i.to_owned_img());
        drop(cb);
        let ps = "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
                  $b = New-Object System.Drawing.Bitmap 123,45; \
                  $g = [System.Drawing.Graphics]::FromImage($b); $g.Clear([System.Drawing.Color]::FromArgb(255,30,144,255)); $g.Dispose(); \
                  [System.Windows.Forms.Clipboard]::SetImage($b)";
        let st = std::process::Command::new("powershell.exe").args(["-NoProfile", "-STA", "-Command", ps]).status().unwrap();
        assert!(st.success());
        let img = read_clipboard_image();
        // ALWAYS restore before checking anything.
        let mut cb = arboard::Clipboard::new().unwrap();
        match (&saved_img, &saved_text) {
            (Some(i), _) => { let _ = cb.set_image(i.clone()); }
            (None, Some(t)) => { let _ = cb.set_text(t.clone()); }
            _ => { let _ = cb.clear(); }
        }
        let img = img.expect("could not read the image from the clipboard");
        let d = tmpdir("real");
        let s = save_rgba(&d, img.width as u32, img.height as u32, &img.bytes, MAX_BYTES, now_secs(), rand16()).unwrap();
        println!("PNG {} {}x{} {} bytes", s.path, s.width, s.height, s.bytes);
        assert_eq!((s.width, s.height), (123, 45));
        let dec = png::Decoder::new(std::io::Cursor::new(std::fs::read(&s.path).unwrap()));
        let r = dec.read_info().unwrap();
        assert_eq!((r.info().width, r.info().height), (123, 45));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Manual test with the REAL clipboard: copies text with accents and emoji through the command, reads it with PowerShell
    /// (Get-Clipboard) and restores whatever was there. `cargo test --bin orchestra clipboard_real_text -- --ignored --nocapture`
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn clipboard_real_text_write() {
        let mut cb = arboard::Clipboard::new().unwrap();
        let saved_text = cb.get_text().ok();
        let saved_img = cb.get_image().ok().map(|i| i.to_owned_img());
        drop(cb);
        let want = "copy \u{f1}and\u{fa} 😀\nl\u{ed}ne 2";
        let r = clipboard_write_text(want.to_string());
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-STA", "-Command", "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Get-Clipboard -Raw"])
            .output()
            .unwrap();
        // ALWAYS restore before checking anything.
        let mut cb = arboard::Clipboard::new().unwrap();
        match (&saved_img, &saved_text) {
            (Some(i), _) => { let _ = cb.set_image(i.clone()); }
            (None, Some(t)) => { let _ = cb.set_text(t.clone()); }
            _ => { let _ = cb.clear(); }
        }
        r.unwrap();
        let got = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        println!("read: {got:?}");
        assert_eq!(got.trim_end_matches('\n'), want);
    }
}
