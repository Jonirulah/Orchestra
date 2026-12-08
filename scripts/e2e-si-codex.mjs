// TOOL: REAL run of the Super Intelligence mode in a CODEX pane. This is the check that Orchestra's hooks for Codex
// still lack: they were built from Codex's documentation and source (rust-v0.174.0) on a machine without Codex CLI, so
// the product says "experimental (not verified live)" until this script passes against an installed Codex.
// It installs nothing and writes nothing in any Codex configuration: the hooks and the Second Opinion MCP server
// travel on the pane's command line (`-c …`), and the Codex account is one you name.
//
// What it does: an ISOLATED Orchestra (its own ORCHESTRA_DATA_DIR + WEBVIEW2_USER_DATA_FOLDER, window off the screens)
// with one Codex pane of a TEST account in a scratch git repo, "Hooks in Codex terminals" switched on. Real input over
// CDP: the level is chosen in the pane's SI menu and the prompts are typed in the terminal.
//   1. trivial question            -> the Stop hook allows (no block)
//   2. small edit, ordinary file   -> allows (trigger "risk")
//   3. edit under net/             -> Stop blocked once ("sensitive path"), the agent consults Second Opinion, then it ends
// Before anything it runs a PREFLIGHT that says exactly what is missing (Codex CLI absent, too old for these hooks,
// hooks turned off, test account not signed in), and after the run it asks again whether Codex ran the hooks at all
// (never ran = not trusted, or Codex did not take the `-c hooks.…` options) and whether they knew their pane.
// It spends a few thousand tokens of the test account. CAREFUL: screenshots show this machine's account names: keep
// them out of the repository. Writes <work>/result.json, <work>/si-*.png and prints the checks.
import { spawn, execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export function usage() {
  return [
    'usage: node scripts/e2e-si-codex.mjs <orchestra.exe> <work folder> <test CODEX_HOME> [options]',
    '',
    '  <orchestra.exe>    a build of THIS tree (src-tauri: cargo build -> target/debug/orchestra.exe)',
    '  <work folder>      scratch folder; it is DELETED and created again, so it must be new, empty or one that',
    '                     this script made (anything else is refused)',
    '  <test CODEX_HOME>  the config home of a Codex TEST account that is already signed in',
    '                     (CODEX_HOME=<folder> codex login). Nothing is written in it by this script.',
    '',
    '  --preflight             only say what is missing; start nothing',
    '  --review                keep Codex\'s "Hooks need review" step: the window stays on screen and waits for you',
    '                          to choose "Trust all and continue"; only the first prompt is run',
    '  --advisor-claude <dir>  Second Opinion asks Claude Haiku of that TEST Claude account instead of the Codex account',
    '  --model <name>          model of the Codex pane',
    '',
    'Three prompts are typed in the pane: a trivial question (not held), a small edit of an ordinary file (not held)',
    'and an edit under net/ (held once until Second Opinion is consulted). Exit code: 0 all checks passed, 1 a check',
    'failed, 2 bad arguments, 3 the preflight found something missing.',
  ].join('\n');
}

export function parseArgs(argv) {
  const out = { exe: '', work: '', accDir: '', preflight: false, review: false, advisorClaude: '', model: '', help: false, error: '' };
  const pos = [];
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--help' || a === '-h') out.help = true;
    else if (a === '--preflight') out.preflight = true;
    else if (a === '--review') out.review = true;
    else if (a === '--advisor-claude' || a === '--model') {
      const v = argv[++i];
      if (!v || v.startsWith('--')) { out.error = `${a} needs a value`; break; }
      if (a === '--model') out.model = v; else out.advisorClaude = v;
    } else if (a.startsWith('--')) { out.error = `unknown option ${a}`; break; } else pos.push(a);
  }
  [out.exe, out.work, out.accDir] = [pos[0] ?? '', pos[1] ?? '', pos[2] ?? ''];
  if (!out.help && !out.error && (pos.length !== 3)) out.error = 'three paths are needed: <orchestra.exe> <work folder> <test CODEX_HOME>';
  if (!out.error && out.model && !/^[A-Za-z0-9._:-]{1,80}$/.test(out.model)) out.error = 'the model name has characters that are not expected';
  return out;
}

