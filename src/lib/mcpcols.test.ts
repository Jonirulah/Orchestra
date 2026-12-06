// MCP view columns = sidebar accounts (same visible and translated name, same color, same order), and
// the browser demo uses ONE single account list for the sidebar and for the MCP view.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { demoAccounts, demoMcpBase, DEMO_CODEX_DEFAULT } from './demodata.ts';
import { ACCOUNT_COLORS, claudeAccountName, displayName } from './model.ts';
import type { Account } from './model.ts';
import { CODEX_LAUNCHER_COLOR, CODEX_LAUNCHER_NAME, columnIdentity, orderColumns } from './mcpcols.ts';
import { setLocale } from './i18n.ts';

const labels = { defaultAccount: 'Default account', opencodeGlobal: 'opencode (global)' };

/** What the store creates in the demo (syncAccounts + demoProviderAccounts), without Svelte. */
function sidebarAccounts(q: URLSearchParams): Account[] {
  const out: Account[] = [];
  for (const a of demoAccounts(q).filter((x) => x.provider === 'claude')) {
    out.push({ id: a.dir, name: claudeAccountName(a.dir, a.isDefault), dir: a.dir, isDefault: a.isDefault, provider: 'claude', color: ACCOUNT_COLORS[out.length % ACCOUNT_COLORS.length] });
  }
  for (const a of demoAccounts(q).filter((x) => x.provider !== 'claude')) {
    out.push({ id: a.dir, name: a.name!, dir: a.dir, isDefault: false, provider: a.provider, color: a.color! });
  }
  return out;
}
/** Sidebar account rows (visible name + color), in their order: by tool; the "Codex
 *  (ChatGPT)" launcher after the Codex accounts if there's no default Codex account. */
function sidebarRows(accs: Account[]): { name: string; color: string }[] {
  const rows: { name: string; color: string }[] = [];
  for (const p of ['claude', 'codex', 'opencode'] as const) {
    for (const a of accs.filter((x) => x.provider === p)) rows.push({ name: displayName(a.name), color: a.color });
    if (p === 'codex' && !accs.some((x) => x.provider === 'codex' && x.isDefault)) rows.push({ name: CODEX_LAUNCHER_NAME, color: CODEX_LAUNCHER_COLOR });
  }
  return rows;
}

for (const variant of ['', 'mcp6', 'mcp8', 'mcpauth']) {
  test(`demo ${variant || 'normal'}: MCP columns = sidebar accounts (translated name, color and order)`, () => {
    setLocale('es');
    const q = new URLSearchParams(variant);
    const accs = sidebarAccounts(q);
    const cols = orderColumns(demoMcpBase(q), accs).map((a) => {
      const c = columnIdentity(a, accs, labels);
      return { name: c.name, color: c.color };
    });
    assert.deepEqual(cols, sidebarRows(accs));
    assert.ok(cols.some((c) => c.name === 'Principal'), '"Main" is shown translated');
    setLocale('en');
  });
}

test('no accounts: no accounts in the demo sidebar either', () => {
  const q = new URLSearchParams('mcpnone');
  assert.deepEqual(demoAccounts(q), []);
  assert.deepEqual(demoMcpBase(q), []);
});

test('default Codex without an account → "Codex (ChatGPT)"; ignored folder → folder name, no color', () => {
  const base = { label: null, source: '', servers: [], error: null };
  const def = columnIdentity({ ...base, id: `codex:${DEMO_CODEX_DEFAULT}`, provider: 'codex', dir: DEMO_CODEX_DEFAULT, isDefault: true }, [], labels);
  assert.equal(def.name, 'Codex (ChatGPT)');
  assert.equal(def.color, CODEX_LAUNCHER_COLOR);
  const ign = columnIdentity({ ...base, id: 'claude:C:/x/.claude-zz', provider: 'claude', dir: 'C:/x/.claude-zz', isDefault: false }, [], labels);
  assert.deepEqual([ign.name, ign.color, ign.tool], ['zz', null, 'Claude']);
});

// v6: columns = sidebar account rows in ALL demo states, also when the sidebar
// keeps accounts with no MCP data (saved state from another session: 9 accounts in the bar and 5 with data).
import { sidebarColumns, sidebarEntries, sidebarEntryName } from './mcpcols.ts';
const STATES = ['', 'mcp6', 'mcp8', 'mcpauth', 'mcp0', 'mcpnone'];
for (const side of STATES) for (const data of STATES) for (const view of [{ sort: 'manual', group: true }, { sort: 'name', group: false }] as const) {
  test(`columns = sidebar: bar "${side || 'normal'}", data "${data || 'normal'}", order ${view.sort}${view.group ? ' grouped' : ''}`, () => {
    setLocale('es');
    const accs = sidebarAccounts(new URLSearchParams(side));
    const entries = sidebarEntries(accs, view, { quota: {}, now: 0 });
    const known = new Set(demoAccounts(new URLSearchParams(data)).map((a) => a.dir));
    const cols = sidebarColumns(demoMcpBase(new URLSearchParams(data)), entries, (a) => known.has(a.dir));
    assert.deepEqual(cols.map((c) => columnIdentity(c, accs, labels).name), entries.map(sidebarEntryName));
    for (const c of cols) {
      const has = c.provider === 'opencode' || (c.provider === 'codex' && c.isDefault) || known.has(c.dir);
      if (data === 'mcpnone') assert.ok(c.unreadable, `no data: ${c.dir} dimmed`);
      else assert.equal(!c.unreadable, has, `${c.dir}: dimmed only if there's no data`);
      if (c.unreadable && c.provider === 'claude') assert.equal(c.unreadable, 'noSession');
    }
    setLocale('en');
  });
}
