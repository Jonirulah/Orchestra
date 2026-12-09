import { test } from 'node:test';
import assert from 'node:assert/strict';
import { FooterMonitors, LINGER_MS, footerCells, footerDemand, footerView, paneMachine, visiblePanes } from './panemetrics.ts';
import type { RmBackend, RmReq } from './remotemetrics.ts';
import type { PaneLike } from './panemetrics.ts';
import type { Host } from './model.ts';
import type { RemoteSnap } from './statusbar.ts';

const host = (id: string, h: string, extra: Partial<Host> = {}): Host => ({ id, name: h, tags: [], host: h, authMethod: 'agent', agentAccess: 'none', remoteMetrics: true, ...extra });
const H1 = host('h1', 'a.example.com', { user: 'root' });
const H2 = host('h2', 'b.example.com');
const OFF = host('h3', 'c.example.com', { remoteMetrics: undefined });
const HOSTS = [H1, H2, OFF];
const p = (id: string, kind: 'ssh' | 'shell' | 'agent', ref?: string, parked = false): PaneLike => ({ id, kind, ref, parked });
const ON = { enabled: true, covered: false };
const GB = 1024 ** 3;

// ---------- which machine ----------

test('paneMachine: local kinds are this computer, SSH panes the server only with remoteMetrics on', () => {
  assert.deepEqual(paneMachine(p('a', 'shell'), HOSTS, 3), { kind: 'local' });
  assert.deepEqual(paneMachine(p('a', 'agent', 'acc1'), HOSTS, 3), { kind: 'local' });
  const m = paneMachine(p('a', 'ssh', 'h1'), HOSTS, 4);
  assert.equal(m.kind, 'remote');
  assert.equal(m.kind === 'remote' && m.key, 'root@a.example.com:22|');
  assert.equal(m.kind === 'remote' && m.req.interval, 4);
  assert.deepEqual(paneMachine(p('a', 'ssh', 'h3'), HOSTS, 3), { kind: 'off', why: 'hostOff' });
  assert.deepEqual(paneMachine(p('a', 'ssh', 'cfg:myalias'), HOSTS, 3), { kind: 'off', why: 'sshConfig' });
  assert.deepEqual(paneMachine(p('a', 'ssh', 'gone'), HOSTS, 3), { kind: 'off', why: 'noHost' });
  assert.deepEqual(paneMachine(p('a', 'ssh'), HOSTS, 3), { kind: 'off', why: 'quick' });
});

// ---------- visibility ----------

test('visiblePanes: parked panes are hidden; a maximized pane hides the rest', () => {
  const ws = { panes: [p('a', 'shell'), p('b', 'ssh', 'h1'), p('c', 'shell', undefined, true)] };
  assert.deepEqual(visiblePanes(ws).map((x) => x.id), ['a', 'b']);
  assert.deepEqual(visiblePanes({ ...ws, maximizedId: 'b' }).map((x) => x.id), ['b']);
  // Same as the grid: a maximized id that isn't a visible pane shows nothing (so nothing is read).
  assert.deepEqual(visiblePanes({ ...ws, maximizedId: 'c' }).map((x) => x.id), []);
  assert.deepEqual(visiblePanes(null), []);
});

// ---------- demand ----------

test('footerDemand: one request per distinct server, however many panes show it', () => {
  const ws = { panes: [p('a', 'ssh', 'h1'), p('b', 'ssh', 'h1'), p('c', 'ssh', 'h2'), p('d', 'shell')] };
  const d = footerDemand(ws, HOSTS, {}, 3, ON);
  assert.equal(d.local, true);
  assert.deepEqual([...d.remote.keys()].sort(), ['@b.example.com:22|', 'root@a.example.com:22|']);
});

test('footerDemand: only visible, live panes count', () => {
  const ws = { panes: [p('a', 'ssh', 'h1'), p('b', 'ssh', 'h2', true), p('c', 'shell'), p('d', 'ssh', 'h3')] };
  const d = footerDemand(ws, HOSTS, { c: { state: 'exited' } }, 3, ON);
  assert.equal(d.local, false, 'an exited local pane does not keep the local reading');
  assert.deepEqual([...d.remote.keys()], ['root@a.example.com:22|'], 'parked panes and hosts with metrics off are not read');
  const max = footerDemand({ ...ws, maximizedId: 'c' }, HOSTS, {}, 3, ON);
  assert.equal(max.remote.size, 0, 'with a maximized local pane no server is read');
  assert.equal(max.local, true);
  const exited = footerDemand(ws, HOSTS, { a: { state: 'exited' } }, 3, ON);
  assert.equal(exited.remote.size, 0, 'an exited SSH pane does not keep its server monitor');
});

