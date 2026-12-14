// Full backup ("Export everything" / "Import everything"). Pure module (no Svelte or Tauri): tested with `node --test`.
//
// A backup file is DATA, not trusted code: the panes it brings run when launched, so everything that comes in goes through
// the validators here (field allowlist, bounded sizes, clean strings) and the usual ones (clampSettings, normalizeHost,
// normalizeAccounts, sanitizeCustomThemes). A secret is never written or read: passwords and passphrases live in Windows
// Credential Manager, Claude/Codex accounts are folders that aren't touched, and `usageQuery` (which reads a token) never travels.
import { cleanSleep } from './lifecycle.ts';
import { cleanUserName } from './panename.ts';
import { ACCOUNT_COLORS, normalizeAccounts, normalizeHost, providerOf, restorableSpec, uid } from './model.ts';
import type { Account, AgentAccess, Host, Pane, PaneKind, PaneSpec, Workspace } from './model.ts';
import { clampSettings } from './settings.ts';
import { CODE_MODE_ENV, ENV_LIMITS, exportableEnv, isSecretEnv } from './agentenv.ts';
import type { EnvRow } from './agentenv.ts';
import { SUBAGENT_ENVS } from './claudelaunch.ts';
import { cleanLevel } from './simode.ts';
import { cleanOverride } from './statusbar.ts';
import { hostEditDrops, sameDestination } from './hostgrants.ts';
import type { Settings } from './settings.ts';
import { DEFAULT_THEME, MAX_CUSTOM_THEMES, hasTheme } from './themes.ts';
import type { ThemeDef } from './themes.ts';
import { sanitizeCustomThemes, withUniqueIds } from './themeimport.ts';
import { t } from './i18n.ts';
import { mergeSaved, normalizeClosed, normalizeSaved, pushClosed, SAVED_LIMITS } from './savedws.ts';
import type { ClosedTab, SavedPane } from './savedws.ts';
import { cleanClaudeLogins, cleanRemote, isServerLogin } from './remotelaunch.ts';
import type { RemoteClaudePane } from './remotelaunch.ts';
import { cleanClaudeArgs } from './claudeargs.ts';
import { destinationKey } from './hostgrants.ts';
import { isSessionId } from './model.ts';
import { cleanMode } from './gridlayout.ts';
import { cleanFolderPath } from './folderpath.ts';
import type { SavedWorkspace } from './savedws.ts';
import { normalizeTags, pruneTags, tagNameKey, TAG_LIMITS } from './acctags.ts';
import type { AccountTag } from './acctags.ts';
import { pruneHostClaude } from './hostclaude.ts';
import type { HostClaude } from './hostclaude.ts';
import { exportSshOnly, freeId, idKey, normalizeSshOnly, reIdAgainst, SSH_ONLY_LIMITS } from './sshonly.ts';
import { pruneSameAs, remapSameAs } from './subgroups.ts';
import type { SshOnlyAccount } from './sshonly.ts';

export const BACKUP_APP = 'orchestra-backup';
export const BACKUP_FORMAT = 1;
/** The overall ceiling of a backup's JSON (same as Rust's `MAX_BACKUP_JSON_BYTES`): whatever the counts, a bigger file is refused. */
export const MAX_BACKUP_BYTES = 5 * 1024 * 1024;

/** Cap for each list: a file with more is absurd (or hostile) and is rejected entirely. Tabs, panes and ignored folders are
 *  set well above what a real profile holds (the app caps none of them; D8). Hosts and accounts stay where the encrypted
 *  backup's own caps are (encbackup.rs `MAX_HOSTS`, `MAX_TOKENS`). Every export is still checked against all of them
 *  (`checkExport`), and the byte ceiling above stays whatever the counts. */
export const BACKUP_LIMITS = {
  hosts: 500, accounts: 100, ignoredDirs: 2000, workspaces: 500, panesPerWorkspace: 256, tracks: 8,
  program: 520, args: 64, arg: 8192, cwd: 1024, envVars: 64, envKey: 128, envValue: 8192, title: 200,
} as const;

export type BackupSection = 'settings' | 'hosts' | 'accounts' | 'themes' | 'workspaces';
export const BACKUP_SECTIONS: readonly BackupSection[] = ['settings', 'hosts', 'accounts', 'themes', 'workspaces'];
export type BackupPicks = Record<BackupSection, boolean>;
export const ALL_PICKS: BackupPicks = { settings: true, hosts: true, accounts: true, themes: true, workspaces: true };

/** What the store gives `buildBackup` and gets back from `mergeBackup` / `replaceFromBackup` (always plain copies, never proxies). */
export interface BackupState {
  settings: Settings;
  hosts: Host[];
  accounts: Account[];
  customThemes: ThemeDef[];
  workspaces: Workspace[];
  activeId: string;
  ignoredDirs: string[];
  /** Saved workspaces (savedws.ts). Optional: older states and backups don't have it. */
  savedWorkspaces?: SavedWorkspace[];
  /** Account tags (acctags.ts). Optional: older states don't have it. */
  accountTags?: AccountTag[];
  /** Accounts that exist only as a token for SSH hosts (sshonly.ts). Optional: older states don't have it. */
  sshOnlyAccounts?: SshOnlyAccount[];
  /** Recently closed tabs (savedws.ts). Only the full (encrypted) backup carries them. */
  closedTabs?: ClosedTab[];
}

// ---------- the full backup (inside an encrypted file, format 3) ----------

/** Settings that widen what agents (or Orchestra for them) may do. A plain backup never carries them and an import never turns
 *  them on, except the explicit, default-off «Also restore trust settings» of a full (encrypted) restore (`trustPlan`).
 *  `usageQuery` is not one of them: it reads this computer's own Claude logins, so it is never imported at all. */
export const TRUST_SETTINGS = ['claudeTrustFolder', 'claudeBypass', 'remoteClaude', 'hostClickClaude', 'autoRotateRemote', 'remoteAgentEnv', 'mcpExposeLocal'] as const;
export type TrustSettingKey = (typeof TRUST_SETTINGS)[number];
/** A host's own trust: MCP agent access, Claude status, one shared account, default `claude` arguments (skip permissions…),
 *  the accounts that sign in there with their own login (by the file's account ids). */
export interface HostTrust { agentAccess?: AgentAccess; claudeStatus?: true; claudeShared?: true; claudeArgs?: string[]; claudeLogins?: string[] }
/** What a full backup brings to turn on (only through the opt-in). Hosts by the file's ids. */
export interface TrustBlock { settings: TrustSettingKey[]; hosts: Record<string, HostTrust> }

/** A pane in a full backup: its conversation as `session` (the local account folder is this computer's). */
export type FilePane = Pane & { session?: string };

export interface BackupFile {
  app: typeof BACKUP_APP;
  format: number;
  appVersion: string;
  exportedAt: string;
  settings: Partial<Settings>;
  hosts: Host[];
  accounts: Account[];
  customThemes: ThemeDef[];
  workspaces: Workspace[];
  activeId: string;
  ignoredDirs: string[];
  savedWorkspaces: SavedWorkspace[];
  /** Account tags, members by account id, without `last`. Travels with the accounts section. */
  accountTags: AccountTag[];
  /** SSH-only accounts (id, name, color, marker; never the token or `hasToken`). Travels with the accounts section. */
  sshOnlyAccounts: SshOnlyAccount[];
  /** Full backup only: the closed-tabs list and the trust settings (applied only through the opt-in). */
  closedTabs?: ClosedTab[];
  trust?: TrustBlock;
  /** The custom environment values were left out by choice (D9): an import keeps the ones already here. */
  envExcluded?: true;
}

/** Already validated and clean: what the import dialog offers. */
export interface BackupSections {
  settings: Settings | null;
  hosts: Host[];
  accounts: Account[];
  customThemes: ThemeDef[];
  workspaces: Workspace[];
  activeId?: string;
  ignoredDirs: string[];
  /** Absent = the file predates saved workspaces (when replacing, the current ones stay). */
  savedWorkspaces?: SavedWorkspace[];
  /** Absent = the file predates account tags (when replacing accounts, the current tags stay, pruned to the new accounts). */
  accountTags?: AccountTag[];
  /** Absent = the file predates SSH-only accounts (when replacing accounts, the current ones stay). Never with `hasToken`. */
  sshOnlyAccounts?: SshOnlyAccount[];
  /** Read as a full backup (a decrypted format 3 file): panes may carry `remote`, `session`, `tagId` and `si`. */
  full?: boolean;
  closedTabs?: ClosedTab[];
  trust?: TrustBlock;
  /** The file left the custom environment values out (D9): the ones here are kept. */
  envExcluded?: boolean;
}

export interface BackupSummary {
  hosts: number;
  accounts: number;
  /** Account tags it brings (part of the accounts section). */
  tags: number;
  themes: number;
  workspaces: number;
  panes: number;
  /** Saved workspaces it brings. */
  saved: number;
  hasSettings: boolean;
  /** Panes dropped for failing validation (absurd program, arguments or environment). */
  droppedPanes: number;
  /** Hosts dropped for having an invalid destination (e.g. starting with "-"). */
  droppedHosts: number;
  /** Hosts that bring a remote command or a jump (they run on connect). */
  hostsWithCommand: number;
  appVersion: string;
  exportedAt: string;
}

export type ParseBackupResult =
  | { ok: true; summary: BackupSummary; sections: BackupSections }
  | { ok: false; error: string };

export interface BackupReport {
  mode: 'merge' | 'replace';
  settings: boolean;
  hostsAdded: number; hostsSkipped: number;
  accountsAdded: number; accountsSkipped: number;
  tagsAdded: number; tagsMerged: number;
  themesAdded: number; themesSkipped: number;
  workspacesAdded: number; workspacesSkipped: number;
  panesAdded: number;
  savedAdded: number; savedSkipped: number;
}

// ---------- utilities ----------

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);
const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v)) as T;
// eslint-disable-next-line no-control-regex
const CTRL = /[\u0000-\u001f\u007f-\u009f​-‏‪-‮⁦-⁩]/g;
const CTRL_KEEP_NL = /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f​-‏‪-‮⁦-⁩]/g;
const FORBIDDEN_KEYS = new Set(['__proto__', 'constructor', 'prototype']);

