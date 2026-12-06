// Font list of Settings → Terminal: the ones installed on the system (DirectWrite, from Rust) plus the usual
// list (FONT_PRESETS). Only what the WebView can really paint is offered (`usable`, measured on a canvas): a
// font installed with Orchestra open is listed by Rust, but the WebView doesn't see it until Orchestra restarts. Whether it's
// monospaced is measured too (`mono`): Windows's metadata is wrong for real fonts.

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

const low = (s: string) => s.toLowerCase();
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

export function groupFonts(system: readonly InstalledFont[], presets: readonly string[], usable: (name: string) => boolean,
  mono: (name: string) => boolean): FontGroups {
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
