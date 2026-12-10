//! Local side of `upload_file` / `download_file`: which local paths an agent may read or write.
//!
//! An agent is an untrusted caller, so the local path goes through two gates:
//! 1. Lexical: absolute drive path (`X:\...`), no `..` or `.` components, no UNC or device prefix (`\\server`, `\\?\`),
//!    no alternate data stream (`:` after the drive), no control characters, no trailing dot/space, no reserved names.
//! 2. Real: the path (or, for a download target that does not exist yet, its parent) is resolved with
//!    `canonicalize`, which follows symlinks AND junctions. The resolved path must be inside an allowed root and outside
//!    every denied folder (credentials, the vault's keys, AppData, Orchestra's own data, system folders), and none of its
//!    components may be a known credential folder (`.ssh`, `.claude*`, `.aws`...). Roots and denied folders are
//!    canonicalized too, so `\\?\E:\x` is compared with `\\?\E:\x` (case-insensitive, Windows).

use std::path::{Component, Path, PathBuf, Prefix};

/// Folder names that hold credentials wherever they are.
const DENY_NAMES: [&str; 13] =
    [".ssh", ".gnupg", ".aws", ".azure", ".kube", ".docker", ".codex", ".gemini", ".git-credentials", ".netrc", ".pgpass", ".vault-token", ".npmrc"];
/// Name prefixes that hold credentials: the account folders of every agent kind (`.claude`, `.claude-work`,
/// `.antigravity-x`, `.codex-work`, `.opencode-x`, `.copilot-x`, `.qwen-x`).
const DENY_PREFIXES: [&str; 6] = [".claude", ".antigravity", ".codex", ".opencode", ".copilot", ".qwen"];
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5",
    "LPT6", "LPT7", "LPT8", "LPT9",
];
pub const MAX_LOCAL_PATH: usize = 1024;

/// Where agents may read and write, already resolved by the caller (`Policy::resolve`).
#[derive(Debug, Clone, Default)]
pub struct Policy {
    pub roots: Vec<PathBuf>,
    pub deny: Vec<PathBuf>,
}

/// Lowercase string form of a resolved path, for prefix comparisons that ignore case (Windows).
fn key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\");
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string();
    s.trim_end_matches('\\').to_lowercase()
}

fn inside(p: &str, dir: &str) -> bool {
    p == dir || (p.starts_with(dir) && p.as_bytes().get(dir.len()) == Some(&b'\\'))
}

pub(crate) fn denied_name(name: &str) -> bool {
    let n = name.to_lowercase();
    DENY_NAMES.contains(&n.as_str()) || DENY_PREFIXES.iter().any(|p| n.starts_with(p))
}

/// Gate 1, pure: the raw string an agent sent.
pub fn lexical(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() {
        return Err("'local_path' must not be empty".into());
    }
    if raw.len() > MAX_LOCAL_PATH {
        return Err("'local_path' is too long".into());
    }
    if raw.chars().any(|c| c.is_control()) {
        return Err("'local_path' contains control characters".into());
    }
    let norm = raw.replace('/', "\\");
    if norm.starts_with("\\\\") {
        return Err("'local_path' must be a local drive path (no UNC or device paths)".into());
    }
    let b = norm.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
        return Err("'local_path' must be absolute, like E:\\folder\\file".into());
    }
    if norm[2..].contains(':') {
        return Err("'local_path' must not name an alternate data stream (':')".into());
    }
    if norm.chars().any(|c| "<>\"|?*".contains(c)) {
        return Err("'local_path' contains characters Windows does not allow".into());
    }
    for part in norm[3..].split('\\') {
        if part.is_empty() {
            continue;
        }
        if part == "." || part == ".." {
            return Err("'local_path' must not contain '.' or '..'".into());
        }
        if part.ends_with('.') || part.ends_with(' ') {
            return Err("'local_path' components must not end with a dot or a space".into());
        }
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        if RESERVED.contains(&stem.as_str()) {
            return Err("'local_path' uses a reserved Windows device name".into());
        }
    }
    let p = PathBuf::from(&norm);
    // Defence in depth: what std parses must agree (a drive prefix, no parent components).
    let mut comps = p.components();
    match comps.next() {
        Some(Component::Prefix(pre)) if matches!(pre.kind(), Prefix::Disk(_)) => {}
        _ => return Err("'local_path' must be absolute, like E:\\folder\\file".into()),
    }
    if p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return Err("'local_path' must not contain '.' or '..'".into());
    }
    Ok(p)
}

