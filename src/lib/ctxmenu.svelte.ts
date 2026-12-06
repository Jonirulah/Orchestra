// Context menu state: only one open at a time in the whole app. Painted by ContextMenu.svelte (mounted once in App).
import { keepsNativeMenu } from './ctxmenu.ts';
import type { MenuItem } from './ctxmenu.ts';

export interface OpenMenu {
  items: MenuItem[];
  x: number;
  y: number;
  /** Opened with the keyboard: the first item is highlighted right away. */
  keyboard: boolean;
  /** Where to return focus on close. */
  returnTo: HTMLElement | null;
  /** Changed on every open so the component resets its internal state. */
  seq: number;
}

class CtxMenuState {
  current = $state<OpenMenu | null>(null);
  private n = 0;

  close(): void { this.current = null; }

  /** Opens `items` at a point of the window. Replaces any open menu. */
  openAt(x: number, y: number, items: MenuItem[], opts: { keyboard?: boolean } = {}): void {
    if (!items.length) return;
    const ae = typeof document !== 'undefined' ? (document.activeElement as HTMLElement | null) : null;
    this.current = { items, x, y, keyboard: !!opts.keyboard, returnTo: ae && ae !== document.body ? ae : null, seq: ++this.n };
  }

  /**
   * Opens `items` for a mouse or keyboard `contextmenu` (Menu key, Shift+F10).
   * With the keyboard the menu appears below the element. Returns false (and does nothing) if the click was on a text field or the terminal.
   */
  openFromEvent(ev: MouseEvent, items: MenuItem[], anchor?: HTMLElement | null): boolean {
    if (keepsNativeMenu(ev.target as HTMLElement | null)) return false;
    ev.preventDefault();
    ev.stopPropagation();
    const fromKeyboard = ev.button !== 2; // right click = button 2; Menu key / Shift+F10 arrive with button 0
    if (fromKeyboard && anchor) this.openBelow(anchor, items);
    else this.openAt(ev.clientX, ev.clientY, items);
    return true;
  }

  /** For Shift+F10 / Menu key on a focused element. */
  openBelow(anchor: HTMLElement, items: MenuItem[]): void {
    const r = anchor.getBoundingClientRect();
    this.openAt(r.left + Math.min(24, r.width / 2), r.bottom - 4, items, { keyboard: true });
  }
}

export const ctxmenu = new CtxMenuState();
