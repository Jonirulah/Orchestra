// Safety copy of the state before a backup import changes it (Rust `state_safety_copy` writes it to
// `<data dir>\backups\state-….json` and keeps the newest 5). Pure module: tested with `node --test`.
//
// `state.json` holds no vault secrets (passwords, passphrases and tokens live in Windows Credential Manager; hosts and accounts
// keep only flags), but the custom environment rows of agents (Settings → Agents and each account) are stored as typed, and
// one named like `ANTHROPIC_API_KEY` can hold a secret. The copy leaves those rows out (same rule as the backup file:
// `isSecretEnv`), so it never keeps an old secret around after you delete it from the settings.

import { isSecretEnv } from './agentenv.ts';
import type { EnvRow } from './agentenv.ts';

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => !!v && typeof v === 'object' && !Array.isArray(v);

function scrubRows(rows: unknown): unknown {
  return Array.isArray(rows) ? rows.filter((r) => !(isObj(r) && typeof r.key === 'string' && isSecretEnv(r.key))) as EnvRow[] : rows;
}

function scrubEnvMap(env: unknown): unknown {
  if (!isObj(env)) return env;
  return Object.fromEntries(Object.entries(env).filter(([k]) => !isSecretEnv(k)));
}

function scrubPanes(list: unknown): void {
  if (!Array.isArray(list)) return;
  for (const w of list) {
    if (!isObj(w) || !Array.isArray(w.panes)) continue;
    for (const p of w.panes) if (isObj(p) && isObj(p.spec) && p.spec.env !== undefined) p.spec.env = scrubEnvMap(p.spec.env);
  }
}

/** The state as written to the safety copy: the same JSON as `state.json`, without secret-named environment rows (agent
 *  settings, accounts, pane specs, saved workspaces). `dropped`: host vault entries (`host:<id>:password|passphrase`) the
 *  import is about to delete or overwrite for another destination; their "has a saved secret" flag is cleared in the copy, so
 *  going back to it never pairs a host's old address with the secret written for its new one. Doesn't mutate `state`. */
export function safetyCopyJson(state: object, dropped: readonly string[] = []): string {
  const s = JSON.parse(JSON.stringify(state)) as Obj;
  if (Array.isArray(s.hosts)) {
    for (const h of s.hosts) {
      if (!isObj(h) || typeof h.id !== 'string') continue;
      if (dropped.includes(`host:${h.id}:password`)) delete h.hasPassword;
      if (dropped.includes(`host:${h.id}:passphrase`)) delete h.hasPassphrase;
    }
  }
  if (isObj(s.settings)) s.settings.agentEnv = scrubRows(s.settings.agentEnv);
  if (Array.isArray(s.accounts)) for (const a of s.accounts) if (isObj(a) && a.env !== undefined) a.env = scrubRows(a.env);
  scrubPanes(s.workspaces);
  scrubPanes(s.savedWorkspaces);
  return JSON.stringify(s);
}
