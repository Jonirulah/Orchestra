// Context menu: item model, on-screen placement and keyboard navigation.
// Pure module (no Svelte or Tauri): tested with node --test. The component is ContextMenu.svelte.

export interface MenuItem {
  id: string;
  label: string;
  /** Shortcut text or note on the right ("/login", "F2"…). */
  hint?: string;
  disabled?: boolean;
  /** Red: destructive action. */
  danger?: boolean;
  /** Separator row (the other fields aren't used). */
  separator?: boolean;
  /** If present, two clicks are needed: the first shows this text ("Click again to confirm"). */
  confirm?: string;
  /** Color dot on the left. */
  swatch?: string;
  /** "Selected" mark (color layer, current layout…). */
  checked?: boolean;
  /** One-level submenu. */
  children?: MenuItem[];
  run?: () => void;
}

/** How long the first press of a "confirm" item takes to wear off. */
export const CONFIRM_MS = 2000;
/** Minimum gap to the window edge. */
export const EDGE = 4;

export const sep = (id = 'sep'): MenuItem => ({ id, label: '', separator: true });

/** Can it be chosen? (not a separator and not disabled). */
export const isEnabled = (it: MenuItem): boolean => !it.separator && !it.disabled;

/** Choosable rows (no separators) — the "visible rows" cap refers to these. */
export function entryCount(items: MenuItem[]): number { return items.filter((i) => !i.separator).length; }

/** Removes separators at the start, at the end and repeated ones (a menu assembled in pieces can leave them loose). */
export function tidy(items: MenuItem[]): MenuItem[] {
  const out: MenuItem[] = [];
  for (const it of items) {
    if (it.separator && (out.length === 0 || out[out.length - 1].separator)) continue;
    out.push(it);
  }
  while (out.length && out[out.length - 1].separator) out.pop();
  return out;
}

/**
 * Top-left corner for a `w`×`h` menu requested at (`x`,`y`) inside a `vw`×`vh` window:
 * it stays where requested if it fits; otherwise it shifts inwards (never outside nor past the margin).
 * If the menu is bigger than the window, the top/left edge wins.
 */
export function clampPosition(x: number, y: number, w: number, h: number, vw: number, vh: number, margin = EDGE): { x: number; y: number } {
  const maxX = vw - w - margin;
  const maxY = vh - h - margin;
  return { x: Math.max(margin, Math.min(x, maxX)), y: Math.max(margin, Math.min(y, maxY)) };
}

export interface Box { left: number; top: number; right: number; bottom: number }

/** Where to open a submenu next to row `parent`: to the right if it fits, otherwise to the left; top aligned with the row. */
export function placeSubmenu(parent: Box, w: number, h: number, vw: number, vh: number, margin = EDGE): { x: number; y: number; side: 'right' | 'left' } {
  const overlap = 4; // overlaps the parent a little so the pointer doesn't cross a gap
  let x = parent.right - overlap;
  let side: 'right' | 'left' = 'right';
  if (x + w > vw - margin) {
    const left = parent.left - w + overlap;
    if (left >= margin) { x = left; side = 'left'; }
  }
  const c = clampPosition(x, parent.top - 5, w, h, vw, vh, margin);
  return { x: c.x, y: c.y, side };
}

/** Next choosable index when pressing ↑ ↓ Home End (wrapping). `-1` if there is none. `cur` = -1: nothing highlighted yet. */
export function moveActive(items: MenuItem[], cur: number, key: string): number {
  const n = items.length;
  if (!items.some(isEnabled)) return -1;
  if (key === 'Home') return items.findIndex(isEnabled);
  if (key === 'End') { for (let i = n - 1; i >= 0; i--) if (isEnabled(items[i])) return i; return -1; }
  const step = key === 'ArrowUp' ? -1 : key === 'ArrowDown' ? 1 : 0;
  if (!step) return cur;
  let i = cur;
  for (let k = 0; k < n; k++) {
    i = i < 0 ? (step > 0 ? 0 : n - 1) : (i + step + n) % n;
    if (isEnabled(items[i])) return i;
  }
  return cur;
}

/** First choosable item (to focus when opened with the keyboard). */
export const firstEnabled = (items: MenuItem[]): number => items.findIndex(isEnabled);

export type Activation =
  | { kind: 'none'; armed: string | null }
  | { kind: 'arm'; armed: string }
  | { kind: 'sub'; armed: string | null }
  | { kind: 'run'; armed: null };

/**
 * What happens when an item is pressed. `armed` = id of the "confirm" item already pressed once (or null).
 * Disabled and separator: nothing. With a submenu: opens it. With `confirm`: the first time it arms, the second it runs.
 */
export function activate(item: MenuItem, armed: string | null): Activation {
  if (!isEnabled(item)) return { kind: 'none', armed };
  if (item.children?.length) return { kind: 'sub', armed: null };
  if (item.confirm && armed !== item.id) return { kind: 'arm', armed: item.id };
  return { kind: 'run', armed: null };
}

/** Text painted now: the confirmation one if the item is armed. */
export const shownLabel = (item: MenuItem, armed: string | null): string => (item.confirm && armed === item.id ? item.confirm : item.label);

/** Native elements that keep their system menu (copy/paste) and the terminal, which has its own. */
export interface TargetLike {
  tagName?: string;
  isContentEditable?: boolean;
  closest?: (sel: string) => unknown;
}
export function keepsNativeMenu(el: TargetLike | null | undefined): boolean {
  if (!el) return false;
  const tag = String(el.tagName ?? '').toLowerCase();
  if (tag === 'input' || tag === 'textarea' || tag === 'select') return true;
  if (el.isContentEditable) return true;
  return !!el.closest?.('.xterm');
}

/** Is it the press that opens the focused element's menu? (Menu key or Shift+F10) */
export const isMenuKey = (e: { key: string; shiftKey?: boolean; ctrlKey?: boolean; altKey?: boolean }): boolean =>
  e.key === 'ContextMenu' || (e.key === 'F10' && !!e.shiftKey && !e.ctrlKey && !e.altKey);
