// Nothing may reload the page: a reload drops every terminal view (and the panes' live state) at once. WebView2 reloads on F5,
// Ctrl+R and Ctrl+Shift+R, and its own right-click menu has "Refresh"; Tauri turns neither off, in dev or release builds (release
// builds also turn WebView2's browser keys off natively: main.rs `no_browser_keys`). A file dropped where nothing takes it would
// open in place of the app. Pure decisions here, the listeners in App.svelte.

/** The parts of a KeyboardEvent the decision needs. */
export interface KeyLike {
  key: string;
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
}

/** F5 (with any modifier) or Ctrl+R / Ctrl+Shift+R: the keys WebView2 reloads the page with. */
export function isReloadKey(ev: KeyLike): boolean {
  if (ev.key === 'F5' || ev.code === 'F5' || ev.key === 'BrowserRefresh' || ev.code === 'BrowserRefresh') return true;
  const r = ev.code === 'KeyR' || ev.key === 'r' || ev.key === 'R';
  return r && (ev.ctrlKey || ev.metaKey) && !ev.altKey;
}

/** The parts of a contextmenu event the decision needs. */
export interface MenuLike {
  /** Orchestra's own menu (or a component) already handled it. */
  defaultPrevented: boolean;
  /** The target is a text field: its native menu has cut / copy / paste / spelling, and no "Refresh". */
  editable: boolean;
  shiftKey: boolean;
  /** Dev build: Shift + right click keeps the native menu, for "Inspect". */
  dev: boolean;
}

/** Should the native WebView2 menu be suppressed? Everywhere Orchestra shows no menu of its own, except text fields (and
 *  Shift + right click in a dev build). */
export function blockNativeMenu(ev: MenuLike): boolean {
  if (ev.defaultPrevented) return false; // already suppressed
  if (ev.editable) return false;
  if (ev.dev && ev.shiftKey) return false;
  return true;
}

/** Is this element a text field (input that takes text, textarea, contenteditable)? xterm's hidden helper textarea is not: a
 *  right click on a terminal is Orchestra's (copy / paste), handled before this. */
export function isEditableTarget(el: { tagName?: string; type?: string; isContentEditable?: boolean; classList?: { contains(c: string): boolean } } | null): boolean {
  if (!el) return false;
  if (el.isContentEditable) return true;
  const tag = (el.tagName ?? '').toLowerCase();
  if (tag === 'textarea') return !el.classList?.contains('xterm-helper-textarea');
  if (tag !== 'input') return false;
  const type = (el.type ?? 'text').toLowerCase();
  return ['text', 'search', 'url', 'email', 'password', 'tel', 'number', ''].includes(type);
}
