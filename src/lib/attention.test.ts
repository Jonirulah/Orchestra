import { describe, test } from 'node:test';
import assert from 'node:assert/strict';
import {
  MIN_WORK_MS, NOTIFY_GAP_MS, alertPlan, flashAction, hiddenDone, fmtSince, lookedAt, loudest, nextSeen, nextWaiting, notifyDue, paneMark, paneOrder, sameMarks,
  scanAttention, tabMarks, trackWaiting, transition, waitRows, waitingPerWs,
} from './attention.ts';
import type { AttentionCtx } from './attention.ts';

// Two tabs: A (a1, a2, a3 parked) and B (b1, b2).
const ws = [
  { id: 'A', panes: [{ id: 'a1' }, { id: 'a2' }, { id: 'a3', parked: true }] },
  { id: 'B', panes: [{ id: 'b1' }, { id: 'b2' }] },
];
const order = paneOrder(ws);

test('paneOrder walks tab by tab', () => {
  assert.deepEqual(order.map((o) => `${o.wsId}:${o.paneId}`), ['A:a1', 'A:a2', 'A:a3', 'B:b1', 'B:b2']);
});

test('nextWaiting: none waiting → null', () => {
  assert.equal(nextWaiting(order, new Set(), 'a1'), null);
});

test('nextWaiting: rotates among the waiting ones, crossing tabs and wrapping to the start', () => {
  const w = new Set(['a2', 'b2']);
  assert.equal(nextWaiting(order, w, 'a1'), 'a2');
  assert.equal(nextWaiting(order, w, 'a2'), 'b2'); // jumps tab
  assert.equal(nextWaiting(order, w, 'b2'), 'a2'); // back to the start
  assert.equal(nextWaiting(order, w, 'b1'), 'b2');
});

test('nextWaiting: includes the parked ones (background)', () => {
  assert.equal(nextWaiting(order, new Set(['a3']), 'a1'), 'a3');
});

test('nextWaiting: if the current one is the only one, it stays on it; without focus or unknown focus, the first one', () => {
  assert.equal(nextWaiting(order, new Set(['b1']), 'b1'), 'b1');
  assert.equal(nextWaiting(order, new Set(['b1', 'a2']), undefined), 'a2');
  assert.equal(nextWaiting(order, new Set(['b1', 'a2']), 'zzz'), 'a2');
});

test('nextWaiting: ignores ids that are waiting but no longer exist', () => {
  assert.equal(nextWaiting(order, new Set(['gone']), 'a1'), null);
});

test('waitingPerWs counts per tab', () => {
  assert.deepEqual(waitingPerWs(ws, new Set(['a2', 'a3', 'b2'])), { A: 2, B: 1 });
  assert.deepEqual(waitingPerWs(ws, new Set()), {});
});

test('waitRows: only the waiting ones, oldest first, with what they ask for', () => {
  const now = 100_000;
  const agents = [
    { paneId: 'a1', status: 'busy' },
    { paneId: 'a2', status: 'waiting', waitingFor: ' Bash: rm -rf build ' },
    { paneId: 'b2', status: 'waiting' },
    { paneId: 'gone', status: 'waiting' },
  ];
  const titles: Record<string, string> = { a1: 'One', a2: 'Two', b2: 'Five' };
  const rows = waitRows(agents, { a2: now - 30_000, b2: now - 200_000 }, now, (id) => titles[id]);
  assert.deepEqual(rows, [
    { paneId: 'b2', title: 'Five', asks: '', sinceSec: 200 },
    { paneId: 'a2', title: 'Two', asks: 'Bash: rm -rf build', sinceSec: 30 },
  ]);
});

test('fmtSince', () => {
  assert.equal(fmtSince(2), '');
  assert.equal(fmtSince(45), '45 s');
  assert.equal(fmtSince(185), '3 min');
  assert.equal(fmtSince(7300), '2 h');
});

test('trackWaiting keeps the start and notifies only about the new ones', () => {
  const a = trackWaiting({}, ['x'], 10);
  assert.deepEqual(a, { since: { x: 10 }, started: ['x'] });
  const b = trackWaiting(a.since, ['x', 'y'], 20);
  assert.deepEqual(b, { since: { x: 10, y: 20 }, started: ['y'] });
  const c = trackWaiting(b.since, ['y'], 30);
  assert.deepEqual(c, { since: { y: 20 }, started: [] });
  // waits again: counts from zero and notifies again
  assert.deepEqual(trackWaiting(c.since, ['x', 'y'], 40).started, ['x']);
});

