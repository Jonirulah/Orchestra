// MCP × account table of the MCP manager (Settings → MCP servers). Pure module: no Svelte or Tauri.
// Rows = MCPs grouped by name. If a name has several fingerprints, the row has several variants (A, B…): each
// cell says which variant that account has and the row carries what changes between them (command, args, url, env keys…).
import type { McpAccount, McpDef, McpProbeResult } from './backend.ts';

/** What can change between two definitions with the same name (the visible part; `values` = only hidden values change). */
export type McpDiffField = 'transport' | 'command' | 'args' | 'url' | 'cwd' | 'envKeys' | 'headerKeys' | 'envPassthrough' | 'values';

/** A concrete definition (name + fingerprint) and which accounts have it. It's what gets copied, removed or matched (F2). */
export interface McpVariant {
  /** `name|fingerprint`: stable while Orchestra stays open. */
  key: string;
  name: string;
  fingerprint: string;
  /** "A", "B"… ordered by how many accounts have it; "" if the name has only one variant. */
  letter: string;
  /** Representative definition (the first one found). */
  def: McpDef;
  /** Per account (id), every occurrence of this variant (a Claude account can have it in several projects). */
  cells: Record<string, McpDef[]>;
  /** What changes compared to the other variants of the same name (empty if it's the only one). */
  diff: McpDiffField[];
}

export interface McpRow {
  /** The name (one row per name). */
  key: string;
  name: string;
  /** Definition of variant A. */
  def: McpDef;
  /** Per account, every occurrence of every variant. */
  cells: Record<string, McpDef[]>;
  /** Variants in order (A first). Just one if there is no conflict. */
  variants: McpVariant[];
  /** Union of what changes between variants (empty if there's only one). */
  diff: McpDiffField[];
  /** Managed outside the config (plugin or claude.ai): informational. */
  managed: boolean;
}

/** What the F2 actions need (copy, remove, match): a variant or a row without variants. */
export type McpRowLike = Pick<McpVariant, 'key' | 'name' | 'def' | 'cells'>;

const sameList = (a: string[], b: string[]) => a.length === b.length && a.every((x, i) => x === b[i]);
const sortedLower = (a: string[]) => [...a].map((x) => x.toLowerCase()).sort();
const normCmd = (c: string | null) => (c ?? '').trim().replace(/\\/g, '/').toLowerCase();

/** Visible fields where two definitions differ. If none differs but the fingerprint does, `values`. */
export function diffDefs(a: McpDef, b: McpDef): McpDiffField[] {
  const out: McpDiffField[] = [];
  if (a.transport !== b.transport) out.push('transport');
  if (normCmd(a.command) !== normCmd(b.command)) out.push('command');
  if (!sameList(a.args, b.args)) out.push('args');
  if ((a.url ?? '').replace(/\/+$/, '') !== (b.url ?? '').replace(/\/+$/, '')) out.push('url');
  if (normCmd(a.cwd) !== normCmd(b.cwd)) out.push('cwd');
  if (!sameList(sortedLower(a.envKeys), sortedLower(b.envKeys))) out.push('envKeys');
  if (!sameList(sortedLower(a.headerKeys), sortedLower(b.headerKeys))) out.push('headerKeys');
  if (!sameList(sortedLower(a.envPassthrough), sortedLower(b.envPassthrough))) out.push('envPassthrough');
  if (!out.length && a.fingerprint !== b.fingerprint) out.push('values');
  return out;
}

const LETTERS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ';

/** Groups the MCPs of every account: one row per name, with its variants. Order: by name (case-insensitive), the
 *  externally managed ones last. Variants: the one in most accounts is A; tie → fingerprint. */
