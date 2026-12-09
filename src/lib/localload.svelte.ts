// One shared poller of THIS computer's metrics (`metrics_sample`) for the status bar and the pane footers.
// metrics.rs keeps a single sampler whose rates and CPU are measured between consecutive calls: two independent timers firing a
// few ms apart would give one of them a window of a few ms (zero or spiky rates, a bogus CPU %). So there is one timer, shared.
// It runs while someone uses it and the window is visible; after the last user leaves (and a short grace, so a remount doesn't
// count) the Rust sampler and its history are released with `metrics_reset`, as the status bar always did when turned off.
import { metricsReset, metricsSample } from './backend.ts';
import type { Metrics } from './statusbar.ts';

export const localLoad = $state<{ m: Metrics | null }>({ m: null });

/** Grace after the last user leaves before releasing the Rust sampler. */
const RELEASE_MS = 1500;

const users = new Map<number, { sec: number; sample: boolean }>(); // user id -> interval (s), and whether it wants readings now
let nextId = 1;
let iv: ReturnType<typeof setInterval> | undefined;
let curSec = 0;
let busy = false;
let releaseTimer: ReturnType<typeof setTimeout> | undefined;
let listening = false;

async function tick() {
  if (busy || document.hidden) return;
  busy = true;
  try { localLoad.m = await metricsSample(); } catch { /* no data: users show dashes or "…" */ } finally { busy = false; }
}

/** The shortest interval among users that want readings now; 0 = nobody does (timer paused, sampler kept). */
function wanted(): number {
  const secs = [...users.values()].filter((u) => u.sample).map((u) => u.sec);
  return secs.length ? Math.min(...secs) : 0;
}

function stopTimer() { if (iv !== undefined) { clearInterval(iv); iv = undefined; } curSec = 0; }

/** (Re)starts the timer with a reading now. `force` re-phases it even with the same interval (window shown again). */
function restart(force = false) {
  const sec = wanted();
  if (!sec || document.hidden) { stopTimer(); return; }
  if (!force && iv !== undefined && sec === curSec) return;
  stopTimer();
  curSec = sec;
  void tick();
  iv = setInterval(() => void tick(), sec * 1000);
}

function onVis() {
  // Hidden: no timer. Shown again: a reading right away and the timer re-phased from it (as the status bar always did), so no tick
  // lands a few ms after it.
  if (document.hidden) stopTimer(); else restart(true);
}

/**
 * Starts using the local readings every `sec` seconds (the shortest interval among users that sample wins). `sample: false` keeps the
 * Rust sampler and its history alive without reading (the status bar with no metric item, as before). Returns the release function.
 */
export function useLocalLoad(sec: number, sample = true): () => void {
  const id = nextId++;
  users.set(id, { sec, sample });
  if (releaseTimer !== undefined) { clearTimeout(releaseTimer); releaseTimer = undefined; }
  if (!listening) { document.addEventListener('visibilitychange', onVis); listening = true; }
  restart();
  return () => {
    if (!users.delete(id)) return;
    if (users.size) { restart(); return; }
    stopTimer();
    document.removeEventListener('visibilitychange', onVis);
    listening = false;
    releaseTimer = setTimeout(() => {
      releaseTimer = undefined;
      if (users.size) return;
      localLoad.m = null;
      metricsReset();
    }, RELEASE_MS);
  };
}
