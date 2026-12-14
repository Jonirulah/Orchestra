// Workspace tabs: what closing one cuts, reordering by drag or keyboard, and the tab shortcuts.
// Pure module (no Svelte or Tauri): tested with node --test.

/** What closing a set of panes cuts. `working` and `waiting` come from the agent scan; `kept` are remote Claude panes kept alive
 *  in tmux: closing a tab only disconnects them, and their Claude goes on on the server with no pane to reattach it. */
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

/** Closing asks first when something would be cut: an agent working or waiting for an answer (with «Ask before closing» on),
 *  or a kept-alive session (always, as its pane's own close button does). */
export function closeNeedsAsk(i: CloseImpact, confirmClose: boolean): boolean {
  return i.kept > 0 || (confirmClose && i.working + i.waiting > 0);
}

/**
 * Ctrl+Shift+W on the focused pane. `none`: an auto-repeat (holding the keys must never confirm a close) or a dialog owns the
 * keyboard. `remove`: a held pane (it never ran here, so removing it ends nothing). `ask`: the pane's own close button decides,
 * with its confirmation (a kept-alive session always asks; others with «Ask before closing» unless they exited).
 */
export function closeKeyAction(o: { repeat: boolean; modal: boolean; held: boolean }): 'none' | 'remove' | 'ask' {
  if (o.repeat || o.modal) return 'none';
  return o.held ? 'remove' : 'ask';
}

/** Moves the item at `from` to position `to` (the ones in between shift). The same array when there is nothing to move, so
 *  nothing is persisted for nothing. */
export function moveItem<T>(list: readonly T[], from: number, to: number): T[] {
  if (!Number.isInteger(from) || from < 0 || from >= list.length || !Number.isFinite(to)) return list as T[];
  const dest = Math.max(0, Math.min(list.length - 1, Math.trunc(to)));
  if (dest === from) return list as T[];
  const out = [...list];
  const [moved] = out.splice(from, 1);
  out.splice(dest, 0, moved as T);
  return out;
}

/** Where a dragged tab lands: how many of the OTHER tabs have their centre left of the pointer. That is its final index. */
export function tabDropIndex(x: number, others: readonly { left: number; width: number }[]): number {
  return others.filter((r) => r.left + r.width / 2 < x).length;
}

/** Pixels the pointer has to travel with the button down before a press on a tab becomes a drag (clicks and double clicks stay). */
export const TAB_DRAG_THRESHOLD = 5;

export interface KeyLike { key: string; code: string; ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean }

export type TabKey = { type: 'move'; delta: 1 | -1 } | { type: 'index'; n: number } | null;

/**
 * Ctrl+Shift+PageUp / PageDown: move the active tab left / right. Ctrl+Alt+1…9: go to tab N.
 * On Windows AltGr arrives as Ctrl+Alt: on a Spanish keyboard AltGr+2 is «@» and AltGr+3 «#». It only counts when the key
 * yields its own digit, so whatever AltGr types still reaches the terminal. (Ctrl+PageUp / PageDown, previous / next tab, is
 * handled by the store as before.)
 */
export function tabShortcut(e: KeyLike): TabKey {
  if (e.metaKey) return null;
  if (e.ctrlKey && e.shiftKey && !e.altKey && (e.code === 'PageUp' || e.code === 'PageDown')) {
    return { type: 'move', delta: e.code === 'PageDown' ? 1 : -1 };
  }
  if (e.ctrlKey && e.altKey && !e.shiftKey) {
    const m = /^(?:Digit|Numpad)([1-9])$/.exec(e.code);
    if (m && e.key === m[1]) return { type: 'index', n: Number(m[1]) };
  }
  return null;
}
