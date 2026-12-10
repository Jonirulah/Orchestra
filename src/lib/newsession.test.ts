// New session dialog (newsession.ts). Planted-bug style: each test names the guard it protects.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  ENTER_GRACE_MS, LOCAL, MEMORY_LIMITS, accountFor, browseRow, cleanMemory, cwdOk, dedupeName, draftFor, enterOpens, homeRel, initialDraft,
  localAccountChoices, localWhats, memoryOf, nameToSend, paneNames, planOf, remember, remoteAccountChoices, remoteWhats, resumeAccount,
  suggestName, targetOfPick, validLocalDir,
} from './newsession.ts';
import type { Choice, DraftCtx, PlanInput } from './newsession.ts';
import { readFileSync } from 'node:fs';
import { DEFAULTS, clampSettings, parseImport } from './settings.ts';
import { ALL_PICKS, buildBackup, mergeBackup, parseBackup, replaceFromBackup, serializeBackup } from './backup.ts';
import type { BackupState } from './backup.ts';

const UUID = '0b1c2d3e-4f50-4a61-8b72-93a4b5c6d7e8';
const UUID2 = '1b1c2d3e-4f50-4a61-8b72-93a4b5c6d7e8';

const localText = { claude: 'Claude Code', codex: 'Codex', shell: (n: string) => `Shell · ${n}`, noClaude: 'add a Claude account' };
const remoteText = { claude: 'Claude Code', codex: 'Codex', opencode: 'opencode', shell: 'Shell', remoteOff: 'remote Claude is off' };

test('this PC is a place no host id can be (backup.ts goodId starts with a letter or digit)', () => {
  assert.ok(!/^[A-Za-z0-9]/.test(LOCAL));
});

test('what, here: Claude (disabled with the reason without an account), kinds with accounts, plain Codex, shells', () => {
  const w = localWhats({ claudeAccounts: 0, otherKinds: [{ provider: 'opencode', label: 'opencode', accounts: 1 }, { provider: 'antigravity', label: 'Antigravity', accounts: 0 }], hasDefaultCodex: false, shells: [{ id: 'pwsh', name: 'PowerShell' }], text: localText });
  assert.deepEqual(w.map((c) => c.value), ['claude', 'kind:opencode', 'codex', 'shell:pwsh']);
  assert.equal(w[0].why, 'add a Claude account');
  const w2 = localWhats({ claudeAccounts: 2, otherKinds: [], hasDefaultCodex: true, shells: [], text: localText });
  assert.deepEqual(w2.map((c) => c.value), ['claude'], 'a default Codex account already is plain codex');
  assert.equal(w2[0].why, undefined);
});

test('what, on a host: Claude, Codex and opencode only with remote Claude on (disabled, saying why); the shell always', () => {
  const off = remoteWhats({ remoteClaude: false, text: remoteText });
  assert.deepEqual(off.map((c) => [c.value, !!c.why]), [['claude', true], ['codex@', true], ['opencode@', true], ['shell', false]]);
  assert.equal(off[0].why, 'remote Claude is off');
  assert.ok(remoteWhats({ remoteClaude: true, text: remoteText }).every((c) => !c.why));
});

test('targetOfPick: the select values as launch targets; anything else is no target', () => {
  assert.equal(targetOfPick('default'), null);
  assert.deepEqual(targetOfPick('auto'), { kind: 'auto' });
  assert.deepEqual(targetOfPick('server'), { kind: 'server' });
  assert.deepEqual(targetOfPick('tag:t1'), { kind: 'tag', id: 't1' });
  assert.deepEqual(targetOfPick('acc:a1'), { kind: 'account', id: 'a1' });
  for (const bad of ['', 'garbage', 'acc:', 'tag:']) assert.equal(targetOfPick(bad), undefined, bad);
});

test('accounts here: automatic only when the policy may pick and there is an account; no server login', () => {
  const t = { auto: 'Automatic', tag: (n: string) => `Tag: ${n}` };
  const l = localAccountChoices({ accounts: [{ id: 'a1', name: 'work', limit: 'until 14:30' }], tags: [{ id: 't1', name: 'team' }], auto: true, text: t });
  assert.deepEqual(l.map((c) => c.value), ['auto', 'tag:t1', 'acc:a1']);
  assert.equal(l[2].hint, 'until 14:30');
  assert.deepEqual(localAccountChoices({ accounts: [{ id: 'a1', name: 'w' }], tags: [], auto: false, text: t }).map((c) => c.value), ['acc:a1'], 'manual policy: no automatic');
  assert.deepEqual(localAccountChoices({ accounts: [], tags: [], auto: true, text: t }), [], 'no account: nothing');
});

