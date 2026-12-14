//! Tests of the encrypted backup. The vault and `~/.ssh` are fakes: nothing here touches the real Credential Manager.

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

/// Cheapest parameters the importer accepts, so the tests stay fast. The format is the same.
const FAST: KdfParams = KdfParams { m_kib: MIN_M_KIB, t: MIN_T, p: 1 };
const PASS: &str = "correct horse battery 42";
const PW_VALUE: &str = "Sup3r-s3cret-host-pw";
const PP_VALUE: &str = "host-key passphrase ñ";
const KEY_VALUE: &str = "id-key-passphrase-xyz";
const ADDON_VALUE: &str = "sk-or-v1-0123456789";

#[derive(Default)]
struct FakeStore {
    map: RefCell<HashMap<String, String>>,
    /// Keys whose write fails (to test a vault refusing midway).
    refuse: Vec<String>,
}
impl FakeStore {
    fn with(entries: &[(&str, &str)]) -> Self {
        let s = FakeStore::default();
        for (k, v) in entries {
            s.map.borrow_mut().insert((*k).into(), (*v).into());
        }
        s
    }
    fn value(&self, k: &str) -> Option<String> {
        self.map.borrow().get(k).cloned()
    }
}
impl SecretStore for FakeStore {
    fn get(&self, key: &str) -> Option<Zeroizing<String>> {
        self.map.borrow().get(key).cloned().map(Zeroizing::new)
    }
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        if self.refuse.iter().any(|k| k == key) {
            return Err(format!("refused, value was {value}")); // a careless backend could echo it: it must not travel
        }
        self.map.borrow_mut().insert(key.into(), value.into());
        Ok(())
    }
    fn exists(&self, key: &str) -> bool {
        self.map.borrow().contains_key(key)
    }
}

#[derive(Default)]
struct FakeKeys(HashMap<String, String>);
impl FakeKeys {
    fn with(entries: &[(&str, &str)]) -> Self {
        FakeKeys(entries.iter().map(|(n, f)| ((*n).into(), (*f).into())).collect())
    }
}
impl KeyDir for FakeKeys {
    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.0.keys().cloned().collect();
        v.sort();
        v
    }
    fn fingerprint(&self, name: &str) -> Option<String> {
        self.0.get(name).cloned()
    }
}

/// known_hosts as a fake: `places` maps `name:port` (port 0 = none given) to where ssh would look; `keys` is what is known
/// there; `appended` records every append. Nothing touches the real `~/.ssh/known_hosts`.
#[derive(Default)]
struct FakeKh {
    places: HashMap<String, (String, u16)>,
    keys: RefCell<HashMap<String, Vec<String>>>,
    appended: RefCell<Vec<(String, u16, Vec<String>)>>,
}
impl KnownHosts for FakeKh {
    fn place(&self, host: &str, port: Option<u16>, _user: Option<&str>, _jump: Option<&str>) -> Option<(String, u16)> {
        self.places.get(&format!("{host}:{}", port.unwrap_or(0))).cloned()
    }
    fn keys(&self, host: &str, port: u16) -> Vec<String> {
        self.keys.borrow().get(&format!("{host}:{port}")).cloned().unwrap_or_default()
    }
    fn append(&self, host: &str, port: u16, lines: &[String]) -> Result<(), String> {
        self.appended.borrow_mut().push((host.into(), port, lines.to_vec()));
        self.keys.borrow_mut().entry(format!("{host}:{port}")).or_default().extend(lines.iter().cloned());
        Ok(())
    }
}

fn backup_json() -> String {
    serde_json::json!({
        "app": "orchestra-backup", "format": 1, "appVersion": "0.6.0", "exportedAt": "2026-12-08T00:00:00Z",
        "settings": {}, "hosts": [
            { "id": "h-1", "host": "srv1.example.com", "authMethod": "password" },
            { "id": "h-2", "host": "srv2.example.com", "authMethod": "key" },
        ],
        "accounts": [], "customThemes": [], "workspaces": [], "activeId": "", "ignoredDirs": [], "savedWorkspaces": [],
    })
    .to_string()
}

/// The user's vault: secrets of the two hosts, a key passphrase, the addon key, and entries that must never travel.
fn source_store() -> FakeStore {
    FakeStore::with(&[
        ("host:h-1:password", PW_VALUE),
        ("host:h-2:passphrase", PP_VALUE),
        ("key:id_ed25519:passphrase", KEY_VALUE),
        ("key:gone:passphrase", "no-public-key-here"),
        (crate::second_opinion::KEY_OPENROUTER, ADDON_VALUE),
        ("host:h-9:password", "host-not-in-the-backup"),
        ("tmp:keygen-1-2:passphrase", "temporary"),
        ("test:vault-x:password", "test-entry"),
        ("claude:oauth", "agent-token"),
    ])
}

/// The host entries the frontend says are in use (the hosts' "has a saved secret" flags).
fn in_use() -> Vec<String> {
    vec!["host:h-1:password".into(), "host:h-2:passphrase".into(), "host:h-9:password".into()]
}

fn source_keys() -> FakeKeys {
    FakeKeys::with(&[("id_ed25519", "SHA256:aaaa"), ("other", "SHA256:bbbb")])
}

/// The public part the tests write (version 2).
fn info() -> PublicInfo {
    PublicInfo { exported_at: "2026-12-09T10:11:12Z".into(), device: Some("TEST-PC".into()) }
}

/// Where the ciphertext starts in a file (`parse_header`).
fn body_at(file: &[u8]) -> usize {
    parse_header(file).unwrap().body_at
}

fn export() -> Sealed {
    export_with(&source_store(), &source_keys(), &FakeKh::default(), &backup_json(), &in_use(), &[], PASS, FAST, &info()).unwrap()
}

const ALL_SECRET_VALUES: [&str; 8] =
    [PW_VALUE, PP_VALUE, KEY_VALUE, ADDON_VALUE, "host-not-in-the-backup", "temporary", "test-entry", "agent-token"];

// ---------- format and crypto ----------

#[test]
fn round_trip_carries_only_allowlisted_secrets_of_this_backup() {
    let sealed = export();
    let mut names = sealed.secrets.clone();
    names.sort();
    assert_eq!(
        names,
        [crate::second_opinion::KEY_OPENROUTER, "host:h-1:password", "host:h-2:passphrase", "key:id_ed25519:passphrase"]
    );
    // The armoured text is ASCII, and the file's bytes show no secret (nor the backup in clear).
    assert!(sealed.armored.is_ascii());
    let bytes = dearmor(&sealed.armored).unwrap();
    for v in ALL_SECRET_VALUES.iter().chain(["srv1.example.com", "orchestra-backup", "host:h-1"].iter()) {
        assert!(!bytes.windows(v.len()).any(|w| w == v.as_bytes()), "{v} visible in the file");
    }
    let imp = Importer::default();
    let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    let back: serde_json::Value = serde_json::from_str(&d.backup).unwrap();
    assert_eq!(back, serde_json::from_str::<serde_json::Value>(&backup_json()).unwrap());
    assert_eq!(d.secrets.len(), 4);
    assert!(d.secrets.iter().all(|s| s.applicable));
}

