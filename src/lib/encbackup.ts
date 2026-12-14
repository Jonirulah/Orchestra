// Encrypted full backup: the pure half (no Svelte or Tauri), tested with `node --test`.
//
// The file is made and opened in Rust (src-tauri/src/encbackup.rs): the passphrase goes there once, the secret VALUES never
// come back to this side. What lives here: the passphrase rule and generator shown on export, recognising an encrypted file,
// naming and counting the secrets it carries, and planning which secret goes to which vault entry after a merge or replace
// (Rust checks the plan again). The non-secret half of the file is the plain backup and goes through `parseBackup` as usual.
import { sameDestination } from './hostgrants.ts';
import type { BackupPicks, BackupState, ImportOrigin } from './backup.ts';
import type { Host } from './model.ts';

export const ENC_EXTENSION = 'orchbak';
export const ENC_BEGIN = '-----BEGIN ORCHESTRA ENCRYPTED BACKUP-----';
/** Same cap as Rust (`MAX_ARMORED_BYTES`): checked before reading the file. */
export const MAX_ENC_BYTES = 8 * 1024 * 1024;
export const MIN_PASSPHRASE_CHARS = 12;
export const MIN_PASSPHRASE_DISTINCT = 6;
/** Same addon entries as Rust (`ADDON_KEYS`). */
export const ADDON_SECRET_KEYS: readonly string[] = ['addon.second-opinion.openrouter'];
/** Same prefix as Rust (`TOKEN_KEY_PREFIX`): an account's `claude setup-token` token. */
const TOKEN_PREFIX = 'claude-token:';

export function encBackupFileName(now: Date = new Date()): string {
  return `orchestra-backup-${now.toISOString().slice(0, 10)}.${ENC_EXTENSION}`;
}

/** Is this text an encrypted backup (so the import asks for the passphrase instead of parsing JSON)? */
export function isEncryptedBackup(text: string): boolean {
  return typeof text === 'string' && text.replace(/^﻿/, '').trimStart().startsWith(ENC_BEGIN);
}

// ---------- passphrase ----------

export type PassProblem = 'empty' | 'short' | 'variety' | 'sequence' | 'word' | 'mismatch';

const chars = (s: string): string[] => [...s.normalize('NFC')];

/** A run of 4+ characters going up or down by one (abcd, 4321) or the same character repeated: easy to guess. */
function hasSequence(p: string): boolean {
  const c = chars(p.toLowerCase()).map((x) => x.codePointAt(0) ?? 0);
  let up = 1, down = 1, same = 1;
  for (let i = 1; i < c.length; i++) {
    up = c[i] === c[i - 1] + 1 ? up + 1 : 1;
    down = c[i] === c[i - 1] - 1 ? down + 1 : 1;
    same = c[i] === c[i - 1] ? same + 1 : 1;
    if (up >= 4 || down >= 4 || same >= 4) return true;
  }
  return false;
}

/**
 * Why this passphrase is not good enough (null = fine). Rust enforces the floor again (12 characters, 6 different ones);
 * the rest are hints against the obvious guesses: sequences, the app's name, a host or user name from the backup.
 */
export function passphraseProblem(pass: string, confirm: string, avoid: readonly string[] = []): PassProblem | null {
  if (!pass) return 'empty';
  const c = chars(pass);
  if (c.length < MIN_PASSPHRASE_CHARS) return 'short';
  if (new Set(c).size < MIN_PASSPHRASE_DISTINCT) return 'variety';
  if (hasSequence(pass)) return 'sequence';
  const low = pass.toLowerCase();
  const words = ['orchestra', 'password', 'contraseña', 'passphrase', ...avoid.map((w) => w.toLowerCase())];
  if (words.some((w) => w.length >= 4 && low.includes(w))) return 'word';
  if (pass !== confirm) return 'mismatch';
  return null;
}

const B32 = 'abcdefghijkmnpqrstuvwxyz23456789'; // 32 symbols, without the easily confused l, o, 0, 1

/** 20 random characters from 32 symbols (100 bits) in groups of 4: `k7dp-q2mx-…`. `rand` fills a byte array (the CSPRNG). */
export function generatePassphrase(rand: (b: Uint8Array) => Uint8Array = (b) => crypto.getRandomValues(b)): string {
  const bytes = rand(new Uint8Array(20));
  const out: string[] = [];
  for (let i = 0; i < 20; i++) out.push(B32[bytes[i] & 31]);
  return [0, 4, 8, 12, 16].map((i) => out.slice(i, i + 4).join('')).join('-');
}

