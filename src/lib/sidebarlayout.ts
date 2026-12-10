// Sidebar layout: which sections show, in which order, which are collapsed, and the quota footer. Pure module (no Svelte or
// Tauri): tested with node --test. Stored in the `sidebarLayout` setting (settings.ts), so it persists and travels in backups.
import { usageViews } from './policy.ts';
import type { ExtraView, Quota, WindowView } from './policy.ts';

/** The sidebar sections, in today's (default) order. «Needs attention» is not one: it always shows on top when something waits. */
export const SIDEBAR_SECTIONS = ['agents', 'accounts', 'ssh', 'local', 'background'] as const;
export type SidebarSection = typeof SIDEBAR_SECTIONS[number];

/** Background can't be hidden: it is the only place that lists a parked pane, and it only shows while one exists. */
export const UNHIDEABLE: readonly SidebarSection[] = ['background'];
/** Background has no collapse toggle (as always). */
export const UNCOLLAPSIBLE: readonly SidebarSection[] = ['background'];

export interface SidebarLayout {
  /** Every section exactly once, in the order shown. */
  order: SidebarSection[];
  /** Sections the user hid (never `background`). */
  hidden: SidebarSection[];
  /** Sections folded to their header (kept across restarts). */
  collapsed: SidebarSection[];
  /** Compact quota box pinned at the bottom of the sidebar. */
  usageBox: boolean;
}

/** Always a fresh object with fresh arrays (callers may mutate what they get). */
export function defaultSidebarLayout(): SidebarLayout {
  return { order: [...SIDEBAR_SECTIONS], hidden: [], collapsed: [], usageBox: false };
}
export const DEFAULT_SIDEBAR_LAYOUT: Readonly<SidebarLayout> = Object.freeze(defaultSidebarLayout());

export const isSidebarSection = (v: unknown): v is SidebarSection => typeof v === 'string' && (SIDEBAR_SECTIONS as readonly string[]).includes(v);

/** Known ids only, each once, in the given order. */
function knownList(v: unknown): SidebarSection[] {
  if (!Array.isArray(v)) return [];
  const out: SidebarSection[] = [];
  for (const x of v) if (isSidebarSection(x) && !out.includes(x)) out.push(x);
  return out;
}

/**
 * Validates anything into a complete layout. Never throws. Unknown ids (e.g. a section of a newer version in a backup) and
 * duplicates are dropped; a section missing from `order` goes back to its default spot relative to the ones around it, so an
 * older state (or a new section added later) never loses one. Background is never hidden or collapsed.
 */
export function cleanSidebarLayout(v: unknown): SidebarLayout {
  const r = typeof v === 'object' && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
  const order = knownList(r.order);
  for (const id of SIDEBAR_SECTIONS) {
    if (order.includes(id)) continue;
    // After the nearest section that comes before it by default and is already placed; at the start if there is none.
    const before = SIDEBAR_SECTIONS.slice(0, SIDEBAR_SECTIONS.indexOf(id)).reverse().find((x) => order.includes(x));
    order.splice(before ? order.indexOf(before) + 1 : 0, 0, id);
  }
  return {
    order,
    // In the default order (a set, not a list): the same layout always compares equal (presets).
    hidden: SIDEBAR_SECTIONS.filter((x) => knownList(r.hidden).includes(x) && !UNHIDEABLE.includes(x)),
    collapsed: SIDEBAR_SECTIONS.filter((x) => knownList(r.collapsed).includes(x) && !UNCOLLAPSIBLE.includes(x)),
    usageBox: r.usageBox === true,
  };
}

/** What the sidebar paints right now: the order minus hidden sections, Active agents only with agents, Background only with
 *  parked panes (as always). */
export function shownSections(l: SidebarLayout, now: { agents: number; parked: number }): SidebarSection[] {
  return l.order.filter((id) => !l.hidden.includes(id) && (id !== 'agents' || now.agents > 0) && (id !== 'background' || now.parked > 0));
}

/** Folded to its header right now: never while the filter has text (a match must never hide in a section folded weeks ago). */
export function sectionFolded(l: SidebarLayout, id: SidebarSection, filtering: boolean): boolean {
  return !filtering && l.collapsed.includes(id);
}

/** The section's rows are painted: it is shown and not folded (the sidebar's country flags look up only those rows). */
export function sectionOpen(l: SidebarLayout, id: SidebarSection, now: { agents: number; parked: number }, filtering: boolean): boolean {
  return shownSections(l, now).includes(id) && !sectionFolded(l, id, filtering);
}

/** Where `id` would land moving one step in `dir`, skipping the sections in `skip` (those not shown, so a click in the
 *  sidebar always moves it visibly). -1 = it can't move. */
