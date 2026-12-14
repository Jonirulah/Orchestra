// TOOL (antigravity branch): end-to-end test of the Antigravity accounts in an ISOLATED Orchestra instance
// (its own ORCHESTRA_DATA_DIR and WEBVIEW2_USER_DATA_FOLDER), driven over CDP, with the window hidden/minimized. It sends no prompts
// and signs in with nobody. The account created from the UI lands in ~\.antigravity-zztest (aborts if it already exists; deleted at
// the end). Note: with a changed USERPROFILE, WebView2 does not open the CDP port (measured), so the home folder is not isolated.
//
//   node scripts/e2e-antigravity.mjs fake <orchestra.exe> <scratch folder> <fake-agy.exe>
//     FAKE agy first in the PATH (dumps its environment to env-<pid>.txt and answers «usage» with a made-up quota):
//     create an account from the dialog -> folder created; «Sign in» launches agy with the account's USERPROFILE/HOME/AGY_*;
//     when agy dies the quota is asked again; the Default account launches agy WITHOUT those variables; bars in the sidebar.
//   node scripts/e2e-antigravity.mjs real <orchestra.exe> <scratch folder> -
//     REAL agy, only the Default account (keyring; your real USERPROFILE, no folder is created): bars with the real quota
//     in the sidebar and a pane with agy (no prompts): reads its environment with `cargo test env_of_pid` and kills it.
//     (Accounts with a folder, against real agy, are tested by `cargo test agy_real -- --ignored`.)
// Each run works in a new folder made inside the scratch folder.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { workDirOrExit } from './e2e-workdir.mjs';

const [mode, exe, scratch, extra] = process.argv.slice(2);
if (!['fake', 'real'].includes(mode) || !exe || !scratch || !extra) { console.error('usage: e2e-antigravity.mjs fake|real <exe> <scratch folder> <fake-agy.exe | folder>'); process.exit(2); }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const P = (...x) => path.join(work, ...x);
// winpos.exe <pid>: moves the window to (-20000,-20000) and shows it without activating it (E:\_cachegy-e2e-tools\WinPos.cs).
const offscreen = process.env.ORCH_E2E_OFFSCREEN;
const home = process.env.USERPROFILE;
const acc = path.join(home, '.antigravity-zztest');
if (mode === 'fake' && fs.existsSync(acc)) { console.error(acc + ' already exists: stopping'); process.exit(2); }
const work = workDirOrExit(scratch, 'antigravity');
for (const d of ['bin', 'data', 'wv']) fs.mkdirSync(P(d), { recursive: true });

