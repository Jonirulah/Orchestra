// The conversation picker (plan F3.5) and the kept-alive sessions of a host (plan F3.4). Pure module (no Svelte or Tauri),
// tested with node --test. The rows come from transcripts and from the server (conversations.rs, remote_claude.rs): data,
// shape-checked here again before the UI shows them.
import { isRemoteSessionId } from './remotelaunch.ts';
import { isTmuxName } from './tmuxaccount.ts';
import { cleanText } from './remoteclaude.ts';
import type { ConversationRow, KeptSession } from './backend.ts';

const MAX_TEXT = 200;

/** A text from a transcript or a server: control characters out, one line, cut. */
export function cleanShort(v: unknown, max = MAX_TEXT): string | null {
  if (typeof v !== 'string') return null;
  return cleanText(v.replace(/[​-‏⁠-⁥﻿]/g, ''), max) || null;
}

/** The rows the backend sent, checked: lowercase session UUIDs only, once each, texts cleaned, newest first. */
export function cleanConversations(raw: unknown): ConversationRow[] {
  if (!Array.isArray(raw)) return [];
  const seen = new Set<string>();
  const out: ConversationRow[] = [];
  for (const r of raw) {
    if (!r || typeof r !== 'object') continue;
    const o = r as Record<string, unknown>;
    if (!isRemoteSessionId(o.id) || seen.has(o.id)) continue;
    seen.add(o.id);
    const m = typeof o.modified === 'number' && Number.isFinite(o.modified) && o.modified > 0 ? o.modified : null;
    out.push({ id: o.id, modified: m, customTitle: cleanShort(o.customTitle), summary: cleanShort(o.summary), firstPrompt: cleanShort(o.firstPrompt) });
  }
  return out.sort((a, b) => (b.modified ?? 0) - (a.modified ?? 0));
}

/** What a row shows as its name: the `/rename` name, Claude's summary, or the first prompt. */
export function conversationTitle(c: Pick<ConversationRow, 'customTitle' | 'summary' | 'firstPrompt'>): string | null {
  return c.customTitle ?? c.summary ?? c.firstPrompt ?? null;
}

/** Rows matching every word of `q` (name, first prompt or id), case-insensitive. Empty query: all. */
export function filterConversations(list: readonly ConversationRow[], q: string): ConversationRow[] {
  const words = q.toLocaleLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return [...list];
  return list.filter((c) => {
    const hay = [c.customTitle, c.summary, c.firstPrompt, c.id].filter(Boolean).join(' ').toLocaleLowerCase();
    return words.every((w) => hay.includes(w));
  });
}

/** Where a conversation is open now: `here` (this pane), `other` (another pane: opening it again would put two Claudes on one
 *  transcript), or `free`. */
export type ConvPlace = 'here' | 'other' | 'free';
export function conversationPlace(id: string, here: string | undefined, elsewhere: ReadonlySet<string>): ConvPlace {
  if (id === here) return 'here';
  return elsewhere.has(id) ? 'other' : 'free';
}

/** The kept-alive sessions the server listed, checked again: Orchestra's names, a conversation id only when it is a UUID. */
export function cleanKeptSessions(raw: unknown): KeptSession[] {
  if (!Array.isArray(raw)) return [];
  const seen = new Set<string>();
  const out: KeptSession[] = [];
  for (const r of raw) {
    if (!r || typeof r !== 'object') continue;
    const o = r as Record<string, unknown>;
    if (!isTmuxName(o.name) || seen.has(o.name)) continue;
    seen.add(o.name);
    const activity = typeof o.activity === 'number' && Number.isFinite(o.activity) && o.activity > 0 ? o.activity : null;
    const attached = typeof o.attached === 'number' && Number.isFinite(o.attached) && o.attached > 0 ? Math.floor(o.attached) : 0;
    out.push({
      name: o.name, activity, cwd: cleanShort(o.cwd, 1024), title: cleanShort(o.title),
      account: typeof o.account === 'string' && /^(@server|[A-Za-z0-9][A-Za-z0-9_.-]{0,79})$/.test(o.account) ? o.account : null,
      sessionId: isRemoteSessionId(o.sessionId) ? o.sessionId : null, ready: o.ready === true, attached,
      // Codex or opencode (plan F6.2); anything else is a Claude session.
      ...(o.agent === 'codex' || o.agent === 'opencode' ? { agent: o.agent } : {}),
    });
  }
  return out;
}

/** The open pane that owns kept-alive session `name` on that server (`sameServer`: the pane's host points at the same
 *  destination: two saved hosts can be one server), if any. A session no pane owns is an orphan, unless a saved or closed
 *  tab names it (the store checks that too). */
export function keptOwnerOf<P extends { ref?: string; remote?: { tmux?: string } }>(name: string, panes: readonly P[], sameServer: (ref: string | undefined) => boolean): P | undefined {
  return panes.find((p) => p.remote?.tmux === name && sameServer(p.ref));
}
