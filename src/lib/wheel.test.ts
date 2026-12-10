import { test } from 'node:test';
import assert from 'node:assert/strict';
import { swallowWheel } from './wheel.ts';

test('the wheel never reaches Claude as arrow keys', () => {
  assert.equal(swallowWheel({ claude: true, altBuffer: true, mouseTracking: false }), true);
});

test('otherwise the wheel does what xterm does', () => {
  assert.equal(swallowWheel({ claude: true, altBuffer: false, mouseTracking: false }), false, 'main screen: scrollback');
  assert.equal(swallowWheel({ claude: true, altBuffer: true, mouseTracking: true }), false, 'tmux with mouse on gets it');
  assert.equal(swallowWheel({ claude: false, altBuffer: true, mouseTracking: false }), false, 'less, vim in a shell: arrows as usual');
});
