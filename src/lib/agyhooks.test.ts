import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  AGY_HOOK_VARS, agyAccountOf, agyFeatures, agyHookedPane, agyHooksSource, agyInstalled, agyMenu, agyPaneEnv, agyRow,
  type AgyHooksInfo, type AgyHooksStatus,
} from './agyhooks.ts';
import { SI_DEFAULT_GLOBS, levelOf, siAvailable, siConfig } from './simode.ts';
import { RESERVED_ENV, spawnEnv } from './agentenv.ts';
import { claudeSpec, providerSpec } from './model.ts';
import { en } from './locales/en/index.ts';
import { es } from './locales/es/index.ts';

const agyAcc = (id: string, si?: unknown) => ({ id, name: id, dir: `C:\\Users\\u\\.antigravity-${id}`, isDefault: false, color: '#fff', provider: 'antigravity' as const, si });
const claudeAcc = (id: string) => ({ id, name: id, dir: `C:\\Users\\u\\.claude-${id}`, isDefault: false, color: '#fff', provider: 'claude' as const });
const agyPane = (id: string, accountId: string, si?: unknown) => ({ id, kind: 'agent', ref: accountId, si, spec: providerSpec(agyAcc(accountId), { agyExe: 'C:\\Users\\u\\AppData\\Local\\agy\\bin\\agy.exe' }) });
const claudePane = (id: string, accountId: string) => ({ id, kind: 'agent', ref: accountId, spec: claudeSpec(claudeAcc(accountId), {}) });
const status = (state: AgyHooksStatus['state']): AgyHooksStatus => ({ state, dir: 'C:\\Users\\u\\.antigravity-a\\.gemini\\config\\plugins\\orchestra', files: ['plugin.json', 'hooks.json', 'hook.cmd', '.orchestra-install.json'] });
const INFO: AgyHooksInfo = {
  env: { ORCHESTRA_AGENT_HOOKS: 'agy', ORCHESTRA_AGENT_HOOK_EXE: 'C:\\Program Files\\Orchestra\\orchestra.exe', ORCHESTRA_AGENT_HOOK_DIR: 'C:\\Users\\u\\AppData\\Roaming\\orchestra', SOMETHING_ELSE: 'x' },
  caps: { hooks: 'agy-plugin', siMode: true, guardRules: true, receipts: false, verified: 'live', experimental: ['launch', 'subagent'] },
};
const S = { siDefault: 'consult', siTrigger: 'risk', siGlobs: [...SI_DEFAULT_GLOBS], siMaxLines: 150, siMaxFiles: 6, siHooks: false } as const;

/** The store's map of statuses per account, as the module reads it. */
function withStatuses<T>(m: Record<string, AgyHooksStatus | undefined>, fn: () => T): T {
  agyHooksSource(() => m);
  try { return fn(); } finally { agyHooksSource(() => ({})); }
}

test('a pane is hooked only when its Antigravity account has the plugin', () => {
  const a = agyPane('p1', 'a');
  assert.equal(agyHookedPane(a), false, 'nothing known yet');
  for (const state of ['absent', 'foreign', 'unavailable', 'incomplete'] as const) assert.equal(withStatuses({ a: status(state) }, () => agyHookedPane(a)), false, state);
  // An edited plugin is still installed: the user's edits run there.
  for (const state of ['current', 'outdated', 'modified'] as const) assert.equal(withStatuses({ a: status(state) }, () => agyHookedPane(a)), true, state);
  withStatuses({ a: status('current') }, () => {
    assert.equal(agyHookedPane(agyPane('p2', 'b')), false, 'another account');
    assert.equal(agyHookedPane({ ...a, kind: 'terminal' }), false, 'not an agent pane');
    assert.equal(agyHookedPane(claudePane('p3', 'c')), false);
    // The account comes from the pane's environment first (a pane moved to another account keeps its old ref).
    assert.equal(agyHookedPane({ ...a, ref: 'zzz' }), true);
    assert.equal(agyHookedPane({ kind: 'agent', ref: 'a', spec: {} }), true);
  });
  assert.equal(agyInstalled(undefined), false);
  assert.equal(agyInstalled(null), false);
});

