// Form and preview of the MCP manager (add / apply to / remove from / match). Pure module.
// The UI never receives secret values from the accounts: the form only carries what the user types or pastes,
// and "Apply to…" / "Match this one" send Rust a reference to the source account.
import type { McpAccount, McpChange, McpDef, McpDefInput, McpPlanStep, McpStepResult } from './backend.ts';
import type { McpDraft, McpKv } from './mcppaste.ts';
import type { McpRow, McpRowLike } from './mcpmatrix.ts';
import { isActive } from './mcpmatrix.ts';

export interface McpForm {
  name: string;
  transport: 'stdio' | 'http' | 'sse';
  command: string;
  /** One argument per line (no quotes: what's on the line is the argument). */
  argsText: string;
  url: string;
  env: McpKv[];
  headers: McpKv[];
  bearerEnvVar: string;
  /** Scope (Claude): `user` for the whole account; `local` and `project` in a folder (`project`). Codex and opencode: global only. */
  scope: 'user' | 'local' | 'project';
  project: string;
}

export function emptyForm(): McpForm {
  return { name: '', transport: 'stdio', command: '', argsText: '', url: '', env: [], headers: [], bearerEnvVar: '', scope: 'user', project: '' };
}

export function formFromDraft(d: McpDraft): McpForm {
  return {
    name: d.name, transport: d.transport, command: d.command, argsText: d.args.join('\n'), url: d.url,
    env: d.env.map((x) => ({ ...x })), headers: d.headers.map((x) => ({ ...x })), bearerEnvVar: d.bearerEnvVar,
    scope: 'user', project: '',
  };
}

export const formArgs = (f: McpForm) => f.argsText.split(/\r?\n/).filter((l) => l.trim() !== '');

/** i18n keys `settings.mcp.servers.form.err.*` for what is missing or wrong. Empty = the preview can be requested. */
export type McpFormError = 'name' | 'command' | 'url' | 'envKey' | 'headerKey' | 'bearer' | 'project' | 'targets' | 'placeholder';

/** Is it a README example placeholder and not a real value? (YOUR_KEY, <token>, xxx…, sk-..., changeme…)
 *  Variable references (`${TOKEN}`, `{env:TOKEN}`) are NOT: the tool resolves them. */
