// View of the sidebar's SSH host list: folders (`group` field), manual or A-Z order, collapsing and reordering.
// Pure module (no Svelte or Tauri): tested with node --test. Never mutates what it receives: returns copies.
//
// Data model (compatible with what is already saved):
// - The manual host order IS the order of the `hosts` array (within each folder that order is kept). Old hosts
//   thus keep the order they have today, and the full backup / export carry it without changing the format.
// - The folder order is separate (`folders`, internal setting). Folders not in that list (all of them, with old
//   data) go after it in alphabetical order: with the list empty you see exactly what you saw before. "No folder" always goes last.
// - A folder in the list with no hosts is still shown (created by "New folder" or emptied by dragging) until it is deleted.
import type { Host } from './model.ts';

/** List order: the saved one (by dragging) or by name. There is no "last used": that data isn't saved for hosts. */
export type HostsSort = 'manual' | 'name';
export const HOSTS_SORTS: readonly HostsSort[] = ['manual', 'name'];

/** Key for "no folder". */
export const UNGROUPED = '';

/** Caps of the lists saved in settings (folder names). */
export const MAX_FOLDERS = 200;
export const MAX_FOLDER_NAME = 100;

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
/** Compares ignoring case and accents ("Álamo" = "alamo"), with natural numbers ("web2" < "web10"). */
export const compareNames = (a: string, b: string): number => collator.compare(a, b);

/** A host's folder ('' = no folder). */
export const folderOf = (h: Pick<Host, 'group'>): string => h.group?.trim() || UNGROUPED;
/** What is read on the row. */
export const hostTitle = (h: Pick<Host, 'name' | 'host'>): string => h.name || h.host;

/** Cleans a list of folder names read from settings: strings only, no extra spaces, no empty or repeated ones. */
export function cleanFolderList(v: unknown): string[] {
  if (!Array.isArray(v)) return [];
  const out: string[] = [];
  for (const x of v) {
    if (typeof x !== 'string') continue;
    const s = x.trim().slice(0, MAX_FOLDER_NAME);
    if (s && !out.includes(s)) out.push(s);
    if (out.length >= MAX_FOLDERS) break;
  }
  return out;
}

/** Full order of named folders: the saved ones first (in their order) and then the missing ones from the hosts, A-Z. */
export function folderOrder(hosts: readonly Host[], saved: readonly string[]): string[] {
  const out = cleanFolderList(saved);
  const extra = [...new Set(hosts.map(folderOf))].filter((g) => g !== UNGROUPED && !out.includes(g)).sort(compareNames);
  return [...out, ...extra];
}

/** Text filter of the bar (already lowercase): name, destination, user, folder or tags. */
export function hostMatches(h: Host, q: string): boolean {
  if (!q) return true;
  return [h.name, h.host, h.user, h.group, ...h.tags].some((x) => x?.toLowerCase().includes(q));
}

export interface FolderView {
  /** '' = no folder. */
  name: string;
  /** Visible hosts, already in view order. */
  hosts: Host[];
  /** How many hosts the folder has (unfiltered). */
  total: number;
  /** Collapsed (never with a text filter: the results are shown). */
  collapsed: boolean;
}

export interface HostViewOpts {
  sort: HostsSort;
  /** Saved folder order (`hostFolders` setting). */
  folders: readonly string[];
  /** Collapsed folders (`hostFoldersCollapsed` setting). */
  collapsed: readonly string[];
  /** Filter text, already trimmed and lowercase. */
  text?: string;
}

/** Sorts a COPY by visible name; ties keep the saved order. */
export function sortHosts(list: readonly Host[], sort: HostsSort): Host[] {
  const out = [...list];
  if (sort === 'manual') return out;
  const idx = new Map(list.map((h, i) => [h, i] as const));
  return out.sort((a, b) => compareNames(hostTitle(a), hostTitle(b)) || idx.get(a)! - idx.get(b)!);
}

/** Folders to paint, in order. Without text: all named folders (empty ones too) and "no folder" if it has hosts.
 *  With text: only folders with some result, expanded. */
export function buildHostView(hosts: readonly Host[], o: HostViewOpts): FolderView[] {
  const q = o.text ?? '';
  const named = folderOrder(hosts, o.folders);
  const order = o.sort === 'name' ? [...named].sort(compareNames) : named;
  const out: FolderView[] = [];
  for (const name of [...order, UNGROUPED]) {
    const all = hosts.filter((h) => folderOf(h) === name);
    const shown = all.filter((h) => hostMatches(h, q));
    if (q ? !shown.length : name === UNGROUPED && !all.length) continue;
    out.push({ name, hosts: sortHosts(shown, o.sort), total: all.length, collapsed: !q && name !== UNGROUPED && o.collapsed.includes(name) });
  }
  return out;
}

const withFolder = (h: Host, folder: string): Host => {
  const c = { ...h };
  if (folder) c.group = folder; else delete c.group;
  return c;
};

/** Freezes the current view as manual order: hosts in the order they're seen (folder by folder) and the folder list as it's
 *  seen. With manual order nothing visible changes; with A-Z it saves that A-Z (to switch to Manual without anything jumping). */
export function freezeOrder(hosts: readonly Host[], folders: readonly string[], sort: HostsSort): { hosts: Host[]; folders: string[] } {
  const named = folderOrder(hosts, folders);
  const order = sort === 'name' ? [...named].sort(compareNames) : named;
  const out: Host[] = [];
  for (const name of [...order, UNGROUPED]) out.push(...sortHosts(hosts.filter((h) => folderOf(h) === name), sort));
  return { hosts: out, folders: order };
}

/** Moves a host to `folder`, right before `beforeId` (which must be in that folder) or to the end of the folder if null.
 *  Changes its folder if needed. Unknown ids: returns an unchanged copy. */
