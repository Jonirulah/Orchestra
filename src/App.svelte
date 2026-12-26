<script lang="ts">
  import { onMount } from 'svelte';
  import { app } from './lib/store.svelte.ts';
  import { blockNativeMenu, isEditableTarget, isReloadKey } from './lib/reloadguard.ts';
  import Sidebar from './components/Sidebar.svelte';
  import TopBar from './components/TopBar.svelte';
  import Grid from './components/Grid.svelte';
  import StatusBar from './components/StatusBar.svelte';
  import PaneMetricsHost from './components/PaneMetricsHost.svelte';
  import HostDialog from './components/HostDialog.svelte';
  import HostImport from './components/HostImport.svelte';
  import NewSessionDialog from './components/NewSessionDialog.svelte';
  import ConversationPicker from './components/ConversationPicker.svelte';
  import KeptSessionsDialog from './components/KeptSessionsDialog.svelte';
  import AccountDialog from './components/AccountDialog.svelte';
  import Palette from './components/Palette.svelte';
  import SettingsDialog from './components/SettingsDialog.svelte';
  import ConfirmHostKey from './components/ConfirmHostKey.svelte';
  import McpApproval from './components/McpApproval.svelte';
  import SshPrompt from './components/SshPrompt.svelte';
  import ContextMenu from './components/ContextMenu.svelte';
  import McpView from './components/McpView.svelte';
  import SubagentDrawer from './components/SubagentDrawer.svelte';
  import ConsultDrawer from './components/ConsultDrawer.svelte';
  import FilesDrawer from './components/FilesDrawer.svelte';
  import PortForwards from './components/PortForwards.svelte';
  import ConsumptionView from './components/ConsumptionView.svelte';
  import ConsumptionSession from './components/ConsumptionSession.svelte';
  import StateRecovery from './components/StateRecovery.svelte';
  import WindowControls from './components/WindowControls.svelte';
  import { resetBlocked } from './lib/compositorreset.ts';
  import ExitDialog from './components/ExitDialog.svelte';
  import * as be from './lib/backend.ts';
  import { t } from './lib/i18n.ts';

  // A start that throws never leaves the boot text up forever: the recovery screen says what failed (statefile.ts).
  onMount(() => { app.init().catch((e) => app.bootFailed(e)); });
  // Orchestra's own title bar: drawers start below it (--caption-h in app.css) and the top bar keeps room for the buttons.
  $effect(() => { document.documentElement.classList.toggle('owntitle', app.ownTitleBar); });
  // A press on a drag region starts a window drag, and Tauri's drag script prevents the press: the focus would stay in a field
  // that commits on blur (a tab or pane being renamed, a Files drawer name). It leaves the field here, as a press elsewhere does.
  function onDragRegionPress(e: PointerEvent) {
    const el = e.target as HTMLElement | null;
    if (e.button !== 0 || !el?.hasAttribute?.('data-tauri-drag-region')) return;
    const a = document.activeElement as HTMLElement | null;
    if (a && a !== document.body && isEditableTarget(a)) a.blur();
  }
  onMount(() => {
    window.addEventListener('pointerdown', onDragRegionPress, true);
    return () => window.removeEventListener('pointerdown', onDragRegionPress, true);
  });

  // WebView2's compositor reset (compositor_reset.rs): not while something would be lost with the focus; Rust asks again.
  onMount(() => {
    let held = false;
    const press = (e: PointerEvent) => { held = e.type === 'pointerdown'; };
    const evs = ['pointerdown', 'pointerup', 'pointercancel', 'dragend'] as const;
    for (const k of evs) window.addEventListener(k, press as EventListener, true);
    const off = be.onCompositorResetDue(() => { if (!resetBlocked(document.activeElement, !!document.querySelector('[role="menu"]'), held)) be.compositorReset(); });
    return () => { for (const k of evs) window.removeEventListener(k, press as EventListener, true); void off.then((f) => f()); };
  });

  // The window's close and the tray's Quit (lifecycle.rs) come here first: unsaved editors and the final state write are settled
  // before Orchestra quits. Up before the store is ready: the boot and recovery screens have nothing to save, so they quit at once.
  onMount(() => {
    const off = be.onExitRequest((serial, reason) => {
      be.exitAck(serial);
      if (!app.ready) { be.appQuit(); return; }
      void app.requestExit(reason);
    });
    void off.then(() => be.exitListening());
    return () => { void off.then((f) => f()); };
  });

  // Nothing reloads or navigates the page: that would drop every terminal view at once (reloadguard.ts). Capture phase for the
  // keys (only preventDefault: xterm still gets Ctrl+R / F5 and sends them to the program); bubble phase for the menu and drops,
  // so Orchestra's own menus and drop targets go first.
  function onGuardKey(e: KeyboardEvent) { if (isReloadKey(e)) e.preventDefault(); }
  function onGuardMenu(e: MouseEvent) {
    const editable = isEditableTarget(e.target as HTMLElement | null);
    if (blockNativeMenu({ defaultPrevented: e.defaultPrevented, editable, shiftKey: e.shiftKey, dev: import.meta.env.DEV })) e.preventDefault();
  }
  function onGuardDrag(e: DragEvent) {
    if (e.defaultPrevented) return; // a pane, the files drawer or a list took it
    if (isEditableTarget(e.target as HTMLElement | null)) return; // text dragged into a field: the browser handles it
    e.preventDefault(); // otherwise WebView2 opens the dropped file in place of the app
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'none';
  }
  onMount(() => {
    window.addEventListener('keydown', onGuardKey, true);
    window.addEventListener('contextmenu', onGuardMenu);
    window.addEventListener('dragover', onGuardDrag);
    window.addEventListener('drop', onGuardDrag);
    return () => {
      window.removeEventListener('keydown', onGuardKey, true);
      window.removeEventListener('contextmenu', onGuardMenu);
      window.removeEventListener('dragover', onGuardDrag);
      window.removeEventListener('drop', onGuardDrag);
    };
  });

  function startResize(ev: PointerEvent) {
    ev.preventDefault();
    const el = ev.currentTarget as HTMLElement;
    el.setPointerCapture(ev.pointerId);
    const move = (e: PointerEvent) => { app.settings.sidebarWidth = Math.max(210, Math.min(520, e.clientX)); };
    const up = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up); app.persist(); };
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up);
  }
