import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { clearBackground, glassAlpha, isGlass, windowLook } from './glass.ts';
import { DEFAULTS, LIMITS, SECTION_KEYS, clampSettings } from './settings.ts';
import { THEMES, THEME_IDS } from './themes.ts';
import { buildBackup, parseBackup, serializeBackup } from './backup.ts';

test('by default the window is opaque and without effect (nobody changes by accident)', () => {
  assert.equal(DEFAULTS.windowOpacity, 100);
  assert.equal(DEFAULTS.windowEffect, 'none');
  assert.deepEqual(windowLook(DEFAULTS.windowOpacity, DEFAULTS.windowEffect), { glass: false, effect: 'none' });
  assert.equal(glassAlpha(100), 1);
});

test('glass only below 100 %; without glass no effect is requested', () => {
  assert.equal(isGlass(100), false);
  assert.equal(isGlass(99), true);
  assert.equal(isGlass(30), true);
  assert.equal(isGlass(NaN), false);
  assert.deepEqual(windowLook(100, 'acrylic'), { glass: false, effect: 'none' });
  assert.deepEqual(windowLook(80, 'acrylic'), { glass: true, effect: 'acrylic' });
  assert.deepEqual(windowLook(60, 'mica'), { glass: true, effect: 'mica' });
  assert.deepEqual(windowLook(60, 'none'), { glass: true, effect: 'none' });
});

test('alpha is clamped to 30..100 %', () => {
  assert.equal(glassAlpha(60), 0.6);
  assert.equal(glassAlpha(10), 0.3);
  assert.equal(glassAlpha(250), 1);
  assert.equal(glassAlpha(NaN), 1);
});

test('settings: opacity 30..100 and effect from the list; anything odd falls back to the default', () => {
  assert.deepEqual(LIMITS.windowOpacity, [30, 100]);
  assert.equal(clampSettings({ windowOpacity: 5 }).windowOpacity, 30);
  assert.equal(clampSettings({ windowOpacity: 140 }).windowOpacity, 100);
  assert.equal(clampSettings({ windowOpacity: 72.4 }).windowOpacity, 72);
  assert.equal(clampSettings({ windowOpacity: '60' }).windowOpacity, 100);
  assert.equal(clampSettings({ windowEffect: 'mica' }).windowEffect, 'mica');
  assert.equal(clampSettings({ windowEffect: 'acrylic' }).windowEffect, 'acrylic');
  assert.equal(clampSettings({ windowEffect: 'blur' }).windowEffect, 'none');
  // General's "Reset section" brings them back to opaque
  assert.ok((SECTION_KEYS.general as readonly string[]).includes('windowOpacity'));
  assert.ok((SECTION_KEYS.general as readonly string[]).includes('windowEffect'));
});

test('settings backup: opacity and effect travel in export/import', () => {
  const state = {
    settings: { ...DEFAULTS, windowOpacity: 65, windowEffect: 'mica' as const },
    hosts: [], accounts: [], customThemes: [], ignoredDirs: [], activeId: 'w1',
    workspaces: [{ id: 'w1', name: 'Main', cols: [1], rows: [1], panes: [] }],
  };
  const file = buildBackup(state, { appVersion: '0.4.5', now: new Date('2026-11-17T00:00:00Z') });
  const r = parseBackup(serializeBackup(file));
  assert.ok(r.ok);
  assert.equal(r.sections.settings?.windowOpacity, 65);
  assert.equal(r.sections.settings?.windowEffect, 'mica');
});

test('xterm background with glass: same color, alpha 0, in the 21 themes', () => {
  assert.equal(THEME_IDS.length, 21);
  for (const id of THEME_IDS) {
    const bg = THEMES[id].theme.background;
    const c = clearBackground(bg);
    const n = parseInt(bg.slice(1), 16);
    assert.equal(c, `rgba(${(n >> 16) & 255},${(n >> 8) & 255},${n & 255},0)`, id);
  }
  assert.equal(clearBackground('nope'), 'rgba(0,0,0,0)');
});

test('CSS: with alpha 1 the glass colors are the usual ones and only html.glass removes the body background', () => {
  const css = readFileSync(new URL('../app.css', import.meta.url), 'utf8');
  assert.match(css, /--win-a: 1;/);
  assert.match(css, /--bg-g: color-mix\(in srgb, var\(--bg\) calc\(var\(--win-a\) \* 100%\), transparent\);/);
  assert.match(css, /html\.glass, html\.glass body \{ background: transparent; \}/);
  // the body still paints the opaque background by default
  assert.match(css, /body \{\n  background: var\(--bg\);/);
});
