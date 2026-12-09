//! Encrypted full backup: the plain backup (built and validated by `src/lib/backup.ts`) plus Orchestra's own vault secrets,
//! sealed with a passphrase. Written from scratch for Orchestra on standard RustCrypto crates (no code copied).
//!
//! Security rules (docs/SECURITY.md, "Encrypted backup"):
//! - Only this module puts secrets in a file, and only encrypted. The plain backup never carries them.
//! - The passphrase is never stored, logged or echoed in an error. It is moved into `Zeroizing` buffers as soon as it
//!   arrives and wiped after use (best effort: the copies made by the webview and the IPC layer cannot be wiped).
//! - Secret VALUES never go back to the frontend. Exporting writes the file from here, behind a native save dialog, and
//!   returns only the path and the secret names. Decrypting returns the non-secret backup JSON and the secret names; the
//!   values stay in this process (`Pending`) until the user applies the import, and are written to the vault from here.
//! - Only vault entries in the allowlist (`classify`) are exported or written: `host:<id>:password|passphrase`,
//!   `key:<name>:passphrase` and the addon keys in `ADDON_KEYS`. Never `tmp:`, `test:` or anything else, and never another
//!   app's credentials (the vault only reads Orchestra's own service).
//! - Agent logins (Claude `.credentials.json`, OAuth tokens) are not vault entries and are never read here.
//!
//! File format, version 1 (integers little-endian). The whole header is the AEAD associated data, so changing any byte of
//! it (parameters, salt, nonce, version, ids) makes decryption fail:
//!
//! ```text
//! offset size field
//!      0    6 magic "ORCHBK"
//!      6    1 format version (1)
//!      7    1 KDF id (1 = Argon2id, version 0x13)
//!      8    4 Argon2 memory cost, KiB
//!     12    4 Argon2 time cost (passes)
//!     16    4 Argon2 parallelism (lanes)
//!     20   16 salt (random)
//!     36    1 AEAD id (1 = XChaCha20-Poly1305)
//!     37   24 nonce (random)
//!     61    - ciphertext || 16-byte Poly1305 tag
//! ```
//!
//! The bytes are stored base64-armoured (64 characters per line) between `BEGIN`/`END` lines, so the file is plain ASCII.
//! The plaintext is JSON: `{"v":1,"backup":<plain backup object>,"secrets":[{"key":"host:h1:password","value":"…"},
//! {"key":"key:id_ed25519:passphrase","value":"…","fp":"SHA256:…"}]}`. A key passphrase carries the fingerprint of its
//! public key and is only restored onto a key with the same fingerprint.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

pub const MAGIC: &[u8; 6] = b"ORCHBK";
pub const FORMAT_VERSION: u8 = 1;
const KDF_ARGON2ID: u8 = 1;
const AEAD_XCHACHA20POLY1305: u8 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
pub const HEADER_LEN: usize = 6 + 1 + 1 + 4 + 4 + 4 + SALT_LEN + 1 + NONCE_LEN;
const SALT_AT: usize = 20;
const NONCE_AT: usize = 37;

/// Argon2id cost used when exporting: 64 MiB, 3 passes, 1 lane (the memory and passes of RFC 9106's second recommended option;
/// the crate runs lanes one after another, so more lanes would only cost us time).
/// Roughly half a second on a current PC; every passphrase guess costs an attacker the same memory and time.
pub const DEFAULT_KDF: KdfParams = KdfParams { m_kib: 64 * 1024, t: 3, p: 1 };
/// What an imported file may ask for. Below the minimum is weaker than we ever write (OWASP's floor is 19 MiB / 2 passes);
/// above the maximum is a denial of service (a file asking for gigabytes of RAM).
const MIN_M_KIB: u32 = 19 * 1024;
const MAX_M_KIB: u32 = 256 * 1024;
const MIN_T: u32 = 2;
const MAX_T: u32 = 10;
const MAX_P: u32 = 4;

