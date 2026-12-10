<script lang="ts">
  // «Sidebar sections» card of Settings → General: show / hide and order the sidebar sections, the quota footer and two presets.
  import { app } from '../lib/store.svelte.ts';
  import { t, tk } from '../lib/i18n.ts';
  import { UNHIDEABLE, applySidebarPreset, canMoveSection, moveSection, setSectionHidden, sidebarPresetOf } from '../lib/sidebarlayout.ts';
  import type { SidebarPreset, SidebarSection } from '../lib/sidebarlayout.ts';
  import Toggle from './Toggle.svelte';
  import Seg from './Seg.svelte';
  import Icon from './Icon.svelte';

  const l = $derived(app.settings.sidebarLayout);
  const name = (id: SidebarSection) => tk(`sidebar.layout.section.${id}`);
  const preset = $derived(sidebarPresetOf(l));
  const PRESETS: { id: SidebarPreset; label: string }[] = [
    { id: 'default', label: t('sidebar.layout.presetDefault') },
    { id: 'servers', label: t('sidebar.layout.presetServers') },
  ];
  function move(id: SidebarSection, dir: -1 | 1) {
    app.setSidebarLayout(moveSection(l, id, dir));
    const key = `${id}:${dir < 0 ? 'up' : 'down'}`;
    // The button is repainted in another row: focus goes back to it so the keyboard can carry on (as in the status bar card).
    queueMicrotask(() => queueMicrotask(() => (document.querySelector(`[data-sbl="${key}"]:not(:disabled)`) as HTMLElement | null)?.focus()));
  }
</script>

<div class="s-row stack" id="sidebar-layout-settings">
  <div class="lbl">
    <b>{t('sidebar.layout.label')}</b>
    <small>{t('sidebar.layout.hint')}</small>
  </div>
  <ul class="items">
    {#each l.order as id (id)}
      {@const fixed = UNHIDEABLE.includes(id)}
      {@const on = !l.hidden.includes(id)}
      <li class:off={!on}>
        <label>
          <input type="checkbox" checked={on} disabled={fixed} aria-label={t('sidebar.layout.show', { section: name(id) })}
            onchange={(e) => app.setSidebarLayout(setSectionHidden(l, id, !e.currentTarget.checked))} />
          <span>{name(id)}</span>
          {#if fixed}<small class="note">{t('sidebar.layout.backgroundNote')}</small>{/if}
        </label>
        <span class="mv">
          <button type="button" class="iconbtn flip" data-sbl="{id}:up" disabled={!canMoveSection(l, id, -1)} title={t('sidebar.layout.up', { section: name(id) })} aria-label={t('sidebar.layout.up', { section: name(id) })} onclick={() => move(id, -1)}><Icon name="down" size={13} /></button>
          <button type="button" class="iconbtn" data-sbl="{id}:down" disabled={!canMoveSection(l, id, 1)} title={t('sidebar.layout.down', { section: name(id) })} aria-label={t('sidebar.layout.down', { section: name(id) })} onclick={() => move(id, 1)}><Icon name="down" size={13} /></button>
        </span>
      </li>
    {/each}
  </ul>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('sidebar.layout.usageLabel')}</b>
    <small>{t('sidebar.layout.usageHint')}</small>
  </div>
  <div class="ctl"><Toggle value={l.usageBox} label={t('sidebar.layout.usageLabel')} onchange={(v) => app.setSidebarLayout({ ...l, usageBox: v })} /></div>
</div>

<div class="s-row">
  <div class="lbl">
    <b>{t('sidebar.layout.presetLabel')}</b>
    <small>{t('sidebar.layout.presetHint')}</small>
  </div>
  <div class="ctl">
    <Seg value={(preset ?? '') as SidebarPreset} options={PRESETS} onchange={(v) => app.setSidebarLayout(applySidebarPreset(l, v as SidebarPreset))} />
  </div>
</div>

<style>
  .items { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; }
  li { display: flex; align-items: center; justify-content: space-between; padding: 3px 6px; border-radius: 5px; }
  li:hover { background: var(--raise); }
  li.off span { color: var(--muted); }
  label { display: inline-flex; align-items: center; gap: 9px; cursor: pointer; min-width: 0; }
  input:disabled { cursor: default; }
  .note { color: var(--faint); font-size: 11px; }
  .mv { display: inline-flex; gap: 2px; flex: none; }
  .mv button:disabled { opacity: 0.3; cursor: default; }
  .flip :global(svg) { transform: rotate(180deg); }
</style>
