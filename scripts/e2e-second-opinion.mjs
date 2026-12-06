// HERRAMIENTA (rama addon-consejo): punta a punta del addon Second Opinion en un Orchestra AISLADO, manejado por CDP.
// ORCHESTRA_SO_HOME = <work>/home (cuenta de prueba .claude-x con una entrada «consejo» y otra ajena que no se tocan),
// ORCHESTRA_DATA_DIR + WEBVIEW2_USER_DATA_FOLDER propios, todas las carpetas de agente reales en ignoredDirs y la
// sincronización de temas apagada. Antes y después mira los archivos de config reales (~/.claude*, ~/.codex*,
// ~/.gemini, ~/.antigravity*, ~/.opencode*) para comprobar que no se ha escrito en ninguno.
// Uso: node scripts/e2e-second-opinion.mjs <orchestra.exe> <carpeta de trabajo> [--sin-node]
//   normal:     marca la cuenta .claude-x → entrada escrita, `claude mcp list` la ve conectada; desmarca → quitada.
//   --sin-node: PATH sin Node: la tarjeta lo dice y no deja marcar ni aplicar.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const args = process.argv.slice(2);
const sinNode = args.includes('--sin-node');
const [exe, work] = args.filter((a) => !a.startsWith('--'));
if (!exe || !work) { console.error('uso: e2e-second-opinion.mjs <exe> <workdir> [--sin-node]'); process.exit(2); }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const P = (...x) => path.join(work, ...x);
const REAL = process.env.USERPROFILE;
const PORT = 9349;

// ---- archivos reales vigilados ----
const AGENT_RE = /^\.(claude|codex|opencode|antigravity|gemini)/i;
const WATCH = new Set(['.claude.json', 'settings.json', 'config.toml', 'mcp_config.json', 'opencode.json', 'opencode.jsonc']);
function vigilados() {
  const out = [];
  const walk = (d, depth) => {
    let es; try { es = fs.readdirSync(d, { withFileTypes: true }); } catch { return; }
    for (const e of es) {
      const f = path.join(d, e.name);
      if (e.isFile() && WATCH.has(e.name)) out.push(f);
      else if (e.isDirectory() && depth < 3 && !/^(projects|sessions|todos|statsig|shell-snapshots|plugins|cache|logs|file-history|ide|debug|backups)$/i.test(e.name)) walk(f, depth + 1);
    }
  };
  for (const e of fs.readdirSync(REAL, { withFileTypes: true })) {
    if (!AGENT_RE.test(e.name)) continue;
    const f = path.join(REAL, e.name);
    if (e.isDirectory()) walk(f, 0); else if (WATCH.has(e.name) || e.name.endsWith('.claude.json')) out.push(f);
  }
  return out;
}
const foto = () => Object.fromEntries(vigilados().map((f) => { const s = fs.statSync(f); return [f, { m: s.mtimeMs, so: fs.readFileSync(f, 'utf8').includes('second-opinion') }]; }));
const realDirs = fs.readdirSync(REAL, { withFileTypes: true }).filter((e) => e.isDirectory() && AGENT_RE.test(e.name)).map((e) => path.join(REAL, e.name));

// ---- entorno de prueba ----
fs.rmSync(work, { recursive: true, force: true });
for (const d of ['home/.claude-x', 'home/.antigravity-prueba/.gemini/antigravity-cli', 'data', 'wv']) fs.mkdirSync(P(d), { recursive: true });
const ACC = P('home', '.claude-x');
const AGY = P('home', '.antigravity-prueba');
const ajenas = { consejo: { type: 'stdio', command: 'node', args: ['C:/x/consejo/server.mjs'], env: {} }, otro: { type: 'stdio', command: 'cmd', args: ['/c', 'echo'], env: {} } };
// La carpeta desde la que se lanza `claude mcp list` va como de confianza (si no, no comprueba los servidores).
const confianza = Object.fromEntries([P('home'), P('home').replaceAll('\\', '/')].map((k) => [k, { hasTrustDialogAccepted: true }]));
fs.writeFileSync(path.join(ACC, '.claude.json'), JSON.stringify({ mcpServers: ajenas, projects: confianza }, null, 2));
const state = {
  version: 1, activeId: 'ws-e2e', hosts: [], accounts: [], ignoredDirs: realDirs, customThemes: [], savedWorkspaces: [],
  settings: { closeToTray: false, captureUsage: false, usageQuery: false, autoCompact: false, language: 'es', claudeThemes: false, claudeThemeSet: false, restoreClaudeSessions: false },
  workspaces: [{ id: 'ws-e2e', name: 'E2E', cols: [1], rows: [1], focusId: null, panes: [] }],
};
fs.writeFileSync(P('data/state.json'), JSON.stringify(state, null, 2));

