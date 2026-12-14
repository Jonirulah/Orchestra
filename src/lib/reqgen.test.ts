import { test } from 'node:test';
import assert from 'node:assert/strict';
import { requestGen } from './reqgen.ts';

test('only the newest request may write: a late answer for an earlier item is dropped', async () => {
  const g = requestGen();
  let shown = '';
  const open = async (item: string, answer: Promise<string>) => {
    const ticket = g.next();
    const r = await answer;
    if (g.isCurrent(ticket)) shown = r;
  };
  let slowDone!: (v: string) => void;
  const slow = new Promise<string>((ok) => { slowDone = ok; });
  const a = open('a', slow); // opened first, answers last
  await open('b', Promise.resolve('detail of b'));
  slowDone('detail of a');
  await a;
  assert.equal(shown, 'detail of b', 'the answer for "a" landed under "b"');
});

test('cancel: closing the item drops whatever is still in flight', async () => {
  const g = requestGen();
  const t = g.next();
  assert.equal(g.isCurrent(t), true);
  g.cancel();
  assert.equal(g.isCurrent(t), false);
  const t2 = g.next();
  assert.equal(g.isCurrent(t2), true);
  assert.notEqual(t2, t);
});
