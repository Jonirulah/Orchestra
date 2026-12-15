//! Persistence of the UI state (opaque JSON for the backend).

use std::path::PathBuf;
use tauri::{AppHandle, Manager};

/// App data folder: `ORCHESTRA_DATA_DIR` if set, `%APPDATA%\dev.orchestra.app-<name>` for an instance named with
/// `ORCHESTRA_INSTANCE`, otherwise the Windows one (`%APPDATA%\dev.orchestra.app`); see instance.rs. Everything (state,
/// quotas, MCP, helpers) hangs from here.
/// Note: Tauri uses the Windows API, so changing the `APPDATA` variable does NOT isolate anything.
pub fn base_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let inst = crate::instance::current();
    if let Some(d) = &inst.data_override {
        return Ok(d.clone());
    }
    app.path().app_data_dir().map(|d| inst.data_dir(&d)).map_err(|e| e.to_string())
}

pub(crate) fn state_path(app: &AppHandle) -> Result<PathBuf, String> {
    base_dir(app).map(|d| d.join("state.json"))
}

/// What `load_state` found. `Unreadable` = an I/O error (permissions, a lock that did not go away); `Damaged` = bytes that are
/// not text. The frontend checks the JSON itself and offers recovery for anything but `Ok` and `Missing`.
#[derive(serde::Serialize, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Loaded {
    Missing,
    Ok { json: String },
    Unreadable { error: String },
    Damaged { error: String },
}

pub(crate) fn load_from(dir: &std::path::Path) -> Loaded {
    let path = dir.join("state.json");
    let mut last = String::new();
    for attempt in 0..5 {
        match std::fs::read(&path) {
            Ok(b) => {
                return match String::from_utf8(b) {
                    Ok(json) => Loaded::Ok { json },
                    Err(e) => Loaded::Damaged { error: e.to_string() },
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
            Err(e) => {
                // An antivirus or sync tool reading it right now: a moment later it is free.
                let transient = cfg!(windows) && matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33));
                last = e.to_string();
                if !transient {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100 * (attempt + 1)));
            }
        }
    }
    Loaded::Unreadable { error: last }
}

/// Reads `state.json` for a page load. `epoch` is that page's (see `SaveOrder`): from now on only its saves are written, so
/// a late save of a page that was reloaded can never replace what this one read and builds on.
#[tauri::command(async)]
pub fn load_state(app: AppHandle, epoch: Option<String>) -> Result<Loaded, String> {
    let dir = base_dir(&app)?;
    let mut order = saves();
    if let Some(e) = epoch {
        order.begin(e);
    }
    Ok(load_from(&dir))
}

/// The order of the saves of one page load: `epoch` is drawn when the page loads and registered by its `load_state`; `seq`
/// grows with every snapshot. Rust keeps the last one written, so an older snapshot that arrives late (the unload save is sent
/// without waiting for one already on its way) never replaces a newer one, and a save of another page load (one that was
/// reloaded) is never written.
#[derive(Default)]
pub(crate) struct SaveOrder {
    epoch: Option<String>,
    seq: u64,
    /// When this run last copied `state.json` to `recovery/` (None: not yet in this run).
    rotated_at: Option<u128>,
}

impl SaveOrder {
    fn begin(&mut self, epoch: String) {
        if self.epoch.as_deref() != Some(epoch.as_str()) {
            self.epoch = Some(epoch);
            self.seq = 0;
        }
    }
}

/// One state write at a time, in Rust too (saves, loads, restores and quarantines never interleave).
static SAVES: std::sync::Mutex<SaveOrder> = std::sync::Mutex::new(SaveOrder { epoch: None, seq: 0, rotated_at: None });
/// Saves that reached the backend and have not finished, and the seal of the shutdown (see `Gate`).
static GATE: Gate = Gate::new();

/// The way into a state write: counted saves, and the seal of the shutdown (lifecycle.rs) that refuses new ones so no write can
/// land after the lock is released. A save is counted BEFORE it checks the seal, so each one either sees the seal or is
/// waited for by `seal` (and it is counted before it waits for the mutex, so a save queued behind another is waited for too).
struct Gate {
    pending: std::sync::atomic::AtomicUsize,
    sealed: std::sync::atomic::AtomicBool,
}

