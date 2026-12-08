// Texts of the agent kinds. Pure module (no Svelte or Tauri): tested with node --test.
//
// Some strings exist once per agent (`sidebar.accounts.group.codex` = "ChatGPT (Codex)", `dialogs.account.agyUseDefault`).
// A kind added to agentkinds.json has none of them: it shows its product name or a generic sentence with `{name}`, so a
// new descriptor entry needs no locale strings.
//
// The keys are written at the call site with tk(`...${name}...`, vars, '') so that the i18n gate (scripts/i18n-check.mjs)
// still sees which strings are used.
import { kindOf } from './agentkinds.ts';

/**
 * A kind's own text, or `undefined` if the locales have none. `text(name)` is asked with the kind's id and then with each
 * of its aliases (`antigravity`, `agy`: older strings use the short name) and must return '' when the key does not exist:
 *
 *   kindOwnText(p, (n) => tk(`dialogs.account.${n}UseDefault`, undefined, '')) ?? t('dialogs.account.otherUseDefault', { name })
 */
export function kindOwnText(id: unknown, text: (name: string) => string): string | undefined {
  const kind = kindOf(id);
  for (const name of [kind.id, ...kind.aliases]) {
    const s = text(name);
    if (s) return s;
  }
  return undefined;
}

/** `codex` -> `Codex`, `antigravity` -> `Antigravity`: the capitalised name some older keys end with (`defaultNameCodex`). */
export const capName = (name: string): string => name.charAt(0).toUpperCase() + name.slice(1);
