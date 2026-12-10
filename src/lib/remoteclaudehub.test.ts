import { test } from 'node:test';
import assert from 'node:assert/strict';
import { BAR_ONLY_TTL_SEC, CARD_MIN_GAP_MS, RemoteClaudeHub, claudeStatusHost, mergeQuota, remotePaneAccount } from './remoteclaudehub.ts';
import type { HubDeps } from './remoteclaudehub.ts';
import { PROBE_REPLY, PROBE_REPLY_KEYS, cleanCard } from './remoteclaude.ts';
import type { RemoteCard } from './remoteclaude.ts';
import type { Host, Pane } from './model.ts';
import { exportHosts, normalizeHost } from './model.ts';
import { DEFAULTS } from './settings.ts';
import type { BackupState } from './backup.ts';
import { buildBackup, parseBackup, serializeBackup } from './backup.ts';

const b64 = (s: string) => Buffer.from(s, 'utf8').toString('base64');
const b64url = (s: string) => Buffer.from(s, 'utf8').toString('base64url');
const SID = '0f5a2c3e-1b2d-4c5e-8f90-123456789abc';
const SID2 = '11111111-2222-4333-8444-555555555555';
const host = (id: string, extra: Partial<Host> = {}): Host => ({ id, name: `srv-${id}`, tags: [], host: `${id}.example`, authMethod: 'agent', agentAccess: 'none', claudeStatus: true, ...extra });
const pane = (id: string, ref: string, kind: Pane['kind'] = 'ssh', env?: Record<string, string>): Pane =>
  ({ id, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind, icon: 'server', title: id, ref, spec: { program: 'ssh', args: [], ...(env ? { env } : {}) } });

function setup(opts: { hosts?: Host[]; panes?: Pane[]; accounts?: string[] } = {}) {
  const hosts = opts.hosts ?? [host('h1'), host('h2', { claudeStatus: undefined })];
  const panes = opts.panes ?? [pane('p1', 'h1'), pane('p2', 'h2'), pane('p3', 'cfg:alias'), pane('p4', 'h1', 'shell')];
  const writes: [string, string][] = [];
  const fetches: [string, string][] = [];
  let now = 1_000_000_000_000;
  let next: () => Promise<RemoteCard | null> = async () => null;
  const deps: HubDeps = {
    target: (id) => { const p = panes.find((x) => x.id === id); const h = claudeStatusHost(p, hosts); return p && h ? { pane: p, host: h } : undefined; },
    claudeAccountIds: () => opts.accounts ?? ['acc1'],
    write: (id, d) => writes.push([id, d]),
    fetchCard: (h, sid) => { fetches.push([h.id, sid]); return next(); },
    nowMs: () => now,
  };
  const hub = new RemoteClaudeHub(deps);
  return { hub, writes, fetches, tick: (ms: number) => { now += ms; }, setFetch: (f: () => Promise<RemoteCard | null>) => { next = f; } };
}

const BAR = (extra: object = {}) => `${b64(JSON.stringify({ session_id: SID, model: { display_name: 'Opus 5.5' }, context_window: { used_percentage: 10, context_window_size: 200000 },
  rate_limits: { five_hour: { used_percentage: 30, resets_at: 1_900_000_000 } }, ...extra }))};main`;

test('only SSH panes of a saved host with the setting on take part', () => {
  const H = [host('h1'), host('h2', { claudeStatus: undefined })];
  assert.equal(claudeStatusHost(pane('a', 'h1'), H)?.id, 'h1');
  assert.equal(claudeStatusHost(pane('a', 'h2'), H), undefined, 'setting off');
  assert.equal(claudeStatusHost(pane('a', 'cfg:h1'), H), undefined, '~/.ssh/config alias');
  assert.equal(claudeStatusHost(pane('a', 'h1', 'shell'), H), undefined, 'a local shell');
  assert.equal(claudeStatusHost(undefined, H), undefined);
});

