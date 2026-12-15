// Registry of xterm.js terminals. Each pane has ONE xterm instance that lives on
// even when the pane unmounts (workspace switch, maximize...): only its DOM is reparented.
import { Terminal } from '@xterm/xterm';
import type { IMarker, ITheme } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { SearchAddon } from '@xterm/addon-search';
import { WebLinksAddon } from '@xterm/addon-web-links';
import { UnicodeGraphemesAddon } from '@xterm/addon-unicode-graphemes';
import { WebglAddon } from '@xterm/addon-webgl';
import '@xterm/xterm/css/xterm.css';
import * as be from './backend.ts';
import type { Pane } from './model.ts';
import { DEFAULTS, fontStack } from './settings.ts';
import { bundledInStack, bundledToLoad } from './fontlist.ts';
import { themeOf } from './themes.ts';
import { clearBackground } from './glass.ts';
import type { TermTheme } from './themes.ts';
import { parseOsc7, parseOsc9, withCwdTracking } from './gitinfo.ts';
import { copiedCount, ctrlCAction, isDuplicateCopy, parseOsc52, rightClickAction, rightClickOwner, shouldHintShift, type CopyMark } from './termcopy.ts';
import { MdColorizer, mdOwnKey, mdTermTheme } from './mdcolor.ts';
import type { ClaudeMdColors } from './settings.ts';
import type { MdPalette } from './mdcolor.ts';
import { frameOwns, freshRetry, webglLost, webglOk } from './webglretry.ts';
import type { WebglRetryState } from './webglretry.ts';
import { swallowWheel } from './wheel.ts';
import type { RemoteClaudeSpawn } from './remotelaunch.ts';
import { PaneLaunches, runLaunch } from './panelaunch.ts';
import type { LaunchId, LaunchOutcome, Phase, Settle } from './panelaunch.ts';
export type { LaunchId, LaunchOutcome, Phase, Settle } from './panelaunch.ts';

export interface TermHooks {
  /** The shell reports its folder (OSC 9;9 or OSC 7); already validated. */
  onCwd?(id: string, cwd: string): void;
  /** Add the folder report to the prompt of PowerShell panes? ("Track folder" setting). */
  trackFolder?(): boolean;
  onTitle(id: string, title: string): void;
  onState(id: string, state: 'running' | 'exited', code?: number): void;
  /** A launch failed (audit TERM-11): nothing of it runs. `settle` is what the pane has instead: its previous process still
   *  running (Rust refused before touching it) or exited. Not an exit of the pane's process: no reconnection, no `/exit`
   *  handling; the store undoes what `onOutput(id, false)` reset for the attempt. */
  onLaunchFailed?(id: string, settle: Settle, error: string): void;
  onBell(id: string): void;
  /** `false` when launching or relaunching the process; `true` when its first output arrives (for the "connecting…" notice). */
  onOutput(id: string, seen: boolean): void;
  /** Output arrived (every chunk): the clock of the automatic hibernation (lifecycle.ts). Must be cheap. */
  onActivity?(id: string): void;
  /** Returns true if the key is an app shortcut (not sent to the terminal). */
  onShortcut(ev: KeyboardEvent, id: string): boolean;
  /** User input (keyboard, paste) going to the PTY, before it is sent. What the app writes with `ptyWrite` doesn't go through here. */
  onInput?(id: string, data: string): void;
  /** Paste WITHOUT text (Ctrl+V or right click): returns true if image paste handles it (see imagepaste.ts). */
  onImagePaste?(id: string, clip: { hasText: boolean; hasImage?: boolean }): boolean;
  /** Files were dropped but there is no WebView2 bridge (test browser). */
  onDropUnavailable?(): void;
  /** Result of copying to the clipboard (Ctrl+C, right click, copy on select or OSC 52), for the notice. */
  onCopy?(id: string, r: CopyResult): void;
  /** The pane's app owns the mouse and a drag happened without Shift (no selection): "hold Shift" hint. */
  onShiftHint?(id: string): void;
  /** Claude markdown colors for that pane's output, or null (not Claude or the setting is off). */
  mdColors?(id: string): MdPalette | null;
  /** Claude Code's program status (OSC 7501) arrived. `win32Input`: ConPTY's input is in win32-input-mode (see remoteclaude.ts). */
  onProgramStatus?(id: string, data: string, win32Input: boolean): void;
  /** Orchestra's status line on a server sent Claude's status line JSON (OSC 7502). */
  onClaudeBar?(id: string, data: string): void;
  /** Raw output of the panes `watchChunks` says yes to (remote Claude panes: their limit trigger runs on output; remoterotate.ts). */
  watchChunks?(id: string): boolean;
  onChunk?(id: string, b: Uint8Array): void;
  /** Environment the process is launched with: the spec's plus the agents' own variables, with the settings of NOW (agentenv.ts). */
  spawnEnv?(pane: Pane): Record<string, string> | undefined;
  /** Arguments with the settings of NOW (e.g. Claude's bypass, claudelaunch.ts); never saved in the spec. */
  launchArgs?(pane: Pane, args: string[]): string[];
  /** Is Claude running in this pane (a local Claude pane or Claude on an SSH host)? Its wheel is guarded (wheel.ts). */
  claudePane?(id: string): boolean;
  /** The remote Claude part of the spawn spec for THIS launch (with the agent variables), never saved in the pane. */
  remoteSpawn?(pane: Pane): RemoteClaudeSpawn | undefined;
  /** Right before launching or relaunching the process (e.g. marking Claude's trusted folder). Must never prevent the launch. */
  beforeSpawn?(pane: Pane): Promise<void>;
}

