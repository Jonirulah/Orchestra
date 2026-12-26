// Is this a bad moment to hide and show the webview (compositor_reset.rs)? The page may lose the focus for an instant: a name being
// edited would be committed half-typed, an open menu or list would close, a drag would end. A terminal's own text area is fine.

/** `active`: the focused element. `menuOpen`: a context menu is up. `held`: a mouse button is down. */
export function resetBlocked(active: Pick<Element, 'tagName' | 'classList'> & { isContentEditable?: boolean } | null, menuOpen: boolean, held: boolean): boolean {
  if (menuOpen || held) return true;
  if (!active || active.classList.contains('xterm-helper-textarea')) return false;
  return /^(INPUT|TEXTAREA|SELECT)$/.test(active.tagName) || !!active.isContentEditable;
}
