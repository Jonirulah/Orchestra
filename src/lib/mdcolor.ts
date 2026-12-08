// Color for Claude Code's markdown, painted "on top" in the terminal itself. Pure module: tested with node --test.
//
// Claude Code (2.1.322, checked with real captures in src/lib/fixtures/claude/) doesn't color markdown, it only
// styles it, and the text uses the terminal's DEFAULT foreground (SGR 39), not truecolor:
//   title `#`   = ESC[1m ESC[3m ESC[4m   (bold + italic + underline)
//   `##`…       = ESC[1m                 (like bold)
//   **bold**    = ESC[1m … ESC[22m
//   *italic*    = ESC[3m … ESC[23m
//   `code`      = its own truecolor (left alone)
// The rewriter tracks the output's SGR state and, when the text has no color of its own (default foreground or Claude's
// "text" color), adds after each SGR a color from the theme palette for the title, bold or italic, and
// removes it (back to the real color) when it stops applying. It never modifies or removes output bytes: it only inserts
// complete SGRs right after an already finished SGR, so a chunk split mid-sequence or mid-UTF-8 character passes through
// as is (xterm joins it) and the parser state is kept between chunks.
//
// The inserted color is NOT truecolor but three slots of the 256-color palette (MD_SLOTS: `ESC[38;5;Nm`), and the
// RGB of each slot is set by the pane's xterm theme (`mdTermTheme`: `extendedAnsi` with the standard palette and the three
// slots with `mdPalette(theme)`). So when the theme changes, xterm also repaints the text already written. The slots are only
// redefined in panes with the rewriter active (Claude's): in the others 253-255 are still the usual grays.
// The colors the user picks in Settings (`claudeMdColors`) replace the automatic ones: `mdPalette(theme, own)`.

import { contrast, hex, luminance, mix, parseColor } from './claudetheme.ts';
import type { TermTheme } from './themes.ts';
import { providerOf } from './model.ts';
import { kindOf } from './agentkinds.ts';
import type { Account, Pane } from './model.ts';
import type { ClaudeMdColors } from './settings.ts';

type RGB = [number, number, number];

export interface MdPalette {
  /** Title `#` (bold + italic + underline). */
  h1: RGB;
  /** Bold (and `##`… titles). */
  bold: RGB;
  /** Italic. */
  italic: RGB;
  /** Truecolor colors that count as "no own color" (Claude's "text": the theme foreground, white, black). */
  text: RGB[];
}

// ---------- palette ----------

type AnsiKey = 'red' | 'green' | 'yellow' | 'blue' | 'magenta' | 'cyan' | 'brightRed' | 'brightGreen' | 'brightYellow'
  | 'brightBlue' | 'brightMagenta' | 'brightCyan';

/** Candidates for each use, in order. Blue/violet is already used by Claude for inline code: it goes last. */
export const MD_CANDIDATES: Record<'h1' | 'bold' | 'italic', AnsiKey[]> = {
  h1: ['magenta', 'brightMagenta', 'red', 'brightRed', 'blue', 'brightBlue'],
  bold: ['yellow', 'brightYellow', 'red', 'brightRed', 'green', 'brightGreen'],
  italic: ['cyan', 'brightCyan', 'green', 'brightGreen', 'blue', 'brightBlue'],
};
/** Minimum contrast against the background (WCAG AA for text). */
export const MD_MIN_CONTRAST = 4.5;

const same = (a: RGB, b: RGB) => a[0] === b[0] && a[1] === b[1] && a[2] === b[2];

/** CIE L* lightness (0 black … 100 white) from the relative luminance. */
function lstar(c: RGB): number {
  const y = luminance(c);
  return y > 0.008856 ? 116 * Math.cbrt(y) - 16 : 903.3 * y;
}
/** Gray or nearly gray (Solarized's "brights" are grays): no good for adding color. */
function neutral(c: RGB): boolean {
  const mx = Math.max(...c), mn = Math.min(...c);
  if (mx - mn < 24) return true;
  const l = (mx + mn) / 510;
  return (mx - mn) / 255 / (1 - Math.abs(2 * l - 1) || 1) < 0.16;
}

/**
 * Markdown colors for a theme: for each use, the first candidate from its ANSI palette (not gray, different from those already
 * chosen) with contrast ≥ 4.5:1 against the background that also stands out from the text: light (L* ≥ 60, the hue shows) or ≥ 15
 * lightness away from the text. In light themes this rules out the dark brown "yellows" (GitHub Light: #4d2d00 next to
 * #24292f text reads as text). If none stands out, the first with contrast; if none reaches 4.5:1, the one with the most
 * contrast moved towards the text color just enough to get there (it keeps its hue).
 */
