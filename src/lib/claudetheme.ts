// Claude Code themes from Orchestra's terminal themes. Pure module: tested with node --test.
//
// Claude Code (2.1.3xx) reads its own themes from `<CLAUDE_CONFIG_DIR>/themes/<slug>.json`:
//   { "name": "…", "base": "dark" | "light", "overrides": { "<key>": "#rrggbb", … } }
// and they're chosen with /theme (they show as `custom:<slug>`). Each key is a use (text, inline code and permission prompts =
// `permission`, Claude orange, borders, diffs, background of your messages…); markdown has no colors of its own: headings,
// bold and italics use the text color.
//
// The translation keeps the role of each of Claude's built-in colors and takes the color from the theme's palette:
// - greys → the mix of the theme's background and text at the same height as the built-in grey between black and white;
// - colors → the closest hue in the theme's ANSI palette (or the mix of the two neighbours: Claude orange comes from
//   the theme's red + yellow); foreground ones with contrast ≥ 3:1 over the background, background ones (diffs, selection…) at
//   the same contrast ratio between background and text as in Claude;
// - the "shimmer" ones (animation glow) → their base color lightened.

import { CLAUDE_DARK, CLAUDE_LIGHT } from './claudedefaults.ts';
import { allThemes, resolveTheme } from './themes.ts';
import type { TermTheme, ThemeDef } from './themes.ts';

export interface ClaudeTheme {
  name: string;
  base: 'dark' | 'light';
  overrides: Record<string, string>;
}

type RGB = [number, number, number];

/** Keys Claude uses as background (behind text): matched in lightness, not in contrast. */
const BG_KEYS = new Set([
  'diffAdded', 'diffRemoved', 'diffAddedDimmed', 'diffRemovedDimmed', 'diffAddedWord', 'diffRemovedWord', 'selectionBg',
  'userMessageBackground', 'userMessageBackgroundHover', 'composerSidebarBackground', 'bashMessageBackgroundColor',
  'memoryBackgroundColor', 'rate_limit_empty', 'clawd_background',
]);

const CHROMATIC = ['red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'brightRed', 'brightGreen', 'brightYellow', 'brightBlue',
  'brightMagenta', 'brightCyan'] as const;

// ---------- color ----------

export function parseColor(s: string): RGB | null {
  const t = s.trim();
  let m = /^#([0-9a-f]{6})$/i.exec(t);
  if (m) return [0, 2, 4].map((i) => parseInt(m![1].slice(i, i + 2), 16)) as RGB;
  m = /^#([0-9a-f]{3})$/i.exec(t);
  if (m) return [...m[1]].map((c) => parseInt(c + c, 16)) as RGB;
  m = /^rgba?\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})/i.exec(t);
  if (m) return [Number(m[1]), Number(m[2]), Number(m[3])].map((v) => Math.min(255, v)) as RGB;
  return null;
}

export function hex([r, g, b]: RGB): string {
  return '#' + [r, g, b].map((v) => Math.round(Math.min(255, Math.max(0, v))).toString(16).padStart(2, '0')).join('');
}

/** Linear mix of two colors (t = 0 → a, 1 → b). */
export const mix = (a: RGB, b: RGB, t: number): RGB => [0, 1, 2].map((i) => a[i] + (b[i] - a[i]) * t) as RGB;

function lin(v: number): number {
  const c = v / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}
/** Relative luminance (WCAG). */
export function luminance([r, g, b]: RGB): number {
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}
export function contrast(a: RGB, b: RGB): number {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}
/** Lightness on a contrast scale: ln(Y + 0.05). The distance between two colors is the log of their WCAG contrast, so
 *  spreading here keeps the contrast ratio (a diff background readable on black stays readable on Dracula). */
