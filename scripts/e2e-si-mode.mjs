// TOOL: REAL run of the Super Intelligence mode. ISOLATED Orchestra (its own ORCHESTRA_DATA_DIR + WEBVIEW2_USER_DATA_FOLDER,
// window off the screens) with one Claude pane of a TEST account in a scratch git repo. Second Opinion reaches that session
// through the repo's own `.mcp.json` (no account file is written by this script), with one advisor: Claude Haiku on the
// same test account. Real input over CDP: the level is chosen in the pane's SI menu and the prompts are typed in the terminal.
//   1. trivial question            → the Stop hook allows (no block)
//   2. small edit, ordinary file   → allows (trigger "risk")
//   3. edit under net/             → Stop blocked once ("sensitive path"), the agent consults Second Opinion, then it ends
// If the account is out of quota it stops there and says so (everything up to the model is still checked).
// It spends a few thousand tokens of the test account. CAREFUL: the sidebar of the screenshots lists this machine's agent
// accounts (names, emails): keep them out of the repository. Writes <work>/result.json, <work>/si-*.png and prints the excerpts.
// Usage: node scripts/e2e-si-mode.mjs <orchestra.exe> <scratch folder> <test account CLAUDE_CONFIG_DIR> [model]
// (each run works in a new folder made inside the scratch folder: <work> below)
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { workDirOrExit } from './e2e-workdir.mjs';

const [exe, scratch, accDir] = process.argv.slice(2);
if (!exe || !scratch || !accDir) { console.error('usage: e2e-si-mode.mjs <exe> <scratch folder> <accDir>'); process.exit(2); }
const work = workDirOrExit(scratch, 'si-mode', [accDir]);
const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const P = (...x) => path.join(work, ...x);
// A free port of our own: a fixed one may belong to another isolated instance running at the same time.
const PORT = await new Promise((r) => { const srv = net.createServer(); srv.listen(0, '127.0.0.1', () => { const p = srv.address().port; srv.close(() => r(p)); }); });

for (const d of ['data/addons/second-opinion', 'wv', 'repo/net', 'repo/.claude']) fs.mkdirSync(P(d), { recursive: true });

// ---- scratch repo ----
fs.writeFileSync(P('repo/notes.txt'), 'notes\n');
fs.writeFileSync(P('repo/net/proto.txt'), 'version = 1\nport = 7777\n');
const bundle = path.join(ROOT, 'src-tauri', 'addons', 'second-opinion.mjs');
fs.writeFileSync(P('repo/.mcp.json'), JSON.stringify({ mcpServers: { 'second-opinion': { command: 'node', args: [bundle], env: { SECOND_OPINION_DATA_DIR: P('data/addons/second-opinion') } } } }, null, 2));
// A cheaper model for the pane, set in the scratch repo's own settings (optional 4th argument; default sonnet).
fs.writeFileSync(P('repo/.claude/settings.local.json'), JSON.stringify({ enableAllProjectMcpServers: true, model: process.argv[5] || 'sonnet' }, null, 2));
const git = (...a) => execFileSync('git', a, { cwd: P('repo'), stdio: 'ignore' });
git('init', '-q'); git('add', '-A'); git('-c', 'user.name=e2e', '-c', 'user.email=e2e@example.invalid', 'commit', '-q', '-m', 'init');

// ---- Second Opinion: one advisor, Claude Haiku on the test account ----
const tpl = JSON.parse(fs.readFileSync(path.join(ROOT, 'addons', 'second-opinion', 'models.default.json'), 'utf8'));
tpl.accounts = (tpl.accounts ?? []).map((a) => ({ ...a, enabled: false }));
tpl.accounts.push({ id: 't2', label: 'T2', dir: accDir, enabled: true, type: 'claude' });
for (const m of Object.values(tpl.models ?? {})) m.enabled = false;
tpl.models['claude-haiku'] = { label: 'Claude Haiku', provider: 'claude', id: 'haiku', enabled: true };
tpl.ask_default = 'claude-haiku';
if (Array.isArray(tpl.panel)) tpl.panel = ['claude-haiku'];
fs.writeFileSync(P('data/addons/second-opinion/models.json'), JSON.stringify(tpl, null, 2));

