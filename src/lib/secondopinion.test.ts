import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  accountRows, canActivate, configWithRows, providerKind, quotaOf, registerPlan, rowsFromConfig, sameFamily, validate, withAccounts,
  type AgentTarget, type SoConfig,
} from './secondopinion.ts';

const template = (): SoConfig => JSON.parse(readFileSync(new URL('../../addons/second-opinion/models.default.json', import.meta.url), 'utf8'));
const keys = (cfg: SoConfig, hasKey = false) => validate(cfg, rowsFromConfig(cfg), hasKey).map((i) => i.key);

test('without node on PATH it cannot be switched on', () => {
  assert.equal(canActivate(null), false);
  assert.equal(canActivate({ node: null }), false);
  assert.equal(canActivate({ node: 'C:\\Program Files\\nodejs\\node.exe' }), true);
});

test('the template is valid and its providers are recognised', () => {
  const c = template();
  assert.deepEqual(keys(c), []);
  assert.equal(providerKind(c, 'google'), 'agy');
  assert.equal(providerKind(c, 'codex'), 'codex');
  assert.equal(providerKind(c, 'claude'), 'claude');
  assert.ok(!c.panel_default!.some((n) => c.models[n].provider === 'claude'), 'Claude models are not in the default panel');
  assert.equal(c.models['claude-sonnet'].enabled, undefined, 'but they are enabled');
  assert.equal(providerKind(c, 'openrouter'), 'openrouter');
  assert.equal(providerKind(c, 'local'), 'local');
});

test('validation: unique and valid names, empty id, provider without key or without URL', () => {
  const c = template();
  const rows = rowsFromConfig(c);
  rows.push({ ...rows[0] }); // argon repeated
  rows.push({ name: 'Bad Name', provider: 'google', id: 'x', enabled: true, effort: '', note: '', extra: {} });
  rows.push({ name: 'noid', provider: 'google', id: ' ', enabled: true, effort: '', note: '', extra: {} });
  rows.push({ name: 'cx', provider: 'codex', id: '', enabled: true, effort: 'high', note: '', extra: {} }); // codex without id: fine
  rows.find((r) => r.name === 'gpt')!.enabled = true; // OpenRouter without key
  rows.find((r) => r.name === 'qwen')!.enabled = true; // local without base URL
  const k = validate(c, rows, false).map((i) => `${i.key}:${i.vars?.name ?? ''}`);
  assert.deepEqual(k.sort(), ['addons.so.errDuplicate:argon', 'addons.so.errId:noid', 'addons.so.errName:Bad Name', 'addons.so.errNoBase:qwen', 'addons.so.errNoKey:gpt'].sort());
  // With a key in the vault, OpenRouter is fine.
  assert.ok(!validate(c, rows, true).some((i) => i.key === 'addons.so.errNoKey'));
});

test('validation: panel, default, limits and accounts', () => {
  const c = template();
  assert.deepEqual(keys({ ...c, panel_default: ['gpt'] }), ['addons.so.errPanel']);
  assert.deepEqual(keys({ ...c, timeout_s: 5 }), ['addons.so.errRange']);
  const noGoogle = { ...c, accounts: c.accounts!.map((a) => (a.type === 'agy' ? { ...a, enabled: false } : a)) };
  assert.deepEqual(keys(noGoogle), ['addons.so.errNoGoogle']);
  const allOff = { ...c, models: Object.fromEntries(Object.entries(c.models).map(([n, m]) => [n, { ...m, enabled: false }])) };
  assert.ok(keys(allOff).includes('addons.so.errNoneEnabled'));
});

test('validation: image limits (per call 0-16, MB 1-20, session 0-8, whole numbers; missing = defaults)', () => {
  const c = template();
  const { images_max: _a, images_max_mb: _b, session_images: _c, ...missing } = c;
  assert.deepEqual(keys(missing as SoConfig), []);
  assert.deepEqual(keys({ ...c, images_max: 0, session_images: 0, images_max_mb: 20 }), []);
  const bad = (v: Partial<SoConfig>) => validate({ ...c, ...v }, rowsFromConfig(c), false).map((i) => `${i.key}:${i.vars?.what}`);
  assert.deepEqual(bad({ images_max: 17 }), ['addons.so.errRange:images_max']);
  assert.deepEqual(bad({ images_max_mb: 0 }), ['addons.so.errRange:images_max_mb']);
  assert.deepEqual(bad({ session_images: 9 }), ['addons.so.errRange:session_images']);
  assert.deepEqual(bad({ session_images: 1.5 }), ['addons.so.errRange:session_images']);
});