function lightness(c: RGB): number {
  return Math.log(luminance(c) + 0.05);
}
/** HSL hue (0..360) and saturation (0..1). */
function hueSat([r, g, b]: RGB): [number, number] {
  const max = Math.max(r, g, b), min = Math.min(r, g, b), d = max - min;
  if (d === 0) return [0, 0];
  const l = (max + min) / 510;
  const s = d / 255 / (1 - Math.abs(2 * l - 1) || 1);
  let h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  h *= 60;
  return [h < 0 ? h + 360 : h, s];
}
const isNeutral = (c: RGB) => Math.max(...c) - Math.min(...c) < 24 || hueSat(c)[1] < 0.12;
const hueDist = (a: number, b: number) => { const d = Math.abs(a - b) % 360; return d > 180 ? 360 - d : d; };

/** Mix from `from` towards `to` whose lightness ends up as close as possible to `target`. */
function mixToLightness(from: RGB, to: RGB, target: number): RGB {
  let lo = 0, hi = 1;
  const up = lightness(to) > lightness(from);
  for (let i = 0; i < 24; i++) {
    const mid = (lo + hi) / 2;
    const l = lightness(mix(from, to, mid));
    if ((l < target) === up) lo = mid; else hi = mid;
  }
  return mix(from, to, (lo + hi) / 2);
}

// ---------- palette ----------

interface Swatch { c: RGB; h: number }

function palette(t: TermTheme): Swatch[] {
  const out: Swatch[] = [];
  for (const k of CHROMATIC) {
    const c = parseColor(t[k]);
    if (!c || isNeutral(c)) continue;
    out.push({ c, h: hueSat(c)[0] });
  }
  return out;
}

/** The palette color for a hue: the closest, or the mix of the two around it if none is within ≤ 8°. */
function paletteHue(pal: Swatch[], h: number, wantL: number): RGB | null {
  if (!pal.length) return null;
  // Among colors of the same hue (normal and bright), the one with lightness closest to Claude's.
  const pick = (cands: Swatch[]) => cands.reduce((a, b) => (Math.abs(lightness(a.c) - wantL) <= Math.abs(lightness(b.c) - wantL) ? a : b));
  const near = pal.filter((s) => hueDist(s.h, h) <= 8);
  if (near.length) return pick(near).c;
  // Neighbours on each side of the requested hue.
  const signed = (s: Swatch) => { let d = s.h - h; if (d > 180) d -= 360; if (d < -180) d += 360; return d; };
  const below = pal.filter((s) => signed(s) < 0), above = pal.filter((s) => signed(s) > 0);
  if (!below.length || !above.length) return pick(pal.slice().sort((a, b) => hueDist(a.h, h) - hueDist(b.h, h)).slice(0, 2)).c;
  const nb = Math.max(...below.map(signed)), na = Math.min(...above.map(signed));
  // Neighbours too far apart (more than 120° between them): no hue is invented, the closest is taken.
  if (na - nb > 120) return (Math.abs(nb) <= na ? pick(below.filter((s) => signed(s) === nb)) : pick(above.filter((s) => signed(s) === na))).c;
  const a = pick(below.filter((s) => signed(s) === nb)).c, b = pick(above.filter((s) => signed(s) === na)).c;
  return mix(a, b, -nb / (na - nb));
}

// ---------- translation ----------

const SHIMMER = /(?:Shimmer|_shimmer)(?=_FOR_|$)/;

/** Base key of a "shimmer": claudeShimmer → claude, claudeBlueShimmer_FOR_SYSTEM_SPINNER → claudeBlue_FOR_SYSTEM_SPINNER. */
export function shimmerBase(key: string): string | null {
  return SHIMMER.test(key) ? key.replace(SHIMMER, '') : null;
}

