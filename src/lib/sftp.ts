// SFTP file browser: pure logic (remote paths, sorting, filter, formats, name clashes and the transfer
// queue). No Svelte or Tauri: tested with node --test (sftp.test.ts). The protocol lives in Rust (sftp.rs).
import { activeSecretKey, identitiesOnly, loginHostId } from './model.ts';
import type { Host } from './model.ts';

/** What Rust receives as `Dest` (same fields as the server metrics). Only the secret's NAME. */
export interface SftpDest {
  user?: string; host: string; port: number; identity?: string; identitiesOnly: boolean; jump?: string; secretKey?: string;
  /** Only to label an in-app login dialog and offer to save the password there (never part of the target). */
  hostId?: string;
}

export function sftpDest(h: Host): SftpDest {
  const jump = h.proxyJump?.trim();
  const sk = activeSecretKey(h);
  const hid = loginHostId(h);
  return {
    host: h.host, port: h.port ?? 22,
    ...(h.user ? { user: h.user } : {}),
    ...(h.identityFile ? { identity: h.identityFile } : {}),
    identitiesOnly: identitiesOnly(h),
    ...(jump ? { jump } : {}),
    ...(sk ? { secretKey: sk } : {}),
    ...(hid ? { hostId: hid } : {}),
  };
}

/** Same SFTP target: address, port, user, key and jump host equal (an edit of any makes it another server). The vault entry
 *  name (`secretKey`, only how to log in: saving a password adds it) and the dialog label (`hostId`) are not part of it. */
export function sameDest(a: SftpDest, b: SftpDest): boolean {
  return a.host === b.host && a.port === b.port && a.user === b.user && a.identity === b.identity
    && a.identitiesOnly === b.identitiesOnly && a.jump === b.jump;
}

/**
 * The folder a Files drawer action works in, fixed when the action starts (audit P-01): the host, the SFTP target the listing
 * on screen was fetched from, its folder and the listing generation (`gen`, bumped on navigation and whenever a listing of
 * another folder or server replaces the one on screen). Later navigation, a refresh that lands elsewhere, or an edit of the
 * host never moves it. `null` (no action) while a listing is loading, outside a folder, or when the host no longer resolves
 * to the server that was listed (`now`, the host's current target: Refresh lists the new one first).
 */
export interface DirBase { hostId: string; dest: SftpDest; dir: string; gen: number }

/** What the drawer shows now, to start or check an action against. */
export interface DirNow { hostId: string | undefined; listed: SftpDest | null; now: SftpDest | undefined; dir: string; gen: number; loading: boolean }

export function dirBase(v: DirNow): DirBase | null {
  if (v.loading || !v.hostId || !v.dir || !v.listed || !v.now || !sameDest(v.listed, v.now)) return null;
  return { hostId: v.hostId, dest: { ...v.listed }, dir: v.dir, gen: v.gen };
}

/** Can an action started on `b` still run? Only on the same host, server, folder and listing generation, while the host
 *  still resolves to that server. A refresh of the same folder under way does not stop it (navigation bumps `gen` when it
 *  starts, and a refresh that lands elsewhere bumps it when it lands). */
export function dirBaseValid(b: DirBase, v: DirNow): boolean {
  return !!v.hostId && v.hostId === b.hostId && !!v.listed && !!v.now && sameDest(v.listed, b.dest) && sameDest(v.now, b.dest)
    && v.dir === b.dir && v.gen === b.gen;
}

/** A delete confirmation: its base and the names, fixed when it opens. */
export interface DeleteTarget extends DirBase { names: string[] }

export function deleteTarget(b: DirBase | null, names: readonly string[]): DeleteTarget | null {
  return b && names.length ? { ...b, dest: { ...b.dest }, names: [...names] } : null;
}

/** Can a confirmed delete still run? Only where it was asked (`dirBaseValid`) and with something to delete. */
export function deleteTargetValid(t: DeleteTarget, v: DirNow): boolean {
  return t.names.length > 0 && dirBaseValid(t, v);
}

/** A drop on the drawer waiting for its paths from Rust (one reply per drop that has paths; none for one it can't read). */
export interface QueuedBase { base: DirBase | null; at: number }

/** How long a drop waits for its paths before its base is forgotten. Rust answers within milliseconds. */
export const DROP_REPLY_MS = 5000;

/** The base for the paths that just arrived: the oldest queued drop still within `DROP_REPLY_MS` (older ones never got a reply
 *  and are dropped). `null` (nothing uploaded) when none is left. Mutates `q`. */
