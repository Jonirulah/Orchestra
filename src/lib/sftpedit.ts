// Text editor of the Files drawer: pure logic (which files can be edited, line endings, size checks). No Svelte or
// Tauri: tested with node --test (sftpedit.test.ts). Reading, the conflict check and the atomic save live in Rust
// (sftp_text.rs).
import type { Entry } from './sftp.ts';

/** Largest file the editor opens or saves, BOM included (same as Rust's `MAX_TEXT`). */
export const MAX_EDIT = 2 * 1024 * 1024;

/** What Rust returns when opening a file. `path` is resolved (symlinks followed): it is the one saved to. */
export interface TextFile { path: string; text: string; bom: boolean; size: number; mtime: number; perm: number; sha256: string }
export interface Saved { size: number; mtime: number; sha256: string }

/** A list entry the Edit action applies to: a file (or a link to one) within the size cap. */
export function canEdit(e: Pick<Entry, 'isDir' | 'size'>): boolean {
  return !e.isDir && e.size >= 0 && e.size <= MAX_EDIT;
}

/** What a double-click (or Enter) on a list entry does: enter a folder, open a file in the editor when it fits, else download it.
 *  A binary or non-UTF-8 file within the size cap still opens the editor, which refuses it and offers *Download instead*. */
export function openAction(e: Pick<Entry, 'isDir' | 'size'>): 'enter' | 'edit' | 'download' {
  if (e.isDir) return 'enter';
  return canEdit(e) ? 'edit' : 'download';
}

export type Eol = 'lf' | 'crlf' | 'mixed';

/** Line endings of the file as read: only CRLF, only LF (or none), or a mix (lone CR counts as a mix). */
export function detectEol(text: string): Eol {
  const crlf = (text.match(/\r\n/g) ?? []).length;
  const cr = (text.match(/\r/g) ?? []).length - crlf;
  const lf = (text.match(/\n/g) ?? []).length - crlf;
  if (cr === 0 && crlf === 0) return 'lf';
  if (cr === 0 && lf === 0) return 'crlf';
  return 'mixed';
}

/** A textarea turns every line break into LF; do it up front so "unchanged" compares like with like. */
export function toEditor(text: string): string {
  return text.replace(/\r\n?/g, '\n');
}

/** Back to the file's line endings. A mixed file is saved with LF (the editor says so before saving). */
export function fromEditor(text: string, eol: Eol): string {
  const lf = toEditor(text);
  return eol === 'crlf' ? lf.replace(/\n/g, '\r\n') : lf;
}

/** Bytes the save would write (UTF-8, line endings and BOM included). */
export function savedBytes(text: string, eol: Eol, bom: boolean): number {
  return new TextEncoder().encode(fromEditor(text, eol)).length + (bom ? 3 : 0);
}

/** Is a save of this many bytes (from `savedBytes`) over the cap? The editor encodes the text once per change and uses that
 *  one count for both the size it shows and this check. */
export function overEditLimit(bytes: number): boolean {
  return bytes > MAX_EDIT;
}

export function tooBigToSave(text: string, eol: Eol, bom: boolean): boolean {
  return overEditLimit(savedBytes(text, eol, bom));
}

export function lineCount(text: string): number {
  if (!text) return 0;
  const n = (text.match(/\n/g) ?? []).length;
  return text.endsWith('\n') ? n : n + 1;
}

/** Short label of the line endings for the status line (`mixed` is translated by the caller). */
export function eolLabel(eol: Exclude<Eol, 'mixed'>): string {
  return eol === 'crlf' ? 'CRLF' : 'LF';
}

/** The save shortcut: Ctrl+S (Cmd+S), without Shift or Alt. */
export function isSaveKey(e: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'metaKey' | 'shiftKey' | 'altKey'>): boolean {
  return (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 's';
}
