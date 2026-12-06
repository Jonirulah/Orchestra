// Cliente JSON-RPC mínimo por stdio para las pruebas y la paridad del addon Second Opinion.
import { spawn } from 'node:child_process';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.join(fileURLToPath(new URL('.', import.meta.url)), '..');
const BUNDLE = path.join(ROOT, 'src-tauri', 'addons', 'second-opinion.mjs');

/** Lanza el bundle y habla JSON-RPC por stdio. */
export function servidor(env = {}, cwd = os.tmpdir(), script = BUNDLE) {
  const limpio = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CLAUDE|SECOND_OPINION|CODEX_HOME)/i.test(k)));
  const p = spawn(process.execPath, [script], { cwd, env: { ...limpio, ...env }, stdio: ['pipe', 'pipe', 'pipe'] });
  let buf = '', id = 0;
  const esperas = new Map();
  p.stdout.on('data', (d) => {
    buf += d;
    let i;
    while ((i = buf.indexOf('\n')) >= 0) {
      const l = buf.slice(0, i); buf = buf.slice(i + 1);
      if (!l.trim()) continue;
      const m = JSON.parse(l);
      if (m.id != null && esperas.has(m.id)) { esperas.get(m.id)(m); esperas.delete(m.id); }
    }
  });
  let err = '';
  p.stderr.on('data', (d) => (err += d));
  const pedir = (method, params) => new Promise((ok, mal) => {
    const n = ++id;
    const t = setTimeout(() => mal(new Error(`timeout ${method}\n${err}`)), (process.env.SO_T ? +process.env.SO_T : 30_000));
    esperas.set(n, (m) => { clearTimeout(t); ok(m); });
    p.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: n, method, params }) + '\n');
  });
  return {
    async iniciar() {
      const r = await pedir('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'prueba', version: '1' } });
      p.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
      return r;
    },
    lista: () => pedir('tools/list', {}),
    llamar: async (name, args) => (await pedir('tools/call', { name, arguments: args })).result,
    cerrar: () => { p.stdin.end(); p.kill(); },
    stderr: () => err,
  };
}

