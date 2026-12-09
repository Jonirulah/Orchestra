// Claude on SSH hosts: the per-pane state behind the agent rows (plain TS, the backend is injected; tested with node --test).
//
// Only SSH panes of a SAVED host with `claudeStatus` on take part: there Orchestra answers Claude Code's status probe and
// reads OSC 7501 / 7502 (remoteclaude.ts). Each sequence only ever updates the pane it arrived on. The rows are built on
// the agent scan (every ~2 s), like the local ones, so a program flooding the pane with states changes the sidebar (and
// its notifications) at most once per scan.

import type { AgentInfo } from './backend.ts';
import type { Host, Pane } from './model.ts';
import type { Quota } from './policy.ts';
import {
  PROBE_REPLY, PROBE_REPLY_KEYS, agentStatusOf, isStatusProbe, parseClaudeBar, parseProgramStatus, remoteAgentInfo, shouldAnswerProbe, withBar, withStatus,
} from './remoteclaude.ts';
import type { ClaudeBar, QuotaWindow, RemoteAgent, RemoteCard } from './remoteclaude.ts';

/** A row known only from the status line (no OSC 7501, e.g. inside tmux) disappears after this long without news:
 *  without 7501 there is no `clear` to say Claude exited. */
export const BAR_ONLY_TTL_SEC = 30 * 60;
/** Minimum time between two transcript reads of one pane (each is a new SSH login). */
export const CARD_MIN_GAP_MS = 15_000;
/** After Claude leaves a pane, status lines that arrive within this time are its last words, not a new session. */
export const CLEAR_QUIET_MS = 5_000;

/** The saved host of an SSH pane, if it has Claude status on (~/.ssh/config aliases and quick connects have no setting). */
export function claudeStatusHost(p: Pick<Pane, 'kind' | 'ref'> | undefined, hosts: readonly Host[]): Host | undefined {
  if (!p || p.kind !== 'ssh' || !p.ref || p.ref.startsWith('cfg:')) return undefined;
  const h = hosts.find((x) => x.id === p.ref);
  return h?.claudeStatus === true ? h : undefined;
}

/** The Orchestra Claude account a remote pane runs with: the account of a remote Claude pane (`pane.remote`, opened with
 *  that account's token; see remotelaunch.ts; for a kept-alive one, the account its tmux session was born with when the
 *  server reported it, `liveAccountId`, which the store only accepts among accounts with a token), otherwise ONLY an explicit `ORCHESTRA_ACCOUNT` in its spec, and always one
 *  that names a known Claude account (never `pane.ref`, which is the host id on SSH panes). `null` = nobody's quota. */
export function remotePaneAccount(p: Pick<Pane, 'spec' | 'remote'> | undefined, claudeAccountIds: readonly string[]): string | null {
  const id = p?.remote ? (p.remote.liveAccountId ?? p.remote.accountId) : p?.spec.env?.ORCHESTRA_ACCOUNT;
  return id && claudeAccountIds.includes(id) ? id : null;
}

/** Remote quota of one account (never written to the quota files; saved in `state.json` `accountLimits`, acclimits.ts). `at` in epoch s. */
export interface RemoteQuota { fiveHour?: QuotaWindow; sevenDay?: QuotaWindow; at: number }

/** The file quota (status line wrapper / usage query) with the remote one on top when the remote one is newer. */
export function mergeQuota(file: Quota | undefined, remote: RemoteQuota | undefined): Quota | undefined {
  if (!remote) return file;
  if (file && (file.at ?? 0) >= remote.at) return file;
  return {
    ...(file ?? {}),
    ...(remote.fiveHour ? { fiveHour: remote.fiveHour } : {}),
    ...(remote.sevenDay ? { sevenDay: remote.sevenDay } : {}),
    at: remote.at,
  };
}

export interface HubDeps {
  /** The pane and its opted-in host, or undefined (not an SSH pane of a host with Claude status on). */
  target(paneId: string): { pane: Pane; host: Host } | undefined;
  /** Claude account ids Orchestra knows (for `remotePaneAccount`). */
  claudeAccountIds(): string[];
  /** Writes to the pane's PTY (the probe answer only). */
  write(paneId: string, data: string): void;
  /** Reads the card of a session on a host (backend `remote_agent_card`). */
  fetchCard(host: Host, sessionId: string): Promise<RemoteCard | null>;
  nowMs(): number;
}

interface CardEntry { sessionId: string; card: RemoteCard | null; at: number; busy: boolean }

export class RemoteClaudeHub {
  private agents = new Map<string, RemoteAgent>();
  private probes = new Map<string, number>();
  private cards = new Map<string, CardEntry>();
  /** Hosts whose transcript read failed for a reason a retry won't fix (host key, login). */
  private blocked = new Set<string>();
  private quota = new Map<string, RemoteQuota>();
  /** When Claude last left each pane (ms): a status line printed while exiting must not bring the row back. */
  private cleared = new Map<string, number>();
  private deps: HubDeps;
  constructor(deps: HubDeps) { this.deps = deps; }

  /** An OSC 7501 from a pane. `win32Input`: ConPTY's input is in win32-input-mode (it is, unless it said otherwise). */
  status(paneId: string, data: string, win32Input: boolean): void {
    if (!this.deps.target(paneId)) return;
    const now = this.deps.nowMs();
    if (isStatusProbe(data)) {
      if (!shouldAnswerProbe(this.probes.get(paneId), now)) return;
      this.probes.set(paneId, now);
      this.deps.write(paneId, win32Input ? PROBE_REPLY_KEYS : PROBE_REPLY);
      return;
    }
    const s = parseProgramStatus(data);
    if (!s) return;
    const next = withStatus(this.agents.get(paneId) ?? null, s, Math.floor(now / 1000));
    if (next) { this.agents.set(paneId, next); return; }
    // Claude left: its row and card go, but NOT the probe limit (a file of `clear` + probe pairs must not get an
    // answer per pair); that only resets when the pane's process ends or is relaunched (`forget`).
    this.agents.delete(paneId);
    this.cards.delete(paneId);
    this.cleared.set(paneId, now);
  }

