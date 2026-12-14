// Second Opinion addon: pure logic of the card (no Tauri), so that it can be tested.
// The config is models.json in the addon data folder; the server reads it again on every call.

export type ProviderKind = 'agy' | 'codex' | 'claude' | 'openrouter' | 'local';
export type AccountKind = 'agy' | 'codex' | 'claude';

export interface SoProvider { type?: string; base?: string; key?: string; reasoning?: string; [k: string]: unknown }
export interface SoModel { provider: string; id: string; note?: string; enabled?: boolean; effort?: string; [k: string]: unknown }
export interface SoAccountCfg { id: string; label: string; dir: string | null; enabled: boolean; type: AccountKind }
export interface SoConfig {
  providers: Record<string, SoProvider>;
  models: Record<string, SoModel>;
  accounts?: SoAccountCfg[];
  panel_default?: string[];
  ask_default?: string;
  max_kchars?: number;
  max_output_tokens?: number;
  timeout_s?: number;
  /** Images per call (0 = never send images), size limit of each one and how many of the latest session images go too. */
  images_max?: number;
  images_max_mb?: number;
  session_images?: number;
  /** Consults may run as MCP background tasks (the agent keeps working and gets the answer later). Off by default. */
  background?: boolean;
  /** Turns of a session thread after which effort xhigh starts a fresh conversation (default 6). */
  fresh_after_turns?: number;
  /** A model the health check found broken is replaced by a usable one of another provider (the header says so). Off by default. */
  fallback_on_broken?: boolean;
  [k: string]: unknown;
}

/** Defaults and ranges of the image limits (the same the server uses when they are missing). */
export const IMAGE_LIMITS = {
  images_max: { def: 8, lo: 0, hi: 16 },
  images_max_mb: { def: 5, lo: 1, hi: 20 },
  session_images: { def: 3, lo: 0, hi: 8 },
  // Not an image limit, but the same kind of integer setting: turns of a session thread before effort xhigh starts fresh.
  fresh_after_turns: { def: 6, lo: 1, hi: 50 },
} as const;
export type ImageLimitKey = keyof typeof IMAGE_LIMITS;

/** From the backend (second_opinion.rs). */
export interface LlmAccount { id: string; label: string; dir: string | null; detected: boolean }
export interface AgentTarget { id: string; provider: 'claude' | 'codex' | 'opencode' | 'agy'; label: string; dir: string; isDefault: boolean; state: 'off' | 'ours' | 'foreign'; error: string | null }
export interface SoStatus {
  node: string | null; agy: string | null; codex: string | null; dataDir: string; hasKey: boolean;
  agents: AgentTarget[]; google: LlmAccount[]; codexAccounts: LlmAccount[];
  claude: string | null; claudeAccounts: LlmAccount[];
}

/** Editable row of the models table. */
export interface ModelRow { name: string; provider: string; id: string; enabled: boolean; effort: string; note: string; extra: Record<string, unknown> }

export const EFFORTS = ['', 'low', 'medium', 'high', 'xhigh'] as const;
export const NAME_RE = /^[a-z0-9][a-z0-9_-]{0,31}$/;

export function providerKind(cfg: SoConfig, prov: string): ProviderKind {
  const p = cfg.providers[prov];
  if (p?.type === 'agy') return 'agy';
  if (p?.type === 'codex') return 'codex';
  if (p?.type === 'claude') return 'claude';
  if (p?.key) return 'openrouter';
  return 'local';
}

/** It can be switched on (registered in accounts) only with Node on PATH: the server is `node <script>`. */
export function canActivate(st: Pick<SoStatus, 'node'> | null): boolean {
  return !!st?.node;
}

/** Configurable effort: the Google models carry it in their id; the rest, yes. */
export const effortApplies = (k: ProviderKind) => k !== 'agy';

export function rowsFromConfig(cfg: SoConfig): ModelRow[] {
  return Object.entries(cfg.models || {}).map(([name, m]) => {
    const { provider, id, note, enabled, effort, ...extra } = m;
    return { name, provider, id: id ?? '', enabled: enabled !== false, effort: effort ?? '', note: note ?? '', extra };
  });
}