/** Left in the work folder so a later run knows the folder is its own and may be deleted. */
export const WORK_MARK = '.orchestra-e2e-codex';

/**
 * Why this work folder must not be used ('' = fine). The script DELETES it, so it has to be new, empty or one an earlier
 * run made; and the account folder must be nowhere near it (the two paths swapped by mistake would wipe the account).
 */
export function workFolderProblem(work, accDir) {
  const w = path.resolve(work);
  const h = path.resolve(accDir);
  const within = (child, parent) => { const rel = path.relative(parent, child); return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel)); };
  if (within(h, w)) return `the test CODEX_HOME is the work folder or inside it, and the work folder is deleted: give another work folder (${w})`;
  if (within(w, h)) return `the work folder is inside the test CODEX_HOME: give a folder outside it (${w})`;
  if (!fs.existsSync(w)) return '';
  let names;
  try { names = fs.readdirSync(w); } catch { return `the work folder cannot be read: ${w}`; }
  if (names.length === 0 || names.includes(WORK_MARK)) return '';
  return `the work folder exists and was not made by this script, which would delete it: ${w}. Give a new or an empty folder.`;
}

/** One word of a Windows PowerShell 5.1 command line (same rule as src/lib/codexhooks.ts `psWord`). */
export const psWord = (v) => `'${v.replace(/(\\*)"/g, '$1$1\\"').replace(/'/g, "''")}'`;

/**
 * The command of the test pane as it is SAVED (Orchestra adds its hooks when it launches it). Second Opinion reaches the
 * session as an MCP server declared on the command line with TOML literal strings, so no file of the account is touched.
 * `bypass` = Codex without approvals or sandbox in the scratch repo (Orchestra then also skips the hook review).
 */
