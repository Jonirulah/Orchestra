// Host folder paths (`Host.group`): `a/b/c` is folder `c` inside `b` inside `a`. Pure module (no Svelte or Tauri), no imports:
// model.ts, backup.ts, settings and hostview.ts all clean folder names through here, so a path survives a backup round trip.

/** Caps: a whole path, one segment, and how deep folders nest. */
export const MAX_FOLDER_PATH = 200;
export const MAX_FOLDER_SEGMENT = 60;
export const MAX_FOLDER_DEPTH = 8;

// eslint-disable-next-line no-control-regex
const CTRL = /[\u0000-\u001f\u007f-\u009f​-‏‪-‮⁦-⁩]/g;

/** Canonical folder path: segments trimmed, empty ones dropped (`a//b`, ` / a /`), each segment capped, at most
 *  `MAX_FOLDER_DEPTH` levels and `MAX_FOLDER_PATH` characters (whole segments are dropped, never cut in the middle).
 *  '' = no folder. Anything that is not a string is ''. */
export function cleanFolderPath(v: unknown): string {
  if (typeof v !== 'string') return '';
  const segs = v.replace(CTRL, '').split('/').map((s) => s.trim().slice(0, MAX_FOLDER_SEGMENT).trim()).filter(Boolean).slice(0, MAX_FOLDER_DEPTH);
  let out = '';
  for (const s of segs) {
    const next = out ? `${out}/${s}` : s;
    if (next.length > MAX_FOLDER_PATH) break;
    out = next;
  }
  return out;
}

/** Parent path ('' for a top-level folder or for ''). */
export const parentPath = (p: string): string => {
  const i = p.lastIndexOf('/');
  return i < 0 ? '' : p.slice(0, i);
};

/** Last segment (what a folder row shows). */
export const leafName = (p: string): string => p.slice(p.lastIndexOf('/') + 1);

/** Nesting level: 0 for a top-level folder. */
export const depthOf = (p: string): number => (p ? p.split('/').length - 1 : 0);

/** `p` is `root` or inside it. */
export const isUnder = (p: string, root: string): boolean => !!root && (p === root || p.startsWith(`${root}/`));

/** Every ancestor of `p`, outermost first (`a/b/c` -> `a`, `a/b`). */
export function ancestorsOf(p: string): string[] {
  const segs = p.split('/');
  const out: string[] = [];
  for (let i = 1; i < segs.length; i++) out.push(segs.slice(0, i).join('/'));
  return out;
}

/** `p` with its `from` prefix replaced by `to` (`from` itself becomes `to`). Paths outside `from` are returned as is. */
export function reroot(p: string, from: string, to: string): string {
  if (!isUnder(p, from)) return p;
  return cleanFolderPath(to + p.slice(from.length));
}
