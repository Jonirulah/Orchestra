// TOOL (sesion-retomar branch): end-to-end test of «each Claude pane resumes ITS OWN session», on reopen and on Restart.
// Spends no quota: «claude» is a double (stub.ps1) that writes sessions/<pid>.json like Claude Code (sessionId, procStart, startedAt)
// and creates the transcript. ISOLATED instance (its own ORCHESTRA_DATA_DIR + WEBVIEW2_USER_DATA_FOLDER), driven over CDP.
// Usage: node scripts/e2e-session-resume.mjs <orchestra.exe> <scratch folder>   (each run works in a new folder made inside it)
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { workDirOrExit } from './e2e-workdir.mjs';

const [exe, scratch] = process.argv.slice(2);
if (!exe || !scratch) { console.error('usage: e2e-session-resume.mjs <exe> <scratch folder>'); process.exit(2); }
const work = workDirOrExit(scratch, 'session-resume');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const A = 'aaaaaaaa-0000-4000-8000-00000000000a', B = 'bbbbbbbb-0000-4000-8000-00000000000b', C = 'cccccccc-0000-4000-8000-00000000000c', D = 'dddddddd-0000-4000-8000-00000000000d';
const P = (...x) => path.join(work, ...x);
for (const d of ['bin', 'acc/sessions', 'acc/projects/e2e', 'data', 'wv', 'proj']) fs.mkdirSync(P(d), { recursive: true });
for (const id of [A, B, C, D]) fs.writeFileSync(P('acc/projects/e2e', id + '.jsonl'), '{}\n');
fs.writeFileSync(P('bin/claude.cmd'), '@powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0stub.ps1" %*\r\n');
fs.writeFileSync(P('bin/stub.ps1'), [
  '$dir = $env:CLAUDE_CONFIG_DIR; $id = $null; $a = @($args)',
  'for ($i = 0; $i -lt $a.Count; $i++) { if ($a[$i] -eq "--resume") { $id = $a[$i + 1] } }',
  'if (-not $id) { $id = [guid]::NewGuid().ToString() }',
  '$me = Get-Process -Id $PID; $cmd = (Get-CimInstance Win32_Process -Filter "ProcessId=$PID").ParentProcessId; $root = (Get-CimInstance Win32_Process -Filter "ProcessId=$cmd").ParentProcessId',
  '$proj = Join-Path $dir "projects\\e2e"',
  'function W($sid) { if (-not (Test-Path "$proj\\$sid.jsonl")) { "{}" | Set-Content "$proj\\$sid.jsonl" }; $o = [ordered]@{ pid = $PID; sessionId = $sid; cwd = (Get-Location).Path; startedAt = [DateTimeOffset]::Now.ToUnixTimeMilliseconds(); procStart = "$($me.StartTime.ToFileTimeUtc())"; kind = "interactive"; status = "idle" }; ($o | ConvertTo-Json -Compress) | Set-Content -Encoding ascii (Join-Path $dir "sessions\\$PID.json") }',
  'W $id',
  'Add-Content (Join-Path $dir "stub.log") ("START pane=" + $env:ORCHESTRA_TERM_ID + " pid=" + $PID + " root=" + $root + " id=" + $id + " args=" + ($a -join " "))',
  'Write-Host "STUB CLAUDE session $id"',
  'while ($true) { Start-Sleep -Milliseconds 500; $sw = Join-Path $dir "switch-$PID.txt"; if (Test-Path $sw) { $n = (Get-Content $sw).Trim(); Remove-Item $sw; W $n; Add-Content (Join-Path $dir "stub.log") ("SWITCH pane=" + $env:ORCHESTRA_TERM_ID + " pid=" + $PID + " id=" + $n) } }',
].join('\r\n'));

