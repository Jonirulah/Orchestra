// A kind that exists ONLY as a descriptor entry (the experimental ones: GitHub Copilot CLI, Qwen Code) must work through
// every per-agent list of the UI without a line of its own. Each test asks one of those lists about them.
// Run with: node --test src/lib/agentkinds.newkinds.test.ts
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { AGENT_KINDS, kindOf } from './agentkinds.ts';
import { PROVIDERS, accountDir, accountTitle, normalizeAccounts, providerEnv, providerLabel, providerOf, providerSpec, resumeCandidate, restorableSpec, stripResume, withResume } from './model.ts';
import type { Account, Pane } from './model.ts';
import { ADDABLE, addable, checkable } from './providers.ts';
import { ACCOUNTS_FILTERS, buildAccountView, effectiveFilter, providerChipLabel, providerCounts, providerGroupLabel } from './accountview.ts';
import { accountMenu, accountsViewMenu } from './ctxitems.ts';
import { sidebarEntries } from './mcpcols.ts';
import { paneKind } from './mcpsync.ts';
import { decideCompact } from './autocompact.ts';
import { pickAccount } from './policy.ts';
import { CONSUMPTION_PROVIDERS, CONSUMPTION_READY } from './consumption.ts';
import { isClaudePane } from './mdcolor.ts';
import { pasteTarget } from './imagepaste.ts';
import { capName, kindOwnText } from './kindtext.ts';
import { tk } from './i18n.ts';

const HOME = 'C:\\Users\\u';
const acc = (id: string, provider: string, over: Partial<Account> = {}): Account =>
  ({ id, name: id, dir: `${HOME}\\.${provider}-${id}`, isDefault: false, color: '#fff', provider, ...over });
const CLAUDE = acc('c1', 'claude');
const CODEX = acc('x1', 'codex');
const COPILOT = acc('gh', 'copilot', { dir: `${HOME}\\.copilot`, isDefault: true });
const QWEN = acc('qw', 'qwen');
const ALL = [CLAUDE, CODEX, COPILOT, QWEN];
const NEW = ['copilot', 'qwen'];
const noDetect = {};
const found = (id: string) => ({ [id]: { installed: true, exe: `C:\\bin\\${id}.cmd`, dir: null, dirs: [] } });

test('the experimental kinds are the two that only have documentation behind them', () => {
  assert.deepEqual(AGENT_KINDS.filter((k) => k.status === 'experimental').map((k) => k.id), NEW);
  for (const id of NEW) assert.equal(kindOf(id).verified, 'docs-only');
});

test('accounts: a saved account of a new kind keeps its kind, its name and its title', () => {
  assert.deepEqual(normalizeAccounts([COPILOT, QWEN, { id: 'z', dir: 'C:/z', provider: 'gemini' }]).map(providerOf), ['copilot', 'qwen', 'claude']);
  assert.equal(providerLabel('copilot'), 'GitHub Copilot CLI');
  assert.equal(accountTitle(QWEN), 'Qwen Code · qw');
  assert.equal(accountDir('qwen', HOME, 'My Work'), `${HOME}\\.qwen-my-work`);
  for (const id of NEW) assert.ok(PROVIDERS.includes(id));
});

test('adding: an experimental kind is offered only when its program was found (or it already has an account)', () => {
  assert.deepEqual(ADDABLE, ['claude', 'codex', 'opencode', 'antigravity']);
  assert.deepEqual(addable(noDetect), ADDABLE);
  assert.deepEqual(addable(null), ADDABLE);
  assert.deepEqual(addable(undefined), ADDABLE);
  assert.deepEqual(addable(found('qwen')), [...ADDABLE, 'qwen']);
  assert.deepEqual(addable({ qwen: { installed: false, exe: null, dir: `${HOME}\\.qwen`, dirs: [] } }), ADDABLE, 'a folder is not a program');
  assert.deepEqual(addable(noDetect, [COPILOT]), [...ADDABLE, 'copilot']);
  assert.deepEqual(addable({ ...found('copilot'), ...found('qwen') }), [...ADDABLE, 'copilot', 'qwen']);
});

