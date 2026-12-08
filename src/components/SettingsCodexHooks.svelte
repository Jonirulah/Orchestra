<script lang="ts">
  // codex-x: Orchestra's hooks in Codex terminals (Super Intelligence mode and guard rules). Experimental: built from
  // Codex's documentation and source, not verified against an installed Codex CLI (see src/lib/codexhooks.ts).
  import { onMount } from 'svelte';
  import { t } from '../lib/i18n.ts';
  import { app } from '../lib/store.svelte.ts';
  import { codexDoctorText, codexHooksProblem, codexHooksUsable, type CodexDoctor } from '../lib/codexhooks.ts';
  import { codexHooksDoctor } from '../lib/codexhooksbe.ts';

  let doctor = $state<CodexDoctor | null>(null);
  let checking = $state(false);
  let failed = $state(false);
  const check = async () => {
    checking = true;
    try { doctor = await codexHooksDoctor(); failed = doctor === null; } finally { checking = false; }
  };
  onMount(() => { if (app.settings.codexHooks) void check(); });
  /** The backend answered and found no way to write this install's paths in a hook command. */
  const unsupported = $derived(app.settings.codexHooks && app.codexHooksInfo !== null && !codexHooksUsable(app.codexHooksInfo));
</script>

<div class="cx-card" data-testid="addon-codex-hooks">
  <h4>{t('codexhooks.settings.title')} <span class="cx-tag" data-testid="codex-hooks-experimental">{t('codexhooks.settings.experimental')}</span></h4>
  <p class="hint">{t('codexhooks.settings.hint')}</p>
  <label class="cx-check">
    <input type="checkbox" checked={app.settings.codexHooks} data-testid="codex-hooks" onchange={(e) => app.patchSettings({ codexHooks: e.currentTarget.checked })} />
    <span><b>{t('codexhooks.settings.on')}</b><small>{t('codexhooks.settings.onHint')}</small></span>
  </label>
  {#if app.settings.codexHooks}
    <p class="hint" data-testid="codex-hooks-trust">{t('codexhooks.settings.trust')}</p>
    <p class="hint" data-testid="codex-hooks-limits">{t('codexhooks.settings.limits')}</p>
    {#if unsupported}<p class="s-state bad" role="alert" data-testid="codex-hooks-unsupported">{t('codexhooks.settings.unsupported', { code: codexHooksProblem(app.codexHooksInfo) ?? 'cx-unknown' })}</p>{/if}
    <p class="cx-doctor">
      <button type="button" class="btn" disabled={checking} data-testid="codex-hooks-check" onclick={() => void check()}>{t('codexhooks.settings.check')}</button>
      {#if doctor}<span data-testid="codex-hooks-doctor" data-state={doctor.state}>{codexDoctorText(doctor)}</span>
      {:else if failed}<span>{t('codexhooks.settings.checkFailed')}</span>{/if}
    </p>
  {/if}
</div>

<style>
  .cx-card { border: 1px solid var(--border); border-radius: 10px; padding: 14px 16px; display: grid; gap: 10px; margin-top: 12px; }
  .cx-card h4 { margin: 0; display: flex; align-items: baseline; gap: 8px; flex-wrap: wrap; }
  .cx-tag { font-size: 11px; font-weight: 500; opacity: 0.75; border: 1px solid var(--border); border-radius: 999px; padding: 1px 8px; }
  .cx-check { display: flex; gap: 10px; align-items: flex-start; }
  .cx-check span { display: grid; gap: 2px; }
  .cx-check small { opacity: 0.75; }
  .cx-doctor { display: flex; gap: 10px; align-items: center; margin: 0; flex-wrap: wrap; }
</style>
