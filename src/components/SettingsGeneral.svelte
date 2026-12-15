<script lang="ts">
  import { app } from '../lib/store.svelte.ts';
  import { ACCOUNT_COLORS, PRESETS } from '../lib/model.ts';
  import { t } from '../lib/i18n.ts';
  import type { LanguageSetting } from '../lib/i18n.ts';
  import Seg from './Seg.svelte';
  import Toggle from './Toggle.svelte';
  import Icon from './Icon.svelte';
  import Slider from './Slider.svelte';
  import { LIMITS } from '../lib/settings.ts';
  import type { WindowEffect } from '../lib/settings.ts';
  import SettingsStatusBar from './SettingsStatusBar.svelte';
  import SettingsUpdates from './SettingsUpdates.svelte';
  import SettingsSidebar from './SettingsSidebar.svelte';

  const s = $derived(app.settings);
  // Layouts a new tab can start with (gridlayout.ts LAYOUT_IDS): Automatic, 1+2 and the uniform presets.
  const LAYOUT_OPTIONS: { id: string; label: string }[] = [
    { id: 'auto', label: t('settings.general.layoutAuto') },
    { id: '1+2', label: t('settings.general.layoutOneTwo') },
    ...PRESETS.map((p) => ({ id: p.id, label: p.label })),
  ];
  // Language names are written in their own language (so they are recognized even if the UI is in another one).
  const LANG_OPTIONS: { id: LanguageSetting; label: string }[] = [
    { id: 'en', label: t('settings.general.languageEn') },
    { id: 'es', label: t('settings.general.languageEs') },
    { id: 'system', label: t('settings.general.languageSystem') },
  ];
  const EFFECT_LABEL: Record<WindowEffect, string> = {
    none: t('settings.general.effectNone'),
    acrylic: t('settings.general.effectAcrylic'),
    mica: t('settings.general.effectMica'),
  };
  const EFFECT_OPTIONS: { id: WindowEffect; label: string }[] = (['none', 'acrylic', 'mica'] as const).map((id) => ({ id, label: EFFECT_LABEL[id] }));
  // Mica requested but the window ended up with something else (Windows 10): say so instead of failing silently.
  const fallback = $derived(s.windowOpacity < 100 && s.windowEffect === 'mica' && app.windowEffectApplied !== null && app.windowEffectApplied !== 'mica'
    ? app.windowEffectApplied : null);
</script>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.general.languageLabel')}</b>
    <small>{t('settings.general.languageHint')}</small>
  </div>
  <div class="ctl">
    <Seg value={s.language} options={LANG_OPTIONS} onchange={(v) => app.setting('language', v)} />
  </div>
</div>

<!-- Automatic updates (own component: SettingsUpdates.svelte) -->
<SettingsUpdates />

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.general.closeLabel')}</b>
    <small>{t('settings.general.closeHint')}</small>
  </div>
  <div class="ctl">
    <Seg value={s.closeToTray ? 'tray' : 'quit'} options={[{ id: 'tray', label: t('settings.general.closeHide') }, { id: 'quit', label: t('settings.general.closeQuit') }]}
      onchange={(v) => app.setting('closeToTray', v === 'tray')} />
  </div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.general.titleBarLabel')}</b>
    <small>{t('settings.general.titleBarHint')}</small>
  </div>
  <div class="ctl"><Toggle value={s.systemTitleBar} label={t('settings.general.titleBarLabel')} onchange={(v) => app.setting('systemTitleBar', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.general.confirmLabel')}</b>
    <small>{t('settings.general.confirmHint')}</small>
  </div>
  <div class="ctl"><Toggle value={s.confirmClose} label={t('settings.general.confirmLabel')} onchange={(v) => app.setting('confirmClose', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.general.autosaveLabel')}</b>
    <small>{t('settings.general.autosaveHint')}</small>
  </div>
  <div class="ctl"><Toggle value={s.autosaveTabs} label={t('settings.general.autosaveLabel')} onchange={(v) => app.setting('autosaveTabs', v)} /></div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.general.layoutLabel')}</b>
    <small>{t('settings.general.layoutHint')}</small>
  </div>
  <div class="ctl">
    <select value={s.defaultLayout} aria-label={t('settings.general.layoutLabel')} onchange={(e) => app.setting('defaultLayout', e.currentTarget.value)}>
      {#each LAYOUT_OPTIONS as o (o.id)}<option value={o.id}>{o.label}</option>{/each}
    </select>
  </div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.general.accentLabel')}</b>
    <small>{t('settings.general.accentHint')}</small>
  </div>
  <div class="ctl">
    <div class="s-swatches">
      {#each ACCOUNT_COLORS as c (c)}
        <button type="button" class="sw" class:on={s.accent === c} style:background={c} title={c} aria-label={t('settings.general.accentAria', { color: c })} onclick={() => app.setting('accent', c)}>
          {#if s.accent === c}<Icon name="check" size={13} />{/if}
        </button>
      {/each}
    </div>
  </div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.general.opacityLabel')}</b>
    <small>{t('settings.general.opacityHint')}</small>
  </div>
  <div class="ctl">
    <Slider value={s.windowOpacity} min={LIMITS.windowOpacity[0]} max={LIMITS.windowOpacity[1]} step={5} unit="%" onchange={(v) => app.setting('windowOpacity', v)} />
  </div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('settings.general.effectLabel')}</b>
    <small>{t('settings.general.effectHint')}</small>
    {#if fallback}<small class="note">{t('settings.general.effectFallback', { effect: EFFECT_LABEL[fallback] })}</small>
    {:else if s.windowEffect !== 'none' && s.windowOpacity >= 100}<small class="note">{t('settings.general.effectNeedsOpacity')}</small>{/if}
  </div>
  <div class="ctl">
    <Seg value={s.windowEffect} options={EFFECT_OPTIONS} onchange={(v) => app.setting('windowEffect', v)} />
  </div>
</div>

<!-- Bottom status bar (own component: SettingsStatusBar.svelte) -->
<SettingsStatusBar />

<!-- Sidebar sections and quota footer (own component: SettingsSidebar.svelte) -->
<SettingsSidebar />

<style>
  .note { color: var(--warn); }
</style>
