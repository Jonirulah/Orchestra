// Accounts per provider (Claude / Codex / opencode): migration of the saved state, per-pane environment,
// exclusion of the non-Claude ones from the policy, MCP and agent launch.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  accountDir, accountTitle, claudeSpec, codexSpec, normalizeAccounts, providerEnv, providerLabel, providerOf, providerSpec,
} from './model.ts';
import type { Account, Pane } from './model.ts';
import { pickAccount } from './policy.ts';
import type { Candidate } from './policy.ts';
import { buildMcpSnapshot, paneKind } from './mcpsync.ts';
import { AGENT_KINDS } from './agentkinds.ts';

const acc = (over: Partial<Account> & { id: string }): Account => ({
  name: over.id.toUpperCase(), dir: `C:\\Users\\me\\.${over.id}`, isDefault: false, color: '#fff', provider: 'claude', ...over,
});
const NOW = 1_000_000;

// ---------- migration ----------

test('an old saved state (accounts without provider) loads unchanged as Claude accounts', () => {
  // Exact shape that previous versions saved in state.json.
  const saved = JSON.parse(JSON.stringify({
    accounts: [
      { id: 'acc-a1', name: 'Main', dir: 'C:\\Users\\me\\.claude', isDefault: true, color: '#f5b942' },
      { id: 'acc-b2', name: 'work', dir: 'C:\\Users\\me\\.claude-work', isDefault: false, color: '#6cb2ff' },
    ],
  }));
  const loaded = normalizeAccounts(saved.accounts);
  assert.equal(loaded.length, 2);
  for (const [i, a] of loaded.entries()) {
    assert.equal(a.provider, 'claude');
    // Nothing else changes: same fields and values as saved.
    const { provider, ...rest } = a;
    assert.deepEqual(rest, saved.accounts[i]);
  }
  // And they launch the same as before.
  assert.deepEqual(claudeSpec(loaded[0]).env, { ORCHESTRA_ACCOUNT: 'acc-a1' });
  assert.deepEqual(claudeSpec(loaded[1]).env, { CLAUDE_CONFIG_DIR: 'C:\\Users\\me\\.claude-work', ORCHESTRA_ACCOUNT: 'acc-b2' });
});

test('normalizeAccounts keeps stored providers, defaults junk to claude and drops non-accounts', () => {
  const out = normalizeAccounts([
    { id: 'a', name: 'A', dir: 'x', isDefault: false, color: '#fff', provider: 'codex' },
    { id: 'b', name: 'B', dir: 'y', isDefault: false, color: '#fff', provider: 'opencode', extra: 1 },
    { id: 'c', name: 'C', dir: 'z', isDefault: false, color: '#fff', provider: 'nope' },
    { id: 'd', name: 'D', dir: 'w', isDefault: false, color: '#fff' },
    null, 42, 'x', { id: 7, dir: 'q' }, { name: 'no id', dir: 'q' }, { id: 'e' },
  ]);
  assert.deepEqual(out.map((a) => [a.id, a.provider]), [['a', 'codex'], ['b', 'opencode'], ['c', 'claude'], ['d', 'claude']]);
  assert.equal((out[1] as unknown as { extra: number }).extra, 1, 'unknown fields survive');
  assert.deepEqual(normalizeAccounts(undefined), []);
  assert.deepEqual(normalizeAccounts({}), []);
  // Idempotent: what is normalized normalizes the same again (save and reload).
  assert.deepEqual(normalizeAccounts(JSON.parse(JSON.stringify(out))), out);
});

test('providerOf / providerLabel / accountTitle', () => {
  assert.equal(providerOf(undefined), 'claude');
  assert.equal(providerOf({}), 'claude');
  assert.equal(providerOf({ provider: 'codex' }), 'codex');
  assert.equal(providerOf({ provider: 'whatever' }), 'claude');
  assert.deepEqual(['claude', 'codex', 'opencode'].map((p) => providerLabel(p as never)), ['Claude', 'Codex', 'opencode']);
  assert.equal(accountTitle(acc({ id: 'w', name: 'Work', provider: 'codex' })), 'Codex · Work');
  assert.equal(accountTitle(acc({ id: 'w', name: 'Work', provider: 'opencode' })), 'opencode · Work');
  assert.equal(accountTitle(acc({ id: 'w', name: 'Work' })), 'Claude · Work');
});