  /** The status line a pane reported last, while it is still unread by `takeBar` (the store follows its conversation id and
   *  name: remotefollow.ts). */
  private fresh = new Map<string, ClaudeBar>();
  takeBar(paneId: string): ClaudeBar | undefined {
    const b = this.fresh.get(paneId);
    this.fresh.delete(paneId);
    return b;
  }

  /** An OSC 7502 from a pane. Returns the account whose remote quota changed, if any. */
  bar(paneId: string, data: string): string | null {
    const tg = this.deps.target(paneId);
    if (!tg) return null;
    const bar = parseClaudeBar(data);
    if (!bar) return null;
    const nowMs = this.deps.nowMs();
    const left = this.cleared.get(paneId);
    if (!this.agents.has(paneId) && left !== undefined && nowMs - left >= 0 && nowMs - left < CLEAR_QUIET_MS) return null;
    const nowSec = Math.floor(nowMs / 1000);
    this.agents.set(paneId, withBar(this.agents.get(paneId) ?? null, bar, nowSec));
    this.fresh.set(paneId, bar);
    const acc = remotePaneAccount(tg.pane, this.deps.claudeAccountIds());
    if (!acc || (!bar.fiveHour && !bar.sevenDay)) return null;
    this.quota.set(acc, { ...(bar.fiveHour ? { fiveHour: bar.fiveHour } : {}), ...(bar.sevenDay ? { sevenDay: bar.sevenDay } : {}), at: nowSec });
    return acc;
  }

  remoteQuota(accountId: string): RemoteQuota | undefined { return this.quota.get(accountId); }

  /** What Claude last said about itself in this pane (OSC 7501), for the limit trigger and the busy check of an account switch.
   *  undefined = it has said nothing since the pane's process started (the host has no *Claude status*, or Claude isn't up). */
  program(paneId: string): { status: ReturnType<typeof agentStatusOf>; sessionId: string | null } | undefined {
    const r = this.agents.get(paneId);
    return r && r.state !== null ? { status: agentStatusOf(r.state), sessionId: r.sessionId } : undefined;
  }

  /** What was saved from a previous run (already validated, acclimits.ts). A report that arrived meanwhile is newer: kept. */
  seedQuota(saved: Readonly<Record<string, RemoteQuota>>): void {
    for (const [id, q] of Object.entries(saved)) {
      const cur = this.quota.get(id);
      if (!cur || cur.at < q.at) this.quota.set(id, q);
    }
  }

  /** Keeps only these reports (validated): accounts missing from `kept` lose theirs (startup, after a backup restore). */
  replaceQuota(kept: Readonly<Record<string, RemoteQuota>>): void {
    for (const id of [...this.quota.keys()]) if (!(id in kept)) this.quota.delete(id);
    this.seedQuota(kept);
  }

  /** Every account's last remote report, to save (no secret: percentages and times). */
  quotaSnapshot(): Record<string, RemoteQuota> { return Object.fromEntries(this.quota); }

  /** The account was removed: its remote usage goes too. */
  dropQuota(accountId: string): void { this.quota.delete(accountId); }

  /** The pane exited, restarted or closed: everything it said is forgotten (its probe limit too). */
  forget(paneId: string): void {
    this.agents.delete(paneId);
    this.cards.delete(paneId);
    this.probes.delete(paneId);
    this.cleared.delete(paneId);
    this.fresh.delete(paneId);
  }

  /** Agent rows for the running panes (others are forgotten). */
  rows(runningPaneIds: readonly string[]): AgentInfo[] {
    const nowSec = Math.floor(this.deps.nowMs() / 1000);
    const running = new Set(runningPaneIds);
    const out: AgentInfo[] = [];
    for (const [id, r] of [...this.agents]) {
      const tg = this.deps.target(id);
      if (!running.has(id) || !tg || (r.state === null && nowSec - r.at > BAR_ONLY_TTL_SEC)) { this.forget(id); continue; }
      const c = this.cards.get(id);
      const card = c && c.sessionId === r.sessionId ? c.card : null;
      out.push(remoteAgentInfo(id, tg.host.name || tg.host.host, r, card));
    }
    return out;
  }

  /** The card of a pane is wanted (its card is open): reads the transcript tail if allowed now. Resolves to whether it
   *  read (so the caller only rescans then). */
  async wantCard(paneId: string): Promise<boolean> {
    const tg = this.deps.target(paneId);
    const r = this.agents.get(paneId);
    if (!tg || !r?.sessionId || this.blocked.has(tg.host.id)) return false;
    const prev = this.cards.get(paneId);
    const now = this.deps.nowMs();
    if (prev?.busy || (prev && prev.sessionId === r.sessionId && now - prev.at < CARD_MIN_GAP_MS)) return false;
    const sid = r.sessionId;
    const entry: CardEntry = { sessionId: sid, card: prev?.sessionId === sid ? prev.card : null, at: now, busy: true };
    this.cards.set(paneId, entry);
    try {
      entry.card = await this.deps.fetchCard(tg.host, sid);
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      if (msg === 'hostkey' || msg === 'auth') this.blocked.add(tg.host.id);
    } finally {
      entry.busy = false;
      entry.at = this.deps.nowMs();
    }
    return true;
  }

  /** The host's settings changed (e.g. its login): its transcript reads may be tried again. */
  unblock(hostId: string): void { this.blocked.delete(hostId); }
}
