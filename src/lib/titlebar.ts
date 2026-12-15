// Window chrome (Settings → General → "Use the system title bar"). Pure module: tested with node --test.
//
// The main window is undecorated (tauri.conf.json): the minimize, maximize/restore and close buttons live at the right end of
// the top bar (WindowControls.svelte), and the bar's empty space drags the window (Tauri's `data-tauri-drag-region`). The
// setting brings Windows' own title bar back; titlebar.rs applies the saved choice at start, the store switches it live.

import type { Key } from './i18n.ts';

export type WindowButton = 'minimize' | 'maximize' | 'restore' | 'close';

/** i18n keys of the buttons' tooltip and accessible name. */
export const LABEL_KEY: Record<WindowButton, Key> = {
  minimize: 'topbar.window.minimize',
  maximize: 'topbar.window.maximize',
  restore: 'topbar.window.restore',
  close: 'topbar.window.close',
};

/** The middle button: "restore down" while the window is maximized, "maximize" otherwise (as Windows' own caption). */
export function middleButton(maximized: boolean): Exclude<WindowButton, 'minimize' | 'close'> {
  return maximized ? 'restore' : 'maximize';
}

/**
 * Whether Orchestra draws its own window buttons. `decorated` is what the window says (`isDecorated()`), null while unknown.
 * Only an undecorated window gets them: with Windows' caption shown they would be a second set. The browser demo has no
 * window, so it shows them (they do nothing there) to look like the app. While unknown in the app, the loaded setting decides.
 */
export function showWindowControls(o: { inTauri: boolean; decorated: boolean | null; systemTitleBar: boolean; settled: boolean }): boolean {
  if (!o.inTauri) return true;
  if (o.decorated !== null) return !o.decorated;
  // Not known yet: before the saved settings are in (`settled`), nothing (a caption may already be there); after, the setting.
  return o.settled && !o.systemTitleBar;
}
