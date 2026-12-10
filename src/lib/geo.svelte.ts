// The sidebar's country-flag lookups (logic in geocache.ts and geoflag.ts, lookup in geoip.rs), made reactive.
// The sidebar renders at once; entries fill in as the answers come. Cache in memory, per target.
import { untrack } from 'svelte';
import * as be from './backend.ts';
import { GeoCache } from './geocache.ts';
import type { GeoEntry, GeoWant } from './geoflag.ts';

class GeoFlags {
  /** Bumped when entries change: `entry()` reads it so components re-render. */
  private version = $state(0);
  private cache = new GeoCache({
    lookup: (names) => be.geoLookup(names),
    stamp: () => be.geoConfigStamp(),
    now: () => Date.now(),
    every: (fn, ms) => {
      const t = setInterval(fn, ms);
      return () => clearInterval(t);
    },
    changed: () => { this.version++; },
  });

  entry(name: string): GeoEntry | undefined {
    void this.version;
    return this.cache.get(name);
  }

  /** The names the sidebar shows now; [] = stop (setting off, sidebar unmounted). Called from an $effect: nothing
   *  read in here may become a dependency of that effect. */
  want(items: readonly GeoWant[]): void {
    untrack(() => this.cache.want(items));
  }
}

export const geo = new GeoFlags();
