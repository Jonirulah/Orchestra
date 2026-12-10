// Cache and scheduling of the sidebar's country-flag lookups. Pure (no Svelte or Tauri; the clock, the timer and the
// backend call are passed in): tested with node --test. geo.svelte.ts wraps it for the components.
//
// - Lookups only run while someone wants names: `want([])` (setting off, sidebar unmounted) stops the periodic
//   re-check, and a run in progress stops before its next batch, because every batch is worked out again from the
//   names wanted at that moment.
// - One batch (≤ 64 names, 8 DNS lookups at a time in geoip.rs) in flight at a time.
// - Entries live in a Map: any host name, "constructor" or "__proto__" included, is just a key.
import { namesToLookup, nextEntry, type GeoEntry, type GeoResult, type GeoWant } from './geoflag.ts';

/** How often the wanted names are re-checked for due entries (the lookup itself only runs for due ones). */
export const RECHECK_MS = 5 * 60_000;

export interface GeoDeps {
  lookup(names: string[]): Promise<GeoResult[]>;
  now(): number;
  /** Starts a periodic timer; returns its stop. */
  every(fn: () => void, ms: number): () => void;
  /** Called after entries changed (the reactive wrapper re-renders). */
  changed(): void;
}

export class GeoCache {
  private entries = new Map<string, GeoEntry>();
  private wanted: string[] = [];
  /** name -> the `rev`s it was last wanted with (see GeoWant). */
  private revs = new Map<string, string>();
  private inflight = new Set<string>();
  private running = false;
  private stop: (() => void) | null = null;
  /** Bumped by every `want`: a run notices that the wanted set changed between two batches. */
  private gen = 0;

  private deps: GeoDeps;

  constructor(deps: GeoDeps) {
    this.deps = deps;
  }

  get(name: string): GeoEntry | undefined {
    return this.entries.get(name);
  }

  /** Lookups currently going on (for tests). */
  get busy(): boolean {
    return this.running;
  }

  /** The names shown now. An empty list (or only nulls) stops everything. */
  want(items: readonly GeoWant[]): void {
    this.gen++;
    const revs = new Map<string, string[]>();
    for (const it of items) if (it.name) revs.set(it.name, [...(revs.get(it.name) ?? []), it.rev]);
    this.wanted = [...revs.keys()];
    if (!this.wanted.length) {
      this.stop?.();
      this.stop = null;
      return;
    }
    let reset = false;
    for (const [name, list] of revs) {
      const rev = list.sort().join('\n');
      const before = this.revs.get(name);
      if (before !== undefined && before !== rev) {
        // Edited: whatever failed before is tried again now (a good entry keeps showing until then).
        const e = this.entries.get(name);
        if (e && (e.fails || e.failed)) {
          this.entries.set(name, { ...e, due: 0, fails: 0 });
          reset = true;
        }
      }
      this.revs.set(name, rev);
    }
    for (const name of [...this.revs.keys()]) if (!revs.has(name)) this.revs.delete(name);
    if (reset) this.deps.changed();
    if (!this.stop) this.stop = this.deps.every(() => void this.run(), RECHECK_MS);
    void this.run();
  }

  /** Looks up the due names, one batch at a time, while they are still wanted. */
  async run(): Promise<void> {
    if (this.running) return; // the loop in progress picks up the new names after its current batch
    this.running = true;
    try {
      for (;;) {
        const gen = this.gen;
        const batch = namesToLookup(this.wanted, (n) => this.entries.get(n), this.inflight, this.deps.now())[0];
        if (!batch) return;
        for (const n of batch) this.inflight.add(n);
        let res: GeoResult[] | null = null;
        try {
          res = await this.deps.lookup(batch);
        } catch {
          res = null;
        } finally {
          for (const n of batch) this.inflight.delete(n);
        }
        const now = this.deps.now();
        const byName = new Map((res ?? []).filter((r) => batch.includes(r.name)).map((r) => [r.name, r]));
        for (const n of batch) this.entries.set(n, nextEntry(this.entries.get(n), byName.get(n) ?? null, now));
        this.deps.changed();
        // Nothing wanted any more (setting off, sidebar gone): stop here, before the next batch.
        if (gen !== this.gen && !this.wanted.length) return;
      }
    } finally {
      this.running = false;
    }
  }
}
