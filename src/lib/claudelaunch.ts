// Opciones de arranque de Claude Code (Ajustes → Agentes): confianza de carpeta, bypass de permisos y topes de subagentes.
// Módulo puro: se prueba con `node --test`.
//
// Todo se aplica AL LANZAR (terminals.ts → hooks `beforeSpawn` y `launchArgs`), nunca se hornea en `pane.spec`: un panel restaurado o
// reiniciado toma los ajustes de ese momento (apagar el bypass lo quita también de los paneles guardados), y `withResume`,
// `stripResume` y `freshAgentSpec` siguen viendo la orden de siempre.

import { type EnvRow, envMap } from './agentenv.ts';

/** Flag de Claude Code para arrancar en «bypass permissions». */
export const BYPASS_FLAG = '--dangerously-skip-permissions';
/** Tope de subagentes a la vez (Claude: entero ≥ 1; por defecto 20 en 2.1.331). */
export const SUBAGENTS_CONCURRENT_ENV = 'CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS';
/** Tope de subagentes por sesión. */
export const SUBAGENTS_SESSION_ENV = 'CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION';
export const SUBAGENT_ENVS = [SUBAGENTS_CONCURRENT_ENV, SUBAGENTS_SESSION_ENV] as const;
export type SubagentEnv = (typeof SUBAGENT_ENVS)[number];
/** Tope de lo que se deja escribir (Claude no pone techo; esto solo evita números absurdos). */
export const SUBAGENTS_MAX = 9999;

/** La orden de un panel de Claude normal (claudeSpec): `& claude …` como último argumento de PowerShell. */
const CLAUDE_CMD = /^&\s*claude(?= |$)/;

interface LaunchPane { kind: string; spec: { args?: string[] } }

/** ¿Es un panel de Claude Code lanzado con claudeSpec? (no Codex, opencode, shells ni el panel de inicio de sesión MCP). */
export function isClaudeLaunch(p: LaunchPane): boolean {
  if (p.kind !== 'agent') return false;
  const args = p.spec.args ?? [];
  return CLAUDE_CMD.test(args[args.length - 1] ?? '');
}

/**
 * Añade `--dangerously-skip-permissions` a la orden de un panel de Claude: tras `& claude` y su `--resume <id>`/`--continue`, antes
 * de `--settings` y de `--mcp-config` (variádico: tiene que ir el último). Devuelve una lista nueva; si no es Claude o ya
 * lo lleva, la misma orden.
 */
export function withBypass(args: readonly string[]): string[] {
  const last = args[args.length - 1] ?? '';
  if (!CLAUDE_CMD.test(last) || last.split(' ').includes(BYPASS_FLAG)) return [...args];
  const next = last.replace(/^(&\s*claude(?: --resume [0-9a-f-]{36}| --continue)?)(?= |$)/, `$1 ${BYPASS_FLAG}`);
  return [...args.slice(0, -1), next];
}

/** Argumentos con los que se lanza de verdad un panel (los de siempre, más el bypass si está encendido y es Claude). */
export function launchArgs(p: LaunchPane, args: readonly string[], opts: { bypass: boolean }): string[] {
  return opts.bypass && isClaudeLaunch(p) ? withBypass(args) : [...args];
}

// ---------- subagentes: atajo sobre la lista global de variables ----------

const norm = (k: string) => k.trim().toUpperCase();

/** Texto válido para un tope: entero ≥ 1 (solo cifras, como lo lee Claude). null = no válido. '' = sin tope propio. */
export function cleanSubagents(v: string): string | null {
  const s = v.trim();
  if (s === '') return '';
  if (!/^\d+$/.test(s)) return null;
  const n = Number(s);
  return n >= 1 && n <= SUBAGENTS_MAX ? String(n) : null;
}

/** Valor que se aplica ahora (el de la lista global) o '' si no hay. */
export function subagentsValue(rows: readonly EnvRow[], key: SubagentEnv): string {
  return envMap(rows)[key] ?? '';
}

/**
 * Pone (reutilizando la fila que haya) o quita (valor vacío: fuera todas las filas con ese nombre) el tope. Un valor no válido
 * no cambia nada. Devuelve una lista nueva.
 */
export function setSubagents(rows: readonly EnvRow[], key: SubagentEnv, value: string): EnvRow[] {
  const v = cleanSubagents(value);
  if (v === null) return rows.map((r) => ({ ...r }));
  const is = (r: EnvRow) => norm(r.key) === key;
  if (v === '') return rows.filter((r) => !is(r)).map((r) => ({ ...r }));
  let done = false;
  const out: EnvRow[] = [];
  for (const r of rows) {
    if (!is(r)) { out.push({ ...r }); continue; }
    if (!done) { out.push({ key, value: v }); done = true; }
  }
  if (!done) out.push({ key, value: v });
  return out;
}