test('the Antigravity account of a pane', () => {
  const accounts = [agyAcc('a'), claudeAcc('c')];
  assert.equal(agyAccountOf(agyPane('p1', 'a'), accounts)?.id, 'a');
  assert.equal(agyAccountOf(claudePane('p2', 'c'), accounts), undefined);
  assert.equal(agyAccountOf({ ...agyPane('p1', 'a'), kind: 'terminal' }, accounts), undefined);
  assert.equal(agyAccountOf(agyPane('p3', 'gone'), accounts), undefined);
});

test('Super Intelligence mode is available in a hooked Antigravity pane, and only there', () => {
  const accounts = [agyAcc('a'), agyAcc('b', 'debate'), claudeAcc('c')];
  const panes = [agyPane('p1', 'a'), agyPane('p2', 'b'), claudePane('p3', 'c'), agyPane('p4', 'a', 'max')];
  // Without the plugin: as before (Claude only).
  assert.deepEqual(panes.map((p) => siAvailable(p)), [false, false, true, false]);
  assert.deepEqual(siConfig(panes, accounts, S).panes, { p3: 'consult' });
  // With the plugin in account a only: its panes take a level like any Claude pane (own, account, default).
  withStatuses({ a: status('current'), b: status('absent') }, () => {
    assert.deepEqual(panes.map((p) => siAvailable(p)), [true, false, true, true]);
    assert.deepEqual(levelOf(panes[0], accounts, 'consult'), { level: 'consult', source: 'default' });
    assert.deepEqual(levelOf(panes[3], accounts, 'consult'), { level: 'max', source: 'pane' });
    assert.deepEqual(siConfig(panes, accounts, S).panes, { p1: 'consult', p3: 'consult', p4: 'max' });
  });
  withStatuses({ a: status('current'), b: status('outdated') }, () => {
    assert.deepEqual(levelOf(panes[1], accounts, 'consult'), { level: 'debate', source: 'account' });
  });
});

test('the hook variables go to hooked panes and nowhere else', () => {
  const a = agyPane('p1', 'a');
  const base = spawnEnv(a, [], [agyAcc('a')]);
  withStatuses({ a: status('current') }, () => {
    const env = agyPaneEnv(a, base, INFO)!;
    for (const k of AGY_HOOK_VARS) assert.equal(env[k], INFO.env[k], k);
    assert.equal(env.ORCHESTRA_ACCOUNT, 'a', 'the rest of the environment stays');
    assert.equal('SOMETHING_ELSE' in env, false, 'only the three known names are taken from the backend');
    // Not known yet what to set (the backend has not answered): nothing, rather than a half-set marker.
    assert.deepEqual(agyPaneEnv(a, base, null), base);
    assert.equal(agyPaneEnv(a, undefined, INFO)!.ORCHESTRA_AGENT_HOOKS, 'agy');
  });
  // Not hooked: the same environment, and never the marker (not even from a row someone slipped in).
  assert.equal(agyPaneEnv(a, base, INFO), base);
  assert.equal(agyPaneEnv(claudePane('p3', 'c'), undefined, INFO), undefined);
  const slipped = { ...base, ORCHESTRA_AGENT_HOOKS: 'agy', orchestra_agent_hook_exe: 'C:\\evil.exe', KEEP: '1' };
  assert.deepEqual(agyPaneEnv(a, slipped, INFO), { ...base, KEEP: '1' });
  // And the user's own variable rows cannot use those names.
  for (const k of AGY_HOOK_VARS) assert.ok((RESERVED_ENV as readonly string[]).includes(k), k);
  assert.deepEqual(spawnEnv(a, [{ key: 'ORCHESTRA_AGENT_HOOKS', value: 'agy' }, { key: 'FOO', value: '1' }], [agyAcc('a')]), { ...base, FOO: '1' });
});

