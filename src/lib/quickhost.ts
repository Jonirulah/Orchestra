// Quick connections (`user@host:port` typed in the sidebar) as UNSAVED host records. Pure module (no Svelte or Tauri).
//
// A quick connection is a Host record so that everything keyed by host works on it (Files, port forwards, metrics, latency,
// dropping files), but it lives in its own list (`AppState.quickHosts`), never in `hosts`: it is never written to
// state.json, a backup, "Export hosts", a saved tab or the MCP snapshot, all of which only read `hosts`. It never has a vault
// secret (the dialog that could set one saves it), agent access, Claude status or remote Claude. It goes away when its last
// pane closes, and at the next start (it was never saved). Saving it (the host dialog) moves it to `hosts` with the same id.
import { emptyHost, parseQuickConnect, sshTarget } from './model.ts';
import type { Host, Workspace } from './model.ts';

/** Id prefix of quick hosts: a restored pane whose ref starts with it and names no host lost its quick connection. */
export const QUICK_PREFIX = 'q-';
export const isQuickId = (id: string | undefined): boolean => !!id && id.startsWith(QUICK_PREFIX);

/** An ssh word typed by hand: never an option (`-oProxyCommand=…`), no spaces or control characters. */
// eslint-disable-next-line no-control-regex
const sshWord = (s: string | undefined): boolean => !!s && !s.startsWith('-') && !/[\s\u0000-\u001f\u007f]/.test(s);

/** `[user@]host[:port]` → the parts, or null if it is not a valid target (an option-looking word, port out of range). */
export function parseQuickTarget(text: string): { user?: string; host: string; port?: number } | null {
  const q = parseQuickConnect(text);
  if (!q?.host || !sshWord(q.host)) return null;
  if (q.user !== undefined && (!sshWord(q.user) || q.user.includes('@'))) return null;
  if (q.port !== undefined && !(q.port >= 1 && q.port <= 65535)) return null;
  return { host: q.host, ...(q.user ? { user: q.user } : {}), ...(q.port ? { port: q.port } : {}) };
}

/**
 * The quick host for `text`: an existing UNSAVED one with the same user, host and port (another pane on it), or a new record.
 * Saved hosts are never reused: a quick connection must not pick up a saved host's password, remote command or agent access.
 * `newId` makes the id (tests pass a fixed one). null = not a valid target.
 */
export function quickHostFor(text: string, quick: readonly Host[], newId: () => string): { host: Host; reused: boolean } | null {
  const q = parseQuickTarget(text);
  if (!q) return null;
  const same = quick.find((h) => h.host.toLowerCase() === q.host.toLowerCase() && (h.user ?? '') === (q.user ?? '') && (h.port ?? 0) === (q.port ?? 0));
  if (same) return { host: same, reused: true };
  const h: Host = { ...emptyHost(), id: newId(), host: q.host, ...(q.user ? { user: q.user } : {}), ...(q.port ? { port: q.port } : {}) };
  h.name = sshTarget(h) + (q.port ? `:${q.port}` : '');
  return { host: h, reused: false };
}

/** Ids of the hosts some pane points at (any tab, panes in the background too). */
export function referencedHostIds(workspaces: readonly Workspace[]): Set<string> {
  const out = new Set<string>();
  for (const w of workspaces) for (const p of w.panes) if (p.ref) out.add(p.ref);
  return out;
}

/** Quick hosts that still have a pane; the rest are dropped. */
export function pruneQuick(quick: readonly Host[], workspaces: readonly Workspace[]): Host[] {
  const used = referencedHostIds(workspaces);
  return quick.filter((h) => used.has(h.id));
}

/** A copy of the tabs where no pane points at a quick host (for a backup or a saved tab: those records are never saved, so
 *  such a pane comes back as a plain SSH pane with its own command line). */
export function withoutQuickRefs(workspaces: readonly Workspace[], isQuick: (id: string) => boolean): Workspace[] {
  return workspaces.map((w) => ({
    ...w,
    panes: w.panes.map((p) => {
      if (!p.ref || !isQuick(p.ref)) return p;
      const { ref: _ref, ...rest } = p;
      return rest;
    }),
  }));
}
