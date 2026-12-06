// Registro de terminales xterm.js. Cada panel tiene UNA instancia de xterm que vive
// aunque el panel se desmonte (cambio de espacio, maximizar...): solo se reparenta su DOM.
import { Terminal } from '@xterm/xterm';
import type { ITheme } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { SearchAddon } from '@xterm/addon-search';
import { WebLinksAddon } from '@xterm/addon-web-links';
import { Unicode11Addon } from '@xterm/addon-unicode11';
import { WebglAddon } from '@xterm/addon-webgl';
import '@xterm/xterm/css/xterm.css';
import * as be from './backend.ts';
import type { Pane } from './model.ts';
import { DEFAULTS, fontStack } from './settings.ts';
import { themeOf } from './themes.ts';
import { clearBackground } from './glass.ts';
import type { TermTheme } from './themes.ts';
import { parseOsc7, parseOsc9, withCwdTracking } from './gitinfo.ts';
import { copiedCount, ctrlCAction, isDuplicateCopy, parseOsc52, rightClickAction, rightClickOwner, shouldHintShift, type CopyMark } from './termcopy.ts';
import { MdColorizer, mdOwnKey, mdTermTheme } from './mdcolor.ts';
import type { ClaudeMdColors } from './settings.ts';
import type { MdPalette } from './mdcolor.ts';
import { freshRetry, webglLost, webglOk } from './webglretry.ts';
import type { WebglRetryState } from './webglretry.ts';

export interface TermHooks {
  /** La shell avisa de su carpeta (OSC 9;9 o OSC 7); ya validada. */
  onCwd?(id: string, cwd: string): void;
  /** ¿Añadir a los paneles de PowerShell el aviso de carpeta en el prompt? (ajuste «Track folder»). */
  trackFolder?(): boolean;
  onTitle(id: string, title: string): void;
  onState(id: string, state: 'running' | 'exited', code?: number): void;
  onBell(id: string): void;
  /** `false` al lanzar o relanzar el proceso; `true` cuando llega su primera salida (para el aviso «conectando…»). */
  onOutput(id: string, seen: boolean): void;
  /** Devuelve true si la tecla es un atajo de la app (no se envía al terminal). */
  onShortcut(ev: KeyboardEvent, id: string): boolean;
  /** Entrada del usuario (teclado, pegar) que va al PTY, antes de enviarla. Lo que escribe la app con `ptyWrite` no pasa por aquí. */
  onInput?(id: string, data: string): void;
  /** Pegado SIN texto (Ctrl+V o clic derecho): devuelve true si lo gestiona el pegado de imágenes (ver imagepaste.ts). */
  onImagePaste?(id: string, clip: { hasText: boolean; hasImage?: boolean }): boolean;
  /** Se soltaron archivos pero no hay puente de WebView2 (navegador de pruebas). */
  onDropUnavailable?(): void;
  /** Resultado de copiar al portapapeles (Ctrl+C, clic derecho, copiar al seleccionar u OSC 52), para el aviso. */
  onCopy?(id: string, r: CopyResult): void;
  /** La app del panel tiene el ratón y se arrastró sin Mayús (no hay selección): pista «mantén Mayús». */
  onShiftHint?(id: string): void;
  /** Colores del markdown de Claude para la salida de ese panel, o null (no es de Claude o el ajuste está apagado). */
  mdColors?(id: string): MdPalette | null;
  /** Entorno con el que se lanza el proceso: el del spec más las variables propias de los agentes, con los ajustes de AHORA (agentenv.ts). */
  spawnEnv?(pane: Pane): Record<string, string> | undefined;
  /** Argumentos con los ajustes de AHORA (p. ej. el bypass de Claude, claudelaunch.ts); nunca se guardan en el spec. */
  launchArgs?(pane: Pane, args: string[]): string[];
  /** Justo antes de lanzar o relanzar el proceso (p. ej. marcar la carpeta de confianza de Claude). Nunca debe impedir el lanzamiento. */
  beforeSpawn?(pane: Pane): Promise<void>;
}

export type CopyVia = 'key' | 'menu' | 'select' | 'osc52';
export type CopyResult = { ok: true; chars: number; via: CopyVia } | { ok: false; error: string; via: CopyVia };