pub const BEGIN: &str = "-----BEGIN ORCHESTRA ENCRYPTED BACKUP-----";
pub const END: &str = "-----END ORCHESTRA ENCRYPTED BACKUP-----";
pub const FILE_EXTENSION: &str = "orchbak";
/// Input caps, checked before any decoding or key derivation (an imported file is untrusted).
pub const MAX_ARMORED_BYTES: usize = 8 * 1024 * 1024;
const MAX_FILE_BYTES: usize = 6 * 1024 * 1024;
/// Same cap as the plain backup (`MAX_BACKUP_BYTES` in backup.ts).
const MAX_BACKUP_JSON_BYTES: usize = 5 * 1024 * 1024;
/// Same caps as the plain backup (`BACKUP_LIMITS.hosts`) and the key manager.
const MAX_HOSTS: usize = 500;
const MAX_KEYS: usize = 500;
const MAX_SECRETS: usize = 2 * MAX_HOSTS + MAX_KEYS + 16;
/// The vault's own limit for one secret (vault.rs `MAX_SECRET_CHARS`).
const MAX_SECRET_CHARS: usize = 1000;

pub const MIN_PASSPHRASE_CHARS: usize = 12;
pub const MIN_PASSPHRASE_DISTINCT: usize = 6;
const MAX_PASSPHRASE_CHARS: usize = 1024;
/// Decrypted secrets wait this long for the user to apply the import, then they are dropped.
const PENDING_TTL: Duration = Duration::from_secs(10 * 60);

/// Vault entries owned by addons that travel in the encrypted backup (exact names).
pub const ADDON_KEYS: &[&str] = &[crate::second_opinion::KEY_OPENROUTER];

// ---------- errors: fixed codes, never the passphrase, a secret, or the text of a lower-level error ----------

/// Error codes returned to the frontend, which maps them to translated messages (encbackup.ts `errorKey`).
pub mod err {
    pub const PASSPHRASE_WEAK: &str = "encbackup:passphrase-weak";
    pub const NOT_ENCRYPTED: &str = "encbackup:not-encrypted";
    pub const TOO_BIG: &str = "encbackup:too-big";
    pub const FORMAT: &str = "encbackup:format";
    pub const FUTURE: &str = "encbackup:future";
    pub const PARAMS: &str = "encbackup:params";
    pub const DECRYPT: &str = "encbackup:wrong-passphrase-or-damaged";
    pub const CONTENT: &str = "encbackup:content";
    pub const BACKUP_JSON: &str = "encbackup:backup-json";
    pub const WRITE: &str = "encbackup:write";
    pub const INTERNAL: &str = "encbackup:internal";
    pub const EXPIRED: &str = "encbackup:expired";
    pub const PLAN: &str = "encbackup:plan";
}

// ---------- crypto ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

impl KdfParams {
    fn in_bounds(&self) -> bool {
        (MIN_M_KIB..=MAX_M_KIB).contains(&self.m_kib) && (MIN_T..=MAX_T).contains(&self.t) && (1..=MAX_P).contains(&self.p)
    }
}

/// Unicode NFC, so the same passphrase typed on another PC or keyboard layout derives the same key.
fn normalize(pass: &str) -> Zeroizing<String> {
    // Sized up front (NFC grows text at most 3x) so pushing never reallocates and leaves an unwiped copy behind.
    let mut out = Zeroizing::new(String::with_capacity(pass.len() * 3 + 4));
    out.extend(pass.nfc());
    out
}

/// Minimum passphrase rule, enforced here so no caller can skip it: 12 characters or more, with at least 6 different ones.
/// The export screen adds more checks (sequences, the word "orchestra", host names) in encbackup.ts `passphraseProblem`.
pub fn passphrase_ok(pass: &str) -> bool {
    let p = normalize(pass);
    let n = p.chars().count();
    if !(MIN_PASSPHRASE_CHARS..=MAX_PASSPHRASE_CHARS).contains(&n) {
        return false;
    }
    let mut distinct: Zeroizing<Vec<char>> = Zeroizing::new(Vec::with_capacity(MIN_PASSPHRASE_DISTINCT));
    for c in p.chars() {
        if !distinct.contains(&c) {
            distinct.push(c);
            if distinct.len() >= MIN_PASSPHRASE_DISTINCT {
                return true;
            }
        }
    }
    false
}

