// Pure logic of the automatic update (no Tauri or Svelte): when to check,
// comparing versions, classifying errors and what to warn about before installing. Used by updater.svelte.ts.

/** Releases repository (the plugin endpoint is in src-tauri/tauri.conf.json). */
export const RELEASES_URL = 'https://github.com/Jonirulah/Orchestra/releases';
/** First check after startup: once the UI and the panes are already running. */
export const FIRST_CHECK_DELAY_MS = 8_000;
/** How often to check again. */
export const CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;
/**
 * How often to look whether a check is due. A 6 h setInterval gets delayed if the machine sleeps;
 * with a short tick and `shouldCheck` the check happens as soon as it wakes up.
 */
export const TICK_MS = 15 * 60 * 1000;

/** Is a check due? `lastAt` = epoch ms of the last check (0 = never). */
export function shouldCheck(enabled: boolean, lastAt: number, now: number, interval = CHECK_INTERVAL_MS): boolean {
  if (!enabled) return false;
  if (!lastAt || lastAt > now) return true; // never, or the clock went backwards
  return now - lastAt >= interval;
}

interface Parsed { nums: number[]; pre: string[] }

function parse(v: string): Parsed | null {
  const m = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/.exec(v.trim());
  if (!m) return null;
  return { nums: [Number(m[1]), Number(m[2]), Number(m[3])], pre: m[4] ? m[4].split('.') : [] };
}

/**
 * Compares two semver versions (accepts a leading "v"). Returns <0, 0 or >0.
 * A prerelease is lower than its final version (0.4.0-beta.1 < 0.4.0). Anything not understood is 0.
 */
export function compareVersions(a: string, b: string): number {
  const x = parse(a), y = parse(b);
  if (!x || !y) return 0;
  for (let i = 0; i < 3; i++) if (x.nums[i] !== y.nums[i]) return x.nums[i] - y.nums[i];
  if (!x.pre.length || !y.pre.length) return (x.pre.length ? -1 : 0) + (y.pre.length ? 1 : 0);
  for (let i = 0; i < Math.max(x.pre.length, y.pre.length); i++) {
    const p = x.pre[i], q = y.pre[i];
    if (p === undefined) return -1;
    if (q === undefined) return 1;
    const pn = /^\d+$/.test(p), qn = /^\d+$/.test(q);
    if (pn && qn) { if (Number(p) !== Number(q)) return Number(p) - Number(q); continue; }
    if (pn !== qn) return pn ? -1 : 1;
    if (p !== q) return p < q ? -1 : 1;
  }
  return 0;
}

export const isNewer = (remote: string, current: string): boolean => compareVersions(remote, current) > 0;

/** Page of a specific release (for the portable build and "View on GitHub"). */
export const releasePage = (version: string): string => `${RELEASES_URL}/tag/v${version.replace(/^v/, '')}`;

export type UpdateErrorKind = 'signature' | 'network' | 'portable' | 'other';

/** The backend prefixes the message with `signature:` or `network:` (see src-tauri/src/updater.rs). */
export function classifyError(msg: string): UpdateErrorKind {
  if (msg.startsWith('signature:')) return 'signature';
  if (msg.startsWith('network:')) return 'network';
  if (msg === 'portable') return 'portable';
  return 'other';
}

/** Message without the type prefix, to show it as detail. */
export const errorDetail = (msg: string): string => msg.replace(/^(signature|network):/, '').trim();

export interface BusyInput {
  /** State of each agent seen in the last scan. */
  agentStatuses: string[];
  /** SSH panes with a live process. */
  sshOpen: number;
}
export interface BusyReport { agents: number; ssh: number; any: boolean }

/** What will be closed on install: working agents (not idle ones) and open SSH sessions. */
export function busyReport(i: BusyInput): BusyReport {
  const agents = i.agentStatuses.filter((s) => s === 'busy' || s === 'running' || s === 'waiting').length;
  return { agents, ssh: i.sshOpen, any: agents > 0 || i.sshOpen > 0 };
}

/** Download percentage (0..100) or null if the server didn't give the size. */
export function progressPct(got: number, total: number | null | undefined): number | null {
  if (!total || total <= 0) return null;
  return Math.max(0, Math.min(100, Math.round((got / total) * 100)));
}

/** Release notes trimmed for the notice (the dialog shows them in full). */
export function notesPreview(notes: string, max = 280): string {
  const s = notes.replace(/\r\n/g, '\n').trim();
  return s.length > max ? `${s.slice(0, max - 1).trimEnd()}…` : s;
}

export interface NoteSpan { text: string; bold?: boolean; code?: boolean }
export interface NoteBlock { kind: 'h' | 'li' | 'p'; spans: NoteSpan[] }

/** `**bold**` and `code` within a line; the rest is plain text (never HTML). */
export function noteSpans(line: string): NoteSpan[] {
  const out: NoteSpan[] = [];
  const re = /\*\*(.+?)\*\*|`([^`]+)`/g;
  let last = 0;
  for (let m = re.exec(line); m; m = re.exec(line)) {
    if (m.index > last) out.push({ text: line.slice(last, m.index) });
    out.push(m[1] !== undefined ? { text: m[1], bold: true } : { text: m[2], code: true });
    last = re.lastIndex;
  }
  if (last < line.length) out.push({ text: line.slice(last) });
  return out;
}

/**
 * Release notes (CHANGELOG markdown) to simple blocks: `#` headings, `-`/`*` bullets
 * (the following indented lines continue the bullet) and paragraphs. That way the dialog doesn't show `###` or `**`.
 */
export function parseNotes(notes: string): NoteBlock[] {
  const blocks: NoteBlock[] = [];
  let cur: { kind: NoteBlock['kind']; text: string } | null = null;
  const flush = () => { if (cur) blocks.push({ kind: cur.kind, spans: noteSpans(cur.text) }); cur = null; };
  for (const raw of notes.replace(/\r\n/g, '\n').split('\n')) {
    const line = raw.trimEnd();
    if (!line.trim()) { flush(); continue; }
    const h = /^#{1,6}\s+(.*)$/.exec(line);
    const li = /^\s{0,3}[-*]\s+(.*)$/.exec(line);
    if (h) { flush(); blocks.push({ kind: 'h', spans: noteSpans(h[1]) }); }
    else if (li) { flush(); cur = { kind: 'li', text: li[1] }; }
    else if (cur) cur.text += ` ${line.trim()}`;
    else cur = { kind: 'p', text: line.trim() };
  }
  flush();
  return blocks;
}
