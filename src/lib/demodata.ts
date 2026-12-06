// Data for the browser demo (no Tauri): ONE single source for the sidebar accounts and for the MCPs of
// each account in the MCP view, so the view's columns are exactly the sidebar accounts.
// Nothing here comes from a real file. No dependencies (used by backend.ts and the tests).
import type { McpAccount, McpDef } from './backend.ts';

export interface DemoAccount {
  provider: 'claude' | 'codex' | 'opencode' | 'antigravity';
  dir: string;
  isDefault: boolean;
  /** Codex / opencode / Antigravity: name and color they're created with in the sidebar (Claude: set by `syncAccounts`). */
  name?: string;
  color?: string;
  email?: string;
  plan?: string;
}

/** Demo variants via the URL (screenshots only): `?mcp6` two more accounts (one without MCP), `?mcp8` eight accounts and 18 MCPs. */
export function demoQuery(): URLSearchParams | null {
  return typeof location !== 'undefined' ? new URLSearchParams(location.search) : null;
}

/** Demo accounts, in the order they appear in the sidebar. The default Codex (~/.codex) is NOT an account: in
 *  the sidebar it's the loose "Codex (ChatGPT)" launcher; in the MCP view it's that folder's column. */
export function demoAccounts(q: URLSearchParams | null = demoQuery()): DemoAccount[] {
  if (q?.has('mcpnone')) return []; // no accounts: not in the sidebar either
  const many = !!q?.has('mcp6') || !!q?.has('mcp8');
  const list: DemoAccount[] = [
    { provider: 'claude', dir: 'C:/Users/demo/.claude', isDefault: true, email: 'me@example.com', plan: 'Max 20x' },
    { provider: 'claude', dir: 'C:/Users/demo/.claude-b', isDefault: false, email: 'work@example.com', plan: 'Pro' },
  ];
  if (many) list.push({ provider: 'claude', dir: 'C:/Users/demo/.claude-ops', isDefault: false, email: 'ops@example.com', plan: 'Team' });
  if (q?.has('mcp8')) list.push(
    { provider: 'claude', dir: 'C:/Users/demo/.claude-client', isDefault: false, email: 'client@example.com', plan: 'Pro' },
    { provider: 'claude', dir: 'C:/Users/demo/.claude-lab', isDefault: false, email: 'lab@example.com', plan: 'Max 5x' },
  );
  list.push({ provider: 'codex', dir: 'C:/Users/demo/.codex-work', isDefault: false, name: 'Work', color: '#ff9f6b' });
  if (many) list.push({ provider: 'codex', dir: 'C:/Users/demo/.codex-personal', isDefault: false, name: 'personal', color: '#5fd4d4' });
  list.push({ provider: 'opencode', dir: 'C:/Users/demo/.opencode-side', isDefault: false, name: 'Side', color: '#c58af9' });
  list.push({ provider: 'antigravity', dir: 'C:/Users/demo/.antigravity-lab', isDefault: false, name: 'Lab', color: '#4f8df5' });
  return list;
}
/** Folder of the default Codex ("Codex (ChatGPT)" launcher in the sidebar). */
export const DEMO_CODEX_DEFAULT = 'C:/Users/demo/.codex';
/** opencode's global config (one for all the opencode accounts). */
export const DEMO_OPENCODE_CONFIG = 'C:/Users/demo/.config/opencode';

export function demoMcpDef(name: string, fp: string, over: Partial<McpDef> = {}): McpDef {
  return {
    name, transport: 'stdio', command: 'npx', args: ['-y', `@modelcontextprotocol/server-${name}`], url: null, cwd: null,
    envKeys: [], headerKeys: [], envPassthrough: [], enabled: true, scope: 'user', projectPath: null, rawKind: 'stdio',
    authStatus: null, disabledIn: [], managedBy: null, fingerprint: fp, ...over,
  };
}

