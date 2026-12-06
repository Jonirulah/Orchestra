#!/usr/bin/env node
// TOOL: parity of the Second Opinion addon with the "consejo" MCP it comes from.
// Launches both servers over stdio with the SAME config and a made-up Claude session (temporary CLAUDE_CONFIG_DIR) and
// compares, with dry_run (sends nothing, spends no quota), what each one would send to the model.
// The addon is in English and "consejo" in Spanish, so the comparison is STRUCTURAL, not text for text: the same
// sections in the same order (tags mapped Spanish→English), the same files, the same number of transcript blocks, the
// same scrubbing (no system-reminder, email or key) and sizes within ±5 % (or ±150 characters per model: fixed labels).
// Tool and argument names: consultar→ask, consejo→ask_panel, modelo→model, pregunta→question, archivos→files,
// con_sesion→include_session, carpeta→folder, sesion_id→session_id, solo_ver→dry_run.
// Usage: node scripts/second-opinion-paridad.mjs <path to consejo's server.mjs>   (or SECOND_OPINION_REF). No path: skipped.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { server } from './second-opinion-client.mjs';

const ROOT = path.join(fileURLToPath(new URL('.', import.meta.url)), '..');
const REF = process.argv[2] || process.env.SECOND_OPINION_REF;
if (!REF || !fs.existsSync(REF)) { console.log('parity: SKIPPED (no reference server.mjs)'); process.exit(0); }

// Same config for both: the reference one (Spanish keys; the addon migrates them when reading), in a temporary folder.
const cfg = JSON.parse(fs.readFileSync(path.join(path.dirname(REF), 'modelos.json'), 'utf8'));
const data = fs.mkdtempSync(path.join(os.tmpdir(), 'so-par-data-'));
fs.writeFileSync(path.join(data, 'modelos.json'), JSON.stringify(cfg));

// Made-up session (with a system-reminder, an email and a key that must disappear).
const cc = fs.mkdtempSync(path.join(os.tmpdir(), 'so-par-claude-'));
const SID = '11111111-2222-4333-8444-555555555555';
fs.mkdirSync(path.join(cc, 'projects', 'p'), { recursive: true });
let prev = null, n = 0;
const ent = (type, content, extra = {}) => { const uuid = `u${++n}`; const o = { type, uuid, parentUuid: prev, message: { role: type, content }, ...extra }; prev = uuid; return JSON.stringify(o); };
fs.writeFileSync(path.join(cc, 'projects', 'p', SID + '.jsonl'), [
  ent('user', 'Check the plan. <system-reminder>system secret</system-reminder> My mail: ana@example.com'),
  ent('assistant', [{ type: 'text', text: 'Looking at the code.' }, { type: 'tool_use', id: 't1', name: 'Bash', input: { command: 'cat .env' } }]),
  ent('user', [{ type: 'tool_result', tool_use_id: 't1', content: 'OPENAI_API_KEY=sk-abcdefghijklmnopqrstuvwxyz' }]),
  ent('assistant', [{ type: 'text', text: 'There is a key in .env; I suggest moving it.' }]),
].join('\n') + '\n');

const env = { CLAUDE_CONFIG_DIR: cc };
const toolless = Object.keys(cfg.modelos).find((m) => cfg.proveedores[cfg.modelos[m].proveedor]?.tipo !== 'agy');
const cases = [
  ['ask with session', 'consultar', { modelo: 'argon', pregunta: 'Is the plan fine?', sesion_id: SID, carpeta: 'no', solo_ver: true }],
  ['ask without session, with folder (this repo)', 'consultar', { modelo: 'neon', pregunta: 'Review the folder', con_sesion: false, carpeta: ROOT, solo_ver: true }],
  ['ask with files, model without tools', 'consultar', { modelo: toolless, pregunta: 'Look at this', con_sesion: false, archivos: [path.join(ROOT, 'package.json') + '#L1-5'], carpeta: ROOT, solo_ver: true }],
  ['ask_panel with session', 'consejo', { pregunta: 'And now?', sesion_id: SID, carpeta: 'no', solo_ver: true }],
];
const MAP = { consultar: 'ask', consejo: 'ask_panel', modelo: 'model', pregunta: 'question', archivos: 'files', con_sesion: 'include_session', carpeta: 'folder', sesion_id: 'session_id', solo_ver: 'dry_run' };
const translate = (a) => Object.fromEntries(Object.entries(a).map(([k, v]) => [MAP[k] || k, v]));
const TAGS = { arbol_de_la_carpeta: 'folder_tree', transcripcion_de_la_sesion: 'session_transcript', archivos: 'files', archivo: 'file', pregunta_del_agente: 'agent_question' };

/** Structure of a dry_run text: sections in order, files, transcript blocks, leaks and the size of what is sent. */
function shape(t) {
  const sizes = [...t.matchAll(/(\d+) (?:characters|caracteres)/g)].map((m) => +m[1]);
  const i = t.search(/^--- /m), j = t.indexOf('\n…\n', i);
  const head = i < 0 ? '' : t.slice(i, j < 0 ? undefined : j); // start of what goes to the model
  const sections = [...head.matchAll(/^<([a-z_]+)[ >]/gm)].map((m) => TAGS[m[1]] || m[1]).filter((s) => s !== 'file');
  const files = [...head.matchAll(/<(?:file path|archivo ruta)="([^"]+)"/g)].map((m) => m[1]);
  const blocks = (head.match(/^### /gm) || []).length;
  const leaks = ['system secret', 'ana@example.com', 'sk-abcdefghijklmnop'].filter((x) => t.includes(x));
  return { sections, files, blocks, leaks, size: sizes.reduce((a, b) => a + b, 0), models: sizes.length };
}

const ref = server(env, path.dirname(REF), REF);
const mine = server({ ...env, SECOND_OPINION_DATA_DIR: data });
await ref.start(); await mine.start();
let bad = 0;
for (const [name, tool, args] of cases) {
  const a = shape((await ref.call(tool, args)).content[0].text);
  const b = shape((await mine.call(MAP[tool], translate(args))).content[0].text);
  const why = [];
  if (a.sections.join() !== b.sections.join()) why.push(`sections ${a.sections} / ${b.sections}`);
  if (a.files.join() !== b.files.join()) why.push(`files ${a.files} / ${b.files}`);
  if (a.blocks !== b.blocks) why.push(`transcript blocks ${a.blocks} / ${b.blocks}`);
  if (b.leaks.length) why.push(`leaks ${b.leaks}`);
  if (a.models !== b.models) why.push(`models ${a.models} / ${b.models}`);
  // Sizes: ±5 %, or up to 150 characters per model (the fixed English labels and tags are shorter than the Spanish ones).
  const d = Math.abs(a.size - b.size) / a.size;
  if (d > 0.05 && Math.abs(a.size - b.size) > 150 * a.models) why.push(`size ${a.size} / ${b.size} (${(d * 100).toFixed(1)} %)`);
  if (why.length) bad++;
  console.log(`${why.length ? 'DIFFERENT' : 'SAME'}  ${name}  (${a.size} / ${b.size} chars, ${(d * 100).toFixed(1)} %; ${b.sections.join(' > ')}; ${b.blocks} blocks)${why.length ? '\n   ' + why.join('\n   ') : ''}`);
}
ref.close(); mine.close();
console.log(bad ? `parity: ${bad} DIFFERENT of ${cases.length}` : `parity: ${cases.length}/${cases.length} same structure`);
process.exit(bad ? 1 : 0);
