// Is a font installed? The width of a text is measured with the font and with two different fallbacks: if the font doesn't exist,
// the browser uses the fallback and the width matches its own. (`document.fonts.check` is no good: it says "yes" for nonexistent fonts.)

const SAMPLE = 'mmmmmmmmmmlliWWiiOO0@#{}[]';
let ctx: CanvasRenderingContext2D | null | undefined;

function widthOf(font: string, text: string): number {
  if (ctx === undefined) ctx = typeof document !== 'undefined' ? document.createElement('canvas').getContext('2d') : null;
  if (!ctx) return 0;
  ctx.font = font;
  return ctx.measureText(text).width;
}
const width = (font: string) => widthOf(font, SAMPLE);

const cache = new Map<string, boolean>();
const monoCache = new Map<string, boolean>();

/** Monospaced? An "i" measures the same as a "W" and an "m". Measures the real font, not what its metadata says. */
export function isMonospaced(name: string): boolean {
  const key = name.toLowerCase();
  const hit = monoCache.get(key);
  if (hit !== undefined) return hit;
  const f = `72px '${name.replace(/['"\\]/g, '')}', monospace`;
  const [i, w, m] = ['iiiiiiiiii', 'WWWWWWWWWW', 'mmmmmmmmmm'].map((s) => widthOf(f, s));
  // Without canvas (width 0) it can't be known: it's taken as fine.
  const ok = i === 0 || (Math.abs(i - w) <= i * 0.01 && Math.abs(i - m) <= i * 0.01);
  monoCache.set(key, ok);
  return ok;
}

/** `true` if the font with that name is installed (or if it can't be measured: then nothing is flagged as missing). */
export function isFontInstalled(name: string): boolean {
  const key = name.toLowerCase();
  const hit = cache.get(key);
  if (hit !== undefined) return hit;
  const n = name.replace(/['"\\]/g, '');
  const a = width(`72px '${n}', monospace`);
  const b = width('72px monospace');
  const c = width(`72px '${n}', serif`);
  const d = width('72px serif');
  // Without canvas (width 0) it can't be known: it's taken as fine.
  const ok = a === 0 && b === 0 ? true : a !== b || c !== d;
  cache.set(key, ok);
  return ok;
}
