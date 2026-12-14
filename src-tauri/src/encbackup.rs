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
//!   `key:<name>:passphrase`, the addon keys in `ADDON_KEYS` and, only when the export asks for them (an opt-in, off by
//!   default), the Claude account tokens `claude-token:<id>` of the backup's accounts. Never `tmp:`, `test:` or anything else,
//!   and never another app's credentials (the vault only reads Orchestra's own service). A token is checked like
//!   `secret_set` checks it (`validate_token`) when it is exported, decrypted and written.
//! - Agent logins (Claude `.credentials.json`, local OAuth sign-ins) are not vault entries and are never read here.
//! - Format 3 also carries the known_hosts keys of the backup's hosts (public data). They are only appended, on import, for a
//!   host the page names, whose name and port this PC's ssh resolves to the same place, and that has no key here yet.
//!
//! File format, version 3 (integers little-endian; same layout as version 2, which is still read, as is version 1). The whole
//! header, public part included, is the AEAD associated data, so changing any byte of it (parameters, salt, nonce, version,
//! ids, the public part) makes decryption fail:
//!
//! ```text
//! offset size field
//!      0    6 magic "ORCHBK"
//!      6    1 format version (3; 2 has the same layout; version 1 files have no public part and are still read)
//!      7    1 KDF id (1 = Argon2id, version 0x13)
//!      8    4 Argon2 memory cost, KiB
//!     12    4 Argon2 time cost (passes)
//!     16    4 Argon2 parallelism (lanes)
//!     20   16 salt (random)
//!     36    1 AEAD id (1 = XChaCha20-Poly1305)
//!     37   24 nonce (random)
//!     61    2 length N of the public part (versions 2 and 3; 1..=512)
//!     63    N public part: UTF-8 JSON {"exportedAt":"2026-12-09T10:00:00Z","device":"PC-NAME"} ("device" optional)
//!  63+N     - ciphertext || 16-byte Poly1305 tag (version 1: from offset 61)
//! ```
//!
//! The header version and the payload version go together: header 1 and 2 hold payload 1 (no tokens, no known hosts; the
//! backup inside is a plain one), header 3 holds payload 2 (the backup inside is the full one: remote panes, conversations,
//! closed tabs and trust settings, which the page only applies through its own opt-ins). Any other pair is refused.
//!
//! The public part is readable without the passphrase (`peek`), so the import screen can say when and where the file was made
//! before asking for it. It never holds anything secret: the export time and, unless turned off in Settings, the PC's name.
//!
//! The bytes are stored base64-armoured (64 characters per line) between `BEGIN`/`END` lines, so the file is plain ASCII.
//! The plaintext is JSON: `{"v":2,"backup":<backup object>,"secrets":[{"key":"host:h1:password","value":"…"},
//! {"key":"key:id_ed25519:passphrase","value":"…","fp":"SHA256:…"}],"knownHosts":[{"hostId":"h1","host":"srv","port":22,
//! "keys":["ssh-ed25519 AAAA…"]}]}`. A key passphrase carries the fingerprint of its public key and is only restored onto a
//! key with the same fingerprint.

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
/// The version this code writes. Versions 1 (no public part) and 2 (payload 1) are still read.
pub const FORMAT_VERSION: u8 = 3;
const FORMAT_V1: u8 = 1;
const FORMAT_V2: u8 = 2;
/// Payload of header versions 1 and 2, and of version 3.
const PAYLOAD_V1: u32 = 1;
const PAYLOAD_V2: u32 = 2;
const KDF_ARGON2ID: u8 = 1;
const AEAD_XCHACHA20POLY1305: u8 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
/// The fixed part of the header (all of it in version 1).
pub const HEADER_LEN: usize = 6 + 1 + 1 + 4 + 4 + 4 + SALT_LEN + 1 + NONCE_LEN;
const SALT_AT: usize = 20;
const NONCE_AT: usize = 37;
/// Version 2: a u16 length and the public part follow the fixed header.
const INFO_LEN_AT: usize = HEADER_LEN;
const MAX_INFO_LEN: usize = 512;
/// The PC name in the public part: at most this many characters.
pub const MAX_DEVICE_CHARS: usize = 64;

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
/// Claude accounts of a backup (`BACKUP_LIMITS.accounts` plus the SSH-only ones): one token each at most.
const MAX_TOKENS: usize = 200;
const MAX_SECRETS: usize = 2 * MAX_HOSTS + MAX_KEYS + MAX_TOKENS + 16;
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
    /// The export would make a file bigger than an import accepts: nothing is written (D8).
    pub const EXPORT_TOO_BIG: &str = "encbackup:export-too-big";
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