/** Single-line text without control or invisible characters, trimmed. */
function text(v: unknown, max: number): string | undefined {
  if (typeof v !== 'string') return undefined;
  const s = v.replace(CTRL, '').trim();
  return s ? s.slice(0, max) : undefined;
}
function longText(v: unknown, max: number): string | undefined {
  if (typeof v !== 'string') return undefined;
  const s = v.replace(CTRL_KEEP_NL, '').trim();
  return s ? s.slice(0, max) : undefined;
}
const isHex = (v: unknown): v is string => typeof v === 'string' && /^#[0-9a-fA-F]{3,8}$/.test(v);
/** Ids that end up in a vault entry name or in a pane's environment: simple characters only. */
const goodId = (v: unknown): v is string => typeof v === 'string' && /^[A-Za-z0-9][A-Za-z0-9_.:-]{0,79}$/.test(v);
const normDir = (p: string): string => p.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();

/** Keys whose name suggests a secret: they never go into a backup (defense in depth on top of the allowlists). */
const SECRETISH = /pass(word|phrase)|secret|token|credential/i;
/** What startup already regenerates from the host: it's the vault entry NAME, not a secret, but it doesn't travel either. */
const ASKPASS_ENV = 'ORCHESTRA_ASKPASS_KEY';
/** The askpass variables Orchestra sets itself (the entry name, and the in-app login channel of background calls, which a
 *  pane never has): never saved, never taken from a file. */
const isAskpassEnv = (k: string): boolean => k === ASKPASS_ENV || k.startsWith('ORCHESTRA_ASKPASS_');

function scrub<T>(v: T): T {
  if (Array.isArray(v)) return v.map(scrub) as unknown as T;
  if (!isObj(v)) return v;
  const out: Record<string, unknown> = {};
  for (const [k, val] of Object.entries(v)) {
    if (SECRETISH.test(k) || FORBIDDEN_KEYS.has(k)) continue;
    out[k] = scrub(val);
  }
  return out as T;
}

// If someone adds a field to Host or Account and doesn't list it here, svelte-check says so (the backup would silently lose it).
const HOST_KEYS = ['id', 'name', 'group', 'tags', 'color', 'host', 'user', 'port', 'authMethod', 'identityFile', 'hasPassword', 'hasPassphrase',
  'hostKeyPolicy', 'proxyJump', 'command', 'tmux', 'remoteMetrics', 'claudeStatus', 'forwards', 'claudeDir', 'claudeAccount', 'claudeShared', 'claudeArgs', 'claudeLogins', 'claudeLoginsReady', 'notes', 'agentAccess'] as const satisfies readonly (keyof Host)[];
const ACCOUNT_KEYS = ['id', 'name', 'dir', 'isDefault', 'color', 'provider', 'env', 'si', 'hasToken', 'sameAs'] as const satisfies readonly (keyof Account)[];
const _hostKeysComplete: Exclude<keyof Host, (typeof HOST_KEYS)[number]> extends never ? true : never = true;
const _accountKeysComplete: Exclude<keyof Account, (typeof ACCOUNT_KEYS)[number]> extends never ? true : never = true;
void _hostKeysComplete; void _accountKeysComplete;

// ---------- panes ----------

/** What is saved of a pane: the restorable spec, without the vault entry name. */
function exportSpec(spec: PaneSpec): PaneSpec {
  const s = restorableSpec(spec);
  const out: PaneSpec = { program: s.program, args: [...(s.args ?? [])] };
  if (s.cwd) out.cwd = s.cwd;
  if (s.env) {
    const env = Object.fromEntries(Object.entries(s.env).filter(([k]) => !isAskpassEnv(k)));
    if (Object.keys(env).length) out.env = env;
  }
  return out;
}

/** Validates a PaneSpec coming from a file. null = drop the whole pane. */
export function sanitizeSpec(raw: unknown): PaneSpec | null {
  if (!isObj(raw)) return null;
  const L = BACKUP_LIMITS;
  const program = typeof raw.program === 'string' ? raw.program.replace(CTRL, '').trim() : '';
  if (!program || program.length > L.program) return null;
  if (!Array.isArray(raw.args) || raw.args.length > L.args) return null;
  const args: string[] = [];
  for (const a of raw.args) {
    if (typeof a !== 'string' || a.length > L.arg || a.includes('\u0000')) return null;
    args.push(a);
  }
  const spec: PaneSpec = { program, args };
  if (raw.cwd !== undefined && raw.cwd !== null) {
    if (typeof raw.cwd !== 'string' || raw.cwd.length > L.cwd || raw.cwd.includes('\u0000')) return null;
    if (raw.cwd) spec.cwd = raw.cwd;
  }
  if (raw.env !== undefined && raw.env !== null) {
    if (!isObj(raw.env)) return null;
    const entries = Object.entries(raw.env);
    if (entries.length > L.envVars) return null;
    const env: Record<string, string> = {};
    for (const [k, v] of entries) {
      if (typeof v !== 'string' || v.length > L.envValue || v.includes('\u0000')) return null;
      if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(k) || k.length > L.envKey) return null;
      if (isAskpassEnv(k)) continue; // regenerated from the host, never taken from a file
      env[k] = v;
    }
    if (Object.keys(env).length) spec.env = env;
  }
  return spec;
}

const PANE_KINDS: readonly PaneKind[] = ['shell', 'ssh', 'agent'];
const cellInt = (v: unknown, min: number, max: number, dflt: number): number =>
  typeof v === 'number' && Number.isFinite(v) ? Math.min(max, Math.max(min, Math.trunc(v))) : dflt;

function tracksOf(v: unknown): number[] | null {
  if (!Array.isArray(v) || v.length < 1 || v.length > BACKUP_LIMITS.tracks) return null;
  if (!v.every((n) => typeof n === 'number' && Number.isFinite(n) && n > 0)) return null;
  const sum = (v as number[]).reduce((a, b) => a + b, 0);
  return (v as number[]).map((n) => n / sum);
}

/** A remote pane as a full backup carries it: what the pane remembers, without the host-reported `liveAccountId`. */
function fileRemote(r: unknown): RemoteClaudePane | undefined {
  const c = cleanRemote(r);
  if (!c) return undefined;
  delete c.liveAccountId;
  return c;
}

/** The full fields of a pane read from a full backup (validated; the ids are mapped when applied). */
function fullFields(raw: Record<string, unknown>, pane: FilePane): void {
  if (goodId(raw.tagId)) pane.tagId = raw.tagId;
  const si = cleanLevel(raw.si);
  if (si) pane.si = si;
  if (pane.kind === 'ssh' && pane.ref) { const r = fileRemote(raw.remote); if (r) pane.remote = r; }
  if (pane.kind === 'agent' && isSessionId(raw.session)) pane.session = raw.session;
  const sleep = cleanSleep(raw.sleep);
  if (sleep) pane.sleep = sleep; // the store keeps it only where it means something (normalizeSleep)
}

function sanitizePane(raw: unknown, cols: number, rows: number, taken: Set<string>, full = false): Pane | null {
  if (!isObj(raw)) return null;
  const spec = sanitizeSpec(raw.spec);
  if (!spec) return null;
  const kind = PANE_KINDS.includes(raw.kind as PaneKind) ? (raw.kind as PaneKind) : null;
  if (!kind) return null;
  let id = goodId(raw.id) && !taken.has(raw.id) ? raw.id : uid('t');
  while (taken.has(id)) id = uid('t');
  taken.add(id);
  const col = cellInt(raw.col, 0, cols - 1, 0);
  const row = cellInt(raw.row, 0, rows - 1, 0);
  const pane: Pane = {
    id, col, row,
    colSpan: cellInt(raw.colSpan, 1, cols - col, 1),
    rowSpan: cellInt(raw.rowSpan, 1, rows - row, 1),
    parked: raw.parked === true,
    kind,
    icon: text(raw.icon, 40) ?? 'terminal',
    title: text(raw.title, BACKUP_LIMITS.title) ?? '',
    spec,
  };
  const ref = text(raw.ref, 200);
  if (ref) pane.ref = ref;
  // The name the user gave the pane (panename.ts) and the title it goes back to.
  const name = cleanUserName(raw.name);
  if (name) { pane.name = name; const bt = text(raw.baseTitle, BACKUP_LIMITS.title); if (bt) pane.baseTitle = bt; }
  if (full) fullFields(raw, pane);
  return pane;
}

interface WsResult { workspaces: Workspace[]; dropped: number }

function sanitizeWorkspaces(raw: unknown, full = false): WsResult {
  const out: Workspace[] = [];
  let dropped = 0;
  if (!Array.isArray(raw)) return { workspaces: out, dropped };
  const wsIds = new Set<string>();
  const paneIds = new Set<string>();
  for (const w of raw) {
    if (!isObj(w)) continue;
    const cols = tracksOf(w.cols);
    const rows = tracksOf(w.rows);
    if (!cols || !rows || !Array.isArray(w.panes)) continue;
    if (w.panes.length > BACKUP_LIMITS.panesPerWorkspace) throw new Error('panes');
    let id = goodId(w.id) && !wsIds.has(w.id) ? w.id : uid('ws');
    while (wsIds.has(id)) id = uid('ws');
    wsIds.add(id);
    const panes: Pane[] = [];
    for (const p of w.panes) {
      const pane = sanitizePane(p, cols.length, rows.length, paneIds, full);
      if (pane) panes.push(pane); else dropped++;
    }
    const ws: Workspace = { id, name: text(w.name, 60) ?? 'Workspace', cols, rows, panes };
    if (typeof w.focusId === 'string' && panes.some((p) => p.id === w.focusId)) ws.focusId = w.focusId;
    const sbi = cleanOverride(w.statusBarItems);
    if (sbi) ws.statusBarItems = sbi;
    const mode = cleanMode(w.layout);
    if (mode) ws.layout = mode;
    // Its link to a saved entry (full files only): kept only if the file's own saved list has that id (parseBackup).
    if (full && goodId(w.savedId)) ws.savedId = w.savedId;
    out.push(ws);
  }
  return { workspaces: out, dropped };
}