test('accounts on a host: the same choices as "Open Claude here", the server login last', () => {
  const t = { hostDefault: (n: string) => `Host default (${n})`, auto: 'Automatic', tag: (n: string) => `Tag: ${n}`, server: 'Server login', login: 'own login', sshOnly: 'token only' };
  const r = remoteAccountChoices({ accounts: [{ id: 's1', name: 'tok', sshOnly: true }, { id: 'l1', name: 'own', login: true, limit: 'limited' }], tags: [{ id: 't1', name: 'x' }], auto: true, hostDefault: 'x', text: t });
  assert.deepEqual(r.map((c) => c.value), ['default', 'auto', 'tag:t1', 'acc:s1', 'acc:l1', 'server']);
  assert.equal(r[3].hint, 'token only');
  assert.equal(r[4].hint, 'limited · own login');
  // No account holding a token: only the server's own login (automatic would have nothing to pick).
  assert.deepEqual(remoteAccountChoices({ accounts: [], tags: [], auto: true, text: t }).map((c) => c.value), ['server']);
});

test('a local conversation is listed and resumed only with one account picked by hand', () => {
  assert.equal(resumeAccount('acc:a1'), 'a1');
  assert.equal(resumeAccount('auto'), undefined);
  assert.equal(resumeAccount('tag:t1'), undefined);
  assert.equal(resumeAccount('acc:'), undefined);
});

// ---------- names ----------

test('names: numbered against the open panes, case-insensitive', () => {
  assert.equal(dedupeName('api', []), 'api');
  assert.equal(dedupeName('api', ['API']), 'api 2');
  assert.equal(dedupeName('api', ['api', 'api 2']), 'api 3');
  assert.deepEqual(suggestName({ cwd: '~/code/api/', fallback: 'Claude Code', taken: ['web'] }), { name: 'api', numbered: false });
  assert.deepEqual(suggestName({ cwd: 'C:\\src\\api', fallback: 'Claude Code', taken: ['api'] }), { name: 'api 2', numbered: true });
  assert.deepEqual(suggestName({ cwd: '~', fallback: 'Shell', taken: [] }), { name: 'Shell', numbered: false }, 'no folder name: what runs');
  assert.deepEqual(suggestName({ cwd: '~/api', fallback: 'prod', taken: [], noFolder: true }), { name: 'prod', numbered: false }, 'a remote shell has no folder');
  assert.deepEqual(suggestName({ cwd: '~/api', fallback: 'x', taken: ['Fix login'], title: 'Fix login' }), { name: 'Fix login 2', numbered: true }, 'a picked conversation names it');
});

test('the name sent: typed = the pane\'s own; untouched and numbered = an automatic one Claude\'s title still replaces; else none', () => {
  assert.equal(nameToSend(null, { name: 'api', numbered: false }), undefined, 'untouched: the pane keeps its usual naming');
  assert.equal(nameToSend('', { name: 'api', numbered: false }), undefined);
  assert.deepEqual(nameToSend(null, { name: 'api 2', numbered: true }), { name: 'api 2', auto: true });
  assert.deepEqual(nameToSend('  my\u0007 api ', { name: 'api 2', numbered: true }), { name: 'my api', auto: false }, 'typed: cleaned and wins');
  assert.deepEqual(nameToSend('api 2', { name: 'api 2', numbered: true }), { name: 'api 2', auto: true }, 'the suggestion typed again is still the suggestion');
});

test('pane names: own, remote, Claude\'s, the folder\'s and the title, all of them', () => {
  assert.deepEqual(paneNames({ title: 'Claude · w', name: 'n', spec: { cwd: 'C:\\x\\y' } }), ['n', 'y', 'Claude · w']);
  assert.deepEqual(paneNames({ title: 'r @ prod', autoName: 'Fix', remote: { name: 'r', cwd: '~/a' } }), ['r', 'Fix', 'a', 'r @ prod']);
  assert.deepEqual(paneNames({ title: 'PowerShell', spec: { cwd: 'C:\\Users\\me' } }, 'C:\\Users\\me'), ['PowerShell'], 'a shell numbers against its title');
});

