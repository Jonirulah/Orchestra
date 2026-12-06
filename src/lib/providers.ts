// Estado de sesión de las cuentas de Codex, opencode y Antigravity. Módulo puro (sin Svelte ni Tauri): se prueba con node --test.
//
// Solo se guarda un veredicto (con sesión / sin sesión / desconocido) y, como mucho, el método o un recuento; de Antigravity,
// además, sus barras de cuota (grupo, ventana, fracción restante, reinicio).
// El backend ya descarta la salida de `codex login status` / `opencode auth list` / `agy usage --json`; aquí se vuelve a filtrar
// lo que llegue (lista blanca) para que nada con pinta de secreto pueda quedarse en memoria ni en el estado.
import { t } from './i18n.ts';
import type { Account, Provider } from './model.ts';
import { providerOf } from './model.ts';
import { fmtWhen, usageLevel, windowView } from './policy.ts';
import type { WindowView } from './policy.ts';

export type LoginStatus = 'signedIn' | 'notSignedIn' | 'unknown';
const STATUSES: readonly LoginStatus[] = ['signedIn', 'notSignedIn', 'unknown'];
const METHODS = ['chatgpt', 'apikey', 'other'] as const;

/** Una barra de cuota de Antigravity (`agy usage --json`, ya filtrada por el backend). */
export interface AgyBucket {
  /** «Gemini Models», «Claude and GPT models»… */
  group: string;
  window: '5h' | 'weekly';
  /** 0..1 */
  remaining: number;
  /** Segundos epoch; 0 = sin ventana abierta (agy da 1970 si no hay uso). */
  resetsAt: number;
}

export interface ProviderEntry {
  status: LoginStatus;
  method?: (typeof METHODS)[number];
  count?: number;
  /** Solo Antigravity con sesión. */
  buckets?: AgyBucket[];
  /** Cuándo se comprobó (ms). */
  at: number;
}

/** Mínimo entre dos comprobaciones de la misma cuenta si no se piden a mano. */
export const STATUS_MIN_GAP_MS = 30_000;
/** Antigravity: `agy usage` va a la red; nunca más de una consulta automática por minuto y cuenta. */
export const AGY_MIN_GAP_MS = 60_000;
export const MAX_AGY_BUCKETS = 8;

/** Lo que llegue como barras -> barras válidas (campos conocidos, valores en rango, con tope). */
export function cleanBuckets(raw: unknown): AgyBucket[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const out: AgyBucket[] = [];
  for (const b of raw) {
    if (out.length >= MAX_AGY_BUCKETS) break;
    if (!b || typeof b !== 'object') continue;
    const o = b as Record<string, unknown>;
    if (typeof o.group !== 'string' || (o.window !== '5h' && o.window !== 'weekly')) continue;
    if (typeof o.remaining !== 'number' || !Number.isFinite(o.remaining)) continue;
    const group = o.group.replace(/[^A-Za-z0-9 ._+/&-]/g, '').trim().slice(0, 40);
    if (!group) continue;
    const resetsAt = typeof o.resetsAt === 'number' && Number.isFinite(o.resetsAt) && o.resetsAt > 0 ? Math.floor(o.resetsAt) : 0;
    out.push({ group, window: o.window, remaining: Math.min(1, Math.max(0, o.remaining)), resetsAt });
  }
  return out;
}

/** «Gemini Models» -> «Gemini»; «Claude and GPT models» -> «Claude/GPT». */
export function shortGroup(name: string): string {
  return name.replace(/\s+models?$/i, '').replace(/\s+and\s+/gi, '/').trim() || name;
}

export interface AgyBarRow { key: string; label: string; v: WindowView }

/**
 * Filas de las barras de una cuenta de Antigravity: por grupo, 5 h y luego semanal. Se pinta lo USADO (1 − restante), como
 * las de Claude. Sin hora de reinicio (agy da 1970 cuando no hay ventana abierta) la barra sale sin cuenta atrás; con el
 * reinicio ya pasado, a 0 % (ventana renovada), igual que `windowView`.
 */
