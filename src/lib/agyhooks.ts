// Orchestra's hooks in Antigravity (`agy`) terminals: Super Intelligence mode and guard rules through an opt-in plugin
// per account (backend: src-tauri/src/hooks_agy.rs; what agy runs: src-tauri/agy-plugin/). Pure module: tested with
// `node --test`.
//
// The plugin is a handful of static files in the account's config home, written only when the user presses "Install" in
// Settings → Add-ons. It answers only inside a terminal Orchestra opened for an account that has it: those panes get
// three variables WHEN LAUNCHING (never saved in the spec); anywhere else the plugin does nothing.

import type { MenuItem } from './ctxmenu.ts';
import { tk } from './i18n.ts';

/** Marker, this Orchestra's exe and its data folder: what `hook.cmd` reads (hooks_agy.rs `pane_env`). */
export const AGY_HOOK_VARS = ['ORCHESTRA_AGENT_HOOKS', 'ORCHESTRA_AGENT_HOOK_EXE', 'ORCHESTRA_AGENT_HOOK_DIR'] as const;

/** absent | current | outdated (an older copy of ours, untouched) | modified (ours, with files the user edited) |
 *  incomplete (an install that was interrupted) | foreign (a folder Orchestra did not write: never touched) |
 *  unavailable (agy has not used that config home yet). */
export type AgyHooksState = 'absent' | 'current' | 'outdated' | 'modified' | 'incomplete' | 'foreign' | 'unavailable';
/** `dir` = the plugin folder, `files` = what is written in it (shown before installing), `modified` = plugin files the
 *  user edited after Orchestra wrote them, `backup` = where an update or removal copied them first. */
export interface AgyHooksStatus { state: AgyHooksState; dir: string; files: string[]; modified?: string[]; backup?: string | null }

/** What Orchestra can do with an agent; same names as the agent descriptors. */
export interface AgentCaps {
  hooks: string; siMode: boolean; guardRules: boolean; receipts: boolean;
  /** "live" = proven with the installed CLI; "docs-only" = rests on the CLI's documentation. */
  verified: 'live' | 'docs-only';
  /** Parts that were NOT proven live even when `verified` is "live". */
  experimental: string[];
}
export interface AgyHooksInfo { env: Record<string, string>; caps: AgentCaps }

interface HookPane { kind: string; ref?: string; spec: { env?: Record<string, string> } }
interface HookAccount { id: string; provider?: unknown }

export const agyInstalled = (s: Pick<AgyHooksStatus, 'state'> | undefined | null): boolean => s?.state === 'current' || s?.state === 'outdated' || s?.state === 'modified';

/** Where the statuses per account live (the store's reactive map). Read on every call, so a view follows an install at once. */
let source: () => Readonly<Record<string, AgyHooksStatus | undefined>> = () => ({});
export function agyHooksSource(get: () => Readonly<Record<string, AgyHooksStatus | undefined>>): void {
  source = get;
}

const accountIdOf = (p: HookPane): string | undefined => p.spec.env?.ORCHESTRA_ACCOUNT ?? p.ref;

/** The Antigravity account of an agent pane (undefined: another agent, a plain terminal, an account that is gone). */
export function agyAccountOf<A extends HookAccount>(p: HookPane, accounts: readonly A[]): A | undefined {
  if (p.kind !== 'agent') return undefined;
  const id = accountIdOf(p);
  const a = id ? accounts.find((x) => x.id === id) : undefined;
  return a && a.provider === 'antigravity' ? a : undefined;
}

/** An agent pane of an account whose config home has Orchestra's plugin: the mode and the rules can work there. */
export function agyHookedPane(p: HookPane): boolean {
  if (p.kind !== 'agent') return false;
  const id = accountIdOf(p);
  return !!id && agyInstalled(source()[id]);
}

const isHookVar = (k: string) => (AGY_HOOK_VARS as readonly string[]).includes(k.toUpperCase());

/**
 * Launch environment of a pane: the three hook variables for a hooked pane and for no other (a value that got in some
 * other way must not arm the plugin where Orchestra did not mean it). `info` null = the backend has not said what to
 * set yet: nothing is set, rather than half a marker.
 */
export function agyPaneEnv(p: HookPane, env: Record<string, string> | undefined, info: AgyHooksInfo | null | undefined): Record<string, string> | undefined {
  if (info && agyHookedPane(p)) {
    const out: Record<string, string> = { ...env };
    for (const k of AGY_HOOK_VARS) if (typeof info.env[k] === 'string') out[k] = info.env[k];
    return out;
  }
  if (!env || !Object.keys(env).some(isHookVar)) return env;
  return Object.fromEntries(Object.entries(env).filter(([k]) => !isHookVar(k)));
}

// ---------- Settings ----------

export type AgyAction = 'install' | 'update' | 'remove';
/** `edited`: the plugin files the user changed; Update and Remove ask before touching them (a copy is kept first). */
export interface AgyRowView { tone: 'ok' | 'warn' | 'muted'; label: string; actions: AgyAction[]; edited?: string[] }

/** One account's line in Settings: its state and what can be pressed. */
export function agyRow(s: AgyHooksStatus | undefined | null): AgyRowView {
  switch (s?.state) {
    case undefined: return { tone: 'muted', label: 'agyhooks.state.checking', actions: [] };
    case 'absent': return { tone: 'muted', label: 'agyhooks.state.absent', actions: ['install'] };
    case 'current': return { tone: 'ok', label: 'agyhooks.state.current', actions: ['remove'] };
    case 'outdated': return { tone: 'warn', label: 'agyhooks.state.outdated', actions: ['update', 'remove'] };
    case 'modified': return { tone: 'warn', label: 'agyhooks.state.modified', actions: ['update', 'remove'], edited: s.modified?.length ? s.modified : ['?'] };
    case 'incomplete': return { tone: 'warn', label: 'agyhooks.state.incomplete', actions: ['install', 'remove'] };
    case 'foreign': return { tone: 'warn', label: 'agyhooks.state.foreign', actions: [] };
    default: return { tone: 'muted', label: 'agyhooks.state.unavailable', actions: [] };
  }
}

/** What the hooks do in an Antigravity terminal, one line each (ids as in hooks_agy.rs `CAPS.experimental`). */
const FEATURES = ['hold', 'consult', 'deny', 'context', 'failures', 'launch', 'subagent'] as const;

/** The list for Settings. A line is "experimental (not verified live)" unless the live run proved it. */
export function agyFeatures(caps: AgentCaps | null | undefined): { id: string; label: string; experimental: boolean }[] {
  const live = caps?.verified === 'live';
  return FEATURES.map((id) => ({ id, label: `agyhooks.caps.${id}`, experimental: !live || caps.experimental.includes(id) }));
}

/** The mode button's menu in an Antigravity pane whose account has no plugin: where to get it. */
export function agyMenu(c: { openSettings(): void }): MenuItem[] {
  return [
    { id: 'na', label: tk('agyhooks.menu.install'), disabled: true },
    { id: 'settings', label: tk('agyhooks.menu.settings'), run: c.openSettings },
  ];
}