// ---------- memory ----------

test('memory from the state file: untrusted, checked field by field, capped', () => {
  assert.equal(cleanMemory(null), undefined);
  assert.equal(cleanMemory({ per: {} }), undefined, 'no place');
  assert.equal(cleanMemory({ place: 'a\nb', per: {} }), undefined, 'control characters');
  const m = cleanMemory({ place: 'h1', per: { h1: { what: 'claude', cwd: '~/x', accounts: { claude: 'acc:a1', bad: 7 }, keep: true, extra: 1 }, [LOCAL]: { cwd: 'x'.repeat(MEMORY_LIMITS.cwd + 1), keep: 'yes' }, bad: 3 } });
  assert.deepEqual(m, { place: 'h1', per: { h1: { what: 'claude', cwd: '~/x', accounts: { claude: 'acc:a1' }, keep: true }, [LOCAL]: {} } });
  const many = Object.fromEntries(Array.from({ length: 80 }, (_, i) => [`h${i}`, { keep: true }]));
  assert.equal(Object.keys(cleanMemory({ place: 'h0', per: many })!.per).length, MEMORY_LIMITS.places);
});

test('memory: prototype keys are dropped', () => {
  const raw = JSON.parse('{"place":"h1","per":{"__proto__":{"keep":true},"h1":{"accounts":{"__proto__":"acc:x","claude":"acc:a"}}}}');
  const m = cleanMemory(raw)!;
  assert.deepEqual(Object.keys(m.per), ['h1']);
  assert.equal(Object.getPrototypeOf(m.per), Object.prototype);
  assert.deepEqual(m.per.h1.accounts, { claude: 'acc:a' });
  assert.equal(cleanMemory({ place: '__proto__', per: {} }), undefined);
});

test('remember: the place first, its fields merged, the account kept per "what"', () => {
  let m = remember(undefined, 'h1', { what: 'claude', accounts: { claude: 'acc:a1' } });
  m = remember(m, LOCAL, { cwd: 'C:\\x' });
  m = remember(m, 'h1', { what: 'codex@', cwd: '~/y', accounts: { 'codex@': 'x' } });
  assert.equal(m!.place, 'h1');
  assert.deepEqual(m!.per.h1, { what: 'codex@', accounts: { claude: 'acc:a1', 'codex@': 'x' }, cwd: '~/y' });
  assert.deepEqual(Object.keys(m!.per), ['h1', LOCAL]);
  assert.equal(remember(m, 'bad\nid', { keep: true }), m, 'an id that can\'t be remembered leaves it as it was');
});

test('memoryOf: what is remembered after a launch; not an account a shared host imposed', () => {
  assert.deepEqual(memoryOf({ place: 'h1', what: 'claude', cwd: ' ~/p ', account: 'acc:a1', keep: true }), { what: 'claude', cwd: '~/p', accounts: { claude: 'acc:a1' }, keep: true });
  assert.deepEqual(memoryOf({ place: LOCAL, what: 'shell:pwsh', cwd: '', account: '', keep: false }), { what: 'shell:pwsh', keep: false });
  assert.deepEqual(memoryOf({ place: 'h1', what: 'claude', cwd: '~', account: 'acc:a1', keep: false }, false), { what: 'claude', cwd: '~', keep: false });
});

// ---------- the starting draft ----------

const ch = (...v: string[]): Choice[] => v.map((x) => ({ value: x.replace(/!$/, ''), label: x, ...(x.endsWith('!') ? { why: 'no' } : {}) }));
const ctx = (over: Partial<DraftCtx> = {}): DraftCtx => ({
  places: new Set([LOCAL, 'h1', 'h2']),
  whatsFor: (p) => (p === LOCAL ? ch('claude', 'shell:pwsh') : ch('claude', 'codex@', 'opencode@', 'shell')),
  accountsFor: (p, w) => (w !== 'claude' ? [] : p === LOCAL ? ch('auto', 'acc:a1') : p === 'h1' ? ch('default', 'auto', 'acc:a1', 'server') : ch('auto', 'acc:a1', 'server')),
  hostCwd: (p) => (p === 'h1' ? '~/h1dir' : undefined),
  defaultCwd: (p) => (p === LOCAL ? 'C:\\home' : '~'),
  ...over,
});