export function buildMcpRows(accounts: McpAccount[]): McpRow[] {
  const vars = new Map<string, McpVariant>();
  for (const acc of accounts) {
    for (const d of acc.servers) {
      const key = `${d.name}|${d.fingerprint}`;
      let v = vars.get(key);
      if (!v) {
        v = { key, name: d.name, fingerprint: d.fingerprint, letter: '', def: d, cells: {}, diff: [] };
        vars.set(key, v);
      }
      (v.cells[acc.id] ??= []).push(d);
    }
  }
  const byName = new Map<string, McpVariant[]>();
  for (const v of vars.values()) {
    const g = byName.get(v.name);
    if (g) g.push(v); else byName.set(v.name, [v]);
  }
  const rows: McpRow[] = [];
  for (const [name, g] of byName) {
    g.sort((a, b) => Object.keys(b.cells).length - Object.keys(a.cells).length || a.fingerprint.localeCompare(b.fingerprint));
    const all = new Set<McpDiffField>();
    if (g.length > 1) {
      g.forEach((v, i) => {
        v.letter = LETTERS[i] ?? String(i + 1);
        const fields = new Set<McpDiffField>();
        for (const o of g) if (o !== v) for (const f of diffDefs(v.def, o.def)) fields.add(f);
        v.diff = [...fields];
        for (const f of fields) all.add(f);
      });
    }
    const cells: Record<string, McpDef[]> = {};
    for (const v of g) for (const [acc, defs] of Object.entries(v.cells)) (cells[acc] ??= []).push(...defs);
    rows.push({ key: name, name, def: g[0].def, cells, variants: g, diff: [...all], managed: g.every((v) => !!v.def.managedBy) });
  }
  return rows.sort((a, b) => Number(a.managed) - Number(b.managed) || a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }) || a.name.localeCompare(b.name));
}

/** Letters of the variants an account has in this row ("" if the row has no variants). */
export function cellLetters(row: McpRow, accountId: string): string[] {
  if (row.variants.length < 2) return [];
  return row.variants.filter((v) => v.cells[accountId]).map((v) => v.letter);
}

/** Variant an occurrence belongs to. */
export const variantOf = (row: McpRow, d: McpDef): McpVariant | undefined => row.variants.find((v) => v.fingerprint === d.fingerprint);

/** Key of a probe: account + scope + name + project. */
export const probeKey = (accountId: string, d: Pick<McpDef, 'scope' | 'name' | 'projectPath'>) => `${accountId}|${d.scope}|${d.name}|${d.projectPath ?? ''}`;

/** Can that occurrence be tested? claude.ai connectors have no local definition. */
export const canProbe = (d: McpDef) => d.scope !== 'claudeai';

/** Does it go into sessions? On and, if it comes from a project `.mcp.json`, approved. */
export const isActive = (d: McpDef) => d.enabled !== false && !(d.scope === 'project' && d.enabled === null);
/** Does testing it make sense? Only what goes into sessions and has a local definition (not claude.ai connectors). */
export const shouldProbe = (d: McpDef) => canProbe(d) && isActive(d);

/** Cost of a row: the largest `tokensEst` of its successful probes, only from occurrences that are on (what's off or
 *  unapproved costs nothing in sessions). */
export function rowTokens(row: McpRow, results: Record<string, ProbeLike | undefined>): number | null {
  let best: number | null = null;
  for (const [acc, defs] of Object.entries(row.cells)) {
    for (const d of defs) {
      if (!isActive(d)) continue;
      const r = results[probeKey(acc, d)];
      if (r?.status === 'ok' && (best === null || r.tokensEst > best)) best = r.tokensEst;
    }
  }
  return best;
}

/** Result of a probe or the command error (account/MCP not found). */
export type ProbeLike = McpProbeResult | { status: 'error'; msg: string };

/** State of an occurrence or cell. A single one, the same for the cell, the tooltip and the detail. */
export type McpStatus = 'untested' | 'ok' | 'failed' | 'auth' | 'timeout' | 'off' | 'pending' | 'managed';
export interface StatusView {
  status: McpStatus;
  /** Scope of the governing occurrence (the cell always shows it next to the state). */
  scope: McpDef['scope'];
  tools?: number;
  /** Failures: the raw message (goes in "See details"). */
  msg?: string;
}

/** State of ONE occurrence: off and unapproved win over any test (they aren't loaded in sessions). */
export function defStatus(d: McpDef, r: ProbeLike | undefined): StatusView {
  const scope = d.scope;
  if (d.enabled === false) return { status: 'off', scope };
  if (d.scope === 'project' && d.enabled === null) return { status: 'pending', scope };
  if (!r) return { status: d.managedBy ? 'managed' : 'untested', scope };
  switch (r.status) {
    case 'ok': return { status: 'ok', scope, tools: r.tools };
    case 'needsAuth': return { status: 'auth', scope };
    case 'timeout': return { status: 'timeout', scope };
    default: return { status: 'failed', scope, msg: r.msg };
  }
}

const RANK: Record<McpStatus, number> = { failed: 7, timeout: 6, auth: 5, untested: 4, managed: 3, ok: 2, pending: 1, off: 0 };
/** State of a cell (an account can have the same MCP in several projects): the worst active occurrence wins; if none
 *  is active, "unapproved" before "off". `null` = the account doesn't have it. */
