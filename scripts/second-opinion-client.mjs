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
// The Codex home of a test that sets none: an empty folder of this test process (removed when it ends). Without it the
// server under test would look at the developer's own ~/.codex (its sign-in, its config). The same goes for
// SECOND_OPINION_CODEX_DEFAULT_HOME (the Default Codex account's home): a test that unsets it must point HOME and
// USERPROFILE at a temporary folder first.
let noHome = null;
export function emptyCodexHome() {
  if (!noHome) {
    noHome = fs.mkdtempSync(path.join(os.tmpdir(), 'so-codex-home-'));
    process.on('exit', () => { try { fs.rmSync(noHome, { recursive: true, force: true }); } catch {} });
  }
  return noHome;
}

/** Launches the bundle (or another server script) and talks JSON-RPC over stdio. */
export function server(env = {}, cwd = os.tmpdir(), script = BUNDLE) {
  // Nothing of the developer's own setup reaches the server under test: not the session it runs in, and not an API key
  // of the shell (a test that enabled a real provider by mistake would spend it). A test passes what it wants in `env`.
  const clean = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CLAUDE|SECOND_OPINION|CODEX_HOME|FAKE_)|_API_KEY$/i.test(k)));
  // No background health check: it would launch the real CLIs (a test that wants it runs --doctor itself).
  const safe = { SECOND_OPINION_NO_DOCTOR: '1', SECOND_OPINION_AGY: NO_CLI, SECOND_OPINION_CLAUDE: NO_CLI, SECOND_OPINION_CODEX: NO_CLI, CODEX_HOME: emptyCodexHome(), SECOND_OPINION_CODEX_DEFAULT_HOME: emptyCodexHome() };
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
