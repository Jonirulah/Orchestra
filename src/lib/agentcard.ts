// Floating card of an agent (sidebar → "Active agents"). Pure module: tested with node --test.
//
// Rule: what isn't known isn't shown. No function makes up data: they return `null` or an empty list.

/** Claude's classic context window and the extended one. */
export const WINDOW_200K = 200_000;
export const WINDOW_1M = 1_000_000;

/**
 * Model context window, in tokens. `null` if unknown (unknown model and nothing that gives it away).
 * - The id with "1m" (e.g. `claude-opus-5-5[1m]`) → 1M.
 * - More than 200k of context in use → it must be 1M (the transcript doesn't always carry the suffix).
 * - Any other `claude-*` → 200k.
 */
export function contextWindow(model: string | undefined, ctxTokens: number): number | null {
  const m = (model ?? '').toLowerCase();
  if (/(^|[^a-z0-9])1m([^a-z0-9]|$)/.test(m)) return WINDOW_1M;
  if (ctxTokens > WINDOW_200K) return WINDOW_1M;
  if (m.startsWith('claude-') || m.startsWith('claude')) return WINDOW_200K;
  return null;
}

/** Short model name: "claude-opus-5-5" → "Opus 5.5"; "claude-sonnet-4-5-20250929" → "Sonnet 4.5". Anything else, as is. */
export function prettyModel(model: string | undefined): string | null {
  if (!model) return null;
  const m = /^claude-([a-z]+)-(\d+)(?:-(\d{1,2}))?(?:-\d{6,})?(\[1m\])?$/i.exec(model.trim());
  if (!m) return model.trim() || null;
  const fam = m[1].charAt(0).toUpperCase() + m[1].slice(1).toLowerCase();
  return `${fam} ${m[2]}${m[3] ? `.${m[3]}` : ''}${m[4] ? ' 1M' : ''}`;
}

/** Window, short and rounded: 200000 → "200k", 1000000 → "1M". */
export function fmtWindow(w: number): string {
  return w >= 1e6 ? `${Math.round((w / 1e6) * 10) / 10}M` : `${Math.round(w / 1000)}k`;
}

export interface CtxBar {
  /** Context window (tokens). */
  window: number;
  /** Usage in % (0..100, rounded). */
  pct: number;
  /** Position of the auto-compact mark in % of the bar, if it falls inside. */
  markPct: number | null;
}

/** Context bar. `null` if there is no known window or no context (then only the number is shown, or nothing). */
export function ctxBar(ctxTokens: number, window: number | null, compactAt: number | null): CtxBar | null {
  if (!window || !(ctxTokens > 0)) return null;
  const pct = Math.max(0, Math.min(100, Math.round((ctxTokens / window) * 100)));
  const markPct = compactAt && compactAt > 0 && compactAt < window ? Math.round((compactAt / window) * 1000) / 10 : null;
  return { window, pct, markPct };
}

/** Trims the user's request to its first line with text and to `max` characters (with "…"). `null` if empty. */
export function clampPrompt(s: string | undefined, max = 140): string | null {
  if (!s) return null;
  const first = s.split(/\r?\n/).map((l) => l.trim()).find((l) => l.length > 0);
  if (!first) return null;
  const one = first.replace(/\s+/g, ' ');
  const chars = Array.from(one);
  return chars.length > max ? `${chars.slice(0, max).join('').trimEnd()}…` : one;
}

/** Short duration: "45 s", "3 min", "2 h 14 min", "3 d 4 h". `null` if it isn't a valid number. */
export function fmtDuration(sec: number | null | undefined): string | null {
  if (sec == null || !Number.isFinite(sec) || sec < 0) return null;
  const s = Math.floor(sec);
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  if (h < 24) return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
  const d = Math.floor(h / 24);
  return h % 24 ? `${d} d ${h % 24} h` : `${d} d`;
}

