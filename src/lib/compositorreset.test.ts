import { test } from 'node:test';
import assert from 'node:assert/strict';
import { resetBlocked } from './compositorreset.ts';

const el = (tagName: string, cls = '') => ({ tagName, classList: { contains: (c: string) => c === cls } as unknown as DOMTokenList });

test('the reset waits for a field, a menu or a held button; a terminal does not stop it', () => {
  assert.equal(resetBlocked(el('TEXTAREA', 'xterm-helper-textarea'), false, false), false);
  assert.equal(resetBlocked(el('BODY'), false, false), false);
  assert.equal(resetBlocked(null, false, false), false);
  for (const t of ['INPUT', 'TEXTAREA', 'SELECT']) assert.equal(resetBlocked(el(t), false, false), true, t);
  assert.equal(resetBlocked(el('BODY'), true, false), true);
  assert.equal(resetBlocked(el('BODY'), false, true), true);
});
