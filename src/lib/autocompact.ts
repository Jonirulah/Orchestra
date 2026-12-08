// Idle auto-compact decision. Pure module (no Svelte or Tauri): tested with node --test.
//
// Idea: if the user is away >1 h, the prompt cache expires and the next message rewrites the whole context cold.
// Compacting BEFORE it expires (reading the warm context + writing a summary) is cheaper.

import { agentKind } from './agentkinds.ts';

/** Margin (min) before the cache expires: from there on it's too late to compact. */
export const SAFETY_MIN = 3;

export interface CompactAgent {
  /** Id of the agent kind (agentkinds.json). */
  agent: string;
  status: string;
  sessionId?: string;
  ctxTokens: number;
  /** Epoch seconds of the last request. */
  lastRequestAt?: number;
  /** Cache lifetime in seconds (3600 if unknown). */
  cacheTtl: number;
}

export interface CompactInput {
  enabled: boolean;
  agent: CompactAgent;
  /** Current epoch in seconds. */
  nowSec: number;
  /** Seconds without user input on the system; `null` = not queried yet. */
  userIdleSec: number | null;
  ctxK: number;
  afterMin: number;
  userIdleMin: number;
  /** Keys (`compactKey`) of what has already been compacted. */
  done: ReadonlySet<string>;
  /** State of the pane's prompt according to what was typed (`nextDraft`); absent = nothing typed. */
  draft?: DraftState;
}

export interface CompactDecision { compact: boolean; reason: string }

/** Once per (session, last request): after compacting, `lastRequestAt` changes by itself. */
export function compactKey(a: Pick<CompactAgent, 'sessionId' | 'lastRequestAt'>): string {
  return `${a.sessionId ?? ''}@${a.lastRequestAt ?? 0}`;
}

/** Action window in minutes since the last request: [afterMin, ttl - SAFETY_MIN). */
export function compactWindow(afterMin: number, cacheTtlSec: number): { from: number; to: number } {
  const ttl = cacheTtlSec > 0 ? cacheTtlSec : 3600;
  return { from: afterMin, to: ttl / 60 - SAFETY_MIN };
}

export function decideCompact(i: CompactInput): CompactDecision {
  const no = (reason: string): CompactDecision => ({ compact: false, reason });
  const a = i.agent;
  if (!i.enabled) return no('disabled');
  // kinds: only the agents whose descriptor says they can be compacted from outside (`autoCompact`): today, Claude.
  if (!agentKind(a.agent)?.autoCompact) return no('not-claude');
  if (a.status !== 'idle') return no('not-idle');
  if (!a.sessionId) return no('no-session');
  if (a.ctxTokens < i.ctxK * 1000) return no('context-too-small');
  if (a.lastRequestAt === undefined || a.lastRequestAt <= 0) return no('no-last-request');
  const mins = (i.nowSec - a.lastRequestAt) / 60;
  const w = compactWindow(i.afterMin, a.cacheTtl);
  // 5 min cache (or a too-long "after"): the window [from, to) is empty and would never act.
  if (w.from >= w.to) return no('ttl-too-short');
  if (mins < w.from) return no('too-early');
  if (mins >= w.to) return no('too-late');
  if (i.done.has(compactKey(a))) return no('already-done');
  // Unsent text in the prompt: typing `/compact\r` would paste it after it and send "draft/compact".
  if (i.draft?.draft) return no('user-typed');
  if (i.userIdleSec === null) return no('needs-idle-check');
  if (i.userIdleSec < i.userIdleMin * 60) return no('user-active');
  return { compact: true, reason: 'ok' };
}

/** What the user has typed in a pane, seen from the input that reaches the PTY. */
export interface DraftState {
  /** There is text typed in the prompt that hasn't been sent yet. */
  draft: boolean;
  /** Epoch milliseconds of the user's last real input (not the terminal's replies). */
  lastInputAt: number;
}

/** Replies the terminal itself sends to the program (not keys): focus, mouse, cursor position, attributes, OSC. */
const NOISE = /\x1b\[[IO]|\x1b\[<[\d;]*[Mm]|\x1b\[M[\s\S]{3}|\x1b\[\d+;\d+R|\x1b\[[?>]?[\d;]*c|\x1b\[\?[\d;]*\$y|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g;

export type InputKind = 'noise' | 'submit' | 'clear' | 'typing';

/**
 * Classifies a chunk of keyboard input (what xterm sends with `onData`).
 * - `submit`: ends with Enter (`\r`): the prompt is sent and left empty.
 * - `clear`: Ctrl+C alone; Claude empties the prompt.
 * - `noise`: terminal replies or a lone Esc; they don't change the prompt.
 * - `typing`: everything else (letters, paste, backspace, arrows that bring history): leaves a draft.
 */
export function classifyInput(data: string): InputKind {
  const rest = data.replace(NOISE, '');
  if (rest === '' || rest === '\x1b') return 'noise';
  if (rest === '\x03') return 'clear';
  if (rest.endsWith('\r')) return 'submit';
  return 'typing';
}

/** New prompt state after a user input at `atMs`. */
export function nextDraft(prev: DraftState | undefined, data: string, atMs: number): DraftState {
  const k = classifyInput(data);
  const before = prev ?? { draft: false, lastInputAt: 0 };
  if (k === 'noise') return before;
  return { draft: k === 'typing', lastInputAt: atMs };
}

/** Test settings (`ORCHESTRA_DEV_AUTOCOMPACT=ctxK=1,afterSec=30,idleSec=0`): development only, without the Settings limits. */
export interface DevOverride { ctxK?: number; afterMin?: number; userIdleMin?: number }

export function parseDevOverride(raw: string | null | undefined): DevOverride | null {
  if (!raw) return null;
  const out: DevOverride = {};
  for (const part of raw.split(',')) {
    const [k, v] = part.split('=').map((x) => x.trim());
    const n = Number(v);
    if (!v || !Number.isFinite(n) || n < 0) continue;
    if (k === 'ctxK') out.ctxK = n;
    else if (k === 'afterSec') out.afterMin = n / 60;
    else if (k === 'idleSec') out.userIdleMin = n / 60;
  }
  return Object.keys(out).length ? out : null;
}

export interface CompactLogEntry { at: number; title: string; ctxTokens: number }

/** Adds an entry to the log and trims it to the last `max`, most recent first. */
export function pushLog(log: readonly CompactLogEntry[], e: CompactLogEntry, max = 20): CompactLogEntry[] {
  return [e, ...log].slice(0, max);
}
