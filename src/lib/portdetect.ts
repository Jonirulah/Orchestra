// SSH port forwarding: detect in an SSH pane's output that something is listening on a remote port
// (Vite's "Local: http://localhost:5173/", "Listening on port 4000", "Uvicorn running on http://127.0.0.1:8000"…)
// and the state of each tunnel. PURE module (no Svelte or Tauri): tested with node --test.
import { activeSecretKey } from './model.ts';
import type { Host } from './model.ts';

// ---------- cleaning the output ----------

// eslint-disable-next-line no-control-regex
const ANSI = /\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[PX^_][^\x1b]*\x1b\\|\x1b[@-Z\\-_]|[\x00-\x08\x0b-\x1f\x7f]/g;

/** Strips ANSI codes (colors, OSC, movements) and control characters. Vite paints the port in bold. */
export function stripAnsi(s: string): string {
  return s.replace(ANSI, '');
}

// ---------- which ports count ----------

/**
 * Ports that aren't offered automatically even if they appear: 22 (ssh itself) and those of databases and services that aren't
 * opened in a browser (Postgres announces "listening on … port 5432"). They can still be forwarded by hand.
 */
export const IGNORED_PORTS: ReadonlySet<number> = new Set([22, 25, 53, 111, 2049, 3306, 5432, 6379, 9042, 11211, 27017]);

/** Does it make sense to offer this port? 1024–65535 except the ones above; below 1024 only 80 and 443. */
export function portAllowed(p: number): boolean {
  if (!Number.isInteger(p) || p < 1 || p > 65535) return false;
  if (IGNORED_PORTS.has(p)) return false;
  return p >= 1024 || p === 80 || p === 443;
}

// ---------- detection ----------

/** URL hosts that mean "this server": localhost, 127.x, 0.0.0.0, [::], [::1] and private IPs (Vite's "Network:" line). */
const LOCAL_HOST = String.raw`(?:localhost|127(?:\.\d{1,3}){3}|0\.0\.0\.0|\[::1?\]|\[::ffff:127\.0\.0\.1\]|10(?:\.\d{1,3}){3}|192\.168(?:\.\d{1,3}){2}|172\.(?:1[6-9]|2\d|3[01])(?:\.\d{1,3}){2})`;
/** URL with a scheme: http(s):// or tcp:// (Puma) followed by a local host and port. */
const URL_RE = new RegExp(String.raw`\b(?:https?|tcp|ws)://${LOCAL_HOST}:(\d{1,5})(?![\d.])`, 'gi');
/** host:port without a scheme (Angular "listening on localhost:4200", Next "started server on 0.0.0.0:3000", Ollama "127.0.0.1:11434").
 *  Doesn't count if glued to a path or word (`/srv/localhost:3000/x`, `foo127.0.0.1:80`). `[::]` without `\b` before it. */
const BARE_RE = new RegExp(String.raw`(?:^|[\s"'(=,>])(?:${LOCAL_HOST}|\*):(\d{1,5})(?![\d.:/\w])`, 'gi');
/** Phrases: "listening on port 4000", "Tomcat started on port(s): 8080", "Serving HTTP on 0.0.0.0 port 8000", "running at port 3000". */
const PHRASE_RE = /\b(?:listen(?:ing)?|running|serving|started|start(?:ing)?|available|ready|bound|server(?:\s+is)?)\b[^\n]{0,48}?\bports?(?:\(s\))?\s*[:=]?\s*(\d{2,5})\b(?![.:]\d)/gi;
/** Go and similar: "Listening on :8080", "serving on :3000". */
const COLON_RE = /\b(?:listen(?:ing)?|serving|running|started)\b(?:\s+\w+){0,2}\s+(?:on|at)\s+:(\d{2,5})\b/gi;

/** Ports announced by ONE line (with or without ANSI: it's cleaned here). No repeats and only the valid ones. */
export function detectPorts(line: string): number[] {
  const s = stripAnsi(line);
  if (s.length > 2000 || !/\d/.test(s)) return [];
  const out: number[] = [];
  const add = (v: string) => {
    const p = Number(v);
    if (portAllowed(p) && !out.includes(p)) out.push(p);
  };
  for (const re of [URL_RE, BARE_RE, PHRASE_RE, COLON_RE]) {
    re.lastIndex = 0;
    for (const m of s.matchAll(re)) add(m[1]);
  }
  return out;
}

/**
 * Per-pane reader: output arrives in chunks that split lines. It buffers up to the end of line (\n or \r) and returns the new
 * ports of the complete lines. An unfinished line longer than `MAX_PENDING` characters is dropped (it isn't a server notice).
 */