const accId = 'acc-e2e';
const acc = { id: accId, name: 'E2E', dir: P('acc'), isDefault: false, provider: 'claude', color: '#c58af9' };
const pane = (id, col, row, last, resumeFlag = '') => ({
  id, col, row, colSpan: 1, rowSpan: 1, parked: false, kind: 'agent', icon: 'bot', title: 'Claude · E2E', ref: accId,
  spec: { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', '& claude' + resumeFlag], cwd: P('proj'), env: { CLAUDE_CONFIG_DIR: P('acc'), ORCHESTRA_ACCOUNT: accId } },
  ...(last ? { lastSession: last } : {}),
});
const state = {
  version: 1, activeId: 'ws-e2e', hosts: [], accounts: [acc], ignoredDirs: [], customThemes: [], savedWorkspaces: [],
  settings: { restoreClaudeSessions: true, scanIntervalSec: 1, closeToTray: false, captureUsage: false, usageQuery: false, autoCompact: false, language: 'en',
    // portable-pty rereads PATH from the registry: the «claude» double comes in through the agent variables (Settings → Agents).
    agentEnv: [{ key: 'PATH', value: [P('bin'), 'C:\\Windows\\System32', 'C:\\Windows', 'C:\\Windows\\System32\\WindowsPowerShell\\v1.0'].join(';') }] },
  workspaces: [{ id: 'ws-e2e', name: 'E2E', cols: [0.5, 0.5], rows: [0.5, 0.5], focusId: 't-p1', panes: [
    pane('t-p1', 0, 0, { id: A, dir: P('acc'), since: 10 }),
    pane('t-p2', 1, 0, { id: B, dir: P('acc'), since: 20 }),           // two panes with the same session: the most recent one wins (p3)
    pane('t-p3', 0, 1, { id: B, dir: P('acc'), since: 30 }),
    pane('t-p4', 1, 1, { id: D, dir: P('acc'), ended: true }, ' --continue'), // switched account without a session: --continue was left
  ] }],
};
fs.writeFileSync(P('data/state.json'), JSON.stringify(state, null, 2));

const env = {};
for (const [k, v] of Object.entries(process.env)) if (!/^(CLAUDE|NO_COLOR|ORCHESTRA_|TERM$|WEBVIEW2_)/i.test(k)) env[k] = v;
const pathKey = Object.keys(env).find((k) => k.toLowerCase() === 'path') ?? 'PATH';
env[pathKey] = P('bin') + ';' + env[pathKey];
Object.assign(env, { ORCHESTRA_DATA_DIR: P('data'), ORCHESTRA_HISTORY_INDEX: 'off', WEBVIEW2_USER_DATA_FOLDER: P('wv'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9347' });

const log = () => (fs.existsSync(P('acc/stub.log')) ? fs.readFileSync(P('acc/stub.log'), 'utf8').trim().split(/\r?\n/) : []);
const starts = () => log().filter((l) => l.startsWith('START')).map((l) => Object.fromEntries(l.split(' ').slice(1, 5).map((kv) => kv.split('='))) );
const waitFor = async (fn, ms, what) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { const v = fn(); if (v) return v; await sleep(300); } throw new Error('timeout: ' + what); };
let app;
const launch = () => { app = spawn(exe, [], { env, detached: false, stdio: 'ignore' }); };
const killApp = () => { try { execFileSync('taskkill', ['/PID', String(app.pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* already dead */ } };
async function cdp() {
  let targets;
  for (let i = 0; i < 60 && !targets; i++) { try { targets = (await (await fetch('http://127.0.0.1:9347/json')).json()).filter((t) => t.type === 'page'); if (!targets.length) targets = undefined; } catch { await sleep(500); } }
  if (!targets) throw new Error('no CDP');
  const ws = new WebSocket(targets[0].webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener('open', r, { once: true }));
  let n = 0; const pend = new Map();
  ws.addEventListener('message', (e) => { const m = JSON.parse(e.data); if (m.id && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); } });
  const send = (method, params = {}) => new Promise((r) => { const id = ++n; pend.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
  const ev = async (expr) => (await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
  try { const w = await send('Browser.getWindowForTarget'); if (w.result) await send('Browser.setWindowBounds', { windowId: w.result.windowId, bounds: { windowState: 'minimized' } }); } catch { /* not minimized */ }
  return { ev, close: () => ws.close() };
}
const byPane = (rows) => Object.fromEntries(rows.map((r) => [r.pane, r]));
const label = (r) => (r.args.includes('--continue') ? 'CONTINUE' : r.args.includes('--resume') ? r.id : 'fresh:' + r.id);
const out = { ok: true, checks: [] };
const check = (name, got, want) => { const ok = got === want; out.checks.push({ name, ok, got, want }); if (!ok) out.ok = false; };

try {
  // ---- 1) reopen ----
  launch();
  await waitFor(() => new Set(starts().map((s) => s.pane)).size >= 4, 60000, '4 panes started');
  const s1 = byPane(starts().map((s) => ({ ...s, args: log().find((l) => l.includes('pid=' + s.pid)).split(' args=')[1] ?? '' })));
  check('reopen p1 resumes A', label(s1['t-p1']), A);
  check('reopen p2 (duplicate, lost) does NOT resume B', label(s1['t-p2']).startsWith('fresh:'), true);
  check('reopen p3 (duplicate, won) resumes B', label(s1['t-p3']), B);
  check('reopen p4 (old --continue, session ended) starts a new one', label(s1['t-p4']).startsWith('fresh:'), true);
  check('no --continue at all', Object.values(s1).some((r) => r.args.includes('--continue')), false);
  const { ev, close } = await cdp();
  // ---- 2) /resume inside p1 (A -> C) and then Restart ----
  fs.writeFileSync(P('acc', 'switch-' + s1['t-p1'].pid + '.txt'), C);
  await waitFor(() => log().some((l) => l.startsWith('SWITCH') && l.includes('pane=t-p1')), 10000, 'switch');
  await sleep(4000); // scans (1 s) -> lastSession = C
  execFileSync('taskkill', ['/PID', s1['t-p1'].root, '/T', '/F'], { stdio: 'ignore' }); // the pane's shell dies -> Restart button
  const n0 = starts().filter((s) => s.pane === 't-p1').length;
  const clicked = await (async () => { for (let i = 0; i < 30; i++) { const c = await ev("(() => { const b = [...document.querySelectorAll('button')].find((b) => /^\\s*(Restart|Reiniciar)\\s*$/.test(b.textContent || '') && b.offsetParent); if (b) { b.click(); return true; } return false; })()"); if (c) return true; await sleep(500); } return false; })();
  check('Restart button found', clicked, true);
  await waitFor(() => starts().filter((s) => s.pane === 't-p1').length > n0, 20000, 'p1 relaunched');
  const r1 = starts().filter((s) => s.pane === 't-p1').at(-1);
  r1.args = log().find((l) => l.includes('pid=' + r1.pid)).split(' args=')[1] ?? '';
  check('Restart p1 resumes C (the CURRENT session, not the baked-in A)', label(r1), C);
  // ---- 3) reopen again: each one its own ----
  await sleep(4000); // let the state be saved (persist is debounced)
  close(); killApp(); await sleep(2000);
  const before = starts().length;
  launch();
  await waitFor(() => starts().length >= before + 4, 60000, '4 panes again');
  const s3 = byPane(starts().slice(before).map((s) => ({ ...s, args: log().find((l) => l.includes('pid=' + s.pid)).split(' args=')[1] ?? '' })));
  check('2nd reopen p1 resumes C', label(s3['t-p1']), C);
  check('2nd reopen p2 resumes its own (the new one from the 1st)', label(s3['t-p2']), s1['t-p2'].id);
  check('2nd reopen p3 resumes B', label(s3['t-p3']), B);
  check('2nd reopen p4 resumes its own', label(s3['t-p4']), s1['t-p4'].id);
  const ids = Object.values(s3).map(label);
  check('4 different sessions', new Set(ids).size, 4);
} catch (e) { out.ok = false; out.error = String(e); }
finally { killApp(); out.log = log(); console.log(JSON.stringify(out, null, 1)); }
