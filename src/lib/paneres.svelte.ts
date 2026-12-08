// One shared poller of `machine_panes` for every pane header (only while some header shows it and the window is visible).
import { machinePanes } from './backend.ts';
import { byPane, type PaneUse } from './paneres.ts';

/** Seconds between readings: a full process scan costs ~70 ms in Rust, so not faster than this. */
const EVERY_MS = 5000;

export const paneRes = $state<{ by: Record<string, PaneUse> }>({ by: {} });

let users = 0;
let iv: ReturnType<typeof setInterval> | undefined;
let busy = false;
let ids: () => string[] = () => [];

async function tick() {
  if (busy || document.hidden) return;
  busy = true;
  try { paneRes.by = byPane(await machinePanes(ids())); } catch { /* keep the last reading */ } finally { busy = false; }
}

/** A header starts using it; returns the function to stop. `list` = ids of the open panes (used by the demo). */
export function usePaneRes(list: () => string[]): () => void {
  ids = list;
  if (users++ === 0) { void tick(); iv = setInterval(() => void tick(), EVERY_MS); }
  return () => { if (--users === 0) { clearInterval(iv); iv = undefined; paneRes.by = {}; } };
}
