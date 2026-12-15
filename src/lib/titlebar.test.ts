import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { LABEL_KEY, middleButton, showWindowControls } from './titlebar.ts';
import { DEFAULTS, SECTION_KEYS, clampSettings } from './settings.ts';
import en from './locales/en/topbar.ts';
import es from './locales/es/topbar.ts';

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), 'utf8');

test("by default Orchestra draws its own title bar; the setting is reset with General's", () => {
  assert.equal(DEFAULTS.systemTitleBar, false);
  assert.equal(clampSettings({}).systemTitleBar, false);
  assert.ok((SECTION_KEYS.general as readonly string[]).includes('systemTitleBar'));
});

test('only a real boolean switches the system title bar on', () => {
  assert.equal(clampSettings({ systemTitleBar: true }).systemTitleBar, true);
  assert.equal(clampSettings({ systemTitleBar: false }).systemTitleBar, false);
  for (const v of ['true', 1, null, {}, []]) assert.equal(clampSettings({ systemTitleBar: v }).systemTitleBar, false, String(v));
});

test('the buttons show only on a window without Windows caption (never two sets)', () => {
  const show = (inTauri: boolean, decorated: boolean | null, systemTitleBar: boolean, settled = true) =>
    showWindowControls({ inTauri, decorated, systemTitleBar, settled });
  assert.equal(show(true, false, false), true);
  assert.equal(show(true, true, false), false);
  // What the window says wins over the setting (a switch still on its way, or the start applied by titlebar.rs).
  assert.equal(show(true, false, true), true);
  assert.equal(show(true, true, true), false);
  // Not known yet: once the settings are in, the setting decides; before, nothing (a caption may already be there).
  assert.equal(show(true, null, false), true);
  assert.equal(show(true, null, true), false);
  assert.equal(show(true, null, false, false), false);
  // Browser demo: no window, the buttons are drawn so it looks like the app.
  assert.equal(show(false, null, true, false), true);
});

test('the middle button restores a maximized window and maximizes otherwise', () => {
  assert.equal(middleButton(true), 'restore');
  assert.equal(middleButton(false), 'maximize');
});

test('every button has a tooltip in English and Spanish', () => {
  for (const k of Object.values(LABEL_KEY)) {
    assert.ok((en as Record<string, string>)[k], `en ${k}`);
    assert.ok((es as Record<string, string>)[k], `es ${k}`);
  }
});