test('alertPlan: in front it doesn\'t bother; behind it flashes and notifies if the setting allows', () => {
  assert.deepEqual(alertPlan(true, true), { flash: false, notify: false });
  assert.deepEqual(alertPlan(false, true), { flash: true, notify: true });
  assert.deepEqual(alertPlan(false, false), { flash: true, notify: false });
});

// ---------- finished and not seen, quieter sounds ----------

test('transition: waiting fires once; done only after at least 3 s of work; the first sighting never fires', () => {
  assert.equal(transition(undefined, 'waiting', 0), null);
  assert.equal(transition(undefined, 'idle', 0), null);
  assert.equal(transition({ status: 'busy', since: 0 }, 'waiting', 100), 'waiting');
  assert.equal(transition({ status: 'idle', since: 0 }, 'waiting', 100), 'waiting');
  assert.equal(transition({ status: 'waiting', since: 0 }, 'waiting', 100), null);
  assert.equal(transition({ status: 'busy', since: 0 }, 'idle', MIN_WORK_MS), 'done');
  assert.equal(transition({ status: 'busy', since: 0 }, 'idle', MIN_WORK_MS - 1), null); // a blip
  assert.equal(transition({ status: 'waiting', since: 0 }, 'idle', 60_000), null); // no turn known: not "finished"
  assert.equal(transition({ status: 'waiting', since: 50_000, work: 0 }, 'idle', 60_000), 'done'); // answered, finished within a scan
  assert.equal(transition({ status: 'waiting', since: 1000, work: 0 }, 'idle', 2000), null); // under 3 s of work
  assert.equal(transition({ status: 'idle', since: 0 }, 'busy', 60_000), null);
});

test('transition: running (remote, status unknown) is never "finished"; waiting from running still fires', () => {
  assert.equal(transition({ status: 'running', since: 0 }, 'waiting', 100), 'waiting');
  assert.equal(transition({ status: 'running', since: 0 }, 'idle', 60_000), null);
  assert.equal(transition({ status: 'busy', since: 0 }, 'running', 60_000), null);
});

test('nextSeen: the turn\'s work starts on busy and survives a permission prompt in the middle', () => {
  let s = nextSeen(undefined, 'idle', 0);
  assert.deepEqual(s, { status: 'idle', since: 0 });
  s = nextSeen(s, 'busy', 1000);
  assert.deepEqual(s, { status: 'busy', since: 1000, work: 1000 });
  assert.equal(nextSeen(s, 'busy', 3000), s); // unchanged: same object
  s = nextSeen(s, 'waiting', 60_000);
  assert.equal(s.work, 1000);
  s = nextSeen(s, 'busy', 90_000);
  assert.deepEqual(s, { status: 'busy', since: 90_000, work: 1000 });
  // 1 s after the approval it finishes: it worked for 90 s, so it is "done"
  assert.equal(transition(s, 'idle', 91_000), 'done');
  s = nextSeen(s, 'idle', 91_000);
  assert.deepEqual(s, { status: 'idle', since: 91_000 });
  // a new turn counts from zero
  assert.deepEqual(nextSeen(s, 'busy', 95_000), { status: 'busy', since: 95_000, work: 95_000 });
  // first sighting already waiting: no work known
  assert.deepEqual(nextSeen(undefined, 'waiting', 5), { status: 'waiting', since: 5 });
  assert.deepEqual(nextSeen({ status: 'running', since: 0 }, 'busy', 7), { status: 'busy', since: 7, work: 7 });
});

test('lookedAt: the focused pane of the tab, with the window in front, only if it is on screen', () => {
  const w = { focusId: 'a', panes: [{ id: 'a' }, { id: 'b', parked: true }] };
  assert.equal(lookedAt(w, true), 'a');
  assert.equal(lookedAt(w, false), undefined);
  assert.equal(lookedAt({ ...w, focusId: 'b' }, true), undefined); // parked: not on screen
  assert.equal(lookedAt({ ...w, maximizedId: 'a' }, true), 'a');
  assert.equal(lookedAt({ ...w, maximizedId: 'c' }, true), undefined); // another pane maximized over it
  assert.equal(lookedAt({ ...w, focusId: 'gone' }, true), undefined);
  assert.equal(lookedAt({ panes: [] }, true), undefined);
  assert.equal(lookedAt(undefined, true), undefined);
});