export function mdPalette(t: TermTheme, own?: Partial<ClaudeMdColors> | null): MdPalette {
  const bg = parseColor(t.background) ?? [0, 0, 0];
  const fg = parseColor(t.foreground) ?? [255, 255, 255];
  const lfg = lstar(fg);
  const taken: RGB[] = [];
  const readable = (c: RGB) => contrast(c, bg) >= MD_MIN_CONTRAST;
  const visible = (c: RGB) => lstar(c) >= 60 || Math.abs(lstar(c) - lfg) >= 15;
  const pick = (keys: AnsiKey[]): RGB => {
    const cands = keys.map((k) => parseColor(t[k])).filter((c): c is RGB => !!c && !neutral(c) && !taken.some((x) => same(x, c)));
    // (taken also stores the candidate a mix comes from: two uses never come from the same color)
    let c = cands.find((x) => readable(x) && visible(x)) ?? cands.find(readable);
    if (!c) {
      const best = cands.reduce<RGB | null>((a, x) => (!a || contrast(x, bg) > contrast(a, bg) ? x : a), null) ?? fg;
      c = best;
      for (let i = 1; !readable(c) && i <= 20; i++) c = mix(best, fg, i / 20);
      taken.push(best);
    }
    taken.push(c);
    return c;
  };
  // An own color doesn't go into "taken": the automatic ones for the other uses come out as if it weren't there (they don't change when it is picked).
  const h1 = pick(MD_CANDIDATES.h1);
  const bold = pick(MD_CANDIDATES.bold);
  const italic = pick(MD_CANDIDATES.italic);
  const ownOr = (v: string | null | undefined, auto: RGB): RGB => (v && parseColor(v)) || auto;
  return { h1: ownOr(own?.h1, h1), bold: ownOr(own?.bold, bold), italic: ownOr(own?.italic, italic), text: [fg, [255, 255, 255], [0, 0, 0]] };
}

/**
 * Is it a Claude Code pane? Agent panes whose account is Claude's (like image paste: an account that no longer
 * exists counts as Claude). Codex, opencode, shells and SSH: never.
 */
export function isClaudePane(p: Pick<Pane, 'kind' | 'ref'>, accounts: readonly Pick<Account, 'id' | 'provider'>[]): boolean {
  if (p.kind !== 'agent' || p.ref === 'codex') return false;
  return kindOf(providerOf(accounts.find((a) => a.id === p.ref))).launch.adapter === 'claude'; // kinds: the Claude Code TUI
}

// ---------- 256-color palette slots ----------

/**
 * Indices of the 256-color palette that carry the markdown color. The last three grays (253-255) because: Claude Code
 * doesn't emit 256 colors (it paints in truecolor; checked in src/lib/fixtures/claude/), and they are only redefined in the
 * theme of panes with the rewriter active, so a shell or SSH session using 255 as "white" doesn't change.
 */
export const MD_SLOTS = { h1: 253, bold: 254, italic: 255 } as const;

/** Standard xterm-256 palette for indices 16..255 (6×6×6 cube and gray ramp), in hex. */
export function xterm256(): string[] {
  const out: string[] = [];
  const lv = [0, 95, 135, 175, 215, 255];
  for (let i = 16; i < 232; i++) { const n = i - 16; out.push(hex([lv[Math.floor(n / 36)], lv[Math.floor(n / 6) % 6], lv[n % 6]])); }
  for (let i = 232; i < 256; i++) { const v = 8 + (i - 232) * 10; out.push(hex([v, v, v])); }
  return out;
}
const XTERM256 = xterm256();

/** xterm `extendedAnsi` (indices 16..255): the standard palette with the MD_SLOTS slots in the colors of `pal`. */
export function mdExtendedAnsi(pal: Pick<MdPalette, 'h1' | 'bold' | 'italic'>): string[] {
  const out = XTERM256.slice();
  out[MD_SLOTS.h1 - 16] = hex(pal.h1);
  out[MD_SLOTS.bold - 16] = hex(pal.bold);
  out[MD_SLOTS.italic - 16] = hex(pal.italic);
  return out;
}

/** Key of the own colors (for caches and to know whether they changed): "h1|bold|italic", empty = automatic. */
export function mdOwnKey(own?: Partial<ClaudeMdColors> | null): string {
  return `${own?.h1 ?? ''}|${own?.bold ?? ''}|${own?.italic ?? ''}`;
}

const mdThemeCache = new WeakMap<TermTheme, Map<string, TermTheme & { extendedAnsi: string[] }>>();
/**
 * xterm theme for a pane with the rewriter active: the theme with the markdown slots (automatic or own).
 * Same theme and same own colors => same object (the cache key includes the own ones).
 */
