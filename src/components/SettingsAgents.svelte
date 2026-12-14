<script lang="ts">
  import { app } from '../lib/store.svelte.ts';
  import { POLICIES } from '../lib/policy.ts';
  import SettingsTags from './SettingsTags.svelte';
  import { LIMITS } from '../lib/settings.ts';
  import { HIBERNATE_CHOICES } from '../lib/lifecycle.ts';
  import { t, tk } from '../lib/i18n.ts';
  import { kindOf } from '../lib/agentkinds.ts';
  import Toggle from './Toggle.svelte';
  import Slider from './Slider.svelte';
  import EnvList from './EnvList.svelte';
  import { CODE_MODE_ENV, codeModeOn } from '../lib/agentenv.ts';
  import { BYPASS_FLAG, SUBAGENTS_CONCURRENT_ENV, SUBAGENTS_MAX, SUBAGENTS_SESSION_ENV, cleanSubagents, subagentsValue } from '../lib/claudelaunch.ts';
  import type { SubagentEnv } from '../lib/claudelaunch.ts';
  import { SOUND_IDS, playSound } from '../lib/sounds.ts';
  import type { SoundId } from '../lib/sounds.ts';

  const s = $derived(app.settings);

  // ▶ skips the anti-spam: it is the user asking for it.
  const preview = (id: SoundId) => playSound(id, s.soundVolume / 100, true);
  const soundRows = $derived([
    { key: 'soundAttention', label: t('settings.agents.soundAttentionLabel'), hint: t('settings.agents.soundAttentionHint') },
    { key: 'soundDone', label: t('settings.agents.soundDoneLabel'), hint: t('settings.agents.soundDoneHint') },
  ] as const);

  // Subagent caps: a shortcut over the global variables list (a single source of truth). Anything that is not an integer ≥ 1 is not saved.
  const subagentRows = $derived([
    { key: SUBAGENTS_CONCURRENT_ENV, label: t('settings.agents.subagentsLabel'), hint: t('settings.agents.subagentsHint') },
    { key: SUBAGENTS_SESSION_ENV, label: t('settings.agents.subagentsSessionLabel'), hint: t('settings.agents.subagentsSessionHint') },
  ] as const);
  let subagentDraft = $state<Partial<Record<SubagentEnv, string>>>({});
  const subagentBad = (key: SubagentEnv) => subagentDraft[key] !== undefined && cleanSubagents(subagentDraft[key] ?? '') === null;
  function commitSubagents(key: SubagentEnv, v: string) {
    if (cleanSubagents(v) === null) { subagentDraft[key] = v; return; }
    delete subagentDraft[key];
    app.setSubagents(key, v);
  }

  // Turning the query on asks for an explicit confirmation (it reads each account's token). Turning it off is immediate.
  let confirming = $state(false);
  function toggleUsageQuery(v: boolean) {
    if (!v) { confirming = false; app.setting('usageQuery', false); return; }
    confirming = !confirming;
  }
  function confirmUsageQuery() {
    confirming = false;
    app.setting('usageQuery', true);
  }

  // Remote Claude sends an account token to servers: turning it on asks for an explicit confirmation too.
  let confirmingRemote = $state(false);
  function toggleRemoteClaude(v: boolean) {
    if (!v) { confirmingRemote = false; app.setting('remoteClaude', false); return; }
    confirmingRemote = !confirmingRemote;
  }

  // Remote rotation sends another account's token to a host when that host's output shows a limit notice: asks first too.
  let confirmingRotate = $state(false);
  function toggleRotateRemote(v: boolean) {
    if (!v) { confirmingRotate = false; app.setting('autoRotateRemote', false); return; }
    confirmingRotate = !confirmingRotate;
  }

  // Auto-compact: latest reason of each running Claude agent, in words.
  const claudeAgents = $derived(app.agents.filter((a) => kindOf(a.agent).autoCompact && !a.remote)); // kinds: the ones that can be compacted (never a remote one)
  function compactWhy(a: (typeof app.agents)[number]): string {
    const r = app.compactReasons[a.paneId] ?? (s.autoCompact ? 'needs-idle-check' : 'disabled');
    const dev = app.compactDev;
    const mins = a.lastRequestAt ? Math.max(0, Math.floor((Date.now() / 1000 - a.lastRequestAt) / 60)) : 0;
    const from = Math.round((dev?.afterMin ?? s.autoCompactAfterMin) * 10) / 10;
    return tk(`settings.agents.reason.${r.replace(/-([a-z])/g, (_m, c: string) => c.toUpperCase())}`, { k: Math.round(a.ctxTokens / 1000), min: dev?.ctxK ?? s.autoCompactCtxK, mins, from });
  }
