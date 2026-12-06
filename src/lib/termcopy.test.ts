import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copiedCount, COPY_DEDUPE_MS, ctrlCAction, DRAG_MIN_PX, isDuplicateCopy, OSC52_MAX, parseOsc52, rightClickAction, rightClickOwner, shouldHintShift, type CopyMark, type MouseTracking, type RightClickMode } from './termcopy.ts';

const k = (o: Partial<{ ctrlKey: boolean; shiftKey: boolean; altKey: boolean; metaKey: boolean; code: string }> = {}) =>
  ({ ctrlKey: true, shiftKey: false, altKey: false, code: 'KeyC', ...o });
const b64 = (s: string) => Buffer.from(s, 'utf8').toString('base64');

test('ctrlCAction: Ctrl+C with a selection copies; without a selection it goes to the terminal (interrupt)', () => {
  assert.equal(ctrlCAction(k(), true), 'copy');
  assert.equal(ctrlCAction(k(), false), 'pass');
});

test('ctrlCAction: Ctrl+Shift+C copies if there is a selection and without one does nothing (doesn\'t empty the clipboard)', () => {
  assert.equal(ctrlCAction(k({ shiftKey: true }), true), 'copy');
  assert.equal(ctrlCAction(k({ shiftKey: true }), false), 'nothing');
});

test('ctrlCAction: other keys or modifiers aren\'t copy', () => {
  assert.equal(ctrlCAction(k({ code: 'KeyV' }), true), 'pass');
  assert.equal(ctrlCAction(k({ ctrlKey: false }), true), 'pass');
  assert.equal(ctrlCAction(k({ altKey: true }), true), 'pass');
  assert.equal(ctrlCAction(k({ metaKey: true }), true), 'pass');
});

test('rightClickAction: smart copies with a selection and pastes without; paste always pastes; none nothing', () => {
  assert.equal(rightClickAction('smart', true), 'copy');
  assert.equal(rightClickAction('smart', false), 'paste');
  assert.equal(rightClickAction('paste', true), 'paste');
  assert.equal(rightClickAction('paste', false), 'paste');
  assert.equal(rightClickAction('none', true), 'none');
  assert.equal(rightClickAction('none', false), 'none');
});

test('shouldHintShift: only with the app using the mouse, a real drag without Shift and no selection, once', () => {
  const base = { tracking: 'any' as const, shift: false, movedPx: 40, hasSelection: false, alreadyHinted: false };
  assert.equal(shouldHintShift(base), true);
  for (const t of ['x10', 'vt200', 'drag'] as const) assert.equal(shouldHintShift({ ...base, tracking: t }), true);
  assert.equal(shouldHintShift({ ...base, tracking: 'none' }), false, 'normal shell: dragging already selects');
  assert.equal(shouldHintShift({ ...base, shift: true }), false, 'with Shift it already selects');
  assert.equal(shouldHintShift({ ...base, movedPx: DRAG_MIN_PX - 1 }), false, 'a click isn\'t a drag');
  assert.equal(shouldHintShift({ ...base, hasSelection: true }), false);
  assert.equal(shouldHintShift({ ...base, alreadyHinted: true }), false);
});

test('parseOsc52: copies UTF-8 text for target c (and empty, p, s, 0-7)', () => {
  assert.equal(parseOsc52(`c;${b64('hola ñandú 😀')}`), 'hola ñandú 😀');
  assert.equal(parseOsc52(`;${b64('x')}`), 'x');
  assert.equal(parseOsc52(`pc;${b64('y')}`), 'y');
  assert.equal(parseOsc52(`s0;${b64('z')}`), 'z');
  assert.equal(parseOsc52(`c;${b64('ab').replace(/=+$/, '')}`), 'ab', 'no padding');
});

test('parseOsc52: never serves reading, nor clearing, nor garbage', () => {
  assert.equal(parseOsc52('c;?'), null, 'clipboard read: never');
  assert.equal(parseOsc52('c;'), null);
  assert.equal(parseOsc52('c'), null);
  assert.equal(parseOsc52('c;%%%%'), null);
  assert.equal(parseOsc52('c;abcde'), null, 'impossible length in base64');
  assert.equal(parseOsc52(`x;${b64('a')}`), null, 'destino desconocido');
});

test('parseOsc52: respects the size cap', () => {
  assert.equal(parseOsc52(`c;${b64('a'.repeat(100))}`, 50), null);
  assert.equal(parseOsc52(`c;${b64('a'.repeat(50))}`, 50), 'a'.repeat(50));
  assert.equal(OSC52_MAX, 1048576);
});

