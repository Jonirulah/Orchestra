import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  CODE_MODE_ENV, RESERVED_ENV, cleanEnvRows, codeModeOn, customEnvFor, envIssues, envMap, exportableEnv, setCodeMode, spawnEnv,
} from './agentenv.ts';
import type { EnvRow } from './agentenv.ts';
import { claudeSpec, mcpLoginSpec, normalizeAccounts, providerSpec } from './model.ts';
import type { Account, Pane, PaneSpec } from './model.ts';
import { DEFAULTS, SECTION_KEYS, clampSettings } from './settings.ts';
import { buildBackup, mergeBackup, parseBackup, serializeBackup } from './backup.ts';
import type { BackupState } from './backup.ts';
import { fromSaved, toSaved } from './savedws.ts';

const acc = (id: string, provider: Account['provider'], extra: Partial<Account> = {}): Account =>
  ({ id, name: id, dir: `C:\\Users\\me\\.${provider}-${id}`, isDefault: false, color: '#f5b942', provider, ...extra });
const pane = (spec: PaneSpec, ref?: string, kind: Pane['kind'] = 'agent'): Pane =>
  ({ id: 't-1', col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind, icon: 'bot', title: 'x', ref, spec });
const rows = (...kv: [string, string][]): EnvRow[] => kv.map(([key, value]) => ({ key, value }));

const claude = acc('c1', 'claude');
const codex = acc('x1', 'codex');
const oc = acc('o1', 'opencode');
const ACCS = [claude, codex, oc];
const G = rows([CODE_MODE_ENV, '1'], ['FOO', 'global']);

test('the global list applies to Claude, Codex, opencode and the MCP sign-in (and not to a normal shell)', () => {
  for (const [a, spec] of [[claude, claudeSpec(claude)], [codex, providerSpec(codex)], [oc, providerSpec(oc)], [codex, mcpLoginSpec('codex', codex, 'srv')]] as const) {
    const env = spawnEnv(pane(spec, a.id), G, ACCS)!;
    assert.equal(env[CODE_MODE_ENV], '1', `${a.provider}: the global one is missing`);
    assert.equal(env.FOO, 'global');
    assert.equal(env.ORCHESTRA_ACCOUNT, a.id, 'Orchestra\'s ones remain');
  }
  // MCP sign-in without an account (the usual "Codex" launcher): it's an agent too.
  assert.equal(spawnEnv(pane(mcpLoginSpec('codex', null, 'srv')), G, ACCS)?.FOO, 'global');
  // A shell or an SSH pane aren't agents: they get nothing.
  const sh = pane({ program: 'pwsh.exe', args: [] }, 'pwsh', 'shell');
  assert.equal(spawnEnv(sh, G, ACCS), undefined);
  assert.deepEqual(customEnvFor(pane({ program: 'ssh', args: [] }, 'h-1', 'ssh'), G, ACCS), {});
});

test('the account variable wins over the global one if the key matches (also with different case)', () => {
  const work = acc('c2', 'claude', { env: rows(['FOO', 'account'], ['account_only', 'yes']) });
  const env = spawnEnv(pane(claudeSpec(work), work.id), rows(['foo', 'global'], ['BAR', 'g']), [work])!;
  assert.equal(env.FOO, 'account');
  assert.equal(env.foo, undefined, 'on Windows FOO and foo are the same variable: not both go');
  assert.equal(env.BAR, 'g');
  assert.equal(env.account_only, 'yes');
  // Another account's doesn't sneak in.
  assert.deepEqual(spawnEnv(pane(claudeSpec(claude), claude.id), [], [claude, work]), spawnEnv(pane(claudeSpec(claude), claude.id), [], [claude]));
});

test('Orchestra\'s reserved ones aren\'t overridden: they get a warning and aren\'t applied', () => {
  const evil = rows(...RESERVED_ENV.map((k) => [k, 'C:\\overridden'] as [string, string]), ['claude_config_dir', 'x']);
  assert.deepEqual(envIssues(evil), evil.map(() => 'reserved'));
  assert.deepEqual(envMap(evil), {});
  const work = acc('c2', 'claude', { env: rows(['CLAUDE_CONFIG_DIR', 'C:\\other']) });
  const env = spawnEnv(pane(claudeSpec(work), work.id), evil, [work])!;
  assert.equal(env.CLAUDE_CONFIG_DIR, work.dir);
  assert.equal(env.ORCHESTRA_ACCOUNT, work.id);
  // Default account (no CLAUDE_CONFIG_DIR in the spec): the list doesn't make it up either.
  const def = acc('c0', 'claude', { isDefault: true });
  assert.equal(spawnEnv(pane(claudeSpec(def), def.id), evil, [def])!.CLAUDE_CONFIG_DIR, undefined);
  const op = acc('o2', 'opencode');
  const e2 = spawnEnv(pane(providerSpec(op), op.id), rows(['XDG_DATA_HOME', 'C:\\x']), [op])!;
  assert.match(e2.XDG_DATA_HOME, /\\data$/);
});