fn random<const N: usize>() -> Result<[u8; N], &'static str> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|_| err::INTERNAL)?;
    Ok(b)
}

/// One key derivation at a time: each can take up to 256 MiB.
static KDF_LOCK: Mutex<()> = Mutex::new(());

fn derive_key(pass: &str, salt: &[u8], kdf: KdfParams) -> Result<Zeroizing<[u8; 32]>, &'static str> {
    let params = Params::new(kdf.m_kib, kdf.t, kdf.p, Some(32)).map_err(|_| err::PARAMS)?;
    let pass = normalize(pass);
    let mut key = Zeroizing::new([0u8; 32]);
    let _one = KDF_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pass.as_bytes(), salt, key.as_mut())
        .map_err(|_| err::INTERNAL)?;
    Ok(key)
}

fn header(kdf: KdfParams, salt: &[u8; SALT_LEN], nonce: &[u8; NONCE_LEN]) -> Vec<u8> {
    let mut h = Vec::with_capacity(HEADER_LEN);
    h.extend_from_slice(MAGIC);
    h.push(FORMAT_VERSION);
    h.push(KDF_ARGON2ID);
    h.extend_from_slice(&kdf.m_kib.to_le_bytes());
    h.extend_from_slice(&kdf.t.to_le_bytes());
    h.extend_from_slice(&kdf.p.to_le_bytes());
    h.extend_from_slice(salt);
    h.push(AEAD_XCHACHA20POLY1305);
    h.extend_from_slice(nonce);
    debug_assert_eq!(h.len(), HEADER_LEN);
    h
}

/// Encrypts `plaintext` with a key derived from `pass`. Fresh random salt and nonce every time.
pub fn seal(plaintext: &[u8], pass: &str, kdf: KdfParams) -> Result<Vec<u8>, &'static str> {
    if !passphrase_ok(pass) {
        return Err(err::PASSPHRASE_WEAK);
    }
    if !kdf.in_bounds() {
        return Err(err::PARAMS);
    }
    let salt = random::<SALT_LEN>()?;
    let nonce = random::<NONCE_LEN>()?;
    let key = derive_key(pass, &salt, kdf)?;
    let head = header(kdf, &salt, &nonce);
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_ref()).map_err(|_| err::INTERNAL)?;
    let body = cipher
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plaintext, aad: &head })
        .map_err(|_| err::INTERNAL)?;
    let mut out = head;
    out.extend_from_slice(&body);
    Ok(out)
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Reads the header without deriving anything: other files, newer formats and absurd parameters are refused first, each
/// with its own message (that information is public). Only the AEAD failure is one generic message.
fn parse_header(file: &[u8]) -> Result<KdfParams, &'static str> {
    if file.len() > MAX_FILE_BYTES {
        return Err(err::TOO_BIG);
    }
    if file.len() < MAGIC.len() || &file[..MAGIC.len()] != MAGIC {
        return Err(err::NOT_ENCRYPTED);
    }
    if file.len() < HEADER_LEN + TAG_LEN {
        return Err(err::FORMAT);
    }
    match file[6] {
        FORMAT_VERSION => {}
        0 => return Err(err::FORMAT),
        _ => return Err(err::FUTURE),
    }
    if file[7] != KDF_ARGON2ID || file[36] != AEAD_XCHACHA20POLY1305 {
        return Err(err::FUTURE);
    }
    let kdf = KdfParams { m_kib: u32_at(file, 8), t: u32_at(file, 12), p: u32_at(file, 16) };
    if !kdf.in_bounds() {
        return Err(err::PARAMS);
    }
    Ok(kdf)
}

/// Decrypts a file made by `seal`. A wrong passphrase and a modified byte give the same error (AEAD cannot tell them apart).
pub fn open(file: &[u8], pass: &str) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let kdf = parse_header(file)?;
    if pass.is_empty() || pass.chars().count() > MAX_PASSPHRASE_CHARS {
        return Err(err::DECRYPT);
    }
    let key = derive_key(pass, &file[SALT_AT..SALT_AT + SALT_LEN], kdf)?;
    open_with_key(file, &key)
}

