import { test } from 'node:test';
import assert from 'node:assert/strict';
import { BUNDLED_FONTS, bundledInStack, bundledToLoad, groupFonts, firstFamily, isBundledFont, type InstalledFont } from './fontlist.ts';

const f = (name: string, newSinceStart = false): InstalledFont => ({ name, newSinceStart });
const among = (...names: string[]) => (n: string) => names.map((x) => x.toLowerCase()).includes(n.toLowerCase());

test('installed fonts that are not in the presets show up (the reason user fonts were missing)', () => {
  const usable = among('Asterisk Mono', 'Consolas', 'Karma Future', 'Cascadia Code');
  const g = groupFonts([f('Asterisk Mono'), f('Consolas'), f('Karma Future')], ['Cascadia Code', 'Consolas', 'Hack'], usable,
    among('Asterisk Mono', 'Consolas', 'Cascadia Code'), []);
  assert.deepEqual(g.mono, ['Asterisk Mono', 'Cascadia Code', 'Consolas']);
  assert.deepEqual(g.other, ['Karma Future']);
  assert.deepEqual(g.missing, ['Hack']);
  assert.deepEqual(g.restart, []);
});

test('a font installed with Orchestra open goes to «restart», not to «missing» or to the usable list', () => {
  const g = groupFonts([f('Hack', true), f('Consolas')], ['Hack', 'Consolas'], among('Consolas'), () => true, []);
  assert.deepEqual(g.restart, ['Hack']);
  assert.deepEqual(g.missing, []);
  assert.deepEqual(g.mono, ['Consolas']);
});

test('new since start but the webview already paints it: usable as normal', () => {
  const g = groupFonts([f('Hack', true)], [], () => true, () => true, []);
  assert.deepEqual(g.mono, ['Hack']);
  assert.deepEqual(g.restart, []);
});

test('fonts the webview cannot paint by that name are left out; no duplicates by case or across groups', () => {
  const g = groupFonts([f('Ghost'), f('consolas'), f('Consolas')], ['Consolas'], among('Consolas'), () => true, []);
  assert.deepEqual(g.mono, ['consolas']);
  assert.deepEqual(g.other, []);
});

test('a preset is always offered as monospaced even if the measurement says otherwise', () => {
  const g = groupFonts([f('Consolas')], ['Consolas'], () => true, () => false, []);
  assert.deepEqual(g.mono, ['Consolas']);
  assert.deepEqual(g.other, []);
});

test('firstFamily takes the first name of a CSS list', () => {
  assert.equal(firstFamily("'Fira Code', monospace"), 'Fira Code');
  assert.equal(firstFamily('Asterisk Mono'), 'Asterisk Mono');
});

// ---------- bundled fonts (src/fonts.css) ----------

test('bundled fonts are always offered as usable and monospaced, even when the canvas says the font is missing', () => {
  // A web font that has not loaded yet measures like the fallback: isFontInstalled says no. It must not be "missing".
  const g = groupFonts([f('Consolas')], ['Cascadia Code', 'Consolas', 'Hack'], among('Consolas'), () => false);
  for (const b of BUNDLED_FONTS) assert.ok(g.mono.includes(b), `${b} offered`);
  assert.ok(!g.missing.some((m) => isBundledFont(m)), 'no bundled font is missing');
  assert.ok(!g.other.some((m) => isBundledFont(m)), 'no bundled font is "not monospaced"');
  assert.deepEqual(g.missing, ['Hack']);
});

test('a bundled font installed while Orchestra is open does not ask for a restart', () => {
  const g = groupFonts([f('Fira Code', true)], [], () => false, () => false);
  assert.deepEqual(g.restart, []);
  assert.ok(g.mono.includes('Fira Code'));
});

test('a bundled font installed on the system is listed once', () => {
  const g = groupFonts([f('cascadia code')], [], () => true, () => true);
  assert.equal(g.mono.filter((n) => n.toLowerCase() === 'cascadia code').length, 1);
});

test('isBundledFont and bundledToLoad', () => {
  assert.ok(isBundledFont('Cascadia Code'));
  assert.ok(isBundledFont("'jetbrains mono'"));
  assert.ok(!isBundledFont('Cascadia Mono'));
  assert.ok(!isBundledFont('JetBrainsMono Nerd Font'));
  assert.equal(bundledToLoad("'Fira Code', 'Cascadia Code', monospace"), 'Fira Code');
  assert.equal(bundledToLoad("'jetbrains mono', monospace"), 'JetBrains Mono');
  // The first family decides: a system font first means nothing to load (the bundled fallback behind it loads by itself).
  assert.equal(bundledToLoad("'Consolas', 'Cascadia Code', monospace"), null);
});

test('bundledInStack: every bundled family of the list, fallbacks included, in order', () => {
  assert.deepEqual(bundledInStack("'Consolas', 'Cascadia Code', 'Cascadia Mono', 'JetBrains Mono', monospace"), ['Cascadia Code', 'JetBrains Mono']);
  assert.deepEqual(bundledInStack("'Fira Code', 'Cascadia Code', monospace"), ['Fira Code', 'Cascadia Code']);
  assert.deepEqual(bundledInStack("'Hack', monospace"), []);
});
