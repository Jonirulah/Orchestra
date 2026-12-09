// The encrypted (full) restore: remote panes, conversations, closed tabs, trust settings, tokens and host keys, and the
// opt-ins that gate them. Planted-bug mindset: each guard has a case that must NOT happen.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ALL_PICKS, buildBackup, mergeBackup, parseBackup, replaceFromBackup, serializeBackup } from './backup.ts';
import type { BackupPicks, BackupSections, BackupState } from './backup.ts';
import { finishImport, trustPlan } from './trustrestore.ts';
import { planSecrets, withSecretFlags, writtenTokens } from './encbackup.ts';
import type { SecretName } from './encbackup.ts';
import { DEFAULTS } from './settings.ts';
import { normalizeHost } from './model.ts';
import type { Account, Host, Pane, Workspace } from './model.ts';
import { toSaved } from './savedws.ts';

const LOCAL = '0123abcd-0123-4567-89ab-0123456789ab';
const REMOTE = '1b4e28ba-2fa1-41d2-883f-0016d3cca427';

const host = (id: string, h: string, extra: Partial<Host> = {}): Host => normalizeHost({ id, name: id, host: h, user: 'me', tags: [], authMethod: 'agent', agentAccess: 'none', ...extra } as Host);
const acc = (id: string, dir: string, extra: Partial<Account> = {}): Account => ({ id, name: id, dir, isDefault: false, color: '#ffffff', provider: 'claude', ...extra });

function remotePane(id: string, hostId: string, accountId: string, extra: Partial<Pane['remote']> = {}): Pane {
  return {
    id, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'ssh', icon: 'bot', title: `Claude @ ${hostId}`, ref: hostId,
    spec: { program: 'ssh', args: ['me@x'] }, remote: { accountId, cwd: '~/app', sessionId: REMOTE, tmux: 'orch-abcd1234', ...extra }, tagId: 'tag-1',
  };
}
function localPane(id: string, accountId: string): Pane {
  return {
    id, col: 1, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'agent', icon: 'bot', title: 'Claude', ref: accountId,
    spec: { program: 'powershell.exe', args: ['-NoLogo', '-NoExit', '-Command', '& claude'], cwd: 'E:\\p' }, lastSession: { id: LOCAL, dir: 'C:\\old\\.claude-w' },
  };
}

/** The computer the backup was made on: a host with full MCP access and skip-permissions args, a token account, remote panes. */
function source(): BackupState {
  const ws: Workspace = { id: 'ws-1', name: 'Work', cols: [0.5, 0.5], rows: [1], panes: [remotePane('t-r', 'h-srv', 'acc-w', { args: ['--dangerously-skip-permissions'] }), localPane('t-l', 'acc-w')] };
  return {
    settings: { ...DEFAULTS, remoteClaude: true, claudeBypass: true, mcpExposeLocal: true },
    hosts: [host('h-srv', 'srv.example.com', { agentAccess: 'full', claudeStatus: true, claudeArgs: ['--dangerously-skip-permissions'] })],
    accounts: [acc('acc-w', 'C:\\Users\\me\\.claude-w', { hasToken: true })],
    sshOnlyAccounts: [], customThemes: [], workspaces: [ws], activeId: 'ws-1', ignoredDirs: [],
    savedWorkspaces: [toSaved(ws, { name: 'Saved', sessions: true, dest: () => 'x' })],
    closedTabs: [{ ...toSaved(ws, { name: 'Closed', sessions: true }), id: 'sw-closed', closedAt: 5 }],
    accountTags: [{ id: 'tag-1', name: 'T', accounts: ['acc-w'], policy: 'rotate' } as never],
  };
}
function emptyPc(): BackupState {
  return { settings: { ...DEFAULTS }, hosts: [], accounts: [], sshOnlyAccounts: [], customThemes: [], workspaces: [{ id: 'ws-0', name: 'Main', cols: [1], rows: [1], panes: [] }], activeId: 'ws-0', ignoredDirs: [] };
}
const fullText = (s: BackupState) => serializeBackup(buildBackup(s, { appVersion: 't', full: true }));
function fullSections(s: BackupState = source()): BackupSections {
  const r = parseBackup(fullText(s), { full: true });
  assert.ok(r.ok);
  return r.sections;
}
const TOKEN_NAMES: SecretName[] = [{ key: 'claude-token:acc-w', applicable: true }];
const allRemote = (st: BackupState) => [
  ...st.workspaces.flatMap((w) => w.panes), ...(st.savedWorkspaces ?? []).flatMap((s) => s.panes), ...(st.closedTabs ?? []).flatMap((c) => c.panes),
].filter((p) => p.remote);

