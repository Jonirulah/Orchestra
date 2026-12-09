// Plan F3.6: pane names. node --test.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { TITLE_MAX, claudeName, cleanUserName, folderName, titleToName } from './panename.ts';
import { normalizeSaved, plainSavedPane, toSaved } from './savedws.ts';

test('a Claude title gives the pane its name, without the status glyph or "Claude Code"', () => {
  assert.equal(titleToName('✳ Fix the login flow'), 'Fix the login flow');
  assert.equal(titleToName('◐ Fix the login flow'), 'Fix the login flow');
  assert.equal(titleToName('✳ Fix the login - Claude Code'), 'Fix the login');
  assert.equal(titleToName('◐ Claude Code · Refactor'), 'Refactor');
  assert.equal(titleToName('  ✳   two\tspaces  '), 'two spaces');
});

test('titles that say nothing never name the pane', () => {
  for (const t of ['Claude Code', '✳ Claude Code', 'claude', 'bash', 'dev@srv-01: ~/app', 'C:\\Program Files\\Git\\usr\\bin\\ssh.exe',
    '/usr/bin/claude', '~/x', '', '   ', '✳', undefined,
    // Without Claude's glyph: tmux's default pane title (the server's host name), a program's own title.
    '565b642ca1ea', 'web-01', 'Fix the login', 'vim README.md',
    // Even after a glyph: a path or a shell prompt is never a conversation's name.
    '✳ /usr/bin/claude', '✳ C:\\Program Files\\Git\\usr\\bin\\ssh.exe', '✳ dev@srv-01: ~/app']) {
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

test('saved and closed tabs keep the user name; the Claude name only with the conversation, never in a plain copy', () => {
  const ws = { id: 'w', name: 'W', cols: [1], rows: [1], panes: [
    { id: 't1', col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'shell' as const, icon: 'terminal', title: 'Mine', ref: 'pwsh',
      spec: { program: 'pwsh', args: [] }, name: 'Mine', baseTitle: 'PowerShell' },
    { id: 't2', col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind: 'agent' as const, icon: 'bot', title: 'Fix it', ref: 'acc1',
      spec: { program: 'claude', args: [] }, autoName: 'Fix it' },
  ] };
  const sw = toSaved(ws, { name: 'W', sessions: true });
  const back = normalizeSaved(JSON.parse(JSON.stringify([sw])), { full: true })[0].panes;
  assert.equal(back[0].name, 'Mine');
  assert.equal(back[0].baseTitle, 'PowerShell');
  assert.equal(back[1].autoName, 'Fix it');
  assert.equal(toSaved(ws, { name: 'W' }).panes[1].autoName, undefined, 'Duplicate: a new conversation, not its name');
  assert.equal(plainSavedPane(sw.panes[1]).autoName, undefined);
  assert.equal(plainSavedPane(sw.panes[0]).name, 'Mine', 'the user\'s name is plain text, like the title');
  const bad = normalizeSaved([{ ...sw, panes: [{ ...sw.panes[0], name: 'a\nb\u0007c' }] }])[0].panes[0];
  assert.equal(bad.name, 'a b c');
});