</script>

<div class="s-row stack">
  <div class="lbl">
    <b>{t('settings.agents.policyLabel')}</b>
    <small>{t('settings.agents.policyHint')}</small>
  </div>
  <div class="s-radios">
    {#each POLICIES as p (p.id)}
      <button type="button" role="radio" aria-checked={s.accountPolicy === p.id} class:on={s.accountPolicy === p.id} onclick={() => app.setPolicy(p.id)}>
        <span class="dot"></span>
        <span class="t"><b>{p.label}</b><small>{p.hint}</small></span>
      </button>
    {/each}
  </div>
</div>

<SettingsTags />

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.agents.autoRotateLabel')}</b>
    <small>{t('settings.agents.autoRotateHint')}</small>
  </div>
  <div class="ctl"><Toggle value={s.autoRotateOnLimit} label={t('settings.agents.autoRotateLabel')} onchange={(v) => app.setting('autoRotateOnLimit', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl"><b>{t('settings.agents.cwdLabel')}</b><small>{t('settings.agents.cwdHint')}</small></div>
  <div class="ctl col">
    <input placeholder={t('settings.agents.cwdPlaceholder')} value={s.agentCwd} oninput={(e) => app.setting('agentCwd', e.currentTarget.value)} spellcheck="false" />
  </div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.agents.codeModeLabel')}</b>
    <small><code>{CODE_MODE_ENV}=1</code> · {t('settings.agents.codeModeHint')}</small>
  </div>
  <div class="ctl"><Toggle value={codeModeOn(s.agentEnv)} label={t('settings.agents.codeModeLabel')} onchange={(v) => app.setCodeMode(v)} /></div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.agents.trustLabel')}</b>
    <small>{t('settings.agents.trustHint')}</small>
  </div>
  <div class="ctl"><Toggle value={s.claudeTrustFolder} label={t('settings.agents.trustLabel')} onchange={(v) => app.setting('claudeTrustFolder', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.agents.bypassLabel')}</b>
    <small><code>{BYPASS_FLAG}</code> · {t('settings.agents.bypassHint')}</small>
  </div>
  <div class="ctl"><Toggle value={s.claudeBypass} label={t('settings.agents.bypassLabel')} onchange={(v) => app.setting('claudeBypass', v)} /></div>
</div>

{#each subagentRows as { key, label, hint } (key)}
  <div class="s-row">
    <div class="lbl">
      <b>{label}</b>
      <small><code>{key}</code> · {hint}</small>
      {#if subagentBad(key)}<small class="bad" role="alert">{t('settings.agents.subagentsInvalid', { max: SUBAGENTS_MAX })}</small>{/if}
    </div>
    <div class="ctl">
      <input class="num" inputmode="numeric" spellcheck="false" aria-label={label} aria-invalid={subagentBad(key)}
        placeholder={t('settings.agents.subagentsPlaceholder')}
        value={subagentDraft[key] ?? subagentsValue(s.agentEnv, key)}
        onchange={(e) => commitSubagents(key, e.currentTarget.value)} />
    </div>
  </div>
{/each}

<div class="s-row stack">
  <div class="lbl">
    <b>{t('settings.agents.envLabel')}</b>
    <small>{t('settings.agents.envHint')}</small>
  </div>
  <EnvList rows={s.agentEnv} label={t('settings.agents.envLabel')} onchange={(rows) => app.setting('agentEnv', rows)} />
</div>

<div class="s-row">
  <div class="lbl"><b>{t('settings.agents.scanLabel')}</b><small>{t('settings.agents.scanHint')}</small></div>
  <div class="ctl"><Slider value={s.scanIntervalSec} min={LIMITS.scanIntervalSec[0]} max={LIMITS.scanIntervalSec[1]} unit=" s" onchange={(v) => app.setting('scanIntervalSec', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl"><b>{t('settings.agents.notifyPermissionLabel')}</b></div>
  <div class="ctl"><Toggle value={s.notifyPermission} label={t('settings.agents.notifyPermissionLabel')} onchange={(v) => app.setting('notifyPermission', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl"><b>{t('settings.agents.notifyDoneLabel')}</b></div>
  <div class="ctl"><Toggle value={s.notifyDone} label={t('settings.agents.notifyDoneLabel')} onchange={(v) => app.setting('notifyDone', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl"><b>{t('settings.agents.flashTaskbarLabel')}</b><small>{t('settings.agents.flashTaskbarHint')}</small></div>
  <div class="ctl"><Toggle value={s.flashTaskbar} label={t('settings.agents.flashTaskbarLabel')} onchange={(v) => app.setting('flashTaskbar', v)} /></div>
</div>

{#each soundRows as { key, label, hint } (key)}
  <div class="s-row">
    <div class="lbl"><b>{label}</b><small>{hint}</small></div>
    <div class="ctl snd">
      <select value={s[key]} aria-label={label} onchange={(e) => app.setting(key, e.currentTarget.value as SoundId)}>
        {#each SOUND_IDS as id (id)}<option value={id}>{tk(`settings.agents.sound.${id}`)}</option>{/each}
      </select>
      <button type="button" class="btn ghost small" disabled={s[key] === 'none' || s.soundVolume === 0} title={t('settings.agents.soundPreview')} aria-label={t('settings.agents.soundPreview')} onclick={() => preview(s[key])}>▶</button>
    </div>
  </div>
{/each}

<div class="s-row">
  <div class="lbl"><b>{t('settings.agents.soundVolumeLabel')}</b></div>
  <div class="ctl"><Slider value={s.soundVolume} min={LIMITS.soundVolume[0]} max={LIMITS.soundVolume[1]} step={5} unit=" %" onchange={(v) => app.setting('soundVolume', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.agents.restoreLabel')}</b>
    <small>{t('settings.agents.restoreHint')}</small>
  </div>
  <div class="ctl"><Toggle value={s.restoreClaudeSessions} label={t('settings.agents.restoreLabel')} onchange={(v) => app.setting('restoreClaudeSessions', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('lifecycle.settings.hibernateLabel')}</b>
    <small>{t('lifecycle.settings.hibernateHint')}</small>
  </div>
  <div class="ctl">
    <select value={s.hibernateMinutes} aria-label={t('lifecycle.settings.hibernateLabel')} onchange={(e) => app.setting('hibernateMinutes', Number(e.currentTarget.value))}>
      {#each HIBERNATE_CHOICES as m (m)}<option value={m}>{m === 0 ? t('lifecycle.settings.off') : t('lifecycle.settings.minutes', { n: m })}</option>{/each}
    </select>
  </div>
</div>

{#if s.hibernateMinutes > 0}
  <div class="s-row">
    <div class="lbl">
      <b>{t('lifecycle.settings.spareChildrenLabel')}</b>
      <small>{t('lifecycle.settings.spareChildrenHint')}</small>
    </div>
    <div class="ctl"><Toggle value={s.hibernateSpareChildren} label={t('lifecycle.settings.spareChildrenLabel')} onchange={(v) => app.setting('hibernateSpareChildren', v)} /></div>
  </div>
{/if}

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.agents.captureLabel')}</b>
    <small>{t('settings.agents.captureHint')}</small>
  </div>
  <div class="ctl"><Toggle value={s.captureUsage} label={t('settings.agents.captureLabel')} onchange={(v) => app.setting('captureUsage', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.agents.quotaLabel')}</b>
    <small>{t('settings.agents.quotaHint')}</small>
  </div>
  <div class="ctl"><Toggle value={s.notifyQuota} label={t('settings.agents.quotaLabel')} onchange={(v) => app.setting('notifyQuota', v)} /></div>
</div>

<h4 class="uq-head">{t('settings.usage.title')}</h4>
<div class="s-row">
  <div class="lbl">
    <b>{t('settings.usage.toggleLabel')}</b>
    <small>{t('settings.usage.toggleHint')}</small>
  </div>
  <div class="ctl"><Toggle value={s.usageQuery} label={t('settings.usage.toggleLabel')} onchange={toggleUsageQuery} /></div>
</div>

{#if confirming}
  <div class="s-row stack">
    <div class="lbl">
      <b>{t('settings.usage.confirmTitle')}</b>
      <small>{t('settings.usage.confirmBody')}</small>
    </div>
    <div class="uq-acts">
      <button class="btn primary" onclick={confirmUsageQuery}>{t('settings.usage.confirmSecond')}</button>
      <button class="btn ghost" onclick={() => (confirming = false)}>{t('settings.usage.cancel')}</button>
    </div>
  </div>
{/if}

{#if s.usageQuery}
  <div class="s-row">
    <div class="lbl"><b>{t('settings.usage.intervalLabel')}</b><small>{t('settings.usage.intervalHint')}</small></div>
    <div class="ctl"><Slider value={s.usageQueryMin} min={LIMITS.usageQueryMin[0]} max={LIMITS.usageQueryMin[1]} unit=" min" onchange={(v) => app.setting('usageQueryMin', v)} /></div>
  </div>
  <div class="s-row">
    <div class="lbl"><b>{t('settings.usage.renewLabel')}</b><small>{t('settings.usage.renewHint')}</small></div>
    <div class="ctl"><Toggle value={s.usageRenew} label={t('settings.usage.renewLabel')} onchange={(v) => app.setting('usageRenew', v)} /></div>
  </div>
{/if}

<h4 class="uq-head">{t('settings.agents.remoteTitle')}</h4>
<div class="s-row">
  <div class="lbl">
    <b>{t('settings.agents.remoteLabel')}</b>
    <small>{t('settings.agents.remoteHint')}</small>
  </div>
  <div class="ctl"><Toggle value={s.remoteClaude} label={t('settings.agents.remoteLabel')} onchange={toggleRemoteClaude} /></div>
</div>

{#if confirmingRemote}
  <div class="s-row stack">
    <div class="lbl">
      <b>{t('settings.agents.remoteConfirmTitle')}</b>
      <small>{t('settings.agents.remoteConfirmBody')}</small>
      <small>{t('settings.agents.remoteConfirmClick')}</small>
    </div>
    <div class="uq-acts">
      <button class="btn primary" onclick={() => { confirmingRemote = false; app.setting('remoteClaude', true); }}>{t('settings.agents.remoteConfirm')}</button>
      <button class="btn ghost" onclick={() => (confirmingRemote = false)}>{t('settings.usage.cancel')}</button>
    </div>
  </div>
{/if}

{#if s.remoteClaude}
  <div class="s-row">
    <div class="lbl">
      <b>{t('settings.agents.hostClickLabel')}</b>
      <small>{t('settings.agents.hostClickHint')}</small>
    </div>
    <div class="ctl"><Toggle value={s.hostClickClaude} label={t('settings.agents.hostClickLabel')} onchange={(v) => app.setting('hostClickClaude', v)} /></div>
  </div>
  <div class="s-row">
    <div class="lbl">
      <b>{t('settings.agents.rotateRemoteLabel')}</b>
      <small>{s.autoRotateOnLimit ? t('settings.agents.rotateRemoteHint') : t('settings.agents.rotateRemoteHintOff')}</small>
    </div>
    <div class="ctl"><Toggle value={s.autoRotateRemote} label={t('settings.agents.rotateRemoteLabel')} onchange={toggleRotateRemote} /></div>
  </div>
  {#if confirmingRotate}
    <div class="s-row stack">
      <div class="lbl">
        <b>{t('settings.agents.rotateRemoteConfirmTitle')}</b>
        <small>{t('settings.agents.rotateRemoteConfirmBody')}</small>
      </div>
      <div class="uq-acts">
        <button class="btn primary" onclick={() => { confirmingRotate = false; app.setting('autoRotateRemote', true); }}>{t('settings.agents.remoteConfirm')}</button>
        <button class="btn ghost" onclick={() => (confirmingRotate = false)}>{t('settings.usage.cancel')}</button>
      </div>
    </div>
  {/if}
  <div class="s-row">
    <div class="lbl">
      <b>{t('remote.session.settings.envLabel')}</b>
      <small>{t('remote.session.settings.envHint')}</small>
    </div>
    <div class="ctl"><Toggle value={s.remoteAgentEnv} label={t('remote.session.settings.envLabel')} onchange={(v) => app.setting('remoteAgentEnv', v)} /></div>
  </div>
{/if}

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.agents.cacheLabel')}</b>
    <small>{t('settings.agents.cacheHint', { red: s.cacheWarnMin, amber: s.cacheWarnMin * 4 })}</small>
  </div>
  <div class="ctl"><Slider value={s.cacheWarnMin} min={LIMITS.cacheWarnMin[0]} max={LIMITS.cacheWarnMin[1]} unit=" min" onchange={(v) => app.setting('cacheWarnMin', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl"><b>{t('settings.agents.cardLabel')}</b><small>{t('settings.agents.cardHint')}</small></div>
  <div class="ctl"><Toggle value={s.agentCard} label={t('settings.agents.cardLabel')} onchange={(v) => app.setting('agentCard', v)} /></div>
</div>

{#if s.agentCard}
  <div class="s-row">
    <div class="lbl"><b>{t('settings.agents.cardDelayLabel')}</b><small>{t('settings.agents.cardDelayHint')}</small></div>
    <div class="ctl"><Slider value={s.agentCardDelayMs} min={LIMITS.agentCardDelayMs[0]} max={LIMITS.agentCardDelayMs[1]} step={100} unit=" ms" onchange={(v) => app.setting('agentCardDelayMs', v)} /></div>
  </div>
{/if}

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.agents.autoCompactLabel')} <span class="hint">{t('settings.agents.experimental')}</span></b>
    <small>{@html t('settings.agents.autoCompactHint', { after: s.autoCompactAfterMin })}</small>
  </div>
  <div class="ctl"><Toggle value={s.autoCompact} label={t('settings.agents.autoCompactLabel')} onchange={(v) => app.setting('autoCompact', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl"><b>{t('settings.agents.ctxLabel')}</b><small>{t('settings.agents.ctxHint')}</small></div>
  <div class="ctl"><Slider value={s.autoCompactCtxK} min={LIMITS.autoCompactCtxK[0]} max={LIMITS.autoCompactCtxK[1]} step={10} unit=" k" onchange={(v) => app.setting('autoCompactCtxK', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl"><b>{t('settings.agents.afterLabel')}</b><small>{t('settings.agents.afterHint')}</small></div>
  <div class="ctl"><Slider value={s.autoCompactAfterMin} min={LIMITS.autoCompactAfterMin[0]} max={LIMITS.autoCompactAfterMin[1]} unit=" min" onchange={(v) => app.setting('autoCompactAfterMin', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl"><b>{t('settings.agents.idleLabel')}</b><small>{t('settings.agents.idleHint')}</small></div>
  <div class="ctl"><Slider value={s.autoCompactUserIdleMin} min={LIMITS.autoCompactUserIdleMin[0]} max={LIMITS.autoCompactUserIdleMin[1]} unit=" min" onchange={(v) => app.setting('autoCompactUserIdleMin', v)} /></div>
</div>

<div class="s-row stack">
  <div class="lbl">
    <b>{t('settings.agents.howLabel')}</b>
    <small>{t('settings.agents.howBody')}</small>
    {#if app.compactDev}<small class="dev-ov">{t('settings.agents.devOverride', { v: JSON.stringify(app.compactDev) })}</small>{/if}
  </div>
</div>

<div class="s-row stack">
  <div class="lbl">
    <b>{t('settings.agents.statusLabel')}</b>
    <small>{t('settings.agents.statusHint')}</small>
  </div>
  {#if claudeAgents.length}
    <ul class="hint compact-log">
      {#each claudeAgents as a (a.paneId)}
        <li><b>{app.paneById(a.paneId)?.title ?? a.title ?? a.paneId}</b>: {compactWhy(a)}</li>
      {/each}
    </ul>
  {:else}
    <span class="hint">{t('settings.agents.statusEmpty')}</span>
  {/if}
</div>

<div class="s-row stack">
  <div class="lbl">
    <b>{t('settings.agents.recentLabel')}</b>
    <small>{t('settings.agents.recentHint')}</small>
  </div>
  {#if app.compactLog.length}
    <ul class="hint compact-log">
      {#each app.compactLog as e (e.at)}
        <li>{t('settings.agents.compactLogLine', { time: new Date(e.at).toLocaleTimeString(), title: e.title, k: Math.round(e.ctxTokens / 1000) })}</li>
      {/each}
    </ul>
  {:else}
    <span class="hint">{t('settings.agents.recentEmpty')}</span>
  {/if}
</div>

<style>
  .snd select { width: 200px; }
  .num { width: 140px; }
  .num[aria-invalid='true'] { border-color: var(--bad); }
  small.bad { color: var(--bad); }
  .compact-log { margin: 0; padding-left: 16px; display: grid; gap: 2px; }
  .uq-acts { display: flex; gap: 8px; }
  .dev-ov { color: var(--warn, #d9a441); }
  .uq-head { margin: 18px 0 0; font-size: 12px; font-weight: 600; color: var(--muted); text-transform: uppercase; letter-spacing: 0.04em; }
</style>
