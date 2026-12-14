// TOOL: end to end of the Second Opinion addon in an ISOLATED Orchestra, driven through CDP (UI in English).
// ORCHESTRA_SO_HOME = <work>/home (test account .claude-x with a "consejo" entry and another foreign one that are not touched),
// its own ORCHESTRA_DATA_DIR + WEBVIEW2_USER_DATA_FOLDER, every real agent folder in ignoredDirs and theme sync off.
// Before and after it looks at the real config files (~/.claude*, ~/.codex*, ~/.gemini, ~/.antigravity*, ~/.opencode*)
// to check that none was written.
// Usage: node scripts/e2e-second-opinion.mjs <orchestra.exe> <scratch folder> [--no-node]
//   (each run works in a new folder made inside the scratch folder: <work> above)
//   normal:    ticks the .claude-x account → entry written, `claude mcp list` sees it connected; unticks → removed.
//   --no-node: PATH without Node: the card says so and does not let you tick or apply.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { workDirOrExit } from './e2e-workdir.mjs';

const args = process.argv.slice(2);
const noNode = args.includes('--no-node');
const [exe, scratch] = args.filter((a) => !a.startsWith('--'));
if (!exe || !scratch) { console.error('usage: e2e-second-opinion.mjs <exe> <scratch folder> [--no-node]'); process.exit(2); }
const work = workDirOrExit(scratch, 'second-opinion');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const P = (...x) => path.join(work, ...x);
const REAL = process.env.USERPROFILE;
const PORT = 9349;

