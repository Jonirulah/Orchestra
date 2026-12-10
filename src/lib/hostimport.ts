// Importing hosts: from ~/.ssh/config (a checkbox per host, into a folder) and from a JSON file (Orchestra's own "Export
// hosts", Whip's `whip-ssh-servers` and Agentrium's `agentrium-ssh-servers`). Pure module (no Svelte or Tauri): tested with
// node --test.
//
// A hosts file is DATA from anywhere: every row goes through the backup validator (backup.ts `sanitizeHost`) with an
// allowlist of fields, so it never brings an id, agent access, Claude status, a host default, vault flags or a secret. A new
// host may bring what "Export hosts" writes (a remote command, tmux, forwards…: the dialog warns about the ones that run
// something on connect). Updating an existing host is opt-in per row and only changes its address, login and notes, never what
// runs on connect; the store saves it through `saveHost`, which drops the saved secrets and agent access of a host whose
// destination changes (hostgrants.ts).
import { sanitizeHost, BACKUP_LIMITS, MAX_BACKUP_BYTES } from './backup.ts';
import { cleanFolderPath } from './folderpath.ts';
import { compareNames, folderOf } from './hostview.ts';
import { sameDestination } from './hostgrants.ts';
import type { Host } from './model.ts';

// ---------- ~/.ssh/config ----------

/** One concrete `Host` of ~/.ssh/config, resolved by Rust (sshcfg.rs). Rust sends `null` for a missing value. */
export interface SshConfigEntry {
  alias: string; hostname?: string | null; user?: string | null; port?: number | null; identityFile?: string | null;
  proxyJump?: string | null; proxyCommand?: string | null; identityExists?: boolean;
}

/** Default target folder of the import dialog. */
export const IMPORT_FOLDER = 'Imported';

/** The host a config entry becomes. With a ProxyCommand the alias itself is the destination, so the system `ssh` keeps applying
 *  the config (Orchestra can't pass a ProxyCommand). A key file forces key authentication only if it exists on this computer:
 *  an `IdentityFile` that is missing (typical in a `Host *`) would break a host that logs in with the agent. null = not a
 *  valid destination. */
export function hostFromConfig(c: SshConfigEntry, folder: string): Host | null {
  const proxyCmd = !!c.proxyCommand?.trim();
  const raw: Record<string, unknown> = {
    name: c.alias,
    host: proxyCmd ? c.alias : c.hostname || c.alias,
    user: c.user ?? undefined,
    port: c.port ?? undefined,
    proxyJump: proxyCmd ? undefined : c.proxyJump ?? undefined,
    group: folder,
  };
  if (c.identityFile && c.identityExists) { raw.identityFile = c.identityFile; raw.authMethod = 'key'; }
  return sanitizeHost(raw);
}

export interface ConfigRow {
  alias: string;
  /** `user@host:port` (or the alias when a ProxyCommand reaches it). */
  target: string;
  /** Already a saved host: same name, or same destination. Starts unticked. */
  saved: boolean;
  /** Reached through a ProxyJump or ProxyCommand. */
  proxy: boolean;
  /** The host it would become (null = not importable: an option-looking or invalid destination). */
  host: Host | null;
}

/** Rows of the import dialog, in the config's order. */
export function configRows(cfg: readonly SshConfigEntry[], hosts: readonly Host[], folder = IMPORT_FOLDER): ConfigRow[] {
  return cfg.map((c) => {
    const host = hostFromConfig(c, folder);
    const saved = hosts.some((h) => compareNames(h.name, c.alias) === 0 || (!!host && sameDestination(h, host)));
    const target = host ? `${host.user ? `${host.user}@` : ''}${host.host}${host.port ? `:${host.port}` : ''}` : c.alias;
    return { alias: c.alias, target, saved, proxy: !!(c.proxyJump?.trim() || c.proxyCommand?.trim()), host };
  });
}

/** Hosts to add for the ticked aliases, into `folder` (cleaned; '' = no folder). Each gets a fresh id. */
export function importConfig(cfg: readonly SshConfigEntry[], picked: ReadonlySet<string>, folder: string): Host[] {
  const f = cleanFolderPath(folder);
  return cfg.filter((c) => picked.has(c.alias)).map((c) => hostFromConfig(c, f)).filter((h): h is Host => !!h);
}

// ---------- hosts file (JSON) ----------

export type HostsFormat = 'orchestra' | 'whip' | 'agentrium';

export interface ImportRow {
  /** What the row is called in the dialog and in errors (its name, or its destination). */
  label: string;
  /** The validated host, with a fresh id. */
  host: Host;
  /** The existing host it would update (same folder and name), if exactly one matches. */
  matchId?: string;
  /** Brings something that runs or connects on its own: a remote command, tmux, a ProxyJump, port forwards, server metrics, or
   *  trust-on-first-use for the host key. */
  runs: boolean;
}

export interface HostsFilePlan {
  format: HostsFormat;
  rows: ImportRow[];
  /** Rows that could not be imported, as "label: why" (why is an i18n key the dialog translates). */
  errors: { label: string; key: 'invalid' | 'ambiguous' | 'tooMany' }[];
}

export type ParseHostsResult = { ok: true; plan: HostsFilePlan } | { ok: false; key: 'empty' | 'tooBig' | 'json' | 'format' };

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);
const str = (v: unknown): string | undefined => (typeof v === 'string' ? v : undefined);

