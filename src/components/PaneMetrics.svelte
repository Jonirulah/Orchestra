<script lang="ts">
  // Compact footer of a pane (setting `paneMetrics`): CPU, RAM and GPU/VRAM of the machine the pane runs on. Fixed height whatever it
  // shows, so a reading arriving never resizes the terminal. Readings come from PaneMetricsHost; logic in panemetrics.ts.
  import { app } from '../lib/store.svelte.ts';
  import { t, tk } from '../lib/i18n.ts';
  import { footerView, paneMachine } from '../lib/panemetrics.ts';
  import type { Cell } from '../lib/panemetrics.ts';
  import { paneLoad } from '../lib/panemetrics.svelte.ts';
  import { localLoad } from '../lib/localload.svelte.ts';
  import { fmtBytes, fmtPct } from '../lib/statusbar.ts';
  import type { Pane } from '../lib/model.ts';

  let { pane }: { pane: Pane } = $props();

  const machine = $derived(paneMachine(pane, app.allHosts, app.settings.remoteMetricsInterval));
  const view = $derived(footerView(
    machine,
    app.live[pane.id]?.state === 'exited',
    localLoad.m,
    machine.kind === 'remote' ? paneLoad.remote[machine.key] : null,
  ));
  const hostName = $derived(view.kind === 'data' && view.source === 'remote' ? view.host || (machine.kind === 'remote' ? machine.req.host : '') : '');

  function cellTip(c: Cell): string {
    switch (c.id) {
      case 'cpu': return t('statusbar.pane.tipCpu', { pct: fmtPct(c.pct) });
      case 'ram': return t('statusbar.pane.tipRam', { used: fmtBytes(c.used ?? 0), total: fmtBytes(c.total ?? 0), pct: fmtPct(c.pct) });
      case 'gpu': return t('statusbar.pane.tipGpu', { name: c.name ?? '', pct: fmtPct(c.pct) });
      case 'vram': return t('statusbar.pane.tipVram', { name: c.name ?? '', used: fmtBytes(c.used ?? 0), total: c.total ? fmtBytes(c.total) : '?' });
    }
  }
  const source = $derived(view.kind === 'data' ? (view.source === 'remote' ? t('statusbar.pane.server', { host: hostName }) : t('statusbar.pane.local')) : '');
  const failTip = $derived.by(() => {
    if (view.kind !== 'fail') return '';
    const k = view.failKind;
    if (k === 'hostkey') return t('statusbar.remote.hostkey');
    if (k === 'auth') return t('statusbar.remote.auth');
    if (k === 'unsupported') return t('statusbar.remote.unsupported');
    if (k === 'network') return t('statusbar.remote.network', { reason: view.reason });
    return t('statusbar.remote.other', { reason: view.reason });
  });
</script>

<div class="pm" role="group" aria-label={t('statusbar.pane.aria')}>
  {#if view.kind === 'data'}
    {#each view.cells as c (c.id)}
      <span class="c" title={source ? `${source}\n${cellTip(c)}` : cellTip(c)}>
        <i class="dot {c.level ?? 'none'}" aria-hidden="true"></i>
        <span class="nm">{tk(`statusbar.pane.${c.id}`)}</span>
        <span class="v {c.level ?? ''}">{c.text}</span>
      </span>
    {/each}
    <span class="src" title={source}>{view.source === 'remote' ? hostName : t('statusbar.pane.localShort')}</span>
  {:else if view.kind === 'wait'}
    <span class="hint" title={machine.kind === 'remote' ? t('statusbar.remote.connecting') : ''}>{machine.kind === 'remote' ? t('statusbar.pane.connecting') : '…'}</span>
  {:else if view.kind === 'stale'}
    <span class="hint" title={t('statusbar.remote.stale')}>{t('statusbar.pane.stale')}</span>
  {:else if view.kind === 'fail'}
    <span class="hint" title={failTip}>{t('statusbar.pane.unavailable')}</span>
  {:else if view.kind === 'off'}
    <span class="hint" title={tk(`statusbar.pane.offTip.${view.why}`)}>{tk(`statusbar.pane.off.${view.why}`)}</span>
  {/if}
</div>

<style>
  .pm {
    flex: none; display: flex; align-items: center; gap: 10px; height: 18px; padding: 0 8px; overflow: hidden;
    background: var(--panel); border-top: 1px solid var(--border);
    font-size: 10.5px; line-height: 1; font-variant-numeric: tabular-nums; color: var(--text); white-space: nowrap; user-select: none;
  }
  :global(html.glass) .pm { background: var(--panel-g); }
  .c { display: inline-flex; align-items: center; gap: 4px; flex: none; }
  .nm { color: var(--muted); }
  .v { transition: color 0.4s ease; }
  .v.warn { color: var(--warn); }
  .v.bad { color: var(--bad); }
  .dot { flex: none; width: 5px; height: 5px; border-radius: 50%; background: var(--ok); transition: background-color 0.4s ease; }
  .dot.none { background: var(--faint); }
  .dot.warn { background: var(--warn); }
  .dot.bad { background: var(--bad); }
  .src { margin-left: auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; color: var(--faint); }
  .hint { min-width: 0; overflow: hidden; text-overflow: ellipsis; color: var(--faint); }
  @media (prefers-reduced-motion: reduce) {
    .v, .dot { transition: none; }
  }
</style>
