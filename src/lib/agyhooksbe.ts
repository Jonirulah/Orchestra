// Backend of Orchestra's hooks for Antigravity (src-tauri/src/hooks_agy.rs). An account is named by its id: the
// backend looks its folder up in the saved state, the UI never sends a path. Browser demo (no Tauri): kept in memory.
import { invoke } from '@tauri-apps/api/core';
import { inTauri } from './backend.ts';
import type { AgyHooksInfo, AgyHooksStatus } from './agyhooks.ts';

const demoInstalled = new Set<string>();
const demoStatus = (account: string): AgyHooksStatus => ({
  state: demoInstalled.has(account) ? 'current' : 'absent',
  dir: 'C:\\Users\\demo\\.gemini\\config\\plugins\\orchestra',
  files: ['plugin.json', 'hooks.json', 'hook.cmd', '.orchestra-install.json'],
});

/** The variables an Antigravity pane gets and what the hooks support there (null if the backend could not say). */
export async function agyHooksInfo(): Promise<AgyHooksInfo | null> {
  if (inTauri) return invoke<AgyHooksInfo>('agy_hooks_info').catch(() => null);
  return {
    env: { ORCHESTRA_AGENT_HOOKS: 'agy', ORCHESTRA_AGENT_HOOK_EXE: 'C:\\Program Files\\Orchestra\\orchestra.exe', ORCHESTRA_AGENT_HOOK_DIR: 'C:\\Users\\demo\\AppData\\Roaming\\dev.orchestra.app' },
    caps: { hooks: 'agy-plugin', siMode: true, guardRules: true, receipts: false, verified: 'docs-only', experimental: [] },
  };
}

/** Is the plugin in that account's config home? Reads only. */
export async function agyHooksStatus(account: string): Promise<AgyHooksStatus> {
  if (inTauri) return invoke<AgyHooksStatus>('agy_hooks_status', { account });
  return demoStatus(account);
}

/** Writes the plugin (`install`) or deletes exactly what was written. Throws with the reason when it could not.
 *  `confirmEdits`: the user agreed to replace or delete plugin files they edited (the backend copies them first). */
export async function agyHooksSet(account: string, install: boolean, confirmEdits = false): Promise<AgyHooksStatus> {
  if (inTauri) return invoke<AgyHooksStatus>(install ? 'agy_hooks_install' : 'agy_hooks_remove', { account, confirmEdits });
  if (install) demoInstalled.add(account); else demoInstalled.delete(account);
  return demoStatus(account);
}