/** Copia y avisa SIEMPRE del resultado (antes `navigator.clipboard.writeText` sin .catch: los fallos se perdían). */
function copyOut(id: string, text: string, via: CopyVia): void {
  if (!text) return;
  // Una acción de copiar = una escritura y un aviso: el mismo texto del mismo panel repetido enseguida no se repite.
  const mark: CopyMark = { id, text, at: Date.now() };
  if (isDuplicateCopy(lastCopy, mark)) return;
  lastCopy = mark;
  be.copyText(text).then(
    () => hooks.onCopy?.(id, { ok: true, chars: copiedCount(text), via }),
    (e) => {
      if (lastCopy === mark) lastCopy = null; // falló: un reintento inmediato no es un duplicado
      hooks.onCopy?.(id, { ok: false, error: e instanceof Error ? e.message : String(e), via });
    },
  );
}
/** Última copia pedida (para no repetirla; ver isDuplicateCopy). */
let lastCopy: CopyMark | null = null;

/** Pista de Mayús: una vez por sesión de la app. */
let shiftHinted = false;

/** WebView2: `postMessageWithAdditionalObjects` entrega a Rust los archivos soltados con su ruta real (clipimg.rs). */
interface WebView2Bridge { postMessageWithAdditionalObjects?(msg: unknown, objs: FileList): void }
const webview2 = (): WebView2Bridge | undefined =>
  (globalThis as { chrome?: { webview?: WebView2Bridge } }).chrome?.webview;

/** ¿Arrastran archivos de fuera (Explorador)? Los arrastres internos (paneles, hosts, cuentas) llevan tipos propios. */
function externalFiles(ev: DragEvent): boolean {
  const t = ev.dataTransfer?.types ?? [];
  return t.includes('Files') && !t.some((x) => x.startsWith('application/x-orchestra-'));
}

/** Opciones ya resueltas (lista CSS de fuentes y tema completo): las construye el store a partir de los ajustes. */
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
  /** Colores propios del markdown de Claude (null = automático según el tema). */
  mdColors?: ClaudeMdColors;
  /** Ventana translúcida (glass.ts): fondo del xterm sin pintar y allowTransparency. */
  glass?: boolean;
}

interface Entry {
  id: string;
  term: Terminal;
  fit: FitAddon;
  search: SearchAddon;
  el: HTMLDivElement;
  webgl?: WebglAddon;
  /** Reintento de WebGL tras perder el contexto (ver webglretry.ts). */
  glRetry: WebglRetryState;
  glTimer?: number;
  mounted: boolean;
  lastCols: number;
  lastRows: number;
  resizeTimer?: number;
  /** Reescritor del markdown de Claude (se crea con la primera salida que lo necesita; ver mdcolor.ts). */
  md?: MdColorizer;
}

const entries = new Map<string, Entry>();

/** Tema de xterm de un panel: con el reescritor del markdown activo lleva sus ranuras de 256 colores (ver mdcolor.ts). */
function themeFor(e: Pick<Entry, 'md'>, theme: TermTheme = opts.theme, own: ClaudeMdColors | undefined = opts.mdColors, glass = !!opts.glass): ITheme {
  const t: ITheme = e.md ? { ...mdTermTheme(theme, own) } : { ...theme };
  if (glass) t.background = clearBackground(theme.background); // lo pinta `.body` del panel, con el alfa de la ventana
  return t;
}
let hooks: TermHooks;
const MAX_WEBGL = 12; // WebView2/Chromium admite ~16 contextos WebGL a la vez
let webglCount = 0;

/** Tema y fuente de siempre (los ajustes por defecto). */
export const termTheme: TermTheme = themeOf(DEFAULTS.theme);
export const FONT_FAMILY = fontStack(DEFAULTS.fontFamily);

let opts: TermOptions = {
  fontFamily: FONT_FAMILY, fontSize: DEFAULTS.fontSize, lineHeight: DEFAULTS.lineHeight, letterSpacing: DEFAULTS.letterSpacing,
  cursorStyle: DEFAULTS.cursorStyle, cursorBlink: DEFAULTS.cursorBlink, scrollback: DEFAULTS.scrollback,
  theme: termTheme, copyOnSelect: DEFAULTS.copyOnSelect, rightClick: DEFAULTS.rightClick, bell: DEFAULTS.bell,
};

