// Font list of Settings → Terminal: the ones installed on the system (DirectWrite, from Rust) plus the usual
// list (FONT_PRESETS). Only what the WebView can really paint is offered (`usable`, measured on a canvas): a
// font installed with Orchestra open is listed by Rust, but the WebView doesn't see it until Orchestra restarts. Whether it's
// monospaced is measured too (`mono`): Windows's metadata is wrong for real fonts. The fonts Orchestra ships (BUNDLED_FONTS) are
// always usable and monospaced: the canvas measurement would call a web font that has not loaded yet "missing".

const low = (s: string) => s.toLowerCase();

/** Terminal fonts that ship with Orchestra (src/fonts.css: Microsoft's Cascadia Code file, @fontsource subsets for the others): always available, whatever is installed.
 *  The names are the fonts' own family names, so a saved `fontFamily` of 'Cascadia Code' uses the bundled copy. */
export const BUNDLED_FONTS = ['Cascadia Code', 'JetBrains Mono', 'Fira Code'] as const;

/** Does Orchestra ship this family (case-insensitive)? */
export function isBundledFont(name: string): boolean {
  const n = low(name.replace(/['"]/g, '').trim());
  return BUNDLED_FONTS.some((b) => low(b) === n);
}

/** The bundled family to load before xterm measures its cells: the first family of a CSS list when Orchestra ships it. */
export function bundledToLoad(css: string): string | null {
  const first = firstFamily(css);
  return BUNDLED_FONTS.find((b) => low(b) === low(first)) ?? null;
}

/** Every bundled family anywhere in a CSS list (in order): the fallbacks count too, since they are web fonts that shadow an
 *  installed copy and must be loaded before xterm measures (a missing first font, or characters the first font lacks). */
export function bundledInStack(css: string): string[] {
  const names = css.split(',').map((p) => low(p.replace(/['"]/g, '').trim()));
  return BUNDLED_FONTS.filter((b) => names.includes(low(b))).sort((a, b) => names.indexOf(low(a)) - names.indexOf(low(b)));
}

/** An installed family, as `list_fonts` returns it. */
export interface InstalledFont {
  name: string;
  /** Installed after Orchestra started. */
  newSinceStart: boolean;
}

export interface FontGroups {
  /** Monospaced ones that can be used now. */
  mono: string[];
  /** Installed and usable, but not monospaced (letters don't line up in columns). */
  other: string[];
  /** Installed with Orchestra open: it has to be restarted to use them. */
  restart: string[];
  /** From the usual list, not installed. */
  missing: string[];
}

const byName = (a: string, b: string) => a.localeCompare(b, 'en', { sensitivity: 'base' });

function uniq(names: string[], skip: Set<string> = new Set()): string[] {
  const seen = new Set(skip);
  const out: string[] = [];
  for (const n of names) {
    if (seen.has(low(n))) continue;
    seen.add(low(n));
    out.push(n);
  }
  return out.sort(byName);
}

export function groupFonts(system: readonly InstalledFont[], presets: readonly string[], isUsable: (name: string) => boolean,
  isMono: (name: string) => boolean, bundled: readonly string[] = BUNDLED_FONTS): FontGroups {
  const shipped = new Set(bundled.map(low));
  const usable = (n: string) => shipped.has(low(n)) || isUsable(n);
  const mono = (n: string) => shipped.has(low(n)) || isMono(n);
  presets = [...presets, ...bundled];
  const restart = uniq(system.filter((f) => f.newSinceStart && !usable(f.name)).map((f) => f.name));
  const restartSet = new Set(restart.map(low));
  const ok = system.filter((f) => !restartSet.has(low(f.name)) && usable(f.name));
  const monoList = uniq([...ok.filter((f) => mono(f.name)).map((f) => f.name), ...presets.filter((p) => usable(p))]);
  const monoSet = new Set(monoList.map(low));
  const other = uniq(ok.filter((f) => !mono(f.name)).map((f) => f.name), monoSet);
  const missing = uniq(presets.filter((p) => !usable(p) && !restartSet.has(low(p))));
  return { mono: monoList, other, restart, missing };
}

/** The first name of a CSS font list, without quotes. */
export function firstFamily(css: string): string {
  return css.split(',')[0].replace(/['"]/g, '').trim();
}
