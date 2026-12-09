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

// ---------- "finished and not seen", quieter sounds (pure; the store applies the result) ----------

/** Less than this working does not count as "finished": a status read from a scan can flip and come back in a moment.
 *  The status is read once per scan (every `scanIntervalSec`, 2 s by default), so with the default it takes the agent
 *  being seen busy in two scans in a row; with a scan of 3 s or more, one is enough. */
export const MIN_WORK_MS = 3000;

/**
 * The last status seen for an agent's pane: since when (ms, time of the scan that first saw it) and since when it has been
 * working on the current turn (`work`: set when it starts working, kept while it waits for a permission in the middle of
 * the turn, dropped when it goes idle).
 */
export interface SeenStatus { status: string; since: number; work?: number }

/** What a status change means, if it deserves a sound: started waiting, or finished after real work. */
export type Transition = 'waiting' | 'done' | null;

/**
 * Transition between the previous status of a pane's agent and the one just read. Statuses: 'busy', 'waiting', 'idle'
 * and, for a remote Claude known only from its status line, 'running' (unknown: never "finished"). The first sighting
 * (no `prev`) never fires: an agent found already waiting or idle when Orchestra starts is not news.
 */
export function transition(prev: SeenStatus | undefined, next: string, now: number, minWorkMs = MIN_WORK_MS): Transition {
  if (!prev || prev.status === next) return null;
  if (next === 'waiting') return 'waiting';
  // busy → idle, or waiting → idle inside a turn (a prompt answered and the turn finished within one scan).
  const work = prev.status === 'busy' ? (prev.work ?? prev.since) : prev.status === 'waiting' ? prev.work : undefined;
  if (next === 'idle' && work !== undefined) return now - work >= minWorkMs ? 'done' : null;
  return null;
}

/** The new `SeenStatus` of a pane after a scan. */
export function nextSeen(prev: SeenStatus | undefined, status: string, now: number): SeenStatus {
  if (prev && prev.status === status) return prev;
  // The turn's work: starts on busy, survives a permission prompt in the middle (busy → waiting → busy), ends otherwise.
  const carried = prev && (prev.status === 'busy' || prev.status === 'waiting') ? prev.work : undefined;
  const work = status === 'busy' ? (carried ?? now) : status === 'waiting' ? carried : undefined;
  return work === undefined ? { status, since: now } : { status, since: now, work };
}

/**
 * The pane the user is looking at: the focused pane of the active tab, with the window in front, and only if it is
 * on screen (not parked in the background, not hidden behind another maximized pane).
 */
export function lookedAt(ws: { focusId?: string; maximizedId?: string; panes: { id: string; parked?: boolean }[] } | undefined, windowFocused: boolean): string | undefined {
  if (!windowFocused || !ws?.focusId) return undefined;
  const p = ws.panes.find((x) => x.id === ws.focusId);
  if (!p || p.parked) return undefined;
  if (ws.maximizedId && ws.maximizedId !== p.id) return undefined;
  return p.id;
}

export interface AttentionCtx {
  now: number;
  /** The pane being looked at (`lookedAt`), if any. */
  lookingId: string | undefined;
  /** The pane still exists in some tab. */
  exists: (paneId: string) => boolean;
}

export interface AttentionScan {
  /** Last status of each agent present in this scan (an agent missing from a scan is forgotten). */
  prev: Record<string, SeenStatus>;
  /** Panes whose agent finished while the user was not looking, and that the user has not looked at since. */
  unseen: Record<string, true>;
  /** Transitions that deserve a sound/notice (never for the pane being looked at), in row order. */
  fired: { paneId: string; tr: Exclude<Transition, null> }[];
}

/**
 * One agent scan. `rows` = the agents found (local and remote), `running` = ids of the panes whose process is running.
 * A pane leaves `unseen` when it is looked at, its agent works or waits again, or its pane stops running or is gone.
 */