export function takeDropBase(q: QueuedBase[], now: number): DirBase | null {
  while (q.length && now - q[0].at > DROP_REPLY_MS) q.shift();
  return q.shift()?.base ?? null;
}

/** Listing generation after a listing of `dir` on `dest` replaces the one on screen: the same one on a refresh of the same
 *  folder on the same server (an open rename survives an upload finishing there); a new one otherwise. */
export function nextGen(gen: number, prev: { dest: SftpDest | null; dir: string }, next: { dest: SftpDest; dir: string }): number {
  return prev.dest && sameDest(prev.dest, next.dest) && prev.dir === next.dir ? gen : gen + 1;
}

export interface Entry { name: string; size: number; mtime: number; perm: number; isDir: boolean; isLink: boolean }
export interface Listing { path: string; home: string; entries: Entry[] }

// ---------- remote paths (POSIX) ----------

export function joinPath(dir: string, name: string): string {
  if (!dir) return name;
  return dir.endsWith('/') ? dir + name : `${dir}/${name}`;
}

/** Parent folder: `/a/b` → `/a`, `/a` → `/`, `/` → `/`. */
export function parentPath(p: string): string {
  const s = p.replace(/\/+$/, '');
  if (!s) return '/';
  const i = s.lastIndexOf('/');
  if (i < 0) return '.';
  return i === 0 ? '/' : s.slice(0, i);
}

export function baseName(p: string): string {
  const s = p.replace(/\/+$/, '');
  return s.slice(s.lastIndexOf('/') + 1) || '/';
}

/** Breadcrumbs: `/home/u` → [/, home, u] with each one's path. */
export function crumbs(p: string): { label: string; path: string }[] {
  const out = [{ label: '/', path: '/' }];
  let acc = '';
  for (const part of p.split('/').filter(Boolean)) {
    acc += `/${part}`;
    out.push({ label: part, path: acc });
  }
  return out;
}

