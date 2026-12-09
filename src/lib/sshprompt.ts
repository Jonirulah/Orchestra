// In-app login dialog for background ssh calls the user started (sshprompt.rs): the queue, what the dialog says and when it
// may offer to save the password. Pure logic, tested with node --test (sshprompt.test.ts).
import type { Host } from './model.ts';

export type PromptKind = 'password' | 'passphrase' | 'code' | 'other';

/** `ssh-prompt` event (Rust `PromptEvent`). `text` came from ssh or the server: shown as plain text only. */
export interface SshPromptReq {
  id: string;
  loginId: string;
  /** `user@host:port` of the call itself (not from the prompt). */
  target: string;
  hostId?: string | null;
  kind: PromptKind;
  serverText: boolean;
  text: string;
  retry: boolean;
  vaultRejected: boolean;
  canSave: boolean;
  expiresInSecs: number;
}

const KINDS: readonly PromptKind[] = ['password', 'passphrase', 'code', 'other'];

/** Checks an event's shape (it crosses the IPC boundary): anything odd is dropped, never shown half-built. */
export function parsePromptReq(v: unknown): SshPromptReq | null {
  if (!v || typeof v !== 'object') return null;
  const o = v as Record<string, unknown>;
  const str = (x: unknown, max: number) => typeof x === 'string' && x.length > 0 && x.length <= max;
  if (!str(o.id, 64) || !str(o.loginId, 64) || !str(o.target, 600) || typeof o.text !== 'string' || o.text.length > 1000) return null;
  if (!KINDS.includes(o.kind as PromptKind)) return null;
  const secs = typeof o.expiresInSecs === 'number' && Number.isFinite(o.expiresInSecs) ? Math.max(0, Math.min(600, Math.round(o.expiresInSecs))) : 90;
  return {
    id: o.id as string, loginId: o.loginId as string, target: o.target as string,
    hostId: typeof o.hostId === 'string' ? o.hostId : null,
    kind: o.kind as PromptKind, serverText: o.serverText === true, text: o.text,
    retry: o.retry === true, vaultRejected: o.vaultRejected === true, canSave: o.canSave === true, expiresInSecs: secs,
  };
}

/** Oldest first; the same id once. Rust already shows one dialog per server at a time; this queues across servers. */
export function enqueue(q: readonly SshPromptReq[], r: SshPromptReq): SshPromptReq[] {
  return q.some((x) => x.id === r.id) ? [...q] : [...q, r];
}
export function dropPrompt(q: readonly SshPromptReq[], id: string): SshPromptReq[] {
  return q.filter((x) => x.id !== id);
}

/** Dialog title. */
export function titleKey(r: Pick<SshPromptReq, 'kind'>): 'ssh.prompt.title.passphrase' | 'ssh.prompt.title.code' | 'ssh.prompt.title.password' {
  return r.kind === 'passphrase' ? 'ssh.prompt.title.passphrase' : r.kind === 'code' ? 'ssh.prompt.title.code' : 'ssh.prompt.title.password';
}

/** Who is asking: the server's own words (keyboard-interactive) are labelled as such, never presented as Orchestra's. */
export function introKey(r: Pick<SshPromptReq, 'serverText' | 'kind'>): 'ssh.prompt.intro.server' | 'ssh.prompt.intro.key' | 'ssh.prompt.intro.ssh' {
  if (r.serverText) return 'ssh.prompt.intro.server';
  return r.kind === 'passphrase' ? 'ssh.prompt.intro.key' : 'ssh.prompt.intro.ssh';
}

/** Codes are easier to type visible; everything else starts hidden (askpass can't tell whether the server wanted echo). */
export function maskedByDefault(kind: PromptKind): boolean {
  return kind !== 'code';
}

/** Mirrors Rust's `valid_answer`: one line without control characters, at most 1000 UTF-8 bytes (ssh reads 1023). */
export function answerError(v: string): 'ssh.prompt.err.oneLine' | 'ssh.prompt.err.tooLong' | null {
  if (/[\u0000-\u001f\u007f-\u009f]/.test(v)) return 'ssh.prompt.err.oneLine';
  if (new TextEncoder().encode(v).length > 1000) return 'ssh.prompt.err.tooLong';
  return null;
}

/** Rust `Dest::key()` for a saved host: `user@host:port|jump`. */
export function destKeyOf(h: Pick<Host, 'user' | 'host' | 'port' | 'proxyJump'>): string {
  return `${h.user ?? ''}@${h.host}:${h.port ?? 22}|${h.proxyJump?.trim() ?? ''}`;
}

/** May the dialog offer "Save password in the vault"? Rust says the prompt is a plain password question of the target
 *  itself; this adds the host side: a saved host (not a quick connection) whose login method is "password" and that has no
 *  saved password yet (a saved one that was rejected is replaced in the host dialog, on purpose). */
export function saveOffer(r: Pick<SshPromptReq, 'canSave' | 'hostId' | 'kind' | 'target'>, host: Host | undefined): boolean {
  return r.canSave && r.kind === 'password' && !!host && host.id === r.hostId && host.authMethod === 'password' && !host.hasPassword
    && r.target === targetOf(host);
}

/** Rust's label of a call's destination (`user@host:port`, or `host:port` without a user): the call the prompt belongs to
 *  must still be this host's address, not one it had before an edit. */
export function targetOf(h: Pick<Host, 'user' | 'host' | 'port'>): string {
  return `${h.user ? `${h.user}@` : ''}${h.host}:${h.port ?? 22}`;
}

/** The id of an event that failed `parsePromptReq`, so it can still be answered (Cancel) instead of hanging 90 s. */
export function rejectedId(v: unknown): string | null {
  const id = v && typeof v === 'object' ? (v as Record<string, unknown>).id : undefined;
  return typeof id === 'string' && id.length > 0 && id.length <= 64 ? id : null;
}

/** Keys pressed right after a prompt appears were meant for what had the keyboard before: Enter and Escape are ignored. */
export const KEY_GRACE_MS = 500;

/** A typed password waiting for its call to log in before it is saved. Memory only, never persisted. */
export interface PendingSave { loginId: string; hostId: string; destKey: string; value: string; at: number }

/** The longest a typed password waits for its call's result (a transfer can take a while to log in, not to finish). */
export const SAVE_WAIT_MS = 5 * 60_000;

/** Save now? The host must still be what the user saw when typing: same destination, still "password" without one saved. */
export function stillSaveable(p: PendingSave, host: Host | undefined, now: number): boolean {
  return !!host && host.id === p.hostId && destKeyOf(host) === p.destKey && host.authMethod === 'password' && !host.hasPassword
    && now - p.at <= SAVE_WAIT_MS;
}

/** Seconds left on a dialog. */
export function secondsLeft(shownAt: number, expiresInSecs: number, now: number): number {
  return Math.max(0, Math.ceil(expiresInSecs - (now - shownAt) / 1000));
}