function target(order: readonly SidebarSection[], id: SidebarSection, dir: -1 | 1, skip: readonly SidebarSection[]): number {
  let i = order.indexOf(id);
  if (i < 0) return -1;
  for (i += dir; i >= 0 && i < order.length; i += dir) if (!skip.includes(order[i])) return i;
  return -1;
}

export function canMoveSection(l: SidebarLayout, id: SidebarSection, dir: -1 | 1, skip: readonly SidebarSection[] = []): boolean {
  return target(l.order, id, dir, skip) >= 0;
}

/** Moves `id` past its next neighbour in `dir` (that are not in `skip`). At the edge: the same layout, unchanged. */
export function moveSection(l: SidebarLayout, id: SidebarSection, dir: -1 | 1, skip: readonly SidebarSection[] = []): SidebarLayout {
  const to = target(l.order, id, dir, skip);
  if (to < 0) return l;
  const order = l.order.filter((x) => x !== id);
  order.splice(to, 0, id);
  return { ...l, order };
}

export function setSectionHidden(l: SidebarLayout, id: SidebarSection, hidden: boolean): SidebarLayout {
  if (UNHIDEABLE.includes(id) || l.hidden.includes(id) === hidden) return l;
  return { ...l, hidden: hidden ? SIDEBAR_SECTIONS.filter((x) => x === id || l.hidden.includes(x)) : l.hidden.filter((x) => x !== id) };
}

export function toggleSectionCollapsed(l: SidebarLayout, id: SidebarSection): SidebarLayout {
  if (UNCOLLAPSIBLE.includes(id)) return l;
  const on = !l.collapsed.includes(id);
  return { ...l, collapsed: on ? SIDEBAR_SECTIONS.filter((x) => x === id || l.collapsed.includes(x)) : l.collapsed.filter((x) => x !== id) };
}

/** The presets keep what is collapsed (it is not part of the "shape"). */
export type SidebarPreset = 'default' | 'servers';
export function applySidebarPreset(l: SidebarLayout, p: SidebarPreset): SidebarLayout {
  const base = defaultSidebarLayout();
  if (p === 'servers') {
    // Only the servers, with the quota box under them (like Whip). Background still shows by itself while something is parked.
    return { ...base, order: ['ssh', 'agents', 'accounts', 'local', 'background'], hidden: ['agents', 'accounts', 'local'], usageBox: true, collapsed: [...l.collapsed] };
  }
  return { ...base, collapsed: [...l.collapsed] };
}

/** The layout matches a preset (ignoring what is collapsed): the Settings buttons show which one is on. */
export function sidebarPresetOf(l: SidebarLayout): SidebarPreset | null {
  for (const p of ['default', 'servers'] as const) {
    const x = applySidebarPreset(l, p);
    if (x.usageBox === l.usageBox && x.order.join() === l.order.join() && x.hidden.join() === l.hidden.join()) return p;
  }
  return null;
}

// ---------- quota footer ----------

/** One line of the quota footer: one account, or one subscription shared by linked accounts (subgroups.ts). Model limits
 *  (e.g. a model's weekly one) are not given a column: they stay in the Accounts section, and the line's tooltip lists them. */
export interface UsageBoxRow {
  /** The first account of the line (the key; the one whose color is shown). */
  id: string;
  /** Account names; more than one when the accounts share a subscription (and so one quota). */
  names: string[];
  color: string;
  /** When the quota was read (epoch s), for the stale warning. */
  at?: number;
  five: WindowView | null;
  seven: WindowView | null;
  models: ExtraView[];
}

/**
 * The footer's lines: the accounts (in the order given) with a 5 h or 7 d window, nothing else. Linked accounts (`groups`,
 * the same subscription, so the same quota) make one line. Only reads the quota the sidebar already has (quota file, usage
 * query and what remote Claude reported); never fetches anything.
 */
export function usageBoxRows<A extends { id: string; name: string; color: string }>(
  accounts: readonly A[], quota: Record<string, Quota | undefined>, now: number, groups: readonly (readonly string[])[] = [],
): UsageBoxRow[] {
  const out: UsageBoxRow[] = [];
  const done = new Set<string>();
  for (const a of accounts) {
    if (done.has(a.id)) continue;
    const g = groups.find((x) => x.includes(a.id));
    const members = g ? accounts.filter((x) => g.includes(x.id)) : [a];
    members.forEach((x) => done.add(x.id));
    // The freshest quota among the members with a window (linked accounts share one, but a new link is only re-shared by
    // the next poll).
    const q = members.map((x) => quota[x.id]).filter((x): x is Quota => !!x && !!(x.fiveHour || x.sevenDay))
      .sort((x, y) => (y.at ?? 0) - (x.at ?? 0))[0];
    const v = usageViews(q, now);
    if (!v) continue; // no 5 h or 7 d window (a model limit alone has no column)
    out.push({ id: a.id, names: members.map((x) => x.name), color: a.color, at: q?.at, five: v.five, seven: v.seven, models: v.extras });
  }
  return out;
}
