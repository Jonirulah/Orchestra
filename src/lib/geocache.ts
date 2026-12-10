// Cache and scheduling of the sidebar's country-flag lookups. Pure (no Svelte or Tauri; the clock, the timer and the
// backend call are passed in): tested with node --test. geo.svelte.ts wraps it for the components.
//
// - Lookups only run while someone wants names: `want([])` (setting off, sidebar unmounted, SSH section folded) stops
//   the periodic re-check, and a run in progress stops before its next batch, because every batch is worked out again
//   from the names wanted at that moment.
// - One batch (≤ 64 names, 8 at a time in geoip.rs) in flight at a time.
// - Every re-check first asks for the ssh config's stamp (geoip.rs `geo_config_stamp`): when ~/.ssh/config or a file it
//   includes changed, every entry is looked up again. A name whose `rev` changed (the host was edited) is looked up
//   again at once. In both cases the old flag stays until the new answer comes.
// - Entries live in a Map: any host name, "constructor" or "__proto__" included, is just a key.
import { namesToLookup, nextEntry, type GeoEntry, type GeoResult, type GeoWant } from './geoflag.ts';

/** How often the wanted names are re-checked for due entries (the lookup itself only runs for due ones). */
export const RECHECK_MS = 5 * 60_000;

export interface GeoDeps {
  lookup(names: string[]): Promise<GeoResult[]>;
  /** Changes whenever the ssh config files do. */
  stamp(): Promise<string>;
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
  private running = false;
  private stop: (() => void) | null = null;
  /** Last config stamp seen (null = none yet). */
  private seenStamp: string | null = null;
  /** Bumped when every entry is made due (config changed); per name when its rev changed. An answer to a call made
   *  before the bump is stored but stays due, so it is asked again with the new config. */
  private epoch = 0;
  private marks = new Map<string, number>();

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
        // Edited: looked up again now, whatever its state (a flag keeps showing until the new answer).
        this.marks.set(name, (this.marks.get(name) ?? 0) + 1);
        const e = this.entries.get(name);
        if (e) {
          this.entries.set(name, { ...e, due: 0, fails: 0 });
          reset = true;
        }
      }
      this.revs.set(name, rev);
    }
    for (const name of [...this.revs.keys()]) if (!revs.has(name)) this.revs.delete(name);
    if (reset) this.deps.changed();
    if (this.stop) {
      void this.run();
    } else {
      this.stop = this.deps.every(() => void this.recheck(), RECHECK_MS);
      void this.recheck();
    }
  }

  /** The periodic re-check (and the first one after `want` starts the timer): config stamp, then due names. */
  async recheck(): Promise<void> {
    let s: string | null = null;
    try {
      s = await this.deps.stamp();
    } catch {
      s = null;
    }
    if (s !== null) {
      if (this.seenStamp !== null && s !== this.seenStamp) {
        this.epoch++;
        for (const [name, e] of this.entries) this.entries.set(name, { ...e, due: 0, fails: 0 });
        this.deps.changed();
      }
      this.seenStamp = s;
    }
    await this.run();
  }

  /** Looks up the due names, one batch at a time, while they are still wanted. */
  async run(): Promise<void> {
    if (this.running) return; // the loop in progress picks up the new names after its current batch
    this.running = true;
    try {
      for (;;) {
        const batch = namesToLookup(this.wanted, (n) => this.entries.get(n), this.deps.now())[0];
        if (!batch) return; // nothing due, or nothing wanted any more (setting off, sidebar gone)
        const epoch = this.epoch;
        const marks = batch.map((n) => this.marks.get(n) ?? 0);
        let res: GeoResult[] | null = null;
        try {
          res = await this.deps.lookup(batch);
        } catch {
          res = null;
        }
        const now = this.deps.now();
        const byName = new Map((res ?? []).filter((r) => batch.includes(r.name)).map((r) => [r.name, r]));
        batch.forEach((n, i) => {
          const e = nextEntry(this.entries.get(n), byName.get(n) ?? null, now);
          const stale = epoch !== this.epoch || marks[i] !== (this.marks.get(n) ?? 0);
          this.entries.set(n, stale ? { ...e, due: 0, ...(e.fails ? { fails: 0 } : {}) } : e);
        });
        this.deps.changed();
      }
    } finally {
      this.running = false;
    }
  }
}