test('footerDemand: nothing when off or covered', () => {
  const ws = { panes: [p('a', 'ssh', 'h1'), p('c', 'shell')] };
  for (const o of [{ ...ON, enabled: false }, { ...ON, covered: true }]) {
    const d = footerDemand(ws, HOSTS, {}, 3, o);
    assert.equal(d.local, false);
    assert.equal(d.remote.size, 0);
  }
  assert.equal(footerDemand(null, HOSTS, {}, 3, ON).remote.size, 0);
});

// ---------- cells and view ----------

test('footerCells: CPU and RAM always, GPU and VRAM only with GPU data', () => {
  assert.deepEqual(footerCells(null), []);
  const c = footerCells({ cpu: 96.4, ramUsed: 8 * GB, ramTotal: 16 * GB, gpu: null });
  assert.deepEqual(c.map((x) => x.id), ['cpu', 'ram']);
  assert.equal(c[0].text, '96%');
  assert.equal(c[0].level, 'bad');
  assert.equal(c[1].text, '8.0 GB 50%');
  assert.equal(c[1].level, 'ok');
  const g = footerCells({ cpu: 5, ramUsed: GB, ramTotal: 4 * GB, gpu: { name: 'RTX', util: 88, vramUsed: 6 * GB, vramTotal: 12 * GB, top: [] } });
  assert.deepEqual(g.map((x) => x.id), ['cpu', 'ram', 'gpu', 'vram']);
  assert.equal(g[2].level, 'warn');
  assert.equal(g[3].text, '6.0 GB 50%');
  // VRAM without a known total: just the amount, no level.
  const nt = footerCells({ cpu: 5, ramUsed: GB, ramTotal: 4 * GB, gpu: { name: 'X', util: 1, vramUsed: 2 * GB, vramTotal: null, top: [] } });
  assert.equal(nt[3].text, '2.0 GB');
  assert.equal(nt[3].level, null);
  assert.equal(footerCells({ cpu: NaN, ramUsed: 0, ramTotal: 0 })[0].text, '0%');
});

const sample = { ready: true, cpu: 10, ramUsed: GB, ramTotal: 2 * GB, swapUsed: 0, swapTotal: 0, diskRead: 0, diskWrite: 0, netIn: 0, netOut: 0, uptime: 1, hostname: 'srv', cores: 2, load: 0.1 };
const LOCAL = { ready: true, cpu: 50, ramUsed: GB, ramTotal: 2 * GB };

test('footerView: a server pane never shows local numbers while its monitor has no data', () => {
  const m = paneMachine(p('a', 'ssh', 'h1'), HOSTS, 3);
  for (const snap of [null, { state: 'connecting' }, { state: 'none' }, { state: 'ok' }] as (RemoteSnap | null)[]) {
    assert.deepEqual(footerView(m, false, LOCAL, snap), { kind: 'wait' });
  }
  assert.deepEqual(footerView(m, false, LOCAL, { state: 'ok', sample: { ...sample, ready: false, cpu: 0 } }), { kind: 'wait' }, 'no fake 0 % right after connecting');
  assert.deepEqual(footerView(m, false, LOCAL, { state: 'stale', sample }), { kind: 'stale' });
  assert.deepEqual(footerView(m, false, LOCAL, { state: 'unavailable', kind: 'auth', reason: 'needs interactive login' }), { kind: 'fail', failKind: 'auth', reason: 'needs interactive login' });
  const v = footerView(m, false, LOCAL, { state: 'ok', sample });
  assert.equal(v.kind === 'data' && v.source, 'remote');
  assert.equal(v.kind === 'data' && v.cells[0].text, '10%');
  assert.equal(v.kind === 'data' && v.host, 'srv');
});

test('footerView: local, off and exited panes', () => {
  assert.deepEqual(footerView({ kind: 'local' }, false, null, null), { kind: 'wait' });
  assert.deepEqual(footerView({ kind: 'local' }, false, { ...LOCAL, ready: false, cpu: 0 }, null), { kind: 'wait' }, 'no fake 0 % on the first reading');
  const v = footerView({ kind: 'local' }, false, LOCAL, { state: 'ok', sample });
  assert.equal(v.kind === 'data' && v.source, 'local');
  assert.equal(v.kind === 'data' && v.cells[0].text, '50%');
  assert.deepEqual(footerView({ kind: 'off', why: 'sshConfig' }, false, LOCAL, null), { kind: 'off', why: 'sshConfig' });
  assert.deepEqual(footerView({ kind: 'local' }, true, LOCAL, null), { kind: 'exited' });
});

// ---------- footer monitors ----------

