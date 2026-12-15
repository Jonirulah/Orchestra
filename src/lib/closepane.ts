// Closing a pane: ONE decision for every way of doing it (audit P-08: UI-05). The header's x, Ctrl+Shift+W, the connection
// overlays, the agents tree, the sidebar's host sessions and background panes, a held pane's Remove and a detached session's End
// all call `app.requestClosePane`, which asks this module. The store's destructive close is private: no component can skip it.
// Pure module (no Svelte or Tauri): tested with node --test.

/** What the decision needs to know about the pane. */
export interface CloseFacts {
  /** A held pane never ran here: removing it ends nothing (its kept session may be another pane's). */
  held: boolean;
  /** A remote Claude kept alive in tmux: closing it ends that session on the server, so it ALWAYS asks, even exited (its
   *  ssh dropped, the session is still there). */
  kept: boolean;
  /** Its process exited: nothing left to cut here. */
  exited: boolean;
}

/** How long a first click (or Ctrl+Shift+W) stays armed waiting for the second one. */
export const CLOSE_ARM_MS = 2200;

/** A second request sooner than this after the first does not confirm (a double-click is not two decisions). */
export const CLOSE_MIN_GAP_MS = 300;

/** The pane that is armed, when, and until when (epoch ms). One at a time: arming another pane disarms the previous one. */
export interface CloseArm { id: string; at: number; until: number }

/** Does closing this pane need a second click? */
export function closeNeedsConfirm(f: CloseFacts, confirmClose: boolean): boolean {
  if (f.held) return false;
  if (f.kept) return true;
  if (f.exited) return false;
  return confirmClose;
}

/**
 * A close request on `id` at `now`. `close`: close it now (it needs no confirmation, or this is the confirming second request
 * on the same armed pane, in time). `arm`: the first request; `arm` is what to keep. A request on ANOTHER pane never confirms
 * the armed one: it arms (or closes) its own pane.
 */
export function closeStep(id: string, f: CloseFacts, confirmClose: boolean, arm: CloseArm | null, now: number):
  { act: 'close'; arm: null } | { act: 'arm'; arm: CloseArm } {
  if (!closeNeedsConfirm(f, confirmClose)) return { act: 'close', arm: null };
  if (arm && arm.id === id && now <= arm.until) {
    if (now - arm.at < CLOSE_MIN_GAP_MS) return { act: 'arm', arm }; // the same click twice: still armed, not confirmed
    return { act: 'close', arm: null };
  }
  return { act: 'arm', arm: { id, at: now, until: now + CLOSE_ARM_MS } };
}

/** Is `id` the armed pane at `now`? */
export function isArmed(arm: CloseArm | null, id: string, now: number): boolean {
  return !!arm && arm.id === id && now <= arm.until;
}

/** What closing a set of panes cuts (a whole tab, or every tab but one). `working` and `waiting` come from the agent scan; `kept`
 *  are remote Claude panes kept alive in tmux: closing a TAB only disconnects them (the tab goes to Recently closed and reopening it
 *  reattaches), while closing one PANE ends its session on the server. */
export interface CloseImpact { panes: number; working: number; waiting: number; kept: number }

interface AgentLike { paneId: string; status: string; subagents?: readonly { state: string }[] }

/** An agent counts as working when busy, when its kind can't tell (Codex and Antigravity only say 'running'), or when it is
 *  idle with subagents still running. */
function working(a: AgentLike): boolean {
  return a.status === 'busy' || a.status === 'running' || (a.status === 'idle' && !!a.subagents?.some((s) => s.state === 'running'));
}

export function closeImpact(panes: readonly { id: string; remote?: { tmux?: string } }[], agents: readonly AgentLike[]): CloseImpact {
  const ids = new Set(panes.map((p) => p.id));
  const mine = agents.filter((a) => ids.has(a.paneId));
  return {
    panes: panes.length,
    working: mine.filter(working).length,
    waiting: mine.filter((a) => a.status === 'waiting').length,
    kept: panes.filter((p) => !!p.remote?.tmux).length,
  };
}

/** Closing tabs asks first when something would be cut: an agent working or waiting for an answer (with «Ask before closing»
 *  on), or a kept-alive session (always, as a pane's own close does). */
export function closeNeedsAsk(i: CloseImpact, confirmClose: boolean): boolean {
  return i.kept > 0 || (confirmClose && i.working + i.waiting > 0);
}

/**
 * Ctrl+Shift+W on the focused pane. `none`: an auto-repeat (holding the keys must never confirm a close) or a dialog owns the
 * keyboard. `request`: the same request as a click on the pane's x (`closeStep` decides whether it asks).
 */
export function closeKeyAction(o: { repeat: boolean; modal: boolean }): 'none' | 'request' {
  return o.repeat || o.modal ? 'none' : 'request';
}
