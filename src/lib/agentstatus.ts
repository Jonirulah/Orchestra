import { tk } from './i18n.ts';
import type { AgentInfo } from './backend.ts';

/** Plain status text of an agent ("working", "needs permission"…). */
export function agentStatusText(ag: Pick<AgentInfo, 'status'>): string {
  const r = tk(`agents.status.${ag.status}`);
  return r.startsWith('agents.status.') ? ag.status : r;
}

/** Line shown UNDER the status while a Second Opinion call is pending: "consulting Gemini 4 Neon",
 *  "consulting several: Gemini 4 Neon, Claude Opus". `null` when the agent is not consulting anyone. */
export function consultText(ag: Pick<AgentInfo, 'status'> & { consulting?: string[] }): string | null {
  const list = ag.status === 'busy' ? (ag.consulting ?? []).filter((m) => m.trim() !== '') : [];
  if (list.length === 1) return tk('agents.status.consulting', { model: list[0] });
  if (list.length > 1) return tk('agents.status.consultingMany', { models: list.join(', ') });
  return null;
}