// ---------- public part (version 2): when and where the file was made, readable without the passphrase ----------

/// What anyone holding the file can read. Nothing secret: the export time (UTC) and, opt-out, the PC's name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PublicInfo {
    /// `YYYY-MM-DDTHH:MM:SSZ`.
    pub exported_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

/// A PC name as Windows allows it (letters, digits, `-`, `_`, `.`): nothing that could display as something else (bidi
/// controls, invisible or look-alike characters), since the import screen shows it before anything is authenticated.
fn device_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')
}

fn good_device(d: &str) -> bool {
    (1..=MAX_DEVICE_CHARS).contains(&d.len()) && d.chars().all(device_char)
}

fn good_timestamp(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 20
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            19 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
}

impl PublicInfo {
    /// The public part of a file exported now. `device`: the PC's name, already cleaned (`device_name`), or none.
    pub fn now(device: Option<String>) -> Self {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let (y, mo, d, h, mi, s) = crate::clipimg::civil(secs);
        PublicInfo { exported_at: format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z"), device: device.filter(|d| good_device(d)) }
    }

    fn valid(&self) -> bool {
        good_timestamp(&self.exported_at) && self.device.as_deref().is_none_or(good_device)
    }
}

/// This PC's name (`COMPUTERNAME`), cleaned for the public part: only `device_char`s, at most `MAX_DEVICE_CHARS`. None when
/// nothing is left.
pub fn device_name() -> Option<String> {
    clean_device(&std::env::var("COMPUTERNAME").ok()?)
}

fn clean_device(raw: &str) -> Option<String> {
    let s: String = raw.chars().filter(|c| device_char(*c)).take(MAX_DEVICE_CHARS).collect();
    (!s.is_empty()).then_some(s)
}

fn header(version: u8, kdf: KdfParams, salt: &[u8; SALT_LEN], nonce: &[u8; NONCE_LEN], info: &[u8]) -> Vec<u8> {
    let mut h = Vec::with_capacity(HEADER_LEN + 2 + info.len());
    h.extend_from_slice(MAGIC);
    h.push(version);
    h.push(KDF_ARGON2ID);
    h.extend_from_slice(&kdf.m_kib.to_le_bytes());
    h.extend_from_slice(&kdf.t.to_le_bytes());
    h.extend_from_slice(&kdf.p.to_le_bytes());
    h.extend_from_slice(salt);
    h.push(AEAD_XCHACHA20POLY1305);
    h.extend_from_slice(nonce);
    debug_assert_eq!(h.len(), HEADER_LEN);
    h.extend_from_slice(&(info.len() as u16).to_le_bytes());
    h.extend_from_slice(info);
    h
}

/// Encrypts `plaintext` with a key derived from `pass`, with `info` as the public part. Fresh random salt and nonce every time.
pub fn seal(plaintext: &[u8], pass: &str, kdf: KdfParams, info: &PublicInfo) -> Result<Vec<u8>, &'static str> {
    seal_as(FORMAT_VERSION, plaintext, pass, kdf, info)
}

/// `seal` with another header version of the same layout (2 or 3): the tests make version 2 files with it.
fn seal_as(version: u8, plaintext: &[u8], pass: &str, kdf: KdfParams, info: &PublicInfo) -> Result<Vec<u8>, &'static str> {
    if !passphrase_ok(pass) {
        return Err(err::PASSPHRASE_WEAK);
    }
    if !kdf.in_bounds() {
        return Err(err::PARAMS);
    }
    if !info.valid() {
        return Err(err::INTERNAL);
    }
    let info = serde_json::to_vec(info).map_err(|_| err::INTERNAL)?;
    if info.len() > MAX_INFO_LEN {
        return Err(err::INTERNAL);
    }
    let salt = random::<SALT_LEN>()?;
    let nonce = random::<NONCE_LEN>()?;
    let key = derive_key(pass, &salt, kdf)?;
    let head = header(version, kdf, &salt, &nonce, &info);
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

