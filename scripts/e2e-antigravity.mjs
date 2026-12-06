// HERRAMIENTA (rama antigravity): prueba de punta a punta de las cuentas de Antigravity en una instancia AISLADA de Orchestra
// (ORCHESTRA_DATA_DIR y WEBVIEW2_USER_DATA_FOLDER propios), manejada por CDP, con la ventana oculta/minimizada. No manda prompts
// ni inicia sesión con nadie. La cuenta creada desde la UI cae en ~\.antigravity-zzprueba (se aborta si ya existe y se borra al
// final). Ojo: con USERPROFILE cambiado el WebView2 no abre el puerto de CDP (medido), por eso no se aísla la casa.
//
//   node scripts/e2e-antigravity.mjs fake <orchestra.exe> <work> <agy-falso.exe>
//     agy FALSO primero en el PATH (vuelca su entorno a env-<pid>.txt y contesta «usage» con una cuota inventada):
//     crear una cuenta desde el diálogo -> carpeta creada; «Sign in» lanza agy con USERPROFILE/HOME/AGY_* de la cuenta;
//     al morir agy se vuelve a preguntar la cuota; la cuenta Default lanza agy SIN esas variables; barras en la barra lateral.
//   node scripts/e2e-antigravity.mjs real <orchestra.exe> <work> -
//     agy REAL, solo la cuenta Default (llavero; tu USERPROFILE de verdad, no se crea ninguna carpeta): barras con la cuota real
//     en la barra lateral y panel con agy (sin prompts): mira su entorno con `cargo test env_of_pid` y lo mata.
//     (Las cuentas con carpeta, contra agy real, las prueba `cargo test agy_real -- --ignored`.)
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const [mode, exe, work, extra] = process.argv.slice(2);
if (!['fake', 'real'].includes(mode) || !exe || !work || !extra) { console.error('uso: e2e-antigravity.mjs fake|real <exe> <work> <agy-falso.exe | carpeta>'); process.exit(2); }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const P = (...x) => path.join(work, ...x);
// winpos.exe <pid>: mueve la ventana a (-20000,-20000) y la muestra sin activar (E:\_cachegy-e2e-tools\WinPos.cs).
const offscreen = process.env.ORCH_E2E_OFFSCREEN;
const home = process.env.USERPROFILE;
const acc = path.join(home, '.antigravity-zzprueba');
if (mode === 'fake' && fs.existsSync(acc)) { console.error('ya existe ' + acc + ': no sigo'); process.exit(2); }
fs.rmSync(work, { recursive: true, force: true });
for (const d of ['bin', 'data', 'wv']) fs.mkdirSync(P(d), { recursive: true });

const accounts = [];
if (mode === 'fake') fs.copyFileSync(extra, P('bin', 'agy.exe'));
else accounts.push({ id: 'acc-agy-def', name: 'Default Antigravity', dir: path.join(process.env.USERPROFILE, '.gemini'), isDefault: true, provider: 'antigravity', color: '#4f8df5' });
// La instancia aislada usa tu USERPROFILE real: sin esto detectaría tus ~/.claude* y, con los ajustes por defecto, les
// DEVOLVERÍA el tema de Claude (syncClaudeThemeOff escribe su settings.json; pasó el 2026-12-06 con 5 cuentas).
const ignoredDirs = fs.readdirSync(home, { withFileTypes: true }).filter((d) => d.isDirectory() && /^\.claude(-|$)/i.test(d.name)).map((d) => path.join(home, d.name));
const state = {
  version: 1, activeId: 'ws-e2e', hosts: [], accounts, ignoredDirs, customThemes: [], savedWorkspaces: [],
  settings: { scanIntervalSec: 1, closeToTray: false, captureUsage: false, usageQuery: false, autoCompact: false, language: 'en', restoreClaudeSessions: false },
  workspaces: [{ id: 'ws-e2e', name: 'E2E', cols: [1], rows: [1], panes: [] }],
};
fs.writeFileSync(P('data/state.json'), JSON.stringify(state, null, 2));