impl Policy {
    /// Canonicalizes roots and denied folders (those that do not exist are dropped: nothing can be inside them).
    pub fn resolve(roots: &[PathBuf], deny: &[PathBuf]) -> Policy {
        let canon = |v: &[PathBuf]| v.iter().filter_map(|p| std::fs::canonicalize(p).ok()).collect::<Vec<_>>();
        Policy { roots: canon(roots), deny: canon(deny) }
    }

    /// Gate 2 on an already resolved path.
    pub fn check_resolved(&self, real: &Path) -> Result<(), String> {
        let k = key(real);
        let raw = real.to_string_lossy();
        let shown = raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_string();
        if self.deny.iter().any(|d| inside(&k, &key(d))) {
            return Err(format!("'{shown}' is in a protected folder (credentials, app data or system): agents may not transfer it"));
        }
        let comps: Vec<String> = real
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        if comps.iter().any(|c| denied_name(c)) {
            return Err(format!("'{shown}' is inside a credentials folder: agents may not transfer it"));
        }
        if !self.roots.iter().any(|r| inside(&k, &key(r))) {
            return Err(format!(
                "'{shown}' is outside the folders agents may use for transfers (allowed roots: {})",
                self.roots.iter().map(|r| key(r)).collect::<Vec<_>>().join(", ")
            ));
        }
        Ok(())
    }

    /// Source of an upload: must exist, be a regular file and resolve inside the roots.
    pub fn source(&self, raw: &str) -> Result<(PathBuf, u64), String> {
        let p = lexical(raw)?;
        let real = std::fs::canonicalize(&p).map_err(|_| format!("local file not found: {}", p.display()))?;
        self.check_resolved(&real)?;
        let md = std::fs::metadata(&real).map_err(|e| format!("{}: {e}", p.display()))?;
        if !md.is_file() {
            return Err("'local_path' must be a file (to send a folder, pack it first, e.g. tar or a git bundle)".into());
        }
        Ok((real, md.len()))
    }