export type CopyVia = 'key' | 'menu' | 'select' | 'osc52';
export type CopyResult = { ok: true; chars: number; via: CopyVia } | { ok: false; error: string; via: CopyVia };

/** Copies and ALWAYS reports the result (previously `navigator.clipboard.writeText` without .catch: failures were lost). */
function copyOut(id: string, text: string, via: CopyVia): void {
  if (!text) return;
  // One copy action = one write and one notice: the same text from the same pane repeated right away isn't repeated.
  const mark: CopyMark = { id, text, at: Date.now() };
  if (isDuplicateCopy(lastCopy, mark)) return;
  lastCopy = mark;
  be.copyText(text).then(
    () => hooks.onCopy?.(id, { ok: true, chars: copiedCount(text), via }),
    (e) => {
      if (lastCopy === mark) lastCopy = null; // failed: an immediate retry isn't a duplicate
      hooks.onCopy?.(id, { ok: false, error: e instanceof Error ? e.message : String(e), via });
    },
  );
}
/** Last copy requested (so it isn't repeated; see isDuplicateCopy). */
let lastCopy: CopyMark | null = null;

/** Shift hint: once per app session. */
let shiftHinted = false;

/** WebView2: `postMessageWithAdditionalObjects` hands Rust the dropped files with their real path (clipimg.rs). */
interface WebView2Bridge { postMessageWithAdditionalObjects?(msg: unknown, objs: FileList): void }
const webview2 = (): WebView2Bridge | undefined =>
  (globalThis as { chrome?: { webview?: WebView2Bridge } }).chrome?.webview;

/** Are files being dragged in from outside (Explorer)? Internal drags (panes, hosts, accounts) carry their own types. */
function externalFiles(ev: DragEvent): boolean {
  const t = ev.dataTransfer?.types ?? [];
  return t.includes('Files') && !t.some((x) => x.startsWith('application/x-orchestra-'));
}

/** Already-resolved options (CSS font list and full theme): the store builds them from the settings. */
export interface TermOptions {
  fontFamily: string;
  fontSize: number;
  lineHeight: number;
  letterSpacing: number;
  cursorStyle: 'bar' | 'block' | 'underline';
  cursorBlink: boolean;
  scrollback: number;
  theme: TermTheme;
  copyOnSelect: boolean;
  rightClick: 'smart' | 'paste' | 'none';
  bell: 'flash' | 'none';
  /** Custom colors for Claude's markdown (null = automatic per theme). */
  mdColors?: ClaudeMdColors;
  /** Translucent window (glass.ts): xterm background left unpainted and allowTransparency. */
  glass?: boolean;
}

interface Entry {
  id: string;
  term: Terminal;
  fit: FitAddon;
  search: SearchAddon;
  el: HTMLDivElement;
  webgl?: WebglAddon;
  /** WebGL retry after losing the context (see webglretry.ts). */
  glRetry: WebglRetryState;
  glTimer?: number;
  mounted: boolean;
  lastCols: number;
  lastRows: number;
  resizeTimer?: number;
  /** Claude markdown rewriter (created with the first output that needs it; see mdcolor.ts). */
  md?: MdColorizer;
  /** Row where the user last sent a prompt (usage-limit trigger, see markSubmit). */
  limitMark?: IMarker;
  /** ConPTY's input mode: on once it asks for win32-input-mode (`CSI ? 9001 h`, sent at start), off until then or after `l`. */
  win32Input: boolean;
}

const entries = new Map<string, Entry>();

/** Pane lives and launches (panelaunch.ts, audit P-09). */
const launches = new PaneLaunches();

/** Launch generation of each pane's process (audit TERM-16): a new number every time `launch` or `restart` starts one (back to
 *  the previous process's when Rust refuses the new one), none after `dispose`. Text prepared for one process (a pasted
 *  image's path after a slow upload) is typed only while the pane is still on the same number, never into a process that
 *  replaced it. */
export function launchGen(id: string): number | undefined { return launches.current(id)?.seq; }
/** The pane's life (a new number each time its terminal is created; none after `dispose`). Pass it to `launch`/`restart`
 *  when the call comes after an await: a pane disposed and opened again meanwhile is then left alone. */
export function life(id: string): number | undefined { return launches.life(id); }
/** What the pane is doing: launching, a live process, idle (nothing runs) or closed. */
export function phase(id: string): Phase { return launches.phase(id); }

/** xterm theme of a pane: with the markdown rewriter active it carries its 256-color slots (see mdcolor.ts). */
function themeFor(e: Pick<Entry, 'md'>, theme: TermTheme = opts.theme, own: ClaudeMdColors | undefined = opts.mdColors, glass = !!opts.glass): ITheme {
  const t: ITheme = e.md ? { ...mdTermTheme(theme, own) } : { ...theme };
  if (glass) t.background = clearBackground(theme.background); // the pane's `.body` paints it, with the window alpha
  return t;
}
let hooks: TermHooks;
const MAX_WEBGL = 12; // WebView2/Chromium allows ~16 WebGL contexts at once
let webglCount = 0;

