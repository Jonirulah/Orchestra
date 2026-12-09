// Files dropped on an SSH pane: Rust uploads them over SFTP into a private folder per drop on the server
// (src-tauri/src/sftp_drop.rs) and the remote paths are typed into the pane. Pure module (no Svelte or Tauri): what is typed,
// what is said about the files that were not uploaded, and which drop folders to delete when panes close.
import { t } from './i18n.ts';
import { quotePosix } from './imagepaste.ts';
import { destinationKey } from './hostgrants.ts';
import type { Host } from './model.ts';

/** One uploaded file, as Rust reports it (remote name and the bytes sent): the cleanup only deletes a file that still matches. */
export interface DropFile { name: string; size: number }
/** A drop folder on a server and what went into it. */
export interface DropDir { dir: string; files: DropFile[] }

/** What `ssh_drop_upload` returns. */
export interface DropResult {
  /** Drop folder name ('' = nothing was uploaded). */
  dir: string;
  /** Absolute remote paths, in the order dropped. */
  paths: string[];
  files: DropFile[];
  folders: string[];
  tooBig: string[];
  unreadable: string[];
  overLimit: string[];
}

/** Caps enforced by Rust (shown in the notices). */
export const DROP_MAX_FILE_MB = 200;
export const DROP_MAX_TOTAL_MB = 1024;

/** Text typed into the pane: each path quoted for a POSIX shell (single quotes; `'` as `'\''`), separated by a space, with a
 *  trailing space so the next word doesn't stick to the last path. Empty if there is nothing. */
export function dropText(paths: readonly string[]): string {
  return paths.length ? `${paths.map(quotePosix).join(' ')} ` : '';
}

const list = (names: readonly string[]): string => {
  const shown = names.slice(0, 3).join(', ');
  return names.length > 3 ? `${shown}…` : shown;
};

/** Notices about what was not uploaded (one line each), in a fixed order. */
export function skippedNotices(r: Pick<DropResult, 'folders' | 'tooBig' | 'unreadable' | 'overLimit'>): string[] {
  const out: string[] = [];
  if (r.folders.length) out.push(t('drop.skipped.folders', { names: list(r.folders) }));
  if (r.tooBig.length) out.push(t('drop.skipped.tooBig', { names: list(r.tooBig), mb: DROP_MAX_FILE_MB }));
  if (r.overLimit.length) out.push(t('drop.skipped.overLimit', { n: r.overLimit.length, mb: DROP_MAX_TOTAL_MB }));
  if (r.unreadable.length) out.push(t('drop.skipped.unreadable', { names: list(r.unreadable) }));
  return out;
}

/** What a pane uploaded, kept in memory to delete it when the pane closes. `dest` is the destination the files went to. */
export interface PaneDrops { hostId: string; dest: string; dirs: DropDir[] }

/** Comparable destination of a host (hostgrants.ts): a cleanup only goes to the server the files were uploaded to. */
export const dropDest = (h: Host): string => destinationKey(h);

export interface CleanupJob { hostId: string; dirs: DropDir[] }

/**
 * Which drop folders to delete for the panes being closed, grouped by host (one connection per server). Skipped, and left
 * to the server-side age sweep: a host that no longer exists or now points somewhere else (its vault entry would be sent
 * to another server), and a pane whose session survives the close (`keepsSession`: tmux on the host, or a kept-alive remote
 * Claude), since its files may still be in use there.
 */
export function cleanupJobs(
  closing: readonly string[],
  drops: ReadonlyMap<string, PaneDrops>,
  hostById: (id: string) => Host | undefined,
  keepsSession: (paneId: string) => boolean,
): CleanupJob[] {
  const by = new Map<string, DropDir[]>();
  for (const id of closing) {
    const d = drops.get(id);
    if (!d || !d.dirs.length || keepsSession(id)) continue;
    const h = hostById(d.hostId);
    if (!h || dropDest(h) !== d.dest) continue;
    by.set(d.hostId, [...(by.get(d.hostId) ?? []), ...d.dirs]);
  }
  return [...by].map(([hostId, dirs]) => ({ hostId, dirs }));
}

/** Records an upload in a pane's list (a copy). A pane that changed server starts a new list (the old one is left to the sweep). */
export function addDrop(cur: PaneDrops | undefined, hostId: string, dest: string, dir: DropDir): PaneDrops {
  const same = cur && cur.hostId === hostId && cur.dest === dest;
  return { hostId, dest, dirs: [...(same ? cur.dirs : []), dir] };
}

/** Transfer id of a drop (`sftp_cancel` stops it): letters, digits, `-` and `_` only, at most 64. */
export function dropXferId(paneId: string, n: number): string {
  return `drop-${paneId.replace(/[^A-Za-z0-9_-]/g, '_').slice(0, 40)}-${n}`;
}