// ---------- hosts and accounts ----------

/**
 * Agent access of a host after an import: the level the SAME host has here (same id and same destination: `hostgrants.ts`),
 * otherwise `none`. Never the file's value, whatever it says (plain or encrypted file, merge or replace), so an import can
 * never raise a host's access. This is the one place to change if a trusted source (e.g. a 1:1 restore from an encrypted
 * backup) is ever allowed to bring the level back.
 */
export function importedAccess(local: Host | undefined, fileHost: Host): AgentAccess {
  return local && local.id === fileHost.id && sameDestination(local, fileHost) ? local.agentAccess : 'none';
}
/** An ssh destination starting with "-" would be an ssh option (`-oProxyCommand=…`), not a host. */
const sshWord = (s: string | undefined): s is string => !!s && !/^-/.test(s) && !/\s/.test(s);

export function sanitizeHost(raw: unknown): Host | null {
  if (!isObj(raw)) return null;
  const host = text(raw.host, 253);
  if (!sshWord(host)) return null;
  let user: string | undefined;
  if (raw.user !== undefined && raw.user !== null && raw.user !== '') {
    user = text(raw.user, 64);
    if (!sshWord(user) || user.includes('@')) return null;
  }
  const base: Record<string, unknown> = {
    id: goodId(raw.id) ? raw.id : uid('h'),
    name: text(raw.name, 100) ?? '',
    tags: Array.isArray(raw.tags) ? raw.tags.map((x) => text(x, 40)).filter((x): x is string => !!x).slice(0, 30) : [],
    host,
    authMethod: raw.authMethod,
    // MCP agent access is never taken from a file (it would let a file grant agents `full` on a host): every imported host
    // starts at `none`, and `importedAccess` puts back the level a host already had HERE (see SECURITY.md, Full backup).
    agentAccess: 'none',
    tmux: raw.tmux === true ? true : undefined,
    remoteMetrics: raw.remoteMetrics === true ? true : undefined,
    // `claudeStatus` is never imported switched on (nor exported): it makes Orchestra answer terminal output of that
    // host (the Claude status probe), so only the user turns it on, on this machine (see SECURITY.md).
    // Saved port forwards: numbers only (normalizeHost validates them).
    forwards: raw.forwards,
    hostKeyPolicy: raw.hostKeyPolicy,
    // Remote folder for "Open Claude here": validated by normalizeHost (same rule as the remote script).
    claudeDir: raw.claudeDir,
    // Its default account or tag (by the file's ids): validated by normalizeHost; mapped or dropped when applied.
    claudeAccount: raw.claudeAccount,
  };
  if (user) base.user = user;
  const group = cleanFolderPath(raw.group); if (group) base.group = group;
  if (isHex(raw.color)) base.color = raw.color;
  if (typeof raw.port === 'number' && Number.isInteger(raw.port) && raw.port >= 1 && raw.port <= 65535) base.port = raw.port;
  const idf = text(raw.identityFile, 500); if (idf) base.identityFile = idf;
  const pj = text(raw.proxyJump, 300); if (sshWord(pj)) base.proxyJump = pj;
  const cmd = text(raw.command, 2000); if (cmd) base.command = cmd;
  const notes = longText(raw.notes, 4000); if (notes) base.notes = notes;
  if (base.tmux === undefined) delete base.tmux;
  if (base.remoteMetrics === undefined) delete base.remoteMetrics;
  if (base.hostKeyPolicy === undefined) delete base.hostKeyPolicy;
  if (base.claudeDir === undefined) delete base.claudeDir;
  if (base.claudeAccount === undefined) delete base.claudeAccount;
  // No hasPassword / hasPassphrase: the secret doesn't travel, so the flag makes no sense on another machine (normalizeHost removes them).
  return normalizeHost(base as unknown as Host);
}

function sanitizeAccounts(raw: unknown): Account[] {
  const out: Account[] = [];
  const ids = new Set<string>();
  for (const a of normalizeAccounts(raw)) {
    const r = a as unknown as Record<string, unknown>;
    const dir = typeof r.dir === 'string' ? r.dir.replace(CTRL, '').trim().slice(0, 500) : '';
    if (!dir) continue;
    let id = goodId(r.id) && !ids.has(r.id) ? r.id : uid('acc');
    while (ids.has(id)) id = uid('acc');
    ids.add(id);
    out.push({
      id, dir,
      name: text(r.name, 60) ?? (dir.replace(/\\/g, '/').split('/').pop() || 'account'),
      isDefault: r.isDefault === true,
      color: isHex(r.color) ? r.color : ACCOUNT_COLORS[out.length % ACCOUNT_COLORS.length],
      provider: providerOf(r),
      ...(a.env?.length ? { env: a.env } : {}),
      ...(cleanLevel(r.si) ? { si: cleanLevel(r.si) } : {}),
      // A link to another of the FILE's accounts (by its id there): mapped or dropped when applied (remapSameAs).
      ...(a.sameAs ? { sameAs: a.sameAs } : {}),
    });
  }
  return out;
}

// ---------- environment variables (D9) ----------

/** Rows written by Settings shortcuts (code mode, subagent caps): settings, not custom values; they always travel. */
const SETTING_ENV = new Set<string>([CODE_MODE_ENV, ...SUBAGENT_ENVS].map((k) => k.toUpperCase()));
export const isSettingEnv = (k: string): boolean => SETTING_ENV.has(k.trim().toUpperCase());

/** The rows of a list that an export carries: never a secret-named one, and the custom ones only when `include`. */
export function envForBackup(rows: readonly EnvRow[] | undefined, include: boolean): EnvRow[] {
  return exportableEnv(rows).filter((r) => include || isSettingEnv(r.key));
}

/** The names the env choice is about, for its preview (never a value). `custom`: what the box adds (global first, then per
 *  account); `secret`: names never exported whatever the box says. */
export interface EnvPreview { custom: { account?: string; keys: string[] }[]; secret: string[] }
export function envPreview(state: Pick<BackupState, 'settings' | 'accounts'>): EnvPreview {
  const custom: EnvPreview['custom'] = [];
  const secret = new Set<string>();
  const add = (rows: readonly EnvRow[] | undefined, account?: string) => {
    const keys = envForBackup(rows, true).filter((r) => !isSettingEnv(r.key)).map((r) => r.key.trim());
    if (keys.length) custom.push(account === undefined ? { keys } : { account, keys });
    for (const r of rows ?? []) if (r.key.trim() && isSecretEnv(r.key)) secret.add(r.key.trim());
  };
  add(state.settings.agentEnv);
  for (const a of state.accounts) add(a.env, a.name);
  return { custom, secret: [...secret] };
}

/**
 * A list of rows after an import: the file's rows, plus the rows here the file could not hold. Secret-named rows never travel,
 * so the ones here always stay; when the file left the custom values out (`excluded`), every custom row here stays too.
 * A row of the file wins over one here with the same name (case-insensitive, as Windows reads them).
 */
export function restoreEnv(here: readonly EnvRow[] | undefined, file: readonly EnvRow[] | undefined, excluded: boolean): EnvRow[] {
  const fromFile = (file ?? []).map((r) => ({ key: r.key, value: r.value }));
  const taken = new Set(fromFile.map((r) => r.key.trim().toUpperCase()));
  const keep = (here ?? []).filter((r) => r.key.trim() && !taken.has(r.key.trim().toUpperCase())
    && (isSecretEnv(r.key) || (excluded && !isSettingEnv(r.key))));
  // The rows kept from here go first: a list over the row cap is cut at the end, and these are the ones no file can bring back.
  return [...keep.map((r) => ({ key: r.key, value: r.value })), ...fromFile].slice(0, ENV_LIMITS.rows);
}

// ---------- export ----------

export function backupFileName(now: Date = new Date()): string {
  return `orchestra-backup-${now.toISOString().slice(0, 10)}.json`;
}

/** The trust settings and host trust of `state` (what a full backup carries for the opt-in). */
function trustOf(state: BackupState): TrustBlock {
  const settings = TRUST_SETTINGS.filter((k) => state.settings[k] === true);
  const hosts: Record<string, HostTrust> = {};
  for (const h of state.hosts) {
    const t: HostTrust = {};
    if (h.agentAccess && h.agentAccess !== 'none') t.agentAccess = h.agentAccess;
    if (h.claudeStatus) t.claudeStatus = true;
    if (h.claudeShared) t.claudeShared = true;
    const args = cleanClaudeArgs(h.claudeArgs);
    if (args) t.claudeArgs = args;
    const logins = cleanClaudeLogins(h.claudeLogins);
    if (logins) t.claudeLogins = logins;
    if (Object.keys(t).length) hosts[h.id] = t;
  }
  return { settings, hosts };
}

/**
 * Builds the file. Doesn't mutate `state`. No secrets, no `usageQuery`, no live pane state. `full` (the encrypted backup only):
 * also each pane's remote Claude part, tag, level and conversation, the saved tabs and closed tabs whole, and the trust block;
 * an import applies the remote panes and trust only through its own opt-in.
 */