const accounts = [];
if (mode === 'fake') fs.copyFileSync(extra, P('bin', 'agy.exe'));
else accounts.push({ id: 'acc-agy-def', name: 'Default Antigravity', dir: path.join(process.env.USERPROFILE, '.gemini'), isDefault: true, provider: 'antigravity', color: '#4f8df5' });
// The isolated instance uses your real USERPROFILE: without this it would detect your ~/.claude* and, with the default settings,
// would RESTORE their Claude theme (syncClaudeThemeOff writes their settings.json; it happened on 2026-12-06 with 5 accounts).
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
Object.assign(env, { ORCHESTRA_DATA_DIR: P('data'), ORCHESTRA_HISTORY_INDEX: 'off', WEBVIEW2_USER_DATA_FOLDER: P('wv'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9351' });

let app;
const killPid = (pid) => { try { execFileSync('taskkill', ['/PID', String(pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* already dead */ } };
async function cdp() {
  let targets;
  for (let i = 0; i < 240 && !targets; i++) { try { targets = (await (await fetch('http://127.0.0.1:9351/json')).json()).filter((t) => t.type === 'page'); if (!targets.length) targets = undefined; } catch { await sleep(250); } }
  if (!targets) throw new Error('no CDP');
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
/** Live agy.exe processes whose ancestor is the app (so another agy of the user is never touched). */
function agyUnderApp() {
  const json = execFileSync('powershell', ['-NoProfile', '-Command', 'Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name | ConvertTo-Json -Compress'], { encoding: 'utf8' });
  const all = JSON.parse(json); const parent = new Map(all.map((p) => [p.ProcessId, p.ParentProcessId]));
  const under = (pid) => { for (let i = 0, p = pid; i < 20 && p; i++, p = parent.get(p)) if (p === app.pid) return true; return false; };
  return all.filter((p) => /^agy\.exe$/i.test(p.Name) && under(p.ProcessId)).map((p) => p.ProcessId);
}

let cdpc;
try {
  app = spawn(exe, [], { env, detached: false, stdio: 'ignore', windowsHide: true });
  // Hidden (windowsHide), terminals do not start (no size): it is shown outside the monitors, without activating it.
  if (offscreen) await waitFor(() => { try { execFileSync(offscreen, [String(app.pid)], { stdio: 'ignore' }); return true; } catch { return false; } }, 30000, 'window off screen');
  cdpc = await cdp();
  const { ev } = cdpc;
  await waitFor(() => ev("!!document.querySelector('button.item, .sec-h')"), 30000, 'UI');
  if (mode === 'fake') {
    // 1) Create the account from the dialog.
    await waitFor(() => ev(clickTitle('Add account')), 10000, 'Add account button');
    await waitFor(() => ev(clickText('button[role=radio]', /^Antigravity$/)), 5000, 'Antigravity option');
    await ev(`(() => { const i = document.querySelector('.modal input:not([type=checkbox])'); i.value = 'Zztest'; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
    out.info.dialogHints = await ev(`[...document.querySelectorAll('.modal p.hint')].map((p) => p.textContent.trim().slice(0, 60))`);
    await waitFor(() => ev(clickText('.modal button', /^Create$/)), 5000, 'Create');
    await waitFor(() => ev(clickText('.modal button', /^Sign in$/)), 10000, 'Sign in');
    check('creating from the UI creates ~\\.antigravity-zztest ', fs.existsSync(acc) && fs.statSync(acc).isDirectory(), acc);
    // 2) The sign-in pane launches agy with the account's environment.
    const e1 = await waitFor(() => envFiles().find((e) => e.USERPROFILE.endsWith('.antigravity-zztest')), 30000, 'agy of the login pane');
    check('login: USERPROFILE = account folder', e1.USERPROFILE.toLowerCase() === acc.toLowerCase(), e1.USERPROFILE);
    check('login: HOME = real home (the parent)', e1.HOME.toLowerCase() === home.toLowerCase(), e1.HOME);
    check('login: AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1', e1.AGY === '1', e1.AGY);
    check('login: no arguments (plain agy)', e1.ARGS === '', e1.ARGS);
    check('agy.exe runs under the app', agyUnderApp().includes(e1.pid), agyUnderApp());
    await sleep(3000); // the scanner (1 s) sees it running
    out.info.activeAgents = await ev(`[...document.querySelectorAll('.sec-h')].map((b) => b.textContent.trim()).filter((t) => /agent/i.test(t))`);
    // 3) When agy dies, that account's session is refreshed (one more «agy usage» call with its environment).
    const before = usageLines().filter((l) => l.includes('.antigravity-zztest')).length;
    killPid(e1.pid);
    await waitFor(() => usageLines().filter((l) => l.includes('.antigravity-zztest')).length > before, 20000, 'refresh when agy exits');
    check('when agy exits the quota is asked again', true, usageLines().filter((l) => l.includes('.antigravity-zztest')).length - before);
    check('the account\'s «agy usage» runs with its environment', usageLines().filter((l) => l.includes('.antigravity-zztest')).every((l) => l.includes('AGY=1 ') && l.includes('HOME=' + home + ' ')), usageLines().at(-1));
    const signed = await waitFor(async () => { const r = await ev(accountRows); return r.find((t) => t.includes('Zztest') && /Signed in/.test(t)); }, 10000, 'Zztest signed in');
    check('after login the account shows «Signed in»', !!signed, signed);
    // 3b) NEGATIVE: already signed in, opening and closing agy again within 60 s does NOT ask again (max. 1 automatic/min).
    const before2 = usageLines().filter((l) => l.includes('.antigravity-zztest')).length;
    const nEnv = envFiles().length;
    await waitFor(() => ev(clickText('button.item', /^Antigravity · Zztest/)), 10000, 'Zztest row');
    const e1b = await waitFor(() => envFiles().length > nEnv && envFiles().find((e) => e.pid !== e1.pid && e.USERPROFILE.endsWith('.antigravity-zztest')), 30000, 'agy of the pane (2)');
    await sleep(2500);
    killPid(e1b.pid);
    await sleep(6000);
    check('NEGATIVE: signed in, closing agy again within 60 s does not call «agy usage»', usageLines().filter((l) => l.includes('.antigravity-zztest')).length === before2, usageLines().filter((l) => l.includes('.antigravity-zztest')).length - before2);
    // 4) Default account: no variables.
    await waitFor(() => ev(clickTitle('Add account')), 10000, 'Add account button (2)');
    await waitFor(() => ev(clickText('button[role=radio]', /^Antigravity$/)), 5000, 'Antigravity option (2)');
    await ev(`(() => { const c = document.querySelector('.modal input[type=checkbox]'); c.click(); return c.checked; })()`);
    await waitFor(() => ev(clickText('.modal button', /^Create$/)), 5000, 'Create (Default)');
    await waitFor(() => ev(clickText('.modal button', /^Later$/)), 10000, 'Later');
    const n0 = envFiles().length;
    await waitFor(() => ev(clickText('button.item', /^Antigravity · Default Antigravity/)), 10000, 'Default row');
    const e2 = await waitFor(() => envFiles().length > n0 && envFiles().find((e) => e.pid !== e1.pid && !e.USERPROFILE.includes('.antigravity-')), 30000, 'agy of the Default pane');
    check('Default: no AGY_CLI_FORCE_FILE_TOKEN_STORAGE', e2.AGY === '', e2.AGY);
    check('Default: USERPROFILE is not an account folder', !e2.USERPROFILE.includes('.antigravity-'), e2.USERPROFILE);
    check('Default: ORCHESTRA_ACCOUNT set', e2.ACC.startsWith('acc'), e2.ACC);
    out.info.defaultEnv = e2;
    check('no pane agy was launched with an account USERPROFILE except the account one', envFiles().filter((e) => e.USERPROFILE.includes('.antigravity-')).every((e) => e.AGY === '1'), envFiles().length);
    // 5) Bars in the sidebar (made-up quota from the double: 5 h 40 % remaining = 60 % used; weekly 90 % = 10 %).
    const rows = await waitFor(async () => { const r = await ev(accountRows); return r.some((t) => t.includes('Gemini 5h')) && r; }, 20000, 'bars');
    out.info.rows = rows;
    check('bars: «Gemini 5h 60%» and «Gemini 7d 10%»', rows.some((t) => /Gemini 5h 60%/.test(t) && /Gemini 7d 10%/.test(t)), rows);
    for (const pid of agyUnderApp()) killPid(pid);
  } else {
    // Bars with the REAL quota of the Default account.
    const rows = await waitFor(async () => { const r = await ev(accountRows); return r.some((t) => /Gemini/.test(t)) && r; }, 60000, 'real bars');
    out.info.rows = rows;
    check('Default signed in with real bars', rows.length === 1 && /Signed in/.test(rows[0]) && /Gemini (5h|7d)/.test(rows[0]), rows);
    // Pane with real agy (no prompts): its environment.
    const before = new Set(agyUnderApp());
    await waitFor(() => ev(clickText('button.item', /^Antigravity · Default Antigravity/)), 10000, 'Default row');
    const pid = await waitFor(() => agyUnderApp().find((p) => !before.has(p)), 30000, 'real agy');
    out.info.pid = pid;
    await sleep(1500);
    const de = execFileSync('cargo', ['test', '--bin', 'orchestra', 'env_of_pid', '--', '--ignored', '--nocapture'], { cwd: path.join(path.dirname(path.dirname(new URL(import.meta.url).pathname.slice(1))), 'src-tauri'), env: { ...process.env, ORCH_ENV_PID: String(pid) }, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] })
      .split(/\r?\n/).filter((l) => l.startsWith('ENV_OF_PID')).map((l) => l.slice(11));
    out.info.env = de;
    check('real agy launched and read', de.some((l) => /^name=agy\.exe$/i.test(l)), de);
    check('real agy of the Default: no AGY_CLI_FORCE_FILE_TOKEN_STORAGE', !de.some((l) => /^AGY_CLI_FORCE_FILE_TOKEN_STORAGE=/i.test(l)), de);
    check('real agy of the Default: USERPROFILE = yours', de.some((l) => l.toLowerCase() === ('USERPROFILE=' + process.env.USERPROFILE).toLowerCase()), de);
    check('real agy of the Default: no HOME from Orchestra', !de.some((l) => /^HOME=/i.test(l)) || de.some((l) => l.toLowerCase() === ('HOME=' + (process.env.HOME ?? '')).toLowerCase()), de);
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