/** MCPs of each demo account (MCP view columns), without the changes applied in the session. */
export function demoMcpBase(q: URLSearchParams | null = demoQuery()): McpAccount[] {
  const gh = demoMcpDef('github', 'a1b2c3d4e5f60718', { envKeys: ['GITHUB_PERSONAL_ACCESS_TOKEN'] });
  const ghOld = demoMcpDef('github', '0f9e8d7c6b5a4932', { args: ['-y', '@modelcontextprotocol/server-github@0.5.0'], envKeys: ['GITHUB_TOKEN'] });
  const fs = demoMcpDef('filesystem', '1122334455667788', { args: ['-y', '@modelcontextprotocol/server-filesystem', 'C:\\Dev'] });
  const pw = demoMcpDef('playwright', '99aabbccddeeff00', { args: ['@playwright/mcp@latest'] });
  const linear = demoMcpDef('linear', '5566778899aabbcc', { transport: 'http', command: null, args: [], url: 'https://mcp.linear.app/mcp', headerKeys: ['Authorization'], rawKind: 'http' });
  const unity = demoMcpDef('unity', 'ddeeff0011223344', { command: 'uvx', args: ['mcp-unity'], scope: 'local', projectPath: 'C:\\Dev\\game', enabled: false });
  const db = demoMcpDef('postgres', '7788990011aabbcc', { command: 'uvx', args: ['mcp-server-postgres', '--dsn', '•••'], envKeys: ['PGPASSWORD'], scope: 'project', projectPath: 'C:\\Dev\\orchestra', enabled: null });
  const sentry = demoMcpDef('sentry', '3344556677889900', { transport: 'http', command: null, args: [], url: 'https://mcp.sentry.dev/mcp', scope: 'plugin', managedBy: 'plugin:sentry@anthropic-plugin-directory', rawKind: 'http' });
  const trello = demoMcpDef('claude.ai Trello', '0000000000000000', { transport: 'http', command: null, args: [], scope: 'claudeai', managedBy: 'claude.ai', rawKind: 'claudeai', enabled: null, disabledIn: ['C:/Dev/game'] });
  const src = (provider: McpAccount['provider'], dir: string) => (provider === 'codex' ? 'codex mcp list --json' : provider === 'opencode' ? `${dir}/opencode.json` : `${dir}.json`);
  const servers: Record<string, McpDef[]> = {
    'claude:C:/Users/demo/.claude': [gh, { ...gh, scope: 'local', projectPath: 'C:/Dev/game' }, fs, pw, unity, db, sentry, trello],
    'claude:C:/Users/demo/.claude-b': [ghOld, linear, { ...db, enabled: true }, { ...gh, scope: 'local', projectPath: 'C:/Dev/orchestra' }],
    'claude:C:/Users/demo/.claude-ops': [],
    'claude:C:/Users/demo/.claude-client': [gh, linear],
    'claude:C:/Users/demo/.claude-lab': [ghOld, fs],
    'codex:C:/Users/demo/.codex-work': [{ ...gh, enabled: true, authStatus: 'unsupported' }, { ...pw }],
    'codex:C:/Users/demo/.codex-personal': [{ ...fs }, { ...ghOld }],
    [`codex:${DEMO_CODEX_DEFAULT}`]: [{ ...pw }],
    'opencode:global': [{ ...fs, scope: 'global' }],
  };
  // `?mcpauth`: linear with the OAuth session already signed in on account b.
  if (q?.has('mcpauth')) servers['claude:C:/Users/demo/.claude-b'][1] = { ...linear, authStatus: 'signedIn' };
  // `?mcp8`: 18 MCPs spread across the accounts (scrolling on both axes).
  if (q?.has('mcp8')) {
    const extra = ['brave-search', 'fetch', 'memory', 'slack', 'notion', 'figma', 'stripe', 'docker', 'kubernetes', 'sqlite'];
    extra.forEach((n, i) => {
      const d = demoMcpDef(n, `e${i.toString(16).padStart(15, '0')}`);
      const ids = Object.keys(servers).filter((id, j) => (j + i) % 3 !== 2 && !id.endsWith('.claude-ops')); // ops: no MCP at all
      for (const id of ids) servers[id].push(id.startsWith('opencode') ? { ...d, scope: 'global' } : { ...d });
    });
  }
  const accs: McpAccount[] = [];
  for (const a of demoAccounts(q)) {
    if (a.provider === 'opencode' || a.provider === 'antigravity') continue; // opencode: one global at the end; Antigravity: no MCP
    const id = `${a.provider}:${a.dir}`;
    accs.push({ id, provider: a.provider, dir: a.dir, isDefault: a.isDefault, label: a.email ?? null, source: src(a.provider, a.dir), servers: servers[id] ?? [], error: null });
  }
  // The default Codex after the Codex accounts (like the launcher in the sidebar); opencode, one (global), at the end.
  accs.push({ id: `codex:${DEMO_CODEX_DEFAULT}`, provider: 'codex', dir: DEMO_CODEX_DEFAULT, isDefault: true, label: null, source: src('codex', DEMO_CODEX_DEFAULT), servers: servers[`codex:${DEMO_CODEX_DEFAULT}`], error: null });
  accs.push({ id: 'opencode:global', provider: 'opencode', dir: DEMO_OPENCODE_CONFIG, isDefault: true, label: null, source: src('opencode', DEMO_OPENCODE_CONFIG), servers: servers['opencode:global'], error: null });
  // `?mcp0`: accounts without any MCP; `?mcpnone`: no account.
  if (q?.has('mcpnone')) return [];
  if (q?.has('mcp0')) for (const a of accs) a.servers = [];
  return accs;
}
