// The one `statusLine` entry Orchestra can write into a server's `~/.claude/settings.json` (explicit per-host action,
// with confirmation). Pure module (node --test); the backend only reads and writes the file over SSH.
//
// Claude Code runs the `statusLine` command whenever the session changes and pipes it a JSON (model, context, cost,
// session id, transcript path, `rate_limits`…). Orchestra's command does two things, with POSIX `sh` and `awk` only (no
// `jq`; works with gawk, mawk and busybox awk):
//  1. writes that JSON, base64, plus the git branch, straight to the terminal (`/dev/tty`, or the pty of a parent process
//     when Claude runs it without a controlling terminal) inside a private `OSC 7502` that xterm hands to Orchestra
//     without painting it (inside tmux it is wrapped in the DCS passthrough, which needs `allow-passthrough on`);
//  2. prints a short line inside Claude (model, context, cost, branch, effort, 5 h usage) — or, when it WRAPS a status
//     line the user already had, runs the user's command with the same input and prints its output instead.
//
// It installs nothing and leaves nothing running: it is one entry in a config file, recognised by its marker and removable.
// A status line that is not Orchestra's is never overwritten silently: the caller must ask to wrap it, and removing ours
// puts the user's entry back exactly as it was.

/** Marker at the start of our command; the version changes when the command does. */
export const MARK = ': orchestra-statusline';
export const VERSION = 1;

/** The `awk` program that draws the line: it walks the JSON keeping the path of each key (`context_window.used_percentage`)
 *  so the quota's `used_percentage` is never taken for the context's. `g` is the git branch. No single quotes inside. */
export const LINE_AWK = String.raw`function meter(v,  c, f, b, y) { c = v >= 80 ? "\033[31m" : (v >= 50 ? "\033[33m" : "\033[32m"); f = int(v / 20 + 0.5); if (f > 5) f = 5; if (f < 0) f = 0; b = c; for (y = 1; y <= 5; y++) b = b (y <= f ? "━" : "\033[2m─\033[22m"); return b " " int(v + 0.5) "%\033[0m" } ` +
  String.raw`function put(v,  q, x) { if (k == "") return; q = ""; for (x = 2; x <= d; x++) q = q p[x] "."; V[q k] = v; k = "" } ` +
  String.raw`{ s = s $0 "\n" } ` +
  String.raw`END { n = length(s); i = 1; d = 0; k = ""; ` +
  String.raw`while (i <= n) { c = substr(s, i, 1); ` +
  String.raw`if (c == "\"") { j = i + 1; t = ""; ` +
  String.raw`while (j <= n) { e = substr(s, j, 1); if (e == "\\") { t = t substr(s, j + 1, 1); j += 2; continue } if (e == "\"") break; t = t e; j++ } ` +
  String.raw`i = j + 1; while (i <= n && index(" \t\r\n", substr(s, i, 1)) > 0) i++; ` +
  String.raw`if (substr(s, i, 1) == ":") { k = t; i++; continue } put(t); continue } ` +
  String.raw`if (c == "{" || c == "[") { d++; p[d] = k; k = ""; i++; continue } ` +
  String.raw`if (c == "}" || c == "]") { d--; k = ""; i++; continue } ` +
  String.raw`if (index("-0123456789tfn", c) > 0) { j = i; while (j <= n && index(",}] \t\r\n", substr(s, j, 1)) == 0) j++; put(substr(s, i, j - i)); i = j; continue } ` +
  String.raw`i++ } ` +
  String.raw`Z = "\033[0m"; S = " \033[2m·\033[22m "; ` +
  String.raw`m = V["model.display_name"]; if (m == "") m = V["model.id"]; if (m == "") m = "claude"; o = "\033[1;38;5;173m" m Z; ` +
  String.raw`x = V["context_window.used_percentage"]; if (x != "" && x != "null") o = o S "\033[2mctx\033[22m " meter(x + 0); ` +
  String.raw`x = V["cost.total_cost_usd"]; if (x != "" && x != "null") o = o S sprintf("$%.2f", x); ` +
  String.raw`if (g != "" && g != "HEAD") { o = o S "\033[34m" g Z; a = V["cost.total_lines_added"] + 0; r = V["cost.total_lines_removed"] + 0; if (a + r > 0) o = o " \033[32m+" a " \033[31m-" r Z } ` +
  String.raw`x = V["effort.level"]; if (x != "" && x != "null") o = o S "\033[36m" x Z; ` +
  String.raw`x = V["rate_limits.five_hour.used_percentage"]; if (x != "" && x != "null") o = o S "\033[2m5h\033[22m " meter(x + 0); ` +
  String.raw`printf "%s", o }`;

/** Sends the JSON to the terminal. The open test runs in a subshell: `:` is a special builtin and, if its redirection fails,
 *  POSIX makes the whole shell exit (dash and busybox do), taking Claude's line with it. Without `/dev/tty` (Claude may run
 *  the command with no controlling terminal) it climbs the parents through `/proc` up to the process whose input is a pty. */