/// What the header says, read without the passphrase.
#[derive(Debug)]
struct Header {
    version: u8,
    kdf: KdfParams,
    /// Version 2 only.
    info: Option<PublicInfo>,
    /// Where the ciphertext starts: everything before it is the associated data.
    body_at: usize,
}

/// Reads the header without deriving anything: other files, newer formats, absurd parameters and a malformed public part are
/// refused first, each with its own message (that information is public). Only the AEAD failure is one generic message.
fn parse_header(file: &[u8]) -> Result<Header, &'static str> {
    if file.len() > MAX_FILE_BYTES {
        return Err(err::TOO_BIG);
    }
    if file.len() < MAGIC.len() || &file[..MAGIC.len()] != MAGIC {
        return Err(err::NOT_ENCRYPTED);
    }
    if file.len() < HEADER_LEN + TAG_LEN {
        return Err(err::FORMAT);
    }
    let version = file[6];
    match version {
        FORMAT_V1 | FORMAT_V2 | FORMAT_VERSION => {}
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
    if version == FORMAT_V1 {
        return Ok(Header { version, kdf, info: None, body_at: HEADER_LEN });
    }
    let n = u16::from_le_bytes([file[INFO_LEN_AT], file[INFO_LEN_AT + 1]]) as usize;
    let body_at = INFO_LEN_AT + 2 + n;
    if n == 0 || n > MAX_INFO_LEN || file.len() < body_at + TAG_LEN {
        return Err(err::FORMAT);
    }
    // Exactly what `seal` writes, or the file is refused: no unknown field, no other date shape, no odd name.
    let info: PublicInfo = serde_json::from_slice(&file[INFO_LEN_AT + 2..body_at]).map_err(|_| err::FORMAT)?;
    if !info.valid() {
        return Err(err::FORMAT);
    }
    Ok(Header { version, kdf, info: Some(info), body_at })
}

/// What the import screen shows before asking for the passphrase.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Peek {
    pub version: u8,
    /// None for a version 1 file (it has no public part).
    pub exported_at: Option<String>,
    pub device: Option<String>,
}

/// Reads the public part of an armoured file. No passphrase, no key derivation.
pub fn peek(armored: &str) -> Result<Peek, &'static str> {
    let file = dearmor(armored)?;
    let h = parse_header(&file)?;
    let (exported_at, device) = h.info.map(|i| (Some(i.exported_at), i.device)).unwrap_or((None, None));
    Ok(Peek { version: h.version, exported_at, device })
}

/// Decrypts a file made by `seal`. A wrong passphrase and a modified byte give the same error (AEAD cannot tell them apart).
pub fn open(file: &[u8], pass: &str) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let h = parse_header(file)?;
    if pass.is_empty() || pass.chars().count() > MAX_PASSPHRASE_CHARS {
        return Err(err::DECRYPT);
    }
    let key = derive_key(pass, &file[SALT_AT..SALT_AT + SALT_LEN], h.kdf)?;
    open_with_key(file, h.body_at, &key)
}

/// `body_at`: where the ciphertext starts (from `parse_header`); everything before it is the associated data.
fn open_with_key(file: &[u8], body_at: usize, key: &[u8; 32]) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    if body_at < HEADER_LEN || file.len() < body_at + TAG_LEN {
        return Err(err::FORMAT);
    }
    let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(|_| err::INTERNAL)?;
    cipher
        .decrypt(
            XNonce::from_slice(&file[NONCE_AT..NONCE_AT + NONCE_LEN]),
            Payload { msg: &file[body_at..], aad: &file[..body_at] },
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
    /// `claude-token:<id>`: a Claude account's `claude setup-token` token (only exported with its opt-in).
    Token { id: String },
}