// ---- real files being watched ----
const AGENT_RE = /^\.(claude|codex|opencode|antigravity|gemini)/i;
const WATCH = new Set(['.claude.json', 'settings.json', 'config.toml', 'mcp_config.json', 'opencode.json', 'opencode.jsonc']);
function watched() {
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
const snapshot = () => Object.fromEntries(watched().map((f) => { const s = fs.statSync(f); return [f, { m: s.mtimeMs, so: fs.readFileSync(f, 'utf8').includes('second-opinion') }]; }));
const realDirs = fs.readdirSync(REAL, { withFileTypes: true }).filter((e) => e.isDirectory() && AGENT_RE.test(e.name)).map((e) => path.join(REAL, e.name));

// ---- test environment ----
for (const d of ['home/.claude-x', 'home/.antigravity-test/.gemini/antigravity-cli', 'data', 'wv']) fs.mkdirSync(P(d), { recursive: true });
const ACC = P('home', '.claude-x');
const AGY = P('home', '.antigravity-test');
const foreign = { consejo: { type: 'stdio', command: 'node', args: ['C:/x/consejo/server.mjs'], env: {} }, otro: { type: 'stdio', command: 'cmd', args: ['/c', 'echo'], env: {} } };
// The folder `claude mcp list` is launched from is trusted (otherwise it does not check the servers).
const trust = Object.fromEntries([P('home'), P('home').replaceAll('\\', '/')].map((k) => [k, { hasTrustDialogAccepted: true }]));
fs.writeFileSync(path.join(ACC, '.claude.json'), JSON.stringify({ mcpServers: foreign, projects: trust }, null, 2));
const state = {
  version: 1, activeId: 'ws-e2e', hosts: [], accounts: [], ignoredDirs: realDirs, customThemes: [], savedWorkspaces: [],
  settings: { closeToTray: false, captureUsage: false, usageQuery: false, autoCompact: false, language: 'en', claudeThemes: false, claudeThemeSet: false, restoreClaudeSessions: false },
  workspaces: [{ id: 'ws-e2e', name: 'E2E', cols: [1], rows: [1], focusId: null, panes: [] }],
};
fs.writeFileSync(P('data/state.json'), JSON.stringify(state, null, 2));

const env = {};
for (const [k, v] of Object.entries(process.env)) if (!/^(CLAUDE|NO_COLOR|ORCHESTRA_|TERM$|WEBVIEW2_|SECOND_OPINION|CODEX_HOME)/i.test(k)) env[k] = v;
const pathKey = Object.keys(env).find((k) => k.toLowerCase() === 'path') ?? 'PATH';
if (noNode) env[pathKey] = env[pathKey].split(';').filter((d) => d && !fs.existsSync(path.join(d, 'node.exe'))).join(';');
// ORCHESTRA_SO_HOME: user folder of the addon (changing USERPROFILE for the process leaves WebView2 without CDP); the rest
// of Orchestra sees the real one but with every agent folder in ignoredDirs. AGY_CLI_FORCE_FILE_TOKEN_STORAGE: never the keychain.
Object.assign(env, { AGY_CLI_FORCE_FILE_TOKEN_STORAGE: '1', ORCHESTRA_SO_HOME: P('home'), ORCHESTRA_DATA_DIR: P('data'), ORCHESTRA_HISTORY_INDEX: 'off', WEBVIEW2_USER_DATA_FOLDER: P('wv'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}` });

let app;
const killApp = () => { try { execFileSync('taskkill', ['/PID', String(app.pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* already dead */ } };
async function cdp() {
  let targets;
  for (let i = 0; i < 80 && !targets; i++) { try { targets = (await (await fetch(`http://127.0.0.1:${PORT}/json`)).json()).filter((t) => t.type === 'page'); if (!targets.length) targets = undefined; } catch { await sleep(500); } }
  if (!targets) throw new Error('no CDP');
  const ws = new WebSocket(targets[0].webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener('open', r, { once: true }));
  let n = 0; const pend = new Map();
  ws.addEventListener('message', (e) => { const m = JSON.parse(e.data); if (m.id && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); } });
  const send = (method, params = {}) => new Promise((r) => { const id = ++n; pend.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
  const ev = async (expr) => (await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
  try { const w = await send('Browser.getWindowForTarget'); if (w.result) await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { windowState: 'minimized' } }); } catch { /* not minimized */ }
  return { ev, send, close: () => ws.close() };
}
const waitEv = async (ev, expr, ms, what) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { const v = await ev(expr); if (v) return v; await sleep(400); } throw new Error('timeout: ' + what); };
const out = { ok: true, checks: [] };
const check = (name, got, want) => { const ok = JSON.stringify(got) === JSON.stringify(want); out.checks.push({ name, ok, got, want }); if (!ok) out.ok = false; };
const entries = () => Object.keys(JSON.parse(fs.readFileSync(path.join(ACC, '.claude.json'), 'utf8')).mcpServers || {}).sort();
const rowOf = (txt) => `[...document.querySelectorAll('[data-testid=so-agents] li')].find((li) => li.textContent.includes('${txt}'))`;
const row = rowOf('.claude-x');
const rowAgy = rowOf('.antigravity-test');
const where = (exe) => execFileSync('where', [exe], { encoding: 'utf8' }).split(/\r?\n/)[0].trim();
const AGY_EXE = where('agy.exe'), CLAUDE_EXE = where('claude.exe');
const agyCli = (...a) => { try { return execFileSync(AGY_EXE, a, { env: { ...env, USERPROFILE: AGY }, cwd: work, encoding: 'utf8', timeout: 90000 }); } catch (e) { return `ERROR ${e.message}`; } };
const agyFile = path.join(AGY, '.gemini', 'config', 'mcp_config.json');

const before = snapshot();
let c;
try {
  app = spawn(exe, [], { env, detached: false, stdio: 'ignore' });
  c = await cdp();
  const { ev } = c;
  await waitEv(ev, `!!document.querySelector('button[title^="Settings"]')`, 30000, 'Settings button');
  await ev(`document.querySelector('button[title^="Settings"]').click()`);
  await waitEv(ev, `(() => { const b = [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Addons'); if (b) b.click(); return !!b; })()`, 10000, 'Addons tab');
  await waitEv(ev, `!!document.querySelector('[data-testid=so-node]')`, 20000, 'card loaded');
  const nodeTxt = await ev(`document.querySelector('[data-testid=so-node]').textContent`);
  const cb = `${row}?.querySelector('input[type=checkbox]')`;
  const cbAgy = `${rowAgy}?.querySelector('input[type=checkbox]')`;
  if (noNode) {
    check('no node: requirement "not found"', /not found/.test(nodeTxt), true);
    check('no node: notice visible', !!(await ev(`!!document.querySelector('[data-testid=so-no-node]')`)), true);
    check('no node: account checkbox disabled', await ev(`${cb}?.disabled`), true);
    await ev(`${cb}?.click()`);
    check('no node: Apply disabled', await ev(`document.querySelector('[data-testid=so-apply]').disabled`), true);
    check('no node: nothing written', entries(), ['consejo', 'otro']);
  } else {
    check('node found', /^found:|\sfound:/.test(nodeTxt), true);
    check('off by default', entries(), ['consejo', 'otro']);
    check('test agy account in the list', await ev(`!!${rowAgy}`), true);
    check('agy Default unticked', await ev(`[...document.querySelectorAll('[data-testid=so-agents] li')].filter((li) => li.querySelector('.so-prov')?.textContent === 'agy' && li.querySelector('b')?.textContent === 'Default').map((li) => li.querySelector('input').checked)`), [false]);
    agyCli('mcp', 'add', 'other-foreign', '--', 'node', '-e', '0');
    await ev(`${cb}.click()`);
    await ev(`${cbAgy}.click()`);
    await ev(`document.querySelector('[data-testid=so-apply]').click()`);
    check('privacy notice before switching on', !!(await waitEv(ev, `!!document.querySelector('[data-testid=so-confirm]')`, 5000, 'notice')), true);
    await ev(`document.querySelector('[data-testid=so-confirm]').click()`);
    await waitEv(ev, `${row}?.textContent.includes('registered') && !${row}?.textContent.includes('not registered')`, 60000, 'registered');
    check('switching on: entry added, the rest the same', entries(), ['consejo', 'otro', 'second-opinion']);
    const j = JSON.parse(fs.readFileSync(path.join(ACC, '.claude.json'), 'utf8')).mcpServers;
    check('consejo and otro unchanged', { consejo: j.consejo, otro: j.otro }, foreign);
    const so = j['second-opinion'];
    check('entry: node + script in the data folder', [so.command, so.args[0].startsWith(P('data'))], ['node', true]);
    check('entry: marker and host', Object.keys(so.env).sort(), ['SECOND_OPINION_DATA_DIR', 'SECOND_OPINION_ORCHESTRA_DIR']);
    const list = execFileSync(CLAUDE_EXE, ['mcp', 'list'], { env: { ...env, CLAUDE_CONFIG_DIR: ACC }, cwd: P('home'), encoding: 'utf8', timeout: 120000 });
    const line = list.split(/\r?\n/).find((l) => l.startsWith('second-opinion')) || '';
    out.claudeMcpList = line;
    check('claude mcp list: second-opinion connected', /connected/i.test(line) && !/failed/i.test(line), true);
    await waitEv(ev, `${rowAgy}?.textContent.includes('registered') && !${rowAgy}?.textContent.includes('not registered')`, 60000, 'agy registered');
    const al = agyCli('mcp', 'list');
    out.agyMcpList = al.split(/\r?\n/).filter((l) => /second-opinion|other-foreign/.test(l));
    check('agy mcp list: second-opinion and the foreign one', [/second-opinion\s+stdio\s+enabled/.test(al), /other-foreign/.test(al)], [true, true]);
    const ent = execFileSync(process.execPath, [fileURLToPath(new URL('./second-opinion-input.mjs', import.meta.url)), agyFile], { encoding: 'utf8', timeout: 60000 });
    out.agyEntry = ent.trim().split(/\r?\n/);
    check('the agy entry starts and answers (host agy)', /^CONNECTS second-opinion/.test(ent) && /SECOND_OPINION_HOST/.test(ent), true);
    await ev(`${cb}.click()`);
    await ev(`${cbAgy}.click()`);
    await ev(`document.querySelector('[data-testid=so-apply]').click()`);
    await waitEv(ev, `${row}?.textContent.includes('not registered')`, 60000, 'removed');
    check('switching off: only ours is removed', entries(), ['consejo', 'otro']);
    await waitEv(ev, `${rowAgy}?.textContent.includes('not registered')`, 60000, 'agy removed');
    check('agy switching off: only the foreign one stays', Object.keys(JSON.parse(fs.readFileSync(agyFile, 'utf8')).mcpServers || {}), ['other-foreign']);
    out.msg = await ev(`document.querySelector('[data-testid=so-msg]')?.textContent`);
  }
} catch (e) { out.ok = false; out.error = String(e); }
finally {
  try { c?.close(); } catch { /* */ }
  killApp();
  await sleep(1500);
  const after = snapshot();
  const changed = Object.keys(after).filter((f) => !before[f] || before[f].m !== after[f].m);
  out.realChanged = changed;
  check('no real config gains second-opinion', Object.keys(after).filter((f) => after[f].so && !before[f]?.so), []);
  check('no real settings.json/config.toml/mcp_config.json changes', changed.filter((f) => !f.endsWith('.claude.json')), []);
  out.watched = Object.keys(before).length;
  console.log(JSON.stringify(out, null, 1));
}