/** Records calls in the order they reach the backend. `slowStart` delays each start's answer (a stop must still wait for it). */
class Fake implements RmBackend {
  log: string[] = [];
  refs = new Map<string, number>();
  slowStart: number;
  reject: boolean;
  constructor(slowStart = 0, reject = false) { this.slowStart = slowStart; this.reject = reject; }
  async start(r: RmReq): Promise<string> {
    const k = `${r.user ?? ''}@${r.host}:${r.port}|${r.jump ?? ''}`;
    this.log.push(`start ${k} ${r.interval}`);
    if (this.slowStart) await new Promise((res) => setTimeout(res, this.slowStart));
    if (this.reject) throw new Error('invalid host');
    this.refs.set(k, (this.refs.get(k) ?? 0) + 1);
    return k;
  }
  /** Like remote_metrics.rs: a stop with no reference is a no-op (saturating), so one that overtakes its start leaks the start. */
  stop(k: string): void { this.log.push(`stop ${k}`); this.refs.set(k, Math.max(0, (this.refs.get(k) ?? 0) - 1)); }
}
const flush = () => new Promise((r) => setTimeout(r, 30));
const K1 = 'root@a.example.com:22|';
const want = (interval = 3, ...ids: string[]) => footerDemand({ panes: ids.map((id) => p(id, 'ssh', id === 'x2' ? 'h2' : 'h1')) }, HOSTS, {}, interval, ON).remote;
const none = new Map<string, RmReq>();
const never = () => false;

test('FooterMonitors: one start per server; it lingers before the stop', async () => {
  const be = new Fake();
  const c = new FooterMonitors(be, 1000);
  assert.deepEqual(c.sync(0, want(3, 'x1', 'y1'), new Set([K1]), never).started, [K1]);
  assert.deepEqual(c.sync(10, want(3, 'x1'), new Set([K1]), never).started, [], 'the same server again does nothing');
  assert.deepEqual(c.sync(20, none, new Set([K1]), never).stopped, [], 'off screen: kept for the linger');
  assert.deepEqual(c.keys(), [K1], 'still polled while it lingers');
  assert.deepEqual(c.sync(500, want(3, 'x1'), new Set([K1]), never).started, [], 'back on screen within the linger: no reconnect');
  c.sync(600, none, new Set([K1]), never);
  assert.deepEqual(c.sync(1599, none, new Set([K1]), never).stopped, []);
  assert.deepEqual(c.sync(1600, none, new Set([K1]), never).stopped, [K1]);
  c.sync(1700, want(3, 'x1'), new Set([K1]), never);
  assert.deepEqual(c.sync(1701, none, new Set(), never).stopped, [K1], 'no live pane left (closed, host off): no linger');
  await flush();
  assert.deepEqual(be.log, [`start ${K1} 3`, `stop ${K1}`, `start ${K1} 3`, `stop ${K1}`]);
  assert.equal(be.refs.get(K1), 0);
  assert.equal(LINGER_MS, 60_000);
});

test('FooterMonitors: a failed server is never released while its host has a live pane (no retry per tab switch)', async () => {
  const be = new Fake();
  const c = new FooterMonitors(be, 1000);
  const failed = (k: string) => k === K1;
  let t = 0;
  for (let i = 0; i < 20; i++) {
    c.sync(t, want(3, 'x1'), new Set([K1]), failed);
    t += 5000;
    c.sync(t, none, new Set([K1]), failed); // tab switched away, long past the linger
    t += 5000;
    c.sync(t, none, new Set([K1]), failed);
  }
  await flush();
  assert.deepEqual(be.log, [`start ${K1} 3`], 'one attempt, no stop');
  // Its last pane closed: released at once, so a pane opened again gets a fresh attempt (Rust retries on its first reference).
  assert.deepEqual(c.sync(t, none, new Set(), failed).stopped, [K1]);
});

test('FooterMonitors: a stop never overtakes its start, and an interval change restarts then releases', async () => {
  const be = new Fake(20);
  const c = new FooterMonitors(be, 0);
  c.sync(0, want(3, 'x1'), new Set([K1]), never);
  c.sync(1, none, new Set([K1]), never); // released at once (linger 0) while the start is still in flight
  c.sync(2, want(5, 'x1'), new Set([K1]), never);
  c.sync(3, want(6, 'x1'), new Set([K1]), never);
  await new Promise((r) => setTimeout(r, 150));
  assert.deepEqual(be.log, [`start ${K1} 3`, `stop ${K1}`, `start ${K1} 5`, `start ${K1} 6`, `stop ${K1}`]);
  assert.equal(be.refs.get(K1), 1, 'exactly one reference left');
  c.stopAll();
  await flush();
  assert.equal(be.refs.get(K1), 0);
  assert.deepEqual(c.keys(), []);
});

test('FooterMonitors: a refused start is reported, and no stop is sent for it (it would take the status bar\'s reference)', async () => {
  const be = new Fake(0, true);
  const c = new FooterMonitors(be, 0);
  c.sync(0, want(3, 'x1'), new Set([K1]), never);
  await flush();
  assert.equal(c.startError(K1), 'invalid host');
  c.sync(1, want(5, 'x1'), new Set([K1]), never); // interval change: start (refused again) + stop
  c.stopAll();
  await flush();
  assert.deepEqual(be.log, [`start ${K1} 3`, `start ${K1} 5`]);
});