fn open_with_key(file: &[u8], key: &[u8; 32]) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(|_| err::INTERNAL)?;
    cipher
        .decrypt(
            XNonce::from_slice(&file[NONCE_AT..NONCE_AT + NONCE_LEN]),
            Payload { msg: &file[HEADER_LEN..], aad: &file[..HEADER_LEN] },
        )
        .map(Zeroizing::new)
        .map_err(|_| err::DECRYPT)
}

pub fn armor(bytes: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut out = String::with_capacity(b64.len() + b64.len() / 64 + 100);
    out.push_str(BEGIN);
    out.push('\n');
    for chunk in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        out.push('\n');
    }
    out.push_str(END);
    out.push('\n');
    out
}

/// Strict reading of the armour: the BEGIN line, base64 lines (canonical, padded) and the END line, with nothing after it.
/// Line breaks may be LF or CRLF (a file that went through an editor or Git on Windows).
pub fn dearmor(text: &str) -> Result<Vec<u8>, &'static str> {
    if text.len() > MAX_ARMORED_BYTES {
        return Err(err::TOO_BIG);
    }
    // Leading and trailing whitespace (a paste, an editor) is fine; inside, only line breaks are.
    let t = text.trim_start_matches('\u{feff}').trim();
    let inner = t.strip_prefix(BEGIN).ok_or(err::NOT_ENCRYPTED)?.strip_suffix(END).ok_or(err::FORMAT)?;
    let b64: String = inner.chars().filter(|c| *c != '\r' && *c != '\n').collect();
    base64::engine::general_purpose::STANDARD.decode(b64.as_bytes()).map_err(|_| err::FORMAT)
}

// ---------- which vault entries may travel ----------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretClass {
    /// `host:<id>:password` or `host:<id>:passphrase`: the secret of a saved SSH host.
    Host { id: String, kind: &'static str },
    /// `key:<name>:passphrase`: the passphrase of a key in `~/.ssh`.
    KeyPassphrase { name: String },
    /// An addon's own entry (exact name in `ADDON_KEYS`).
    Addon { key: &'static str },
}

/// Same rule as `goodId` in backup.ts (host ids end up in a vault entry name).
fn good_host_id(id: &str) -> bool {
    let first_ok = id.chars().next().is_some_and(|f| f.is_ascii_alphanumeric());
    first_ok && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
}

/// The allowlist. Anything that is not one of these shapes is never exported, read or written by the encrypted backup.
pub fn classify(key: &str) -> Option<SecretClass> {
    if let Some(k) = ADDON_KEYS.iter().find(|k| **k == key) {
        return Some(SecretClass::Addon { key: k });
    }
    if let Some(rest) = key.strip_prefix("host:") {
        for kind in ["password", "passphrase"] {
            if let Some(id) = rest.strip_suffix(kind).and_then(|r| r.strip_suffix(':')) {
                return good_host_id(id).then(|| SecretClass::Host { id: id.to_string(), kind });
            }
        }
        return None;
    }
    if let Some(name) = key.strip_prefix("key:").and_then(|r| r.strip_suffix(":passphrase")) {
        return crate::vault::valid_key_name(name).is_ok().then(|| SecretClass::KeyPassphrase { name: name.to_string() });
    }
    None
}

/// Can the secret saved as `from` in the file be written to `to` here? Host secrets may move to another host id (a merge
/// renames colliding hosts) but never change kind; key passphrases and addon keys only go back to the same name.
pub fn compatible(from: &str, to: &str) -> bool {
    match (classify(from), classify(to)) {
        (Some(SecretClass::Host { kind: a, .. }), Some(SecretClass::Host { kind: b, .. })) => a == b,
        (Some(SecretClass::KeyPassphrase { .. }), Some(SecretClass::KeyPassphrase { .. }))
        | (Some(SecretClass::Addon { .. }), Some(SecretClass::Addon { .. })) => from == to,
        _ => false,
    }
}

// ---------- the vault and ~/.ssh, behind traits so the tests use fakes ----------

pub trait SecretStore {
    fn get(&self, key: &str) -> Option<Zeroizing<String>>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn exists(&self, key: &str) -> bool;
}

/// Windows Credential Manager, service `dev.orchestra.app` (vault.rs).
pub struct Vault;

impl SecretStore for Vault {
    fn get(&self, key: &str) -> Option<Zeroizing<String>> {
        crate::vault::get(key).map(Zeroizing::new)
    }
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        crate::vault::set(key, value)
    }
    fn exists(&self, key: &str) -> bool {
        crate::vault::exists(key)
    }
}