/** The usual theme and font (the default settings). */
export const termTheme: TermTheme = themeOf(DEFAULTS.theme);
export const FONT_FAMILY = fontStack(DEFAULTS.fontFamily);

let opts: TermOptions = {
  fontFamily: FONT_FAMILY, fontSize: DEFAULTS.fontSize, lineHeight: DEFAULTS.lineHeight, letterSpacing: DEFAULTS.letterSpacing,
  cursorStyle: DEFAULTS.cursorStyle, cursorBlink: DEFAULTS.cursorBlink, scrollback: DEFAULTS.scrollback,
  theme: termTheme, copyOnSelect: DEFAULTS.copyOnSelect, rightClick: DEFAULTS.rightClick, bell: DEFAULTS.bell,
};

// ---------- bundled fonts (src/fonts.css) ----------
// xterm measures its cell from the font when a terminal is created or its fontFamily changes. A web font that has not loaded
// yet is measured as the fallback, and the grid stays wrong when it arrives. So a bundled family is loaded first.

/** Bundled families already loaded (or given up on after the timeout, so nothing waits forever). */
const loadedFonts = new Set<string>();

/** The bundled family `css` starts with, if it still has to be loaded. */
function fontPending(css: string): string | null {
  const fam = bundledToLoad(css);
  return fam && !loadedFonts.has(fam) ? fam : null;
}

/** The font list without its first family: what a terminal uses while that family loads. */
function withoutFirst(css: string): string {
  const rest = css.split(',').slice(1).join(',').trim();
  return rest || 'monospace';
}

