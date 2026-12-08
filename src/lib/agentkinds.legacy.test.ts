// Snapshot of what every per-agent list and lookup produced for the four agents Orchestra already knew (Claude, Codex,
// opencode, Antigravity). The snapshot file was written on rel-060 (5eec2a5), BEFORE those lists moved to the agent
// descriptors (agentkinds.json): this test is the proof that moving them changed nothing for those four.
//
// A deliberate behaviour change shows up as a diff of fixtures/agentkinds_legacy_snapshot.json in the commit that makes
// it. To rewrite the file:  AGENTKINDS_SNAPSHOT=write node --test src/lib/agentkinds.legacy.test.ts
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import {
  PROVIDERS, accountDir, accountTitle, agyEnv, mcpLoginSpec, providerEnv, providerLabel, providerOf, providerSpec,
  restorableSpec, restoreSpecFor, resumeCandidate, stripResume, withResume,
} from './model.ts';
import { ADDABLE, agyAccountsToAdd, checkable } from './providers.ts';
import { ACCOUNTS_FILTERS, buildAccountView, effectiveFilter, matchesText, providerCounts, providerGroupKey, sortAccounts } from './accountview.ts';
import { columnIdentity, orderColumns, sidebarColumns, sidebarEntries, sidebarEntryName } from './mcpcols.ts';
import { accountsViewMenu } from './ctxitems.ts';
import { CONSUMPTION_PROVIDERS, CONSUMPTION_READY } from './consumption.ts';
import { decideCompact } from './autocompact.ts';
import { paneKind } from './mcpsync.ts';
import { isClaudePane } from './mdcolor.ts';
import { pasteTarget } from './imagepaste.ts';
import { pickAccount } from './policy.ts';
import { contextWindow } from './agentcard.ts';
import { t } from './i18n.ts';

const FILE = fileURLToPath(new URL('./fixtures/agentkinds_legacy_snapshot.json', import.meta.url));
const LEGACY = ['claude', 'codex', 'opencode', 'antigravity'];
const legacy = (list: readonly string[]) => list.filter((x) => LEGACY.includes(x) || x === 'all');
const HOME = 'C:\\Users\\u';
const SID = '0a1b2c3d-1111-2222-3333-444455556666';

const acc = (id: string, provider: string, name: string, dir: string, isDefault: boolean) => ({ id, name, dir, isDefault, provider, color: '#111111' });
const ACCOUNTS: Record<string, any[]> = {
  claude: [acc('c0', 'claude', 'Main', `${HOME}\\.claude`, true), acc('c1', 'claude', 'Work', `${HOME}\\.claude-work`, false)],
  codex: [acc('x0', 'codex', 'Default Codex', `${HOME}\\.codex`, true), acc('x1', 'codex', 'Work', `${HOME}\\.codex-work`, false)],
  opencode: [acc('o0', 'opencode', 'Default opencode', `${HOME}\\.local\\share\\opencode`, true), acc('o1', 'opencode', 'Work', `${HOME}\\.opencode-work`, false)],
  antigravity: [acc('g0', 'antigravity', 'Default Antigravity', `${HOME}\\.gemini`, true), acc('g1', 'antigravity', 'Work', `${HOME}\\.antigravity-work`, false)],
};
const ALL = LEGACY.flatMap((p) => ACCOUNTS[p]);