export function initTerminals(h: TermHooks, o: TermOptions): void {
  hooks = h;
  opts = o;
  void be.onPtyExit((id, code) => {
    const e = entries.get(id);
    if (!e) return;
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

/** Últimas líneas con texto del terminal, tras vaciar la cola de escritura de xterm (sirve para ver cómo terminó ssh). */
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

function create(id: string): Entry {
  const term = new Terminal({
    fontFamily: opts.fontFamily,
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
  const uni = new Unicode11Addon();
  term.loadAddon(uni);
  term.unicode.activeVersion = '11';

  const el = document.createElement('div');
  el.className = 'term-host';
  el.style.cssText = 'width:100%;height:100%';
  getStash().appendChild(el);
  term.open(el);

  const entry: Entry = { id, term, fit, search, el, glRetry: freshRetry(), mounted: false, lastCols: 0, lastRows: 0 };

  term.onData((d) => { hooks.onInput?.(id, d); be.ptyWrite(id, d); });
  // Ratón en codificación antigua (X10, sin 1006): xterm lo entrega por onBinary, un carácter por byte. Sin esto la app
  // no recibía el ratón. Va tal cual a ptyWrite: los bytes < 0x80 (columnas y filas hasta la 95) llegan exactos; los
  // mayores salen como UTF-8 (como el modo 1005), que es lo único que admite la entrada de ConPTY. No es texto del usuario.
  term.onBinary((d) => be.ptyWrite(id, d));
  term.onTitleChange((t) => hooks.onTitle(id, t));
  term.onBell(() => { if (opts.bell === 'flash') hooks.onBell(id); });
  registerCwdOsc(term, id);
  // Copiar al seleccionar: se espera a que el usuario suelte (la selección cambia en cada movimiento del ratón).
  let selTimer: number | undefined;
  term.onSelectionChange(() => {
    if (!opts.copyOnSelect) return;
    clearTimeout(selTimer);
    selTimer = window.setTimeout(() => {
      if (opts.copyOnSelect && term.hasSelection()) copyOut(id, term.getSelection(), 'select');
    }, 180);
  });
  // OSC 52: las apps remotas (Claude Code por SSH, tmux, nvim) copian así. Solo escritura; la lectura nunca (termcopy.ts).
  term.parser.registerOscHandler(52, (data) => {
    const text = parseOsc52(data);
    if (text) copyOut(id, text, 'osc52');
    return true;
  });
  // Pista de Mayús: si la app tiene el ratón (opencode, Codex, Claude Code…), arrastrar no selecciona en xterm.
  // Se mira en captura: con el ratón activado xterm se queda el evento.
  // Clic derecho: con el ratón activado xterm borra la selección al pulsar, antes de `contextmenu` (medido con
  // opencode: Mayús+arrastrar y clic derecho no copiaba). Se guarda aquí la selección para el menú.
  // Clic derecho con el ratón activado: xterm se lo manda a la app y además salta `contextmenu`. Claude Code pega
  // por su cuenta al recibirlo y Orchestra pegaba otra vez (texto pegado dos veces). Si lo atiende Orchestra, la app
  // no lo ve (termcopy.ts: rightClickOwner); tampoco el movimiento con el botón derecho pulsado.
  let rightSel = '';
  let rightHeld = false;
  el.addEventListener('mousedown', (down) => {
    if (down.button === 2) {
      rightSel = term.hasSelection() ? term.getSelection() : '';
      const tracking = term.modes.mouseTrackingMode;
      if (tracking !== 'none' && !down.shiftKey && rightClickOwner(opts.rightClick, tracking, false) === 'orchestra') {
        rightHeld = true;
        window.addEventListener('mouseup', () => { rightHeld = false; }, { capture: true, once: true });
        down.stopPropagation(); // xterm no lo informa a la app
        down.preventDefault();
        term.focus(); // lo que hacía xterm al pulsar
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
    // Copiar: Ctrl+C con selección o Ctrl+Mayús+C. Ctrl+C sin selección va al terminal (interrumpir).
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
    // Pegar: dejamos que el navegador dispare el evento `paste` (xterm hace bracketed paste).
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
  // Ctrl+V: el navegador dispara `paste` en el textarea de xterm. Se escucha ANTES (fase de captura en el contenedor):
  // si no hay texto pero sí imagen, lo gestiona el pegado de imágenes y xterm no ve nada.
  el.addEventListener('paste', (ev) => {
    const cd = ev.clipboardData;
    if (!cd || cd.getData('text/plain')) return;
    const hasImage = Array.from(cd.items).some((i) => i.kind === 'file' && i.type.startsWith('image/'));
    if (hooks.onImagePaste?.(id, { hasText: false, hasImage })) {
      ev.preventDefault();
      ev.stopPropagation();
    }
  }, true);
  // Archivos soltados desde el Explorador: se pasan a Rust por WebView2 (solo ahí hay rutas reales) y vuelven como
  // evento `orchestra-file-drop`. El arrastre interno (tipos application/x-orchestra-*) no se toca.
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

/** Crea el xterm del panel si no existe. Devuelve true si es nuevo (hay que lanzarlo). */
export function ensure(pane: Pane): boolean {
  if (entries.has(pane.id)) return false;
  create(pane.id);
  return true;
}

/** Argumentos reales de lanzamiento: en un PowerShell sin argumentos propios se añade el aviso de carpeta del prompt (gitinfo.ts). */
function spawnArgs(pane: Pane): string[] {
  const args = withCwdTracking(pane.spec, hooks.trackFolder?.() ?? false, pane.kind).args;
  return hooks.launchArgs ? hooks.launchArgs(pane, args) : args;
}

/** Preparativos de lanzamiento (hook `beforeSpawn`): un fallo se ignora, el panel se lanza igual. */
async function prepareSpawn(pane: Pane): Promise<void> {
  try { await hooks.beforeSpawn?.(pane); } catch { /* el hook avisa por su cuenta */ }
}

/** OSC 9;9;<ruta> (PowerShell/ConEmu) y OSC 7 file://… (bash, zsh): la shell dice en qué carpeta está. */
function registerCwdOsc(term: Terminal, id: string): void {
  const emit = (p: string | null) => { if (p) hooks.onCwd?.(id, p); return !!p; };
  term.parser.registerOscHandler(9, (data) => emit(parseOsc9(data)));
  term.parser.registerOscHandler(7, (data) => emit(parseOsc7(data)));
}

/** Entorno real de lanzamiento: se calcula en cada arranque o reinicio, nunca se guarda en el spec. */
function envOf(pane: Pane): Record<string, string> | undefined {
  return hooks.spawnEnv ? hooks.spawnEnv(pane) : pane.spec.env;
}

/** Lanza el proceso con el tamaño ya ajustado al panel. */
export async function launch(pane: Pane): Promise<void> {
  const entry = entries.get(pane.id);
  if (!entry) return;
  try {
    hooks.onOutput(pane.id, false);
    await prepareSpawn(pane);
    await be.ptySpawn({
      id: pane.id, program: pane.spec.program, args: spawnArgs(pane),
      cwd: pane.spec.cwd, env: envOf(pane),
      cols: entry.term.cols, rows: entry.term.rows,
    });
    await attach(entry);
    hooks.onState(pane.id, 'running');
  } catch (err) {
    entry.term.write(`[31m${String(err)}[0m
`);
    hooks.onState(pane.id, 'exited', -1);
  }
}

/** Oyente de la salida en bruto (lo pone el reenvío de puertos para buscar «Local: http://localhost:5173/»). */
let outputTap: ((id: string, b: Uint8Array) => void) | null = null;
export function setOutputTap(fn: ((id: string, b: Uint8Array) => void) | null): void { outputTap = fn; }

async function attach(entry: Entry): Promise<void> {
  let seen = false;
  const code = await be.ptyAttach(entry.id, (b) => {
    if (!seen) { seen = true; hooks.onOutput(entry.id, true); }
    const pal = hooks.mdColors?.(entry.id) ?? null;
    if (pal && !entry.md) {
      entry.md = new MdColorizer();
      entry.term.options.theme = themeFor(entry); // las ranuras del markdown toman los colores del tema
    }
    entry.term.write(entry.md ? entry.md.feed(b, pal) : b);
    outputTap?.(entry.id, b);
  });
  if (code !== null && code !== undefined) hooks.onState(entry.id, 'exited', code);
}

/** Relanza el mismo panel tras terminar su proceso. `banner` = rótulo local en lugar de «── restarted ──» (reconexión automática). */
export async function restart(pane: Pane, banner?: string): Promise<void> {
  const e = entries.get(pane.id);
  if (!e) { ensure(pane); return launch(pane); }
  e.term.write(`\r\n\x1b[2m${banner ?? '── restarted ──'}\x1b[0m\r\n`);
  e.md?.reset(); // proceso nuevo: estado SGR desde cero
  hooks.onOutput(pane.id, false);
  await prepareSpawn(pane);
  await be.ptySpawn({
    id: pane.id, program: pane.spec.program, args: spawnArgs(pane), cwd: pane.spec.cwd,
    env: envOf(pane), cols: e.term.cols, rows: e.term.rows,
  });
  await attach(e);
  hooks.onState(pane.id, 'running');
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
      scheduleWebgl(e); // sin esto el panel se quedaba en el renderizador DOM (mucho más caro) hasta volver a montarlo
    });
    e.term.loadAddon(w);
    e.webgl = w;
    webglCount++;
    e.glRetry = webglOk(e.glRetry, Date.now());
    if (retry) e.term.refresh(0, e.term.rows - 1); // mount() ya repinta; un reintento no
  } catch { scheduleWebgl(e); /* de momento, renderizador DOM; se reintenta */ }
}
/** Contador de reintentos hechos (para medir y para las pruebas por CDP). */
let webglRetries = 0;
function scheduleWebgl(e: Entry): void {
  clearTimeout(e.glTimer);
  const r = webglLost(e.glRetry, Date.now());
  e.glRetry = r.state;
  e.glTimer = window.setTimeout(() => {
    e.glTimer = undefined;
    if (!e.mounted || !entries.has(e.id)) return; // al volver a montarse lo pide mount()
    webglRetries++;
    acquireWebgl(e, true);
  }, r.delayMs);
}
/** Paneles con WebGL / montados / reintentos hechos: lo lee la medida por CDP (`window.__orchWebgl()`). */
export function webglStats(): { webgl: number; mounted: number; retries: number } {
  let webgl = 0, mounted = 0;
  for (const e of entries.values()) { if (e.webgl) webgl++; if (e.mounted) mounted++; }
  return { webgl, mounted, retries: webglRetries };
}
(globalThis as { __orchWebgl?: () => unknown }).__orchWebgl = webglStats;
function releaseWebgl(e: Entry): void {
  clearTimeout(e.glTimer); e.glTimer = undefined;
  if (!e.webgl) return;
  try { e.webgl.dispose(); } catch { /* ya liberado */ }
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

/** Cuelga el DOM del xterm en el contenedor del panel. */
export function mount(id: string, container: HTMLElement): void {
  const e = entries.get(id);
  if (!e) return;
  container.appendChild(e.el);
  e.mounted = true;
  requestAnimationFrame(() => {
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

export function dispose(id: string): void {
  const e = entries.get(id);
  if (!e) return;
  releaseWebgl(e);
  e.term.dispose();
  e.el.remove();
  entries.delete(id);
  be.ptyClose(id);
}

/** ¿Están los xterm con fondo de cristal? */
export function currentGlass(): boolean { return !!opts.glass; }

export function setFontSize(size: number): void {
  applyOptions({ ...opts, fontSize: size });
}

/** Aplica las opciones a todas las terminales abiertas (y a las que se creen después) y reajusta su tamaño. */
export function applyOptions(o: TermOptions): void {
  const themeChanged = o.theme !== opts.theme; // themeOf() devuelve siempre el mismo objeto por tema
  const mdChanged = mdOwnKey(o.mdColors) !== mdOwnKey(opts.mdColors); // colores propios del markdown
  const glassChanged = !!o.glass !== !!opts.glass;
  opts = o;
  for (const e of entries.values()) {
    const t = e.term.options;
    if (t.fontFamily !== o.fontFamily) t.fontFamily = o.fontFamily;
    if (t.fontSize !== o.fontSize) t.fontSize = o.fontSize;
    if (t.lineHeight !== o.lineHeight) t.lineHeight = o.lineHeight;
    if (t.letterSpacing !== o.letterSpacing) t.letterSpacing = o.letterSpacing;
    if (t.cursorStyle !== o.cursorStyle) t.cursorStyle = o.cursorStyle;
    if (t.cursorBlink !== o.cursorBlink) t.cursorBlink = o.cursorBlink;
    if (t.scrollback !== o.scrollback) t.scrollback = o.scrollback;
    if (glassChanged) t.allowTransparency = !!o.glass;
    // Las ranuras del markdown también (tema o colores propios): xterm repinta lo ya escrito.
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
 * Escribe una línea propia de Orchestra (verde tenue) en el terminal, solo en pantalla: NUNCA llega al PTY.
 * Si el cursor está a media línea (el prompt remoto ya pintado), la línea va ENCIMA y el prompt se vuelve a pintar
 * debajo (sin sus colores) con el cursor donde estaba: así no queda un prompt partido.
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