/// Same rule as `goodId` in backup.ts (host ids end up in a vault entry name).
fn good_host_id(id: &str) -> bool {
    let first_ok = id.chars().next().is_some_and(|f| f.is_ascii_alphanumeric());
    first_ok && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
}

/// The allowlist. Anything that is not one of these shapes is never exported, read or written by the encrypted backup.
pub fn classify(key: &str) -> Option<SecretClass> {
    // Credential Manager compares names case-insensitively: any spelling of the prefix is a token entry, and only the exact
    // one with a simple id is accepted (so `CLAUDE-TOKEN:x` can never pass as something else).
    if crate::remote_launch::names_token_entry(key) {
        return crate::remote_launch::account_of(key).map(|id| SecretClass::Token { id: id.to_string() });
    }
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
        // A token may land on another account id (a merge re-ids accounts), never in anything else (the askpass would hand a
        // token copied into `host:<id>:password` to a server).
        (Some(SecretClass::Token { .. }), Some(SecretClass::Token { .. })) => true,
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
    /// An entry Credential Manager can't answer for counts as there: an item the plan says to keep is then kept, never
    /// overwritten on a guess.
    fn exists(&self, key: &str) -> bool {
        crate::vault::presence(key) != crate::vault::Presence::Missing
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

/// known_hosts, behind a trait so the tests use a fake (never the real `~/.ssh/known_hosts`).
pub trait KnownHosts {
    /// Where this PC's ssh looks a host's key up (`hostkey::key_place`): real name and port; None when it can't tell or the key
    /// would not be where Orchestra reads and writes (a `HostKeyAlias`, another known_hosts file).
    fn place(&self, host: &str, port: Option<u16>, user: Option<&str>, jump: Option<&str>) -> Option<(String, u16)>;
    /// The keys (`algo base64`) known for that place.
    fn keys(&self, host: &str, port: u16) -> Vec<String>;
    /// Appends keys for that place (never rewrites anything).
    fn append(&self, host: &str, port: u16, lines: &[String]) -> Result<(), String>;
}

/// The real `~/.ssh/known_hosts` through `hostkey.rs` (`ssh -G`, `ssh-keygen -F`, append-only `trust`).
pub struct SshKnownHosts;

impl KnownHosts for SshKnownHosts {
    fn place(&self, host: &str, port: Option<u16>, user: Option<&str>, jump: Option<&str>) -> Option<(String, u16)> {
        crate::hostkey::key_place(host, port, user, jump)
    }
    fn keys(&self, host: &str, port: u16) -> Vec<String> {
        crate::hostkey::known_keys(host, port, None)
    }
    fn append(&self, host: &str, port: u16, lines: &[String]) -> Result<(), String> {
        crate::hostkey::trust(host, port, lines, None)
    }
}

/// The known_hosts keys of one of the backup's hosts. `host_id` is the host's id in the backup JSON; `host` and `port` are
/// where the exporting PC's ssh looked them up.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnownHostEntry {
    pub host_id: String,
    pub host: String,
    pub port: u16,
    pub keys: Vec<String>,
}

impl KnownHostEntry {
    fn valid(&self) -> bool {
        good_host_id(&self.host_id)
            && crate::hostkey::normalize_host(&self.host).is_ok_and(|h| h == self.host)
            && self.port != 0
            && (1..=crate::hostkey::MAX_KEYS_PER_HOST).contains(&self.keys.len())
            && self.keys.iter().all(|k| crate::hostkey::line_fingerprint(k).is_some())
    }
}

/// The known_hosts keys of the backup's hosts (export): every host of the backup JSON, looked up where this PC's ssh would.
fn collect_known_hosts(backup: &serde_json::Value, kh: &dyn KnownHosts) -> Vec<KnownHostEntry> {
    let mut out: Vec<KnownHostEntry> = vec![];
    let Some(hosts) = backup.get("hosts").and_then(|h| h.as_array()) else { return out };
    for h in hosts.iter().take(MAX_HOSTS) {
        let s = |k: &str| h.get(k).and_then(|v| v.as_str()).filter(|v| !v.trim().is_empty());
        let (Some(id), Some(name)) = (s("id"), s("host")) else { continue };
        if !good_host_id(id) || out.iter().any(|e| e.host_id == id) {
            continue;
        }
        let port = h.get("port").and_then(|p| p.as_u64()).and_then(|p| u16::try_from(p).ok());
        let Some((host, port)) = kh.place(name, port, s("user"), s("proxyJump")) else { continue };
        let keys: Vec<String> = kh.keys(&host, port).into_iter().filter(|k| crate::hostkey::line_fingerprint(k).is_some()).collect();
        let e = KnownHostEntry { host_id: id.to_string(), host, port, keys };
        if e.valid() {
            out.push(e);
        }
    }
    out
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
    #[serde(rename = "knownHosts")]
    known_hosts: &'a [KnownHostEntry],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PayloadIn {
    v: u32,
    backup: Box<RawValue>,
    #[serde(default)]
    secrets: Vec<SecretEntry>,
    #[serde(default, rename = "knownHosts")]
    known_hosts: Vec<KnownHostEntry>,
}

/// Names of the vault entries to look for when exporting. Derived only from the backup's own host ids, the key files in
/// `~/.ssh` and the fixed addon names, then filtered by the allowlist. A host entry also has to be in `in_use`: the entries
/// the frontend says the host uses now (its "has a saved password / passphrase" flag). An entry left behind under a host id
/// (saved for an address the host no longer has) never travels: on import it would be paired with the host's new address.
/// `tokens`: the `claude-token:` entries the page asks for (only with the export opt-in); one only counts for an account of the
/// backup (folder or SSH-only).
fn candidates(backup: &serde_json::Value, key_names: &[String], in_use: &[String], tokens: &[String]) -> Vec<String> {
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
    let ids: Vec<&str> = ["accounts", "sshOnlyAccounts"]
        .iter()
        .filter_map(|l| backup.get(*l).and_then(|a| a.as_array()))
        .flat_map(|a| a.iter().filter_map(|x| x.get("id").and_then(|v| v.as_str())))
        .collect();
    for k in tokens.iter().take(MAX_TOKENS) {
        if let Some(SecretClass::Token { id }) = classify(k) {
            if ids.contains(&id.as_str()) {
                push(k.clone());
            }
        }
    }
    out
}

/// The two caps `parse_header` and the armour reader apply on import, checked on export.
fn fits_import(sealed_len: usize, armored_len: usize) -> Result<(), &'static str> {
    if sealed_len > MAX_FILE_BYTES || armored_len > MAX_ARMORED_BYTES {
        return Err(err::EXPORT_TOO_BIG);
    }
    Ok(())
}

