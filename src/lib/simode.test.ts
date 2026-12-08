import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  PANE_ENV, SI_DEFAULT_GLOBS, cleanGlobs, cleanLevel, cleanTrigger, globsToText, levelOf, siAvailable, siConfig, siInUse, siLine, siMenu,
  textToGlobs, withSiSettings,
} from './simode.ts';
import { DEFAULTS, clampSettings } from './settings.ts';
import { RESERVED_ENV } from './agentenv.ts';
import { claudeSpec, codexSpec } from './model.ts';

const acc = (id: string, si?: unknown) => ({ id, name: id, dir: `C:\\Users\\u\\.claude-${id}`, isDefault: false, color: '#fff', provider: 'claude' as const, si });
const claudePane = (id: string, accountId: string, si?: unknown) => ({ id, kind: 'agent', ref: accountId, si, spec: claudeSpec(acc(accountId), { settingsPath: 'C:\\d\\bin\\orchestra-settings.json', mcpConfig: 'C:\\d\\mcp.json' }) });
const S = { siDefault: 'off', siTrigger: 'risk', siGlobs: [...SI_DEFAULT_GLOBS], siMaxLines: 150, siMaxFiles: 6, siHooks: false } as const;

test('levels and triggers: only the known values', () => {
  assert.equal(cleanLevel('debate'), 'debate');
  for (const bad of ['', 'MAX', 'ultra', 3, null, undefined, {}]) assert.equal(cleanLevel(bad), undefined);
  assert.equal(cleanTrigger('always'), 'always');
  for (const bad of ['', 'risk', 'sometimes', 1, null]) assert.equal(cleanTrigger(bad), 'risk');
});

test('globs: trimmed, deduplicated, capped; not a list = the defaults', () => {
  assert.deepEqual(cleanGlobs(['  **/net/** ', '', 7, '**/net/**', 'a\u0000b', '*********x', '**/pay/**']), ['**/net/**', '**/pay/**']);
  assert.deepEqual(cleanGlobs('nope'), [...SI_DEFAULT_GLOBS]);
  assert.deepEqual(cleanGlobs([]), []); // an empty list is a choice: no sensitive paths
  assert.equal(cleanGlobs(Array.from({ length: 200 }, (_, i) => `**/d${i}/**`)).length, 64);
  assert.deepEqual(textToGlobs(globsToText(SI_DEFAULT_GLOBS)), [...SI_DEFAULT_GLOBS]);
  assert.deepEqual(textToGlobs('**/a/**\r\n\r\n  **/b/**  \n'), ['**/a/**', '**/b/**']);
});

test('settings: defaults and clamping', () => {
  assert.equal(DEFAULTS.siDefault, 'off');
  assert.equal(DEFAULTS.siTrigger, 'risk');
  assert.equal(DEFAULTS.siHooks, false);
  const s = clampSettings({ siDefault: 'ultra', siTrigger: 'x', siGlobs: 'x', siMaxLines: -4, siMaxFiles: 1e9, siHooks: 'yes' });
  assert.deepEqual([s.siDefault, s.siTrigger, s.siHooks], ['off', 'risk', false]);
  assert.deepEqual(s.siGlobs, [...SI_DEFAULT_GLOBS]);
  assert.ok(s.siMaxLines >= 1 && s.siMaxFiles <= 10000);
  const ok = clampSettings({ siDefault: 'max', siTrigger: 'always', siGlobs: ['**/x/**'], siMaxLines: 40, siMaxFiles: 3, siHooks: true });
  assert.deepEqual([ok.siDefault, ok.siTrigger, ok.siGlobs, ok.siMaxLines, ok.siMaxFiles, ok.siHooks], ['max', 'always', ['**/x/**'], 40, 3, true]);
});

test('the pane id variable cannot be overridden by a custom variable', () => {
  assert.ok((RESERVED_ENV as readonly string[]).includes(PANE_ENV));
});

