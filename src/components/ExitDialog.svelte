<script lang="ts">
  // Quitting or installing an update (exitguard.ts, store `requestExit`): unsaved editors, busy agents, the final state write.
  import { app } from '../lib/store.svelte.ts';
  import { t, tn } from '../lib/i18n.ts';

  const d = $derived(app.exitDialog!);
  const upd = $derived(d.reason === 'update');

  function focusMe(el: HTMLElement) { el.focus(); }
</script>

<!-- Over everything, the file editor included: it is what this dialog asks about. Capture phase: Escape and Tab never reach the
     editor or a terminal underneath (Tab stays on the dialog's buttons). -->
<svelte:window onkeydowncapture={(e) => {
  if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); app.exitCancel(); return; }
  if (e.key === 'Tab' && !(e.target as HTMLElement | null)?.closest?.('[data-testid="exit-dialog"]')) { e.preventDefault(); e.stopPropagation(); (document.querySelector('[data-testid="exit-dialog"] button') as HTMLElement | null)?.focus(); }
}} />

<div class="modal-back exit-back" role="presentation">
  <div class="modal" role="alertdialog" aria-modal="true" aria-label={t('exit.aria')} tabindex="-1" use:focusMe data-testid="exit-dialog">
    <h2>{upd ? t('exit.title.update') : t('exit.title.quit')}</h2>
    <div class="body">
      {#if d.files.length}
        <p>{tn('exit.files', d.files.length)}</p>
        <ul class="files">{#each d.files as f (f)}<li><code>{f}</code></li>{/each}</ul>
      {/if}
      {#if d.working > 0}
        <p>{tn('exit.working', d.working)}</p>
        <p class="hint">{t('exit.keptNote')}</p>
      {/if}
      {#if d.phase === 'wait'}<p class="hint" role="status">{t('exit.wait')}</p>{/if}
      {#if d.phase === 'saving'}<p class="hint" role="status">{t('exit.saving')}</p>{/if}
      {#if d.phase === 'flushing'}<p class="hint" role="status">{t('exit.flushing')}</p>{/if}
      {#if d.phase === 'failed'}
        <p class="err" role="alert">{t('exit.failed', { error: d.error ?? '' })}</p>
        <p class="hint">{t('exit.failedHint')}</p>
      {/if}
    </div>
    <div class="foot">
      <button class="btn ghost" onclick={() => app.exitCancel()}>{t('exit.cancel')}</button>
      {#if d.phase === 'failed'}
        <button class="btn danger" onclick={() => app.exitAnyway()}>{t('exit.anyway')}</button>
        <button class="btn primary" onclick={() => app.exitRetry()}>{t('exit.retry')}</button>
      {:else if d.phase === 'ask' && d.files.length}
        <button class="btn danger" onclick={() => app.exitDiscard()}>{upd ? t('exit.discard.update') : t('exit.discard.quit')}</button>
        <button class="btn primary" onclick={() => void app.exitSaveAll()}>{upd ? t('exit.saveAll.update') : t('exit.saveAll.quit')}</button>
      {:else if d.phase === 'ask'}
        <button class="btn primary danger" onclick={() => app.exitDiscard()}>{t('exit.go.quit')}</button>
      {/if}
    </div>
  </div>
</div>

<style>
  .exit-back { z-index: 120; }
  .files { margin: 0; padding-left: 18px; display: grid; gap: 3px; max-height: 30vh; overflow: auto; }
  code { font: 12px 'Cascadia Mono', Consolas, monospace; user-select: text; overflow-wrap: anywhere; }
  p { margin: 0; line-height: 1.45; }
  .err { color: var(--bad); user-select: text; }
</style>