test('the account is only an explicit ORCHESTRA_ACCOUNT of a known Claude account, never the host id', () => {
  assert.equal(remotePaneAccount(pane('a', 'acc1'), ['acc1']), null, 'pane.ref is the host on SSH panes');
  assert.equal(remotePaneAccount(pane('a', 'h1', 'ssh', { ORCHESTRA_ACCOUNT: 'acc1' }), ['acc1']), 'acc1');
  assert.equal(remotePaneAccount(pane('a', 'h1', 'ssh', { ORCHESTRA_ACCOUNT: 'ghost' }), ['acc1']), null);
});

test('a remote Claude pane (account token) reports to the account it was opened with, and only a known one', () => {
  const rc = (accountId: string, env?: Record<string, string>): Pane =>
    ({ ...pane('rc', 'h1', 'ssh', env), remote: { accountId, cwd: '~', sessionId: SID } });
  assert.equal(remotePaneAccount(rc('acc1'), ['acc1', 'acc2']), 'acc1');
  // Plant: an ORCHESTRA_ACCOUNT in the spec must not move a token pane's quota to another account.
  assert.equal(remotePaneAccount(rc('acc1', { ORCHESTRA_ACCOUNT: 'acc2' }), ['acc1', 'acc2']), 'acc1');
  assert.equal(remotePaneAccount(rc('gone'), ['acc1']), null, 'a deleted account is nobody');
  // A kept-alive session born with another account: its usage is that account's, not the one the pane was opened with.
  const kept: Pane = { ...rc('acc1'), remote: { accountId: 'acc1', cwd: '~', sessionId: SID, tmux: 'orch-ab12cd34', liveAccountId: 'acc2' } };
  assert.equal(remotePaneAccount(kept, ['acc1', 'acc2']), 'acc2');
  assert.equal(remotePaneAccount({ ...kept, remote: { ...kept.remote!, liveAccountId: 'gone' } }, ['acc1', 'acc2']), null);
});

test('probe: answered once per window, only on opted-in panes, with win32-input keys unless ConPTY said otherwise', () => {
  const { hub, writes, tick } = setup();
  hub.status('p1', '?', true);
  hub.status('p1', '?', true);
  assert.deepEqual(writes, [['p1', PROBE_REPLY_KEYS]], 'a second probe in the window is not answered');
  tick(6000);
  hub.status('p1', '?', false);
  assert.deepEqual(writes[1], ['p1', PROBE_REPLY], 'raw reply when the input is not in win32 mode');
  for (const p of ['p2', 'p3', 'p4', 'nope']) hub.status(p, '?', true);
  assert.equal(writes.length, 2, 'never on panes without the setting');
  hub.status('p1', '?x', true);
  assert.equal(writes.length, 2, 'only the exact probe');
  // Claude leaving does not reset the limit: `clear` + probe pairs in a file get one answer per window, not one per pair.
  tick(6000);
  hub.status('p1', '?', true);
  hub.status('p1', 'state=clear', true);
  hub.status('p1', '?', true);
  assert.equal(writes.length, 3);
  // A relaunch of the pane's process does.
  hub.forget('p1');
  hub.status('p1', '?', true);
  assert.equal(writes.length, 4);
});

test('status and bar build the row; a sequence only touches its own pane', () => {
  const { hub } = setup({ panes: [pane('p1', 'h1'), pane('p5', 'h1')] });
  hub.status('p1', `state=working:app=claude-code:title=${b64url('Tests')}`, true);
  hub.bar('p1', BAR());
  const rows = hub.rows(['p1', 'p5']);
  assert.equal(rows.length, 1, 'p5 said nothing');
  assert.equal(rows[0].paneId, 'p1');
  assert.equal(rows[0].status, 'busy');
  assert.equal(rows[0].title, 'Tests');
  assert.equal(rows[0].remote?.host, 'srv-h1');
  assert.equal(rows[0].remote?.branch, 'main');
  hub.status('p1', 'state=clear', true);
  assert.deepEqual(hub.rows(['p1', 'p5']), [], 'clear (Claude exited) removes the row');
});

