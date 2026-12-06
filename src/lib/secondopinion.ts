// Addon Second Opinion: lógica pura de la tarjeta (sin Tauri), para poder probarla.
// La config es el modelos.json de la carpeta de datos del addon; el servidor la relee en cada llamada.

export type ProviderKind = 'agy' | 'codex' | 'openrouter' | 'local';

export interface SoProvider { tipo?: string; base?: string; clave?: string; razonamiento?: string; [k: string]: unknown }
export interface SoModel { proveedor: string; id: string; nota?: string; enabled?: boolean; effort?: string; [k: string]: unknown }
export interface SoAccountCfg { id: string; label: string; dir: string | null; enabled: boolean; tipo: 'agy' | 'codex' }
export interface SoConfig {
  proveedores: Record<string, SoProvider>;
  modelos: Record<string, SoModel>;
  accounts?: SoAccountCfg[];
  consejo_por_defecto?: string[];
  ask_default?: string;
  max_kchars?: number;
  max_tokens_salida?: number;
  timeout_s?: number;
  [k: string]: unknown;
}

/** Del backend (second_opinion.rs). */
export interface LlmAccount { id: string; label: string; dir: string | null; detected: boolean }
export interface AgentTarget { id: string; provider: 'claude' | 'codex' | 'opencode' | 'agy'; label: string; dir: string; isDefault: boolean; state: 'off' | 'ours' | 'foreign'; error: string | null }
export interface SoStatus {
  node: string | null; agy: string | null; codex: string | null; dataDir: string; hasKey: boolean;
  agents: AgentTarget[]; google: LlmAccount[]; codexAccounts: LlmAccount[];
}

/** Fila editable de la tabla de modelos. */
export interface ModelRow { name: string; provider: string; id: string; enabled: boolean; effort: string; note: string; extra: Record<string, unknown> }

export const EFFORTS = ['', 'low', 'medium', 'high', 'xhigh'] as const;
export const NAME_RE = /^[a-z0-9][a-z0-9_-]{0,31}$/;

export function providerKind(cfg: SoConfig, prov: string): ProviderKind {
  const p = cfg.proveedores[prov];
  if (p?.tipo === 'agy') return 'agy';
  if (p?.tipo === 'codex') return 'codex';
  if (p?.clave) return 'openrouter';
  return 'local';
}

/** Se puede activar (registrar en cuentas) solo con Node en el PATH: el servidor es `node <script>`. */
export function canActivate(st: Pick<SoStatus, 'node'> | null): boolean {
  return !!st?.node;
}

/** Esfuerzo configurable: los de Google lo llevan en el id; el resto, sí. */
export const effortApplies = (k: ProviderKind) => k !== 'agy';

export function rowsFromConfig(cfg: SoConfig): ModelRow[] {
  return Object.entries(cfg.modelos || {}).map(([name, m]) => {
    const { proveedor, id, nota, enabled, effort, ...extra } = m;
    return { name, provider: proveedor, id: id ?? '', enabled: enabled !== false, effort: effort ?? '', note: nota ?? '', extra };
  });
}

export function configWithRows(cfg: SoConfig, rows: ModelRow[]): SoConfig {
  const modelos: Record<string, SoModel> = {};
  for (const r of rows) {
    const m: SoModel = { ...r.extra, proveedor: r.provider, id: r.id.trim() };
    if (r.note) m.nota = r.note;
    if (!r.enabled) m.enabled = false;
    if (r.effort) m.effort = r.effort;
    modelos[r.name.trim()] = m;
  }
  const enabled = new Set(rows.filter((r) => r.enabled).map((r) => r.name.trim()));
  return {
    ...cfg,
    modelos,
    consejo_por_defecto: (cfg.consejo_por_defecto || []).filter((n) => n in modelos),
    ask_default: cfg.ask_default && enabled.has(cfg.ask_default) ? cfg.ask_default : [...enabled][0],
  };
}

