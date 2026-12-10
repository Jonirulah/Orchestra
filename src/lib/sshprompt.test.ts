import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  parsePromptReq, enqueue, dropPrompt, titleKey, introKey, maskedByDefault, answerError, destKeyOf, saveOffer, stillSaveable,
  secondsLeft, SAVE_WAIT_MS, targetOf, rejectedId,
} from './sshprompt.ts';
import type { SshPromptReq, PendingSave } from './sshprompt.ts';
import { emptyHost } from './model.ts';
import type { Host } from './model.ts';
import { sftpDest } from './sftp.ts';
import { uploadDest } from './imagepaste.ts';

const req = (over: Partial<SshPromptReq> = {}): SshPromptReq => ({
  id: 'p1', loginId: 'l1', target: 'ana@srv:22', hostId: 'h-1', kind: 'password', serverText: true, text: 'Password:',
  retry: false, vaultRejected: false, canSave: true, expiresInSecs: 90, ...over,
});
const host = (over: Partial<Host> = {}): Host => ({ ...emptyHost(), id: 'h-1', host: 'srv', user: 'ana', authMethod: 'password', ...over });

test('events are checked before they are shown', () => {
  assert.deepEqual(parsePromptReq(req()), req());
  assert.equal(parsePromptReq(null), null);
  assert.equal(parsePromptReq({ ...req(), kind: 'yesno' }), null, 'unknown kind');
  assert.equal(parsePromptReq({ ...req(), id: '' }), null);
  assert.equal(parsePromptReq({ ...req(), text: 'x'.repeat(1001) }), null);
  assert.equal(parsePromptReq({ ...req(), text: 3 }), null);
  const odd = parsePromptReq({ ...req(), hostId: 5, retry: 'yes', canSave: 1, expiresInSecs: 1e9 });
  assert.ok(odd);
  assert.equal(odd.hostId, null);
  assert.equal(odd.retry, false);
  assert.equal(odd.canSave, false, 'only a real true offers saving');
  assert.equal(odd.expiresInSecs, 600);
});

test('a malformed event can still be cancelled by its id', () => {
  assert.equal(rejectedId({ id: 'abc', kind: 'yesno' }), 'abc');
  assert.equal(rejectedId({ id: 'x'.repeat(65) }), null);
  assert.equal(rejectedId(null), null);
  assert.equal(rejectedId({ id: 5 }), null);
});

test('queue: oldest first, each id once, removal by id', () => {
  let q = enqueue([], req({ id: 'a' }));
  q = enqueue(q, req({ id: 'b' }));
  q = enqueue(q, req({ id: 'a' }));
  assert.deepEqual(q.map((x) => x.id), ['a', 'b']);
  q = dropPrompt(q, 'a');
  assert.deepEqual(q.map((x) => x.id), ['b']);
  assert.deepEqual(dropPrompt(q, 'zzz').map((x) => x.id), ['b']);
});

test('who is asking is never blurred: server text is labelled as the server', () => {
  assert.equal(introKey({ serverText: true, kind: 'password' }), 'ssh.prompt.intro.server');
  assert.equal(introKey({ serverText: true, kind: 'code' }), 'ssh.prompt.intro.server');
  assert.equal(introKey({ serverText: false, kind: 'passphrase' }), 'ssh.prompt.intro.key');
  assert.equal(introKey({ serverText: false, kind: 'password' }), 'ssh.prompt.intro.ssh');
  assert.equal(titleKey({ kind: 'code' }), 'ssh.prompt.title.code');
  assert.equal(titleKey({ kind: 'passphrase' }), 'ssh.prompt.title.passphrase');
  assert.equal(titleKey({ kind: 'other' }), 'ssh.prompt.title.password');
  assert.equal(maskedByDefault('password'), true);
  assert.equal(maskedByDefault('other'), true);
  assert.equal(maskedByDefault('code'), false);
});

