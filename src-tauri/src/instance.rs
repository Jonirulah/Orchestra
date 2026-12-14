//! Which Orchestra this process is: the normal one, or a separate instance (a QA copy, a test profile) that must not share
//! anything with it.
//!
//! - `ORCHESTRA_INSTANCE=<name>` names an instance: 1-32 characters `[a-z0-9-]` (case is ignored), starting with a letter or
//!   digit. `default` means the normal instance. Anything else is refused at startup (a typo must never fall back to the real
//!   profile).
//! - Without it, `ORCHESTRA_DATA_DIR` pointing anywhere but the normal data folder is an instance of its own. Its name is kept
//!   in that folder (`instance-name`), so it survives a moved folder or another drive letter:
//!   - a new, empty folder gets `<folder name>-<6 random hex>`;
//!   - a folder Orchestra already used before instances existed (it has a `state.json` and no `instance-name`) is a portable
//!     profile of the normal instance: it gets `default`, and keeps finding the secrets it saved under the normal vault name.
//! - The normal instance keeps every name it always had: data in `%APPDATA%\dev.orchestra.app`, vault service
//!   `dev.orchestra.app`, WebView2 data and caches in `%LOCALAPPDATA%\dev.orchestra.app`. Existing secrets are found.
//! - A named instance gets its own data folder (`ORCHESTRA_DATA_DIR`, or `%APPDATA%\dev.orchestra.app-<name>`), vault service
//!   (`dev.orchestra.app-<name>`), WebView2 profile and paste cache (inside its data folder) and single-instance lock
//!   (`single.rs`, a lock file in the data folder). Its name is shown in the window title, the tray tooltip and a badge.
//!
//! The helper processes this exe also runs as (ssh's askpass, agent hooks) have no Tauri handle: they inherit this process's
//! `ORCHESTRA_INSTANCE` / `ORCHESTRA_DATA_DIR` and resolve the same instance (the folder's name was saved by `init` before any
//! child existed). Nothing else is exported, so an Orchestra started from a pane with its own `ORCHESTRA_DATA_DIR` is resolved
//! from that folder (unless the parent itself was named by `ORCHESTRA_INSTANCE`, which the child inherits and which wins over
//! a folder). `pty.rs` puts this process's own values back over whatever a pane's environment rows say.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const IDENTIFIER: &str = "dev.orchestra.app";
pub const ENV_INSTANCE: &str = "ORCHESTRA_INSTANCE";
pub const ENV_DATA_DIR: &str = "ORCHESTRA_DATA_DIR";
/// File in a custom data folder that holds its instance name.
pub const MARKER: &str = "instance-name";
const DEFAULT_NAME: &str = "default";
const MAX_NAME: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    /// None = the normal instance.
    pub name: Option<String>,
    /// `ORCHESTRA_DATA_DIR`, when set.
    pub data_override: Option<PathBuf>,
}

/// A valid instance name, lowercased: 1-32 of `[a-z0-9-]`, starting with a letter or digit. None if it is not one.
pub fn valid_name(raw: &str) -> Option<String> {
    let n = raw.trim().to_ascii_lowercase();
    let ok = (1..=MAX_NAME).contains(&n.len())
        && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && n.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
    ok.then_some(n)
}

/// A folder name turned into the start of an instance name: `[a-z0-9-]`, at most 20 characters.
fn name_base(folder: &str) -> String {
    let s: String = folder
        .chars()
        .filter_map(|c| match c {
            'a'..='z' | '0'..='9' => Some(c),
            'A'..='Z' => Some(c.to_ascii_lowercase()),
            '-' | '_' | ' ' | '.' => Some('-'),
            _ => None,
        })
        .collect();
    let s: String = s.trim_matches('-').chars().take(20).collect();
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() { "data".into() } else { s }
}

/// A path as compared for "is this the normal folder": backslashes, no trailing separator, lowercase (Windows paths are
/// case-insensitive).
pub fn normalize_path(p: &Path) -> String {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let s = abs.to_string_lossy().replace('/', "\\");
    s.trim_end_matches('\\').to_lowercase()
}

/// Why the environment names no usable instance.
#[derive(Debug, PartialEq, Eq)]
pub enum Invalid {
    /// `ORCHESTRA_INSTANCE` is set to something that is not a valid name.
    Name(String),
    /// The `instance-name` file of the data folder holds something else than a valid name.
    Marker,
    /// A new data folder's name could not be saved in it.
    Unwritable,
}

