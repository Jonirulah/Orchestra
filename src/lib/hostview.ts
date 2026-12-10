// View of the sidebar's SSH host list: folders (`group` field, which may be a path `a/b/c`), manual or A-Z order, collapsing
// and reordering. Pure module (no Svelte or Tauri): tested with node --test. Never mutates what it receives: returns copies.
//
// Data model (compatible with what is already saved):
// - The manual host order IS the order of the `hosts` array (within each folder that order is kept). Old hosts
//   thus keep the order they have today, and the full backup / export carry it without changing the format.
// - The folder order is separate (`folders`, internal setting: full paths). It is read as a tree: a folder's subfolders keep
//   the order in which they first appear in that list, and the view is the tree walked depth first. Folders not in that list
//   (all of them, with old data) go after it in alphabetical order: with the list empty you see exactly what you saw before.
//   "No folder" always goes last. A parent folder exists as soon as some path inside it does.
// - A folder in the list with no hosts is still shown (created by "New folder" or emptied by dragging) until it is deleted.
// - Nesting is by path only: dragging or stepping a folder reorders it among its siblings (with everything inside it);
//   moving it into another folder is a rename of its path (`a/b` -> `x/b`).
import type { Host } from './model.ts';
import { MAX_FOLDER_PATH, ancestorsOf, cleanFolderPath, depthOf, isUnder, leafName, parentPath, reroot } from './folderpath.ts';

/** List order: the saved one (by dragging) or by name. There is no "last used": that data isn't saved for hosts. */
export type HostsSort = 'manual' | 'name';
export const HOSTS_SORTS: readonly HostsSort[] = ['manual', 'name'];

/** Key for "no folder". */
export const UNGROUPED = '';

/** Caps of the lists saved in settings (folder paths). */
export const MAX_FOLDERS = 200;
export const MAX_FOLDER_NAME = MAX_FOLDER_PATH;

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
/** Compares ignoring case and accents ("Álamo" = "alamo"), with natural numbers ("web2" < "web10"). */
export const compareNames = (a: string, b: string): number => collator.compare(a, b);

/** A host's folder path ('' = no folder). */
export const folderOf = (h: Pick<Host, 'group'>): string => cleanFolderPath(h.group);
/** What is read on the row. */
export const hostTitle = (h: Pick<Host, 'name' | 'host'>): string => h.name || h.host;

/** Cleans a list of folder paths read from settings: strings only, canonical paths, no empty or repeated ones. */
export function cleanFolderList(v: unknown): string[] {
  if (!Array.isArray(v)) return [];
  const out: string[] = [];
  for (const x of v) {
    const s = cleanFolderPath(x);
    if (s && !out.includes(s)) out.push(s);
    if (out.length >= MAX_FOLDERS) break;
  }
  return out;
}

/** Depth-first walk of the folder tree whose sibling order is the order of first appearance in `seq` (parents included).
 *  `siblingSort` reorders each set of siblings (A-Z view). */
function walk(seq: readonly string[], siblingSort?: (a: string, b: string) => number): string[] {
  const kids = new Map<string, string[]>();
  const seen = new Set<string>();
  const add = (p: string) => {
    if (seen.has(p)) return;
    seen.add(p);
    const parent = parentPath(p);
    if (parent) add(parent);
    const l = kids.get(parent) ?? [];
    l.push(p);
    kids.set(parent, l);
  };
  for (const p of seq) add(p);
  const out: string[] = [];
  const visit = (parent: string) => {
    const l = [...(kids.get(parent) ?? [])];
    if (siblingSort) l.sort(siblingSort);
    for (const p of l) { out.push(p); visit(p); }
  };
  visit('');
  return out;
}

const byLeaf = (a: string, b: string): number => compareNames(leafName(a), leafName(b)) || compareNames(a, b);

/** Full order of named folders (every path and its parents): the saved ones first (in their order) and then the missing ones
 *  from the hosts, A-Z; walked as a tree. */
export function folderOrder(hosts: readonly Host[], saved: readonly string[]): string[] {
  const out = cleanFolderList(saved);
  const extra = [...new Set(hosts.map(folderOf))].filter((g) => g !== UNGROUPED && !out.includes(g)).sort(compareNames);
  return walk([...out, ...extra]);
}

/** Text filter of the bar (already lowercase): name, destination, user, folder or tags. */
export function hostMatches(h: Host, q: string): boolean {
  if (!q) return true;
  return [h.name, h.host, h.user, h.group, ...h.tags].some((x) => x?.toLowerCase().includes(q));
}