#[test]
fn a_host_entry_travels_only_if_the_host_uses_it_now() {
    // Entries left under the backup's host ids that the hosts no longer use (no flag): saved for an address the host
    // may no longer have. They must not travel, or an import would pair them with the host's current address.
    let store = source_store();
    store.map.borrow_mut().insert("host:h-1:passphrase".into(), "orphan-of-another-address".into());
    store.map.borrow_mut().insert("host:h-2:password".into(), "orphan-two".into());
    let only_h1: Vec<String> = vec!["host:h-1:password".into()];
    let sealed = export_with(&store, &source_keys(), &FakeKh::default(), &backup_json(), &only_h1, &[], PASS, FAST, &info()).unwrap();
    let hosts: Vec<&String> = sealed.secrets.iter().filter(|n| n.starts_with("host:")).collect();
    assert_eq!(hosts, ["host:h-1:password"]);
    let d = Importer::default().decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    assert!(d.secrets.iter().all(|s| s.key != "host:h-2:passphrase" && s.key != "host:h-1:passphrase" && s.key != "host:h-2:password"));
    // Nothing in use: no host entry at all (the key passphrase and the addon key are not host entries).
    let none = export_with(&store, &source_keys(), &FakeKh::default(), &backup_json(), &[], &[], PASS, FAST, &info()).unwrap();
    assert!(!none.secrets.iter().any(|n| n.starts_with("host:")));
}