/// Checks that the frontend handed us a plain Orchestra backup (it becomes the non-secret half of the file).
pub(crate) fn check_backup_json(json: &str) -> Result<serde_json::Value, &'static str> {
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
#[allow(clippy::too_many_arguments)]
pub fn export_with(
    store: &dyn SecretStore,
    keys: &dyn KeyDir,
    kh: &dyn KnownHosts,
    backup_json: &str,
    in_use: &[String],
    tokens: &[String],
    pass: &str,
    kdf: KdfParams,
    info: &PublicInfo,
) -> Result<Sealed, &'static str> {
    if !passphrase_ok(pass) {
        return Err(err::PASSPHRASE_WEAK);
    }
    let backup = check_backup_json(backup_json)?;
    let raw = RawValue::from_string(backup_json.to_string()).map_err(|_| err::BACKUP_JSON)?;
    let mut secrets: Vec<SecretEntry> = vec![];
    let mut room = 0usize;
    for key in candidates(&backup, &keys.names(), in_use, tokens) {
        let fp = match classify(&key) {
            Some(SecretClass::KeyPassphrase { name }) => match keys.fingerprint(&name) {
                Some(f) => Some(f),
                None => continue, // no readable public key: nothing to bind the passphrase to
            },
            _ => None,
        };
        if let Some(value) = store.get(&key) {
            let token_ok = !matches!(classify(&key), Some(SecretClass::Token { .. }))
                || crate::remote_launch::validate_token(&value).is_ok();
            if token_ok && !value.is_empty() && value.chars().count() <= MAX_SECRET_CHARS {
                room += key.len() + value.len() * 6 + 96; // worst case JSON escaping (\uXXXX)
                secrets.push(SecretEntry { key, value, fp });
            }
        }
    }
    let names = secrets.iter().map(|s| s.key.clone()).collect();
    let known = collect_known_hosts(&backup, kh);
    let known_room: usize = known.iter().map(|e| 64 + e.host.len() + e.keys.iter().map(|k| k.len() + 4).sum::<usize>()).sum();
    // Sized up front so serialization never reallocates (a reallocation would leave unwiped copies of the secrets).
    let mut plain = Zeroizing::new(Vec::with_capacity(backup_json.len() + room + known_room + 64));
    serde_json::to_writer(&mut *plain, &PayloadOut { v: PAYLOAD_V2, backup: &raw, secrets: &secrets, known_hosts: &known })
        .map_err(|_| err::INTERNAL)?;
    let sealed = seal(&plain, pass, kdf, info)?;
    let armored = armor(&sealed);
    // An export is never written if this same build would refuse to read it back (UI-07): the JSON passed the backup cap, but
    // the secrets and known hosts are added on top of it.
    fits_import(sealed.len(), armored.len())?;
    Ok(Sealed { armored, secrets: names })
}

