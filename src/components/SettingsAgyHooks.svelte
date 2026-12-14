<script lang="ts">
  // Settings → Addons → Antigravity: Orchestra hooks. Per Antigravity account: is Orchestra's plugin in its config
  // home, what "Install" writes and where, "Remove", and what the hooks do there (what was not proven live says so).
  import { onMount } from 'svelte';
  import { t, tk } from '../lib/i18n.ts';
  import { app } from '../lib/store.svelte.ts';
  import { displayName } from '../lib/model.ts';
  import { SI_LEVELS, cleanLevel } from '../lib/simode.ts';
  import { agyFeatures, agyInstalled, agyRow, type AgyAction } from '../lib/agyhooks.ts';

  /** Account whose button was pressed and has not answered yet. */
  let busy = $state<string | null>(null);
  /** Update or Remove pressed on an account whose plugin files the user edited: asked once more before anything is touched. */
  let asking = $state<{ id: string; act: AgyAction } | null>(null);
  onMount(() => { void app.refreshAgyHooks(); });

  const press = async (id: string, act: AgyAction, edited: string[] | undefined, confirmed = false) => {
    if (edited?.length && !confirmed) { asking = { id, act }; return; }
    asking = null;
    busy = id;
    try { await app.setAgyHooks(id, act !== 'remove', confirmed); } finally { busy = null; }
  };
  const features = $derived(agyFeatures(app.agyInfo?.caps));
</script>

{#if app.agyAccounts.length}
  <div class="ah-card" data-testid="addon-agy-hooks">
    <h4>{t('agyhooks.title')}</h4>
    <p class="hint">{t('agyhooks.hint')}</p>

    <ul class="ah-accounts">
      {#each app.agyAccounts as a (a.id)}
        {@const st = app.agyHooks[a.id]}
        {@const row = agyRow(st)}
        <li data-testid="agy-hooks-row" data-state={st?.state ?? 'checking'}>
          <div class="ah-head">
            <span class="cdot" style:background={a.color}></span><b>{displayName(a.name)}</b>
            <span class="ah-state {row.tone}" data-testid="agy-hooks-state">{tk(row.label)}</span>
            <span class="ah-actions">
              {#each row.actions as act (act)}
                <button type="button" class="btn {act === 'remove' ? 'ghost' : 'primary'}" disabled={busy === a.id} data-testid="agy-hooks-{act}" onclick={() => void press(a.id, act, row.edited)}>{tk(`agyhooks.${act}`)}</button>
              {/each}
            </span>
          </div>
          {#if row.edited}<small class="ah-edited warn" data-testid="agy-hooks-edited">{t('agyhooks.edited', { files: row.edited.join(', ') })}</small>{/if}
          {#if asking?.id === a.id && row.edited}
            <div class="ah-confirm" data-testid="agy-hooks-confirm">
              <small>{t(asking.act === 'remove' ? 'agyhooks.confirm.remove' : 'agyhooks.confirm.update', { files: row.edited.join(', ') })}</small>
              <button type="button" class="btn primary" disabled={busy === a.id} data-testid="agy-hooks-confirm-yes" onclick={() => asking && void press(a.id, asking.act, row.edited, true)}>{t('agyhooks.confirm.yes')}</button>
              <button type="button" class="btn ghost" onclick={() => (asking = null)}>{t('agyhooks.confirm.no')}</button>
            </div>
          {/if}
          {#if st?.dir}<small class="ah-what" data-testid="agy-hooks-what">{t('agyhooks.what', { files: st.files.join(', '), dir: st.dir })}</small>{/if}
          {#if agyInstalled(st)}
            <label class="ah-level">
              <span>{t('agyhooks.level')}</span>
              <select value={cleanLevel(a.si) ?? ''} onchange={(e) => app.setAccountSi(a.id, cleanLevel(e.currentTarget.value))}>
                <option value="">{t('simode.settings.accountFollow')}</option>
                {#each SI_LEVELS as l (l)}<option value={l}>{tk(`simode.menu.${l}`)}</option>{/each}
              </select>
            </label>
          {/if}
        </li>
      {/each}
    </ul>
    <p class="hint">{t('agyhooks.restart')}</p>

    <h5>{t('agyhooks.caps.title')}</h5>
    <ul class="ah-caps" data-testid="agy-hooks-caps">
      {#each features as f (f.id)}
        <li data-experimental={f.experimental}>
          <span>{tk(f.label)}</span>
          <small class={f.experimental ? 'warn' : 'ok'}>{t(f.experimental ? 'agyhooks.caps.experimental' : 'agyhooks.caps.live')}</small>
        </li>
      {/each}
    </ul>
    <p class="hint">{t('agyhooks.caps.receipts')}</p>
  </div>
{/if}

<style>
  .ah-card { border: 1px solid var(--border); border-radius: 10px; padding: 14px 16px; display: grid; gap: 10px; margin-top: 12px; }
  .ah-card h4, .ah-card h5 { margin: 0; }
  .ah-accounts, .ah-caps { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .ah-accounts li { display: grid; gap: 4px; }
  .ah-head { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .ah-state { font-size: 12px; color: var(--muted); min-width: 0; }
  .ah-state.ok, .ah-caps small.ok { color: var(--ok); }
  .ah-state.warn, .ah-caps small.warn { color: var(--warn); }
  .ah-actions { margin-left: auto; display: flex; gap: 6px; flex: none; }
  .ah-edited { font-size: 12px; color: var(--warn); }
  .ah-confirm { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .ah-what { color: var(--muted); font-size: 11.5px; overflow-wrap: anywhere; user-select: text; }
  .ah-level { display: flex; align-items: center; gap: 8px; font-size: 12.5px; }
  .ah-level select { margin-left: auto; }
  .ah-caps { gap: 3px; font-size: 12.5px; }
  .ah-caps li { display: flex; gap: 10px; justify-content: space-between; align-items: baseline; }
  .ah-caps small { flex: none; font-size: 11.5px; }
  .cdot { width: 8px; height: 8px; border-radius: 50%; flex: none; }
</style>