/** The fields a NEW host may take from a file (what "Export hosts" writes, minus anything local or granted). */
function orchestraRaw(r: Record<string, unknown>): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const k of ['name', 'group', 'tags', 'color', 'host', 'user', 'port', 'authMethod', 'identityFile', 'hostKeyPolicy', 'proxyJump',
    'command', 'tmux', 'remoteMetrics', 'forwards', 'claudeDir', 'notes'] as const) if (r[k] !== undefined) out[k] = r[k];
  return out;
}

/** A Whip / Agentrium server row: name, folder, host, port, username, auth (password | key | default), identity_file, notes.
 *  A `password` field (if any) is never read. */
function whipRaw(r: Record<string, unknown>): Record<string, unknown> {
  const auth = str(r.auth);
  const out: Record<string, unknown> = {
    name: r.name, group: r.folder, host: r.host, port: r.port, user: r.username ?? undefined, notes: r.notes,
    authMethod: auth === 'key' ? 'key' : auth === 'password' ? 'password' : 'agent',
  };
  if (auth === 'key' && r.identity_file) out.identityFile = r.identity_file;
  return out;
}

const matchKey = (h: Pick<Host, 'name' | 'group'>): string => `${folderOf(h).toLowerCase()}\u0000${h.name.trim().toLowerCase()}`;

/**
 * Reads a hosts file (touching nothing). Rows are validated one by one: a bad one is an error, the rest still import. A row
 * whose folder and name (both non-empty name, case-insensitive) match exactly ONE existing host may update it; several matches
 * = ambiguous (error). New hosts beyond the backup cap (500 hosts in all) are errors too, so a later full backup still loads.
 */
export function parseHostsFile(input: string, existing: readonly Host[]): ParseHostsResult {
  if (typeof input !== 'string' || !input.trim()) return { ok: false, key: 'empty' };
  if (new TextEncoder().encode(input).length > MAX_BACKUP_BYTES) return { ok: false, key: 'tooBig' };
  let raw: unknown;
  try { raw = JSON.parse(input); } catch { return { ok: false, key: 'json' }; }
  if (!isObj(raw)) return { ok: false, key: 'format' };
  let format: HostsFormat;
  let list: unknown;
  if (raw.orchestraHosts === 1 && Array.isArray(raw.hosts)) { format = 'orchestra'; list = raw.hosts; }
  else if ((raw.format === 'whip-ssh-servers' || raw.format === 'agentrium-ssh-servers') && raw.version === 1 && Array.isArray(raw.servers)) {
    format = raw.format === 'whip-ssh-servers' ? 'whip' : 'agentrium';
    list = raw.servers;
  } else return { ok: false, key: 'format' };
  const items = list as unknown[];
  if (items.length > BACKUP_LIMITS.hosts) return { ok: false, key: 'tooBig' };
  const byKey = new Map<string, Host[]>();
  for (const h of existing) if (h.name.trim()) byKey.set(matchKey(h), [...(byKey.get(matchKey(h)) ?? []), h]);
  const plan: HostsFilePlan = { format, rows: [], errors: [] };
  let room = BACKUP_LIMITS.hosts - existing.length;
  for (const item of items) {
    const r = isObj(item) ? item : {};
    const label = (str(r.name)?.trim() || str(r.host)?.trim() || '?').slice(0, 100);
    const host = sanitizeHost(format === 'orchestra' ? orchestraRaw(r) : whipRaw(r));
    if (!host) { plan.errors.push({ label, key: 'invalid' }); continue; }
    const matches = host.name.trim() ? byKey.get(matchKey(host)) ?? [] : [];
    if (matches.length > 1) { plan.errors.push({ label, key: 'ambiguous' }); continue; }
    if (!matches.length) {
      if (room <= 0) { plan.errors.push({ label, key: 'tooMany' }); continue; }
      room--;
    }
    const runs = !!(host.command || host.tmux || host.proxyJump || host.forwards?.length || host.remoteMetrics || host.hostKeyPolicy === 'accept-new');
    plan.rows.push({ label, host, ...(matches.length ? { matchId: matches[0].id } : {}), runs });
  }
  return { ok: true, plan };
}

/** What an update takes from the file: address, login and notes. Everything else stays as it is here (its id, color, tags,
 *  forwards, remote command, tmux, host-key policy, metrics, Claude settings; secrets and access are `saveHost`'s business). */
export function updatedHost(cur: Host, file: Host): Host {
  // The access method only follows the file when the address changes too: a format without one (Whip's `default`) must not
  // turn a password host into an agent one (which would drop its saved password) at the same address.
  const moved = cur.host !== file.host || (cur.user ?? '') !== (file.user ?? '') || (cur.port ?? 0) !== (file.port ?? 0) || (cur.proxyJump ?? '') !== (file.proxyJump ?? '');
  const next: Host = { ...cur, host: file.host, authMethod: moved ? file.authMethod : cur.authMethod };
  // Same address: the key file stays with the access method it belongs to.
  for (const k of moved ? ['user', 'port', 'identityFile', 'proxyJump'] as const : ['user', 'port', 'proxyJump'] as const) {
    if (file[k] !== undefined) (next as unknown as Record<string, unknown>)[k] = file[k]; else delete next[k];
  }
  if (file.notes !== undefined) next.notes = file.notes;
  return next;
}

/** Does an update change anything? (rows that wouldn't are not offered as updates). */
export function changesHost(cur: Host, file: Host): boolean {
  return JSON.stringify(updatedHost(cur, file)) !== JSON.stringify(cur);
}