// ---------- secret names ----------

/** A secret in the decrypted file: its vault entry name, never its value. */
export interface SecretName { key: string; applicable: boolean }

export type SecretKind = 'hostPassword' | 'hostPassphrase' | 'keyPassphrase' | 'addon' | 'token';
export interface SecretClass { kind: SecretKind; id?: string; name?: string }

const HOST_ID = /^[A-Za-z0-9][A-Za-z0-9_.:-]{0,79}$/;
const KEY_NAME = /^(?!\.)[A-Za-z0-9._-]{1,64}$/;

/** Mirror of Rust's allowlist (`classify`): what each vault entry name is, or null for anything else. */
export function classifySecret(key: string): SecretClass | null {
  // Any spelling of the token prefix is a token entry (Credential Manager ignores case); only the exact one with a simple id counts.
  if (key.slice(0, TOKEN_PREFIX.length).toLowerCase() === TOKEN_PREFIX) {
    const id = key.startsWith(TOKEN_PREFIX) ? key.slice(TOKEN_PREFIX.length) : '';
    return /^[A-Za-z0-9_.-]{1,80}$/.test(id) ? { kind: 'token', id } : null;
  }
  if (ADDON_SECRET_KEYS.includes(key)) return { kind: 'addon', name: key };
  let m = /^host:(.+):(password|passphrase)$/.exec(key);
  if (m) return HOST_ID.test(m[1]) ? { kind: m[2] === 'password' ? 'hostPassword' : 'hostPassphrase', id: m[1] } : null;
  m = /^key:(.+):passphrase$/.exec(key);
  if (m && KEY_NAME.test(m[1]) && !m[1].endsWith('.pub')) return { kind: 'keyPassphrase', name: m[1] };
  return null;
}

export interface SecretCounts { total: number; hostPasswords: number; hostPassphrases: number; keyPassphrases: number; addons: number; tokens: number; keysElsewhere: number }

/** Is the plain-backup text small enough to read? Same cap for a pasted encrypted file as for a chosen one. */
export function encTextTooBig(text: string): boolean {
  return new TextEncoder().encode(text).length > MAX_ENC_BYTES;
}

export function secretCounts(list: readonly SecretName[]): SecretCounts {
  const n: SecretCounts = { total: 0, hostPasswords: 0, hostPassphrases: 0, keyPassphrases: 0, addons: 0, tokens: 0, keysElsewhere: 0 };
  for (const s of list) {
    const c = classifySecret(s.key);
    if (!c) continue;
    n.total++;
    if (c.kind === 'hostPassword') n.hostPasswords++;
    else if (c.kind === 'hostPassphrase') n.hostPassphrases++;
    else if (c.kind === 'addon') n.addons++;
    else if (c.kind === 'token') n.tokens++;
    else { n.keyPassphrases++; if (!s.applicable) n.keysElsewhere++; }
  }
  return n;
}

/** Host ids that appear exactly once in the file's raw JSON: a repeated id is ambiguous, so its secret is not restored. */
export function uniqueHostIds(backupJson: string): Set<string> {
  const seen = new Map<string, number>();
  try {
    const raw = JSON.parse(backupJson) as { hosts?: unknown };
    if (Array.isArray(raw.hosts)) {
      for (const h of raw.hosts) {
        const id = h && typeof h === 'object' ? (h as { id?: unknown }).id : undefined;
        if (typeof id === 'string') seen.set(id, (seen.get(id) ?? 0) + 1);
      }
    }
  } catch { /* not JSON: no host secret is restored */ }
  return new Set([...seen].filter(([, n]) => n === 1).map(([id]) => id));
}

// ---------- planning the import ----------

/** One vault write: the entry `from` of the file goes to `to` here. Same shape as Rust's `ApplyItem`. */
export interface SecretItem { from: string; to: string; overwrite: boolean }

export interface PlanInput {
  mode: 'merge' | 'replace';
  picks: BackupPicks;
  /** The "Saved secrets" checkbox (host secrets and key passphrases). */
  secrets: boolean;
  /** The separate, unticked-by-default checkbox for addon keys (an API key decides whose account an addon uses). */
  addons: boolean;
  /** The separate, unticked-by-default checkbox for Claude account tokens (a token decides whose account runs on servers). */
  tokens?: boolean;
  /** From mergeBackup / replaceFromBackup: the file's accounts mapped here, and the ones the import added. */
  origin?: Pick<ImportOrigin, 'accMap' | 'addedAccounts'>;
  /** The file's folder accounts after parseBackup (their folder decides "the same account" on Merge). */
  fileAccounts?: readonly { id: string; dir: string }[];
  before: BackupState;
  after: BackupState;
  /** From mergeBackup / replaceFromBackup. */
  hostMap: Record<string, string>;
  /** The file's hosts after parseBackup. */
  fileHosts: readonly Host[];
  uniqueIds: ReadonlySet<string>;
  names: readonly SecretName[];
}

