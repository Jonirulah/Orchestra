<script lang="ts">
  import { app } from '../lib/store.svelte.ts';
  import { PRESETS, displayName } from '../lib/model.ts';
  import type { Workspace } from '../lib/model.ts';
  import { currentShape, layoutIdOf } from '../lib/gridlayout.ts';
  import { TAB_DRAG_THRESHOLD, closeNeedsAsk, moveItem, tabDropIndex } from '../lib/tabs.ts';
  import type { CloseImpact } from '../lib/tabs.ts';
  import { hiddenDone, tabMarks } from '../lib/attention.ts';
  import { worstDot } from '../lib/sshdrop.ts';
  import { t } from '../lib/i18n.ts';
  import { ctxmenu } from '../lib/ctxmenu.svelte.ts';
  import { sep } from '../lib/ctxmenu.ts';
  import type { MenuItem } from '../lib/ctxmenu.ts';
  import Icon from './Icon.svelte';
  import SavedWorkspaces from './SavedWorkspaces.svelte';
  import UpdateChip from './UpdateChip.svelte';

  /** Below this content width (the room kept for the window buttons is padding, so it counts) the buttons drop their labels. */
  const NARROW_BAR_PX = 660;
  let pickerOpen = $state(false);
  let editing = $state<string | null>(null);
  let customCols = $state(2);
  let customRows = $state(2);

  const ws = $derived(app.active);
  // Agents waiting per tab and SSH drop dot of the panes in OTHER tabs (attention.ts / sshdrop.ts).
  // A background tab with something to look at is tinted: red if an agent waits there, green if one finished unseen
  // (the active tab shows "finished" on the pane frame instead).
  const marks = $derived(tabMarks(app.workspaces, app.waitingIds, app.unseen));
  const waitPerWs = $derived(Object.fromEntries(Object.entries(marks).map(([id, m]) => [id, m.waiting])) as Record<string, number>);
  // The active tab only counts what no pane frame shows (parked, or behind a maximized pane).
  const donePerWs = (w: Workspace) => (w.id === app.activeId ? hiddenDone(w, app.unseen) : (marks[w.id]?.done ?? 0));
  const sshDotWs = (w: Workspace) => (w.id === app.activeId ? null : worstDot(w.panes.map((p) => app.sshDotOf(p))));

  const layoutId = $derived(layoutIdOf(ws));
  function pick(c: number, r: number) {
    app.setLayout(c, r);
    pickerOpen = false;
  }
  function pickId(id: 'auto' | '1+2') {
    app.setLayoutId(id);
    pickerOpen = false;
  }

  // ---------- closing a tab: asks first when an agent there is working or waiting (tabs.ts) ----------
  // The dialog keeps tab ids only: what would be cut is read live (an agent may finish or start waiting while it is open).
  let closing = $state<{ ids: string[]; keep?: string } | null>(null);
  const closingImpact = $derived<CloseImpact | null>(closing ? app.closeImpactOf(closing.ids) : null);
  const closingName = $derived.by(() => {
    const w = closing && !closing.keep ? app.workspaces.find((x) => x.id === closing!.ids[0]) : undefined;
    return w ? displayName(w.name) : '';
  });
  function askClose(id: string) {
    if (app.workspaces.length <= 1) return;
    if (closeNeedsAsk(app.closeImpactOf([id]), app.settings.confirmClose)) closing = { ids: [id] };
    else app.closeWorkspace(id);
  }
  function askCloseOthers(id: string) {
    const ids = app.workspaces.filter((w) => w.id !== id).map((w) => w.id);
    if (!ids.length) return;
    if (closeNeedsAsk(app.closeImpactOf(ids), app.settings.confirmClose)) closing = { ids, keep: id };
    else app.closeOtherWorkspaces(id);
  }
  function confirmClose() {
    const c = closing;
    closing = null;
    if (!c) return;
    // Only tabs that still exist (one may have been closed meanwhile); "the others" closes whatever else is open now.
    if (c.keep) { if (app.workspaces.some((w) => w.id === c.keep)) app.closeOtherWorkspaces(c.keep); }
    else for (const id of c.ids) if (app.workspaces.some((w) => w.id === id)) app.closeWorkspace(id);
  }

  // ---------- reordering tabs by dragging (pointer events: HTML5 drag is kept for files dropped on Windows) ----------
  let drag = $state<{ id: string; to: number } | null>(null);
  let swallowClick = false;
  const shown = $derived.by(() => {
    if (!drag) return app.workspaces;
    const d = drag;
    return moveItem(app.workspaces, app.workspaces.findIndex((w) => w.id === d.id), d.to);
  });
  function tabPointerDown(id: string, e: PointerEvent) {
    if (e.button !== 0 || editing) return;
    const el = e.currentTarget as HTMLElement;
    const bar = el.closest('.tabs');
    const startX = e.clientX;
    // The other tabs where they are now (the preview moves them; the drop index is measured against the original places).
    const others = [...(bar?.querySelectorAll<HTMLElement>('.tab[data-id]') ?? [])]
      .filter((t) => t.dataset.id !== id)
      .map((t) => { const r = t.getBoundingClientRect(); return { left: r.left, width: r.width }; });
    let started = false;
    const move = (ev: PointerEvent) => {
      if (!started && Math.abs(ev.clientX - startX) < TAB_DRAG_THRESHOLD) return;
      started = true; // listened on window: the preview reorders the tabs under the pointer
      drag = { id, to: tabDropIndex(ev.clientX, others) };
    };
    const end = (commit: boolean) => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', cancel);
      window.removeEventListener('keydown', esc, true);
      const d = drag;
      drag = null;
      const from = app.workspaces.findIndex((w) => w.id === id);
      if (started) {
        swallowClick = true; // the click that follows the drop must not switch tab...
        window.setTimeout(() => (swallowClick = false), 0);
        if (commit && d && d.to === from) app.switchWorkspace(id); // ...but a drag that lands in place was a sloppy click
      }
      if (commit && d && d.to !== from) app.moveWorkspace(d.id, d.to);
    };
    const up = () => end(true);
    const cancel = () => end(false);
    const esc = (ev: KeyboardEvent) => { if (ev.key === 'Escape') { ev.preventDefault(); ev.stopPropagation(); end(false); } };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', cancel);
    window.addEventListener('keydown', esc, true);
  }
  function finishRename(id: string, ev: Event) {
    app.renameWorkspace(id, (ev.target as HTMLInputElement).value);
    editing = null;
  }
  function focusOnMount(el: HTMLInputElement) { el.focus(); el.select(); }
  // A narrow bar (small window with the sidebar open, room kept for the window buttons) shows its buttons as icons only
  // (their tooltips still name them), so the tabs keep their room. Not a container query: that would make the header the
  // containing block of the fixed popups inside it.
  let narrow = $state(false);
  function watchWidth(el: HTMLElement) {
    const ro = new ResizeObserver((entries) => { narrow = (entries[0]?.contentRect.width ?? el.clientWidth) < NARROW_BAR_PX; });
    ro.observe(el);
    return { destroy: () => ro.disconnect() };
  }
  function focusOnMountBtn(el: HTMLButtonElement) { el.focus(); }

  // ---------- tab menu ----------
  function tabMenu(id: string): MenuItem[] {
    const many = app.workspaces.length > 1;
    return [
      { id: 'rename', label: t('topbar.menu.rename'), hint: 'F2', run: () => (editing = id) },
      { id: 'duplicate', label: t('topbar.menu.duplicate'), run: () => app.duplicateWorkspace(id) },
      { id: 'save', label: t('topbar.menu.save'), run: () => openSave(id) },
      sep(),
      { id: 'close', label: t('topbar.menu.close'), danger: true, disabled: !many, run: () => askClose(id) },
      { id: 'closeOthers', label: t('topbar.menu.closeOthers'), danger: true, disabled: !many, run: () => askCloseOthers(id) },
    ];
  }
  function onTabKey(id: string, e: KeyboardEvent) {
    if (e.key === 'F2') { e.preventDefault(); editing = id; }
  }

  // ---------- save workspace ----------
  let savingFor = $state<string | null>(null);
  let saveName = $state('');
  let conflict = $state<string | null>(null);
  function openSave(id: string) {
    const w = app.workspaces.find((x) => x.id === id);
    if (!w) return;
    savingFor = id;
    saveName = displayName(w.name);
    conflict = null;
  }
  function submitSave(overwrite = false) {
    if (!savingFor) return;
    const r = app.saveWorkspace(savingFor, saveName, overwrite);
    if (r.ok) { savingFor = null; return; }
    if (r.reason === 'conflict') conflict = r.existing?.name ?? saveName.trim();
    if (r.reason === 'full') savingFor = null;
  }
