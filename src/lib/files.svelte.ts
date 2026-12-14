// Live state of the SFTP browser: which host is open in the drawer, the transfer queue (it continues even if the
// drawer closes) and the "downloaded" notice. The pure logic is in sftp.ts; here it's only wired to Rust and the UI.
import { app } from './store.svelte.ts';
import * as be from './backend.ts';
import * as sb from './sftpbackend.ts';
import { Queue, newId, sameDest, sftpDest, errorKey, joinPath, transferDest } from './sftp.ts';
import type { ProgressMsg, SftpDest, Transfer } from './sftp.ts';
import type { Host } from './model.ts';
import { t } from './i18n.ts';

/** "Pane" id with which the drawer asks Rust for the paths of what's dropped (clipimg.rs `orchestra-drop:<id>`). */
export const DROP_ID = 'sftp-drawer';

export interface FilesView { hostId: string; paneId?: string; start?: string; nonce: number }

class Files {
  view = $state<FilesView | null>(null);
  items = $state<Transfer[]>([]);
  notice = $state<{ text: string; path?: string; bad?: boolean; at: number } | null>(null);
  /** Goes up by 1 when an upload or an operation that changes a remote folder finishes: the drawer reloads if it's its own. */
  changed = $state<{ hostId: string; dir: string; n: number }>({ hostId: '', dir: '', n: 0 });
  /** The drawer puts here what to do with what was dropped. */
  onDrop: ((paths: string[]) => void) | null = null;

  /** Servers (sftpedit.ts `inPlaceKey`) the user let the editor save in place on, after the warning (audit P-21, D5). In
   *  memory only: never saved, so it asks again after a restart and no list of servers reaches state.json or a backup. */
  readonly inPlaceOk = new Set<string>();

  private q = new Queue();
  private wired = false;
  private noticeTimer = 0;

  private wire(): void {
    if (this.wired) return;
    this.wired = true;
    void sb.onSftpProgress((m) => this.progress(m));
    void be.onFileDrop((pane, paths) => { if (pane === DROP_ID) this.onDrop?.(paths); });
  }

  private sync(): void { this.items = this.q.items.map((x) => ({ ...x })); }

  host(id: string): Host | undefined { return app.hostById(id); }

  /** Opens the drawer with the host's browser. Goes through the fingerprint first, as when opening a pane. */
  /** A fresh user action on this host: a recent Cancel of its login no longer refuses the prompts (sshprompt.rs). Not called
   *  by the queue itself, so transfers that were already queued behind a Cancel do not each ask again. */
  private gesture(h: Host | undefined): void {
    if (h) void be.sshLoginRetry(sftpDest(h)).catch(() => {});
  }

  async open(hostId: string, paneId?: string): Promise<void> {
    this.wire();
    const h = this.host(hostId);
    if (!h) return;
    this.gesture(h);
    if (!(await app.ensureHostKey(h))) return;
    const cwd = paneId ? app.live[paneId]?.cwd : undefined;
    const start = cwd && (cwd.startsWith('/') || cwd.startsWith('~')) ? cwd : undefined;
    this.view = { hostId, paneId, start, nonce: Date.now() };
  }

  close(): void { this.view = null; }

  /** The host's current target, if it is still `dest` (the server the caller's listing or action was for). */
  private still(hostId: string, dest: SftpDest): Host | undefined {
    const h = this.host(hostId);
    return h && sameDest(sftpDest(h), dest) ? h : undefined;
  }

  /** Queues an upload to `dest`, the server the drawer listed `dir` from. Refused (false) if the host points elsewhere now. */
  upload(hostId: string, dest: SftpDest, local: string, dir: string, name: string, overwrite: boolean): boolean {
    this.wire();
    const h = this.still(hostId, dest);
    if (!h) { this.say(t('files.err.destchanged'), undefined, true); return false; }
    this.gesture(h);
    this.q.add({ id: newId(), dir: 'up', hostId: h.id, hostName: h.name, dest: { ...dest }, name, local, remoteDir: dir, overwrite });
    this.pump();
    return true;
  }

