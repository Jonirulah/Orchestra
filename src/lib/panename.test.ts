// Plan F3.6: pane names. node --test.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { TITLE_MAX, claudeName, cleanUserName, folderName, titleToName } from './panename.ts';

test('a Claude title gives the pane its name, without the status glyph or "Claude Code"', () => {
  assert.equal(titleToName('✳ Fix the login flow'), 'Fix the login flow');
  assert.equal(titleToName('◐ Fix the login flow'), 'Fix the login flow');
  assert.equal(titleToName('Fix the login - Claude Code'), 'Fix the login');
  assert.equal(titleToName('Claude Code · Refactor'), 'Refactor');
  assert.equal(titleToName('  ✳   two\tspaces  '), 'two spaces');
});

test('titles that say nothing never name the pane', () => {
  for (const t of ['Claude Code', '✳ Claude Code', 'claude', 'bash', 'dev@srv-01: ~/app', 'C:\\Program Files\\Git\\usr\\bin\\ssh.exe',
    '/usr/bin/claude', '~/x', '', '   ', '✳', undefined]) {
    assert.equal(titleToName(t as string), null, String(t));
  }
});

test('a long title is cut and control characters never pass', () => {
  const n = titleToName(`✳ ${'word '.repeat(40)}`)!;
  assert.ok(Array.from(n).length <= TITLE_MAX && n.endsWith('…'));
  assert.equal(titleToName('✳ a\u001b]0;x\u0007b'), 'a ]0;x b');
  assert.equal(titleToName('✳ evil\u202eetxt'), 'evil etxt');
});

test('the folder name: last segment, never ~, a root, a drive or home', () => {
  assert.equal(folderName('/home/dev/api'), 'api');
  assert.equal(folderName('~/work/site/'), 'site');
  assert.equal(folderName('E:\\Dev\\orchestra'), 'orchestra');
  for (const c of ['~', '/', 'C:\\', 'C:', '', undefined]) assert.equal(folderName(c), null, String(c));
  assert.equal(folderName('C:\\Users\\me', 'C:\\Users\\me\\'), null, 'the home folder says nothing');
  assert.equal(folderName('c:/users/me/proj', 'C:\\Users\\me'), 'proj');
});

test('precedence: the user\'s name, then Claude\'s, then the folder, then the old default', () => {
  assert.equal(claudeName({ user: 'Mine', auto: 'Claude\'s', folder: 'api', fallback: 'Claude · Main' }), 'Mine');
  assert.equal(claudeName({ auto: 'Claude\'s', folder: 'api', fallback: 'Claude · Main' }), 'Claude\'s');
  assert.equal(claudeName({ folder: 'api', fallback: 'Claude · Main' }), 'api');
  assert.equal(claudeName({ folder: null, fallback: 'Claude · Main' }), 'Claude · Main');
});

test('a typed name: one line, cut, empty = none', () => {
  assert.equal(cleanUserName('  API\nwork  '), 'API work');
  assert.equal(cleanUserName('   '), undefined);
  assert.equal(cleanUserName(42), undefined);
  assert.equal(Array.from(cleanUserName('x'.repeat(200))!).length, 80);
});
