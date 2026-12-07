import { tk } from './i18n.ts';
import type { AgentInfo } from './backend.ts';

/** Status text of an agent. While a Second Opinion call is pending it names the models being asked
 *  ("consulting Gemini 4 Neon", "consulting several: Gemini 4 Neon, Claude Opus"); otherwise the plain status. */
export function agentStatusText(ag: Pick<AgentInfo, 'status'> & { consulting?: string[] }): string {
  const list = ag.status === 'busy' ? (ag.consulting ?? []).filter((m) => m.trim() !== '') : [];
  if (list.length === 1) return tk('agents.status.consulting', { model: list[0] });
  if (list.length > 1) return tk('agents.status.consultingMany', { models: list.join(', ') });
  const r = tk(`agents.status.${ag.status}`);
  return r.startsWith('agents.status.') ? ag.status : r;
}