test('a full backup carries remote panes, conversations, closed tabs and trust; read as plain, none of it', () => {
  const text = fullText(source());
  assert.ok(!text.includes('claude-token:') && !text.includes('hasToken'), 'never the token entry or its flag');
  const s = fullSections();
  assert.equal(s.full, true);
  const p = s.workspaces[0].panes[0];
  assert.equal(p.remote?.accountId, 'acc-w');
  assert.deepEqual(p.remote?.args, ['--dangerously-skip-permissions']);
  assert.equal((s.workspaces[0].panes[1] as { session?: string }).session, LOCAL);
  assert.equal(s.closedTabs?.length, 1);
  assert.deepEqual([...(s.trust?.settings ?? [])].sort(), ['claudeBypass', 'hostClickClaude', 'mcpExposeLocal', 'remoteClaude']);
  assert.deepEqual(s.trust?.hosts['h-srv'], { agentAccess: 'full', claudeStatus: true, claudeArgs: ['--dangerously-skip-permissions'] });
  assert.equal(s.hosts[0].agentAccess, 'none', 'the host itself still comes in at none');
  const plain = parseBackup(text); // the same text, not from a decrypted format 3 file
  assert.ok(plain.ok);
  assert.equal(plain.sections.full, undefined);
  assert.equal(plain.sections.trust, undefined);
  assert.equal(plain.sections.closedTabs, undefined);
  assert.equal(plain.sections.workspaces[0].panes[0].remote, undefined);
  assert.equal(plain.sections.savedWorkspaces?.[0].panes[0].remote, undefined);
  // And the plain export of the same state has none of it.
  const plainText = serializeBackup(buildBackup(source(), { appVersion: 't' }));
  assert.ok(!plainText.includes('"remote"') && !plainText.includes(REMOTE) && !plainText.includes(LOCAL) && !plainText.includes('"trust"') && !plainText.includes('closedTabs'));
});

test('without the trust opt-in every remote pane from the file is a plain SSH pane (tabs, saved and closed tabs)', () => {
  const r = mergeBackup(emptyPc(), fullSections(), ALL_PICKS);
  const st = finishImport(r, { plan: null, tokens: ['acc-w'] });
  assert.equal(allRemote(st).length, 0);
  assert.equal(st.workspaces.find((w) => w.id === 'ws-1')?.panes[0].icon, 'server');
  assert.equal(st.settings.claudeBypass, false);
  assert.equal(st.hosts[0].agentAccess, 'none');
  // The conversation of a local pane still comes back (its account mapped): resuming it needs its transcript on this PC.
  assert.equal(st.workspaces.find((w) => w.id === 'ws-1')?.panes[1].lastSession?.id, LOCAL);
  assert.equal(st.workspaces.find((w) => w.id === 'ws-1')?.panes[1].lastSession?.dir, 'C:\\Users\\me\\.claude-w', 'the folder of the account HERE');
});

test('1:1 on a new PC with trust and the token written: remote panes come back whole, held until a click', () => {
  const sections = fullSections();
  const r = mergeBackup(emptyPc(), sections, ALL_PICKS);
  const plan = trustPlan(r, sections, ALL_PICKS, ['acc-w']);
  const st = finishImport({ ...r, state: withSecretFlags(r.state, ['claude-token:acc-w']) }, { plan, tokens: ['acc-w'] });
  const p = st.workspaces.find((w) => w.id === 'ws-1')!.panes[0];
  assert.equal(p.remote?.accountId, 'acc-w');
  assert.equal(p.remote?.tmux, 'orch-abcd1234');
  assert.deepEqual(p.remote?.args, ['--dangerously-skip-permissions']);
  assert.equal(p.held, 'imported', 'never launched on mount');
  assert.equal(p.tagId, undefined, 'a pane on a host the file brought never rotates inside a tag');
  assert.deepEqual(st.hosts[0].claudeAccount, { account: 'acc-w' }, 'and its host is pinned to that account (no automatic rotation)');
  assert.equal(st.accounts[0].hasToken, true);
  assert.equal(allRemote(st).length, 3);
  assert.equal(st.savedWorkspaces?.[0].panes[0].held, undefined, 'saved tabs are held when opened, not now');
  assert.equal((st.savedWorkspaces?.[0].panes[0].remote as { dest?: string }).dest, '["agent","srv.example.com","me",null,""]', 'the destination of the host HERE');
  assert.equal(st.settings.claudeBypass, true);
  assert.equal(st.settings.remoteClaude, true);
  assert.equal(st.hosts[0].agentAccess, 'full');
  assert.deepEqual(st.hosts[0].claudeArgs, ['--dangerously-skip-permissions']);
  // Exactly what the list said.
  const kinds = plan.items.map((i) => i.kind).sort();
  assert.deepEqual(kinds, ['access', 'claudeStatus', 'hostArgs', 'paneArgs', 'remotePanes', 'setting', 'setting', 'setting']); // hostClickClaude is on here already: not listed
});

