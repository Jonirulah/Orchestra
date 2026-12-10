// Plan F3.4 / F3.5: the conversation picker and the kept-alive sessions of a host. node --test.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cleanConversations, cleanKeptSessions, conversationPlace, conversationTitle, filterConversations, keptOwnerOf } from './conversations.ts';

const A = '1b4e28ba-2fa1-41d2-883f-0016d3cca427';
const B = '2c5f39cb-3ab2-42e3-994a-1127e4ddb538';

test('zero-width characters never reach a row', () => {
  assert.equal(cleanConversations([{ id: A, firstPrompt: 'a\u200bb\ufeffc' }])[0].firstPrompt, 'abc');
});

test('rows from the backend are checked: session UUIDs only, once, texts cleaned, newest first', () => {
  const rows = cleanConversations([
    { id: A, modified: 100, customTitle: 'Login\nwork', summary: null, firstPrompt: 'fix\u0007 it' },
    { id: B, modified: 200, customTitle: null, summary: 'Refactor', firstPrompt: null },
    { id: A, modified: 999, customTitle: 'dup' },
    { id: '../../etc/passwd', modified: 1 },
    { id: A.toUpperCase(), modified: 1 },
    null, 'x', 42,
  ]);
  assert.deepEqual(rows.map((r) => r.id), [B, A]);
  assert.equal(rows[1].customTitle, 'Login work');
  assert.equal(rows[1].firstPrompt, 'fix it');
  assert.deepEqual(cleanConversations('nope'), []);
  assert.equal(cleanConversations([{ id: A, modified: -5 }])[0].modified, null);
});

test('a row\'s name: the /rename name, the summary, then the first prompt', () => {
  assert.equal(conversationTitle({ customTitle: 'N', summary: 'S', firstPrompt: 'P' }), 'N');
  assert.equal(conversationTitle({ customTitle: null, summary: 'S', firstPrompt: 'P' }), 'S');
  assert.equal(conversationTitle({ customTitle: null, summary: null, firstPrompt: 'P' }), 'P');
  assert.equal(conversationTitle({ customTitle: null, summary: null, firstPrompt: null }), null);
});

test('the filter needs every word, in the name, prompt or id', () => {
  const rows = cleanConversations([
    { id: A, modified: 2, customTitle: 'Login work', firstPrompt: 'fix the login flow' },
    { id: B, modified: 1, summary: 'Refactor the API' },
  ]);
  assert.deepEqual(filterConversations(rows, 'login FLOW').map((r) => r.id), [A]);
  assert.deepEqual(filterConversations(rows, '2c5f').map((r) => r.id), [B]);
  assert.deepEqual(filterConversations(rows, 'login api'), []);
  assert.equal(filterConversations(rows, '  ').length, 2);
});

test('a conversation open in another pane is never offered again', () => {
  assert.equal(conversationPlace(A, A, new Set()), 'here');
  assert.equal(conversationPlace(B, A, new Set([B])), 'other');
  assert.equal(conversationPlace(B, undefined, new Set()), 'free');
});

test('kept-alive sessions from the server are checked again', () => {
  const s = cleanKeptSessions([
    { name: 'orch-abcd1234', activity: 1700000000, cwd: '/srv/app', title: '✳ Fix', account: 'acc-1', sessionId: A, ready: true, attached: 2 },
    { name: 'orch-abcd1234', title: 'dup' },
    { name: 'main', title: 'user session' },
    { name: 'orch-zzzz0000', activity: -1, cwd: 7, title: 'a\u001b]0;x\u0007b', account: '../evil', sessionId: 'nope', ready: 'yes', attached: -3 },
    { name: 'orch-srv00000', account: '@server' },
  ]);
  assert.deepEqual(s.map((x) => x.name), ['orch-abcd1234', 'orch-zzzz0000', 'orch-srv00000']);
  assert.deepEqual(s[1], { name: 'orch-zzzz0000', activity: null, cwd: null, title: 'a ]0;x b', account: null, sessionId: null, ready: false, attached: 0 });
  assert.equal(s[0].attached, 2);
  assert.equal(s[2].account, '@server');
});

test('a session is owned by an open pane of the same host with that tmux name', () => {
  const panes = [
    { id: 'p1', ref: 'h1', remote: { tmux: 'orch-aaaaaaaa' } },
    { id: 'p2', ref: 'h2', remote: { tmux: 'orch-bbbbbbbb' } }, // another host: not its owner
    { id: 'p3', ref: 'h1' },
  ];
  const h1 = (ref: string | undefined) => ref === 'h1';
  assert.equal(keptOwnerOf('orch-aaaaaaaa', panes, h1)?.id, 'p1');
  assert.equal(keptOwnerOf('orch-bbbbbbbb', panes, h1), undefined);
  assert.equal(keptOwnerOf('orch-cccccccc', panes, h1), undefined);
  // Two saved hosts for one server: the pane of the other entry owns it.
  assert.equal(keptOwnerOf('orch-bbbbbbbb', panes, (ref) => ref === 'h1' || ref === 'h2')?.id, 'p2');
});
