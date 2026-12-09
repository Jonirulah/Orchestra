<script lang="ts">
  // "Same subscription as…" on a Claude account card (folder or token-only): links accounts that are one plan, so they share
  // quota and limit mark and rotation never moves between them (subgroups.ts).
  import { app } from '../lib/store.svelte.ts';
  import { displayName } from '../lib/model.ts';
  import { t } from '../lib/i18n.ts';

  let { id, value }: { id: string; value?: string } = $props();
  const others = $derived([...app.claudeAccounts, ...app.sshOnlyAccounts].filter((a) => a.id !== id));
  const mates = $derived(app.groupOf(id).filter((x) => x !== id).map((x) => others.find((a) => a.id === x)?.name).filter((n): n is string => !!n).map(displayName));
</script>

{#if others.length}
  <div class="sameas">
    <span>{t('settings.accounts.sameAsLabel')}</span>
    <select value={value ?? ''} aria-label={t('settings.accounts.sameAsLabel')} title={t('settings.accounts.sameAsHint')}
      onchange={(e) => app.setSameAs(id, e.currentTarget.value || undefined)}>
      <option value="">{t('settings.accounts.sameAsNone')}</option>
      {#each others as a (a.id)}<option value={a.id}>{displayName(a.name)}</option>{/each}
    </select>
    {#if mates.length}<small>{t('settings.accounts.sameAsGroup', { names: mates.join(', ') })}</small>{/if}
  </div>
{/if}

<style>
  .sameas { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; font-size: 12px; color: var(--dim); margin: 6px 0; }
  .sameas select { max-width: 220px; }
  .sameas small { color: var(--faint); }
</style>
