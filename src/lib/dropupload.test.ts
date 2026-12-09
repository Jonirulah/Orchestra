import { test } from 'node:test';
import assert from 'node:assert/strict';
import { addDrop, cleanupJobs, dropDest, dropText, dropXferId, skippedNotices } from './dropupload.ts';
import type { PaneDrops } from './dropupload.ts';
import { normalizeHost } from './model.ts';
import type { Host } from './model.ts';

const host = (id: string, extra: Partial<Host> = {}): Host => normalizeHost({ id, name: id, host: `${id}.lan`, tags: [], authMethod: 'agent', agentAccess: 'none', ...extra });

test('typed text: every path quoted for a POSIX shell, with a trailing space', () => {
  assert.equal(dropText(['/home/u/.cache/orchestra-paste/drop-x/a.txt']), '/home/u/.cache/orchestra-paste/drop-x/a.txt ');
  assert.equal(dropText(["/h/a b's.txt", '/h/$(rm -rf ~).txt', '/h/`id`;x']), `'/h/a b'\\''s.txt' '/h/$(rm -rf ~).txt' '/h/\`id\`;x' `);
  assert.equal(dropText([]), '');
});

test('notices say what was not uploaded, with a short list of names', () => {
  const n = skippedNotices({ folders: ['src'], tooBig: ['a.iso', 'b.iso', 'c.iso', 'd.iso'], unreadable: [], overLimit: ['x'] });
  assert.equal(n.length, 3);
  assert.ok(n[0].includes('src'));
  assert.ok(n[1].includes('a.iso, b.iso, c.iso…') && n[1].includes('200'));
  assert.deepEqual(skippedNotices({ folders: [], tooBig: [], unreadable: [], overLimit: [] }), []);
});

test('cleanup: grouped per host; never to a host that changed destination or is gone; not while the session survives', () => {
  const h1 = host('h1'), h2 = host('h2', { tmux: true });
  const moved = host('h3');
  const drops = new Map<string, PaneDrops>([
    ['p1', { hostId: 'h1', dest: dropDest(h1), dirs: [{ dir: 'drop-a', files: [{ name: 'a', size: 1 }] }] }],
    ['p2', { hostId: 'h1', dest: dropDest(h1), dirs: [{ dir: 'drop-b', files: [] }] }],
    ['p3', { hostId: 'h3', dest: dropDest(moved), dirs: [{ dir: 'drop-c', files: [] }] }],
    ['p4', { hostId: 'gone', dest: 'x', dirs: [{ dir: 'drop-d', files: [] }] }],
    ['p5', { hostId: 'h2', dest: dropDest(h2), dirs: [{ dir: 'drop-e', files: [] }] }],
  ]);
  const now = new Map([['h1', h1], ['h2', h2], ['h3', { ...moved, host: 'elsewhere.lan' }]]);
  const jobs = cleanupJobs(['p1', 'p2', 'p3', 'p4', 'p5', 'p9'], drops, (id) => now.get(id), (pid) => pid === 'p5');
  assert.deepEqual(jobs, [{ hostId: 'h1', dirs: [{ dir: 'drop-a', files: [{ name: 'a', size: 1 }] }, { dir: 'drop-b', files: [] }] }]);
});

test('a pane that moved to another server starts a new list; transfer ids are safe', () => {
  const a = addDrop(undefined, 'h1', 'd1', { dir: 'x', files: [] });
  const b = addDrop(a, 'h1', 'd1', { dir: 'y', files: [] });
  assert.deepEqual(b.dirs.map((d) => d.dir), ['x', 'y']);
  assert.deepEqual(addDrop(b, 'h1', 'd2', { dir: 'z', files: [] }).dirs.map((d) => d.dir), ['z']);
  assert.match(dropXferId('t-ab/../c d', 3), /^[A-Za-z0-9_-]{1,64}$/);
});