  /** Queues a download of `remote` from `dest`, the server it was listed on. */
  async download(hostId: string, dest: SftpDest, remote: string, name: string): Promise<void> {
    this.wire();
    let dir: string | undefined = app.settings.sftpDownloadDir || undefined;
    if (app.settings.sftpAskDownload) {
      const p = await sb.sftpPick(true);
      if (!p[0]) return;
      dir = p[0];
    }
    // Checked after the folder picker: the host may have been edited while it was open.
    const h = this.still(hostId, dest);
    if (!h) { this.say(t('files.err.destchanged'), undefined, true); return; }
    this.gesture(h);
    this.q.add({ id: newId(), dir: 'down', hostId: h.id, hostName: h.name, dest: { ...dest }, name, remote, local: dir });
    this.pump();
  }

  /** Can this failed or cancelled transfer be retried as it is? Only while its host still points to the same server. */
  retryable(x: Transfer): boolean {
    const h = this.host(x.hostId);
    return !!transferDest(x, h ? sftpDest(h) : undefined);
  }

  cancel(id: string): void {
    if (this.q.cancel(id)) sb.sftpCancel(id);
    this.sync();
    this.pump();
  }

  retry(id: string): void {
    const x = this.q.get(id);
    if (!x) return;
    // A retry never follows an edited host to another server (with the old folder and overwrite choice): a fresh upload or
    // download from the drawer is needed, which lists the new server and asks about clashes there.
    if (!this.retryable(x)) { this.say(t('files.retryStale', { host: x.hostName, name: x.name }), undefined, true); return; }
    this.gesture(this.host(x.hostId));
    this.q.retry(id);
    this.pump();
  }

  clearFinished(): void { this.q.clearFinished(); this.sync(); }

  bump(hostId: string, dir: string): void { this.changed = { hostId, dir, n: this.changed.n + 1 }; }

  private pump(): void {
    for (const x of this.q.startable()) {
      const h = this.host(x.hostId);
      const fail = (e: unknown) => this.progress({ id: x.id, done: 0, total: 0, state: 'error', error: String(e) });
      if (!h) { fail('host removed'); continue; }
      // Rechecked when it starts (it may have waited behind others while the host was edited): never to another server.
      const d = transferDest(x, sftpDest(h));
      if (!d) { fail('E_DESTCHANGED'); continue; }
      if (x.dir === 'up') sb.sftpUpload(x.id, d, x.local ?? '', x.remoteDir ?? '', x.name, !!x.overwrite).catch(fail);
      else sb.sftpDownload(x.id, d, x.remote ?? '', x.local ?? null).catch(fail);
    }
    this.sync();
  }

  private progress(m: ProgressMsg): void {
    const before = this.q.get(m.id)?.state;
    const x = this.q.progress(m);
    if (!x) return;
    if (before !== x.state && x.state === 'done') {
      if (x.dir === 'down') this.say(t('files.downloaded', { name: x.name }), x.path);
      else if (x.remoteDir) this.bump(x.hostId, x.remoteDir);
    }
    if (before !== x.state && x.state === 'error' && !this.view) {
      const e = errorKey(x.error ?? '');
      this.say(t('files.xferFailed', { name: x.name, error: t(e.key, { detail: e.detail }) }), undefined, true);
    }
    if (x.state !== 'run') this.pump();
    else this.sync();
  }

  say(text: string, path?: string, bad = false): void {
    clearTimeout(this.noticeTimer);
    this.notice = { text, path, bad, at: Date.now() };
    this.noticeTimer = window.setTimeout(() => { this.notice = null; }, path ? 10000 : 6000);
  }

  /** Remote path to the clipboard. */
  async copyPath(p: string): Promise<void> {
    try { await navigator.clipboard.writeText(p); this.say(t('files.copied')); } catch { /* no permission: nothing */ }
  }

  /** Writes the (quoted) path into the SSH pane, without Enter. */
  pasteToPane(paneId: string, text: string): void {
    be.ptyWrite(paneId, text);
    app.focus(paneId);
  }

  join = joinPath;
}

export const files = new Files();