// ---- Orchestra state: hooks armed, the pane with no level yet (it is chosen in the UI) ----
const accId = 'acc-e2e';
const paneId = 't-si1';
fs.writeFileSync(P('data/state.json'), JSON.stringify({
  version: 1, activeId: 'ws-e2e', hosts: [], ignoredDirs: [], customThemes: [], savedWorkspaces: [],
  accounts: [{ id: accId, name: 'E2E', dir: accDir, isDefault: false, provider: 'claude', color: '#c58af9' }],
  settings: {
    restoreClaudeSessions: false, closeToTray: false, captureUsage: true, usageQuery: false, autoCompact: false, language: 'en', mcpEnabled: false,
    claudeTrustFolder: false, claudeBypass: true, agentEnv: [], siHooks: true, siDefault: 'off', siTrigger: 'risk',
  },
  workspaces: [{ id: 'ws-e2e', name: 'E2E', cols: [1], rows: [1], focusId: paneId, panes: [{
    id: paneId, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'agent', icon: 'bot', title: 'Claude · E2E', ref: accId,
    spec: { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', "& claude --settings '" + P('data', 'bin', 'orchestra-settings.json') + "'"], cwd: P('repo'), env: { CLAUDE_CONFIG_DIR: accDir, ORCHESTRA_ACCOUNT: accId } },
  }] }],
}, null, 2));

const env = {};
for (const [k, v] of Object.entries(process.env)) if (!/^(CLAUDE|NO_COLOR|ORCHESTRA_|TERM$|WEBVIEW2_|SECOND_OPINION_)/i.test(k)) env[k] = v;
Object.assign(env, { ORCHESTRA_DATA_DIR: P('data'), ORCHESTRA_HISTORY_INDEX: 'off', WEBVIEW2_USER_DATA_FOLDER: P('wv'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT} --disable-gpu --disable-3d-apis` });

const out = { ok: true, checks: [], turns: [] };
const check = (name, got, want) => { const ok = JSON.stringify(got) === JSON.stringify(want); out.checks.push({ name, ok, got, want }); if (!ok) out.ok = false; };
const hookLog = () => { try { return fs.readFileSync(P('data/si/hook.log'), 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)); } catch { return []; } };
const projects = path.join(accDir, 'projects');
const projDir = () => { // READ only: the session's transcript
  const want = P('repo').replace(/[^A-Za-z0-9]/g, '-').toLowerCase();
  const d = fs.existsSync(projects) ? fs.readdirSync(projects).find((n) => n.toLowerCase() === want) : null;
  return d ? path.join(projects, d) : null;
};
const transcript = () => {
  const d = projDir(); if (!d) return [];
  const f = fs.readdirSync(d).filter((n) => n.endsWith('.jsonl')).map((n) => path.join(d, n)).filter((p) => fs.statSync(p).mtimeMs >= started).sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs)[0];
  if (!f) return [];
  out.transcript = f;
  return fs.readFileSync(f, 'utf8').split('\n').filter(Boolean).map((l) => { try { return JSON.parse(l); } catch { return null; } }).filter(Boolean);
};
const started = Date.now() - 1000;
let app;
const killApp = () => { try { execFileSync('taskkill', ['/PID', String(app.pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* already dead */ } };

try {
  app = spawn(exe, [], { env, stdio: ['ignore', fs.openSync(P('app.log'), 'w'), fs.openSync(P('app.err'), 'w')] });
  app.on('exit', (c) => { out.appExit = c; });
  let t;
  for (let i = 0; i < 80 && !t; i++) { try { t = (await (await fetch(`http://127.0.0.1:${PORT}/json`)).json()).find((x) => x.type === 'page'); } catch { await sleep(500); } }
  if (!t) throw new Error('no CDP');
  const ws = new WebSocket(t.webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener('open', r, { once: true }));
  let n = 0; const pend = new Map();
  ws.addEventListener('message', (e) => { const m = JSON.parse(e.data); if (m.id && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); } });
  let closed = false;
  ws.addEventListener('close', () => { closed = true; for (const r of pend.values()) r({}); pend.clear(); });
  const send = (method, params = {}) => new Promise((r) => { if (closed) return r({}); const id = ++n; pend.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
  const ev = async (x) => (await send('Runtime.evaluate', { expression: x, returnByValue: true, awaitPromise: true })).result?.result?.value;
  const w = await send('Browser.getWindowForTarget');
  await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { windowState: 'normal' } });
  await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { left: -4000, top: 0, width: 1280, height: 860 } });
  const key = async (k, code, vk, extra = {}) => { for (const type of ['rawKeyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key: k, code, windowsVirtualKeyCode: vk, ...extra }); };
  const enter = async () => { await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, text: '\r' }); await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 }); };
  const center = (sel) => ev('(() => { const e = ' + sel + '; if (!e) return null; const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()');
  const click = async (sel) => { const c = await center(sel); if (!c) throw new Error('not found: ' + sel); for (const type of ['mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x: c[0], y: c[1], button: 'left', clickCount: 1 }); await sleep(250); };
  const screen = () => ev("[...document.querySelectorAll('.xterm-rows')].map((r) => r.innerText).join('\\n')");
  const flat = (s) => (s ?? '').replace(/\s+/g, '').toLowerCase();
  const shot = async (name) => { const s = await send('Page.captureScreenshot', { format: 'png' }); fs.writeFileSync(P(name), Buffer.from(s.result.data, 'base64')); };
  const indicator = () => ev('document.querySelector(\'[data-testid="si-indicator"]\')?.innerText.replace(/\\s+/g, " ").trim() ?? null');
  const termRows = () => ev("(() => { const e = document.querySelector('.xterm-screen'); return e ? Math.round(e.getBoundingClientRect().height) : 0; })()");

  // ---- wait for Claude's prompt (accepting the folder trust question as a person would) ----
  let ready = false;
  for (let i = 0; i < 120 && !ready; i++) {
    await sleep(500);
    if (closed) throw new Error('the app window closed');
    if (i === 12 || i === 30) (out.early ??= []).push((await screen() ?? '').slice(0, 1500));
    const f = flat(await screen());
    // The folder trust question (with a .mcp.json it defaults to "No, exit"): answered as a person would, Down + Enter.
    if (f.includes('yes,itrustthisfolder') && !f.includes("didn'tstart")) { await click("document.querySelector('.xterm-screen')"); await key('ArrowDown', 'ArrowDown', 40); await sleep(300); await enter(); await sleep(2500); continue; }
    ready = f.includes('bypasspermissionson');
  }
  check('claude started in the pane (bypass on)', ready, true);
  if (!ready) { out.screen = (await screen() ?? '').slice(-1500); await shot('si-fail.png'); throw new Error('claude did not start'); }
  await sleep(2500);
  const hBefore = await termRows();
  check('launched with the hooks settings file', JSON.parse(fs.readFileSync(P('data/state.json'), 'utf8')).workspaces[0].panes[0].siHooked, true);
  check('no indicator while the level is off', await indicator(), null);

  // ---- choose the level in the pane's SI menu (real clicks) ----
  await click("document.querySelector('button.sibtn')");
  await click('[...document.querySelectorAll(\'[role="menuitemradio"]\')].find((b) => /^Consult\\b/.test(b.querySelector(".l")?.textContent.trim() ?? ""))');
  await sleep(1500);
  check('state.json: pane level', JSON.parse(fs.readFileSync(P('data/state.json'), 'utf8')).workspaces[0].panes[0].si, 'consult');
  check('si/config.json: pane level', JSON.parse(fs.readFileSync(P('data/si/config.json'), 'utf8')).panes, { [paneId]: 'consult' });
  if (!out.ok) { out.menu = await ev('document.body.innerText.slice(0, 1500)'); await shot('si-fail.png'); throw new Error('the level was not set'); }
  out.indicatorIdle = await indicator();
  check('the indicator does not resize the terminal', await termRows(), hBefore);
  await shot('si-idle.png');

  // ---- prompts ----
  const turn = async (name, prompt, maxSec) => {
    const before = hookLog().length;
    await click("document.querySelector('.xterm-screen')");
    await send('Input.insertText', { text: prompt });
    await sleep(600);
    await enter();
    const seen = { name, prompt, indicators: [] };
    let stops = 0; let lastStop = 0; let shotDue = false;
    for (let i = 0; i < maxSec * 2; i++) {
      await sleep(500);
      const ind = await indicator();
      if (ind && seen.indicators.at(-1) !== ind) seen.indicators.push(ind);
      if (i % 6 === 5 && /hityour(weekly|session|5-hour|usage)?limit|usagelimitreached/.test(flat(await screen()))) {
        seen.hooks = hookLog().slice(before).map((l) => `${l.event}:${l.decision} ${l.ms}ms`); out.turns.push(seen); out.limit = true; await shot('si-limit.png');
        throw new Error('the test account is out of quota (Claude Code says so in the pane): the model turns cannot run');
      }
      if (!shotDue && ind && /consult due|blocked/.test(ind)) { shotDue = true; await shot('si-' + name + '-due.png'); }
      const log = hookLog().slice(before);
      const st = log.filter((l) => l.event === 'Stop');
      if (st.length !== stops) { stops = st.length; lastStop = Date.now(); }
      // The turn is over when the last Stop was allowed and nothing else has come for a while.
      if (st.length && st.at(-1).decision === 'allow' && Date.now() - lastStop > 6000) break;
    }
    seen.hooks = hookLog().slice(before).map((l) => `${l.event}:${l.decision}${l.reason ? '(' + l.reason + ')' : ''} ${l.ms}ms`);
    out.turns.push(seen);
    return seen;
  };

  const t1 = await turn('trivial', 'What is 17 + 25? Answer with the number only.', 90);
  check('trivial question: not blocked', t1.hooks.filter((h) => h.startsWith('Stop:')).map((h) => h.split(' ')[0]), ['Stop:allow']);
  const t2 = await turn('small', 'Append the line "hello" to notes.txt. Do nothing else.', 120);
  check('small edit of an ordinary file: not blocked (trigger: risk)', t2.hooks.filter((h) => h.startsWith('Stop:')).map((h) => h.split(' ')[0]), ['Stop:allow']);
  const t3 = await turn('risk', 'In net/proto.txt change version from 1 to 2. Do nothing else.', 420);
  const stops3 = t3.hooks.filter((h) => h.startsWith('Stop:')).map((h) => h.split(' ')[0].replace(/\(.*/, ''));
  check('edit under net/: blocked once, then allowed', stops3, ['Stop:block', 'Stop:allow']);
  await sleep(4000);
  out.indicatorAfter = await indicator();
  await shot('si-after.png');
  out.treeRow = await ev('document.querySelector(\'[data-testid="si-row"]\')?.innerText.replace(/\\s+/g, " ").trim() ?? null');

  // ---- what the transcript says (read only) ----
  const lines = transcript();
  const texts = (l) => (Array.isArray(l.message?.content) ? l.message.content : []);
  const feedback = lines.filter((l) => l.type === 'user' && JSON.stringify(l.message?.content ?? '').includes('Stop hook feedback'));
  const consults = lines.flatMap((l) => (l.type === 'assistant' ? texts(l).filter((c) => c.type === 'tool_use' && /^mcp__.*second-opinion__ask/.test(c.name)) : []));
  check('transcript: one Stop hook feedback', feedback.length, 1);
  check('transcript: the agent called Second Opinion after it', consults.length >= 1, true);
  out.feedback = feedback.map((l) => JSON.stringify(l.message.content).slice(0, 700));
  out.consults = consults.map((c) => ({ tool: c.name, input: JSON.stringify(c.input).slice(0, 400) }));
  const resultOf = (id) => lines.flatMap((l) => (l.type === 'user' ? texts(l).filter((c) => c.type === 'tool_result' && c.tool_use_id === id) : []))[0];
  out.consultResult = consults[0] ? JSON.stringify(resultOf(consults[0].id)?.content ?? null).slice(0, 600) : null;
  out.lastAssistant = lines.filter((l) => l.type === 'assistant').flatMap((l) => texts(l).filter((c) => c.type === 'text').map((c) => c.text)).at(-1)?.slice(0, 400) ?? null;
  out.context = lines.filter((l) => JSON.stringify(l).includes('[Orchestra SI]') && (l.type === 'attachment' || l.type === 'system' || l.isMeta)).slice(0, 1).map((l) => JSON.stringify(l).slice(0, 400));
  check('files: both edits were made', [fs.readFileSync(P('repo/notes.txt'), 'utf8').includes('hello'), /version\s*=\s*2/.test(fs.readFileSync(P('repo/net/proto.txt'), 'utf8'))], [true, true]);
  out.hookLog = hookLog();
  ws.close();
} catch (e) { out.ok = false; out.error = String(e?.stack ?? e); }
finally {
  killApp();
  fs.writeFileSync(P('result.json'), JSON.stringify(out, null, 1));
  console.log(JSON.stringify({ ok: out.ok, error: out.error, checks: out.checks.map((c) => (c.ok ? 'PASS ' : 'FAIL ') + c.name + (c.ok ? '' : ' got=' + JSON.stringify(c.got))) }, null, 1));
}
