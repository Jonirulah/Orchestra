import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  PANE_ENV, SI_DEFAULT_GLOBS, cleanGlobs, cleanLevel, cleanTrigger, globsToText, levelOf, siAvailable, siConfig, siInUse, siLine, siMenu,
  textToGlobs, withSiSettings,
} from './simode.ts';
// The capability lookup is read through the namespace: on a tree without it these tests fail one by one.
import * as si from './simode.ts';
import type { SiCaps } from './simode.ts';
import { DEFAULTS, clampSettings } from './settings.ts';
import { RESERVED_ENV } from './agentenv.ts';
import { agyCommand, claudeSpec, codexSpec } from './model.ts';
import { agyHooksSource } from './agyhooks.ts'; // agents-x (agy-x): which Antigravity accounts have Orchestra's plugin
import { codexHooksSource } from './codexhooks.ts'; // codex-x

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

// ---------- the mode cannot be met as a formality: what the indicator says ----------

test('indicator: a turn the hook let go without the consult says "unvalidated", and why', () => {
  const u = siLine('consult', { level: 'consult', turn: 0, session: 2, state: 'unvalidated', reason: 'path', reasonDetail: 'src/net/a.rs', unmet: 'failed' })!;
  assert.equal(u.text, 'SI · consult · risk: sensitive path · 0 this turn · 2 in session · unvalidated');
  assert.equal(u.state, 'unvalidated');
  assert.equal(u.tone, 'warn');
  assert.match(u.title, /went on without the second opinion/);
  assert.match(u.title, /Missing: the consults of this turn failed/);
  // What is missing is explained while the consult is due, never once the level is met, and never as a raw code.
  const lacking = [
    ['none', /Missing: no Second Opinion consult/], ['stale', /Missing: the code changed after the last consult/], ['families', /Missing: the answers came from one model family/],
    ['counts', /Missing: the answer does not say which model families answered/], ['cold', /Missing: no advisor was asked blind/], ['followup', /Missing: no follow-up/],
  ] as const;
  for (const [unmet, words] of lacking) {
    assert.match(siLine('max', { level: 'max', turn: 1, session: 1, state: 'due', reason: 'diff', unmet })!.title, words, unmet);
  }
  // Objections open and the level not met: both are said.
  const open = siLine('max', { level: 'max', turn: 1, session: 1, state: 'pending', reason: 'diff', unmet: 'followup' })!;
  assert.equal(open.state, 'objections pending');
  assert.match(open.title, /Missing: no follow-up/);
  assert.doesNotMatch(siLine('max', { level: 'max', turn: 1, session: 1, state: 'ok', reason: 'diff', unmet: 'cold' })!.title, /Missing/);
  assert.doesNotMatch(siLine('max', { level: 'max', turn: 1, session: 1, state: 'due', reason: 'diff', unmet: 'cosmic' })!.title, /Missing|simode\./);
  // The rule itself is always in the tooltip.
  assert.match(siLine('consult', undefined)!.title, /after the last code change/);
});

test('indicator: one family is said, not passed off as a debate', () => {
  const one = siLine('debate', { level: 'debate', turn: 1, session: 1, state: 'ok', reason: 'diff', oneFamily: true })!;
  assert.equal(one.state, 'consulted (one family)');
  assert.equal(one.text, 'SI · debate · risk: large diff · 1 this turn · 1 in session · consulted (one family)');
  assert.match(one.title, /same model family/);
  // Two families, or a level that asks for no panel: nothing to add.
  assert.equal(siLine('debate', { level: 'debate', turn: 1, session: 1, state: 'ok', oneFamily: false })!.state, 'consulted');
  assert.equal(siLine('consult', { level: 'consult', turn: 1, session: 1, state: 'ok', oneFamily: true })!.state, 'consulted');
  // While something is still missing, that is what the state says.
  assert.equal(siLine('max', { level: 'max', turn: 1, session: 1, state: 'due', reason: 'diff', unmet: 'cold', oneFamily: true })!.state, 'consult due');
});

test('indicator: a subagent that came back with risky edits is a reason of its own', () => {
  const l = siLine('consult', { level: 'consult', turn: 0, session: 0, state: 'due', reason: 'subagent', reasonDetail: '1', unmet: 'stale' })!;
  assert.equal(l.reason, 'risk: risky edits by a subagent');
});

// ---------- which agents can run the mode: a capability lookup ----------

const cmdPane = (cmd: string) => ({ kind: 'agent', spec: { args: ['-NoLogo', '-NoExit', '-Command', cmd] } });
const agyAcc = { dir: 'C:\\Users\\u\\.antigravity-lab', isDefault: false, provider: 'antigravity' as const };

test('which agent a pane runs is read from its launch command', () => {
  assert.equal(si.siAgentOf(claudePane('p-1', 'a')), 'claude');
  assert.equal(si.siAgentOf({ kind: 'agent', spec: codexSpec() }), 'codex');
  assert.equal(si.siAgentOf(cmdPane('& opencode --standalone')), 'opencode');
  // Antigravity however it is launched: from PATH, from the detected path, with the account's environment around it.
  assert.equal(si.siAgentOf(cmdPane(agyCommand(agyAcc))), 'antigravity');
  assert.equal(si.siAgentOf(cmdPane(agyCommand(agyAcc, { exe: 'C:\\Users\\u\\AppData\\Local\\agy\\bin\\agy.exe' }))), 'antigravity');
  assert.equal(si.siAgentOf(cmdPane(agyCommand({ ...agyAcc, isDefault: true }, { exe: 'C:/tools/agy.exe' }))), 'antigravity');
  // Sign-in panes and plain shells run no agent.
  assert.equal(si.siAgentOf(cmdPane(agyCommand(agyAcc, { login: true }))), null);
  assert.equal(si.siAgentOf(cmdPane('& codex login')), null);
  assert.equal(si.siAgentOf(cmdPane('& opencode auth login')), null);
  assert.equal(si.siAgentOf(cmdPane('& magyar')), null);
  assert.equal(si.siAgentOf({ kind: 'shell', spec: { args: ['-NoLogo'] } }), null);
  assert.equal(si.siAgentOf({ kind: 'agent', spec: {} }), null);
});