describe('scanAttention', () => {
  const exists = (id: string) => ['a1', 'a2', 'b1'].includes(id);
  const ctx = (now: number, lookingId: string | null = 'a1'): AttentionCtx => ({ now, lookingId: lookingId ?? undefined, exists });
  const running = ['a1', 'a2', 'b1'];

  test('a pane that finished while not looked at fires done and stays unseen until looked at', () => {
    let s = scanAttention({}, {}, [{ paneId: 'b1', status: 'busy' }], running, ctx(0));
    assert.deepEqual(s.fired, []);
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'b1', status: 'idle' }], running, ctx(5000));
    assert.deepEqual(s.fired, [{ paneId: 'b1', tr: 'done' }]);
    assert.deepEqual(s.unseen, { b1: true });
    // another scan, still not looked at: stays, no new sound
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'b1', status: 'idle' }], running, ctx(7000));
    assert.deepEqual(s.fired, []);
    assert.deepEqual(s.unseen, { b1: true });
    // the user looks at b1: cleared
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'b1', status: 'idle' }], running, ctx(9000, 'b1'));
    assert.deepEqual(s.unseen, {});
  });

  test('the pane being looked at never fires: no sound for what you are watching', () => {
    let s = scanAttention({}, {}, [{ paneId: 'a1', status: 'busy' }], running, ctx(0));
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'a1', status: 'waiting' }], running, ctx(5000));
    assert.deepEqual(s.fired, []);
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'a1', status: 'busy' }], running, ctx(6000));
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'a1', status: 'idle' }], running, ctx(20000));
    assert.deepEqual(s.fired, []);
    assert.deepEqual(s.unseen, {});
  });

  test('nobody looking (window behind): the focused pane fires and gets the mark', () => {
    let s = scanAttention({}, {}, [{ paneId: 'a1', status: 'busy' }], running, ctx(0, null));
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'a1', status: 'idle' }], running, ctx(4000, null));
    assert.deepEqual(s.fired, [{ paneId: 'a1', tr: 'done' }]);
    assert.deepEqual(s.unseen, { a1: true });
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'a1', status: 'idle' }], running, ctx(6000));
    assert.deepEqual(s.unseen, {});
  });

  test('working or waiting again, the pane stopping or closing, all clear the mark', () => {
    const u = { b1: true as const };
    const base = { b1: { status: 'idle', since: 0 } };
    assert.deepEqual(scanAttention(base, u, [{ paneId: 'b1', status: 'busy' }], running, ctx(1)).unseen, {});
    const w = scanAttention(base, u, [{ paneId: 'b1', status: 'waiting' }], running, ctx(1));
    assert.deepEqual(w.unseen, {});
    assert.deepEqual(w.fired, [{ paneId: 'b1', tr: 'waiting' }]);
    assert.deepEqual(scanAttention(base, u, [], ['a1', 'a2'], ctx(1)).unseen, {}); // exited
    assert.deepEqual(scanAttention(base, u, [], running, { now: 1, lookingId: undefined, exists: (id) => id !== 'b1' }).unseen, {}); // closed
    // idle or running (remote, unknown) do not clear it
    assert.deepEqual(scanAttention(base, u, [{ paneId: 'b1', status: 'running' }], running, ctx(1)).unseen, u);
  });

  test('Claude exiting after it finished keeps the mark (the shell is still running) and is forgotten', () => {
    const s = scanAttention({ b1: { status: 'idle', since: 0 } }, { b1: true }, [], running, ctx(1));
    assert.deepEqual(s.unseen, { b1: true });
    assert.deepEqual(s.prev, {}); // forgotten: if it comes back, its first sighting does not fire
  });

  test('an agent that exits while busy and comes back idle is not "finished" (its old status was forgotten)', () => {
    let s = scanAttention({}, {}, [{ paneId: 'b1', status: 'busy' }], running, ctx(0));
    s = scanAttention(s.prev, s.unseen, [], running, ctx(2000));
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'b1', status: 'idle' }], running, ctx(60_000));
    assert.deepEqual(s.fired, []);
    assert.deepEqual(s.unseen, {});
  });

  test('3 s rule: since is kept while the status lasts, a 2.5 s turn is silent', () => {
    let s = scanAttention({}, {}, [{ paneId: 'b1', status: 'idle' }], running, ctx(0));
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'b1', status: 'busy' }], running, ctx(1000));
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'b1', status: 'busy' }], running, ctx(3000));
    assert.equal(s.prev.b1.work, 1000);
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'b1', status: 'idle' }], running, ctx(3500));
    assert.deepEqual(s.fired, []);
    assert.deepEqual(s.unseen, {});
  });

  test('a long turn with a permission prompt in the middle still counts as finished', () => {
    let s = scanAttention({}, {}, [{ paneId: 'b1', status: 'busy' }], running, ctx(0));
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'b1', status: 'busy' }], running, ctx(2000));
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'b1', status: 'waiting' }], running, ctx(60_000));
    assert.deepEqual(s.fired, [{ paneId: 'b1', tr: 'waiting' }]);
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'b1', status: 'busy' }], running, ctx(62_000));
    s = scanAttention(s.prev, s.unseen, [{ paneId: 'b1', status: 'idle' }], running, ctx(63_000));
    assert.deepEqual(s.fired, [{ paneId: 'b1', tr: 'done' }]);
  });
});