export function buildBackup(state: BackupState, meta: { appVersion: string; now?: Date; full?: boolean; includeEnv?: boolean }): BackupFile {
  const full = meta.full === true;
  /** D9: the custom environment values travel only when the user ticked it for this export (off by default). */
  const includeEnv = meta.includeEnv === true;
  const settings = { ...clone(state.settings) } as Partial<Settings>;
  delete settings.usageQuery; // reads a token: only turned on from its dialog
  delete settings.remoteClaude; // sends a token to servers: only turned on by hand
  delete settings.hostClickClaude; // makes a click on a host send one: same rule
  delete settings.autoRotateRemote; // makes a limit notice on a host send another account's token there: same rule
  delete settings.remoteAgentEnv; // sends this computer's agent variables to servers: only turned on by hand
  delete settings.newSessionLast; // the New session dialog's last host and account: this PC's own, never in a file
  // Trusting folders and skipping Claude permissions don't travel: they wouldn't be applied on import (importedSettings), so they aren't exported either.
  delete settings.claudeTrustFolder;
  delete settings.claudeBypass;
  settings.agentEnv = envForBackup(state.settings.agentEnv, includeEnv); // never secret-named ones; custom ones only by choice
  const hosts = state.hosts.map((h) => {
    const o: Record<string, unknown> = {};
    // Not `claudeStatus`, `claudeShared` or `agentAccess` either: a host never brings them (see sanitizeHost / importedAccess); a
    // full backup carries them apart, in `trust`, for the encrypted import's explicit opt-in (trustrestore.ts).
    // so they aren't exported. (`claudeShared` makes a new pane take another pane's account over the one picked: set here only.)
    // Nor `claudeArgs` (the host's default `claude` arguments, "skip permissions" included): a file must never make a click
    // on a host run Claude with permissions bypassed. Set on this computer only (and never imported: sanitizeHost has no
    // `claudeArgs`).
    // Nor `claudeLogins` (an account's own login on that server, whose credentials then live there: chosen here only, carried
    // apart in `trust` like the rest) or `claudeLoginsReady` (what this computer saw).
    const local = new Set<string>(['hasPassword', 'hasPassphrase', 'claudeStatus', 'claudeShared', 'claudeArgs', 'claudeLogins', 'claudeLoginsReady', 'agentAccess']);
    for (const k of HOST_KEYS) if (!local.has(k) && h[k] !== undefined) o[k] = clone(h[k]);
    return o as unknown as Host;
  });
  const accounts = state.accounts.map((a) => {
    const o: Record<string, unknown> = {};
    // No hasToken: the token stays in this computer's vault (like hasPassword on hosts).
    for (const k of ACCOUNT_KEYS) if (k !== 'env' && k !== 'hasToken' && a[k] !== undefined) o[k] = a[k];
    const env = envForBackup(a.env, includeEnv); // never secret-named ones; custom ones only by choice
    if (env.length) o.env = env;
    return o as unknown as Account;
  });
  const savedOut = normalizeSaved(clone(state.savedWorkspaces ?? []), { full });
  /** A full backup keeps each tab's link to its saved entry (UI-12), only when that entry travels in the same file. */
  const linkable = new Set(full ? savedOut.map((s) => s.id) : []);
  const workspaces: Workspace[] = state.workspaces.map((w) => {
    const ws: Workspace = {
      id: w.id, name: w.name, cols: [...w.cols], rows: [...w.rows],
      panes: w.panes.map((p) => {
        const pane: FilePane = {
          id: p.id, col: p.col, row: p.row, colSpan: p.colSpan, rowSpan: p.rowSpan, parked: p.parked,
          kind: p.kind, icon: p.icon, title: p.title, spec: exportSpec(p.spec),
        };
        if (p.ref) pane.ref = p.ref;
        const name = cleanUserName(p.name);
        if (name) { pane.name = name; if (typeof p.baseTitle === 'string') pane.baseTitle = p.baseTitle; }
        if (full) {
          if (p.tagId) pane.tagId = p.tagId;
          const si = cleanLevel(p.si);
          if (si) pane.si = si;
          const r = p.kind === 'ssh' && p.ref ? fileRemote(p.remote ? clone(p.remote) : undefined) : undefined; // a plain SSH pane has none
          if (r) pane.remote = r;
          if (p.kind === 'agent' && p.lastSession && !p.lastSession.ended && isSessionId(p.lastSession.id)) pane.session = p.lastSession.id;
          const sleep = cleanSleep(p.sleep);
          if (sleep) pane.sleep = sleep;
        }
        return pane;
      }),
    };
    if (w.focusId) ws.focusId = w.focusId;
    const sbi = cleanOverride(w.statusBarItems);
    if (sbi) ws.statusBarItems = sbi;
    const mode = cleanMode(w.layout);
    if (mode) ws.layout = mode;
    if (w.savedId && linkable.has(w.savedId)) ws.savedId = w.savedId;
    return ws;
  });
  const extra: Pick<BackupFile, 'closedTabs' | 'trust'> = full
    ? { closedTabs: keepLinks(normalizeClosed(clone(state.closedTabs ?? []), { full: true }), linkable), trust: trustOf(state) }
    : {};
  return scrub({
    app: BACKUP_APP, format: BACKUP_FORMAT, appVersion: meta.appVersion, exportedAt: (meta.now ?? new Date()).toISOString(),
    settings, hosts, accounts, customThemes: clone(state.customThemes), workspaces,
    activeId: state.activeId, ignoredDirs: state.ignoredDirs.filter((d) => typeof d === 'string'),
    // Without live ids or secret environment (savedws.ts); a plain backup also without remote panes and conversations (read
    // without `full`, as a plain file is read back).
    savedWorkspaces: savedOut,
    ...extra,
    // `last` is local (which account this PC opened last): it doesn't travel.
    accountTags: normalizeTags(pruneTags(state.accountTags ?? [], state.accounts, state.sshOnlyAccounts ?? []), { keepLast: false }),
    // Name, color and marker only: the token stays in this computer's vault, `hasToken` doesn't travel.
    sshOnlyAccounts: exportSshOnly(state.sshOnlyAccounts ?? []),
    ...(includeEnv ? {} : { envExcluded: true as const }),
  });
}

export function serializeBackup(b: BackupFile): string {
  return JSON.stringify(b, null, 2);
}

/** What reading an export back would not bring (counts), when the importer accepts it. */
export interface ExportLoss { workspaces: number; panes: number; hosts: number; accounts: number; tags: number; themes: number; saved: number; closed: number }
export type ExportCheck = { ok: true; json: string; loss: ExportLoss | null } | { ok: false; error: string };

/**
 * Reads a generated backup back with the importer, in the mode it will be read with (`full` for the encrypted one), before it
 * is saved, copied or encrypted (D8, UI-07): a file the importer would refuse is never written (`ok: false`, with the
 * importer's own reason), and one it would read only in part says what it would leave out (`loss`, still written: a profile
 * with one odd pane can still be backed up, and the user is told).
 */
export function checkExport(file: BackupFile, opts: { full: boolean }): ExportCheck {
  const full = opts.full;
  // Indented for people to read; without the indentation when that alone would cross the ceiling.
  let json = serializeBackup(file);
  if (new TextEncoder().encode(json).length > MAX_BACKUP_BYTES) json = JSON.stringify(file);
  const bytes = new TextEncoder().encode(json).length;
  if (bytes > MAX_BACKUP_BYTES) {
    return { ok: false, error: t('settings.data.backup.errExportTooBig', { size: (bytes / 1048576).toFixed(1), mb: Math.round(MAX_BACKUP_BYTES / 1048576) }) };
  }
  const r = parseBackup(json, { full });
  if (!r.ok) return { ok: false, error: t('settings.data.backup.errExportRejected', { error: r.error }) };
  const sec = r.sections;
  const panes = (ws: readonly { panes: readonly unknown[] }[]) => ws.reduce((n, w) => n + w.panes.length, 0);
  const loss: ExportLoss = {
    workspaces: file.workspaces.length - sec.workspaces.length,
    panes: panes(file.workspaces) - panes(sec.workspaces) + panes(file.savedWorkspaces) - panes(sec.savedWorkspaces ?? [])
      + panes(file.closedTabs ?? []) - panes(sec.closedTabs ?? []),
    hosts: file.hosts.length - sec.hosts.length,
    accounts: file.accounts.length + file.sshOnlyAccounts.length - sec.accounts.length - (sec.sshOnlyAccounts?.length ?? 0),
    tags: file.accountTags.length - (sec.accountTags?.length ?? 0),
    themes: file.customThemes.length - sec.customThemes.length,
    saved: file.savedWorkspaces.length - (sec.savedWorkspaces?.length ?? 0),
    closed: (file.closedTabs?.length ?? 0) - (sec.closedTabs?.length ?? 0),
  };
  return { ok: true, json, loss: Object.values(loss).some((n) => n > 0) ? loss : null };
}

const LOSS_KEYS = {
  workspaces: 'settings.data.backup.lossWorkspaces', panes: 'settings.data.backup.lossPanes', hosts: 'settings.data.backup.lossHosts',
  accounts: 'settings.data.backup.lossAccounts', tags: 'settings.data.backup.lossTags', themes: 'settings.data.backup.lossThemes', saved: 'settings.data.backup.lossSaved',
  closed: 'settings.data.backup.lossClosed',
} as const satisfies Record<keyof ExportLoss, string>;

/** The sentence naming what an import would leave out (empty when nothing). */
export function exportLossText(loss: ExportLoss | null): string {
  if (!loss) return '';
  const parts = (Object.keys(loss) as (keyof ExportLoss)[]).filter((k) => loss[k] > 0).map((k) => t(LOSS_KEYS[k], { n: loss[k] }));
  return t('settings.data.backup.exportLoss', { list: parts.join(', ') });
}

// ---------- import: read and validate (touching nothing) ----------

const fail = (error: string): ParseBackupResult => ({ ok: false, error });

/** Reads a backup file. `full`: the backup inside a decrypted format 3 file (its remote panes, conversations, closed tabs and
 *  trust block are read too, still validated; they are applied only through the import's opt-ins). A plain file is never read
 *  `full`, whatever it contains. */