/// The SSH keys of this PC: names of the `*.pub` files and the fingerprint of each public key.
pub trait KeyDir {
    fn names(&self) -> Vec<String>;
    fn fingerprint(&self, name: &str) -> Option<String>;
}

/// `None` when the user folder cannot be found: no keys (never a path relative to the current folder).
pub struct SshDir(pub Option<PathBuf>);

impl KeyDir for SshDir {
    fn names(&self) -> Vec<String> {
        let Some(dir) = &self.0 else { return vec![] };
        let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
        rd.flatten()
            .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".pub")).map(str::to_string))
            .filter(|n| crate::vault::valid_key_name(n).is_ok())
            .take(MAX_KEYS)
            .collect()
    }
    fn fingerprint(&self, name: &str) -> Option<String> {
        crate::vault::valid_key_name(name).ok()?;
        pub_fingerprint(&self.0.as_ref()?.join(format!("{name}.pub")))
    }
}

/// `SHA256:<base64>` of the key blob in a `.pub` file, as `ssh-keygen -l` prints it. Only the public file is read.
pub fn pub_fingerprint(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 16 * 1024 {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    let line = text.lines().find(|l| !l.trim().is_empty())?;
    let blob = line.split_whitespace().nth(1)?;
    let raw = base64::engine::general_purpose::STANDARD.decode(blob).ok()?;
    Some(format!("SHA256:{}", base64::engine::general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(&raw))))
}

// ---------- payload ----------

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretEntry {
    key: String,
    value: Zeroizing<String>,
    /// Key passphrases only: fingerprint of the public key the passphrase belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fp: Option<String>,
}

#[derive(Serialize)]
struct PayloadOut<'a> {
    v: u32,
    backup: &'a RawValue,
    secrets: &'a [SecretEntry],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PayloadIn {
    v: u32,
    backup: Box<RawValue>,
    #[serde(default)]
    secrets: Vec<SecretEntry>,
}

/// Names of the vault entries to look for when exporting. Derived only from the backup's own host ids, the key files in
/// `~/.ssh` and the fixed addon names, then filtered by the allowlist. A host entry also has to be in `in_use`: the entries
/// the frontend says the host uses now (its "has a saved password / passphrase" flag). An entry left behind under a host id
/// (saved for an address the host no longer has) never travels: on import it would be paired with the host's new address.
fn candidates(backup: &serde_json::Value, key_names: &[String], in_use: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut push = |k: String| {
        if classify(&k).is_some() && !out.contains(&k) {
            out.push(k);
        }
    };
    if let Some(hosts) = backup.get("hosts").and_then(|h| h.as_array()) {
        for h in hosts.iter().take(MAX_HOSTS) {
            if let Some(id) = h.get("id").and_then(|v| v.as_str()) {
                for k in [format!("host:{id}:password"), format!("host:{id}:passphrase")] {
                    if in_use.contains(&k) {
                        push(k);
                    }
                }
            }
        }
    }
    for n in key_names.iter().take(MAX_KEYS) {
        push(format!("key:{n}:passphrase"));
    }
    for k in ADDON_KEYS {
        push((*k).to_string());
    }
    out
}

/// Checks that the frontend handed us a plain Orchestra backup (it becomes the non-secret half of the file).
fn check_backup_json(json: &str) -> Result<serde_json::Value, &'static str> {
    if json.len() > MAX_BACKUP_JSON_BYTES {
        return Err(err::TOO_BIG);
    }
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| err::BACKUP_JSON)?;
    if v.get("app").and_then(|a| a.as_str()) != Some("orchestra-backup") {
        return Err(err::BACKUP_JSON);
    }
    Ok(v)
}

