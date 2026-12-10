// Background lookups for the sidebar's country flags (logic and TTLs in geoflag.ts, lookup in geoip.rs).
// The sidebar renders at once; entries fill in as the answers come. Cache in memory, per looked-up name.
import { untrack } from 'svelte';
import * as be from './backend.ts';
import { entryOf, namesToLookup, type GeoEntry } from './geoflag.ts';

/** How often the wanted names are re-checked for expired entries (the lookup itself only runs for stale ones). */
const RECHECK_MS = 5 * 60_000;

class GeoFlags {
  /** name -> what is known about it. */
  entries = $state<Record<string, GeoEntry>>({});
  private wanted: (string | null)[] = [];
  private inflight = new Set<string>();
  private timer: ReturnType<typeof setInterval> | null = null;

  /** The names the sidebar shows now (null = nothing to look up). An empty list stops the periodic re-check. */
  want(names: readonly (string | null)[]): void {
    this.wanted = [...names];
    if (!this.wanted.some(Boolean)) {
      if (this.timer !== null) clearInterval(this.timer);
      this.timer = null;
      return;
    }
    if (this.timer === null) this.timer = setInterval(() => void this.run(), RECHECK_MS);
    // Called from an $effect: reading the cache here must not make that effect depend on it.
    untrack(() => void this.run());
  }

  private async run(): Promise<void> {
    const batches = namesToLookup(this.wanted, this.entries, this.inflight, Date.now());
    for (const batch of batches) for (const n of batch) this.inflight.add(n);
    // One batch at a time: a long host list never has more than one call (8 DNS lookups) going at once.
    for (const batch of batches) {
      try {
        const res = await be.geoLookup(batch);
        const now = Date.now();
        const got = new Set<string>();
        for (const r of res) {
          if (!batch.includes(r.name)) continue;
          this.entries[r.name] = entryOf(r, now);
          got.add(r.name);
        }
        for (const n of batch) if (!got.has(n)) this.entries[n] = { at: now, failed: true };
      } catch {
        const now = Date.now();
        for (const n of batch) this.entries[n] = { at: now, failed: true };
      } finally {
        for (const n of batch) this.inflight.delete(n);
      }
    }
  }
}

export const geo = new GeoFlags();
