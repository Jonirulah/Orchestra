// Claude Code running on an SSH host: what its terminal output says about it. Pure module (node --test).
//
// Two private OSC sequences reach the pane's xterm (ConPTY passes them through ssh.exe unchanged):
//  - OSC 7501, Claude Code's "program status". At start the CLI probes with `ESC ] 7501 ; ? ESC \`; if the terminal
//    answers with an OSC 7501 whose data starts with `?`, the CLI then sends `ESC ] 7501 ; state=<s>:app=claude-code
//    [:kind=…][:progress=N][:title=<b64>][:msg=<b64>] ESC \` on every change, and `state=clear` when it leaves. Statuses
//    that carry `:id=<child>` are the CLI's children (read from the 2.x binary: `root` has no id, `children` do, and a child
//    that ends sends `state=clear:id=<child>`); they are not the session, so they are ignored here.
//  - OSC 7502, Orchestra's own: the statusLine entry Orchestra writes on the server (remotestatusline.ts) sends the JSON
//    Claude Code gives its status line, base64, plus the git branch: `ESC ] 7502 ; <base64>;<branch> BEL`.
//
// Everything here is UNTRUSTED server output (any program in the pane can print these sequences, e.g. `cat` of a file):
// lengths are capped before decoding, base64 and UTF-8 are strict, texts lose their control characters and are cut,
// numbers are clamped, and a sequence only ever updates the pane it arrived on.

import type { AgentInfo, Tokens } from './backend.ts';

/** OSC numbers. */
export const OSC_PROGRAM_STATUS = 7501;
export const OSC_CLAUDE_BAR = 7502;

/** Caps on the raw OSC data (characters), checked BEFORE decoding anything. xterm's own cap is ~10 MB. */
export const MAX_STATUS_DATA = 4096;
export const MAX_BAR_DATA = 96 * 1024;
/** Caps on the texts that reach the UI (titles, toasts, notifications). */
export const MAX_TEXT = 200;
export const MAX_BRANCH = 120;

/** The probe Claude Code sends: the OSC 7501 data is exactly `?`. */
export function isStatusProbe(data: string): boolean {
  return data === '?';
}

/** The answer the probe waits for, as a terminal would send it. */
export const PROBE_REPLY = '\x1b]7501;?\x1b\\';

/**
 * Text encoded as win32-input-mode key events (`ESC [ Vk ; Sc ; Uc ; Kd ; Cs ; Rc _`, one key down and one key up per
 * UTF-16 unit). ConPTY swallows an OSC written raw to its input, so the probe answer never reached the server; it does
 * deliver these key events to ssh.exe as the exact characters (measured: the server read `ESC ] 7 5 0 1 ; ? ESC \`).
 */
export function win32InputKeys(text: string): string {
  let out = '';
  for (let i = 0; i < text.length; i++) {
    const u = text.charCodeAt(i);
    out += `\x1b[0;0;${u};1;0;1_\x1b[0;0;${u};0;0;1_`;
  }
  return out;
}

/** What Orchestra writes to an SSH pane to answer the probe. */
export const PROBE_REPLY_KEYS = win32InputKeys(PROBE_REPLY);

/** Minimum time between two probe answers on one pane (a program printing probes in a loop gets one answer per window). */
export const PROBE_ANSWER_GAP_MS = 5000;

/** Answer this probe? Only when the last answer on the pane is older than the gap. */
export function shouldAnswerProbe(lastAnswerAt: number | undefined, now: number): boolean {
  return lastAnswerAt === undefined || now - lastAnswerAt >= PROBE_ANSWER_GAP_MS || now < lastAnswerAt;
}

/** Control characters out (C0, DEL, C1, and the bidi/line separators that could fake a layout), whitespace collapsed, cut. */
export function cleanText(s: string, max = MAX_TEXT): string {
  // eslint-disable-next-line no-control-regex
  const flat = s.replace(/[\u0000-\u001f\u007f-\u009f\u2028\u2029\u202a-\u202e\u2066-\u2069]/g, ' ').replace(/\s+/g, ' ').trim();
  const chars = Array.from(flat);
  return chars.length > max ? chars.slice(0, max).join('') : flat;
}

const B64 = /^[A-Za-z0-9+/]*={0,2}$/;
const B64URL = /^[A-Za-z0-9_-]*={0,2}$/;

