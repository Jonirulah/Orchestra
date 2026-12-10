// Runs what imagepaste.ts decides: talks to Rust (clipboard, saving, upload over ssh), writes into the pane and
// notifies with a toast. Separate from the pure module so that one can be tested without Tauri.
import * as be from './backend.ts';
import { t } from './i18n.ts';
import { CLAUDE_IMAGE_PASTE, planDrop, quoteFor, quotePosix, tooLargeMb, uploadDest } from './imagepaste.ts';
import type { PasteAction, PasteTarget } from './imagepaste.ts';
import { dropText, skippedNotices } from './dropupload.ts';
import type { DropResult } from './dropupload.ts';
import type { Host } from './model.ts';

export interface PasteIO {
  /** Raw bytes to the PTY (Claude's shortcut). */
  write(id: string, data: string): void;
  /** Text pasted by xterm (bracketed paste if the program asked for it). */
  paste(id: string, text: string): void;
  toast(msg: string): void;
}

const msgOf = (e: unknown): string => (e instanceof Error ? e.message : String(e));

function failText(e: unknown, key: 'imagepaste.failed' | 'imagepaste.uploadFailed'): string {
  const m = msgOf(e);
  const mb = tooLargeMb(m);
  return mb !== null ? t('imagepaste.tooLarge', { mb }) : t(key, { error: m });
}

const hostLabel = (h: Host): string => h.name || h.host;

/** Uploads a local file to the host and returns the remote path already quoted (with an "uploading…" notice). */
async function upload(io: PasteIO, h: Host, path: string): Promise<string> {
  io.toast(t('imagepaste.uploading', { host: hostLabel(h) }));
  const dest = uploadDest(h);
  await be.sshLoginRetry(dest).catch(() => {}); // a fresh paste may ask again after an earlier Cancel
  return quotePosix(await be.sshUploadImage(dest, path));
}

export async function runImagePaste(io: PasteIO, id: string, target: PasteTarget, action: PasteAction): Promise<void> {
  if (action === 'text') return;
  if (action === 'ssh-unavailable') { io.toast(target.kind === 'ssh' && !target.alias ? t('drop.unsaved') : t('imagepaste.sshAlias')); return; }
  try {
    if (action === 'claude-key') {
      // Claude reads the clipboard itself: only check that there's an image (otherwise Alt+V wouldn't do anything useful).
      const info = await be.clipboardImageInfo();
      if (!info) return;
      io.write(id, CLAUDE_IMAGE_PASTE);
      io.toast(t('imagepaste.pasted', { w: info.width, h: info.height }));
      return;
    }
    const saved = await be.clipboardImageToFile();
    if (!saved) return; // there was no image (right click with an empty clipboard)
    if (action === 'save-path') {
      io.paste(id, quoteFor(target, saved.path));
    } else {
      if (target.kind !== 'ssh' || !target.host) return;
      try { io.paste(id, await upload(io, target.host, saved.path)); } catch (e) { io.toast(failText(e, 'imagepaste.uploadFailed')); return; }
    }
    io.toast(t('imagepaste.pasted', { w: saved.width, h: saved.height }));
  } catch (e) {
    io.toast(failText(e, 'imagepaste.failed'));
  }
}

/** What the store gives `runDrop` for an upload to a server. */
export interface DropIO extends PasteIO {
  /** Uploads the paths to the pane's host. null = refused or failed (it already said why). `canType`: the pane is still there
   *  and nothing else took the focus during the upload, so the paths can be typed into it; otherwise they go to the clipboard. */
  dropUpload(id: string, host: Host, paths: string[]): Promise<{ r: DropResult; canType: boolean } | null>;
  copy(text: string): Promise<void>;
}

/** Files dropped from Explorer: local paths as is (quoted) or, over SSH, uploaded into a private folder on the server and the
 *  remote paths typed (dropupload.ts). */
export async function runDrop(io: DropIO, id: string, target: PasteTarget, paths: readonly string[]): Promise<void> {
  const plan = planDrop(target, paths);
  if (plan.do === 'nothing') return;
  if (plan.do === 'unavailable') { io.toast(plan.why === 'alias' ? t('drop.alias') : t('drop.unsaved')); return; }
  if (plan.do === 'paste') { io.paste(id, plan.text); return; }
  if (target.kind !== 'ssh' || !target.host) return;
  const h = target.host;
  const up = await io.dropUpload(id, h, plan.paths);
  if (!up) return;
  const r = up.r;
  const notes = skippedNotices(r);
  if (!r.paths.length) { io.toast(notes.join(' ') || t('drop.nothing')); return; }
  const text = dropText(r.paths);
  let done: string;
  if (up.canType) {
    io.paste(id, text);
    done = r.paths.length === 1 ? t('drop.uploadedOne', { host: hostLabel(h) }) : t('drop.uploadedMany', { n: r.paths.length, host: hostLabel(h) });
  } else {
    // The pane lost the focus (or closed) during the upload: typing now could land in whatever is in front (an editor, a
    // password prompt). The paths go to the clipboard instead.
    try { await io.copy(text.trimEnd()); done = t('drop.copied', { n: r.paths.length, host: hostLabel(h) }); } catch { done = t('drop.uploadedNotTyped', { n: r.paths.length, host: hostLabel(h) }); }
  }
  io.toast([done, ...notes].join(' '));
}