export class PortScanner {
  static readonly MAX_PENDING = 4096;
  private pending = '';
  feed(chunk: string): number[] {
    const buf = this.pending + chunk;
    const parts = buf.split(/\r\n|\r|\n/);
    this.pending = parts.pop() ?? '';
    if (this.pending.length > PortScanner.MAX_PENDING) this.pending = '';
    const out: number[] = [];
    for (const l of parts) for (const p of detectPorts(l)) if (!out.includes(p)) out.push(p);
    return out;
  }
}

// ---------- tunnels ----------

/** What Rust sends (`portfwd::Snap`). */
export type TunnelState = 'connecting' | 'up' | 'down' | 'error';
export interface TunnelSnap {
  id: string; destKey: string; remotePort: number; localPort: number; state: TunnelState;
  error?: string | null; attempt: number; retryIn?: number | null; pid?: number | null;
}

/** SSH destination of a saved host (same fields as Rust's `Dest`; only the secret's NAME). */
export interface FwdDest { user?: string; host: string; port: number; identity?: string; identitiesOnly: boolean; jump?: string; secretKey?: string }
export function fwdDest(h: Host): FwdDest {
  const jump = h.proxyJump?.trim();
  const sk = activeSecretKey(h);
  return {
    host: h.host, port: h.port ?? 22,
    ...(h.user ? { user: h.user } : {}),
    ...(h.identityFile ? { identity: h.identityFile } : {}),
    identitiesOnly: h.authMethod === 'key' && !!h.identityFile,
    ...(jump ? { jump } : {}),
    ...(sk ? { secretKey: sk } : {}),
  };
}

/** Same key as Rust's `Dest::key()` and as the tunnel id (`portfwd::tunnel_id`). */
export const destKey = (d: Pick<FwdDest, 'user' | 'host' | 'port' | 'jump'>): string => `${d.user ?? ''}@${d.host}:${d.port}|${d.jump ?? ''}`;
export const tunnelId = (d: Pick<FwdDest, 'user' | 'host' | 'port' | 'jump'>, remote: number): string => `${destKey(d)}#${remote}`;

/** URL opened in the browser. */
export const localUrl = (localPort: number): string => `http://localhost:${localPort}/`;

export { parsePort, cleanForwards } from './model.ts';

/** How each tunnel looks in the list: "ok", "connecting", "down (retrying in 4 s)" or "error". */
export type TunnelLook = 'ok' | 'wait' | 'down' | 'bad';
export function tunnelLook(s: Pick<TunnelSnap, 'state'>): TunnelLook {
  return s.state === 'up' ? 'ok' : s.state === 'connecting' ? 'wait' : s.state === 'down' ? 'down' : 'bad';
}

/** What the frontend knows about a tunnel besides what Rust says. */
export interface TunnelMeta { hostId: string; auto: boolean }

/**
 * Tunnels that must be stopped because their host no longer has any live SSH pane: only the AUTOMATIC ones (detected or
 * requested by hand), never the ones saved in the host. `liveHosts` = ids of hosts with some live pane.
 */
export function autoTunnelsToStop(
  tunnels: readonly Pick<TunnelSnap, 'id' | 'remotePort'>[],
  meta: Readonly<Record<string, TunnelMeta | undefined>>,
  hosts: readonly Pick<Host, 'id' | 'forwards'>[],
  liveHosts: ReadonlySet<string>,
): string[] {
  const out: string[] = [];
  for (const t of tunnels) {
    const m = meta[t.id];
    if (!m || liveHosts.has(m.hostId)) continue;
    const saved = hosts.find((h) => h.id === m.hostId)?.forwards?.some((f) => f.remote === t.remotePort);
    if (!saved) out.push(t.id);
  }
  return out;
}

/** Saved forwards that must start: those of hosts with some live pane that don't have a tunnel yet. */
export function savedToStart(
  hosts: readonly Host[],
  liveHosts: ReadonlySet<string>,
  have: ReadonlySet<string>,
): { host: Host; remote: number; local?: number; id: string }[] {
  const out: { host: Host; remote: number; local?: number; id: string }[] = [];
  for (const h of hosts) {
    if (!liveHosts.has(h.id) || !h.forwards?.length) continue;
    const d = fwdDest(h);
    for (const f of h.forwards) {
      const id = tunnelId(d, f.remote);
      if (!have.has(id)) out.push({ host: h, remote: f.remote, ...(f.local ? { local: f.local } : {}), id });
    }
  }
  return out;
}

/** Should this port be announced? Not if it was ignored or announced already in this session, nor if there's already a tunnel to that host port. */
export function shouldOffer(hostId: string, port: number, seen: ReadonlySet<string>, tunneled: ReadonlySet<string>): boolean {
  return portAllowed(port) && !seen.has(`${hostId}:${port}`) && !tunneled.has(`${hostId}:${port}`);
}
