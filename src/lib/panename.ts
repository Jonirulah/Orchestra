// Pane names (plan F3.6): a Claude pane is named after its folder by default, takes the title Claude Code sets for the
// conversation, and the user can rename any pane (double-click on its title). Pure module, tested with node --test.
//
// Claude Code sets the terminal title (OSC 0/2) to "<glyph> <summary>": ◐◑◒◓ spinning while it works, ✳ when it waits. A name
// the user typed (or one Claude got from `/rename`, which remote panes follow through the status line) always wins over it.
// Ported from Whip's `sessionNames.ts` (same author).

/** Claude Code always puts a status glyph first. Only such a title names a pane: anything else is the terminal's or tmux's
 *  (tmux's default pane title is the server's host name; a shell sets "user@host: ~"; ConPTY the program's path). */
const CLAUDE_GLYPH = /^\s*[◐◑◒◓✳✶✻✽✢⏺⠁-⣿]/u;
/** Status glyphs Claude Code puts before the title. */
const TITLE_GLYPHS = /^[\s*·•●◐◑◒◓⏺✢✳✶✻✽⠁-⣿]+/u;
/** "… - Claude Code", "… · Claude", and the same as a prefix. */
const TITLE_SUFFIX = /\s*[-–—|·:]\s*claude(?:\s+code)?\s*$/iu;
const TITLE_PREFIX = /^claude(?:\s+code)?\s*[-–—|·:]\s*/iu;
/** Titles that say nothing: "Claude Code", "claude", a bare shell name. */
const TITLE_EMPTY = /^(?:claude(?:\s+code)?|bash|zsh|sh|fish|pwsh|powershell|cmd)$/iu;
/** A shell prompt title ("dev@srv-01: ~"). */
const TITLE_SHELL = /^[\w.-]+@[\w.-]+\s*:/u;
/** A path ("C:\…\claude.exe", "/usr/bin/claude", "~/x"): what ConPTY or a shell set before Claude sets its own. */
const TITLE_PATH = /^(?:[A-Za-z]:[\\/]|[\\/]|~[\\/])/u;
/** Longest name taken from a title. */
export const TITLE_MAX = 60;

/** One line, no control or invisible characters (bidi marks, zero-width), whitespace collapsed. */
function oneLine(s: string): string {
  // eslint-disable-next-line no-control-regex
  return s.replace(/[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u2028-\u202e\u2060-\u2069\ufeff]/g, ' ').replace(/\s+/g, ' ').trim();
}

/** The name a Claude title gives a pane, or null when it says nothing (a bare "Claude Code", a shell prompt, a path). */
export function titleToName(title: string | undefined): string | null {
  if (typeof title !== 'string') return null;
  let t = oneLine(title);
  if (!CLAUDE_GLYPH.test(t)) return null;
  t = t.replace(TITLE_GLYPHS, '').replace(TITLE_SUFFIX, '').replace(TITLE_PREFIX, '').trim();
  if (!t || TITLE_EMPTY.test(t) || TITLE_SHELL.test(t) || TITLE_PATH.test(t)) return null;
  const chars = Array.from(t);
  return chars.length > TITLE_MAX ? `${chars.slice(0, TITLE_MAX - 1).join('').trimEnd()}…` : t;
}

/** Last segment of a folder (`/` or `\`), or null for `~`, a root, a drive or the home folder itself. */
export function folderName(cwd: string | undefined, home?: string): string | null {
  if (typeof cwd !== 'string') return null;
  const norm = (p: string) => p.trim().replace(/[\\/]+$/, '').replace(/\\/g, '/').toLowerCase();
  const t = cwd.trim().replace(/[\\/]+$/, '');
  if (!t || t === '~' || (home && norm(t) === norm(home))) return null;
  const last = t.split(/[\\/]+/).filter(Boolean).at(-1);
  if (!last || last === '~' || /^[A-Za-z]:$/.test(last)) return null;
  return oneLine(last) || null;
}

/** A name the user typed: one line, cut to 80 characters; empty = no name. */
export function cleanUserName(v: unknown): string | undefined {
  if (typeof v !== 'string') return undefined;
  const t = oneLine(v);
  if (!t) return undefined;
  const chars = Array.from(t);
  return chars.length > 80 ? chars.slice(0, 80).join('') : t;
}

/** What a Claude pane is called, first match wins: the user's name, the name Claude gave the conversation, the folder, or the
 *  old default. */
export function claudeName(n: { user?: string; auto?: string; folder: string | null; fallback: string }): string {
  return n.user || n.auto || n.folder || n.fallback;
}
