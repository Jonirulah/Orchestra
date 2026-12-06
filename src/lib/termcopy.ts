// Copying from the terminal: pure decisions (no DOM or Tauri) so they can be tested. The effects live in terminals.ts.
//
// Why it exists ("copy doesn't work for me" bug, 0.2.0 reproduced live):
// - Full-screen apps that enable the mouse (opencode, Codex; Claude Code too) take the drag:
//   xterm creates no selection, Ctrl+C reaches the app as SIGINT (opencode quits) and right click pastes.
//   In xterm.js, Shift+drag forces the selection even if the app owns the mouse: the user has to be told.
// - Remote apps (Claude Code over SSH, tmux, nvim) copy with OSC 52, which Orchestra didn't handle.

export interface CopyKey { ctrlKey: boolean; shiftKey: boolean; altKey: boolean; metaKey?: boolean; code: string }

/** What a C press with Ctrl does: copy the selection, nothing (Ctrl+Shift+C without selection) or pass it to the terminal. */
export type CtrlCAction = 'copy' | 'nothing' | 'pass';

export function ctrlCAction(ev: CopyKey, hasSelection: boolean): CtrlCAction {
  if (!ev.ctrlKey || ev.altKey || ev.metaKey || ev.code !== 'KeyC') return 'pass';
  if (hasSelection) return 'copy';
  // Ctrl+Shift+C without a selection: it used to copy '' and empty the clipboard. Ctrl+C alone is still interrupt.
  return ev.shiftKey ? 'nothing' : 'pass';
}

export type RightClickMode = 'smart' | 'paste' | 'none';

/** Right click: in "smart" mode it copies if there is a selection and otherwise pastes; "paste" always pastes. */
export function rightClickAction(mode: RightClickMode, hasSelection: boolean): 'copy' | 'paste' | 'none' {
  if (mode === 'none') return 'none';
  if (mode === 'smart' && hasSelection) return 'copy';
  return 'paste';
}

/**
 * Who handles the right click? With the mouse enabled xterm sends the right button to the app AND
 * `contextmenu` fires too, where Orchestra copies or pastes: two actions for one click. Measured with Claude Code 2.1.331: when it gets
 * the right button without a selection of its own it PASTES the clipboard by itself, and Orchestra pasted again ("pastes twice").
 * Rule: if Orchestra is going to act ("smart" or "paste" mode), the click is NOT sent to the app; with "none" it belongs to the app.
 * Without mouse tracking or with Shift xterm never sends it: Orchestra handles it as always.
 */
export function rightClickOwner(mode: RightClickMode, tracking: MouseTracking, shift: boolean): 'app' | 'orchestra' {
  if (tracking === 'none' || shift) return 'orchestra';
  return mode === 'none' ? 'app' : 'orchestra';
}

/** Window (ms) in which repeating the same text from the same pane counts as the same copy. */
export const COPY_DEDUPE_MS = 600;

export interface CopyMark { id: string; text: string; at: number }

/**
 * Guard against double copy: the same text, from the same pane, within the window, is the same user action
 * (a repeated OSC 52, copy on select + Ctrl+C…): the clipboard isn't rewritten and there's no second notice.
 * Different texts in a row, another pane or the same text after the window (on purpose) are copied.
 */
export function isDuplicateCopy(last: CopyMark | null, next: CopyMark, windowMs = COPY_DEDUPE_MS): boolean {
  if (!last || last.id !== next.id || last.text !== next.text) return false;
  const dt = next.at - last.at;
  return dt >= 0 && dt < windowMs;
}

/** xterm mouse tracking modes (`term.modes.mouseTrackingMode`). */
export type MouseTracking = 'none' | 'x10' | 'vt200' | 'drag' | 'any';

/** Minimum distance (px) to count as a drag and not a click. */
export const DRAG_MIN_PX = 8;

/**
 * Show "hold Shift to select"? Only if the app owns the mouse, there was a real drag without Shift and
 * xterm selected nothing. Once per app session (`alreadyHinted`).
 */
export function shouldHintShift(o: { tracking: MouseTracking; shift: boolean; movedPx: number; hasSelection: boolean; alreadyHinted: boolean }): boolean {
  return o.tracking !== 'none' && !o.shift && o.movedPx >= DRAG_MIN_PX && !o.hasSelection && !o.alreadyHinted;
}

/** Cap on text accepted through OSC 52 (1 MiB decoded). */
export const OSC52_MAX = 1 << 20;

/**
 * OSC 52 (`ESC ] 52 ; Pc ; Pd BEL`): `data` is "Pc;Pd". Returns the text to copy or null if nothing should be copied.
 * READING is never served (`Pd` = `?`): a remote app must not be able to read the local clipboard.
 * An empty `Pd` (clear) is ignored too. Invalid or too large Base64 -> null.
 */
export function parseOsc52(data: string, max = OSC52_MAX): string | null {
  const i = data.indexOf(';');
  if (i < 0) return null;
  const sel = data.slice(0, i);
  const b64 = data.slice(i + 1).replace(/\s+/g, '');
  if (!/^[cpqs0-7]*$/.test(sel)) return null;
  if (!b64 || b64 === '?') return null;
  if (!/^[A-Za-z0-9+/]*={0,2}$/.test(b64) || b64.length % 4 === 1) return null;
  if (Math.floor(b64.length * 3 / 4) - (b64.match(/=*$/)?.[0].length ?? 0) > max) return null;
  let bin: string;
  try { bin = atob(b64); } catch { return null; }
  const bytes = Uint8Array.from(bin, (c) => c.charCodeAt(0));
  const text = new TextDecoder('utf-8').decode(bytes);
  return text.length > max ? null : text;
}

/** Notice text after copying: number of characters (code points are counted, not UTF-16 units). */
export function copiedCount(text: string): number {
  return Array.from(text).length;
}
