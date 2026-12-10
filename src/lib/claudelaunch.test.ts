import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  BYPASS_FLAG, SUBAGENTS_CONCURRENT_ENV, SUBAGENTS_SESSION_ENV, cleanSubagents, isClaudeLaunch, launchArgs, setSubagents, subagentsValue, withBypass,
} from './claudelaunch.ts';
import { spawnEnv } from './agentenv.ts';
import type { EnvRow } from './agentenv.ts';
import { claudeSpec, codexSpec, mcpLoginSpec, stripResume, withResume } from './model.ts';
import type { Account, Pane, PaneSpec } from './model.ts';
import { freshAgentSpec } from './savedws.ts';
import { DEFAULTS, NEVER_IMPORTED_KEYS, SECTION_KEYS, clampSettings, parseImport } from './settings.ts';
import { buildBackup, mergeBackup, parseBackup, serializeBackup } from './backup.ts';
import type { BackupState } from './backup.ts';

const ID = '0123abcd-0123-4567-89ab-0123456789ab';
const acc = (extra: Partial<Account> = {}): Account =>
  ({ id: 'a1', name: 'a1', dir: 'C:\\Users\\me\\.claude-a1', isDefault: false, color: '#f5b942', provider: 'claude', ...extra });
const pane = (spec: PaneSpec, kind: Pane['kind'] = 'agent'): Pane =>
  ({ id: 't-1', col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind, icon: 'bot', title: 'x', ref: 'a1', spec });
const last = (args: readonly string[]) => args[args.length - 1];
const OPTS = { settingsPath: 'C:\\o\\orchestra-settings.json', mcpConfig: 'C:\\o\\mcp.json' };

test('bypass: goes after "& claude" (and its --resume/--continue), before --settings and --mcp-config', () => {
  const fresh = claudeSpec(acc(), OPTS);
  assert.equal(last(withBypass(fresh.args)), `& claude ${BYPASS_FLAG} --settings 'C:\\o\\orchestra-settings.json' --mcp-config 'C:\\o\\mcp.json'`);
  const resumed = claudeSpec(acc(), { ...OPTS, resumeId: ID });
  assert.match(last(withBypass(resumed.args)), new RegExp(`^& claude --resume ${ID} ${BYPASS_FLAG} --settings `));
  const cont = claudeSpec(acc(), { resume: true });
  assert.equal(last(withBypass(cont.args)), `& claude --continue ${BYPASS_FLAG}`);
  assert.equal(last(withBypass(claudeSpec(acc()).args)), `& claude ${BYPASS_FLAG}`);
  // idempotent, and the input list doesn't change
  const once = withBypass(fresh.args);
  assert.deepEqual(withBypass(once), once);
  assert.equal(last(fresh.args).includes(BYPASS_FLAG), false);
});