function perKind(p: string) {
  const [def, own] = ACCOUNTS[p];
  const agentPane = (a: any) => ({ kind: 'agent', ref: a.id, lastSession: { id: SID, dir: a.dir, since: 5 }, spec: providerSpec(a, { cwd: 'E:\\w' }) });
  const spec = (a: any, login: boolean) => providerSpec(a, { cwd: 'E:\\w', login, agyExe: p === 'antigravity' ? 'C:\\Program Files\\agy\\agy.exe' : undefined });
  const resumed = withResume(spec(own, false), SID);
  return {
    label: providerLabel(p as never),
    of: providerOf({ provider: p }),
    groupKey: providerGroupKey(p as never),
    groupText: t(providerGroupKey(p as never)),
    title: accountTitle(own),
    accountDir: accountDir(p as never, HOME, 'Mi Cuenta Ñ'),
    envDefault: providerEnv(def),
    envOwn: providerEnv(own),
    agyEnvDefault: agyEnv(def),
    agyEnvOwn: agyEnv(own),
    specDefault: spec(def, false),
    specOwn: spec(own, false),
    specNoExe: providerSpec(own, {}),
    loginDefault: spec(def, true),
    loginOwn: spec(own, true),
    restorableAgent: restorableSpec(spec(own, false)),
    restorableLogin: restorableSpec(spec(own, true)),
    mcpLoginOwn: p === 'antigravity' ? null : mcpLoginSpec(p as never, own, "my server's", { cwd: 'E:\\w' }),
    mcpLoginNoAccount: p === 'antigravity' ? null : mcpLoginSpec(p as never, null, 'srv', { hint: 'use /mcp' }),
    resumeCandidate: resumeCandidate(agentPane(own) as never, true, own),
    resumeCandidateSettingOff: resumeCandidate(agentPane(own) as never, false, own),
    restorePlan: restoreSpecFor(agentPane(own) as never, { setting: true, account: own, exists: true }),
    withResume: resumed,
    stripResume: stripResume(resumed),
    compactReason: decideCompact({
      enabled: true, nowSec: 10_000, userIdleSec: 9_000, ctxK: 100, afterMin: 20, userIdleMin: 10, done: new Set(),
      agent: { agent: p as never, status: 'idle', sessionId: SID, ctxTokens: 150_000, lastRequestAt: 10_000 - 30 * 60, cacheTtl: 3600 },
    }),
    mcpPaneKind: paneKind({ kind: 'agent', ref: own.id } as never, { [own.id]: p } as never),
    claudePane: isClaudePane({ kind: 'agent', ref: own.id } as never, ALL),
    pasteTarget: pasteTarget({ kind: 'agent', ref: own.id, spec: spec(own, false) } as never, ALL, []),
    checkable: checkable(ALL).some((a) => a.id === own.id),
    autoPick: pickAccount('balanced' as never, [{ acc: own, loggedIn: true, quota: undefined }] as never, undefined, 1000)?.acc.id ?? null,
    matchesProviderText: matchesText(own, p.slice(0, 4)),
  };
}