test('draft: the preset place wins, then the remembered one, then this PC; a host that is gone is never used', () => {
  assert.equal(initialDraft({}, ctx()).place, LOCAL);
  assert.equal(initialDraft({}, ctx({ memory: { place: 'h2', per: {} } })).place, 'h2');
  assert.equal(initialDraft({ place: 'h1' }, ctx({ memory: { place: 'h2', per: {} } })).place, 'h1');
  assert.equal(initialDraft({}, ctx({ memory: { place: 'gone', per: {} } })).place, LOCAL);
  assert.equal(initialDraft({ place: 'gone' }, ctx()).place, LOCAL);
});

test('draft on a host: its own default account and folder come before the remembered ones', () => {
  const mem = { place: 'h1', per: { h1: { what: 'claude', accounts: { claude: 'acc:a1' }, cwd: '~/proj', keep: true } } };
  assert.deepEqual(initialDraft({}, ctx({ memory: mem })), { place: 'h1', what: 'claude', cwd: '~/h1dir', account: 'default', keep: true });
  // A host without a default or a folder of its own: the remembered ones (a repeat is just Enter).
  const mem2 = { place: 'h2', per: { h2: { what: 'claude', accounts: { claude: 'acc:a1' }, cwd: '~/proj' } } };
  assert.deepEqual(initialDraft({}, ctx({ memory: mem2 })), { place: 'h2', what: 'claude', cwd: '~/proj', account: 'acc:a1', keep: false });
  // The remembered account is gone: automatic.
  assert.equal(initialDraft({}, ctx({ memory: { place: 'h2', per: { h2: { accounts: { claude: 'acc:gone' } } } } })).account, 'auto');
  // Nothing remembered: the default folder and keep alive off.
  const fresh = initialDraft({ place: 'h2' }, ctx());
  assert.equal(fresh.cwd, '~');
  assert.equal(fresh.keep, false);
});

test('draft here: the remembered folder and account, else the agents\' folder and automatic', () => {
  const mem = { place: LOCAL, per: { [LOCAL]: { what: 'claude', accounts: { claude: 'acc:a1' }, cwd: 'C:\\p' } } };
  assert.deepEqual(initialDraft({}, ctx({ memory: mem })), { place: LOCAL, what: 'claude', cwd: 'C:\\p', account: 'acc:a1', keep: false });
  assert.deepEqual(initialDraft({}, ctx()), { place: LOCAL, what: 'claude', cwd: 'C:\\home', account: 'auto', keep: false });
});

test('draft from a host\'s "Folder, name and arguments…": that host, Claude, and the menu\'s keep alive over the remembered one', () => {
  const mem = { place: LOCAL, per: { h1: { what: 'shell', keep: true } } };
  const d = initialDraft({ place: 'h1', what: 'claude', keep: false }, ctx({ memory: mem }));
  assert.equal(d.place, 'h1');
  assert.equal(d.what, 'claude');
  assert.equal(d.keep, false);
  assert.equal(initialDraft({ place: 'h1', what: 'claude', keep: true }, ctx()).keep, true);
});

test('draft: a remembered or preset "what" that can\'t be picked now falls back to the first one that can', () => {
  const off = ctx({ whatsFor: () => ch('claude!', 'codex@!', 'opencode@!', 'shell') });
  assert.equal(initialDraft({ place: 'h1', what: 'claude' }, off).what, 'shell');
  assert.equal(draftFor('h2', ctx({ memory: { place: 'h2', per: { h2: { what: 'gone' } } } })).what, 'claude');
  assert.equal(accountFor('h1', 'shell', ctx()), '', 'no account for a shell');
  assert.equal(accountFor('h1', 'claude', ctx(), 'acc:a1'), 'default', 'the host default first');
});

// ---------- checks and plans ----------