export function claudeThemeFor(name: string, t: TermTheme): ClaudeTheme {
  const bg = parseColor(t.background) ?? [0, 0, 0];
  const fg = parseColor(t.foreground) ?? [255, 255, 255];
  const dark = luminance(bg) < luminance(fg);
  const ref = dark ? CLAUDE_DARK : CLAUDE_LIGHT;
  const refBg: RGB = dark ? [0, 0, 0] : [255, 255, 255];
  const refFg: RGB = dark ? [255, 255, 255] : [0, 0, 0];
  const [lBg, lFg, lRefBg, lRefFg] = [lightness(bg), lightness(fg), lightness(refBg), lightness(refFg)];
  // Height of a Claude color between its background and its text, carried over to the theme's.
  const rel = (c: RGB) => Math.min(1, Math.max(0, (lightness(c) - lRefBg) / (lRefFg - lRefBg)));
  const atRel = (c: RGB) => lBg + rel(c) * (lFg - lBg);
  const pal = palette(t);
  const lighter = lightness(fg) > lightness(bg) ? fg : bg;
  const textMin = Math.min(4.5, 0.8 * contrast(fg, bg));

  const out: Record<string, string> = {};
  const computed: Record<string, RGB> = {};
  const keys = Object.keys(ref);
  // Base colors first, then the "shimmer" ones (they come from their already translated base).
  for (const key of [...keys.filter((k) => !shimmerBase(k)), ...keys.filter((k) => shimmerBase(k))]) {
    const c = parseColor(ref[key])!;
    const base = shimmerBase(key);
    let v: RGB;
    if (base && computed[base]) {
      v = mix(computed[base], lighter, 0.35);
    } else if (isNeutral(c)) {
      v = mixToLightness(bg, fg, atRel(c));
    } else if (BG_KEYS.has(key)) {
      // Background with the palette hue and Claude's contrast ratio (a dark green diff stays dark).
      // If that lightness falls between the background and the color, the two are mixed; if it falls beyond, the color goes towards the text.
      const want = atRel(c);
      const p = paletteHue(pal, hueSat(c)[0], want) ?? c;
      const lp = lightness(p);
      v = (want - lBg) * (lp - want) >= 0 ? mixToLightness(bg, p, want) : mixToLightness(p, fg, want);
    } else {
      const p = paletteHue(pal, hueSat(c)[0], lightness(c)) ?? c;
      v = p;
      // Readable foreground: contrast ≥ 3:1 with the background; if it falls short, it moves towards the text color.
      for (let i = 1; contrast(v, bg) < 3 && i <= 10; i++) v = mix(p, fg, i / 10);
    }
    if (BG_KEYS.has(key)) {
      // Behind text: the text on top must be readable (≥ 4.5:1, or 80 % of the theme's contrast if it gives no more).
      const from = v;
      for (let i = 1; contrast(fg, v) < textMin && i <= 20; i++) v = mix(from, bg, i / 20);
    }
    computed[key] = v;
    out[key] = hex(v);
  }
  return { name, base: dark ? 'dark' : 'light', overrides: out };
}

/** File name (without .json) and theme name in Claude: `custom:orchestra-<id>`. */
export function claudeThemeSlug(id: string): string {
  return 'orchestra-' + id.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
}

/** Theme that follows the terminal's: Orchestra rewrites it when the theme changes; in Claude it's chosen once. */
export const FOLLOW_SLUG = 'orchestra-terminal';

export interface ClaudeThemeFile {
  /** File name without .json (= `custom:<slug>` in Claude). */
  slug: string;
  json: string;
}

/** All the theme files: one per Orchestra theme (built-in and custom) and the one that follows the terminal's. */
export function claudeThemeFiles(custom: readonly ThemeDef[], currentId: string, followName: string): ClaudeThemeFile[] {
  const file = (slug: string, name: string, t: TermTheme): ClaudeThemeFile => ({ slug, json: `${JSON.stringify(claudeThemeFor(name, t), null, 2)}
` });
  const out = allThemes(custom).map((e) => file(claudeThemeSlug(e.id), e.id === 'orchestra' ? e.label : `Orchestra · ${e.label}`, e.theme));
  out.push(file(FOLLOW_SLUG, followName, resolveTheme(currentId, custom)));
  // Two custom themes whose name gives the same slug: the first one stays.
  const seen = new Set<string>();
  return out.filter((f) => !seen.has(f.slug) && seen.add(f.slug));
}