export function configWithRows(cfg: SoConfig, rows: ModelRow[]): SoConfig {
  const models: Record<string, SoModel> = {};
  for (const r of rows) {
    const m: SoModel = { ...r.extra, provider: r.provider, id: r.id.trim() };
    if (r.note) m.note = r.note;
    if (!r.enabled) m.enabled = false;
    if (r.effort) m.effort = r.effort;
    models[r.name.trim()] = m;
  }
  const enabled = new Set(rows.filter((r) => r.enabled).map((r) => r.name.trim()));
  return {
    ...cfg,
    models,
    panel_default: (cfg.panel_default || []).filter((n) => n in models),
    ask_default: cfg.ask_default && enabled.has(cfg.ask_default) ? cfg.ask_default : [...enabled][0],
  };
}

/** Validation problem: i18n key + variables. */
export interface Issue { key: string; vars?: Record<string, string | number> }

export function validate(cfg: SoConfig, rows: ModelRow[], hasKey: boolean): Issue[] {
  const out: Issue[] = [];
  const seen = new Set<string>();
  for (const r of rows) {
    const n = r.name.trim();
    if (!NAME_RE.test(n)) out.push({ key: 'addons.so.errName', vars: { name: n || '""' } });
    else if (seen.has(n)) out.push({ key: 'addons.so.errDuplicate', vars: { name: n } });
    seen.add(n);
    const k = providerKind(cfg, r.provider);
    if (!cfg.providers[r.provider]) out.push({ key: 'addons.so.errProvider', vars: { name: n } });
    // Codex without an id = the model in that account's Codex config; Claude without an id = its default model.
    if (!r.id.trim() && k !== 'codex' && k !== 'claude') out.push({ key: 'addons.so.errId', vars: { name: n } });
    if (r.enabled && k === 'openrouter' && !hasKey) out.push({ key: 'addons.so.errNoKey', vars: { name: n } });
    if (r.enabled && k === 'local' && !String(cfg.providers[r.provider]?.base || '').trim()) out.push({ key: 'addons.so.errNoBase', vars: { name: n } });
  }
  const enabled = rows.filter((r) => r.enabled).map((r) => r.name.trim());
  if (!enabled.length) out.push({ key: 'addons.so.errNoneEnabled' });
  const panel = (cfg.panel_default || []).filter((n) => enabled.includes(n));
  if (enabled.length && !panel.length) out.push({ key: 'addons.so.errPanel' });
  const num = (v: unknown, lo: number, hi: number) => typeof v === 'number' && Number.isFinite(v) && v >= lo && v <= hi;
  if (!num(cfg.max_kchars ?? 320, 10, 2000)) out.push({ key: 'addons.so.errRange', vars: { what: 'max_kchars', lo: 10, hi: 2000 } });
  if (!num(cfg.max_output_tokens ?? 32000, 256, 200000)) out.push({ key: 'addons.so.errRange', vars: { what: 'max_tokens', lo: 256, hi: 200000 } });
  if (!num(cfg.timeout_s ?? 600, 30, 3600)) out.push({ key: 'addons.so.errRange', vars: { what: 'timeout_s', lo: 30, hi: 3600 } });
  for (const [k, l] of Object.entries(IMAGE_LIMITS)) {
    const v = cfg[k] ?? l.def;
    if (!num(v, l.lo, l.hi) || !Number.isInteger(v)) out.push({ key: 'addons.so.errRange', vars: { what: k, lo: l.lo, hi: l.hi } });
  }
  for (const type of ['agy', 'codex', 'claude'] as const) {
    const uses = rows.some((r) => r.enabled && providerKind(cfg, r.provider) === type);
    const accs = (cfg.accounts || []).filter((a) => (a.type || 'agy') === type);
    // The addon finds an account (and keeps its quota and live-test records) by type and id: two with one id would mix.
    const ids = accs.map((a) => String(a.id));
    const dup = ids.find((id, i) => ids.indexOf(id) !== i);
    if (dup !== undefined) out.push({ key: 'addons.so.errDupAccount', vars: { id: dup } });
    if (uses && accs.length && !accs.some((a) => a.enabled)) out.push({ key: type === 'agy' ? 'addons.so.errNoGoogle' : type === 'codex' ? 'addons.so.errNoCodexAcc' : 'addons.so.errNoClaudeAcc' });
  }
  return out;
}

