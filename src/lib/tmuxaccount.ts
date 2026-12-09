// "Keep alive" remote Claude panes: which account a kept-alive tmux session on the server was born with. Pure, tested with
// node --test.
//
// When a pane reattaches to a session that already exists, the Claude inside keeps the token it started with, not the
// account the pane was opened with. The remote script reports the account id it recorded in the session (ORCHESTRA_ACCOUNT,
// never a token) in a private OSC 7503 that carries the launch's nonce; Rust checks the nonce, takes only the first report of
// each launch (it also disarms the token handshake) and sends the id here as the `remote-account` event. The session's
// environment can still be changed by anything running as the user on the server, so the report is DISPLAY ONLY: it never
// chooses which token is sent (that stays the account the user picked) and it may only name an existing account of the pane's
// allowed set (the accounts holding a token).

/** Name of a kept-alive tmux session: `orch-` and 8 lowercase letters or digits (the only shape Rust accepts). */
export function isTmuxName(v: unknown): v is string {
  return typeof v === 'string' && /^orch-[a-z0-9]{8}$/.test(v);
}

export function newTmuxName(rand: () => number = Math.random): string {
  const abc = 'abcdefghijklmnopqrstuvwxyz0123456789';
  let s = 'orch-';
  for (let i = 0; i < 8; i++) s += abc[Math.floor(rand() * abc.length) % abc.length];
  return s;
}

/**
 * What the pane shows after a report: the account to display as "the session really runs with", or `undefined` when there is
 * nothing to show (unknown, the same as chosen, or not an allowed account: a forged or stale value changes nothing).
 */
export function liveAccountFor(reported: string | null | undefined, chosen: string, allowed: readonly string[]): string | undefined {
  // `@server`: a session running the server's own login (remotelaunch.ts SERVER_LOGIN), allowed when the caller lists it.
  if (typeof reported !== 'string' || !(reported === '@server' || /^[A-Za-z0-9][A-Za-z0-9_.-]{0,79}$/.test(reported))) return undefined;
  if (reported === chosen) return undefined;
  return allowed.includes(reported) ? reported : undefined;
}
