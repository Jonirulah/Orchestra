// TOOL (claude-arranque branch): drives Settings → Agents in an ISOLATED Orchestra instance (no panes) with real input
// over CDP (mouse clicks and keyboard) and checks what is saved in state.json and in orchestra-settings.json. Takes a screenshot.
// The window is moved off the screens (x = -4000) so it covers nothing. It does not launch Claude.
// Usage: node scripts/e2e-claude-startup-ui.mjs <orchestra.exe> <scratch folder>   (each run works in a new folder made inside it)
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { workDirOrExit } from './e2e-workdir.mjs';

const [exe, scratch] = process.argv.slice(2);
if (!exe || !scratch) { console.error('usage: e2e-claude-startup-ui.mjs <exe> <scratch folder>'); process.exit(2); }
const work = workDirOrExit(scratch, 'claude-startup-ui');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const P = (...x) => path.join(work, ...x);
for (const d of ['data', 'wv']) fs.mkdirSync(P(d), { recursive: true });
fs.writeFileSync(P('data/state.json'), JSON.stringify({
  version: 1, activeId: 'ws-ui', hosts: [], ignoredDirs: [], customThemes: [], savedWorkspaces: [], accounts: [],
  settings: { restoreClaudeSessions: false, closeToTray: false, captureUsage: true, usageQuery: false, language: 'en', mcpEnabled: false, agentEnv: [] },
  workspaces: [{ id: 'ws-ui', name: 'UI', cols: [1], rows: [1], panes: [] }],
}, null, 2));
const env = {};
for (const [k, v] of Object.entries(process.env)) if (!/^(CLAUDE|NO_COLOR|ORCHESTRA_|TERM$|WEBVIEW2_)/i.test(k)) env[k] = v;
Object.assign(env, { ORCHESTRA_DATA_DIR: P('data'), ORCHESTRA_HISTORY_INDEX: 'off', WEBVIEW2_USER_DATA_FOLDER: P('wv'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9349' });

const out = { ok: true, checks: [] };
const check = (name, got, want) => { const ok = JSON.stringify(got) === JSON.stringify(want); out.checks.push({ name, ok, got, want }); if (!ok) out.ok = false; };
const saved = () => JSON.parse(fs.readFileSync(P('data/state.json'), 'utf8')).settings ?? {};
const flags = () => { const f = P('data', 'bin', 'orchestra-settings.json'); return fs.existsSync(f) ? JSON.parse(fs.readFileSync(f, 'utf8')) : {}; };
const app = spawn(exe, [], { env, stdio: 'ignore' });
try {
  let t;
  for (let i = 0; i < 60 && !t; i++) { try { t = (await (await fetch('http://127.0.0.1:9349/json')).json()).find((x) => x.type === 'page'); } catch { await sleep(500); } }
  if (!t) throw new Error('no CDP');
  const ws = new WebSocket(t.webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener('open', r, { once: true }));
  let n = 0; const pend = new Map();
  ws.addEventListener('message', (e) => { const m = JSON.parse(e.data); if (m.id && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); } });
  const send = (method, params = {}) => new Promise((r) => { const id = ++n; pend.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
  const ev = async (x) => (await send('Runtime.evaluate', { expression: x, returnByValue: true, awaitPromise: true })).result?.result?.value;
  const w = await send('Browser.getWindowForTarget');
  await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { windowState: 'normal' } });
  await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { left: -4000, top: 0, width: 1280, height: 860 } });
  for (let i = 0; i < 40 && !(await ev('!!document.querySelector(".sidebar, aside, main")')); i++) await sleep(250);
  await sleep(800);
  const key = async (k, code, vk, modifiers = 0) => { for (const type of ['rawKeyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key: k, code, windowsVirtualKeyCode: vk, modifiers }); };
  const center = (sel) => ev('(() => { const e = ' + sel + '; if (!e) return null; e.scrollIntoView({ block: "center" }); const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()');
  const click = async (sel) => { const c = await center(sel); if (!c) throw new Error('not found: ' + sel); for (const type of ['mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x: c[0], y: c[1], button: 'left', clickCount: 1 }); await sleep(300); };
  await key(',', 'Comma', 188, 2); // Ctrl+,
  await sleep(600);
  await click('[...document.querySelectorAll("button")].find((b) => b.textContent.trim().startsWith("Agents"))');
  const sw = (l) => 'document.querySelector(\'button[role=switch][aria-label="' + l + '"]\')';
  const TRUST = 'Don’t ask to trust the folder';
  check('switches off on open', [await ev(sw(TRUST) + '?.getAttribute("aria-checked")'), await ev(sw('Bypass permissions') + '?.getAttribute("aria-checked")')], ['false', 'false']);
  await click(sw(TRUST));
  await click(sw('Bypass permissions'));
  const inp = 'document.querySelector(\'input.num[aria-label="Subagents at once"]\')';
  const type = async (txt) => { await click(inp); await key('a', 'KeyA', 65, 2); await send('Input.insertText', { text: txt }); await key('Tab', 'Tab', 9); await sleep(500); };
  await type('7');
  await sleep(1500);
  let s = saved();
  check('state.json: claudeTrustFolder', s.claudeTrustFolder, true);
  check('state.json: claudeBypass', s.claudeBypass, true);
  check('state.json: agentEnv with the cap 7', s.agentEnv, [{ key: 'CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS', value: '7' }]);
  check('orchestra-settings.json with skipDangerousModePermissionPrompt', flags().skipDangerousModePermissionPrompt, true);
  await type('abc');
  await sleep(1200);
  check('«abc»: warning visible', await ev(inp + '.getAttribute("aria-invalid") + " | " + (document.querySelector("small.bad")?.textContent ?? "")'), 'true | Whole number from 1 to 9999');
  check('«abc»: not saved (still 7)', saved().agentEnv, [{ key: 'CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS', value: '7' }]);
  const shot = await send('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(P('settings-agents.png'), Buffer.from(shot.result.data, 'base64'));
  await type('');
  await click(sw('Bypass permissions'));
  await sleep(1500);
  s = saved();
  check('emptying the number removes the row', s.agentEnv, []);
  check('bypass off again', s.claudeBypass, false);
  check('orchestra-settings.json without skipDangerousModePermissionPrompt', flags().skipDangerousModePermissionPrompt, undefined);
  ws.close();
} catch (e) { out.ok = false; out.error = String(e); }
finally { try { execFileSync('taskkill', ['/PID', String(app.pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* */ } console.log(JSON.stringify(out, null, 1)); }
