// "Which agent is waiting for you": which one to jump to with Ctrl+Shift+A, which rows the "Need attention" block shows and how many
// are waiting in each tab. Pure module (no Svelte or Tauri): tested with node --test.

export interface WsLike { id: string; panes: { id: string; parked?: boolean }[] }

/** Panes in the order they're walked: tab by tab, and within each one in its order. */
export function paneOrder(workspaces: WsLike[]): { paneId: string; wsId: string }[] {
  return workspaces.flatMap((w) => w.panes.map((p) => ({ paneId: p.id, wsId: w.id })));
}

/**
 * Next waiting agent from the focused pane, rotating: the first one waiting AFTER the current one in the
 * global order (tabs included) and, on reaching the end, back to the start. If the current one is the only one waiting, itself.
 * null = none is waiting.
 */
export function nextWaiting(order: { paneId: string }[], waiting: ReadonlySet<string>, current: string | undefined): string | null {
  const ids = order.map((o) => o.paneId).filter((id) => waiting.has(id));
  if (!ids.length) return null;
  const pos = current === undefined ? -1 : order.findIndex((o) => o.paneId === current);
  if (pos < 0) return ids[0];
  for (let k = 1; k <= order.length; k++) {
    const id = order[(pos + k) % order.length].paneId;
    if (waiting.has(id)) return id;
  }
  return ids[0];
}

/** How many agents are waiting within each tab (only the tabs that have some). */
export function waitingPerWs(workspaces: WsLike[], waiting: ReadonlySet<string>): Record<string, number> {
  const out: Record<string, number> = {};
  for (const w of workspaces) {
    const n = w.panes.filter((p) => waiting.has(p.id)).length;
    if (n) out[w.id] = n;
  }
  return out;
}

export interface WaitRow { paneId: string; title: string; asks: string; sinceSec: number }

/** Rows of the "Need attention" block: the one waiting longest, first. */
export function waitRows(
  agents: { paneId: string; status: string; title?: string; name?: string; waitingFor?: string }[],
  since: Readonly<Record<string, number>>,
  nowMs: number,
  paneTitle: (id: string) => string | undefined,
): WaitRow[] {
  return agents
    .filter((a) => a.status === 'waiting' && paneTitle(a.paneId) !== undefined)
    .map((a) => ({
      paneId: a.paneId,
      title: paneTitle(a.paneId) || a.title || a.name || '',
      asks: (a.waitingFor ?? '').trim(),
      sinceSec: Math.max(0, Math.floor((nowMs - (since[a.paneId] ?? nowMs)) / 1000)),
    }))
    .sort((x, y) => y.sinceSec - x.sinceSec || x.title.localeCompare(y.title));
}

/** "For how long", compact: "45 s", "3 min", "2 h"; empty if it just started (less than 5 s). */
export function fmtSince(sec: number): string {
  const s = Math.max(0, Math.floor(sec));
  if (s < 5) return '';
  if (s < 60) return `${s} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min`;
  return `${Math.floor(s / 3600)} h`;
}

/**
 * Updates "waiting since" with a new scan: keeps the instant of those already waiting, records `now` for
 * those that just started and forgets those no longer waiting. Returns the new map and those that started waiting.
 */
export function trackWaiting(prev: Readonly<Record<string, number>>, waitingNow: string[], now: number): { since: Record<string, number>; started: string[] } {
  const since: Record<string, number> = {};
  const started: string[] = [];
  for (const id of waitingNow) {
    if (prev[id] !== undefined) since[id] = prev[id];
    else { since[id] = now; started.push(id); }
  }
  return { since, started };
}

/** Should attention be called outside the window? Only if the window isn't in front. */
export function alertPlan(focused: boolean, notifySetting: boolean): { flash: boolean; notify: boolean } {
  return { flash: !focused, notify: !focused && notifySetting };
}
