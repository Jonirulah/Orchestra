// Custom environment variables of agent terminals (Settings → Agents and each account). Pure module: tested with `node --test`.
//
// They're computed WHEN LAUNCHING the process (terminals.ts → `spawnEnv` hook), never saved in `pane.spec.env`: so a restored or
// restarted pane takes the settings of that moment (removing a variable also removes it from saved panes).
// Order: global < account < the ones Orchestra puts in the spec (CLAUDE_CONFIG_DIR, CODEX_HOME, XDG_*, ORCHESTRA_ACCOUNT), which are also
// reserved: a custom row with that name gets a warning and isn't applied. USERPROFILE and AGY_CLI_FORCE_FILE_TOKEN_STORAGE are too:
// they isolate the Antigravity accounts (only around `agy`) and a custom row would break the PowerShell profile or the Default account.

export interface EnvRow { key: string; value: string }

export type EnvIssue = 'invalid' | 'duplicate' | 'reserved';

export const ENV_NAME = /^[A-Za-z_][A-Za-z0-9_]*$/;
/** The ones Orchestra sets to isolate each account: they can't be overridden. */
export const RESERVED_ENV = ['CLAUDE_CONFIG_DIR', 'CODEX_HOME', 'XDG_DATA_HOME', 'XDG_STATE_HOME', 'ORCHESTRA_ACCOUNT', 'ORCHESTRA_PANE', 'USERPROFILE', 'AGY_CLI_FORCE_FILE_TOKEN_STORAGE',
  // agents-x (agy-x): what arms Orchestra's hooks in an Antigravity pane (agyhooks.ts); only Orchestra sets them.
  'ORCHESTRA_AGENT_HOOKS', 'ORCHESTRA_AGENT_HOOK_EXE', 'ORCHESTRA_AGENT_HOOK_DIR'] as const;
/** The Settings shortcut: "Claude Code experimental code mode". */
export const CODE_MODE_ENV = 'CLAUDE_CODE_EXPERIMENTAL_CODE_MODE';

export const ENV_LIMITS = { rows: 64, key: 128, value: 8192 } as const;

const isReserved = (k: string) => (RESERVED_ENV as readonly string[]).includes(k.toUpperCase());
/** Windows doesn't distinguish case in variable names: `Foo` and `FOO` are the same. */
const norm = (k: string) => k.trim().toUpperCase();

/** Saved data → valid rows as data (strings, no control characters, capped). Half-written rows are kept. */
export function cleanEnvRows(raw: unknown): EnvRow[] {
  if (!Array.isArray(raw)) return [];
  const out: EnvRow[] = [];
  for (const r of raw) {
    if (out.length >= ENV_LIMITS.rows) break;
    if (!r || typeof r !== 'object') continue;
    const o = r as Record<string, unknown>;
    if (typeof o.key !== 'string' || typeof o.value !== 'string') continue;
    out.push({
      key: o.key.replace(/[\u0000-\u001f\u007f=]/g, '').slice(0, ENV_LIMITS.key),
      value: o.value.replace(/\u0000/g, '').slice(0, ENV_LIMITS.value),
    });
  }
  return out;
}

/** Problem of each row (null = it applies). An empty row (no name or value) isn't a problem: it's ignored. */
export function envIssues(rows: readonly EnvRow[]): (EnvIssue | null)[] {
  const seen = new Set<string>();
  return rows.map((r) => {
    const k = r.key.trim();
    if (!k) return r.value ? 'invalid' : null;
    if (!ENV_NAME.test(k)) return 'invalid';
    if (isReserved(k)) return 'reserved';
    if (seen.has(norm(k))) return 'duplicate';
    seen.add(norm(k));
    return null;
  });
}

/** The rows that really apply, as a map. */
export function envMap(rows: readonly EnvRow[] | undefined): Record<string, string> {
  if (!rows?.length) return {};
  const iss = envIssues(rows);
  const out: Record<string, string> = {};
  rows.forEach((r, i) => { if (!iss[i] && r.key.trim()) out[r.key.trim()] = r.value; });
  return out;
}

/** Merges two maps with the Windows criterion (case-insensitive): `top` wins. */
function overlay(base: Record<string, string>, top: Record<string, string>): Record<string, string> {
  const out = { ...base };
  for (const [k, v] of Object.entries(top)) {
    for (const b of Object.keys(out)) if (b !== k && norm(b) === norm(k)) delete out[b];
    out[k] = v;
  }
  return out;
}

export interface EnvPane { kind: string; ref?: string; spec: { env?: Record<string, string> } }
export interface EnvAccount { id: string; env?: EnvRow[] }

/** The pane's account: the one the spec says (ORCHESTRA_ACCOUNT) or its reference. */
function accountOf(p: EnvPane, accounts: readonly EnvAccount[]): EnvAccount | undefined {
  const id = p.spec.env?.ORCHESTRA_ACCOUNT ?? p.ref;
  return id ? accounts.find((a) => a.id === id) : undefined;
}

/** A pane's custom variables: agent panes only (Claude, Codex, opencode, MCP sign-ins). */
export function customEnvFor(p: EnvPane, global: readonly EnvRow[], accounts: readonly EnvAccount[]): Record<string, string> {
  if (p.kind !== 'agent') return {};
  return overlay(envMap(global), envMap(accountOf(p, accounts)?.env));
}

/** Environment the process is launched with: the custom ones below the spec's. undefined = no extra environment. */
export function spawnEnv(p: EnvPane, global: readonly EnvRow[], accounts: readonly EnvAccount[]): Record<string, string> | undefined {
  const env = overlay(customEnvFor(p, global, accounts), p.spec.env ?? {});
  return Object.keys(env).length ? env : undefined;
}

// ---------- code mode shortcut ----------

export const codeModeOn = (rows: readonly EnvRow[]): boolean => envMap(rows)[CODE_MODE_ENV] === '1';

/** Turns on (row `=1`, reusing any existing one) or off (removes all rows with that name). Returns a new list. */
export function setCodeMode(rows: readonly EnvRow[], on: boolean): EnvRow[] {
  const is = (r: EnvRow) => norm(r.key) === CODE_MODE_ENV;
  if (!on) return rows.filter((r) => !is(r)).map((r) => ({ ...r }));
  let done = false;
  const out: EnvRow[] = [];
  for (const r of rows) {
    if (!is(r)) { out.push({ ...r }); continue; }
    if (!done) { out.push({ key: CODE_MODE_ENV, value: '1' }); done = true; }
  }
  if (!done) out.push({ key: CODE_MODE_ENV, value: '1' });
  return out;
}

// ---------- backup ----------

/** Names that sound like a secret: those rows don't go into a backup (same criterion as backup.ts, plus API "…KEY"). */
const SECRET_ENV = /pass(word|phrase)|secret|token|credential|api_?key|(^|_)key$/i;
export const isSecretEnv = (k: string): boolean => SECRET_ENV.test(k);

/** Rows that travel in a backup: without the secret-named ones and without the empty ones. */
export function exportableEnv(rows: readonly EnvRow[] | undefined): EnvRow[] {
  return (rows ?? []).filter((r) => r.key.trim() && !isSecretEnv(r.key)).map((r) => ({ key: r.key, value: r.value }));
}
