// HERRAMIENTA (rama claude-arranque): comprueba con Claude Code REAL las opciones de arranque (Ajustes → Agentes).
// Instancia AISLADA de Orchestra (ORCHESTRA_DATA_DIR + WEBVIEW2_USER_DATA_FOLDER propios, ventana minimizada por CDP) con un panel
// de Claude en la carpeta personal y una cuenta real cuya carpeta personal NO es de confianza. Un «claude.cmd» delante en el PATH apunta
// argumentos y variables y llama al claude.exe de verdad. El texto del panel se lee del DOM de xterm (WebGL apagado con --disable-gpu --disable-3d-apis).
// No gasta cuota: no se manda ningún mensaje; se mata al acabar.
// Uso: node scripts/e2e-claude-arranque.mjs <orchestra.exe> <carpeta de trabajo> <CLAUDE_CONFIG_DIR de la cuenta> <on|off>
// OJO: escribe projects[<carpeta personal>].hasTrustDialogAccepted en el .claude.json de esa cuenta (lo deja en false al empezar).
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const [exe, work, accDir, mode] = process.argv.slice(2);
if (!exe || !work || !accDir || !['on', 'off'].includes(mode)) { console.error('uso: e2e-claude-arranque.mjs <exe> <workdir> <accDir> <on|off>'); process.exit(2); }
const on = mode === 'on';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const P = (...x) => path.join(work, ...x);
const HOME = os.homedir();
const KEY = HOME.replace(/\\/g, '/');
const CLAUDE = path.join(HOME, '.local', 'bin', 'claude.exe');
const cfgJson = path.join(accDir, '.claude.json');
const trusted = () => JSON.parse(fs.readFileSync(cfgJson, 'utf8')).projects?.[KEY]?.hasTrustDialogAccepted;
function setTrust(v) { // como en la fase 0: lee-modifica-escribe atómico, solo esta clave
  const j = JSON.parse(fs.readFileSync(cfgJson, 'utf8'));
  j.projects ??= {}; j.projects[KEY] ??= {};
  if (j.projects[KEY].hasTrustDialogAccepted === v) return;
  j.projects[KEY].hasTrustDialogAccepted = v;
  const tmp = cfgJson + '.e2e.' + process.pid; fs.writeFileSync(tmp, JSON.stringify(j, null, 2)); fs.renameSync(tmp, cfgJson);
}

fs.rmSync(work, { recursive: true, force: true });
for (const d of ['bin', 'data', 'wv']) fs.mkdirSync(P(d), { recursive: true });
fs.writeFileSync(P('bin/claude.cmd'), [
  '@echo ARGS=%* SUB=%CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS% SES=%CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION% CFG=%CLAUDE_CONFIG_DIR% CWD=%CD%>> "%~dp0shim.log"',
  '@"' + CLAUDE + '" %*',
].join('\r\n') + '\r\n');
setTrust(false);