/** Shortened folder: the user folder becomes "~" and only the last `keep` segments remain. */
export function shortCwd(cwd: string | undefined, keep = 3): string | null {
  if (!cwd) return null;
  let p = cwd.replace(/\\/g, '/').replace(/\/+$/, '');
  p = p.replace(/^[A-Za-z]:\/Users\/[^/]+/i, '~').replace(/^\/(home|Users)\/[^/]+/, '~');
  const parts = p.split('/').filter((x, i) => x.length > 0 || i === 0);
  if (parts.length <= keep + 1) return p || null;
  return `${parts[0]}/…/${parts.slice(-keep).join('/')}`;
}

// ---------- state duration ----------

export interface StatusMark { status: string; since: number | null }

/**
 * Keeps track of since when each agent has been in its state (epoch seconds).
 * - If the state changes (or the agent is new and we had already seen it before in another state) → `since = now`.
 * - The first time an agent is seen we don't know when its state started: for "idle" and "waiting" the time of
 *   the last response (`lastRequestAt`) is used; for the rest it stays `null` until a change is seen.
 * Returns a new map with only the agents present.
 */
export function trackStatus(
  prev: Readonly<Record<string, StatusMark>>,
  agents: readonly { paneId: string; status: string; lastRequestAt?: number }[],
  now: number,
): Record<string, StatusMark> {
  const out: Record<string, StatusMark> = {};
  for (const a of agents) {
    const p = prev[a.paneId];
    if (p && p.status === a.status) out[a.paneId] = p;
    else if (p) out[a.paneId] = { status: a.status, since: now };
    else {
      const guess = (a.status === 'idle' || a.status === 'waiting') && a.lastRequestAt && a.lastRequestAt <= now ? a.lastRequestAt : null;
      out[a.paneId] = { status: a.status, since: guess };
    }
  }
  return out;
}

// ---------- which sections are shown ----------

export interface CardTokens { input: number; output: number; cacheRead: number; cacheCreate: number; requests: number }
export interface CardAgent {
  status: string;
  ctxTokens: number;
  current?: string;
  lastPrompt?: string;
  waitingFor?: string;
  startedAt?: number;
  cwd?: string;
  todos: readonly { status: string }[];
  subagents: readonly { state: string }[];
  tokens?: CardTokens;
  subTokens?: CardTokens;
}

export interface CardSections {
  ctx: boolean;
  now: boolean;
  tasks: boolean;
  subs: boolean;
  session: boolean;
}

const hasTok = (t?: CardTokens) => !!t && (t.requests > 0 || t.output > 0 || t.input + t.cacheCreate > 0);

/** Card sections with something to show. `branch` = the pane's git branch (comes from elsewhere). */
export function cardSections(a: CardAgent, branch?: string | null): CardSections {
  return {
    ctx: a.ctxTokens > 0,
    now: !!a.current || !!clampPrompt(a.lastPrompt),
    tasks: a.todos.length > 0,
    subs: a.subagents.length > 0,
    session: !!a.startedAt || hasTok(a.tokens) || hasTok(a.subTokens) || !!a.cwd || !!branch,
  };
}

/** Task progress: done, total and the one in progress (index or -1). */
export function todoProgress(todos: readonly { status: string }[]): { done: number; total: number; current: number } {
  return { done: todos.filter((t) => t.status === 'completed').length, total: todos.length, current: todos.findIndex((t) => t.status === 'in_progress') };
}

/**
 * Card position (px, window coordinates): to the right of the sidebar, aligned with the row;
 * if it doesn't fit below, it goes up; it never goes off the top or the right.
 */
export function cardPosition(
  row: { top: number; bottom: number },
  sidebarRight: number,
  card: { width: number; height: number },
  view: { width: number; height: number },
  margin = 8,
): { left: number; top: number } {
  let left = sidebarRight + margin;
  if (left + card.width > view.width - margin) left = Math.max(margin, view.width - margin - card.width);
  let top = row.top;
  if (top + card.height > view.height - margin) top = Math.max(margin, Math.min(row.bottom, view.height - margin) - card.height);
  if (top + card.height > view.height - margin) top = Math.max(margin, view.height - margin - card.height);
  return { left, top: Math.max(margin, top) };
}
