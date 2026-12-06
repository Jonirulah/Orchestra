// Pruebas del addon Second Opinion por stdio, contra el bundle que lleva Orchestra (src-tauri/addons/second-opinion.mjs).
// No gastan cuota: «agy» es un doble (fixtures/second-opinion/fake-agy.mjs) y las consultas reales van con dry_run.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { servidor } from './second-opinion-client.mjs';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.join(fileURLToPath(new URL('.', import.meta.url)), '..');
const BUNDLE = path.join(ROOT, 'src-tauri', 'addons', 'second-opinion.mjs');
const FAKE = path.join(ROOT, 'scripts', 'fixtures', 'second-opinion', 'fake-agy.mjs');

function datos(config) {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), 'so-datos-'));
  if (config) fs.writeFileSync(path.join(d, 'modelos.json'), JSON.stringify(config));
  return d;
}
const plantilla = () => JSON.parse(fs.readFileSync(path.join(ROOT, 'addons', 'second-opinion', 'modelos.default.json'), 'utf8'));

test('bundle: initialize + tools/list con ask y ask_panel', async () => {
  const s = servidor({ SECOND_OPINION_DATA_DIR: datos() });
  try {
    const ini = await s.iniciar();
    assert.equal(ini.result.serverInfo.name, 'second-opinion');
    const l = (await s.lista()).result.tools;
    assert.deepEqual(l.map((t) => t.name).sort(), ['ask', 'ask_panel']);
    const ask = l.find((t) => t.name === 'ask');
    for (const k of ['model', 'question', 'files', 'include_session', 'folder', 'session_id', 'effort', 'max_kchars', 'dry_run']) assert.ok(k in ask.inputSchema.properties, k);
    // Sin modelos.json en los datos: la plantilla. Los apagados (gpt, grok, qwen, codex) no se ofrecen.
    assert.deepEqual(ask.inputSchema.properties.model.enum, ['argon', 'neon', 'hydrogen']);
  } finally { s.cerrar(); }
});

test('modelo apagado: ni se ofrece ni se acepta', async () => {
  const c = plantilla(); c.modelos.neon.enabled = false;
  const s = servidor({ SECOND_OPINION_DATA_DIR: datos(c) });
  try {
    await s.iniciar();
    const l = (await s.lista()).result.tools;
    assert.ok(!l.find((t) => t.name === 'ask').inputSchema.properties.model.enum.includes('neon'));
    // Se apaga con la sesión abierta: la llamada lo rechaza aunque el esquema viejo lo ofreciera.
    const c2 = plantilla(); c2.modelos.argon.enabled = false;
    const d = datos(c2);
    const s2 = servidor({ SECOND_OPINION_DATA_DIR: d });
    await s2.iniciar();
    fs.writeFileSync(path.join(d, 'modelos.json'), JSON.stringify({ ...c2, modelos: { ...c2.modelos, hydrogen: { ...c2.modelos.hydrogen, enabled: false } } }));
    const r = await s2.llamar('ask', { model: 'hydrogen', question: 'x', include_session: false, dry_run: true });
    s2.cerrar();
    assert.equal(r.isError, true);
    assert.match(r.content[0].text, /disabled/);
  } finally { s.cerrar(); }
});

test('dry_run sin sesión: pregunta y nada más; ask sin model usa el por defecto', async () => {
  const s = servidor({ SECOND_OPINION_DATA_DIR: datos() });
  try {
    await s.iniciar();
    const r = await s.llamar('ask', { question: 'hola?', include_session: false, folder: 'no', dry_run: true });
    assert.ok(!r.isError, r.content[0].text);
    assert.match(r.content[0].text, /^sin transcripción · sin carpeta \(pedido\)/);
    assert.match(r.content[0].text, /<pregunta_del_agente>\nhola\?\n<\/pregunta_del_agente>/);
  } finally { s.cerrar(); }
});

