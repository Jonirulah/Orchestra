// Window transparency (Settings → General → Opacity / Effect). Pure module: tested with node --test.
//
// With opacity < 100 % the window becomes "glass" (glass.rs: DWM with per-pixel alpha + WebView2 without background) and the
// page paints its background with alpha. So the opacity is the same across the whole window, each pixel has ONE single
// translucent painter (stacking two layers at 60 % gives 84 %): with `html.glass` the body doesn't paint and what paints is
// the sidebar, the tab bar, the status bar, and each pane's header and body (see app.css).
// xterm leaves its background at alpha 0 (the pane body paints it) and with allowTransparency the text comes out opaque.
// Menus, dialogs, settings, cards and drawers don't change: they stay opaque.

import type { WindowEffect } from './settings.ts';

/** Is glass needed? Only below 100 %: at 100 everything stays exactly as always. */
export function isGlass(opacity: number): boolean {
  return Number.isFinite(opacity) && opacity < 100;
}

/** Alpha (0..1) of the backgrounds for an opacity in %, clamped to 30..100. */
export function glassAlpha(opacity: number): number {
  if (!Number.isFinite(opacity)) return 1;
  return Math.round(Math.min(100, Math.max(30, opacity))) / 100;
}

/** What is requested from the window: without glass there's no effect (with everything opaque it wouldn't show). */
export function windowLook(opacity: number, effect: WindowEffect): { glass: boolean; effect: WindowEffect } {
  const glass = isGlass(opacity);
  return { glass, effect: glass ? effect : 'none' };
}

/**
 * xterm background with glass: the same color with alpha 0 (the pane's `.body` paints it, with the window's alpha).
 * The color is kept in case xterm uses it (inverse video: with allowTransparency the text is painted opaque).
 */
export function clearBackground(color: string): string {
  const m = /^#([0-9a-f]{6})$/i.exec(color);
  if (!m) return 'rgba(0,0,0,0)';
  const n = parseInt(m[1], 16);
  return `rgba(${(n >> 16) & 255},${(n >> 8) & 255},${n & 255},0)`;
}
