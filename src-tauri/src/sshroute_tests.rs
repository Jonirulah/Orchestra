// sshroute.rs tests: effective route of a name through Host patterns, Match and Include, without touching the disk.
use super::*;

fn no_include(_: &str, _: usize) -> Vec<Result<String, ()>> {
    vec![]
}
fn items(text: &str) -> Vec<Item> {
    parse_with(text, 0, &no_include)
}
fn r(text: &str, name: &str) -> Route {
    route(&items(text), name)
}

#[test]
fn wildcard_host_block_with_a_jump_covers_matching_names() {
    let cfg = "Host *.corp\n    ProxyJump bastion\nHost *\n    User me\n";
    assert!(r(cfg, "db1.corp").via_proxy(), "db1.corp only goes through the bastion");
    assert!(r(cfg, "DB1.CORP").via_proxy(), "patterns are case-insensitive");
    assert!(!r(cfg, "example.com").via_proxy());
    assert!(!r(cfg, "corp").via_proxy());
}

#[test]
fn negation_and_question_mark() {
    let cfg = "Host 10.0.?.* !10.0.9.*\n    ProxyCommand nc -x proxy:1080 %h %p\n";
    assert!(r(cfg, "10.0.1.5").via_proxy());
    assert!(!r(cfg, "10.0.9.5").via_proxy(), "negated pattern wins");
    assert!(!r(cfg, "10.0.11.5").via_proxy(), "? is exactly one character");
    // A block with only negations never matches (ssh).
    assert!(!r("Host !foo\n    ProxyJump b\n", "bar").via_proxy());
}

#[test]
fn first_value_wins_and_none_turns_the_jump_off() {
    let cfg = "Host direct.corp\n    ProxyJump none\nHost *.corp\n    ProxyJump bastion\n    HostName %h.internal.example\n";
    let d = r(cfg, "direct.corp");
    assert!(!d.via_proxy(), "the first ProxyJump (none) wins");
    assert_eq!(d.hostname.as_deref(), Some("%h.internal.example"));
    assert!(r(cfg, "other.corp").via_proxy());
}

#[test]
fn global_lines_before_any_host_apply_to_everyone() {
    let x = r("ProxyJump gw\nHost a\n    HostName 1.2.3.4\n", "a");
    assert!(x.via_proxy());
    assert_eq!(x.hostname.as_deref(), Some("1.2.3.4"));
}

#[test]
fn match_host_and_all_are_evaluated_the_rest_is_unsure() {
    let cfg = "Match host *.corp\n    ProxyJump bastion\n";
    assert!(r(cfg, "x.corp").via_proxy());
    assert_eq!(r(cfg, "x.com"), Route::default());
    assert!(r("Match all\n    ProxyJump b\n", "x.com").via_proxy());
    assert!(!r("Match !host *.corp\n    ProxyJump b\n", "x.corp").via_proxy());
    // exec / user / localnetwork can't be evaluated without running or guessing: unsure for every name.
    for m in ["Match exec \"test -f /x\"", "Match user root", "Match localnetwork 10.0.0.0/8", "Match final", "Match canonical all"] {
        let x = r(&format!("{m}\n    ProxyJump b\n"), "x.com");
        assert!(x.unsure, "{m}");
    }
    // A Match that sets nothing that routes is harmless.
    assert!(!r("Match exec \"x\"\n    User root\n", "x.com").unsure);
    // A sure-false criterion makes the whole line false even next to an unknown one.
    assert!(!r("Match host *.corp exec \"x\"\n    ProxyJump b\n", "x.com").unsure);
}

#[test]
fn match_host_against_original_and_hostname_must_agree() {
    let cfg = "Host short\n    HostName long.corp\nMatch host *.corp\n    ProxyJump b\n";
    assert!(r(cfg, "short").unsure, "matches the HostName but not the typed name: depends on ssh's pass");
}

#[test]
fn includes_are_followed_in_place_and_unreadable_ones_make_it_unsure() {
    let inc = |p: &str, _: usize| -> Vec<Result<String, ()>> {
        match p {
            "corp.conf" => vec![Ok("Host *.corp\n    ProxyJump bastion\n".into())],
            "broken.conf" => vec![Err(())],
            _ => vec![],
        }
    };
    let it = parse_with("Include corp.conf\nHost *\n    User me\n", 0, &inc);
    assert!(route(&it, "a.corp").via_proxy());
    assert!(!route(&it, "a.com").via_proxy());
    let it = parse_with("Include broken.conf\n", 0, &inc);
    assert!(route(&it, "a.com").unsure, "an unreadable include at the top covers every name");
    let it = parse_with("Host *.corp\n    Include broken.conf\n", 0, &inc);
    assert!(route(&it, "a.corp").unsure);
    assert!(!route(&it, "a.com").unsure, "inside a Host block it only covers that block's names");
    // After the Include the enclosing block is active again (ssh restores it).
    let it = parse_with("Host *.corp\n    Include missing.conf\n    ProxyJump b\n", 0, &inc);
    assert!(route(&it, "a.corp").via_proxy());
}

