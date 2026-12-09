// Token-only Claude accounts ("SSH-only" in the code): an account that exists only as a `claude setup-token` token in the
// vault (`claude-token:<id>`), usable only by "Open Claude here" on saved SSH hosts (remote Claude, opt-in). It has NO local
// folder, so it lives in its own list (`sshOnlyAccounts` in state.json and in backups), never in `accounts`: everything that
// iterates `accounts` (local launch, folder scans, quota files, usage query, hooks, Super Intelligence, the Rust side that
// reads state.json) cannot see one, and the type has no `dir` for code to read by mistake. Account tags may list one: a local
// launch with a tag only takes the folder members (its candidates are `claudeAccounts`), a remote one only token holders.
// Pure (no Svelte or Tauri), tested with node --test. The token itself never reaches this module: only the `hasToken` flag.
//
// Why "sshOnly" and not "tokenOnly": backup.ts drops every key whose name looks like a secret (/token/i), so a key called
// `tokenOnlyAccounts` would silently vanish from backups.
import { ACCOUNT_COLORS } from './model.ts';
import type { Account } from './model.ts';
import { cleanSameAs } from './subgroups.ts';

/** An account that exists only as a token for SSH hosts. Always Claude. */
export interface SshOnlyAccount {
  id: string;
  name: string;
  color: string;
  provider: 'claude';
  /** Marker: never a local account (also what a backup carries, so it can't be read as a folder account). */
  sshOnly: true;
  /** A token is saved in the vault (`claude-token:<id>`) on this computer. A flag only. */
  hasToken?: boolean;
  /** "Same subscription as" another Claude account, by id (subgroups.ts). */
  sameAs?: string;
}

/** Any account a remote Claude pane can name: a local Claude account (with a token) or an SSH-only one. */
export type RemoteAccount = Account | SshOnlyAccount;

export const SSH_ONLY_LIMITS = { count: 100, name: 60 } as const;

/** Same id rule as `cleanRemote` / Rust's `is_token_key`: it ends up in a vault entry name. */
export const isAccountId = (v: unknown): v is string => typeof v === 'string' && /^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$/.test(v);

/** How an id names a vault entry: Windows Credential Manager compares target names case-insensitively, so `ACC-x` and
 *  `acc-x` are ONE entry (`claude-token:acc-x`). Every "is this id taken" check across the two lists uses this. */
export const idKey = (id: string): string => id.toLowerCase();

/** A new account id that no account in either list uses, compared as vault names. */
export function freeId(taken: Iterable<string>, make: () => string): string {
  const keys = new Set([...taken].map(idKey));
  let id = make();
  while (keys.has(idKey(id))) id = make();
  return id;
}

// eslint-disable-next-line no-control-regex
const CTRL = /[\u0000-\u001f\u007f-\u009f​-‏‪-‮⁦-⁩]/g;

/** A display name: single line, no control or invisible characters, trimmed and capped. `undefined` when empty. */
export function cleanName(v: unknown): string | undefined {
  if (typeof v !== 'string') return undefined;
  const s = v.replace(CTRL, '').trim().slice(0, SSH_ONLY_LIMITS.name).trim();
  return s || undefined;
}

const isHex = (v: unknown): v is string => typeof v === 'string' && /^#[0-9a-fA-F]{3,8}$/.test(v);

/**
 * Saved or imported list -> valid SSH-only accounts, built field by field (nothing else survives: no `dir`, `env`, `si`,
 * `isDefault`...). Dropped: a bad id or name, a duplicate id, and an id already used by a local account (`localIds`: the
 * local one wins; two accounts with one id would share one vault entry). `keepToken`: whether `hasToken: true` is kept
 * (state.json yes; a backup never carries it).
 */
export function normalizeSshOnly(raw: unknown, localIds: Iterable<string>, opts: { keepToken: boolean } = { keepToken: true }): SshOnlyAccount[] {
  if (!Array.isArray(raw)) return [];
  const taken = new Set([...localIds].map(idKey));
  const out: SshOnlyAccount[] = [];
  for (const a of raw.slice(0, SSH_ONLY_LIMITS.count)) {
    if (!a || typeof a !== 'object' || Array.isArray(a)) continue;
    const r = a as Record<string, unknown>;
    if (!isAccountId(r.id) || taken.has(idKey(r.id))) continue;
    const name = cleanName(r.name);
    if (!name) continue;
    taken.add(idKey(r.id));
    const acc: SshOnlyAccount = {
      id: r.id, name, provider: 'claude', sshOnly: true,
      color: isHex(r.color) ? r.color : ACCOUNT_COLORS[out.length % ACCOUNT_COLORS.length],
    };
    if (opts.keepToken && r.hasToken === true) acc.hasToken = true;
    const same = cleanSameAs(r.sameAs, r.id);
    if (same) acc.sameAs = same;
    out.push(acc);
  }
  return out;
}

/** Is this one of the SSH-only accounts (no folder)? */
export const isSshOnly = (a: RemoteAccount | undefined): a is SshOnlyAccount => !!a && (a as SshOnlyAccount).sshOnly === true;

/**
 * SSH-only accounts coming from a backup next to the folder accounts `localIds`: one whose id (as a vault name) a folder
 * account or an earlier one uses gets a new id and loses its token flag (that vault entry is someone else's). Nothing is
 * dropped, so no account with a token disappears.
 */
export function reIdAgainst(list: readonly SshOnlyAccount[], localIds: Iterable<string>, make: () => string): SshOnlyAccount[] {
  const taken = new Set([...localIds].map(idKey));
  const out: SshOnlyAccount[] = [];
  for (const a of list) {
    if (taken.has(idKey(a.id))) {
      const id = freeId([...taken, ...list.map((x) => x.id)], make);
      out.push({ id, name: a.name, color: a.color, provider: 'claude', sshOnly: true, ...(a.sameAs ? { sameAs: a.sameAs } : {}) });
      taken.add(idKey(id));
      continue;
    }
    taken.add(idKey(a.id));
    out.push(a);
  }
  return out;
}

/** What a backup carries of an SSH-only account: id, name, color, the marker and its subscription link. Never `hasToken`. */
export function exportSshOnly(list: readonly SshOnlyAccount[]): SshOnlyAccount[] {
  return list.map((a) => ({ id: a.id, name: a.name, color: a.color, provider: 'claude', sshOnly: true, ...(a.sameAs ? { sameAs: a.sameAs } : {}) }));
}