/// The armoured file and the names of the secrets inside it.
pub struct Sealed {
    pub armored: String,
    pub secrets: Vec<String>,
}

/// Builds the encrypted file. Validation runs first and fails fast (before the save dialog, in the command).
pub fn export_with(
    store: &dyn SecretStore,
    keys: &dyn KeyDir,
    backup_json: &str,
    in_use: &[String],
    pass: &str,
    kdf: KdfParams,
) -> Result<Sealed, &'static str> {
    if !passphrase_ok(pass) {
        return Err(err::PASSPHRASE_WEAK);
    }
    let backup = check_backup_json(backup_json)?;
    let raw = RawValue::from_string(backup_json.to_string()).map_err(|_| err::BACKUP_JSON)?;
    let mut secrets: Vec<SecretEntry> = vec![];
    let mut room = 0usize;
    for key in candidates(&backup, &keys.names(), in_use) {
        let fp = match classify(&key) {
            Some(SecretClass::KeyPassphrase { name }) => match keys.fingerprint(&name) {
                Some(f) => Some(f),
                None => continue, // no readable public key: nothing to bind the passphrase to
            },
            _ => None,
        };
        if let Some(value) = store.get(&key) {
            if !value.is_empty() && value.chars().count() <= MAX_SECRET_CHARS {
                room += key.len() + value.len() * 6 + 96; // worst case JSON escaping (\uXXXX)
                secrets.push(SecretEntry { key, value, fp });
            }
        }
    }
    let names = secrets.iter().map(|s| s.key.clone()).collect();
    // Sized up front so serialization never reallocates (a reallocation would leave unwiped copies of the secrets).
    let mut plain = Zeroizing::new(Vec::with_capacity(backup_json.len() + room + 64));
    serde_json::to_writer(&mut *plain, &PayloadOut { v: 1, backup: &raw, secrets: &secrets }).map_err(|_| err::INTERNAL)?;
    let sealed = seal(&plain, pass, kdf)?;
    Ok(Sealed { armored: armor(&sealed), secrets: names })
}

// ---------- import: decrypt, keep the secrets here, apply what the user picked ----------

struct Pending {
    token: [u8; 16],
    secrets: Vec<SecretEntry>,
    at: Instant,
}

/// Decrypted secrets waiting for "Import selected". One import at a time: a new decryption replaces the old one, and
/// applying, discarding or expiring drops them (the values are wiped on drop: `Zeroizing`).
#[derive(Default)]
pub struct Importer {
    pending: Mutex<Option<Pending>>,
    /// How long decrypted secrets wait (`PENDING_TTL`; the tests shorten it).
    ttl: Option<Duration>,
}

/// One secret of the decrypted file, as the frontend sees it: the name, never the value.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SecretName {
    pub key: String,
    /// False for a key passphrase whose key is not on this PC (or is a different key with the same file name).
    pub applicable: bool,
}

/// What the frontend gets after decrypting: the non-secret backup (validated again by `parseBackup`) and secret names.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Decrypted {
    pub token: String,
    pub backup: String,
    pub secrets: Vec<SecretName>,
}

