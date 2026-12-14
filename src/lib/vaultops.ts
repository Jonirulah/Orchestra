// Account tokens in the vault (Windows Credential Manager): the steps around them that must never lose track of an entry
// (P-12, ENG-04). Pure module (the vault and the state save are passed in): tested with `node --test`.
//
// - A read that fails is not a missing entry (ACC-06): a flag goes only on an explicit "not there".
// - Removing an account deletes its token first and waits (ACC-05): if the delete fails, the account stays, so its card can
//   still remove the token later.
// - A new account's token is written, then the state with the account is saved and acknowledged; if that save fails, the
//   account and the token are both taken back (ENG-04), and if the token can't be taken back the account stays.

/** Asks the vault whether an entry exists: true / false when it answered, throws when it could not be read. */
export type ExistsFn = (key: string) => Promise<boolean>;

export interface FlagCheck {
  /** Ids whose entry the vault says is not there: their flag goes. */
  missing: string[];
  /** Ids the vault could not answer for: their flag stays (checked again at the next start). */
  unavailable: string[];
}

/** Checks the token entry of each id. Only an explicit `false` counts as missing. */
export async function verifyTokenFlags(ids: readonly string[], keyOf: (id: string) => string, exists: ExistsFn): Promise<FlagCheck> {
  const out: FlagCheck = { missing: [], unavailable: [] };
  const res = await Promise.all(ids.map(async (id) => {
    try { return (await exists(keyOf(id))) ? 'present' : 'missing'; } catch { return 'unavailable'; }
  }));
  ids.forEach((id, i) => { if (res[i] === 'missing') out.missing.push(id); else if (res[i] === 'unavailable') out.unavailable.push(id); });
  return out;
}

/** `warning`: the delete failed for an account without the flag (it may go; the user is told an entry may be left). */
export type DeleteOutcome = { ok: true; warning?: string } | { ok: false; error: string };

/**
 * The token step of removing an account: the entry is deleted and the delete awaited. A missing entry is fine (Rust answers
 * `Ok` for it). `hasToken`: whether the state says the account holds one. When the delete fails, an account with the flag
 * must stay (its card is the only way to remove that token later); one without it may go (nothing is known to be there).
 */
export async function deleteTokenFor(key: string, hasToken: boolean, del: (key: string) => Promise<void>): Promise<DeleteOutcome> {
  try {
    await del(key);
    return { ok: true };
  } catch (e) {
    return hasToken ? { ok: false, error: errText(e) } : { ok: true, warning: errText(e) };
  }
}

export interface CreateSteps {
  /** Writes the token to the vault (skipped when there is no token). */
  writeSecret?: () => Promise<void>;
  /** Adds the account to the state in memory. */
  add: () => void;
  /** Saves the state and resolves once it is on disk (`app.flushState()`). */
  commit: () => Promise<void>;
  /** Takes the account back out of the state in memory (and schedules a save without it). */
  unadd: () => void;
  /** Deletes the token just written. */
  deleteSecret?: () => Promise<void>;
}

export type CreateOutcome =
  | { ok: true }
  /** The token could not be written: nothing changed. */
  | { ok: false; stage: 'secret'; error: string }
  /** The state could not be saved: the account and its token were taken back. */
  | { ok: false; stage: 'commit'; error: string }
  /** The state could not be saved and the token could not be deleted either: the account stays (its card can remove it,
   *  and the save banner's Retry can still save it). */
  | { ok: false; stage: 'kept'; error: string; cleanupError: string };

/** Creates an account whose token goes to the vault, without ever leaving a token behind with no account to manage it. */
export async function createWithSecret(s: CreateSteps): Promise<CreateOutcome> {
  if (s.writeSecret) {
    try { await s.writeSecret(); } catch (e) { return { ok: false, stage: 'secret', error: errText(e) }; }
  }
  s.add();
  try {
    await s.commit();
    return { ok: true };
  } catch (e) {
    const error = errText(e);
    if (s.deleteSecret) {
      try { await s.deleteSecret(); } catch (d) { return { ok: false, stage: 'kept', error, cleanupError: errText(d) }; }
    }
    s.unadd();
    return { ok: false, stage: 'commit', error };
  }
}

const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));