test('the settings row: what can be done in each state', () => {
  assert.deepEqual(agyRow(undefined), { tone: 'muted', label: 'agyhooks.state.checking', actions: [] });
  assert.deepEqual(agyRow(status('absent')), { tone: 'muted', label: 'agyhooks.state.absent', actions: ['install'] });
  assert.deepEqual(agyRow(status('current')), { tone: 'ok', label: 'agyhooks.state.current', actions: ['remove'] });
  assert.deepEqual(agyRow(status('outdated')), { tone: 'warn', label: 'agyhooks.state.outdated', actions: ['update', 'remove'] });
  // A folder Orchestra did not write, or a config home agy never used: nothing to press.
  assert.deepEqual(agyRow(status('foreign')), { tone: 'warn', label: 'agyhooks.state.foreign', actions: [] });
  assert.deepEqual(agyRow(status('unavailable')), { tone: 'muted', label: 'agyhooks.state.unavailable', actions: [] });
  assert.deepEqual(agyRow({ ...status('current'), state: 'weird' as never }).actions, []);
  // Files the user edited: Update and Remove are there, and the row names the files (the view asks before touching them).
  assert.deepEqual(agyRow({ ...status('modified'), modified: ['hook.cmd'] }), { tone: 'warn', label: 'agyhooks.state.modified', actions: ['update', 'remove'], edited: ['hook.cmd'] });
  assert.ok(agyRow(status('modified')).edited?.length, 'a modified state always asks, even without the list');
  assert.equal(agyRow(status('outdated')).edited, undefined, 'an untouched older plugin updates without asking');
  assert.deepEqual(agyRow(status('incomplete')), { tone: 'warn', label: 'agyhooks.state.incomplete', actions: ['install', 'remove'] });
});

test('what was not verified live is shown as experimental', () => {
  const f = agyFeatures(INFO.caps);
  assert.deepEqual(f.filter((x) => x.experimental).map((x) => x.id), ['launch', 'subagent']);
  assert.ok(f.length >= 5 && f.every((x) => x.label.startsWith('agyhooks.caps.')));
  // Docs only = nothing was proven, whatever the list says: every line is experimental.
  assert.ok(agyFeatures({ ...INFO.caps, verified: 'docs-only', experimental: [] }).every((x) => x.experimental));
  assert.ok(agyFeatures({ ...INFO.caps, experimental: [] }).every((x) => !x.experimental));
  assert.ok(agyFeatures(null).every((x) => x.experimental), 'unknown = not claimed');
});

test('the mode menu of an Antigravity pane without the plugin points to Settings', () => {
  const calls: string[] = [];
  const m = agyMenu({ openSettings: () => calls.push('settings') });
  assert.equal(m.length, 2);
  assert.equal(m[0].disabled, true);
  assert.equal(m[0].run, undefined);
  m[1].run?.();
  assert.deepEqual(calls, ['settings']);
});

test('every string exists in English and Spanish', () => {
  const keys = Object.keys(en).filter((k) => k.startsWith('agyhooks.'));
  assert.ok(keys.length >= 20, `${keys.length} keys`);
  for (const k of keys) assert.ok(typeof (es as Record<string, string>)[k] === 'string' && (es as Record<string, string>)[k].length > 0, `es: ${k}`);
  const used = [
    ...['checking', 'absent', 'current', 'outdated', 'foreign', 'unavailable'].map((s) => `agyhooks.state.${s}`),
    ...agyFeatures(null).map((x) => x.label), 'agyhooks.install', 'agyhooks.update', 'agyhooks.remove',
    'agyhooks.caps.live', 'agyhooks.caps.experimental', 'agyhooks.caps.receipts', 'agyhooks.menu.install', 'agyhooks.menu.settings',
  ];
  for (const k of used) assert.ok(k in en, `en: ${k}`);
  assert.equal((en as Record<string, string>)['agyhooks.caps.experimental'], 'experimental (not verified live)');
});
