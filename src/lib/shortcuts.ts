// Shortcut list for the settings dialog (read-only). Must mirror store.handleShortcut and terminals.ts.
// Texts are stored as i18n KEYS (not as text) because this is a module constant: the component
// calls t() when painting. Key combinations aren't translated.
import { t, type Key } from './i18n.ts';

/** `keys` is the combination as is except the `{arrows}` marker (the words "Arrow keys" / "flechas"), which comes from an i18n key. */
export interface ShortcutGroup { titleKey: Key; items: { keys: string; whatKey: Key }[] }

/** Text of a combination ready to paint: resolves `{arrows}` in the current language. Call when painting, not at module level. */
export function comboText(keys: string): string {
  return keys.replace('{arrows}', () => t('shortcuts.keyArrows'));
}

export const SHORTCUTS: ShortcutGroup[] = [
  {
    titleKey: 'shortcuts.groupApp',
    items: [
      { keys: 'Ctrl+,', whatKey: 'shortcuts.openSettings' },
      { keys: 'Ctrl+Shift+P', whatKey: 'shortcuts.palette' },
      { keys: 'Ctrl+Shift+B', whatKey: 'shortcuts.toggleSidebar' },
      { keys: 'Ctrl+Shift+A', whatKey: 'shortcuts.nextWaiting' },
      { keys: 'Esc', whatKey: 'shortcuts.closeDialog' },
    ],
  },
  {
    titleKey: 'shortcuts.groupPanes',
    items: [
      { keys: 'Ctrl+Shift+N', whatKey: 'shortcuts.newSession' },
      { keys: 'Ctrl+Shift+T', whatKey: 'shortcuts.newTerminal' },
      { keys: 'Ctrl+Shift+W', whatKey: 'shortcuts.closePane' },
      { keys: 'Ctrl+Shift+Enter', whatKey: 'shortcuts.maximizePane' },
      { keys: 'Ctrl+Shift+F', whatKey: 'shortcuts.searchPane' },
      { keys: 'Alt+{arrows}', whatKey: 'shortcuts.movePaneFocus' },
      { keys: 'Alt+Shift+{arrows}', whatKey: 'shortcuts.swapPane' },
      { keys: 'Alt+1 … Alt+9', whatKey: 'shortcuts.gotoPane' },
      { keys: 'Ctrl+PageUp / PageDown', whatKey: 'shortcuts.switchWorkspace' },
      { keys: 'Ctrl+Shift+PageUp / PageDown', whatKey: 'shortcuts.moveWorkspace' },
      { keys: 'Ctrl+Alt+1 … Ctrl+Alt+9', whatKey: 'shortcuts.gotoWorkspace' },
    ],
  },
  {
    titleKey: 'shortcuts.groupText',
    items: [
      { keys: 'Ctrl+Plus  /  Ctrl+Minus', whatKey: 'shortcuts.fontSize' },
      { keys: 'Ctrl+0', whatKey: 'shortcuts.fontReset' },
      { keys: 'Ctrl+C', whatKey: 'shortcuts.copySmart' },
      { keys: 'Ctrl+Shift+C', whatKey: 'shortcuts.copy' },
      { keys: 'Ctrl+V', whatKey: 'shortcuts.paste' },
      { keys: 'Ctrl+V', whatKey: 'shortcuts.pasteImage' },
    ],
  },
];