export interface FolderView {
  /** Full path; '' = no folder. */
  name: string;
  /** What the header shows: the last segment of the path. */
  label: string;
  /** Nesting level (0 = top level). */
  depth: number;
  /** Visible hosts directly in this folder, already in view order. */
  hosts: Host[];
  /** How many hosts the folder has, its subfolders included (unfiltered). */
  total: number;
  /** Collapsed (never with a text filter: the results are shown). Its subfolders are then not in the view. */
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

/** Folder order as shown: the manual tree, or each set of siblings A-Z. */
function viewOrder(hosts: readonly Host[], folders: readonly string[], sort: HostsSort): string[] {
  const named = folderOrder(hosts, folders);
  return sort === 'name' ? walk(named, byLeaf) : named;
}

/** Folders to paint, in order (depth first). Without text: all named folders (empty ones too, but not those inside a collapsed
 *  one) and "no folder" if it has hosts. With text: only folders with some result (or a result inside), expanded. */
export function buildHostView(hosts: readonly Host[], o: HostViewOpts): FolderView[] {
  const q = o.text ?? '';
  const order = viewOrder(hosts, o.folders, o.sort);
  const collapsed = new Set(cleanFolderList(o.collapsed));
  const out: FolderView[] = [];
  for (const name of [...order, UNGROUPED]) {
    if (!q && name && ancestorsOf(name).some((a) => collapsed.has(a))) continue;
    const direct = hosts.filter((h) => folderOf(h) === name);
    const shown = direct.filter((h) => hostMatches(h, q));
    const inside = name ? hosts.filter((h) => isUnder(folderOf(h), name)) : direct;
    if (q ? !inside.some((h) => hostMatches(h, q)) : name === UNGROUPED && !direct.length) continue;
    out.push({
      name, label: leafName(name), depth: depthOf(name), hosts: sortHosts(shown, o.sort), total: inside.length,
      collapsed: !q && name !== UNGROUPED && collapsed.has(name),
    });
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
  const order = viewOrder(hosts, folders, sort);
  const out: Host[] = [];
  for (const name of [...order, UNGROUPED]) out.push(...sortHosts(hosts.filter((h) => folderOf(h) === name), sort));
  return { hosts: out, folders: order };
}

/** Moves a host to `folder`, right before `beforeId` (which must be in that folder) or to the end of the folder if null.
 *  Changes its folder if needed. Unknown ids: returns an unchanged copy. */
export function moveHost(hosts: readonly Host[], id: string, folder: string, beforeId: string | null): Host[] {
  const from = hosts.findIndex((h) => h.id === id);
  if (from < 0 || id === beforeId) return [...hosts];
  const moved = withFolder(hosts[from], cleanFolderPath(folder));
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
 *  folder in the order shown (to the end of the previous one or the start of the next). Works on the manual order. */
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

/** A folder and everything inside it, in tree order. */
const subtree = (order: readonly string[], name: string): string[] => order.filter((p) => isUnder(p, name));

/** Siblings of `name` (same parent), in tree order. */
const siblingsOf = (order: readonly string[], name: string): string[] => order.filter((p) => parentPath(p) === parentPath(name));

/** Order with `name` (and its subtree) placed before sibling `before`, or after the last sibling if null. */
function placeAmongSiblings(order: readonly string[], name: string, before: string | null): string[] {
  const block = subtree(order, name);
  const rest = order.filter((p) => !isUnder(p, name));
  let at: number;
  if (before !== null) at = rest.indexOf(before);
  else {
    const sibs = siblingsOf(rest, name);
    const last = sibs[sibs.length - 1];
    if (last !== undefined) at = rest.indexOf(last) + subtree(rest, last).length;
    else {
      const parent = parentPath(name);
      at = parent ? rest.indexOf(parent) + 1 : rest.length;
    }
  }
  if (at < 0) at = rest.length;
  return [...rest.slice(0, at), ...block, ...rest.slice(at)];
}

/** Moves a folder (with its subfolders) among its siblings. `before` is the folder shown right after the drop point (null = the
 *  end): if it is a sibling the folder goes before it; if it is inside a sibling, after that sibling; anywhere else (shallower,
 *  or in another branch), at the end of its siblings. Never into another folder: that is a rename. Returns the full order. */
export function moveFolder(hosts: readonly Host[], folders: readonly string[], name: string, before: string | null): string[] {
  const order = folderOrder(hosts, folders);
  if (!order.includes(name) || name === before) return order;
  if (before !== null && isUnder(before, name)) return order;
  const parent = parentPath(name);
  let target: string | null = null;
  if (before !== null) {
    const anc = [...ancestorsOf(before), before].find((p) => parentPath(p) === parent);
    if (anc !== undefined && anc !== name) {
      if (anc === before) target = before;
      else {
        // inside sibling `anc`: right after it (before the sibling that follows it, if any)
        const sibs = siblingsOf(order, name).filter((p) => p !== name);
        target = sibs[sibs.indexOf(anc) + 1] ?? null;
      }
    }
  }
  return placeAmongSiblings(order, name, target);
}

/** A folder one place up or down among its siblings (with its subfolders). */
export function stepFolder(hosts: readonly Host[], folders: readonly string[], name: string, dir: -1 | 1): string[] {
  const order = folderOrder(hosts, folders);
  const sibs = siblingsOf(order, name);
  const i = sibs.indexOf(name);
  if (i < 0) return order;
  if (dir < 0) return i > 0 ? placeAmongSiblings(order, name, sibs[i - 1]) : order;
  if (i >= sibs.length - 1) return order;
  return placeAmongSiblings(order, name, sibs[i + 2] ?? null);
}

/** Can a folder move one place among its siblings? */
export function canStepFolder(hosts: readonly Host[], folders: readonly string[], name: string, dir: -1 | 1): boolean {
  const order = folderOrder(hosts, folders);
  const sibs = siblingsOf(order, name);
  const i = sibs.indexOf(name);
  return i >= 0 && (dir < 0 ? i > 0 : i < sibs.length - 1);
}

/** Free name for a new folder inside `parent` ('' = top level): "base", "base 2", "base 3"… (ignoring case and accents).
 *  Returns the full path. */
export function freeFolderName(hosts: readonly Host[], folders: readonly string[], base: string, parent = ''): string {
  const taken = folderOrder(hosts, folders);
  const full = (n: string) => cleanFolderPath(parent ? `${parent}/${n}` : n);
  const used = (n: string) => taken.some((g) => compareNames(g, full(n)) === 0);
  if (!used(base)) return full(base);
  for (let i = 2; ; i++) if (!used(`${base} ${i}`)) return full(`${base} ${i}`);
}

/** Adds an empty folder (a path) at the end of its siblings. */
export function addFolder(hosts: readonly Host[], folders: readonly string[], name: string): string[] {
  const order = folderOrder(hosts, folders);
  const n = cleanFolderPath(name);
  if (!n || order.includes(n)) return order;
  return walk([...order, n]);
}

export interface FolderState { hosts: Host[]; folders: string[]; collapsed: string[] }

/** Renames a folder path (its hosts and subfolders follow). Same parent: it keeps its place. Another parent: it goes to the end
 *  of that folder. If the new path already exists, they're merged into that one (in its place). Empty, same name, or a path
 *  inside itself: no changes. */
export function renameFolder(hosts: readonly Host[], folders: readonly string[], collapsed: readonly string[], from: string, to: string): FolderState {
  const order = folderOrder(hosts, folders);
  const n = cleanFolderPath(to);
  const same = { hosts: [...hosts], folders: order, collapsed: [...collapsed] };
  if (!from || !n || n === from || !order.includes(from) || isUnder(n, from)) return same;
  const moved = subtree(order, from).map((p) => reroot(p, from, n));
  const rest = order.filter((p) => !isUnder(p, from));
  const merge = rest.includes(n);
  let next: string[];
  if (parentPath(n) === parentPath(from) && !merge) {
    // plain rename: same place
    const at = order.indexOf(from);
    next = [...order.slice(0, at).filter((p) => !isUnder(p, from)), ...moved, ...order.slice(at).filter((p) => !isUnder(p, from))];
  } else {
    // into another folder (or merged into an existing one): after what is already there
    next = [...rest, ...moved.filter((p) => !rest.includes(p))];
  }
  return {
    hosts: hosts.map((h) => (isUnder(folderOf(h), from) ? withFolder(h, reroot(folderOf(h), from, n)) : h)),
    folders: walk(next),
    // merged: the existing folder keeps its own collapsed state
    collapsed: [...new Set(cleanFolderList(collapsed).filter((g) => !(merge && g === from)).map((g) => reroot(g, from, n)))],
  };
}

/** Deletes a folder: its hosts and its subfolders move up one level (to its parent; a top-level folder's hosts go to "no
 *  folder"). Hosts are never deleted and keep their relative order. */
export function deleteFolder(hosts: readonly Host[], folders: readonly string[], collapsed: readonly string[], name: string): FolderState {
  const up = parentPath(name);
  const order = folderOrder(hosts, folders);
  const lift = (p: string) => (p === name ? up : reroot(p, name, up));
  return {
    hosts: hosts.map((h) => (name && isUnder(folderOf(h), name) ? withFolder(h, lift(folderOf(h))) : h)),
    folders: walk([...new Set(order.filter((g) => g !== name).map((g) => (isUnder(g, name) ? lift(g) : g)).filter(Boolean))]),
    collapsed: [...new Set(cleanFolderList(collapsed).filter((g) => g !== name).map((g) => (isUnder(g, name) ? lift(g) : g)).filter(Boolean))],
  };
}

/** Collapses or expands a folder. */
export function toggleCollapsed(collapsed: readonly string[], name: string): string[] {
  return collapsed.includes(name) ? collapsed.filter((g) => g !== name) : [...collapsed, name];
}