test('bypass off: the command is identical to today\'s; on only in Claude panes', () => {
  for (const spec of [claudeSpec(acc(), OPTS), claudeSpec(acc(), { ...OPTS, resumeId: ID }), codexSpec(), mcpLoginSpec('claude', acc(), 'srv')]) {
    assert.deepEqual(launchArgs(pane(spec), spec.args, { bypass: false }), spec.args);
  }
  const claude = claudeSpec(acc(), OPTS);
  assert.ok(last(launchArgs(pane(claude), claude.args, { bypass: true })).includes(BYPASS_FLAG));
  // Codex, the MCP sign-in and shells never carry it
  const codex = codexSpec();
  assert.deepEqual(launchArgs(pane(codex), codex.args, { bypass: true }), codex.args);
  const login = mcpLoginSpec('claude', acc(), 'srv');
  assert.deepEqual(launchArgs(pane(login), login.args, { bypass: true }), login.args);
  const shell: PaneSpec = { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', '& claude'] };
  assert.deepEqual(launchArgs(pane(shell, 'shell'), shell.args, { bypass: true }), shell.args);
  assert.equal(isClaudeLaunch(pane(claude)), true);
  assert.equal(isClaudeLaunch(pane(codex)), false);
  assert.equal(isClaudeLaunch(pane(login)), false);
  assert.equal(isClaudeLaunch(pane({ program: 'powershell.exe', args: ['-Command', '& claudex'] })), false);
});

test('bypass isn\'t baked in: withResume, stripResume and freshAgentSpec keep the saved command', () => {
  const spec = claudeSpec(acc(), OPTS);
  const r = withResume(spec, ID);
  assert.match(last(r.args), new RegExp(`^& claude --resume ${ID} --settings `));
  assert.equal(last(r.args).includes(BYPASS_FLAG), false);
  assert.deepEqual(stripResume(r), spec);
  assert.deepEqual(freshAgentSpec(r), spec);
  // Launched with bypass and resumed afterwards: the bypass stays after --resume and never ends up in the spec
  const launched = launchArgs(pane(r), r.args, { bypass: true });
  assert.match(last(launched), new RegExp(`^& claude --resume ${ID} ${BYPASS_FLAG} --settings `));
  assert.equal(last(r.args).includes(BYPASS_FLAG), false);
});

test('subagents: integer ≥ 1 in the global list, empty = remove, invalid = no change', () => {
  assert.equal(cleanSubagents(' 8 '), '8');
  assert.equal(cleanSubagents('007'), '7');
  assert.equal(cleanSubagents(''), '');
  for (const bad of ['0', '-1', '1.5', '1e3', 'abc', '10000', ' 2 3']) assert.equal(cleanSubagents(bad), null, bad);
  let rows: EnvRow[] = [{ key: 'FOO', value: '1' }];
  rows = setSubagents(rows, SUBAGENTS_CONCURRENT_ENV, '8');
  assert.deepEqual(rows, [{ key: 'FOO', value: '1' }, { key: SUBAGENTS_CONCURRENT_ENV, value: '8' }]);
  assert.equal(subagentsValue(rows, SUBAGENTS_CONCURRENT_ENV), '8');
  // reuses the row (also written in lowercase) and removes duplicates
  const dup = setSubagents([{ key: 'claude_code_max_concurrent_subagents', value: '3' }, { key: 'X', value: 'y' }, { key: SUBAGENTS_CONCURRENT_ENV, value: '4' }], SUBAGENTS_CONCURRENT_ENV, '5');
  assert.deepEqual(dup, [{ key: SUBAGENTS_CONCURRENT_ENV, value: '5' }, { key: 'X', value: 'y' }]);
  assert.deepEqual(setSubagents(rows, SUBAGENTS_CONCURRENT_ENV, 'nope'), rows);
  assert.deepEqual(setSubagents(rows, SUBAGENTS_CONCURRENT_ENV, ''), [{ key: 'FOO', value: '1' }]);
  rows = setSubagents(rows, SUBAGENTS_SESSION_ENV, '40');
  assert.equal(subagentsValue(rows, SUBAGENTS_SESSION_ENV), '40');
});

test('subagents: the Claude process gets the variable (spawnEnv), without overriding the account', () => {
  const global = setSubagents([], SUBAGENTS_CONCURRENT_ENV, '6');
  const env = spawnEnv(pane(claudeSpec(acc())), global, [acc()]);
  assert.equal(env?.[SUBAGENTS_CONCURRENT_ENV], '6');
  assert.equal(env?.CLAUDE_CONFIG_DIR, 'C:\\Users\\me\\.claude-a1');
  const own = spawnEnv(pane(claudeSpec(acc())), global, [acc({ env: [{ key: SUBAGENTS_CONCURRENT_ENV, value: '2' }] })]);
  assert.equal(own?.[SUBAGENTS_CONCURRENT_ENV], '2', 'the account wins over the global, like the other variables');
});

test('settings: off by default, validated and included in the Agents "Reset"', () => {
  assert.equal(DEFAULTS.claudeTrustFolder, false);
  assert.equal(DEFAULTS.claudeBypass, false);
  const c = clampSettings({ ...DEFAULTS, claudeTrustFolder: 'yes', claudeBypass: 1 });
  assert.equal(c.claudeTrustFolder, false);
  assert.equal(c.claudeBypass, false);
  assert.equal(clampSettings({ ...DEFAULTS, claudeTrustFolder: true, claudeBypass: true }).claudeBypass, true);
  assert.ok((SECTION_KEYS.agents as readonly string[]).includes('claudeTrustFolder'));
  assert.ok((SECTION_KEYS.agents as readonly string[]).includes('claudeBypass'));
});

test('import: neither pasted JSON nor a backup turn on trust or the bypass', () => {
  assert.deepEqual([...NEVER_IMPORTED_KEYS].sort(), ['autoRotateRemote', 'claudeBypass', 'claudeTrustFolder', 'hostClickClaude', 'remoteAgentEnv', 'remoteClaude', 'usageQuery']);
  const cur = clampSettings({ ...DEFAULTS });
  const r = parseImport(JSON.stringify({ claudeTrustFolder: true, claudeBypass: true, fontSize: 15 }), cur);
  assert.ok(r.ok);
  if (r.ok) {
    assert.equal(r.settings.claudeTrustFolder, false);
    assert.equal(r.settings.claudeBypass, false);
    assert.deepEqual(r.ignored.sort(), ['claudeBypass', 'claudeTrustFolder']);
  }
  // and the other way round: on here, a backup that brings them off doesn't turn them off
  const on = clampSettings({ ...DEFAULTS, claudeTrustFolder: true, claudeBypass: true });
  const r2 = parseImport(JSON.stringify({ claudeTrustFolder: false, claudeBypass: false, fontSize: 15 }), on);
  assert.ok(r2.ok && r2.settings.claudeTrustFolder && r2.settings.claudeBypass);
});

test('backup: neither exports nor imports trust or the bypass', () => {
  const state = (s: Partial<typeof DEFAULTS>): BackupState =>
    ({ settings: clampSettings({ ...DEFAULTS, ...s }), hosts: [], accounts: [], customThemes: [], workspaces: [], activeId: '', ignoredDirs: [] });
  const ALL = { settings: true, hosts: true, accounts: true, themes: true, workspaces: true };
  const file = buildBackup(state({ claudeTrustFolder: true, claudeBypass: true }), { appVersion: 't' });
  assert.equal('claudeTrustFolder' in (file.settings ?? {}), false);
  assert.equal('claudeBypass' in (file.settings ?? {}), false);
  // a hand-edited file that does carry them
  const raw = JSON.parse(serializeBackup(file));
  raw.settings.claudeTrustFolder = true;
  raw.settings.claudeBypass = true;
  const parsed = parseBackup(JSON.stringify(raw));
  assert.ok(parsed.ok);
  if (!parsed.ok) return;
  assert.equal(parsed.sections.settings?.claudeTrustFolder, false);
  assert.equal(parsed.sections.settings?.claudeBypass, false);
  const merged = mergeBackup(state({}), parsed.sections, ALL);
  assert.equal(merged.state.settings.claudeTrustFolder, false);
  assert.equal(merged.state.settings.claudeBypass, false);
  const kept = mergeBackup(state({ claudeTrustFolder: true, claudeBypass: true }), parsed.sections, ALL);
  assert.equal(kept.state.settings.claudeTrustFolder, true);
  assert.equal(kept.state.settings.claudeBypass, true);
});