// ---------- import: decrypt, keep the secrets here, apply what the user picked ----------

struct Pending {
    token: [u8; 16],
    secrets: Vec<SecretEntry>,
    known_hosts: Vec<KnownHostEntry>,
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

/// One host's known_hosts keys in the decrypted file, as the import screen lists them: fingerprints, never applied from here.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KnownHostName {
    pub host_id: String,
    pub host: String,
    pub port: u16,
    pub fingerprints: Vec<String>,
}

/// What the frontend gets after decrypting: the non-secret backup (validated again by `parseBackup`), secret names and the
/// known hosts. `full`: a format 3 file, whose backup is the full one (the page parses its extra parts; older files' are plain).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Decrypted {
    pub token: String,
    pub backup: String,
    pub secrets: Vec<SecretName>,
    pub known_hosts: Vec<KnownHostName>,
    pub full: bool,
}

/// A known host to write: the file's entry `host_id` goes to the host here whose ssh fields are these (the page's plan).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyItem {
    pub host_id: String,
    pub host: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub proxy_jump: Option<String>,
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
    /// Known hosts (by the file's host id): appended; already known here (nothing added); not applied (ssh here resolves the
    /// host elsewhere, through an alias or another known_hosts file, or the file has no such entry); append failed.
    pub hosts_written: Vec<String>,
    pub hosts_kept: Vec<String>,
    pub hosts_skipped: Vec<String>,
    pub hosts_failed: Vec<String>,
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
        let version = parse_header(&file)?.version;
        let plain = open(&file, pass)?;
        let payload: PayloadIn = serde_json::from_slice(&plain).map_err(|_| err::CONTENT)?;
        // Header and payload versions go together: an older file never yields tokens, known hosts or a full backup.
        let full = version == FORMAT_VERSION;
        let pair_ok = if full { payload.v == PAYLOAD_V2 } else { payload.v == PAYLOAD_V1 && payload.known_hosts.is_empty() };
        if !pair_ok || payload.secrets.len() > MAX_SECRETS || payload.known_hosts.len() > MAX_HOSTS {
            return Err(err::CONTENT);
        }
        let mut ids: Vec<&str> = vec![];
        for e in &payload.known_hosts {
            if !e.valid() || ids.contains(&e.host_id.as_str()) {
                return Err(err::CONTENT);
            }
            ids.push(&e.host_id);
        }
        // Our exporter never writes an entry outside the allowlist, a repeated one, an empty or oversized value, or a key
        // passphrase without its fingerprint: a file that has one was not made by Orchestra and is refused whole.
        for (i, s) in payload.secrets.iter().enumerate() {
            let class = classify(&s.key);
            let token = matches!(class, Some(SecretClass::Token { .. }));
            let ok = class.is_some()
                && !s.value.is_empty()
                && s.value.chars().count() <= MAX_SECRET_CHARS
                && !payload.secrets[..i].iter().any(|x| x.key.eq_ignore_ascii_case(&s.key))
                && (matches!(class, Some(SecretClass::KeyPassphrase { .. })) == s.fp.is_some())
                && (!token || (full && crate::remote_launch::validate_token(&s.value).is_ok()));
            if !ok {
                return Err(err::CONTENT);
            }
        }
        let token = random::<16>()?;
        let names = payload.secrets.iter().map(|s| SecretName { key: s.key.clone(), applicable: key_matches(keys, s) }).collect();
        let known_hosts = payload
            .known_hosts
            .iter()
            .map(|e| KnownHostName {
                host_id: e.host_id.clone(),
                host: e.host.clone(),
                port: e.port,
                fingerprints: e.keys.iter().filter_map(|k| crate::hostkey::line_fingerprint(k)).collect(),
            })
            .collect();
        let backup = payload.backup.get().to_string();
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Pending { token, secrets: payload.secrets, known_hosts: payload.known_hosts, at: Instant::now() });
        Ok(Decrypted { token: hex(&token), backup, secrets: names, known_hosts, full })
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
    /// `hosts`: known hosts to append (see `HostKeyItem`): each only if the file has that host id, this PC's ssh resolves the
    /// target to the same name and port the file recorded (no alias, no other known_hosts file), and there is no key for it here
    /// yet (a second key next to an existing one would widen what ssh accepts).
    pub fn apply(
        &self,
        store: &dyn SecretStore,
        keys: &dyn KeyDir,
        kh: &dyn KnownHosts,
        token: &str,
        items: &[ApplyItem],
        hosts: &[HostKeyItem],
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
            // Targets compared as Credential Manager compares names (case-insensitively): two spellings are one entry.
            let repeated = seen_from.contains(&it.from.as_str()) || seen_to.iter().any(|t| t.eq_ignore_ascii_case(&it.to));
            if !known || !compatible(&it.from, &it.to) || repeated {
                return Err(err::PLAN);
            }
            seen_from.push(&it.from);
            seen_to.push(&it.to);
        }
        let mut seen_hosts: Vec<&str> = vec![];
        for h in hosts {
            if !p.known_hosts.iter().any(|e| e.host_id == h.host_id) || seen_hosts.contains(&h.host_id.as_str()) || hosts.len() > MAX_HOSTS {
                return Err(err::PLAN);
            }
            seen_hosts.push(&h.host_id);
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
            // A token is typed into a remote shell later: the same check as `secret_set`, right before the write.
            if matches!(classify(&it.to), Some(SecretClass::Token { .. })) && crate::remote_launch::validate_token(&s.value).is_err() {
                report.failed.push(it.to.clone());
                continue;
            }
            match store.set(&it.to, &s.value) {
                Ok(()) => report.written.push(it.to.clone()),
                Err(_) => report.failed.push(it.to.clone()),
            }
        }
        for h in hosts {
            let Some(e) = p.known_hosts.iter().find(|e| e.host_id == h.host_id) else { continue };
            let place = kh.place(&h.host, h.port, h.user.as_deref(), h.proxy_jump.as_deref());
            if place.as_ref() != Some(&(e.host.clone(), e.port)) {
                report.hosts_skipped.push(h.host_id.clone());
                continue;
            }
            if !kh.keys(&e.host, e.port).is_empty() {
                report.hosts_kept.push(h.host_id.clone());
                continue;
            }
            match kh.append(&e.host, e.port, &e.keys) {
                Ok(()) => report.hosts_written.push(h.host_id.clone()),
                Err(_) => report.hosts_failed.push(h.host_id.clone()),
            }
        }
        Ok(report)
    }
}