export function cellView(defs: McpDef[] | undefined, accountId: string, results: Record<string, ProbeLike | undefined>): StatusView | null {
  if (!defs?.length) return null;
  const views = defs.map((d) => defStatus(d, results[probeKey(accountId, d)]));
  return views.reduce((a, b) => (RANK[b.status] > RANK[a.status] ? b : a));
}

/** Cost of an account (column footer): sum of the MCPs that are on and gave a figure. `partial` as soon as a cell
 *  that is on didn't: untested (`pending`), fails / needs sign-in / doesn't answer (`failed`) or can't be measured
 *  (`unmeasurable`, claude.ai connectors). What's off or unapproved doesn't count. */
export interface ColumnTotal { tokens: number; probed: number; pending: number; failed: number; unmeasurable: number; partial: boolean }
export function columnTotal(rows: McpRow[], accountId: string, results: Record<string, ProbeLike | undefined>): ColumnTotal {
  const out: ColumnTotal = { tokens: 0, probed: 0, pending: 0, failed: 0, unmeasurable: 0, partial: false };
  for (const row of rows) {
    const defs = row.cells[accountId];
    if (cellState(defs) !== 'on') continue; // off or unapproved: doesn't go into sessions
    const probeable = defs!.filter(shouldProbe);
    if (!probeable.length) { out.unmeasurable++; continue; }
    const rs = probeable.map((d) => results[probeKey(accountId, d)]);
    if (rs.some((r) => !r)) { out.pending++; continue; }
    if (rs.some((r) => r!.status !== 'ok')) { out.failed++; continue; }
    // Several occurrences (different projects): a session loads only one → the largest.
    out.tokens += Math.max(0, ...rs.map((r) => (r as { tokensEst: number }).tokensEst));
    out.probed++;
  }
  out.partial = out.pending + out.failed + out.unmeasurable > 0;
  return out;
}

/** Kind of probe failure, for a short translated phrase (the raw text goes in "See details"). */
export type ProbeErrorKind = 'refused' | 'notFound' | 'exit' | 'timeout' | 'auth' | 'http' | 'dns' | 'other';
export interface ProbeError { kind: ProbeErrorKind; code?: number; host?: string }
/** Classifies a failure message. Most specific first: "Connection refused … exit code 1" is "connection refused". */
export function classifyProbeError(msg: string): ProbeError {
  const m = msg ?? '';
  if (/connection refused|econnrefused|actively refused|os error (10061|111)\b|denegó expresamente/i.test(m)) {
    const h = m.match(/host "?([\w.-]+)"?[^\d]{0,40}port (\d+)/i) ?? m.match(/\b((?:\d{1,3}\.){3}\d{1,3}|localhost):(\d+)/i);
    return { kind: 'refused', host: h ? `${h[1]}:${h[2]}` : undefined };
  }
  if (/could not start|failed to spawn|not recognized as|no such file|cannot find|command not found|enoent|os error 2\b|program not found|is not installed/i.test(m)) return { kind: 'notFound' };
  if (/\b(401|403)\b|unauthori[sz]ed|forbidden|log ?in|sign ?in|authenticat/i.test(m)) return { kind: 'auth' };
  if (/timed? ?out|timeout/i.test(m)) return { kind: 'timeout' };
  if (/dns|name resolution|no such host|getaddrinfo|resolve host/i.test(m)) return { kind: 'dns' };
  const h = m.match(/\bHTTP (\d{3})\b/);
  if (h) return { kind: 'http', code: Number(h[1]) };
  const e = m.match(/exit(?:ed with)? code:? ?(-?\d+)/i);
  if (e) return { kind: 'exit', code: Number(e[1]) };
  return { kind: 'other' };
}

/** Short tokens per language: EN 950 / 1.5k / 12k; ES 950 / 1,5 k / 12 k (non-breaking space before the k). */
export function compactTokens(n: number, lang: string = 'en'): string {
  if (n < 1000) return String(n);
  const k = n / 1000;
  const v = k >= 10 ? Math.round(k) : Math.round(k * 10) / 10;
  return lang === 'es' ? `${String(v).replace('.', ',')} k` : `${v}k`;
}

