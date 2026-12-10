// sshroute.rs tests: the scan that decides whether `ssh -G` may run (on temp folders, paths passed in, no environment
// variables), and the reading of `ssh -G` output. The real ssh is run in geoip_tests.rs (`real_ssh_*`).
use super::*;

/// A fake home with `.ssh/config` and other files (relative path, bytes); returns the home.
fn home_with(tag: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let home = std::env::temp_dir().join(format!("orchestra-sshscan-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    for (rel, body) in files {
        let f = home.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, body).unwrap();
    }
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    home
}
/// The real layout: `~/.ssh/config` and a system file in `<home>/sys/ssh_config`.
fn paths(home: &Path) -> ConfigPaths {
    paths_for(home.to_path_buf(), None, home.join("sys").join("ssh_config"))
}
fn verdict(tag: &str, files: &[(&str, &[u8])]) -> Option<&'static str> {
    let home = home_with(tag, files);
    let v = scan(&paths(&home)).unsure;
    let _ = std::fs::remove_dir_all(&home);
    v
}
const EXEC: &[u8] = b"Match host x exec \"cmd /c exit 0\"\n    ProxyJump b\n";

#[test]
fn a_plain_config_is_safe_for_ssh_g() {
    let cfg = b"Host *.corp !DIRECT.corp\n    ProxyJump bastion\nMatch final host x\n    User me\nInclude conf.d/*.conf\n# Match exec \"commented out\"\n  \t# Match exec too\nCanonicalizeHostname no\n";
    assert_eq!(verdict("plain", &[(".ssh/config", cfg), (".ssh/conf.d/a.conf", b"Host a\n    HostName 1.2.3.4\n")]), None);
    assert_eq!(verdict("none", &[]), None, "no config at all");
}

#[test]
fn match_exec_anywhere_makes_every_name_unsure() {
    assert_eq!(verdict("top", &[(".ssh/config", EXEC)]), Some("exec"));
    // In an Include of an Include (relative Includes are taken from ~/.ssh, whatever file they are in).
    let v = verdict("nested", &[(".ssh/config", b"Include one\n"), (".ssh/one", b"Include deep/two\n"), (".ssh/deep/two", EXEC)]);
    assert_eq!(v, Some("exec"));
    // Inside a block that can't apply to any name we know of: still followed.
    assert_eq!(verdict("inactive", &[(".ssh/config", b"Host nomatch.never\n    Include sub\n"), (".ssh/sub", EXEC)]), Some("exec"));
    // Odd spellings ssh still takes.
    assert_eq!(verdict("eq", &[(".ssh/config", b"MATCH=EXEC \"x\"\n")]), Some("exec"));
    assert_eq!(verdict("neg", &[(".ssh/config", b"Match !exec \"x\" host y\n")]), Some("exec"));
    // In the system-wide file.
    assert_eq!(verdict("sys", &[("sys/ssh_config", b"Include extra\n"), ("sys/extra", EXEC)]), Some("exec"));
}

#[test]
fn include_globs_are_wider_than_ssh_dotfiles_and_any_case() {
    // `*` reaches dotfiles here (ssh's glob would skip them; wider is safe).
    assert_eq!(verdict("dot", &[(".ssh/config", b"Include conf.d/*\n"), (".ssh/conf.d/.hidden", EXEC)]), Some("exec"));
    // The pattern's case does not matter.
    assert_eq!(verdict("case", &[(".ssh/config", b"Include conf.d/*.CONF\n"), (".ssh/conf.d/x.conf", EXEC)]), Some("exec"));
    // Wildcards in folder names, `~/`, absolute paths and quoted names with spaces.
    assert_eq!(verdict("dirs", &[(".ssh/config", b"Include */x.conf\n"), (".ssh/team/x.conf", EXEC)]), Some("exec"));
    assert_eq!(verdict("tilde", &[(".ssh/config", b"Include ~/other/cfg\n"), ("other/cfg", EXEC)]), Some("exec"));
    let home = home_with("abs", &[("abs/cfg", EXEC)]);
    std::fs::write(home.join(".ssh").join("config"), format!("Include \"{}\"\n", home.join("abs").join("cfg").display())).unwrap();
    assert_eq!(scan(&paths(&home)).unsure, Some("exec"), "absolute");
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(verdict("quoted", &[(".ssh/config", b"Include \"my dir/x\"\n"), (".ssh/my dir/x", EXEC)]), Some("exec"));
    // A trailing comment is not cut off before the files are looked for.
    assert_eq!(verdict("comment", &[(".ssh/config", b"Include a # b\n"), (".ssh/b", EXEC)]), Some("exec"));
}

