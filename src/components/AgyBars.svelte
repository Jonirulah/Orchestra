<script lang="ts">
  // Barras de cuota de una cuenta de Antigravity (`agy usage --json`): por grupo de modelos, 5 h y semanal, con lo USADO
  // (1 − restante) y la cuenta atrás hasta el reinicio, con el mismo aspecto que las de Claude (UsageBars).
  // Solo spans: se puede poner dentro de un <button>.
  import { app } from '../lib/store.svelte.ts';
  import { agyBarRows } from '../lib/providers.ts';

  let { accountId }: { accountId: string } = $props();

  const rows = $derived(agyBarRows(app.providerStatus[accountId], app.nowSec));
</script>

{#if rows.length}
  <span class="usage">
    {#each rows as r (r.key)}
      <span class="urow" title={r.v.tip}>
        <span class="ulbl">{r.label}</span>
        <span class="track"><span class="fill {r.v.level}" style:width="{r.v.pct}%"></span></span>
        <span class="upct {r.v.level}">{Math.round(r.v.pct)}%</span>
        <span class="uleft">{r.v.left}</span>
      </span>
    {/each}
  </span>
{/if}

<style>
  /* Como UsageBars, con la columna de la etiqueta más ancha («Claude/GPT 5h»). */
  .usage { display: grid; grid-template-columns: minmax(14px, 70px) minmax(30px, 1fr) 26px 38px; column-gap: 5px; row-gap: 3px; margin-top: 3px; }
  .urow { display: grid; grid-template-columns: subgrid; grid-column: 1 / -1; align-items: center; }
  .ulbl { color: var(--muted); font-size: 9.5px; line-height: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .track { height: 4px; border-radius: 2px; background: var(--border-strong); overflow: hidden; }
  .fill { display: block; height: 100%; border-radius: 2px; transition: width 0.4s ease; min-width: 1px; }
  .fill.ok { background: var(--ok); }
  .fill.warn { background: var(--warn); }
  .fill.bad { background: var(--bad); }
  .uleft { color: var(--muted); font-size: 9.5px; line-height: 1; text-align: right; white-space: nowrap; font-variant-numeric: tabular-nums; }
  .upct { font-size: 9.5px; line-height: 1; text-align: right; white-space: nowrap; font-variant-numeric: tabular-nums; color: var(--muted); }
  .upct.warn { color: var(--warn); }
  .upct.bad { color: var(--bad); }
</style>