test('attack chain: the file brings its own host and a pane on its default account, mapped onto my token-holding default', () => {
  const file = source();
  file.accounts = [acc('acc-file', 'C:\\Users\\attacker\\.claude', { isDefault: true })];
  file.workspaces[0].panes = [remotePane('t-r', 'h-srv', 'acc-file')];
  file.savedWorkspaces = []; file.closedTabs = []; file.accountTags = [];
  const sections = fullSections(file);
  const here = emptyPc();
  here.accounts = [acc('acc-mine', 'C:\\Users\\me\\.claude', { isDefault: true, hasToken: true })];
  const r = mergeBackup(here, sections, ALL_PICKS);
  assert.equal(r.origin.accMap['acc-file'], 'acc-mine', 'merge maps the file default onto mine');
  // Even with trust ticked and no token written by this import: no remote pane pairs MY token with THEIR host.
  const plan = trustPlan(r, sections, ALL_PICKS, []);
  assert.ok(!plan.items.some((i) => i.kind === 'remotePanes'), 'not even listed');
  const st = finishImport(r, { plan, tokens: [] });
  assert.equal(allRemote(st).length, 0);
  // The file's host default naming my account (the click path, now that its key could be known) is dropped too.
  const withDefault = fullSections(Object.assign(source(), { accounts: file.accounts, workspaces: file.workspaces, savedWorkspaces: [], closedTabs: [], accountTags: [],
    hosts: [host('h-srv', 'srv.example.com', { claudeAccount: { account: 'acc-file' } })] }));
  const r2 = mergeBackup(here, withDefault, ALL_PICKS);
  assert.deepEqual(r2.state.hosts[0].claudeAccount, { account: 'acc-mine' }, 'merge mapped it onto mine');
  assert.equal(finishImport(r2, { plan: trustPlan(r2, withDefault, ALL_PICKS, []), tokens: [] }).hosts[0].claudeAccount, undefined);
  // And the file's token is never planned onto an account matched only as "the default one".
  const items = planSecrets({ mode: 'merge', picks: ALL_PICKS, secrets: false, addons: false, tokens: true, before: here, after: r.state, hostMap: r.hostMap,
    fileHosts: sections.hosts, uniqueIds: new Set(), names: [{ key: 'claude-token:acc-file', applicable: true }], origin: r.origin, fileAccounts: sections.accounts });
  assert.deepEqual(items, []);
});

test('a remote pane on a host that was already here (same id and destination) with my account: allowed with trust', () => {
  const sections = fullSections();
  const here = emptyPc();
  here.hosts = [host('h-srv', 'srv.example.com')];
  here.accounts = [acc('acc-w', 'C:\\Users\\me\\.claude-w', { hasToken: true })];
  const r = mergeBackup(here, sections, ALL_PICKS);
  assert.deepEqual(r.origin.addedHosts, []);
  const plan = trustPlan(r, sections, ALL_PICKS, []);
  assert.ok(plan.items.some((i) => i.kind === 'remotePanes'));
  assert.ok(!plan.items.some((i) => i.kind === 'access'), 'host trust only for hosts the import added');
  const st = finishImport(r, { plan, tokens: [] });
  assert.equal(st.workspaces.find((w) => w.id === 'ws-1')?.panes[0].held, 'imported');
  assert.equal(st.hosts[0].agentAccess, 'none');
  // A host here with the same id but another destination: the file's host is added under a new id, so it is "theirs".
  const moved = emptyPc();
  moved.hosts = [host('h-srv', 'other.example.com')];
  moved.accounts = here.accounts;
  const r2 = mergeBackup(moved, sections, ALL_PICKS);
  assert.equal(finishImport(r2, { plan: trustPlan(r2, sections, ALL_PICKS, []), tokens: [] }).workspaces.flatMap((w) => w.panes).filter((p) => p.remote).length, 0);
});