export function scanAttention(
  prev: Readonly<Record<string, SeenStatus>>,
  unseen: Readonly<Record<string, true>>,
  rows: readonly { paneId: string; status: string }[],
  running: readonly string[],
  ctx: AttentionCtx,
): AttentionScan {
  const alive = new Set(running);
  const nextPrev: Record<string, SeenStatus> = {};
  const nextUnseen: Record<string, true> = {};
  for (const id of Object.keys(unseen)) if (alive.has(id) && ctx.exists(id)) nextUnseen[id] = true;
  const fired: AttentionScan['fired'] = [];
  for (const r of rows) {
    const p = prev[r.paneId];
    nextPrev[r.paneId] = nextSeen(p, r.status, ctx.now);
    const looking = r.paneId === ctx.lookingId;
    if (r.status === 'busy' || r.status === 'waiting') delete nextUnseen[r.paneId];
    const tr = transition(p, r.status, ctx.now);
    if (!tr || looking) continue;
    fired.push({ paneId: r.paneId, tr });
    if (tr === 'done' && alive.has(r.paneId)) nextUnseen[r.paneId] = true;
  }
  // Looking at a pane clears it, with or without an agent row (Claude may have exited after finishing).
  if (ctx.lookingId) delete nextUnseen[ctx.lookingId];
  return { prev: nextPrev, unseen: nextUnseen, fired };
}

/** Same set of panes? (to avoid replacing the reactive map when nothing changed). */
export function sameMarks(a: Readonly<Record<string, true>>, b: Readonly<Record<string, true>>): boolean {
  const ka = Object.keys(a);
  return ka.length === Object.keys(b).length && ka.every((k) => b[k]);
}

/** Minimum between two Windows notifications about the same pane: a remote status flapping between waiting and busy
 *  (server output, untrusted) must not pile up toasts. */
export const NOTIFY_GAP_MS = 30_000;

export function notifyDue(last: number | undefined, now: number, gap = NOTIFY_GAP_MS): boolean {
  return last === undefined || now - last >= gap || now < last;
}

/** Of several transitions in one scan, the one that sounds: "waiting" wins. */
export function loudest(ts: readonly Transition[]): Transition {
  return ts.includes('waiting') ? 'waiting' : ts.includes('done') ? 'done' : null;
}

/** Look of a pane: "waiting" beats "finished and not seen". */
export function paneMark(waiting: boolean, unseen: boolean): 'waiting' | 'done' | null {
  return waiting ? 'waiting' : unseen ? 'done' : null;
}

export interface TabMarks { waiting: number; done: number }

/** Marks of each tab (only those with something): agents waiting, and panes that finished unseen (and are not waiting). */
export function tabMarks(workspaces: WsLike[], waiting: ReadonlySet<string>, unseen: Readonly<Record<string, true>>): Record<string, TabMarks> {
  const out: Record<string, TabMarks> = {};
  for (const w of workspaces) {
    let nw = 0, nd = 0;
    for (const p of w.panes) {
      if (waiting.has(p.id)) nw++;
      else if (unseen[p.id]) nd++;
    }
    if (nw || nd) out[w.id] = { waiting: nw, done: nd };
  }
  return out;
}

/** Panes of a tab that finished unseen and are not on screen (parked, or behind a maximized pane): the active tab's mark,
 *  since no pane frame shows them. */
export function hiddenDone(ws: { maximizedId?: string; panes: { id: string; parked?: boolean }[] }, unseen: Readonly<Record<string, true>>): number {
  return ws.panes.filter((p) => unseen[p.id] && (p.parked || (!!ws.maximizedId && ws.maximizedId !== p.id))).length;
}

/**
 * Taskbar flash while the window is behind. `start` when an agent just started waiting or the user just left the window
 * with something waiting; `stop` when nothing is waiting any more (the flash would point at nothing). Off = never starts,
 * and stops one already running.
 */
export function flashAction(o: { setting: boolean; focused: boolean; anyWaiting: boolean; newWaiting: boolean; leaving: boolean; flashing: boolean }): 'start' | 'stop' | null {
  if (!o.setting || o.focused) return o.flashing ? 'stop' : null;
  if (!o.anyWaiting) return o.flashing ? 'stop' : null;
  if (o.newWaiting || o.leaving) return 'start';
  return null;
}