/// What `resolve` found in a custom data folder (read by the caller).
#[derive(Debug, Clone, Default)]
pub struct FolderFacts {
    /// Contents of its `instance-name`, if the file exists.
    pub marker: Option<String>,
    /// It already holds a `state.json`.
    pub has_state: bool,
}

/// The pure decision. `default_data`: the normal data folder, when known. `fresh_suffix`: 6 random hex characters for a new
/// folder. Returns the instance and, when a new folder's name has to be saved, the text for its `instance-name`.
pub fn resolve(
    instance_env: Option<&str>,
    data_env: Option<&str>,
    default_data: Option<&Path>,
    folder: &FolderFacts,
    fresh_suffix: &str,
) -> Result<(Instance, Option<String>), Invalid> {
    let data_override = data_env.filter(|v| !v.trim().is_empty()).map(PathBuf::from);
    if let Some(raw) = instance_env.filter(|v| !v.trim().is_empty()) {
        let n = valid_name(raw).ok_or_else(|| Invalid::Name(raw.chars().take(64).collect()))?;
        let name = (n != DEFAULT_NAME).then_some(n);
        return Ok((Instance { name, data_override }, None));
    }
    let Some(dir) = data_override.as_deref() else { return Ok((Instance { name: None, data_override: None }, None)) };
    if default_data.is_some_and(|d| normalize_path(d) == normalize_path(dir)) {
        return Ok((Instance { name: None, data_override }, None));
    }
    let (n, write) = match &folder.marker {
        Some(m) => (valid_name(m).ok_or(Invalid::Marker)?, None),
        None if folder.has_state => (DEFAULT_NAME.to_string(), Some(DEFAULT_NAME.to_string())),
        None => {
            let base = name_base(dir.file_name().and_then(|n| n.to_str()).unwrap_or(""));
            let n = format!("{base}-{fresh_suffix}");
            (n.clone(), Some(n))
        }
    };
    let name = (n != DEFAULT_NAME).then_some(n);
    Ok((Instance { name, data_override }, write))
}

impl Instance {
    pub fn is_default(&self) -> bool {
        self.name.is_none()
    }

    /// Credential Manager service of this instance's vault. The normal one keeps exactly `dev.orchestra.app`.
    pub fn vault_service(&self) -> String {
        match &self.name {
            None => IDENTIFIER.to_string(),
            Some(n) => format!("{IDENTIFIER}-{n}"),
        }
    }

    /// The data folder: `ORCHESTRA_DATA_DIR`, or `<default>-<name>` next to the normal one, or the normal one.
    pub fn data_dir(&self, default: &Path) -> PathBuf {
        if let Some(d) = &self.data_override {
            return d.clone();
        }
        match &self.name {
            None => default.to_path_buf(),
            Some(n) => match (default.parent(), default.file_name()) {
                (Some(parent), Some(base)) => parent.join(format!("{}-{n}", base.to_string_lossy())),
                _ => default.to_path_buf(),
            },
        }
    }

    /// WebView2 profile of a named instance, inside its data folder. None for the normal one (Tauri's default).
    pub fn webview_dir(&self, default: &Path) -> Option<PathBuf> {
        self.name.as_ref().map(|_| self.data_dir(default).join("webview"))
    }
}

/// The normal data folder, computed the way Tauri's `app_data_dir` does (`dirs::data_dir()` + the identifier), so helper
/// processes without a Tauri handle get the same answer.
pub fn default_data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(IDENTIFIER))
}

static CURRENT: OnceLock<Instance> = OnceLock::new();