export function mdTermTheme(t: TermTheme, own?: Partial<ClaudeMdColors> | null): TermTheme & { extendedAnsi: string[] } {
  let byOwn = mdThemeCache.get(t);
  if (!byOwn) { byOwn = new Map(); mdThemeCache.set(t, byOwn); }
  const k = mdOwnKey(own);
  let m = byOwn.get(k);
  if (!m) {
    if (byOwn.size >= 16) byOwn.clear(); // dragging the color picker creates one per hue: don't let it grow forever
    m = { ...t, extendedAnsi: mdExtendedAnsi(mdPalette(t, own)) };
    byOwn.set(k, m);
  }
  return m;
}

// ---------- rewriter ----------

const ESC = 0x1b;
const LBRACKET = 0x5b; // [
const MAX_CSI = 96; // a real SGR fits easily; longer = not parsed (passes through as is)

// Parser and foreground states (constants: node --test only strips types, it doesn't support enum).
const GROUND = 0, IN_ESC = 1, IN_CSI = 2;
/** Real foreground (the one the output asks for): by default, Claude's "text" (with its SGR to restore it) or another color. */
const Fg = { Default: 0, Text: 1, Other: 2 } as const;

export class MdColorizer {
  private st: number = GROUND;
  /** Parameters of the current CSI (they may arrive in several chunks). */
  private buf = new Uint8Array(MAX_CSI);
  private len = 0;
  private bad = false;
  private P = new Int32Array(32);
  private S = new Uint8Array(32);
  // Real SGR state
  private bold = false;
  private italic = false;
  private under = false;
  private inverse = false;
  private fg: number = Fg.Default;
  private fgSgr = '';
  /** Slot (MD_SLOTS) we put on top (0 = none: the terminal has the real foreground). */
  private painted = 0;
  /** Insertions of the last `feed` (position in the input chunk and SGR): for the tests. */
  lastInserts: { at: number; s: string }[] | null = null;
  /** "text" colors of the last palette (useful even if color is turned off, to restore properly). */
  private textCols: RGB[] = [];

  /** Resets the state (new process in the pane). */
  reset(): void {
    this.st = GROUND; this.len = 0; this.bad = false;
    this.bold = this.italic = this.under = this.inverse = false;
    this.fg = Fg.Default; this.fgSgr = ''; this.painted = 0;
  }

  /**
   * Processes a chunk of output. `pal` = null: nothing is painted (if a color was set, it is removed at the next SGR).
   * Returns the same array if there is nothing to insert.
   */
  feed(b: Uint8Array, pal: MdPalette | null): Uint8Array {
    this.lastInserts = null;
    let st = this.st;
    // Fast path: without ESC and outside a sequence there's nothing to look at.
    if (st === GROUND && b.indexOf(ESC) < 0) return b;
    if (pal) this.textCols = pal.text;
    const buf = this.buf;
    let len = this.len, bad = this.bad;
    let inserts: { at: number; s: string }[] | null = null;
    const n = b.length;
    for (let i = 0; i < n; i++) {
      const c = b[i];
      if (st === GROUND) {
        if (c !== ESC) {
          // Up to the next ESC: by hand (Claude's text runs are short and the indexOf call costs more).
          let j = i + 1;
          while (j < n && b[j] !== ESC) j++;
          if (j >= n) break;
          i = j;
        }
        st = IN_ESC;
      } else if (st === IN_ESC) {
        if (c === LBRACKET) {
          st = IN_CSI; len = 0; bad = false;
          // Consecutive parameters, without going through each byte's dispatch.
          let j = i + 1;
          for (let d = b[j]; j < n && d >= 0x30 && d <= 0x3b; d = b[++j]) { if (len < MAX_CSI) buf[len++] = d; else bad = true; }
          i = j - 1;
        }
        else if (c !== ESC) st = GROUND;
      } else if (c >= 0x30 && c <= 0x3b) {
        // Parameters: digits, ":" and ";".
        if (len < MAX_CSI) buf[len++] = c; else bad = true;
      } else if (c >= 0x40 && c <= 0x7e) {
        st = GROUND;
        if (c === 0x6d /* m */ && !bad) {
          this.len = len;
          const s = this.sgr(pal);
          if (s) (inserts ??= []).push({ at: i + 1, s });
        }
      } else if (c === ESC) {
        st = IN_ESC;
      } else if (c === 0x18 || c === 0x1a) {
        st = GROUND; // CAN / SUB cancel the sequence
      } else if (c >= 0x20) {
        // Private prefix (? > < =) or intermediates: not an SGR we care about. A C0 control is executed and the sequence goes on.
        bad = true;
      }
    }
    this.st = st; this.len = len; this.bad = bad;
    this.lastInserts = inserts;
    if (!inserts) return b;
    let extra = 0;
    for (const x of inserts) extra += x.s.length;
    const out = new Uint8Array(n + extra);
    let from = 0, o = 0;
    for (const x of inserts) {
      out.set(b.subarray(from, x.at), o); o += x.at - from; from = x.at;
      for (let k = 0; k < x.s.length; k++) out[o++] = x.s.charCodeAt(k); // the inserted SGRs are ASCII
    }
    out.set(b.subarray(from), o);
    return out;
  }