export function parseBackup(input: string, opts: { full?: boolean } = {}): ParseBackupResult {
  const full = opts.full === true;
  if (typeof input !== 'string' || !input.trim()) return fail(t('settings.data.backup.errEmpty'));
  const bytes = new TextEncoder().encode(input).length;
  if (bytes > MAX_BACKUP_BYTES) return fail(t('settings.data.backup.errTooBig', { mb: Math.round(MAX_BACKUP_BYTES / 1048576) }));
  let raw: unknown;
  try { raw = JSON.parse(input); } catch (e) { return fail(t('settings.data.backup.errJson', { message: (e as Error).message })); }
  if (!isObj(raw) || raw.app !== BACKUP_APP) return fail(t('settings.data.backup.errNotBackup'));
  const format = raw.format;
  if (typeof format !== 'number' || !Number.isInteger(format) || format < 1) return fail(t('settings.data.backup.errFormat'));
  if (format > BACKUP_FORMAT) return fail(t('settings.data.backup.errFuture', { format }));

  const L = BACKUP_LIMITS;
  const list = (v: unknown, max: number): unknown[] | null => (Array.isArray(v) ? (v.length > max ? null : v) : []);
  const hostsRaw = list(raw.hosts, L.hosts);
  const accountsRaw = list(raw.accounts, L.accounts);
  const themesRaw = list(raw.customThemes, MAX_CUSTOM_THEMES);
  const dirsRaw = list(raw.ignoredDirs, L.ignoredDirs);
  const wsRaw = list(raw.workspaces, L.workspaces);
  if (!hostsRaw) return fail(t('settings.data.backup.errTooMany', { what: 'hosts' }));
  if (!accountsRaw) return fail(t('settings.data.backup.errTooMany', { what: 'accounts' }));
  if (!themesRaw) return fail(t('settings.data.backup.errTooMany', { what: 'themes' }));
  if (!dirsRaw) return fail(t('settings.data.backup.errTooMany', { what: 'ignoredDirs' }));
  if (!wsRaw) return fail(t('settings.data.backup.errTooMany', { what: 'workspaces' }));
  if (Array.isArray(raw.savedWorkspaces) && raw.savedWorkspaces.length > SAVED_LIMITS.count) return fail(t('settings.data.backup.errTooMany', { what: 'savedWorkspaces' }));
  if (Array.isArray(raw.accountTags) && raw.accountTags.length > TAG_LIMITS.tags) return fail(t('settings.data.backup.errTooMany', { what: 'accountTags' }));
  if (Array.isArray(raw.sshOnlyAccounts) && raw.sshOnlyAccounts.length > SSH_ONLY_LIMITS.count) return fail(t('settings.data.backup.errTooMany', { what: 'sshOnlyAccounts' }));

  let ws: WsResult;
  try { ws = sanitizeWorkspaces(wsRaw, full); } catch { return fail(t('settings.data.backup.errTooMany', { what: 'panes' })); }

  const hosts: Host[] = [];
  const hostIds = new Set<string>();
  let droppedHosts = 0;
  for (const h of hostsRaw) {
    const c = sanitizeHost(h);
    if (!c) { droppedHosts++; continue; }
    while (hostIds.has(c.id)) c.id = uid('h');
    hostIds.add(c.id);
    hosts.push(c);
  }

  const hasSettings = isObj(raw.settings) && Object.keys(raw.settings).length > 0;
  const sections: BackupSections = {
    settings: hasSettings ? clampSettings({ ...(raw.settings as Record<string, unknown>), usageQuery: false, claudeTrustFolder: false, claudeBypass: false, remoteClaude: false }) : null,
    hosts,
    accounts: sanitizeAccounts(accountsRaw),
    customThemes: sanitizeCustomThemes(themesRaw),
    workspaces: ws.workspaces,
    ignoredDirs: dirsRaw.filter((d): d is string => typeof d === 'string').map((d) => d.slice(0, 500)),
  };
  if (typeof raw.activeId === 'string' && ws.workspaces.some((w) => w.id === raw.activeId)) sections.activeId = raw.activeId;
  // Left out by choice, or a file whose settings carry no variable list at all (hand-made or trimmed): either way it brings
  // no values, so an import keeps the ones here.
  if (raw.envExcluded === true || (hasSettings && !Object.hasOwn(raw.settings as object, 'agentEnv'))) sections.envExcluded = true;
  if (Array.isArray(raw.savedWorkspaces)) sections.savedWorkspaces = normalizeSaved(raw.savedWorkspaces, { full });
  if (full) {
    sections.full = true;
    if (Array.isArray(raw.closedTabs)) sections.closedTabs = normalizeClosed(raw.closedTabs, { full: true });
    const tr = parseTrust(raw.trust);
    if (tr) sections.trust = tr;
  }
  // Links to saved entries name the FILE's saved list: one that names no entry in it is dropped (never an entry here).
  const fileSaved = new Set((sections.savedWorkspaces ?? []).map((s) => s.id));
  for (const w of sections.workspaces) if (w.savedId !== undefined && !fileSaved.has(w.savedId)) delete w.savedId;
  if (sections.closedTabs) sections.closedTabs = keepLinks(sections.closedTabs, fileSaved);
  // SSH-only accounts: their own list, never a folder account; never `hasToken` (the token doesn't travel); an id the file
  // also gives a folder account is dropped (one id = one vault entry).
  if (Array.isArray(raw.sshOnlyAccounts)) sections.sshOnlyAccounts = normalizeSshOnly(raw.sshOnlyAccounts, sections.accounts.map((a) => a.id), { keepToken: false });
  // Members only among the file's own Claude accounts, folder or token-only (by their id in the file); the store maps them when applying.
  if (Array.isArray(raw.accountTags)) sections.accountTags = pruneTags(normalizeTags(raw.accountTags, { keepLast: false }), sections.accounts, sections.sshOnlyAccounts ?? []);

  const summary: BackupSummary = {
    hosts: hosts.length, accounts: sections.accounts.length + (sections.sshOnlyAccounts?.length ?? 0), tags: sections.accountTags?.length ?? 0, themes: sections.customThemes.length,
    workspaces: ws.workspaces.length, panes: ws.workspaces.reduce((n, w) => n + w.panes.length, 0),
    saved: sections.savedWorkspaces?.length ?? 0,
    hasSettings: sections.settings !== null, droppedPanes: ws.dropped, droppedHosts,
    hostsWithCommand: hosts.filter((h) => h.command || h.proxyJump).length,
    appVersion: text(raw.appVersion, 30) ?? '?', exportedAt: text(raw.exportedAt, 40) ?? '',
  };
  if (!summary.hasSettings && !summary.hosts && !summary.accounts && !summary.themes && !summary.workspaces && !summary.saved) {
    return fail(t('settings.data.backup.errNothing'));
  }
  return { ok: true, summary, sections };
}

const ACCESS: readonly AgentAccess[] = ['none', 'read', 'ask', 'full'];

/** The trust block of a full file: only known settings (as a list), hosts by a simple id with known values. */
function parseTrust(raw: unknown): TrustBlock | undefined {
  if (!isObj(raw)) return undefined;
  const settings = Array.isArray(raw.settings) ? TRUST_SETTINGS.filter((k) => (raw.settings as unknown[]).includes(k)) : [];
  const hosts: Record<string, HostTrust> = {};
  if (isObj(raw.hosts)) {
    for (const [id, v] of Object.entries(raw.hosts).slice(0, BACKUP_LIMITS.hosts)) {
      if (!goodId(id) || FORBIDDEN_KEYS.has(id) || !isObj(v)) continue;
      const t: HostTrust = {};
      if (ACCESS.includes(v.agentAccess as AgentAccess) && v.agentAccess !== 'none') t.agentAccess = v.agentAccess as AgentAccess;
      if (v.claudeStatus === true) t.claudeStatus = true;
      if (v.claudeShared === true) t.claudeShared = true;
      const args = cleanClaudeArgs(v.claudeArgs);
      if (args) t.claudeArgs = args;
      const logins = cleanClaudeLogins(v.claudeLogins);
      if (logins) t.claudeLogins = logins;
      if (Object.keys(t).length) hosts[id] = t;
    }
  }
  return { settings, hosts };
}

// ---------- import: apply (pure; the store writes the result) ----------

/** Identity of a host destination (`user@host:port`, lower case): what Merge dedupes by and what a saved secret is bound to. */
export const hostKey = (h: Pick<Host, 'host' | 'user' | 'port'>): string => `${(h.user ?? '').toLowerCase()}@${h.host.toLowerCase()}:${h.port ?? 22}`;
const themeSig = (d: ThemeDef): string => JSON.stringify([d.name, d.background, d.foreground, d.cursor, d.selection, d.ansi]);

function emptyReport(mode: BackupReport['mode']): BackupReport {
  return {
    mode, settings: false, hostsAdded: 0, hostsSkipped: 0, accountsAdded: 0, accountsSkipped: 0, tagsAdded: 0, tagsMerged: 0,
    themesAdded: 0, themesSkipped: 0, workspacesAdded: 0, workspacesSkipped: 0, panesAdded: 0,
    savedAdded: 0, savedSkipped: 0,
  };
}

/** File settings over the current ones: `usageQuery`, `mcpExposeLocal`, `claudeTrustFolder`, `claudeBypass` and `remoteClaude` stay as they are; a custom theme that doesn't exist falls back to the built-in one. */
function importedSettings(cur: Settings, imp: Settings, themes: readonly ThemeDef[], themeMap: Map<string, string>, envExcluded = false): Settings {
  // They grant access to data or terminals, or free rein to Claude: only changed by hand (their dialogs or Settings).
  const s = clampSettings({ ...imp, usageQuery: cur.usageQuery, mcpExposeLocal: cur.mcpExposeLocal, claudeTrustFolder: cur.claudeTrustFolder, claudeBypass: cur.claudeBypass, remoteClaude: cur.remoteClaude, hostClickClaude: cur.hostClickClaude, autoRotateRemote: cur.autoRotateRemote, remoteAgentEnv: cur.remoteAgentEnv, newSessionLast: cur.newSessionLast });
  // `newSessionLast`: the New session dialog's last choice names this PC's hosts and accounts: never taken from a file (`cur`'s, or none).
  // Variables: the rows here the file could not hold stay (secret-named ones, and every custom one when it left them out).
  s.agentEnv = restoreEnv(cur.agentEnv, imp.agentEnv, envExcluded);
  const mapped = themeMap.get(s.theme);
  if (mapped) s.theme = mapped;
  if (!hasTheme(s.theme, themes)) s.theme = DEFAULT_THEME;
  return s;
}

