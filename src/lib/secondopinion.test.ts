import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  accountRows, canActivate, configWithRows, providerKind, quotaOf, registerPlan, rowsFromConfig, validate, withAccounts,
  type AgentTarget, type SoConfig,
} from './secondopinion.ts';

const plantilla = (): SoConfig => JSON.parse(readFileSync(new URL('../../addons/second-opinion/modelos.default.json', import.meta.url), 'utf8'));
const keys = (cfg: SoConfig, hasKey = false) => validate(cfg, rowsFromConfig(cfg), hasKey).map((i) => i.key);

test('sin node en el PATH no se puede activar', () => {
  assert.equal(canActivate(null), false);
  assert.equal(canActivate({ node: null }), false);
  assert.equal(canActivate({ node: 'C:\\Program Files\\nodejs\\node.exe' }), true);
});

test('la plantilla es válida y sus proveedores se reconocen', () => {
  const c = plantilla();
  assert.deepEqual(keys(c), []);
  assert.equal(providerKind(c, 'google'), 'agy');
  assert.equal(providerKind(c, 'codex'), 'codex');
  assert.equal(providerKind(c, 'openrouter'), 'openrouter');
  assert.equal(providerKind(c, 'local'), 'local');
});

test('validación: nombres únicos y válidos, id vacío, proveedor sin clave o sin URL', () => {
  const c = plantilla();
  const rows = rowsFromConfig(c);
  rows.push({ ...rows[0] }); // argon repetido
  rows.push({ name: 'Mal Nombre', provider: 'google', id: 'x', enabled: true, effort: '', note: '', extra: {} });
  rows.push({ name: 'sinid', provider: 'google', id: ' ', enabled: true, effort: '', note: '', extra: {} });
  rows.push({ name: 'cx', provider: 'codex', id: '', enabled: true, effort: 'high', note: '', extra: {} }); // codex sin id: vale
  rows.find((r) => r.name === 'gpt')!.enabled = true; // OpenRouter sin clave
  rows.find((r) => r.name === 'qwen')!.enabled = true; // local sin URL base
  const k = validate(c, rows, false).map((i) => `${i.key}:${i.vars?.name ?? ''}`);
  assert.deepEqual(k.sort(), ['addons.so.errDuplicate:argon', 'addons.so.errId:sinid', 'addons.so.errName:Mal Nombre', 'addons.so.errNoBase:qwen', 'addons.so.errNoKey:gpt'].sort());
  // Con clave en la bóveda, OpenRouter vale.
  assert.ok(!validate(c, rows, true).some((i) => i.key === 'addons.so.errNoKey'));
});

test('validación: panel, por defecto, topes y cuentas', () => {
  const c = plantilla();
  assert.deepEqual(keys({ ...c, consejo_por_defecto: ['gpt'] }), ['addons.so.errPanel']);
  assert.deepEqual(keys({ ...c, timeout_s: 5 }), ['addons.so.errRange']);
  const sinGoogle = { ...c, accounts: c.accounts!.map((a) => (a.tipo === 'agy' ? { ...a, enabled: false } : a)) };
  assert.deepEqual(keys(sinGoogle), ['addons.so.errNoGoogle']);
  const todos = { ...c, modelos: Object.fromEntries(Object.entries(c.modelos).map(([n, m]) => [n, { ...m, enabled: false }])) };
  assert.ok(keys(todos).includes('addons.so.errNoneEnabled'));
});

test('filas ↔ config: conserva lo extra, quita del panel lo borrado y corrige el por defecto', () => {
  const c = plantilla();
  const rows = rowsFromConfig(c).filter((r) => r.name !== 'argon');
  const n = configWithRows(c, rows);
  assert.ok(!('argon' in n.modelos));
  assert.deepEqual(n.consejo_por_defecto, ['neon']);
  assert.equal(n.ask_default, 'neon');
  assert.deepEqual(n.modelos.qwen.precio, [0, 0]);
  assert.equal(n.modelos.qwen.enabled, false);
  assert.equal(n.modelos.neon.enabled, undefined);
});

test('cuentas de Google: por defecto solo la Default; el orden guardado manda y las nuevas salen apagadas', () => {
  const c = plantilla();
  c.accounts = [];
  const det = [{ id: 'default', label: 'Default', dir: null, detected: true }, { id: 'antigravity-w', label: 'w', dir: 'C:\\u\\.antigravity-w', detected: true }];
  const r = accountRows(det, c, 'agy');
  assert.deepEqual(r.map((x) => [x.id, x.enabled]), [['default', true], ['antigravity-w', false]]);
  // Guardado: w primero y encendida, Default apagada; una carpeta manual que ya no se detecta sigue.
  const g = withAccounts(c, 'agy', [{ ...r[1], enabled: true }, { ...r[0], enabled: false }, { id: 'c2', label: 'c2', dir: 'E:\\c2', detected: false, enabled: true }]);
  const r2 = accountRows(det, g, 'agy');
  assert.deepEqual(r2.map((x) => [x.id, x.enabled]), [['antigravity-w', true], ['default', false], ['c2', true]]);
  // No mezcla las de Codex.
  assert.ok(withAccounts(g, 'codex', []).accounts!.some((a) => a.tipo === 'agy'));
});

test('cuota: % de las 5 h y semanal por grupo', () => {
  const b = { 'gemini-5h': { f: 0 }, 'gemini-weekly': { f: 0.7496 }, '3p-5h': { f: 1 } };
  assert.deepEqual(quotaOf(b), { five: 0, week: 75 });
  assert.deepEqual(quotaOf(b, '3p'), { five: 100, week: null });
  assert.deepEqual(quotaOf(undefined), { five: null, week: null });
});

test('aplicar: marca las que faltan y quita solo las nuestras', () => {
  const a = (id: string, state: AgentTarget['state']): AgentTarget => ({ id, provider: 'claude', label: id, dir: id, isDefault: false, state, error: null });
  const agents = [a('x', 'off'), a('y', 'ours'), a('z', 'foreign'), a('w', 'ours')];
  assert.deepEqual(registerPlan(agents, new Set(['x', 'y', 'z'])), { on: ['x'], off: ['w'] });
});