test('folders: a host folder must be one Orchestra can quote; a remote shell has none; here empty or absolute', () => {
  assert.equal(cwdOk('h1', 'claude', '~/ok dir'), true);
  assert.equal(cwdOk('h1', 'claude', ''), true, 'empty = ~');
  for (const bad of ['rel/dir', '~/$(x)', '/a`b`', '/a"b', '/a\\b', '~/a!b', '/a\nb']) assert.equal(cwdOk('h1', 'claude', bad), false, bad);
  assert.equal(cwdOk('h1', 'shell', 'whatever'), true);
  assert.equal(validLocalDir(''), true);
  assert.equal(validLocalDir('C:\\src\\api'), true);
  assert.equal(validLocalDir('d:/x'), true);
  assert.equal(validLocalDir('\\\\nas\\share\\x'), true);
  for (const bad of ['src\\api', '..\\x', 'C:', 'C:\\x\ny', '\\\\nas']) assert.equal(validLocalDir(bad), false, bad);
});

const LW = ch('claude', 'kind:opencode', 'codex', 'shell:pwsh');
const RW = ch('claude', 'codex@', 'opencode@', 'shell');
const base: PlanInput = { place: LOCAL, what: 'claude', cwd: '', account: 'auto', keep: false, args: [], canKeep: true, whats: LW, accounts: ch('auto', 'tag:t1', 'acc:a1') };

test('plan here: automatic, tag or account; a conversation only with an account picked by hand and a real id', () => {
  assert.deepEqual(planOf({ ...base, cwd: ' C:\\p ', name: { name: 'p 2', auto: true } }), { kind: 'local-claude', target: { kind: 'auto' }, cwd: 'C:\\p', name: 'p 2', autoName: true });
  assert.deepEqual(planOf({ ...base, account: 'acc:a1', resumeId: UUID, name: { name: 'x', auto: false } }), { kind: 'local-claude', target: { kind: 'account', id: 'a1' }, resumeId: UUID, name: 'x' });
  assert.equal(planOf({ ...base, account: 'tag:t1', resumeId: UUID }), null, 'never silently a new conversation');
  assert.equal(planOf({ ...base, account: 'acc:a1', resumeId: 'not-a-uuid' }), null);
  assert.equal(planOf({ ...base, account: 'acc:gone' }), null, 'an account not on screen');
  assert.equal(planOf({ ...base, account: '' }), null, 'no account: never invented');
  assert.equal(planOf({ ...base, cwd: 'relative\\x' }), null, 'never a plan with a bad folder');
  assert.equal(planOf({ ...base, what: 'claude', whats: ch('claude!', 'shell:pwsh') }), null, 'a disabled "what"');
  assert.deepEqual(planOf({ ...base, what: 'kind:opencode', accounts: ch('acc:o1'), account: 'acc:o1' }), { kind: 'local-account', accountId: 'o1' });
  assert.equal(planOf({ ...base, what: 'kind:opencode', accounts: ch('acc:o1'), account: 'auto' }), null);
  assert.deepEqual(planOf({ ...base, what: 'codex', cwd: 'C:\\q' }), { kind: 'local-codex', cwd: 'C:\\q' });
  assert.deepEqual(planOf({ ...base, what: 'shell:pwsh' }), { kind: 'local-shell', shellId: 'pwsh' });
  assert.equal(planOf({ ...base, what: 'shell:pwsh', resumeId: UUID }), null, 'only Claude resumes');
});

const host: PlanInput = { ...base, place: 'h1', whats: RW, accounts: ch('default', 'auto', 'acc:a1', 'server'), account: 'default', keep: true, args: ['--model=opus'] };