function remapPane(p: Pick<Pane, 'ref' | 'kind' | 'spec'>, hostMap: Map<string, string>, accMap: Map<string, string>): void {
  if (p.ref && p.kind === 'ssh' && hostMap.has(p.ref)) p.ref = hostMap.get(p.ref);
  if (p.ref && p.kind === 'agent' && accMap.has(p.ref)) {
    const old = p.ref;
    p.ref = accMap.get(old);
    if (p.spec.env?.ORCHESTRA_ACCOUNT === old) p.spec.env.ORCHESTRA_ACCOUNT = p.ref as string;
  }
}

/**
 * Tags of a file into the current ones. Every member goes through `accMap` (file id -> id here) or is dropped: an unmapped file
 * id could be an unrelated account here. A tag with the same name (case-insensitive) gets the new members at the end of its
 * queue and keeps its policy; another one is added (new id if it collides) while there is room. Then pruned to Claude accounts.
 */
function mergeTags(cur: AccountTag[], incoming: AccountTag[], accMap: Map<string, string>, accounts: Account[], sshOnly: SshOnlyAccount[]): { tags: AccountTag[]; added: number; merged: number; tagMap: Map<string, string> } {
  const tags = clone(cur);
  const tagMap = new Map<string, string>();
  let added = 0, merged = 0;
  for (const tg of incoming) {
    const members = [...new Set(tg.accounts.map((id) => accMap.get(id)).filter((id): id is string => !!id))];
    const same = tags.find((x) => tagNameKey(x.name) === tagNameKey(tg.name));
    if (same) {
      tagMap.set(tg.id, same.id);
      const before = same.accounts.length;
      same.accounts = [...same.accounts, ...members.filter((id) => !same.accounts.includes(id))].slice(0, TAG_LIMITS.members);
      if (same.accounts.length !== before) merged++;
      continue;
    }
    if (tags.length >= TAG_LIMITS.tags) continue;
    const id = tags.some((x) => x.id === tg.id) ? uid('tag') : tg.id;
    tagMap.set(tg.id, id);
    tags.push({ id, name: tg.name, accounts: members.slice(0, TAG_LIMITS.members), policy: tg.policy, ...(tg.rotate === false ? { rotate: false as const } : {}) });
    added++;
  }
  return { tags: pruneTags(tags, accounts, sshOnly), added, merged, tagMap };
}
/** What `mergeBackup` / `replaceFromBackup` return. `hostMap`: file host id -> the id it has now (added, renamed or the existing
 * duplicate), for the hosts section only; the encrypted backup uses it to put each saved secret on the right host. */
export interface BackupResult {
  state: BackupState; report: BackupReport; hostMap: Record<string, string>;
  /** What came from the file (for `finishImport` and the encrypted backup's plan): its tabs, saved and closed tabs (ids in
   *  `state`), the hosts it ADDED here (not already here with the same id and destination), its accounts (file id -> final id)
   *  and the ones it added. */
  origin: ImportOrigin;
}
export interface ImportOrigin {
  workspaces: string[]; saved: string[]; closed: string[];
  addedHosts: string[];
  accMap: Record<string, string>;
  addedAccounts: string[];
}

interface MapCtx {
  hostMap: Map<string, string>; accMap: Map<string, string>; tagMap: Map<string, string>;
  state: BackupState; now: number;
}

/**
 * The full fields of a pane that came from a file, onto this computer's ids: its tag through the tags applied, its remote
 * account through the accounts applied (the server's own login names none), its host only if the hosts section mapped it, its
 * conversation only with its account mapped. Anything that does not map is dropped (a file id could be an unrelated id here):
 * a remote pane without a mapped host or account becomes a plain SSH pane. `live`: a tab's pane (its conversation becomes
 * `lastSession` with the account folder here); otherwise a saved or closed tab's pane (keeps `session`; its remote part gets
 * the destination of its host here).
 */
function mapFull(p: FilePane | SavedPane, c: MapCtx, live: boolean): void {
  if (p.tagId) { const to = c.tagMap.get(p.tagId); if (to) p.tagId = to; else delete p.tagId; }
  const hosts = new Set(c.hostMap.values());
  const accs = new Set(c.accMap.values());
  if (p.remote) {
    const acc = isServerLogin(p.remote.accountId) ? p.remote.accountId : c.accMap.get(p.remote.accountId);
    const host = p.ref && hosts.has(p.ref) ? c.state.hosts.find((h) => h.id === p.ref) : undefined;
    if (!acc || !host) { stripRemote(p); }
    else {
      // The mark of the account's own login names the same account: it follows the remap (or goes, if it named another).
      if (p.remote.loginOf !== undefined) { if (p.remote.loginOf === p.remote.accountId && !isServerLogin(acc)) p.remote.loginOf = acc; else delete p.remote.loginOf; }
      p.remote.accountId = acc;
      if (!live) (p as SavedPane).remote!.dest = destinationKey(host);
    }
  }
  const session = (p as { session?: string }).session;
  if (live && 'session' in p) delete (p as FilePane).session;
  if (session && p.kind === 'agent' && p.ref && accs.has(p.ref)) {
    const a = c.state.accounts.find((x) => x.id === p.ref);
    if (live && a) (p as Pane).lastSession = { id: session, dir: a.dir, since: c.now };
  } else if (!live) delete (p as SavedPane).session;
}

/** A remote pane from a file that can't stay one: a plain SSH pane of its host (as a plain backup brings it). */
function stripRemote(p: FilePane | SavedPane): void {
  delete p.remote;
  delete p.tagId;
  delete p.sleep;
  p.icon = 'server';
}

const savedIds = (list: readonly { id: string }[] | undefined): Set<string> => new Set((list ?? []).map((s) => s.id));