// ---------- folder and environment per provider ----------

test('accountDir: one folder per provider and name', () => {
  assert.equal(accountDir('claude', 'C:\\Users\\me', 'Work Pro'), 'C:\\Users\\me\\.claude-work-pro');
  assert.equal(accountDir('codex', 'C:\\Users\\me\\', 'Work Pro'), 'C:\\Users\\me\\.codex-work-pro');
  assert.equal(accountDir('opencode', 'C:\\Users\\me', 'Ñandú'), 'C:\\Users\\me\\.opencode-nandu');
});

test('providerEnv: the right variable per provider, never process-wide, default = none', () => {
  const codex = acc({ id: 'c1', provider: 'codex', dir: 'C:\\Users\\me\\.codex-work' });
  assert.deepEqual(providerEnv(codex), { ORCHESTRA_ACCOUNT: 'c1', CODEX_HOME: 'C:\\Users\\me\\.codex-work' });
  const oc = acc({ id: 'o1', provider: 'opencode', dir: 'C:\\Users\\me\\.opencode-work' });
  assert.deepEqual(providerEnv(oc), {
    ORCHESTRA_ACCOUNT: 'o1', XDG_DATA_HOME: 'C:\\Users\\me\\.opencode-work\\data', XDG_STATE_HOME: 'C:\\Users\\me\\.opencode-work\\state',
  });
  assert.deepEqual(providerEnv(acc({ id: 'k1', dir: 'C:\\Users\\me\\.claude-x' })), { ORCHESTRA_ACCOUNT: 'k1', CLAUDE_CONFIG_DIR: 'C:\\Users\\me\\.claude-x' });
  // The usual accounts carry no folder variable.
  assert.deepEqual(providerEnv({ ...codex, isDefault: true }), { ORCHESTRA_ACCOUNT: 'c1' });
  assert.deepEqual(providerEnv({ ...oc, isDefault: true }), { ORCHESTRA_ACCOUNT: 'o1' });
  // No leaks between providers.
  assert.ok(!('CLAUDE_CONFIG_DIR' in providerEnv(codex)) && !('XDG_DATA_HOME' in providerEnv(codex)));
  assert.ok(!('CODEX_HOME' in providerEnv(oc)) && !('CODEX_HOME' in providerEnv(acc({ id: 'k' }))));
});