#[test]
fn a_bom_or_bytes_that_are_not_utf8_do_not_hide_an_include() {
    assert_eq!(verdict("bom", &[(".ssh/config", b"\xef\xbb\xbfInclude sub\n"), (".ssh/sub", EXEC)]), Some("exec"));
    let latin1 = b"# caf\xe9\nHost caf\xe9\n    HostName 1.2.3.4\nInclude sub\n";
    assert_eq!(verdict("latin1", &[(".ssh/config", latin1), (".ssh/sub", EXEC)]), Some("exec"));
    assert_eq!(verdict("latin1-ok", &[(".ssh/config", latin1), (".ssh/sub", b"Host z\n")]), None, "and is otherwise fine");
}

#[test]
fn includes_that_cannot_be_expanded_safely_make_every_name_unsure() {
    for (tag, line) in [
        ("bracket", "Include conf.d/[ab]*\n"),
        ("braces", "Include {a,b}\n"),
        ("user", "Include ~admin/.ssh/x\n"),
        ("token", "Include %d/x\n"),
        ("env", "Include ${HOME}/x\n"),
        ("rooted", "Include \\x\\y\n"),
        ("unc", "Include \\\\127.0.0.1\\nosuchshare\\x\n"),
        ("unc2", "Include //127.0.0.1/nosuchshare/x\n"),
        ("device", "Include \\\\.\\pipe\\x\n"),
    ] {
        assert_eq!(verdict(tag, &[(".ssh/config", line.as_bytes())]), Some("include"), "{line}");
    }
    // Nesting past ssh's limit (a file that includes itself).
    assert_eq!(verdict("loop", &[(".ssh/config", b"Include config\n")]), Some("depth"));
    // There but unreadable (a folder where a file should be).
    let home = home_with("unreadable", &[("sys/ssh_config/x", b"")]);
    assert_eq!(scan(&paths(&home)).unsure, Some("unreadable"));
    let _ = std::fs::remove_dir_all(&home);
    // Missing included files are just nothing, as in ssh.
    assert_eq!(verdict("missing", &[(".ssh/config", b"Include nope nope.d/*\n")]), None);
}

#[test]
fn canonicalization_makes_every_name_unsure() {
    assert_eq!(verdict("canon", &[(".ssh/config", b"Host x\n    CanonicalizeHostname yes\n")]), Some("canonicalize"));
    assert_eq!(verdict("canon2", &[(".ssh/config", b"Include c\n"), (".ssh/c", b"canonicalizehostname=always\n")]), Some("canonicalize"));
    assert_eq!(verdict("canon3", &[(".ssh/config", b"CanonicalizeHostname no\nCanonicalizeHostname=\"false\"\n")]), None);
    // Without CanonicalizeHostname, CanonicalizePermittedCNAMEs alone makes `ssh -G` resolve the name (OpenSSH 9.5p2).
    assert_eq!(verdict("cnames", &[(".ssh/config", b"Host x\n  CanonicalizePermittedCNAMEs *.a.example:*.b.example\n")]), Some("canonicalize"));
}

