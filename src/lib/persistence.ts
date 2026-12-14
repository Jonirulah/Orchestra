// Saving `state.json`: one write at a time, acknowledged, and never losing the last change (P-03).
//
// - `request()` marks the state changed and schedules a write: debounced (`debounceMs` after the last change), but never
//   later than `maxDelayMs` after the first unsaved one, so a stream of changes is still written.
// - Writes never overlap. The snapshot is taken when a write STARTS, so it always holds the newest state; changes made
//   while a write is on its way are written by the next one.
// - `flush()` writes the state as it is now and resolves once that is on disk, or rejects with the error (for callers that
//   must not go on before the state is saved: a restore, a new account's credential, an update).
// - A failed write keeps the state dirty, reports the error (`onChange`) and retries with a backoff; the next successful
//   write clears the error.
// - `sendNow()` is for page unload: it posts the newest snapshot at once without waiting for a write already on its way
//   (a continuation would never run once the page is gone). It always writes: parts of the state change without a
//   `request()` (a conversation that ended, usage figures, autosaved tabs). Every snapshot carries a growing `seq`; the
//   backend never lets an older one replace a newer one, so the order of arrival does not matter.
// - Nothing is written before `enable()`: a damaged `state.json` waiting for the user's recovery choice is never
//   overwritten.

export interface SaveDeps {
  /** The state to write, as `state.json` holds it. */
  snapshot(): string;
  /** Writes it; `seq` grows with every snapshot (the backend drops one older than the last it wrote). */
  write(json: string, seq: number): Promise<void>;
  setTimer(fn: () => void, ms: number): unknown;
  clearTimer(handle: unknown): void;
  now(): number;
  /** The error changed (null = saved again). */
  onChange?(status: SaveStatus): void;
}

export interface SaveStatus {
  error: string | null;
  failures: number;
}

export interface SaveOpts {
  debounceMs: number;
  maxDelayMs: number;
  /** Waits between automatic retries after a failure (the last one repeats). */
  retryMs: readonly number[];
  /** A write that has not answered by then counts as failed (a later flush must never hang on it). 0 = no limit. */
  writeTimeoutMs: number;
}

export const SAVE_DEFAULTS: SaveOpts = { debounceMs: 400, maxDelayMs: 2000, retryMs: [2000, 5000, 15000, 30000], writeTimeoutMs: 20000 };

/** The error flush() gives before enable(). */
export const SAVE_DISABLED = 'Saving is off until the saved state has been loaded or recovered'; // i18n-ignore: an error text, shown with its context
/** The error of a write that did not answer in time. */
export const SAVE_TIMEOUT = 'The state write did not answer in time'; // i18n-ignore: an error text, shown with its context

export class SaveQueue {
  private enabled = false;
  /** Bumped by every change (and by flush). */
  private rev = 0;
  /** The newest `rev` known to be on disk. */
  private savedRev = 0;
  private seq = 0;
  private inflight: Promise<void> | null = null;
  private timer: unknown = null;
  private firstDirtyAt: number | null = null;
  private failures = 0;
  private lastError: string | null = null;
  private readonly opts: SaveOpts;
  private readonly deps: SaveDeps;

  constructor(deps: SaveDeps, opts: Partial<SaveOpts> = {}) {
    this.deps = deps;
    this.opts = { ...SAVE_DEFAULTS, ...opts };
  }

  /** From now on changes are written. */
  enable(): void { this.enabled = true; }
  get isEnabled(): boolean { return this.enabled; }
  /** Something changed that is not known to be on disk yet. */
  get dirty(): boolean { return this.rev > this.savedRev; }
  get error(): string | null { return this.lastError; }
  /** A write is on its way. */
  get busy(): boolean { return this.inflight !== null; }