export function isReadmePlaceholder(value: string): boolean {
  const v = value.trim();
  if (!v || /^\$\{[A-Za-z_][A-Za-z0-9_]*\}$|^\{env:[A-Za-z_][A-Za-z0-9_]*\}$/.test(v)) return false;
  return [
    /^<[^<>]+>$/, // <token>, <your-api-key>
    /^\[[^\]]+\]$/, // [API_KEY]
    /^\{\{[^}]+\}\}$/, // {{TOKEN}}
    /(^|[^A-Za-z])(your|my)[-_ ]?[a-z0-9_-]*(key|token|secret|password|pass|pat|id)\b/i, // YOUR_KEY, your-api-key, my_token
    /^(x{3,}|\*{3,}|\.{3}|…|-+)$/i, // xxx, ***, ...
    /^[a-z]{2,4}[-_](x{3,}|\.{3}|…)/i, // sk-xxxx, ghp_..., pk_…
    /^(changeme|change[-_]me|replace[-_]?me|placeholder|todo|tbd|insert[-_ ].*|paste[-_ ].*|(api[-_]?)?(key|token)[-_]?here|here)$/i,
  ].some((r) => r.test(v));
}
/** Form values that are the README placeholder (env, headers, arguments and the URL query). */
export function placeholderFields(f: McpForm): { env: number[]; headers: number[]; args: boolean; url: boolean } {
  const env = f.env.flatMap((e, i) => (isReadmePlaceholder(e.value) ? [i] : []));
  const headers = f.headers.flatMap((h, i) => (isReadmePlaceholder(h.value.replace(/^Bearer\s+/i, '')) ? [i] : []));
  const args = f.transport === 'stdio' && formArgs(f).some((a) => isReadmePlaceholder(a) || isReadmePlaceholder(a.replace(/^--?[A-Za-z0-9-]+=/, '')));
  const url = f.transport !== 'stdio' && (f.url.split('?')[1] ?? '').split('&').some((p) => isReadmePlaceholder(decodeURIComponent(p.split('=')[1] ?? '')));
  return { env, headers, args, url };
}
export function validateForm(f: McpForm, targets: string[]): McpFormError[] {
  const out: McpFormError[] = [];
  if (!/^[A-Za-z0-9_][A-Za-z0-9_.-]{0,63}$/.test(f.name.trim())) out.push('name');
  if (f.transport === 'stdio') {
    if (!f.command.trim()) out.push('command');
    if (f.env.some((e) => (e.key.trim() || e.value) && !/^[A-Za-z_][A-Za-z0-9_]*$/.test(e.key.trim()))) out.push('envKey');
  } else {
    if (!/^https?:\/\/\S+$/i.test(f.url.trim())) out.push('url');
    if (f.headers.some((h) => (h.key.trim() || h.value) && !/^[A-Za-z0-9!#$%&'*+.^_`|~-]+$/.test(h.key.trim()))) out.push('headerKey');
    if (f.bearerEnvVar.trim() && !/^[A-Za-z_][A-Za-z0-9_]*$/.test(f.bearerEnvVar.trim())) out.push('bearer');
  }
  if (f.scope !== 'user' && !f.project.trim()) out.push('project');
  if (!targets.length) out.push('targets');
  const ph = placeholderFields(f);
  if (ph.env.length || ph.headers.length || ph.args || ph.url) out.push('placeholder');
  return out;
}

/** Errors that are shown: none on open; a field's one when the user leaves it (`touched`); all of them when pressing
 *  "Preview" (`tried`). A freshly opened form is never born red. */
export function shownErrors(errors: McpFormError[], touched: Partial<Record<McpFormError, boolean>>, tried: boolean): McpFormError[] {
  return tried ? [...errors] : errors.filter((e) => touched[e]);
}

/** Form → what Rust expects. Empty rows are dropped; whatever doesn't apply to the transport too. */
export function formToDef(f: McpForm): McpDefInput {
  const rows = (v: McpKv[]) => v.filter((x) => x.key.trim()).map((x) => ({ key: x.key.trim(), value: x.value }));
  const stdio = f.transport === 'stdio';
  return {
    name: f.name.trim(),
    transport: f.transport,
    command: stdio ? f.command.trim() : null,
    args: stdio ? formArgs(f) : [],
    url: stdio ? null : f.url.trim(),
    env: stdio ? rows(f.env) : [],
    headers: stdio ? [] : rows(f.headers),
    bearerEnvVar: stdio || !f.bearerEnvVar.trim() ? null : f.bearerEnvVar.trim(),
    scope: f.scope,
    projectPath: f.scope === 'user' ? null : f.project.trim(),
  };
}

/** Accounts Orchestra can write to (all the listed ones: Claude/Codex per account, opencode global). */
export const writableAccounts = (accounts: McpAccount[]) => accounts.filter((a) => !a.error || a.provider !== 'codex');

/** Scopes Orchestra edits: user (Claude/Codex) and global (opencode). */
export const editableScope = (d: McpDef) => d.scope === 'user' || d.scope === 'global';

/** Source of a row for copying it: the first account that has it in an editable scope (or any unmanaged one). */
export function rowSource(row: McpRowLike, accounts: McpAccount[]): { accountId: string; def: McpDef } | null {
  for (const editable of [true, false]) {
    for (const a of accounts) {
      const d = row.cells[a.id]?.find((x) => !x.managedBy && (!editable || editableScope(x)));
      if (d) return { accountId: a.id, def: d };
    }
  }
  return null;
}

/** "Apply to…": accounts that don't have this name in their editable scope yet. */
export function copyTargets(row: McpRowLike, rows: McpRow[], accounts: McpAccount[]): string[] {
  return accounts.filter((a) => !rows.some((r) => r.name === row.name && r.cells[a.id]?.some(editableScope))).map((a) => a.id);
}

/** "Remove from…": accounts that have this variant in an editable scope. */
export function removeTargets(row: McpRowLike, accounts: McpAccount[]): string[] {
  return accounts.filter((a) => row.cells[a.id]?.some(editableScope)).map((a) => a.id);
}

/** "Match the others to this variant": accounts with the same name but another variant (in an editable scope). */
export function equalizeTargets(row: McpRowLike, rows: McpRow[], accounts: McpAccount[]): string[] {
  return accounts
    .filter((a) => !row.cells[a.id]?.some(editableScope) && rows.some((r) => r.name === row.name && r.cells[a.id]?.some(editableScope)))
    .map((a) => a.id);
}

export function copyChange(row: McpRowLike, accounts: McpAccount[], targets: string[], replace: boolean): McpChange | null {
  const src = rowSource(row, accounts);
  if (!src) return null;
  return { kind: 'copy', from: { accountId: src.accountId, scope: src.def.scope, name: src.def.name, projectPath: src.def.projectPath }, targets, replace };
}

export interface PlanSummary { apply: number; skip: number; blocked: number }
export function planSummary(steps: McpPlanStep[]): PlanSummary {
  const s = { apply: 0, skip: 0, blocked: 0 };
  for (const x of steps) {
    if (x.blocked) s.blocked++;
    else if (x.action === 'skip') s.skip++;
    else s.apply++;
  }
  return s;
}
/** It can only be applied if there is something to do. Blocked accounts are skipped (nothing is half-applied in them). */
export const canApply = (steps: McpPlanStep[]) => planSummary(steps).apply > 0;

/** Result summary: how many accounts ended up fine and which ones failed. */
export function resultSummary(results: McpStepResult[]): { ok: number; failed: number; skipped: number } {
  return {
    ok: results.filter((r) => r.status === 'ok').length,
    failed: results.filter((r) => r.status === 'failed').length,
    skipped: results.filter((r) => r.status === 'skipped').length,
  };
}

/** After applying and listing again: does the MCP appear (or no longer appear) in each touched account? */
export function relistCheck(change: McpChange, results: McpStepResult[], accounts: McpAccount[]): Record<string, boolean> {
  const name = change.kind === 'add' ? change.def.name.trim() : change.kind === 'copy' ? change.from.name : change.name;
  const out: Record<string, boolean> = {};
  for (const r of results) {
    if (r.status !== 'ok') continue;
    const a = accounts.find((x) => x.id === r.accountId);
    const present = !!a?.servers.some((d) => d.name === name && editableScope(d));
    out[r.accountId] = change.kind === 'remove' ? !present : present;
  }
  return out;
}

// ---------- faithful preview: one line per account, including the ones that don't change ----------

/** What happens to each account: no changes / replaces X → Y / adds / removes (scope, file) / can't / skipped. */
export type PreviewKind = 'same' | 'replace' | 'add' | 'remove' | 'blocked' | 'skip';
export interface PreviewEntry {
  accountId: string;
  kind: PreviewKind;
  /** `replace`: letters of the versions that go away (empty if the row has no versions). */
  from: string[];
  /** Version that stays (letter) or null if the row has no versions. */
  to: string | null;
  /** Scope that is touched (or the one that already has the version, in `same`). */
  scope: McpDef['scope'] | null;
  file: string;
  /** Same name in other scopes (local / project) of that account: not touched, they stay. */
  keeps: McpDef[];
  /** `blocked` / `skip`: Rust's reason (untranslated). */
  reason: string | null;
  lines: string[];
  /** The account wasn't in the request: listed so it can be seen that it doesn't change. */
  untouched: boolean;
}

const nameOf = (c: McpChange) => (c.kind === 'add' ? c.def.name.trim() : c.kind === 'copy' ? c.from.name : c.name);
const letterOf = (rows: McpRow[], name: string, fp: string | null): string | null => {
  const r = rows.find((x) => x.name === name);
  if (!r || r.variants.length < 2 || !fp) return null;
  return r.variants.find((v) => v.fingerprint === fp)?.letter ?? null;
};

/** Preview of a change: Rust's steps translated to one entry per account. In "Match" (copy + replace) the accounts
 *  that ALREADY have that version are added as "no changes", so the preview matches the table. */
export function previewEntries(change: McpChange, steps: McpPlanStep[], accounts: McpAccount[], rows: McpRow[], variant?: McpRowLike): PreviewEntry[] {
  const name = nameOf(change);
  const fp = variant?.def.fingerprint ?? null;
  const to = change.kind === 'remove' ? null : letterOf(rows, name, fp);
  const defsIn = (id: string) => accounts.find((a) => a.id === id)?.servers.filter((d) => d.name === name) ?? [];
  const out: PreviewEntry[] = steps.map((s) => {
    const defs = defsIn(s.accountId);
    const ed = defs.find(editableScope) ?? null;
    const keeps = defs.filter((d) => !editableScope(d));
    const base: PreviewEntry = { accountId: s.accountId, kind: 'add', from: [], to, scope: ed?.scope ?? (s.provider === 'opencode' ? 'global' : 'user'), file: s.file, keeps, reason: null, lines: s.lines, untouched: false };
    if (change.kind === 'add' && change.def.scope && change.def.scope !== 'user') base.scope = change.def.scope;
    if (s.blocked) return { ...base, kind: 'blocked', reason: s.blocked };
    if (s.action === 'skip') return { ...base, kind: /Already there/i.test(s.note ?? '') ? 'same' : 'skip', reason: s.note };
    if (s.action === 'replace') {
      const from = defs.filter(editableScope).map((d) => letterOf(rows, name, d.fingerprint)).filter((l): l is string => !!l && l !== to);
      return { ...base, kind: 'replace', from };
    }
    if (s.action === 'remove') return { ...base, kind: 'remove', to: ed ? letterOf(rows, name, ed.fingerprint) : null };
    return base;
  });
  if (change.kind === 'copy' && change.replace && fp) {
    for (const a of accounts) {
      if (steps.some((s) => s.accountId === a.id)) continue;
      const d = a.servers.find((x) => x.name === name && x.fingerprint === fp && editableScope(x));
      if (d) out.push({ accountId: a.id, kind: 'same', from: [], to, scope: d.scope, file: '', keeps: a.servers.filter((x) => x.name === name && !editableScope(x)), reason: null, lines: [], untouched: true });
    }
  }
  const order = accounts.map((a) => a.id);
  return out.sort((a, b) => order.indexOf(a.accountId) - order.indexOf(b.accountId));
}

/** A preview line split to show it whole: the JSON (argument of `add-json` or opencode value)
 *  is formatted over several lines; the rest, as is. */
export function formatPlanLine(line: string): { head: string; json: string | null; tail: string } {
  const quoted = line.match(/^(.*? )'(\{.*\})'( .*)?$/s);
  const assigned = !quoted ? line.match(/^(.*? = )(\{.*\})$/s) : null;
  const m = quoted ?? assigned;
  if (m) {
    try {
      return { head: m[1] + (quoted ? "'" : ''), json: JSON.stringify(JSON.parse(m[2]), null, 2), tail: (quoted ? "'" : '') + (m[3] ?? '') };
    } catch { /* not JSON: as is */ }
  }
  return { head: line, json: null, tail: '' };
}

// ---------- what stays active after Remove / Match: copies in the local or project scope ----------

/** Copy of the same MCP in a scope Orchestra doesn't touch by default (local or project) that wins over the user one in
 *  its folder: after the change, that account WILL KEEP using that version there. */
export interface Linger {
  accountId: string;
  /** Letter of the version that stays (null if the row has no versions). */
  letter: string | null;
  scope: 'local' | 'project';
  path: string;
  /** Can be included in the change (`includeLocal`): Claude, local scope. The project one is the repository's `.mcp.json`. */
  removable: boolean;
}

/** Active local/project copies that would remain after a Remove (all those of the target accounts) or a Match (those of
 *  ANOTHER version, in any account with that MCP). `includeLocal`: the local-scope ones are removed with the change. */
export function lingering(change: McpChange, accounts: McpAccount[], rows: McpRow[], variant?: McpRowLike, includeLocal = false): Linger[] {
  if (change.kind === 'add' || (change.kind === 'copy' && !change.replace)) return [];
  const name = nameOf(change);
  const fp = change.kind === 'copy' ? variant?.def.fingerprint ?? null : null;
  const ids = change.kind === 'remove' ? change.targets : accounts.map((a) => a.id);
  const out: Linger[] = [];
  for (const a of accounts) {
    if (!ids.includes(a.id)) continue;
    for (const d of a.servers) {
      if (d.name !== name || (d.scope !== 'local' && d.scope !== 'project') || !isActive(d)) continue;
      if (fp && d.fingerprint === fp) continue; // already the chosen version
      const removable = a.provider === 'claude' && d.scope === 'local';
      if (includeLocal && removable) continue;
      out.push({ accountId: a.id, letter: letterOf(rows, name, d.fingerprint), scope: d.scope, path: d.projectPath ?? '', removable });
    }
  }
  return out;
}