test('launch: command, sign-in and environment come from the descriptor', () => {
  const run = (a: Account, login = false) => providerSpec(a, { login });
  const cmd = (a: Account, login = false) => run(a, login).args!.at(-1);
  // Qwen: own folder through QWEN_HOME; it signs in from inside, so "Sign in" opens the agent itself.
  assert.equal(cmd(QWEN), '& qwen');
  assert.equal(cmd(QWEN, true), '& qwen');
  assert.deepEqual(run(QWEN).env, { ORCHESTRA_ACCOUNT: 'qw', QWEN_HOME: QWEN.dir });
  assert.deepEqual(providerEnv(QWEN), { ORCHESTRA_ACCOUNT: 'qw', QWEN_HOME: QWEN.dir });
  // Copilot: its usual folder (no variable) and its documented sign-in subcommand.
  assert.equal(cmd(COPILOT), '& copilot');
  assert.equal(cmd(COPILOT, true), '& copilot login');
  assert.deepEqual(run(COPILOT).env, { ORCHESTRA_ACCOUNT: 'gh' });
  assert.equal(run(QWEN).program, 'powershell.exe');
  // A sign-in pane does not repeat the sign-in after a restart: it comes back as a plain PowerShell with that environment.
  assert.deepEqual(restorableSpec(run(COPILOT, true)).args, ['-NoLogo']);
  assert.deepEqual(restorableSpec(run(COPILOT, true)).env, { ORCHESTRA_ACCOUNT: 'gh' });
  // Qwen has no sign-in command: its "Sign in" pane IS the agent, and is restored as such.
  assert.deepEqual(restorableSpec(run(QWEN, true)), run(QWEN));
});

test('sessions: Orchestra learns no conversation of a kind whose descriptor says "none", so nothing is resumed', () => {
  const pane = { id: 'p', kind: 'agent', ref: 'qw', title: '', spec: providerSpec(QWEN, {}), lastSession: { id: '11111111-2222-3333-4444-555555555555', cwd: 'C:\\w', at: 1 } } as unknown as Pane;
  assert.equal(resumeCandidate(pane, QWEN, true), null);
  // The resume arguments of the descriptor are data for later; `withResume` only inserts them for a kind it is asked about.
  const id = '11111111-2222-3333-4444-555555555555';
  const spec = providerSpec(QWEN, {});
  assert.equal(withResume(spec, id, 'qwen').args!.at(-1), `& qwen --resume ${id}`);
  assert.deepEqual(stripResume(withResume(spec, id, 'qwen'), 'qwen'), spec);
  assert.equal(withResume(providerSpec(COPILOT, {}), id, 'copilot').args!.at(-1), `& copilot --resume=${id}`);
  // Asked as Claude (the default), a Qwen command is left alone.
  assert.deepEqual(withResume(spec, id), spec);
});

test('session check: only the kinds with a status command are asked, and only they get "Check" in the menu', () => {
  assert.deepEqual(checkable(ALL).map((a) => a.id), ['x1']);
  const menu = (a: Account) => accountMenu({ account: a, signedIn: false, checking: false, renameHint: '', openTerminal() {}, signIn() {}, check() {}, rename() {}, setColor() {}, openFolder() {}, copyPath() {}, remove() {} } as never)
    .map((i) => i.id);
  assert.ok(menu(CODEX).includes('check'));
  assert.ok(!menu(CLAUDE).includes('check'));
  for (const a of [COPILOT, QWEN]) {
    assert.ok(!menu(a).includes('check'), a.id);
    assert.ok(menu(a).includes('signin'), a.id);
  }
});

test('account list: every kind has its filter, counter and group; a kind without strings shows its product name', () => {
  assert.deepEqual(ACCOUNTS_FILTERS, ['all', ...PROVIDERS]);
  assert.equal(providerCounts(ALL).copilot, 1);
  assert.equal(providerCounts(ALL).qwen, 1);
  assert.equal(effectiveFilter('qwen', ALL), 'qwen');
  assert.equal(effectiveFilter('qwen', [CLAUDE]), 'all');
  assert.equal(providerGroupLabel('codex'), 'ChatGPT (Codex)');
  assert.equal(providerChipLabel('codex'), 'ChatGPT');
  assert.equal(providerGroupLabel('copilot'), 'GitHub Copilot CLI');
  assert.equal(providerChipLabel('qwen'), 'Qwen Code');
  const view = buildAccountView(ALL, { filter: 'all', sort: 'manual', group: true }, { quota: {}, now: 0, hasDefaultCodex: true });
  assert.deepEqual(view.map((s) => [s.provider, s.label, s.accounts.map((a) => a.id)]), [
    ['claude', 'Claude', ['c1']], ['codex', 'ChatGPT (Codex)', ['x1']], ['copilot', 'GitHub Copilot CLI', ['gh']], ['qwen', 'Qwen Code', ['qw']],
  ]);
  assert.ok(view.every((s) => s.heading));
  // The "Show" menu: the stable kinds always, an experimental one only once it has accounts.
  const show = (accounts: Account[]) => accountsViewMenu({ filter: 'all', sort: 'manual', group: true, counts: providerCounts(accounts), setSort() {}, setGroup() {}, setFilter() {} } as never)
    .map((i) => i.id).filter((id) => id.startsWith('show:'));
  assert.deepEqual(show([CLAUDE]), ['show:all', 'show:claude', 'show:codex', 'show:opencode', 'show:antigravity']);
  assert.deepEqual(show(ALL), ['show:all', 'show:claude', 'show:codex', 'show:opencode', 'show:antigravity', 'show:copilot', 'show:qwen']);
});