/** Strict base64 (standard or URL alphabet) to UTF-8. `null` on any malformed input or invalid UTF-8. */
export function decodeB64Utf8(b64: string, url = false): string | null {
  if (!(url ? B64URL : B64).test(b64)) return null;
  const std = url ? b64.replace(/-/g, '+').replace(/_/g, '/') : b64;
  if (std.replace(/=+$/, '').length % 4 === 1) return null;
  try {
    const bin = atob(std);
    const bytes = Uint8Array.from(bin, (c) => c.charCodeAt(0));
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
export const isUuid = (s: unknown): s is string => typeof s === 'string' && UUID.test(s);

// ---------- OSC 7501 ----------

export type ProgramState = 'working' | 'blocked' | 'done' | 'failed' | 'stopped' | 'idle' | 'clear';
const STATES: ReadonlySet<string> = new Set(['working', 'blocked', 'done', 'failed', 'stopped', 'idle', 'clear']);

export interface ProgramStatus {
  state: ProgramState;
  /** It names a child (`id=` present): not the session's own state. */
  child: boolean;
  /** For `blocked`: what it waits for (`permission`, …), short identifier. */
  kind: string | null;
  progress: number | null;
  title: string | null;
  msg: string | null;
}

/**
 * The data of an OSC 7501 from Claude Code, or `null`: the probe, another program (`app` other than `claude-code`), an
 * unknown state, or anything malformed. A bad optional field is dropped, not the whole status.
 */
export function parseProgramStatus(data: string): ProgramStatus | null {
  if (typeof data !== 'string' || data.length > MAX_STATUS_DATA || isStatusProbe(data)) return null;
  const fields = new Map<string, string>();
  for (const part of data.split(':')) {
    const eq = part.indexOf('=');
    if (eq <= 0) continue;
    const k = part.slice(0, eq);
    if (!fields.has(k)) fields.set(k, part.slice(eq + 1));
  }
  const state = fields.get('state');
  if (!state || !STATES.has(state)) return null;
  // `clear` may come alone; any other state must say it is Claude Code.
  const app = fields.get('app');
  if (app !== 'claude-code' && !(state === 'clear' && app === undefined)) return null;
  const id = fields.get('id');
  const kind = fields.get('kind');
  const progress = fields.get('progress');
  const text = (k: string) => {
    const v = fields.get(k);
    if (v === undefined) return null;
    const d = decodeB64Utf8(v, true) ?? decodeB64Utf8(v);
    const c = d === null ? '' : cleanText(d);
    return c || null;
  };
  return {
    state: state as ProgramState,
    child: id !== undefined,
    kind: kind && /^[A-Za-z0-9_-]{1,32}$/.test(kind) ? kind : null,
    progress: progress !== undefined && /^\d{1,3}$/.test(progress) ? Math.min(100, Number(progress)) : null,
    title: text('title'),
    msg: text('msg'),
  };
}

// ---------- OSC 7502 ----------

/** One quota window: `used` 0..100, `resetsAt` epoch seconds (the shape of quota.rs). */
export interface QuotaWindow { used: number; resetsAt: number }

export interface ClaudeBar {
  model: string | null;
  /** Context in use, 0..100. */
  ctxPct: number | null;
  /** Context window size (tokens), if given. */
  ctxWindow: number | null;
  costUsd: number | null;
  branch: string | null;
  sessionId: string | null;
  /** The conversation's name (`session_name`, set by `/rename`), when Claude reports one. */
  sessionName: string | null;
  cwd: string | null;
  /** The folder the conversation belongs to (`workspace.project_dir`), when given. */
  projectDir: string | null;
  fiveHour: QuotaWindow | null;
  sevenDay: QuotaWindow | null;
}

const obj = (v: unknown): Record<string, unknown> | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null);
const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null);
const str = (v: unknown, max = MAX_TEXT): string | null => {
  if (typeof v !== 'string') return null;
  const c = cleanText(v, max);
  return c || null;
};