</script>

<!-- A press on the bar's empty space starts a window drag, which keeps the focus where it was: a tab being renamed is finished
     here instead (its input commits on blur). -->
<svelte:window onpointerdown={(e) => {
  const el = e.target as HTMLElement;
  if (pickerOpen && !el.closest('.picker-wrap')) pickerOpen = false;
  if (editing && !el.closest('.rename')) document.querySelector<HTMLInputElement>('.top .rename')?.blur();
}} />

<!-- No Windows caption (tauri.conf.json): the bar's own empty space drags the window and a double-click maximizes it
     (Tauri's data-tauri-drag-region: only a direct hit on a marked element; buttons, tabs and inputs never drag). -->
<header class="top" class:owncap={app.ownTitleBar} class:narrow data-tauri-drag-region use:watchWidth>
  <button class="iconbtn" title={t('topbar.sidebarTitle')} onclick={() => app.toggleSidebar()}><Icon name="sidebar" /></button>

  <div class="tabs">
    {#each shown as w (w.id)}
      <div class="tab" class:on={w.id === app.activeId} class:dragging={drag?.id === w.id} class:tintwait={w.id !== app.activeId && !!waitPerWs[w.id]}
        class:tintdone={w.id !== app.activeId && !waitPerWs[w.id] && donePerWs(w) > 0} data-id={w.id}>
        {#if editing === w.id}
          <input class="rename" value={w.name} use:focusOnMount onblur={(e) => finishRename(w.id, e)}
            onkeydown={(e) => { if (e.key === 'Enter') (e.target as HTMLInputElement).blur(); if (e.key === 'Escape') editing = null; }} />
        {:else}
          {@const sd = sshDotWs(w)}
          <button class="tname" onclick={() => { if (!swallowClick) app.switchWorkspace(w.id); }} onpointerdown={(e) => tabPointerDown(w.id, e)} ondblclick={() => (editing = w.id)} title={t('topbar.renameTitle')}
            onkeydown={(e) => onTabKey(w.id, e)} oncontextmenu={(e) => ctxmenu.openFromEvent(e, tabMenu(w.id), e.currentTarget as HTMLElement)}>
            {#if sd}<span class="tdot {sd}" title={sd === 'red' ? t('attention.ssh.dotGaveUp') : t('attention.ssh.dotDown')}><Icon name="unplug" size={10} /></span>{/if}
            {displayName(w.name)}<span class="cnt">{w.panes.length}</span>
            {#if waitPerWs[w.id]}<span class="wcnt" title={t('attention.tab.waiting', { n: waitPerWs[w.id] })}><Icon name="bell" size={10} />{waitPerWs[w.id]}</span>
            {:else if donePerWs(w)}<span class="dcnt" role="img" title={t('attention.tab.done', { n: donePerWs(w) })} aria-label={t('attention.tab.done', { n: donePerWs(w) })}></span>{/if}
          </button>
          {#if app.workspaces.length > 1}
            <button class="iconbtn x" title={t('topbar.closeWorkspaceTitle')} onclick={() => askClose(w.id)}><Icon name="x" size={12} /></button>
          {/if}
        {/if}
      </div>
    {/each}
    <button class="iconbtn" title={t('topbar.newWorkspaceTitle')} onclick={() => app.addWorkspace()}><Icon name="plus" /></button>
    <SavedWorkspaces onsave={() => openSave(app.activeId)} />
  </div>

  <span class="grow" data-tauri-drag-region></span>

  <button class="btn primary newsess" title={t('new.session.buttonTitle')} aria-keyshortcuts="Control+Shift+N" onclick={() => app.openNewSession()}>
    <Icon name="plus" size={13} /> <span class="bt">{t('new.session.button')}</span>
  </button>
  {#if app.instanceName}<span class="inst" data-tauri-drag-region title={t('topbar.instanceTitle', { name: app.instanceName })}>{app.instanceName}</span>{/if}
  <UpdateChip />
  <button class="btn" class:on={app.mcpOpen} aria-pressed={app.mcpOpen} title={t('mcp.view.openTitle')} onclick={() => { app.mcpOpen = !app.mcpOpen; if (app.mcpOpen) app.consumptionOpen = false; }}>
    <Icon name="layers" /> <span class="bt">{t('mcp.view.title')}</span>
  </button>

  <button class="btn" class:on={app.consumptionOpen} aria-pressed={app.consumptionOpen} title={t('consumption.openTitle')} onclick={() => { app.consumptionOpen = !app.consumptionOpen; if (app.consumptionOpen) app.mcpOpen = false; }}>
    <Icon name="bars" /> <span class="bt">{t('consumption.title')}</span>
  </button>

  <div class="picker-wrap">
    <button class="btn" onclick={() => (pickerOpen = !pickerOpen)} title={t('topbar.gridLayoutTitle')}>
      <Icon name="grid" />
      <span class="bt">{#if layoutId === 'auto'}{t('topbar.layout.button', { shape: currentShape(ws) === '1+2' ? '1 + 2' : `${ws.cols.length} × ${ws.rows.length}` })}
      {:else if layoutId === '1+2'}1 + 2 <!-- i18n-ignore: layout symbol -->
      {:else}{ws.cols.length} × {ws.rows.length}{/if}</span>
    </button>
    {#if pickerOpen}
      <div class="picker">
        <div class="presets">
          <button class="preset" class:on={layoutId === 'auto'} onclick={() => pickId('auto')} title={t('topbar.layout.autoTitle')}>
            <span class="mini auto" style:grid-template-columns="repeat(2, 1fr)" style:grid-template-rows="repeat(2, 1fr)">
              {#each Array(4) as _, i (i)}<i></i>{/each}
            </span>
            <span class="lbl">{t('topbar.layout.auto')}</span>
          </button>
          <button class="preset" class:on={layoutId === '1+2'} onclick={() => pickId('1+2')} title={t('topbar.layout.oneTwoTitle')}>
            <span class="mini" style:grid-template-columns="repeat(2, 1fr)" style:grid-template-rows="repeat(2, 1fr)">
              <i style:grid-row="1 / span 2"></i><i></i><i></i>
            </span>
            <span class="lbl">1 + 2</span> <!-- i18n-ignore: layout symbol -->
          </button>
          {#each PRESETS as p (p.id)}
            <button class="preset" class:on={layoutId === p.id} onclick={() => pick(p.cols, p.rows)} title={p.label}>
              <span class="mini" style:grid-template-columns="repeat({p.cols}, 1fr)" style:grid-template-rows="repeat({p.rows}, 1fr)">
                {#each Array(p.cols * p.rows) as _, i (i)}<i></i>{/each}
              </span>
              <span class="lbl">{p.cols} × {p.rows}</span>
            </button>
          {/each}
        </div>
        <div class="custom">
          <span class="hint">{t('topbar.columnsRowsHint')}</span>
          <input type="number" min="1" max="8" bind:value={customCols} />
          <span>×</span>
          <input type="number" min="1" max="8" bind:value={customRows} />
          <button class="btn primary" onclick={() => pick(customCols, customRows)}>{t('topbar.apply')}</button>
        </div>
        <button class="btn ghost" onclick={() => { app.equalize(); pickerOpen = false; }}>{t('topbar.equalize')}</button>
        <div class="hint">{t('topbar.overflowHint')}</div>
      </div>
    {/if}
  </div>
</header>

{#if closing && closingImpact}
  {@const c = closing}
  {@const im = closingImpact}
  <div class="modal-back" role="presentation" onpointerdown={(e) => { if (e.target === e.currentTarget) closing = null; }}
    onkeydown={(e) => { if (e.key === 'Escape') closing = null; }}>
    <div class="modal close-ws" role="alertdialog" aria-modal="true" aria-labelledby="close-ws-title">
      <h2 id="close-ws-title">{c.keep ? t('topbar.close.titleOthers') : t('topbar.close.title', { name: closingName })}</h2>
      <div class="body">
        <p>{t('topbar.close.body')}</p>
        <ul>
          {#if im.working}<li>{t('topbar.close.working', { n: im.working })}</li>{/if}
          {#if im.waiting}<li>{t('topbar.close.waiting', { n: im.waiting })}</li>{/if}
          {#if im.kept}<li>{t('topbar.close.kept', { n: im.kept })}</li>{/if}
          {#if !im.working && !im.waiting && !im.kept}<li>{t('topbar.close.nothingNow')}</li>{/if}
        </ul>
        <p class="hint">{t('topbar.close.hint')}</p>
      </div>
      <div class="foot">
        <button class="btn ghost" use:focusOnMountBtn onclick={() => (closing = null)}>{t('topbar.close.cancel')}</button>
        <button class="btn danger" onclick={confirmClose}>{t('topbar.close.confirm')}</button>
      </div>
    </div>
  </div>
{/if}

{#if savingFor}
  <div class="modal-back" role="presentation" onpointerdown={(e) => { if (e.target === e.currentTarget) savingFor = null; }}
    onkeydown={(e) => { if (e.key === 'Escape') savingFor = null; }}>
    <div class="modal save-ws" role="dialog" aria-modal="true" aria-labelledby="save-ws-title">
      <h2 id="save-ws-title">{t('topbar.save.title')}</h2>
      <div class="body">
        <label class="field"><span>{t('topbar.save.nameLabel')}</span>
          <input bind:value={saveName} use:focusOnMount oninput={() => (conflict = null)} maxlength="60"
            onkeydown={(e) => { if (e.key === 'Enter') submitSave(!!conflict); }} />
        </label>
        {#if conflict}
          <p class="s-msg err" role="alert">{t('topbar.save.conflict', { name: conflict })}</p>
        {/if}
        <p class="hint">{t('topbar.save.hint')}</p>
      </div>
      <div class="foot">
        <button class="btn ghost" onclick={() => (savingFor = null)}>{t('topbar.save.cancel')}</button>
        {#if conflict}
          <button class="btn primary" onclick={() => submitSave(true)}>{t('topbar.save.overwrite')}</button>
        {:else}
          <button class="btn primary" disabled={!saveName.trim()} onclick={() => submitSave()}>{t('topbar.save.submit')}</button>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .save-ws { width: min(440px, 92vw); }
  .close-ws { width: min(440px, 92vw); }
  .close-ws ul { margin: 6px 0 10px; padding-left: 20px; }
  .tabs .tab.dragging { opacity: 0.7; border-style: dashed; border-color: var(--accent); }
  .mini.auto i { background: transparent; border: 1px dashed var(--faint); }
  .preset.on .mini.auto i { background: transparent; border-color: var(--accent); }
  :global(html.glass) .top { background: var(--panel-g); }
  .top { display: flex; align-items: center; gap: 8px; height: 40px; padding: 0 10px; background: var(--panel); border-bottom: 1px solid var(--border); }
  .grow { flex: 1; }
  /* Room for the window buttons (WindowControls.svelte, fixed to the window's corner): 3 × 46 px. */
  .top.owncap { padding-right: 148px; }
  .top.owncap .grow { min-width: 24px; }
  /* A narrow bar (small window with the sidebar open) keeps its buttons whole: icons only (their tooltips still name them),
     so the tabs keep their room. */
  .top > .btn, .picker-wrap > .btn { flex-shrink: 0; white-space: nowrap; }
  .top.narrow .bt { display: none; }
  /* Session usage drawer docked (App.svelte, ≥ 1200 px): the bar ends at the drawer and the buttons sit above the drawer. */
  @media (min-width: 1200px) { :global(.shell.drawer) .top.owncap { padding-right: 10px; } }
  /* A separate instance (QA copy): its name, so it is never mistaken for the real Orchestra. */
  .inst { font: 600 11px/1 ui-monospace, monospace; padding: 4px 7px; border-radius: 6px; color: var(--warn, #f5b942);
    border: 1px solid color-mix(in srgb, var(--warn, #f5b942) 55%, transparent); background: color-mix(in srgb, var(--warn, #f5b942) 12%, transparent);
    white-space: nowrap; max-width: 200px; overflow: hidden; text-overflow: ellipsis; }
  .tabs { display: flex; align-items: center; gap: 3px; min-width: 0; overflow-x: auto; }
  .tab { display: flex; align-items: center; border-radius: 6px; border: 1px solid transparent; }
  .tab.on { background: var(--raise); border-color: var(--border-strong); }
  .tab.tintwait { border-color: color-mix(in srgb, var(--bad) 55%, transparent); background: color-mix(in srgb, var(--bad) 9%, transparent); }
  .tab.tintdone { border-color: color-mix(in srgb, var(--ok) 55%, transparent); background: color-mix(in srgb, var(--ok) 9%, transparent); }
  .dcnt { display: inline-block; width: 7px; height: 7px; margin-left: 6px; border-radius: 50%; background: var(--ok); vertical-align: 1px; }
  .wcnt { display: inline-flex; align-items: center; gap: 2px; margin-left: 5px; padding: 0 5px 0 4px; border-radius: 8px; font-size: 10px; font-weight: 700; line-height: 15px; color: #1a0a0b; background: var(--bad); font-variant-numeric: tabular-nums; }
  .tdot { display: inline-grid; place-items: center; width: 15px; height: 15px; margin-right: 4px; border-radius: 50%; vertical-align: -3px; }
  .tdot.amber { color: var(--warn); background: color-mix(in srgb, var(--warn) 18%, transparent); }
  .tdot.red { color: var(--bad); background: color-mix(in srgb, var(--bad) 18%, transparent); }
  .tname { padding: 5px 4px 5px 11px; color: var(--muted); white-space: nowrap; display: flex; gap: 7px; align-items: center; }
  .tab.on .tname { color: var(--text); }
  .cnt { font-size: 10.5px; background: #2a313b; border-radius: 9px; padding: 0 6px; color: var(--muted); }
  .x { margin-right: 3px; width: 20px; height: 20px; }
  .rename { width: 130px; padding: 3px 7px; margin: 2px; }
  .picker-wrap { position: relative; }
  .picker { position: absolute; right: 0; top: 36px; width: 330px; background: var(--panel); border: 1px solid var(--border-strong); border-radius: 10px; padding: 12px; display: grid; gap: 10px; z-index: 40; box-shadow: 0 18px 60px rgba(0, 0, 0, 0.55); }
  .presets { display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; }
  .preset { display: grid; gap: 6px; justify-items: center; padding: 9px 4px 6px; border-radius: 8px; border: 1px solid var(--border); }
  .preset:hover { border-color: var(--faint); background: var(--raise); }
  .preset.on { border-color: var(--accent); background: var(--accent-soft); }
  .mini { display: grid; gap: 2px; width: 54px; height: 36px; }
  .mini i { background: var(--faint); border-radius: 2px; }
  .preset.on .mini i { background: var(--accent); }
  .lbl { font-size: 11.5px; color: var(--muted); }
  .custom { display: flex; align-items: center; gap: 6px; }
  .custom input { width: 54px; padding: 4px 6px; }
  .custom .hint { margin-right: auto; }
</style>