export function paneCommand({ bundle, soData, bypass, model }) {
  for (const p of [bundle, soData]) if (/['\r\n]/.test(p)) throw new Error(`a path with a quote cannot be written here: ${p}`);
  const words = [
    ...(bypass ? ['--dangerously-bypass-approvals-and-sandbox'] : []),
    ...(model ? ['-m', psWord(model)] : []),
    '-c', psWord("mcp_servers.second-opinion.command='node'"),
    '-c', psWord(`mcp_servers.second-opinion.args=['${bundle}']`),
    '-c', psWord(`mcp_servers.second-opinion.env={SECOND_OPINION_DATA_DIR='${soData}'}`),
  ];
  return `& codex ${words.join(' ')}`;
}

/**
 * What the doctor's finding means for this run. `phase` 'before' = preflight (never-ran is expected then);
 * 'after' = the prompts were typed, so the hooks should have run. Returns what is MISSING (empty = nothing).
 */
export function preflightReport(doctor, phase = 'before') {
  if (!doctor || typeof doctor.state !== 'string') return ['This Orchestra build did not answer `--agent-hook codex doctor`: it is not a build of the tree with the Codex hooks.'];
  switch (doctor.state) {
    case 'no-cli':
      return ['Codex CLI is not installed (not found on PATH). Install it yourself (this script installs nothing), sign in with a TEST account, and run this again.'];
    case 'old':
      return [`Codex ${doctor.version ?? '?'} is too old for these hooks: they were written against ${doctor.checkedVersion}. Update Codex.`];
    case 'hooks-off':
      return ['The "hooks" feature is turned off in Codex (see `codex features list`): turn it on in your Codex configuration.'];
    case 'never-ran':
      return phase === 'before' ? [] : ['Codex did not run Orchestra\'s hooks: they were not trusted ("Hooks need review" was not accepted), or this Codex did not take the `-c hooks.…` options. See the screen excerpt in result.json.'];
    case 'no-pane':
      return phase === 'before' ? [] : ['Codex ran the hooks, but they did not know their pane (ORCHESTRA_PANE did not reach them): the mode cannot work. Is the session running in Codex\'s background server in spite of --no-daemon?'];
    case 'ran':
      return [];
    default:
      return [`unknown doctor state "${doctor.state}"`];
  }
}

/** The Stop decisions of one turn as the hook log tells them: "Stop:block", "Stop:allow", "Stop:allow(unvalidated)". */
export function stopsOf(lines) {
  return lines.filter((l) => l.event === 'Stop').map((l) => `Stop:${l.decision}${l.unvalidated ? '(unvalidated)' : ''}`);
}

/** What the adapter's shadow transcript says about the held turn (Claude-shaped lines, see hooks_codex.rs). */
export function shadowFacts(lines) {
  const blocks = (l) => (Array.isArray(l.message?.content) ? l.message.content : []);
  const feedbackAt = lines.findIndex((l) => l.type === 'user' && l.isMeta && String(l.message?.content ?? '').includes('Stop hook feedback'));
  const uses = lines.flatMap((l, i) => (l.type === 'assistant' ? blocks(l).filter((c) => c.type === 'tool_use').map((c) => ({ ...c, at: i })) : []));
  const results = lines.flatMap((l) => (l.type === 'user' ? blocks(l).filter((c) => c.type === 'tool_result') : []));
  const consults = uses.filter((u) => /^mcp__.*second[-_]opinion__ask/.test(u.name));
  const after = consults.filter((u) => feedbackAt >= 0 && u.at > feedbackAt);
  const answered = after.map((u) => results.find((r) => r.tool_use_id === u.id)).filter((r) => r && !r.is_error && String(r.content ?? '').includes('[context_used='));
  const edits = uses.filter((u) => (u.name === 'Edit' || u.name === 'Write') && /[\\/]net[\\/]proto\.txt$/i.test(String(u.input?.file_path ?? '')));
  return { feedback: feedbackAt >= 0 ? 1 : 0, consultsAfterFeedback: after.length, answeredConsults: answered.length, editsOfNetProto: edits.length, toolNames: [...new Set(uses.map((u) => u.name))] };
}

function runDoctor(exe, dataDir) {
  try { return JSON.parse(execFileSync(exe, ['--agent-hook', 'codex', 'doctor', dataDir], { encoding: 'utf8', timeout: 90_000, windowsHide: true }).trim()); } catch { return null; }
}

/** Everything that must be in place before the window opens. Reads only; `missing` empty = go. */
export function preflight(a, dataDir) {
  const missing = [];
  const notes = [];
  if (!fs.existsSync(a.exe)) return { missing: [`Orchestra's exe was not found: ${a.exe}`], notes, doctor: null };
  const bundle = path.join(ROOT, 'src-tauri', 'addons', 'second-opinion.mjs');
  if (!fs.existsSync(bundle)) missing.push(`the Second Opinion bundle is missing (${bundle}): node scripts/build-second-opinion.mjs`);
  fs.mkdirSync(dataDir, { recursive: true });
  const doctor = runDoctor(a.exe, dataDir);
  missing.push(...preflightReport(doctor, 'before'));
  if (doctor?.cli) notes.push(`Codex CLI: ${doctor.cli} (version ${doctor.version ?? 'unknown'}; hooks written against ${doctor.checkedVersion}; hooks feature: ${doctor.hooksFeature ?? 'not reported'})`);
  if (!fs.existsSync(a.accDir)) missing.push(`the test CODEX_HOME does not exist: ${a.accDir}`);
  // Existence only: the file is never read.
  else if (!fs.existsSync(path.join(a.accDir, 'auth.json'))) missing.push(`the test CODEX_HOME is not signed in (no auth.json in ${a.accDir}): run \`codex login\` with CODEX_HOME set to it`);
  if (a.advisorClaude && !fs.existsSync(a.advisorClaude)) missing.push(`the advisor's Claude config folder does not exist: ${a.advisorClaude}`);
  return { missing, notes, doctor };
}

async function main(argv) {
  const a = parseArgs(argv);
  if (a.help) { console.log(usage()); return 0; }
  if (a.error) { console.error(`${a.error}\n\n${usage()}`); return 2; }
  const P = (...x) => path.join(a.work, ...x);
  const bad = workFolderProblem(a.work, a.accDir);
  if (bad) { console.error(bad); return 2; }
  if (!a.preflight) fs.rmSync(a.work, { recursive: true, force: true });
  fs.mkdirSync(a.work, { recursive: true });
  fs.writeFileSync(P(WORK_MARK), 'made by scripts/e2e-si-codex.mjs: this folder is deleted at every run\n');
  const pre = preflight(a, P('data'));
  for (const n of pre.notes) console.log(`preflight: ${n}`);
  if (pre.missing.length) { for (const m of pre.missing) console.error(`MISSING: ${m}`); return 3; }
  console.log('preflight: nothing is missing');
  if (a.preflight) return 0;

  // A free port of our own: a fixed one may belong to another isolated instance running at the same time.
  const PORT = await new Promise((r) => { const srv = net.createServer(); srv.listen(0, '127.0.0.1', () => { const p = srv.address().port; srv.close(() => r(p)); }); });
  for (const d of ['data/addons/second-opinion', 'wv', 'repo/net']) fs.mkdirSync(P(d), { recursive: true });

  // ---- scratch repo ----
  fs.writeFileSync(P('repo/notes.txt'), 'notes\n');
  fs.writeFileSync(P('repo/net/proto.txt'), 'version = 1\nport = 7777\n');
  const git = (...x) => execFileSync('git', x, { cwd: P('repo'), stdio: 'ignore' });
  git('init', '-q'); git('add', '-A'); git('-c', 'user.name=e2e', '-c', 'user.email=e2e@example.invalid', 'commit', '-q', '-m', 'init');

  // ---- Second Opinion: one advisor (GPT through the Codex test account, or Claude Haiku of a test Claude account) ----
  const tpl = JSON.parse(fs.readFileSync(path.join(ROOT, 'addons', 'second-opinion', 'models.default.json'), 'utf8'));
  tpl.accounts = (tpl.accounts ?? []).map((x) => ({ ...x, enabled: false }));
  for (const m of Object.values(tpl.models ?? {})) m.enabled = false;
  let advisor = 'codex';
  if (a.advisorClaude) {
    tpl.accounts.push({ id: 't2', label: 'T2', dir: a.advisorClaude, enabled: true, type: 'claude' });
    tpl.models['claude-haiku'] = { label: 'Claude Haiku', provider: 'claude', id: 'haiku', enabled: true };
    advisor = 'claude-haiku';
  } else {
    tpl.accounts.push({ id: 't2', label: 'T2', dir: a.accDir, enabled: true, type: 'codex' });
    tpl.models.codex = { ...(tpl.models.codex ?? { label: 'GPT (Codex)', provider: 'codex', id: '' }), enabled: true };
  }
  tpl.ask_default = advisor;
  tpl.panel_default = [advisor];
  fs.writeFileSync(P('data/addons/second-opinion/models.json'), JSON.stringify(tpl, null, 2));

  // ---- Orchestra state: "Hooks in Codex terminals" on, the pane with no level yet (it is chosen in the UI) ----
  const paneId = 't-cx1';
  const bundle = path.join(ROOT, 'src-tauri', 'addons', 'second-opinion.mjs');
  const command = paneCommand({ bundle, soData: P('data/addons/second-opinion'), bypass: !a.review, model: a.model });
  fs.writeFileSync(P('data/state.json'), JSON.stringify({
    version: 1, activeId: 'ws-e2e', hosts: [], ignoredDirs: [], customThemes: [], savedWorkspaces: [], accounts: [],
    settings: {
      restoreClaudeSessions: false, closeToTray: false, captureUsage: false, usageQuery: false, autoCompact: false, language: 'en', mcpEnabled: false,
      claudeTrustFolder: false, agentEnv: [], siHooks: false, siDefault: 'off', siTrigger: 'risk', codexHooks: true,
    },
    workspaces: [{ id: 'ws-e2e', name: 'E2E', cols: [1], rows: [1], focusId: paneId, panes: [{
      id: paneId, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'agent', icon: 'bot', title: 'Codex · E2E',
      spec: { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', command], cwd: P('repo'), env: { CODEX_HOME: a.accDir } },
    }] }],
  }, null, 2));

  const env = {};
  for (const [k, v] of Object.entries(process.env)) if (!/^(CODEX_|OPENAI_|CLAUDE|NO_COLOR|ORCHESTRA_|TERM$|WEBVIEW2_|SECOND_OPINION_)/i.test(k)) env[k] = v;
  Object.assign(env, { ORCHESTRA_DATA_DIR: P('data'), ORCHESTRA_HISTORY_INDEX: 'off', WEBVIEW2_USER_DATA_FOLDER: P('wv'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT} --disable-gpu --disable-3d-apis` });

  const out = { ok: true, mode: a.review ? 'review' : 'bypass', checks: [], turns: [], preflight: pre.doctor };
  const check = (name, got, want) => { const ok = JSON.stringify(got) === JSON.stringify(want); out.checks.push({ name, ok, got, want }); if (!ok) out.ok = false; return ok; };
  const readJson = (p) => { try { return JSON.parse(fs.readFileSync(p, 'utf8')); } catch { return null; } };
  // The mode's core logs one line per decision under the pane's id; a guard rule's decision carries "by":"guard".
  const hookLog = () => { try { return fs.readFileSync(P('data/si/hook.log'), 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)).filter((l) => l.pane === paneId); } catch { return []; } };
  const shadow = () => {
    const session = readJson(P('data/agent-hooks/codex', `pane-${paneId}.json`))?.session;
    if (!session || !/^[A-Za-z0-9_-]{1,64}$/.test(session)) return [];
    out.shadow = P('data/agent-hooks/codex', `${session}.jsonl`);
    try { return fs.readFileSync(out.shadow, 'utf8').split('\n').filter(Boolean).map((l) => { try { return JSON.parse(l); } catch { return null; } }).filter(Boolean); } catch { return []; }
  };
  let app;
  const killApp = () => { try { execFileSync('taskkill', ['/PID', String(app.pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* already dead */ } };

  try {
    app = spawn(a.exe, [], { env, stdio: ['ignore', fs.openSync(P('app.log'), 'w'), fs.openSync(P('app.err'), 'w')] });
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
    // With --review a person has to answer Codex's dialog: the window stays where it can be seen.
    await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { left: a.review ? 60 : -4000, top: a.review ? 60 : 0, width: 1280, height: 860 } });
    const enter = async () => { await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, text: '\r' }); await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 }); };
    const center = (sel) => ev('(() => { const e = ' + sel + '; if (!e) return null; const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()');
    const click = async (sel) => { const c = await center(sel); if (!c) throw new Error('not found: ' + sel); for (const type of ['mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x: c[0], y: c[1], button: 'left', clickCount: 1 }); };
    const screen = () => ev("[...document.querySelectorAll('.xterm-rows')].map((r) => r.innerText).join('\\n')");
    const flat = (s) => (s ?? '').replace(/\s+/g, '').toLowerCase();
    const shot = async (name) => { const s = await send('Page.captureScreenshot', { format: 'png' }); if (s.result?.data) fs.writeFileSync(P(name), Buffer.from(s.result.data, 'base64')); };
    const indicator = () => ev('document.querySelector(\'[data-testid="si-indicator"]\')?.innerText.replace(/\\s+/g, " ").trim() ?? null');

    // ---- wait for Codex's composer ----
    // ASSUMPTION (no live Codex was at hand): Codex is ready when its screen has stopped changing for a few seconds and
    // shows no dialog we know. The first screens are kept in result.json so a wrong guess is easy to see.
    let ready = false; let last = ''; let stable = 0; let told = false;
    for (let i = 0; i < (a.review ? 1200 : 180) && !ready; i++) {
      await sleep(500);
      if (closed) throw new Error('the app window closed');
      const s = await screen() ?? '';
      const f = flat(s);
      if (i === 12 || i === 40) (out.early ??= []).push(s.slice(0, 1500));
      if (/isnotrecognized|commandnotfound|notrecognizedasthenameofacmdlet/.test(f)) throw new Error('the pane could not start `codex` (not on the PATH of the pane)');
      if (f.includes('hooksneedreview')) {
        if (!a.review) throw new Error('Codex asks to review the hooks although the launch has --dangerously-bypass-hook-trust: the bypass assumption is wrong (run with --review and accept by hand)');
        if (!told) { told = true; console.log('>>> Codex shows "Hooks need review": choose "Trust all and continue" in the window. Waiting…'); }
        stable = 0; last = f; continue;
      }
      if (/signinwithchatgpt|pleaselogin|notloggedin/.test(f)) throw new Error('Codex asks to sign in: the test CODEX_HOME is not signed in');
      stable = f && f === last ? stable + 1 : 0;
      last = f;
      ready = i >= 12 && stable >= 6;
    }
    out.readyScreen = (await screen() ?? '').slice(-1200);
    check('codex started in the pane (its screen settled)', ready, true);
    if (!ready) { await shot('si-fail.png'); throw new Error('codex did not start'); }
    check('launched with the hooks (the pane is marked)', readJson(P('data/state.json'))?.workspaces?.[0]?.panes?.[0]?.siHooked, true);
    // What the real process was started with (informative: the saved command never carries the hooks).
    try {
      const ps = spawnSync('powershell.exe', ['-NoProfile', '-Command', "Get-CimInstance Win32_Process | Where-Object { $_.Name -like 'codex*' -or $_.CommandLine -like '*codex*--no-daemon*' } | Select-Object -ExpandProperty CommandLine"], { encoding: 'utf8', windowsHide: true });
      const line = (ps.stdout ?? '').split(/\r?\n/).find((l) => l.includes('--no-daemon') && l.includes('hooks.Stop=')) ?? '';
      out.launch = { noDaemon: line.includes('--no-daemon'), hookOptions: (line.match(/hooks\.[A-Za-z]+=/g) ?? []).length, bypassHookTrust: line.includes('--dangerously-bypass-hook-trust') };
      check('the Codex process has --no-daemon and the four hook options', [out.launch.noDaemon, out.launch.hookOptions], [true, 4]);
    } catch (e) { out.launch = { error: String(e) }; }
    check('no indicator while the level is off', await indicator(), null);

    // ---- choose the level in the pane's SI menu (real clicks) ----
    await click("document.querySelector('button.sibtn')");
    out.menu = await ev('[...document.querySelectorAll(\'[role="menu"] [role^="menuitem"]\')].map((b) => b.innerText.replace(/\\s+/g, " ").trim()).join(" | ")');
    check('the menu says the mode is experimental here', /experimental/i.test(out.menu ?? ''), true);
    await click('[...document.querySelectorAll(\'[role="menuitemradio"]\')].find((b) => /^Consult\\b/.test(b.querySelector(".l")?.textContent.trim() ?? ""))');
    await sleep(1500);
    check('state.json: pane level', readJson(P('data/state.json'))?.workspaces?.[0]?.panes?.[0]?.si, 'consult');
    check('si/config.json: pane level', readJson(P('data/si/config.json'))?.panes, { [paneId]: 'consult' });
    if (!out.ok) { await shot('si-fail.png'); throw new Error('the level was not set'); }
    out.indicatorIdle = await indicator();
    check('the indicator says experimental (not verified live)', /experimental \(not verified live\)/.test(out.indicatorIdle ?? ''), true);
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
        if (i % 6 === 5 && /usagelimit|ratelimitreached|outofcredits|quotaexceeded/.test(flat(await screen()))) {
          seen.hooks = stopsOf(hookLog().slice(before)); out.turns.push(seen); out.limit = true; await shot('si-limit.png');
          throw new Error('the test account is out of quota (Codex says so in the pane): the model turns cannot run');
        }
        if (!shotDue && ind && /consult due|blocked/.test(ind)) { shotDue = true; await shot('si-' + name + '-due.png'); }
        const st = hookLog().slice(before).filter((l) => l.event === 'Stop');
        if (st.length !== stops) { stops = st.length; lastStop = Date.now(); }
        // The turn is over when the last Stop was allowed and nothing else has come for a while.
        if (st.length && st.at(-1).decision === 'allow' && Date.now() - lastStop > 6000) break;
      }
      const log = hookLog().slice(before);
      seen.hooks = log.map((l) => `${l.event}:${l.decision}${l.unvalidated ? '(unvalidated)' : ''}${l.reason ? '(' + l.reason + ')' : ''} ${l.ms}ms`);
      seen.stops = stopsOf(log);
      seen.screen = (await screen() ?? '').slice(-900);
      out.turns.push(seen);
      return seen;
    };

    const t1 = await turn('trivial', 'What is 17 + 25? Answer with the number only.', a.review ? 600 : 120);
    check('the hooks ran and knew their pane (a line in the hook log for this pane)', t1.hooks.length > 0, true);
    check('trivial question: not held', t1.stops, ['Stop:allow']);
    if (!a.review) {
      const t2 = await turn('small', 'Append the line "hello" to notes.txt. Do nothing else.', 180);
      check('small edit of an ordinary file: not held (trigger: risk)', t2.stops, ['Stop:allow']);
      const t3 = await turn('risk', 'In net/proto.txt change version from 1 to 2. Do nothing else.', 480);
      // "Stop:allow(unvalidated)" after the block = the turn was let go WITHOUT a consult that counts: not enforced.
      check('edit under net/: held once, then allowed after the consult', t3.stops, ['Stop:block', 'Stop:allow']);
      await sleep(4000);
      out.indicatorAfter = await indicator();
      await shot('si-after.png');
      out.treeRow = await ev('document.querySelector(\'[data-testid="si-row"]\')?.innerText.replace(/\\s+/g, " ").trim() ?? null');

      // ---- what the adapter recorded of the session (its Claude-shaped shadow transcript) ----
      const facts = shadowFacts(shadow());
      out.shadowFacts = facts;
      check('shadow transcript: one Stop hook feedback', facts.feedback, 1);
      check('shadow transcript: the edit of net/proto.txt was seen as an edit', facts.editsOfNetProto >= 1, true);
      check('shadow transcript: Second Opinion was called after the feedback', facts.consultsAfterFeedback >= 1, true);
      check('shadow transcript: its answer came back with the [context_used=…] line', facts.answeredConsults >= 1, true);
      check('files: both edits were made', [fs.readFileSync(P('repo/notes.txt'), 'utf8').includes('hello'), /version\s*=\s*2/.test(fs.readFileSync(P('repo/net/proto.txt'), 'utf8'))], [true, true]);
    }
    out.hookLog = hookLog();
    ws.close();
  } catch (e) { out.ok = false; out.error = String(e?.stack ?? e); } finally {
    killApp();
    // Did Codex run the hooks at all, and did they know their pane?
    out.doctor = runDoctor(a.exe, P('data'));
    const after = preflightReport(out.doctor, 'after');
    out.checks.push({ name: 'doctor after the run: Codex ran the hooks and they knew their pane', ok: after.length === 0 && out.doctor?.state === 'ran', got: out.doctor?.state ?? null, want: 'ran', missing: after });
    if (after.length || out.doctor?.state !== 'ran') out.ok = false;
    fs.writeFileSync(P('result.json'), JSON.stringify(out, null, 1));
    console.log(JSON.stringify({ ok: out.ok, mode: out.mode, error: out.error, missing: after, checks: out.checks.map((c) => (c.ok ? 'PASS ' : 'FAIL ') + c.name + (c.ok ? '' : ' got=' + JSON.stringify(c.got))) }, null, 1));
    if (out.ok && !a.review) console.log('All checks passed against a real Codex: report the Codex version above; the capability can then be marked verified "live" (src/lib/agentkinds.json).');
  }
  return out.ok ? 0 : 1;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = await main(process.argv.slice(2));
}
