import { test } from 'node:test';
import assert from 'node:assert/strict';
import { canEdit, detectEol, openAction, eolLabel, fromEditor, isSaveKey, lineCount, MAX_EDIT, overEditLimit, savedBytes, toEditor, tooBigToSave } from './sftpedit.ts';
import { errorKey } from './sftp.ts';

test('edit: only files within the cap', () => {
  assert.equal(canEdit({ isDir: false, size: 0 }), true);
  assert.equal(canEdit({ isDir: false, size: MAX_EDIT }), true);
  assert.equal(canEdit({ isDir: false, size: MAX_EDIT + 1 }), false);
  assert.equal(canEdit({ isDir: true, size: 4096 }), false);
});

test('edit: line endings are detected, normalised for the textarea and restored on save', () => {
  assert.equal(detectEol(''), 'lf');
  assert.equal(detectEol('a\nb\n'), 'lf');
  assert.equal(detectEol('a\r\nb\r\n'), 'crlf');
  assert.equal(detectEol('a\r\nb\n'), 'mixed');
  assert.equal(detectEol('a\rb'), 'mixed');
  assert.equal(toEditor('a\r\nb\rc\n'), 'a\nb\nc\n');
  // A CRLF file comes back byte for byte when nothing was edited.
  const crlf = 'x=1\r\ny=2\r\n';
  assert.equal(fromEditor(toEditor(crlf), detectEol(crlf)), crlf);
  assert.equal(fromEditor('a\nb', 'crlf'), 'a\r\nb');
  // Text pasted with CRLF into an LF file does not bring its CRs along, nor doubles them in a CRLF file.
  assert.equal(fromEditor('a\r\nb', 'lf'), 'a\nb');
  assert.equal(fromEditor('a\r\nb', 'crlf'), 'a\r\nb');
  assert.equal(fromEditor('a\r\nb\n', 'mixed'), 'a\nb\n');
  assert.equal(eolLabel('crlf'), 'CRLF');
  assert.equal(eolLabel('lf'), 'LF');
});

test('edit: save size counts UTF-8 bytes, CRs and the BOM', () => {
  assert.equal(savedBytes('ñ\n', 'lf', false), 3);
  assert.equal(savedBytes('ñ\n', 'crlf', true), 7);
  const almost = 'a'.repeat(MAX_EDIT - 3);
  assert.equal(tooBigToSave(almost, 'lf', true), false);
  assert.equal(tooBigToSave(almost + 'a', 'lf', true), true);
  assert.equal(tooBigToSave('a\n'.repeat(MAX_EDIT / 2), 'lf', false), false);
  assert.equal(tooBigToSave('a\n'.repeat(MAX_EDIT / 2), 'crlf', false), true);
});

test('edit: line count and the save shortcut', () => {
  assert.equal(lineCount(''), 0);
  assert.equal(lineCount('a'), 1);
  assert.equal(lineCount('a\n'), 1);
  assert.equal(lineCount('a\nb'), 2);
  const k = { key: 's', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false };
  assert.equal(isSaveKey(k), true);
  assert.equal(isSaveKey({ ...k, key: 'S' }), true);
  assert.equal(isSaveKey({ ...k, shiftKey: true }), false);
  assert.equal(isSaveKey({ ...k, ctrlKey: false }), false);
  assert.equal(isSaveKey({ ...k, altKey: true }), false);
});

test('edit: editor errors from Rust map to their own messages', () => {
  assert.deepEqual(errorKey('E_TOOBIG: /var/log/syslog'), { key: 'files.err.toobig', detail: '/var/log/syslog' });
  assert.equal(errorKey('E_BINARY: NUL byte').key, 'files.err.binary');
  assert.equal(errorKey('E_NOTUTF8: byte 3').key, 'files.err.notutf8');
  assert.equal(errorKey('E_NOTFILE: /dev/null').key, 'files.err.notfile');
  assert.equal(errorKey('E_CHANGED: /etc/hosts').key, 'files.err.changed');
  assert.equal(errorKey('E_GONE: /etc/hosts').key, 'files.err.gone');
  assert.equal(errorKey('E_SOMETHING: x').key, 'files.err.other');
});

test('openAction: folders are entered, files within the cap open in the editor, bigger ones are downloaded', () => {
  assert.equal(openAction({ isDir: true, size: 4096 }), 'enter');
  assert.equal(openAction({ isDir: false, size: 0 }), 'edit');
  assert.equal(openAction({ isDir: false, size: MAX_EDIT }), 'edit');
  assert.equal(openAction({ isDir: false, size: MAX_EDIT + 1 }), 'download');
  assert.equal(openAction({ isDir: false, size: -1 }), 'download');
});

test('the one byte count the editor keeps decides the save check exactly as encoding again would', () => {
  assert.equal(overEditLimit(MAX_EDIT), false, 'exactly at the cap still saves');
  assert.equal(overEditLimit(MAX_EDIT + 1), true);
  assert.equal(overEditLimit(0), false);
  // Multi-byte text, CRLF and the BOM: the shared count and the full check agree on both sides of the cap.
  const near = 'ñ'.repeat((MAX_EDIT - 4) / 2) + '\n'; // 2 bytes each, + CRLF (2) = MAX_EDIT - 2, + BOM = MAX_EDIT + 1
  for (const [eol, bom] of [['lf', false], ['lf', true], ['crlf', false], ['crlf', true]] as const) {
    const n = savedBytes(near, eol, bom);
    assert.equal(overEditLimit(n), tooBigToSave(near, eol, bom), `${eol} bom=${bom}`);
  }
  assert.equal(overEditLimit(savedBytes(near, 'crlf', false)), false);
  assert.equal(overEditLimit(savedBytes(near, 'crlf', true)), true);
});
