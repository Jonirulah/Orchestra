import { test } from 'node:test';
import assert from 'node:assert/strict';
import { isQuickId, parseQuickTarget, pruneQuick, quickHostFor, referencedHostIds, withoutQuickRefs } from './quickhost.ts';
import { toSaved } from './savedws.ts';
import type { Host, Pane, Workspace } from './model.ts';

const pane = (id: string, ref?: string): Pane => ({ id, col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'ssh', icon: 'server', title: id, spec: { program: 'ssh', args: [] }, ...(ref ? { ref } : {}) });
const ws = (panes: Pane[]): Workspace => ({ id: 'w', name: 'W', cols: [1], rows: [1], panes });
let n = 0;
const nid = () => `q-${++n}`;

test('quick target: user@host:port; never an option, spaces or a bad port', () => {
  assert.deepEqual(parseQuickTarget('root@10.0.0.1:2222'), { host: '10.0.0.1', user: 'root', port: 2222 });
  assert.deepEqual(parseQuickTarget(' box '), { host: 'box' });
  for (const bad of ['-oProxyCommand=calc', 'root@-oProxyCommand=calc', '-l@host', 'a b', 'h:0', 'h:70000', '', '@h']) {
    assert.equal(parseQuickTarget(bad), null, bad);
  }
});

test('quick host: a new unsaved record with no secret or access; the same target reuses it; a saved host is never reused', () => {
  const a = quickHostFor('qa@127.0.0.1:2222', [], nid)!;
  assert.equal(a.reused, false);
  assert.ok(isQuickId(a.host.id));
  assert.deepEqual([a.host.name, a.host.host, a.host.user, a.host.port, a.host.authMethod, a.host.agentAccess], ['qa@127.0.0.1:2222', '127.0.0.1', 'qa', 2222, 'agent', 'none']);
  assert.equal(a.host.hasPassword, undefined);
  const again = quickHostFor('qa@127.0.0.1:2222', [a.host], nid)!;
  assert.equal(again.reused, true);
  assert.equal(again.host.id, a.host.id);
  assert.equal(quickHostFor('other@127.0.0.1:2222', [a.host], nid)!.reused, false, 'another user is another record');
  assert.equal(quickHostFor('-x', [a.host], nid), null);
});

test('a quick host lives while some pane points at it (any tab, in the background too)', () => {
  const q1 = { id: 'q-1' } as Host, q2 = { id: 'q-2' } as Host;
  const parked = { ...pane('p2', 'q-2'), parked: true };
  assert.deepEqual(pruneQuick([q1, q2], [ws([pane('p1', 'q-1')]), ws([parked])]).map((h) => h.id), ['q-1', 'q-2']);
  assert.deepEqual(pruneQuick([q1, q2], [ws([pane('p1', 'q-1')])]).map((h) => h.id), ['q-1']);
  assert.deepEqual(pruneQuick([q1, q2], []), []);
  assert.deepEqual([...referencedHostIds([ws([pane('a', 'h1'), pane('b')])])], ['h1']);
});

test('saved tabs and backups never point at a quick host: those panes become plain SSH panes', () => {
  const w = ws([pane('p1', 'q-1'), pane('p2', 'h1'), pane('p3', 'q-9')]);
  const quick = new Set(['q-1']);
  const out = withoutQuickRefs([w], (id) => quick.has(id));
  assert.deepEqual(out[0].panes.map((p) => p.ref), [undefined, 'h1', 'q-9'], 'only the live quick ones (a saved one keeps its q- id)');
  assert.equal(w.panes[0].ref, 'q-1', 'does not mutate');
  const saved = toSaved(out[0], { name: 'x' });
  assert.ok(!JSON.stringify(saved).includes('q-1'));
});