  /** The state changed: write it soon. */
  request(): void {
    if (!this.enabled) return;
    this.rev++;
    const now = this.deps.now();
    this.firstDirtyAt ??= now;
    // After a failure the backoff decides when to try again (a change does not hammer a failing disk).
    if (this.failures && this.timer !== null) return;
    this.arm(Math.min(this.opts.debounceMs, Math.max(0, this.firstDirtyAt + this.opts.maxDelayMs - now)));
  }

  /** Writes the state as it is now; resolves once it is on disk, rejects with the error if that write fails. */
  async flush(): Promise<void> {
    if (!this.enabled) throw new Error(SAVE_DISABLED);
    this.rev++; // the state as it is now, even if nobody called request() for the last change
    const target = this.rev;
    this.disarm();
    while (this.savedRev < target) {
      if (this.inflight) {
        // A write that started earlier: wait for it, then write what came after (its own error is not ours).
        await this.inflight.catch(() => {});
        continue;
      }
      await this.writeOnce();
    }
  }

  /** Page unload: posts the newest state now, without waiting (see the header). */
  sendNow(): void {
    if (!this.enabled) return;
    this.disarm();
    const target = ++this.rev;
    let json: string;
    try { json = this.deps.snapshot(); } catch { this.arm(this.opts.retryMs[0]); return; }
    // If the page lives on after all (the unload was cancelled), its answer counts like any write's, and a failure is retried.
    void this.deps.write(json, ++this.seq).then(
      () => { if (target > this.savedRev) this.savedRev = target; },
      () => { if (this.dirty && this.timer === null && !this.inflight) this.arm(this.opts.retryMs[0]); },
    );
  }

  /** `p`, or a rejection once `writeTimeoutMs` passed without an answer. */
  private timed(p: Promise<void>): Promise<void> {
    const ms = this.opts.writeTimeoutMs;
    if (!ms) return p;
    return new Promise<void>((resolve, reject) => {
      const h = this.deps.setTimer(() => reject(new Error(SAVE_TIMEOUT)), ms);
      p.then(() => { this.deps.clearTimer(h); resolve(); }, (e) => { this.deps.clearTimer(h); reject(e); });
    });
  }

  private arm(ms: number): void {
    this.disarm();
    this.timer = this.deps.setTimer(() => {
      this.timer = null;
      // A write on its way: when it ends it schedules the next one (it sees the state still dirty).
      if (this.dirty && !this.inflight) void this.writeOnce().catch(() => {});
    }, ms);
  }

  private disarm(): void {
    if (this.timer !== null) this.deps.clearTimer(this.timer);
    this.timer = null;
  }

  /** One write of the newest state. Only one at a time: while one is on its way, that one is returned. */
  private writeOnce(): Promise<void> {
    if (this.inflight) return this.inflight;
    const target = this.rev;
    this.firstDirtyAt = null; // changes from now on are after this snapshot
    const run = (async () => {
      try {
        const json = this.deps.snapshot();
        await this.timed(this.deps.write(json, ++this.seq));
      } catch (e) {
        this.failures++;
        this.lastError = e instanceof Error ? e.message : String(e);
        this.firstDirtyAt ??= this.deps.now();
        const waits = this.opts.retryMs;
        this.arm(waits[Math.min(this.failures - 1, waits.length - 1)]);
        this.deps.onChange?.({ error: this.lastError, failures: this.failures });
        throw e;
      }
      if (target > this.savedRev) this.savedRev = target;
      if (this.failures || this.lastError !== null) {
        this.failures = 0;
        this.lastError = null;
        this.deps.onChange?.({ error: null, failures: 0 });
      }
      // Changed while it was being written, and nothing scheduled yet: the next write, as for a new change.
      if (this.dirty && this.timer === null) {
        const now = this.deps.now();
        this.firstDirtyAt ??= now;
        this.arm(Math.min(this.opts.debounceMs, Math.max(0, this.firstDirtyAt + this.opts.maxDelayMs - now)));
      }
    })();
    this.inflight = run;
    const clear = () => { if (this.inflight === run) this.inflight = null; };
    run.then(clear, clear);
    return run;
  }
}