/** `resets_at` (epoch s, epoch ms or ISO-8601) to epoch seconds; `null` if it is not a plausible instant. */
export function resetsAtSec(v: unknown): number | null {
  let n: number | null = null;
  if (typeof v === 'string' && v.trim() && !Number.isFinite(Number(v))) {
    const t = Date.parse(v);
    n = Number.isFinite(t) ? t / 1000 : null;
  } else {
    n = typeof v === 'string' ? Number(v) : num(v);
    if (n !== null && n > 1e11) n /= 1000;
  }
  // 2001..2100: anything else is garbage.
  if (n === null || !Number.isFinite(n) || n < 1e9 || n > 4.1e9) return null;
  return Math.floor(n);
}

function quotaWindow(v: unknown): QuotaWindow | null {
  const o = obj(v);
  const used = num(o?.used_percentage);
  const resetsAt = resetsAtSec(o?.resets_at);
  if (used === null || resetsAt === null) return null;
  return { used: Math.max(0, Math.min(100, used)), resetsAt };
}

/** Context %: the one Claude computes, or the same computation (input side) from `current_usage`. */
function contextPct(cw: Record<string, unknown> | null): number | null {
  if (!cw) return null;
  const given = num(cw.used_percentage);
  if (given !== null) return Math.max(0, Math.min(100, given));
  const usage = obj(cw.current_usage);
  const size = num(cw.context_window_size);
  if (!usage || !size || size <= 0) return null;
  const used = (num(usage.input_tokens) ?? 0) + (num(usage.cache_creation_input_tokens) ?? 0) + (num(usage.cache_read_input_tokens) ?? 0);
  return Math.max(0, Math.min(100, (used / size) * 100));
}

/** The data of an OSC 7502 (`<base64 JSON>;<branch>`), or `null` if it is too long, not strict base64 or not a JSON object. */
export function parseClaudeBar(data: string): ClaudeBar | null {
  if (typeof data !== 'string' || data.length > MAX_BAR_DATA) return null;
  const cut = data.indexOf(';');
  const b64 = cut < 0 ? data : data.slice(0, cut);
  const rawBranch = cut < 0 ? '' : data.slice(cut + 1);
  const text = decodeB64Utf8(b64);
  if (text === null) return null;
  let json: unknown;
  try { json = JSON.parse(text); } catch { return null; }
  const root = obj(json);
  if (!root) return null;
  const model = obj(root.model);
  const cw = obj(root.context_window);
  const limits = obj(root.rate_limits);
  const size = num(cw?.context_window_size);
  const branch = str(rawBranch, MAX_BRANCH);
  const sessionId = isUuid(root.session_id) ? root.session_id.toLowerCase() : null;
  const cost = num(obj(root.cost)?.total_cost_usd);
  return {
    model: str(model?.display_name, 60) ?? str(model?.id, 60),
    ctxPct: contextPct(cw),
    ctxWindow: size !== null && size > 0 && size <= 1e8 ? Math.floor(size) : null,
    costUsd: cost !== null && cost >= 0 && cost < 1e7 ? cost : null,
    branch: branch === 'HEAD' ? null : branch,
    sessionId,
    sessionName: str(root.session_name, 80),
    cwd: str(obj(root.workspace)?.current_dir ?? root.cwd, 512),
    projectDir: str(obj(root.workspace)?.project_dir, 512),
    fiveHour: quotaWindow(limits?.five_hour),
    sevenDay: quotaWindow(limits?.seven_day),
  };
}

// ---------- per-pane state and the agent row ----------

/** What Orchestra knows about the Claude of one SSH pane. */
export interface RemoteAgent {
  /** Last OSC 7501 state (null = only the status line has spoken). */
  state: ProgramState | null;
  kind: string | null;
  title: string | null;
  msg: string | null;
  sessionId: string | null;
  bar: ClaudeBar | null;
  /** When the state last changed / when anything last arrived (epoch s). */
  since: number;
  at: number;
}

/** A status arrives. `clear` (Claude left) forgets the pane: returns `null`. A child's status changes nothing. */
export function withStatus(prev: RemoteAgent | null, s: ProgramStatus, nowSec: number): RemoteAgent | null {
  if (s.child) return prev;
  if (s.state === 'clear') return null;
  const base: RemoteAgent = prev ?? { state: null, kind: null, title: null, msg: null, sessionId: null, bar: null, since: nowSec, at: nowSec };
  return {
    ...base,
    state: s.state,
    kind: s.state === 'blocked' ? s.kind : null,
    title: s.title ?? (s.state === base.state ? base.title : null),
    msg: s.state === 'blocked' ? s.msg : null,
    since: base.state === s.state ? base.since : nowSec,
    at: nowSec,
  };
}