/** Merge: adds what isn't there (dedupe by id, then by destination/folder), with new ids on collisions. Doesn't mutate `current` or `backup`. */
export function mergeBackup(current: BackupState, backup: BackupSections, picks: BackupPicks): BackupResult {
  const state = clone(current);
  const src = clone(backup);
  const report = emptyReport('merge');
  const fileWs: string[] = [];
  const ctx = (): MapCtx => ({ hostMap, accMap, tagMap, state, now: Date.now() });
  const hostMap = new Map<string, string>();
  const accMap = new Map<string, string>();
  const themeMap = new Map<string, string>();
  let tagMap = new Map<string, string>();
  /** Hosts this merge adds (their `claudeAccount` names the file's ids). */
  const addedHosts: Host[] = [];

  if (picks.hosts) {
    const byId = new Map(state.hosts.map((h) => [h.id, h]));
    const byKey = new Map(state.hosts.map((h) => [hostKey(h), h]));
    for (const h of src.hosts) {
      const same = byId.get(h.id);
      const dupe = (same && hostKey(same) === hostKey(h) ? same : undefined) ?? byKey.get(hostKey(h));
      if (dupe) { hostMap.set(h.id, dupe.id); report.hostsSkipped++; continue; }
      const oldId = h.id;
      if (byId.has(h.id)) h.id = uid('h');
      hostMap.set(oldId, h.id);
      h.agentAccess = 'none'; // an added host was never granted anything here (importedAccess)
      state.hosts.push(h); byId.set(h.id, h); byKey.set(hostKey(h), h);
      addedHosts.push(h);
      report.hostsAdded++;
    }
  }

  if (picks.accounts) {
    const byId = new Map(state.accounts.map((a) => [a.id, a]));
    const byDir = new Map(state.accounts.map((a) => [`${providerOf(a)}|${normDir(a.dir)}`, a]));
    // Ids of the SSH-only accounts here, as vault names: a folder account from the file never takes one (it would share
    // that account's `claude-token:` entry).
    const sshHere = new Set((state.sshOnlyAccounts ?? []).map((a) => idKey(a.id)));
    const addedAccounts: Account[] = [];
    for (const a of src.accounts) {
      const p = providerOf(a);
      const same = byId.get(a.id);
      let dupe = (same && normDir(same.dir) === normDir(a.dir) ? same : undefined) ?? byDir.get(`${p}|${normDir(a.dir)}`);
      // The "default" account of another machine (another user path) is the one already here, not a second default one.
      if (!dupe && a.isDefault) dupe = state.accounts.find((x) => x.isDefault && providerOf(x) === p);
      if (dupe) { accMap.set(a.id, dupe.id); report.accountsSkipped++; continue; }
      const oldId = a.id;
      // Compared as vault names (Credential Manager ignores case): `ACC-x` from a file is not a new account next to `acc-x`
      // here, or the two would share one `claude-token:` entry.
      if ([...byId.keys()].some((k) => idKey(k) === idKey(a.id)) || sshHere.has(idKey(a.id))) a.id = freeId([...byId.keys(), ...sshHere], () => uid('acc'));
      accMap.set(oldId, a.id);
      state.accounts.push(a); byId.set(a.id, a); byDir.set(`${p}|${normDir(a.dir)}`, a);
      addedAccounts.push(a);
      report.accountsAdded++;
    }
    const have = new Set(state.ignoredDirs.map(normDir));
    for (const d of src.ignoredDirs) if (!have.has(normDir(d))) { state.ignoredDirs.push(d); have.add(normDir(d)); }
    // SSH-only accounts: by id only (there is no folder to compare). Same id as one here = the same account (skipped); an id
    // a folder account uses here gets a new one. Never `hasToken`: the token is pasted on this computer.
    const sshOnly = state.sshOnlyAccounts ?? [];
    const sshIds = new Set(sshOnly.map((a) => idKey(a.id)));
    const addedSsh = new Set<string>();
    for (const a of src.sshOnlyAccounts ?? []) {
      // The same account (same id here, as a vault name): its tag memberships and host defaults point at the one here.
      const here = sshOnly.find((x) => idKey(x.id) === idKey(a.id));
      if (here) { accMap.set(a.id, here.id); report.accountsSkipped++; continue; }
      if (sshOnly.length >= SSH_ONLY_LIMITS.count) { report.accountsSkipped++; continue; }
      const used = [...state.accounts.map((x) => x.id), ...sshOnly.map((x) => x.id)];
      const id = used.some((x) => idKey(x) === idKey(a.id)) ? freeId(used, () => uid('acc')) : a.id;
      accMap.set(a.id, id);
      sshOnly.push({ id, name: a.name, color: a.color, provider: 'claude', sshOnly: true, ...(a.sameAs ? { sameAs: a.sameAs } : {}) });
      addedSsh.add(id);
      sshIds.add(idKey(id));
      report.accountsAdded++;
    }
    // Subscription links of the accounts this merge adds name the file's ids. A link is kept only between two accounts this
    // merge ADDS (mapped like tag members): a file must not tie one of its accounts to one already here (a shared limit mark
    // would let it mark yours as limited). An account that was already here keeps its own link (the file's is ignored).
    const added = new Set([...addedAccounts.map((a) => a.id), ...addedSsh]);
    const addedMap = new Map([...accMap].filter(([, to]) => added.has(to)));
    for (const a of addedAccounts) { const m = remapSameAs(a, addedMap); if (m.sameAs) a.sameAs = m.sameAs; else delete a.sameAs; }
    for (let i = 0; i < sshOnly.length; i++) if (addedSsh.has(sshOnly[i].id)) sshOnly[i] = remapSameAs(sshOnly[i], addedMap);
    if (sshOnly.length) state.sshOnlyAccounts = sshOnly;
    if (src.accountTags?.length) {
      const m = mergeTags(state.accountTags ?? [], src.accountTags, accMap, state.accounts, state.sshOnlyAccounts ?? []);
      state.accountTags = m.tags;
      tagMap = m.tagMap;
      report.tagsAdded = m.added;
      report.tagsMerged = m.merged;
    }
  }

  if (picks.themes) {
    const sigs = new Map(state.customThemes.map((d) => [themeSig(d), d.id]));
    const fresh: ThemeDef[] = [];
    for (const d of src.customThemes) {
      const dupId = sigs.get(themeSig(d));
      if (dupId) { themeMap.set(d.id, dupId); report.themesSkipped++; continue; }
      fresh.push(d);
    }
    const room = Math.max(0, MAX_CUSTOM_THEMES - state.customThemes.length);
    const take = fresh.slice(0, room);
    const named = withUniqueIds(take, state.customThemes);
    take.forEach((d, i) => themeMap.set(d.id, named[i].id));
    state.customThemes.push(...named);
    report.themesAdded = named.length;
    report.themesSkipped += fresh.length - take.length;
  }

  if (picks.workspaces) {
    const wsIds = new Set(state.workspaces.map((w) => w.id));
    const paneIds = new Set(state.workspaces.flatMap((w) => w.panes.map((p) => p.id)));
    for (const w of src.workspaces) {
      const same = state.workspaces.find((x) => x.id === w.id);
      if (same && same.name === w.name) { report.workspacesSkipped++; continue; }
      if (wsIds.has(w.id)) w.id = uid('ws');
      wsIds.add(w.id);
      const renamed = new Map<string, string>();
      for (const p of w.panes) {
        if (paneIds.has(p.id)) { const n = uid('t'); renamed.set(p.id, n); p.id = n; }
        paneIds.add(p.id);
        remapPane(p, hostMap, accMap);
        if (src.full) mapFull(p, ctx(), true);
      }
      if (w.focusId && renamed.has(w.focusId)) w.focusId = renamed.get(w.focusId);
      state.workspaces.push(w);
      fileWs.push(w.id);
      report.workspacesAdded++;
      report.panesAdded += w.panes.length;
    }
    /** File saved id -> the entry this merge added for it. A link to an entry that was skipped (one already here) is dropped. */
    let savedMap = new Map<string, string>();
    if (src.savedWorkspaces?.length) {
      for (const s of src.savedWorkspaces) for (const p of s.panes) { remapPane(p, hostMap, accMap); if (src.full) mapFull(p, ctx(), false); }
      const m = mergeSaved(state.savedWorkspaces ?? [], src.savedWorkspaces);
      state.savedWorkspaces = m.list;
      savedMap = m.addedIds;
      report.savedAdded = m.added;
      report.savedSkipped = m.skipped;
    }
    for (const w of state.workspaces) {
      if (!fileWs.includes(w.id) || w.savedId === undefined) continue;
      const to = savedMap.get(w.savedId);
      if (to) w.savedId = to; else delete w.savedId;
    }
    if (src.full && src.closedTabs?.length) {
      let list = state.closedTabs ?? [];
      const have = savedIds(list);
      // Oldest first, so the file's newest ends up first; a tab id already here is the same closed tab (skipped).
      for (const c of [...src.closedTabs].reverse()) {
        if (have.has(c.id)) continue;
        for (const p of c.panes) { remapPane(p, hostMap, accMap); mapFull(p, ctx(), false); }
        // Its link names the file's saved tabs: followed only to an entry this merge added.
        const { savedId: fileLink, ...rest } = c;
        const to = fileLink ? savedMap.get(fileLink) : undefined;
        list = pushClosed(list, to ? { ...rest, savedId: to } : rest).list;
      }
      state.closedTabs = list;
    }
  }

  if (picks.settings && src.settings) {
    state.settings = importedSettings(current.settings, src.settings, state.customThemes, themeMap, src.envExcluded === true);
    report.settings = true;
  } else if (!hasTheme(state.settings.theme, state.customThemes)) {
    state.settings = { ...state.settings, theme: DEFAULT_THEME };
  }
  // A new host's default names the file's ids: mapped through the accounts and tags just merged, or dropped (without the
  // accounts section nothing is mapped: a file id could be an unrelated account here). Then every host is checked again.
  for (const h of addedHosts) {
    const d = h.claudeAccount;
    if (!d) continue;
    if ('server' in d) continue; // the server's own login names no id here: kept as it is (no token, no account)
    const to = !picks.accounts ? undefined : 'tag' in d ? tagMap.get(d.tag) : accMap.get(d.account);
    if (to) h.claudeAccount = 'tag' in d ? { tag: to } : { account: to }; else delete h.claudeAccount;
  }
  state.hosts = pruneHostDefaults(state);
  pruneLinks(state);
  const before = { saved: savedIds(current.savedWorkspaces), closed: savedIds(current.closedTabs) };
  const accHere = new Set([...current.accounts.map((a) => idKey(a.id)), ...(current.sshOnlyAccounts ?? []).map((a) => idKey(a.id))]);
  const origin: ImportOrigin = {
    workspaces: fileWs,
    saved: (state.savedWorkspaces ?? []).filter((s) => !before.saved.has(s.id)).map((s) => s.id),
    closed: (state.closedTabs ?? []).filter((c) => !before.closed.has(c.id)).map((c) => c.id),
    addedHosts: addedHosts.map((h) => h.id),
    accMap: Object.fromEntries(accMap),
    addedAccounts: [...new Set(accMap.values())].filter((id) => !accHere.has(idKey(id))),
  };
  return { state, report, hostMap: Object.fromEntries(hostMap), origin };
}