export function moveHost(hosts: readonly Host[], id: string, folder: string, beforeId: string | null): Host[] {
  const from = hosts.findIndex((h) => h.id === id);
  if (from < 0 || id === beforeId) return [...hosts];
  const moved = withFolder(hosts[from], folder.trim());
  const rest = hosts.filter((h) => h.id !== id);
  let at = beforeId ? rest.findIndex((h) => h.id === beforeId && folderOf(h) === folderOf(moved)) : -1;
  if (at < 0) {
    // at the end of the folder: after its last host (or at the very end if it's empty)
    let last = -1;
    rest.forEach((h, i) => { if (folderOf(h) === folderOf(moved)) last = i; });
    at = last >= 0 ? last + 1 : rest.length;
  }
  rest.splice(at, 0, moved);
  return rest;
}

/** Alt+↑ / Alt+↓ (or "Move up" / "Move down"): one place up or down within its folder. At the edge it jumps to the neighbouring
 *  folder (to the end of the previous one or the start of the next). Works on the manual order. */
export function stepHost(hosts: readonly Host[], folders: readonly string[], id: string, dir: -1 | 1): Host[] {
  const h = hosts.find((x) => x.id === id);
  if (!h) return [...hosts];
  const f = folderOf(h);
  const mates = hosts.filter((x) => folderOf(x) === f);
  const i = mates.indexOf(h);
  if (dir < 0 && i > 0) return moveHost(hosts, id, f, mates[i - 1].id);
  if (dir > 0 && i < mates.length - 1) return moveHost(hosts, id, f, mates[i + 2]?.id ?? null);
  const order = [...folderOrder(hosts, folders), UNGROUPED];
  const fi = order.indexOf(f);
  const target = order[fi + dir];
  if (target === undefined) return [...hosts];
  if (dir < 0) return moveHost(hosts, id, target, null);
  const first = hosts.find((x) => folderOf(x) === target && x.id !== id);
  return moveHost(hosts, id, target, first?.id ?? null);
}

/** Can it move one place in that direction? (to disable "Move up" / "Move down" in the menu). */
export function canStepHost(hosts: readonly Host[], folders: readonly string[], id: string, dir: -1 | 1): boolean {
  const next = stepHost(hosts, folders, id, dir);
  return next.some((h, i) => h.id !== hosts[i]?.id || folderOf(h) !== folderOf(hosts[i]));
}

/** Moves a folder before `before` (or to the end if null). Returns the full order of named folders. */
export function moveFolder(hosts: readonly Host[], folders: readonly string[], name: string, before: string | null): string[] {
  const order = folderOrder(hosts, folders);
  if (!order.includes(name) || name === before) return order;
  const rest = order.filter((g) => g !== name);
  const at = before ? rest.indexOf(before) : -1;
  rest.splice(at < 0 ? rest.length : at, 0, name);
  return rest;
}

/** A folder one place up or down. */
export function stepFolder(hosts: readonly Host[], folders: readonly string[], name: string, dir: -1 | 1): string[] {
  const order = folderOrder(hosts, folders);
  const i = order.indexOf(name);
  const j = i + dir;
  if (i < 0 || j < 0 || j >= order.length) return order;
  [order[i], order[j]] = [order[j], order[i]];
  return order;
}

/** Free name for a new folder: "base", "base 2", "base 3"… (ignoring case and accents). */
export function freeFolderName(hosts: readonly Host[], folders: readonly string[], base: string): string {
  const taken = folderOrder(hosts, folders);
  const used = (n: string) => taken.some((g) => compareNames(g, n) === 0);
  if (!used(base)) return base;
  for (let i = 2; ; i++) if (!used(`${base} ${i}`)) return `${base} ${i}`;
}

/** Adds an empty folder at the end. */
export function addFolder(hosts: readonly Host[], folders: readonly string[], name: string): string[] {
  const order = folderOrder(hosts, folders);
  const n = name.trim().slice(0, MAX_FOLDER_NAME);
  return n && !order.includes(n) ? [...order, n] : order;
}

export interface FolderState { hosts: Host[]; folders: string[]; collapsed: string[] }

/** Renames a folder (its hosts change `group`). If the new name already exists, they're merged into that one (in its place).
 *  Empty or same name: no changes. */
export function renameFolder(hosts: readonly Host[], folders: readonly string[], collapsed: readonly string[], from: string, to: string): FolderState {
  const order = folderOrder(hosts, folders);
  const n = to.trim().slice(0, MAX_FOLDER_NAME);
  if (!from || !n || n === from || !order.includes(from)) return { hosts: [...hosts], folders: order, collapsed: [...collapsed] };
  const merge = order.includes(n);
  return {
    hosts: hosts.map((h) => (folderOf(h) === from ? withFolder(h, n) : h)),
    folders: merge ? order.filter((g) => g !== from) : order.map((g) => (g === from ? n : g)),
    collapsed: merge ? collapsed.filter((g) => g !== from) : collapsed.map((g) => (g === from ? n : g)),
  };
}

/** Deletes a folder: its hosts move to "no folder" (they're never deleted) and keep their relative order. */
export function deleteFolder(hosts: readonly Host[], folders: readonly string[], collapsed: readonly string[], name: string): FolderState {
  return {
    hosts: hosts.map((h) => (name && folderOf(h) === name ? withFolder(h, UNGROUPED) : h)),
    folders: folderOrder(hosts, folders).filter((g) => g !== name),
    collapsed: collapsed.filter((g) => g !== name),
  };
}

/** Collapses or expands a folder. */
export function toggleCollapsed(collapsed: readonly string[], name: string): string[] {
  return collapsed.includes(name) ? collapsed.filter((g) => g !== name) : [...collapsed, name];
}
