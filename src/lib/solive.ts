// Pure helpers of the live Second Opinion viewer (ConsultDrawer): which session folders to ask for, which files belong to
// the consult being watched, and how a file's events turn into what is shown (what was sent, steps, answer, end).
import type { LiveEvent, LiveFile, LiveChunk } from './backend.ts';

/** Session folders the addon may have written for this agent: its Claude session id and, without one, `pid-<pid>`. */
export function liveKeys(ag: { sessionId?: string; pid?: number }): string[] {
  const out: string[] = [];
  if (ag.sessionId && /^[0-9a-f-]{36}$/.test(ag.sessionId)) out.push(ag.sessionId);
  if (ag.pid && Number.isInteger(ag.pid) && ag.pid > 0) out.push(`pid-${ag.pid}`);
  return out;
}

/** Files of one call (all models of an ask_panel share `callMs`). `callMs` null = the newest call. Sorted by model. */
export function callFiles(files: LiveFile[], callMs: number | null): { callMs: number | null; files: LiveFile[] } {
  if (!files.length) return { callMs, files: [] };
  const ms = callMs ?? Math.max(...files.map((f) => f.callMs));
  return { callMs: ms, files: files.filter((f) => f.callMs === ms).sort((a, b) => a.model.localeCompare(b.model)) };
}

/** The call the drawer watches. Once pinned (`pinned`), always that one. Not pinned yet: the newest call, unless the agent
 *  is still consulting and every file of that call has already ended. Then it is the PREVIOUS consult (the server writes
 *  the new files only after reading the transcript, which can take a moment): nothing is shown or pinned until the new
 *  files appear. */
export function pickCall(files: LiveFile[], pinned: number | null, consulting: boolean): { callMs: number | null; files: LiveFile[] } {
  const g = callFiles(files, pinned);
  if (pinned == null && consulting && g.files.length && g.files.every((f) => f.done)) return { callMs: null, files: [] };
  return g;
}

export interface LiveState { events: LiveEvent[]; offset: number; done: boolean }
export const emptyLive = (): LiveState => ({ events: [], offset: 0, done: false });

/** Max events kept per file (the answer pieces are folded, so this is plenty). */
export const MAX_LIVE_EVENTS = 2000;

export function mergeLive(st: LiveState, chunk: LiveChunk): LiveState {
  // An offset that went back means the file was rewritten: start over.
  const base = chunk.nextOffset < st.offset ? [] : st.events;
  const events = base.concat(chunk.events);
  return { events: events.length > MAX_LIVE_EVENTS ? events.slice(events.length - MAX_LIVE_EVENTS) : events, offset: chunk.nextOffset, done: chunk.done };
}

export interface ConsultStep { kind: 'tool' | 'thinking' | 'text' | 'info' | 'account' | 'resume' | 'rotate'; text: string; t: number; tokens?: number; account?: string }
export interface ConsultView {
  start: LiveEvent | null;
  steps: ConsultStep[];
  /** The final answer if it arrived, else what has streamed of the latest turn. */
  answer: string;
  final: boolean;
  error: string | null;
  end: LiveEvent | null;
}

const STEP_KINDS = ['tool', 'thinking', 'text', 'info', 'account', 'resume'];

/** Events of one file → what the drawer shows. Answer pieces of earlier turns (text before a tool call) become steps. */
export function buildConsult(events: LiveEvent[]): ConsultView {
  const v: ConsultView = { start: null, steps: [], answer: '', final: false, error: null, end: null };
  const parts: { part: number | null; text: string; t: number }[] = [];
  for (const e of events) {
    if (e.kind === 'start') v.start = e;
    else if (e.kind === 'step') v.steps.push({ kind: (STEP_KINDS.includes(e.step ?? '') ? e.step : 'info') as ConsultStep['kind'], text: e.text ?? '', t: e.t, tokens: e.tokens, account: e.account });
    else if (e.kind === 'rotate') v.steps.push({ kind: 'rotate', text: e.reason ?? '', account: e.account ?? '?', t: e.t });
    else if (e.kind === 'answer' && e.final) { v.answer = e.text ?? ''; v.final = true; }
    else if (e.kind === 'answer') {
      const p = e.part ?? null, last = parts.at(-1);
      if (last && last.part === p) last.text += e.text ?? '';
      else {
        // A new turn started: the previous one was thinking out loud between tool calls.
        if (last) v.steps.push({ kind: 'text', text: last.text.trim(), t: last.t });
        parts.push({ part: p, text: e.text ?? '', t: e.t });
      }
    } else if (e.kind === 'error') v.error = e.text ?? '';
    else if (e.kind === 'end') v.end = e;
  }
  // Steps from earlier turns were pushed as they closed; keep them in time order with the tool steps.
  v.steps.sort((a, b) => a.t - b.t);
  if (!v.final) v.answer = parts.at(-1)?.text ?? '';
  return v;
}

/** «12 s», «2 min 05 s». */
export function fmtElapsed(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return `${s} s`;
  return `${Math.floor(s / 60)} min ${String(s % 60).padStart(2, '0')} s`;
}

/** Local HH:MM:SS of an epoch in ms ('' if 0). */
export function fmtClock(t: number): string {
  if (!t) return '';
  const d = new Date(t);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}