test('an invalid or repeated name is rejected (row saved, not applied); an empty row is ignored', () => {
  const r = rows(['1ABC', 'a'], ['WITH-DASH', 'b'], ['WITH SPACE', 'c'], ['GOOD_1', 'd'], ['good_1', 'e'], ['', ''], ['', 'no name'], ['_ok', 'f']);
  assert.deepEqual(envIssues(r), ['invalid', 'invalid', 'invalid', null, 'duplicate', null, 'invalid', null]);
  assert.deepEqual(envMap(r), { GOOD_1: 'd', _ok: 'f' });
  // What is saved is cleaned as data: no "=", no control characters, capped; whatever isn't a row is dropped.
  assert.deepEqual(cleanEnvRows([{ key: 'A=B\n', value: 'x\u0000y' }, 'garbage', { key: 1, value: 'x' }, null]), [{ key: 'AB', value: 'xy' }]);
  assert.equal(cleanEnvRows(Array.from({ length: 200 }, (_, i) => ({ key: `K${i}`, value: '' }))).length, 64);
  assert.deepEqual(cleanEnvRows('no'), []);
  // And the same when loading settings and accounts.
  assert.deepEqual(clampSettings({ agentEnv: [{ key: 'FOO', value: '1' }, 5] }).agentEnv, [{ key: 'FOO', value: '1' }]);
  assert.deepEqual(clampSettings({}).agentEnv, []);
  assert.deepEqual(normalizeAccounts([{ ...claude, env: [{ key: 'A', value: 'b' }, { key: 2 }] }])[0].env, [{ key: 'A', value: 'b' }]);
  assert.equal('env' in normalizeAccounts([{ ...claude, env: 'x' }])[0], false);
});

test('a restored or restarted pane takes the CURRENT settings: removing the variable removes it on relaunch', () => {
  const p = pane(claudeSpec(claude, { cwd: 'C:\\w' }), claude.id);
  let globalRows = setCodeMode([], true);
  assert.equal(spawnEnv(p, globalRows, ACCS)?.[CODE_MODE_ENV], '1');
  // The pane spec never carries it inside: what is saved (state, workspaces, backup) doesn't freeze it.
  assert.equal(p.spec.env?.[CODE_MODE_ENV], undefined);
  const restored = fromSaved(toSaved({ id: 'w', name: 'w', cols: [1], rows: [1], panes: [p] }, { name: 'w' })).panes[0];
  assert.equal(restored.spec.env?.[CODE_MODE_ENV], undefined);
  assert.equal(spawnEnv(restored, globalRows, ACCS)?.[CODE_MODE_ENV], '1', 'restored with the variable set → it has it');
  globalRows = setCodeMode(globalRows, false);
  assert.equal(spawnEnv(restored, globalRows, ACCS)?.[CODE_MODE_ENV], undefined, 'removed → the restored one no longer has it');
  assert.equal(spawnEnv(p, globalRows, ACCS)?.[CODE_MODE_ENV], undefined, 'removed → the restarted one no longer has it');
  assert.equal(spawnEnv(p, globalRows, ACCS)?.ORCHESTRA_ACCOUNT, claude.id);
});

