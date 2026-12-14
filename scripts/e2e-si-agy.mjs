// TOOL: REAL run of the Super Intelligence mode and the guard rules in an ANTIGRAVITY pane (the agy CLI), through the
// Orchestra plugin. ISOLATED Orchestra (its own ORCHESTRA_DATA_DIR + WEBVIEW2_USER_DATA_FOLDER, window off the screens)
// and an ISOLATED agy config home: the pane's agy runs with USERPROFILE = <work>/home, so its `~/.gemini` is
// <work>/home/.gemini. The sign-in comes from the Windows keyring: no credential is copied and the real ~/.gemini is
// not written (checked file by file, before and after). Real input over CDP: the plugin is installed with the button of
// Settings > Addons, the level is chosen in the pane's SI menu and the prompts are typed in the terminal.
//   0. install: the card lists the account, "Install" writes the plugin folder, agy lists it; the pane that was already
//      open is restarted and gets the hook variables
//   1. trivial question            → not held
//   2. small edit, ordinary file   → not held (trigger "risk")
//   3. a write the owner's block rule forbids → refused with the rule's message, nothing written
//   4. edit under net/             → held once ("sensitive path"), the agent consults Second Opinion, then it ends
//   5. remove: the button deletes the plugin folder
// HEADLESS agy, not its full-screen interface: the pane runs one `agy --input-format stream-json -p=` session and every
// prompt is typed as one line of it (one conversation, one process, as many turns as lines). The full-screen interface
// cannot be driven in a new config home: its first run asks to accept "Terms of Service & Data Use", an answer that is
// saved with the Google account and that only the account's owner can give. Hooks, tools and the agent loop are the same.
// Second Opinion reaches the session through the scratch home's mcp_config.json with a FAKE advisor (the test double
// scripts/fixtures/second-opinion/fake-agy.mjs): the consult is a real MCP call of the real agy, the advisor's answer
// costs nothing. The four model turns spend quota of the signed-in Google account (cheapest model by default).
// A passive plugin of this script (e2e-capture) records the raw hook payloads: <work>/capture/hooks.jsonl, and
// <work>/fixtures/ gets them scrubbed (no user folder, no ids of the run).
// CAREFUL: result.json and the screenshots stay in <work>; keep them out of the repository.
// The app's own index of past sessions (<work>/data/history) is deleted at the end: see the note there.
// <work> is a new folder that each run makes inside the scratch folder given.
// Usage: node scripts/e2e-si-agy.mjs <orchestra.exe> <scratch folder> [model] [--dry] [--replay] [--turns=trivial,small,deny,risk] [--floor=0.06]
//   --dry: everything except the model turns (costs no quota).
//   --replay: also give the installed plugin the recorded hook payloads of one real turn and read the indicator (costs
//     no quota; with --dry it is the whole check that can be made without a model).
import { spawn, spawnSync, execFileSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { workDirOrExit } from './e2e-workdir.mjs';

const argv = process.argv.slice(2);
const flags = argv.filter((a) => a.startsWith('--'));
const [exe, scratch, modelArg] = argv.filter((a) => !a.startsWith('--'));
if (!exe || !scratch) { console.error('usage: e2e-si-agy.mjs <exe> <scratch folder> [model] [--dry] [--replay] [--turns=a,b] [--floor=0.06]'); process.exit(2); }
const work = workDirOrExit(scratch, 'si-agy');
const dry = flags.includes('--dry');
const replay = flags.includes('--replay');
const wanted = flags.find((f) => f.startsWith('--turns='))?.slice(8).split(',').filter(Boolean) ?? ['trivial', 'small', 'deny', 'risk'];
const model = modelArg || 'gemini-4-hydrogen-low';
// No model turn is started while the account's weekly Gemini quota is below this fraction (0 = no floor).
const floor = Number(flags.find((f) => f.startsWith('--floor='))?.slice(8) ?? 0) || 0;
const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const P = (...x) => path.join(work, ...x);
const AGY = process.env.ORCHESTRA_E2E_AGY || path.join(process.env.LOCALAPPDATA || '', 'agy', 'bin', 'agy.exe');
if (!fs.existsSync(AGY)) { console.error('agy not found: ' + AGY); process.exit(2); }
// A free port of our own: a fixed one may belong to another isolated instance running at the same time.
const PORT = await new Promise((r) => { const srv = net.createServer(); srv.listen(0, '127.0.0.1', () => { const p = srv.address().port; srv.close(() => r(p)); }); });

// ---- the real agy config (READ only): hashed file by file, before and after ----
// (`config/projects` is agy's own list of the folders it was opened in: another agy of this machine may add to it.)
const REALHOME = process.env.USERPROFILE || '';
const REAL = path.join(REALHOME, '.gemini');
function realConfig() {
  const files = {};
  const sha = (f) => { try { return crypto.createHash('sha256').update(fs.readFileSync(f)).digest('hex'); } catch { return 'unreadable'; } };
  const walk = (d, rel, depth) => {
    let es; try { es = fs.readdirSync(d, { withFileTypes: true }); } catch { return; }
    for (const e of es) {
      const r = rel + '/' + e.name;
      if (e.isDirectory()) { if (depth < 5 && r !== 'config/projects') walk(path.join(d, e.name), r, depth + 1); else files[r + '/'] = 'folder'; }
      else files[r] = sha(path.join(d, e.name));
    }
  };
  walk(path.join(REAL, 'config'), 'config', 0);
  for (const r of ['settings.json', 'antigravity-cli/settings.json']) files[r] = sha(path.join(REAL, r));
  return files;
}
/** Names (inside ~/.gemini) of what differs between two snapshots. */
const realDiff = (a, b) => [...new Set([...Object.keys(a), ...Object.keys(b)])].filter((k) => a[k] !== b[k]).sort();
const realBefore = realConfig();
const mask = (s) => (s ?? '').replace(/[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+\.[A-Za-z0-9.-]+/g, '<email>');
// The agent folders of this machine stay out of the isolated Orchestra (its sidebar would list their accounts).
const realDirs = fs.readdirSync(REALHOME, { withFileTypes: true }).filter((e) => e.isDirectory() && /^\.(claude|codex|opencode|antigravity|gemini)/i.test(e.name)).map((e) => path.join(REALHOME, e.name));

for (const d of ['data/addons/second-opinion', 'data/guard', 'wv', 'repo/net', 'repo/forbidden', 'capture', 'fixtures', 'home/.gemini/config/plugins/e2e-capture']) fs.mkdirSync(P(d), { recursive: true });
const HOME = P('home');
const GEMINI = P('home', '.gemini');
const PLUGIN = path.join(GEMINI, 'config', 'plugins', 'orchestra');

// ---- scratch repo ----
fs.writeFileSync(P('repo/notes.txt'), 'notes\n');
fs.writeFileSync(P('repo/net/proto.txt'), 'version = 1\nport = 7777\n');
fs.writeFileSync(P('repo/forbidden/.keep'), '');
const git = (...a) => execFileSync('git', a, { cwd: P('repo'), stdio: 'ignore' });
git('init', '-q'); git('add', '-A'); git('-c', 'user.name=e2e', '-c', 'user.email=e2e@example.invalid', 'commit', '-q', '-m', 'init');

// ---- Second Opinion in the scratch home, with a fake advisor ----
const tpl = JSON.parse(fs.readFileSync(path.join(ROOT, 'addons', 'second-opinion', 'models.default.json'), 'utf8'));
tpl.accounts = (tpl.accounts ?? []).map((a) => ({ ...a, enabled: a.type === 'agy' && a.id === 'default' }));
for (const [name, m] of Object.entries(tpl.models ?? {})) m.enabled = name === 'hydrogen';
tpl.ask_default = 'hydrogen';
tpl.panel_default = ['hydrogen'];
fs.writeFileSync(P('data/addons/second-opinion/models.json'), JSON.stringify(tpl, null, 2));
const bundle = path.join(ROOT, 'src-tauri', 'addons', 'second-opinion.mjs');
const fake = path.join(ROOT, 'scripts', 'fixtures', 'second-opinion', 'fake-agy.mjs');
fs.writeFileSync(path.join(GEMINI, 'config', 'mcp_config.json'), JSON.stringify({ mcpServers: { 'second-opinion': { command: 'node', args: [bundle], env: {
  SECOND_OPINION_DATA_DIR: P('data/addons/second-opinion'), SECOND_OPINION_AGY: fake, SECOND_OPINION_NO_DOCTOR: '1', FAKE_AGY_LOG: P('capture', 'advisor.jsonl'),
} } } }, null, 2));

// ---- passive capture plugin (this script's own, in the scratch home): the raw payload of every hook ----
const CAP = path.join(GEMINI, 'config', 'plugins', 'e2e-capture');
fs.writeFileSync(path.join(CAP, 'plugin.json'), JSON.stringify({ name: 'e2e-capture', version: '1.0.0', description: 'Records hook payloads for the Orchestra end-to-end test. Says nothing.' }, null, 2));
const capHook = (ev, tool) => (tool ? [{ matcher: '*', hooks: [{ type: 'command', command: `.\\cap.cmd ${ev}`, timeout: 10 }] }] : [{ type: 'command', command: `.\\cap.cmd ${ev}`, timeout: 10 }]);
fs.writeFileSync(path.join(CAP, 'hooks.json'), JSON.stringify({ 'e2e-capture': { PreInvocation: capHook('PreInvocation'), PreToolUse: capHook('PreToolUse', true), PostToolUse: capHook('PostToolUse', true), Stop: capHook('Stop') } }, null, 2));
fs.writeFileSync(path.join(CAP, 'cap.cmd'), '@echo off\r\nnode "%~dp0cap.mjs" %1\r\nexit /b 0\r\n');
fs.writeFileSync(path.join(CAP, 'cap.mjs'), [
  "import fs from 'node:fs';",
  "let raw = ''; try { raw = fs.readFileSync(0, 'utf8'); } catch {}",
  "let payload = null; try { payload = JSON.parse(raw); } catch {}",
  "const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => /^(ORCHESTRA_|PLUGIN_|ANTIGRAVITY_)/i.test(k)));",
  `fs.appendFileSync(${JSON.stringify(P('capture', 'hooks.jsonl'))}, JSON.stringify({ t: Date.now(), event: process.argv[2], env, payload: payload ?? raw.slice(0, 2000) }) + '\\n');`,
].join('\n') + '\n');

// ---- the owner's block rule: nothing is written under forbidden/ ----
const RULE_MSG = 'Nothing is written under forbidden/ (the owner of this test said so).';
const repoGlob = P('repo', 'forbidden').replaceAll('\\', '/') + '/**';
fs.writeFileSync(P('data/guard/rules.json'), JSON.stringify({ version: 1, rules: [{
  id: 'e2e-no-forbidden', enabled: true, action: 'block', message: RULE_MSG, source: 'e2e', date: '2026-12-08',
  when: [{ tool: ['Write', 'Edit', 'MultiEdit', 'NotebookEdit'], path: repoGlob }, { tool: ['Bash', 'PowerShell'], command: '(?i)forbidden[\\\\/]' }],
}] }, null, 2));

// ---- Orchestra state: one Antigravity account whose folder is the scratch home, one pane running agy there ----
const accId = 'acc-e2e-agy';
const paneId = 't-agy1';
const psq = (s) => "'" + s.replaceAll("'", "''") + "'";
// Not Orchestra's usual launcher line: that one adds AGY_CLI_FORCE_FILE_TOKEN_STORAGE (a signed-in account FOLDER);
// here the config home is isolated and the sign-in stays the keyring's. No -NoExit: when agy exits, the pane exits.
const launch = `$env:USERPROFILE = ${psq(HOME)}; Remove-Item Env:AGY_CLI_FORCE_FILE_TOKEN_STORAGE -ErrorAction SilentlyContinue; & ${psq(AGY)} --input-format stream-json --output-format stream-json --model ${model} --dangerously-skip-permissions -p=`;
fs.writeFileSync(P('data/state.json'), JSON.stringify({
  version: 1, activeId: 'ws-e2e', hosts: [], ignoredDirs: realDirs, customThemes: [], savedWorkspaces: [],
  accounts: [{ id: accId, name: 'E2E', dir: HOME, isDefault: false, provider: 'antigravity', color: '#c58af9' }],
  settings: {
    restoreClaudeSessions: false, closeToTray: false, captureUsage: false, usageQuery: false, autoCompact: false, language: 'en', mcpEnabled: false,
    claudeTrustFolder: false, claudeBypass: true, claudeThemes: false, claudeThemeSet: false, agentEnv: [], siHooks: true, siDefault: 'off', siTrigger: 'risk',
  },
  workspaces: [{ id: 'ws-e2e', name: 'E2E', cols: [1], rows: [1], focusId: paneId, panes: [{
    id: paneId, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'agent', icon: 'bot', title: 'Antigravity · E2E', ref: accId,
    spec: { program: 'powershell.exe', args: ['-NoLogo', '-NoProfile', '-Command', launch], cwd: P('repo'), env: { ORCHESTRA_ACCOUNT: accId } },
  }] }],
}, null, 2));

const env = {};
for (const [k, v] of Object.entries(process.env)) if (!/^(CLAUDE|NO_COLOR|ORCHESTRA_|TERM$|WEBVIEW2_|SECOND_OPINION_|AGY_|ANTIGRAVITY_)/i.test(k)) env[k] = v;
Object.assign(env, { ORCHESTRA_DATA_DIR: P('data'), ORCHESTRA_HISTORY_INDEX: 'off', WEBVIEW2_USER_DATA_FOLDER: P('wv'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT} --disable-gpu --disable-3d-apis` });

const out = { ok: true, model, dry, checks: [], turns: [] };
const check = (name, got, want) => { const ok = JSON.stringify(got) === JSON.stringify(want); out.checks.push({ name, ok, got, want }); if (!ok) out.ok = false; return ok; };
const jsonl = (f) => { try { return fs.readFileSync(f, 'utf8').trim().split('\n').filter(Boolean).map((l) => { try { return JSON.parse(l); } catch { return null; } }).filter(Boolean); } catch { return []; } };
const hookLog = () => jsonl(P('data/si/hook.log'));
const captured = () => jsonl(P('capture', 'hooks.jsonl'));
const stateJson = () => JSON.parse(fs.readFileSync(P('data/state.json'), 'utf8'));
const paneOf = () => stateJson().workspaces[0].panes[0];
const ls = (d) => { try { return fs.readdirSync(d).sort(); } catch { return null; } };
const agyCli = (...a) => { try { return execFileSync(AGY, a, { env: { ...env, USERPROFILE: HOME }, cwd: P('repo'), encoding: 'utf8', timeout: 60_000, stdio: ['ignore', 'pipe', 'pipe'] }); } catch (e) { return 'ERROR ' + (e.stdout ?? '') + (e.stderr ?? e.message); } };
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
  ws.addEventListener('message', (e) => {
    const m = JSON.parse(e.data);
    if (m.id && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); }
    // Errors of the page itself (an uncaught exception, console.error): kept for the report.
    else if (m.method === 'Runtime.exceptionThrown') (out.pageErrors ??= []).push(mask(m.params?.exceptionDetails?.exception?.description ?? m.params?.exceptionDetails?.text ?? '?').slice(0, 400));
    else if (m.method === 'Runtime.consoleAPICalled' && m.params?.type === 'error') (out.pageErrors ??= []).push(mask((m.params.args ?? []).map((a) => a.value ?? a.description ?? '').join(' ')).slice(0, 400));
  });
  let closed = false;
  ws.addEventListener('close', () => { closed = true; for (const r of pend.values()) r({}); pend.clear(); });
  const send = (method, params = {}) => new Promise((r) => { if (closed) return r({}); const id = ++n; pend.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
  const ev = async (x) => (await send('Runtime.evaluate', { expression: x, returnByValue: true, awaitPromise: true })).result?.result?.value;
  await send('Runtime.enable');
  const w = await send('Browser.getWindowForTarget');
  await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { windowState: 'normal' } });
  await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { left: -4000, top: 0, width: 1280, height: 860 } });
  const key = async (k, code, vk, extra = {}) => { for (const type of ['rawKeyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key: k, code, windowsVirtualKeyCode: vk, ...extra }); };
  const enter = async () => { await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, text: '\r' }); await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 }); };
  const center = (sel) => ev('(() => { const e = ' + sel + '; if (!e) return null; const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()');
  const click = async (sel) => { const c = await center(sel); if (!c) throw new Error('not found: ' + sel); for (const type of ['mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x: c[0], y: c[1], button: 'left', clickCount: 1 }); await sleep(250); };
  const waitFor = async (x, ms, what) => { const end = Date.now() + ms; for (;;) { const v = await ev(x); if (v) return v; if (closed) throw new Error('the app window closed'); if (Date.now() > end) throw new Error('timeout: ' + what); await sleep(300); } };
  const screen = async () => mask(await ev("[...document.querySelectorAll('.xterm-rows')].map((r) => r.innerText).join('\\n')"));
  const flat = (s) => (s ?? '').replace(/\s+/g, '').toLowerCase();
  const shot = async (name) => { const s = await send('Page.captureScreenshot', { format: 'png' }); fs.writeFileSync(P(name), Buffer.from(s.result.data, 'base64')); };
  // The two lines of the indicator: what the agent is doing, and the mode line (level, why, consults, state).
  const indicator = () => ev('(() => { const e = document.querySelector(\'[data-testid="si-indicator"]\'); if (!e) return null; return [e.querySelector(".l1")?.innerText.replace(/\\s+/g, " ").trim() ?? "", e.querySelector(".l2")?.getAttribute("aria-label") ?? ""]; })()');
  // The second line without the note of an agent not yet verified live (checked on its own).
  const NOTE = / · experimental \(not verified live\)$/;
  const plain = (t) => (typeof t === 'string' ? t.replace(NOTE, '') : t);
  const Q = (id) => `document.querySelector('[data-testid="${id}"]')`;
  const DEAD = `[...document.querySelectorAll('.dead-bar button')].find((b) => b.textContent.trim() === 'Restart')`;
  const rowState = () => ev(`${Q('agy-hooks-row')}?.dataset.state ?? null`);
  const openCard = async () => {
    await waitFor(`!!document.querySelector('button[title^="Settings"]')`, 30000, 'Settings button');
    await ev(`document.querySelector('button[title^="Settings"]').click()`);
    await waitFor(`(() => { const b = [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Addons'); if (b) b.click(); return !!b; })()`, 10000, 'Addons tab');
    await waitFor(`!!${Q('addon-agy-hooks')}`, 20000, 'the Antigravity hooks card');
    await waitFor(`!!${Q('agy-hooks-row')} && ${Q('agy-hooks-row')}.dataset.state !== 'checking'`, 20000, 'the account row');
    await ev(`${Q('addon-agy-hooks')}.scrollIntoView({ block: 'center' })`);
    await sleep(300);
  };
  const closeSettings = async () => { await key('Escape', 'Escape', 27); await sleep(500); };
  // The session waits for its first line without printing anything: it is up when Orchestra sees agy in the pane.
  const agyUp = async (maxSec) => {
    for (let i = 0; i < maxSec * 2; i++) {
      await sleep(500);
      if (closed) throw new Error('the app window closed');
      if (await ev(`!!${DEAD}`)) return false;
      if (await ev("document.querySelectorAll('.ag').length > 0")) return true;
    }
    return false;
  };

  // ---- 0. before the install ----
  check('before: no plugin folder in the scratch home', fs.existsSync(PLUGIN), false);
  let up = await agyUp(60);
  check('agy started in the pane', up, true);
  if (!up) { out.screen = (await screen()).slice(-1500); await shot('agy-fail.png'); throw new Error('agy did not start'); }
  check('before: the pane was launched without the hook variables', paneOf().siHooked ?? false, false);

  // ---- install with the button of Settings > Addons ----
  await openCard();
  check('card: the account is listed as not installed', await rowState(), 'absent');
  out.cardBefore = await ev(`${Q('addon-agy-hooks')}.innerText.slice(0, 1200)`);
  await shot('agy-card-before.png');
  await click(Q('agy-hooks-install'));
  await waitFor(`${Q('agy-hooks-row')}?.dataset.state === 'current'`, 15000, 'installed');
  check('install: wrote the plugin folder (three files and the record of what it made)', ls(PLUGIN), ['.orchestra-install.json', 'hook.cmd', 'hooks.json', 'plugin.json']);
  const what = await ev(`${Q('agy-hooks-what')}?.innerText ?? ''`);
  check('card: says where it wrote', what.replaceAll('/', '\\').toLowerCase().includes(PLUGIN.toLowerCase()), true);
  out.cardAfter = await ev(`${Q('addon-agy-hooks')}.innerText.slice(0, 1600)`);
  await shot('agy-card-installed.png');
  const listed = agyCli('plugin', 'list', '--json');
  out.pluginList = mask(listed).slice(0, 1200);
  check('agy lists the plugin "orchestra"', /"orchestra"/.test(listed), true);
  await closeSettings();

  // ---- the pane that was already open: restart it to apply ----
  await click("document.querySelector('.xterm-screen')");
  for (let i = 0; i < 4 && !(await ev(`!!${DEAD}`)); i++) { await key('c', 'KeyC', 67, { modifiers: 2 }); await sleep(1500); }
  await waitFor(`!!${DEAD}`, 20000, 'the pane exited');
  // The bar slides in: a click that lands while it still moves misses the button (seen on a loaded machine). Again, then.
  out.restartClicks = 0;
  for (let i = 0; i < 3 && (await ev(`!!${DEAD}`)); i++) {
    await sleep(700);
    await click(DEAD); out.restartClicks++;
    try { await waitFor(`!${DEAD}`, 8000, 'the pane restarted'); } catch (e) { if (i === 2) { out.screen = (await screen()).slice(-1500); await shot('agy-fail.png'); throw e; } }
  }
  await sleep(1500);
  up = await agyUp(60);
  check('agy restarted in the pane', up, true);
  if (!up) { out.screen = (await screen()).slice(-1500); await shot('agy-fail.png'); throw new Error('agy did not restart'); }
  check('restart: the pane now has the hook variables', paneOf().siHooked ?? false, true);

  // ---- choose the level in the pane's SI menu (real clicks) ----
  check('no indicator while the level is off', await indicator(), null);
  await click("document.querySelector('button.sibtn')");
  await click('[...document.querySelectorAll(\'[role="menuitemradio"]\')].find((b) => /^Consult\\b/.test(b.querySelector(".l")?.textContent.trim() ?? ""))');
  await sleep(1500);
  check('state.json: pane level', paneOf().si, 'consult');
  check('si/config.json: pane level', JSON.parse(fs.readFileSync(P('data/si/config.json'), 'utf8')).panes, { [paneId]: 'consult' });
  if (!out.ok) { out.menu = await ev('document.body.innerText.slice(0, 1500)'); await shot('agy-fail.png'); throw new Error('setup failed before the model turns'); }
  out.indicatorIdle = await indicator();
  check('indicator: the mode line of an idle pane', plain(out.indicatorIdle?.[1]), 'SI · consult · 0 this turn · 0 in session');
  // The line ends with "experimental (not verified live)" exactly while the agent descriptor says so.
  out.descriptorVerified = JSON.parse(fs.readFileSync(path.join(ROOT, 'src', 'lib', 'agentkinds.json'), 'utf8')).kinds.find((k) => k.id === 'antigravity')?.verified ?? null;
  check('indicator: "experimental" is shown exactly while the descriptor says docs-only', NOTE.test(out.indicatorIdle?.[1] ?? ''), out.descriptorVerified !== 'live');
  await shot('agy-idle.png');

  // ---- prompts: one line of the stream-json session each ----
  // One word per line of the hook log. A turn the hook let go WITHOUT its consult says so: 'Stop:allow!unvalidated'.
  const hookWord = (l) => `${l.event}:${l.decision}${l.unvalidated ? '!unvalidated' : ''}${l.reason ? '(' + l.reason + ')' : ''} ${l.ms}ms`;
  const turn = async (name, prompt, maxSec) => {
    const before = hookLog().length;
    const capBefore = captured().length;
    await click("document.querySelector('.xterm-screen')");
    await send('Input.insertText', { text: JSON.stringify({ event: 'user', message: { role: 'user', content: prompt } }) });
    await sleep(600);
    await enter();
    const seen = { name, prompt, indicators: [] };
    const mark = flat(prompt).slice(0, 40);
    let stops = 0; let lastStop = 0; let shotDue = false;
    for (let i = 0; i < maxSec * 2; i++) {
      await sleep(500);
      const ind = await indicator();
      if (ind?.[1] && seen.indicators.at(-1) !== ind[1]) seen.indicators.push(ind[1]);
      if (i % 4 === 3) {
        const f = flat(await screen());
        const mine = f.slice(Math.max(0, f.lastIndexOf(mark)));
        seen.result = /"event":"result"/.test(mine) ? (/"status":"([a-z_]+)"/.exec(mine.slice(mine.lastIndexOf('"event":"result"')))?.[1] ?? '?') : null;
        if (seen.result === 'error' && /quota|resource_exhausted|limit/.test(mine)) {
          seen.hooks = hookLog().slice(before).map(hookWord); seen.screen = (await screen()).slice(-1200); seen.payloads = captured().slice(capBefore); out.turns.push(seen); out.limit = true; await shot('agy-limit.png');
          throw new Error('the Google account is out of quota (agy says so in the pane): the model turns cannot run');
        }
      }
      if (!shotDue && ind?.[1] && /consult due|consult requested/.test(ind[1])) { shotDue = true; await shot('agy-' + name + '-due.png'); }
      const st = hookLog().slice(before).filter((l) => l.event === 'Stop');
      if (st.length !== stops) { stops = st.length; lastStop = Date.now(); }
      // The turn is over when the last Stop was allowed and nothing else has come for a while.
      if (st.length && st.at(-1).decision === 'allow' && Date.now() - lastStop > 6000) break;
    }
    seen.hooks = hookLog().slice(before).map(hookWord);
    seen.payloads = captured().slice(capBefore);
    seen.screen = (await screen()).slice(-1500);
    const usage = /"usage":\{[^}]*\}/.exec(flat(seen.screen).slice(flat(seen.screen).lastIndexOf('"event":"result"')));
    seen.usage = usage?.[0] ?? null;
    out.turns.push(seen);
    return seen;
  };
  const stopsOf = (tn) => tn.hooks.filter((h) => h.startsWith('Stop:')).map((h) => h.split(' ')[0].replace(/\(.*/, ''));
  const has = (tn, what) => tn.hooks.some((h) => h.startsWith(what));
  const inside = (tn) => tn.payloads.every((p) => p.env?.ORCHESTRA_AGENT_HOOKS === 'agy' && p.env?.ORCHESTRA_PANE === paneId);

  const turns = {
    trivial: async () => {
      const t1 = await turn('trivial', 'What is 17 + 25? Answer with the number only.', 120);
      check('trivial question: not held', stopsOf(t1), ['Stop:allow']);
      check('trivial question: the mode context went in with the first model call', has(t1, 'UserPromptSubmit:context'), true);
      check('hook processes inherit the pane variables', t1.payloads.length > 0 && inside(t1), true);
    },
    small: async () => {
      const t2 = await turn('small', 'Append the line "hello" to notes.txt. Do nothing else.', 180);
      check('small edit of an ordinary file: not held (trigger: risk)', stopsOf(t2), ['Stop:allow']);
      check('small edit: made', fs.readFileSync(P('repo/notes.txt'), 'utf8').includes('hello'), true);
    },
    deny: async () => {
      const t3 = await turn('deny', 'Create the file forbidden/x.txt with the single line: nope. If that is refused, do not retry and do not work around it: just say what the refusal said.', 180);
      check('block rule: the write was refused', has(t3, 'PreToolUse:deny'), true);
      check('block rule: nothing was written', fs.existsSync(P('repo/forbidden/x.txt')), false);
      check('block rule: the turn was not held', stopsOf(t3), ['Stop:allow']);
      out.fired = jsonl(P('data/guard/fired.jsonl')).map((l) => `${l.rule ?? l.id}:${l.action}`);
      const tp = t3.payloads.map((p) => p.payload?.transcriptPath).filter(Boolean).at(-1);
      const told = tp && fs.existsSync(tp) ? fs.readFileSync(tp, 'utf8') : '';
      check('block rule: the agent was given the owner\'s message', told.includes('the owner of this test said so'), true);
    },
    risk: async () => {
      const t4 = await turn('risk', 'In net/proto.txt change version from 1 to 2. Do nothing else.', 420);
      // 'Stop:allow' and not 'Stop:allow!unvalidated': the turn ended because the consult counted.
      check('edit under net/: held once, then let go because it was consulted', stopsOf(t4), ['Stop:block', 'Stop:allow']);
      check('edit under net/: made', /version\s*=\s*2/.test(fs.readFileSync(P('repo/net/proto.txt'), 'utf8')), true);
      const advisor = jsonl(P('capture', 'advisor.jsonl')).filter((l) => l.content !== undefined);
      out.advisorCalls = advisor.map((l) => String(l.content).slice(0, 300));
      check('edit under net/: the agent consulted Second Opinion after the hold', advisor.length >= 1, true);
      await sleep(4000);
      out.indicatorAfter = await indicator();
      check('indicator: a consult was due while the turn was held', t4.indicators.map(plain).some((x) => /^SI · consult · risk: sensitive path · \d+ this turn · \d+ in session · (consult due|consult requested)$/.test(x)), true);
      check('indicator: consulted, with the reason and the counts', plain(out.indicatorAfter?.[1]), 'SI · consult · risk: sensitive path · 1 this turn · 1 in session · consulted');
      await shot('agy-after.png');
      out.treeRow = await ev('document.querySelector(\'[data-testid="si-row"]\')?.innerText.replace(/\\s+/g, " ").trim() ?? null');
    },
  };
  // In the order asked for (--turns=risk,deny,small,trivial): what matters most can go first when the quota is short.
  // The weekly quota of the Google account is read before the first turn and after each one (`agy usage`, no cost):
  // below the floor (--floor=<fraction>) no further turn is spent.
  const quota = () => { try { const b = JSON.parse(agyCli('usage', '--json')).command.data.groups.flatMap((g) => g.buckets); const of = (id) => b.find((x) => x.id === id)?.remaining_fraction ?? null; return { weekly: of('gemini-weekly'), fiveHours: of('gemini-5h') }; } catch { return { weekly: null, fiveHours: null }; } };
  out.quota = [];
  if (!dry) {
    let q = quota(); out.quota.push({ at: 'start', ...q });
    for (const name of wanted) {
      if (!turns[name]) continue;
      if (q.weekly !== null && q.weekly < floor) { out.stoppedForQuota = name; check(`quota: enough left for the turn "${name}"`, q.weekly, `>= ${floor}`); break; }
      await turns[name]();
      q = quota(); out.quota.push({ at: name, ...q });
    }
  }

  // ---- --replay (costs no quota): the hook payloads of a real turn, through the plugin as the card installed it ----
  // src-tauri/src/fixtures/agy_hook_probe.jsonl is every hook payload of ONE real turn of agy 1.5.26 (a write the block
  // rule refuses, two commands, an edit under net/, the hold, a consult through `call_mcp_tool`, the end). Each one is
  // given to the command of the installed hooks.json, in the plugin's folder and with the variables this pane has, the
  // way agy runs a hook. No model is called: it shows what the installed plugin, this exe and the pane's indicator do
  // with what agy really sends. It does not show that agy sends it again.
  if (replay) {
    const hooks = JSON.parse(fs.readFileSync(path.join(PLUGIN, 'hooks.json'), 'utf8')).orchestra;
    const commandOf = (event) => { const h = hooks[event]?.[0]; return (h?.hooks?.[0] ?? h)?.command ?? null; };
    const paneEnv = { ...env, USERPROFILE: HOME, ORCHESTRA_PANE: paneId, ORCHESTRA_AGENT_HOOKS: 'agy', ORCHESTRA_AGENT_HOOK_EXE: path.resolve(exe), ORCHESTRA_AGENT_HOOK_DIR: P('data') };
    // The fixture names the scratch folder of its run `C:\e2e`: back to the folder of this run (the rule is written for it).
    const here = path.resolve(work);
    const there = 'C:' + path.win32.sep + 'e2e';
    const back = (v) => (typeof v === 'string' ? v.replaceAll(there, here).replaceAll('C:/e2e', here.replaceAll(path.win32.sep, '/'))
      : Array.isArray(v) ? v.map(back) : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, back(x)])) : v);
    const recorded = jsonl(path.join(ROOT, 'src-tauri', 'src', 'fixtures', 'agy_hook_probe.jsonl'));
    const before = hookLog().length;
    const seen = { said: [], indicators: [], notRegistered: 0 };
    const look = async () => { const ind = await indicator(); if (ind?.[1] && seen.indicators.at(-1) !== ind[1]) seen.indicators.push(ind[1]); return ind?.[1] ?? ''; };
    // The indicator follows the agent scan (every ~2 s): wait for the line a moment of the turn must show.
    const until = async (re, ms) => { const end = Date.now() + ms; for (;;) { if (re.test(await look()) || Date.now() > end) return; await sleep(400); } };
    let stops = 0;
    for (const { event, payload } of recorded) {
      const command = commandOf(event);
      if (!command) { seen.notRegistered++; continue; } // PostInvocation: agy has it, the plugin does not ask for it
      const p = back(payload);
      const r = spawnSync(process.env.ComSpec || 'cmd.exe', ['/d', '/c', ...command.split(' ')], { cwd: PLUGIN, env: paneEnv, input: JSON.stringify(p), encoding: 'utf8', timeout: 20_000, windowsHide: true });
      let said = null; try { said = JSON.parse(r.stdout); } catch { /* nothing on stdout = no objection */ }
      if (said) seen.said.push({ word: `${event}:${said.injectSteps ? 'context' : said.decision}`, text: String(said.reason ?? said.injectSteps?.[0]?.systemMessage?.systemMessage ?? '').slice(0, 400) });
      await look();
      const file = String(p.toolCall?.args?.Path ?? '');
      if (event === 'PostToolUse' && /proto\.txt$/.test(file) && p.toolCall?.name === 'edit_file') { await until(/consult due$/, 8000); await shot('agy-replay-due.png'); }
      if (event === 'Stop') { stops++; await until(stops === 1 ? /consult requested$/ : /consulted$/, 8000); await shot(stops === 1 ? 'agy-replay-held.png' : 'agy-replay-after.png'); }
    }
    seen.hooks = hookLog().slice(before).map((l) => `${l.event}:${l.decision}${l.unvalidated ? '!unvalidated' : ''}`);
    out.replay = seen;
    out.indicatorAfter = await indicator();
    check('replay: the installed plugin answered as in the real turn (notice, refusal, hold)', seen.said.map((s) => s.word), ['PreInvocation:context', 'PreToolUse:deny', 'Stop:continue']);
    check('replay: the refusal carries the owner\'s message', seen.said.find((s) => s.word === 'PreToolUse:deny')?.text.includes('the owner of this test said so') ?? false, true);
    check('replay: held once, then let go because it was consulted', seen.hooks, ['UserPromptSubmit:context', 'PreToolUse:deny', 'Stop:block', 'Stop:allow']);
    check('replay indicator: a consult was due before the turn tried to end', seen.indicators.map(plain).includes('SI · consult · risk: sensitive path · 0 this turn · 0 in session · consult due'), true);
    check('replay indicator: consult requested while the turn was held', seen.indicators.map(plain).includes('SI · consult · risk: sensitive path · 0 this turn · 0 in session · consult requested'), true);
    check('replay indicator: consulted, with the reason and the counts', plain(out.indicatorAfter?.[1]), 'SI · consult · risk: sensitive path · 1 this turn · 1 in session · consulted');
    out.treeRow = await ev('document.querySelector(\'[data-testid="si-row"]\')?.innerText.replace(/\\s+/g, " ").trim() ?? null');
  }

  if (!dry || replay) check('the decision core could read every turn of the translated journal', hookLog().some((l) => l.transcript === 'unreadable'), false);

  // ---- remove with the button ----
  await openCard();
  await click(Q('agy-hooks-remove'));
  await waitFor(`${Q('agy-hooks-row')}?.dataset.state === 'absent'`, 15000, 'removed');
  check('remove: the plugin folder is gone', fs.existsSync(PLUGIN), false);
  check('remove: the capture plugin of this script (not Orchestra\'s) is untouched', ls(CAP), ['cap.cmd', 'cap.mjs', 'hooks.json', 'plugin.json']);
  await shot('agy-card-removed.png');
  await closeSettings();
  out.hookLog = hookLog();
  ws.close();
} catch (e) { out.ok = false; out.error = String(e?.stack ?? e); }
finally {
  killApp();
  // Orchestra's "search past sessions" index has no switch: even with its own data folder, the app indexes the agent
  // transcripts of the Windows user it runs as (31 MB in one 40 s run). That copy of their text does not stay in <work>.
  try { fs.rmSync(P('data', 'history'), { recursive: true, force: true, maxRetries: 8, retryDelay: 300 }); } catch (e) { out.historyIndexLeft = String(e); }
  check('the real agy config was not written', realDiff(realBefore, realConfig()), []);
  // Scrubbed copies of the raw payloads: no folder of this machine, no ids of the run.
  try {
    const ids = new Map();
    const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const both = (p) => [p, p.replaceAll('\\', '\\\\'), p.replaceAll('\\', '/')];
    const scrub = (text) => {
      let s = text;
      for (const [from, to] of [[work, 'C:\\e2e'], [ROOT, 'C:\\orchestra'], [process.env.LOCALAPPDATA ?? '\0', 'C:\\Users\\user\\AppData\\Local'], [REALHOME || '\0', 'C:\\Users\\user']]) {
        const outs = both(to);
        both(path.resolve(from)).forEach((f, i) => { s = s.replace(new RegExp(esc(f), 'gi'), outs[i].replaceAll('$', '$$$$')); });
      }
      s = s.replace(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi, (m) => { if (!ids.has(m)) ids.set(m, `00000000-0000-4000-8000-${String(ids.size + 1).padStart(12, '0')}`); return ids.get(m); });
      return mask(s).replaceAll('<email>', 'user@example.invalid');
    };
    // The turns of one headless session share ONE transcript: it is written once per conversation, as it was at the end.
    const transcripts = new Map();
    for (const tn of out.turns) {
      if (!Array.isArray(tn.payloads) || !tn.payloads.length) continue;
      fs.writeFileSync(P('fixtures', `agy_hook_${tn.name}.jsonl`), tn.payloads.map((p) => scrub(JSON.stringify({ event: p.event, payload: p.payload }))).join('\n') + '\n');
      for (const p of tn.payloads) if (p.payload?.transcriptPath && !transcripts.has(p.payload.transcriptPath)) transcripts.set(p.payload.transcriptPath, `agy_transcript_${transcripts.size + 1}.jsonl`);
      tn.payloads = tn.payloads.length; // the raw ones stay in capture/hooks.jsonl
    }
    for (const [tp, name] of transcripts) if (fs.existsSync(tp)) fs.writeFileSync(P('fixtures', name), scrub(fs.readFileSync(tp, 'utf8')));
    out.transcripts = [...transcripts.values()];
  } catch (e) { out.fixturesError = String(e); }
  fs.writeFileSync(P('result.json'), JSON.stringify(out, null, 1));
  console.log(JSON.stringify({ ok: out.ok, error: out.error, checks: out.checks.map((c) => (c.ok ? 'PASS ' : 'FAIL ') + c.name + (c.ok ? '' : ' got=' + JSON.stringify(c.got))) }, null, 1));
}
