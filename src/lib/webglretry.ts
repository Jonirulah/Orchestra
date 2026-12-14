// When to ask again for a terminal's WebGL renderer after losing the context (or failing to create it).
// Without this, a pane that loses the context (busy GPU, WebView2's GPU process restarting...) stays
// forever on xterm's DOM renderer, which uses quite a bit more CPU on the main thread; with several panes open for
// hours, the window got choppier and choppier. Pure logic so it can be tested with `node --test`.

/** Waits after each consecutive loss: quick the first time and then more and more spaced; from there on, the last one. */
export const WEBGL_RETRY_MS = [1_000, 5_000, 30_000, 120_000, 300_000] as const;
/** Time with WebGL without losing it that makes the next loss count as the first. */
export const WEBGL_STABLE_MS = 10 * 60_000;

export interface WebglRetryState {
  /** Consecutive losses (without a stable stretch in between). */
  streak: number;
  /** Moment (ms) of the last time WebGL was obtained; 0 = never. */
  okAt: number;
}

export const freshRetry = (): WebglRetryState => ({ streak: 0, okAt: 0 });

/** The WebGL context has been obtained (again). */
export function webglOk(s: WebglRetryState, now: number): WebglRetryState {
  return { streak: s.streak, okAt: now };
}

/** The context was lost (or couldn't be created): wait until the next attempt and new state. */
export function webglLost(s: WebglRetryState, now: number): { delayMs: number; state: WebglRetryState } {
  const stable = s.okAt > 0 && now - s.okAt >= WEBGL_STABLE_MS;
  const streak = stable ? 1 : s.streak + 1;
  const delayMs = WEBGL_RETRY_MS[Math.min(streak, WEBGL_RETRY_MS.length) - 1];
  return { delayMs, state: { streak, okAt: s.okAt } };
}

/** A deferred mount step (the first animation frame, a retry timer) still belongs to this terminal: it is mounted and is
 *  still the live entry of its pane. Unmounted in between (or disposed and created again under the same id), it must not
 *  take a WebGL context: an unmounted terminal never gets one back. */
export function frameOwns<E extends { mounted: boolean }>(e: E, current: E | undefined): boolean {
  return e.mounted && current === e;
}