/** Replaces the checked sections with the file's (the rest stays the same). Doesn't mutate `current` or `backup`. */
export function replaceFromBackup(current: BackupState, backup: BackupSections, picks: BackupPicks): BackupResult {
  const state = clone(current);
  const src = clone(backup);
  const report = emptyReport('replace');

  /** Hosts of the file that were already here (same id, destination, jump and access method): file host id -> the old one. */
  const sameHost = new Map<string, Host>();
  if (picks.hosts) {
    const old = new Map(current.hosts.map((h) => [h.id, h]));
    // If the host was already there with the same destination, jump host and access method, its saved secret (in the vault, under
    // that id) is still valid, and so is its agent access. Not otherwise: a file reusing a host id must not send this host's password
    // to its server, nor to a jump host it adds (the askpass answers any password prompt of that ssh), nor keep agents' access to it.
    state.hosts = src.hosts.map((h) => {
      const prev = old.get(h.id);
      h.agentAccess = importedAccess(prev, h);
      const d = hostEditDrops(prev, h); // same rule as editing the host by hand (another key file: not its passphrase)
      if (prev && !d.destination) {
        if (prev.hasPassword && !d.password) h.hasPassword = true;
        if (prev.hasPassphrase && !d.passphrase) h.hasPassphrase = true;
        // The accounts signed in on that same server stay so (a file never brings them; dropping them here would make those
        // panes fail closed at their next launch). Their ids are this computer's: the store unlists any the replace dropped.
        if (prev.claudeLogins?.length) h.claudeLogins = [...prev.claudeLogins];
        if (prev.claudeLoginsReady?.length) h.claudeLoginsReady = [...prev.claudeLoginsReady];
        sameHost.set(h.id, prev);
      }
      return h;
    });
    report.hostsAdded = state.hosts.length;
  }
  /** File account id -> its id after this restore (folder and token-only). An id that is not here was not applied. */
  const accMap = new Map<string, string>();
  let fileTagsApplied = false;
  if (picks.accounts) {
    // Each list is replaced only when the file brings some: a file with only SSH-only accounts keeps the folder accounts
    // (and their tags and ignored folders), and one without SSH-only accounts (or an older file) keeps the current ones.
    const replaceLocal = src.accounts.length > 0 || !src.sshOnlyAccounts?.length;
    const cur = current.sshOnlyAccounts ?? [];
    let ssh: SshOnlyAccount[] = cur;
    /** Where each file SSH-only account sits in `ssh` (file index -> position), when it made it under the cap. */
    const fileSshAt = new Map<number, number>();
    if (src.sshOnlyAccounts?.length) {
      // The flag stays only for an id that already held a token here AS AN SSH-ONLY account; a file id that a folder
      // account uses here gets a new one (that vault entry is the folder account's, even if this restore drops it).
      const sshHad = new Set(cur.filter((a) => a.hasToken).map((a) => idKey(a.id)));
      const fileSsh = reIdAgainst(src.sshOnlyAccounts, current.accounts.map((a) => a.id), () => uid('acc'))
        .map((a) => (sshHad.has(idKey(a.id)) ? { ...a, hasToken: true } : a));
      // A restore never deletes a token: the SSH-only accounts here that hold one and aren't in the file stay.
      // They go first, so the cap (100) never drops one of them (that would leave its token without a card).
      const inFile = new Set(fileSsh.map((a) => idKey(a.id)));
      // So do the ones a host here signs in with their own login (plan F6.1): dropping one would leave its login on that
      // server with no card to sign it out.
      const named = new Set((current.hosts ?? []).flatMap((h) => h.claudeLogins ?? []).map(idKey));
      const keep = cur.filter((a) => (a.hasToken || named.has(idKey(a.id))) && !inFile.has(idKey(a.id)));
      const room = Math.max(0, SSH_ONLY_LIMITS.count - keep.length);
      ssh = [...keep, ...fileSsh.slice(0, room)];
      for (let i = 0; i < Math.min(room, fileSsh.length); i++) fileSshAt.set(i, keep.length + i);
    }
    if (replaceLocal) {
      // Same id as an account that already holds a token here: its vault entry (`claude-token:<id>`) is still valid.
      const hadToken = new Set(current.accounts.filter((a) => a.hasToken).map((a) => idKey(a.id)));
      // A folder account never takes an SSH-only account's id (as a vault name): it gets a new one.
      const sshKeys = new Set(ssh.map((a) => idKey(a.id)));
      const taken = [...src.accounts.map((a) => a.id), ...ssh.map((a) => a.id)];
      state.accounts = src.accounts.map((a) => {
        if (sshKeys.has(idKey(a.id))) { const id = freeId(taken, () => uid('acc')); taken.push(id); return { ...a, id, hasToken: undefined }; }
        return hadToken.has(idKey(a.id)) && providerOf(a) === 'claude' ? { ...a, hasToken: true } : a;
      }).map((a) => {
        if (a.hasToken === undefined) delete a.hasToken;
        // The same account here (same id, kind and folder): the variables the file could not hold stay (restoreEnv).
        // By id first, else by kind and folder (a file account can carry another id for the same folder).
        const sameDir = (x: Account) => providerOf(x) === providerOf(a) && normDir(x.dir) === normDir(a.dir);
        const here = current.accounts.find((x) => x.id === a.id && sameDir(x)) ?? current.accounts.find(sameDir);
        if (here) { const env = restoreEnv(here.env, a.env, src.envExcluded === true); if (env.length) a.env = env; else delete a.env; }
        return a;
      });
      src.accounts.forEach((a, i) => accMap.set(a.id, state.accounts[i].id)); // same order; re-IDed ones map to their new id
      state.ignoredDirs = src.ignoredDirs;
      report.accountsAdded = src.accounts.length;
    }
    state.sshOnlyAccounts = reIdAgainst(ssh, state.accounts.map((a) => a.id), () => uid('acc')); // same order as `ssh`
    for (const [i, at] of fileSshAt) accMap.set(src.sshOnlyAccounts![i].id, state.sshOnlyAccounts[at].id);
    // The file's subscription links name the file's ids: every one goes through the same map as tag members (or is dropped).
    // Accounts that stayed from here keep their own.
    if (replaceLocal) state.accounts = state.accounts.map((a) => remapSameAs(a, accMap));
    for (const at of fileSshAt.values()) state.sshOnlyAccounts[at] = remapSameAs(state.sshOnlyAccounts[at], accMap);
    if (replaceLocal) {
      // The file's tags, every member mapped through `accMap` (a member id that is not one of the file's accounts, or one
      // that was re-IDed, must never land on an account here that happens to have that id). A file without tags (older
      // Orchestra) keeps the current ones, with only the members that still exist.
      const fileTags = src.accountTags?.map((tg) => ({ ...tg, accounts: tg.accounts.map((id) => accMap.get(id)).filter((id): id is string => !!id) }));
      fileTagsApplied = !!fileTags;
      state.accountTags = pruneTags(fileTags ?? current.accountTags ?? [], state.accounts, state.sshOnlyAccounts);
      report.tagsAdded = src.accountTags?.length ?? 0;
    } else {
      state.accountTags = pruneTags(state.accountTags ?? [], state.accounts, state.sshOnlyAccounts);
    }
    report.accountsAdded += src.sshOnlyAccounts?.length ?? 0;
  }
  if (picks.hosts) {
    // The file's hosts name the file's ids: an account goes through `accMap` and a tag counts only when the file's tags were
    // applied; anything else is dropped. Without the accounts section, a host that was already here keeps its own default.
    for (const h of state.hosts) {
      const d = h.claudeAccount;
      delete h.claudeAccount;
      let to: HostClaude | undefined;
      if (d && 'server' in d) to = d; // names no id: kept
      else if (picks.accounts && d) to = 'tag' in d ? (fileTagsApplied ? d : undefined) : accMap.has(d.account) ? { account: accMap.get(d.account)! } : undefined;
      else if (!picks.accounts) to = sameHost.get(h.id)?.claudeAccount;
      if (to) h.claudeAccount = to;
    }
  }
  state.hosts = pruneHostDefaults(state);
  pruneLinks(state);
  if (picks.themes) {
    state.customThemes = src.customThemes;
    report.themesAdded = src.customThemes.length;
  }
  const hostMap: Record<string, string> = picks.hosts ? Object.fromEntries(state.hosts.map((h) => [h.id, h.id])) : {};
  const tagMap = new Map(fileTagsApplied ? (src.accountTags ?? []).map((tg) => [tg.id, tg.id] as const) : []);
  const ctx: MapCtx = { hostMap: new Map(Object.entries(hostMap)), accMap, tagMap, state, now: Date.now() };
  const origin: ImportOrigin = {
    workspaces: [], saved: [], closed: [],
    addedHosts: picks.hosts ? state.hosts.filter((h) => !sameHost.has(h.id)).map((h) => h.id) : [],
    accMap: Object.fromEntries(accMap),
    addedAccounts: [...accMap.values()],
  };
  /** The saved list this restore ends with comes from the file (same ids) only when the file has one: links survive then. */
  const fileSaved = new Set(picks.workspaces && src.savedWorkspaces ? src.savedWorkspaces.map((s) => s.id) : []);
  if (picks.workspaces && src.workspaces.length) {
    if (src.full) for (const w of src.workspaces) for (const p of w.panes) mapFull(p, ctx, true);
    for (const w of src.workspaces) if (w.savedId !== undefined && !fileSaved.has(w.savedId)) delete w.savedId;
    state.workspaces = src.workspaces;
    state.activeId = src.activeId ?? src.workspaces[0].id;
    origin.workspaces = src.workspaces.map((w) => w.id);
    report.workspacesAdded = src.workspaces.length;
    report.panesAdded = src.workspaces.reduce((n, w) => n + w.panes.length, 0);
  }
  if (picks.workspaces && src.savedWorkspaces) {
    if (src.full) for (const s of src.savedWorkspaces) for (const p of s.panes) mapFull(p, ctx, false);
    state.savedWorkspaces = src.savedWorkspaces;
    origin.saved = src.savedWorkspaces.map((s) => s.id);
    report.savedAdded = src.savedWorkspaces.length;
  }
  if (picks.workspaces && src.full && src.closedTabs) {
    // Their links name the file's saved tabs: kept when that list is the one restored (same ids), dropped otherwise.
    for (const c of src.closedTabs) { if (c.savedId !== undefined && !fileSaved.has(c.savedId)) delete c.savedId; for (const p of c.panes) mapFull(p, ctx, false); }
    state.closedTabs = src.closedTabs;
    origin.closed = src.closedTabs.map((c) => c.id);
  }
  if (picks.settings && src.settings) {
    state.settings = importedSettings(current.settings, src.settings, state.customThemes, new Map(), src.envExcluded === true);
    report.settings = true;
  } else if (!hasTheme(state.settings.theme, state.customThemes)) {
    state.settings = { ...state.settings, theme: DEFAULT_THEME };
  }
  return { state, report, hostMap, origin };
}

/** Closed tabs whose link names an entry outside `ids` lose it. */
function keepLinks(list: ClosedTab[], ids: ReadonlySet<string>): ClosedTab[] {
  return list.map((c) => { if (c.savedId === undefined || ids.has(c.savedId)) return c; const o = { ...c }; delete o.savedId; return o; });
}

/** Subscription links that name no Claude account of `st` (or the account itself) are dropped, in both lists. */
function pruneLinks(st: BackupState): void {
  const ids = [...st.accounts.filter((a) => providerOf(a) === 'claude').map((a) => a.id), ...(st.sshOnlyAccounts ?? []).map((a) => a.id)];
  st.accounts = pruneSameAs(st.accounts, ids).map((a) => { if (a.sameAs !== undefined && providerOf(a) !== 'claude') { const o = { ...a }; delete o.sameAs; return o; } return a; });
  if (st.sshOnlyAccounts) st.sshOnlyAccounts = pruneSameAs(st.sshOnlyAccounts, ids);
}

/** Hosts whose default names a tag or a Claude account (folder or token-only) that is not in `st` lose it (back to automatic). */
export function pruneHostDefaults(st: Pick<BackupState, 'hosts' | 'accounts' | 'accountTags' | 'sshOnlyAccounts'>): Host[] {
  const tagIds = new Set((st.accountTags ?? []).map((x) => x.id));
  const accIds = new Set([...st.accounts.filter((a) => providerOf(a) === 'claude').map((a) => a.id), ...(st.sshOnlyAccounts ?? []).map((a) => a.id)]);
  return st.hosts.map((h) => {
    const d = pruneHostClaude(h.claudeAccount, tagIds, accIds);
    if (d === h.claudeAccount) return h;
    const out = { ...h };
    delete out.claudeAccount;
    return out;
  });
}

/** Is there anything to apply with these checkboxes? (the button is disabled otherwise). */
export function anyPicked(sections: BackupSections, picks: BackupPicks): boolean {
  return (picks.settings && !!sections.settings) || (picks.hosts && sections.hosts.length > 0) || (picks.accounts && (sections.accounts.length > 0 || (sections.sshOnlyAccounts?.length ?? 0) > 0))
    || (picks.themes && sections.customThemes.length > 0) || (picks.workspaces && (sections.workspaces.length > 0 || (sections.savedWorkspaces?.length ?? 0) > 0));
}