#[cfg(windows)]
#[test]
fn symlinked_includes_are_followed() {
    let home = home_with("link", &[("target/x.conf", EXEC), (".ssh/config", b"Include conf.d/*\n")]);
    std::fs::create_dir_all(home.join(".ssh").join("conf.d")).unwrap();
    if std::os::windows::fs::symlink_file(home.join("target").join("x.conf"), home.join(".ssh").join("conf.d").join("x.conf")).is_err() {
        eprintln!("symlinked_includes_are_followed: no symlink privilege here, skipped");
        let _ = std::fs::remove_dir_all(&home);
        return;
    }
    assert_eq!(scan(&paths(&home)).unsure, Some("exec"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn the_cached_scan_notices_an_edit_to_an_included_file() {
    let home = home_with("cache", &[(".ssh/config", b"Include conf.d/*\n"), (".ssh/conf.d/a", b"Host a\n")]);
    let p = paths(&home);
    let first = scan_cached(&p);
    assert_eq!(first.unsure, None);
    assert!(Arc::ptr_eq(&first, &scan_cached(&p)), "unchanged files: the same scan");
    std::fs::write(home.join(".ssh").join("conf.d").join("a"), EXEC).unwrap();
    let second = scan_cached(&p);
    assert_eq!(second.unsure, Some("exec"), "edited include");
    assert_ne!(first.fingerprint, second.fingerprint);
    // A new file in a globbed folder, and a system file that appears, count too.
    std::fs::write(home.join(".ssh").join("conf.d").join("a"), b"Host a\n").unwrap();
    let third = scan_cached(&p);
    std::fs::write(home.join(".ssh").join("conf.d").join("b"), b"Host b\n").unwrap();
    assert_ne!(third.fingerprint, scan_cached(&p).fingerprint, "new file");
    let fourth = scan_cached(&p);
    std::fs::create_dir_all(home.join("sys")).unwrap();
    std::fs::write(home.join("sys").join("ssh_config"), b"Host s\n").unwrap();
    assert_ne!(fourth.fingerprint, scan_cached(&p).fingerprint, "system file created");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn config_paths_for_a_test_profile() {
    let p = paths_for(PathBuf::from("H"), Some(PathBuf::from("W").join("ssh_config")), PathBuf::from("S").join("ssh_config"));
    assert_eq!(p.ssh_f(), Some(PathBuf::from("W").join("ssh_config").as_path()), "a test file goes to ssh -G with -F");
    assert_eq!(p.user_bases, [PathBuf::from("H").join(".ssh"), PathBuf::from("W")]);
    assert_eq!(p.system_bases, [PathBuf::from("S")]);
    let real = paths_for(PathBuf::from("H"), None, PathBuf::from("S").join("ssh_config"));
    assert_eq!(real.ssh_f(), None, "the real ~/.ssh/config: plain ssh -G, as when connecting");
    assert_eq!(real.user, PathBuf::from("H").join(".ssh").join("config"));
}

#[test]
fn ssh_g_output_is_read() {
    // As printed by OpenSSH 9.5 (Windows), trimmed; CRLF line ends.
    let out = "host db\r\nuser me\r\nhostname db.corp.invalid\r\nport 22\r\naddressfamily inet\r\nproxycommand nc %h %p\r\nproxyjump none\r\nhostname ignored\r\n";
    let g = parse_ssh_g(out);
    assert_eq!(g.hostname.as_deref(), Some("db.corp.invalid"), "first line wins");
    assert_eq!(g.address_family.as_deref(), Some("inet"));
    assert_eq!(g.proxy_command.as_deref(), Some("nc %h %p"));
    assert_eq!(g.proxy_jump.as_deref(), Some("none"));
    assert!(g.via_proxy());
    let direct = parse_ssh_g("hostname 192.0.2.8\naddressfamily any\nproxyjump none\n");
    assert!(!direct.via_proxy(), "none = no jump");
    assert!(!parse_ssh_g("").via_proxy());
    assert_eq!(parse_ssh_g("hostnamex y\n").hostname, None, "whole keyword only");
    assert!(parse_ssh_g("proxyjump b.invalid\n").via_proxy());
}

#[test]
fn only_safe_targets_reach_ssh() {
    for ok in ["host", "user@host", "a@b@host", "2001:db8::1", "DIRECT.corp"] {
        assert!(safe_target(ok), "{ok}");
    }
    for bad in ["", "-oProxyCommand=x", "a b", "a\tb", "a\nb", "a\u{7}b"] {
        assert!(!safe_target(bad), "{bad:?}");
    }
    assert!(!safe_target(&"x".repeat(256)));
}

#[test]
fn glob_basics() {
    assert!(glob("*", ""));
    assert!(glob("a*b?d", "axxbcd"));
    assert!(!glob("a*b?d", "axxbd"));
    assert!(glob("*.corp", "x.y.corp"));
    assert!(!glob("*.corp", "corp"));
    assert!(glob("*", ".hidden"), "dotfiles too");
}