test('rotación: la por defecto agotada (usage 0 %) y otra con fallo de cuota → responde la tercera, y queda en el log', async () => {
  const raiz = fs.mkdtempSync(path.join(os.tmpdir(), 'so-rot-'));
  const c2 = path.join(raiz, 'so-cuenta-falla-cuota'), c3 = path.join(raiz, 'so-cuenta-buena'), off = path.join(raiz, 'so-cuenta-apagada');
  for (const d of [c2, c3, off]) fs.mkdirSync(d);
  const c = plantilla();
  c.accounts = [
    { id: 'default', label: 'Default', dir: null, enabled: true, tipo: 'agy' },
    { id: 'apagada', label: 'Off', dir: off, enabled: false, tipo: 'agy' },
    { id: 'c2', label: 'C2', dir: c2, enabled: true, tipo: 'agy' },
    { id: 'c3', label: 'C3', dir: c3, enabled: true, tipo: 'agy' },
  ];
  const d = datos(c), flog = path.join(raiz, 'agy.log');
  const s = servidor({ SECOND_OPINION_DATA_DIR: d, SECOND_OPINION_AGY: FAKE, FAKE_AGY_DEFAULT: 'default-agotada', FAKE_AGY_LOG: flog });
  try {
    await s.iniciar();
    const r = await s.llamar('ask', { model: 'neon', question: '¿2+2?', include_session: false, folder: 'no' });
    assert.ok(!r.isError, r.content[0].text);
    assert.match(r.content[0].text, /respuesta de so-cuenta-buena con gemini-4-neon-xhigh/);
    assert.match(r.content[0].text, /account c3/);
    const llamadas = fs.readFileSync(flog, 'utf8').trim().split('\n').map((l) => JSON.parse(l));
    assert.ok(!llamadas.some((x) => x.cuenta === 'so-cuenta-apagada'), 'la cuenta apagada no se usa');
    assert.ok(!llamadas.some((x) => x.cuenta === 'default-agotada' && x.args[0] !== 'usage'), 'con 0 % no se le manda la pregunta');
    assert.ok(llamadas.filter((x) => x.cuenta.startsWith('so-cuenta')).every((x) => x.forced === '1'), 'entorno de cuenta con carpeta');
    const log = fs.readFileSync(path.join(d, 'second-opinion.log.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l)).pop();
    assert.equal(log.cuenta, 'c3');
    assert.equal(log.saltadas.length, 2);
    // Todas agotadas: error claro con las cuentas probadas.
    const c4 = { ...c, accounts: c.accounts.filter((a) => a.id !== 'c3') };
    fs.writeFileSync(path.join(d, 'modelos.json'), JSON.stringify(c4));
    const r2 = await s.llamar('ask', { model: 'neon', question: 'x', include_session: false, folder: 'no' });
    assert.equal(r2.isError, true);
    assert.match(r2.content[0].text, /no agy account with quota left\. Tried: default .*c2/);
  } finally { s.cerrar(); }
});

test('lanzado por Antigravity: sin transcripción y lo dice', async () => {
  const s = servidor({ SECOND_OPINION_DATA_DIR: datos(), SECOND_OPINION_HOST: 'agy' });
  try {
    await s.iniciar();
    const l = (await s.lista()).result.tools;
    assert.match(l.find((t) => t.name === 'ask').description, /transcript is not available/);
    const r = await s.llamar('ask', { model: 'argon', question: 'x', folder: 'no', dry_run: true });
    assert.match(r.content[0].text, /^sin transcripción \(Antigravity no expone/);
  } finally { s.cerrar(); }
});

test('lanzado por Codex: arma la transcripción del rollout de su CODEX_HOME (sin instrucciones, emails ni claves)', async () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'so-codex-'));
  const proj = fs.mkdtempSync(path.join(os.tmpdir(), 'so-proj-'));
  const dia = path.join(home, 'sessions', '2026', '12', '06');
  fs.mkdirSync(dia, { recursive: true });
  const L = (o) => JSON.stringify(o);
  const ri = (payload) => L({ timestamp: '2026-12-06T10:00:00Z', type: 'response_item', payload });
  // Otro rollout más nuevo pero de otra carpeta: no debe elegirse.
  fs.writeFileSync(path.join(dia, 'rollout-2026-12-06T09-00-00-otra.jsonl'), [L({ type: 'session_meta', payload: { id: 'otra', cwd: os.tmpdir() } }), ri({ type: 'message', role: 'user', content: [{ type: 'input_text', text: 'NO ESTA' }] })].join('\n') + '\n');
  const bueno = path.join(dia, 'rollout-2026-12-06T08-00-00-buena.jsonl');
  fs.writeFileSync(bueno, [
    L({ type: 'session_meta', payload: { id: '0199aaaa-bbbb', cwd: proj } }),
    ri({ type: 'message', role: 'developer', content: [{ type: 'input_text', text: 'instrucciones de sistema' }] }),
    ri({ type: 'message', role: 'user', content: [{ type: 'input_text', text: '<environment_context>cwd</environment_context>' }] }),
    ri({ type: 'message', role: 'user', content: [{ type: 'input_text', text: 'Arregla el test; mi correo es ana@example.com y API_KEY=abcdefgh12345678' }] }),
    ri({ type: 'reasoning', summary: [] }),
    ri({ type: 'function_call', name: 'shell', arguments: '{"command":["ls"]}', call_id: 'c1' }),
    ri({ type: 'function_call_output', call_id: 'c1', output: 'a.txt' }),
    ri({ type: 'message', role: 'assistant', content: [{ type: 'output_text', text: 'Hecho.' }] }),
  ].join('\n') + '\n');
  const ahora = Date.now() / 1000;
  fs.utimesSync(bueno, ahora - 60, ahora - 60);
  const s = servidor({ SECOND_OPINION_DATA_DIR: datos(), SECOND_OPINION_HOST: 'codex', CODEX_HOME: home }, proj);
  try {
    await s.iniciar();
    const r = await s.llamar('ask', { model: 'argon', question: 'x', folder: 'no', dry_run: true });
    const t = r.content[0].text;
    assert.match(t, /^sesión 0199aaaa vía rollout de Codex/);
    assert.match(t, /### USUARIO\nArregla el test; mi correo es \[email\] y API_KEY=\[clave\]/);
    assert.match(t, /\[shell\] \{"command":\["ls"\]\}/);
    assert.match(t, /\[resultado\] a\.txt/);
    assert.match(t, /### ASISTENTE\nHecho\./);
    for (const no of ['NO ESTA', 'instrucciones de sistema', 'environment_context']) assert.ok(!t.includes(no), no);
  } finally { s.cerrar(); }
});

test('el bundle versionado coincide con el código fuente', () => {
  const r = spawnSync(process.execPath, [path.join(ROOT, 'scripts', 'build-second-opinion.mjs'), '--check'], { encoding: 'utf8' });
  assert.equal(r.status, 0, r.stderr);
});