/** Loads every bundled family in a font list (the chosen one and the fallbacks), at most `timeoutMs`. */
export async function loadTermFont(css: string, timeoutMs = 3000): Promise<void> {
  const fams = bundledInStack(css).filter((f) => !loadedFonts.has(f));
  if (!fams.length) return;
  if (typeof document !== 'undefined' && document.fonts) {
    // Every face of the family, not only the one for Latin text: box drawing, braille (spinners), Greek… are separate files
    // (unicode-range) and would otherwise load lazily, after xterm cached the fallback's glyphs.
    const faces = [...document.fonts].filter((f) => fams.includes(f.family.replace(/['"]/g, '')));
    // allSettled: one face that fails to load must not stop the wait for the others.
    const all = Promise.allSettled(faces.map((f) => f.load()));
    let timer: number | undefined;
    await Promise.race([all.then(() => {}), new Promise<void>((r) => { timer = window.setTimeout(r, timeoutMs); })]);
    clearTimeout(timer);
  }
  for (const f of fams) loadedFonts.add(f);
}

export function initTerminals(h: TermHooks, o: TermOptions): void {
  hooks = h;
  opts = o;
  be.ptyHello(launches.page); // this page is the live one: an older page's token handshakes are revoked now
  void be.onPtyExit((id, code, launch) => {
    const e = entries.get(id);
    if (!e) return;
    // Only the pane's own process: the exit of one a restart replaced (it can arrive after the new launch began) is dropped,
    // and the old process of a restart still in flight is only remembered (panelaunch.ts).
    if (launches.onExit(id, launch, code) !== 'apply') return;
    e.term.write(`\r\n\x1b[2m[process exited · code ${code}]\x1b[0m\r\n`);
    hooks.onState(id, 'exited', code);
  });
}

let stash: HTMLDivElement | null = null;
function getStash(): HTMLDivElement {
  if (!stash) {
    stash = document.createElement('div');
    stash.style.cssText = 'position:fixed;left:-10000px;top:0;width:900px;height:500px;overflow:hidden;visibility:hidden';
    document.body.appendChild(stash);
  }
  return stash;
}

export function has(id: string): boolean { return entries.has(id); }

/** Last lines with text in the terminal, after draining xterm's write queue (used to see how ssh ended). */
export function tailText(id: string, lines = 6): Promise<string> {
  const e = entries.get(id);
  if (!e) return Promise.resolve('');
  return new Promise((resolve) => {
    const bail = window.setTimeout(() => resolve(''), 500);
    e.term.write('', () => {
      clearTimeout(bail);
      const b = e.term.buffer.active;
      const out: string[] = [];
      for (let y = b.length - 1; y >= 0 && out.length < lines; y--) {
        const l = b.getLine(y)?.translateToString(true);
        if (l) out.unshift(l);
      }
      resolve(out.join('\n'));
    });
  });
}

/** Resolves once xterm has parsed everything written to the pane so far (OSC handlers included), or after 500 ms. */
export function drain(id: string): Promise<void> {
  const e = entries.get(id);
  if (!e) return Promise.resolve();
  return new Promise((resolve) => {
    const bail = window.setTimeout(resolve, 500);
    e.term.write('', () => { clearTimeout(bail); resolve(); });
  });
}

/**
 * Usage-limit trigger (autorotate.ts): marks the row where the user just sent a prompt. Only the normal buffer: with a
 * full-screen app (alternate buffer) everything is redrawn and nothing is marked.
 */
export function markSubmit(id: string): void {
  const e = entries.get(id);
  if (!e || e.term.buffer.active.type !== 'normal') return;
  e.limitMark?.dispose();
  e.limitMark = e.term.registerMarker(0);
}

/**
 * The rows from the last `markSubmit` mark down (at most the last `max`), with wrapped rows joined back into their logical
 * line, without trailing spaces. Synchronous: what xterm has parsed so far. `null` when there is no live mark (none yet, the
 * screen was cleared, the rows left the scrollback, or a full-screen app is showing): nothing can be told apart then.
 */
export function tailSinceMark(id: string, max = 400): string[] | null {
  const e = entries.get(id);
  const m = e?.limitMark;
  if (!e || !m || m.isDisposed || m.line < 0 || e.term.buffer.active.type !== 'normal') return null;
  const b = e.term.buffer.active;
  const out: string[] = [];
  for (let y = Math.max(m.line, b.length - max); y < b.length; y++) {
    const l = b.getLine(y);
    if (!l) continue;
    // Untrimmed: a space at the end of a row that wraps belongs to the line ("resets" + " " + "3pm").
    const text = l.translateToString(false);
    if (l.isWrapped && out.length) out[out.length - 1] = (out[out.length - 1] + text).slice(0, 1000); // a huge line is never a notice
    else out.push(text);
  }
  return out.map((l) => l.trimEnd());
}

function create(id: string): Entry {
  const term = new Terminal({
    // A bundled font still loading: its fallbacks now, the font itself when applyOptions runs again after the load.
    fontFamily: fontPending(opts.fontFamily) ? withoutFirst(opts.fontFamily) : opts.fontFamily,
    fontSize: opts.fontSize,
    lineHeight: opts.lineHeight,
    letterSpacing: opts.letterSpacing,
    cursorBlink: opts.cursorBlink,
    cursorStyle: opts.cursorStyle,
    scrollback: opts.scrollback,
    allowProposedApi: true,
    allowTransparency: !!opts.glass,
    theme: themeFor({}),
    macOptionIsMeta: true,
    rightClickSelectsWord: false,
  });
  const fit = new FitAddon();
  const search = new SearchAddon();
  term.loadAddon(fit);
  term.loadAddon(search);
  term.loadAddon(new WebLinksAddon((_e, uri) => be.openUrl(uri)));
  // Unicode 15 widths by grapheme cluster (the addon sets activeVersion '15-graphemes'). With Unicode 11 an emoji with a
  // variation selector (🖥️ ⚠️) is 1 column while ConPTY and Claude Code count 2, so every TUI redraw lands shifted and
  // leaves leftovers. The addon is marked experimental upstream; it ships in the same release as @xterm/xterm 6.0.0.
  term.loadAddon(new UnicodeGraphemesAddon());

  const el = document.createElement('div');
  el.className = 'term-host';
  el.style.cssText = 'width:100%;height:100%';
  getStash().appendChild(el);
  term.open(el);

  const entry: Entry = { id, term, fit, search, el, glRetry: freshRetry(), mounted: false, lastCols: 0, lastRows: 0, win32Input: false };

  term.onData((d) => { hooks.onInput?.(id, d); be.ptyWrite(id, d); });
  // Mouse in the old encoding (X10, without 1006): xterm delivers it through onBinary, one character per byte. Without this the app
  // didn't receive the mouse. It goes as is to ptyWrite: bytes < 0x80 (columns and rows up to 95) arrive exactly; the
  // larger ones come out as UTF-8 (like mode 1005), which is the only thing ConPTY input accepts. It isn't user text.
  term.onBinary((d) => be.ptyWrite(id, d));
  term.onTitleChange((t) => hooks.onTitle(id, t));
  // The wheel on the alternate screen of a Claude pane would reach Claude as arrow keys (wheel.ts): dropped there.
  term.attachCustomWheelEventHandler(() => !swallowWheel({
    claude: hooks.claudePane?.(id) ?? false,
    altBuffer: term.buffer.active.type === 'alternate',
    mouseTracking: term.modes.mouseTrackingMode !== 'none',
  }));
  term.onBell(() => { if (opts.bell === 'flash') hooks.onBell(id); });
  registerCwdOsc(term, id);
  registerClaudeOsc(term, entry);
  // Copy on select: wait until the user releases (the selection changes on every mouse move).
  let selTimer: number | undefined;
  term.onSelectionChange(() => {
    if (!opts.copyOnSelect) return;
    clearTimeout(selTimer);
    selTimer = window.setTimeout(() => {
      if (opts.copyOnSelect && term.hasSelection()) copyOut(id, term.getSelection(), 'select');
    }, 180);
  });
  // OSC 52: remote apps (Claude Code over SSH, tmux, nvim) copy this way. Write only; reading never (termcopy.ts).
  term.parser.registerOscHandler(52, (data) => {
    const text = parseOsc52(data);
    if (text) copyOut(id, text, 'osc52');
    return true;
  });
  // Shift hint: if the app owns the mouse (opencode, Codex, Claude Code…), dragging doesn't select in xterm.
  // Checked in the capture phase: with the mouse enabled xterm keeps the event.
  // Right click: with the mouse enabled xterm clears the selection on press, before `contextmenu` (measured with
  // opencode: Shift+drag and right click didn't copy). The selection is saved here for the menu.
  // Right click with the mouse enabled: xterm sends it to the app and `contextmenu` also fires. Claude Code pastes
  // by itself when it gets it and Orchestra pasted again (text pasted twice). If Orchestra handles it, the app
  // doesn't see it (termcopy.ts: rightClickOwner); nor the movement with the right button held.
  let rightSel = '';
  let rightHeld = false;
  el.addEventListener('mousedown', (down) => {
    if (down.button === 2) {
      rightSel = term.hasSelection() ? term.getSelection() : '';
      const tracking = term.modes.mouseTrackingMode;
      if (tracking !== 'none' && !down.shiftKey && rightClickOwner(opts.rightClick, tracking, false) === 'orchestra') {
        rightHeld = true;
        window.addEventListener('mouseup', () => { rightHeld = false; }, { capture: true, once: true });
        down.stopPropagation(); // xterm doesn't report it to the app
        down.preventDefault();
        term.focus(); // what xterm did on press
      }
      return;
    }
    if (down.button !== 0 || shiftHinted) return;
    const tracking = term.modes.mouseTrackingMode;
    if (tracking === 'none') return;
    window.addEventListener('mouseup', (up) => {
      const movedPx = Math.hypot(up.clientX - down.clientX, up.clientY - down.clientY);
      if (shouldHintShift({ tracking, shift: down.shiftKey, movedPx, hasSelection: term.hasSelection(), alreadyHinted: shiftHinted })) {
        shiftHinted = true;
        hooks.onShiftHint?.(id);
      }
    }, { capture: true, once: true });
  }, true);
  term.attachCustomKeyEventHandler((ev) => {
    if (ev.type !== 'keydown') return true;
    // Copy: Ctrl+C with a selection or Ctrl+Shift+C. Ctrl+C without a selection goes to the terminal (interrupt).
    const c = ctrlCAction(ev, term.hasSelection());
    if (c === 'copy') {
      copyOut(id, term.getSelection(), 'key');
      term.clearSelection();
      return false;
    }
    if (c === 'nothing') {
      if (term.modes.mouseTrackingMode !== 'none' && !shiftHinted) { shiftHinted = true; hooks.onShiftHint?.(id); }
      return false;
    }
    // Paste: we let the browser fire the `paste` event (xterm does bracketed paste).
    if (ev.ctrlKey && !ev.altKey && ev.code === 'KeyV') return false;
    if (hooks.onShortcut(ev, id)) return false;
    return true;
  });
  el.addEventListener('mousemove', (mv) => { if (rightHeld && (mv.buttons & 2)) mv.stopPropagation(); }, true);
  el.addEventListener('contextmenu', (ev) => {
    ev.preventDefault();
    const sel = term.hasSelection() ? term.getSelection() : rightSel;
    rightSel = '';
    const action = rightClickAction(opts.rightClick, sel.length > 0);
    if (action === 'none') return;
    if (action === 'copy') {
      copyOut(id, sel, 'menu');
      term.clearSelection();
    } else {
      void navigator.clipboard.readText().then((t) => {
        if (t) term.paste(t);
        else hooks.onImagePaste?.(id, { hasText: false });
      }).catch(() => {});
    }
  });
  // Ctrl+V: the browser fires `paste` on xterm's textarea. We listen BEFORE (capture phase on the container):
  // if there is no text but there is an image, image paste handles it and xterm sees nothing.
  el.addEventListener('paste', (ev) => {
    const cd = ev.clipboardData;
    if (!cd || cd.getData('text/plain')) return;
    const hasImage = Array.from(cd.items).some((i) => i.kind === 'file' && i.type.startsWith('image/'));
    if (hooks.onImagePaste?.(id, { hasText: false, hasImage })) {
      ev.preventDefault();
      ev.stopPropagation();
    }
  }, true);
  // Files dropped from Explorer: passed to Rust through WebView2 (only there are real paths available) and they come back as
  // the `orchestra-file-drop` event. Internal drags (application/x-orchestra-* types) are left alone.
  const dropMark = (on: boolean) => { el.style.outline = on ? '2px dashed var(--accent, #6cb2ff)' : ''; el.style.outlineOffset = on ? '-3px' : ''; };
  el.addEventListener('dragover', (ev) => {
    if (!externalFiles(ev)) return;
    ev.preventDefault();
    if (ev.dataTransfer) ev.dataTransfer.dropEffect = 'copy';
    dropMark(true);
  });
  el.addEventListener('dragleave', () => dropMark(false));
  el.addEventListener('drop', (ev) => {
    dropMark(false);
    if (!externalFiles(ev) || !ev.dataTransfer?.files.length) return;
    ev.preventDefault();
    ev.stopPropagation();
    const wv = webview2();
    if (wv?.postMessageWithAdditionalObjects) wv.postMessageWithAdditionalObjects(`orchestra-drop:${id}`, ev.dataTransfer.files);
    else hooks.onDropUnavailable?.();
  });
  entries.set(id, entry);
  return entry;
}

/** Creates the pane's xterm if it doesn't exist. Returns true if it's new (it has to be launched). */
export function ensure(pane: Pane): boolean {
  if (entries.has(pane.id)) return false;
  create(pane.id);
  launches.open(pane.id);
  return true;
}

/** Real launch arguments: in a PowerShell without its own arguments, the prompt's folder report is added (gitinfo.ts). */
function spawnArgs(pane: Pane): string[] {
  const args = withCwdTracking(pane.spec, hooks.trackFolder?.() ?? false, pane.kind).args;
  return hooks.launchArgs ? hooks.launchArgs(pane, args) : args;
}

/** Launch preparations (`beforeSpawn` hook): a failure is ignored, the pane launches anyway. */
async function prepareSpawn(pane: Pane): Promise<void> {
  try { await hooks.beforeSpawn?.(pane); } catch { /* the hook reports on its own */ }
}

/** OSC 9;9;<path> (PowerShell/ConEmu) and OSC 7 file://… (bash, zsh): the shell says which folder it is in. */
function registerCwdOsc(term: Terminal, id: string): void {
  const emit = (p: string | null) => { if (p) hooks.onCwd?.(id, p); return !!p; };
  term.parser.registerOscHandler(9, (data) => emit(parseOsc9(data)));
  term.parser.registerOscHandler(7, (data) => emit(parseOsc7(data)));
}

/** Claude on SSH hosts (remoteclaude.ts): OSC 7501 / 7502 go to the store, which decides whether the pane takes part.
 *  Both are consumed (xterm paints nothing for them anyway). ConPTY's win32-input-mode is tracked to know how to answer. */
function registerClaudeOsc(term: Terminal, entry: Entry): void {
  term.parser.registerOscHandler(7501, (data) => { hooks.onProgramStatus?.(entry.id, data, entry.win32Input); return true; });
  term.parser.registerOscHandler(7502, (data) => { hooks.onClaudeBar?.(entry.id, data); return true; });
  const mode = (on: boolean) => (params: (number | number[])[]) => {
    if (params.some((p) => p === 9001)) entry.win32Input = on;
    return false; // xterm keeps handling the other private modes of the same sequence
  };
  term.parser.registerCsiHandler({ prefix: '?', final: 'h' }, mode(true));
  term.parser.registerCsiHandler({ prefix: '?', final: 'l' }, mode(false));
}

/** Real launch environment: computed on every start or restart, never saved in the spec. */
function envOf(pane: Pane): Record<string, string> | undefined {
  return hooks.spawnEnv ? hooks.spawnEnv(pane) : pane.spec.env;
}

/** The remote Claude part of this launch (only for a pane with `remote`): the hook's copy with the agent variables, or the spec's. */
function remoteOf(pane: Pane): RemoteClaudeSpawn | undefined {
  if (!pane.remote) return undefined;
  return hooks.remoteSpawn ? hooks.remoteSpawn(pane) : pane.spec.remoteClaude;
}

/**
 * One launch attempt of the pane (panelaunch.ts `runLaunch`): every step after an await goes on only while this attempt still
 * owns the pane, Rust gets the attempt's launch id (an obsolete one is refused there too), and the attempt ends in one outcome
 * with the pane's state settled. `banner` = a restart (the line written above the new process).
 */
async function start(pane: Pane, lifeId: number | undefined, banner: string | undefined, proceed?: () => boolean): Promise<LaunchOutcome> {
  const entry = entries.get(pane.id);
  // With `proceed` the attempt may still decline: it only reserves now and begins (superseding anything pending) once its
  // preparations and `proceed` pass. Without it, it begins now and the pane shows "starting" while it prepares.
  const from = !entry ? null : proceed ? launches.reserve(pane.id, lifeId) : launches.begin(pane.id, lifeId);
  if (!entry || !from) return { kind: 'cancelled', launch: null, reason: 'closed' };
  const id = pane.id;
  return runLaunch(launches, id, from, {
    starting: () => {
      if (banner !== undefined) {
        entry.term.write(`\r\n\x1b[2m${banner}\x1b[0m\r\n`);
        entry.md?.reset(); // new process: SGR state from scratch
      }
      hooks.onOutput(id, false);
    },
    prepare: () => prepareSpawn(pane),
    proceed,
    spawn: async (l) => {
      await be.ptySpawn({
        id, program: pane.spec.program, args: spawnArgs(pane), cwd: pane.spec.cwd, env: envOf(pane),
        cols: entry.term.cols, rows: entry.term.rows, remoteClaude: remoteOf(pane),
      }, l);
    },
    attach: (l) => attach(entry, l),
    retire: (l) => { void be.ptyKill(id, l); }, // only that launch's process (or an older one), never a newer one
    running: () => hooks.onState(id, 'running'),
    exited: (code) => hooks.onState(id, 'exited', code),
    failed: (error, settle) => {
      entry.term.write(`\x1b[31m${error}\x1b[0m\r\n`);
      if (hooks.onLaunchFailed) hooks.onLaunchFailed(id, settle, error);
      else hooks.onState(id, settle.kind, settle.kind === 'exited' ? settle.code : undefined);
    },
  });
}

/** Launches the process with the size already fitted to the pane. `lifeId`: the life `ensure` created (PaneView passes it; a
 *  pane disposed and created again before this runs is not launched by the old mount). Never rejects. */
export function launch(pane: Pane, lifeId?: number): Promise<LaunchOutcome> {
  return start(pane, lifeId, undefined);
}

/** Raw output listener (set by port forwarding to look for "Local: http://localhost:5173/"). */
let outputTap: ((id: string, b: Uint8Array) => void) | null = null;
export function setOutputTap(fn: ((id: string, b: Uint8Array) => void) | null): void { outputTap = fn; }

async function attach(entry: Entry, launch: LaunchId): Promise<number | null> {
  let seen = false;
  return be.ptyAttach(entry.id, (b) => {
    // Output of a process that was replaced, still queued in the window: dropped (it would credit the new launch).
    if (!launches.shows(entry.id, launch) || entries.get(entry.id) !== entry) return;
    if (!seen) { seen = true; hooks.onOutput(entry.id, true); }
    hooks.onActivity?.(entry.id);
    const pal = hooks.mdColors?.(entry.id) ?? null;
    if (pal && !entry.md) {
      entry.md = new MdColorizer();
      entry.term.options.theme = themeFor(entry); // the markdown slots take the theme colors
    }
    entry.term.write(entry.md ? entry.md.feed(b, pal) : b);
    outputTap?.(entry.id, b);
    if (hooks.watchChunks?.(entry.id)) hooks.onChunk?.(entry.id, b);
  }, launch);
}

/**
 * Relaunches the same pane (its process ended, or it is replaced: account switch, new conversation). `banner` = local caption
 * instead of "── restarted ──" (automatic reconnection). Resolves with the outcome, never rejects: `failed` means nothing new
 * runs (the pane already shows what it has instead). A pane without a terminal (closed, or never mounted) is NOT created here:
 * `cancelled: closed`. `proceed`: asked synchronously after the preparations, right before the new process replaces the old
 * one; false = `cancelled: declined`, nothing changed. `lifeId`: as in `launch`, for callers that awaited something first.
 */
export function restart(pane: Pane, banner?: string, proceed?: () => boolean, lifeId?: number): Promise<LaunchOutcome> {
  return start(pane, lifeId, banner ?? '── restarted ──', proceed);
}

/** Stops the pane's process on purpose (sleep, a sign-out): a launch still pending never spawns or attaches, and the process
 *  is killed. With nothing of the pane running any more, it is settled as exited now (it never stays "starting"); otherwise
 *  the exit of the process being killed settles it. Resolves once Rust has killed it. */
export async function stop(id: string): Promise<void> {
  const before = launches.phase(id);
  const upto = launches.stop(id);
  if (before === 'launching' && launches.phase(id) !== 'live' && entries.has(id)) hooks.onState(id, 'exited', -1);
  const killed = await be.ptyKill(id, upto);
  // Rust had no live process to kill, yet the window still counts one (it was replaced or failed without an exit event):
  // settled now, so a sleeping pane never stays "starting" and can be woken.
  if (!killed && entries.has(id) && launches.markGone(id, upto)) hooks.onState(id, 'exited', -1);
}
function acquireWebgl(e: Entry, retry = false): void {
  if (e.webgl || webglCount >= MAX_WEBGL) return;
  clearTimeout(e.glTimer); e.glTimer = undefined;
  try {
    const w = new WebglAddon();
    w.onContextLoss(() => {
      w.dispose();
      if (e.webgl !== w) return;
      e.webgl = undefined; webglCount--;
      scheduleWebgl(e); // without this the pane stayed on the DOM renderer (much more expensive) until remounted
    });
    e.term.loadAddon(w);
    e.webgl = w;
    webglCount++;
    e.glRetry = webglOk(e.glRetry, Date.now());
    if (retry) e.term.refresh(0, e.term.rows - 1); // mount() already repaints; a retry doesn't
  } catch { scheduleWebgl(e); /* DOM renderer for now; it is retried */ }
}
/** Count of retries done (for measuring and for the CDP tests). */
let webglRetries = 0;
function scheduleWebgl(e: Entry): void {
  clearTimeout(e.glTimer);
  const r = webglLost(e.glRetry, Date.now());
  e.glRetry = r.state;
  e.glTimer = window.setTimeout(() => {
    e.glTimer = undefined;
    if (!frameOwns(e, entries.get(e.id))) return; // when remounted, mount() asks for it
    webglRetries++;
    acquireWebgl(e, true);
  }, r.delayMs);
}
/** Panes with WebGL / mounted / retries done: read by the CDP measurement (`window.__orchWebgl()`). */
export function webglStats(): { webgl: number; mounted: number; retries: number } {
  let webgl = 0, mounted = 0;
  for (const e of entries.values()) { if (e.webgl) webgl++; if (e.mounted) mounted++; }
  return { webgl, mounted, retries: webglRetries };
}
(globalThis as { __orchWebgl?: () => unknown }).__orchWebgl = webglStats;
function releaseWebgl(e: Entry): void {
  clearTimeout(e.glTimer); e.glTimer = undefined;
  if (!e.webgl) return;
  try { e.webgl.dispose(); } catch { /* already released */ }
  e.webgl = undefined;
  webglCount--;
}

export function fitNow(id: string): void {
  const e = entries.get(id);
  if (!e || !e.mounted || !e.el.isConnected || e.el.clientWidth < 20 || e.el.clientHeight < 20) return;
  try { e.fit.fit(); } catch { return; }
  const { cols, rows } = e.term;
  if (cols !== e.lastCols || rows !== e.lastRows) {
    e.lastCols = cols; e.lastRows = rows;
    clearTimeout(e.resizeTimer);
    e.resizeTimer = window.setTimeout(() => be.ptyResize(id, cols, rows), 50);
  }
}

/** Hangs the xterm DOM in the pane's container. */
export function mount(id: string, container: HTMLElement): void {
  const e = entries.get(id);
  if (!e) return;
  container.appendChild(e.el);
  e.mounted = true;
  requestAnimationFrame(() => {
    if (!frameOwns(e, entries.get(id))) return; // unmounted (or replaced) before this frame: no WebGL for a stashed terminal
    fitNow(id);
    acquireWebgl(e);
    e.term.refresh(0, e.term.rows - 1);
  });
}

export function unmount(id: string): void {
  const e = entries.get(id);
  if (!e) return;
  e.mounted = false;
  releaseWebgl(e);
  getStash().appendChild(e.el);
}

export function focus(id: string): void { entries.get(id)?.term.focus(); }

/** Disposes the pane's terminal and closes its process. Any launch still pending for it never spawns (Rust refuses it too).
 *  Resolves once Rust has closed it (Group K sequences server-side cleanup after this). */
export function dispose(id: string): Promise<void> {
  const upto = launches.close(id);
  const e = entries.get(id);
  if (e) {
    e.mounted = false; // a mount frame or a WebGL retry still pending must not act on it
    releaseWebgl(e);
    e.term.dispose();
    e.el.remove();
    entries.delete(id);
  }
  return be.ptyClose(id, upto);
}

/** Are the xterms on a glass background? */
export function currentGlass(): boolean { return !!opts.glass; }

export function setFontSize(size: number): void {
  applyOptions({ ...opts, fontSize: size });
}

/** Applies the options to every open terminal (and to the ones created later) and refits their size. */
export function applyOptions(o: TermOptions): void {
  const themeChanged = o.theme !== opts.theme; // themeOf() always returns the same object per theme
  const mdChanged = mdOwnKey(o.mdColors) !== mdOwnKey(opts.mdColors); // custom markdown colors
  const glassChanged = !!o.glass !== !!opts.glass;
  opts = o;
  // A bundled font not loaded yet: the terminals keep their font until it is, then this runs again with the latest options.
  const pending = fontPending(o.fontFamily);
  if (pending) void loadTermFont(o.fontFamily).then(() => { if (opts.fontFamily === o.fontFamily) applyOptions(opts); });
  for (const e of entries.values()) {
    const t = e.term.options;
    if (!pending && t.fontFamily !== o.fontFamily) t.fontFamily = o.fontFamily;
    if (t.fontSize !== o.fontSize) t.fontSize = o.fontSize;
    if (t.lineHeight !== o.lineHeight) t.lineHeight = o.lineHeight;
    if (t.letterSpacing !== o.letterSpacing) t.letterSpacing = o.letterSpacing;
    if (t.cursorStyle !== o.cursorStyle) t.cursorStyle = o.cursorStyle;
    if (t.cursorBlink !== o.cursorBlink) t.cursorBlink = o.cursorBlink;
    if (t.scrollback !== o.scrollback) t.scrollback = o.scrollback;
    if (glassChanged) t.allowTransparency = !!o.glass;
    // The markdown slots too (theme or custom colors): xterm repaints what's already written.
    if (themeChanged || glassChanged || (mdChanged && e.md)) t.theme = themeFor(e, o.theme, o.mdColors, !!o.glass);
    fitNow(e.id);
  }
}

export function findNext(id: string, q: string, back = false): boolean {
  const e = entries.get(id);
  if (!e || !q) return false;
  const o = { decorations: { matchBackground: '#f5b94255', activeMatchBackground: '#f5b942', matchOverviewRuler: '#f5b942', activeMatchColorOverviewRuler: '#f5b942' } };
  return back ? e.search.findPrevious(q, o) : e.search.findNext(q, o);
}
export function clearSearch(id: string): void { entries.get(id)?.search.clearDecorations(); }
export function paste(id: string, text: string): void { entries.get(id)?.term.paste(text); }
export function selection(id: string): string { return entries.get(id)?.term.getSelection() ?? ''; }

/**
 * Writes an Orchestra line of its own (dim green) to the terminal, on screen only: it NEVER reaches the PTY.
 * If the cursor is mid-line (the remote prompt already drawn), the line goes ABOVE and the prompt is redrawn
 * below (without its colors) with the cursor where it was: so no split prompt is left.
 */
export function noteAbove(id: string, text: string): void {
  const e = entries.get(id);
  if (!e) return;
  const note = `\x1b[32;2m${text}\x1b[0m`;
  const buf = e.term.buffer.active;
  const x = buf.cursorX;
  if (x === 0) { e.term.write(`${note}\r\n`); return; }
  const line = buf.getLine(buf.baseY + buf.cursorY)?.translateToString(true) ?? '';
  e.term.write(`\r\x1b[2K${note}\r\n${line}\x1b[${x + 1}G`);
}
