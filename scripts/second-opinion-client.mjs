// Minimal stdio JSON-RPC client for the tests and the parity check of the Second Opinion addon.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.join(fileURLToPath(new URL('.', import.meta.url)), '..');
const BUNDLE = path.join(ROOT, 'src-tauri', 'addons', 'second-opinion.mjs');
// The CLI of a test that sets no double of its own: one that fails at once. Without it the server would fall back to
// the agy, claude or codex installed on the machine, and a test could ask a real model by accident.
const NO_CLI = path.join(ROOT, 'scripts', 'fixtures', 'second-opinion', 'no-cli.mjs');
// The user home of a test that sets none: an empty folder of this test process (removed when it ends), with an empty
// `.codex` (the Default Codex home) in it. Without it the server under test would look at the developer's own ~/.codex
// and ~/.claude (their sign-ins, their config). SECOND_OPINION_CODEX_DEFAULT_HOME (the Default Codex home, for the tests)
// points at the same empty `.codex`; a test that unsets it relies on SECOND_OPINION_USER_HOME.
let noHome = null;
export function emptyUserHome() {
  if (!noHome) {
    noHome = fs.mkdtempSync(path.join(os.tmpdir(), 'so-user-home-'));
    fs.mkdirSync(path.join(noHome, '.codex'));
    process.on('exit', () => { try { fs.rmSync(noHome, { recursive: true, force: true }); } catch {} });
  }
  return noHome;
}
export const emptyCodexHome = () => path.join(emptyUserHome(), '.codex');
/** What every server under test gets unless the test says otherwise: no real CLI, no real home, no health check. */
export const safeEnv = () => ({ SECOND_OPINION_NO_DOCTOR: '1', SECOND_OPINION_AGY: NO_CLI, SECOND_OPINION_CLAUDE: NO_CLI, SECOND_OPINION_CODEX: NO_CLI, SECOND_OPINION_USER_HOME: emptyUserHome(), CODEX_HOME: emptyCodexHome(), SECOND_OPINION_CODEX_DEFAULT_HOME: emptyCodexHome() });

/** Launches the bundle (or another server script) and talks JSON-RPC over stdio. */
export function server(env = {}, cwd = os.tmpdir(), script = BUNDLE) {
  // Nothing of the developer's own setup reaches the server under test: not the session it runs in, and not an API key
  // of the shell (a test that enabled a real provider by mistake would spend it). A test passes what it wants in `env`.
  const clean = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CLAUDE|SECOND_OPINION|CODEX_HOME|FAKE_)|_API_KEY$/i.test(k)));
  // No background health check: it would launch the real CLIs (a test that wants it runs --doctor itself).
  const safe = safeEnv();
  const p = spawn(process.execPath, [script], { cwd, env: { ...clean, ...safe, ...env }, stdio: ['pipe', 'pipe', 'pipe'] });
  let buf = '', id = 0;
  const waiting = new Map();
  p.stdout.on('data', (d) => {
    buf += d;
    let i;
    while ((i = buf.indexOf('\n')) >= 0) {
      const l = buf.slice(0, i); buf = buf.slice(i + 1);
      if (!l.trim()) continue;
      const m = JSON.parse(l);
      if (m.id != null && waiting.has(m.id)) { waiting.get(m.id)(m); waiting.delete(m.id); }
    }
  });
  let err = '';
  p.stderr.on('data', (d) => (err += d));
  const request = (method, params) => new Promise((ok, bad) => {
    const n = ++id;
    const t = setTimeout(() => bad(new Error(`timeout ${method}\n${err}`)), (process.env.SO_T ? +process.env.SO_T : 30_000));
    waiting.set(n, (m) => { clearTimeout(t); ok(m); });
    p.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: n, method, params }) + '\n');
  });
  return {
    async start() {
      const r = await request('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '1' } });
      p.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
      return r;
    },
    list: () => request('tools/list', {}),
    call: async (name, args) => (await request('tools/call', { name, arguments: args })).result,
    /** Starts a call without waiting: { id, done } (the id is what notifications/cancelled names). */
    begin: (name, args) => { const done = request('tools/call', { name, arguments: args }); return { id, done: done.then((m) => m.result ?? m) }; },
    notify: (method, params) => p.stdin.write(JSON.stringify({ jsonrpc: '2.0', method, params }) + '\n'),
    /** Any other request (tasks/cancel, tasks/get…): the whole JSON-RPC answer. */
    request,
    pid: p.pid,
    close: () => { p.stdin.end(); p.kill(); },
    stderr: () => err,
  };
}