fn random_hex6() -> String {
    let mut b = [0u8; 3];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn folder_facts(dir: Option<&Path>) -> FolderFacts {
    let Some(dir) = dir else { return FolderFacts::default() };
    // Only a missing file means "no name yet". A file that cannot be read (locked, no permission, not UTF-8) is a damaged
    // marker: refusing to start beats silently joining the normal vault.
    let marker = match std::fs::read_to_string(dir.join(MARKER)) {
        Ok(s) => Some(s.chars().take(64).collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(String::from("\u{0}unreadable")),
    };
    FolderFacts { marker, has_state: dir.join("state.json").is_file() }
}

fn resolve_env(write_marker: bool) -> Result<Instance, Invalid> {
    let inst = std::env::var(ENV_INSTANCE).ok();
    let data = std::env::var(ENV_DATA_DIR).ok();
    let dir = data.as_deref().filter(|d| !d.trim().is_empty()).map(PathBuf::from);
    let facts = if inst.as_deref().is_some_and(|v| !v.trim().is_empty()) { FolderFacts::default() } else { folder_facts(dir.as_deref()) };
    let (i, write) = resolve(inst.as_deref(), data.as_deref(), default_data_dir().as_deref(), &facts, &random_hex6())?;
    if let (true, Some(text), Some(dir)) = (write_marker, write, dir) {
        // The helpers re-read this file: without it each would draw another random name (another vault service).
        // `create_new`: two first launches at once must agree on one name; the one that loses reads the winner's.
        use std::io::Write;
        std::fs::create_dir_all(&dir).map_err(|_| Invalid::Unwritable)?;
        match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(MARKER)) {
            Ok(mut f) => f.write_all(text.as_bytes()).map_err(|_| Invalid::Unwritable)?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return resolve_env(false),
            Err(_) => return Err(Invalid::Unwritable),
        }
    }
    Ok(i)
}

/// main(), once, before anything else: resolves the instance from the environment and saves a new custom folder's name.
/// Err = refuse to start. Nothing is exported: a child resolves the same instance from the same `ORCHESTRA_INSTANCE` /
/// `ORCHESTRA_DATA_DIR` and the saved name, and an Orchestra started from a pane with its own `ORCHESTRA_DATA_DIR` is
/// resolved from that folder, never forced onto this instance's name.
pub fn init() -> Result<&'static Instance, Invalid> {
    let i = resolve_env(true)?;
    Ok(CURRENT.get_or_init(|| i))
}

/// This process's instance (helpers resolve it from the environment they inherit; nothing is written).
pub fn current() -> &'static Instance {
    // A helper with an environment main would have refused: a service name no valid instance can have, so it reads nothing.
    CURRENT.get_or_init(|| resolve_env(false).unwrap_or(Instance { name: Some("!invalid".into()), data_override: None }))
}

/// This instance's data folder without a Tauri handle (helpers and the single-instance lock).
/// `ORCHESTRA_DATA_DIR` wins even when Windows gives no AppData folder.
pub fn data_dir() -> Option<PathBuf> {
    let inst = current();
    inst.data_override.clone().or_else(|| default_data_dir().map(|d| inst.data_dir(&d)))
}

/// What the page shows: the instance name (None for the normal one).
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceInfo {
    pub name: Option<String>,
}