test('terminals.ts launches and restarts with the environment computed at that moment, not the spec\'s', () => {
  const src = readFileSync(new URL('./terminals.ts', import.meta.url), 'utf8');
  // launch() and restart() share one spawn (`start`, panelaunch.ts runs it).
  const spawns = [...src.matchAll(/be\.ptySpawn\(\{[\s\S]*?\}, l\);/g)].map((m) => m[0]);
  assert.equal(spawns.length, 1, 'the spawn of start(), shared by launch() and restart()');
  for (const s of spawns) {
    assert.match(s, /env: envOf\(pane\)/);
    assert.doesNotMatch(s, /env: pane\.spec\.env/);
  }
  assert.match(src, /hooks\.spawnEnv \? hooks\.spawnEnv\(pane\)/);
  const store = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  // Wrapped by the Super Intelligence mode, which only adds the pane id on top.
  // agents-x (agy-x): an agent's own step may wrap it (agyEnv: the hook variables of an Antigravity pane with the plugin).
  assert.match(store, /spawnEnv: \(pane\) => (?:this\.\w+Env\(pane, )*this\.siEnv\(pane, spawnEnv\(pane, this\.settings\.agentEnv, this\.accounts\)\)/);
});

test('code mode switch: adds or removes only that variable', () => {
  assert.equal(codeModeOn([]), false);
  const on = setCodeMode(rows(['FOO', '1']), true);
  assert.deepEqual(on, rows(['FOO', '1'], [CODE_MODE_ENV, '1']));
  assert.equal(codeModeOn(on), true);
  assert.deepEqual(setCodeMode(on, true), on, 'turning it on twice doesn\'t duplicate');
  // A previous row with another value (or repeated) is reused.
  assert.deepEqual(setCodeMode(rows([CODE_MODE_ENV, '0'], ['A', 'b'], [CODE_MODE_ENV, '1']), true), rows([CODE_MODE_ENV, '1'], ['A', 'b']));
  assert.equal(codeModeOn(rows([CODE_MODE_ENV, '0'])), false);
  assert.deepEqual(setCodeMode(on, false), rows(['FOO', '1']));
  assert.deepEqual(setCodeMode(rows(['claude_code_experimental_code_mode', '1']), false), []);
});

test('settings: they go in the Agents section and by default there are none', () => {
  assert.deepEqual(DEFAULTS.agentEnv, []);
  assert.ok((SECTION_KEYS.agents as readonly string[]).includes('agentEnv'));
});

test('backup: round trip of the global list and the account one, without the secret-named ones', () => {
  const work = acc('c2', 'claude', { env: rows(['CUENTA_VAR', 'v'], ['ANTHROPIC_API_KEY', 'sk-xxx'], ['GITHUB_TOKEN', 'ghp']) });
  const state: BackupState = {
    settings: { ...DEFAULTS, agentEnv: rows([CODE_MODE_ENV, '1'], ['MY_PASSWORD', 'p'], ['MY_SECRET', 's'], ['VISIBLE', 'ok']) },
    hosts: [], accounts: [work], customThemes: [], workspaces: [], activeId: '', ignoredDirs: [],
  };
  const text = serializeBackup(buildBackup(state, { appVersion: '0.4.6', includeEnv: true }));
  for (const secret of ['sk-xxx', 'ghp', 'MY_PASSWORD', 'MY_SECRET', 'ANTHROPIC_API_KEY', 'GITHUB_TOKEN']) assert.ok(!text.includes(secret), `${secret} slipped in`);
  const r = parseBackup(text);
  assert.ok(r.ok);
  assert.deepEqual(r.sections.settings?.agentEnv, rows([CODE_MODE_ENV, '1'], ['VISIBLE', 'ok']));
  assert.deepEqual(r.sections.accounts[0].env, rows(['CUENTA_VAR', 'v']));
  // Importing on an empty machine: the settings and the account with its list remain.
  const blank: BackupState = { settings: { ...DEFAULTS }, hosts: [], accounts: [], customThemes: [], workspaces: [], activeId: '', ignoredDirs: [] };
  const { state: after } = mergeBackup(blank, r.sections, { settings: true, hosts: true, accounts: true, themes: true, workspaces: true });
  assert.equal(codeModeOn(after.settings.agentEnv), true);
  assert.deepEqual(after.accounts[0].env, rows(['CUENTA_VAR', 'v']));
  // The file is data: a hostile list is cleaned on the way in.
  const hostile = JSON.parse(text);
  hostile.settings.agentEnv = [{ key: 'X\u0001=', value: 'y' }, { nope: 1 }];
  const r2 = parseBackup(JSON.stringify(hostile));
  assert.ok(r2.ok);
  assert.deepEqual(r2.sections.settings?.agentEnv, [{ key: 'X', value: 'y' }]);
  assert.deepEqual(exportableEnv(undefined), []);
});

test('Antigravity: USERPROFILE and AGY_CLI_FORCE_FILE_TOKEN_STORAGE are reserved (an own row would break the PowerShell profile or the Default account)', () => {
  assert.ok(RESERVED_ENV.includes('USERPROFILE' as never) && RESERVED_ENV.includes('AGY_CLI_FORCE_FILE_TOKEN_STORAGE' as never));
  assert.deepEqual(envIssues([{ key: 'userprofile', value: 'C:/x' }, { key: 'AGY_CLI_FORCE_FILE_TOKEN_STORAGE', value: '1' }, { key: 'HOME', value: 'C:/h' }]), ['reserved', 'reserved', null]);
  // An Antigravity pane gets the global list, its real HOME and never USERPROFILE (even if the list tries).
  const g = acc('g1', 'antigravity');
  const env = spawnEnv(pane(providerSpec(g), g.id), rows(['FOO', 'global'], ['USERPROFILE', 'C:/overridden'], ['HOME', 'C:/other']), [g])!;
  assert.equal(env.FOO, 'global');
  assert.equal(env.USERPROFILE, undefined);
  assert.equal(env.HOME, 'C:\\Users\\me', 'the spec\'s HOME wins over the list');
  assert.equal(env.ORCHESTRA_ACCOUNT, 'g1');
});
