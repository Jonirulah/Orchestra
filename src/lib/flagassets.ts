// URLs of the country flag SVGs (country-flag-icons, MIT, 3:2). Lazy: each flag is its own tiny chunk and only the
// countries actually shown in the sidebar are ever loaded. Never emoji flags: WebView2 on Windows draws them as two letters.
import { flagFile } from './geoflag.ts';

const loaders = import.meta.glob<string>('../../node_modules/country-flag-icons/3x2/*.svg', { query: '?url', import: 'default' });
const byFile = new Map(Object.entries(loaders).map(([path, load]) => [path.slice(path.lastIndexOf('/') + 1), load]));
const cache = new Map<string, Promise<string | null>>();

/** URL of the flag of an ISO code ("ES"), or null if there is none. */
export function flagUrl(code: string): Promise<string | null> {
  const file = flagFile(code);
  const load = file ? byFile.get(file) : undefined;
  if (!load) return Promise.resolve(null);
  let p = cache.get(file!);
  if (!p) {
    p = load().catch(() => null);
    cache.set(file!, p);
  }
  return p;
}