/** Quotes a path to paste it into a POSIX shell: as is if safe; otherwise in single quotes. */
export function shellQuote(p: string): string {
  if (p && /^[A-Za-z0-9_./~@%+=:,-]+$/.test(p) && !p.startsWith('-')) return p;
  return `'${p.replace(/'/g, `'\\''`)}'`;
}

/** Valid name to create on the server (same as Rust's `valid_name`). */
export function validName(n: string): boolean {
  return n.length > 0 && new TextEncoder().encode(n).length <= 255 && n !== '.' && n !== '..' && !n.includes('/') && !n.includes('\0');
}

/** Free name: `a.txt` → `a (1).txt`, `a (2).txt`… (`.bashrc` → `.bashrc (1)`). */
export function uniqueName(name: string, taken: ReadonlySet<string>): string {
  if (!taken.has(name)) return name;
  const i = name.lastIndexOf('.');
  const [stem, ext] = i > 0 ? [name.slice(0, i), name.slice(i)] : [name, ''];
  for (let k = 1; k < 10000; k++) {
    const c = `${stem} (${k})${ext}`;
    if (!taken.has(c)) return c;
  }
  return `${stem} (${Date.now()})${ext}`;
}

/** Last segment of a Windows or POSIX LOCAL path. */
export function localBase(p: string): string {
  const s = p.replace(/[\\/]+$/, '');
  return s.slice(Math.max(s.lastIndexOf('\\'), s.lastIndexOf('/')) + 1);
}

// ---------- list ----------

export type SortKey = 'name' | 'size' | 'mtime';

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

/** Folders first (links to folders count as folders); then by the chosen key. */
export function sortEntries(list: readonly Entry[], key: SortKey = 'name', desc = false): Entry[] {
  const k = desc ? -1 : 1;
  return [...list].sort((a, b) => {
    if (a.isDir !== b.isDir) return a.isDir ? -1 : 1;
    let c = 0;
    if (key === 'size') c = a.size - b.size;
    else if (key === 'mtime') c = a.mtime - b.mtime;
    if (c === 0) c = collator.compare(a.name, b.name) || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
    return c * k;
  });
}

export function filterEntries(list: readonly Entry[], query: string, showHidden: boolean): Entry[] {
  const q = query.trim().toLocaleLowerCase();
  return list.filter((e) => (showHidden || !e.name.startsWith('.')) && (!q || e.name.toLocaleLowerCase().includes(q)));
}

export function fmtSize(n: number): string {
  if (!Number.isFinite(n) || n < 0) return '';
  if (n < 1024) return `${n} B`;
  const u = ['KB', 'MB', 'GB', 'TB'];
  let v = n / 1024, i = 0;
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
  return `${v >= 100 ? Math.round(v) : v.toFixed(1).replace(/\.0$/, '')} ${u[i]}`;
}

/** `st_mode` → `drwxr-xr-x` (l for links). */
export function fmtPerm(mode: number): string {
  const type = (mode & 0o170000) === 0o040000 ? 'd' : (mode & 0o170000) === 0o120000 ? 'l' : '-';
  const r = (b: number, ch: string) => (mode & b ? ch : '-');
  let s = type;
  for (const sh of [6, 3, 0]) s += r(4 << sh, 'r') + r(2 << sh, 'w') + r(1 << sh, 'x');
  if (mode & 0o4000) s = s.slice(0, 3) + (s[3] === 'x' ? 's' : 'S') + s.slice(4);
  if (mode & 0o2000) s = s.slice(0, 6) + (s[6] === 'x' ? 's' : 'S') + s.slice(7);
  if (mode & 0o1000) s = s.slice(0, 9) + (s[9] === 'x' ? 't' : 'T');
  return s;
}

/** Stable short date: `2026-11-07 14:05` (local time). No dropping the year for this year: it always looks the same. */
export function fmtDate(secs: number): string {
  if (!secs) return '';
  const d = new Date(secs * 1000);
  const p = (x: number) => String(x).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** Stable prefixes of Rust errors (sftp.rs, sftp_text.rs) → translation key. */
const ERR_KEYS = {
  E_NOFILE: 'files.err.nofile', E_DENIED: 'files.err.denied', E_HOSTKEY: 'files.err.hostkey', E_HOSTCHANGED: 'files.err.hostchanged', E_AUTH: 'files.err.auth', E_NET: 'files.err.net',
  E_EXISTS: 'files.err.exists', E_CANCEL: 'files.err.cancel',
  // Text editor (sftp_text.rs).
  E_TOOBIG: 'files.err.toobig', E_BINARY: 'files.err.binary', E_NOTUTF8: 'files.err.notutf8', E_NOTFILE: 'files.err.notfile',
  E_CHANGED: 'files.err.changed', E_GONE: 'files.err.gone', E_NOTATOMIC: 'files.err.notatomic',
  // Frontend only: the host now points to another server than the one this action or transfer was for (audit P-02).
  E_DESTCHANGED: 'files.err.destchanged',
} as const;

export type ErrKey = (typeof ERR_KEYS)[keyof typeof ERR_KEYS] | 'files.err.other';

/** Rust error (with a stable prefix) → translation key + detail. */
export function errorKey(err: string): { key: ErrKey; detail: string } {
  const e = String(err).replace(/^Error: /, '');
  const m = /^(E_[A-Z0-9]+)(?::\s*(.*))?$/s.exec(e);
  const map = ERR_KEYS;
  if (m && m[1] in map) return { key: map[m[1] as keyof typeof map], detail: m[2] ?? '' };
  return { key: 'files.err.other', detail: e };
}

// ---------- clashes on upload ----------

export type Clash = 'overwrite' | 'skip' | 'rename';

/** Which name to use for each uploaded file according to the decision. `null` = skip. */
export function resolveClash(name: string, exists: boolean, choice: Clash | null, taken: ReadonlySet<string>): { name: string; overwrite: boolean } | null {
  if (!exists) return { name, overwrite: false };
  if (choice === 'overwrite') return { name, overwrite: true };
  if (choice === 'rename') return { name: uniqueName(name, taken), overwrite: false };
  return null;
}

// ---------- transfer queue ----------

export type XState = 'queued' | 'run' | 'done' | 'error' | 'cancelled';

export interface Transfer {
  id: string;
  dir: 'up' | 'down';
  hostId: string;
  hostName: string;
  /** The server it was asked for (audit P-02): it only ever runs, or is retried, while the host still resolves to it. */
  dest: SftpDest;
  name: string;
  /** Upload: local path + remote folder. Download: remote path (+ optional local folder). */
  local?: string;
  remoteDir?: string;
  remote?: string;
  overwrite?: boolean;
  state: XState;
  done: number;
  total: number;
  /** Bytes/s (smoothed average). */
  speed: number;
  error?: string;
  /** Finished download: local path. */
  path?: string;
  at: number;
  lastAt: number;
  lastDone: number;
}

/**
 * Where a transfer may run NOW: the host's current SFTP target when it is still the server the transfer was asked for
 * (`sameDest`: an edit of its address, port, user, key or jump host makes it another one); `null` when the host is gone or
 * points elsewhere, and the transfer must not start (a fresh action, with its own overwrite question, is needed). The
 * current target is the one used, so a password saved since then (a new vault entry name) still logs in.
 */
export function transferDest(x: Pick<Transfer, 'dest'>, cur: SftpDest | undefined): SftpDest | null {
  return cur && sameDest(cur, x.dest) ? cur : null;
}

export interface ProgressMsg { id: string; done: number; total: number; state: 'run' | 'done' | 'error' | 'cancelled'; error?: string | null; path?: string | null }

let seq = 0;
export function newId(now = Date.now()): string {
  seq = (seq + 1) % 1e6;
  return `x${now.toString(36)}${seq.toString(36)}${Math.floor(Math.random() * 1296).toString(36)}`;
}

export const MAX_RUNNING = 3;
export const MAX_KEPT = 50;

/** Queue state (pure: mutated in place and the caller makes it reactive). */
export class Queue {
  items: Transfer[] = [];

  add(t: Omit<Transfer, 'state' | 'done' | 'total' | 'speed' | 'at' | 'lastAt' | 'lastDone'>, now = Date.now()): Transfer {
    const x: Transfer = { ...t, state: 'queued', done: 0, total: 0, speed: 0, at: now, lastAt: now, lastDone: 0 };
    this.items.push(x);
    this.trim();
    return x;
  }

  get(id: string): Transfer | undefined { return this.items.find((x) => x.id === id); }

  /** The ones to launch now (respecting `MAX_RUNNING`); marks them as `run`. */
  startable(now = Date.now()): Transfer[] {
    let running = this.items.filter((x) => x.state === 'run').length;
    const out: Transfer[] = [];
    for (const x of this.items) {
      if (running >= MAX_RUNNING) break;
      if (x.state !== 'queued') continue;
      x.state = 'run'; x.at = now; x.lastAt = now; x.lastDone = 0; x.done = 0; x.speed = 0;
      out.push(x); running++;
    }
    return out;
  }

  progress(m: ProgressMsg, now = Date.now()): Transfer | undefined {
    const x = this.get(m.id);
    if (!x || x.state === 'cancelled' && m.state === 'run') return x;
    if (x.state === 'done' || x.state === 'error') return x; // already finished: late notices out
    x.total = m.total;
    const dt = (now - x.lastAt) / 1000;
    if (dt >= 0.25 && m.done >= x.lastDone) {
      const inst = (m.done - x.lastDone) / dt;
      x.speed = x.speed ? x.speed * 0.6 + inst * 0.4 : inst;
      x.lastAt = now; x.lastDone = m.done;
    }
    x.done = m.done;
    if (m.state !== 'run') {
      x.state = m.state;
      if (m.state === 'done') { x.done = Math.max(x.done, x.total); x.path = m.path ?? undefined; const s = (now - x.at) / 1000; if (s > 0) x.speed = x.done / s; }
      if (m.state === 'error') x.error = m.error ?? 'error';
    }
    return x;
  }

  /** Marks as cancelled (if it was queued, it never gets launched). Returns whether Rust must be notified. */
  cancel(id: string): boolean {
    const x = this.get(id);
    if (!x) return false;
    if (x.state === 'queued') { x.state = 'cancelled'; return false; }
    if (x.state === 'run') { x.state = 'cancelled'; return true; }
    return false;
  }

  /** Queues a failed or cancelled one again (new id: Rust doesn't mix up old notices). */
  retry(id: string, now = Date.now()): Transfer | undefined {
    const x = this.get(id);
    if (!x || (x.state !== 'error' && x.state !== 'cancelled')) return undefined;
    x.id = newId(now); x.state = 'queued'; x.error = undefined; x.done = 0; x.total = 0; x.speed = 0;
    return x;
  }

  clearFinished(): void { this.items = this.items.filter((x) => x.state === 'queued' || x.state === 'run'); }

  /** Summary for the queue header. */
  summary(): { active: number; done: number; total: number; pct: number } {
    const act = this.items.filter((x) => x.state === 'run' || x.state === 'queued');
    const done = act.reduce((s, x) => s + x.done, 0), total = act.reduce((s, x) => s + x.total, 0);
    return { active: act.length, done, total, pct: total ? Math.min(100, Math.floor((done / total) * 100)) : 0 };
  }

  private trim(): void {
    while (this.items.length > MAX_KEPT) {
      const i = this.items.findIndex((x) => x.state !== 'queued' && x.state !== 'run');
      if (i < 0) break;
      this.items.splice(i, 1);
    }
  }
}

export function pct(x: Pick<Transfer, 'done' | 'total' | 'state'>): number {
  if (x.state === 'done') return 100;
  return x.total ? Math.min(100, Math.floor((x.done / x.total) * 100)) : 0;
}