function views() {
  const ctx = { quota: {}, now: 1000, hasDefaultCodex: true };
  const sec = (s: any) => ({ provider: s.provider, labelKey: s.labelKey, heading: s.heading, accounts: s.accounts.map((a: any) => a.id), specialRows: s.specialRows });
  const noDefCodex = ALL.filter((a) => a.id !== 'x0');
  const mcp = (id: string, provider: string, dir: string, isDefault: boolean) => ({ id, provider, dir, isDefault, label: null, source: '', servers: [], error: null });
  const list = [
    mcp('opencode:global', 'opencode', `${HOME}\\.config\\opencode`, true), mcp(`codex:${HOME}\\.codex-work`, 'codex', `${HOME}\\.codex-work`, false),
    mcp(`claude:${HOME}\\.claude-work`, 'claude', `${HOME}\\.claude-work`, false), mcp(`codex:${HOME}\\.codex`, 'codex', `${HOME}\\.codex`, true),
    mcp(`claude:${HOME}\\.claude`, 'claude', `${HOME}\\.claude`, true), mcp(`claude:${HOME}\\.claude-gone`, 'claude', `${HOME}\\.claude-gone`, false),
  ];
  const entries = sidebarEntries(ALL, { sort: 'manual', group: true }, { quota: {}, now: 1000 });
  const entriesNoDef = sidebarEntries(noDefCodex, { sort: 'manual', group: true }, { quota: {}, now: 1000 });
  const labels = { defaultAccount: 'Default account', opencodeGlobal: 'opencode (all)' };
  const menu = accountsViewMenu({ filter: 'all', sort: 'manual', group: true, counts: providerCounts(ALL), setSort() {}, setGroup() {}, setFilter() {} } as never);
  const counts = providerCounts(ALL) as Record<string, number>;
  return {
    grouped: buildAccountView(ALL, { filter: 'all', sort: 'manual', group: true }, ctx).map(sec),
    flat: buildAccountView(ALL, { filter: 'all', sort: 'name', group: false }, ctx).map(sec),
    noDefaultCodex: buildAccountView(noDefCodex, { filter: 'all', sort: 'manual', group: true }, { ...ctx, hasDefaultCodex: false }).map(sec),
    filtered: Object.fromEntries(LEGACY.map((p) => [p, buildAccountView(ALL, { filter: p as never, sort: 'manual', group: true }, ctx).map(sec)])),
    sortedFree: sortAccounts(ALL, 'free', { quota: {}, now: 1000 }).map((a) => a.id),
    counts: Object.fromEntries(LEGACY.map((p) => [p, counts[p]])),
    effectiveFilter: Object.fromEntries([...LEGACY, 'nope'].map((p) => [p, effectiveFilter(p as never, ALL)])),
    effectiveFilterEmpty: Object.fromEntries(LEGACY.map((p) => [p, effectiveFilter(p as never, ACCOUNTS.claude)])),
    menuShow: menu.filter((m: any) => String(m.id).startsWith('show:')).map((m: any) => ({ id: m.id, label: m.label, disabled: !!m.disabled }))
      .filter((m: any) => m.id === 'show:all' || LEGACY.includes(m.id.slice(5))),
    sidebarEntries: entries.map((e: any) => (e.kind === 'account' ? e.account.id : e.kind)),
    sidebarEntriesNoDefaultCodex: entriesNoDef.map((e: any) => (e.kind === 'account' ? e.account.id : e.kind)),
    sidebarEntryNames: entriesNoDef.map(sidebarEntryName),
    orderColumns: orderColumns(list as never, ALL).map((a) => a.id),
    sidebarColumns: sidebarColumns(list as never, entries).map((c: any) => `${c.id}${c.unreadable ? ` (${c.unreadable})` : ''}`),
    sidebarColumnsNoDefaultCodex: sidebarColumns(list.filter((m) => !(m.provider === 'codex' && m.isDefault)) as never, entriesNoDef).map((c: any) => `${c.id}${c.unreadable ? ` (${c.unreadable})` : ''}`),
    columnIdentity: list.map((a) => { const i = columnIdentity(a as never, ALL, labels); return { id: a.id, name: i.name, color: i.color, tool: i.tool, accounts: i.accounts.map((x) => x.id) }; }),
    agyToAdd: agyAccountsToAdd(ACCOUNTS.claude, [`${HOME}\\.antigravity-ignored`],
      { defaultDir: `${HOME}\\.gemini`, dirs: [`${HOME}\\.antigravity-a`, `${HOME}\\.antigravity-ignored`, `${HOME}\\.ANTIGRAVITY-B`] }, 'Default Antigravity'),
  };
}

function snapshot() {
  return {
    lists: {
      PROVIDERS: legacy(PROVIDERS), ADDABLE: legacy(ADDABLE), ACCOUNTS_FILTERS: legacy(ACCOUNTS_FILTERS),
      CONSUMPTION_PROVIDERS: legacy(CONSUMPTION_PROVIDERS), CONSUMPTION_READY: legacy(CONSUMPTION_READY),
    },
    providerOfUnknown: [undefined, {}, { provider: 'gemini' }, { provider: 42 }, { provider: 'Claude' }].map((a) => providerOf(a as never)),
    contextWindow: { claude: contextWindow('claude-opus-5-5', 1000), claude1m: contextWindow('claude-opus-5-5[1m]', 1000), unknown: contextWindow('gemini-4-neon', 1000), none: contextWindow(undefined, 0) },
    kinds: Object.fromEntries(LEGACY.map((p) => [p, perKind(p)])),
    views: views(),
  };
}

test('legacy agents: every list and lookup still produces what it produced before the descriptors', () => {
  const now = JSON.parse(JSON.stringify(snapshot()));
  if (process.env.AGENTKINDS_SNAPSHOT === 'write') {
    fs.writeFileSync(FILE, `${JSON.stringify(now, null, 2)}\n`);
    return;
  }
  const before = JSON.parse(fs.readFileSync(FILE, 'utf8'));
  // Section by section, so a failure names what moved.
  for (const k of Object.keys({ ...before.kinds, ...now.kinds })) assert.deepEqual(now.kinds[k], before.kinds[k], `agent ${k}`);
  for (const k of Object.keys({ ...before.views, ...now.views })) assert.deepEqual(now.views[k], before.views[k], `view ${k}`);
  assert.deepEqual(now, before);
});