test('what only Claude has stays with Claude: policy, auto-compact, usage, markdown colours, image paste', () => {
  const cands = ALL.map((a) => ({ acc: a, loggedIn: true, quota: undefined }));
  assert.equal(pickAccount('round-robin', cands as never, undefined, 0)?.acc.id, 'c1');
  assert.equal(pickAccount('round-robin', cands.filter((c) => c.acc !== CLAUDE) as never, undefined, 0), null);
  const idle = { status: 'idle', sessionId: 's', ctxTokens: 500_000, lastRequestAt: 1000, cacheTtl: 3600 };
  const decide = (agent: string) => decideCompact({ enabled: true, agent: { agent, ...idle }, nowSec: 1000 + 50 * 60, userIdleSec: 3600, ctxK: 100, afterMin: 45, userIdleMin: 10, done: new Set() });
  assert.equal(decide('claude').compact, true);
  for (const id of ['qwen', 'copilot', 'codex', 'nobody']) assert.deepEqual(decide(id), { compact: false, reason: 'not-claude' }, id);
  assert.deepEqual(CONSUMPTION_PROVIDERS, ['claude', 'codex', 'opencode', 'antigravity']);
  assert.deepEqual(CONSUMPTION_READY, ['claude']);
  const pane = (ref: string) => ({ kind: 'agent', ref, spec: { program: 'powershell.exe' } }) as never;
  assert.equal(isClaudePane(pane('c1'), ALL), true);
  assert.equal(isClaudePane(pane('qw'), ALL), false);
  assert.deepEqual(pasteTarget(pane('gh'), ALL, []), { kind: 'agent' });
  assert.deepEqual(pasteTarget(pane('c1'), ALL, []), { kind: 'claude' });
});

test('MCP: a kind without an MCP reader has no column, and its panes go out to the MCP server as plain terminals', () => {
  const entries = sidebarEntries(ALL, { sort: 'manual', group: true }, { quota: {}, now: 0 });
  assert.deepEqual(entries.map((e) => (e.kind === 'account' ? e.account.id : e.kind)), ['c1', 'x1', 'codexLauncher']);
  const providers = Object.fromEntries(ALL.map((a) => [a.id, providerOf(a)]));
  assert.equal(paneKind({ kind: 'agent', ref: 'qw' }, providers), 'shell');
  assert.equal(paneKind({ kind: 'agent', ref: 'gh' }, providers), 'shell');
  assert.equal(paneKind({ kind: 'agent', ref: 'x1' }, providers), 'codex');
  assert.equal(paneKind({ kind: 'agent', ref: 'c1' }, providers), 'claude');
});

test('texts: a kind\'s own string is found by its id or an alias; without one the caller falls back', () => {
  assert.equal(capName('codex'), 'Codex');
  // Antigravity's older strings use its short name (the alias `agy`).
  assert.equal(kindOwnText('antigravity', (n) => tk(`dialogs.account.${n}UseDefaultHint`, undefined, '')), 'Nothing is created or changed; the account uses the agy you are already signed in to.');
  assert.equal(kindOwnText('codex', (n) => tk(`dialogs.account.defaultName${capName(n)}`, undefined, '')), 'Default Codex');
  assert.equal(kindOwnText('qwen', (n) => tk(`dialogs.account.${n}UseDefault`, undefined, '')), undefined);
  assert.equal(kindOwnText('copilot', (n) => tk(`dialogs.account.defaultName${capName(n)}`, undefined, '')), undefined);
});

test('the account dialog and the account screens ask the descriptor, not a list of names', () => {
  const dialog = readFileSync(new URL('../components/AccountDialog.svelte', import.meta.url), 'utf8');
  assert.ok(dialog.includes('addable(app.providers?.kinds, app.accounts)'), 'offered agents = shown kinds');
  assert.ok(dialog.includes('app.providers?.kinds?.[provider]?.installed'), 'installed = what the backend found for that kind');
  assert.ok(dialog.includes("{#if kind.status === 'experimental'}"), 'an experimental kind says so');
  assert.ok(dialog.includes('disabled={app.hasDefaultAccount(provider) || onlyDefault}'), 'a kind without own folders only offers its usual one');
  const settings = readFileSync(new URL('../components/SettingsAccounts.svelte', import.meta.url), 'utf8');
  assert.ok(settings.includes('{#if kind.sessionStatus}'), 'no "Check" button without a status command');
  const side = readFileSync(new URL('../components/Sidebar.svelte', import.meta.url), 'utf8');
  assert.ok(side.includes("t('sidebar.accounts.experimental')"), 'an experimental account says so in its row');
});
