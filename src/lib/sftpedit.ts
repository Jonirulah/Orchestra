// Text editor of the Files drawer: pure logic (which files can be edited, line endings, size checks). No Svelte or
// Tauri: tested with node --test (sftpedit.test.ts). Reading, the conflict check and the atomic save live in Rust
// (sftp_text.rs).
import type { Entry, SftpDest } from './sftp.ts';

/** Largest file the editor opens or saves, BOM included (same as Rust's `MAX_TEXT`). */
export const MAX_EDIT = 2 * 1024 * 1024;

/** What Rust returns when opening a file. `path` is resolved (symlinks followed): it is the one saved to. */
export interface TextFile { path: string; text: string; bom: boolean; size: number; mtime: number; perm: number; sha256: string }
/** `inPlace`: written in place over the existing file (not atomic, see `notAtomicReason`). */
export interface Saved { size: number; mtime: number; sha256: string; inPlace: boolean }

// ---------- non-atomic saves (audit P-21, owner decision D5) ----------

/** Why Rust can't save atomically (`E_NOTATOMIC: <reason>`, sftp_text.rs `NotAtomic`). */
export type NotAtomicReason = 'norename' | 'link' | 'denied' | 'owner';
const REASONS: readonly NotAtomicReason[] = ['norename', 'link', 'denied', 'owner'];

/** `E_NOTATOMIC`'s detail -> its reason (anything unknown reads as the server's lack of atomic rename). */
export function notAtomicReason(detail: string): NotAtomicReason {
  const d = detail.trim() as NotAtomicReason;
  return REASONS.includes(d) ? d : 'norename';
}

/** The server a non-atomic save was accepted for: exactly the fields sftp.ts `sameDest` compares (address, port, user, key,
 *  jump host), never the vault entry name. Editing any of them makes it another server, which asks again. */
export function inPlaceKey(d: SftpDest): string {
  return JSON.stringify([d.host, d.port, d.user ?? null, d.identity ?? null, d.identitiesOnly, d.jump ?? null]);
}

/** May this save write in place without asking? Never with "atomic saves only"; otherwise once the user accepted it for this
 *  server (in this session: the acceptance is not saved, so no list of servers ends up in state.json or a backup). */
export function inPlaceAllowed(atomicOnly: boolean, accepted: ReadonlySet<string>, key: string): boolean {
  return !atomicOnly && accepted.has(key);
}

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
