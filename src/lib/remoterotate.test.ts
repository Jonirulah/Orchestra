import { test } from 'node:test';
import assert from 'node:assert/strict';
import { panesToMove, remoteBusy, remoteIdle, rotateScope, SETTLE_MS, sharedAccount } from './remoterotate.ts';
import type { Pane } from './model.ts';

const SID = '1b4e28ba-2fa1-41d2-883f-0016d3cca427';

const rc = (id: string, ref: string, extra: Partial<Pane> = {}): Pane => ({
  id, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'ssh', icon: 'bot', title: id, ref,
  spec: { program: 'ssh', args: [] }, remote: { accountId: 'acc-a', cwd: '~', sessionId: SID }, ...extra,
});

test('panesToMove: only the pane, unless its host shares one account; then every remote Claude pane of that host', () => {
  const p1 = rc('p1', 'h1');
  const p2 = rc('p2', 'h1');
  const shell = { ...rc('s', 'h1'), remote: undefined, icon: 'server' };
  const other = rc('p3', 'h2');
  const local: Pane = { ...rc('l', 'acc-a'), kind: 'agent', remote: undefined };
  const all = [shell, p2, other, p1, local];
  assert.deepEqual(panesToMove(all, p1, false).map((p) => p.id), ['p1']);
  assert.deepEqual(panesToMove(all, p1, true).map((p) => p.id), ['p1', 'p2'], 'the pane first, never a shell, another host or a local pane');
});

test('sharedAccount: the first open remote Claude pane of the host whose account can launch, with its tag', () => {
  const a = rc('p1', 'h1', { remote: { accountId: 'gone', cwd: '~', sessionId: SID } });
  const b = rc('p2', 'h1', { remote: { accountId: 'acc-b', cwd: '~', sessionId: SID }, tagId: 'tag-1' });
  const c = rc('p3', 'h2', { remote: { accountId: 'acc-c', cwd: '~', sessionId: SID } });
  const ok = (id: string) => id !== 'gone';
  assert.deepEqual(sharedAccount([a, b, c], 'h1', ok), { accountId: 'acc-b', tagId: 'tag-1' });
  assert.deepEqual(sharedAccount([c], 'h2', ok), { accountId: 'acc-c' });
  assert.equal(sharedAccount([a, c], 'h1', ok), undefined, 'an account that can no longer launch is not shared');
  assert.equal(sharedAccount([c], 'h1', ok), undefined);
});

test('remoteBusy: working, waiting, output still flowing or a draft', () => {
  const quiet = SETTLE_MS + 1;
  assert.equal(remoteBusy({ quietMs: quiet, draft: false }), false);
  assert.equal(remoteBusy({ status: 'idle', quietMs: quiet, draft: false }), false);
  assert.equal(remoteBusy({ status: 'busy', quietMs: quiet, draft: false }), true);
  assert.equal(remoteBusy({ status: 'waiting', quietMs: quiet, draft: false }), true);
  assert.equal(remoteBusy({ quietMs: SETTLE_MS - 1, draft: false }), true);
  assert.equal(remoteBusy({ quietMs: quiet, draft: true }), true);
});

test('remoteIdle: only when the host REPORTS Claude idle and the output has settled (silence alone is not idle)', () => {
  const quiet = SETTLE_MS;
  assert.equal(remoteIdle('idle', quiet), true);
  assert.equal(remoteIdle(undefined, 60_000), false, 'no status from the host: a stalled network looks quiet');
  assert.equal(remoteIdle('running', 60_000), false, 'status line only, no program status');
  assert.equal(remoteIdle('busy', 60_000), false);
  assert.equal(remoteIdle('waiting', 60_000), false);
  assert.equal(remoteIdle('idle', quiet - 1), false, 'output still flowing');
});

test('rotateScope: the pane tag, else the host default (tag inside it, one account never rotates), else the policy', () => {
  assert.deepEqual(rotateScope('t1', { account: 'acc-a' }), { kind: 'tag', tagId: 't1' }, 'the pane tag wins');
  assert.deepEqual(rotateScope(undefined, { tag: 't2' }), { kind: 'tag', tagId: 't2' });
  assert.deepEqual(rotateScope(undefined, { account: 'acc-a' }), { kind: 'pinned' });
  assert.deepEqual(rotateScope(undefined, undefined), { kind: 'policy' });
});