test('rows: not running, setting turned off, or stale bar-only rows are dropped', () => {
  const hosts = [host('h1')];
  const { hub, tick } = setup({ hosts, panes: [pane('p1', 'h1'), pane('p6', 'h1')] });
  hub.status('p1', 'state=idle:app=claude-code', true);
  hub.bar('p6', BAR());
  assert.equal(hub.rows(['p1', 'p6']).length, 2);
  assert.equal(hub.rows(['p6']).length, 1, 'p1 exited');
  assert.equal(hub.rows(['p1', 'p6']).length, 1, 'and stays forgotten');
  tick((BAR_ONLY_TTL_SEC + 1) * 1000);
  assert.equal(hub.rows(['p6']).length, 0, 'bar-only rows expire: no clear will ever come');
  hub.status('p1', 'state=idle:app=claude-code', true);
  hosts[0].claudeStatus = undefined;
  assert.equal(hub.rows(['p1']).length, 0, 'the user turned it off');
});

test('quota: only for a pane with an Orchestra account, in memory, newest wins over the file', () => {
  const { hub } = setup({ panes: [pane('p1', 'h1'), pane('p7', 'h1', 'ssh', { ORCHESTRA_ACCOUNT: 'acc1' })] });
  assert.equal(hub.bar('p1', BAR()), null, 'no account: nobody\'s quota');
  assert.equal(hub.remoteQuota('acc1'), undefined);
  assert.equal(hub.bar('p7', BAR()), 'acc1');
  const rq = hub.remoteQuota('acc1')!;
  assert.deepEqual(rq.fiveHour, { used: 30, resetsAt: 1_900_000_000 });
  assert.equal(hub.bar('p7', `${b64(JSON.stringify({ session_id: SID }))};x`), null, 'no rate_limits: nothing to record');
  // Merge with the file: newer wins, the other fields of the file stay.
  const file = { fiveHour: { used: 5, resetsAt: 1 }, sevenDay: { used: 50, resetsAt: 2 }, at: rq.at - 10, limits: [] };
  assert.deepEqual(mergeQuota(file, rq), { ...file, fiveHour: rq.fiveHour, at: rq.at });
  assert.equal(mergeQuota({ ...file, at: rq.at + 1 }, rq)?.fiveHour?.used, 5, 'an older remote value never replaces a newer file');
  assert.equal(mergeQuota(file, undefined), file);
});

test('card: read on demand, throttled, one at a time, never retried after a host key or login failure', async () => {
  const { hub, fetches, tick, setFetch } = setup();
  await hub.wantCard('p1');
  assert.equal(fetches.length, 0, 'no session id yet: nothing to read');
  hub.status('p1', 'state=working:app=claude-code', true);
  await hub.wantCard('p1');
  assert.equal(fetches.length, 0, 'still no session: it only comes from the status line');
  hub.bar('p1', BAR());
  let release!: () => void;
  setFetch(() => new Promise((ok) => { release = () => ok({ title: 'From transcript', ctxTokens: 5, cacheTtl: 3600, todos: [] }); }));
  const first = hub.wantCard('p1');
  void hub.wantCard('p1');
  assert.equal(fetches.length, 1, 'one in flight');
  release();
  await first;
  assert.equal(hub.rows(['p1'])[0].title, 'From transcript');
  await hub.wantCard('p1');
  assert.equal(fetches.length, 1, 'throttled');
  tick(CARD_MIN_GAP_MS);
  setFetch(async () => { throw new Error('auth'); });
  await hub.wantCard('p1');
  tick(CARD_MIN_GAP_MS * 10);
  await hub.wantCard('p1');
  assert.equal(fetches.length, 2, 'a login failure blocks the host');
  hub.unblock('h1');
  setFetch(async () => null);
  await hub.wantCard('p1');
  assert.equal(fetches.length, 3);
  // Another session in the same pane: the old card is not shown for it.
  hub.bar('p1', BAR({ session_id: SID2 }));
  assert.equal(hub.rows(['p1'])[0].title, undefined);
});

