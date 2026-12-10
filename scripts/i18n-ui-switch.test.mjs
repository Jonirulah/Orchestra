// Switch test without the app: for the main UI areas (sidebar, topbar, grid, pane, palette, agents, usage, app)
// checks that the Spanish text differs from the English one except the ones identical on purpose (listed below), that the
// keys exist in both languages and that t()/tk() return each language after setLocale.
// Usage: node --test scripts/i18n-ui-switch.test.mjs   (Node >= 22.18, runs the .ts files directly)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { en } from '../src/lib/locales/en/index.ts';
import { es } from '../src/lib/locales/es/index.ts';
import { t, tk, setLocale } from '../src/lib/i18n.ts';

const AREAS = ['sidebar', 'topbar', 'grid', 'pane', 'palette', 'agents', 'usage', 'app'];
const area = (k) => k.split('.')[0];
const mine = Object.keys(en).filter((k) => AREAS.includes(area(k)));

// Identical on purpose: names, symbols, technical abbreviations.
const SAME = new Set([
  'sidebar.accounts.auto', // «Claude · auto»
  'grid.empty.auto', // «auto»
  'pane.badgeWithSub', // «{status} · {n} sub»
  'agents.ctx', // «ctx {n}»
  'sidebar.accounts.chip.claude', 'sidebar.accounts.chip.codex', 'sidebar.accounts.chip.opencode', 'sidebar.accounts.chip.antigravity', 'sidebar.accounts.group.antigravity', // product names
  'sidebar.accounts.group.claude', 'sidebar.accounts.group.codex', 'sidebar.accounts.group.opencode', // product names
  'sidebar.accounts.groupHead', // «{label} ({n})»
  'agents.live.title', // «Second Opinion» (addon name)
  'agents.live.error', // «Error» is the same word
  'agents.live.tokens', // «{inp}→{out} tokens»
  'sidebar.ssh.geo.net.tailscale', // «Tailscale» (product name)
  'sidebar.usage.five', 'sidebar.usage.seven', // «5 H» / «7 D» column heads (h, d in both)
]);

test('there are keys for the UI areas', () => {
  assert.ok(mine.length > 80, `only ${mine.length}`);
});

test('Spanish exists and differs from English (except the ones identical on purpose)', () => {
  const same = [];
  for (const k of mine) {
    assert.ok(es[k], `missing es ${k}`);
    if (es[k] === en[k]) same.push(k);
  }
  const unexpected = same.filter((k) => !SAME.has(k));
  assert.deepEqual(unexpected, [], `unjustified identical texts: ${unexpected.join(', ')}`);
  for (const k of SAME) assert.ok(same.includes(k) || !(k in en), `${k} is no longer identical: remove it from SAME`);
});

test('t()/tk() switch language with setLocale', () => {
  try {
    setLocale('en');
    assert.equal(t('palette.empty'), 'Nothing matches');
    assert.equal(tk('agents.status.waiting'), 'needs permission');
    assert.equal(t('sidebar.activeAgents', { n: 3 }), 'ACTIVE AGENTS (3)');
    setLocale('es');
    assert.equal(t('palette.empty'), 'Sin coincidencias');
    assert.equal(tk('agents.status.waiting'), 'necesita permiso');
    assert.equal(t('sidebar.activeAgents', { n: 3 }), 'AGENTES ACTIVOS (3)');
  } finally {
    setLocale('en');
  }
});

test('every agent status has text in both languages', () => {
  for (const s of ['busy', 'waiting', 'idle', 'running', 'shell', 'new']) {
    assert.ok(en[`agents.status.${s}`] && es[`agents.status.${s}`], s);
  }
});

test('English keeps the original UI texts', () => {
  assert.equal(en['topbar.overflowHint'], "Panes that don't fit move to «background» without closing.");
  assert.equal(en['grid.splitTitle'], 'Drag to adjust · double-click to equalize');
  assert.equal(en['pane.exitedCode'].replace('{code}', '1'), 'Process exited (code 1)');
  assert.equal(en['sidebar.connectPlaceholder'], 'Connect: user@host:port  ↵');
});