#[derive(Debug, Deserialize)]
pub struct ApplyItem {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport {
    pub written: Vec<String>,
    /// Already saved here and not overwritten (merge).
    pub kept: Vec<String>,
    /// A key passphrase whose key is not on this PC, or is another key with the same name.
    pub mismatched: Vec<String>,
    /// The vault refused it. Only the name is reported, never the vault's message.
    pub failed: Vec<String>,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex16(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn ct_eq(a: &[u8; 16], b: &[u8; 16]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn key_matches(keys: &dyn KeyDir, s: &SecretEntry) -> bool {
    match classify(&s.key) {
        Some(SecretClass::KeyPassphrase { name }) => s.fp.is_some() && keys.fingerprint(&name) == s.fp,
        _ => true,
    }
}

impl Importer {
    pub fn with_ttl(ttl: Duration) -> Self {
        Importer { pending: Mutex::new(None), ttl: Some(ttl) }
    }

    fn ttl(&self) -> Duration {
        self.ttl.unwrap_or(PENDING_TTL)
    }

    pub fn decrypt(&self, keys: &dyn KeyDir, armored: &str, pass: &str) -> Result<Decrypted, &'static str> {
        let file = dearmor(armored)?;
        let plain = open(&file, pass)?;
        let payload: PayloadIn = serde_json::from_slice(&plain).map_err(|_| err::CONTENT)?;
        if payload.v != 1 || payload.secrets.len() > MAX_SECRETS {
            return Err(err::CONTENT);
        }
        // Our exporter never writes an entry outside the allowlist, a repeated one, an empty or oversized value, or a key
        // passphrase without its fingerprint: a file that has one was not made by Orchestra and is refused whole.
        for (i, s) in payload.secrets.iter().enumerate() {
            let class = classify(&s.key);
            let ok = class.is_some()
                && !s.value.is_empty()
                && s.value.chars().count() <= MAX_SECRET_CHARS
                && !payload.secrets[..i].iter().any(|x| x.key == s.key)
                && (matches!(class, Some(SecretClass::KeyPassphrase { .. })) == s.fp.is_some());
            if !ok {
                return Err(err::CONTENT);
            }
        }
        let token = random::<16>()?;
        let names = payload.secrets.iter().map(|s| SecretName { key: s.key.clone(), applicable: key_matches(keys, s) }).collect();
        let backup = payload.backup.get().to_string();
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Pending { token, secrets: payload.secrets, at: Instant::now() });
        Ok(Decrypted { token: hex(&token), backup, secrets: names })
    }

    pub fn discard(&self) {
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Drops the pending secrets if they belong to this token and are older than the time limit.
    pub fn expire(&self, token: &str) {
        let mut g = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let same = unhex16(token).is_some_and(|t| g.as_ref().is_some_and(|p| ct_eq(&p.token, &t)));
        if same && g.as_ref().is_some_and(|p| p.at.elapsed() >= self.ttl()) {
            *g = None;
        }
    }

    /// Writes the picked secrets. Every item is checked against the decrypted file (`from`), the allowlist and the kind
    /// (`compatible`), with no repeated source or target; one bad item refuses the whole plan before anything is written.
    /// The token is single-use: the pending secrets are dropped whatever happens.
    pub fn apply(
        &self,
        store: &dyn SecretStore,
        keys: &dyn KeyDir,
        token: &str,
        items: &[ApplyItem],
    ) -> Result<ApplyReport, &'static str> {
        let pending = self.pending.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some(p) = pending else { return Err(err::EXPIRED) };
        let Some(t) = unhex16(token) else { return Err(err::EXPIRED) };
        if !ct_eq(&p.token, &t) || p.at.elapsed() > self.ttl() {
            return Err(err::EXPIRED);
        }
        let mut seen_from: Vec<&str> = vec![];
        let mut seen_to: Vec<&str> = vec![];
        for it in items {
            let known = p.secrets.iter().any(|s| s.key == it.from);
            if !known || !compatible(&it.from, &it.to) || seen_from.contains(&it.from.as_str()) || seen_to.contains(&it.to.as_str()) {
                return Err(err::PLAN);
            }
            seen_from.push(&it.from);
            seen_to.push(&it.to);
        }
        let mut report = ApplyReport::default();
        for it in items {
            let Some(s) = p.secrets.iter().find(|s| s.key == it.from) else { continue };
            if !key_matches(keys, s) {
                report.mismatched.push(it.to.clone());
                continue;
            }
            if !it.overwrite && store.exists(&it.to) {
                report.kept.push(it.to.clone());
                continue;
            }
            match store.set(&it.to, &s.value) {
                Ok(()) => report.written.push(it.to.clone()),
                Err(_) => report.failed.push(it.to.clone()),
            }
        }
        Ok(report)
    }
}

static IMPORTER: std::sync::LazyLock<Importer> = std::sync::LazyLock::new(Importer::default);

fn ssh_dir() -> SshDir {
    SshDir(crate::vault::ssh_dir().ok())
}

/// Writes next to the target and renames, so a failed write never leaves half a backup under the chosen name.
fn write_file(path: &Path, text: &str) -> Result<(), &'static str> {
    let tmp = path.with_extension(format!("{FILE_EXTENSION}.tmp"));
    std::fs::write(&tmp, text.as_bytes()).map_err(|_| err::WRITE)?;
    std::fs::rename(&tmp, path).map_err(|_| {
        let _ = std::fs::remove_file(&tmp);
        err::WRITE
    })
}

// ---------- commands ----------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exported {
    pub path: String,
    /// Names only: what went into the file, so the UI can say how many secrets it carries.
    pub secrets: Vec<String>,
}