test('level of a pane: its own, else its account, else the default; only Claude panes', () => {
  const accounts = [acc('a'), acc('b', 'debate')];
  assert.deepEqual(levelOf(claudePane('p-1', 'a'), accounts, 'off'), { level: 'off', source: 'default' });
  assert.deepEqual(levelOf(claudePane('p-1', 'a'), accounts, 'consult'), { level: 'consult', source: 'default' });
  assert.deepEqual(levelOf(claudePane('p-1', 'b'), accounts, 'consult'), { level: 'debate', source: 'account' });
  assert.deepEqual(levelOf(claudePane('p-1', 'b', 'max'), accounts, 'consult'), { level: 'max', source: 'pane' });
  assert.deepEqual(levelOf(claudePane('p-1', 'b', 'off'), accounts, 'consult'), { level: 'off', source: 'pane' }); // "off" is a choice too
  assert.deepEqual(levelOf(claudePane('p-1', 'b', 'ultra'), accounts, 'consult'), { level: 'debate', source: 'account' });
  // Codex, shells: the mode does not exist there, whatever is saved.
  const codex = { id: 'p-2', kind: 'agent', ref: 'codex', si: 'max', spec: codexSpec() };
  assert.equal(siAvailable(codex), false);
  assert.equal(levelOf(codex, accounts, 'max').level, 'off');
  assert.equal(levelOf({ id: 'p-3', kind: 'shell', si: 'max', spec: { args: ['-NoLogo'] } }, accounts, 'max').level, 'off');
  assert.equal(siAvailable(claudePane('p-1', 'a')), true);
});

test('config for the hooks: only panes in the mode, with safe ids', () => {
  const accounts = [acc('a'), acc('b', 'debate')];
  const panes = [claudePane('p-1', 'a'), claudePane('p-2', 'b'), claudePane('p-3', 'a', 'max'), claudePane('../evil', 'a', 'max'), { id: 'p-9', kind: 'agent', ref: 'codex', si: 'max', spec: codexSpec() }];
  assert.deepEqual(siConfig(panes, accounts, S), { panes: { 'p-2': 'debate', 'p-3': 'max' }, trigger: 'risk', globs: [...SI_DEFAULT_GLOBS], maxLines: 150, maxFiles: 6 });
  assert.deepEqual(siConfig(panes, accounts, { ...S, siDefault: 'consult', siTrigger: 'always' }).panes, { 'p-1': 'consult', 'p-2': 'debate', 'p-3': 'max' });
  assert.equal(siInUse([claudePane('p-1', 'a')], [acc('a')], 'off'), false);
  assert.equal(siInUse([claudePane('p-1', 'a', 'consult')], [acc('a')], 'off'), true);
  assert.equal(siInUse([], [acc('b', 'debate')], 'off'), true);
  assert.equal(siInUse([], [], 'max'), true);
});

test('launch: the settings file with the hooks replaces the usual one, or is added before --mcp-config', () => {
  const si = "C:\\Users\\O'Neil\\data\\bin\\orchestra-settings-si.json";
  const pane = claudePane('p-1', 'a');
  const out = withSiSettings(pane.spec.args!, si);
  const last = out[out.length - 1];
  assert.equal(last, "& claude --settings 'C:\\Users\\O''Neil\\data\\bin\\orchestra-settings-si.json' --mcp-config 'C:\\d\\mcp.json'");
  assert.deepEqual(out.slice(0, -1), pane.spec.args!.slice(0, -1));
  // Without a settings file of its own (usage capture off): added, and --mcp-config stays last.
  const plain = claudeSpec(acc('a'), { mcpConfig: 'C:\\d\\mcp.json', resumeId: '0123abcd-0123-0123-0123-0123456789ab' });
  assert.equal(withSiSettings(plain.args!, 'C:\\d\\si.json').at(-1), "& claude --resume 0123abcd-0123-0123-0123-0123456789ab --settings 'C:\\d\\si.json' --mcp-config 'C:\\d\\mcp.json'");
  assert.equal(withSiSettings(claudeSpec(acc('a')).args!, 'C:\\d\\si.json').at(-1), "& claude --settings 'C:\\d\\si.json'");
  // A quoted path with doubled quotes is replaced whole.
  const quoted = claudeSpec(acc('a'), { settingsPath: "C:\\it's\\s.json" });
  assert.equal(withSiSettings(quoted.args!, 'C:\\d\\si.json').at(-1), "& claude --settings 'C:\\d\\si.json'");
  // Reversible: launching without the mode uses the command as it was (nothing is baked into the spec).
  assert.deepEqual(withSiSettings(pane.spec.args!, ''), pane.spec.args);
  // Not Claude: untouched.
  assert.deepEqual(withSiSettings(codexSpec().args!, si), codexSpec().args);
});