test('plan on a host: keep alive only where it can be offered; agents with their own args; the shell plain', () => {
  assert.deepEqual(planOf(host), { kind: 'remote-claude', hostId: 'h1', target: null, keep: true, cwd: '~', args: ['--model=opus'], saveDefaults: false });
  assert.equal((planOf({ ...host, canKeep: false }) as { keep: boolean }).keep, false, 'the browser demo never keeps alive');
  assert.deepEqual(planOf({ ...host, account: 'server', resumeId: UUID2, saveDefaults: true }), { kind: 'remote-claude', hostId: 'h1', target: { kind: 'server' }, keep: true, cwd: '~', args: ['--model=opus'], saveDefaults: true, sessionId: UUID2 });
  assert.deepEqual(planOf({ ...host, what: 'codex@', args: ['--search'] }), { kind: 'remote-agent', hostId: 'h1', agent: 'codex', keep: true, cwd: '~', args: ['--search'] });
  assert.deepEqual(planOf({ ...host, what: 'shell', name: { name: 'x', auto: false } }), { kind: 'remote-shell', hostId: 'h1', name: 'x' });
  assert.equal(planOf({ ...host, account: '' }), null, 'no account choice: nothing opens');
  assert.equal(planOf({ ...host, account: 'tag:gone' }), null, 'a tag not on screen');
  assert.equal(planOf({ ...host, what: 'claude', whats: ch('claude!', 'shell') }), null, 'remote Claude off');
  // A shared host: the account is imposed (null = the store's shared-account rule), whatever the select holds.
  assert.equal((planOf({ ...host, shared: true, account: 'acc:a1' }) as { target: unknown }).target, null);
});

test('plan on a host: a kept-alive session is reattached alive, only with its conversation, never in the demo', () => {
  const p = planOf({ ...host, keep: false, resumeId: UUID, attach: 'orch-abcd1234' });
  assert.deepEqual(p, { kind: 'remote-claude', hostId: 'h1', target: null, keep: true, cwd: '~', args: ['--model=opus'], saveDefaults: false, sessionId: UUID, tmux: 'orch-abcd1234' });
  assert.equal(planOf({ ...host, attach: 'orch-abcd1234' }), null, 'no conversation');
  assert.equal(planOf({ ...host, resumeId: UUID, attach: 'evil; rm' }), null, 'not an Orchestra session name');
  assert.equal(planOf({ ...host, resumeId: UUID, attach: 'orch-abcd1234', canKeep: false }), null);
  assert.equal(planOf({ ...base, account: 'acc:a1', resumeId: UUID, attach: 'orch-abcd1234' }), null, 'never on this PC');
});

test('Enter opens only from a text field, with nothing on top, valid, not held, not typed ahead (it may send a token)', () => {
  const ok = { overlay: false, valid: true, sinceOpenMs: ENTER_GRACE_MS };
  assert.equal(enterOpens({ key: 'Enter', targetType: 'text' }, ok), true);
  assert.equal(enterOpens({ key: 'Enter', targetType: 'text' }, { ...ok, sinceOpenMs: ENTER_GRACE_MS - 1 }), false, 'typed ahead right after Ctrl+Shift+N');
  assert.equal(enterOpens({ key: 'Enter', targetType: 'text', repeat: true }, ok), false, 'held down');
  assert.equal(enterOpens({ key: 'Enter', targetType: 'text' }, { ...ok, overlay: true }), false, 'the conversation list or the folder browser is open');
  assert.equal(enterOpens({ key: 'Enter', targetType: 'text' }, { ...ok, valid: false }), false);
  assert.equal(enterOpens({ key: 'Enter', targetType: 'checkbox' }, ok), false);
  assert.equal(enterOpens({ key: 'Enter', targetType: undefined }, ok), false, 'a select or a button');
  assert.equal(enterOpens({ key: 'Enter', targetType: 'text', isComposing: true }, ok), false, 'IME composition');
  assert.equal(enterOpens({ key: 'a', targetType: 'text' }, ok), false);
});

test('remote folder browser: home shown as ~, folders Orchestra can\'t quote are not choosable, odd names dropped', () => {
  assert.equal(homeRel('/home/me', '/home/me'), '~');
  assert.equal(homeRel('/home/me/x', '/home/me/'), '~/x');
  assert.equal(homeRel('/home/meow', '/home/me'), '/home/meow');
  assert.deepEqual(browseRow('/home/me', '/home/me', 'api'), { path: '/home/me/api', shown: '~/api', ok: true });
  assert.deepEqual(browseRow('/srv/', '/home/me', 'a$b'), { path: '/srv/a$b', shown: '/srv/a$b', ok: false });
  for (const bad of ['', '.', '..', 'a\nb', 'a/b']) assert.equal(browseRow('/x', '/h', bad), null, JSON.stringify(bad));
});

// ---------- the memory never crosses a backup or a pasted JSON ----------


