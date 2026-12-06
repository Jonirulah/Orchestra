// Read-only viewer of a subagent: pure reducer that merges the events coming from the backend + formatting helpers.
// Everything that comes from the transcript is treated as TEXT (never HTML or markdown); nothing is interpreted here.
import type { SubChunk, SubEvent } from './backend.ts';

export const MAX_EVENTS = 500;
export const RESULT_PREVIEW = 400;

export interface Row extends SubEvent { key: number }
export interface SubState {
  rows: Row[];
  /** Byte offset returned in the last response (null = nothing loaded yet). */
  offset: number | null;
  done: boolean;
  /** Old events dropped by the memory cap. */
  dropped: number;
  seq: number;
}

export const emptyState = (): SubState => ({ rows: [], offset: null, done: false, dropped: 0, seq: 0 });

/** Merges a response: appends at the end (max `max` in memory). If the offset goes back (the file was rewritten), it starts from scratch. */
export function mergeChunk(st: SubState, chunk: SubChunk, max = MAX_EVENTS): SubState {
  const reset = st.offset != null && chunk.nextOffset < st.offset;
  let rows = reset ? [] : st.rows;
  let seq = reset ? 0 : st.seq;
  let dropped = reset ? 0 : st.dropped;
  if (chunk.events.length) {
    rows = rows.concat(chunk.events.map((e) => ({ ...e, key: seq++ })));
    if (rows.length > max) { dropped += rows.length - max; rows = rows.slice(rows.length - max); }
  }
  return { rows, offset: chunk.nextOffset, done: chunk.done, dropped, seq };
}

export interface Item {
  key: number;
  kind: 'prompt' | 'text' | 'tool' | 'result';
  text: string;
  tool?: string;
  summary?: string;
  ts?: string;
  /** Result paired with the call (only in `tool`). */
  result?: { text: string; error: boolean };
}

/** Pairs each result with its call (by id). An orphan result (its call was already dropped) shows on its own. */
export function buildItems(rows: Row[]): Item[] {
  const byId = new Map<string, Item>();
  const out: Item[] = [];
  for (const r of rows) {
    if (r.kind === 'tool') {
      const it: Item = { key: r.key, kind: 'tool', text: '', tool: r.tool ?? '', summary: r.summary ?? '', ts: r.ts ?? undefined };
      if (r.id) byId.set(r.id, it);
      out.push(it);
    } else if (r.kind === 'result') {
      const call = r.id ? byId.get(r.id) : undefined;
      if (call && !call.result) call.result = { text: r.text, error: r.error };
      else out.push({ key: r.key, kind: 'result', text: r.text, ts: r.ts ?? undefined, result: { text: r.text, error: r.error } });
    } else {
      out.push({ key: r.key, kind: r.kind, text: r.text, ts: r.ts ?? undefined });
    }
  }
  return out;
}

/** First `n` characters of a result (collapsed) and whether there's more. */
export function preview(text: string, n = RESULT_PREVIEW): { head: string; more: boolean } {
  const chars = Array.from(text);
  return chars.length > n ? { head: chars.slice(0, n).join(''), more: true } : { head: text, more: false };
}

/** Local time HH:MM:SS of an ISO date ('' if invalid). */
export function fmtTime(ts?: string | null): string {
  if (!ts) return '';
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return '';
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

/** Is the scroll stuck to the bottom (with a margin)? If not, the user scrolled up and isn't dragged along. */
export function atBottom(scrollTop: number, clientHeight: number, scrollHeight: number, slack = 24): boolean {
  return scrollHeight - (scrollTop + clientHeight) <= slack;
}

/** How long to wait between queries: none if the viewer is closed or the window hidden; slower once the subagent has finished. */
export function pollDelay(open: boolean, visible: boolean, done: boolean): number | null {
  if (!open || !visible) return null;
  return done ? 5000 : 1500;
}