</script>

<!-- Inside a terminal the shortcuts are handled by xterm (attachCustomKeyEventHandler); here only the rest. -->
<svelte:window onkeydown={(e) => {
  if ((e.target as HTMLElement)?.closest?.('.xterm')) return;
  if (app.ready && app.handleShortcut(e)) e.preventDefault();
}} />

{#if app.ready}
  <!-- Outside the language key: a remount would drop its server references and lingers (panemetrics.ts). -->
  {#if app.settings.paneMetrics}<PaneMetricsHost />{/if}
  <!-- Changing the language remounts the whole UI (the xterms live outside, in terminals.ts, and PaneView detaches/reattaches them). -->
  {#key app.settings.language}
  <div class="shell" class:drawer={!!(app.consumptionPane || app.consumptionPath)} style:grid-template-columns={app.settings.sidebarOpen && !app.mcpFold ? `${app.settings.sidebarWidth}px 5px 1fr` : '1fr'}>
    {#if app.settings.sidebarOpen && !app.mcpFold}
      <Sidebar />
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="rz" onpointerdown={startResize}></div>
    {/if}
    <main>
      <TopBar />
      <div class="area">
        {#key app.activeId}<Grid />{/key}
        <!-- MCP and Usage are layers over the same area: only one opens at a time (TopBar closes the other). -->
        {#if app.mcpOpen}<McpView />{:else if app.consumptionOpen}<ConsumptionView />{/if}
      </div>
    </main>
    {#if app.settings.statusBar}<StatusBar />{/if}
  </div>
  {#if app.hostDialog}<HostDialog />{/if}
  {#if app.hostImport}<HostImport />{/if}
  <!-- Re-mounted with what it was opened for; a host preset that is gone closes it (newsession.ts never retargets it). -->
  {#if app.newSession && (!app.newSession.preset.place || app.hosts.some((h) => h.id === app.newSession?.preset.place))}{#key app.newSession}<NewSessionDialog />{/key}{/if}
  {#if app.conversationPicker && app.paneById(app.conversationPicker.paneId)}<ConversationPicker />{/if}
  {#if app.keptDialog && app.hosts.some((h) => h.id === app.keptDialog?.hostId)}<KeptSessionsDialog />{/if}
  {#if app.settingsOpen}<SettingsDialog />{/if}
  {#if app.accountDialog}<AccountDialog />{/if}
  {#if app.paletteOpen}<Palette />{/if}
  {#if app.hostKeyPrompt}<ConfirmHostKey />{/if}
  {#if app.mcpApprovals.length}<McpApproval />{/if}
  {#if app.sshPrompts.length}<SshPrompt />{/if}
  <ContextMenu />
  <SubagentDrawer />
  <ConsultDrawer />
  <FilesDrawer />
  <PortForwards />
  <ConsumptionSession />
  <!-- After the drawers: with the session usage drawer docked it spans the drawer's width (TopBar.svelte keeps room otherwise). -->
  {#if app.ownTitleBar}<WindowControls />{/if}
  {#if app.exitDialog}<ExitDialog />{/if}
  {#if app.toastMsg}<div class="toast">{app.toastMsg}</div>{/if}
  <!-- A state write failed: it stays dirty and is retried (persistence.ts); the user sees it until a write succeeds. -->
  {#if app.saveError}
    <div class="save-error" role="alert" data-testid="save-error">
      <span>{t('statefile.save.failed', { error: app.saveError })}</span>
      <button class="btn" onclick={() => app.retrySave()}>{t('statefile.save.retry')}</button>
    </div>
  {/if}
  {/key}
{:else if app.bootIssue}
  <StateRecovery />
  <!-- Before the top bar exists (the saved state needs a choice, or starting) the window can still be moved and closed. -->
  {#if app.ownTitleBar}<WindowControls strip />{/if}
{:else}
  <div class="boot">Orchestra…</div>
  {#if app.ownTitleBar}<WindowControls strip />{/if}
{/if}

<style>
  .shell { display: grid; height: 100%; grid-template-rows: minmax(0, 1fr) auto; }
  /* Session usage drawer open: the panes area shrinks instead of being covered (the header of the
     terminal being watched stays whole). Below 1200 px the drawer goes back on top (otherwise the terminal would be left at ~100 px). */
  :global(:root) { --consumption-drawer: min(560px, 100vw); }
  @media (min-width: 1200px) {
    :global(:root) { --consumption-drawer: clamp(380px, 40vw, 560px); }
    .shell.drawer { padding-right: var(--consumption-drawer); }
  }
  main { display: flex; flex-direction: column; min-width: 0; min-height: 0; height: 100%; }
  .area { position: relative; flex: 1; min-height: 0; display: flex; flex-direction: column; }
  .rz { cursor: col-resize; background: transparent; margin-left: -3px; }
  :global(html.glass) .rz:not(:hover) { background: var(--bg-g); }
  .rz:hover { background: color-mix(in srgb, var(--accent) 40%, transparent); }
  .boot { height: 100%; display: grid; place-items: center; color: var(--muted); }
  .save-error {
    position: fixed; top: calc(var(--caption-h) + 10px); left: 50%; transform: translateX(-50%); z-index: 90; display: flex; gap: 12px; align-items: center;
    max-width: 80vw; padding: 8px 12px; border-radius: 8px; background: var(--raise); border: 1px solid var(--bad);
    box-shadow: 0 10px 40px rgba(0, 0, 0, 0.5); font-size: 12px; user-select: text;
  }
</style>