static IMPORTER: std::sync::LazyLock<Importer> = std::sync::LazyLock::new(Importer::default);

fn ssh_dir() -> SshDir {
    SshDir(crate::vault::ssh_dir().ok())
}

/// Writes to a new temporary file next to the target and renames it over, so a failed write never leaves half a backup under
/// the chosen name (`backup_file::write_atomic`).
fn write_file(path: &Path, text: &str) -> Result<(), &'static str> {
    crate::backup_file::write_atomic(path, text).map_err(|_| err::WRITE)
}

// ---------- commands ----------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exported {
    pub path: String,
    /// Names only: what went into the file, so the UI can say how many secrets it carries.
    pub secrets: Vec<String>,
}

/// Encrypts the plain backup the UI built plus the vault secrets that belong to it, and writes the file: with `fixed`, to the
/// encrypted backup's fixed file picked earlier in Settings → Data (remembered and validated again by `backup_file.rs`, the
/// file it replaces kept as `.previous`); otherwise where the user chooses in a native save dialog. The page never sends a
/// path. The encrypted text never goes back to the page. `None` = the dialog was cancelled.
/// `include_device`: put this PC's name in the public part (Settings → Data, on by default).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn backup_encrypt(
    app: tauri::AppHandle,
    json: String,
    passphrase: String,
    file_name: String,
    host_secrets: Vec<String>,
    fixed: bool,
    include_device: bool,
    include_tokens: bool,
    tokens: Vec<String>,
) -> Result<Option<Exported>, String> {
    use crate::backup_file::{target_for, Kind};
    use tauri_plugin_dialog::DialogExt;
    let pass = Zeroizing::new(passphrase);
    // Fail fast, before asking where to save.
    if !passphrase_ok(&pass) {
        return Err(err::PASSPHRASE_WEAK.into());
    }
    check_backup_json(&json).map_err(str::to_string)?;
    let fixed = if fixed {
        Some(target_for(&crate::store::base_dir(&app)?, Kind::Encrypted).map_err(str::to_string)?)
    } else {
        None
    };
    let keep_previous = fixed.is_some();
    // The opt-in decides here, not only in the page: without it no token entry is even looked up.
    let tokens = if include_tokens { tokens } else { vec![] };
    let name = if file_name.ends_with(&format!(".{FILE_EXTENSION}")) && crate::vault::valid_key_name(&file_name).is_ok() {
        file_name
    } else {
        format!("orchestra-backup.{FILE_EXTENSION}")
    };
    tauri::async_runtime::spawn_blocking(move || {
        let target = match fixed {
            Some(t) => t,
            None => {
                let Some(t) = app
                    .dialog()
                    .file()
                    .set_file_name(&name)
                    .add_filter("Orchestra encrypted backup", &[FILE_EXTENSION]) // i18n-ignore: file type name
                    .blocking_save_file()
                    .and_then(|p| p.into_path().ok())
                else {
                    return Ok(None);
                };
                t
            }
        };
        let info = PublicInfo::now(if include_device { device_name() } else { None });
        let sealed =
            export_with(&Vault, &ssh_dir(), &SshKnownHosts, &json, &host_secrets, &tokens, &pass, DEFAULT_KDF, &info)
                .map_err(str::to_string)?;
        if keep_previous {
            crate::backup_file::write_keeping_previous(&target, &sealed.armored).map_err(|_| err::WRITE.to_string())?;
        } else {
            write_file(&target, &sealed.armored).map_err(str::to_string)?;
        }
        Ok(Some(Exported { path: target.to_string_lossy().into_owned(), secrets: sealed.secrets }))
    })
    .await
    .map_err(|_| err::INTERNAL.to_string())?
}

/// The public part of an encrypted file (export time, PC name), read before the passphrase is asked. Nothing is derived.
#[tauri::command]
pub fn backup_peek(armored: String) -> Result<Peek, String> {
    peek(&armored).map_err(str::to_string)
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
pub async fn backup_apply_secrets(token: String, items: Vec<ApplyItem>, hosts: Vec<HostKeyItem>) -> Result<ApplyReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        IMPORTER.apply(&Vault, &ssh_dir(), &SshKnownHosts, &token, &items, &hosts).map_err(str::to_string)
    })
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