test('cleanCard: shape checked, texts cleaned, garbage dropped', () => {
  assert.equal(cleanCard(null), null);
  assert.equal(cleanCard([1]), null);
  const c = cleanCard({ title: 'T\x1b[31m', current: 5, ctxTokens: -1, cacheTtl: 300, lastRequestAt: 'x', todos: [{ content: 'a', status: 'in_progress', activeForm: 'A' }, { content: 'b', status: 'evil' }, 'x'] })!;
  assert.equal(c.title, 'T [31m');
  assert.equal(c.current, undefined);
  assert.equal(c.ctxTokens, 0);
  assert.equal(c.cacheTtl, 300);
  assert.equal(c.lastRequestAt, undefined);
  assert.deepEqual(c.todos, [{ content: 'a', status: 'in_progress', activeForm: 'A' }]);
});

test('host setting: normalized; never exported, never imported switched on', () => {
  assert.equal(normalizeHost({ ...host('x'), claudeStatus: 'yes' as unknown as boolean }).claudeStatus, undefined);
  assert.equal(normalizeHost(host('x')).claudeStatus, true);
  const state = { settings: { ...DEFAULTS }, hosts: [host('h1')], accounts: [], customThemes: [], workspaces: [], activeId: undefined, ignoredDirs: [] } as unknown as BackupState;
  const text = serializeBackup(buildBackup(state, { appVersion: '0.1.0', now: new Date('2026-12-01T00:00:00Z') }));
  assert.ok(!text.includes('claudeStatus'), 'not in the backup');
  assert.ok(!exportHosts([host('h1')]).includes('claudeStatus'), 'not in the hosts export');
  // A hand-edited backup that carries it: dropped.
  const f = JSON.parse(text);
  f.hosts[0].claudeStatus = true;
  const back = parseBackup(JSON.stringify(f));
  assert.ok(back.ok);
  if (back.ok) assert.ok(!('claudeStatus' in back.sections.hosts[0]), 'an imported file never turns on probe answering');
});

test('review fixes: a status line printed while Claude leaves does not bring the row back', () => {
  const { hub, tick } = setup();
  hub.status('p1', 'state=working:app=claude-code', true);
  hub.status('p1', 'state=clear', true);
  hub.bar('p1', BAR());
  assert.equal(hub.rows(['p1']).length, 0);
  tick(6000);
  hub.bar('p1', BAR());
  assert.equal(hub.rows(['p1']).length, 1, 'later it is a new session (e.g. inside tmux, no 7501)');
});

test('saved remote quota: seeded at start (a newer report wins) and given back to be saved; a removed account drops it', () => {
  const hub = new RemoteClaudeHub({ target: () => undefined, claudeAccountIds: () => [], write: () => {}, fetchCard: async () => null, nowMs: () => 0 });
  hub.seedQuota({ a: { fiveHour: { used: 40, resetsAt: 2000 }, at: 100 }, b: { sevenDay: { used: 5, resetsAt: 9000 }, at: 50 } });
  assert.deepEqual(hub.remoteQuota('a'), { fiveHour: { used: 40, resetsAt: 2000 }, at: 100 });
  hub.seedQuota({ a: { fiveHour: { used: 1, resetsAt: 2000 }, at: 90 } });
  assert.equal(hub.remoteQuota('a')?.fiveHour?.used, 40, 'an older saved one never replaces a newer report');
  assert.deepEqual(Object.keys(hub.quotaSnapshot()).sort(), ['a', 'b']);
  hub.dropQuota('b');
  assert.equal(hub.remoteQuota('b'), undefined);
});

test('replaceQuota keeps only the given reports (accounts a restore dropped lose theirs), still never older than one here', () => {
  const hub = new RemoteClaudeHub({ target: () => undefined, claudeAccountIds: () => [], write: () => {}, fetchCard: async () => null, nowMs: () => 0 });
  hub.seedQuota({ a: { fiveHour: { used: 40, resetsAt: 2000 }, at: 100 }, gone: { fiveHour: { used: 5, resetsAt: 2000 }, at: 100 } });
  hub.replaceQuota({ a: { fiveHour: { used: 1, resetsAt: 2000 }, at: 90 } });
  assert.equal(hub.remoteQuota('gone'), undefined);
  assert.equal(hub.remoteQuota('a')?.fiveHour?.used, 40);
});