const MEM = { place: 'h1', per: { h1: { what: 'claude', accounts: { claude: 'acc:a1' }, cwd: '~/p', keep: true } } };
const OTHER = { place: 'evil', per: { evil: { what: 'claude', accounts: { claude: 'acc:x' }, cwd: '~/x' } } };
const bstate = (settings = { ...DEFAULTS }): BackupState => ({
  settings, hosts: [], accounts: [], sshOnlyAccounts: [], accountTags: [], customThemes: [],
  workspaces: [{ id: 'ws-1', name: 'Main', cols: [1], rows: [1], panes: [] }], activeId: 'ws-1', ignoredDirs: [],
});

test('settings: the memory is cleaned on load and kept internal (not a default, so never "known" to an import)', () => {
  assert.deepEqual(clampSettings({ ...DEFAULTS, newSessionLast: MEM }).newSessionLast, MEM);
  assert.equal(clampSettings({ ...DEFAULTS, newSessionLast: { place: 7 } }).newSessionLast, undefined);
  assert.ok(!('newSessionLast' in DEFAULTS));
});

test('a pasted settings JSON never sets or clears the memory', () => {
  const cur = clampSettings({ ...DEFAULTS, newSessionLast: MEM });
  const r = parseImport(JSON.stringify({ fontSize: 15, newSessionLast: OTHER }), cur);
  assert.ok(r.ok);
  assert.deepEqual(r.settings.newSessionLast, MEM);
  assert.ok(r.ignored.includes('newSessionLast'));
  const none = parseImport(JSON.stringify({ fontSize: 15, newSessionLast: OTHER }), { ...DEFAULTS });
  assert.ok(none.ok && none.settings.newSessionLast === undefined);
});

for (const full of [false, true]) {
  test(`a backup (${full ? 'encrypted, full' : 'plain'}) never carries the memory, and a restore never takes one from a file`, () => {
    const file = buildBackup(bstate(clampSettings({ ...DEFAULTS, newSessionLast: MEM })), { appVersion: 'x', full });
    assert.ok(!('newSessionLast' in file.settings), 'not exported');
    // A file that has one anyway (hand-made): merge and replace keep this PC's own (or none).
    const crafted = JSON.stringify({ ...file, settings: { ...file.settings, newSessionLast: OTHER } });
    const parsed = parseBackup(crafted, { full });
    assert.ok(parsed.ok);
    const here = bstate(clampSettings({ ...DEFAULTS, newSessionLast: MEM }));
    assert.deepEqual(mergeBackup(here, parsed.sections, ALL_PICKS).state.settings.newSessionLast, MEM);
    assert.deepEqual(replaceFromBackup(here, parsed.sections, ALL_PICKS).state.settings.newSessionLast, MEM);
    assert.equal(replaceFromBackup(bstate(), parsed.sections, ALL_PICKS).state.settings.newSessionLast, undefined);
    assert.ok(serializeBackup(file).indexOf('newSessionLast') < 0);
  });
}

// ---------- the store's side (source checks: the store needs Svelte and Tauri) ----------

const store = readFileSync(new URL('./store.svelte.ts', import.meta.url), 'utf8');
const runBody = store.slice(store.indexOf('  runNewSession(plan: NS.LaunchPlan'), store.indexOf('  /** A remote pane\'s name from the dialog'));

test('the launch re-checks a resumed conversation and a reattached session before opening anything', () => {
  assert.ok(runBody.length > 100);
  assert.ok(runBody.includes("if (plan.resumeId && (!isRemoteSessionId(plan.resumeId) || this.conversationsOpenOn({ accountId: acc.id }).has(plan.resumeId))) return 'taken';"));
  assert.ok(runBody.includes("if (plan.sessionId && (!isRemoteSessionId(plan.sessionId) || this.conversationsOpenOn({ hostId: plan.hostId }).has(plan.sessionId))) return 'taken';"));
  assert.ok(runBody.includes("if (plan.tmux && (!isTmuxName(plan.tmux) || !plan.keep || this.keptOwner(plan.hostId, plan.tmux) || this.keptInTab(plan.hostId, plan.tmux))) return 'taken';"));
  // Remote launches go through the same path as "Open Claude here" (the shared-account, tag and policy rules), and only with
  // remote Claude on.
  assert.equal(runBody.split("if (!this.settings.remoteClaude) return 'off';").length - 1, 2);
  assert.ok(runBody.includes('this.launchRemoteClaude(plan.hostId, plan.target, plan.keep, cell, {'));
  const gate = runBody.indexOf("if (r !== 'opened') return r;");
  assert.ok(gate > 0 && gate < runBody.indexOf('this.setHostClaudeDefaults('), 'host defaults saved only after a launch');
  assert.ok(runBody.includes("if (target.kind === 'auto' && this.settings.accountPolicy === 'manual') return 'manual';"));
});

