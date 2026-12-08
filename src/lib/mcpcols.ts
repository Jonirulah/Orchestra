// Identity of the MCP view's columns: each column is a sidebar account, with the SAME visible name
// (and its translation: "Main" → "Principal") and the SAME color dot; the tool goes as subtitle.
import type { McpAccount } from './backend.ts';
import type { Account } from './model.ts';
import { displayName, providerLabel, providerOf } from './model.ts';
import { buildAccountView } from './accountview.ts';
import { AGENT_KINDS, KIND_IDS, kindOf } from './agentkinds.ts';
import type { ViewCtx, ViewOpts } from './accountview.ts';

/** Color of the sidebar's loose "Codex (ChatGPT)" launcher (Sidebar.svelte). */
export const CODEX_LAUNCHER_COLOR = '#10a37f';
/** Name of the loose Codex launcher in the sidebar (product name: not translated). */
export const CODEX_LAUNCHER_NAME = 'Codex (ChatGPT)';

export interface ColumnIdentity {
  /** Visible name, same as in the sidebar. */
  name: string;
  /** Sidebar color dot (null: the account isn't in the sidebar). */
  color: string | null;
  /** Tool ("Claude", "Codex", "opencode"), for the subtitle. */
  tool: string;
  /** Sidebar accounts it represents (opencode: its config is global, one column for all). */
  accounts: Account[];
}

const norm = (d: string) => d.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();

/** kinds: start of an account folder's name (`.claude`, `.claude-`, `.codex`, `.codex-`) of the agents with a column per account. */
const FOLDER_PREFIX = new RegExp(`^(${AGENT_KINDS.filter((k) => k.mcp.reader && !k.mcp.shared)
  .map((k) => k.account.dirPrefix.slice(0, -1).replace(/\./g, '\\.')).join('|')})-?`);

/** Fallback when the folder isn't an Orchestra account (e.g. ignored): "default" or the folder name. */
function folderName(a: McpAccount, defaultLabel: string): string {
  if (a.isDefault) return defaultLabel;
  const base = a.dir.split(/[\\/]/).filter(Boolean).pop() ?? a.dir;
  return base.replace(FOLDER_PREFIX, '').replace(/^\./, '') || base;
}

/** `labels.defaultAccount`: "Default account"; `labels.opencodeGlobal`: "opencode (global)". */
export function columnIdentity(a: McpAccount, appAccounts: readonly Account[], labels: { defaultAccount: string; opencodeGlobal: string }): ColumnIdentity {
  const tool = providerLabel(a.provider);
  // kinds: a kind whose MCP configuration is one for all its accounts (`mcp.shared`: opencode) has ONE column.
  if (kindOf(a.provider).mcp.shared) {
    const oc = appAccounts.filter((x) => providerOf(x) === a.provider);
    if (oc.length === 1) return { name: displayName(oc[0].name), color: oc[0].color, tool, accounts: oc };
    return { name: labels.opencodeGlobal, color: oc[0]?.color ?? null, tool, accounts: oc };
  }
  const mine = appAccounts.find((x) => providerOf(x) === a.provider && norm(x.dir) === norm(a.dir));
  if (mine) return { name: displayName(mine.name), color: mine.color, tool, accounts: [mine] };
  // The usual Codex (~/.codex) without its own account: in the sidebar it's the "Codex (ChatGPT)" launcher.
  if (a.provider === 'codex' && a.isDefault) return { name: CODEX_LAUNCHER_NAME, color: CODEX_LAUNCHER_COLOR, tool, accounts: [] };
  return { name: folderName(a, labels.defaultAccount), color: null, tool, accounts: [] };
}

/** Columns in sidebar order: by tool (Claude, Codex, opencode) and within, in the saved order
 *  of the accounts; the default Codex without an account goes after the Codex ones (where its launcher is). */
export function orderColumns(list: readonly McpAccount[], appAccounts: readonly Account[]): McpAccount[] {
  const P = KIND_IDS; // kinds: the order of the descriptors (Claude, Codex, opencode...)
  const rank = (a: McpAccount) => {
    const i = appAccounts.findIndex((x) => providerOf(x) === a.provider && norm(x.dir) === norm(a.dir));
    return i >= 0 ? i : appAccounts.length + (a.isDefault ? 0 : 1);
  };
  return list.map((a, i) => ({ a, i })).sort((x, y) => P.indexOf(x.a.provider) - P.indexOf(y.a.provider) || rank(x.a) - rank(y.a) || x.i - y.i).map((x) => x.a);
}