const SEND = String.raw`i=$(cat); ` +
  String.raw`b=$(printf %s "$i" | base64 | tr -d '\n'); ` +
  String.raw`g=$(git rev-parse --abbrev-ref HEAD 2>/dev/null); ` +
  String.raw`s=$(printf '\033]7502;%s;%s\007' "$b" "$g"); ` +
  String.raw`if [ -n "$TMUX" ]; then s=$(printf '\033Ptmux;\033%s\033\\' "$s"); fi; ` +
  String.raw`t=; ( : >/dev/tty ) 2>/dev/null && t=/dev/tty; ` +
  String.raw`[ -n "$t" ] || { p=$$; for n in 1 2 3 4 5 6 7 8; do [ -n "$p" ] || break; ` +
  String.raw`f=$(readlink "/proc/$p/fd/0" 2>/dev/null); case "$f" in /dev/pts/*|/dev/tty*) t=$f; break;; esac; ` +
  String.raw`[ "$p" = 1 ] && break; p=$(awk '/^PPid:/{print $2}' "/proc/$p/status" 2>/dev/null); done; }; ` +
  String.raw`[ -n "$t" ] && printf %s "$s" >"$t" 2>/dev/null; `;

/** Our own line (no awk: the bare name, so Claude always shows something). */
const OWN_LINE = String.raw`printf %s "$i" | awk -v g="$g" '` + LINE_AWK + String.raw`' 2>/dev/null || printf 'claude'`;

/** The command when nothing is wrapped. */
export const COMMAND = `${MARK} v${VERSION}; ${SEND}${OWN_LINE}`;

const B64 = /^[A-Za-z0-9+/]*={0,2}$/;

/** UTF-8 text as base64 (what the backend embeds in its write script). */
export function utf8B64(s: string): string {
  const bytes = new TextEncoder().encode(s);
  let bin = '';
  for (const x of bytes) bin += String.fromCharCode(x);
  return btoa(bin);
}
function unb64(s: string): string | null {
  if (!B64.test(s)) return null;
  try {
    const bin = atob(s);
    return new TextDecoder('utf-8', { fatal: true }).decode(Uint8Array.from(bin, (c) => c.charCodeAt(0)));
  } catch {
    return null;
  }
}

/** The command that wraps the user's status line: ours sends the JSON, then THEIR command runs with the same input and its
 *  output is what Claude shows. `e` keeps their whole entry (base64 JSON) so removing ours restores it exactly. */
export function wrapCommand(original: Record<string, unknown>): string {
  const cmd = typeof original.command === 'string' ? original.command : '';
  return `${MARK} v${VERSION} wrap; e='${utf8B64(JSON.stringify(original))}'; c='${utf8B64(cmd)}'; ${SEND}` +
    String.raw`printf %s "$i" | sh -c "$(printf %s "$c" | base64 -d)"`;
}

