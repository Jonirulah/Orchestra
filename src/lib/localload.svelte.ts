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

const users = new Map<number, number>(); // user id -> interval (s)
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

function onVis() {
  // Hidden: ticks are skipped. Shown again: a reading right away (as the status bar always did).
  if (!document.hidden && users.size) void tick();
}

function restart() {
  const sec = Math.min(...users.values());
  if (iv !== undefined && sec === curSec) return;
  if (iv !== undefined) clearInterval(iv);
  curSec = sec;
  void tick();
  iv = setInterval(() => void tick(), sec * 1000);
}

/** Starts using the local readings every `sec` seconds (the shortest interval among users wins). Returns the release function. */
export function useLocalLoad(sec: number): () => void {
  const id = nextId++;
  users.set(id, sec);
  if (releaseTimer !== undefined) { clearTimeout(releaseTimer); releaseTimer = undefined; }
  if (!listening) { document.addEventListener('visibilitychange', onVis); listening = true; }
  restart();
  return () => {
    if (!users.delete(id)) return;
    if (users.size) { restart(); return; }
    if (iv !== undefined) { clearInterval(iv); iv = undefined; }
    curSec = 0;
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
