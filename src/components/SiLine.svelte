<script lang="ts">
  // Two-line indicator of a pane in Super Intelligence mode: the usual status on top ("working", "running shell",
  // "consulting …") and the mode line under it (level, why it fired, consults, state). It floats over the terminal, as
  // the "consulting …" tab does: it takes no height, so the terminal is never resized.
  import { app } from '../lib/store.svelte.ts';
  import type { Pane } from '../lib/model.ts';
  import { t } from '../lib/i18n.ts';
  import { agentStatusText, consultText } from '../lib/agentstatus.ts';
  import { ctxmenu } from '../lib/ctxmenu.svelte.ts';
  import Icon from './Icon.svelte';

  let { pane }: { pane: Pane } = $props();

  const ag = $derived(app.agentOf(pane.id));
  const line = $derived(app.siLineOf(pane));
  const consulting = $derived(ag ? consultText(ag) : null);
  /** Line 1: what the agent is doing right now, as the header and the agent tree say it. */
  const status = $derived(ag ? [agentStatusText(ag), ag.status === 'busy' && ag.current && !ag.current.startsWith('Second Opinion:') ? ag.current : ''].filter(Boolean).join(' · ') : '');
</script>

{#if line}
  <div class="si" data-testid="si-indicator">
    {#if ag && consulting}
      <button class="l1 consult" class:open={app.consultView?.paneId === pane.id} title={`${consulting}
${t('agents.live.openTitle')}`} onclick={() => ag && app.openConsult(ag)}><Icon name="bot" size={11} /><span>{consulting}</span></button>
    {:else if status}
      <div class="l1" title={status}><Icon name="bolt" size={11} /><span>{status}</span></div>
    {/if}
    <button class="l2 {line.tone}" title={line.title} aria-label={line.text} onclick={(e) => ctxmenu.openBelow(e.currentTarget, app.siMenuFor(pane))}>
      <b>{line.badge}</b>{#if line.reason}<i class="why">{line.reason}</i>{/if}<span>{line.counts}</span>{#if line.state}<i class="st">{line.state}</i>{/if}{#if line.note}<i class="note">{line.note}</i>{/if}{#if line.quota}<i class="q">{line.quota}</i>{/if}
    </button>
  </div>
{/if}

<style>
  .si { position: absolute; top: 0; right: 10px; z-index: 3; max-width: calc(100% - 20px); display: flex; flex-direction: column; align-items: stretch; background: var(--panel); border: 1px solid var(--border); border-top: none; border-radius: 0 0 7px 7px; box-shadow: 0 2px 6px rgba(0, 0, 0, 0.3); overflow: hidden; }
  .l1, .l2 { display: flex; align-items: center; gap: 6px; height: 19px; padding: 0 9px; margin: 0; font: inherit; font-size: 10.5px; line-height: 1; white-space: nowrap; overflow: hidden; background: none; border: none; text-align: left; min-width: 0; }
  .l1 { color: var(--muted, #9aa4b2); }
  .l1 span, .l2 span { overflow: hidden; text-overflow: ellipsis; min-width: 0; }
  button.l1 { color: var(--accent); cursor: pointer; }
  button.l1:hover, button.l1.open { color: var(--text); }
  .l2 { border-top: 1px solid var(--border); color: var(--muted, #9aa4b2); cursor: pointer; }
  .l2:hover { background: color-mix(in srgb, var(--accent) 10%, transparent); }
  .l2 b { color: var(--accent); font-weight: 700; letter-spacing: 0.03em; flex: none; }
  .l2 i { font-style: normal; flex: none; }
  .l2 .why { color: var(--text); }
  .l2 .st { padding: 1px 6px; border-radius: 8px; background: color-mix(in srgb, var(--border) 70%, transparent); }
  .l2.warn .st { color: #1a1305; background: var(--warn, #f5b942); font-weight: 600; }
  .l2.ok .st { color: var(--ok, #8fcf7a); }
  .l2 .note { font-style: italic; }
  .l2 .q { color: var(--warn, #f5b942); }
</style>