/** Problema de validación: clave de i18n + variables. */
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
    if (!cfg.proveedores[r.provider]) out.push({ key: 'addons.so.errProvider', vars: { name: n } });
    // Codex sin id = el modelo de la config de Codex de esa cuenta.
    if (!r.id.trim() && k !== 'codex') out.push({ key: 'addons.so.errId', vars: { name: n } });
    if (r.enabled && k === 'openrouter' && !hasKey) out.push({ key: 'addons.so.errNoKey', vars: { name: n } });
    if (r.enabled && k === 'local' && !String(cfg.proveedores[r.provider]?.base || '').trim()) out.push({ key: 'addons.so.errNoBase', vars: { name: n } });
  }
  const enabled = rows.filter((r) => r.enabled).map((r) => r.name.trim());
  if (!enabled.length) out.push({ key: 'addons.so.errNoneEnabled' });
  const panel = (cfg.consejo_por_defecto || []).filter((n) => enabled.includes(n));
  if (enabled.length && !panel.length) out.push({ key: 'addons.so.errPanel' });
  const num = (v: unknown, lo: number, hi: number) => typeof v === 'number' && Number.isFinite(v) && v >= lo && v <= hi;
  if (!num(cfg.max_kchars ?? 320, 10, 2000)) out.push({ key: 'addons.so.errRange', vars: { what: 'max_kchars', lo: 10, hi: 2000 } });
  if (!num(cfg.max_tokens_salida ?? 32000, 256, 200000)) out.push({ key: 'addons.so.errRange', vars: { what: 'max_tokens', lo: 256, hi: 200000 } });
  if (!num(cfg.timeout_s ?? 600, 30, 3600)) out.push({ key: 'addons.so.errRange', vars: { what: 'timeout_s', lo: 30, hi: 3600 } });
  for (const tipo of ['agy', 'codex'] as const) {
    const uses = rows.some((r) => r.enabled && providerKind(cfg, r.provider) === tipo);
    const accs = (cfg.accounts || []).filter((a) => a.tipo === tipo);
    if (uses && accs.length && !accs.some((a) => a.enabled)) out.push({ key: tipo === 'agy' ? 'addons.so.errNoGoogle' : 'addons.so.errNoCodexAcc' });
  }
  return out;
}

/**
 * Cuentas que puede usar el servidor (Google por agy o Codex), en orden, con su casilla. Las detectadas + las de la
 * config; una cuenta sin entrada en la config sale apagada salvo la Default (por defecto, solo la Default).
 */
export interface AccountRow extends LlmAccount { enabled: boolean }
export function accountRows(detected: LlmAccount[], cfg: SoConfig, tipo: 'agy' | 'codex'): AccountRow[] {
  const saved = (cfg.accounts || []).filter((a) => a.tipo === tipo);
  const key = (a: { id: string; dir: string | null }) => (a.dir ? a.dir.toLowerCase() : 'default');
  const byKey = new Map(saved.map((a) => [key(a), a]));
  const rows: AccountRow[] = [];
  // Orden: el guardado (es el de la rotación); luego las detectadas nuevas.
  for (const s of saved) {
    const d = detected.find((x) => key(x) === key(s));
    rows.push({ id: s.id, label: s.label || d?.label || s.id, dir: s.dir, detected: !!d?.detected, enabled: s.enabled });
  }
  for (const d of detected) if (!byKey.has(key(d))) rows.push({ ...d, enabled: !d.dir && !saved.length });
  return rows;
}

export function withAccounts(cfg: SoConfig, tipo: 'agy' | 'codex', rows: AccountRow[]): SoConfig {
  const others = (cfg.accounts || []).filter((a) => a.tipo !== tipo);
  return { ...cfg, accounts: [...others, ...rows.map((r) => ({ id: r.id, label: r.label, dir: r.dir, enabled: r.enabled, tipo }))] };
}

/** % restante de las 5 h y semanal del grupo de cuota del modelo (Gemini o «Claude and GPT»). */
export interface Buckets { [id: string]: { f: number | null; reset?: string | null } }
export function quotaOf(buckets: Buckets | undefined, group: 'gemini' | '3p' = 'gemini'): { five: number | null; week: number | null } {
  const pct = (b?: { f: number | null }) => (b && typeof b.f === 'number' ? Math.round(b.f * 100) : null);
  return { five: pct(buckets?.[`${group}-5h`]), week: pct(buckets?.[`${group}-weekly`]) };
}

/** Qué cuentas de agente cambian al pulsar «Aplicar»: las marcadas que no están, y las nuestras desmarcadas. */
export function registerPlan(agents: AgentTarget[], wanted: Set<string>): { on: string[]; off: string[] } {
  const on = agents.filter((a) => wanted.has(a.id) && a.state === 'off').map((a) => a.id);
  const off = agents.filter((a) => !wanted.has(a.id) && a.state === 'ours').map((a) => a.id);
  return { on, off };
}
