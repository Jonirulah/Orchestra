// Automatic update state and backend calls (src-tauri/src/updater.rs).
// The pure logic (when to check, versions, errors) is in updatecheck.ts.
import { invoke, Channel } from '@tauri-apps/api/core';
import { inTauri, openUrl } from './backend.ts';
import { app } from './store.svelte.ts';
import { APP_VERSION } from './settings.ts';
import {
  FIRST_CHECK_DELAY_MS, TICK_MS, busyReport, classifyError, errorDetail, progressPct, releasePage, shouldCheck,
  type BusyReport, type UpdateErrorKind,
} from './updatecheck.ts';

export interface UpdateInfo { version: string; current: string; notes: string; date?: string | null }
interface UpdateEnv { current: string; portable: boolean }
type Progress =
  | { event: 'started'; data: { total: number | null } }
  | { event: 'chunk'; data: { got: number } }
  | { event: 'verified' };

export type UpdateStatus = 'idle' | 'checking' | 'latest' | 'available' | 'error' | 'downloading' | 'installing';

// Demo mode (browser without Tauri): `?update=0.3.1` simulates a new version and `&portable=1` the standalone exe.
const demoParams = typeof location !== 'undefined' ? new URLSearchParams(location.search) : new URLSearchParams();

class Updater {
  status = $state<UpdateStatus>('idle');
  info = $state<UpdateInfo | null>(null);
  current = $state(APP_VERSION);
  portable = $state(false);
  /** Check requested by hand from Settings: shows the result even if it's "already the latest". */
  manual = $state(false);
  errorKind = $state<UpdateErrorKind | null>(null);
  errorText = $state('');
  got = $state(0);
  total = $state<number | null>(null);
  /** The user closed the notice for this version (it shows again with the next one or after restarting). */
  dismissed = $state('');
  dialogOpen = $state(false);
  lastCheckAt = $state(0);
  private started = false;

  get pct(): number | null { return progressPct(this.got, this.total); }
  /** Is the top bar notice shown? */
  get showChip(): boolean {
    return !!this.info && this.dismissed !== this.info.version && this.status !== 'checking' && this.status !== 'latest';
  }
  /** What will be closed on install. */
  busy(): BusyReport {
    const sshOpen = app.workspaces.reduce((n, w) => n + w.panes.filter((p) => p.kind === 'ssh' && app.live[p.id]?.state === 'running').length, 0);
    return busyReport({ agentStatuses: app.agents.map((a) => a.status), sshOpen });
  }

  /** Starts the periodic check (once). The first one is delayed so it doesn't slow down startup. */
  start(): void {
    if (this.started) return;
    this.started = true;
    void this.loadEnv();
    window.setTimeout(() => {
      void this.tick();
      window.setInterval(() => void this.tick(), TICK_MS);
    }, FIRST_CHECK_DELAY_MS);
  }

  private async loadEnv(): Promise<void> {
    if (!inTauri) { this.portable = demoParams.get('portable') === '1'; return; }
    try {
      const env = await invoke<UpdateEnv>('update_env');
      this.current = env.current;
      this.portable = env.portable;
    } catch { /* no backend: APP_VERSION stays */ }
  }

  private async tick(): Promise<void> {
    if (this.status === 'checking' || this.status === 'downloading' || this.status === 'installing') return;
    if (!shouldCheck(app.settings.autoUpdate, this.lastCheckAt, Date.now())) return;
    await this.check(false);
  }

  /** Looks for a new version. `manual` = "Check now" button. */
  async check(manual: boolean): Promise<void> {
    if (this.status === 'downloading' || this.status === 'installing') return;
    this.manual = manual;
    this.status = 'checking';
    this.errorKind = null;
    this.errorText = '';
    this.lastCheckAt = Date.now();
    try {
      const info = inTauri ? await invoke<UpdateInfo | null>('update_check') : demoInfo();
      this.info = info;
      this.status = info ? 'available' : 'latest';
    } catch (e) {
      this.fail(String(e));
      // A network failure in the automatic check isn't worth a notice: it retries in 6 h.
      if (!manual) this.info = null;
    }
  }

  openDialog(): void { this.dialogOpen = true; }
  closeDialog(): void {
    if (this.status === 'downloading' || this.status === 'installing') return;
    this.dialogOpen = false;
    if (this.status === 'error' && this.info) this.status = 'available';
  }
  dismiss(): void { if (this.info) this.dismissed = this.info.version; this.dialogOpen = false; }

  /** Portable: opens the release page to download it by hand. */
  download(): void { if (this.info) openUrl(releasePage(this.info.version)); }

  /**
   * Downloads and verifies the signature, then goes through the same exit as Quit (store `requestExit('update')`: unsaved
   * editors, the final state write, awaited), and only then installs. On Windows the installer closes and reopens Orchestra.
   * Cancelled at the exit dialog: nothing is installed and the update stays offered.
   */
  async install(): Promise<void> {
    if (!this.info || this.portable) return;
    this.status = 'downloading';
    this.got = 0;
    this.total = null;
    this.errorKind = null;
    try {
      if (!inTauri) { await demoInstall(this); return; }
      const ch = new Channel<Progress>();
      ch.onmessage = (m) => {
        if (m.event === 'started') this.total = m.data.total;
        else if (m.event === 'chunk') this.got = m.data.got;
      };
      await invoke('update_download', { onEvent: ch });
      // Downloaded and verified. Nothing has been closed yet: on return the panes and Claude sessions are restored.
      if (!(await app.requestExit('update'))) {
        await invoke('update_cancel').catch(() => {});
        this.status = 'available';
        return;
      }
      this.status = 'installing';
      await invoke('update_apply');
    } catch (e) {
      this.fail(String(e));
      // The pending update was consumed: it's requested again so it can be retried.
      if (this.errorKind !== 'signature') void this.recheckSilently();
    }
  }

  private async recheckSilently(): Promise<void> {
    try { if (inTauri) await invoke('update_check'); } catch { /* the error is already visible */ }
  }

  private fail(msg: string): void {
    this.status = 'error';
    this.errorKind = classifyError(msg);
    this.errorText = errorDetail(msg);
  }
}

function demoInfo(): UpdateInfo | null {
  const v = demoParams.get('update');
  if (!v) return null;
  return {
    version: v, current: APP_VERSION, date: '2026-11-07T12:00:00Z',
    notes: '### Added\n- Automatic updates from GitHub releases, with signature check.\n- Settings → General: check for updates now.\n\n### Fixed\n- Pasting images into Claude panes.',
  };
}

async function demoInstall(u: Updater): Promise<void> {
  u.total = 6_000_000;
  const stop = demoParams.get('stop'); // `&stop=40` holds the bar at 40 % (screenshots)
  for (let i = 1; i <= 20; i++) {
    await new Promise((r) => setTimeout(r, 120));
    u.got = (u.total * i) / 20;
    if (stop && (u.pct ?? 0) >= Number(stop)) return;
  }
  u.status = 'installing';
}

export const updater = new Updater();