test('indicator line: level, why it fired, consults, state, quota', () => {
  assert.equal(siLine('off', { level: 'off', turn: 0, session: 0, state: 'idle' }), null);
  const idle = siLine('consult', undefined)!;
  assert.equal(idle.text, 'SI · consult · 0 this turn · 0 in session');
  assert.equal(idle.tone, 'idle');
  const due = siLine('debate', { level: 'debate', turn: 0, session: 3, state: 'due', reason: 'diff', reasonDetail: '212 lines, 3 files' }, { quota: 0.5 })!;
  assert.equal(due.text, 'SI · debate · risk: large diff · 0 this turn · 3 in session · consult due');
  assert.equal(due.tone, 'warn');
  assert.match(due.title, /212 lines, 3 files/);
  const ok = siLine('max', { level: 'max', turn: 2, session: 5, state: 'ok', reason: 'path', reasonDetail: 'src/net/a.rs' }, { quota: 0.08 })!;
  assert.equal(ok.text, 'SI · max · risk: sensitive path · 2 this turn · 5 in session · consulted · Google quota low (8 %)');
  assert.equal(ok.tone, 'ok');
  assert.equal(siLine('consult', { level: 'consult', turn: 1, session: 1, state: 'pending' })!.state, 'objections pending');
  assert.equal(siLine('consult', { level: 'consult', turn: 0, session: 0, state: 'blocked', reason: 'edits' }, { trigger: 'always' })!.reason, 'always: files changed');
  // Unknown codes from a newer backend are not shown as raw keys.
  const odd = siLine('consult', { level: 'consult', turn: 0, session: 0, state: 'weird', reason: 'cosmic' })!;
  assert.equal(odd.text, 'SI · consult · 0 this turn · 0 in session');
  // A session launched without the hooks says so instead of pretending.
  const stale = siLine('consult', undefined, { hooked: false })!;
  assert.equal(stale.restart, true);
  assert.equal(stale.state, 'restart to apply');
  assert.equal(stale.tone, 'warn');
  assert.equal(siLine('consult', undefined, { quota: null })!.quota, null);
});

test('menu: four levels, follow the default, settings; unavailable outside Claude', () => {
  const calls: unknown[] = [];
  const m = siMenu({ level: 'debate', source: 'pane', own: 'debate', inherited: 'consult', available: true, set: (l) => calls.push(l), openSettings: () => calls.push('settings') });
  assert.deepEqual(m.filter((i) => !i.separator).map((i) => i.id), ['level:off', 'level:consult', 'level:debate', 'level:max', 'inherit', 'settings']);
  assert.deepEqual(m.filter((i) => i.checked).map((i) => i.id), ['level:debate']);
  assert.equal(m.find((i) => i.id === 'inherit')!.label, 'Follow the default (consult)');
  m.find((i) => i.id === 'level:max')!.run!();
  m.find((i) => i.id === 'inherit')!.run!();
  m.find((i) => i.id === 'settings')!.run!();
  assert.deepEqual(calls, ['max', undefined, 'settings']);
  const follows = siMenu({ level: 'consult', source: 'default', own: undefined, inherited: 'consult', available: true, set: () => {}, openSettings: () => {} });
  assert.deepEqual(follows.filter((i) => i.checked).map((i) => i.id), ['inherit']);
  const na = siMenu({ level: 'off', source: 'default', own: undefined, inherited: 'off', available: false, set: () => calls.push('never'), openSettings: () => {} });
  assert.equal(na[0].disabled, true);
  assert.equal(na.some((i) => i.id.startsWith('level:')), false);
});
