<script lang="ts">
  // Minimize, maximize/restore and close at the window's top-right corner (the window has no Windows caption: tauri.conf.json).
  // Fixed to the window, above drawers and dialogs, so they stay reachable whatever is open (as a native caption does). The
  // top bar keeps room for them. Close asks the window to close exactly as Windows' X does (`close()` raises CloseRequested), so
  // main.rs still decides: hide to the tray when terminals are running and the setting says so, otherwise quit. It never
  // destroys the window. `strip`: a full-width draggable strip (start and recovery screens, before the top bar exists).
  import { onMount } from 'svelte';
  import { inTauri } from '../lib/backend.ts';
  import { LABEL_KEY, middleButton } from '../lib/titlebar.ts';
  import type { WindowButton } from '../lib/titlebar.ts';
  import { t } from '../lib/i18n.ts';

  let { strip = false }: { strip?: boolean } = $props();
  let maximized = $state(false);
  const mid = $derived(middleButton(maximized));

  async function win() {
    const { getCurrentWindow } = await import('@tauri-apps/api/window');
    return getCurrentWindow();
  }

  // The icon follows the window however it changed: this button, a double-click on the bar, Aero Snap, Win+Up/Down, the
  // taskbar. Resizes come in bursts while an edge is dragged: one question per frame.
  onMount(() => {
    if (!inTauri) return;
    let gone = false;
    let frame = 0;
    let unlisten: (() => void) | null = null;
    void (async () => {
      const w = await win();
      const sync = async () => { try { const m = await w.isMaximized(); if (!gone) maximized = m; } catch { /* window closing */ } };
      await sync();
      const off = await w.onResized(() => { if (!frame) frame = requestAnimationFrame(() => { frame = 0; void sync(); }); });
      if (gone) off(); else unlisten = off;
    })().catch(() => {});
    return () => { gone = true; if (frame) cancelAnimationFrame(frame); unlisten?.(); };
  });

  function run(op: 'minimize' | 'toggleMaximize' | 'close') {
    if (!inTauri) return; // browser demo: there is no window to act on
    void win().then((w) => w[op]()).catch(() => {});
  }
  const BUTTONS: { op: 'minimize' | 'toggleMaximize' | 'close'; kind: () => WindowButton }[] = [
    { op: 'minimize', kind: () => 'minimize' },
    { op: 'toggleMaximize', kind: () => mid },
    { op: 'close', kind: () => 'close' },
  ];
</script>

<!-- Like Windows' own caption buttons they never take the focus (a click leaves it in the terminal; Alt+Space and Alt+F4
     remain the keyboard way), so they are out of the Tab order too. -->
<div class="caption" class:strip data-tauri-drag-region>
  <div class="wc" role="group" aria-label={t('topbar.window.group')}>
    {#each BUTTONS as b (b.op)}
      {@const k = b.kind()}
      <button type="button" class="wb" class:close={k === 'close'} tabindex="-1" title={t(LABEL_KEY[k])} aria-label={t(LABEL_KEY[k])}
        onmousedown={(e) => e.preventDefault()} onclick={() => run(b.op)}>
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true" shape-rendering="crispEdges">
          {#if k === 'minimize'}<path d="M0 5.5h10" />
          {:else if k === 'maximize'}<rect x="0.5" y="0.5" width="9" height="9" />
          {:else if k === 'restore'}<rect x="0.5" y="2.5" width="7" height="7" /><path d="M2.5 2.5v-2h7v7h-2" />
          {:else}<path d="M0.5 0.5l9 9M9.5 0.5l-9 9" shape-rendering="geometricPrecision" />{/if}
        </svg>
      </button>
    {/each}
  </div>
</div>

<style>
  /* Above drawers and dialogs (z-index 50; the file editor's backdrop 70), below the toast (80), menus and cards. */
  .caption { position: fixed; top: 0; right: 0; height: 40px; z-index: 75; display: flex; justify-content: flex-end; }
  .caption.strip { left: 0; }
  /* A dialog's backdrop covers the top bar: the strip above it still drags the window (instead of dismissing the dialog).
     Dialogs start lower (padding-top: 9vh), so it hides nothing. */
  :global(body:has(.modal-back)) .caption { left: 0; }
  /* Session usage drawer docked (App.svelte, ≥ 1200 px): the top bar ends where the drawer starts, so above the drawer this
     strip is the title bar (draggable, as its own empty space). */
  @media (min-width: 1200px) {
    :global(.shell.drawer) ~ .caption { width: var(--consumption-drawer); background: var(--panel); border-bottom: 1px solid var(--border); box-sizing: border-box; }
    :global(html.glass .shell.drawer) ~ .caption { background: var(--panel-g); }
    :global(body:has(.modal-back) .shell.drawer) ~ .caption { width: auto; left: 0; background: transparent; border-bottom: 0; }
  }
  .wc { display: flex; height: 100%; }
  /* Windows 11 caption buttons: 46 px wide, the bar's full height, flush with the window's edge. */
  .wb { width: 46px; height: 100%; display: grid; place-items: center; color: var(--text); border-radius: 0; }
  .wb svg { fill: none; stroke: currentColor; stroke-width: 1; overflow: visible; }
  .wb:hover { background: color-mix(in srgb, var(--text) 10%, transparent); }
  .wb:active { background: color-mix(in srgb, var(--text) 6%, transparent); color: var(--muted); }
  .wb.close:hover { background: #c42b1c; color: #fff; }
  .wb.close:active { background: #b22a1b; color: color-mix(in srgb, #fff 80%, transparent); }
  @media (forced-colors: active) {
    .wb { color: ButtonText; forced-color-adjust: none; }
    .wb:hover, .wb.close:hover { background: Highlight; color: HighlightText; }
  }
</style>