/** FNV-1a (32 bits) of the normalised folder, 8 hex digits: the same as `dir_hash` in second_opinion.rs. */
export function dirHash(dir: string): string {
  const norm = dir.replace(/\//g, '\\').replace(/\\+$/, '').toLowerCase();
  let h = 0x811c9dc5;
  for (const b of new TextEncoder().encode(norm)) h = Math.imul(h ^ b, 0x01000193) >>> 0;
  return h.toString(16).padStart(8, '0');
}

/** `base` if no other account has it; otherwise `<base>-<hash of the folder>` (stable: it depends on the folder, not
 *  on the order), and a counter only if even that is taken. Same rule as `unique_id` in second_opinion.rs. */
export function uniqueAccountId(base: string, dir: string | null, taken: ReadonlySet<string>): string {
  if (!taken.has(base)) return base;
  const h = `${base}-${dirHash(dir ?? 'default')}`;
  if (!taken.has(h)) return h;
  for (let n = 2; ; n++) if (!taken.has(`${h}-${n}`)) return `${h}-${n}`;
}

/**
 * Accounts the server may use (Google through agy, Codex or Claude), in order, with their checkbox. The detected ones + the
 * ones in the config; an account with no entry in the config is off except Default (by default, only Default).
 * A saved account keeps its id (its folder finds it); a new one gets an id no other row has.
 */
export interface AccountRow extends LlmAccount { enabled: boolean }
export function accountRows(detected: LlmAccount[], cfg: SoConfig, type: AccountKind): AccountRow[] {
  const saved = (cfg.accounts || []).filter((a) => (a.type || 'agy') === type);
  const key = (a: { id: string; dir: string | null }) => (a.dir ? a.dir.toLowerCase() : 'default');
  const byKey = new Map(saved.map((a) => [key(a), a]));
  const rows: AccountRow[] = [];
  // Order: the saved one (it is the rotation order); then the newly detected ones.
  for (const s of saved) {
    const d = detected.find((x) => key(x) === key(s));
    rows.push({ id: String(s.id), label: s.label || d?.label || String(s.id), dir: s.dir, detected: !!d?.detected, enabled: s.enabled });
  }
  const taken = new Set(rows.map((r) => r.id));
  for (const d of detected) {
    if (byKey.has(key(d))) continue;
    const id = uniqueAccountId(d.id, d.dir, taken);
    taken.add(id);
    rows.push({ ...d, id, enabled: !d.dir && !saved.length });
  }
  return rows;
}

export function withAccounts(cfg: SoConfig, type: AccountKind, rows: AccountRow[]): SoConfig {
  const others = (cfg.accounts || []).filter((a) => (a.type || 'agy') !== type);
  return { ...cfg, accounts: [...others, ...rows.map((r) => ({ id: r.id, label: r.label, dir: r.dir, enabled: r.enabled, type }))] };
}

/** % left of the 5-hour and weekly windows of the model's quota group (Gemini or "Claude and GPT"). */
export interface Buckets { [id: string]: { f: number | null; reset?: string | null } }
export function quotaOf(buckets: Buckets | undefined, group: 'gemini' | '3p' = 'gemini'): { five: number | null; week: number | null } {
  const pct = (b?: { f: number | null }) => (b && typeof b.f === 'number' ? Math.round(b.f * 100) : null);
  return { five: pct(buckets?.[`${group}-5h`]), week: pct(buckets?.[`${group}-weekly`]) };
}

/** Which agent accounts change when "Apply" is pressed: the ticked ones that are not there, and ours that were unticked. */
export function registerPlan(agents: AgentTarget[], wanted: Set<string>): { on: string[]; off: string[] } {
  const on = agents.filter((a) => wanted.has(a.id) && a.state === 'off').map((a) => a.id);
  const off = agents.filter((a) => !wanted.has(a.id) && a.state === 'ours').map((a) => a.id);
  return { on, off };
}

/**
 * Same family: the addon is (or will be) registered in a Claude account and an enabled model is a Claude one. Then the
 * card says that a Claude advisor for a Claude agent shares more blind spots than another family.
 */
export function sameFamily(agents: AgentTarget[], wanted: Set<string>, cfg: SoConfig, rows: ModelRow[]): boolean {
  const claudeCaller = agents.some((a) => a.provider === 'claude' && (wanted.has(a.id) || a.state === 'ours'));
  return claudeCaller && rows.some((r) => r.enabled && providerKind(cfg, r.provider) === 'claude');
}

// ---------- health check of the advisors (the server's `--doctor` report, through so_doctor) ----------

export type Health = 'ok' | 'warn' | 'missing';
export interface DoctorProblem { msg: string; fix: string }
export interface DoctorAccount { id: string; signedIn?: boolean; quota?: Record<string, { left: number | null; reset: string | null; group: string }>; offers?: string[] | null; problems: DoctorProblem[] }
export interface DoctorProvider { type: string; status: Health; exe?: string | null; version?: string | null; base?: string; credit?: { limit: number | null; remaining: number | null; usage: number | null }; problems: DoctorProblem[]; accounts: DoctorAccount[] }
export interface DoctorModel { provider: string; type: string; status: Health; reason: string; caps: { read: boolean; search: boolean; writeBlocked: boolean; how: string } }
export interface DoctorReport {
  t?: number;
  node?: string | null;
  /** "node-missing": the server could not run at all; any other text: the check itself failed. */
  error?: string;
  self?: { read: boolean; search: boolean; confined: boolean };
  providers?: Record<string, DoctorProvider>;
  models?: Record<string, DoctorModel>;
}
/** One row of the card per provider (and per account when there are several). */
export interface HealthRow { key: string; provider: string; account: string | null; status: Health; version: string | null; exe: string | null; quota: string[]; credit: number | null; problems: DoctorProblem[]; models: string[] }

const worst = (a: Health, b: Health): Health => (a === 'missing' || b === 'missing' ? 'missing' : a === 'warn' || b === 'warn' ? 'warn' : 'ok');

export function healthRows(rep: DoctorReport | null): HealthRow[] {
  if (!rep?.providers) return [];
  const out: HealthRow[] = [];
  for (const [p, r] of Object.entries(rep.providers)) {
    const models = Object.entries(rep.models || {}).filter(([, m]) => m.provider === p).map(([n]) => n);
    const base = { provider: p, version: r.version ?? null, exe: r.exe ?? r.base ?? null, credit: r.credit?.remaining ?? null, models };
    const accounts = r.accounts || [];
    if (accounts.length <= 1) {
      const a = accounts[0];
      out.push({ ...base, key: p, account: a && a.id !== 'default' ? a.id : null, status: r.status, quota: quotaLines(a), problems: [...r.problems, ...(a?.problems || [])] });
      continue;
    }
    for (const a of accounts) {
      const st: Health = a.signedIn === false ? 'missing' : a.problems.length ? 'warn' : 'ok';
      out.push({ ...base, key: `${p}:${a.id}`, account: a.id, status: worst(st, r.problems.length ? 'warn' : 'ok'), quota: quotaLines(a), problems: [...r.problems, ...a.problems] });
    }
  }
  return out;
}
/** "gemini-5h 45%" per quota bucket. */
function quotaLines(a: DoctorAccount | undefined): string[] {
  return Object.entries(a?.quota || {}).map(([id, q]) => `${id} ${typeof q.left === 'number' ? Math.round(q.left * 100) + '%' : '?'}${q.reset ? ` (reset ${q.reset})` : ''}`);
}
/** Health of one model by name (null = not checked yet). */
export function modelHealth(rep: DoctorReport | null, name: string): DoctorModel | null {
  return rep?.models?.[name] ?? null;
}