test('a local conversation counts as open in any account (their projects folders are linked)', () => {
  const body = store.slice(store.indexOf('  conversationsOpenOn(where'), store.indexOf('  /** The pane\'s own conversation now. */'));
  assert.ok(body.includes("return new Set(keys.filter((k) => k.startsWith('l|')).map((k) => k.slice(k.lastIndexOf('|') + 1)));"));
});

test('Ctrl+Shift+N never opens over another dialog, nor on a held key', () => {
  assert.ok(store.includes("if (ctrl && ev.shiftKey && ev.code === 'KeyN') { if (!ev.repeat && !this.anyModalOpen && !document.querySelector('.modal-back')) this.openNewSession(); return true; }"));
  const any = store.slice(store.indexOf('  get anyModalOpen(): boolean {'), store.indexOf('  get anyModalOpen(): boolean {') + 900);
  for (const k of ['this.newSession', 'this.paletteOpen', 'this.settingsOpen', 'this.hostDialog', 'this.hostKeyPrompt', 'this.conversationPicker', 'this.sshPrompts.length']) assert.ok(any.includes(k), k);
});

test('"Folder, name and arguments…" on a host is this dialog, preset to that host and Claude; keep alive only where it can be', () => {
  assert.ok(store.includes("dialog: (keep) => { this.openNewSession({ place: h.id, what: 'claude', keep: keep && keepAlive }); },"));
  assert.ok(store.includes('this.newSession = { preset, canKeep: be.inTauri,'));
  assert.ok(!store.includes('openClaudeDialog'), 'the old dialog is gone');
});

test('the dialog: Enter goes through enterOpens with the overlays, and the memory is written only after a launch', () => {
  const dlg = readFileSync(new URL('../components/NewSessionDialog.svelte', import.meta.url), 'utf8');
  assert.ok(dlg.includes('const overlay = $derived(picking || !!browse || !!app.hostKeyPrompt || app.sshPrompts.length > 0 || app.mcpApprovals.length > 0 || app.paletteOpen || app.settingsOpen);'));
  assert.ok(dlg.includes('if (!dialogEl || !target || !dialogEl.contains(target)) return;'), 'only an Enter typed in this dialog');
  assert.ok(dlg.includes('{ overlay, valid, sinceOpenMs: Date.now() - openedAt })'));
  const openFn = dlg.slice(dlg.indexOf('  async function open() {'), dlg.indexOf('  function close() {'));
  const gate = openFn.indexOf("if (r !== 'opened') { error = ERR[r]; return; }");
  assert.ok(gate > 0 && gate < openFn.indexOf('app.rememberNewSession('), 'remembered only after a launch');
  const dir = openFn.indexOf('be.dirExists(p.cwd)');
  assert.ok(dir > 0 && dir < openFn.indexOf('app.runNewSession('), 'a local folder is checked first');
  const still = openFn.indexOf('if (JSON.stringify(plan) !== JSON.stringify(p)) {');
  assert.ok(openFn.includes('if (app.newSession !== req) return;'));
  assert.ok(still > dir && still < openFn.indexOf('app.runNewSession(p, req.cell)'), 'nothing opens if it closed or changed during the check');
  // A picked conversation on a host: the kept-alive list must be read, or the resume is refused.
  const pick = dlg.slice(dlg.indexOf('  async function picked('), dlg.indexOf('  // ---------- open ----------'));
  assert.ok(pick.includes("if (still()) { clearResume(); error = t('new.session.convKeptFailed'"));
});

test('"Copy as JSON" leaves the memory out', () => {
  const data = readFileSync(new URL('../components/SettingsData.svelte', import.meta.url), 'utf8');
  assert.ok(data.includes('delete s.newSessionLast;'));
  assert.ok(data.includes('await be.copyText(JSON.stringify(copyable(), null, 2));'));
});