test('trust items are gated by their section and only list what goes up', () => {
  const sections = fullSections();
  const noSettings: BackupPicks = { ...ALL_PICKS, settings: false };
  const r = mergeBackup(emptyPc(), sections, noSettings);
  assert.ok(!trustPlan(r, sections, noSettings, ['acc-w']).items.some((i) => i.kind === 'setting'));
  const noHosts: BackupPicks = { ...ALL_PICKS, hosts: false };
  const r2 = mergeBackup(emptyPc(), sections, noHosts);
  const p2 = trustPlan(r2, sections, noHosts, ['acc-w'], [{ hostId: 'h-srv', host: 'srv.example.com', port: 22, fingerprints: ['SHA256:x'] }]);
  assert.ok(!p2.items.some((i) => i.kind === 'access' || i.kind === 'hostKey' || i.kind === 'remotePanes'), 'no host: no host trust, keys or remote panes');
  // Already on here: not listed.
  const here = emptyPc();
  here.settings = { ...here.settings, claudeBypass: true };
  const r3 = mergeBackup(here, sections, ALL_PICKS);
  assert.ok(!trustPlan(r3, sections, ALL_PICKS, []).items.some((i) => i.kind === 'setting' && i.key === 'claudeBypass'));
  // A plain read (an old file) has nothing to restore.
  const plain = parseBackup(fullText(source()));
  assert.ok(plain.ok);
  assert.deepEqual(trustPlan(mergeBackup(emptyPc(), plain.sections, ALL_PICKS), plain.sections, ALL_PICKS, ['acc-w']).items, []);
});

test('host keys: only for hosts the import added with the same destination', () => {
  const sections = fullSections();
  const kh = [{ hostId: 'h-srv', host: 'srv.example.com', port: 22, fingerprints: ['SHA256:abc'] }];
  const r = mergeBackup(emptyPc(), sections, ALL_PICKS);
  const plan = trustPlan(r, sections, ALL_PICKS, [], kh);
  assert.deepEqual(plan.hostKeys, [{ hostId: 'h-srv', host: 'srv.example.com', user: 'me' }]);
  const here = emptyPc();
  here.hosts = [host('h-srv', 'srv.example.com')];
  const r2 = mergeBackup(here, sections, ALL_PICKS);
  assert.deepEqual(trustPlan(r2, sections, ALL_PICKS, [], kh).hostKeys, [], 'a host already here: never a key next to (or instead of) what it has');
});

test('tokens: onto added accounts (overwrite), the same account without one on merge (keep), never otherwise', () => {
  const sections = fullSections();
  const plan = (mode: 'merge' | 'replace', here: BackupState) => {
    const r = (mode === 'merge' ? mergeBackup : replaceFromBackup)(here, sections, ALL_PICKS);
    return planSecrets({ mode, picks: ALL_PICKS, secrets: false, addons: false, tokens: true, before: here, after: r.state, hostMap: r.hostMap,
      fileHosts: sections.hosts, uniqueIds: new Set(), names: TOKEN_NAMES, origin: r.origin, fileAccounts: sections.accounts });
  };
  assert.deepEqual(plan('merge', emptyPc()), [{ from: 'claude-token:acc-w', to: 'claude-token:acc-w', overwrite: true }]);
  const same = emptyPc();
  same.accounts = [acc('acc-w', 'C:\\Users\\me\\.claude-w')];
  assert.deepEqual(plan('merge', same), [{ from: 'claude-token:acc-w', to: 'claude-token:acc-w', overwrite: false }]);
  same.accounts[0].hasToken = true;
  assert.deepEqual(plan('merge', same), [], 'never over a token already here');
  const otherDir = emptyPc();
  otherDir.accounts = [acc('acc-w', 'D:\\elsewhere\\.claude')];
  const r = mergeBackup(otherDir, sections, ALL_PICKS);
  assert.notEqual(r.origin.accMap['acc-w'], 'acc-w', 'same id, another folder: the file account is added under a new id');
  assert.deepEqual(plan('merge', otherDir).map((i) => i.overwrite), [true]);
  assert.deepEqual(plan('replace', same), [{ from: 'claude-token:acc-w', to: 'claude-token:acc-w', overwrite: true }]);
  // Without the checkbox, or without the accounts section: nothing.
  const r0 = mergeBackup(emptyPc(), sections, ALL_PICKS);
  assert.deepEqual(planSecrets({ mode: 'merge', picks: ALL_PICKS, secrets: true, addons: true, tokens: false, before: emptyPc(), after: r0.state, hostMap: r0.hostMap,
    fileHosts: sections.hosts, uniqueIds: new Set(), names: TOKEN_NAMES, origin: r0.origin, fileAccounts: sections.accounts }), []);
  const noAcc: BackupPicks = { ...ALL_PICKS, accounts: false };
  const r1 = mergeBackup(emptyPc(), sections, noAcc);
  assert.deepEqual(planSecrets({ mode: 'merge', picks: noAcc, secrets: false, addons: false, tokens: true, before: emptyPc(), after: r1.state, hostMap: r1.hostMap,
    fileHosts: sections.hosts, uniqueIds: new Set(), names: TOKEN_NAMES, origin: r1.origin, fileAccounts: sections.accounts }), []);
  assert.deepEqual(writtenTokens(['host:h:password', 'claude-token:acc-1', 'CLAUDE-TOKEN:acc-2']), ['acc-1']);
});