test('providerSpec: codex / opencode panes, sign-in panes and the opencode --standalone rule', () => {
  const codex = acc({ id: 'c1', provider: 'codex', dir: 'C:\\h\\.codex-a' });
  const run = providerSpec(codex, { cwd: 'C:\\w' });
  assert.equal(run.program, 'powershell.exe');
  assert.deepEqual(run.args, ['-NoLogo', '-NoExit', '-Command', '& codex']);
  assert.equal(run.cwd, 'C:\\w');
  assert.equal(run.env?.CODEX_HOME, 'C:\\h\\.codex-a');
  assert.deepEqual(providerSpec(codex, { login: true }).args, ['-NoLogo', '-NoExit', '-Command', '& codex login']);
  assert.equal(providerSpec(codex, { login: true }).env?.CODEX_HOME, 'C:\\h\\.codex-a', 'sign-in uses the same account folder');

  const oc = acc({ id: 'o1', provider: 'opencode', dir: 'C:\\h\\.opencode-a' });
  // opencode v2 shares a background service: without --standalone there's no isolation (verified with the real binary).
  assert.equal(providerSpec(oc).args[3], '& opencode --standalone');
  assert.equal(providerSpec(oc, { login: true }).args[3], '& opencode auth login --standalone');
  assert.equal(providerSpec(oc).env?.XDG_DATA_HOME, 'C:\\h\\.opencode-a\\data');
  const ocDef = acc({ id: 'o2', provider: 'opencode', dir: 'C:\\h\\.local\\share\\opencode', isDefault: true });
  assert.equal(providerSpec(ocDef).args[3], '& opencode', 'the default opencode account is the shared one');
  assert.equal(providerSpec(ocDef, { login: true }).args[3], '& opencode auth login');
  assert.deepEqual(providerSpec(ocDef).env, { ORCHESTRA_ACCOUNT: 'o2' });
  const codexDef = acc({ id: 'c2', provider: 'codex', dir: 'C:\\h\\.codex', isDefault: true });
  assert.deepEqual(providerSpec(codexDef).env, { ORCHESTRA_ACCOUNT: 'c2' });

  // No account path goes into the command (only into the environment): nothing to escape.
  for (const s of [run, providerSpec(oc), providerSpec(oc, { login: true })]) assert.ok(!s.args.join(' ').includes('\\h\\'), s.args.join(' '));
  // The usual loose launcher stays the same.
  assert.deepEqual(codexSpec({ cwd: 'C:\\w' }), { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', '& codex'], cwd: 'C:\\w' });
  // Two accounts = two different environments (they can run at the same time).
  const c2 = acc({ id: 'c3', provider: 'codex', dir: 'C:\\h\\.codex-b' });
  assert.notEqual(providerSpec(codex).env?.CODEX_HOME, providerSpec(c2).env?.CODEX_HOME);
});

// ---------- policy: Claude only ----------

const cand = (a: Account, loggedIn = true): Candidate => ({ acc: a, loggedIn, quota: undefined });

test('pickAccount never picks Codex or opencode accounts, under any policy', () => {
  const codex = acc({ id: 'c1', provider: 'codex' });
  const oc = acc({ id: 'o1', provider: 'opencode' });
  const claude = acc({ id: 'k1' });
  for (const policy of ['round-robin', 'reset-soonest', 'most-free'] as const) {
    assert.equal(pickAccount(policy, [cand(codex), cand(oc)], undefined, NOW), null, `${policy}: only non-Claude -> null`);
    for (const last of [undefined, 'c1', 'o1', 'k1']) {
      const pick = pickAccount(policy, [cand(codex), cand(claude), cand(oc)], last, NOW);
      assert.equal(pick?.acc.id, 'k1', `${policy} last=${last}`);
    }
  }
  // An account saved without `provider` (old unnormalized state) is still a candidate.
  const legacy = { id: 'old', name: 'old', dir: 'x', isDefault: false, color: '#fff' } as unknown as Account;
  assert.equal(pickAccount('round-robin', [cand(codex), cand(legacy)], undefined, NOW)?.acc.id, 'old');
});

// ---------- MCP ----------

test('MCP pane kinds: Codex accounts are codex, opencode panes are shell, Claude stays claude', () => {
  const providers = { c1: 'codex', o1: 'opencode', k1: 'claude' } as const;
  const p = (ref?: string): Pick<Pane, 'kind' | 'ref'> => ({ kind: 'agent', ref });
  assert.equal(paneKind(p('c1'), providers), 'codex');
  assert.equal(paneKind(p('o1'), providers), 'shell');
  assert.equal(paneKind(p('k1'), providers), 'claude');
  assert.equal(paneKind(p('codex'), providers), 'codex', 'the loose launcher keeps working');
  assert.equal(paneKind(p('gone'), providers), 'claude');
  assert.equal(paneKind(p('c1')), 'claude', 'without the map: as before');
  const pane = (id: string, ref: string): Pane => ({
    id, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'agent', icon: 'bot', title: id, ref, spec: { program: 'p', args: [] },
  });
  const snap = buildMcpSnapshot({
    hosts: [], live: {}, providers,
    workspaces: [{ id: 'w', name: 'Main', cols: [1], rows: [1], panes: [pane('x1', 'c1'), pane('x2', 'o1'), pane('x3', 'k1')] }],
  });
  assert.deepEqual(snap.panes.map((q) => q.kind), ['codex', 'shell', 'claude']);
});

// ---------- the store doesn't mix providers ----------

test('the store only feeds Claude accounts to quota, usage query, policy and the switcher; the agent scan gets the accounts whose agent says its conversation', () => {
  const src = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
  const code = src.split('\n').filter((l) => !l.trim().startsWith('//') && !l.trim().startsWith('*') && !l.trim().startsWith('/**'));
  const mustUseClaude = ['be.quotaRead(', 'queryTargets(', 'const cands = this.'];
  for (const needle of mustUseClaude) {
    const line = code.find((l) => l.includes(needle));
    assert.ok(line, `store has no line with ${needle}`);
    assert.ok(line.includes('claudeAccounts') || line.includes('queryTargets(this.claudeAccounts'), `${needle} must use claudeAccounts: ${line.trim()}`);
  }
  assert.ok(code.some((l) => l.includes('for (const acc of this.claudeAccounts)')), 'quota alerts');
  // The scan looks in the folders of the kinds whose descriptor says how their conversation is learned (`launch.sessions`):
  // Claude (sessions/<pid>.json) and Antigravity (its log). A Codex or opencode folder is never handed to it.
  const scan = code.find((l) => l.includes('be.agentScan('));
  assert.ok(scan?.includes("this.accounts.filter((a) => kindOf(providerOf(a)).launch.sessions !== 'none').map((a) => a.dir)"), `agent scan: ${scan?.trim()}`);
  assert.deepEqual(AGENT_KINDS.filter((k) => k.launch.sessions !== 'none').map((k) => k.id), ['claude', 'antigravity']);
  const sw = code.findIndex((l) => l.includes('async switchAccount('));
  assert.ok(code.slice(sw, sw + 6).some((l) => l.includes("providerOf(acc) !== 'claude'")), 'switchAccount refuses non-Claude targets');
  const rm = code.findIndex((l) => l.includes('removeAccount(id: string)'));
  const rmBody = code.slice(rm, rm + 24); // the body now starts with the awaited token delete (ACC-05)
  // The scanned kinds come from the descriptors (agentkinds.json): Claude's profiles and the kinds whose signed-in folders
  // are recognised on disk. Today exactly Claude and Antigravity, as when the line named them.
  assert.ok(rmBody.some((l) => l.includes("const scanned = kind.account.manager === 'claude' || !!kind.account.ownDirMarker;")), 'only scanned providers (Claude, Antigravity) are ignored on removal');
  assert.deepEqual(AGENT_KINDS.filter((k) => k.account.manager === 'claude' || !!k.account.ownDirMarker).map((k) => k.id), ['claude', 'antigravity']);
  assert.ok(rmBody.some((l) => l.includes('if (scanned && !this.ignoredDirs')), 'removing a Codex account never lands in the ignore list');
  // Loading normalizes.
  assert.ok(code.some((l) => l.includes('normalizeAccounts(st.accounts)')), 'accounts are normalized on load');
});

test('the settings screen shows no usage bars or usage query for non-Claude accounts', () => {
  const src = readFileSync(new URL('../components/SettingsAccounts.svelte', import.meta.url), 'utf8');
  // The screens ask the account's kind (agentkinds.json) for its usage source and for who manages it...
  assert.match(src, /\{@const kind = kindOf\(prov\)\}/);
  assert.match(src, /\{#if kind\.usage === 'claude'\}<div[^>]*><UsageBars/);
  assert.match(src, /\{#if kind\.usage === 'claude' && app\.settings\.usageQuery\}/);
  const side = readFileSync(new URL('../components/Sidebar.svelte', import.meta.url), 'utf8');
  assert.ok(side.includes('{@const kind = kindOf(providerOf(a))}'));
  const i = side.indexOf("{#if kind.account.manager === 'claude'}");
  assert.ok(i > 0 && side.indexOf('<UsageBars', i) > i && side.indexOf('{:else', i) > side.indexOf('<UsageBars', i), 'UsageBars only in the Claude branch');
  // ...and in the descriptors Claude is the only kind with that usage source and that manager.
  assert.deepEqual(AGENT_KINDS.filter((k) => k.usage === 'claude').map((k) => k.id), ['claude']);
  assert.deepEqual(AGENT_KINDS.filter((k) => k.account.manager === 'claude').map((k) => k.id), ['claude']);
});

// ---------- Antigravity ----------

import { agyCommand, agyEnv, AGY_FILE_TOKEN_ENV } from './model.ts';

test('Antigravity: label, folder and environment (USERPROFILE only around agy, HOME explicit, Default = nothing)', () => {
  assert.equal(providerLabel('antigravity'), 'Antigravity');
  assert.equal(providerOf({ provider: 'antigravity' }), 'antigravity');
  assert.equal(accountDir('antigravity', 'C:\\Users\\u', 'Lab 2'), 'C:\\Users\\u\\.antigravity-lab-2');
  const acc = { id: 'g1', name: 'Lab', dir: 'C:\\Users\\u\\.antigravity-lab', isDefault: false, provider: 'antigravity' as const, color: '#fff' };
  // The pane: HOME = real folder (the account's parent) and the account; NEVER USERPROFILE (it would break PowerShell's $PROFILE).
  assert.deepEqual(providerEnv(acc), { ORCHESTRA_ACCOUNT: 'g1', HOME: 'C:\\Users\\u' });
  assert.deepEqual(agyEnv(acc), { USERPROFILE: 'C:\\Users\\u\\.antigravity-lab', [AGY_FILE_TOKEN_ENV]: '1' });
  const def = { ...acc, id: 'g0', dir: 'C:\\Users\\u\\.gemini', isDefault: true };
  assert.deepEqual(providerEnv(def), { ORCHESTRA_ACCOUNT: 'g0' });
  assert.deepEqual(agyEnv(def), {});
  assert.deepEqual(agyEnv({ ...acc, provider: 'codex' }), {}, 'Antigravity only');
});

test('Antigravity: the pane runs agy with the account variables scoped to agy and restores them', () => {
  const acc = { id: 'g1', name: "O'Lab", dir: "C:\\Users\\u\\.antigravity-o'lab", isDefault: false, provider: 'antigravity' as const, color: '#fff' };
  const spec = providerSpec(acc, { cwd: 'C:\\w', agyExe: 'C:\\Program Files\\agy\\agy.exe' });
  assert.equal(spec.program, 'powershell.exe');
  assert.deepEqual(spec.args.slice(0, 3), ['-NoLogo', '-NoExit', '-Command']);
  const cmd = spec.args[3];
  assert.ok(cmd.includes("$env:USERPROFILE = 'C:\\Users\\u\\.antigravity-o''lab'"), cmd);
  assert.ok(cmd.includes(`$env:${AGY_FILE_TOKEN_ENV} = '1'`));
  assert.ok(cmd.includes("try { & 'C:\\Program Files\\agy\\agy.exe' } finally { $env:USERPROFILE = $__orchUp;"), cmd);
  assert.ok(cmd.includes(`Remove-Item Env:${AGY_FILE_TOKEN_ENV}`));
  assert.equal(spec.env?.USERPROFILE, undefined);
  assert.equal(spec.env?.HOME, 'C:\\Users\\u');
  // Default: plain agy, no variables.
  const def = providerSpec({ ...acc, isDefault: true, dir: 'C:\\Users\\u\\.gemini' }, { agyExe: 'C:\\a\\agy.exe' });
  assert.equal(def.args[3], "& 'C:\\a\\agy.exe'");
  assert.deepEqual(def.env, { ORCHESTRA_ACCOUNT: 'g1' });
  // No detected path: agy from PATH or the per-user install.
  assert.match(agyCommand({ ...acc, isDefault: true }), /Get-Command agy .*LOCALAPPDATA\\agy\\bin\\agy\.exe/);
  // Login = the same agy, with a mark (see restorableSpec).
  assert.ok(providerSpec(acc, { login: true }).args[3].startsWith('$__orchAgyLogin = 1; '));
});
