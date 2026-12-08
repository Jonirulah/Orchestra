// Calls to the backend of the Second Opinion addon (second_opinion.rs). Outside Tauri (development browser), demo data.
import { invoke } from '@tauri-apps/api/core';
import { inTauri } from './backend.ts';
import type { DoctorReport, SoStatus } from './secondopinion.ts';

export const KEY_OPENROUTER = 'addon.second-opinion.openrouter';

export interface RegResult { id: string; status: 'ok' | 'failed' | 'skipped'; msg: string }
export interface UsageInfo { signedIn: boolean; buckets: Record<string, { f: number | null; reset?: string | null }>; error: string | null }

const demoStatus = (): SoStatus => ({
  node: 'C:\\Program Files\\nodejs\\node.exe', agy: 'C:\\Users\\demo\\AppData\\Local\\agy\\bin\\agy.exe', codex: null, // i18n-ignore: demo data
  dataDir: 'C:\\Users\\demo\\AppData\\Roaming\\dev.orchestra.app\\addons\\second-opinion', hasKey: false, // i18n-ignore: demo data
  agents: [
    { id: 'claude:C:\\Users\\demo\\.claude', provider: 'claude', label: 'demo@example.com', dir: 'C:\\Users\\demo\\.claude', isDefault: true, state: 'off', error: null }, // i18n-ignore: demo data
    { id: 'agy:default', provider: 'agy', label: 'Default', dir: 'C:\\Users\\demo', isDefault: true, state: 'off', error: null }, // i18n-ignore: demo data
  ],
  google: [{ id: 'default', label: 'Default', dir: null, detected: true }], // i18n-ignore: demo data
  codexAccounts: [{ id: 'default', label: 'Default', dir: null, detected: false }], // i18n-ignore: demo data
  claude: 'C:\\Users\\demo\\.local\\bin\\claude.exe', // i18n-ignore: demo data
  claudeAccounts: [{ id: 'default', label: 'Default', dir: null, detected: true }], // i18n-ignore: demo data
});
let demoCfg = '';

export async function soStatus(): Promise<SoStatus> {
  if (!inTauri) return demoStatus();
  return invoke<SoStatus>('so_status');
}
export async function soRegister(ids: string[], on: boolean): Promise<RegResult[]> {
  if (!inTauri) return ids.map((id) => ({ id, status: 'ok', msg: '' }));
  return invoke<RegResult[]>('so_register', { ids, on });
}
export async function soConfigGet(): Promise<string> {
  if (!inTauri) {
    if (!demoCfg) demoCfg = await (await fetch('/addons/second-opinion/models.default.json')).text().catch(() => '{"providers":{},"models":{}}');
    return demoCfg;
  }
  return invoke<string>('so_config_get');
}
export async function soConfigSet(text: string): Promise<void> {
  if (!inTauri) { demoCfg = text; return; }
  await invoke('so_config_set', { text });
}
/** null = pedida hace menos de un minuto (no se repite salvo force). */
export async function soAgyUsage(id: string, dir: string | null, force: boolean): Promise<UsageInfo | null> {
  if (!inTauri) return { signedIn: true, buckets: { 'gemini-5h': { f: 0.4 }, 'gemini-weekly': { f: 0.8 } }, error: null };
  return invoke<UsageInfo | null>('so_agy_usage', { id, dir, force });
}
export async function soAgyModels(dir: string | null): Promise<[string, string][]> {
  if (!inTauri) return [['gemini-4-neon-high', 'Gemini 4 Neon (High)'], ['claude-opus-5-5-high', 'Claude Opus 5.5 (High)']]; // i18n-ignore: demo data
  return invoke<[string, string][]>('so_agy_models', { dir });
}
/** Id the account would have, or an error if the folder is not valid. */
export async function soCheckDir(kind: 'agy' | 'codex' | 'claude', dir: string): Promise<string> {
  if (!inTauri) return dir.split(/[\\/]/).pop() || 'dir';
  return invoke<string>('so_check_dir', { kind, dir });
}
export async function soReveal(): Promise<void> {
  if (!inTauri) return;
  await invoke('so_reveal');
}
/** Health check of the advisors (cheap; the server keeps it 10 minutes unless force). live = one real call to that model (uses quota). */
export async function soDoctor(force: boolean, live: string | null = null): Promise<DoctorReport & Record<string, unknown>> {
  if (!inTauri) {
    if (live) return { model: live, read: true, writeBlocked: true, answer: 'demo' }; // i18n-ignore: demo data
    return {
      t: Date.now(), node: 'v24.0.0', self: { read: true, search: true, confined: true }, // i18n-ignore: demo data
      providers: { // i18n-ignore: demo data
        google: { type: 'agy', status: 'ok', version: '1.5.26', exe: 'agy.exe', problems: [], accounts: [{ id: 'default', signedIn: true, quota: { 'gemini-5h': { left: 0.45, reset: null, group: 'Gemini Models' }, '3p-5h': { left: 1, reset: null, group: 'Claude and GPT models' } }, offers: ['gemini-pro-orchestrator-argon', 'gemini-4-neon-xhigh'], problems: [] }] }, // i18n-ignore: demo data
        claude: { type: 'claude', status: 'warn', version: '1.9.0', exe: 'claude.exe', problems: [{ msg: 'version 1.9.0 is older than 2.0.0, the oldest one checked', fix: 'update claude' }], accounts: [{ id: 'default', signedIn: true, problems: [] }] }, // i18n-ignore: demo data
        openrouter: { type: 'http', status: 'missing', base: 'https://openrouter.ai/api/v1', problems: [{ msg: 'key rejected: User not found.', fix: 'put a valid OpenRouter key in OPENROUTER_API_KEY' }], accounts: [] }, // i18n-ignore: demo data
      },
      models: { // i18n-ignore: demo data
        argon: { provider: 'google', type: 'agy', status: 'ok', reason: '', caps: { read: true, search: true, writeBlocked: true, how: 'read_file + search server' } }, // i18n-ignore: demo data
        neon: { provider: 'google', type: 'agy', status: 'ok', reason: '', caps: { read: true, search: true, writeBlocked: true, how: 'read_file + search server' } }, // i18n-ignore: demo data
        hydrogen: { provider: 'google', type: 'agy', status: 'missing', reason: 'gemini-4-hydrogen-xhigh is not offered by this account (agy models)', caps: { read: true, search: true, writeBlocked: true, how: '' } }, // i18n-ignore: demo data
        'claude-opus': { provider: 'claude', type: 'claude', status: 'warn', reason: 'version 1.9.0 is older than 2.0.0, the oldest one checked', caps: { read: true, search: true, writeBlocked: true, how: '' } }, // i18n-ignore: demo data
        'claude-sonnet': { provider: 'claude', type: 'claude', status: 'warn', reason: 'version 1.9.0 is older than 2.0.0, the oldest one checked', caps: { read: true, search: true, writeBlocked: true, how: '' } }, // i18n-ignore: demo data
      },
    };
  }
  return invoke('so_doctor', { force, live });
}