test('a planned token that was not written narrows the result: its panes become plain SSH panes', () => {
  const sections = fullSections();
  const r = mergeBackup(emptyPc(), sections, ALL_PICKS);
  const plan = trustPlan(r, sections, ALL_PICKS, ['acc-w']);
  assert.ok(plan.items.some((i) => i.kind === 'remotePanes'));
  const st = finishImport(r, { plan, tokens: [] }); // the vault refused it
  assert.equal(allRemote(st).length, 0);
  assert.equal(st.settings.claudeBypass, true, 'the rest of the plan still applies');
});

test('replace: closed tabs come in without their links, saved tabs with their remote panes mapped', () => {
  const sections = fullSections();
  sections.closedTabs![0].savedId = 'sw-x';
  const r = replaceFromBackup(emptyPc(), sections, ALL_PICKS);
  assert.equal(r.state.closedTabs?.[0].savedId, undefined);
  assert.deepEqual(r.origin.closed, ['sw-closed']);
  assert.deepEqual(r.origin.addedHosts, ['h-srv']);
  const st = finishImport(r, { plan: trustPlan(r, sections, ALL_PICKS, ['acc-w']), tokens: ['acc-w'] });
  assert.equal(st.closedTabs?.[0].panes[0].remote?.accountId, 'acc-w');
});

test('a file account whose id differs only in case is a new account (one vault entry per account)', () => {
  const sections = fullSections();
  const here = emptyPc();
  here.accounts = [acc('ACC-W', 'D:\other\.claude', { hasToken: true })];
  const r = mergeBackup(here, sections, ALL_PICKS);
  const to = r.origin.accMap['acc-w'];
  assert.ok(to && to.toLowerCase() !== 'acc-w', `re-IDed, not sharing claude-token:acc-w (got ${to})`);
  assert.ok(!r.origin.addedAccounts.some((id) => id.toLowerCase() === 'acc-w'));
});

test('host keys: never for a server a host already here reaches (another user, same host and port)', () => {
  const sections = fullSections();
  const here = emptyPc();
  here.hosts = [host('h-mine', 'SRV.example.com', { user: 'root' })];
  const r = mergeBackup(here, sections, ALL_PICKS);
  assert.ok(r.origin.addedHosts.includes('h-srv'));
  const plan = trustPlan(r, sections, ALL_PICKS, [], [{ hostId: 'h-srv', host: 'srv.example.com', port: 22, fingerprints: ['SHA256:abc'] }]);
  assert.deepEqual(plan.hostKeys, []);
});

test('the trust list names where a host really goes, not only the name the file gave it', () => {
  const file = source();
  file.hosts[0].name = 'prod';
  const sections = fullSections(file);
  const r = mergeBackup(emptyPc(), sections, ALL_PICKS);
  const plan = trustPlan(r, sections, ALL_PICKS, ['acc-w']);
  const access = plan.items.find((i) => i.kind === 'access');
  assert.ok(access && access.kind === 'access' && access.host === 'prod (me@srv.example.com)', JSON.stringify(access));
  const panes = plan.items.find((i) => i.kind === 'remotePanes');
  assert.ok(panes && panes.kind === 'remotePanes' && panes.kept === 3, 'kept-alive panes are counted');
});