const METHOD: Record<'hostPassword' | 'hostPassphrase', Host['authMethod']> = { hostPassword: 'password', hostPassphrase: 'key' };

/**
 * Which secrets to write, and where. A host secret only goes to a host that was applied with the same destination and
 * access method: Merge writes it to an added host, or to an existing duplicate that has no secret of that kind yet (never
 * overwriting); Replace writes it to the file's host (overwriting). Key passphrases (only for the same key here) and addon
 * keys go back to the same entry: Merge keeps what is already saved, Replace overwrites.
 */
export function planSecrets(p: PlanInput): SecretItem[] {
  if (!p.secrets && !p.addons && !p.tokens) return [];
  const out: SecretItem[] = [];
  const replace = p.mode === 'replace';
  for (const s of p.names) {
    const c = classifySecret(s.key);
    if (!c) continue;
    if (c.kind === 'token') {
      // Only onto the account the file's account became here, and only one this import ADDED (Replace: the file's accounts),
      // or, on Merge, the same account (same id and folder; an SSH-only one by id) without a token yet (never overwritten).
      // Never onto an account matched only as "the default one": a file's token would move your remote work to its account.
      if (!p.tokens || !p.picks.accounts || !c.id || !p.origin) continue;
      const to = p.origin.accMap[c.id];
      if (!to) continue;
      if (p.origin.addedAccounts.includes(to)) { out.push({ from: s.key, to: `${TOKEN_PREFIX}${to}`, overwrite: true }); continue; }
      if (replace) continue;
      const here = p.before.accounts.find((a) => a.id === to) ?? (p.before.sshOnlyAccounts ?? []).find((a) => a.id === to);
      const fileAcc = p.fileAccounts?.find((a) => a.id === c.id);
      const norm = (d: string) => d.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
      const sameFolder = !!here && 'dir' in here && !!fileAcc && c.id === to && norm(here.dir) === norm(fileAcc.dir);
      const sameSsh = !!here && !('dir' in here) && c.id === to;
      if ((sameFolder || sameSsh) && !here.hasToken) out.push({ from: s.key, to: `${TOKEN_PREFIX}${to}`, overwrite: false });
      continue;
    }
    if (c.kind === 'addon') {
      if (p.addons) out.push({ from: s.key, to: s.key, overwrite: replace });
      continue;
    }
    if (c.kind === 'keyPassphrase') {
      if (p.secrets && s.applicable) out.push({ from: s.key, to: s.key, overwrite: replace });
      continue;
    }
    if (!p.secrets || !p.picks.hosts || !c.id || !p.uniqueIds.has(c.id)) continue;
    const fh = p.fileHosts.find((h) => h.id === c.id);
    if (!fh || fh.authMethod !== METHOD[c.kind]) continue;
    const tid = p.hostMap[fh.id];
    const target = tid ? p.after.hosts.find((h) => h.id === tid) : undefined;
    if (!target || !sameDestination(target, fh)) continue;
    const to = `host:${target.id}:${c.kind === 'hostPassword' ? 'password' : 'passphrase'}`;
    if (replace) { out.push({ from: s.key, to, overwrite: true }); continue; }
    const existed = p.before.hosts.find((h) => h.id === target.id);
    if (!existed) { out.push({ from: s.key, to, overwrite: true }); continue; } // a new host: any old entry under that id is stale
    const has = c.kind === 'hostPassword' ? existed.hasPassword : existed.hasPassphrase;
    if (!has) out.push({ from: s.key, to, overwrite: false });
  }
  // Two file hosts merged onto the same host here would target one entry twice (Rust refuses such a plan): the first one wins.
  const seen = new Set<string>();
  return out.filter((i) => (seen.has(i.to) ? false : (seen.add(i.to), true)));
}

/** The state with the "has a saved secret" flags set for the host entries and account tokens that were actually written.
 *  Doesn't mutate. */