// ---- Columns = sidebar account rows (v6) ----
// One column per sidebar account, in the same order, ALWAYS (also in empty states and after
// matching / removing): if there's no MCP data for an account, the column still shows, dimmed and with the reason.

/** Sidebar account row: a saved account or the loose "Codex (ChatGPT)" launcher. */
export type SidebarEntry = { kind: 'account'; account: Account } | { kind: 'codexLauncher' };

/** The sidebar account rows in their order (no text or provider filter: all of them), with the same
 *  function that paints the bar (buildAccountView). The "auto" row isn't an account. */
export function sidebarEntries(appAccounts: readonly Account[], opts: { sort: ViewOpts['sort']; group: boolean }, ctx: Pick<ViewCtx, 'quota' | 'now'>): SidebarEntry[] {
  const hasDefaultCodex = appAccounts.some((a) => providerOf(a) === 'codex' && a.isDefault);
  const out: SidebarEntry[] = [];
  for (const s of buildAccountView(appAccounts, { filter: 'all', sort: opts.sort, group: opts.group }, { ...ctx, hasDefaultCodex })) {
    // kinds: only the agents whose MCP configuration the manager reads (`mcp.reader` of the descriptor) have a column.
    for (const a of s.accounts) if (kindOf(providerOf(a)).mcp.reader) out.push({ kind: 'account', account: a });
    for (const r of s.specialRows) if (r === 'codex') out.push({ kind: 'codexLauncher' });
  }
  return out;
}

/** Reason for a column without MCP data. */
export type Unreadable = 'noSession' | 'unreadable';
/** View column: the MCP account (or an empty one if there's no data) + why it can't be read. */
export type McpColumn = McpAccount & { unreadable?: Unreadable };

/** MCP view columns from the sidebar. `list`: what the backend read; `loggedIn(acc)`: session of the
 *  Claude profile (undefined = unknown). Several opencode accounts share the config (global): one column, in
 *  the place of the first one. Whatever the backend reads that isn't in the sidebar (ignored folders) doesn't show. */
export function sidebarColumns(list: readonly McpAccount[], entries: readonly SidebarEntry[], loggedIn: (a: Account) => boolean | undefined = () => undefined): McpColumn[] {
  const out: McpColumn[] = [];
  const used = new Set<string>();
  const empty = (provider: McpAccount['provider'], dir: string, isDefault: boolean, why: Unreadable): McpColumn =>
    ({ id: `none:${provider}:${dir}`, provider, dir, isDefault, label: null, source: '', servers: [], error: null, unreadable: why });
  for (const e of entries) {
    if (e.kind === 'codexLauncher') {
      const m = list.find((x) => x.provider === 'codex' && x.isDefault);
      if (m) { if (!used.has(m.id)) { used.add(m.id); out.push(m); } } else out.push(empty('codex', '~/.codex', true, 'unreadable'));
      continue;
    }
    const a = e.account;
    const p = providerOf(a);
    const k = kindOf(p);
    if (!k.mcp.reader) continue; // they don't arrive (sidebarEntries removes them)
    const m = k.mcp.shared ? list.find((x) => x.provider === p) : list.find((x) => x.provider === p && norm(x.dir) === norm(a.dir));
    if (m) { if (!used.has(m.id)) { used.add(m.id); out.push(m); } continue; }
    if (k.mcp.shared && out.some((c) => c.provider === p)) continue; // already has its column (shared)
    out.push(empty(p, a.dir, a.isDefault, k.account.manager === 'claude' && loggedIn(a) === false ? 'noSession' : 'unreadable'));
  }
  return out;
}

/** Name of the sidebar row (what is compared with the column's). */
export function sidebarEntryName(e: SidebarEntry): string {
  return e.kind === 'codexLauncher' ? CODEX_LAUNCHER_NAME : displayName(e.account.name);
}

/** Path for display: on Windows (drive "C:" or UNC path) always with "\"; the rest, as is. */
export function winPath(p: string): string {
  return /^[A-Za-z]:([\\/]|$)|^\\\\/.test(p) ? p.replace(/\//g, '\\') : p;
}