#[test]
fn include_loops_stop() {
    let inc = |_: &str, _: usize| -> Vec<Result<String, ()>> { vec![Ok("Include self\n".into())] };
    let it = parse_with("Include self\n", 0, &inc);
    assert!(route(&it, "x").unsure, "past the depth limit = unknown");
}

#[test]
fn canonicalization_is_unsure() {
    assert!(r("CanonicalizeHostname yes\n", "x").unsure);
    assert!(!r("CanonicalizeHostname no\n", "x").unsure);
}

#[test]
fn address_family_is_reported() {
    assert_eq!(r("Host v6\n    AddressFamily inet6\n", "v6").address_family.as_deref(), Some("inet6"));
}

#[test]
fn hostname_tokens() {
    assert_eq!(expand_hostname("%h.example.com", "db1").as_deref(), Some("db1.example.com"));
    assert_eq!(expand_hostname("100%%", "x").as_deref(), Some("100%"));
    assert_eq!(expand_hostname("%r.example.com", "x"), None);
    assert_eq!(expand_hostname("plain", "x").as_deref(), Some("plain"));
}

#[test]
fn glob_basics() {
    assert!(glob("*", ""));
    assert!(glob("a*b?d", "axxbcd"));
    assert!(!glob("a*b?d", "axxbd"));
    assert!(glob("*.corp", "x.y.corp"));
    assert!(!glob("*.corp", "corp"));
}

#[test]
fn load_user_reads_the_file_and_its_includes_from_disk() {
    let dir = std::env::temp_dir().join(format!("orch-sshroute-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("conf.d")).unwrap();
    std::fs::write(dir.join("config"), "Include conf.d/*.conf\nHost web\n    HostName 192.0.2.10\n").unwrap();
    std::fs::write(dir.join("conf.d").join("corp.conf"), "Host *.corp\n    ProxyJump bastion\n").unwrap();
    std::fs::write(dir.join("conf.d").join("other.txt"), "Host *\n    ProxyJump never\n").unwrap();
    // The system-wide file: read after the user's (first value wins), its relative Includes from its own folder.
    std::fs::create_dir_all(dir.join("sys")).unwrap();
    std::fs::write(dir.join("sys").join("ssh_config"), "Include sys.d/*\nHost web\n    HostName 198.51.100.1\n").unwrap();
    std::fs::create_dir_all(dir.join("sys").join("sys.d")).unwrap();
    std::fs::write(dir.join("sys").join("sys.d").join("jump"), "Host *.managed\n    ProxyJump gw\n").unwrap();
    // Only this test sets these variables (nothing else in the tests reads the real config files).
    std::env::set_var("ORCHESTRA_SSH_CONFIG", dir.join("config"));
    std::env::set_var("ORCHESTRA_SSH_SYSTEM_CONFIG", dir.join("sys").join("ssh_config"));
    let items = load_user();
    std::env::set_var("ORCHESTRA_SSH_SYSTEM_CONFIG", dir.join("sys"));
    let unreadable = load_user(); // a folder: there, but can't be read as a file
    std::env::remove_var("ORCHESTRA_SSH_CONFIG");
    std::env::remove_var("ORCHESTRA_SSH_SYSTEM_CONFIG");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(route(&items, "db.corp").via_proxy(), "relative Include with a glob, from the config's folder");
    assert!(!route(&items, "web").via_proxy(), "*.conf only: other.txt is not read");
    assert_eq!(route(&items, "web").hostname.as_deref(), Some("192.0.2.10"), "the user's file wins");
    assert!(route(&items, "pc.managed").via_proxy(), "a jump set only in the system-wide config");
    assert!(route(&unreadable, "x.example").unsure, "a system config that can't be read: nothing is resolved");
}

#[test]
fn quoted_arguments_stay_one_word() {
    assert_eq!(words(r#"exec "check host" host *.corp"#), vec!["exec", "check host", "host", "*.corp"]);
    assert_eq!(words(r#"  "a b"c  d "" "#), vec!["a bc", "d", ""]);
    // `host` inside the quoted exec command is not a criterion: the line stays unknown, so the jump makes it unsure.
    let x = r("Match exec \"ping host\" foo\n    ProxyJump b\n", "x.com");
    assert!(x.unsure, "{x:?}");
    assert!(r("Host \"*.corp\"\n    ProxyJump b\n", "a.corp").via_proxy());
}
