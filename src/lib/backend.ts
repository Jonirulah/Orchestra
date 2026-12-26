import { invoke, Channel } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { UsageResult } from './usageQuery.ts';
import type { EncPeek, SecretItem, SecretName } from './encbackup.ts';
import type { HostKeyItem, KnownHostInfo } from './trustrestore.ts';
import type { SiInfo } from './simode.ts';
import { demoHistory, type HistPoint } from './history.ts';
import type { InstalledFont } from './fontlist.ts';
import type { ClaudeThemeFile } from './claudetheme.ts';
import type { WindowEffect } from './settings.ts';
import { cleanOutcome, type EndOutcome } from './keptpending.ts';
import { demoAccounts, demoMcpBase, demoMcpDef, demoQuery, DEMO_CODEX_DEFAULT } from './demodata.ts';
import type { KindDetect } from './agentkinds.ts';
import type { GeoResult } from './geoflag.ts';
import { demoScanReport, demoSessionReport, demoAdvice, demoReport } from './consumptiondemo.ts';

export const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export interface SpawnSpec {
  id: string;
  program: string;
  args?: string[];
  cwd?: string;
  env?: Record<string, string>;
  cols: number;
  rows: number;
  /** Remote Claude pane: vault entry NAME (or the server's own login), remote folder, conversation id, kept alive the tmux
   *  session, the extra `claude` arguments and the agent variables; Rust checks it all and does the rest (remote_launch.rs). */
  remoteClaude?: import('./remotelaunch.ts').RemoteClaudeSpawn;
}
type LaunchId = import('./panelaunch.ts').LaunchId;
export interface ShellProfile { id: string; name: string; program: string; args: string[] }
export interface SshConfigHost {
  alias: string; hostname?: string; user?: string; port?: number;
  identityFile?: string; proxyJump?: string; proxyCommand?: string;
}

// ---------- demo mode (browser without Tauri): lets you iterate on the UI without compiling Rust ----------
const demo = new Map<string, (b: Uint8Array) => void>();
const demoExit = new Set<(id: string, code: number, launch?: LaunchId) => void>();
/** The launch each demo pane's "process" belongs to (its exits carry it, like Rust's `pty-exit`). */
const demoLaunch = new Map<string, LaunchId>();
/** Demo panes whose "process" was killed and has not been launched again. */
const demoDead = new Set<string>();
/** Demo launches spawned so far per pane (for `?spawnfail=`). */
const demoSpawns = new Map<string, number>();
const enc = new TextEncoder();
const demoCwd = new Map<string, string>();
function demoOut(id: string, s: string) { demo.get(id)?.(enc.encode(s)); }

// SSH drop demo: `?drop=N` makes every demo SSH pane drop N s after connecting (once), fail the
// 1st retry and come back on the 2nd. `&dropfail=1` = the network never comes back (gives up on attempts); `&dropfail=auth` = the
// 2nd retry is rejected by the server (gives up on authentication). Browser only, never in the app.
const demoSsh = new Set<string>();
const demoAttaches = new Map<string, number>();
function demoParam(k: string): string | null { return typeof location === 'undefined' ? null : new URLSearchParams(location.search).get(k); }
/** Seconds of `?drop=` (0 = off; minimum 2). Always 0 inside Tauri. */
export function demoDrop(): number {
  if (inTauri) return 0;
  const n = Number(demoParam('drop')) || 0;
  return n > 0 ? Math.max(2, Math.min(n, 600)) : 0;
}
/** Reconnection settings used by the demo with `?drop=`: the session counts as established, and retries show without waiting minutes. */
export function demoDropSettings(s: { sshReconnectMaxAttempts: number }): { sshAutoReconnect: true; sshReconnectMinUpSec: number; sshReconnectFirstDelaySec: number; sshReconnectFactor: number; sshReconnectMaxAttempts: number } {
  return {
    sshAutoReconnect: true, sshReconnectMinUpSec: demoDrop() - 1, sshReconnectFirstDelaySec: 5, sshReconnectFactor: 1.2,
    sshReconnectMaxAttempts: demoParam('dropfail') === '1' ? 3 : s.sshReconnectMaxAttempts,
  };
}
/** A demo "process" exits: with the launch it belonged to when its exit was decided (a late timer of a replaced one names it). */
function demoExitNow(id: string, code: number, launch: LaunchId | undefined = demoLaunch.get(id)) { for (const cb of demoExit) cb(id, code, launch); }
/** A demo SSH pane with `?drop=`: connects, drops, fails, comes back (or not). */
function demoSshAttach(id: string, dropSec: number): void {
  const n = demoAttaches.get(id) ?? 0;
  demoAttaches.set(id, n + 1);
  const ok = () => demoOut(id, '\x1b[2mLinux demo-host 6.8.0 x86_64\x1b[0m\r\nLast login: Sat Nov  7 17:04:11 2026 from 10.0.0.5\r\n\x1b[32mdemo@demo-host\x1b[0m:\x1b[34m~\x1b[0m$ ');
  const fail = (msg: string) => setTimeout(() => {
    if (!demo.has(id)) return;
    demoOut(id, msg + '\r\n');
    const l = demoLaunch.get(id);
    setTimeout(() => demoExitNow(id, 255, l), 300);
  }, 700);
  if (n === 0) {
    ok();
    const l = demoLaunch.get(id);
    setTimeout(() => {
      if (!demo.has(id)) return;
      demoOut(id, '\r\nclient_loop: send disconnect: Connection reset\r\n');
      demoExitNow(id, 255, l);
    }, dropSec * 1000);
    return;
  }
  const mode = demoParam('dropfail');
  if (mode === 'auth' && n >= 2) { fail('demo@demo-host: Permission denied (publickey,password).'); return; }
  if (mode || n === 1) { fail('ssh: connect to host demo-host port 22: Connection timed out'); return; }
  ok();
}

// Demo with REAL Claude Code output: `?claude=claude-2.1.322-dark` replays that capture from src/lib/fixtures/claude/
// (Vite server only) in the Claude panes, in chunks, up to just before exiting. Useful to see the markdown colors.
const demoClaude = new Set<string>();
function demoClaudeReplay(id: string, name: string): void {
  if (!/^[a-z0-9.-]+$/.test(name)) return;
  void fetch(`/src/lib/fixtures/claude/${name}.bin`).then((r) => r.arrayBuffer()).then((buf) => {
    let text = new TextDecoder().decode(buf);
    // Up to the last frame before "Press Ctrl-C again to exit" (the capture ends with two Ctrl+C).
    const end = text.indexOf('Press Ctrl-C');
    if (end > 0) text = text.slice(0, text.lastIndexOf('(B', end));
    const b = enc.encode(text);
    let i = 0;
    const step = () => { if (i >= b.length) return; demo.get(id)?.(b.slice(i, i + 997)); i += 997; setTimeout(step, 0); };
    step();
  }).catch(() => demoOut(id, `demo: no ${name}
`));
}
/** Starts the pane's process for `launch` (panelaunch.ts). Rejects with Rust's `SpawnError` object (read it with
 *  `spawnFailure`): obsolete, refused (with the previous process as it was) or failed. Demo: `?spawnslow=<ms>` delays every
 *  spawn; `?spawnfail=refused|failed` makes every spawn but a pane's first one fail that way (browser only). */
export async function ptySpawn(spec: SpawnSpec, launch?: LaunchId): Promise<number> {
  if (!inTauri) {
    const slow = Number(demoParam('spawnslow')) || 0;
    if (slow > 0) await new Promise((r) => setTimeout(r, Math.min(slow, 60000)));
    const n = (demoSpawns.get(spec.id) ?? 0) + 1;
    demoSpawns.set(spec.id, n);
    const fail = demoParam('spawnfail');
    if (n > 1 && fail === 'refused') {
      const prev = demoLaunch.get(spec.id);
      throw { kind: 'refused', message: 'Demo: this launch was refused (the previous process is kept).', previous: prev && demo.has(spec.id) ? { kind: 'running', launch: prev } : { kind: 'none' } };
    }
    if (n > 1 && fail === 'failed') { demo.delete(spec.id); demoLaunch.delete(spec.id); throw { kind: 'failed', message: 'Demo: the process could not be started.' }; }
    if (launch) demoLaunch.set(spec.id, launch); else demoLaunch.delete(spec.id);
    demoDead.delete(spec.id);
    if (spec.cwd) demoCwd.set(spec.id, spec.cwd); if (spec.program === 'ssh') demoSsh.add(spec.id); if ((spec.args ?? []).join(' ').includes('& claude')) demoClaude.add(spec.id);
    return 0;
  }
  return invoke<number>('pty_spawn', { spec, launch: launch ?? null });
}

/** Attaches the pane's output. With `launch`, only to that launch's process (rejects when another launch's is there). */
export async function ptyAttach(id: string, onData: (b: Uint8Array) => void, launch?: LaunchId): Promise<number | null> {
  if (!inTauri) {
    const cur = demoLaunch.get(id);
    if (launch && cur && (cur.page !== launch.page || cur.seq !== launch.seq)) throw new Error('A newer launch of this pane took over.');
    demo.set(id, onData);
    if (demoSsh.has(id) && demoDrop() > 0) { demoSshAttach(id, demoDrop()); return null; }
    if (demoClaude.has(id) && demoParam('claude')) { demoClaudeReplay(id, demoParam('claude')!); return null; }
    // `?slow=3000` in the demo URL delays the first output: useful to see the "connecting…" notice of SSH panes.
    const slow = Number(new URLSearchParams(location.search).get('slow')) || 0;
    // The demo also "reports" its folder (OSC 9;9) to exercise the real xterm handler (git label).
    const dirs = ['C:\\Users\\demo', 'C:\\Dev\\orchestra', 'C:\\Dev\\rebase-fix', 'C:\\Dev\\clean-app'];
    const osc = demoCwd.has(id) ? `\x1b]9;9;${dirs[[...demoCwd.keys()].indexOf(id) % dirs.length]}\x07` : '';
    const first = () => demoOut(id, `\x1b[33mOrchestra · demo mode (no backend)\x1b[0m\r\n$ ${osc}`);
    if (slow > 0) setTimeout(first, Math.min(slow, 60000)); else first();
    // Demo SSH pane: a dev server "starts" on the remote (detected-port notice; see portdetect.ts).
    if (demoSsh.has(id)) setTimeout(() => demoOut(id, 'npm run dev\r\n\r\n  \x1b[32m\x1b[1mVITE\x1b[22m v5.4.2\x1b[39m  \x1b[2mready in \x1b[0m\x1b[1m312\x1b[22m\x1b[2m\x1b[0m ms\r\n\r\n  \x1b[32m➜\x1b[39m  \x1b[1mLocal\x1b[22m:   \x1b[36mhttp://localhost:\x1b[1m5173\x1b[22m/\x1b[39m\r\n  \x1b[32m➜\x1b[39m  \x1b[1mNetwork\x1b[22m: \x1b[2muse \x1b[22m\x1b[1m--host\x1b[22m\x1b[2m to expose\x1b[22m\r\n'), Math.max(slow, 0) + 1500);
    return null;
  }
  const ch = new Channel<ArrayBuffer | number[]>();
  ch.onmessage = (m) => onData(m instanceof ArrayBuffer ? new Uint8Array(m) : Uint8Array.from(m));
  return invoke<number | null>('pty_attach', { id, onData: ch, launch: launch ?? null });
}

export function ptyWrite(id: string, data: string): void {
  if (!inTauri) {
    demoOut(id, data === '\r' ? '\r\n$ ' : data === '\x7f' ? '\b \b' : data);
    return;
  }
  void invoke('pty_write', { id, data });
}
export function ptyResize(id: string, cols: number, rows: number): void {
  if (inTauri) void invoke('pty_resize', { id, cols, rows });
}
const notNewer = (a: LaunchId | undefined, upto: LaunchId | undefined): boolean => !a || !upto || a.page !== upto.page || a.seq <= upto.seq;
/** Kills the pane's process (the session stays, to show its exit). `upto` (panelaunch.ts `stop`): no launch up to it may spawn
 *  afterwards, and a newer process is not touched. Resolves once Rust has done it, with whether a live process was there to
 *  kill (never rejects). */
export function ptyKill(id: string, upto?: LaunchId): Promise<boolean> {
  if (inTauri) return invoke<boolean>('pty_kill', { id, upto: upto ?? null }).then((b) => !!b, () => false);
  const l = demoLaunch.get(id);
  const live = (demo.has(id) || !!l) && notNewer(l, upto) && !demoDead.has(id);
  if (live) { demoDead.add(id); setTimeout(() => demoExitNow(id, 1, l), 100); } // a spawned, never attached one too (as Rust)
  return Promise.resolve(live);
}
/** A page of the window starts: Rust revokes the token handshakes of every older page at once. */
export function ptyHello(page: string): void {
  if (inTauri) void invoke('pty_hello', { page }).catch(() => {});
}
/** Kills and forgets the pane's process; `upto` as in `ptyKill`. Resolves once Rust has done it (never rejects). */
export function ptyClose(id: string, upto?: LaunchId): Promise<void> {
  if (!inTauri) {
    if (notNewer(demoLaunch.get(id), upto)) { demo.delete(id); demoLaunch.delete(id); }
    return Promise.resolve();
  }
  return invoke('pty_close', { id, upto: upto ?? null }).then(() => {}, () => {});
}
/** A pane's process ended. `launch`: the launch it belonged to (absent from an older backend). */
export async function onPtyExit(cb: (id: string, code: number, launch?: LaunchId) => void): Promise<UnlistenFn> {
  if (!inTauri) { demoExit.add(cb); return () => demoExit.delete(cb); }
  return listen<{ id: string; code: number; launch?: LaunchId | null }>('pty-exit', (e) => cb(e.payload.id, e.payload.code, e.payload.launch ?? undefined));
}

/** WebView2's compositor is due a reset (compositor_reset.rs): the page says whether now is a good moment. */
export async function onCompositorResetDue(cb: () => void): Promise<UnlistenFn> {
  return inTauri ? listen('compositor-reset-due', () => cb()) : () => {};
}
export function compositorReset(): void { if (inTauri) void invoke('compositor_reset').catch(() => {}); }