#[test]
fn the_header_is_what_the_docs_say() {
    let file = dearmor(&export().armored).unwrap();
    assert_eq!(&file[..6], b"ORCHBK");
    assert_eq!(file[6], 3);
    assert_eq!(file[7], 1);
    assert_eq!(u32_at(&file, 8), FAST.m_kib);
    assert_eq!(u32_at(&file, 12), FAST.t);
    assert_eq!(u32_at(&file, 16), FAST.p);
    assert_eq!(file[36], 1);
    // Version 2: the public part's length, then the JSON itself, readable without the passphrase.
    let n = u16::from_le_bytes([file[61], file[62]]) as usize;
    assert_eq!(&file[63..63 + n], br#"{"exportedAt":"2026-12-09T10:11:12Z","device":"TEST-PC"}"#);
    assert_eq!(body_at(&file), 63 + n);
    assert!(file.len() > 63 + n + TAG_LEN);
    // Fresh salt and nonce every time.
    let other = dearmor(&export().armored).unwrap();
    assert_ne!(file[SALT_AT..SALT_AT + SALT_LEN], other[SALT_AT..SALT_AT + SALT_LEN]);
    assert_ne!(file[NONCE_AT..NONCE_AT + NONCE_LEN], other[NONCE_AT..NONCE_AT + NONCE_LEN]);
}

#[test]
fn default_cost_is_the_documented_one_and_accepted() {
    assert_eq!(DEFAULT_KDF, KdfParams { m_kib: 65536, t: 3, p: 1 });
    assert!(DEFAULT_KDF.in_bounds());
    let f = seal(b"{}", PASS, DEFAULT_KDF, &info()).unwrap();
    assert_eq!(&open(&f, PASS).unwrap()[..], b"{}");
}

#[test]
fn wrong_passphrase_fails_with_the_generic_error() {
    let sealed = export();
    let imp = Importer::default();
    for wrong in ["correct horse battery 43", "", "x", &PASS.to_uppercase(), &format!("{PASS} ")] {
        let e = imp.decrypt(&source_keys(), &sealed.armored, wrong).unwrap_err();
        assert_eq!(e, err::DECRYPT, "{wrong:?}");
    }
    // Nothing is left pending after a failure.
    assert!(imp.apply(&FakeStore::default(), &FakeKeys::default(), &FakeKh::default(), &"0".repeat(32), &[], &[]).is_err());
}

#[test]
fn a_flipped_byte_anywhere_fails() {
    let file = dearmor(&export().armored).unwrap();
    let key = derive_key(PASS, &file[SALT_AT..SALT_AT + SALT_LEN], FAST).unwrap();
    let at = body_at(&file);
    assert!(open_with_key(&file, at, &key).is_ok());
    for i in 0..file.len() {
        for bit in [0x01u8, 0x80] {
            let mut f = file.clone();
            f[i] ^= bit;
            // With the right key: the header (public part included) is associated data and the body is authenticated.
            assert!(open_with_key(&f, at, &key).is_err(), "byte {i} bit {bit:#x} not detected");
            // The full path (which re-reads the header and derives again) refuses it too.
            if i < at {
                assert!(open(&f, PASS).is_err(), "header byte {i} bit {bit:#x} accepted");
            }
        }
    }
    // Truncated or extended files too.
    assert!(open(&file[..file.len() - 1], PASS).is_err());
    let mut longer = file.clone();
    longer.push(0);
    assert!(open(&longer, PASS).is_err());
}

#[test]
fn the_armour_is_read_strictly() {
    let a = export().armored;
    let imp = Importer::default();
    // CRLF (an editor or Git on Windows) and a BOM are fine.
    assert!(imp.decrypt(&source_keys(), &a.replace('\n', "\r\n"), PASS).is_ok());
    assert!(imp.decrypt(&source_keys(), &format!("\u{feff}{a}"), PASS).is_ok());
    // Spaces around the armour (a paste) are fine.
    assert!(dearmor(&format!("  {a}  ")).is_ok());
    // Anything after END, a space inside, or a changed base64 character is refused.
    assert_eq!(dearmor(&format!("{a}extra")).unwrap_err(), err::FORMAT);
    let body_start = BEGIN.len() + 1;
    let mut spaced = a.clone();
    spaced.insert(body_start + 10, ' ');
    assert_eq!(dearmor(&spaced).unwrap_err(), err::FORMAT);
    let bytes = a.as_bytes();
    let end_at = a.find(END).unwrap();
    let orig = dearmor(&a).unwrap();
    let key0 = derive_key(PASS, &orig[SALT_AT..SALT_AT + SALT_LEN], FAST).unwrap();
    for i in body_start..end_at {
        let c = bytes[i];
        if c == b'\n' || c == b'=' {
            continue;
        }
        let swap = if c == b'A' { b'B' } else { b'A' };
        let mut t = bytes.to_vec();
        t[i] = swap;
        let t = String::from_utf8(t).unwrap();
        let Ok(file) = dearmor(&t) else { continue }; // a non-canonical last character is refused by the decoder
        // Header region (public part included): the full path. Body: the same key.
        let header_chars = body_at(&orig) * 4 / 3 + 4;
        let opened = if i < body_start + header_chars + header_chars / 64 {
            open(&file, PASS).is_ok()
        } else {
            open_with_key(&file, body_at(&orig), &key0).is_ok()
        };
        assert!(!opened, "armour character {i} changed and still opened");
    }
    // Not our file at all.
    assert_eq!(dearmor("{\"app\":\"orchestra-backup\"}").unwrap_err(), err::NOT_ENCRYPTED);
}

#[test]
fn header_errors_are_specific_and_happen_before_the_kdf() {
    let file = dearmor(&export().armored).unwrap();
    let mut v = file.clone();
    v[6] = 4;
    assert_eq!(open(&v, PASS).unwrap_err(), err::FUTURE);
    let mut k = file.clone();
    k[7] = 9;
    assert_eq!(open(&k, PASS).unwrap_err(), err::FUTURE);
    let mut m = file.clone();
    m[..6].copy_from_slice(b"NOTOUR");
    assert_eq!(open(&m, PASS).unwrap_err(), err::NOT_ENCRYPTED);
    // A file asking for 4 GiB of memory, 1000 passes or a weak 1 MiB is refused at once.
    for (at, val) in [(8usize, u32::MAX), (8, 1024), (12, 1000), (12, 1), (16, 0), (16, 64)] {
        let mut f = file.clone();
        f[at..at + 4].copy_from_slice(&val.to_le_bytes());
        let t0 = Instant::now();
        assert_eq!(open(&f, PASS).unwrap_err(), err::PARAMS, "offset {at} value {val}");
        // A 4 GiB derivation would take far longer or fail to allocate; the bound is loose for a busy CI runner.
        assert!(t0.elapsed() < Duration::from_millis(1000), "the KDF ran for a refused file");
    }
    assert_eq!(open(&file[..HEADER_LEN], PASS).unwrap_err(), err::FORMAT);
    let huge = "A".repeat(MAX_ARMORED_BYTES + 1);
    assert_eq!(dearmor(&huge).unwrap_err(), err::TOO_BIG);
}

#[test]
fn passphrase_rule() {
    for bad in ["", "short", "aaaaaaaaaaaaaaaa", "abababababababab", "abcabcabcabc", "1234512345123"] {
        assert!(!passphrase_ok(bad), "{bad:?} accepted");
    }
    for good in [PASS, "Tr0ub4dor&3xyz", "ñandú-azul-27"] {
        assert!(passphrase_ok(good), "{good:?} refused");
    }
    assert!(!passphrase_ok(&"abcdefgh".repeat(200)));
    assert_eq!(seal(b"x", "short", FAST, &info()).unwrap_err(), err::PASSPHRASE_WEAK);
    let e = export_with(&source_store(), &source_keys(), &FakeKh::default(), &backup_json(), &in_use(), &[], "aaaaaaaaaaaaaaaa", FAST, &info()).err();
    assert_eq!(e, Some(err::PASSPHRASE_WEAK));
}

#[test]
fn the_passphrase_is_normalized() {
    // "ñ" precomposed (U+00F1) and decomposed (n + U+0303) open the same file.
    let composed = "contraseña-larga-1";
    let decomposed = "contrasen\u{303}a-larga-1";
    let f = seal(b"{}", composed, FAST, &info()).unwrap();
    assert!(open(&f, decomposed).is_ok());
}

// ---------- allowlist ----------

#[test]
fn the_allowlist() {
    assert_eq!(classify("host:h-1:password"), Some(SecretClass::Host { id: "h-1".into(), kind: "password" }));
    assert_eq!(classify("host:h-1:passphrase"), Some(SecretClass::Host { id: "h-1".into(), kind: "passphrase" }));
    assert_eq!(classify("key:id_ed25519:passphrase"), Some(SecretClass::KeyPassphrase { name: "id_ed25519".into() }));
    assert!(matches!(classify(crate::second_opinion::KEY_OPENROUTER), Some(SecretClass::Addon { .. })));
    for bad in [
        "tmp:keygen-1-2:passphrase", "test:vault-x:password", "host::password", "host:-x:password", "host:a b:password",
        "host:h-1:token", "key:../x:passphrase", "key:a:password", "key:.ssh:passphrase", "addon.second-opinion.other",
        "claude:oauth", "", "host:h-1", "HOST:h-1:password",
    ] {
        assert_eq!(classify(bad), None, "{bad} allowed");
    }
    assert!(compatible("host:a:password", "host:b:password"));
    assert!(!compatible("host:a:password", "host:a:passphrase"));
    assert!(!compatible("key:a:passphrase", "key:b:passphrase"));
    assert!(!compatible("key:a:passphrase", "host:a:passphrase"));
    assert!(!compatible(crate::second_opinion::KEY_OPENROUTER, "host:a:password"));
    assert!(!compatible("tmp:x:password", "host:a:password"));
}

#[test]
fn export_refuses_what_is_not_a_plain_backup() {
    let s = source_store();
    let k = source_keys();
    for bad in ["", "[]", "{\"app\":\"other\"}", "not json"] {
        assert_eq!(export_with(&s, &k, &FakeKh::default(), bad, &in_use(), &[], PASS, FAST, &info()).err(), Some(err::BACKUP_JSON), "{bad}");
    }
    let big = format!("{{\"app\":\"orchestra-backup\",\"x\":\"{}\"}}", "a".repeat(MAX_BACKUP_JSON_BYTES));
    assert_eq!(export_with(&s, &k, &FakeKh::default(), &big, &in_use(), &[], PASS, FAST, &info()).err(), Some(err::TOO_BIG));
}

// ---------- import and apply ----------

fn item(from: &str, to: &str, overwrite: bool) -> ApplyItem {
    ApplyItem { from: from.into(), to: to.into(), overwrite }
}

#[test]
fn apply_writes_only_the_planned_entries() {
    let sealed = export();
    let imp = Importer::default();
    let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    let target = FakeStore::with(&[(crate::second_opinion::KEY_OPENROUTER, "already-here")]);
    let r = imp
        .apply(
            &target,
            &source_keys(),
            &FakeKh::default(),
            &d.token,
            &[
                item("host:h-1:password", "host:h-77:password", false), // a merge renamed the host
                item("key:id_ed25519:passphrase", "key:id_ed25519:passphrase", false),
                item(crate::second_opinion::KEY_OPENROUTER, crate::second_opinion::KEY_OPENROUTER, false),
            ],
            &[],
        )
        .unwrap();
    assert_eq!(r.written, ["host:h-77:password", "key:id_ed25519:passphrase"]);
    assert_eq!(r.kept, [crate::second_opinion::KEY_OPENROUTER]);
    assert_eq!(target.value("host:h-77:password").as_deref(), Some(PW_VALUE));
    assert_eq!(target.value("key:id_ed25519:passphrase").as_deref(), Some(KEY_VALUE));
    assert_eq!(target.value(crate::second_opinion::KEY_OPENROUTER).as_deref(), Some("already-here"));
    // Not planned = not written.
    assert_eq!(target.value("host:h-2:passphrase"), None);
    assert_eq!(target.map.borrow().len(), 3);
    // The token is single-use.
    assert_eq!(imp.apply(&target, &source_keys(), &FakeKh::default(), &d.token, &[], &[]).unwrap_err(), err::EXPIRED);
}

#[test]
fn replace_overwrites() {
    let imp = Importer::default();
    let d = imp.decrypt(&source_keys(), &export().armored, PASS).unwrap();
    let target = FakeStore::with(&[("host:h-1:password", "old")]);
    let r = imp.apply(&target, &source_keys(), &FakeKh::default(), &d.token, &[item("host:h-1:password", "host:h-1:password", true)], &[]).unwrap();
    assert_eq!(r.written, ["host:h-1:password"]);
    assert_eq!(target.value("host:h-1:password").as_deref(), Some(PW_VALUE));
}

#[test]
fn a_bad_plan_writes_nothing() {
    let sealed = export();
    let plans: Vec<Vec<ApplyItem>> = vec![
        vec![item("host:h-9:password", "host:h-9:password", true)], // not in the file
        vec![item("host:h-1:password", "host:h-1:passphrase", true)], // kind change
        vec![item("key:id_ed25519:passphrase", "key:other:passphrase", true)], // another key
        vec![item(crate::second_opinion::KEY_OPENROUTER, "host:h-1:password", true)],
        vec![item("host:h-1:password", "tmp:x:password", true)],
        vec![item("host:h-1:password", "host:a:password", true), item("host:h-1:password", "host:b:password", true)],
        vec![item("host:h-1:password", "host:a:password", true), item("host:h-2:passphrase", "host:a:password", true)],
        vec![item("host:h-1:password", "host:ok:password", true), item("host:h-1:password", "bad name", true)],
    ];
    for plan in plans {
        let imp = Importer::default();
        let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
        let target = FakeStore::default();
        assert_eq!(imp.apply(&target, &source_keys(), &FakeKh::default(), &d.token, &plan, &[]).unwrap_err(), err::PLAN);
        assert!(target.map.borrow().is_empty(), "something was written for a refused plan");
    }
}

#[test]
fn a_key_passphrase_only_goes_back_to_the_same_key() {
    let sealed = export();
    // Here `id_ed25519` is another key (other fingerprint).
    let here = FakeKeys::with(&[("id_ed25519", "SHA256:zzzz")]);
    let imp = Importer::default();
    let d = imp.decrypt(&here, &sealed.armored, PASS).unwrap();
    let s = d.secrets.iter().find(|s| s.key == "key:id_ed25519:passphrase").unwrap();
    assert!(!s.applicable);
    let target = FakeStore::default();
    let plan = [item("key:id_ed25519:passphrase", "key:id_ed25519:passphrase", true)];
    let r = imp.apply(&target, &here, &FakeKh::default(), &d.token, &plan, &[]).unwrap();
    assert_eq!(r.mismatched, ["key:id_ed25519:passphrase"]);
    assert!(target.map.borrow().is_empty());
    // And with no such key at all.
    let imp = Importer::default();
    let d = imp.decrypt(&FakeKeys::default(), &sealed.armored, PASS).unwrap();
    let r = imp.apply(&target, &FakeKeys::default(), &FakeKh::default(), &d.token, &plan, &[]).unwrap();
    assert_eq!(r.mismatched.len(), 1);
    assert!(target.map.borrow().is_empty());
}

#[test]
fn a_vault_failure_is_reported_by_name_only() {
    let imp = Importer::default();
    let d = imp.decrypt(&source_keys(), &export().armored, PASS).unwrap();
    let target = FakeStore { refuse: vec!["host:h-2:passphrase".into()], ..Default::default() };
    let r = imp
        .apply(
            &target,
            &source_keys(),
            &FakeKh::default(),
            &d.token,
            &[item("host:h-1:password", "host:h-1:password", true), item("host:h-2:passphrase", "host:h-2:passphrase", true)],
            &[],
        )
        .unwrap();
    assert_eq!(r.written, ["host:h-1:password"]);
    assert_eq!(r.failed, ["host:h-2:passphrase"]);
    let json = serde_json::to_string(&r).unwrap();
    assert!(!json.contains(PP_VALUE) && !json.contains(PW_VALUE));
}

#[test]
fn tokens_wrong_reused_discarded_or_replaced_are_refused() {
    let sealed = export();
    let imp = Importer::default();
    let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    let target = FakeStore::default();
    let plan = [item("host:h-1:password", "host:h-1:password", true)];
    assert_eq!(imp.apply(&target, &source_keys(), &FakeKh::default(), "0123456789abcdef0123456789abcdef", &plan, &[]).unwrap_err(), err::EXPIRED);
    // The wrong token also consumed the pending secrets: the right one no longer works.
    assert_eq!(imp.apply(&target, &source_keys(), &FakeKh::default(), &d.token, &plan, &[]).unwrap_err(), err::EXPIRED);
    let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    imp.discard();
    assert_eq!(imp.apply(&target, &source_keys(), &FakeKh::default(), &d.token, &plan, &[]).unwrap_err(), err::EXPIRED);
    let d1 = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    let d2 = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    assert_ne!(d1.token, d2.token);
    assert_eq!(imp.apply(&target, &source_keys(), &FakeKh::default(), &d1.token, &plan, &[]).unwrap_err(), err::EXPIRED);
    assert!(target.map.borrow().is_empty());
    // expire() leaves a fresh import alone.
    let d3 = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    imp.expire(&d3.token);
    assert!(imp.apply(&target, &source_keys(), &FakeKh::default(), &d3.token, &plan, &[]).is_ok());
}

/// Seals a hand-made payload (what a crafted file could hold).
fn crafted(secrets: serde_json::Value) -> String {
    let p = serde_json::json!({ "v": 2, "backup": serde_json::from_str::<serde_json::Value>(&backup_json()).unwrap(), "secrets": secrets });
    armor(&seal(p.to_string().as_bytes(), PASS, FAST, &info()).unwrap())
}

#[test]
fn a_file_with_entries_orchestra_never_writes_is_refused_whole() {
    let bad = [
        serde_json::json!([{ "key": "tmp:x:password", "value": "v" }]),
        serde_json::json!([{ "key": "claude:oauth", "value": "v" }]),
        serde_json::json!([{ "key": "host:h-1:password", "value": "" }]),
        serde_json::json!([{ "key": "host:h-1:password", "value": "x".repeat(MAX_SECRET_CHARS + 1) }]),
        serde_json::json!([{ "key": "host:h-1:password", "value": "a" }, { "key": "host:h-1:password", "value": "b" }]),
        serde_json::json!([{ "key": "key:id_ed25519:passphrase", "value": "v" }]), // no fingerprint
        serde_json::json!([{ "key": "host:h-1:password", "value": "v", "fp": "SHA256:x" }]),
        serde_json::json!([{ "key": "host:h-1:password", "value": "v", "extra": 1 }]),
    ];
    for secrets in bad {
        let imp = Importer::default();
        assert_eq!(imp.decrypt(&source_keys(), &crafted(secrets.clone()), PASS).unwrap_err(), err::CONTENT, "{secrets}");
    }
    let imp = Importer::default();
    let ok = crafted(serde_json::json!([{ "key": "host:h-1:password", "value": "v" }]));
    assert!(imp.decrypt(&source_keys(), &ok, PASS).is_ok());
    let wrong_version = armor(&seal(b"{\"v\":3,\"backup\":{},\"secrets\":[]}", PASS, FAST, &info()).unwrap());
    assert_eq!(imp.decrypt(&source_keys(), &wrong_version, PASS).unwrap_err(), err::CONTENT);
    // A format 3 header with an old payload, or an older header with the new payload: refused (they never go together).
    let old_payload = armor(&seal(b"{\"v\":1,\"backup\":{},\"secrets\":[]}", PASS, FAST, &info()).unwrap());
    assert_eq!(imp.decrypt(&source_keys(), &old_payload, PASS).unwrap_err(), err::CONTENT);
    let new_in_old = armor(&seal_as(2, b"{\"v\":2,\"backup\":{},\"secrets\":[]}", PASS, FAST, &info()).unwrap());
    assert_eq!(imp.decrypt(&source_keys(), &new_in_old, PASS).unwrap_err(), err::CONTENT);
    let not_json = armor(&seal(b"not json", PASS, FAST, &info()).unwrap());
    assert_eq!(imp.decrypt(&source_keys(), &not_json, PASS).unwrap_err(), err::CONTENT);
}

// ---------- secrets and the passphrase never leave ----------

#[test]
fn secret_values_never_reach_the_frontend() {
    let sealed = export();
    let imp = Importer::default();
    let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    let wire = serde_json::to_string(&d).unwrap();
    let debug = format!("{d:?}");
    for v in ALL_SECRET_VALUES {
        assert!(!wire.contains(v) && !debug.contains(v), "{v} sent to the page");
    }
    assert!(!wire.contains(PASS) && !debug.contains(PASS));
    assert!(wire.contains("host:h-1:password"), "the names do travel");
}

#[test]
fn errors_never_contain_the_passphrase_or_a_secret() {
    let sealed = export();
    let file = dearmor(&sealed.armored).unwrap();
    let imp = Importer::default();
    let mut errors: Vec<&str> = vec![];
    errors.push(imp.decrypt(&source_keys(), &sealed.armored, "wrong passphrase 123").unwrap_err());
    errors.push(dearmor("garbage").unwrap_err());
    errors.push(open(&file[..10], PASS).unwrap_err());
    errors.push(export_with(&source_store(), &source_keys(), &FakeKh::default(), "nope", &in_use(), &[], PASS, FAST, &info()).err().unwrap());
    errors.push(export_with(&source_store(), &source_keys(), &FakeKh::default(), &backup_json(), &in_use(), &[], "aaaaaaaaaaaaaaaaaaaa", FAST, &info()).err().unwrap());
    errors.push(imp.apply(&FakeStore::default(), &source_keys(), &FakeKh::default(), "x", &[], &[]).unwrap_err());
    for e in errors {
        assert!(e.starts_with("encbackup:"), "{e}");
        assert!(!e.contains(PASS) && !e.contains("wrong passphrase") && !ALL_SECRET_VALUES.iter().any(|v| e.contains(v)), "{e}");
    }
}

#[test]
fn nothing_in_this_module_logs() {
    let src = include_str!("encbackup.rs");
    for bad in ["println!", "eprintln!", "dbg!", "log::info", "log::debug", "log::warn", "log::error", "tracing::"] {
        assert!(!src.contains(bad), "{bad} in encbackup.rs");
    }
}

// ---------- ~/.ssh ----------

#[test]
fn fingerprint_of_a_public_key_matches_ssh_keygen() {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("orch-encbk-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let line = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl test@example";
    std::fs::write(dir.join("t1.pub"), line).unwrap();
    std::fs::write(dir.join("bad name.pub"), line).unwrap();
    let keys = SshDir(Some(dir.clone()));
    assert_eq!(keys.names(), ["t1"]);
    let fp = keys.fingerprint("t1").unwrap();
    assert!(fp.starts_with("SHA256:") && fp.len() == 7 + 43, "{fp}");
    assert_eq!(keys.fingerprint("missing"), None);
    assert_eq!(keys.fingerprint("../t1"), None);
    if let Ok(o) = std::process::Command::new("ssh-keygen").arg("-lf").arg(dir.join("t1.pub")).output() {
        if o.status.success() {
            let out = String::from_utf8_lossy(&o.stdout);
            assert_eq!(out.split_whitespace().nth(1), Some(fp.as_str()));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn decrypted_secrets_expire() {
    let sealed = export();
    let plan = [item("host:h-1:password", "host:h-1:password", true)];
    let target = FakeStore::default();
    // Past the time limit, apply refuses and writes nothing.
    let imp = Importer::with_ttl(Duration::from_millis(0));
    let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(imp.apply(&target, &source_keys(), &FakeKh::default(), &d.token, &plan, &[]).unwrap_err(), err::EXPIRED);
    // expire() drops them once the time is up (the timer thread calls it).
    let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    imp.expire(&d.token);
    assert!(imp.pending.lock().unwrap().is_none());
    assert!(target.map.borrow().is_empty());
}

#[test]
fn a_payload_with_unknown_fields_is_refused() {
    let p = serde_json::json!({ "v": 2, "backup": {}, "secrets": [], "extra": true });
    let a = armor(&seal(p.to_string().as_bytes(), PASS, FAST, &info()).unwrap());
    assert_eq!(Importer::default().decrypt(&source_keys(), &a, PASS).unwrap_err(), err::CONTENT);
}

// ---------- version 2: the public part, and version 1 files ----------

/// Made by the version 1 code (before the public part existed) with the test vault above, `FAST` parameters and `PASS`.
const V1_FIXTURE: &str = include_str!("fixtures/encbackup_v1.orchbak");

#[test]
fn a_version_1_file_still_decrypts() {
    let file = dearmor(V1_FIXTURE).unwrap();
    assert_eq!(file[6], 1);
    assert_eq!(peek(V1_FIXTURE).unwrap(), Peek { version: 1, exported_at: None, device: None });
    let d = Importer::default().decrypt(&source_keys(), V1_FIXTURE, PASS).unwrap();
    let back: serde_json::Value = serde_json::from_str(&d.backup).unwrap();
    assert_eq!(back, serde_json::from_str::<serde_json::Value>(&backup_json()).unwrap());
    assert_eq!(d.secrets.len(), 4);
    // Still authenticated: a flipped byte in its header or body fails, and so does a wrong passphrase.
    assert_eq!(Importer::default().decrypt(&source_keys(), V1_FIXTURE, "correct horse battery 43").unwrap_err(), err::DECRYPT);
    for i in [6usize, 20, 40, 61, file.len() - 1] {
        let mut f = file.clone();
        f[i] ^= 1;
        assert!(open(&f, PASS).is_err(), "v1 byte {i}");
    }
}

#[test]
fn the_public_part_is_readable_without_the_passphrase_and_holds_nothing_else() {
    let a = export().armored;
    assert_eq!(
        peek(&a).unwrap(),
        Peek { version: 3, exported_at: Some("2026-12-09T10:11:12Z".into()), device: Some("TEST-PC".into()) }
    );
    // Only the date and the name are in clear: no secret, no host, no backup field.
    let file = dearmor(&a).unwrap();
    let public = String::from_utf8(file[63..body_at(&file)].to_vec()).unwrap();
    let v: serde_json::Value = serde_json::from_str(&public).unwrap();
    assert_eq!(v.as_object().unwrap().len(), 2);
    for secret in ALL_SECRET_VALUES.iter().chain(["srv1.example.com", "orchestra-backup", "host:h-1"].iter()) {
        assert!(!file.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} visible");
    }
    // Without the name (Settings → Data): no "device" key at all.
    let no_name = PublicInfo { device: None, ..info() };
    let f = seal(b"{}", PASS, FAST, &no_name).unwrap();
    assert_eq!(peek(&armor(&f)).unwrap().device, None);
    assert!(!String::from_utf8_lossy(&f).contains("device"));
    assert_eq!(&open(&f, PASS).unwrap()[..], b"{}");
}

#[test]
fn changing_the_public_part_breaks_decryption() {
    // Same length, other date: someone relabelling an old backup as new must not get it opened.
    let file = dearmor(&export().armored).unwrap();
    let at = file.windows(10).position(|w| w == b"2026-12-09").unwrap();
    let mut f = file.clone();
    f[at..at + 10].copy_from_slice(b"2027-01-01");
    assert_eq!(peek(&armor(&f)).unwrap().exported_at.as_deref(), Some("2027-01-01T10:11:12Z"), "still well-formed");
    assert_eq!(open(&f, PASS).unwrap_err(), err::DECRYPT);
    // Dropping the device (a shorter public part, lengths fixed up) fails too.
    let n = u16::from_le_bytes([file[61], file[62]]) as usize;
    let short = br#"{"exportedAt":"2026-12-09T10:11:12Z"}"#;
    let mut g = file[..61].to_vec();
    g.extend_from_slice(&(short.len() as u16).to_le_bytes());
    g.extend_from_slice(short);
    g.extend_from_slice(&file[63 + n..]);
    assert!(peek(&armor(&g)).is_ok());
    assert_eq!(open(&g, PASS).unwrap_err(), err::DECRYPT);
}

#[test]
fn a_malformed_public_part_is_refused_before_the_kdf() {
    let file = dearmor(&export().armored).unwrap();
    let n = u16::from_le_bytes([file[61], file[62]]) as usize;
    let with = |public: &[u8]| -> Vec<u8> {
        let mut g = file[..61].to_vec();
        g.extend_from_slice(&(public.len() as u16).to_le_bytes());
        g.extend_from_slice(public);
        g.extend_from_slice(&file[63 + n..]);
        g
    };
    let bad: Vec<Vec<u8>> = vec![
        b"".to_vec(),
        b"not json".to_vec(),
        br#"{}"#.to_vec(),
        br#"{"exportedAt":"2026-12-09"}"#.to_vec(),
        br#"{"exportedAt":"2026-12-09T10:11:12+01:00"}"#.to_vec(),
        br#"{"exportedAt":"2026-12-09T10:11:12Z","device":""}"#.to_vec(),
        br#"{"exportedAt":"2026-12-09T10:11:12Z","device":" PC"}"#.to_vec(),
        "{\"exportedAt\":\"2026-12-09T10:11:12Z\",\"device\":\"PC\\u202eEXE\"}".as_bytes().to_vec(),
        br#"{"exportedAt":"2026-12-09T10:11:12Z","device":"PC\nX"}"#.to_vec(),
        br#"{"exportedAt":"2026-12-09T10:11:12Z","device":"PC X"}"#.to_vec(),
        "{\"exportedAt\":\"2026-12-09T10:11:12Z\",\"device\":\"PC\u{0435}\"}".as_bytes().to_vec(), // Cyrillic look-alike
        format!(r#"{{"exportedAt":"2026-12-09T10:11:12Z","device":"{}"}}"#, "x".repeat(65)).into_bytes(),
        br#"{"exportedAt":"2026-12-09T10:11:12Z","secret":"x"}"#.to_vec(),
        vec![b' '; 513],
    ];
    for b in bad {
        let f = with(&b);
        let t0 = Instant::now();
        assert_eq!(open(&f, PASS).unwrap_err(), err::FORMAT, "{:?}", String::from_utf8_lossy(&b));
        assert!(peek(&armor(&f)).is_err());
        assert!(t0.elapsed() < Duration::from_millis(1000), "the KDF ran for a refused file");
    }
    // A length pointing past the end of the file.
    let mut f = file.clone();
    f[61..63].copy_from_slice(&u16::MAX.to_le_bytes());
    assert_eq!(open(&f, PASS).unwrap_err(), err::FORMAT);
}

#[test]
fn the_device_name_is_cleaned_before_it_is_written() {
    assert_eq!(clean_device("  DESKTOP-ABC  "), Some("DESKTOP-ABC".into()));
    assert_eq!(clean_device("Mi PC ñ"), Some("MiPC".into()));
    assert_eq!(clean_device("PC\u{200b}X"), Some("PCX".into()), "zero-width space");
    assert_eq!(clean_device("PC\u{202e}exe.txt"), Some("PCexe.txt".into()));
    assert_eq!(clean_device("a\nb\tc"), Some("abc".into()));
    assert_eq!(clean_device(" \u{200f} "), None);
    assert_eq!(clean_device(&"x".repeat(100)).unwrap().chars().count(), MAX_DEVICE_CHARS);
    // `now` refuses a name that would make the file unreadable, rather than writing it.
    assert_eq!(PublicInfo::now(Some(" bad ".into())).device, None);
    assert!(good_timestamp(&PublicInfo::now(None).exported_at));
}

// ---------- format 3: a version 2 file, account tokens (opt-in) and known hosts ----------

const TOKEN_A: &str = "sk-ant-oat01-AAAAAAAAAAAAAAAAAAAAAAAA_aaaa-1";
const TOKEN_B: &str = "sk-ant-oat01-BBBBBBBBBBBBBBBBBBBBBBBB_bbbb-2";
const ED_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAICJy3qGYqCp4bYB37rkEwXEAUblilFvFT/OoUF69RCDZ";

/// A backup with a folder account and an SSH-only one, and a vault holding their tokens (plus one of another account).
fn token_backup() -> String {
    let mut v: serde_json::Value = serde_json::from_str(&backup_json()).unwrap();
    v["accounts"] = serde_json::json!([{ "id": "acc-a", "name": "A", "dir": "C:\\\\Users\\\\me\\\\.claude-a", "provider": "claude" }]);
    v["sshOnlyAccounts"] = serde_json::json!([{ "id": "acc-b", "name": "B", "provider": "claude", "sshOnly": true }]);
    v.to_string()
}
fn token_store() -> FakeStore {
    let s = source_store();
    s.set("claude-token:acc-a", TOKEN_A).unwrap();
    s.set("claude-token:acc-b", TOKEN_B).unwrap();
    s.set("claude-token:acc-other", "sk-ant-oat01-CCCCCCCCCCCCCCCCCCCCCCCC").unwrap();
    s
}
fn tokens_asked() -> Vec<String> {
    vec!["claude-token:acc-a".into(), "claude-token:acc-b".into(), "claude-token:acc-other".into(), "CLAUDE-TOKEN:acc-a".into()]
}

#[test]
fn a_version_2_file_still_decrypts_as_a_plain_backup() {
    let p = serde_json::json!({ "v": 1, "backup": serde_json::from_str::<serde_json::Value>(&backup_json()).unwrap(),
        "secrets": [{ "key": "host:h-1:password", "value": PW_VALUE }] });
    let file = armor(&seal_as(2, p.to_string().as_bytes(), PASS, FAST, &info()).unwrap());
    assert_eq!(peek(&file).unwrap().version, 2);
    let d = Importer::default().decrypt(&source_keys(), &file, PASS).unwrap();
    assert!(!d.full, "an older file's backup is a plain one");
    assert!(d.known_hosts.is_empty());
    assert_eq!(d.secrets.len(), 1);
    // A version 2 file can't carry a token or known hosts (they came with format 3).
    let tok = serde_json::json!({ "v": 1, "backup": {}, "secrets": [{ "key": "claude-token:acc-a", "value": TOKEN_A }] });
    let f = armor(&seal_as(2, tok.to_string().as_bytes(), PASS, FAST, &info()).unwrap());
    assert_eq!(Importer::default().decrypt(&source_keys(), &f, PASS).unwrap_err(), err::CONTENT);
    let kh = serde_json::json!({ "v": 1, "backup": {}, "secrets": [], "knownHosts": [{ "hostId": "h-1", "host": "srv1.example.com", "port": 22, "keys": [ED_KEY] }] });
    let f = armor(&seal_as(2, kh.to_string().as_bytes(), PASS, FAST, &info()).unwrap());
    assert_eq!(Importer::default().decrypt(&source_keys(), &f, PASS).unwrap_err(), err::CONTENT);
}

#[test]
fn tokens_travel_only_with_the_opt_in_and_only_for_the_backups_accounts() {
    let kh = FakeKh::default();
    let without = export_with(&token_store(), &source_keys(), &kh, &token_backup(), &in_use(), &[], PASS, FAST, &info()).unwrap();
    assert!(!without.secrets.iter().any(|s| s.to_lowercase().starts_with("claude-token:")), "{:?}", without.secrets);
    let with = export_with(&token_store(), &source_keys(), &kh, &token_backup(), &in_use(), &tokens_asked(), PASS, FAST, &info()).unwrap();
    let mut toks: Vec<&String> = with.secrets.iter().filter(|s| s.starts_with("claude-token:")).collect();
    toks.sort();
    assert_eq!(toks, ["claude-token:acc-a", "claude-token:acc-b"], "not another account's, not an odd spelling");
    let d = Importer::default().decrypt(&source_keys(), &with.armored, PASS).unwrap();
    assert!(d.full);
    let json = serde_json::to_string(&d).unwrap();
    assert!(!json.contains(TOKEN_A) && !json.contains(TOKEN_B), "token values never reach the page");
}

#[test]
fn a_token_that_is_not_token_shaped_is_not_exported_and_a_crafted_one_is_refused() {
    let s = token_store();
    s.set("claude-token:acc-a", "hunter2-not-a-token").unwrap();
    let e = export_with(&s, &source_keys(), &FakeKh::default(), &token_backup(), &in_use(), &tokens_asked(), PASS, FAST, &info()).unwrap();
    assert!(!e.secrets.contains(&"claude-token:acc-a".to_string()));
    for bad in [
        serde_json::json!([{ "key": "claude-token:acc-a", "value": "sk-ant-api03-notanoauthtoken000" }]),
        serde_json::json!([{ "key": "claude-token:acc-a", "value": "sk-ant-oat01-a b\nc0123456789" }]),
        serde_json::json!([{ "key": "claude-token:a b", "value": TOKEN_A }]),
        serde_json::json!([{ "key": "Claude-Token:acc-a", "value": TOKEN_A }]),
        serde_json::json!([{ "key": "claude-token:acc-a", "value": TOKEN_A }, { "key": "claude-token:ACC-A", "value": TOKEN_B }]),
    ] {
        assert_eq!(Importer::default().decrypt(&source_keys(), &crafted(bad.clone()), PASS).unwrap_err(), err::CONTENT, "{bad}");
    }
}

#[test]
fn a_token_only_goes_to_a_token_entry_and_never_twice_to_one_entry() {
    let sealed = export_with(&token_store(), &source_keys(), &FakeKh::default(), &token_backup(), &in_use(), &tokens_asked(), PASS, FAST, &info()).unwrap();
    for plan in [
        vec![item("claude-token:acc-a", "host:h-1:password", true)],
        vec![item("host:h-1:password", "claude-token:acc-a", true)],
        vec![item("claude-token:acc-a", "CLAUDE-TOKEN:acc-z", true)],
        vec![item("claude-token:acc-a", "claude-token:acc-z", true), item("claude-token:acc-b", "claude-token:ACC-Z", true)],
    ] {
        let imp = Importer::default();
        let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
        let target = FakeStore::default();
        assert_eq!(imp.apply(&target, &source_keys(), &FakeKh::default(), &d.token, &plan, &[]).unwrap_err(), err::PLAN);
        assert!(target.map.borrow().is_empty());
    }
    // A merge that re-IDed the account: allowed, token to token; an existing token is kept unless overwriting.
    let imp = Importer::default();
    let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    let target = FakeStore::with(&[("claude-token:acc-b", "sk-ant-oat01-ALREADYHEREALREADYHERE00")]);
    let plan = [item("claude-token:acc-a", "claude-token:acc-new", false), item("claude-token:acc-b", "claude-token:acc-b", false)];
    let r = imp.apply(&target, &source_keys(), &FakeKh::default(), &d.token, &plan, &[]).unwrap();
    assert_eq!(r.written, ["claude-token:acc-new"]);
    assert_eq!(r.kept, ["claude-token:acc-b"]);
    assert_eq!(target.value("claude-token:acc-new").as_deref(), Some(TOKEN_A));
}

fn kh_source() -> FakeKh {
    let mut kh = FakeKh::default();
    kh.places.insert("srv1.example.com:0".into(), ("srv1.example.com".into(), 22));
    kh.places.insert("srv2.example.com:0".into(), ("10.0.0.2".into(), 2222));
    kh.keys.borrow_mut().insert("srv1.example.com:22".into(), vec![ED_KEY.into()]);
    kh.keys.borrow_mut().insert("10.0.0.2:2222".into(), vec![ED_KEY.into(), "ssh-rsa not*base64".into()]);
    kh
}

#[test]
fn known_hosts_travel_and_are_listed_with_fingerprints() {
    let sealed = export_with(&source_store(), &source_keys(), &kh_source(), &backup_json(), &in_use(), &[], PASS, FAST, &info()).unwrap();
    let d = Importer::default().decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    assert_eq!(d.known_hosts.len(), 2);
    assert_eq!(d.known_hosts[0], KnownHostName {
        host_id: "h-1".into(), host: "srv1.example.com".into(), port: 22,
        fingerprints: vec!["SHA256:QdmizYy61MB96NGyVJthrCS+ez63ogtKD+yCvF/Dbl8".into()], // what ssh-keygen -l prints for it
    });
    assert_eq!(d.known_hosts[1].host, "10.0.0.2");
    assert_eq!(d.known_hosts[1].fingerprints.len(), 1, "an invalid key line is dropped at export");
}

#[test]
fn a_known_host_is_only_appended_where_ssh_resolves_the_same_place_and_nothing_is_known_yet() {
    let sealed = export_with(&source_store(), &source_keys(), &kh_source(), &backup_json(), &in_use(), &[], PASS, FAST, &info()).unwrap();
    let hk = |id: &str, host: &str| HostKeyItem { host_id: id.into(), host: host.into(), port: None, user: None, proxy_jump: None };
    // Here: srv1 resolves the same and is unknown; srv2 resolves somewhere else.
    let mut here = FakeKh::default();
    here.places.insert("srv1.example.com:0".into(), ("srv1.example.com".into(), 22));
    here.places.insert("srv2.example.com:0".into(), ("10.9.9.9".into(), 22));
    let imp = Importer::default();
    let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    let r = imp.apply(&FakeStore::default(), &source_keys(), &here, &d.token, &[], &[hk("h-1", "srv1.example.com"), hk("h-2", "srv2.example.com")]).unwrap();
    assert_eq!(r.hosts_written, ["h-1"]);
    assert_eq!(r.hosts_skipped, ["h-2"]);
    assert_eq!(here.appended.borrow().as_slice(), [("srv1.example.com".to_string(), 22u16, vec![ED_KEY.to_string()])]);
    // A host that already has a key here: nothing is added next to it (it would widen what ssh accepts).
    let other = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOTHERKEYOTHERKEYOTHERKEYOTHERKEYOTHERKEY00";
    let known = FakeKh::default();
    let mut known = known;
    known.places.insert("srv1.example.com:0".into(), ("srv1.example.com".into(), 22));
    known.keys.borrow_mut().insert("srv1.example.com:22".into(), vec![other.into()]);
    let imp = Importer::default();
    let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    let r = imp.apply(&FakeStore::default(), &source_keys(), &known, &d.token, &[], &[hk("h-1", "srv1.example.com")]).unwrap();
    assert_eq!(r.hosts_kept, ["h-1"]);
    assert!(known.appended.borrow().is_empty());
    // An alias or another known_hosts file here (no place): skipped. A host id the file does not have, or twice: the plan is refused.
    let imp = Importer::default();
    let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
    let r = imp.apply(&FakeStore::default(), &source_keys(), &FakeKh::default(), &d.token, &[], &[hk("h-1", "srv1.example.com")]).unwrap();
    assert_eq!(r.hosts_skipped, ["h-1"]);
    for bad in [vec![hk("h-9", "srv1.example.com")], vec![hk("h-1", "srv1.example.com"), hk("h-1", "srv1.example.com")]] {
        let imp = Importer::default();
        let d = imp.decrypt(&source_keys(), &sealed.armored, PASS).unwrap();
        assert_eq!(imp.apply(&FakeStore::default(), &source_keys(), &here, &d.token, &[], &bad).unwrap_err(), err::PLAN);
    }
}

#[test]
fn crafted_known_hosts_are_refused_whole() {
    let mk = |kh: serde_json::Value| {
        let p = serde_json::json!({ "v": 2, "backup": {}, "secrets": [], "knownHosts": kh });
        armor(&seal(p.to_string().as_bytes(), PASS, FAST, &info()).unwrap())
    };
    for bad in [
        serde_json::json!([{ "hostId": "h-1", "host": "srv", "port": 22, "keys": [] }]),
        serde_json::json!([{ "hostId": "h-1", "host": "srv", "port": 22, "keys": ["@revoked ssh-ed25519 AAAA"] }]),
        serde_json::json!([{ "hostId": "h-1", "host": "srv *", "port": 22, "keys": [ED_KEY] }]),
        serde_json::json!([{ "hostId": "h-1", "host": "SRV", "port": 22, "keys": [ED_KEY] }]),
        serde_json::json!([{ "hostId": "h-1", "host": "srv", "port": 0, "keys": [ED_KEY] }]),
        serde_json::json!([{ "hostId": "-x", "host": "srv", "port": 22, "keys": [ED_KEY] }]),
        serde_json::json!([{ "hostId": "h-1", "host": "srv", "port": 22, "keys": [ED_KEY] }, { "hostId": "h-1", "host": "srv2", "port": 22, "keys": [ED_KEY] }]),
        serde_json::json!([{ "hostId": "h-1", "host": "srv", "port": 22, "keys": vec![ED_KEY; 9] }]),
        serde_json::json!([{ "hostId": "h-1", "host": "srv", "port": 22, "keys": [ED_KEY], "extra": 1 }]),
    ] {
        assert_eq!(Importer::default().decrypt(&source_keys(), &mk(bad.clone()), PASS).unwrap_err(), err::CONTENT, "{bad}");
    }
    assert!(Importer::default().decrypt(&source_keys(), &mk(serde_json::json!([{ "hostId": "h-1", "host": "srv", "port": 22, "keys": [ED_KEY] }])), PASS).is_ok());
}

/// UI-07: an export is refused when the file would exceed what an import reads back (either cap), and accepted up to it.
#[test]
fn an_export_the_importer_would_refuse_is_never_made() {
    assert_eq!(fits_import(MAX_FILE_BYTES, MAX_ARMORED_BYTES), Ok(()));
    assert_eq!(fits_import(MAX_FILE_BYTES + 1, 10), Err(err::EXPORT_TOO_BIG));
    assert_eq!(fits_import(10, MAX_ARMORED_BYTES + 1), Err(err::EXPORT_TOO_BIG));
    // The armour grows a sealed file by about 4/3 plus a line break every 64 characters: a sealed file right at the file cap
    // would not fit the armour cap, so the armour check is what stops it.
    let near = vec![0u8; MAX_FILE_BYTES];
    let a = armor(&near);
    assert!(a.len() > MAX_ARMORED_BYTES);
    assert_eq!(fits_import(near.len(), a.len()), Err(err::EXPORT_TOO_BIG));
    // Whatever passes the export check is read back by the importer's armour reader.
    let ok = vec![7u8; 1024];
    let a = armor(&ok);
    assert_eq!(fits_import(ok.len(), a.len()), Ok(()));
    assert_eq!(dearmor(&a).unwrap(), ok);
}
