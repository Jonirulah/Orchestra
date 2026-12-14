// What startup does with `state.json` (P-04): a valid state (or none) loads; anything else stops at the recovery dialog
// instead of silently opening an empty workspace that the next save would write over the user's file.
//
// The checks are deliberately few: only what would make the start fail or lose data. Everything else (unknown keys, odd
// values inside a host or a setting) is the job of the normalizers that already clean each part, so an older or hand-edited
// state that loaded before still loads.

/** The only format Orchestra has written (`version: 1`, since 0.1.0). */
export const STATE_VERSION = 1;

/** Why the saved state was not loaded. `failed` = it loaded, but the start failed after it. `missing` = there is no
 *  `state.json` but there are previous copies (a first start has none): it may have been deleted or moved by another program. */
export type StateProblem =
  | { kind: 'missing' }
  | { kind: 'malformed'; detail: string }
  | { kind: 'unsupported'; version: number }
  | { kind: 'unreadable'; detail: string }
  | { kind: 'failed'; detail: string };

export type Classified =
  | { kind: 'ok'; state: Record<string, unknown> }
  | Extract<StateProblem, { kind: 'malformed' | 'unsupported' }>;

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);

/** Checks the text of `state.json` (a missing file never gets here: that is a first start). */
export function classifyState(raw: string): Classified {
  let st: unknown;
  try { st = JSON.parse(raw); } catch (e) { return { kind: 'malformed', detail: e instanceof Error ? e.message : String(e) }; }
  if (!isObject(st)) return { kind: 'malformed', detail: 'not a JSON object' }; // i18n-ignore: technical detail, shown under a translated message
  if ('version' in st && st.version !== STATE_VERSION) {
    // A bigger number: a newer Orchestra wrote it; this one must not rewrite it in the old format.
    if (typeof st.version === 'number' && Number.isInteger(st.version) && st.version > STATE_VERSION) return { kind: 'unsupported', version: st.version };
    return { kind: 'malformed', detail: `unknown version ${JSON.stringify(st.version)}` }; // i18n-ignore: technical detail
  }
  if ('workspaces' in st && st.workspaces != null) {
    if (!Array.isArray(st.workspaces)) return { kind: 'malformed', detail: 'workspaces is not a list' }; // i18n-ignore: technical detail
    for (const [i, w] of st.workspaces.entries()) {
      if (!isObject(w) || !Array.isArray(w.panes)) return { kind: 'malformed', detail: `workspace ${i} has no list of panes` }; // i18n-ignore: technical detail
      if (w.panes.some((p) => !isObject(p))) return { kind: 'malformed', detail: `workspace ${i} has a pane that is not an object` }; // i18n-ignore: technical detail
    }
  }
  return { kind: 'ok', state: st };
}

/** The text of an error, whatever was thrown. */
export function errorText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}
