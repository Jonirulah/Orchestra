// Safety copy of the state before a backup import changes it (Rust `state_safety_copy` writes it to
// `<data dir>\backups\state-….json` and keeps the newest 5). Pure module: tested with `node --test`.
//
// The copy is faithful: the same JSON as `state.json`, so going back to it loses nothing. That includes the custom agent
// environment rows exactly as typed (a variable named like `ANTHROPIC_API_KEY` holds its value there too): the copy is as
// sensitive as `state.json` and lives next to it, in the same folder. Vault secrets (passwords, passphrases, tokens) are never
// in either: only flags.
//
// One change: hosts the import moves to another destination lose their "has a saved secret" flag in the copy (see
// `safetyCopyJson`).

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => !!v && typeof v === 'object' && !Array.isArray(v);

/** The state as written to the safety copy: the same JSON as `state.json`. `dropped`: host vault entries
 *  (`host:<id>:password|passphrase`) the import is about to delete or overwrite for another destination; their "has a saved
 *  secret" flag is cleared in the copy, so going back to it never pairs a host's old address with the secret written for its
 *  new one. Doesn't mutate `state`. */
export function safetyCopyJson(state: object, dropped: readonly string[] = []): string {
  const s = JSON.parse(JSON.stringify(state)) as Obj;
  if (Array.isArray(s.hosts)) {
    for (const h of s.hosts) {
      if (!isObj(h) || typeof h.id !== 'string') continue;
      if (dropped.includes(`host:${h.id}:password`)) delete h.hasPassword;
      if (dropped.includes(`host:${h.id}:passphrase`)) delete h.hasPassphrase;
    }
  }
  return JSON.stringify(s);
}
