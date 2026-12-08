import { test } from 'node:test';
import assert from 'node:assert/strict';
import { isTmuxName, liveAccountFor, newTmuxName } from './tmuxaccount.ts';
import { cleanRemote, remoteClaudeSpec } from './remotelaunch.ts';
import { emptyHost } from './model.ts';

const allowed = ['acc-a', 'acc-b'];
const SID = '1b4e28ba-2fa1-41d2-883f-0016d3cca427';

test('the pane shows the account its kept-alive session really has', () => {
  assert.equal(liveAccountFor('acc-b', 'acc-a', allowed), 'acc-b');
});

test('nothing to show when the report is unknown, the same or malformed', () => {
  assert.equal(liveAccountFor(null, 'acc-a', allowed), undefined, 'a session without the mark');
  assert.equal(liveAccountFor(undefined, 'acc-a', allowed), undefined);
  assert.equal(liveAccountFor('acc-a', 'acc-a', allowed), undefined);
  for (const bad of ['acc b', 'acc-b\u0007', '../x', '-x', 'a'.repeat(81)]) assert.equal(liveAccountFor(bad, 'acc-a', [...allowed, bad]), undefined, bad);
});

test('a forged report never names an account outside the allowed set', () => {
  assert.equal(liveAccountFor('acc-evil', 'acc-a', allowed), undefined, 'unknown account');
  assert.equal(liveAccountFor('acc-b', 'acc-a', ['acc-a']), undefined, 'existing account without a token');
  assert.equal(liveAccountFor('acc-b', 'acc-a', []), undefined);
});

test('the report is display only: the token still comes from the chosen account', () => {
  const host = { ...emptyHost(), id: 'h-1', host: 'srv', user: 'dev' };
  const r = { accountId: 'acc-a', cwd: '~', sessionId: SID, tmux: 'orch-ab12cd34', liveAccountId: 'acc-b' };
  const spec = remoteClaudeSpec(host, r);
  assert.equal(spec.remoteClaude?.tokenKey, 'claude-token:acc-a');
  assert.equal(spec.remoteClaude?.tmux, 'orch-ab12cd34');
  assert.equal(spec.remoteClaude?.fresh, undefined, 'fresh is never part of a saved spec');
});

test('a saved remote field keeps a valid tmux name and live account only', () => {
  const base = { accountId: 'acc-a', cwd: '~', sessionId: SID };
  assert.deepEqual(cleanRemote({ ...base, tmux: 'orch-ab12cd34', liveAccountId: 'acc-b' }), { ...base, tmux: 'orch-ab12cd34', liveAccountId: 'acc-b' });
  assert.deepEqual(cleanRemote({ ...base, tmux: 'orch-AB;reboot', liveAccountId: 'acc-b' }), base, 'no tmux: no live account either');
  assert.deepEqual(cleanRemote({ ...base, tmux: 'orch-ab12cd34', liveAccountId: 'acc-a' }), { ...base, tmux: 'orch-ab12cd34' });
  assert.deepEqual(cleanRemote({ ...base, tmux: 'orch-ab12cd34', fresh: true }), { ...base, tmux: 'orch-ab12cd34' }, 'fresh is never kept');
});

test('tmux names', () => {
  const n = newTmuxName();
  assert.ok(isTmuxName(n), n);
  assert.notEqual(newTmuxName(), newTmuxName());
  assert.equal(newTmuxName(() => 0), 'orch-aaaaaaaa');
  for (const bad of ['orch-ABCDEFGH', 'orch-abc', 'orch-abcdefgh;x', 'x-abcdefgh', 'orch-abcdefgh ']) assert.ok(!isTmuxName(bad), bad);
});