test('sameMarks', () => {
  assert.equal(sameMarks({}, {}), true);
  assert.equal(sameMarks({ a: true }, { a: true }), true);
  assert.equal(sameMarks({ a: true }, { b: true }), false);
  assert.equal(sameMarks({ a: true }, { a: true, b: true }), false);
});

test('notifyDue: one notification per pane every 30 s at most', () => {
  assert.equal(notifyDue(undefined, 0), true);
  assert.equal(notifyDue(1000, 1000 + NOTIFY_GAP_MS - 1), false);
  assert.equal(notifyDue(1000, 1000 + NOTIFY_GAP_MS), true);
  assert.equal(notifyDue(5000, 1000), true); // clock went back: not muted forever
});

test('loudest: waiting beats done', () => {
  assert.equal(loudest([]), null);
  assert.equal(loudest(['done', 'waiting', null]), 'waiting');
  assert.equal(loudest(['done', null]), 'done');
});

test('paneMark: waiting beats unseen', () => {
  assert.equal(paneMark(true, true), 'waiting');
  assert.equal(paneMark(false, true), 'done');
  assert.equal(paneMark(false, false), null);
});

test('tabMarks: counts waiting and unseen per tab; a waiting pane is not also counted as done', () => {
  assert.deepEqual(tabMarks(ws, new Set(['a2']), { a2: true, a3: true, b1: true }), { A: { waiting: 1, done: 1 }, B: { waiting: 0, done: 1 } });
  assert.deepEqual(tabMarks(ws, new Set(), {}), {});
});

test('hiddenDone: only unseen panes that are not on screen', () => {
  const w = { panes: [{ id: 'a' }, { id: 'b', parked: true }, { id: 'c' }] };
  assert.equal(hiddenDone(w, { a: true, b: true }), 1);
  assert.equal(hiddenDone({ ...w, maximizedId: 'a' }, { a: true, b: true, c: true }), 2);
  assert.equal(hiddenDone(w, {}), 0);
});

test('flashAction: starts with something waiting behind the window, stops when nothing waits or the setting is off', () => {
  const o = { setting: true, focused: false, anyWaiting: true, newWaiting: false, leaving: false, flashing: false };
  assert.equal(flashAction({ ...o, newWaiting: true }), 'start');
  assert.equal(flashAction({ ...o, leaving: true }), 'start');
  assert.equal(flashAction(o), null); // nothing new: leave it as it is
  assert.equal(flashAction({ ...o, anyWaiting: false, newWaiting: true }), null);
  assert.equal(flashAction({ ...o, anyWaiting: false, flashing: true }), 'stop');
  assert.equal(flashAction({ ...o, setting: false, newWaiting: true }), null);
  assert.equal(flashAction({ ...o, setting: false, flashing: true }), 'stop');
  assert.equal(flashAction({ ...o, focused: true, newWaiting: true }), null);
});