test('rows <-> config: keeps the extra fields, drops deleted ones from the panel and fixes the default', () => {
  const c = template();
  const rows = rowsFromConfig(c).filter((r) => r.name !== 'argon');
  const n = configWithRows(c, rows);
  assert.ok(!('argon' in n.models));
  assert.deepEqual(n.panel_default, ['neon']);
  assert.equal(n.ask_default, 'neon');
  assert.deepEqual(n.models.qwen.price, [0, 0]);
  assert.equal(n.models.qwen.enabled, false);
  assert.equal(n.models.neon.enabled, undefined);
  assert.equal(n.session_images, 3, 'image limits survive saving the rows');
});

test('Google accounts: only Default by default; the saved order rules and new ones come off', () => {
  const c = template();
  c.accounts = [];
  const det = [{ id: 'default', label: 'Default', dir: null, detected: true }, { id: 'antigravity-w', label: 'w', dir: 'C:\\u\\.antigravity-w', detected: true }];
  const r = accountRows(det, c, 'agy');
  assert.deepEqual(r.map((x) => [x.id, x.enabled]), [['default', true], ['antigravity-w', false]]);
  // Saved: w first and on, Default off; a manual folder that is no longer detected stays.
  const g = withAccounts(c, 'agy', [{ ...r[1], enabled: true }, { ...r[0], enabled: false }, { id: 'c2', label: 'c2', dir: 'E:\\c2', detected: false, enabled: true }]);
  const r2 = accountRows(det, g, 'agy');
  assert.deepEqual(r2.map((x) => [x.id, x.enabled]), [['antigravity-w', true], ['default', false], ['c2', true]]);
  // Codex ones are not mixed in.
  assert.ok(withAccounts(g, 'codex', []).accounts!.some((a) => a.type === 'agy'));
});

test('quota: % of the 5-hour and weekly windows per group', () => {
  const b = { 'gemini-5h': { f: 0 }, 'gemini-weekly': { f: 0.7496 }, '3p-5h': { f: 1 } };
  assert.deepEqual(quotaOf(b), { five: 0, week: 75 });
  assert.deepEqual(quotaOf(b, '3p'), { five: 100, week: null });
  assert.deepEqual(quotaOf(undefined), { five: null, week: null });
});

test('apply: ticks the missing ones and removes only ours', () => {
  const a = (id: string, state: AgentTarget['state']): AgentTarget => ({ id, provider: 'claude', label: id, dir: id, isDefault: false, state, error: null });
  const agents = [a('x', 'off'), a('y', 'ours'), a('z', 'foreign'), a('w', 'ours')];
  assert.deepEqual(registerPlan(agents, new Set(['x', 'y', 'z'])), { on: ['x'], off: ['w'] });
});

test('Claude: without an id is fine (its default model); no Claude account ticked is an error', () => {
  const c = template();
  const rows = rowsFromConfig(c);
  rows.find((r) => r.name === 'claude-opus')!.id = '';
  assert.deepEqual(validate(c, rows, false), []);
  const off = { ...c, accounts: c.accounts!.map((a) => (a.type === 'claude' ? { ...a, enabled: false } : a)) };
  assert.deepEqual(keys(off), ['addons.so.errNoClaudeAcc']);
});

test('same-family note: only with a Claude caller (registered or ticked) and an enabled Claude model', () => {
  const c = template();
  const rows = rowsFromConfig(c);
  const ag = (provider: AgentTarget['provider'], state: AgentTarget['state']): AgentTarget => ({ id: provider + state, provider, label: '', dir: '', isDefault: true, state, error: null });
  assert.equal(sameFamily([ag('claude', 'ours')], new Set(), c, rows), true);
  assert.equal(sameFamily([ag('claude', 'off')], new Set(['claudeoff']), c, rows), true);
  assert.equal(sameFamily([ag('claude', 'off')], new Set(), c, rows), false);
  assert.equal(sameFamily([ag('agy', 'ours')], new Set(), c, rows), false);
  const noClaude = rows.map((r) => (c.providers[r.provider]?.type === 'claude' ? { ...r, enabled: false } : r));
  assert.equal(sameFamily([ag('claude', 'ours')], new Set(), c, noClaude), false);
});