const RUNNERS = new Set(['npx', 'uvx', 'bunx', 'pnpx']);
/** If the MCP is launched with a package runner (`npx`, `uvx`, `pnpm dlx`…), the package it downloads and runs. */
export function thirdPartyPackage(d: McpDef): string | null {
  if (d.transport !== 'stdio' || !d.command) return null;
  const base = d.command.replace(/\\/g, '/').split('/').pop()!.toLowerCase().replace(/\.(cmd|exe|bat|ps1)$/, '');
  let args = d.args;
  if (base === 'pnpm' || base === 'yarn') {
    if (args[0] !== 'dlx') return null;
    args = args.slice(1);
  } else if (!RUNNERS.has(base)) {
    return null;
  }
  const pkg = args.find((a) => !a.startsWith('-') && a !== '•••');
  if (!pkg || pkg.startsWith('.') || /^[a-z]:[\\/]/i.test(pkg) || pkg.startsWith('/')) return null;
  return pkg;
}

/** State of a cell for drawing it. */
export type CellState = 'none' | 'on' | 'off' | 'pending';
/** A cell is "on" if any occurrence is on; "off" if all are off; "pending" = unapproved .mcp.json. */
export function cellState(defs: McpDef[] | undefined): CellState {
  if (!defs?.length) return 'none';
  if (defs.some((d) => d.enabled !== false && !(d.scope === 'project' && d.enabled === null))) return 'on';
  if (defs.some((d) => d.scope === 'project' && d.enabled === null)) return 'pending';
  return 'off';
}

// ---------- version comparison by fragments ----------

export interface DiffPiece { text: string; changed: boolean }
const tokens = (s: string) => s.match(/[A-Za-z0-9_]+|\s+|[^A-Za-z0-9_\s]/g) ?? [];
/** Pieces of `a` marking those not in `b` (LCS by fragments: words with `_`, numbers, single symbols).
 *  Consecutive changed pieces are merged: `@0.5.0` comes out as a single highlight. */
export function diffPieces(a: string, b: string): DiffPiece[] {
  const x = tokens(a), y = tokens(b);
  const n = x.length, m = y.length;
  const L: number[][] = Array.from({ length: n + 1 }, () => new Array(m + 1).fill(0));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) L[i][j] = x[i] === y[j] ? L[i + 1][j + 1] + 1 : Math.max(L[i + 1][j], L[i][j + 1]);
  const out: DiffPiece[] = [];
  const push = (text: string, changed: boolean) => {
    const last = out[out.length - 1];
    if (last && last.changed === changed) last.text += text; else out.push({ text, changed });
  };
  let i = 0, j = 0;
  while (i < n) {
    if (j < m && x[i] === y[j]) { push(x[i], false); i++; j++; }
    else if (j < m && L[i][j + 1] >= L[i + 1][j]) j++;
    else { push(x[i], true); i++; }
  }
  return out;
}

/** The `diffPieces` pieces grouped by word (separated by spaces), to draw each word in a block that
 *  never breaks inside (a command only wraps at a space). */
export function wordPieces(pieces: DiffPiece[]): DiffPiece[][] {
  const words: DiffPiece[][] = [[]];
  for (const p of pieces) {
    const parts = p.text.split(/(\s+)/);
    parts.forEach((t, k) => {
      if (k % 2 === 1) { if (words[words.length - 1].length) words.push([]); return; }
      if (t) words[words.length - 1].push({ text: t, changed: p.changed });
    });
  }
  return words.filter((w) => w.length);
}

export type TotalOut = 'untested' | 'failed' | 'auth' | 'timeout' | 'off' | 'pending' | 'claudeai';
export interface TotalBreakdown {
  counted: { name: string; tokens: number }[];
  /** Out of the sum and why. Off / unapproved ones don't make it "partial" (they aren't loaded). */
  out: { name: string; why: TotalOut }[];
  /** Same MCP in several scopes of the account: a session loads only one (local > project > user). */
  multi: { name: string; n: number }[];
}
export function totalBreakdown(rows: McpRow[], accountId: string, results: Record<string, ProbeLike | undefined>): TotalBreakdown {
  const b: TotalBreakdown = { counted: [], out: [], multi: [] };
  for (const row of rows) {
    const defs = row.cells[accountId];
    if (!defs?.length) continue;
    if (defs.length > 1) b.multi.push({ name: row.name, n: defs.length });
    const st = cellState(defs);
    if (st === 'off' || st === 'pending') { b.out.push({ name: row.name, why: st }); continue; }
    const probeable = defs.filter(shouldProbe);
    if (!probeable.length) { b.out.push({ name: row.name, why: 'claudeai' }); continue; }
    const rs = probeable.map((d) => results[probeKey(accountId, d)]);
    const bad = rs.find((r) => r && r.status !== 'ok');
    if (rs.some((r) => !r)) { b.out.push({ name: row.name, why: 'untested' }); continue; }
    if (bad) { b.out.push({ name: row.name, why: bad.status === 'needsAuth' ? 'auth' : bad.status === 'timeout' ? 'timeout' : 'failed' }); continue; }
    b.counted.push({ name: row.name, tokens: Math.max(0, ...rs.map((r) => (r as { tokensEst: number }).tokensEst)) });
  }
  return b;
}

