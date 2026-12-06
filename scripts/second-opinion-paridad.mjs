#!/usr/bin/env node
// HERRAMIENTA: paridad del addon Second Opinion con el MCP «consejo» del que nace.
// Lanza los dos servidores por stdio con la MISMA config y una sesión de Claude inventada (CLAUDE_CONFIG_DIR temporal) y
// compara, con dry_run (no envía nada ni gasta cuota), lo que cada uno mandaría al modelo.
// Equivalencias: consultar→ask, consejo→ask_panel, modelo→model, modelos→models, pregunta→question, archivos→files,
// con_sesion→include_session, carpeta→folder, sesion_id→session_id, solo_ver→dry_run.
// Uso: node scripts/second-opinion-paridad.mjs <ruta a server.mjs de consejo>   (o SECOND_OPINION_REF). Sin ruta: se salta.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { servidor } from './second-opinion-client.mjs';

const ROOT = path.join(fileURLToPath(new URL('.', import.meta.url)), '..');
const REF = process.argv[2] || process.env.SECOND_OPINION_REF;
if (!REF || !fs.existsSync(REF)) { console.log('paridad: SALTADA (no hay server.mjs de referencia)'); process.exit(0); }

// Config idéntica para los dos: la de la referencia (en una carpeta temporal para el addon).
const cfg = JSON.parse(fs.readFileSync(path.join(path.dirname(REF), 'modelos.json'), 'utf8'));
const datos = fs.mkdtempSync(path.join(os.tmpdir(), 'so-par-datos-'));
fs.writeFileSync(path.join(datos, 'modelos.json'), JSON.stringify(cfg));

// Sesión inventada (con system-reminder, email y clave que deben desaparecer).
const cc = fs.mkdtempSync(path.join(os.tmpdir(), 'so-par-claude-'));
const SID = '11111111-2222-4333-8444-555555555555';
fs.mkdirSync(path.join(cc, 'projects', 'p'), { recursive: true });
let prev = null, n = 0;
const ent = (type, content, extra = {}) => { const uuid = `u${++n}`; const o = { type, uuid, parentUuid: prev, message: { role: type, content }, ...extra }; prev = uuid; return JSON.stringify(o); };
fs.writeFileSync(path.join(cc, 'projects', 'p', SID + '.jsonl'), [
  ent('user', 'Revisa el plan. <system-reminder>secreto del sistema</system-reminder> Mi correo: ana@example.com'),
  ent('assistant', [{ type: 'text', text: 'Miro el código.' }, { type: 'tool_use', id: 't1', name: 'Bash', input: { command: 'cat .env' } }]),
  ent('user', [{ type: 'tool_result', tool_use_id: 't1', content: 'OPENAI_API_KEY=sk-abcdefghijklmnopqrstuvwxyz' }]),
  ent('assistant', [{ type: 'text', text: 'Hay una clave en .env; propongo moverla.' }]),
].join('\n') + '\n');

const env = { CLAUDE_CONFIG_DIR: cc };
const casos = [
  ['consultar/ask con sesión', 'consultar', { modelo: 'argon', pregunta: '¿Está bien el plan?', sesion_id: SID, carpeta: 'no', solo_ver: true }],
  ['consultar/ask sin sesión, con carpeta (este repo)', 'consultar', { modelo: 'neon', pregunta: 'Revisa la carpeta', con_sesion: false, carpeta: ROOT, solo_ver: true }],
  ['consultar/ask con archivos, modelo sin herramientas', 'consultar', { modelo: Object.keys(cfg.modelos).find((m) => cfg.proveedores[cfg.modelos[m].proveedor]?.tipo !== 'agy'), pregunta: 'Mira esto', con_sesion: false, archivos: [path.join(ROOT, 'package.json') + '#L1-5'], carpeta: ROOT, solo_ver: true }],
  ['consejo/ask_panel con sesión', 'consejo', { pregunta: '¿Y ahora?', sesion_id: SID, carpeta: 'no', solo_ver: true }],
];
const MAPA = { consultar: 'ask', consejo: 'ask_panel', modelo: 'model', modelos: 'models', pregunta: 'question', archivos: 'files', con_sesion: 'include_session', carpeta: 'folder', sesion_id: 'session_id', solo_ver: 'dry_run' };
const traducir = (a) => Object.fromEntries(Object.entries(a).map(([k, v]) => [MAPA[k] || k, v]));

const ref = servidor(env, path.dirname(REF), REF);
const nuevo = servidor({ ...env, SECOND_OPINION_DATA_DIR: datos });
await ref.iniciar(); await nuevo.iniciar();
let malos = 0;
for (const [nombre, herr, args] of casos) {
  const a = (await ref.llamar(herr, args)).content[0].text;
  const b = (await nuevo.llamar(MAPA[herr], traducir(args))).content[0].text;
  const igual = a === b;
  if (!igual) malos++;
  console.log(`${igual ? 'IGUAL' : 'DISTINTO'}  ${nombre}  (${a.length} / ${b.length} caracteres) · ${a.split('\n')[0].slice(0, 110)}`);
  if (!igual) {
    const i = [...a].findIndex((c, k) => c !== b[k]);
    console.log(`   primera diferencia en ${i}:\n   ref:   ${JSON.stringify(a.slice(Math.max(0, i - 60), i + 80))}\n   nuevo: ${JSON.stringify(b.slice(Math.max(0, i - 60), i + 80))}`);
  }
}
ref.cerrar(); nuevo.cerrar();
console.log(malos ? `paridad: ${malos} DISTINTOS de ${casos.length}` : `paridad: ${casos.length}/${casos.length} iguales`);
process.exit(malos ? 1 : 0);