    /// Target of a download: the parent must exist and resolve inside the roots; the file itself is checked by name and,
    /// if it already exists, must be a plain file (not a link or junction) and `overwrite` must be set.
    pub fn target(&self, raw: &str, overwrite: bool) -> Result<PathBuf, String> {
        let p = lexical(raw)?;
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("'local_path' must name a file")?;
        let parent = p.parent().ok_or("'local_path' must name a file")?;
        let real_parent = std::fs::canonicalize(parent).map_err(|_| format!("local folder not found: {} (create it first)", parent.display()))?;
        if !real_parent.is_dir() {
            return Err(format!("not a folder: {}", parent.display()));
        }
        let real = real_parent.join(&name);
        self.check_resolved(&real)?;
        match std::fs::symlink_metadata(&real) {
            Ok(md) => {
                if is_link(&md) {
                    return Err("'local_path' exists and is a link or junction: refusing to write through it".into());
                }
                if md.is_dir() {
                    return Err("'local_path' is an existing folder: give the full file path".into());
                }
                if !overwrite {
                    return Err("'local_path' already exists: pass overwrite: true to replace it".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", p.display())),
        }
        Ok(real)
    }
}

#[cfg(windows)]
fn is_link(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    md.file_type().is_symlink() || md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_link(md: &std::fs::Metadata) -> bool {
    md.file_type().is_symlink()
}

/// Default allowed roots: every fixed, non-removable disk except the system drive, plus the user's Desktop, Documents
/// and Downloads. The user can replace the list in `<data>/mcp/host-ops.json` (`localRoots`).
pub fn default_roots() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_lowercase();
    let disks = sysinfo::Disks::new_with_refreshed_list();
    for d in disks.list() {
        let m = d.mount_point().to_path_buf();
        let ms = m.to_string_lossy().to_lowercase();
        if d.is_removable() || ms.starts_with(&sys) || ms.len() > 3 {
            continue;
        }
        v.push(m);
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let h = PathBuf::from(home);
        for sub in ["Desktop", "Documents", "Downloads"] {
            v.push(h.join(sub));
        }
    }
    v
}

/// Folders that are never transferable, whatever the roots say. `data_dir` = Orchestra's data folder.
pub fn default_deny(data_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let h = PathBuf::from(home);
        v.push(h.join("AppData"));
        v.push(h.join(".ssh"));
        // opencode keeps its sign-in outside its account folder.
        v.push(h.join(".local").join("share").join("opencode"));
        // Every agent account folder in the home (`.claude*`, `.codex*`, ...) is also caught by DENY_PREFIXES.
    }
    for var in ["APPDATA", "LOCALAPPDATA", "ProgramData", "ProgramFiles", "ProgramFiles(x86)", "SystemRoot", "windir"] {
        if let Some(p) = std::env::var_os(var) {
            v.push(PathBuf::from(p));
        }
    }
    if let Some(d) = data_dir {
        v.push(d.to_path_buf());
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_dir(tag: &str) -> PathBuf {
        // Not under %TEMP% (AppData is denied by default): next to the crate's target folder.
        let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("host-ops-tests").join(tag);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn lexical_rejects_relative_parent_unc_ads_and_reserved() {
        for bad in [
            "",
            "file.txt",
            "folder\\file",
            "\\folder\\file",
            "E:file",
            "E:\\a\\..\\b",
            "E:/a/../b",
            "E:\\a\\.\\b",
            "\\\\server\\share\\f",
            "//server/share/f",
            "\\\\?\\E:\\x",
            "\\\\.\\PhysicalDrive0",
            "E:\\a\\f.txt:secret",
            "E:\\a\\NUL",
            "E:\\a\\con.txt",
            "E:\\a\\f.",
            "E:\\a\\f ",
            "E:\\a\\f*",
            "E:\\a\\f\u{0}x",
            "E:\\a\nb",
        ] {
            assert!(lexical(bad).is_err(), "should reject {bad:?}");
        }
        for good in ["E:\\a\\b.txt", "e:/a/b.tar.gz", "C:\\Users\\x\\Downloads\\f", "E:\\"] {
            assert!(lexical(good).is_ok(), "should accept {good:?}");
        }
    }

    #[test]
    fn account_folders_of_every_agent_kind_are_credentials() {
        for n in [".claude", ".claude-work", ".antigravity-x", ".codex", ".codex-work", ".Codex-Work", ".opencode-x", ".copilot", ".copilot-x", ".qwen", ".qwen-x", ".gemini"] {
            assert!(denied_name(n), "{n} must be denied");
        }
        for n in ["codex", "opencode", "src", ".github", ".vscode", "qwen-notes"] {
            assert!(!denied_name(n), "{n} must not be denied");
        }
        if let Some(h) = std::env::var_os("USERPROFILE") {
            assert!(default_deny(None).contains(&PathBuf::from(h).join(".local").join("share").join("opencode")));
        }
    }

    #[test]
    fn policy_roots_deny_dirs_and_credential_names() {
        let d = fixture_dir("policy");
        let root = d.join("root");
        let secret = root.join("private");
        std::fs::create_dir_all(root.join(".ssh")).unwrap();
        std::fs::create_dir_all(root.join(".claude-work")).unwrap();
        std::fs::create_dir_all(&secret).unwrap();
        std::fs::create_dir_all(d.join("outside")).unwrap();
        for f in [root.join("ok.bin"), root.join(".ssh").join("id_ed25519"), root.join(".claude-work").join("x.json"), secret.join("k"), d.join("outside").join("o.bin")] {
            std::fs::write(&f, b"data").unwrap();
        }
        let pol = Policy::resolve(std::slice::from_ref(&root), std::slice::from_ref(&secret));
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let (real, size) = pol.source(&s(&root.join("ok.bin"))).unwrap();
        assert_eq!(size, 4);
        assert!(real.ends_with("ok.bin"));
        // Case changes do not get around the root check (Windows paths are case-insensitive).
        assert!(pol.source(&s(&root.join("OK.BIN"))).is_ok());
        assert!(pol.source(&s(&root.join(".ssh").join("id_ed25519"))).unwrap_err().contains("credentials"));
        assert!(pol.source(&s(&root.join(".claude-work").join("x.json"))).unwrap_err().contains("credentials"));
        assert!(pol.source(&s(&secret.join("k"))).unwrap_err().contains("protected"));
        assert!(pol.source(&s(&d.join("outside").join("o.bin"))).unwrap_err().contains("outside"));
        assert!(pol.source(&s(&root)).unwrap_err().contains("must be a file"));
        assert!(pol.source(&s(&root.join("missing.bin"))).unwrap_err().contains("not found"));
        // A sibling whose name starts like the root is NOT inside it.
        std::fs::create_dir_all(d.join("root2")).unwrap();
        std::fs::write(d.join("root2").join("f"), b"x").unwrap();
        assert!(pol.source(&s(&d.join("root2").join("f"))).unwrap_err().contains("outside"));
        // Download targets.
        assert!(pol.target(&s(&root.join("new.bin")), false).is_ok());
        assert!(pol.target(&s(&root.join("ok.bin")), false).unwrap_err().contains("already exists"));
        assert!(pol.target(&s(&root.join("ok.bin")), true).is_ok());
        assert!(pol.target(&s(&root.join(".ssh").join("authorized_keys")), true).unwrap_err().contains("credentials"));
        assert!(pol.target(&s(&root.join(".ssh")), true).is_err());
        assert!(pol.target(&s(&root.join("nodir").join("f")), false).unwrap_err().contains("not found"));
        assert!(pol.target(&s(&d.join("outside").join("n.bin")), false).unwrap_err().contains("outside"));
        assert!(pol.target(&s(&root), true).is_err());
    }

    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) {
        let st = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "mklink /J failed");
    }

    #[cfg(windows)]
    #[test]
    fn junction_escape_is_refused_both_ways() {
        let d = fixture_dir("junction");
        let root = d.join("root");
        let outside = d.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), b"s").unwrap();
        // root\escape -> outside (junction inside an allowed root pointing out of it).
        junction(&root.join("escape"), &outside);
        let pol = Policy::resolve(std::slice::from_ref(&root), &[]);
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let e = pol.source(&s(&root.join("escape").join("secret.txt"))).unwrap_err();
        assert!(e.contains("outside"), "{e}");
        let e = pol.target(&s(&root.join("escape").join("dropped.txt")), true).unwrap_err();
        assert!(e.contains("outside"), "{e}");
        // A junction that IS the target name is refused even when it points inside the roots.
        std::fs::create_dir_all(root.join("realdir")).unwrap();
        junction(&root.join("j2"), &root.join("realdir"));
        let e = pol.target(&s(&root.join("j2")), true).unwrap_err();
        assert!(e.contains("link or junction") || e.contains("folder"), "{e}");
        // A junction into a denied folder (resolved path is what counts).
        let deny = d.join("vault");
        std::fs::create_dir_all(&deny).unwrap();
        std::fs::write(deny.join("k"), b"k").unwrap();
        junction(&root.join("tovault"), &deny);
        let pol = Policy::resolve(&[root.clone(), d.clone()], std::slice::from_ref(&deny));
        let e = pol.source(&s(&root.join("tovault").join("k"))).unwrap_err();
        assert!(e.contains("protected"), "{e}");
    }

    #[test]
    fn defaults_deny_appdata_and_data_dir() {
        let data = PathBuf::from("E:\\orch-data");
        let deny = default_deny(Some(&data));
        assert!(deny.contains(&data));
        if let Some(h) = std::env::var_os("USERPROFILE") {
            assert!(deny.contains(&PathBuf::from(h).join("AppData")));
        }
        let roots = default_roots();
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_lowercase();
        assert!(!roots.iter().any(|r| r.to_string_lossy().to_lowercase().trim_end_matches('\\') == sys), "system drive root is not a default root");
    }
}