// ---- Table density (v7) ----
// ONE density for the whole table depending on the available width (never one per cell or per column):
//   normal   → icon + scope word + state ("user ✓ 3", "project ✕ fails");
//   compact  → scope icon + state (the state word is ALWAYS the same and is never abbreviated).
// If not even compact fits all columns, the ones that fit WHOLE are shown (a window of columns with arrows on the
// sides); a cell's content is never clipped.

/** What is drawn in a cell: version label ("A", "A/B"), scope (icon + word, or "2 scopes") and state. */
export interface CellParts {
  version: string | null;
  scope: string;
  /** Fixed state word ("fails", "login", "no response"…) or the tool count. */
  status: string;
  /** There is a state icon (✓, ⚠…) in front of the text. */
  statusIcon: boolean;
}
export type Density = 'normal' | 'compact';
/** Fixed sizes in px (cell padding, icons and gaps) at a 12 px font. */
export const CELL_PX = { pad: 16, icon: 12, gap: 6, inner: 3, stIcon: 10, stGap: 4, chipPad: 6, probe: 26 } as const;

/** Width a cell takes in a density; `measure` gives the px width of a text at 12 px. Includes the gap for the
 *  probe button that shows on hover (it covers nothing). */
export function cellWidth(p: CellParts, d: Density, measure: (s: string) => number): number {
  const P = CELL_PX;
  let w = P.pad + P.probe;
  if (p.version) w += measure(p.version) + P.chipPad + P.gap;
  w += P.icon + (d === 'normal' ? P.inner + measure(p.scope) : 0) + P.gap;
  w += (p.statusIcon ? P.stIcon + P.stGap : 0) + measure(p.status);
  return Math.ceil(w);
}

/** Minimum width of a column in a density: that of its widest cell (and whatever its header or total needs). */
export function columnMinWidth(cells: readonly CellParts[], d: Density, measure: (s: string) => number, other = 0): number {
  return Math.max(other, ...cells.map((p) => cellWidth(p, d, measure)));
}

export interface TableLayout {
  density: Density;
  /** Visible columns: [start, end). */
  start: number;
  end: number;
}
/** Single density and window of whole columns for a width. `normal[i]` / `compact[i]`: minimum of each column in
 *  each density; `nameW`: names column; `gutter`: arrow gap on each side with hidden columns. */
export function tableLayout(width: number, nameW: number, normal: readonly number[], compact: readonly number[], start = 0, gutter = 28): TableLayout {
  const n = normal.length;
  const sum = (a: readonly number[]) => a.reduce((x, y) => x + y, 0);
  if (!n) return { density: 'normal', start: 0, end: 0 };
  if (nameW + sum(normal) <= width) return { density: 'normal', start: 0, end: n };
  if (nameW + sum(compact) <= width) return { density: 'compact', start: 0, end: n };
  const fits = (s: number, e: number) => nameW + sum(compact.slice(s, e)) + (s > 0 ? gutter : 0) + (e < n ? gutter : 0) <= width;
  let s = Math.max(0, Math.min(n - 1, start));
  let e = s + 1;
  while (e < n && fits(s, e + 1)) e++;
  // Room left over at the end: fill backwards (the window is always full).
  while (e === n && s > 0 && fits(s - 1, e)) s--;
  return { density: 'compact', start: s, end: e };
}
/** First column of the window so that column `idx` is fully visible (moving as little as possible). */
export function windowFor(idx: number, cur: TableLayout, width: number, nameW: number, normal: readonly number[], compact: readonly number[], gutter = 28): number {
  if (idx >= cur.start && idx < cur.end) return cur.start;
  if (idx < cur.start) return idx;
  let s = cur.start;
  while (s < idx && tableLayout(width, nameW, normal, compact, s, gutter).end <= idx) s++;
  return s;
}

/** Version label of a cell: "A" or "A/B" (several versions in the same account); null in single-version rows. */
export function cellVersionLabel(row: McpRow, defs: readonly McpDef[]): string | null {
  if (row.variants.length < 2) return null;
  const letters = [...new Set(defs.map((d) => row.variants.find((v) => v.fingerprint === d.fingerprint)?.letter).filter(Boolean))].sort();
  return letters.join('/') || null;
}