  /** Applies the collected SGR (buf[0..len)) to the state and returns the SGR to insert after it (or ''). */
  private sgr(pal: MdPalette | null): string {
    // Parameters to numbers: P = value (-1 = empty), S = 1 if it's a subparameter (":") of the previous one.
    const P = this.P, S = this.S, buf = this.buf, len = this.len;
    let np = 0, v = -1, sub = 0;
    for (let i = 0; i <= len; i++) {
      const c = i < len ? buf[i] : 0x3b;
      if (c >= 0x30 && c <= 0x39) v = (v < 0 ? 0 : v * 10) + (c - 0x30);
      else {
        if (np < P.length) { P[np] = v > 99999 ? 99999 : v; S[np] = sub; np++; }
        v = -1; sub = c === 0x3a ? 1 : 0;
      }
    }
    let fgTouched = false;
    for (let k = 0; k < np;) {
      const n = P[k] < 0 ? 0 : P[k];
      let e = k + 1;
      while (e < np && S[e]) e++;
      const subs = e - k - 1;
      if (n === 0) {
        this.bold = this.italic = this.under = this.inverse = false;
        this.fg = Fg.Default; this.fgSgr = ''; fgTouched = true;
      } else if (n === 1) this.bold = true;
      else if (n === 22) this.bold = false;
      else if (n === 3) this.italic = true;
      else if (n === 23) this.italic = false;
      else if (n === 4) this.under = !subs || P[k + 1] > 0;
      else if (n === 21) this.under = true;
      else if (n === 24) this.under = false;
      else if (n === 7) this.inverse = true;
      else if (n === 27) this.inverse = false;
      else if ((n >= 30 && n <= 37) || (n >= 90 && n <= 97)) { this.fg = Fg.Other; fgTouched = true; }
      else if (n === 39) { this.fg = Fg.Default; this.fgSgr = ''; fgTouched = true; }
      else if (n === 38 || n === 48 || n === 58) {
        // Extended color: with ":" everything is in this parameter (38:2:r:g:b or 38:2:<space>:r:g:b); with ";" it eats the following ones.
        let r = -1, g = -1, bl = -1;
        if (subs) {
          if (P[k + 1] === 2) { const o = subs >= 5 ? k + 3 : k + 2; r = P[o]; g = P[o + 1]; bl = P[o + 2]; }
        } else if (P[k + 1] === 5) {
          e = k + 3;
        } else if (P[k + 1] === 2) {
          r = P[k + 2]; g = P[k + 3]; bl = P[k + 4];
          e = k + 5;
        }
        if (n === 38) {
          fgTouched = true;
          let text = false;
          if (r >= 0 && r <= 255 && g >= 0 && g <= 255 && bl >= 0 && bl <= 255) {
            for (const t of this.textCols) if (t[0] === r && t[1] === g && t[2] === bl) { text = true; break; }
          }
          if (text) { this.fg = Fg.Text; this.fgSgr = `\x1b[38;2;${r};${g};${bl}m`; }
          else { this.fg = Fg.Other; this.fgSgr = ''; }
        }
      }
      k = e;
    }
    // After this SGR the terminal has the real foreground if it touched it; otherwise it keeps ours.
    if (fgTouched) this.painted = 0;
    const want = this.want(pal);
    if (want) {
      if (this.painted === want) return '';
      this.painted = want;
      return `\x1b[38;5;${want}m`;
    }
    if (!this.painted) return '';
    this.painted = 0;
    return this.fg === Fg.Text ? this.fgSgr : '\x1b[39m';
  }

  /** Slot to use according to the real SGR state (0 = none). The RGB is set by the pane's theme (mdTermTheme). */
  private want(pal: MdPalette | null): number {
    if (!pal || this.inverse || this.fg === Fg.Other) return 0;
    if (this.bold && this.italic && this.under) return MD_SLOTS.h1;
    if (this.bold) return MD_SLOTS.bold;
    if (this.italic) return MD_SLOTS.italic;
    return 0;
  }
}
