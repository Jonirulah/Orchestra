<script lang="ts">
  // Search over past agent sessions (Claude Code, Codex, Antigravity) of every account, from the local index that the
  // backend keeps up to date (history_search.rs). A hit opens, inline, the stretch of the session around it.
  import * as be from '../lib/backend.ts';
  import { t, tk, getLocale } from '../lib/i18n.ts';
  import { snippetParts } from '../lib/historysearch.ts';
  import { requestGen } from '../lib/reqgen.ts';
  import Icon from './Icon.svelte';

  let query = $state('');
  let role = $state<'' | 'user' | 'assistant' | 'tool'>('');
  let hits = $state<be.HistoryHit[]>([]);
  let ms = $state(0);
  let status = $state<be.HistoryStatus | null>(null);
  let searched = $state(false);
  let busy = $state(false);
  let err = $state('');
  /** Hit opened inline: its key and the entries read around it. */
  let openKey = $state('');
  let window_ = $state<be.HistoryRead | null>(null);
  let readErr = $state('');
  /** The stretch being read: an answer for a hit that is no longer the open one is dropped. */
  const reads = requestGen();
  /** Closes the open hit; a read still on its way for it is dropped when it lands. */
  function closeOpen() { openKey = ''; window_ = null; reads.cancel(); }

  const keyOf = (h: be.HistoryHit) => `${h.session}#${h.seq}`;
  const nf = $derived(new Intl.NumberFormat(getLocale() === 'es' ? 'es-ES' : 'en-US'));

  async function refreshStatus() {
    try { status = await be.historyStatus(); } catch { /* keep the last one */ }
  }
  $effect(() => {
    void refreshStatus();
    const id = setInterval(() => void refreshStatus(), 5000);
    return () => clearInterval(id);
  });

  async function run() {
    const q = query.trim();
    if (!q || busy) return;
    busy = true;
    err = '';
    closeOpen();
    try {
      const r = await be.historySearch({ query: q, role: role || undefined, limit: 30 });
      hits = r.hits;
      // A hit opened from the previous list while this search ran belongs to that list: closed with it.
      closeOpen();
      ms = r.ms;
      status = r.status;
      searched = true;
    } catch (e) {
      err = String(e);
      hits = [];
      closeOpen();
    } finally {
      busy = false;
    }
  }

  async function toggle(h: be.HistoryHit) {
    const k = keyOf(h);
    if (openKey === k) { closeOpen(); return; }
    openKey = k;
    window_ = null;
    readErr = '';
    const ticket = reads.next();
    try {
      const w = await be.historyRead(h.session, h.seq, 6, 12);
      if (reads.isCurrent(ticket)) window_ = w;
    } catch (e) {
      if (reads.isCurrent(ticket)) readErr = String(e);
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Enter') { e.preventDefault(); void run(); }
  }
  const roleLabel = (r: string) => tk(`history.role.${r}`);
</script>

<section class="hs" aria-label={t('history.title')}>
  <div class="row">
    <span class="kl">{t('history.title')}</span>
    <span class="st" role="status" aria-live="polite">
      {#if status?.indexing}
        {t('history.indexing', { done: nf.format(status.passDone), total: nf.format(status.passTotal) })}
      {:else if status?.ready}
        {t('history.indexed', { sessions: nf.format(status.sessions), entries: nf.format(status.entries) })}
      {:else}
        {t('history.notReady')}
      {/if}
      {#if status?.error}<span class="bad">· {status.error}</span>{/if}
    </span>
  </div>
  <div class="row">
    <div class="box">
      <Icon name="search" size={13} />
      <input type="search" bind:value={query} onkeydown={onKey} maxlength="500" placeholder={t('history.placeholder')} aria-label={t('history.placeholder')} spellcheck="false" />
    </div>
    <select bind:value={role} aria-label={t('history.roleAria')}>
      <option value="">{t('history.role.all')}</option>
      <option value="user">{t('history.role.user')}</option>
      <option value="assistant">{t('history.role.assistant')}</option>
      <option value="tool">{t('history.role.tool')}</option>
    </select>
    <button class="btn" disabled={busy || !query.trim()} onclick={() => void run()}>{t('history.search')}</button>
  </div>
  <p class="hint">{t('history.hint')}</p>

  {#if err}<div class="bad" role="alert">{err}</div>{/if}
  {#if searched && !err}
    <div class="sum">{hits.length ? t('history.results', { n: hits.length, ms }) : t('history.none')}</div>
    <ul class="hits">
      {#each hits as h (keyOf(h))}
        <li class:open={openKey === keyOf(h)}>
          <button class="hit" aria-expanded={openKey === keyOf(h)} onclick={() => void toggle(h)}>
            <div class="meta">
              <span class="date">{h.date ?? '—'}</span>
              <span class="acc">{h.account}</span>
              {#if h.project}<span class="proj" title={h.project}>{h.project}</span>{/if}
              <span class="role r-{h.role}">{roleLabel(h.role)}{h.tool ? ` · ${h.tool}` : ''}</span>
              {#if h.subagent}<span class="sub">{t('history.subagent')}</span>{/if}
              {#if h.title}<span class="title">{h.title}</span>{/if}
            </div>
            <div class="snip">{#each snippetParts(h.snippet) as p, i (i)}{#if p.hit}<mark>{p.text}</mark>{:else}{p.text}{/if}{/each}</div>
          </button>
          {#if openKey === keyOf(h)}
            <div class="ctx">
              {#if readErr}
                <div class="bad">{readErr}</div>
              {:else if !window_}
                <div class="sum">{t('history.loading')}</div>
              {:else}
                <div class="sid">{t('history.session')}: <code>{h.session}</code></div>
                {#each window_.entries as e (e.seq)}
                  <div class="ent r-{e.role}" class:here={e.seq === h.seq}>
                    <div class="eh">{roleLabel(e.role)}{e.tool ? ` · ${e.tool}` : ''}{e.result ? ` · ${t('history.result')}` : ''} <span class="date">{e.date ?? ''}</span></div>
                    <div class="et">{e.text}</div>
                  </div>
                {/each}
              {/if}
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .hs { background: var(--panel); border: 1px solid var(--border); border-radius: 8px; padding: 12px 14px; display: grid; gap: 8px; align-content: start; min-width: 0; }
  .row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .kl { font-size: 11px; color: var(--muted); text-transform: uppercase; letter-spacing: 0.06em; font-weight: 600; }
  .st { font-size: 11.5px; color: var(--muted); }
  .box { flex: 1; min-width: 220px; display: flex; align-items: center; gap: 6px; border: 1px solid var(--border); border-radius: 6px; padding: 3px 8px; color: var(--muted); background: var(--bg); }
  .box:focus-within { border-color: var(--accent); }
  .box input { flex: 1; min-width: 0; background: transparent; border: 0; outline: 0; color: var(--text); font-size: 12.5px; padding: 2px 0; }
  select { background: var(--bg); color: var(--text); border: 1px solid var(--border); border-radius: 6px; font-size: 12px; padding: 3px 6px; }
  .hint { margin: 0; font-size: 11.5px; color: var(--faint); }
  .sum { font-size: 12px; color: var(--muted); }
  .bad { font-size: 12px; color: var(--bad); }
  .hits { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .hits li { border: 1px solid var(--border); border-radius: 6px; overflow: hidden; }
  .hits li.open { border-color: var(--border-strong); }
  .hit { display: grid; gap: 4px; width: 100%; text-align: left; padding: 7px 10px; background: transparent; color: var(--text); }
  .hit:hover { background: var(--raise); }
  .meta { display: flex; flex-wrap: wrap; gap: 4px 10px; font-size: 11px; color: var(--muted); align-items: baseline; }
  .date { font-variant-numeric: tabular-nums; }
  .acc { color: var(--info); }
  .proj { max-width: 280px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .role { color: var(--text); }
  .r-user .eh, .role.r-user { color: var(--accent); }
  .sub { color: var(--warn); }
  .title { font-style: italic; }
  .snip { font-size: 12.5px; line-height: 1.45; white-space: pre-wrap; word-break: break-word; }
  mark { background: var(--accent-soft); color: var(--accent); border-radius: 2px; padding: 0 1px; }
  .ctx { border-top: 1px solid var(--border); padding: 8px 10px; display: grid; gap: 6px; max-height: 420px; overflow-y: auto; background: var(--bg); }
  .sid { font-size: 11px; color: var(--muted); }
  .sid code { user-select: all; }
  .ent { border-left: 2px solid var(--border); padding-left: 8px; }
  .ent.here { border-left-color: var(--accent); }
  .eh { font-size: 11px; color: var(--muted); }
  .et { font-size: 12px; white-space: pre-wrap; word-break: break-word; max-height: 220px; overflow-y: auto; }
</style>
