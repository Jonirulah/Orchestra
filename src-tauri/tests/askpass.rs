//! Real askpass test: the Orchestra exe, launched the way `ssh` launches it
//! (a single argument = the prompt, ORCHESTRA_ASKPASS_* variables), returns the secret
//! stored in the Windows Credential Manager and nothing else.

use std::path::PathBuf;
use std::process::{Command, Stdio};

const SERVICE: &str = "dev.orchestra.app";

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_orchestra")
}

fn scratch_key(tag: &str, kind: &str) -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    format!("test:askpass-{tag}-{}-{n}:{kind}", std::process::id())
}

/// Test entry deleted on exit (also if the test fails).
struct Scratch(String);
impl Scratch {
    fn new(key: String, secret: &str) -> Self {
        keyring::Entry::new(SERVICE, &key).unwrap().set_password(secret).unwrap();
        Scratch(key)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = keyring::Entry::new(SERVICE, &self.0).and_then(|e| e.delete_credential());
    }
}

fn run_askpass(prompt: &str, key: &str) -> (i32, String) {
    // A child WITHOUT its own console or window: stdout through a pipe, like when ssh launches it.
    let out = Command::new(bin())
        .arg(prompt)
        .env("ORCHESTRA_ASKPASS_MODE", "1")
        .env("ORCHESTRA_ASKPASS_KEY", key)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(out.stderr.is_empty(), "the askpass must not write to stderr: {:?}", String::from_utf8_lossy(&out.stderr));
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn the_exe_prints_the_secret_on_stdout() {
    let secret = "S3cr3t with spaces & ñ \"quotes\" 123";
    let s = Scratch::new(scratch_key("pw", "password"), secret);
    let (code, stdout) = run_askpass("user@127.0.0.1's password: ", &s.0);
    assert_eq!(code, 0);
    assert_eq!(stdout.trim_end_matches(['\r', '\n']), secret);
    assert!(stdout.ends_with('\n'));
}

#[test]
fn passphrase_only_for_passphrase_prompts() {
    let s = Scratch::new(scratch_key("pp", "passphrase"), "secret-phrase");
    let (code, stdout) = run_askpass("Enter passphrase for key 'C:\\k\\id_ed25519': ", &s.0);
    assert_eq!((code, stdout.trim()), (0, "secret-phrase"));
    // NEGATIVE: a password prompt doesn't receive the passphrase.
    let (code, stdout) = run_askpass("user@host's password: ", &s.0);
    assert_eq!(code, 1);
    assert!(stdout.is_empty(), "must not print anything: {stdout:?}");
}

#[test]
fn negatives_leak_nothing() {
    let s = Scratch::new(scratch_key("neg", "password"), "do-not-leak");
    for prompt in [
        "Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
        "Verification code: ",
        "Enter passphrase for key 'x': ",
    ] {
        let (code, stdout) = run_askpass(prompt, &s.0);
        assert_eq!(code, 1, "{prompt}");
        assert!(stdout.is_empty(), "{prompt}: {stdout:?}");
    }
    // Missing key.
    let (code, stdout) = run_askpass("password: ", &scratch_key("none", "password"));
    assert_eq!((code, stdout.as_str()), (1, ""));
    // Without ORCHESTRA_ASKPASS_KEY.
    let out = Command::new(bin())
        .arg("password: ")
        .env("ORCHESTRA_ASKPASS_MODE", "1")
        .env_remove("ORCHESTRA_ASKPASS_KEY")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn also_with_the_explicit_argument() {
    let s = Scratch::new(scratch_key("flag", "password"), "with-flag");
    let out = Command::new(bin())
        .args(["--askpass", "Password: "])
        .env("ORCHESTRA_ASKPASS_KEY", &s.0)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "with-flag");
}

/// The production exe uses the GUI subsystem (`windows_subsystem = "windows"`): this test
/// builds a minimal program with THAT subsystem and the same way of writing (locked stdout,
/// write_all + flush) and checks that the parent's pipe receives the bytes.
#[test]
fn a_gui_subsystem_exe_writes_to_the_inherited_pipe() {
    let dir: PathBuf = std::env::temp_dir().join(format!("orch-gui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("gui.rs");
    std::fs::write(
        &src,
        r#"#![windows_subsystem = "windows"]
use std::io::Write;
fn main() {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(b"secret-gui\n");
    let _ = o.flush();
}
"#,
    )
    .unwrap();
    let exe = dir.join("gui.exe");
    let rc = Command::new("rustc")
        .args(["--edition", "2021", "-O", "-o"])
        .arg(&exe)
        .arg(&src)
        .output()
        .unwrap();
    assert!(rc.status.success(), "rustc: {}", String::from_utf8_lossy(&rc.stderr));
    // Check that it really is GUI: PE header, Subsystem = 2 (WINDOWS_GUI).
    let bytes = std::fs::read(&exe).unwrap();
    let pe = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
    let subsystem = u16::from_le_bytes(bytes[pe + 24 + 68..pe + 24 + 70].try_into().unwrap());
    assert_eq!(subsystem, 2, "the test exe is not GUI subsystem");
    let out = Command::new(&exe).stdin(Stdio::null()).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "secret-gui\n");
    let _ = std::fs::remove_dir_all(&dir);
}
