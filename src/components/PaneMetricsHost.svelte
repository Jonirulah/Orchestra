<script lang="ts">
  // Reads the machine load shown in the pane footers (setting `paneMetrics`). Renders nothing; mounted in App.svelte OUTSIDE the
  // language `{#key}` so a language change or a tab switch (Grid remounts) doesn't drop its state. Logic in panemetrics.ts.
  // - This computer: the shared local poller (localload.svelte.ts), at `statusBarInterval`, while a local pane is visible.
  // - Servers: the existing monitors (remote_metrics.rs: one SSH link per destination, ref-counted, backoff on errors) through
  //   `FooterMonitors` (linger, failed hosts kept parked, ordered start/stop). Their last sample is read over local IPC (no SSH).
  import { onMount, untrack } from 'svelte';
  import { app } from '../lib/store.svelte.ts';
  import { FooterMonitors, LINGER_MS, footerDemand } from '../lib/panemetrics.ts';
  import { clearPaneLoad, paneLoad } from '../lib/panemetrics.svelte.ts';
  import { desiredMonitors } from '../lib/remotemetrics.ts';
  import { useLocalLoad } from '../lib/localload.svelte.ts';
  import { rmetricsHidden, rmetricsSample, rmetricsStart, rmetricsStop } from '../lib/backend.ts';

  const s = $derived(app.settings);
  const demand = $derived(footerDemand(app.active, app.allHosts, app.live, s.remoteMetricsInterval, {
    enabled: true, covered: app.mcpOpen || app.consumptionOpen,
  }));
  /** Servers with a live pane in ANY tab: a failed one among them is kept (not retried on every tab switch). */
  const liveKeys = $derived(new Set(desiredMonitors(app.workspaces, app.allHosts, app.live, s.remoteMetricsInterval).keys()));

  const mons = new FooterMonitors({ start: rmetricsStart, stop: rmetricsStop });
  let now = $state(Date.now());
  /** Keys polled now (wanted or lingering), as a stable string so polling only restarts when the set changes. */
  let keys = $state('');
  $effect(() => {
    void now;
    mons.sync(Date.now(), demand.remote, liveKeys, (k) => untrack(() => paneLoad.remote[k]?.state === 'unavailable'));
    keys = mons.keys().sort().join('\n');
  });

  $effect(() => {
    const ks = keys ? keys.split('\n') : [];
    // Forget servers no longer read: if one comes back, its footer starts from "…", not from an old number.
    untrack(() => { for (const k of Object.keys(paneLoad.remote)) if (!ks.includes(k)) delete paneLoad.remote[k]; });
    if (!ks.length) return;
    let busy = false;
    let alive = true;
    const poll = async () => {
      if (busy || document.hidden) return;
      busy = true;
      try {
        const snaps = await Promise.all(ks.map((k) => rmetricsSample(k).catch(() => null)));
        if (!alive) return; // the set changed while waiting: a late answer must not bring back a removed key
        ks.forEach((k, i) => {
          const err = mons.startError(k);
          const v = err ? { state: 'unavailable' as const, kind: 'other', reason: err } : snaps[i];
          if (v) paneLoad.remote[k] = v;
        });
      } finally { busy = false; }
    };
    void poll();
    const iv = window.setInterval(() => void poll(), 1000);
    return () => { alive = false; clearInterval(iv); };
  });

  // ---- this computer: while a local pane is visible, plus the same linger ----
  let localUntil = $state(0);
  $effect(() => {
    if (demand.local) localUntil = Infinity;
    else if (untrack(() => localUntil) === Infinity) localUntil = Date.now() + LINGER_MS;
  });
  const wantLocal = $derived(localUntil > now);
  $effect(() => {
    if (!wantLocal) return;
    return useLocalLoad(s.statusBarInterval);
  });

  onMount(() => {
    // Lingers expire with time, not with a state change: a slow clock (5 s) is enough.
    const clock = window.setInterval(() => (now = Date.now()), 5000);
    // Window hidden: polling pauses (above); after 60 s hidden the server links are released and resumed on show (remote_metrics.rs).
    const vis = () => rmetricsHidden(document.hidden);
    document.addEventListener('visibilitychange', vis);
    return () => { clearInterval(clock); document.removeEventListener('visibilitychange', vis); mons.stopAll(); clearPaneLoad(); };
  });
</script>