const env = {};
for (const [k, v] of Object.entries(process.env)) if (!/^(CLAUDE|NO_COLOR|ORCHESTRA_|TERM$|WEBVIEW2_|SECOND_OPINION|CODEX_HOME)/i.test(k)) env[k] = v;
const pathKey = Object.keys(env).find((k) => k.toLowerCase() === 'path') ?? 'PATH';
if (sinNode) env[pathKey] = env[pathKey].split(';').filter((d) => d && !fs.existsSync(path.join(d, 'node.exe'))).join(';');
// ORCHESTRA_SO_HOME: carpeta de usuario del addon (cambiar USERPROFILE al proceso deja a WebView2 sin CDP); el resto de
// Orchestra ve la real pero con todas las carpetas de agente en ignoredDirs. AGY_CLI_FORCE_FILE_TOKEN_STORAGE: nunca el llavero.
Object.assign(env, { AGY_CLI_FORCE_FILE_TOKEN_STORAGE: '1', ORCHESTRA_SO_HOME: P('home'), ORCHESTRA_DATA_DIR: P('data'), WEBVIEW2_USER_DATA_FOLDER: P('wv'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}` });

let app;
const killApp = () => { try { execFileSync('taskkill', ['/PID', String(app.pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* ya muerta */ } };
async function cdp() {
  let targets;
  for (let i = 0; i < 80 && !targets; i++) { try { targets = (await (await fetch(`http://127.0.0.1:${PORT}/json`)).json()).filter((t) => t.type === 'page'); if (!targets.length) targets = undefined; } catch { await sleep(500); } }
  if (!targets) throw new Error('sin CDP');
  const ws = new WebSocket(targets[0].webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener('open', r, { once: true }));
  let n = 0; const pend = new Map();
  ws.addEventListener('message', (e) => { const m = JSON.parse(e.data); if (m.id && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); } });
  const send = (method, params = {}) => new Promise((r) => { const id = ++n; pend.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
  const ev = async (expr) => (await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
  try { const w = await send('Browser.getWindowForTarget'); if (w.result) await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { windowState: 'minimized' } }); } catch { /* sin minimizar */ }
  return { ev, send, close: () => ws.close() };
}
const waitEv = async (ev, expr, ms, what) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { const v = await ev(expr); if (v) return v; await sleep(400); } throw new Error('timeout: ' + what); };
const out = { ok: true, checks: [] };
const check = (name, got, want) => { const ok = JSON.stringify(got) === JSON.stringify(want); out.checks.push({ name, ok, got, want }); if (!ok) out.ok = false; };
const entradas = () => Object.keys(JSON.parse(fs.readFileSync(path.join(ACC, '.claude.json'), 'utf8')).mcpServers || {}).sort();
const filaDe = (txt) => `[...document.querySelectorAll('[data-testid=so-agents] li')].find((li) => li.textContent.includes('${txt}'))`;
const fila = filaDe('.claude-x');
const filaAgy = filaDe('.antigravity-prueba');
const donde = (exe) => execFileSync('where', [exe], { encoding: 'utf8' }).split(/\r?\n/)[0].trim();
const AGY_EXE = donde('agy.exe'), CLAUDE_EXE = donde('claude.exe');
const agyCli = (...a) => { try { return execFileSync(AGY_EXE, a, { env: { ...env, USERPROFILE: AGY }, cwd: work, encoding: 'utf8', timeout: 90000 }); } catch (e) { return `ERROR ${e.message}`; } };
const agyFile = path.join(AGY, '.gemini', 'config', 'mcp_config.json');

