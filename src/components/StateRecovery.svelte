<script lang="ts">
  // The start stopped on the saved state (damaged, unreadable, from a newer Orchestra) or failed: what happened and the
  // choices (statefile.ts, store.svelte.ts `acceptState`). Nothing is written until the user picks one.
  import { app } from '../lib/store.svelte.ts';
  import { getLocale, t } from '../lib/i18n.ts';
  import { openDataDir, type StateGeneration } from '../lib/backend.ts';

  const b = $derived(app.bootIssue!);
  const p = $derived(b.problem);
  const title = $derived(p.kind === 'missing' ? t('statefile.recovery.titleMissing')
    : p.kind === 'malformed' ? t('statefile.recovery.titleMalformed')
    : p.kind === 'unsupported' ? t('statefile.recovery.titleUnsupported')
    : p.kind === 'unreadable' ? t('statefile.recovery.titleUnreadable')
    : t('statefile.recovery.titleFailed'));
  const body = $derived(p.kind === 'missing' ? t('statefile.recovery.missing')
    : p.kind === 'malformed' ? t('statefile.recovery.malformed')
    : p.kind === 'unsupported' ? t('statefile.recovery.unsupported', { version: p.version })
    : p.kind === 'unreadable' ? t('statefile.recovery.unreadable')
    : t('statefile.recovery.failed'));
  const detail = $derived('detail' in p ? p.detail : '');
  // An empty workspace is the main choice only when the file is damaged or gone; otherwise the file may be fine (it could
  // not be read, needs a newer Orchestra, or the start failed for another reason): trying again comes first.
  const freshFirst = $derived(p.kind === 'malformed' || p.kind === 'missing');

  function when(g: StateGeneration): string {
    return new Date(g.savedAt).toLocaleString(getLocale());
  }
  function size(n: number): string {
    return n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${(n / 1024).toFixed(0)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`; // i18n-ignore: units
  }
  function focusMe(el: HTMLElement) { el.focus(); }
</script>

<div class="modal-back">
  <div class="modal recovery" role="dialog" aria-modal="true" aria-label={t('statefile.recovery.aria')} tabindex="-1" use:focusMe data-testid="state-recovery">
    <h2>{title}</h2>
    <div class="body">
      <p>{body}</p>
      {#if detail}<p class="detail">{t('statefile.recovery.detail', { detail })}</p>{/if}
      {#if b.dataDir}<p class="detail">{t('statefile.recovery.folder', { path: b.dataDir })}</p>{/if}
      {#if p.kind !== 'missing'}<p class="hint">{t('statefile.recovery.kept')}</p>{/if}

      <h3>{t('statefile.recovery.previous')}</h3>
      {#if b.generations.length}
        <ul class="gens">
          {#each b.generations as g (g.folder + g.name)}
            <li>
              <span class="when">{when(g)}</span>
              <span class="what">{g.folder === 'backups' ? t('statefile.recovery.fromBackup') : t('statefile.recovery.fromRecovery')} · {size(g.bytes)}</span>
              <button class="btn" disabled={b.busy} onclick={() => app.recoveryRestore(g)}>{t('statefile.recovery.restore')}</button>
            </li>
          {/each}
        </ul>
        <p class="hint">{t('statefile.recovery.restoreNote')}</p>
      {:else}
        <p class="hint">{t('statefile.recovery.none')}</p>
      {/if}

      {#if b.error}<p class="err" role="alert">{t('statefile.recovery.actionFailed', { error: b.error })}</p>{/if}
    </div>
    <div class="foot">
      <button class="btn ghost" onclick={() => app.recoveryQuit()}>{t('statefile.recovery.quit')}</button>
      <button class="btn ghost" onclick={() => openDataDir()}>{t('statefile.recovery.openFolder')}</button>
      <!-- After fixing the file by hand, closing what held it or updating Orchestra. -->
      <button class="btn" class:primary={!freshFirst} disabled={b.busy} onclick={() => app.recoveryRetry()} data-testid="recovery-retry">{t('statefile.recovery.retry')}</button>
      <button class="btn" class:primary={freshFirst} disabled={b.busy} onclick={() => app.recoveryFresh()} data-testid="recovery-fresh">{t('statefile.recovery.fresh')}</button>
    </div>
  </div>
</div>

<style>
  .recovery { max-width: 640px; }
  .body p { margin: 0 0 8px; line-height: 1.45; }
  h3 { margin: 14px 0 6px; font-size: 13px; }
  .detail { font: 12px 'Cascadia Mono', Consolas, monospace; color: var(--muted); user-select: text; overflow-wrap: anywhere; }
  .gens { list-style: none; margin: 0 0 8px; padding: 0; display: grid; gap: 6px; max-height: 220px; overflow: auto; }
  .gens li { display: grid; grid-template-columns: auto 1fr auto; gap: 10px; align-items: center; padding: 6px 10px; border-radius: 7px; background: var(--panel-2); border: 1px solid var(--border); }
  .when { font-variant-numeric: tabular-nums; }
  .what { color: var(--muted); font-size: 12px; }
  .err { color: var(--bad); font-size: 12px; user-select: text; }
  .foot { flex-wrap: wrap; }
  .btn:disabled { opacity: 0.4; pointer-events: none; }
</style>