/// One admitted save: uncounted when dropped.
struct Admitted<'a>(&'a Gate);
impl Drop for Admitted<'_> {
    fn drop(&mut self) {
        self.0.pending.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Gate {
    const fn new() -> Self {
        Gate { pending: std::sync::atomic::AtomicUsize::new(0), sealed: std::sync::atomic::AtomicBool::new(false) }
    }
    fn enter(&self) -> Result<Admitted<'_>, String> {
        self.pending.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let a = Admitted(self);
        if self.sealed.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(SEALED_ERR.into()); // `a` drops: uncounted
        }
        Ok(a)
    }
    /// Refuses new saves, then waits (at most `max`) for the admitted ones.
    fn seal(&self, max: std::time::Duration) {
        self.sealed.store(true, std::sync::atomic::Ordering::SeqCst);
        let t0 = std::time::Instant::now();
        while self.pending.load(std::sync::atomic::Ordering::SeqCst) > 0 && t0.elapsed() < max {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

fn saves() -> std::sync::MutexGuard<'static, SaveOrder> {
    SAVES.lock().unwrap_or_else(|p| p.into_inner())
}

/// The error of a save made while Orchestra is closing.
pub(crate) const SEALED_ERR: &str = "Orchestra is closing: the state was already saved";

/// Exit (normal or the updater's, lifecycle.rs): refuses new state writes and waits, at most `max`, for one on its way, so the
/// process does not end in the middle of it (the write is atomic anyway: at worst the previous state stays). A save whose
/// message has not reached the backend yet is not seen: the page awaits `flushState()` before it asks to quit or update.
pub fn seal_saves(max: std::time::Duration) {
    GATE.seal(max);
}

/// Previous valid states kept in `<data dir>/recovery` (`state-<ms>-<nn>.json`), offered when `state.json` is damaged.
pub(crate) const GENERATIONS_KEPT: usize = 5;
/// While Orchestra runs, a new generation at most this often.
const GENERATION_EVERY_MS: u128 = 30 * 60 * 1000;
/// At the first save of a run, a new generation only if the newest one is at least this old (a crash loop or quick restarts
/// must not push every good generation out).
const GENERATION_FIRST_MIN_MS: u128 = 5 * 60 * 1000;
/// Damaged `state.json` files copied aside (`damaged-<ms>-<nn>.json`), the newest kept.
pub(crate) const DAMAGED_KEPT: usize = 3;
const RECOVERY_DIR: &str = "recovery";
const BACKUPS_DIR: &str = "backups";

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// Is `json` something Orchestra writes as its state (a JSON object, not absurdly big)?
fn check_state_json(json: &str) -> Result<(), String> {
    if json.len() > SAFETY_COPY_MAX_BYTES {
        return Err("The state is too big".into());
    }
    match serde_json::from_str::<serde_json::Value>(json) {
        Ok(serde_json::Value::Object(_)) => Ok(()),
        _ => Err("The state is not a JSON object".into()),
    }
}

/// Would the page load this as it is (statefile.ts `classifyState`): a JSON object of a known `version`, its workspaces a list
/// of objects each with a list of pane objects? Only such a state is kept as a generation (one the recovery dialog offers
/// must not lead straight back to it).
fn is_loadable_state(json: &str) -> bool {
    let Ok(serde_json::Value::Object(st)) = serde_json::from_str::<serde_json::Value>(json) else { return false };
    if st.get("version").is_some_and(|v| v.as_u64() != Some(1)) {
        return false;
    }
    match st.get("workspaces") {
        None | Some(serde_json::Value::Null) => true,
        Some(serde_json::Value::Array(ws)) => ws.iter().all(|w| {
            w.get("panes").and_then(|p| p.as_array()).is_some_and(|panes| panes.iter().all(|p| p.is_object()))
        }),
        Some(_) => false,
    }
}

/// Writes `bytes` to `path` atomically: a temp file next to it, flushed to disk, then renamed over it. A rename refused for a
/// moment (an antivirus or the indexer reading `state.json`: access denied or sharing violation) is retried briefly. The temp
/// file never stays behind.
pub(crate) fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let tmp = path.with_extension("json.tmp");
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    let mut last = None;
    for attempt in 0..8 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let transient = cfg!(windows) && matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33));
                last = Some(e);
                if !transient {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50 * (attempt + 1)));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(last.map(|e| e.to_string()).unwrap_or_default())
}

/// The time in a generation's or damaged copy's name (`<prefix>-<13 digits>-<2 digits>.json`).
fn name_ms(name: &str, prefix: &str) -> Option<u128> {
    let mid = name.strip_prefix(prefix)?.strip_prefix('-')?.strip_suffix(".json")?;
    let b = mid.as_bytes();
    if b.len() == 16 && b[13] == b'-' && b[..13].iter().chain(&b[14..]).all(u8::is_ascii_digit) {
        mid[..13].parse().ok()
    } else {
        None
    }
}

fn names_with(dir: &std::path::Path, prefix: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| name_ms(n, prefix).is_some())
        .collect();
    v.sort();
    v
}

/// Before `state.json` is replaced: copies it to `recovery/` as a generation when it is due, it is a state the page would load
/// and it differs from the newest generation. Due: there is none yet; or at the first save of a run, the newest is at least 5
/// minutes old (one dated in the future, after the clock went back, waits for the clock); or later in the run, 30 minutes
/// went by since this run's last copy. The copy keeps the modification time of the `state.json` it came from (shown in the
/// recovery dialog). Best effort: never stops the save.
fn rotate_generation(dir: &std::path::Path, order: &mut SaveOrder, now: u128) {
    let rec = dir.join(RECOVERY_DIR);
    let names = names_with(&rec, "state");
    let newest = names.last();
    let due = match (order.rotated_at, newest.and_then(|n| name_ms(n, "state"))) {
        (_, None) => true,
        (None, Some(ms)) => ms <= now && now - ms >= GENERATION_FIRST_MIN_MS,
        (Some(at), Some(_)) => at > now || now - at >= GENERATION_EVERY_MS,
    };
    if !due {
        return;
    }
    let state = dir.join("state.json");
    let Ok(current) = std::fs::read_to_string(&state) else { return };
    if current.len() > SAFETY_COPY_MAX_BYTES || !is_loadable_state(&current) {
        return;
    }
    if let Some(n) = newest {
        if std::fs::read_to_string(rec.join(n)).map(|t| t == current).unwrap_or(false) {
            order.rotated_at = Some(now); // already kept: not read again at every save of this run
            return;
        }
    }
    if let Ok(copy) = write_safety_copy(&rec, &current, now, GENERATIONS_KEPT) {
        order.rotated_at = Some(now);
        if let Ok(t) = std::fs::metadata(&state).and_then(|m| m.modified()) {
            let _ = std::fs::File::options().write(true).open(&copy).and_then(|f| f.set_modified(t));
        }
    }
}