const env = {};
for (const [k, v] of Object.entries(process.env)) if (!/^(CLAUDE|NO_COLOR|ORCHESTRA_|TERM$|WEBVIEW2_|AGY_)/i.test(k)) env[k] = v;
const pathKey = Object.keys(env).find((k) => k.toLowerCase() === 'path') ?? 'PATH';
if (mode === 'fake') env[pathKey] = P('bin') + ';' + env[pathKey];
Object.assign(env, { ORCHESTRA_DATA_DIR: P('data'), WEBVIEW2_USER_DATA_FOLDER: P('wv'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9351' });

let app;
const killPid = (pid) => { try { execFileSync('taskkill', ['/PID', String(pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* ya muerto */ } };
async function cdp() {
  let targets;
  for (let i = 0; i < 240 && !targets; i++) { try { targets = (await (await fetch('http://127.0.0.1:9351/json')).json()).filter((t) => t.type === 'page'); if (!targets.length) targets = undefined; } catch { await sleep(250); } }
  if (!targets) throw new Error('sin CDP');
  const ws = new WebSocket(targets[0].webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener('open', r, { once: true }));
  let n = 0; const pend = new Map();
  ws.addEventListener('message', (e) => { const m = JSON.parse(e.data); if (m.id && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); } });
  const send = (method, params = {}) => new Promise((r) => { const id = ++n; pend.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
  const ev = async (expr) => (await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
  return { ev, close: () => ws.close() };
}
const out = { mode, ok: true, checks: [], info: {} };
const check = (name, ok, got) => { out.checks.push({ name, ok: !!ok, got }); if (!ok) out.ok = false; };
const waitFor = async (fn, ms, what) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { const v = await fn(); if (v) return v; await sleep(300); } throw new Error('timeout: ' + what); };
const clickText = (sel, re) => `(() => { const b = [...document.querySelectorAll(${JSON.stringify(sel)})].find((b) => ${re}.test((b.textContent || '').trim()) && !b.disabled); if (b) { b.click(); return true; } return false; })()`;
const clickTitle = (prefix) => `(() => { const b = [...document.querySelectorAll('button')].find((b) => (b.title || '').startsWith(${JSON.stringify(prefix)})); if (b) { b.click(); return true; } return false; })()`;
const accountRows = `[...document.querySelectorAll('button.item')].map((b) => b.innerText.replace(/\\s+/g, ' ').trim()).filter((t) => t.startsWith('Antigravity'))`;
const envFiles = () => fs.readdirSync(P('bin')).filter((f) => /^env-\d+\.txt$/.test(f)).map((f) => ({ pid: Number(f.slice(4, -4)), ...Object.fromEntries(fs.readFileSync(P('bin', f), 'utf8').trim().split(/\r?\n/).map((l) => [l.slice(0, l.indexOf('=')), l.slice(l.indexOf('=') + 1)])) }));
const usageLines = () => (fs.existsSync(P('bin', 'usage.log')) ? fs.readFileSync(P('bin', 'usage.log'), 'utf8').trim().split(/\r?\n/) : []);
/** agy.exe vivos cuyo antecesor es la app (para no tocar nunca otro agy del usuario). */
function agyUnderApp() {
  const json = execFileSync('powershell', ['-NoProfile', '-Command', 'Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name | ConvertTo-Json -Compress'], { encoding: 'utf8' });
  const all = JSON.parse(json); const parent = new Map(all.map((p) => [p.ProcessId, p.ParentProcessId]));
  const under = (pid) => { for (let i = 0, p = pid; i < 20 && p; i++, p = parent.get(p)) if (p === app.pid) return true; return false; };
  return all.filter((p) => /^agy\.exe$/i.test(p.Name) && under(p.ProcessId)).map((p) => p.ProcessId);
}

let cdpc;
try {
  app = spawn(exe, [], { env, detached: false, stdio: 'ignore', windowsHide: true });
  // Oculta (windowsHide) los terminales no arrancan (sin tamaño): se muestra fuera de los monitores, sin activarla.
  if (offscreen) await waitFor(() => { try { execFileSync(offscreen, [String(app.pid)], { stdio: 'ignore' }); return true; } catch { return false; } }, 30000, 'ventana fuera de pantalla');
  cdpc = await cdp();
  const { ev } = cdpc;
  await waitFor(() => ev("!!document.querySelector('button.item, .sec-h')"), 30000, 'interfaz');
  if (mode === 'fake') {
    // 1) Crear la cuenta desde el diálogo.
    await waitFor(() => ev(clickTitle('Add account')), 10000, 'botón Añadir cuenta');
    await waitFor(() => ev(clickText('button[role=radio]', /^Antigravity$/)), 5000, 'opción Antigravity');
    await ev(`(() => { const i = document.querySelector('.modal input:not([type=checkbox])'); i.value = 'Zzprueba'; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
    out.info.dialogHints = await ev(`[...document.querySelectorAll('.modal p.hint')].map((p) => p.textContent.trim().slice(0, 60))`);
    await waitFor(() => ev(clickText('.modal button', /^Create$/)), 5000, 'Create');
    await waitFor(() => ev(clickText('.modal button', /^Sign in$/)), 10000, 'Sign in');
    check('crear desde la UI crea ~\\.antigravity-zzprueba ', fs.existsSync(acc) && fs.statSync(acc).isDirectory(), acc);
    // 2) El panel de inicio de sesión lanza agy con el entorno de la cuenta.
    const e1 = await waitFor(() => envFiles().find((e) => e.USERPROFILE.endsWith('.antigravity-zzprueba')), 30000, 'agy del panel de login');
    check('login: USERPROFILE = carpeta de la cuenta', e1.USERPROFILE.toLowerCase() === acc.toLowerCase(), e1.USERPROFILE);
    check('login: HOME = casa real (la madre)', e1.HOME.toLowerCase() === home.toLowerCase(), e1.HOME);
    check('login: AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1', e1.AGY === '1', e1.AGY);
    check('login: sin argumentos (agy a secas)', e1.ARGS === '', e1.ARGS);
    check('agy.exe corre bajo la app', agyUnderApp().includes(e1.pid), agyUnderApp());
    await sleep(3000); // el escáner (1 s) lo ve correr
    out.info.activeAgents = await ev(`[...document.querySelectorAll('.sec-h')].map((b) => b.textContent.trim()).filter((t) => /agent/i.test(t))`);
    // 3) Al morir agy se refresca la sesión de esa cuenta (una llamada más a «agy usage» con su entorno).
    const before = usageLines().filter((l) => l.includes('.antigravity-zzprueba')).length;
    killPid(e1.pid);
    await waitFor(() => usageLines().filter((l) => l.includes('.antigravity-zzprueba')).length > before, 20000, 'refresco al salir agy');
    check('al salir agy se vuelve a preguntar la cuota', true, usageLines().filter((l) => l.includes('.antigravity-zzprueba')).length - before);
    check('«agy usage» de la cuenta va con su entorno', usageLines().filter((l) => l.includes('.antigravity-zzprueba')).every((l) => l.includes('AGY=1 ') && l.includes('HOME=' + home + ' ')), usageLines().at(-1));
    const signed = await waitFor(async () => { const r = await ev(accountRows); return r.find((t) => t.includes('Zzprueba') && /Signed in/.test(t)); }, 10000, 'Zzprueba con sesión');
    check('tras el login la cuenta sale «Signed in»', !!signed, signed);
    // 3b) NEGATIVO: ya con sesión, abrir y cerrar agy otra vez antes de 60 s NO pregunta otra vez (máx. 1 automática/min).
    const before2 = usageLines().filter((l) => l.includes('.antigravity-zzprueba')).length;
    const nEnv = envFiles().length;
    await waitFor(() => ev(clickText('button.item', /^Antigravity · Zzprueba/)), 10000, 'fila Zzprueba');
    const e1b = await waitFor(() => envFiles().length > nEnv && envFiles().find((e) => e.pid !== e1.pid && e.USERPROFILE.endsWith('.antigravity-zzprueba')), 30000, 'agy del panel (2)');
    await sleep(2500);
    killPid(e1b.pid);
    await sleep(6000);
    check('NEGATIVO: con sesión, cerrar agy otra vez antes de 60 s no llama a «agy usage»', usageLines().filter((l) => l.includes('.antigravity-zzprueba')).length === before2, usageLines().filter((l) => l.includes('.antigravity-zzprueba')).length - before2);
    // 4) Cuenta Default: sin variables.
    await waitFor(() => ev(clickTitle('Add account')), 10000, 'botón Añadir cuenta (2)');
    await waitFor(() => ev(clickText('button[role=radio]', /^Antigravity$/)), 5000, 'opción Antigravity (2)');
    await ev(`(() => { const c = document.querySelector('.modal input[type=checkbox]'); c.click(); return c.checked; })()`);
    await waitFor(() => ev(clickText('.modal button', /^Create$/)), 5000, 'Create (Default)');
    await waitFor(() => ev(clickText('.modal button', /^Later$/)), 10000, 'Later');
    const n0 = envFiles().length;
    await waitFor(() => ev(clickText('button.item', /^Antigravity · Default Antigravity/)), 10000, 'fila Default');
    const e2 = await waitFor(() => envFiles().length > n0 && envFiles().find((e) => e.pid !== e1.pid && !e.USERPROFILE.includes('.antigravity-')), 30000, 'agy del panel Default');
    check('Default: sin AGY_CLI_FORCE_FILE_TOKEN_STORAGE', e2.AGY === '', e2.AGY);
    check('Default: USERPROFILE no es una carpeta de cuenta', !e2.USERPROFILE.includes('.antigravity-'), e2.USERPROFILE);
    check('Default: ORCHESTRA_ACCOUNT puesto', e2.ACC.startsWith('acc'), e2.ACC);
    out.info.defaultEnv = e2;
    check('ningún agy del panel se lanzó con USERPROFILE de cuenta salvo el de la cuenta', envFiles().filter((e) => e.USERPROFILE.includes('.antigravity-')).every((e) => e.AGY === '1'), envFiles().length);
    // 5) Barras en la barra lateral (cuota inventada del doble: 5 h 40 % restante = 60 % usado; semanal 90 % = 10 %).
    const rows = await waitFor(async () => { const r = await ev(accountRows); return r.some((t) => t.includes('Gemini 5h')) && r; }, 20000, 'barras');
    out.info.rows = rows;
    check('barras: «Gemini 5h 60%» y «Gemini 7d 10%»', rows.some((t) => /Gemini 5h 60%/.test(t) && /Gemini 7d 10%/.test(t)), rows);
    for (const pid of agyUnderApp()) killPid(pid);
  } else {
    // Barras con la cuota REAL de la cuenta Default.
    const rows = await waitFor(async () => { const r = await ev(accountRows); return r.some((t) => /Gemini/.test(t)) && r; }, 60000, 'barras reales');
    out.info.rows = rows;
    check('Default con sesión y barras reales', rows.length === 1 && /Signed in/.test(rows[0]) && /Gemini (5h|7d)/.test(rows[0]), rows);
    // Panel con agy real (sin prompts): su entorno.
    const before = new Set(agyUnderApp());
    await waitFor(() => ev(clickText('button.item', /^Antigravity · Default Antigravity/)), 10000, 'fila Default');
    const pid = await waitFor(() => agyUnderApp().find((p) => !before.has(p)), 30000, 'agy real');
    out.info.pid = pid;
    await sleep(1500);
    const de = execFileSync('cargo', ['test', '--bin', 'orchestra', 'env_of_pid', '--', '--ignored', '--nocapture'], { cwd: path.join(path.dirname(path.dirname(new URL(import.meta.url).pathname.slice(1))), 'src-tauri'), env: { ...process.env, ORCH_ENV_PID: String(pid) }, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] })
      .split(/\r?\n/).filter((l) => l.startsWith('ENV_OF_PID')).map((l) => l.slice(11));
    out.info.env = de;
    check('agy real lanzado y leído', de.some((l) => /^name=agy\.exe$/i.test(l)), de);
    check('agy real de la Default: sin AGY_CLI_FORCE_FILE_TOKEN_STORAGE', !de.some((l) => /^AGY_CLI_FORCE_FILE_TOKEN_STORAGE=/i.test(l)), de);
    check('agy real de la Default: USERPROFILE = el tuyo', de.some((l) => l.toLowerCase() === ('USERPROFILE=' + process.env.USERPROFILE).toLowerCase()), de);
    check('agy real de la Default: sin HOME de Orchestra', !de.some((l) => /^HOME=/i.test(l)) || de.some((l) => l.toLowerCase() === ('HOME=' + (process.env.HOME ?? '')).toLowerCase()), de);
    for (const pid of agyUnderApp()) killPid(pid);
  }
} catch (e) { out.ok = false; out.error = String(e); }
finally {
  try { cdpc?.close(); } catch { /* */ }
  if (app) killPid(app.pid);
  await sleep(1500);
  if (mode === 'fake' && fs.existsSync(acc) && !fs.lstatSync(acc).isSymbolicLink()) { out.info.leftInAcc = fs.readdirSync(acc); fs.rmSync(acc, { recursive: true, force: true }); }
  console.log(JSON.stringify(out, null, 1));
}
