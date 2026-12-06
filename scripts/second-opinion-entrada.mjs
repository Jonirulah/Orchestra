// ## TOOL — starts the server exactly as an MCP entry already written says (Claude .claude.json or agy mcp_config.json;
// JSON only, not Codex config.toml) and runs initialize + tools/list + ask in dry_run.
// Used to check that an entry registered by Orchestra really connects.
// Usage: node scripts/second-opinion-entrada.mjs <file.json> [name=second-opinion]
import fs from 'node:fs';
import os from 'node:os';
import { server } from './second-opinion-client.mjs';

const [file, name = 'second-opinion'] = process.argv.slice(2);
if (!file) { console.error('usage: second-opinion-entrada.mjs <file.json> [name]'); process.exit(2); }
const j = JSON.parse(fs.readFileSync(file, 'utf8'));
const e = j.mcpServers?.[name];
if (!e) { console.log(`NO ENTRY ${name}`); process.exit(1); }
if (e.command !== 'node' || !e.args?.[0]) { console.log(`ODD ENTRY ${JSON.stringify(e)}`); process.exit(1); }
const s = server(e.env || {}, os.tmpdir(), e.args[0]);
try {
  const ini = await s.start();
  const tools = (await s.list()).result.tools.map((t) => t.name);
  const r = await s.call('ask', { question: 'hello', include_session: false, dry_run: true });
  const txt = r?.content?.[0]?.text || JSON.stringify(r);
  console.log(`CONNECTS ${ini.result.serverInfo.name} tools=${tools.join(',')} env=${Object.keys(e.env || {}).join(',')}`);
  console.log(`dry_run: ${txt.split('\n')[0].slice(0, 200)}`);
} catch (err) {
  console.log(`DOES NOT CONNECT ${err.message.slice(0, 300)}`);
  process.exitCode = 1;
} finally { s.close(); }