export async function detectShells(): Promise<ShellProfile[]> {
  if (!inTauri) return [{ id: 'powershell', name: 'Windows PowerShell', program: 'powershell.exe', args: [] },
    { id: 'cmd', name: 'Command Prompt', program: 'cmd.exe', args: [] },
    { id: 'gitbash', name: 'Git Bash', program: 'bash.exe', args: [] }];
  return invoke('detect_shells');
}
export interface ClaudeThemesResult { dir: string; ok: boolean; written: number; removed: number; error: string | null }
/** Writes the Claude themes to `<account>/themes/orchestra-*.json` of each account. */
export async function claudeThemesWrite(dirs: string[], files: ClaudeThemeFile[]): Promise<ClaudeThemesResult[]> {
  if (!inTauri) return dirs.map((dir) => ({ dir, ok: true, written: files.length, removed: 0, error: null }));
  return invoke('claude_themes_write', { dirs, files });
}
export interface ClaudeThemeSetResult { dir: string; ok: boolean; action: 'set' | 'kept' | 'manual' | 'restored' | 'none'; error: string | null }
/** Sets (`on`) or restores (`!on`) the Claude theme in `<account>/settings.json` of each account (claude_theme_choice.rs). */
export async function claudeThemeSet(dirs: string[], on: boolean, theme: string): Promise<ClaudeThemeSetResult[]> {
  if (!inTauri) return dirs.map((dir) => ({ dir, ok: true, action: on ? 'set' : 'none', error: null }));
  return invoke('claude_theme_set', { dirs, on, theme });
}
/** Fonts installed on the system (DirectWrite). In the demo, a few to show the list groups. */
export async function listFonts(): Promise<InstalledFont[]> {
  if (!inTauri) return [{ name: 'Consolas', newSinceStart: false }, { name: 'Arial', newSinceStart: false }, { name: 'Fuente Nueva Demo', newSinceStart: true }];
  return invoke('list_fonts');
}
export async function sshConfigHosts(): Promise<SshConfigHost[]> {
  if (!inTauri) return [{ alias: 'prod-web', hostname: '10.0.0.5', user: 'deploy' }];
  return invoke('ssh_config_hosts');
}
export async function homeDir(): Promise<string> { return inTauri ? invoke('home_dir') : 'C:\\Users\\demo'; }
/** Is it an existing folder, given as a full path (commands.rs `dir_exists`)? The demo says yes to any path under C:\Users\demo. */
export async function dirExists(path: string): Promise<boolean> {
  return inTauri ? invoke<boolean>('dir_exists', { path }) : /^C:\\Users\\demo(?:\\|$)/i.test(path);
}
/** What `state.json` holds (store.rs `Loaded`): `damaged` = bytes that are not text, `unreadable` = an I/O error. */
export type LoadedState = { kind: 'missing' } | { kind: 'ok'; json: string } | { kind: 'unreadable'; error: string } | { kind: 'damaged'; error: string };
/** Reads the state for this page load; `epoch` registers the page, so a late save of a reloaded page is never written. */
export async function loadState(epoch: string): Promise<LoadedState> {
  if (!inTauri) { const json = localStorage.getItem('orchestra-state'); return json === null ? { kind: 'missing' } : { kind: 'ok', json }; }
  return invoke<LoadedState>('load_state', { epoch });
}
/** Writes the state (atomically). `order`: this page load's epoch and the snapshot's sequence number (persistence.ts). */
export async function saveState(json: string, order?: { epoch: string; seq: number }): Promise<void> {
  if (!inTauri) { localStorage.setItem('orchestra-state', json); return; }
  await invoke('save_state', { json, epoch: order?.epoch ?? null, seq: order?.seq ?? null });
}
/** A previous valid state the recovery dialog offers (store.rs `Generation`). */
export interface StateGeneration { folder: 'recovery' | 'backups'; name: string; savedAt: number; bytes: number }
export async function stateGenerations(): Promise<StateGeneration[]> {
  if (!inTauri) {
    const copy = localStorage.getItem('orchestra-state-safety-copy');
    return copy ? [{ folder: 'backups', name: 'state-0000000000000-00.json', savedAt: Date.now() - 3_600_000, bytes: copy.length }] : [];
  }
  return invoke<StateGeneration[]>('state_generations');
}
/** Keeps a copy of the current `state.json` in `recovery/` (`moveIt`: moves it there). Returns where it is (null: there was none). */
export async function stateQuarantine(moveIt: boolean): Promise<string | null> {
  if (!inTauri) {
    const cur = localStorage.getItem('orchestra-state');
    if (cur === null) return null;
    localStorage.setItem('orchestra-state-damaged', cur);
    if (moveIt) localStorage.removeItem('orchestra-state');
    return '(browser demo: localStorage)'; // i18n-ignore: demo path
  }
  return invoke<string | null>('state_quarantine', { moveIt });
}
/** Puts a previous state back as `state.json` (a copy of the current one is kept first). */
export async function stateRestoreGeneration(g: Pick<StateGeneration, 'folder' | 'name'>): Promise<void> {
  if (!inTauri) {
    const copy = localStorage.getItem('orchestra-state-safety-copy');
    if (copy === null) throw new Error('No copy'); // i18n-ignore: demo only
    const cur = localStorage.getItem('orchestra-state');
    if (cur !== null) localStorage.setItem('orchestra-state-damaged', cur);
    localStorage.setItem('orchestra-state', copy);
    return;
  }
  await invoke<string>('state_restore_generation', { folder: g.folder, name: g.name });
}
// ---------- quitting (lifecycle.rs): the window's close and the tray's Quit ask the page first ----------
/** The window's close or the tray's Quit (`serial` is acknowledged with `exitAck`). */
export function onExitRequest(cb: (serial: number, reason: 'window' | 'tray') => void): Promise<UnlistenFn> {
  if (!inTauri) return Promise.resolve(() => {});
  return listen<{ serial: number; reason: string }>('orchestra-exit-request', (e) => cb(e.payload.serial, e.payload.reason === 'tray' ? 'tray' : 'window'));
}
/** The page's exit listener is up: Rust asks it from now on instead of quitting without it. */
export function exitListening(): void {
  if (inTauri) void invoke('exit_listening').catch(() => {});
}
/** The page got exit request `serial` (Rust quits without it after a few seconds otherwise). */
export function exitAck(serial: number): void {
  if (inTauri) void invoke('exit_ack', { serial }).catch(() => {});
}
/** The page is done (editors saved or discarded, state on disk): quit. */
export function appQuit(): void {
  if (inTauri) void invoke('app_quit').catch(() => {});
}
/** Shows the window (from the tray) before the page asks something. */
export function appShow(): void {
  if (inTauri) void invoke('app_show').catch(() => {});
}
/** Quits from the startup recovery screen (the browser demo has nothing to quit). */
export function bootQuit(): void {
  if (inTauri) void invoke('boot_quit');
}
/** Safety copy of the state before a backup import (Rust writes `<data dir>/backups/state-….json`, keeps the newest 5).
 *  Returns the file's path. The browser demo keeps one in localStorage. */
export async function stateSafetyCopy(json: string): Promise<string> {
  if (!inTauri) { localStorage.setItem('orchestra-state-safety-copy', json); return '(browser demo: localStorage)'; } // i18n-ignore: demo path
  return invoke<string>('state_safety_copy', { json });
}
/** State folder (the test browser has none: localStorage is used). */
export async function dataDir(): Promise<string> {
  return inTauri ? invoke<string>('data_dir') : '(browser demo: localStorage)';
}
export function openDataDir(): void {
  if (inTauri) void invoke('open_data_dir');
}
/** Opens an account's folder in Explorer (the backend only accepts folders of saved accounts). */
export async function openAccountDir(dir: string): Promise<void> {
  if (inTauri) await invoke('open_account_dir', { dir });
}
export function openUrl(url: string): void {
  if (inTauri) void invoke('open_url', { url }); else window.open(url, '_blank');
}
export function setCloseToTray(enabled: boolean): void {
  if (inTauri) void invoke('set_close_to_tray', { enabled });
}
/** Ends a kept-alive remote Claude session on its server (`tmux kill-session`, no terminal): ended, absent (it was not there),
 *  failed (the server answered but it may still run) or unreachable (ssh itself failed). Throws on a timeout. */
export async function remoteClaudeEnd(spec: SpawnSpec): Promise<EndOutcome> {
  if (!inTauri) return 'ended';
  return cleanOutcome(await invoke<unknown>('remote_claude_end', { spec }));
}
/** A kept-alive pane reattached: the account its session was born with (checked against the launch's nonce in Rust). */
export async function onRemoteAccount(cb: (id: string, account: string | null, login: boolean) => void): Promise<UnlistenFn> {
  if (!inTauri) return () => {};
  return listen<{ id: string; account: string | null; login?: boolean }>('remote-account', (e) => cb(e.payload.id, e.payload.account, e.payload.login === true));
}
/** Remote Claude panes allowed (Rust refuses them until this says so). */
export async function setRemoteClaude(enabled: boolean): Promise<void> {
  if (inTauri) await invoke('set_remote_claude', { enabled }).catch(() => {});
}
/** Windows' own title bar on the main window (Settings → General → Use the system title bar; titlebar.ts). Returns whether the
 *  window shows it now; null in the demo or when it failed. Never throws. */
export async function setWindowDecorations(on: boolean): Promise<boolean | null> {
  if (!inTauri) return null;
  try { return await invoke<boolean>('set_system_title_bar', { enabled: on }); } catch { return null; }
}
/** Whether the main window shows Windows' title bar; null in the browser demo or when it can't be asked. */
export async function windowDecorated(): Promise<boolean | null> {
  if (!inTauri) return null;
  try {
    const { getCurrentWindow } = await import('@tauri-apps/api/window');
    return await getCurrentWindow().isDecorated();
  } catch { return null; }
}
/** Window glass (glass.rs). Returns the effect actually applied (Mica falls back to Acrylic outside Windows 11). */
export async function setWindowGlass(glass: boolean, effect: WindowEffect): Promise<WindowEffect> {
  if (!inTauri) return glass ? effect : 'none'; // browser demo: no window to touch
  try { return await invoke<WindowEffect>('set_window_glass', { glass, effect }); } catch { return 'none'; }
}
/** System tray menu texts (in the chosen language). */
export function setTrayLabels(show: string, quit: string): void {
  if (inTauri) void invoke('set_tray_labels', { show, quit });
}