test('the main window starts without caption, keeps its shadow, and may use the window calls the buttons make', () => {
  const conf = JSON.parse(read('../../src-tauri/tauri.conf.json'));
  const main = conf.app.windows.find((w: { label: string }) => w.label === 'main');
  assert.equal(main.decorations, false);
  assert.equal(main.shadow, true); // the shadow gives the resize borders, the rounded corners and the 1 px edge on Windows 11
  const cap = JSON.parse(read('../../src-tauri/capabilities/default.json'));
  assert.deepEqual(cap.windows, ['main']);
  for (const p of ['minimize', 'toggle-maximize', 'close', 'start-dragging']) {
    assert.ok(cap.permissions.includes(`core:window:allow-${p}`), p);
  }
  assert.ok(!cap.permissions.includes('core:window:allow-destroy'), 'nothing may skip the close request');
  // The decorations are switched by a Rust command for the main window only (titlebar.rs), not by a webview permission.
  assert.ok(!cap.permissions.includes('core:window:allow-set-decorations'));
  // Created hidden, shown by titlebar.rs once the saved title bar choice is applied (never with the wrong chrome first).
  assert.equal(main.visible, false);
  const main_rs = read('../../src-tauri/src/main.rs');
  assert.match(main_rs, /\.setup\(move \|app\| \{\s*(\/\/[^\n]*\n\s*)*titlebar::apply_saved_and_show\(app\.handle\(\)\);/);
  // The live switch is wired end to end: registered command, and the page calls it by that name.
  assert.match(main_rs, /titlebar::set_system_title_bar,/);
  assert.match(read('./backend.ts'), /invoke<boolean>\('set_system_title_bar', \{ enabled: on \}\)/);
});

test('close goes through the close request (tray / quit in main.rs), never around it', () => {
  const src = read('../components/WindowControls.svelte');
  assert.match(src, /\{ op: 'close', kind: \(\) => 'close' \}/);
  assert.match(src, /w\[op\]\(\)/);
  assert.doesNotMatch(src, /destroy\s*\(/);
  assert.doesNotMatch(src, /exit\s*\(/);
  // Like Windows' caption buttons they never take the focus from the terminal.
  assert.match(src, /tabindex="-1"[^>]*onmousedown=\{\(e\) => e\.preventDefault\(\)\}/);
});

test('the top bar and the sidebar header drag the window; the buttons sit above drawers and dialogs', () => {
  const top = read('../components/TopBar.svelte');
  assert.match(top, /<header class="top" class:owncap=\{app\.ownTitleBar\} class:narrow data-tauri-drag-region use:watchWidth>/);
  assert.match(top, /<span class="grow" data-tauri-drag-region><\/span>/);
  assert.match(top, /\.top\.owncap \{ padding-right: 148px; \}/); // room for 3 × 46 px
  // Not on the tab strip (its scrollbar would drag the window) and never a subtree region ("deep": the layout picker's
  // text lives inside the header).
  assert.match(top, /<div class="tabs">/);
  assert.doesNotMatch(top, /data-tauri-drag-region="deep"/);
  const side = read('../components/Sidebar.svelte');
  assert.match(side, /<div class="brand" data-tauri-drag-region>/);
  const wc = read('../components/WindowControls.svelte');
  const z = Number(/\.caption \{[^}]*z-index: (\d+)/.exec(wc)?.[1]);
  // Above every dialog backdrop and drawer (a fixed z-index in app.css or a component), below the toast (80).
  const backs = [read('../app.css'), read('../components/FileEditor.svelte')].flatMap((c) => [...c.matchAll(/\.modal-back[^{]*\{[^}]*z-index: (\d+)/g)].map((m) => Number(m[1])));
  assert.ok(backs.length >= 2 && backs.every((b) => z > b), `caption ${z} over backdrops ${backs}`);
  assert.ok(z < 80);
  // With a dialog open the strip spans the window, so the bar's place still drags it instead of dismissing the dialog.
  assert.match(wc, /:global\(body:has\(\.modal-back\)\) \.caption \{ left: 0; \}/);
  // The drawers' offset is real only with the class the app sets while it draws its own bar.
  assert.match(read('../app.css'), /html\.owntitle \{ --caption-h: 40px; \}/);
  assert.match(read('../App.svelte'), /classList\.toggle\('owntitle', app\.ownTitleBar\)/);
  // The save-error banner stays below the bar (it would cover the buttons exactly when saving fails).
  assert.match(read('../App.svelte'), /\.save-error \{\s*position: fixed; top: calc\(var\(--caption-h\) \+ 10px\)/);
  const app = read('../App.svelte');
  assert.match(app, /\{#if app\.ownTitleBar\}<WindowControls \/>\{\/if\}/);
  // The start and recovery screens (no top bar yet) still move and close the window.
  assert.match(app, /\{:else if app\.bootIssue\}\s*<StateRecovery \/>[^{]*<!--[^>]*-->\s*\{#if app\.ownTitleBar\}<WindowControls strip \/>\{\/if\}/);
  assert.match(app, /<div class="boot">Orchestra…<\/div>\s*\{#if app\.ownTitleBar\}<WindowControls strip \/>\{\/if\}/);
  for (const d of ['ConsultDrawer', 'ConsumptionSession', 'FilesDrawer', 'SubagentDrawer']) {
    assert.match(read(`../components/${d}.svelte`), /\.drawer \{[^}]*position: fixed; top: var\(--caption-h\);/, d);
  }
});