test('copiedCount counts characters, not UTF-16 units', () => {
  assert.equal(copiedCount('abc'), 3);
  assert.equal(copiedCount('😀ñ'), 2);
  assert.equal(copiedCount(''), 0);
});

// --- "pastes twice": one paste gesture = the text reaches the PTY ONCE ---
// Model of what was measured (Claude Code 2.1.331 in a ConPTY): the app, on getting the right button without a selection of its own,
// pastes the clipboard by itself; Orchestra, in `contextmenu`, does its action (paste if there is no xterm selection).
function pastesOnRightClick(mode: RightClickMode, tracking: MouseTracking, shift: boolean, appPastesOnRightClick: boolean): number {
  const owner = rightClickOwner(mode, tracking, shift);
  const appSeesClick = tracking !== 'none' && !shift && owner === 'app'; // without the fix: tracking !== 'none' && !shift
  const byApp = appSeesClick && appPastesOnRightClick ? 1 : 0;
  const byOrchestra = owner === 'orchestra' && rightClickAction(mode, false) === 'paste' ? 1 : 0;
  return byApp + byOrchestra;
}

test('right click with an app that owns the mouse and pastes by itself (Claude Code): the text is pasted ONCE', () => {
  for (const tracking of ['x10', 'vt200', 'drag', 'any'] as MouseTracking[]) {
    assert.equal(pastesOnRightClick('smart', tracking, false, true), 1, `smart/${tracking}`);
    assert.equal(pastesOnRightClick('paste', tracking, false, true), 1, `paste/${tracking}`);
    assert.equal(pastesOnRightClick('none', tracking, false, true), 1, `none/${tracking}: the app does it`);
  }
  // Without the mouse in the app or with Shift, xterm doesn't send the click: Orchestra pastes, as always.
  assert.equal(pastesOnRightClick('smart', 'none', false, true), 1);
  assert.equal(pastesOnRightClick('smart', 'any', true, true), 1);
  // An app that does nothing with the right button doesn't lose Orchestra's paste.
  assert.equal(pastesOnRightClick('smart', 'any', false, false), 1);
});

test('rightClickOwner: Orchestra handles the right click except in none mode with the app owning the mouse', () => {
  assert.equal(rightClickOwner('smart', 'any', false), 'orchestra');
  assert.equal(rightClickOwner('paste', 'vt200', false), 'orchestra');
  assert.equal(rightClickOwner('none', 'any', false), 'app');
  assert.equal(rightClickOwner('none', 'none', false), 'orchestra');
  assert.equal(rightClickOwner('none', 'any', true), 'orchestra');
});

// --- double copy ---
/** copyOut in miniature: counts writes with an injected clock. */
function copies(seq: CopyMark[]): number {
  let last: CopyMark | null = null, n = 0;
  for (const m of seq) { if (isDuplicateCopy(last, m)) continue; last = m; n++; }
  return n;
}

test('isDuplicateCopy: the same text from the same pane within the window is ONE copy', () => {
  assert.equal(copies([{ id: 'a', text: 'alfa beta', at: 1000 }, { id: 'a', text: 'alfa beta', at: 1005 }]), 1);
  assert.equal(copies([{ id: 'a', text: 'x', at: 0 }, { id: 'a', text: 'x', at: 100 }, { id: 'a', text: 'x', at: COPY_DEDUPE_MS - 1 }]), 1);
});

test('isDuplicateCopy: different texts in a row are TWO copies (Claude Code triple click: word then line)', () => {
  assert.equal(copies([{ id: 'a', text: 'beta', at: 1000 }, { id: 'a', text: 'alfa beta gamma', at: 1080 }]), 2);
});

test('isDuplicateCopy: the same text after the window (on purpose) is TWO copies; another pane too', () => {
  assert.equal(copies([{ id: 'a', text: 'x', at: 1000 }, { id: 'a', text: 'x', at: 1000 + COPY_DEDUPE_MS }]), 2);
  assert.equal(copies([{ id: 'a', text: 'x', at: 1000 }, { id: 'a', text: 'x', at: 2000 }]), 2);
  assert.equal(copies([{ id: 'a', text: 'x', at: 1000 }, { id: 'b', text: 'x', at: 1001 }]), 2);
  assert.equal(isDuplicateCopy(null, { id: 'a', text: 'x', at: 0 }), false);
  // A clock going backwards: nothing is discarded.
  assert.equal(isDuplicateCopy({ id: 'a', text: 'x', at: 500 }, { id: 'a', text: 'x', at: 100 }), false);
});