const accId = 'acc-e2e';
const state = {
  version: 1, activeId: 'ws-e2e', hosts: [], ignoredDirs: [], customThemes: [], savedWorkspaces: [],
  accounts: [{ id: accId, name: 'E2E', dir: accDir, isDefault: false, provider: 'claude', color: '#c58af9' }],
  settings: {
    restoreClaudeSessions: false, closeToTray: false, captureUsage: true, usageQuery: false, autoCompact: false, language: 'en', mcpEnabled: false,
    claudeTrustFolder: on, claudeBypass: on,
    agentEnv: [
      { key: 'PATH', value: [P('bin'), 'C:\\Windows\\System32', 'C:\\Windows', 'C:\\Windows\\System32\\WindowsPowerShell\\v1.0'].join(';') },
      ...(on ? [{ key: 'CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS', value: '7' }, { key: 'CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION', value: '33' }] : []),
    ],
  },
  workspaces: [{ id: 'ws-e2e', name: 'E2E', cols: [1], rows: [1], focusId: 't-c1', panes: [{
    id: 't-c1', col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'agent', icon: 'bot', title: 'Claude · E2E', ref: accId,
    // Como un panel guardado de verdad: con el --settings de Orchestra (el de esta instancia aislada).
    spec: { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', "& claude --settings '" + P('data', 'bin', 'orchestra-settings.json') + "'"], cwd: HOME, env: { CLAUDE_CONFIG_DIR: accDir, ORCHESTRA_ACCOUNT: accId } },
  }] }],
};
fs.writeFileSync(P('data/state.json'), JSON.stringify(state, null, 2));

const env = {};
for (const [k, v] of Object.entries(process.env)) if (!/^(CLAUDE|NO_COLOR|ORCHESTRA_|TERM$|WEBVIEW2_)/i.test(k)) env[k] = v;
Object.assign(env, { ORCHESTRA_DATA_DIR: P('data'), WEBVIEW2_USER_DATA_FOLDER: P('wv'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9348 --disable-gpu --disable-3d-apis' });

const out = { mode, ok: true, checks: [] };
const check = (name, got, want) => { const ok = got === want; out.checks.push({ name, ok, got, want }); if (!ok) out.ok = false; };
const shim = () => (fs.existsSync(P('bin/shim.log')) ? fs.readFileSync(P('bin/shim.log'), 'utf8').trim() : '');
let app;
const killApp = () => { try { execFileSync('taskkill', ['/PID', String(app.pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* ya muerta */ } };
async function cdp() {
  let targets;
  for (let i = 0; i < 60 && !targets; i++) { try { targets = (await (await fetch('http://127.0.0.1:9348/json')).json()).filter((t) => t.type === 'page'); if (!targets.length) targets = undefined; } catch { await sleep(500); } }
  if (!targets) throw new Error('sin CDP');
  const ws = new WebSocket(targets[0].webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener('open', r, { once: true }));
  let n = 0; const pend = new Map();
  ws.addEventListener('message', (e) => { const m = JSON.parse(e.data); if (m.id && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); } });
  const send = (method, params = {}) => new Promise((r) => { const id = ++n; pend.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
  const ev = async (expr) => (await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
  // Minimizar SOLO tras arrancar el panel: minimizada desde el principio, el xterm no tiene tamaño y el panel no se lanza.
  const minimize = async () => { try { const w = await send('Browser.getWindowForTarget'); if (w.result) await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { windowState: 'minimized' } }); } catch { /* sin minimizar */ } };
  return { ev, minimize, close: () => ws.close() };
}
const flat = (s) => (s ?? '').replace(/\s+/g, '').toLowerCase();

try {
  app = spawn(exe, [], { env, detached: false, stdio: 'ignore' });
  const { ev, minimize, close } = await cdp();
  let text = '';
  let minimized = false;
  for (let i = 0; i < 60; i++) {
    await sleep(500);
    if (!minimized && shim().includes('ARGS=')) { minimized = true; await sleep(800); await minimize(); }
    text = await ev("[...document.querySelectorAll('.xterm-rows')].map((r) => r.innerText).join('\\n')") ?? '';
    const f = flat(text);
    if (f.includes('itrustthisfolder') || f.includes('bypasspermissionson') || (f.includes('ctx') && f.includes('opus'))) { await sleep(1500); text = await ev("[...document.querySelectorAll('.xterm-rows')].map((r) => r.innerText).join('\\n')") ?? ''; break; }
  }
  const f = flat(text);
  const log = shim();
  out.shim = log; out.tail = text.slice(-1200);
  if (!text) out.dom = (await ev("[...new Set([...document.querySelectorAll('.xterm *')].map((n) => n.className && String(n.className)))].slice(0, 30).join(' / ')")) ?? '';
  if (!log) out.body = (await ev("document.body.innerText.slice(0, 800) + ' | xterm=' + document.querySelectorAll('.xterm').length + ' rows=' + document.querySelectorAll('.xterm-rows').length")) ?? '';
  check('el panel lanzó claude (shim)', log.includes('ARGS='), true);
  check('diálogo de confianza en pantalla', f.includes('itrustthisfolder'), !on);
  check('aviso de bypass («Yes, I accept») en pantalla', f.includes('yes,iaccept'), false);
  check('orden con --dangerously-skip-permissions', log.includes('--dangerously-skip-permissions'), on);
  check('el bypass va antes de --settings', /ARGS=--dangerously-skip-permissions --settings /.test(log), on);
  const flags = fs.existsSync(P('data', 'bin', 'orchestra-settings.json')) ? JSON.parse(fs.readFileSync(P('data', 'bin', 'orchestra-settings.json'), 'utf8')) : {};
  check('orchestra-settings.json con skipDangerousModePermissionPrompt', flags.skipDangerousModePermissionPrompt === true, on);
  check('orchestra-settings.json conserva statusLine', flags.statusLine?.type, 'command');
  check('claude arrancó en bypass', f.includes('bypasspermissionson'), on);
  check('CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS en el entorno de claude', /SUB=7\b/.test(log), on);
  check('CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION en el entorno de claude', /SES=33\b/.test(log), on);
  check('clave de confianza de la carpeta personal en .claude.json', trusted() === true, on);
  close();
} catch (e) { out.ok = false; out.error = String(e); }
finally { killApp(); setTrust(false); out.trustAfterCleanup = trusted(); console.log(JSON.stringify(out, null, 1)); }