const antes = foto();
let c;
try {
  app = spawn(exe, [], { env, detached: false, stdio: 'ignore' });
  c = await cdp();
  const { ev } = c;
  await waitEv(ev, `!!document.querySelector('button[title^="Ajustes"]')`, 30000, 'botón Ajustes');
  await ev(`document.querySelector('button[title^="Ajustes"]').click()`);
  await waitEv(ev, `(() => { const b = [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Addons'); if (b) b.click(); return !!b; })()`, 10000, 'pestaña Addons');
  await waitEv(ev, `!!document.querySelector('[data-testid=so-node]')`, 20000, 'tarjeta cargada');
  const nodeTxt = await ev(`document.querySelector('[data-testid=so-node]').textContent`);
  const cb = `${fila}?.querySelector('input[type=checkbox]')`;
  const cbAgy = `${filaAgy}?.querySelector('input[type=checkbox]')`;
  if (sinNode) {
    check('sin node: requisito «no encontrado»', /no encontrado/.test(nodeTxt), true);
    check('sin node: aviso visible', !!(await ev(`!!document.querySelector('[data-testid=so-no-node]')`)), true);
    check('sin node: casilla de la cuenta deshabilitada', await ev(`${cb}?.disabled`), true);
    await ev(`${cb}?.click()`);
    check('sin node: Aplicar deshabilitado', await ev(`document.querySelector('[data-testid=so-apply]').disabled`), true);
    check('sin node: nada escrito', entradas(), ['consejo', 'otro']);
  } else {
    check('node encontrado', /encontrado:/.test(nodeTxt), true);
    check('apagado por defecto', entradas(), ['consejo', 'otro']);
    check('cuenta agy de prueba en la lista', await ev(`!!${filaAgy}`), true);
    check('Default de agy sin marcar', await ev(`[...document.querySelectorAll('[data-testid=so-agents] li')].filter((li) => li.querySelector('.so-prov')?.textContent === 'agy' && li.querySelector('b')?.textContent === 'Default').map((li) => li.querySelector('input').checked)`), [false]);
    agyCli('mcp', 'add', 'otro-ajeno', '--', 'node', '-e', '0');
    await ev(`${cb}.click()`);
    await ev(`${cbAgy}.click()`);
    await ev(`document.querySelector('[data-testid=so-apply]').click()`);
    check('aviso de privacidad antes de encender', !!(await waitEv(ev, `!!document.querySelector('[data-testid=so-confirm]')`, 5000, 'aviso')), true);
    await ev(`document.querySelector('[data-testid=so-confirm]').click()`);
    await waitEv(ev, `${fila}?.textContent.includes('registrado') && !${fila}?.textContent.includes('sin registrar')`, 60000, 'registrado');
    check('al encender: entrada añadida, el resto igual', entradas(), ['consejo', 'otro', 'second-opinion']);
    const j = JSON.parse(fs.readFileSync(path.join(ACC, '.claude.json'), 'utf8')).mcpServers;
    check('consejo y otro sin cambios', { consejo: j.consejo, otro: j.otro }, ajenas);
    const so = j['second-opinion'];
    check('entrada: node + script en la carpeta de datos', [so.command, so.args[0].startsWith(P('data'))], ['node', true]);
    check('entrada: marca y host', Object.keys(so.env).sort(), ['SECOND_OPINION_DATA_DIR', 'SECOND_OPINION_ORCHESTRA_DIR']);
    const lista = execFileSync(CLAUDE_EXE, ['mcp', 'list'], { env: { ...env, CLAUDE_CONFIG_DIR: ACC }, cwd: P('home'), encoding: 'utf8', timeout: 120000 });
    const linea = lista.split(/\r?\n/).find((l) => l.startsWith('second-opinion')) || '';
    out.claudeMcpList = linea;
    check('claude mcp list: second-opinion conectado', /connected/i.test(linea) && !/failed/i.test(linea), true);
    await waitEv(ev, `${filaAgy}?.textContent.includes('registrado') && !${filaAgy}?.textContent.includes('sin registrar')`, 60000, 'agy registrado');
    const al = agyCli('mcp', 'list');
    out.agyMcpList = al.split(/\r?\n/).filter((l) => /second-opinion|otro-ajeno/.test(l));
    check('agy mcp list: second-opinion y la ajena', [/second-opinion\s+stdio\s+enabled/.test(al), /otro-ajeno/.test(al)], [true, true]);
    const ent = execFileSync(process.execPath, [fileURLToPath(new URL('./second-opinion-entrada.mjs', import.meta.url)), agyFile], { encoding: 'utf8', timeout: 60000 });
    out.agyEntrada = ent.trim().split(/\r?\n/);
    check('la entrada de agy arranca y responde (host agy)', /^CONECTA second-opinion/.test(ent) && /SECOND_OPINION_HOST/.test(ent), true);
    await ev(`${cb}.click()`);
    await ev(`${cbAgy}.click()`);
    await ev(`document.querySelector('[data-testid=so-apply]').click()`);
    await waitEv(ev, `${fila}?.textContent.includes('sin registrar')`, 60000, 'quitado');
    check('al apagar: solo se quita la nuestra', entradas(), ['consejo', 'otro']);
    await waitEv(ev, `${filaAgy}?.textContent.includes('sin registrar')`, 60000, 'agy quitado');
    check('agy al apagar: solo queda la ajena', Object.keys(JSON.parse(fs.readFileSync(agyFile, 'utf8')).mcpServers || {}), ['otro-ajeno']);
    out.msg = await ev(`document.querySelector('[data-testid=so-msg]')?.textContent`);
  }
} catch (e) { out.ok = false; out.error = String(e); }
finally {
  try { c?.close(); } catch { /* */ }
  killApp();
  await sleep(1500);
  const despues = foto();
  const cambiados = Object.keys(despues).filter((f) => !antes[f] || antes[f].m !== despues[f].m);
  out.realesCambiados = cambiados;
  check('ninguna config real gana second-opinion', Object.keys(despues).filter((f) => despues[f].so && !antes[f]?.so), []);
  check('ningún settings.json/config.toml/mcp_config.json real cambia', cambiados.filter((f) => !f.endsWith('.claude.json')), []);
  out.vigilados = Object.keys(antes).length;
  console.log(JSON.stringify(out, null, 1));
}