/** The user's entry kept inside a wrapping command of ours, or `null` (not wrapping, or damaged). */
export function wrappedEntry(command: string): Record<string, unknown> | null {
  const m = /^: orchestra-statusline v\d+ wrap; e='([A-Za-z0-9+/=]*)';/.exec(command);
  if (!m) return null;
  const text = unb64(m[1]);
  if (text === null) return null;
  try {
    const v: unknown = JSON.parse(text);
    return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

export const isOurs = (command: unknown): boolean => typeof command === 'string' && /^: orchestra-statusline v\d+[ ;]/.test(command);

export type StatusLineState =
  /** No `statusLine`. */
  | { kind: 'none' }
  /** Orchestra's. `current`: this version's exact command (otherwise installing again updates it). */
  | { kind: 'ours'; current: boolean; wrapped: boolean }
  /** Someone else's: never replaced without asking to wrap it. */
  | { kind: 'other'; command: string }
  /** The file is not a JSON object: Orchestra will not touch it. */
  | { kind: 'invalid'; error: string };

/** Parses settings.json text: empty or missing = `{}`. Throws with a short reason if it is not a JSON object. */
function parse(text: string): Record<string, unknown> {
  const t = text.replace(/^\ufeff/, '').trim();
  if (!t) return {};
  let v: unknown;
  try { v = JSON.parse(t); } catch (e) { throw new Error(`not valid JSON (${e instanceof Error ? e.message : String(e)})`); }
  if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error('not a JSON object');
  return v as Record<string, unknown>;
}

const render = (o: Record<string, unknown>): string => `${JSON.stringify(o, null, 2)}\n`;

export function statusLineState(text: string): StatusLineState {
  let o: Record<string, unknown>;
  try { o = parse(text); } catch (e) { return { kind: 'invalid', error: e instanceof Error ? e.message : String(e) }; }
  const sl = o.statusLine;
  if (sl === undefined || sl === null) return { kind: 'none' };
  const entry = sl && typeof sl === 'object' && !Array.isArray(sl) ? (sl as Record<string, unknown>) : null;
  const command = entry?.command;
  if (entry && isOurs(command)) {
    const wrapped = wrappedEntry(command as string);
    // A NEWER Orchestra wrote it: left as is (never downgraded), only removable.
    const v = Number(/^: orchestra-statusline v(\d+)/.exec(command as string)?.[1] ?? 0);
    const current = v > VERSION || (wrapped ? command === wrapCommand(wrapped) : command === COMMAND);
    return { kind: 'ours', current, wrapped: !!wrapped };
  }
  return { kind: 'other', command: typeof command === 'string' ? command : JSON.stringify(sl) };
}

/** The entry Orchestra writes (shown verbatim in the confirmation). `wrap` = the user's entry to keep inside. */
export function ourEntry(wrap: Record<string, unknown> | null): Record<string, unknown> {
  // Their other fields (e.g. `padding`) stay; only `type` and `command` are ours.
  return wrap ? { ...wrap, type: 'command', command: wrapCommand(wrap) } : { type: 'command', command: COMMAND };
}

export type InstallResult = { ok: true; text: string; entry: Record<string, unknown> } | { ok: false; reason: 'invalid' | 'other' };

/**
 * settings.json with Orchestra's status line. A foreign one is only wrapped when `wrapOther` is true (otherwise `other`);
 * an older Orchestra one is updated (keeping what it wraps). Everything else in the file is kept.
 */
export function installStatusLine(text: string, wrapOther: boolean): InstallResult {
  const st = statusLineState(text);
  if (st.kind === 'invalid') return { ok: false, reason: 'invalid' };
  if (st.kind === 'other' && !wrapOther) return { ok: false, reason: 'other' };
  const o = parse(text);
  let wrap: Record<string, unknown> | null = null;
  if (st.kind === 'other') {
    const sl = o.statusLine;
    // A statusLine that is not an object with a command cannot be run by anyone: nothing sensible to wrap.
    if (!sl || typeof sl !== 'object' || Array.isArray(sl) || typeof (sl as Record<string, unknown>).command !== 'string') return { ok: false, reason: 'other' };
    wrap = sl as Record<string, unknown>;
  } else if (st.kind === 'ours' && st.wrapped) {
    wrap = wrappedEntry((o.statusLine as Record<string, unknown>).command as string);
  }
  const entry = ourEntry(wrap);
  o.statusLine = entry;
  return { ok: true, text: render(o), entry };
}

/** settings.json without Orchestra's status line (the wrapped one, if any, comes back as it was); `null` if ours isn't there. */
export function removeStatusLine(text: string): string | null {
  const st = statusLineState(text);
  if (st.kind !== 'ours') return null;
  const o = parse(text);
  const wrapped = wrappedEntry((o.statusLine as Record<string, unknown>).command as string);
  if (wrapped) o.statusLine = wrapped;
  else delete o.statusLine;
  return render(o);
}

/** The server's `~/.claude/settings.json` as the backend reads it. */
export interface SettingsFileRead { state: 'file' | 'none' | 'link' | 'other'; content: string }

/** What the host dialog offers for that file. `next` / `expected` are what goes to the backend (base64): the write only
 *  happens if the file is still exactly `expected` (`null` = it must still not exist). */
export type RslView =
  | { kind: 'refuse'; why: 'link' | 'notFile' | 'invalid' | 'notRunnable'; error?: string }
  | { kind: 'offer'; mode: 'install' | 'update' | 'wrap'; foreign?: string; entry: Record<string, unknown>; next: string; expected: string | null }
  | { kind: 'installed'; wrapped: boolean; next: string; expected: string };

export function rslView(file: SettingsFileRead): RslView {
  if (file.state === 'link') return { kind: 'refuse', why: 'link' };
  if (file.state === 'other') return { kind: 'refuse', why: 'notFile' };
  const content = file.state === 'none' ? '' : file.content;
  const expected = file.state === 'none' ? null : utf8B64(file.content);
  const st = statusLineState(content);
  if (st.kind === 'invalid') return { kind: 'refuse', why: 'invalid', error: st.error };
  if (st.kind === 'ours' && st.current) {
    const without = removeStatusLine(content);
    return { kind: 'installed', wrapped: st.wrapped, next: utf8B64(without ?? content), expected: expected ?? utf8B64('') };
  }
  const r = installStatusLine(content, st.kind === 'other');
  if (!r.ok) return { kind: 'refuse', why: r.reason === 'other' ? 'notRunnable' : 'invalid' };
  const mode = st.kind === 'other' ? 'wrap' : st.kind === 'ours' ? 'update' : 'install';
  return { kind: 'offer', mode, ...(st.kind === 'other' ? { foreign: st.command } : {}), entry: r.entry, next: utf8B64(r.text), expected };
}