#[tauri::command]
pub fn instance_info() -> InstanceInfo {
    InstanceInfo { name: current().name.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def() -> PathBuf {
        PathBuf::from(r"C:\Users\me\AppData\Roaming\dev.orchestra.app")
    }
    const NEW: FolderFacts = FolderFacts { marker: None, has_state: false };

    fn r(inst: Option<&str>, data: Option<&str>, f: &FolderFacts) -> (Instance, Option<String>) {
        resolve(inst, data, Some(&def()), f, "a1b2c3").unwrap()
    }

    #[test]
    fn nothing_set_is_the_normal_instance_with_its_exact_names() {
        let (i, w) = r(None, None, &NEW);
        assert!(i.is_default());
        assert_eq!(w, None);
        assert_eq!(i.vault_service(), "dev.orchestra.app");
        assert_eq!(i.data_dir(&def()), def());
        assert_eq!(i.webview_dir(&def()), None);
        // Empty values are "not set".
        assert!(r(Some(""), Some(""), &NEW).0.is_default());
        assert!(r(Some("  "), Some("   "), &NEW).0.is_default());
    }

    #[test]
    fn an_instance_name_isolates_everything() {
        let (i, w) = r(Some("QA"), None, &NEW);
        assert_eq!(w, None);
        assert_eq!(i.name.as_deref(), Some("qa"));
        assert_eq!(i.vault_service(), "dev.orchestra.app-qa");
        assert_eq!(i.data_dir(&def()), PathBuf::from(r"C:\Users\me\AppData\Roaming\dev.orchestra.app-qa"));
        assert_eq!(i.webview_dir(&def()), Some(PathBuf::from(r"C:\Users\me\AppData\Roaming\dev.orchestra.app-qa\webview")));
        // With a data folder too: that folder, same name, and the folder's own marker is not consulted.
        let marked = FolderFacts { marker: Some("other".into()), has_state: true };
        let (j, w) = r(Some("qa"), Some(r"D:\tmp\orch"), &marked);
        assert_eq!(w, None);
        assert_eq!(j.vault_service(), "dev.orchestra.app-qa");
        assert_eq!(j.data_dir(&def()), PathBuf::from(r"D:\tmp\orch"));
        assert_eq!(j.webview_dir(&def()), Some(PathBuf::from(r"D:\tmp\orch\webview")));
    }

    #[test]
    fn a_mistyped_name_is_refused_never_the_real_profile() {
        for bad in ["__", "ñ", "qa 1", "../x", "-qa", "a/b", "q\u{202e}a", &"a".repeat(33)] {
            let e = resolve(Some(bad), None, Some(&def()), &NEW, "a1b2c3");
            assert!(matches!(e, Err(Invalid::Name(_))), "{bad:?} accepted: {e:?}");
        }
        for good in ["qa", "QA", "qa-1", "1", "test-copy-2", &"a".repeat(32)] {
            assert!(resolve(Some(good), None, Some(&def()), &NEW, "x").is_ok(), "{good:?} refused");
        }
    }

    #[test]
    fn a_new_data_folder_is_its_own_instance_and_its_name_is_saved_in_it() {
        let (a, w) = r(None, Some(r"D:\tmp\Orch QA"), &NEW);
        assert_eq!(a.name.as_deref(), Some("orch-qa-a1b2c3"));
        assert_eq!(w.as_deref(), Some("orch-qa-a1b2c3"));
        assert_eq!(a.vault_service(), "dev.orchestra.app-orch-qa-a1b2c3");
        // Next start (or another drive letter, or a moved folder): the saved name, nothing written.
        let saved = FolderFacts { marker: Some("orch-qa-a1b2c3\n".into()), has_state: true };
        let (b, w) = r(None, Some(r"E:\moved\Orch QA"), &saved);
        assert_eq!(b.name, a.name);
        assert_eq!(w, None);
        // A root has no folder name.
        assert_eq!(r(None, Some(r"D:\"), &NEW).0.name.as_deref(), Some("data-a1b2c3"));
    }

    #[test]
    fn a_folder_used_before_instances_existed_keeps_the_normal_vault() {
        // A portable profile from an older version: state.json and no marker. Its saved secrets are under the normal name.
        let old = FolderFacts { marker: None, has_state: true };
        let (p, w) = r(None, Some(r"D:\portable\data"), &old);
        assert!(p.is_default());
        assert_eq!(w.as_deref(), Some("default"), "decided once, saved");
        assert_eq!(p.vault_service(), "dev.orchestra.app");
        assert_eq!(p.data_dir(&def()), PathBuf::from(r"D:\portable\data"));
        let later = FolderFacts { marker: Some("default".into()), has_state: true };
        assert!(r(None, Some(r"D:\portable\data"), &later).0.is_default());
        // A damaged marker refuses to start rather than guessing.
        let bad = FolderFacts { marker: Some("../../x".into()), has_state: true };
        assert_eq!(resolve(None, Some(r"D:\p"), Some(&def()), &bad, "x").unwrap_err(), Invalid::Marker);
    }

    #[test]
    fn the_normal_folder_given_explicitly_or_default_by_name_stays_the_normal_instance() {
        assert!(r(None, Some(r"c:\users\ME\appdata\roaming\DEV.ORCHESTRA.APP\"), &NEW).0.is_default());
        let (p, w) = r(Some("default"), Some(r"D:\portable\data"), &NEW);
        assert!(p.is_default());
        assert_eq!(w, None);
        assert_eq!(p.vault_service(), "dev.orchestra.app");
        assert_eq!(p.data_dir(&def()), PathBuf::from(r"D:\portable\data"));
    }

    #[test]
    fn folder_names_become_clean_name_starts() {
        assert_eq!(name_base("Orch QA"), "orch-qa");
        assert_eq!(name_base("my_test.copy"), "my-test-copy");
        assert_eq!(name_base("ñandú"), "and");
        assert_eq!(name_base("---"), "data");
        assert_eq!(name_base(&"x".repeat(50)).len(), 20);
        for raw in ["Orch QA", "..", "a b", "\u{202e}x", "data!"] {
            let n = format!("{}-a1b2c3", name_base(raw));
            assert!(valid_name(&n).is_some(), "{n}");
        }
    }

    #[test]
    fn a_marker_that_cannot_be_read_is_damaged_not_absent() {
        let d = std::env::temp_dir().join(format!("orch-inst-marker-{}", std::process::id()));
        std::fs::create_dir_all(d.join(MARKER)).unwrap(); // a folder where the file should be: reading fails, not NotFound
        std::fs::write(d.join("state.json"), "{}").unwrap();
        let f = folder_facts(Some(&d));
        assert!(f.marker.is_some(), "an unreadable marker must not count as missing");
        assert_eq!(resolve(None, Some(d.to_str().unwrap()), Some(&def()), &f, "x").unwrap_err(), Invalid::Marker);
        std::fs::remove_dir_all(&d).ok();
        let gone = std::env::temp_dir().join(format!("orch-inst-none-{}", std::process::id()));
        assert!(folder_facts(Some(&gone)).marker.is_none());
    }
}