export function agyBarRows(e: ProviderEntry | undefined, now: number): AgyBarRow[] {
  if (!e || e.status !== 'signedIn' || !e.buckets?.length) return [];
  const order = (w: AgyBucket['window']) => (w === '5h' ? 0 : 1);
  const groups = [...new Set(e.buckets.map((b) => b.group))];
  const rows: AgyBarRow[] = [];
  for (const g of groups) {
    for (const b of e.buckets.filter((x) => x.group === g).sort((x, y) => order(x.window) - order(y.window))) {
      const used = Math.round((1 - b.remaining) * 1000) / 10;
      const label = `${shortGroup(g)} ${b.window === '5h' ? '5h' : '7d'}`;
      const v: WindowView | null = b.resetsAt > 0
        ? windowView({ used, resetsAt: b.resetsAt }, now)
        : { pct: used, level: usageLevel(used), left: '', expired: false, tip: t('providers.agy.tipNoWindow', { pct: Math.round(used) }) };
      if (v) rows.push({ key: `${g}:${b.window}`, label, v: { ...v, tip: `${g} · ${v.tip}` } });
    }
  }
  return rows;
}

/** Hora del próximo reinicio entre las barras (para el título de la fila); null si no hay ninguna. */
export function agyNextReset(e: ProviderEntry | undefined, now: number): string | null {
  const next = Math.min(...(e?.buckets ?? []).map((b) => b.resetsAt).filter((r) => r > now));
  return Number.isFinite(next) ? fmtWhen(next) : null;
}

/** Lo que devuelve el backend -> entrada segura. Campos y valores desconocidos se descartan. */
export function toProviderEntry(raw: unknown, now: number): ProviderEntry {
  const r = (raw && typeof raw === 'object' ? raw : {}) as Record<string, unknown>;
  const status = STATUSES.includes(r.status as LoginStatus) ? (r.status as LoginStatus) : 'unknown';
  const e: ProviderEntry = { status, at: now };
  if (METHODS.includes(r.method as never)) e.method = r.method as ProviderEntry['method'];
  if (typeof r.count === 'number' && Number.isInteger(r.count) && r.count >= 0 && r.count < 1000) e.count = r.count;
  if (status === 'signedIn') { const b = cleanBuckets(r.buckets); if (b) e.buckets = b; }
  return e;
}

/** ¿Toca volver a preguntar? Sin entrada previa o pasado el mínimo; `force` = a mano. */
export function shouldRefresh(e: ProviderEntry | undefined, now: number, force = false, gapMs = STATUS_MIN_GAP_MS): boolean {
  return force || !e || now - e.at >= gapMs;
}

/** Cuentas cuya sesión se puede comprobar con el comando del proveedor (todas las que no son de Claude). */
export function checkable(accounts: readonly Account[]): Account[] {
  return accounts.filter((a) => providerOf(a) !== 'claude');
}

/** Texto del estado (`checking` = hay una consulta en curso). */
export function statusLabel(e: ProviderEntry | undefined, checking = false): string {
  if (checking) return t('providers.status.checking');
  if (!e) return t('providers.status.unknown');
  if (e.status === 'notSignedIn') return t('providers.status.notSignedIn');
  if (e.status === 'unknown') return t('providers.status.unknown');
  if (e.method === 'chatgpt') return t('providers.status.signedInChatgpt');
  if (e.method === 'apikey') return t('providers.status.signedInApikey');
  if (e.count !== undefined) return t('providers.status.signedInN', { n: e.count });
  return t('providers.status.signedIn');
}

export function statusTone(e: ProviderEntry | undefined): 'ok' | 'warn' | 'muted' {
  return e?.status === 'signedIn' ? 'ok' : e?.status === 'notSignedIn' ? 'warn' : 'muted';
}

/** Proveedores que se pueden añadir como cuenta nueva, en el orden del selector. */
export const ADDABLE: readonly Provider[] = ['claude', 'codex', 'opencode', 'antigravity'];
