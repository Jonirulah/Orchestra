// ## HERRAMIENTA — arranca el servidor tal como lo dice una entrada MCP ya escrita (Claude .claude.json, agy
// mcp_config.json o Codex config.toml no: solo JSON) y hace initialize + tools/list + ask en dry_run.
// Sirve para comprobar que una entrada registrada por Orchestra conecta de verdad.
// Uso: node scripts/second-opinion-entrada.mjs <archivo.json> [nombre=second-opinion]
import fs from 'node:fs';
import os from 'node:os';
import { servidor } from './second-opinion-client.mjs';

const [file, name = 'second-opinion'] = process.argv.slice(2);
if (!file) { console.error('uso: second-opinion-entrada.mjs <archivo.json> [nombre]'); process.exit(2); }
const j = JSON.parse(fs.readFileSync(file, 'utf8'));
const e = j.mcpServers?.[name];
if (!e) { console.log(`SIN ENTRADA ${name}`); process.exit(1); }
if (e.command !== 'node' || !e.args?.[0]) { console.log(`ENTRADA RARA ${JSON.stringify(e)}`); process.exit(1); }
const s = servidor(e.env || {}, os.tmpdir(), e.args[0]);
try {
  const ini = await s.iniciar();
  const tools = (await s.lista()).result.tools.map((t) => t.name);
  const r = await s.llamar('ask', { question: 'hello', include_session: false, dry_run: true });
  const txt = r?.content?.[0]?.text || JSON.stringify(r);
  console.log(`CONECTA ${ini.result.serverInfo.name} tools=${tools.join(',')} env=${Object.keys(e.env || {}).join(',')}`);
  console.log(`dry_run: ${txt.split('\n')[0].slice(0, 200)}`);
} catch (err) {
  console.log(`NO CONECTA ${err.message.slice(0, 300)}`);
  process.exitCode = 1;
} finally { s.cerrar(); }