/// Writes the state: checked, in order, atomically, with a generation of the previous one kept. Ok(false) = not written
/// because a newer snapshot of this page load is already on disk (so this one is saved too). Err for a page load that is no
/// longer the current one: its state is not what is on disk, and it must not believe it was saved. The order moves only once
/// the write succeeded.
pub(crate) fn save_into(dir: &std::path::Path, json: &str, order: Option<(&str, u64)>, now: u128, last: &mut SaveOrder) -> Result<bool, String> {
    check_state_json(json)?;
    if let Some((epoch, seq)) = order {
        match last.epoch.as_deref() {
            Some(cur) if cur != epoch => return Err(STALE_PAGE.into()),
            Some(_) if seq <= last.seq => return Ok(false),
            _ => {}
        }
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    rotate_generation(dir, last, now);
    write_atomic(&dir.join("state.json"), json.as_bytes())?;
    if let Some((epoch, seq)) = order {
        last.epoch = Some(epoch.to_string());
        last.seq = seq;
    }
    Ok(true)
}

/// The error of a save from a page load that is no longer the current one.
pub(crate) const STALE_PAGE: &str = "This window was reloaded: its state is no longer the one being saved";

/// `epoch` / `seq`: the order of the frontend's snapshots (see `SaveOrder`); without them the write is unconditional.
#[tauri::command(async)]
pub fn save_state(app: AppHandle, json: String, epoch: Option<String>, seq: Option<u64>) -> Result<(), String> {
    let _admitted = GATE.enter()?;
    base_dir(&app).and_then(|dir| save_into(&dir, &json, epoch.as_deref().zip(seq), now_ms(), &mut saves()).map(|_| ()))
}

/// A previous valid state the recovery dialog offers: a generation (`recovery`) or a pre-import safety copy (`backups`).
#[derive(serde::Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Generation {
    pub folder: &'static str,
    pub name: String,
    /// When the state it holds was saved (the file's modification time; its name's time if that can't be read).
    pub saved_at: u64,
    pub bytes: u64,
}

pub(crate) fn list_generations(dir: &std::path::Path) -> Vec<Generation> {
    let mut v: Vec<Generation> = Vec::new();
    for folder in [RECOVERY_DIR, BACKUPS_DIR] {
        let d = dir.join(folder);
        for n in names_with(&d, "state").into_iter().rev() {
            let meta = std::fs::metadata(d.join(&n)).ok();
            let mtime = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64);
            v.push(Generation {
                folder,
                saved_at: mtime.unwrap_or_else(|| name_ms(&n, "state").unwrap_or(0) as u64),
                bytes: meta.map(|m| m.len()).unwrap_or(0),
                name: n,
            });
        }
    }
    v.sort_by_key(|g| std::cmp::Reverse(g.saved_at));
    v
}

/// Copies `state.json` (damaged, unreadable or not loading) to `recovery/damaged-<ms>-<nn>.json`, byte for byte, unless the
/// newest damaged copy already holds the same bytes, and keeps the newest `DAMAGED_KEPT`. `move_it`: moved there instead
/// (it must not be read again). A file that cannot be read is moved anyway. None = there was no `state.json`. If it can be
/// neither copied nor moved, nothing changes (Err).
pub(crate) fn quarantine_into(dir: &std::path::Path, now: u128, move_it: bool) -> Result<Option<PathBuf>, String> {
    let state = dir.join("state.json");
    if !state.exists() {
        return Ok(None);
    }
    let rec = dir.join(RECOVERY_DIR);
    std::fs::create_dir_all(&rec).map_err(|e| e.to_string())?;
    let bytes = std::fs::read(&state).ok();
    let existing = names_with(&rec, "damaged");
    if let (Some(b), Some(n)) = (&bytes, existing.last()) {
        if std::fs::read(rec.join(n)).map(|x| x == *b).unwrap_or(false) {
            if move_it {
                if let Some(text) = std::str::from_utf8(b).ok().filter(|t| is_loadable_state(t)) {
                    write_safety_copy(&rec, text, now, GENERATIONS_KEPT)?;
                }
                std::fs::remove_file(&state).map_err(|e| e.to_string())?;
            }
            return Ok(Some(rec.join(n)));
        }
    }
    let ms = now % 10_000_000_000_000;
    let to = (0..100)
        .map(|n| rec.join(format!("damaged-{ms:013}-{n:02}.json")))
        .find(|p| !p.exists())
        .ok_or_else(|| "Too many damaged copies in the same millisecond".to_string())?;
    match (&bytes, move_it) {
        (Some(b), false) => write_atomic(&to, b)?,
        _ => std::fs::rename(&state, &to).map_err(|e| e.to_string())?,
    }
    // Moved away although the page could load it (the start failed for another reason): it is also kept as a generation, so the
    // recovery dialog can still bring it back.
    if move_it {
        if let Some(text) = bytes.as_deref().and_then(|b| std::str::from_utf8(b).ok()).filter(|t| is_loadable_state(t)) {
            let _ = write_safety_copy(&rec, text, now, GENERATIONS_KEPT);
        }
    }
    let keep_name = to.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    let others: Vec<String> = names_with(&rec, "damaged").into_iter().filter(|n| *n != keep_name).collect();
    let room = DAMAGED_KEPT.saturating_sub(1);
    if others.len() > room {
        for old in &others[..others.len() - room] {
            let _ = std::fs::remove_file(rec.join(old));
        }
    }
    Ok(Some(to))
}

/// A restored state is older than the vault: a host's saved password or passphrase (vault `host:<id>:…`, keyed by the host
/// id only) may have been saved for an address the host got later. Its flags are cleared, so Orchestra asks for them again
/// instead of sending the newer secret to the older address. Returns the state and how many hosts lost a flag.
pub(crate) fn without_host_secret_flags(json: &str) -> Result<(String, usize), String> {
    let mut v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut n = 0;
    if let Some(hosts) = v.get_mut("hosts").and_then(|h| h.as_array_mut()) {
        for h in hosts.iter_mut().filter_map(|h| h.as_object_mut()) {
            let pw = h.remove("hasPassword").is_some();
            let pp = h.remove("hasPassphrase").is_some();
            if pw || pp {
                n += 1;
            }
        }
    }
    if n == 0 {
        return Ok((json.to_string(), 0));
    }
    serde_json::to_string(&v).map(|s| (s, n)).map_err(|e| e.to_string())
}

