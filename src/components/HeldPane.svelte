<script lang="ts">
  // A pane restored but not launched (model.ts `HeldReason`): its host or account is gone, its conversation is open in another
  // pane, or it came from an imported backup. It keeps its data (a saved tab never loses it); here the user starts it, opens it
  // as a plain SSH pane, goes to where its conversation is open, or removes it.
  import { app } from '../lib/store.svelte.ts';
  import type { Pane } from '../lib/model.ts';
  import { t, tk } from '../lib/i18n.ts';
  import Icon from './Icon.svelte';

  let { pane, maximized = false }: { pane: Pane; maximized?: boolean } = $props();

  const reason = $derived(pane.held ?? 'imported');
  const host = $derived(pane.ref ? app.hostById(pane.ref) : undefined);
  const hostName = $derived(host ? host.name || host.host : '');
  const account = $derived(pane.remote ? app.remoteAccountName(pane.remote.accountId) : pane.kind === 'agent' ? (app.accountById(pane.ref)?.name ?? '') : '');
</script>

<section class="held" style:grid-column={maximized ? '1 / -1' : `${pane.col + 1} / span ${pane.colSpan}`}
  style:grid-row={maximized ? '1 / -1' : `${pane.row + 1} / span ${pane.rowSpan}`} aria-label={pane.title}>
  <header><Icon name={pane.icon} size={13} /><b>{pane.title}</b></header>
  <div class="body">
    <p>{tk(`pane.held.why.${reason}`, { host: hostName, account })}</p>
    {#if reason === 'imported' && pane.remote}
      <p class="note">{t('pane.held.importedToken', { host: hostName, account })}</p>
    {/if}
    <div class="acts">
      {#if reason === 'elsewhere'}
        <button class="btn primary" onclick={() => app.heldGoTo(pane.id)}><Icon name="right" size={13} /> {t('pane.held.goTo')}</button>
        <button class="btn" onclick={() => app.heldNewConversation(pane.id)}>{t('pane.held.newConversation')}</button>
      {:else}
        <button class="btn primary" onclick={() => app.startHeld(pane.id)}>{reason === 'imported' ? t('pane.held.start') : t('pane.held.retry')}</button>
      {/if}
      {#if pane.remote && host && reason !== 'elsewhere'}
        <button class="btn" onclick={() => app.heldAsShell(pane.id)}>{t('pane.held.asShell')}</button>
      {/if}
      <button class="btn ghost" onclick={() => app.requestClosePane(pane.id)}>{t('pane.held.remove')}</button>
    </div>
  </div>
</section>

<style>
  .held { display: flex; flex-direction: column; min-width: 0; min-height: 0; margin: 3px; background: var(--bg); border: 1px dashed var(--border-strong); border-radius: var(--radius); overflow: hidden; }
  header { display: flex; align-items: center; gap: 6px; padding: 6px 10px; color: var(--muted); border-bottom: 1px solid var(--border); font-size: 12px; }
  header b { color: var(--text); font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .body { display: grid; gap: 10px; align-content: center; justify-items: start; padding: 16px 18px; flex: 1; overflow: auto; }
  p { margin: 0; color: var(--text); font-size: 12.5px; line-height: 1.45; max-width: 52ch; }
  .note { color: var(--muted); font-size: 11.5px; }
  .acts { display: flex; flex-wrap: wrap; gap: 6px; }
</style>
