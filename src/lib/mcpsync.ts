// Snapshot Orchestra pushes to the backend's MCP server. Pure module (no Svelte or Tauri).
// Golden rule: it's built by COPYING FIELDS ONE BY ONE (allowlist). A whole Host is never spread:
// passwords, commands and notes don't leave the UI. Bounded exception (run_command, v0.2.0): for a host with `ask`/`full` access
// the data to launch `ssh` travels to the LOCAL backend (key path, jump and the NAME of the vault entry, never the
// secret). The backend never returns them over MCP (list_hosts builds its reply field by field).
import { activeSecretKey } from './model.ts';
import type { AgentAccess, Host, Pane, Provider, Workspace } from './model.ts';
import { kindOf } from './agentkinds.ts';

export interface McpHost {
  id: string;
  name: string;
  host: string;
  user?: string;
  port?: number;
  group?: string;
  tags: string[];
  agentAccess: AgentAccess;
  /** Only with `ask`/`full` access: how to connect for `run_command`. */
  identity?: string;
  identitiesOnly?: boolean;
  jump?: string;
  /** NAME of the vault entry (never the secret). */
  secretKey?: string;
}

export type McpPaneKind = 'ssh' | 'shell' | 'claude' | 'codex';

export interface McpPane {
  id: string;
  title: string;
  kind: McpPaneKind;
  /** Only in SSH terminals of a saved host. */
  hostId?: string;
  workspace: string;
  state: string;
}

export interface McpSnapshot {
  hosts: McpHost[];
  panes: McpPane[];
}

const ACCESS: readonly AgentAccess[] = ['none', 'read', 'ask', 'full'];

/** `providers`: provider of each account by id (an agent pane's `ref`). The MCP server only knows shell/claude/codex:
 *  opencode and Antigravity panes go out as `shell` (local terminal, read-only and under the same setting). */
export function paneKind(p: Pick<Pane, 'kind' | 'ref'>, providers: Readonly<Record<string, Provider>> = {}): McpPaneKind {
  if (p.kind === 'ssh') return 'ssh';
  if (p.kind === 'agent') {
    // kinds: what the MCP server calls each agent's panes is its descriptor's `paneKind` (claude, codex or shell).
    const prov = p.ref === 'codex' ? 'codex' : (p.ref ? providers[p.ref] : undefined) ?? 'claude';
    return kindOf(prov).paneKind;
  }
  return 'shell';
}

export function mcpHost(h: Host): McpHost {
  const out: McpHost = {
    id: h.id,
    name: h.name || h.host,
    host: h.host,
    tags: Array.isArray(h.tags) ? h.tags.filter((t) => typeof t === 'string') : [],
    // Anything unknown falls back to 'none': the permission fails closed.
    agentAccess: ACCESS.includes(h.agentAccess) ? h.agentAccess : 'none',
  };
  if (h.user) out.user = h.user;
  if (h.port) out.port = h.port;
  if (h.group) out.group = h.group;
  if (out.agentAccess === 'ask' || out.agentAccess === 'full') {
    const jump = h.proxyJump?.trim();
    const sk = activeSecretKey(h);
    if (h.identityFile) out.identity = h.identityFile;
    if (h.authMethod === 'key' && h.identityFile) out.identitiesOnly = true;
    if (jump) out.jump = jump;
    if (sk) out.secretKey = sk;
  }
  return out;
}

export function buildMcpSnapshot(input: {
  hosts: readonly Host[];
  workspaces: readonly Workspace[];
  live: Readonly<Record<string, { state: string } | undefined>>;
  providers?: Readonly<Record<string, Provider>>;
}): McpSnapshot {
  const hosts = input.hosts.map(mcpHost);
  const known = new Set(hosts.map((h) => h.id));
  const panes: McpPane[] = [];
  for (const ws of input.workspaces) {
    for (const p of ws.panes) {
      const kind = paneKind(p, input.providers);
      const pane: McpPane = {
        id: p.id,
        title: p.title,
        kind,
        workspace: ws.name,
        state: input.live[p.id]?.state ?? 'starting',
      };
      if (kind === 'ssh' && p.ref && known.has(p.ref)) pane.hostId = p.ref;
      panes.push(pane);
    }
  }
  return { hosts, panes };
}

/** Command text to register the server by hand in Claude Code (global use). */
export function claudeAddCommand(url: string, token: string): string {
  return `claude mcp add --transport http orchestra ${url} --header "Authorization: Bearer ${token}"`;
}
