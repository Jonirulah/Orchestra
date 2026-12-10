<script lang="ts">
  // Quota footer of the sidebar (optional; Settings → General → Sidebar sections): one line per Claude account with known
  // usage, its 5 h and 7 d bars. Only what the sidebar already knows (quota file, usage query, remote Claude): it never fetches
  // by itself; the refresh button is the Accounts section's one (it respects the usage query setting). Hidden with no data.
  import { app } from '../lib/store.svelte.ts';
  import { t } from '../lib/i18n.ts';
  import { displayName } from '../lib/model.ts';
  import { STALE_SEC, agoText, staleTip } from '../lib/usageQuery.ts';
  import { usageBoxRows } from '../lib/sidebarlayout.ts';
  import type { UsageBoxRow } from '../lib/sidebarlayout.ts';
  import type { WindowView } from '../lib/policy.ts';
  import Icon from './Icon.svelte';

  // Folder accounts in their sidebar order, then the SSH-only ones (their quota comes only from remote Claude).
  const accounts = $derived([...app.claudeAccounts, ...app.sshOnlyAccounts].map((a) => ({ id: a.id, name: displayName(a.name), color: a.color })));
  const rows = $derived(usageBoxRows(accounts, app.quota, app.nowSec, app.subGroups));
  /** As the Accounts bars (expired token, old data); and for an account the usage query never asked (SSH-only ones, or the
   *  query off), data older than the same threshold, since a remote report survives restarts and would look current. */
  function staleOf(r: UsageBoxRow): string {
    const e = app.usageStatus[r.id];
    if (e) return staleTip(r.at, e, app.nowSec);
    const age = r.at === undefined ? 0 : app.nowSec - r.at;
    return age >= STALE_SEC ? t('usage.bars.lastData', { ago: agoText(age) }) : '';
  }

  const pct = (v: WindowView | null) => (v ? `${Math.round(v.pct)}%` : t('sidebar.usage.noData'));
  function tipOf(r: UsageBoxRow): string {
    const lines = [
      r.names.join(' · '),
      `${t('sidebar.usage.fiveTip')}: ${r.five ? r.five.tip : t('sidebar.usage.noData')}`,
      `${t('sidebar.usage.sevenTip')}: ${r.seven ? r.seven.tip : t('sidebar.usage.noData')}`,
      ...r.models.map((m) => `${t('usage.bars.scopedTip', { name: m.label })}: ${m.view.tip}`),
    ];
    const stale = staleOf(r);
    return [...lines, ...(stale ? [stale] : []), t('sidebar.usage.openTitle')].join('\n');
  }
  const ariaOf = (r: UsageBoxRow) => `${r.names.join(', ')}: ${t('sidebar.usage.fiveTip')} ${pct(r.five)}, ${t('sidebar.usage.sevenTip')} ${pct(r.seven)}`;
  function openAccounts() {
    app.settingsTab = 'accounts';
    app.settingsOpen = true;
  }
</script>

{#snippet cell(v: WindowView | null, stale: boolean)}
  {#if v}
    <span class="cell" class:stale>
      <span class="track"><span class="fill {v.level}" style:width="{v.pct}%"></span></span>
      <span class="pct {v.level}">{Math.round(v.pct)}</span>
    </span>
  {:else}
    <span class="cell none">—</span>
  {/if}
{/snippet}

{#if rows.length}
  <section class="ubox" aria-label={t('sidebar.usage.aria')}>
    <div class="uhead">
      <span class="ut">{t('sidebar.usage.title')}</span>
      <!-- Only folder accounts can be refreshed from here (SSH-only ones only learn from their remote panes) -->
      {#if app.claudeAccounts.length}<button type="button" class="iconbtn rf" class:spin={app.usageRefreshing} disabled={app.usageRefreshing}
        title={app.usageRefreshing ? t('sidebar.accounts.refreshing') : t('sidebar.accounts.refreshTitle')}
        aria-label={t('sidebar.accounts.refreshTitle')} onclick={() => void app.refreshUsage()}><Icon name="refresh" size={12} /></button>{/if}
      <span class="grow"></span>
      <span class="col">{t('sidebar.usage.five')}</span>
      <span class="col">{t('sidebar.usage.seven')}</span>
    </div>
    <ul class="ulist">
      {#each rows as r (r.id)}
        {@const stale = !!staleOf(r)}
        <li>
          <button type="button" class="urow" title={tipOf(r)} aria-label={ariaOf(r)} onclick={openAccounts}>
            <span class="dot" style:background={r.color}></span>
            <span class="nm">{r.names.join(' · ')}</span>
            {@render cell(r.five, stale)}
            {@render cell(r.seven, stale)}
          </button>
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  /* Same look as a sidebar card: raised background, thin border; the numbers line up in two fixed columns. */
  .ubox { flex: none; margin: 6px 8px 8px; border: 1px solid var(--border); border-radius: 7px; background: var(--raise); display: flex; flex-direction: column; min-height: 0; max-height: 40%; }
  .uhead { display: flex; align-items: center; gap: 6px; padding: 6px 10px 2px; color: var(--faint); font-size: 10.5px; font-weight: 600; letter-spacing: 0.06em; }
  .ut { color: var(--muted); }
  .grow { flex: 1; }
  .col { width: 58px; }
  .rf { width: 18px; height: 18px; min-width: 0; padding: 0; margin: -2px 0; display: inline-grid; place-items: center; }
  .rf:disabled { cursor: default; }
  .rf.spin :global(svg) { animation: orch-ubox-spin 0.9s linear infinite; }
  @keyframes orch-ubox-spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .rf.spin :global(svg) { animation: none; } }
  .ulist { list-style: none; margin: 0; padding: 2px 0 4px; overflow-y: auto; overscroll-behavior: contain; min-height: 0; }
  .urow { display: flex; align-items: center; gap: 6px; width: 100%; padding: 3px 10px; text-align: left; transition: background 0.12s; }
  .urow:hover { background: var(--panel); }
  .urow:focus-visible, .rf:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
  .dot { flex: none; width: 7px; height: 7px; border-radius: 50%; }
  .nm { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 11.5px; color: var(--text); }
  .cell { flex: none; width: 58px; display: grid; grid-template-columns: 1fr 22px; align-items: center; gap: 4px; }
  .cell.stale { opacity: 0.6; }
  .cell.none { display: block; color: var(--faint); font-size: 10px; }
  .track { height: 4px; border-radius: 2px; background: var(--border-strong); overflow: hidden; }
  .fill { display: block; height: 100%; border-radius: 2px; min-width: 1px; transition: width 0.4s ease; }
  .fill.ok { background: var(--ok); }
  .fill.warn { background: var(--warn); }
  .fill.bad { background: var(--bad); }
  .pct { font-size: 10px; text-align: right; font-variant-numeric: tabular-nums; color: var(--faint); }
  .pct.warn { color: var(--warn); }
  .pct.bad { color: var(--bad); }
  @media (prefers-reduced-motion: reduce) { .fill, .urow { transition: none; } }
</style>
