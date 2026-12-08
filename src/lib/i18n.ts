// Internationalization. Pure module (no Svelte or Tauri): tested with node --test.
// English = base language. Keys live in src/lib/locales/<language>/<area>.ts (see docs/i18n.md).
import { en } from './locales/en/index.ts';
import { es } from './locales/es/index.ts';

export type Locale = 'en' | 'es';
/** Value of the `language` setting: a specific language or the system one. */
export type LanguageSetting = Locale | 'system';
/** Text key checked at compile time: comes from the keys of the English dictionary. */
export type Key = keyof typeof en;

export const LOCALES: readonly Locale[] = ['en', 'es'];
export const LANGUAGE_SETTINGS: readonly LanguageSetting[] = ['en', 'es', 'system'];

const dicts: Record<Locale, Readonly<Record<string, string>>> = { en, es };

let current: Locale = 'en';

export function setLocale(l: Locale): void { current = LOCALES.includes(l) ? l : 'en'; }
export function getLocale(): Locale { return current; }

/** 'system' -> the browser language if it starts with "es"; otherwise English. */
export function resolveLanguage(setting: LanguageSetting, navigatorLang?: string): Locale {
  if (setting === 'en' || setting === 'es') return setting;
  const lang = navigatorLang ?? (typeof navigator !== 'undefined' ? navigator.language : '') ?? '';
  return String(lang).toLowerCase().startsWith('es') ? 'es' : 'en';
}

function lookup(l: Locale, key: string): string | undefined {
  const d = dicts[l];
  return Object.prototype.hasOwnProperty.call(d, key) ? d[key] : undefined;
}

function fill(text: string, vars?: Record<string, string | number>): string {
  if (!vars) return text;
  return text.replace(/\{(\w+)\}/g, (m, name: string) => (Object.prototype.hasOwnProperty.call(vars, name) ? String(vars[name]) : m));
}

/** Text of a key in the current language (if missing: English; if that's missing too: the key itself). */
export function t(key: Key, vars?: Record<string, string | number>): string {
  return tk(key, vars);
}

/** Simple plural (EN and ES): `<base>.one` if n = 1, `<base>.other` otherwise; `{n}` uses the language's format. */
export function tn(base: string, n: number, vars?: Record<string, string | number>): string {
  return tk(`${base}.${n === 1 ? 'one' : 'other'}`, { n: n.toLocaleString(current === 'es' ? 'es-ES' : 'en-US', { useGrouping: 'always' } as unknown as Intl.NumberFormatOptions), ...vars });
}

/** Same as `t` but for keys built at runtime, e.g. tk(`agent.status.${s}`).
 *  `missing`: what to return, as is, when no catalogue has the key (by default the key itself). For texts that exist only
 *  for some ids, e.g. one per agent kind: tk(`sidebar.accounts.group.${kind.id}`, undefined, kind.name). */
export function tk(key: string, vars?: Record<string, string | number>, missing?: string): string {
  const text = lookup(current, key) || lookup('en', key);
  if (!text && missing !== undefined) return missing;
  return fill(text || key, vars);
}