/// Puts a previous state (`folder`/`name`, from `list_generations`) back as `state.json`, after keeping a copy of the current
/// one in `recovery/`, without its hosts' secret flags (`without_host_secret_flags`). `state.json` is replaced atomically:
/// there is never a moment without one. Returns its contents.
pub(crate) fn restore_into(dir: &std::path::Path, folder: &str, name: &str, now: u128) -> Result<String, String> {
    let folder = [RECOVERY_DIR, BACKUPS_DIR].into_iter().find(|f| *f == folder).ok_or("Not a folder of saved states")?;
    if name_ms(name, "state").is_none() {
        return Err("Not a saved copy of the state".into());
    }
    let json = std::fs::read_to_string(dir.join(folder).join(name)).map_err(|e| e.to_string())?;
    check_state_json(&json)?;
    let (json, _) = without_host_secret_flags(&json)?;
    quarantine_into(dir, now, false)?;
    write_atomic(&dir.join("state.json"), json.as_bytes())?;
    Ok(json)
}

/// Previous valid states, newest first (recovery dialog).
#[tauri::command]
pub fn state_generations(app: AppHandle) -> Result<Vec<Generation>, String> {
    Ok(list_generations(&base_dir(&app)?))
}

/// "Start with an empty workspace": a copy of the damaged `state.json` is kept in `recovery/` first (`move_it`: moved, for a
/// state that loads but makes the start fail). Returns where it is.
#[tauri::command(async)]
pub fn state_quarantine(app: AppHandle, move_it: bool) -> Result<Option<String>, String> {
    let dir = base_dir(&app)?;
    let _g = saves();
    quarantine_into(&dir, now_ms(), move_it).map(|p| p.map(|p| p.to_string_lossy().into_owned()))
}

/// "Restore": a copy of the current `state.json` is kept in `recovery/` and the chosen previous state takes its place.
#[tauri::command(async)]
pub fn state_restore_generation(app: AppHandle, folder: String, name: String) -> Result<String, String> {
    let dir = base_dir(&app)?;
    let _g = saves();
    restore_into(&dir, &folder, &name, now_ms())
}

/// Quit from the startup recovery screen (nothing has been written: saving is off until the start has finished).
#[tauri::command]
pub fn boot_quit(app: AppHandle) {
    app.exit(0);
}

/// How many safety copies `state_safety_copy` keeps in `<data dir>\backups`.
pub(crate) const SAFETY_COPIES_KEPT: usize = 5;
/// A state bigger than this is not a state Orchestra wrote: refused (`state.json` is a few hundred KB; this is far above any real one).
const SAFETY_COPY_MAX_BYTES: usize = 64 * 1024 * 1024;

/// Is `name` one of the files `write_safety_copy` creates (`state-<13 digits>-<2 digits>.json`)? Pruning only ever
/// touches these, never anything else the user puts in the folder.
fn is_safety_copy_name(name: &str) -> bool {
    let Some(mid) = name.strip_prefix("state-").and_then(|r| r.strip_suffix(".json")) else { return false };
    let b = mid.as_bytes();
    b.len() == 16 && b[13] == b'-' && b[..13].iter().chain(&b[14..]).all(u8::is_ascii_digit)
}

/// Writes `json` (the current state, already scrubbed by the frontend) as a new file in `dir`, atomically, and deletes the
/// oldest copies so `keep` remain. The name is chosen here, never by the caller. Returns the new file's path.
pub(crate) fn write_safety_copy(dir: &std::path::Path, json: &str, now_ms: u128, keep: usize) -> Result<PathBuf, String> {
    if json.len() > SAFETY_COPY_MAX_BYTES {
        return Err("The state is too big to copy".into());
    }
    match serde_json::from_str::<serde_json::Value>(json) {
        Ok(serde_json::Value::Object(_)) => {}
        _ => return Err("The state to copy is not a JSON object".into()),
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // Same millisecond (or a clock that went back): the next free sequence number, so a copy is never overwritten.
    let ms = now_ms % 10_000_000_000_000;
    let path = (0..100)
        .map(|n| dir.join(format!("state-{ms:013}-{n:02}.json")))
        .find(|p| !p.exists())
        .ok_or_else(|| "Too many safety copies in the same millisecond".to_string())?;
    let tmp = path.with_extension("json.tmp");
    if let Err(e) = std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, &path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    prune_safety_copies(dir, &path, keep);
    Ok(path)
}

/// Deletes the oldest safety copies so `keep` remain, never `newest` (the one just written: a clock that went back or a
/// future-dated file must not make it the "oldest"). Names sort by time (fixed width). Best effort: the new copy is already
/// written, so a folder that can't be listed or a file that can't be deleted is left as it is.
fn prune_safety_copies(dir: &std::path::Path, newest: &std::path::Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let newest_name = newest.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let mut others: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_safety_copy_name(n) && n != newest_name)
        .collect();
    others.sort();
    let room = keep.saturating_sub(1);
    if others.len() > room {
        for old in &others[..others.len() - room] {
            let _ = std::fs::remove_file(dir.join(old));
        }
    }
}

/// Safety copy of the state before a backup import changes it: `<data dir>\backups\state-….json`, the newest
/// `SAFETY_COPIES_KEPT` kept. The frontend sends the state it has in memory (what `state.json` is about to hold), faithfully:
/// as sensitive as `state.json`, next to it. Vault secrets are never in the state.
#[tauri::command]
pub fn state_safety_copy(app: AppHandle, json: String) -> Result<String, String> {
    let dir = base_dir(&app)?.join("backups");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    write_safety_copy(&dir, &json, now, SAFETY_COPIES_KEPT).map(|p| p.to_string_lossy().into_owned())
}