test('availability comes from the capability lookup, not from the name of the agent', () => {
  // Claude Code is wired and was verified live. codex-x: Codex is wired too (docs-only), but offered only in panes
  // Orchestra launches with its hooks, an opt-in setting that is off here (codexhooks.test.ts covers the switch).
  assert.deepEqual(si.SI_CAPS.claude, { hooks: 'claude', siMode: true, verified: 'live' });
  assert.deepEqual([siAvailable(claudePane('p-1', 'a')), si.siExperimental(claudePane('p-1', 'a'))], [true, false]);
  assert.deepEqual([siAvailable(cmdPane('& codex')), siAvailable(cmdPane(agyCommand(agyAcc))), siAvailable(cmdPane('& opencode'))], [false, false, false]);
  // agents-x (agy-x): Antigravity is in the table through the opt-in plugin (hooks_agy.rs); a pane of an account that
  // does not have the plugin (the one above) still has no mode. Experimental until its row says 'live'.
  assert.equal(si.SI_CAPS.antigravity?.hooks, 'agy-plugin');
  assert.equal(si.siAgentNames(), 'Claude Code, Codex, Antigravity');
  assert.equal(si.siExperimentalNames(), si.SI_CAPS.antigravity?.verified === 'live' ? 'Codex' : 'Codex, Antigravity');
  assert.deepEqual(si.SI_CAPS.codex, { hooks: 'codex', siMode: true, verified: 'docs-only' });
  codexHooksSource(() => ({ on: true, info: { commands: [['Stop', 'orchestra.exe --agent-hook codex Stop C:\\d']], timeout: 20 } }));

  // With another table (what the shared agent descriptor will supply) the same panes change, and nothing else has to.
  const caps: SiCaps = {
    claude: si.SI_CAPS.claude,
    codex: { hooks: 'codex', siMode: true, verified: 'docs-only' },
    antigravity: { hooks: 'agy-plugin', siMode: true, verified: 'live' },
    opencode: { hooks: 'none', siMode: true, verified: 'live' },
  };
  assert.deepEqual([si.siAvailable(cmdPane('& codex'), caps), si.siExperimental(cmdPane('& codex'), caps)], [true, true]);
  // agents-x (agy-x): the plugin kind also needs the plugin in the account of the pane (agyhooks.ts).
  const agyPane = { ...cmdPane(agyCommand(agyAcc)), ref: 'lab' };
  assert.equal(si.siAvailable(agyPane, caps), false);
  agyHooksSource(() => ({ lab: { state: 'current', dir: '', files: [] } }));
  assert.deepEqual([si.siAvailable(agyPane, caps), si.siExperimental(agyPane, caps)], [true, false]);
  agyHooksSource(() => ({}));
  assert.equal(si.siCapabilityOf(cmdPane('& codex'), caps)?.hooks, 'codex');
  // No hooks = no mode, whatever the flag says; an agent that is not in the table has no mode either.
  assert.equal(si.siAvailable(cmdPane('& opencode'), caps), false);
  assert.equal(si.siAvailable(cmdPane('& codex'), { claude: si.SI_CAPS.claude }), false);
  assert.equal(si.siExperimental(cmdPane('& codex'), { claude: si.SI_CAPS.claude }), false);
  assert.equal(si.siAgentNames(caps), 'Claude Code, Codex, Antigravity');
  assert.equal(si.siExperimentalNames(caps), 'Codex');
  codexHooksSource(() => ({ on: false, info: null }));
});

test('a capability built from the documentation alone shows as experimental', () => {
  const l = siLine('consult', { level: 'consult', turn: 0, session: 0, state: 'due', reason: 'path' }, { experimental: true })!;
  assert.equal(l.note, 'experimental (not verified live)');
  assert.equal(l.text, 'SI · consult · risk: sensitive path · 0 this turn · 0 in session · consult due · experimental (not verified live)');
  assert.match(l.title, /built from its documentation/);
  assert.equal(siLine('consult', undefined)!.note, null);
  const m = siMenu({ level: 'consult', source: 'pane', own: 'consult', inherited: 'off', available: true, experimental: true, set: () => {}, openSettings: () => {} });
  assert.deepEqual([m[0].id, m[0].disabled, m[0].label], ['experimental', true, 'Experimental here (not verified live)']);
  assert.equal(m.filter((i) => i.id.startsWith('level:')).length, 4);
  // Where the mode is not available the menu says which agents it works with, from the same table.
  const na = siMenu({ level: 'off', source: 'default', own: undefined, inherited: 'off', available: false, set: () => {}, openSettings: () => {} });
  assert.equal(na[0].label, 'Not available for this agent (works with: Claude Code, Codex, Antigravity)'); // agents-x: the table has Codex and Antigravity now
});
