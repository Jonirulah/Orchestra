// Command palette (Ctrl+Shift+P): which entries match what is typed and in which group they go. Pure module (no Svelte or
// Tauri): tested with node --test. The entries themselves (and what they run) are built in Palette.svelte.

/** Groups, in the order they are shown. "open" = open something new (accounts, hosts, shells); "panes" = jump to an open pane. */
export type PalGroup = 'open' | 'panes' | 'saved' | 'commands';
export const PAL_GROUPS: readonly PalGroup[] = ['open', 'panes', 'saved', 'commands'];

/** Most entries shown per group: a long list of hosts or panes never pushes the commands out. */
export const PAL_LIMIT = 40;

/** Lower case and no accents: "Señal Ópera" → "senal opera" (NFD, then the combining marks are dropped). */
export function fold(s: string): string {
  return s.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();
}

/** Every word of the query appears in the label or the hint (case and accents ignored). An empty query matches all. */
export function matches(item: { label: string; hint?: string }, query: string): boolean {
  const words = fold(query).split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const hay = fold(`${item.label} ${item.hint ?? ''}`);
  return words.every((w) => hay.includes(w));
}

/**
 * The entries that match, grouped (groups in `PAL_GROUPS` order, entries in their own order, empty groups left out),
 * each group capped at `limit`.
 */
export function groupMatches<T extends { group: PalGroup; label: string; hint?: string }>(items: readonly T[], query: string, limit = PAL_LIMIT): { group: PalGroup; items: T[] }[] {
  const out: { group: PalGroup; items: T[] }[] = [];
  for (const group of PAL_GROUPS) {
    const hit = items.filter((it) => it.group === group && matches(it, query)).slice(0, Math.max(0, limit));
    if (hit.length) out.push({ group, items: hit });
  }
  return out;
}

/** Open panes of every tab, tab by tab: what the palette offers to jump to. */
export function paneEntries(workspaces: readonly { id: string; name: string; panes: readonly { id: string; title: string; icon: string }[] }[]):
  { paneId: string; wsId: string; title: string; tab: string; icon: string }[] {
  return workspaces.flatMap((w) => w.panes.map((p) => ({ paneId: p.id, wsId: w.id, title: p.title, tab: w.name, icon: p.icon })));
}
