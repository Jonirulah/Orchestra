// Backend of Orchestra's hooks for Codex (src-tauri/src/hooks_codex.rs). Browser demo (no Tauri): fixed answers.
import { invoke } from '@tauri-apps/api/core';
import { inTauri } from './backend.ts';
import type { CodexDoctor, CodexHooksInfo } from './codexhooks.ts';

/** The hook command per event for this install, or null if the backend could not say (the launch then stays as it is). */
export async function codexHooksInfo(): Promise<CodexHooksInfo | null> {
  if (inTauri) return invoke<CodexHooksInfo>('codex_hooks_info').catch(() => null);
  const events = ['PreToolUse', 'PostToolUse', 'UserPromptSubmit', 'Stop', 'PreModelRequest'];
  return { commands: events.map((e) => [e, `C:\\Apps\\Orchestra\\orchestra.exe --agent-hook codex ${e} C:\\Users\\demo\\AppData\\Roaming\\dev.orchestra.app`]), timeout: 20, problem: null };
}

/** What is in place and what is missing for the hooks in Codex (it asks the CLI for its version: may take a moment). */
export async function codexHooksDoctor(): Promise<CodexDoctor | null> {
  if (inTauri) return invoke<CodexDoctor>('codex_hooks_doctor').catch(() => null);
  return { state: 'no-cli', cli: null, version: null, checkedVersion: '0.174.0', hooksFeature: null, lastHookSecs: null, verified: 'docs-only' };
}