// ---------- settings and hosts: what never travels ----------

import { DEFAULTS, parseImport, clampSettings } from './settings.ts';
import { ALL_PICKS, buildBackup, mergeBackup, parseBackup, replaceFromBackup } from './backup.ts';
import type { BackupState } from './backup.ts';
import { emptyHost, exportHosts, normalizeHost } from './model.ts';
import type { Host } from './model.ts';

const bstate = (over: Partial<BackupState> = {}): BackupState => ({
  settings: { ...DEFAULTS }, hosts: [], accounts: [], sshOnlyAccounts: [], accountTags: [],
  customThemes: [], workspaces: [{ id: 'ws-1', name: 'Main', cols: [1], rows: [1], panes: [] }], activeId: 'ws-1', ignoredDirs: [], ...over,
});

test('remote rotation is off by default, never imported from a pasted JSON or a backup, never exported', () => {
  assert.equal(DEFAULTS.autoRotateRemote, false);
  assert.equal(clampSettings({}).autoRotateRemote, false);
  assert.equal(clampSettings({ autoRotateRemote: 'yes' }).autoRotateRemote, false);
  const r = parseImport(JSON.stringify({ autoRotateRemote: true, fontSize: 15 }), { ...DEFAULTS });
  assert.ok(r.ok && r.settings.autoRotateRemote === false && r.ignored.includes('autoRotateRemote'));
  // On here: a pasted JSON that brings it off does not turn it off either.
  const r2 = parseImport(JSON.stringify({ autoRotateRemote: false, fontSize: 15 }), { ...DEFAULTS, autoRotateRemote: true });
  assert.ok(r2.ok && r2.settings.autoRotateRemote === true);
  const file = buildBackup(bstate({ settings: { ...DEFAULTS, autoRotateRemote: true } }), { appVersion: 'x' });
  assert.ok(!('autoRotateRemote' in file.settings), 'not exported');
  const parsed = parseBackup(JSON.stringify({ ...file, settings: { ...file.settings, autoRotateRemote: true } }));
  assert.ok(parsed.ok);
  if (!parsed.ok) return;
  assert.equal(mergeBackup(bstate(), parsed.sections, ALL_PICKS).state.settings.autoRotateRemote, false);
  assert.equal(replaceFromBackup(bstate(), parsed.sections, ALL_PICKS).state.settings.autoRotateRemote, false);
});

test('claudeShared: only `true` is kept, and it never travels (backup or Export hosts)', () => {
  const h = (extra: Record<string, unknown>): Host => normalizeHost({ ...emptyHost(), id: 'h1', host: 'srv', ...extra } as Host);
  assert.equal(h({ claudeShared: true }).claudeShared, true);
  for (const bad of ['true', 1, false, {}]) assert.equal('claudeShared' in h({ claudeShared: bad }), false, String(bad));
  const shared = h({ claudeShared: true });
  assert.ok(!JSON.stringify(JSON.parse(exportHosts([shared]))).includes('claudeShared'), 'Export hosts never writes it');
  const file = buildBackup(bstate({ hosts: [shared] }), { appVersion: 'x' });
  assert.equal('claudeShared' in file.hosts[0], false, 'not exported');
  const parsed = parseBackup(JSON.stringify({ ...file, hosts: [{ ...file.hosts[0], claudeShared: true }] }));
  assert.ok(parsed.ok);
  if (!parsed.ok) return;
  assert.equal(parsed.sections.hosts[0].claudeShared, undefined, 'a hand-edited file cannot turn it on');
});

import { moveStep } from './remoterotate.ts';

test('moveStep: only a mounted, running pane is relaunched; a kept-alive one otherwise has its session ended', () => {
  assert.equal(moveStep({ mounted: true, running: true, kept: false }), 'relaunch');
  assert.equal(moveStep({ mounted: true, running: true, kept: true }), 'relaunch');
  assert.equal(moveStep({ mounted: true, running: false, kept: false }), 'account', 'an exited pane is not brought back');
  assert.equal(moveStep({ mounted: false, running: false, kept: false }), 'account');
  assert.equal(moveStep({ mounted: true, running: false, kept: true }), 'end', 'a dropped kept-alive pane: its session holds the old token');
  assert.equal(moveStep({ mounted: false, running: true, kept: true }), 'end');
});
