<script lang="ts">
  // Settings → Addons → Second Opinion → Super Intelligence mode: default level, when a consult is required, the risk
  // rules, the per-account default and whether new Claude terminals are started with the hooks.
  import { onMount } from 'svelte';
  import { t, tk } from '../lib/i18n.ts';
  import { app } from '../lib/store.svelte.ts';
  import * as so from '../lib/secondopinionbe.ts';
  import { displayName } from '../lib/model.ts';
  import { SI_DEFAULT_GLOBS, SI_LEVELS, SI_LIMITS, cleanLevel, globsToText, siAgentNames, siExperimentalNames, textToGlobs, type SiLevel } from '../lib/simode.ts';

  /** Which agents the mode works with comes from the capability lookup, never from a sentence about each agent. */
  const agents = siAgentNames();
  const experimental = siExperimentalNames();
  let globsText = $state(globsToText(app.settings.siGlobs));
  /** Is Second Opinion registered in some Claude account? (null = not known yet). */
  let registered = $state<boolean | null>(null);
  onMount(async () => {
    try { registered = (await so.soStatus()).agents.some((a) => a.provider === 'claude' && a.state !== 'off'); } catch { registered = null; }
  });

  const saveGlobs = () => { const g = textToGlobs(globsText); app.patchSettings({ siGlobs: g }); globsText = globsToText(g); };
  const resetGlobs = () => { app.patchSettings({ siGlobs: [...SI_DEFAULT_GLOBS] }); globsText = globsToText(SI_DEFAULT_GLOBS); };
  const num = (v: string, d: number) => { const n = Math.round(Number(v)); return Number.isFinite(n) && n >= 1 ? n : d; };
  const accLevel = (v: string): SiLevel | undefined => cleanLevel(v);
</script>

<div class="si-card" data-testid="addon-si-mode">
  <h4>{t('simode.settings.title')}</h4>
  <p class="hint">{t('simode.settings.hint')}</p>
  <p class="hint" data-testid="si-agents">{t('simode.settings.agents', { agents })}{#if experimental}{' '}{t('simode.settings.agentsExperimental', { agents: experimental })}{/if}</p>
  {#if registered === false && (app.settings.siDefault !== 'off' || app.settings.siHooks)}<p class="s-state bad" role="alert">{t('simode.settings.needsAddon')}</p>{/if}

  <label class="si-row">
    <span><b>{t('simode.settings.default')}</b><small>{t('simode.settings.defaultHint')}</small></span>
    <select value={app.settings.siDefault} data-testid="si-default" onchange={(e) => app.patchSettings({ siDefault: cleanLevel(e.currentTarget.value) ?? 'off' })}>
      {#each SI_LEVELS as l (l)}<option value={l}>{tk(`simode.menu.${l}`)} — {tk(`simode.menuHint.${l}`)}</option>{/each}
    </select>
  </label>
  <p class="hint si-costs">{t('simode.settings.costs')}</p>

  <label class="si-row">
    <span><b>{t('simode.settings.trigger')}</b><small>{t('simode.settings.triggerHint')}</small></span>
    <select value={app.settings.siTrigger} data-testid="si-trigger" onchange={(e) => app.patchSettings({ siTrigger: e.currentTarget.value === 'always' ? 'always' : 'risk' })}>
      <option value="risk">{t('simode.settings.triggerRisk')}</option>
      <option value="always">{t('simode.settings.triggerAlways')}</option>
    </select>
  </label>

  <div class="si-two">
    <label><span>{t('simode.settings.maxLines')}</span>
      <input type="number" min={SI_LIMITS.lines[0]} max={SI_LIMITS.lines[1]} value={app.settings.siMaxLines} onchange={(e) => app.patchSettings({ siMaxLines: num(e.currentTarget.value, app.settings.siMaxLines) })} /></label>
    <label><span>{t('simode.settings.maxFiles')}</span>
      <input type="number" min={SI_LIMITS.files[0]} max={SI_LIMITS.files[1]} value={app.settings.siMaxFiles} onchange={(e) => app.patchSettings({ siMaxFiles: num(e.currentTarget.value, app.settings.siMaxFiles) })} /></label>
  </div>

  <label class="si-globs">
    <span><b>{t('simode.settings.globs')}</b><small>{t('simode.settings.globsHint')}</small></span>
    <textarea rows="6" spellcheck="false" bind:value={globsText} onblur={saveGlobs} data-testid="si-globs"></textarea>
  </label>
  <div><button type="button" class="btn ghost" onclick={resetGlobs}>{t('simode.settings.resetGlobs')}</button></div>

  {#if app.claudeAccounts.length > 1}
    <h5>{t('simode.settings.accounts')}</h5>
    <ul class="si-accounts">
      {#each app.claudeAccounts as a (a.id)}
        <li>
          <span class="cdot" style:background={a.color}></span><b>{displayName(a.name)}</b>
          <select value={cleanLevel(a.si) ?? ''} aria-label={t('simode.settings.accounts')} onchange={(e) => app.setAccountSi(a.id, accLevel(e.currentTarget.value))}>
            <option value="">{t('simode.settings.accountFollow')}</option>
            {#each SI_LEVELS as l (l)}<option value={l}>{tk(`simode.menu.${l}`)}</option>{/each}
          </select>
        </li>
      {/each}
    </ul>
  {/if}

  <label class="si-check">
    <input type="checkbox" checked={app.settings.siHooks} data-testid="si-hooks" onchange={(e) => app.patchSettings({ siHooks: e.currentTarget.checked })} />
    <span><b>{t('simode.settings.hooks')}</b><small>{t('simode.settings.hooksHint')}</small></span>
  </label>
</div>

<style>
  .si-card { border: 1px solid var(--border); border-radius: 10px; padding: 14px 16px; display: grid; gap: 10px; margin-top: 12px; }
  .si-card h4, .si-card h5 { margin: 0; }
  .si-card small { display: block; color: var(--muted); font-size: 11.5px; font-weight: 400; }
  .si-row { display: flex; align-items: center; gap: 12px; justify-content: space-between; }
  .si-row span { min-width: 0; }
  .si-row select { flex: none; max-width: 50%; }
  .si-costs { border-left: 3px solid var(--accent); padding-left: 8px; }
  .si-two { display: flex; gap: 16px; flex-wrap: wrap; }
  .si-two label { display: flex; align-items: center; gap: 8px; font-size: 12.5px; }
  .si-two input { width: 90px; }
  .si-globs { display: grid; gap: 4px; }
  .si-globs textarea { width: 100%; font-family: var(--mono, Consolas, monospace); font-size: 12px; resize: vertical; }
  .si-accounts { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; }
  .si-accounts li { display: flex; align-items: center; gap: 8px; }
  .si-accounts select { margin-left: auto; }
  .cdot { width: 8px; height: 8px; border-radius: 50%; flex: none; }
  .si-check { display: flex; gap: 8px; align-items: flex-start; }
</style>