/// Encrypts the plain backup the UI built plus the vault secrets that belong to it, and writes the file where the user
/// chooses in a native save dialog. The encrypted text never goes back to the page. `None` = the dialog was cancelled.
#[tauri::command]
pub async fn backup_encrypt(
    app: tauri::AppHandle,
    json: String,
    passphrase: String,
    file_name: String,
    host_secrets: Vec<String>,
) -> Result<Option<Exported>, String> {
    use tauri_plugin_dialog::DialogExt;
    let pass = Zeroizing::new(passphrase);
    // Fail fast, before asking where to save.
    if !passphrase_ok(&pass) {
        return Err(err::PASSPHRASE_WEAK.into());
    }
    check_backup_json(&json).map_err(str::to_string)?;
    let name = if file_name.ends_with(&format!(".{FILE_EXTENSION}")) && crate::vault::valid_key_name(&file_name).is_ok() {
        file_name
    } else {
        format!("orchestra-backup.{FILE_EXTENSION}")
    };
    tauri::async_runtime::spawn_blocking(move || {
        let Some(target) = app
            .dialog()
            .file()
            .set_file_name(&name)
            .add_filter("Orchestra encrypted backup", &[FILE_EXTENSION]) // i18n-ignore: file type name
            .blocking_save_file()
            .and_then(|p| p.into_path().ok())
        else {
            return Ok(None);
        };
        let sealed = export_with(&Vault, &ssh_dir(), &json, &host_secrets, &pass, DEFAULT_KDF).map_err(str::to_string)?;
        write_file(&target, &sealed.armored).map_err(str::to_string)?;
        Ok(Some(Exported { path: target.to_string_lossy().into_owned(), secrets: sealed.secrets }))
    })
    .await
    .map_err(|_| err::INTERNAL.to_string())?
}

/// Decrypts a file: returns the non-secret backup JSON and the NAMES of the secrets; the values stay in this process.
#[tauri::command]
pub async fn backup_decrypt(armored: String, passphrase: String) -> Result<Decrypted, String> {
    let pass = Zeroizing::new(passphrase);
    let out = tauri::async_runtime::spawn_blocking(move || IMPORTER.decrypt(&ssh_dir(), &armored, &pass).map_err(str::to_string))
        .await
        .map_err(|_| err::INTERNAL.to_string())??;
    let token = out.token.clone();
    std::thread::spawn(move || {
        std::thread::sleep(PENDING_TTL);
        IMPORTER.expire(&token);
    });
    Ok(out)
}

/// Writes the picked secrets of the last decrypted file to the vault (see `Importer::apply`).
#[tauri::command]
pub async fn backup_apply_secrets(token: String, items: Vec<ApplyItem>) -> Result<ApplyReport, String> {
    tauri::async_runtime::spawn_blocking(move || IMPORTER.apply(&Vault, &ssh_dir(), &token, &items).map_err(str::to_string))
        .await
        .map_err(|_| err::INTERNAL.to_string())?
}

/// Drops the decrypted secrets without writing anything ("Discard", or the import was not applied).
#[tauri::command]
pub fn backup_discard_secrets() {
    IMPORTER.discard();
}

#[cfg(test)]
#[path = "encbackup_tests.rs"]
mod tests;