// ---------- secret vault and SSH keys ----------
// Write-only from the UI: no command ever returns a secret.
export interface SshKeyInfo {
  name: string; pubPath: string; privatePath?: string; hasPrivate: boolean;
  keyType: string; bits?: number; fingerprint: string; comment: string;
  publicKey: string; hasSavedPassphrase: boolean;
}
/** Demo mode: only remembers the NAMES of what was "saved" (never the value). */
const demoSecrets = new Set<string>();
const demoKeys: SshKeyInfo[] = [
  { name: 'id_ed25519', pubPath: 'C:\\Users\\demo\\.ssh\\id_ed25519.pub', privatePath: 'C:\\Users\\demo\\.ssh\\id_ed25519', hasPrivate: true,
    keyType: 'ED25519', bits: 256, fingerprint: 'SHA256:Zk3w9mQ2hX0nT7yLr1PqVbN5aCdE8fGhJkLmNoPqRsT', comment: 'demo@laptop',
    publicKey: 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDemoDemoDemoDemoDemoDemoDemoDemoDemoDemoDemo demo@laptop', hasSavedPassphrase: false },
  { name: 'work_rsa', pubPath: 'C:\\Users\\demo\\.ssh\\work_rsa.pub', hasPrivate: false,
    keyType: 'RSA', bits: 3072, fingerprint: 'SHA256:Aa1Bb2Cc3Dd4Ee5Ff6Gg7Hh8Ii9Jj0KkLlMmNnOoPpQ', comment: 'work',
    publicKey: 'ssh-rsa AAAAB3NzaC1yc2EDemoDemoDemoDemo work', hasSavedPassphrase: true },
];
export async function secretSet(key: string, value: string): Promise<void> {
  if (!inTauri) { demoSecrets.add(key); return; }
  await invoke('secret_set', { key, value });
}
export async function secretExists(key: string): Promise<boolean> {
  if (!inTauri) return demoSecrets.has(key);
  return invoke<boolean>('secret_exists', { key });
}
export async function secretDelete(key: string): Promise<void> {
  if (!inTauri) { demoSecrets.delete(key); return; }
  await invoke('secret_delete', { key });
}
/** Copies a saved secret to another entry without it passing through the UI. */
export async function secretCopy(from: string, to: string): Promise<void> {
  if (!inTauri) { demoSecrets.add(to); return; }
  await invoke('secret_copy', { from, to });
}
// ---------- encrypted backup (encbackup.rs): the passphrase goes to Rust, secret values never come back ----------

export interface EncExported { path: string; secrets: string[] }
/** `full`: a format 3 file (its backup is the full one); `knownHosts`: the host keys it carries, as fingerprints. */
export interface EncDecrypted { token: string; backup: string; secrets: SecretName[]; knownHosts: KnownHostInfo[]; full: boolean }
export interface EncApplyReport {
  written: string[]; kept: string[]; mismatched: string[]; failed: string[];
  hostsWritten: string[]; hostsKept: string[]; hostsSkipped: string[]; hostsFailed: string[];
}

/** Encrypts the backup plus its vault secrets and saves it: to the remembered fixed file (`fixed`, picked in Settings → Data and
 *  kept by Rust: no path is sent from here) or where the user picks in a native dialog. null = cancelled.
 *  `hostSecrets`: the host vault entries in use now (hostgrants.ts `secretsInUse`); no other host entry is exported.
 *  `includeDevice`: this PC's name goes in the file's readable header (setting `backupDeviceName`). */
export async function backupEncrypt(json: string, passphrase: string, fileName: string, hostSecrets: string[],
  opts: { fixed: boolean; includeDevice: boolean; includeTokens: boolean; tokens: string[] }): Promise<EncExported | null> {
  if (!inTauri) throw new Error('encbackup:desktop-only');
  return invoke<EncExported | null>('backup_encrypt', {
    json, passphrase, fileName, hostSecrets, fixed: opts.fixed, includeDevice: opts.includeDevice,
    // `tokens`: the `claude-token:` entries of the accounts holding one; Rust ignores them without `includeTokens` (the opt-in).
    includeTokens: opts.includeTokens, tokens: opts.includeTokens ? opts.tokens : [],
  });
}
/** The readable header of an encrypted file (export time, PC name), before the passphrase. Not verified until decrypted. */
export async function backupPeek(armored: string): Promise<EncPeek> {
  if (!inTauri) return { version: 2, exportedAt: '2026-12-09T10:11:12Z', device: 'DEMO-PC' };
  return invoke<EncPeek>('backup_peek', { armored });
}

// ---------- fixed backup files (backup_file.rs): Rust keeps the paths, the page only says which kind ----------

export type BackupKind = 'plain' | 'encrypted';
export interface BackupTargets { plain?: string; encrypted?: string }
const demoTargets: BackupTargets = {};
export async function backupTargets(): Promise<BackupTargets> {
  if (!inTauri) return { ...demoTargets };
  return invoke<BackupTargets>('backup_targets');
}
/** Native save dialog; the chosen path is remembered by Rust. null = cancelled. */
export async function backupPickPath(kind: BackupKind): Promise<string | null> {
  if (!inTauri) { demoTargets[kind] = `G:\\My Drive\\Orchestra\\orchestra-backup.${kind === 'plain' ? 'json' : 'orchbak'}`; return demoTargets[kind] ?? null; } // i18n-ignore: demo path
  return invoke<string | null>('backup_pick_path', { kind });
}
export async function backupForgetPath(kind: BackupKind): Promise<void> {
  if (!inTauri) { delete demoTargets[kind]; return; }
  await invoke('backup_forget_path', { kind });
}
/** Writes the plain backup to its remembered fixed file (the previous one is kept as `.previous`). Returns the path. */
export async function backupWritePlain(json: string): Promise<string> {
  if (!inTauri) throw new Error('encbackup:desktop-only');
  return invoke<string>('backup_write_plain', { json });
}

// ---------- instance (instance.rs) ----------

/** The name of this Orchestra instance; null for the normal one. The browser demo shows one with `?instance=<name>`. */
export async function instanceName(): Promise<string | null> {
  if (!inTauri) return demoParam('instance') || null;
  return (await invoke<{ name: string | null }>('instance_info')).name;
}
/** Decrypts: the non-secret backup JSON and the NAMES of the secrets (the values stay in Rust until applied). */
export async function backupDecrypt(armored: string, passphrase: string): Promise<EncDecrypted> {
  if (!inTauri) throw new Error('encbackup:desktop-only');
  return invoke<EncDecrypted>('backup_decrypt', { armored, passphrase });
}
/** Writes the planned secrets, and appends the planned host keys (`hosts`, only with the trust opt-in). */
export async function backupApplySecrets(token: string, items: SecretItem[], hosts: HostKeyItem[] = []): Promise<EncApplyReport> {
  if (!inTauri) throw new Error('encbackup:desktop-only');
  return invoke<EncApplyReport>('backup_apply_secrets', { token, items, hosts });
}
export async function backupDiscardSecrets(): Promise<void> {
  if (!inTauri) return;
  await invoke('backup_discard_secrets');
}
export async function sshKeysList(): Promise<SshKeyInfo[]> {
  if (!inTauri) return demoKeys.map((k) => ({ ...k }));
  return invoke<SshKeyInfo[]>('ssh_keys_list');
}
export async function sshKeygen(name: string, comment: string, passphrase: string | undefined, savePassphrase: boolean): Promise<SshKeyInfo> {
  if (!inTauri) {
    if (demoKeys.some((k) => k.name === name)) throw new Error(`A key named «${name}» already exists; pick another name`);
    const k: SshKeyInfo = {
      name, pubPath: `C:\\Users\\demo\\.ssh\\${name}.pub`, privatePath: `C:\\Users\\demo\\.ssh\\${name}`, hasPrivate: true,
      keyType: 'ED25519', bits: 256, fingerprint: 'SHA256:DemoDemoDemoDemoDemoDemoDemoDemoDemoDemoDemo', comment,
      publicKey: `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAADemo ${comment}`, hasSavedPassphrase: !!passphrase && savePassphrase,
    };
    demoKeys.push(k);
    return { ...k };
  }
  return invoke<SshKeyInfo>('ssh_keygen', { name, comment, passphrase: passphrase || null, savePassphrase });
}
export function sshKeyReveal(name: string): Promise<void> {
  return inTauri ? invoke('ssh_key_reveal', { name }) : Promise.resolve();
}
export async function sshKeyForgetPassphrase(name: string): Promise<void> {
  if (!inTauri) { const k = demoKeys.find((x) => x.name === name); if (k) k.hasSavedPassphrase = false; return; }
  await invoke('ssh_key_forget_passphrase', { name });
}
// ---------- server fingerprint (hosts with a saved secret) ----------
export interface ScannedKey { keyType: string; algo: string; fingerprint: string; line: string }
export interface HostKeyProbe {
  status: 'known' | 'unknown' | 'jump' | 'alias';
  /** REAL host name and port being connected to (after resolving ~/.ssh/config). */
  host: string; port: number;
  /** Name as known_hosts writes it: `host` or `[host]:port`. */
  pattern: string;
  keys: ScannedKey[];
}
/** Demo mode: names "trusted" in this session. A host containing "known" is already known; "down" doesn't answer. */
const demoTrusted = new Set<string>();
export async function hostKeyProbe(host: string, port: number | undefined, user: string | undefined, proxyJump: string | undefined): Promise<HostKeyProbe> {
  if (!inTauri) {
    await new Promise((r) => setTimeout(r, 600));
    const h = host.trim().toLowerCase().replace(/\.$/, '');
    const p = port || 22;
    const pattern = p === 22 ? h : `[${h}]:${p}`;
    const base = { host: h, port: p, pattern };
    if (h.includes('known') || demoTrusted.has(pattern)) return { ...base, status: 'known', keys: [] };
    if (proxyJump?.trim()) return { ...base, status: 'jump', keys: [] };
    if (h.includes('down')) throw new Error(`Could not read the host key of ${h}:${p} (timed out). Check the address and port, and that the server is reachable.`);
    return {
      ...base, status: 'unknown',
      keys: [
        { keyType: 'ED25519', algo: 'ssh-ed25519', fingerprint: 'SHA256:QdmizYy61MB96NGyVJthrCS+ez63ogtKD+yCvF/Dbl8', line: 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAADemo' },
        { keyType: 'RSA', algo: 'ssh-rsa', fingerprint: 'SHA256:Aa1Bb2Cc3Dd4Ee5Ff6Gg7Hh8Ii9Jj0KkLlMmNnOoPpQ', line: 'ssh-rsa AAAAB3NzaC1yc2EDemo' },
      ],
    };
  }
  return invoke<HostKeyProbe>('hostkey_probe', { host, port: port ?? null, user: user ?? null, proxyJump: proxyJump ?? null });
}
/** Adds the keys accepted by the user to ~/.ssh/known_hosts (append only, never rewrites). */
export async function hostKeyTrust(host: string, port: number, lines: string[]): Promise<void> {
  if (!inTauri) { demoTrusted.add(port === 22 ? host : `[${host}]:${port}`); return; }
  await invoke('hostkey_trust', { host, port, lines });
}
/** Seconds without keyboard or mouse input on the system (GetLastInputInfo). In demo mode: 0 (always "active"). */
export async function systemIdleSeconds(): Promise<number> {
  if (!inTauri) return 0;
  return invoke<number>('system_idle_seconds');
}
/** Development only: value of `ORCHESTRA_DEV_AUTOCOMPACT` (null = no variable). */
export async function devAutocompactOverride(): Promise<string | null> {
  if (!inTauri) return null;
  return invoke<string | null>('dev_autocompact_override');
}
/** Development only: a line in `autocompact-dev.log` (the backend does nothing without the variable). */
export function devAutocompactLog(line: string): void {
  if (inTauri) void invoke('dev_autocompact_log', { line }).catch(() => {});
}

export interface ClaudeProfile {
  dir: string; isDefault: boolean; loggedIn: boolean;
  email?: string; plan?: string; org?: string; accountUuid?: string;
}
export async function claudeProfiles(): Promise<ClaudeProfile[]> {
  if (!inTauri) return demoAccounts().filter((a) => a.provider === 'claude').map((a) => ({ dir: a.dir, isDefault: a.isDefault, loggedIn: true, email: a.email, plan: a.plan }));
  return invoke('claude_profiles');
}
/** Demo mode only (browser): made-up Codex, opencode and Antigravity accounts to show the sidebar grouped by provider. Empty in the real app. */
export function demoProviderAccounts(): { name: string; dir: string; provider: string; color: string }[] {
  if (inTauri) return [];
  return demoAccounts().flatMap((a) => (a.provider !== 'claude' && a.name && a.color ? [{ name: a.name, dir: a.dir, provider: a.provider, color: a.color }] : []));
}
/** Usage limits (5 h / 7 d) that the statusline wrapper saved for an account. */
export interface QuotaEntry {
  accountId: string; fiveHour?: { used: number; resetsAt: number }; sevenDay?: { used: number; resetsAt: number }; at?: number;
  /** Extra limits (e.g. a model's weekly one); only written by the optional Anthropic query. */
  limits?: { kind: string; percent: number; resetsAt: number; scope?: string; active: boolean }[];
}

/** Prepares the statusline wrapper and returns the `--settings` path for `claude` (null if it couldn't).
 *  `skipBypassPrompt`: "Skip permissions (bypass)" on → the settings carry `skipDangerousModePermissionPrompt`. */
export async function quotaPrepare(skipBypassPrompt = false): Promise<string | null> {
  if (!inTauri) return 'C:\\Users\\demo\\AppData\\Roaming\\dev.orchestra.app\\bin\\orchestra-settings.json';
  try { return (await invoke<{ settingsPath: string }>('quota_prepare', { skipBypassPrompt })).settingsPath; } catch { return null; }
}

/** Prepares the settings file that carries the Super Intelligence hooks and returns its `--settings` path (null if it
 *  couldn't). `statusline`: also keep the usage-limits statusline wrapper (the usual file's content). */
export async function siPrepare(statusline: boolean, skipBypassPrompt = false): Promise<string | null> {
  if (!inTauri) return 'C:\Users\demo\AppData\Roaming\dev.orchestra.app\bin\orchestra-settings-si.json';
  try { return (await invoke<{ settingsPath: string }>('si_prepare', { statusline, skipBypassPrompt })).settingsPath; } catch { return null; }
}
/** Removes the settings files with the hooks (the mode is no longer armed). */
export async function siRemove(): Promise<void> {
  if (inTauri) await invoke('si_remove').catch(() => undefined);
}
/** Saves the levels per pane and the trigger rules where the hooks read them. */
export async function siSync(config: unknown): Promise<void> {
  if (inTauri) await invoke('si_sync', { config });
}
/** Fraction (0-1) of Google quota left for Second Opinion, or null if unknown. `?siquota=0.08` in demo mode. */
export async function siQuota(): Promise<number | null> {
  if (inTauri) return (await invoke<number | null>('si_quota').catch(() => null)) ?? null;
  const q = Number(demoParam('siquota'));
  return demoParam('siquota') !== null && Number.isFinite(q) ? q : null;
}

/** Marks folder `cwd` (empty = Orchestra's) as trusted in the account's .claude.json (`configDir` = CLAUDE_CONFIG_DIR;
 *  without it, ~\.claude.json). Resolves 'already' | 'written'; throws if it couldn't (file missing, broken or locked). */
export async function claudeTrustFolder(configDir: string | undefined, cwd: string | undefined): Promise<string> {
  if (!inTauri) return 'already';
  return invoke<string>('claude_trust_folder', { configDir: configDir ?? null, cwd: cwd ?? null });
}

/** Last known quota of each account. In demo mode it is made up for the given accounts (by folder). */
export async function quotaRead(accts: { id: string; dir: string }[] = []): Promise<QuotaEntry[]> {
  if (inTauri) return invoke<QuotaEntry[]>('quota_read');
  const now = Math.floor(Date.now() / 1000);
  const out: QuotaEntry[] = [];
  for (const a of accts) {
    const d = a.dir.replace(/\\/g, '/');
    if (/\/\.claude$/.test(d)) {
      out.push({ accountId: a.id, at: now, fiveHour: { used: 62, resetsAt: now + 2 * 3600 + 10 * 60 }, sevenDay: { used: 31, resetsAt: now + 4 * 86400 + 3 * 3600 },
        limits: [{ kind: 'weekly_scoped', percent: 48, resetsAt: now + 4 * 86400 + 3 * 3600, scope: 'Fable', active: true }] });
    } else if (/\/\.claude-b$/.test(d)) {
      out.push({ accountId: a.id, at: now, fiveHour: { used: 96, resetsAt: now + 38 * 60 }, sevenDay: { used: 78, resetsAt: now + 2 * 86400 + 5 * 3600 } });
    }
  }
  return out;
}

/**
 * Optional usage query to Anthropic (see docs/SECURITY.md). The backend reads the token from each account's folder;
 * only the id and folder travel from here, and states and percentages come back (never the token). The caller must have
 * been asked by the user (`usageQuery` setting, the "Test now" button or the refresh one).
 * `force` = manual (the backend lowers its 60 s floor to 10 s); `renew` = if the token expired, ask Claude Code to renew it.
 */
/** Tells the backend the usage switch changed (or polling was armed again). Off stops the batch in flight there; on
 *  returns the generation `usageFetch` must carry (a batch of an older one does nothing). */
export async function usageConsent(on: boolean): Promise<number> {
  if (inTauri) return invoke<number>('usage_consent', { on });
  return 1;
}

export async function usageFetch(accts: { id: string; dir: string }[], intervalMin: number, opts: { force?: boolean; renew?: boolean; generation: number }): Promise<UsageResult[]> {
  if (inTauri) return invoke<UsageResult[]>('usage_fetch', { accounts: accts, intervalMin, force: !!opts.force, renew: !!opts.renew, generation: opts.generation });
  const now = Math.floor(Date.now() / 1000);
  return accts.map((a) => ({ accountId: a.id, status: 'ok' as const, fetchedAt: now, fiveHour: { used: 42, resetsAt: now + 3 * 3600 }, sevenDay: { used: 18, resetsAt: now + 3 * 86400 } }));
}

/**
 * Latency of SSH panes: TCP connect time (opened and closed, nothing is sent). Only called with the addresses
 * of the user's own SSH panes. `error` is generic: 'timeout' | 'unreachable' | 'invalid'.
 */
export interface PingResult { id: string; ms: number | null; error: 'timeout' | 'unreachable' | 'invalid' | null }
/** How many calls have been made (only the demo uses it, to check the polling cadence). */
export const demoPingCalls = { n: 0 };
export async function netPing(targets: { id: string; host: string; port: number }[], timeoutSec: number): Promise<PingResult[]> {
  if (inTauri) return invoke<PingResult[]>('net_ping', { targets, timeoutMs: Math.round(timeoutSec * 1000) });
  // Demo: 20–60 ms with a bit of noise. `?lat=250` sets the center (to see the colors); `?latfail=1` makes it always fail.
  demoPingCalls.n++;
  const q = new URLSearchParams(location.search);
  const centre = Number(q.get('lat')) || 40;
  const fail = q.get('latfail') === '1';
  return targets.map((t, i) => fail
    ? { id: t.id, ms: null, error: 'timeout' as const }
    : { id: t.id, ms: Math.max(1, centre + (((demoPingCalls.n * 7 + i * 13) % 41) - 20) * (centre > 100 ? 0.2 : 0.5)), error: null });
}

/**
 * Country + network of SSH targets (`host` or `user@host`, as given to ssh), for the sidebar flags (geoip.rs): `ssh -G`
 * says where ssh would connect, the system resolver gives the address and the DB-IP Lite databases built into the app
 * place it. Nothing is connected to and no address goes to a geolocation service. `error` is generic:
 * 'invalid' | 'jump' | 'skipped' | 'unresolved' | 'timeout'. At most 64 targets per call.
 */
export async function geoLookup(names: string[]): Promise<GeoResult[]> {
  if (inTauri) return invoke<GeoResult[]>('geo_lookup', { names });
  // Demo: a few fixed answers (no DNS in the browser); IP literals are echoed with no country.
  const demo: Record<string, Partial<GeoResult>> = {
    '10.0.0.5': { ip: '10.0.0.5' },
    'github.com': { ip: '140.82.121.4', country: 'US', asn: 36459, org: 'GitHub, Inc.' },
    '1.1.1.1': { ip: '1.1.1.1', country: 'AU', asn: 13335, org: 'Cloudflare, Inc.' },
  };
  return names.map((name) => {
    const d = demo[name] ?? (/^[\d.]+$|:/.test(name) ? { ip: name } : { error: 'unresolved' });
    return { name, ip: null, country: null, asn: null, org: null, error: null, ...d };
  });
}
/** Changes whenever ~/.ssh/config or a file it includes does (geoip.rs): the flags are then looked up again. */
export async function geoConfigStamp(): Promise<string> {
  return inTauri ? invoke<string>('geo_config_stamp') : '';
}
/** Which databases this build carries (Settings hint). The browser demo has none. */
export interface GeoStatus { country: boolean; asn: boolean; built: string | null }
export async function geoStatus(): Promise<GeoStatus> {
  return inTauri ? invoke<GeoStatus>('geo_status') : { country: false, asn: false, built: null };
}

if (!inTauri && typeof window !== 'undefined') {
  // Demo only: simulates every connection dropping (code 255), to see automatic reconnection without a network.
  (window as unknown as Record<string, unknown>).__orchestraDemoDrop = (code = 255) => { for (const id of [...demo.keys()]) for (const cb of demoExit) cb(id, code); };
  (window as unknown as Record<string, unknown>).__orchestraDemoPingCalls = () => demoPingCalls.n;
}

/** Browser demo only: records what would have flashed or sounded (`window.__orchestraDemoLog`), to check it without Tauri. */
export function demoLog(kind: string, data?: unknown): void {
  if (inTauri) return;
  const g = globalThis as Record<string, unknown>;
  const log = (g.__orchestraDemoLog ??= []) as unknown[];
  log.push({ kind, data, at: Date.now() });
}

/** Flashes the taskbar button until the window comes to the front (`on`), or stops the flash. Never throws; the demo logs it. */
export async function requestAttention(on = true): Promise<void> {
  if (!inTauri) { demoLog(on ? 'flash' : 'flashStop'); return; }
  try {
    const { getCurrentWindow, UserAttentionType } = await import('@tauri-apps/api/window');
    // Critical on Windows: flashes until the window comes to the front (Informational flashes a few times and stops).
    await getCurrentWindow().requestUserAttention(on ? UserAttentionType.Critical : null);
  } catch { /* no permission or no window: nothing happens */ }
}

/** System notification (Windows: action center notification, notification plugin). `pane`: the pane it is about; a click
 *  on the toast brings the window up and focuses that pane (`onNotificationTap`). Never throws. */
export async function notify(title: string, body: string, pane?: string): Promise<void> {
  const options = pane ? { title, body, extra: { pane } } : { title, body };
  if (!inTauri) { (globalThis as Record<string, unknown>).__orchestraLastNotify = options; return; }
  try { await invoke('plugin:notification|notify', { options }); } catch { /* no plugin or no permission */ }
}

/** A click on one of Orchestra's notifications (Rust `notify_tap.rs` already brought the window up): the pane it was about. */
export async function onNotificationTap(cb: (pane: string) => void): Promise<UnlistenFn> {
  if (!inTauri) {
    // Demo only: simulates a click on the last notification.
    (globalThis as Record<string, unknown>).__orchestraDemoTap = () => {
      const n = (globalThis as Record<string, unknown>).__orchestraLastNotify as { extra?: { pane?: string } } | undefined;
      if (n?.extra?.pane) cb(n.extra.pane);
    };
    return () => {};
  }
  return listen<string>('orchestra-notification-tap', (e) => { if (typeof e.payload === 'string') cb(e.payload); });
}

export async function prepareClaudeDir(dir: string): Promise<void> {
  if (inTauri) await invoke('prepare_claude_dir', { dir });
}

/** What is known about the Codex, opencode and Antigravity installs (only whether folders and the program exist; nothing inside is read). */
export interface ProviderDetect {
  codexInstalled: boolean; codexDir?: string;
  opencodeInstalled: boolean; opencodeDir?: string;
  /** `antigravityExe`: absolute path of agy.exe (PATH or %LOCALAPPDATA%\agy\bin); `antigravityDir`: ~/.gemini if it has antigravity-cli. */
  antigravityInstalled: boolean; antigravityExe?: string; antigravityDir?: string;
  /** Each ~/.antigravity-<name> with `.gemini\antigravity-cli` inside (accounts agy signed in to), sorted. */
  antigravityDirs?: string[];
  // kinds: the same facts for EVERY agent kind of the descriptors (agentkinds.json), by kind id. The fields above are
  // the ones of the four agents Orchestra has always had; a new kind only appears here.
  kinds?: Record<string, KindDetect>;
}
export async function providerDetect(): Promise<ProviderDetect> {
  if (!inTauri) {
    const d: ProviderDetect = { codexInstalled: !demoQuery()?.has('mcpnone'), codexDir: DEMO_CODEX_DEFAULT, opencodeInstalled: true, opencodeDir: 'C:/Users/demo/.local/share/opencode', antigravityInstalled: true, antigravityDir: 'C:/Users/demo/.gemini' };
    // kinds: the same made-up facts by kind id, as the real backend returns them.
    const one = (installed: boolean, dir?: string): KindDetect => ({ installed, exe: null, dir: dir ?? null, dirs: [] });
    d.kinds = { claude: one(true), codex: one(d.codexInstalled, d.codexDir), opencode: one(true, d.opencodeDir), antigravity: one(true, d.antigravityDir) };
    return d;
  }
  return invoke<ProviderDetect>('provider_detect');
}
/** Creates the folder of a Codex, opencode or Antigravity account (only inside your user folder and with the expected prefix).
 *  Codex: if the folder is new, writes the line cli_auth_credentials_store = "file" into ITS config.toml. */
export interface ProviderPrepared { created: boolean; wroteConfig: boolean }
export async function providerPrepare(provider: string, dir: string): Promise<ProviderPrepared> {
  if (!inTauri) return { created: true, wroteConfig: provider === 'codex' };
  return invoke<ProviderPrepared>('provider_prepare', { provider, dir });
}
/** Session state of an account, without reading secrets: "codex login status" / "opencode auth list" / "agy usage --json" with
 *  that account's environment. The backend returns only the verdict (never the command output) and, for Antigravity, the quota bars. */
export type ProviderLoginStatus = 'signedIn' | 'notSignedIn' | 'unknown';
export interface ProviderStatus {
  status: ProviderLoginStatus; /** chatgpt | apikey | other (Codex) */ method?: string; /** number of integrations (opencode) */ count?: number;
  /** Antigravity: group, window, remaining fraction and reset (epoch seconds; 0 = no window). */
  buckets?: { group: string; window: '5h' | 'weekly'; remaining: number; resetsAt: number }[];
}
export async function providerStatus(provider: string, dir: string, isDefault: boolean): Promise<ProviderStatus> {
  if (!inTauri && provider === 'antigravity') {
    const now = Math.floor(Date.now() / 1000);
    return { status: 'signedIn', buckets: [
      { group: 'Gemini Models', window: '5h', remaining: 0.35, resetsAt: now + 2 * 3600 + 900 },
      { group: 'Gemini Models', window: 'weekly', remaining: 0.75, resetsAt: now + 5 * 86400 },
      { group: 'Claude and GPT models', window: '5h', remaining: 1, resetsAt: 0 },
      { group: 'Claude and GPT models', window: 'weekly', remaining: 0.9, resetsAt: now + 6 * 86400 },
    ] };
  }
  if (!inTauri) return { status: provider === 'codex' ? 'signedIn' : 'notSignedIn', method: provider === 'codex' ? 'chatgpt' : undefined, count: provider === 'opencode' ? 0 : undefined };
  return invoke<ProviderStatus>('provider_status', { provider, dir, isDefault });
}

// ---------- per-account MCP manager (mcp_manager.rs: read; mcp_manager/write.rs: write) ----------
/** An MCP configured in an account. env/header values never reach here: only their names (drawn as `•••`). */
export interface McpDef {
  name: string;
  transport: 'stdio' | 'http' | 'sse';
  command: string | null;
  /** Arguments that look like keys, already replaced with `•••`. */
  args: string[];
  /** URL with the query values and the password replaced with `•••`. */
  url: string | null;
  cwd: string | null;
  envKeys: string[];
  headerKeys: string[];
  /** Variables the tool takes from its environment (Codex `env_vars`, `bearer_token_env_var`). */
  envPassthrough: string[];
  /** `null`: the tool says nothing (in `.mcp.json`: Claude hasn't asked yet whether to approve it). */
  enabled: boolean | null;
  /** `plugin` and `claudeai` = managed outside the account config (shown only). */
  scope: 'user' | 'local' | 'project' | 'global' | 'plugin' | 'claudeai';
  projectPath: string | null;
  rawKind: string;
  /** Codex: `auth_status` from `codex mcp list`. */
  authStatus: string | null;
  /** Projects where Claude has it turned off (`disabledMcpServers`) even though it is defined above. */
  disabledIn: string[];
  /** `plugin:<id>` | `claude.ai` | null. */
  managedBy: string | null;
  /** Same fingerprint = same definition (valid while Orchestra stays open). */
  fingerprint: string;
}
export interface McpAccount {
  /** `claude:<dir>` | `codex:<dir>` | `opencode:global` */
  id: string;
  /** Id of the agent kind (agentkinds.json) whose MCP configuration this is: the kinds with an `mcp.reader`. */
  provider: string;
  dir: string;
  isDefault: boolean;
  label: string | null;
  source: string;
  servers: McpDef[];
  /** This account's failure; the others are listed anyway. */
  error: string | null;
}
export type McpProbeResult =
  /** `toolsBytes`: compact JSON of the `tools/list` definitions; `tokensEst` ≈ toolsBytes / 4 (what they cost in every session). */
  | { status: 'ok'; tools: number; serverName: string | null; version: string | null; toolsBytes: number; tokensEst: number }
  | { status: 'needsAuth' }
  | { status: 'failed'; msg: string }
  | { status: 'timeout' };
/** `projects`: folders of the open panes (to read their `.mcp.json`). */
export async function mcpmList(projects: string[] = []): Promise<McpAccount[]> {
  if (!inTauri) return demoMcpAccounts();
  return invoke<McpAccount[]>('mcpm_list', { projects });
}
/** Cheap signature (mtime + size) of the files `mcpmList` reads: if it changes, it's time to list again. */
export async function mcpmStamp(projects: string[] = []): Promise<string> {
  if (!inTauri) return 'demo';
  return invoke<string>('mcpm_stamp', { projects });
}
export async function mcpmProbe(accountId: string, scope: McpDef['scope'], name: string, projectPath?: string | null): Promise<McpProbeResult> {
  if (!inTauri) return demoMcpProbe(accountId, name);
  return invoke<McpProbeResult>('mcpm_probe', { accountId, scope, name, projectPath: projectPath ?? null });
}

// --- F2: writing (mcp_manager/write.rs). Nothing runs without `mcpmApply`, which the UI only calls after the preview. ---
export interface McpKvInput { key: string; value: string }
/** Form definition. Values go to Rust once (to write them); they never come back. */
export interface McpDefInput {
  name: string;
  transport: 'stdio' | 'http' | 'sse';
  command: string | null;
  args: string[];
  url: string | null;
  env: McpKvInput[];
  headers: McpKvInput[];
  bearerEnvVar: string | null;
  /** Claude: `user` (whole account), `local` (only you, in `projectPath`) or `project` (`.mcp.json` of `projectPath`).
   *  Codex and opencode only have a global scope: with another one, the preview says so and that step isn't applied. */
  scope?: 'user' | 'local' | 'project';
  projectPath?: string | null;
}
export interface McpSourceRef { accountId: string; scope: McpDef['scope']; name: string; projectPath: string | null }
export type McpChange =
  | { kind: 'add'; def: McpDefInput; targets: string[]; replace: boolean }
  /** "Apply to…" (replace false) and "Match this one" (true): Rust reads the definition (with its values) from the source account. */
  | { kind: 'copy'; from: McpSourceRef; targets: string[]; replace: boolean; includeLocal?: boolean }
  /** `includeLocal`: for Claude, also the local-scope copies of each project (`claude mcp remove --scope local` in that folder). */
  | { kind: 'remove'; name: string; targets: string[]; includeLocal?: boolean }
  /** Approve an MCP from `.mcp.json` (Claude): `enabledMcpjsonServers` of `<project>\.claude\settings.local.json`. */
  | { kind: 'approve'; accountId: string; name: string; projectPath: string }
  /** Turn on / off: Claude `projects[folder].disabledMcpServers` of `.claude.json`; opencode `enabled`. */
  | { kind: 'setEnabled'; accountId: string; name: string; scope: McpDef['scope']; projectPath: string | null; on: boolean };
export interface McpPlanStep {
  accountId: string;
  provider: McpAccount['provider'];
  action: 'add' | 'replace' | 'remove' | 'skip' | 'state';
  /** File the tool is going to modify (backed up first). */
  file: string;
  /** Exact command per account (secrets as •••) or file change (opencode). */
  lines: string[];
  /** Can't be done in this account (and why); nothing from this step is applied. */
  blocked: string | null;
  note: string | null;
}
export interface McpStepResult { accountId: string; status: 'ok' | 'failed' | 'skipped'; msg: string; verified: boolean | null }
export interface McpApplyResult { steps: McpStepResult[]; undoId: number | null }
export interface McpUndoInfo { id: number; summary: string; files: string[] }

export async function mcpmPlan(change: McpChange): Promise<McpPlanStep[]> {
  if (!inTauri) return demoMcpPlan(change);
  return invoke<McpPlanStep[]>('mcpm_plan', { change });
}
export async function mcpmApply(change: McpChange): Promise<McpApplyResult> {
  if (!inTauri) return demoMcpApply(change);
  return invoke<McpApplyResult>('mcpm_apply', { change });
}
export async function mcpmUndoInfo(): Promise<McpUndoInfo | null> {
  if (!inTauri) return demoUndo;
  return invoke<McpUndoInfo | null>('mcpm_undo_info');
}
export async function mcpmUndo(): Promise<McpUndoInfo> {
  if (!inTauri) {
    const u = demoUndo;
    if (!u) throw new Error('Nothing to undo');
    demoUndo = null;
    // Like Rust's backup: goes back to the state before the change.
    if (demoUndoSnap) {
      demoEdits.clear();
      for (const [k, m] of demoUndoSnap.edits) demoEdits.set(k, new Map(m));
      demoLocalGone.clear();
      for (const k of demoUndoSnap.gone) demoLocalGone.add(k);
      demoState.clear();
      for (const [k, v] of demoUndoSnap.state) demoState.set(k, v);
      demoUndoSnap = null;
    }
    return u;
  }
  return invoke<McpUndoInfo>('mcpm_undo');
}

// Write demo: mimics what Rust returns (same command shapes), without touching anything.
let demoUndo: McpUndoInfo | null = null;
/** Changes applied in demo mode (so the next listing reflects them): account → name → added (def) or removed (null). */
const demoEdits = new Map<string, Map<string, McpDef | null>>();
/** Local-scope copies removed in the demo (`includeLocal`): `account|name|folder`. */
const demoLocalGone = new Set<string>();
let demoUndoSnap: { edits: [string, Map<string, McpDef | null>][]; gone: string[]; state: [string, boolean][] } | null = null;
const demoLocalKey = (accountId: string, name: string, path: string | null) => `${accountId}|${name}|${(path ?? '').replace(/\\/g, '/')}`;
const demoWin = (p: string) => p.replace(/\//g, '\\');
/** "Open file": that account's config file in Explorer. */
export async function mcpmReveal(accountId: string): Promise<void> {
  if (inTauri) await invoke('mcpm_reveal', { accountId });
}
function demoQuote(a: string): string {
  return /^[A-Za-z0-9_./:=\\@,+%•-]+$/.test(a) ? a : `'${a.replace(/'/g, "'\\''")}'`;
}
const changeName = (c: McpChange) => (c.kind === 'add' ? c.def.name : c.kind === 'copy' ? c.from.name : c.name);
/** On/approved state set in the demo: `account|name|scope|folder` → enabled. */
const demoState = new Map<string, boolean>();
const demoStateKey = (accountId: string, name: string, scope: string, path: string | null) => `${accountId}|${name}|${scope}|${(path ?? '').replace(/\\/g, '/')}`;
/** Approve / Turn on / Turn off demo: the same lines as Rust (key path = value). */
function demoStatePlan(change: Extract<McpChange, { kind: 'approve' | 'setEnabled' }>): McpPlanStep[] {
  const a = demoMcpAccounts().find((x) => x.id === change.accountId);
  if (!a) throw new Error('Unknown account');
  const name = change.name;
  const proj = change.projectPath;
  const projectFile = (p: string) => `${demoWin(p)}\\.claude\\settings.local.json`;
  const claudeFile = a.isDefault ? 'C:\\Users\\demo\\.claude.json' : `${demoWin(a.dir)}\\.claude.json`;
  const base: McpPlanStep = { accountId: a.id, provider: a.provider, action: 'state', file: '', lines: [], blocked: null, note: null };
  const on = change.kind === 'approve' ? true : change.on;
  if (a.provider === 'codex') return [{ ...base, file: `${demoWin(a.dir)}\\config.toml`, blocked: `Codex has no command to turn a server on or off: change \`enabled\` under [mcp_servers.${name}] in ${demoWin(a.dir)}\\config.toml` }];
  if (a.provider === 'opencode') return [{ ...base, file: `${demoWin(a.dir)}\\opencode.json`, lines: [`["mcp"]["${name}"]["enabled"] = ${on}`] }];
  if (change.kind === 'approve' || change.scope === 'project') return [{ ...base, file: projectFile(proj ?? ''), lines: on ? [`["enabledMcpjsonServers"] = ["${name}"]`] : [`["disabledMcpjsonServers"] = ["${name}"]`] }];
  return [{ ...base, file: claudeFile, lines: [`["projects"]["${(proj ?? '').replace(/\\/g, '/')}"]["disabledMcpServers"] = ${on ? '[]' : `["${name}"]`}`] }];
}
function demoMcpPlan(change: McpChange): McpPlanStep[] {
  if (change.kind === 'approve' || change.kind === 'setEnabled') return demoStatePlan(change);
  const accs = demoMcpAccounts();
  const name = changeName(change);
  // Copy / match: the source account's definition (as Rust does), not a made-up one.
  const src = change.kind === 'copy' ? accs.find((a) => a.id === change.from.accountId)?.servers.find((d) => d.name === name && d.scope === change.from.scope && (d.projectPath ?? null) === (change.from.projectPath ?? null)) : undefined;
  const def: McpDefInput = change.kind === 'add' ? change.def
    : { name, transport: src?.transport ?? 'stdio', command: src?.command ?? 'npx', args: src?.args ?? [], url: src?.url ?? null, env: (src?.envKeys ?? []).map((key) => ({ key, value: 'x' })), headers: (src?.headerKeys ?? []).map((key) => ({ key, value: 'x' })), bearerEnvVar: null };
  return change.targets.map((id): McpPlanStep => {
    const a = accs.find((x) => x.id === id)!;
    const cur = a.servers.find((d) => d.name === name && (d.scope === 'user' || d.scope === 'global'));
    const has = !!cur;
    const alsoLocal = a.provider === 'claude' && a.servers.some((d) => d.name === name && d.scope === 'local');
    const envPre = a.provider === 'claude' && !a.isDefault ? `CLAUDE_CONFIG_DIR=${demoWin(a.dir)} ` : a.provider === 'codex' ? `CODEX_HOME=${demoWin(a.dir)} ` : '';
    const file = a.provider === 'claude' ? (a.isDefault ? 'C:\\Users\\demo\\.claude.json' : `${demoWin(a.dir)}\\.claude.json`) : a.provider === 'codex' ? `${demoWin(a.dir)}\\config.toml` : `${demoWin(a.dir)}\\opencode.json`;
    const base: McpPlanStep = { accountId: id, provider: a.provider, action: 'add', file, lines: [], blocked: null, note: null };
    const locals = a.provider === 'claude' ? a.servers.filter((d) => d.name === name && d.scope === 'local' && d.projectPath) : [];
    const localLines = (ls: McpDef[]) => ls.map((d) => `cd ${demoQuote(d.projectPath ?? '')} && ${envPre}claude mcp remove ${name} --scope local`);
    if (change.kind === 'remove') {
      const inc = !!change.includeLocal && locals.length > 0;
      if (!has) return inc ? { ...base, action: 'remove', lines: localLines(locals), note: 'Only in the local scope of its projects: removes those' } : { ...base, action: 'skip', note: 'Not in this account' };
      const lines = a.provider === 'claude' ? [`${envPre}claude mcp remove ${name} --scope user`] : a.provider === 'codex' ? [`${envPre}codex mcp remove ${name}`] : [`opencode.json: remove mcp.${name}`];
      if (inc) return { ...base, action: 'remove', lines: [...lines, ...localLines(locals)], note: 'Also removes the copies in the local scope of its projects' };
      return { ...base, action: 'remove', lines, note: alsoLocal ? 'Also in the local scope of a project: that one stays' : null };
    }
    const otherLocals = change.kind === 'copy' && change.replace && change.includeLocal && src ? locals.filter((d) => d.fingerprint !== src.fingerprint) : [];
    const scope = change.kind === 'add' ? (change.def.scope ?? 'user') : 'user';
    if (scope !== 'user') {
      if (a.provider !== 'claude') return { ...base, blocked: `Only Claude Code has a ${scope} scope; ${a.provider === 'codex' ? 'Codex' : 'opencode'} only has a global one` };
      const proj = demoWin((change.kind === 'add' && change.def.projectPath) || '');
      const j = def.transport === 'stdio' ? { args: def.args, command: def.command, ...(def.env.length ? { env: Object.fromEntries(def.env.map((e) => [e.key, '•••'])) } : {}), type: 'stdio' } : { type: def.transport, url: def.url };
      // Like Rust: Claude's entry is written in place (no `add-json`, whose only input is a command-line argument).
      return scope === 'project'
        ? { ...base, file: `${proj}\\.mcp.json`, lines: [`.mcp.json: mcpServers.${name} = ${JSON.stringify(j)}`] }
        : { ...base, file, lines: [`.claude.json: projects[${JSON.stringify(proj.replace(/\\/g, '/'))}].mcpServers.${name} = ${JSON.stringify(j)}`] };
    }
    if (src && cur && cur.fingerprint === src.fingerprint && a.provider !== 'codex') {
      return otherLocals.length ? { ...base, action: 'remove', lines: localLines(otherLocals), note: 'Already there with the same definition; removes the local-scope copies that differ' } : { ...base, action: 'skip', note: 'Already there with the same definition' };
    }
    const replace = change.replace && has;
    if (has && !change.replace) return { ...base, blocked: 'An MCP with this name already exists in this account' };
    const env = Object.fromEntries(def.env.map((e) => [e.key, '•••']));
    const headers: Record<string, string> = Object.fromEntries(def.headers.map((h) => [h.key, '•••']));
    if (a.provider === 'codex' && def.headers.length) {
      return { ...base, blocked: `Codex CLI cannot set HTTP headers (${def.headers[0].key}); use a bearer-token variable or add it by hand in config.toml` };
    }
    let lines: string[];
    if (a.provider === 'claude') {
      if (def.bearerEnvVar) headers.Authorization = `Bearer \${${def.bearerEnvVar}}`;
      const j = def.transport === 'stdio'
        ? { args: def.args, command: def.command, ...(def.env.length ? { env } : {}), type: 'stdio' }
        : { ...(Object.keys(headers).length ? { headers } : {}), type: def.transport, url: def.url };
      lines = [`.claude.json: mcpServers.${name} = ${JSON.stringify(j)}`, ...localLines(otherLocals)];
    } else if (a.provider === 'codex') {
      lines = [def.transport === 'stdio'
        ? `${envPre}codex mcp add ${name} ${def.env.map((e) => `--env ${e.key}=•••`).join(' ')}${def.env.length ? ' ' : ''}-- ${[def.command ?? '', ...def.args].map(demoQuote).join(' ')}`
        : `config.toml: mcp_servers.${name} = ${JSON.stringify({ url: def.url, ...(def.bearerEnvVar ? { bearer_token_env_var: def.bearerEnvVar } : {}) })}`,
        // Like Rust: stdio only, and only when there is something to write back (an env value or an argument).
        ...(def.transport === 'stdio' && (def.env.length || def.args.length)
          ? [`config.toml: Orchestra writes the values into [mcp_servers.${name}] (the command above only carries placeholders)`] : [])];
    } else {
      if (def.bearerEnvVar) headers.Authorization = `Bearer {env:${def.bearerEnvVar}}`;
      const v = def.transport === 'stdio'
        ? { command: [def.command, ...def.args], enabled: true, ...(def.env.length ? { environment: env } : {}), type: 'local' }
        : { enabled: true, ...(Object.keys(headers).length ? { headers } : {}), type: 'remote', url: def.url };
      lines = [`opencode.json: mcp.${name} = ${JSON.stringify(v)}`];
    }
    return { ...base, action: replace ? 'replace' : 'add', lines };
  });
}
async function demoMcpApply(change: McpChange): Promise<McpApplyResult> {
  await new Promise((r) => setTimeout(r, 1200));
  const name = changeName(change);
  const plan = demoMcpPlan(change);
  const snap = { edits: [...demoEdits].map(([k, m]) => [k, new Map(m)] as [string, Map<string, McpDef | null>]), gone: [...demoLocalGone], state: [...demoState] };
  if (change.kind === 'approve' || change.kind === 'setEnabled') {
    const ok = plan.filter((s) => !s.blocked);
    const scope = change.kind === 'approve' ? 'project' : change.scope;
    const on = change.kind === 'approve' ? true : change.on;
    if (ok.length) demoState.set(demoStateKey(change.accountId, change.name, scope, change.projectPath), on);
    const files = ok.map((s) => s.file);
    if (files.length) { demoUndo = { id: Date.now(), summary: `${change.kind === 'approve' ? 'approve' : on ? 'turn on' : 'turn off'} ${change.name}`, files }; demoUndoSnap = snap; }
    return { steps: plan.map((s) => (s.blocked ? { accountId: s.accountId, status: 'skipped', msg: s.blocked, verified: null } : { accountId: s.accountId, status: 'ok', msg: 'written', verified: true })), undoId: files.length ? demoUndo!.id : null };
  }
  const steps = plan.map((s): McpStepResult => {
    if (s.blocked) return { accountId: s.accountId, status: 'skipped', msg: s.blocked, verified: null };
    if (s.action === 'skip') return { accountId: s.accountId, status: 'skipped', msg: s.note ?? '', verified: null };
    // Screenshots: a write failure in Codex to show the partial result.
    if (s.provider === 'codex' && name === 'brave-search') return { accountId: s.accountId, status: 'failed', msg: 'Error: failed to write C:\\Users\\demo\\.codex-work\\config.toml: Access is denied. (os error 5)', verified: null }; // i18n-ignore: demo data
    const msg = s.provider === 'claude' ? (s.action === 'remove' ? `Removed MCP server ${name} from user config` : `Added stdio MCP server ${name} to user config`)
      : s.provider === 'codex' ? (s.action === 'remove' ? `Removed global MCP server '${name}'.` : `Added global MCP server '${name}'.`) : 'written';
    for (const l of s.lines) {
      const lm = l.match(/^cd (.+?) && .*--scope local$/);
      if (lm) demoLocalGone.add(demoLocalKey(s.accountId, name, lm[1].replace(/^'|'$/g, '')));
    }
    if (s.lines.every((l) => l.endsWith('--scope local'))) return { accountId: s.accountId, status: 'ok', msg: `Removed MCP server ${name} from local config`, verified: true };
    const m = demoEdits.get(s.accountId) ?? new Map<string, McpDef | null>();
    m.set(name, s.action === 'remove' ? null : demoMcpDef(name, 'demo' + name, { scope: s.provider === 'opencode' ? 'global' : 'user' }));
    demoEdits.set(s.accountId, m);
    return { accountId: s.accountId, status: 'ok', msg, verified: true };
  });
  const files = plan.filter((s) => !s.blocked && s.action !== 'skip').map((s) => s.file);
  if (files.length) { demoUndo = { id: Date.now(), summary: `${change.kind} ${name}`, files }; demoUndoSnap = snap; }
  return { steps, undoId: files.length ? demoUndo!.id : null };
}

function demoMcpAccounts(): McpAccount[] {
  const list = demoMcpBase();
  for (const a of list) {
    for (const [name, d] of demoEdits.get(a.id) ?? []) {
      a.servers = a.servers.filter((x) => !(x.name === name && (x.scope === 'user' || x.scope === 'global')));
      if (d) a.servers.push(d);
    }
    a.servers = a.servers.filter((x) => x.scope !== 'local' || !demoLocalGone.has(demoLocalKey(a.id, x.name, x.projectPath)));
    a.servers = a.servers.map((x) => { const k = demoStateKey(a.id, x.name, x.scope, x.projectPath); return demoState.has(k) ? { ...x, enabled: demoState.get(k)! } : x; });
  }
  return list;
}
async function demoMcpProbe(accountId: string, name: string): Promise<McpProbeResult> {
  await new Promise((r) => setTimeout(r, accountId.startsWith('codex:') ? 2200 : 900));
  if (name === 'linear' && !demoQuery()?.has('mcpauth')) return { status: 'needsAuth' };
  if (name === 'playwright' && accountId.startsWith('codex:')) return { status: 'timeout' };
  if (name === 'postgres') return { status: 'failed', msg: 'the server exited before answering initialize (exit code 1). stderr: error: Failed to spawn: `mcp-server-postgres` Caused by: could not connect to server: Connection refused (os error 10061). Is the server running on host "127.0.0.1" and accepting TCP/IP connections on port 5432?' }; // i18n-ignore: demo data
  const tools: Record<string, [number, number]> = { github: [26, 47_200], filesystem: [14, 9_800], playwright: [21, 28_400], sentry: [18, 21_600], unity: [9, 6_100] };
  const [n, bytes] = tools[name] ?? [3, 1_200];
  return { status: 'ok', tools: n, serverName: name, version: '1.0.0', toolsBytes: bytes, tokensEst: Math.ceil(bytes / 4) };
}

export interface AgentTodo { content: string; status: string; activeForm?: string }
export interface AgentSub { id: string; kind: string; description: string; state: 'running' | 'done'; background: boolean }
export interface Tokens { input: number; output: number; cacheRead: number; cacheCreate: number; thinking: number; requests: number }
export interface AgentInfo {
  paneId: string; /** Id of the agent kind (agentkinds.json). */ agent: string; pid: number;
  sessionId?: string; name?: string; title?: string; cwd?: string;
  status: 'busy' | 'idle' | 'waiting' | 'running' | 'shell' | 'new';
  /** Claude itself wrote the status (local scan); otherwise it is the "idle" default. */
  statusKnown?: boolean;
  configDir?: string; current?: string; ctxTokens: number;
  lastRequestAt?: number; cacheTtl: number;
  tokens: Tokens; subTokens: Tokens;
  todos: AgentTodo[]; subagents: AgentSub[];
  /** Model of the last answer, last user prompt (trimmed), session start (epoch s) and the tool waiting for permission. */
  model?: string; lastPrompt?: string; startedAt?: number; waitingFor?: string;
  /** Display names of the models a pending Second Opinion call is asking (only while busy). */
  consulting?: string[];
  /** Super Intelligence mode line of this pane (absent = the pane is not in the mode). See simode.ts. */
  si?: SiInfo | null;
  /** Claude running on an SSH host, seen through its terminal output (remoteclaude.ts); absent for local agents. */
  remote?: { host: string; costUsd: number | null; branch: string | null };
}

// ---------- Claude on SSH hosts (remote_claude.rs) ----------

/** The host's `~/.claude/settings.json`: `state` file | none | link | other. Throws `hostkey`, `auth`, `network: …`, `timeout`… */
export interface RemoteSettingsFile { state: 'file' | 'none' | 'link' | 'other'; content: string }
export async function remoteClaudeSettingsRead(dest: import('./imagepaste.ts').UploadDest): Promise<RemoteSettingsFile> {
  if (inTauri) return invoke<RemoteSettingsFile>('remote_claude_settings_read', { dest });
  const settings = demoParam('rsl') === 'other'
    ? { model: 'opus', statusLine: { type: 'command', command: '~/.claude/my-line.sh' } }
    : { model: 'opus' };
  return { state: 'file', content: `${JSON.stringify(settings, null, 2)}${String.fromCharCode(10)}` };
}
/** Replaces it with `nextB64` only if it still is `expectedB64` (null = it must not exist): `ok` | `changed` | `link`. */
export async function remoteClaudeSettingsWrite(dest: import('./imagepaste.ts').UploadDest, expectedB64: string | null, nextB64: string): Promise<'ok' | 'changed' | 'link'> {
  if (inTauri) return invoke<'ok' | 'changed' | 'link'>('remote_claude_settings_write', { dest, expected: expectedB64, next: nextB64 });
  return 'ok';
}
/** One of Orchestra's kept-alive tmux sessions on a host (remote_claude.rs `KeptSession`). Server data: display only. */
export interface KeptSession { name: string; activity: number | null; cwd: string | null; title: string | null; account: string | null; sessionId: string | null; ready: boolean; attached: number; agent?: string | null }
export interface TmuxListing { tmux: boolean; versionOk: boolean; sessions: KeptSession[] }
/** Whether the host has tmux and the sessions on Orchestra's own tmux server there. Throws `hostkey`, `auth`, `network: …`, `timeout`… */
export async function remoteTmuxSessions(dest: import('./imagepaste.ts').UploadDest): Promise<TmuxListing> {
  if (inTauri) return invoke<TmuxListing>('remote_tmux_sessions', { dest });
  if (demoParam('tmux') === 'none') return { tmux: false, versionOk: false, sessions: [] };
  const now = Math.floor(Date.now() / 1000);
  return {
    tmux: true, versionOk: true,
    sessions: [
      { name: 'orch-demo0001', activity: now - 300, cwd: '/home/dev/api', title: '✳ Fix the login flow', account: null, sessionId: '1b4e28ba-2fa1-41d2-883f-0016d3cca427', ready: true, attached: 0 }, // i18n-ignore: demo server data
      { name: 'orch-demo0002', activity: now - 7200, cwd: '/home/dev', title: null, account: '@server', sessionId: null, ready: true, attached: 1 },
    ],
  };
}
/** The conversations of a Codex / opencode pane's folder on a host (plan F6.2, remote_agents.rs). Server data. */
export async function remoteAgentSessions(dest: import('./imagepaste.ts').UploadDest, agent: 'codex' | 'opencode', cwd: string, login = false): Promise<import('./remoteagents.ts').AgentListing> {
  if (inTauri) return invoke('remote_agent_sessions', { dest, agent, cwd, login });
  return { missingFolder: false, missingAgent: false, now: Date.now(), sessions: [] };
}
/** What "Sign out on this server" did (remote_launch.rs `Logout`). */
export type ServerLogout = 'removed' | 'removedNoLogout' | 'missing' | 'notOurs';
/** Signs an account out of its own login on a host and removes its folder there (plan F6.1). Throws `hostkey`, `auth`, … */
export async function remoteClaudeLogout(dest: import('./imagepaste.ts').UploadDest, account: string): Promise<ServerLogout> {
  if (inTauri) return invoke<ServerLogout>('remote_claude_logout', { dest, account });
  return 'removed';
}
/** A saved Claude conversation of a folder (conversations.rs). Texts come from transcripts: data, already cleaned and cut. */
export interface ConversationRow { id: string; modified: number | null; customTitle: string | null; summary: string | null; firstPrompt: string | null }
export interface ConversationListing { conversations: ConversationRow[]; missingFolder: boolean }
function demoConversations(): ConversationListing {
  const now = Date.now();
  return { missingFolder: false, conversations: [
    { id: '1b4e28ba-2fa1-41d2-883f-0016d3cca427', modified: now - 120_000, customTitle: 'Login work', summary: null, firstPrompt: 'fix the login flow' }, // i18n-ignore: demo data
    { id: '2c5f39cb-3ab2-42e3-994a-1127e4ddb538', modified: now - 3 * 3600_000, customTitle: null, summary: 'Refactor the API client', firstPrompt: 'split the client' }, // i18n-ignore: demo data
    { id: '3d6a4adc-4bc3-43f4-aa5c-2238e5ecc649', modified: now - 2 * 86400_000, customTitle: null, summary: null, firstPrompt: 'why does the build fail on Windows?' }, // i18n-ignore: demo data
  ] };
}
/** Saved conversations of a folder of this computer, in a saved account's folder `dir`. */
export async function claudeConversations(dir: string, cwd: string): Promise<ConversationListing> {
  if (inTauri) return invoke<ConversationListing>('claude_conversations', { dir, cwd });
  return demoConversations();
}
/** Saved conversations of a folder on a host. Throws `hostkey`, `auth`, `network: …`, `timeout`… */
export async function remoteConversations(dest: import('./imagepaste.ts').UploadDest, cwd: string): Promise<ConversationListing> {
  if (inTauri) return invoke<ConversationListing>('remote_conversations', { dest, cwd });
  return demoConversations();
}
/** The visible screen of a kept-alive session (`orch-xxxxxxxx`) on the host, as text: server output, data only. */
export async function remoteTmuxCapture(dest: import('./imagepaste.ts').UploadDest, name: string): Promise<string> {
  if (inTauri) return invoke<string>('remote_tmux_capture', { dest, name });
  return demoParam('limit') === '1' ? 'Claude usage limit reached. Your limit will reset at 3pm (Europe/Madrid).' : '';
}
/** Card data of a Claude session on the host (tail of its transcript), or null if the server has no such transcript. Unchecked: pass it through `cleanCard`. */
export async function remoteAgentCard(dest: import('./imagepaste.ts').UploadDest, sessionId: string): Promise<unknown> {
  if (inTauri) return invoke<unknown>('remote_agent_card', { dest, sessionId });
  return null;
}

/** Does the transcript `<id>.jsonl` of that session exist under `<dir>/projects`? (`dir` = folder of a saved account, `id` = UUID.) Only checks that it exists. */
export async function claudeSessionExists(dir: string, id: string): Promise<boolean> {
  if (!inTauri) return true; // demo mode: no disk to look at
  return invoke<boolean>('claude_session_exists', { dir, id });
}
/** kinds: is the conversation still on disk for the agent of that account? Asked before relaunching a pane resuming it.
 *  `source` is `launch.sessions` of the agent's descriptor (how Orchestra learns its conversation). Unknown source: no. */
export async function sessionExists(source: string, dir: string, id: string): Promise<boolean> {
  if (source === 'claude') return claudeSessionExists(dir, id);
  if (source !== 'agy-log') return false;
  if (!inTauri) return true; // demo mode: no disk to look at
  return invoke<boolean>('agy_conversation_exists', { dir, id });
}
export async function agentScan(ids: string[], dirs: string[]): Promise<AgentInfo[]> {
  if (inTauri) return invoke('agent_scan', { ids, dirs });
  // Demo mode: sample data for the first two panes. `?agents=N` = the first N; `?waiting=0,2` = which ones are waiting.
  const now = Math.floor(Date.now() / 1000);
  const nAgents = Math.max(1, Math.min(8, Number(demoParam('agents')) || 2));
  const waitIdx = new Set((demoParam('waiting') ?? '1').split(',').filter((x) => x.trim() !== '').map(Number));
  // `window.__orchestraDemoStatus = { <pane id or index>: 'busy' | 'waiting' | 'idle' }` changes statuses live (attention checks).
  const over = (globalThis as Record<string, unknown>).__orchestraDemoStatus as Record<string, string> | undefined;
  const pick = (id: string, i: number): AgentInfo['status'] | undefined => {
    const v = over?.[id] ?? over?.[String(i)];
    return v === 'busy' || v === 'waiting' || v === 'idle' ? v : undefined;
  };
  return ids.slice(0, nAgents).map((id, i): AgentInfo => ({
    paneId: id, agent: 'claude', pid: 1000 + i, status: pick(id, i) ?? (waitIdx.has(i) ? 'waiting' : 'busy'),
    title: i === 0 ? 'Map editor' : i === 1 ? 'SSH terminal manager' : `Demo agent ${i + 1}`, cwd: i === 0 ? 'C:/Users/demo/code/maps' : 'C:/Users/demo', ctxTokens: i === 0 ? 289000 : 121000,
    current: i === 0 ? 'Bash: cargo test --release' : undefined, lastRequestAt: now - (i === 0 ? 120 : 3300), cacheTtl: 3600,
    configDir: i === 0 ? 'C:/Users/demo/.claude' : 'C:/Users/demo/.claude-b',
    model: i === 0 ? 'claude-opus-5-5' : 'claude-sonnet-5-5', startedAt: now - (i === 0 ? 2 * 3600 + 840 : 3 * 3600 + 20 * 60),
    lastPrompt: i === 0 ? 'Make the parser handle multi-line strings and add tests with the real transcripts from last week'
      : 'Add an SSH host list with a ping badge next to each name',
    // `?consult=1` = the first agent is asking one Second Opinion model; `?consult=2` = several.
    consulting: i !== 0 || waitIdx.has(0) ? undefined : demoParam('consult') === '1' ? ['Gemini 4 Neon'] : demoParam('consult') === '2' ? ['Gemini 4 Neon', 'GPT-6.2 Luna'] : undefined,
    // `?si=consult|debate|max` = the first agent is in Super Intelligence mode; `?sistate=due|blocked|pending|ok`, `?sireason=diff|path|…`.
    si: i === 0 && demoParam('si') ? { level: demoParam('si')!, turn: demoParam('sistate') === 'ok' || demoParam('sistate') === 'pending' ? 1 : 0, session: 4, state: demoParam('sistate') ?? 'due', reason: demoParam('sireason') ?? 'diff', reasonDetail: '212 lines, 3 files' } : undefined,
    waitingFor: !waitIdx.has(i) ? undefined : i === 0 ? 'Edit: src/parser.ts' : i === 1 ? 'Bash: ssh-keygen -t ed25519 -f ~/.ssh/orchestra' : 'Bash: npm publish',
    tokens: i === 0 ? { input: 2400, output: 1521000, cacheRead: 230356000, cacheCreate: 4706000, thinking: 312000, requests: 927 }
      : { input: 900, output: 210000, cacheRead: 18000000, cacheCreate: 900000, thinking: 100000, requests: 140 },
    subTokens: i === 0 ? { input: 0, output: 16300000, cacheRead: 2360000000, cacheCreate: 31000000, thinking: 0, requests: 16466 }
      : { input: 0, output: 0, cacheRead: 0, cacheCreate: 0, thinking: 0, requests: 0 },
    todos: i === 0 ? [
      { content: 'Write the parser', status: 'completed' },
      { content: 'Test with real data', status: 'in_progress', activeForm: 'Testing with real data' },
      { content: 'Quota panel', status: 'pending' }] : [],
    subagents: i === 0 ? [
      { id: 'a1', kind: 'implementer', description: 'Build the login form', state: 'running', background: true },
      { id: 'a2', kind: 'reviewer', description: 'Review the API changes', state: 'running', background: true },
      { id: 'a3', kind: 'verifier', description: 'Verify the test suite', state: 'done', background: true }] : [],
  }));
}

/** An already-reduced event from a subagent's transcript (the backend never sends the raw JSON lines). */
export interface SubEvent {
  kind: 'prompt' | 'text' | 'tool' | 'result'; text: string;
  tool?: string | null; summary?: string | null; ts?: string | null; id?: string | null; error: boolean;
}
export interface SubChunk { events: SubEvent[]; nextOffset: number; done: boolean }

/** New events from a subagent's transcript (read-only). `afterOffset` null = initial load (the end). Ids only: the backend derives the path. */
export async function agentTranscript(paneId: string, subagentId: string, afterOffset: number | null): Promise<SubChunk> {
  if (inTauri) return invoke<SubChunk>('agent_transcript', { paneId, subagentId, afterOffset });
  return demoTranscript(subagentId, afterOffset);
}

// Demo mode: a fake transcript that keeps growing (each call adds an event while it "runs").
const DEMO_SUB: SubEvent[] = [ // i18n-ignore: demo data, only outside Tauri (dev browser)
  { kind: 'prompt', text: 'Build the login form: email + password, validate on blur, show inline errors. Do not touch the API client.', error: false }, // i18n-ignore: demo data
  { kind: 'text', text: 'I will start by looking at how existing forms are structured.', error: false }, // i18n-ignore: demo data
  { kind: 'tool', text: '', tool: 'Glob', summary: 'src/**/*Form*.svelte', id: 'd1', error: false }, // i18n-ignore: demo data
  { kind: 'result', id: 'd1', text: 'src/components/HostDialog.svelte\nsrc/components/AccountDialog.svelte', error: false }, // i18n-ignore: demo data
  { kind: 'tool', text: '', tool: 'Read', summary: 'src/components/HostDialog.svelte', id: 'd2', error: false }, // i18n-ignore: demo data
  { kind: 'result', id: 'd2', text: '<script lang="ts">\n  import { app } from "../lib/store.svelte.ts";\n' + '  // <b>not html</b> **not markdown**\n'.repeat(30), error: false }, // i18n-ignore: demo data
  { kind: 'text', text: 'The dialogs share one pattern: a form, a `valid` derived and an `Esc` handler. I will mirror it.', error: false }, // i18n-ignore: demo data
  { kind: 'tool', text: '', tool: 'Bash', summary: 'npm run check', id: 'd3', error: false }, // i18n-ignore: demo data
  { kind: 'result', id: 'd3', text: 'svelte-check found 1 error\nsrc/components/Login.svelte:12 Type string is not assignable to number', error: true }, // i18n-ignore: demo data
  { kind: 'text', text: 'One type error; fixing it now.', error: false }, // i18n-ignore: demo data
  { kind: 'tool', text: '', tool: 'Edit', summary: 'src/components/Login.svelte', id: 'd4', error: false }, // i18n-ignore: demo data
  { kind: 'result', id: 'd4', text: 'File edited.', error: false }, // i18n-ignore: demo data
  { kind: 'tool', text: '', tool: 'Bash', summary: 'npm test -- login', id: 'd5', error: false }, // i18n-ignore: demo data
  { kind: 'result', id: 'd5', text: '3 passed', error: false }, // i18n-ignore: demo data
  { kind: 'text', text: 'Done: the login form validates on blur and shows inline errors.', error: false }, // i18n-ignore: demo data
];
const demoSeen: Record<string, number> = {};
function demoTranscript(sub: string, after: number | null): SubChunk {
  const running = sub !== 'a3';
  const total = running ? Math.min(DEMO_SUB.length, (demoSeen[sub] = (demoSeen[sub] ?? 5) + (after == null ? 0 : 1))) : DEMO_SUB.length;
  const from = after == null ? 0 : Math.min(after, total);
  return { events: DEMO_SUB.slice(from, total), nextOffset: total, done: !running || total >= DEMO_SUB.length };
}

// ---------- Second Opinion consults, live (read-only) ----------

/** One event of a live consult file (already reduced by the backend: known keys only, strings clipped). */
export interface LiveEvent {
  kind: 'start' | 'step' | 'rotate' | 'answer' | 'error' | 'end'; t: number;
  text?: string; step?: string; part?: number; final?: boolean;
  model?: string; label?: string; modelId?: string; provider?: string; effort?: string; chars?: number;
  folder?: string; folderNote?: string; images?: number; imagesNote?: string; question?: string;
  /** start of a follow-up: the thread it continues and this model's turn in it (2 = first follow-up). */
  thread?: string; turn?: number;
  account?: string; reason?: string; ms?: number; ok?: boolean; tokens?: number; inputTokens?: number; outputTokens?: number; cachedTokens?: number; note?: string;
}
export interface LiveChunk { events: LiveEvent[]; nextOffset: number; done: boolean }
export interface LiveFile { key: string; file: string; callMs: number; model: string; done: boolean }

/** Live consult files of a calling session (`keys` = its session id and/or `pid-<claude pid>`), newest call first. */
export async function soLiveList(keys: string[]): Promise<LiveFile[]> {
  if (inTauri) return invoke<LiveFile[]>('so_live_list', { keys });
  return demoLiveList(keys);
}
/** Events of one live consult file after `afterOffset` (0 = from the start). */
export async function soLiveRead(key: string, file: string, afterOffset: number): Promise<LiveChunk> {
  if (inTauri) return invoke<LiveChunk>('so_live_read', { key, file, afterOffset });
  return demoLiveRead(file, afterOffset);
}

/** Demo mode `?consult=1|2&consultOpen=1`: open the live viewer on load (a headless screenshot cannot click). */
export const demoOpenConsult = (): boolean => !inTauri && demoParam('consultOpen') === '1';

// Demo mode (`?consult=1|2`): the first demo agent (pid 1000) is consulting; each read adds an event while it "runs".
const DEMO_CALL = 1765100000000;
const demoLiveModels = (): string[] => (demoParam('consult') === '2' ? ['luna', 'neon'] : demoParam('consult') === '1' ? ['neon'] : []);
function demoLiveList(keys: string[]): LiveFile[] {
  if (!keys.includes('pid-1000')) return [];
  return demoLiveModels().map((m) => ({ key: 'pid-1000', file: `${DEMO_CALL}-${m}.jsonl`, callMs: DEMO_CALL, model: m, done: false }));
}
const demoT0 = Date.now() - 40_000;
function demoLiveEvents(model: string): LiveEvent[] {
  const t0 = demoT0;
  const luna = model === 'luna';
  const q = 'Is it safe to read the live files by byte offset while the server is still appending to them, or can a reader see half a line?'; // i18n-ignore: demo data
  const ev: LiveEvent[] = [ // i18n-ignore: demo data, only outside Tauri (dev browser)
    { kind: 'start', t: t0, model, label: luna ? 'GPT-6.2 Luna' : 'Gemini 4 Neon', modelId: luna ? 'gpt-6.2-luna' : 'gemini-4-neon-xhigh', provider: luna ? 'codex' : 'agy', chars: 48210, folder: 'C:/Users/demo/code/orchestra', images: luna ? 0 : 1, question: q },
    { kind: 'step', t: t0 + 400, step: 'account', account: 'default' },
  ];
  if (luna) {
    ev.push({ kind: 'rotate', t: t0 + 900, account: 'default', reason: '5-hour quota at 0% until 18:00' }); // i18n-ignore: demo data
    ev.push({ kind: 'step', t: t0 + 1000, step: 'account', account: 'work' });
  }
  ev.push(
    { kind: 'step', t: t0 + 5200, step: 'thinking', tokens: 412 },
    { kind: 'step', t: t0 + 6000, step: 'tool', text: 'read src-tauri/src/so_live.rs' }, // i18n-ignore: demo data
    { kind: 'step', t: t0 + 7400, step: 'tool', text: "grep 'appendFileSync' (*.mjs)" }, // i18n-ignore: demo data
    { kind: 'step', t: t0 + 8100, step: 'tool', text: 'read addons/second-opinion/live.mjs' }, // i18n-ignore: demo data
    { kind: 'answer', t: t0 + 12000, part: 7, text: 'Yes, as long as the reader stops at the last newline. ' }, // i18n-ignore: demo data
    { kind: 'answer', t: t0 + 12500, part: 7, text: '`read_live` already does that: a half-written line is left for the next poll, ' }, // i18n-ignore: demo data
    { kind: 'answer', t: t0 + 13000, part: 7, text: 'and every event is one appendFileSync call, so lines do not interleave.\n\nOne gap: a file without `end` after a crash. The 15-minute stale rule covers it.' }, // i18n-ignore: demo data
  );
  return ev;
}
const demoLiveSeen: Record<string, number> = {};
function demoLiveRead(file: string, after: number): LiveChunk {
  const model = file.replace(/^\d+-|\.jsonl$/g, '');
  const all = demoLiveEvents(model);
  const total = Math.min(all.length, (demoLiveSeen[file] = (demoLiveSeen[file] ?? (model === 'luna' ? 3 : 5)) + (after === 0 ? 0 : 1)));
  return { events: all.slice(Math.min(after, total), total), nextOffset: total, done: false };
}

// ---------- MCP (local server for agents) ----------

export interface McpInfo {
  enabled: boolean; running: boolean; port: number | null; url: string | null;
  error: string | null; configPath: string;
  /** Non-fatal warning (e.g. access to the token files couldn't be restricted). */
  warning?: string | null;
}
export interface McpAuditEntry {
  ts: string; tool: string; target: string | null; host: string | null;
  outcome: 'allowed' | 'denied'; bytes: number; reason: string | null;
  /** run_command only. */
  mode?: string; decision?: 'auto' | 'approved' | 'denied' | 'expired'; command?: string;
  exit_code?: number; duration_ms?: number; output_head?: string;
}
/** An agent asks to run `command` on a host with `ask` access: the UI must answer with `mcpApprovalAnswer`. */
export interface McpApprovalReq {
  id: string; host: string; address: string; command: string; timeoutSecs: number; expiresInSecs: number;
  /** Transfers and jobs (upload_file, download_file, job_start, job_stop); absent for run_command. */
  op?: McpApprovalOp;
}
export interface McpApprovalOp {
  kind: 'upload' | 'download' | 'job_start' | 'job_stop'; local?: string; remote?: string; size?: number; overwrite?: boolean;
}
const mcpOff = (enabled: boolean): McpInfo => ({ enabled, running: false, port: null, url: null, error: 'Not available in the browser demo', configPath: '' }); // i18n-ignore: demo data, only outside Tauri (dev browser)

export async function mcpConfigure(enabled: boolean, exposeLocal: boolean): Promise<McpInfo> {
  return inTauri ? invoke<McpInfo>('mcp_configure', { enabled, exposeLocal }) : mcpOff(enabled);
}
export async function mcpInfo(): Promise<McpInfo> {
  return inTauri ? invoke<McpInfo>('mcp_info') : mcpOff(false);
}
export async function mcpToken(): Promise<string> {
  return inTauri ? invoke<string>('mcp_token') : '';
}
export async function mcpRegenerateToken(): Promise<McpInfo> {
  return inTauri ? invoke<McpInfo>('mcp_regenerate_token') : mcpOff(false);
}
export async function mcpSync(snapshot: unknown): Promise<void> {
  if (inTauri) await invoke('mcp_sync', { snapshot });
}
export async function mcpApprovalAnswer(id: string, approve: boolean): Promise<boolean> {
  return inTauri ? invoke<boolean>('mcp_approval_answer', { id, approve }) : false;
}
/** Approval requests (`mcp-approval`) and their expiry (`mcp-approval-end`). Without Tauri there are none. */
export async function onMcpApproval(onReq: (r: McpApprovalReq) => void, onEnd: (id: string) => void): Promise<UnlistenFn> {
  if (!inTauri) return () => {};
  const a = await listen<McpApprovalReq>('mcp-approval', (e) => onReq(e.payload));
  const b = await listen<string>('mcp-approval-end', (e) => onEnd(e.payload));
  return () => { a(); b(); };
}
// ---------- in-app login for background ssh calls (sshprompt.rs) ----------

/** Login prompts of user-started background calls (`ssh-prompt`), their end without an answer (`ssh-prompt-end`) and the end
 *  of a call whose login was typed (`ssh-login-end`). Without Tauri there are none. */
export async function onSshPrompt(
  onReq: (r: unknown) => void,
  onEnd: (id: string, reason: string) => void,
  onLoginEnd: (loginId: string, ok: boolean) => void,
): Promise<UnlistenFn> {
  if (!inTauri) {
    // Browser demo: `?sshprompt=password|code|server` shows that dialog (then a 2FA code after a password).
    const k = demoParam('sshprompt');
    if (!k) return () => {};
    const sh = demoParam('sshhost'); // a seeded password host: the dialog then offers to save
    const base = { loginId: 'demo-login', target: 'deploy@web-01.example.com:22', hostId: sh, retry: false, vaultRejected: false, canSave: !!sh, expiresInSecs: 90 };
    const first = k === 'code'
      ? { ...base, id: 'demo-1', kind: 'code', serverText: true, text: 'Verification code:' }
      : k === 'server'
        ? { ...base, id: 'demo-1', kind: 'other', serverText: true, text: 'Duo two-factor login for deploy. Enter a passcode or select one of the following options: 1. Duo Push 2. Phone call Passcode or option (1-2):' }
        : { ...base, id: 'demo-1', kind: 'password', serverText: false, text: "deploy@web-01.example.com's password:", vaultRejected: k === 'rejected' };
    const t1 = setTimeout(() => onReq(first), 600);
    demoAfterAnswer = (id) => { if (id === 'demo-1' && k === 'password') setTimeout(() => onReq({ ...base, id: 'demo-2', kind: 'code', serverText: true, text: 'Verification code:' }), 400); };
    void onEnd; void onLoginEnd;
    return () => clearTimeout(t1);
  }
  const a = await listen<unknown>('ssh-prompt', (e) => onReq(e.payload));
  const b = await listen<{ id: string; reason: string }>('ssh-prompt-end', (e) => onEnd(e.payload.id, e.payload.reason));
  const c = await listen<{ loginId: string; ok: boolean }>('ssh-login-end', (e) => onLoginEnd(e.payload.loginId, e.payload.ok));
  return () => { a(); b(); c(); };
}
/** The answer to an `ssh-prompt` (`null` = Cancel: that ssh is stopped before it sends anything). */
let demoAfterAnswer: ((id: string) => void) | null = null;
export async function sshPromptAnswer(id: string, answer: string | null): Promise<boolean> {
  if (inTauri) return invoke<boolean>('ssh_prompt_answer', { id, answer });
  if (answer !== null) demoAfterAnswer?.(id);
  return true;
}
/** The user retries a server from the Files drawer: a recent Cancel no longer refuses its login prompts. */
export async function sshLoginRetry(dest: import('./sftp.ts').SftpDest | import('./imagepaste.ts').UploadDest): Promise<void> {
  if (inTauri) await invoke('ssh_login_retry', { dest });
}
export async function mcpAudit(limit: number): Promise<McpAuditEntry[]> {
  return inTauri ? invoke<McpAuditEntry[]>('mcp_audit', { limit }) : [];
}

// ---------- status bar: machine metrics (see metrics.rs and statusbar.ts) ----------
/** A sample of local metrics. The first one returns `ready: false` (no rates yet). Made up in demo mode. */
export async function metricsSample(): Promise<import('./statusbar.ts').Metrics> {
  if (inTauri) return invoke('metrics_sample');
  const t = Date.now() / 1000;
  const GB = 1024 ** 3;
  return {
    ready: true, cpu: 30 + 25 * Math.sin(t / 7) + 10 * Math.sin(t / 1.3),
    ramUsed: (21 + 1.5 * Math.sin(t / 30)) * GB, ramTotal: 32 * GB, swapUsed: 2 * GB, swapTotal: 8 * GB,
    diskRead: Math.max(0, 8e6 * (1 + Math.sin(t / 3))), diskWrite: Math.max(0, 2e6 * (1 + Math.sin(t / 5))),
    netIn: Math.max(0, 1.2e6 * (1 + Math.sin(t / 2))), netOut: Math.max(0, 2.5e5 * (1 + Math.sin(t / 4))),
    uptime: 3 * 86400 + 5 * 3600 + Math.floor(t % 3600), hostname: 'demo-host',
    gpu: {
      name: 'NVIDIA GeForce RTX 3060', util: Math.max(0, 35 + 30 * Math.sin(t / 5)), vramUsed: (7.4 + 0.6 * Math.sin(t / 20)) * GB, vramTotal: 12 * GB,
      top: [{ name: 'godot.exe', vram: 3.1 * GB }, { name: 'python.exe', vram: 2.2 * GB }, { name: 'dwm.exe', vram: 0.8 * GB }, { name: 'msedgewebview2.exe', vram: 0.4 * GB }],
    },
  };
}
/** CPU / RAM / VRAM of each pane's process tree (machine.rs). Demo mode: the first pane busy with a GPU job. */
export async function machinePanes(ids: string[] = []): Promise<unknown> {
  if (inTauri) return invoke('machine_panes');
  const GB = 1024 ** 3;
  const t = Date.now() / 1000;
  return ids.slice(0, 1).map((paneId) => ({ paneId, cpu: 22 + 8 * Math.sin(t / 6), ram: 3.4 * GB, vram: 3.1 * GB, procs: 6, cpuMs: Math.round(t * 250), late: 1, newest: Math.floor(t) - 60 }));
}
/** Releases the sampler on the Rust side (when the bar is turned off); also stops and clears the history. */
export function metricsReset(): void { if (inTauri) void invoke('metrics_reset'); }
/** Last hour of local metrics (one point every ~5 s). In demo mode: 42 made-up minutes, with a gap. */
export async function metricsHistory(): Promise<HistPoint[]> {
  if (inTauri) return invoke('metrics_history');
  return demoHistory(Date.now() / 1000, 42, { seed: 1, ramGB: 32, vramGB: 12 });
}

// ---------- server metrics over SSH (see remote_metrics.rs and remotemetrics.ts) ----------
/** One more live SSH pane for this destination: creates (or reuses) the monitor. Returns its key. */
export async function rmetricsStart(req: import('./remotemetrics.ts').RmReq): Promise<string> {
  if (inTauri) return invoke<string>('rmetrics_start', { req });
  return `${req.user ?? ''}@${req.host}:${req.port}|${req.jump ?? ''}`;
}
/** One pane fewer; at 0 the monitor stops ~10 s later. Resolves once Rust has it (the footers order a key's stop after its start). */
export function rmetricsStop(key: string): Promise<void> { return inTauri ? invoke<void>('rmetrics_stop', { key }) : Promise.resolve(); }
/** Window hidden/visible: hidden for more than 60 s releases the link. */
export function rmetricsHidden(hidden: boolean): void {
  // The command is async in Rust, so two sent together may be applied in any order. Only what still holds a moment later is sent:
  // a compositor reset (hidden and visible at once) must not leave the monitors believing the window is hidden.
  clearTimeout(rmHiddenTimer);
  if (inTauri) rmHiddenTimer = setTimeout(() => void invoke('rmetrics_hidden', { hidden }), 500);
}
let rmHiddenTimer: ReturnType<typeof setTimeout> | undefined;
/** Last hour of this monitor's server (empty if it doesn't exist). In demo mode: a made-up hour, no swap. */
export async function rmetricsHistory(key: string): Promise<HistPoint[]> {
  if (inTauri) return invoke('rmetrics_history', { key });
  if (key.includes('@bad.')) return [];
  return demoHistory(Date.now() / 1000, 60, { seed: 4, swap: false, ramGB: 16 });
}
/** Last sample of the monitor. Made up in demo mode (an 8-core Linux server). */
export async function rmetricsSample(key: string): Promise<import('./statusbar.ts').RemoteSnap> {
  if (inTauri) return invoke('rmetrics_sample', { key });
  if (key.includes('@bad.')) return { state: 'unavailable', kind: 'hostkey', reason: 'host key not trusted yet: connect with a normal pane first' }; // demo: a failing host
  const t = Date.now() / 1000;
  const GB = 1024 ** 3;
  return {
    state: 'ok', ageMs: 300,
    sample: {
      ready: true, cpu: 42 + 30 * Math.sin(t / 5) + 8 * Math.sin(t / 1.1),
      ramUsed: (5.2 + 0.4 * Math.sin(t / 20)) * GB, ramTotal: 16 * GB, swapUsed: 0.3 * GB, swapTotal: 2 * GB,
      diskRead: Math.max(0, 3e6 * (1 + Math.sin(t / 4))), diskWrite: Math.max(0, 1.5e6 * (1 + Math.sin(t / 6))),
      netIn: Math.max(0, 6e5 * (1 + Math.sin(t / 3))), netOut: Math.max(0, 9e4 * (1 + Math.sin(t / 2))),
      uptime: 41 * 86400 + 3 * 3600 + Math.floor(t % 3600), hostname: 'db-prod-01', cores: 8, load: 1.27,
    },
  };
}

// ---------- git (branch chip in the pane header; see src-tauri/src/git.rs) ----------
export type { GitInfo } from './gitinfo.ts';
import type { GitInfo as GitInfoT } from './gitinfo.ts';

/** Demo (browser): invented states keyed by the last folder name, so the chip's variants show up in the Vite demo. */
function demoGit(cwd: string): GitInfoT | null {
  const name = cwd.replace(/[\/]+$/, '').split(/[\/]/).pop() ?? '';
  const b: GitInfoT = { repoRoot: cwd, branch: 'main', detached: false, hasUpstream: true, ahead: 0, behind: 0, dirtyCount: 0, staged: 0, unstaged: 0, untracked: 0, conflicts: 0, worktree: false, inProgress: null };
  if (/demo$/i.test(name)) return { ...b, branch: 'feature/git-branch-in-header', dirtyCount: 3, untracked: 1, ahead: 2, behind: 1 };
  if (/orchestra/i.test(name)) return { ...b, branch: 'main', dirtyCount: 2, ahead: 1 };
  if (/clean/i.test(name)) return b;
  if (/rebase/i.test(name)) return { ...b, branch: 'fix/merge-conflicts-in-the-sidebar', dirtyCount: 4, conflicts: 2, inProgress: 'rebase' };
  if (/detached/i.test(name)) return { ...b, branch: '3f9a1c2', detached: true };
  if (/tree/i.test(name)) return { ...b, branch: 'wt-experiment', worktree: true, untracked: 2 };
  return null;
}
/** Git state of a local folder, or null (not a repo, git missing, too slow). Never throws. */
export async function gitInfo(cwd: string): Promise<GitInfoT | null> {
  if (!inTauri) return demoGit(cwd);
  try { return await invoke<GitInfoT | null>('git_info', { cwd }); } catch { return null; }
}
export async function gitAvailable(): Promise<boolean> {
  if (!inTauri) return true;
  try { return await invoke<boolean>('git_available'); } catch { return false; }
}

// ---------- pasting and dropping images into terminals (see clipimg.rs and imagepaste.ts) ----------
export interface ImgInfo { width: number; height: number }
export interface SavedImage extends ImgInfo { path: string; bytes: number }

/** Size of the clipboard image, or null if there is none. */
export async function clipboardImageInfo(): Promise<ImgInfo | null> {
  if (!inTauri) return null;
  return invoke<ImgInfo | null>('clipboard_image_info');
}
/** Saves the clipboard image as PNG in the cache; null if there's no image. Error "too-large:<bytes>" if it exceeds the cap. */
export async function clipboardImageToFile(): Promise<SavedImage | null> {
  if (!inTauri) return null;
  return invoke<SavedImage | null>('clipboard_image_to_file');
}
/**
 * Copies text to the clipboard: through Rust (arboard, clipimg.rs) and, if that fails, through `navigator.clipboard`.
 * Throws Rust's error if both fail: the caller must report it, never swallow it.
 */
export async function copyText(text: string): Promise<void> {
  if (!inTauri) return navigator.clipboard.writeText(text);
  try {
    await invoke('clipboard_write_text', { text });
  } catch (e) {
    try { await navigator.clipboard.writeText(text); } catch { throw e; }
  }
}
/** Uploads a local image file to the host's ~/.cache/orchestra-paste/ and returns the remote path. */
export async function sshUploadImage(dest: import('./imagepaste.ts').UploadDest, path: string): Promise<string> {
  if (!inTauri) throw new Error('not available in the browser');
  return invoke<string>('ssh_upload_image', { dest, path });
}
/** Uploads files dropped on an SSH pane into a private folder per drop on the server (sftp_drop.rs). `id` = transfer id:
 *  `sftp_cancel(id)` stops it. */
export async function sshDropUpload(id: string, dest: import('./imagepaste.ts').UploadDest, paths: string[]): Promise<import('./dropupload.ts').DropResult> {
  if (!inTauri) throw new Error('not available in the browser');
  return invoke('ssh_drop_upload', { id, dest, paths });
}
/** Deletes what panes uploaded to one server (only those files, then the folder if it is empty). Best effort. */
export async function sshDropCleanup(dest: import('./imagepaste.ts').UploadDest, dirs: import('./dropupload.ts').DropDir[]): Promise<number> {
  if (!inTauri) return 0;
  return invoke<number>('ssh_drop_cleanup', { dest, dirs });
}
/** Files dropped on a pane from Explorer (real paths given by WebView2; see terminals.ts). */
export async function onFileDrop(cb: (pane: string, paths: string[]) => void): Promise<UnlistenFn> {
  if (!inTauri) return () => {};
  return listen<{ pane: string; paths: string[] }>('orchestra-file-drop', (e) => cb(e.payload.pane, e.payload.paths));
}
// ── Usage (consumption.rs): where the tokens go. Types in camelCase as Rust serializes them. ──
export type ConsumptionCat = 'base' | 'read' | 'bash' | 'search' | 'mcp' | 'image' | 'subagent' | 'reminder'
  | 'user' | 'compact' | 'otherTool' | 'output' | 'thinking' | 'unattributed';
export interface ConsumptionUsage { input: number; cacheCreate: number; cache5m: number; cache1h: number; cacheRead: number; output: number; thinking: number }
/** `eq`: real cost in equivalent input tokens; `usd`: the same at API price (only to compare models). */
export interface ConsumptionCatAgg { cat: ConsumptionCat; count: number; t: number; eq: number; usd: number }
export interface ConsumptionTopBlock {
  cat: ConsumptionCat; tool?: string; detail?: string; req: number; ts: number; t: number; eq: number; usd: number;
  /** Checkable formula: eq = t × w + t × n × r (w write/token, n re-reads in the period, r read/token). */
  w?: number; n?: number; r?: number;
  rereads: number; session?: string; who?: string;
}
export interface ConsumptionEvent {
  kind: 'compaction' | 'cacheBroken' | 'coldStart'; req: number; ts: number; tokens: number;
  cause?: 'expired' | 'modelChanged' | 'prefixChanged'; extra: number; cost: number;
}
export interface ConsumptionSummary {
  requests: number; base: number; lastContext: number; maxContext: number; usage: ConsumptionUsage;
  cats: ConsumptionCatAgg[]; top: ConsumptionTopBlock[]; events: ConsumptionEvent[]; models: string[];
  badLines: number; shrink: number; firstTs: number; lastTs: number;
}
export interface ConsumptionWho { agentType: string | null; description: string | null }
export interface ConsumptionFileReport { path: string; who: ConsumptionWho; summary: ConsumptionSummary }
export interface ConsumptionSessionReport {
  main: ConsumptionFileReport; contextLine: [number, number, number][]; baseParts: [string, number][]; subagents: ConsumptionFileReport[];
  /** The session's tips (consumption/advice.rs), already without the dismissed ones. */
  advice?: ConsumptionAdvice[];
  /** C11: savings if all tips are applied, without double counting: [usd, eq]. */
  adviceTotal?: [number, number];
  /** Blocks grouped by origin (the most expensive ones and those cited by some tip). */
  origins?: ConsumptionOrigin[];
}
export type ConsumptionSeverity = 'info' | 'low' | 'medium' | 'high';
/** Evidence for a tip: `session` = transcript path (opens in the drawer), `req` = request. */
export interface ConsumptionEvidence {
  session?: string; req?: number; who?: string; label: string; tokens: number; rereads: number; usd: number;
  /** C10: translatable label (`consumption.adv.ev.<labelId>` with `lp`). */
  labelId?: string; lp?: Record<string, string | number>;
}
export interface ConsumptionAdvice {
  id: string; rule: string; severity: ConsumptionSeverity; title: string; why: string; action: string;
  /** C10: text by i18n key (`consumption.adv.<textId>.<field>[<Variant>]`) and its parameters (consumption.ts adviceText). */
  textId?: string; params?: Record<string, string | number>;
  evidence: ConsumptionEvidence[];
  /** Estimated savings: equivalent input tokens, USD and share (0..1) of the period total. */
  saveEq: number; saveUsd: number; savePct: number;
  /** Card it comes from (`cat:<category>` | `event:<type>`) and its figure, from the SAME facts of the period/session. */
  card?: string; cardUsd?: number; cardEq?: number; cardN?: number;
  /** Named figures cited by the text (n, baseMain, baseSub, nMain, nSub, rowN, rowT, outT, thinkT, genShare…). */
  nums?: Record<string, number>;
  /**
   * Origin or item it cites (C9): `read|<project>|<path>`, `bash|<command>`, `reminder|<skill>`, `image|<session>`
   * (= key of an `origins` row), `gen|<who>|<model>`, `cat:…`/`event:…` (card), `who|…`, `session|…`.
   * The savings never exceed its cost; tips with the same origin don't add up to more than it.
   */
  origin?: string; originLabel?: string; originUsd?: number; originEq?: number; originN?: number; originT?: number;
  /** Total of the period or session (the "of Y" in "computed over X of Y"). */
  totalUsd?: number; totalEq?: number;
  /** A session's tip. */
  session?: boolean;
  /** C11: what would remain of the origin after applying it (= origin − savings) and the assumption that models it
   *  (`consumption.adv.assume.<assume>` with `assumeP`). */
  afterUsd?: number; afterEq?: number; assume?: string; assumeP?: Record<string, string | number>;
}
/** Blocks grouped by origin (advice.rs `origins`): THE aggregation for the tips, the screen and the report. */
export interface ConsumptionOrigin { key: string; cat: ConsumptionCat; label: string; project?: string; n: number; t: number; eq: number; usd: number }
/** What the UI sends to the tips engine. */
export interface ConsumptionAdviceOpts { lang: string; dismissed: string[]; thresholds?: Record<string, number> }
export interface ConsumptionScanReport {
  /** Period start (epoch s; hourly cut). */
  since?: number;
  /** THE period total [eq, usd]: categories, who, model, project and hours add up to this. */
  total?: [number, number];
  /** Total of the previous period of equal length [eq, usd]. */
  prevTotal?: [number, number];
  /** C10: there is data from before the previous period (otherwise the Δ % isn't shown). */
  prevComplete?: boolean;
  /** Overcost by event type: [expired|modelChanged|prefixChanged|coldStart|compaction, eq, usd, count]. */
  eventCost?: [string, number, number, number][];
  days: number; files: number; mainFiles: number; subFiles: number; filesRead: number; bytesRead: number; elapsedMs: number;
  cancelled: boolean; requests: number; badLines: number; shrink: number; usage: ConsumptionUsage; cats: ConsumptionCatAgg[]; top: ConsumptionTopBlock[];
  baseMeanMain: number; baseMeanSub: number; byWho: [string, number, number, number][]; byModel: [string, number, number, number][];
  compactions: number; cacheBreaks: number; breakCauses: [number, number, number]; coldStarts: number;
  /** Overcost of broken caches: [eq, usd]. */
  breakCost: [number, number];
  /** Cost per UTC epoch hour (ts / 3600): [hour, eq, usd, requests]; the same attributed cost as the categories. */
  byHour: [number, number, number, number][];
  /** The same bill per hour split by category: [UTC hour, category, eq, usd] (stacked columns). */
  byHourCat?: [number, ConsumptionCat, number, number][];
  /** Per-model weights from Rust's price table: [model, cache read, 5 min write, 1 h write, output] (× input). */
  modelWeights?: [string, number, number, number, number][];
  /** Bill per project folder (`C--Users-x-app`): [folder, eq, usd, requests]; within the period. */
  byProject: [string, number, number, number][];
  pruned: number; indexBytes: number;
  advice?: ConsumptionAdvice[];
  /** C11: savings if all tips are applied, without double counting: [usd, eq]. */
  adviceTotal?: [number, number];
  /** Blocks grouped by origin (the most expensive ones and those cited by some tip). */
  origins?: ConsumptionOrigin[];
  historyBytes?: number;
}
/** Usage of a session (.jsonl) and its subagents. Outside Tauri: null. */
export async function consumptionSession(path: string, opts?: ConsumptionAdviceOpts): Promise<ConsumptionSessionReport | null> {
  if (!inTauri) return { ...demoSessionReport(Math.floor(Date.now() / 1000)), advice: demoAdvice(opts, true) };
  return invoke<ConsumptionSessionReport | null>('consumption_session', { path, opts });
}
/** Usage of a pane's session (`dir` = account folder, `id` = session UUID). Demo mode: sample data. */
export async function consumptionPane(dir: string, id: string, opts?: ConsumptionAdviceOpts): Promise<ConsumptionSessionReport | null> {
  if (!inTauri) return { ...demoSessionReport(Math.floor(Date.now() / 1000)), advice: demoAdvice(opts, true) };
  return invoke<ConsumptionSessionReport | null>('consumption_pane', { dir, id, opts });
}
/** Markdown report to paste to an AI (the same one the MCP tool `usage_report` returns). */
export async function consumptionReport(days: number, detail: 'summary' | 'full', opts?: ConsumptionAdviceOpts): Promise<string> {
  if (!inTauri) { await new Promise((r) => setTimeout(r, 120)); return demoReport(days, detail, opts); }
  return invoke<string>('consumption_report', { days, detail, opts });
}
/** Saves the report as .md in Downloads; returns the path. */
export async function consumptionSaveReport(markdown: string): Promise<string> {
  if (!inTauri) return 'C:\\Users\\demo\\Downloads\\orchestra-usage-demo.md';
  return invoke<string>('consumption_save_report', { markdown });
}
/** Global scan (7 days by default, all accounts). Progress via `consumption-progress`. */
export async function consumptionScan(days?: number, accounts?: string[], onProgress?: (done: number, total: number) => void, opts?: ConsumptionAdviceOpts, since?: number): Promise<ConsumptionScanReport | null> {
  if (!inTauri) {
    // Demo mode: a fake scan with progress (to see the bar and the cancel button).
    demoCancel = false;
    for (let i = 1; i <= 8; i++) {
      await new Promise((r) => setTimeout(r, 60));
      if (demoCancel) return { ...demoScanReport(days ?? 7, Math.floor(Date.now() / 1000)), cancelled: true, advice: demoAdvice(opts, false, days ?? 7) };
      onProgress?.(i * 40, 320);
    }
    // `?consumption=empty` / `?consumption=error`: empty and error states (screenshots).
    const flag = typeof location !== 'undefined' ? new URLSearchParams(location.search).get('consumption') : null;
    if (flag === 'error') throw new Error('demo: could not read ~/.claude/projects (access denied)');
    const rep = demoScanReport(days ?? 7, Math.floor(Date.now() / 1000));
    if (flag === 'empty') {
      return { ...rep, cats: [], top: [], byWho: [], byModel: [], byHour: [], byHourCat: [], byProject: [], eventCost: [], requests: 0, files: 0, mainFiles: 0, subFiles: 0,
        total: [0, 0], prevTotal: [0, 0], compactions: 0, cacheBreaks: 0, coldStarts: 0, breakCauses: [0, 0, 0], breakCost: [0, 0], baseMeanMain: 0, baseMeanSub: 0, modelWeights: [], advice: [] };
    }
    return { ...rep, advice: demoAdvice(opts, false, days ?? 7) };
  }
  const un = onProgress ? await listen<{ done: number; total: number }>('consumption-progress', (e) => onProgress(e.payload.done, e.payload.total)) : null;
  try { return await invoke<ConsumptionScanReport>('consumption_scan', { days, accounts, opts, since }); } finally { un?.(); }
}
export async function consumptionCancel(): Promise<void> { if (inTauri) await invoke('consumption_cancel'); else demoCancel = true; }
let demoCancel = false;

// ---------- subagent receipts and guard rules (receipt.rs, guard.rs) ----------
import { DEMO_RECEIPT, demoGuardState, type Receipt, type GuardState } from './guard.ts';

/** Receipt of a subagent: facts computed from its transcript by code (read-only). Throws while there is no transcript. */
export async function agentReceipt(paneId: string, subagentId: string): Promise<Receipt> {
  if (inTauri) return invoke<Receipt>('agent_receipt', { paneId, subagentId });
  return { ...DEMO_RECEIPT, agent: subagentId };
}

let demoGuard: GuardState | null = null;
/** Guard rules, switches, load errors and recent firings. */
export async function guardState(): Promise<GuardState> {
  if (inTauri) return invoke<GuardState>('guard_state');
  return (demoGuard ??= demoGuardState());
}
/** Turns receipts and/or rule enforcement on or off. Returns the new state. */
export async function guardSetConfig(cfg: { receipts?: boolean; rules?: boolean }): Promise<GuardState> {
  if (inTauri) return invoke<GuardState>('guard_set_config', { receipts: cfg.receipts ?? null, rules: cfg.rules ?? null });
  const g = (demoGuard ??= demoGuardState());
  return (demoGuard = { ...g, receipts: cfg.receipts ?? g.receipts, rulesOn: cfg.rules ?? g.rulesOn });
}
/** Turns one rule on or off in its file. Only the user's UI calls this: agents have no way to. */
export async function guardSetRule(key: string, enabled: boolean): Promise<GuardState> {
  if (inTauri) return invoke<GuardState>('guard_set_rule', { key, enabled });
  const g = (demoGuard ??= demoGuardState());
  return (demoGuard = { ...g, rules: g.rules.map((r) => (r.key === key ? { ...r, enabled } : r)) });
}
/** Creates the rules file of a project folder. */
export async function guardAddProject(folder: string): Promise<GuardState> {
  if (inTauri) return invoke<GuardState>('guard_add_project', { folder });
  return (demoGuard ??= demoGuardState());
}
/** Opens the rules folder in the file manager. */
export async function guardOpenDir(): Promise<void> {
  if (inTauri) await invoke('guard_open_dir');
}
/** `--settings` file with only the guard hooks, for when usage capture is off (null = no hook needed). */
export async function guardSettingsPath(): Promise<string | null> {
  if (!inTauri) return null;
  try { return await invoke<string | null>('guard_settings_path'); } catch { return null; }
}

// ---------- history search (history_search.rs) ----------

export interface HistoryStatus {
  ready: boolean; indexing: boolean; files: number; sessions: number; entries: number; bytes: number;
  passDone: number; passTotal: number; lastPassMs: number; lastPassAt: number; error: string | null;
}
export interface HistoryHit {
  session: string; seq: number; date: string | null; account: string; provider: string; project: string | null; title: string | null;
  role: 'user' | 'assistant' | 'tool'; tool: string | null; subagent: boolean; snippet: string; before: string | null; after: string | null; score: number; partial?: boolean;
}
export interface HistoryEntry { seq: number; date: string | null; role: 'user' | 'assistant' | 'tool'; text: string; tool?: string; result?: boolean }
export interface HistoryRead { session: string; account: string; provider: string; project: string | null; title: string | null; subagent: boolean; entries: HistoryEntry[] }
export interface HistoryQuery { query: string; account?: string; project?: string; since?: string; until?: string; role?: 'user' | 'assistant' | 'tool'; limit?: number }

const demoHistoryStatus: HistoryStatus = { ready: true, indexing: false, files: 3, sessions: 3, entries: 42, bytes: 65536, passDone: 3, passTotal: 3, lastPassMs: 120, lastPassAt: 0, error: null };
const demoHit = (seq: number, role: HistoryHit['role'], snippet: string): HistoryHit => ({
  session: 'claude:demo-session', seq, date: '2026-12-01 10:00', account: 'Claude · Work', provider: 'claude', project: '~/Projects/game', title: null,
  role, tool: role === 'tool' ? 'Bash' : null, subagent: false, snippet, before: null, after: null, score: 1,
});

export async function historyStatus(): Promise<HistoryStatus | null> {
  return inTauri ? invoke<HistoryStatus | null>('history_status') : demoHistoryStatus;
}
export async function historySearch(args: HistoryQuery): Promise<{ hits: HistoryHit[]; ms: number; status: HistoryStatus }> {
  if (!inTauri) return { hits: [demoHit(3, 'user', `why does the «${args.query}» fail?`), demoHit(4, 'assistant', `«${args.query}» is fixed by splitting the packet.`)], ms: 4, status: demoHistoryStatus };
  return invoke('history_search', { args });
}
export async function historyRead(session: string, around: number, before?: number, after?: number): Promise<HistoryRead> {
  if (!inTauri) {
    return { session, account: 'Claude · Work', provider: 'claude', project: '~/Projects/game', title: null, subagent: false,
      entries: [{ seq: around, date: '2026-12-01 10:00', role: 'user', text: `${session} #${around}` }] };
  }
  return invoke('history_read', { session, around, before, after });
}
