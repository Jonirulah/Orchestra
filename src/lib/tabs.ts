// Workspace tabs: reordering by drag or keyboard, and the tab shortcuts.
// Pure module (no Svelte or Tauri): tested with node --test.

// What closing tabs cuts and whether it asks live with the pane-close decision (closepane.ts): one file for every close rule.
export { closeImpact, closeNeedsAsk } from './closepane.ts';
export type { CloseImpact } from './closepane.ts';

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