export function withSecretFlags(state: BackupState, written: readonly string[]): BackupState {
  const hosts = state.hosts.map((h) => {
    const pw = written.includes(`host:${h.id}:password`);
    const pp = written.includes(`host:${h.id}:passphrase`);
    return pw || pp ? { ...h, ...(pw ? { hasPassword: true } : {}), ...(pp ? { hasPassphrase: true } : {}) } : h;
  });
  const tok = new Set(writtenTokens(written));
  const accounts = state.accounts.map((a) => (tok.has(a.id) && providerOfClaude(a) ? { ...a, hasToken: true } : a));
  const sshOnlyAccounts = state.sshOnlyAccounts?.map((a) => (tok.has(a.id) ? { ...a, hasToken: true } : a));
  return { ...state, hosts, accounts, ...(sshOnlyAccounts ? { sshOnlyAccounts } : {}) };
}

/** Account ids whose token entry is in `written`. */
export function writtenTokens(written: readonly string[]): string[] {
  return written.flatMap((k) => { const c = classifySecret(k); return c?.kind === 'token' && c.id ? [c.id] : []; });
}

const providerOfClaude = (a: { provider?: string }): boolean => (a.provider ?? 'claude') === 'claude';

// ---------- errors ----------

export type EncErrorKey =
  | 'settings.data.enc.errWeak' | 'settings.data.enc.errNotEncrypted' | 'settings.data.enc.errTooBig'
  | 'settings.data.enc.errFormat' | 'settings.data.enc.errFuture' | 'settings.data.enc.errParams'
  | 'settings.data.enc.errDecrypt' | 'settings.data.enc.errContent' | 'settings.data.enc.errWrite'
  | 'settings.data.enc.errExpired' | 'settings.data.enc.errPlan' | 'settings.data.enc.errDesktopOnly'
  | 'settings.data.enc.errOther' | 'settings.data.enc.errExportTooBig'
  | 'settings.data.fixed.errPath' | 'settings.data.fixed.errFolder' | 'settings.data.fixed.errWrite' | 'settings.data.fixed.errNone'
  | 'settings.data.fixed.errContent';

const CODES: Record<string, EncErrorKey> = {
  'encbackup:passphrase-weak': 'settings.data.enc.errWeak',
  'encbackup:not-encrypted': 'settings.data.enc.errNotEncrypted',
  'encbackup:too-big': 'settings.data.enc.errTooBig',
  'encbackup:export-too-big': 'settings.data.enc.errExportTooBig',
  'encbackup:format': 'settings.data.enc.errFormat',
  'encbackup:future': 'settings.data.enc.errFuture',
  'encbackup:params': 'settings.data.enc.errParams',
  'encbackup:wrong-passphrase-or-damaged': 'settings.data.enc.errDecrypt',
  'encbackup:content': 'settings.data.enc.errContent',
  'encbackup:backup-json': 'settings.data.enc.errContent',
  'encbackup:write': 'settings.data.enc.errWrite',
  'encbackup:expired': 'settings.data.enc.errExpired',
  'encbackup:plan': 'settings.data.enc.errPlan',
  'encbackup:desktop-only': 'settings.data.enc.errDesktopOnly',
  // Fixed-file export (backup_file.rs).
  'backupfile:path': 'settings.data.fixed.errPath',
  'backupfile:folder': 'settings.data.fixed.errFolder',
  'backupfile:write': 'settings.data.fixed.errWrite',
  'backupfile:none': 'settings.data.fixed.errNone',
  'backupfile:content': 'settings.data.fixed.errContent',
};

/** Translation key for an error of the encrypted-backup commands. Unknown errors get a generic message: their text is not shown. */
export function encErrorKey(e: unknown): EncErrorKey {
  const code = typeof e === 'string' ? e : e instanceof Error ? e.message : '';
  return CODES[code] ?? 'settings.data.enc.errOther';
}

// ---------- readable header (format 2) ----------

/** What `backup_peek` reads from an encrypted file without the passphrase. Version 1 files have neither field. */
export interface EncPeek { version: number; exportedAt: string | null; device: string | null }

/** `2026-12-09T10:11:12Z` → `2026-12-09 10:11 UTC`; anything else → null (the header is untrusted until decrypted). */
export function shortUtc(iso: string | null | undefined): string | null {
  const m = typeof iso === 'string' ? /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2}):\d{2}Z$/.exec(iso) : null;
  return m ? `${m[1]} ${m[2]} UTC` : null;
}

/** A device name fit to show: the characters Rust allows (letters, digits, `-`, `_`, `.`), 1-64 of them; else null. */
export function shownDevice(d: string | null | undefined): string | null {
  return typeof d === 'string' && /^[A-Za-z0-9._-]{1,64}$/.test(d) ? d : null;
}