/// Folder where the state is stored (`state.json`).
#[tauri::command]
pub fn data_dir(app: AppHandle) -> Result<String, String> {
    base_dir(&app).map(|d| d.to_string_lossy().into_owned())
}

/// Opens the data folder in the file explorer (no shell in between).
#[tauri::command]
pub fn open_data_dir(app: AppHandle) -> Result<(), String> {
    let dir = base_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe").arg(&dir).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(&dir).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

/// Comparable form of a Windows path: forward slashes, no trailing slash, case-insensitive.
fn norm_dir(p: &str) -> String {
    p.trim().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// Is `dir` the folder of one of the accounts in the saved state (`accounts[].dir`)?
pub(crate) fn is_account_dir(state_json: &str, dir: &str) -> bool {
    let want = norm_dir(dir);
    if want.is_empty() {
        return false;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(state_json) else { return false };
    v.get("accounts")
        .and_then(|a| a.as_array())
        .map(|list| list.iter().filter_map(|a| a.get("dir")?.as_str()).any(|d| norm_dir(d) == want))
        .unwrap_or(false)
}

/// Opens an account's folder in the file explorer. Only a folder that is the `dir` of a saved account is accepted
/// (no arbitrary paths from the UI) and it must exist; no shell in between.
#[tauri::command]
pub fn open_account_dir(app: AppHandle, dir: String) -> Result<(), String> {
    let state = std::fs::read_to_string(state_path(&app)?).map_err(|e| e.to_string())?;
    if !is_account_dir(&state, &dir) {
        return Err("That folder is not an account folder".into());
    }
    let path = PathBuf::from(dir.trim());
    if !path.is_absolute() || !path.is_dir() {
        return Err("The folder does not exist".into());
    }
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe").arg(&path).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(&path).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        is_account_dir, is_safety_copy_name, list_generations, load_from, norm_dir, quarantine_into, restore_into, save_into, without_host_secret_flags,
        write_safety_copy, Loaded, SaveOrder, DAMAGED_KEPT, GENERATIONS_KEPT,
    };
    use std::path::PathBuf;

    /// The shutdown's seal (lifecycle.rs): a save after it is refused; one admitted before it is waited for.
    #[test]
    fn the_seal_refuses_new_saves_and_waits_for_admitted_ones() {
        use super::{Gate, SEALED_ERR};
        let g = Gate::new();
        let held = g.enter().expect("open before the seal");
        let t0 = std::time::Instant::now();
        std::thread::scope(|sc| {
            sc.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(200));
                drop(held);
            });
            g.seal(std::time::Duration::from_secs(5));
            assert!(t0.elapsed() >= std::time::Duration::from_millis(150), "the seal did not wait for the save on its way");
        });
        assert_eq!(g.enter().err().as_deref(), Some(SEALED_ERR));
        assert_eq!(g.pending.load(std::sync::atomic::Ordering::SeqCst), 0, "a refused save is not left counted");
        // Bounded: a save that never ends does not hold the exit.
        let g2 = Gate::new();
        let _stuck = g2.enter().unwrap();
        let t1 = std::time::Instant::now();
        g2.seal(std::time::Duration::from_millis(100));
        assert!(t1.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn an_empty_or_missing_variable_changes_nothing() {
        let def = PathBuf::from(r"C:\Users\me\AppData\Roaming\dev.orchestra.app");
        for v in [None, Some("")] {
            let (i, _) = crate::instance::resolve(None, v, Some(&def), &Default::default(), "abcdef").unwrap();
            assert_eq!(i.data_dir(&def), def);
        }
    }

    #[test]
    fn a_set_path_is_used_as_is() {
        let p = r"E:\tmp\orch isolated (1)";
        let def = PathBuf::from(r"C:\x\dev.orchestra.app");
        let (i, _) = crate::instance::resolve(None, Some(p), Some(&def), &Default::default(), "abcdef").unwrap();
        assert_eq!(i.data_dir(&def), PathBuf::from(p));
    }

    const STATE: &str = r#"{"accounts":[{"id":"a","dir":"C:\\Users\\me\\.claude"},{"id":"b","dir":"C:\\Users\\me\\.codex-work\\"}]}"#;

    #[test]
    fn only_a_saved_account_folder_is_opened() {
        assert!(is_account_dir(STATE, r"C:\Users\me\.claude"));
        assert!(is_account_dir(STATE, "c:/users/ME/.claude/"));
        assert!(is_account_dir(STATE, r"C:\Users\me\.codex-work"));
        assert!(!is_account_dir(STATE, r"C:\Users\me"));
        assert!(!is_account_dir(STATE, r"C:\Windows\System32"));
        assert!(!is_account_dir(STATE, r"C:\Users\me\.claude\..\.."));
        assert!(!is_account_dir(STATE, ""));
        assert!(!is_account_dir("no es json", r"C:\Users\me\.claude"));
        assert!(!is_account_dir("{}", r"C:\Users\me\.claude"));
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("orch-safety-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn names(dir: &std::path::Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }

    #[test]
    fn a_safety_copy_holds_the_state_and_only_the_newest_ones_stay() {
        let dir = scratch("keep");
        let first = write_safety_copy(&dir, r#"{"n":0}"#, 1_000, 5).unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), r#"{"n":0}"#);
        // Something of the user's in the same folder is never pruned.
        std::fs::write(dir.join("mine.json"), "{}").unwrap();
        std::fs::write(dir.join("state-notes.json"), "{}").unwrap();
        for i in 1..8u128 {
            write_safety_copy(&dir, &format!(r#"{{"n":{i}}}"#), 1_000 + i, 5).unwrap();
        }
        let copies: Vec<String> = names(&dir).into_iter().filter(|n| is_safety_copy_name(n)).collect();
        assert_eq!(copies.len(), 5);
        assert_eq!(copies[0], "state-0000000001003-00.json"); // the 3 oldest were deleted
        assert_eq!(copies[4], "state-0000000001007-00.json");
        assert!(dir.join("mine.json").exists() && dir.join("state-notes.json").exists());
        assert!(!names(&dir).iter().any(|n| n.ends_with(".tmp")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copies_in_the_same_millisecond_never_overwrite_each_other() {
        let dir = scratch("same");
        let a = write_safety_copy(&dir, r#"{"a":1}"#, 42, 5).unwrap();
        let b = write_safety_copy(&dir, r#"{"b":2}"#, 42, 5).unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), r#"{"a":1}"#);
        assert_eq!(std::fs::read_to_string(&b).unwrap(), r#"{"b":2}"#);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_copy_just_written_survives_even_if_its_name_sorts_first() {
        let dir = scratch("clock");
        for i in 0..5u128 {
            write_safety_copy(&dir, r#"{"later":1}"#, 9_000_000 + i, 5).unwrap();
        }
        // The clock went back: the new copy has the smallest name, but it is the one that stays.
        let new = write_safety_copy(&dir, r#"{"now":1}"#, 5, 5).unwrap();
        assert!(new.exists());
        let copies: Vec<String> = names(&dir).into_iter().filter(|n| is_safety_copy_name(n)).collect();
        assert_eq!(copies.len(), 5);
        assert!(copies.contains(&"state-0000000000005-00.json".to_string()));
        assert!(!copies.contains(&"state-0000009000000-00.json".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_safety_copy_refuses_what_is_not_a_state() {
        let dir = scratch("bad");
        assert!(write_safety_copy(&dir, "not json", 1, 5).is_err());
        assert!(write_safety_copy(&dir, "[1,2]", 1, 5).is_err());
        assert!(write_safety_copy(&dir, "\"x\"", 1, 5).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_copies_own_names_are_recognized() {
        assert!(is_safety_copy_name("state-0000000001000-00.json"));
        assert!(!is_safety_copy_name("state.json"));
        assert!(!is_safety_copy_name("state-0000000001000-00.json.tmp"));
        assert!(!is_safety_copy_name("state-000000000100a-00.json"));
        assert!(!is_safety_copy_name("state-0000000001000_00.json"));
        assert!(!is_safety_copy_name("state-0000000001000-000.json"));
        assert!(!is_safety_copy_name("orchestra-backup-2026-01-01.json"));
    }

    fn read(p: &std::path::Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    const MIN: u128 = 60 * 1000;

    #[test]
    fn saves_are_atomic_checked_and_leave_no_temp_file() {
        let dir = scratch("save");
        let mut o = SaveOrder::default();
        assert!(save_into(&dir, r#"{"n":1}"#, None, 1_000, &mut o).unwrap());
        assert_eq!(read(&dir.join("state.json")), r#"{"n":1}"#);
        // What is not a state never replaces it.
        assert!(save_into(&dir, "{broken", None, 1_001, &mut o).is_err());
        assert!(save_into(&dir, "[1]", None, 1_002, &mut o).is_err());
        assert_eq!(read(&dir.join("state.json")), r#"{"n":1}"#);
        assert!(!names(&dir).iter().any(|n| n.ends_with(".tmp")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_late_older_snapshot_never_replaces_a_newer_one() {
        let dir = scratch("order");
        let mut o = SaveOrder::default();
        o.begin("page-a".into());
        assert!(save_into(&dir, r#"{"n":2}"#, Some(("page-a", 2)), 1, &mut o).unwrap());
        // The unload save (seq 2) went first; the in-flight one (seq 1) arrives after it: dropped.
        assert!(!save_into(&dir, r#"{"n":1}"#, Some(("page-a", 1)), 2, &mut o).unwrap());
        assert!(!save_into(&dir, r#"{"n":2}"#, Some(("page-a", 2)), 3, &mut o).unwrap());
        assert_eq!(read(&dir.join("state.json")), r#"{"n":2}"#);
        // A write that fails on disk does not move the mark: an older snapshot still in flight is written after it.
        std::fs::remove_file(dir.join("state.json")).unwrap();
        std::fs::create_dir(dir.join("state.json")).unwrap(); // the rename over it fails
        assert!(save_into(&dir, r#"{"n":9}"#, Some(("page-a", 9)), 4, &mut o).is_err());
        std::fs::remove_dir(dir.join("state.json")).unwrap();
        assert!(save_into(&dir, r#"{"n":3}"#, Some(("page-a", 3)), 5, &mut o).unwrap());
        assert_eq!(read(&dir.join("state.json")), r#"{"n":3}"#);
        assert!(!names(&dir).iter().any(|n| n.ends_with(".tmp")), "the failed write left no temp file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn after_a_reload_only_the_new_page_writes() {
        let dir = scratch("reload");
        let mut o = SaveOrder::default();
        o.begin("old".into());
        assert!(save_into(&dir, r#"{"page":"old"}"#, Some(("old", 5)), 1, &mut o).unwrap());
        // The page reloads: its load registers the new epoch and starts its count again.
        o.begin("new".into());
        assert!(save_into(&dir, r#"{"page":"new"}"#, Some(("new", 1)), 2, &mut o).unwrap());
        // The old page's unload save lands late: never over what the new page read and builds on, and an error (never a false
        // "saved" for a page that is still alive).
        assert_eq!(save_into(&dir, r#"{"page":"old-late"}"#, Some(("old", 6)), 3, &mut o), Err(super::STALE_PAGE.to_string()));
        assert_eq!(read(&dir.join("state.json")), r#"{"page":"new"}"#);
        // Registering the same epoch again (a Retry in the recovery dialog) keeps its count.
        o.begin("new".into());
        assert!(!save_into(&dir, r#"{"page":"new-old"}"#, Some(("new", 1)), 4, &mut o).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_previous_valid_state_is_kept_as_a_generation_with_bounded_retention() {
        let dir = scratch("gen");
        let rec = dir.join("recovery");
        let mut o = SaveOrder::default();
        // No state.json yet: nothing to keep.
        save_into(&dir, r#"{"run":1}"#, None, 10 * MIN, &mut o).unwrap();
        assert!(list_generations(&dir).is_empty());
        // No generation yet and a valid state.json: the next save keeps one at once.
        save_into(&dir, r#"{"run":1,"x":1}"#, None, 11 * MIN, &mut o).unwrap();
        assert_eq!(list_generations(&dir).len(), 1);
        // Same run, soon after: no new generation.
        save_into(&dir, r#"{"run":1,"x":2}"#, None, 12 * MIN, &mut o).unwrap();
        assert_eq!(list_generations(&dir).len(), 1);
        // A quick restart (newest generation under 5 minutes old): not yet. A crash loop can't push the good ones out.
        let mut o = SaveOrder::default();
        save_into(&dir, r#"{"run":2}"#, None, 13 * MIN, &mut o).unwrap();
        assert_eq!(list_generations(&dir).len(), 1);
        // A later run: its first save keeps what the previous run left.
        let mut o = SaveOrder::default();
        save_into(&dir, r#"{"run":3}"#, None, 30 * MIN, &mut o).unwrap();
        assert_eq!(list_generations(&dir).len(), 2);
        assert!(list_generations(&dir).iter().any(|g| read(&rec.join(&g.name)) == r#"{"run":2}"#));
        // Restarting without changes does not push older generations out (same bytes as the newest).
        let mut o = SaveOrder::default();
        save_into(&dir, r#"{"run":3}"#, None, 40 * MIN, &mut o).unwrap();
        let mut o = SaveOrder::default();
        save_into(&dir, r#"{"run":3}"#, None, 50 * MIN, &mut o).unwrap();
        assert_eq!(list_generations(&dir).len(), 3);
        let mut o = SaveOrder::default();
        save_into(&dir, r#"{"run":3}"#, None, 60 * MIN, &mut o).unwrap();
        assert_eq!(list_generations(&dir).len(), 3, "the same state is not copied twice");
        // While it runs: a new one every 30 minutes at most, the newest GENERATIONS_KEPT kept.
        for i in 1..=8u128 {
            save_into(&dir, &format!(r#"{{"tick":{i}}}"#), None, 60 * MIN + i * 30 * MIN, &mut o).unwrap();
        }
        let gens = names(&rec).into_iter().filter(|n| n.starts_with("state-")).collect::<Vec<_>>();
        assert_eq!(gens.len(), GENERATIONS_KEPT, "bounded");
        assert_eq!(read(&rec.join(gens.last().unwrap())), r#"{"tick":7}"#, "the state before the last save");
        // A damaged state.json, or one the page would not load (a newer format, workspaces without panes), is never kept as a
        // "valid" generation: the recovery dialog must not offer what leads straight back to it.
        for bad in ["{garbage", r#"{"version":2,"workspaces":[]}"#, r#"{"workspaces":[{"id":"w"}]}"#, r#"{"workspaces":"x"}"#] {
            std::fs::write(dir.join("state.json"), bad).unwrap();
            let mut o = SaveOrder::default();
            save_into(&dir, r#"{"fresh":1}"#, None, 1_000 * MIN, &mut o).unwrap();
            assert!(names(&rec).iter().all(|n| read(&rec.join(n)) != bad), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_generation_dated_in_the_future_waits_for_the_clock_instead_of_rotating_every_run() {
        let dir = scratch("future");
        let rec = dir.join("recovery");
        write_safety_copy(&rec, r#"{"from":"future"}"#, 500 * MIN, GENERATIONS_KEPT).unwrap();
        std::fs::write(dir.join("state.json"), r#"{"now":1}"#).unwrap();
        for run in 0..3u128 {
            let mut o = SaveOrder::default();
            save_into(&dir, &format!(r#"{{"now":{}}}"#, run + 2), None, 100 * MIN + run * 10 * MIN, &mut o).unwrap();
        }
        assert_eq!(list_generations(&dir).len(), 1, "the clock went back: no new generation each run");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_state_is_copied_aside_byte_for_byte_once_and_bounded() {
        let dir = scratch("quarantine");
        assert!(quarantine_into(&dir, 1, false).unwrap().is_none(), "no state.json: nothing to keep");
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = b"{\"workspaces\": [tru\xff";
        std::fs::write(dir.join("state.json"), bytes).unwrap();
        let to = quarantine_into(&dir, 1, false).unwrap().unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), bytes);
        assert_eq!(std::fs::read(dir.join("state.json")).unwrap(), bytes, "a copy: state.json stays until a save replaces it");
        // The same bytes again (a second recovery attempt): not copied twice, so older damaged copies are not pushed out.
        assert_eq!(quarantine_into(&dir, 2, false).unwrap().unwrap(), to);
        for i in 3..12u128 {
            std::fs::write(dir.join("state.json"), format!("bad {i}")).unwrap();
            quarantine_into(&dir, i, false).unwrap();
        }
        let damaged: Vec<String> = names(&dir.join("recovery")).into_iter().filter(|n| n.starts_with("damaged-")).collect();
        assert_eq!(damaged.len(), DAMAGED_KEPT);
        assert_eq!(read(&dir.join("recovery").join(damaged.last().unwrap())), "bad 11");
        // Moved (a state that loads but makes the start fail): state.json is gone, its bytes are kept, and as a loadable state
        // it is also a generation the recovery dialog can bring back.
        std::fs::write(dir.join("state.json"), r#"{"crashes":1}"#).unwrap();
        let moved = quarantine_into(&dir, 50, true).unwrap().unwrap();
        assert!(!dir.join("state.json").exists());
        assert_eq!(read(&moved), r#"{"crashes":1}"#);
        let gens = list_generations(&dir);
        assert_eq!(gens.len(), 1);
        assert_eq!(read(&dir.join("recovery").join(&gens[0].name)), r#"{"crashes":1}"#);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restoring_keeps_the_damaged_file_never_leaves_no_state_and_refuses_other_names() {
        let dir = scratch("restore");
        let rec = dir.join("recovery");
        let g = write_safety_copy(&rec, r#"{"good":1}"#, 5_000, GENERATIONS_KEPT).unwrap();
        let name = g.file_name().unwrap().to_str().unwrap().to_string();
        // A pre-import safety copy can be restored too.
        let b = write_safety_copy(&dir.join("backups"), r#"{"backup":1}"#, 4_000, 5).unwrap();
        let bname = b.file_name().unwrap().to_str().unwrap().to_string();
        let listed = list_generations(&dir);
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().any(|g| g.folder == "backups" && g.name == bname));
        std::fs::write(dir.join("state.json"), "{damaged").unwrap();
        assert_eq!(restore_into(&dir, "recovery", &name, 6_000).unwrap(), r#"{"good":1}"#);
        assert_eq!(read(&dir.join("state.json")), r#"{"good":1}"#);
        let damaged: Vec<String> = names(&rec).into_iter().filter(|n| n.starts_with("damaged-")).collect();
        assert_eq!(damaged.len(), 1);
        assert_eq!(read(&rec.join(&damaged[0])), "{damaged");
        assert_eq!(restore_into(&dir, "backups", &bname, 6_500).unwrap(), r#"{"backup":1}"#);
        // Only a saved state's own name in one of the two folders, never a path.
        for (f, bad) in [
            ("recovery", "..\\state.json"),
            ("recovery", "../state.json"),
            ("recovery", "damaged-0000000006000-00.json"),
            ("recovery", "state.json"),
            ("..", &name),
            ("", &name),
            ("recovery\\..", &name),
        ] {
            assert!(restore_into(&dir, f, bad, 7_000).is_err(), "{f}/{bad}");
        }
        // Valid states elsewhere (another folder, the data folder itself) are never restored either.
        let other = write_safety_copy(&dir.join("other"), r#"{"other":1}"#, 8_000, 5).unwrap();
        let oname = other.file_name().unwrap().to_str().unwrap().to_string();
        std::fs::copy(&other, dir.join(&oname)).unwrap();
        for f in ["other", "", "."] {
            assert!(restore_into(&dir, f, &oname, 8_500).is_err(), "folder {f:?}");
        }
        assert_eq!(read(&dir.join("state.json")), r#"{"backup":1}"#);
        // A saved copy that is not a state is refused before anything moves.
        std::fs::write(rec.join("state-0000000009000-00.json"), "nope").unwrap();
        assert!(restore_into(&dir, "recovery", "state-0000000009000-00.json", 9_500).is_err());
        assert_eq!(read(&dir.join("state.json")), r#"{"backup":1}"#);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_restored_state_never_pairs_a_newer_host_secret_with_an_older_address() {
        let dir = scratch("scrub");
        let rec = dir.join("recovery");
        let old = r#"{"hosts":[{"id":"h1","host":"old.example","authMethod":"password","hasPassword":true},{"id":"h2","host":"k","hasPassphrase":true,"agentAccess":"read"},{"id":"h3","host":"plain"}],"accounts":[{"id":"a","hasToken":true}]}"#;
        let g = write_safety_copy(&rec, old, 5_000, GENERATIONS_KEPT).unwrap();
        std::fs::write(dir.join("state.json"), "{damaged").unwrap();
        let restored = restore_into(&dir, "recovery", g.file_name().unwrap().to_str().unwrap(), 6_000).unwrap();
        for text in [restored, read(&dir.join("state.json"))] {
            let v: serde_json::Value = serde_json::from_str(&text).unwrap();
            for h in v["hosts"].as_array().unwrap() {
                assert!(h.get("hasPassword").is_none() && h.get("hasPassphrase").is_none(), "{h}");
            }
            // Everything else stays (an account token is keyed by account, not by address; startup checks it exists).
            assert_eq!(v["hosts"][0]["host"], "old.example");
            assert_eq!(v["hosts"][1]["agentAccess"], "read");
            assert_eq!(v["accounts"][0]["hasToken"], true);
        }
        assert_eq!(without_host_secret_flags(r#"{"hosts":[{"id":"x"}]}"#).unwrap(), (r#"{"hosts":[{"id":"x"}]}"#.to_string(), 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loading_tells_missing_text_and_damaged_bytes_apart() {
        let dir = scratch("load");
        assert_eq!(load_from(&dir), Loaded::Missing);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("state.json"), "{not json but text").unwrap();
        assert_eq!(load_from(&dir), Loaded::Ok { json: "{not json but text".into() });
        std::fs::write(dir.join("state.json"), b"\xff\xfe{").unwrap();
        assert!(matches!(load_from(&dir), Loaded::Damaged { .. }));
        // A folder where the file should be: an I/O error, not "missing" (never a silent fresh start).
        std::fs::remove_file(dir.join("state.json")).unwrap();
        std::fs::create_dir_all(dir.join("state.json")).unwrap();
        assert!(matches!(load_from(&dir), Loaded::Unreadable { .. }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalization_strips_trailing_slash_and_case() {
        assert_eq!(norm_dir(" C:/A/B/ "), r"c:\a\b");
    }
}
