<script lang="ts">
  // The saved conversations of a Claude pane's folder, here or on its server (plan F3.5): open one in this pane or in a new
  // pane next to it. A conversation another pane has open can't be opened again (two Claudes on one transcript).
  import { onMount } from 'svelte';
  import { app } from '../lib/store.svelte.ts';
  import { t } from '../lib/i18n.ts';
  import { conversationPlace, conversationTitle, filterConversations } from '../lib/conversations.ts';
  import { fmtDate } from '../lib/sftp.ts';
  import type { ConversationRow } from '../lib/backend.ts';

  const paneId = app.conversationPicker!.paneId;
  const pane = app.paneById(paneId)!;
  const host = pane.remote ? app.hosts.find((h) => h.id === pane.ref) : undefined;
  const folder = app.pickerFolder(pane);
  let rows = $state<ConversationRow[] | null>(null);
  let missing = $state(false);
  let error = $state('');
  let query = $state('');
  let ask = $state<string | null>(null);
  let input = $state<HTMLInputElement>();
  const shown = $derived(rows ? filterConversations(rows, query) : []);
  const here = $derived(app.conversationOf(pane));
  const elsewhere = $derived(app.conversationsOpenElsewhere(pane));

  onMount(() => {
    input?.focus();
    app.listConversations(paneId)
      .then((l) => { rows = l.conversations; missing = l.missingFolder; })
      .catch((e) => { error = e instanceof Error ? e.message : String(e); rows = []; });
  });

  function close() { app.conversationPicker = null; }
  async function open(c: ConversationRow, where: 'here' | 'new', force = false) {
    const r = await app.openConversation(paneId, c.id, where, force);
    if (r === 'busy') { ask = c.id; return; }
    if (r === 'open') { app.toast(t('lifecycle.picker.taken')); return; }
    close();
  }
</script>

<svelte:window onkeydown={(e) => { if (e.key === 'Escape') close(); }} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="modal-back" onpointerdown={(e) => { if (e.target === e.currentTarget) close(); }}>
  <div class="modal picker" role="dialog" aria-label={t('lifecycle.picker.title', { folder })}>
    <h2>{t('lifecycle.picker.title', { folder })}{#if host} <small>{t('lifecycle.picker.onHost', { host: host.name || host.host })}</small>{/if}</h2>
    <div class="body">
      <input bind:this={input} bind:value={query} placeholder={t('lifecycle.picker.filter')} spellcheck="false" />
      {#if rows === null}<p class="hint">{t('lifecycle.picker.loading')}</p>
      {:else if error}<p class="hint bad">{t('lifecycle.picker.failed', { error })}</p>
      {:else if missing}<p class="hint">{t('lifecycle.picker.missingFolder')}</p>
      {:else if !rows.length}<p class="hint">{t('lifecycle.picker.empty')}</p>
      {:else if !shown.length}<p class="hint">{t('lifecycle.picker.noMatch')}</p>
      {:else}
        <ul class="list">
          {#each shown as c (c.id)}
            {@const place = conversationPlace(c.id, here, elsewhere)}
            <li class:cur={place === 'here'}>
              <div class="txt">
                <b>{conversationTitle(c) ?? t('lifecycle.picker.untitled')}</b>
                <small>
                  {#if c.modified}{fmtDate(Math.floor(c.modified / 1000))} · {/if}<code>{c.id.slice(0, 8)}</code>
                  {#if place === 'here'} · {t('lifecycle.picker.current')}{:else if place === 'other'} · {t('lifecycle.picker.elsewhere')}{/if}
                </small>
                {#if c.firstPrompt && c.firstPrompt !== conversationTitle(c)}<small class="prompt">{c.firstPrompt}</small>{/if}
                {#if ask === c.id}
                  <span class="ask">{t('lifecycle.picker.busy')} <button class="btn small" onclick={() => void open(c, 'here', true)}>{t('lifecycle.picker.busyGo')}</button></span>
                {/if}
              </div>
              <div class="acts">
                <button class="btn small" disabled={place !== 'free'} onclick={() => void open(c, 'here')}>{t('lifecycle.picker.openHere')}</button>
                <button class="btn small" disabled={place !== 'free'} onclick={() => void open(c, 'new')}>{t('lifecycle.picker.openNew')}</button>
              </div>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
    <div class="foot"><button class="btn ghost" onclick={close}>{t('lifecycle.picker.close')}</button></div>
  </div>
</div>

<style>
  .picker { width: min(720px, calc(100vw - 32px)); }
  h2 small { color: var(--muted); font-weight: 400; font-size: 12px; }
  .list { list-style: none; margin: 0; padding: 0; max-height: 55vh; overflow: auto; display: grid; gap: 2px; }
  .list li { display: flex; gap: 10px; align-items: center; padding: 6px 8px; border-radius: 6px; }
  .list li:hover { background: var(--raise); }
  .list li.cur { background: color-mix(in srgb, var(--accent) 12%, transparent); }
  .txt { display: flex; flex-direction: column; gap: 2px; min-width: 0; flex: 1; }
  .txt b { font-size: 12.5px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .txt small { color: var(--muted); font-size: 11px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .txt .prompt { font-style: italic; }
  .ask { font-size: 11.5px; color: var(--warn); display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  .acts { display: flex; gap: 6px; flex: none; }
  .btn.small { padding: 2px 9px; font-size: 11.5px; }
  .btn:disabled { opacity: 0.4; pointer-events: none; }
  .hint.bad { color: var(--bad); }
</style>