/** A status line payload arrives. */
export function withBar(prev: RemoteAgent | null, bar: ClaudeBar, nowSec: number): RemoteAgent {
  const base: RemoteAgent = prev ?? { state: null, kind: null, title: null, msg: null, sessionId: null, bar: null, since: nowSec, at: nowSec };
  return { ...base, bar, sessionId: bar.sessionId ?? base.sessionId, at: nowSec };
}

/** Orchestra's agent status for a program state. Only the status line seen (no 7501, e.g. inside tmux): `running`. */
export function agentStatusOf(state: ProgramState | null): AgentInfo['status'] {
  switch (state) {
    case 'working': return 'busy';
    case 'blocked': return 'waiting';
    case null: return 'running';
    default: return 'idle';
  }
}

/** What the remote transcript tail added (the backend's `remote_agent_card`), if it was read. */
export interface RemoteCard {
  title?: string; current?: string; model?: string; lastPrompt?: string;
  ctxTokens: number; lastRequestAt?: number; cacheTtl: number;
  todos: AgentInfo['todos'];
}

const ZERO: Tokens = { input: 0, output: 0, cacheRead: 0, cacheCreate: 0, thinking: 0, requests: 0 };

/** The sidebar row of a remote Claude: same shape as a local one, with `remote` set and no account folder. */
export function remoteAgentInfo(paneId: string, host: string, r: RemoteAgent, card: RemoteCard | null): AgentInfo {
  const status = agentStatusOf(r.state);
  const bar = r.bar;
  const ctxFromBar = bar?.ctxPct != null && bar.ctxWindow ? Math.round((bar.ctxPct / 100) * bar.ctxWindow) : 0;
  const waitingFor = status === 'waiting' ? (r.msg ?? r.kind ?? undefined) : undefined;
  const title = card?.title ?? r.title ?? undefined;
  return {
    paneId, agent: 'claude', pid: 0, status, remote: { host, costUsd: bar?.costUsd ?? null, branch: bar?.branch ?? null },
    sessionId: r.sessionId ?? undefined,
    title,
    cwd: bar?.cwd ?? undefined,
    current: status === 'busy' ? (card?.current ?? undefined) : undefined,
    waitingFor: waitingFor ?? (status === 'waiting' ? card?.current : undefined),
    ctxTokens: card && card.ctxTokens > 0 ? card.ctxTokens : ctxFromBar,
    lastRequestAt: card?.lastRequestAt,
    cacheTtl: card?.cacheTtl || 3600,
    model: card?.model ?? bar?.model ?? undefined,
    lastPrompt: card?.lastPrompt,
    tokens: ZERO, subTokens: ZERO,
    todos: card?.todos ?? [],
    // The subagent viewer reads local files only: remote subagents are not listed.
    subagents: [],
  };
}

const MAX_TODOS = 50;

/** The backend's card (derived from the server's transcript) checked field by field: texts cleaned and capped. */
export function cleanCard(raw: unknown): RemoteCard | null {
  const o = obj(raw);
  if (!o) return null;
  const n = (v: unknown, max: number): number | undefined => (typeof v === 'number' && Number.isFinite(v) && v >= 0 && v <= max ? Math.floor(v) : undefined);
  const todos = Array.isArray(o.todos) ? o.todos.slice(0, MAX_TODOS).flatMap((t) => {
    const x = obj(t);
    const content = str(x?.content);
    const status = x?.status;
    if (!content || (status !== 'pending' && status !== 'in_progress' && status !== 'completed')) return [];
    const activeForm = str(x?.activeForm);
    return [{ content, status, ...(activeForm ? { activeForm } : {}) }];
  }) : [];
  return {
    title: str(o.title) ?? undefined,
    current: str(o.current) ?? undefined,
    model: str(o.model, 60) ?? undefined,
    lastPrompt: str(o.lastPrompt, 300) ?? undefined,
    ctxTokens: n(o.ctxTokens, 1e8) ?? 0,
    lastRequestAt: n(o.lastRequestAt, 4.1e9),
    cacheTtl: o.cacheTtl === 300 ? 300 : 3600,
    todos,
  };
}