test('answers ssh can take (same rule as Rust)', () => {
  assert.equal(answerError('pw with spaces ñ'), null);
  assert.equal(answerError(''), null);
  assert.equal(answerError('a\nb'), 'ssh.prompt.err.oneLine');
  assert.equal(answerError('a\rb'), 'ssh.prompt.err.oneLine');
  assert.equal(answerError('a\0b'), 'ssh.prompt.err.oneLine');
  assert.equal(answerError('x'.repeat(1000)), null);
  assert.equal(answerError('x'.repeat(1001)), 'ssh.prompt.err.tooLong');
  assert.equal(answerError('ñ'.repeat(501)), 'ssh.prompt.err.tooLong', 'bytes, not characters (ssh reads 1023 bytes)');
  assert.equal(answerError('ñ'.repeat(500)), null);
  assert.equal(answerError('tab' + String.fromCharCode(9)), 'ssh.prompt.err.oneLine', 'no control characters');
});

test('the dest key matches what Rust computes for the same host', () => {
  assert.equal(destKeyOf(host()), 'ana@srv:22|');
  assert.equal(destKeyOf(host({ user: undefined, port: 2222, proxyJump: ' bastion ' })), '@srv:2222|bastion');
});

test('save is offered only for a password host without a saved password, and only when Rust allows it', () => {
  assert.equal(saveOffer(req(), host()), true);
  assert.equal(saveOffer(req({ canSave: false }), host()), false, 'Rust: not a plain password of the target');
  assert.equal(saveOffer(req({ kind: 'code' }), host()), false, 'never a code');
  assert.equal(saveOffer(req(), host({ authMethod: 'agent' })), false);
  assert.equal(saveOffer(req(), host({ authMethod: 'key' })), false);
  assert.equal(saveOffer(req(), host({ hasPassword: true })), false, 'a rejected saved one is replaced in the host dialog');
  assert.equal(saveOffer(req(), undefined), false, 'quick connection / deleted host');
  assert.equal(saveOffer(req({ hostId: 'h-2' }), host()), false);
  assert.equal(saveOffer(req({ target: 'ana@old-srv:22' }), host()), false, 'the call went to the address before an edit');
  assert.equal(targetOf(host()), 'ana@srv:22');
  assert.equal(targetOf(host({ user: undefined, port: 2222 })), 'srv:2222');
});

test('a typed password is saved only if the host is still what the user saw', () => {
  const p: PendingSave = { loginId: 'l1', hostId: 'h-1', destKey: destKeyOf(host()), value: 'pw', at: 1000 };
  assert.equal(stillSaveable(p, host(), 2000), true);
  assert.equal(stillSaveable(p, host({ host: 'other' }), 2000), false, 'destination changed meanwhile');
  assert.equal(stillSaveable(p, host({ user: 'root' }), 2000), false);
  assert.equal(stillSaveable(p, host({ authMethod: 'agent' }), 2000), false);
  assert.equal(stillSaveable(p, host({ hasPassword: true }), 2000), false, 'saved meanwhile in the host dialog');
  assert.equal(stillSaveable(p, undefined, 2000), false);
  assert.equal(stillSaveable(p, host(), 1000 + SAVE_WAIT_MS + 1), false, 'too late');
});

test('background calls carry the host id, but never one Rust would refuse', () => {
  assert.equal(sftpDest(host()).hostId, 'h-1');
  assert.equal(uploadDest(host()).hostId, 'h-1');
  assert.equal(sftpDest(host({ id: 'odd id!' })).hostId, undefined);
  assert.equal(destKeyOf(host()), `${sftpDest(host()).user}@${sftpDest(host()).host}:${sftpDest(host()).port}|`);
});

test('countdown', () => {
  assert.equal(secondsLeft(0, 90, 0), 90);
  assert.equal(secondsLeft(0, 90, 30_500), 60);
  assert.equal(secondsLeft(0, 90, 200_000), 0);
});
