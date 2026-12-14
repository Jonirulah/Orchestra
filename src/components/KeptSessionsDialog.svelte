<script lang="ts">
  // "Kept-alive sessions…" on a host (plan F3.4): Orchestra's tmux sessions on that server, which pane shows each one, and for
  // those no pane shows: reattach them in a new pane or end them. The server's data is display only (conversations.ts).
  import { onMount } from 'svelte';
  import { app } from '../lib/store.svelte.ts';
  import { t } from '../lib/i18n.ts';
  import { fmtDate } from '../lib/sftp.ts';
  import type { KeptSession } from '../lib/backend.ts';
  import { titleToName } from '../lib/panename.ts';
  import { unresolvedOf } from '../lib/keptpending.ts';
  import { destinationKey } from '../lib/hostgrants.ts';

  const hostId = app.keptDialog!.hostId;
  const host = app.hosts.find((h) => h.id === hostId)!;
  let rows = $state<KeptSession[] | null>(null);
  let noTmux = $state(false);
  let error = $state('');
  let armed = $state<string | null>(null);
  let armTimer: number | undefined;

  function load() {
    rows = null; error = ''; noTmux = false;
    app.listKept(hostId)
      .then((l) => { rows = l.sessions; noTmux = !l.tmux; })
      .catch((e) => { error = e instanceof Error ? e.message : String(e); rows = []; });
  }
  onMount(load);

  function close() { app.keptDialog = null; }
  function reattach(s: KeptSession) {
    if (app.reattachKept(hostId, s) === 'manual') { app.toast(t('lifecycle.kept.pickAccount')); return; }
    close();
  }
  function show(s: KeptSession) {
    const p = app.keptOwner(hostId, s.name);
    if (!p) return;
    const ws = app.workspaces.find((w) => w.panes.includes(p));
    if (ws) app.switchWorkspace(ws.id);
    if (p.parked) app.unpark(p.id);
    app.focus(p.id);
    close();
  }
  async function end(s: KeptSession) {
    if (armed !== s.name) { armed = s.name; clearTimeout(armTimer); armTimer = window.setTimeout(() => (armed = null), 3000); return; }
    armed = null;
    if (await app.endKept(hostId, s.name)) { app.toast(t('lifecycle.kept.ended', { name: s.name })); load(); }
  }
  const accountName = (id: string | null) => (id ? app.remoteAccountName(id) : '');
  // Sessions Orchestra could not confirm ended (a pane closed, moved on, or its account removed): end again, or forget.
  const unresolved = $derived(unresolvedOf(app.unresolvedKept, hostId));
  const dest = destinationKey(host);
  let retrying = $state<string | null>(null);
  async function retry(name: string) {
    retrying = name;
    try { if (await app.endKept(hostId, name)) { app.toast(t('lifecycle.kept.ended', { name })); load(); } } finally { retrying = null; }
  }
</script>

<svelte:window onkeydown={(e) => { if (e.key === 'Escape') close(); }} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="modal-back" onpointerdown={(e) => { if (e.target === e.currentTarget) close(); }}>
  <div class="modal kept" role="dialog" aria-label={t('lifecycle.kept.title', { host: host.name || host.host })}>
    <h2>{t('lifecycle.kept.title', { host: host.name || host.host })}</h2>
    <div class="body">
      <p class="hint">{t('lifecycle.kept.hint')}</p>
      {#if unresolved.length}
        <section class="unresolved" aria-label={t('lifecycle.kept.unresolvedTitle')}>
          <b>{t('lifecycle.kept.unresolvedTitle')}</b>
          <p class="hint">{t('lifecycle.kept.unresolvedHint')}</p>
          <ul class="list">
            {#each unresolved as u (u.name)}
              <li>
                <div class="txt">
                  <b>{u.title || u.name}</b>
                  <small>
                    <code>{u.name}</code> · {t('lifecycle.kept.unresolvedWhen', { when: fmtDate(u.at / 1000) })} · {u.dest !== dest ? t('lifecycle.kept.unresolvedOtherDest') : u.why === 'unreachable' ? t('lifecycle.kept.unresolvedUnreachable') : t('lifecycle.kept.unresolvedFailed')}
                  </small>
                </div>
                <div class="acts">
                  {#if u.dest === dest}<button class="btn small danger" disabled={retrying !== null} onclick={() => void retry(u.name)}>{t('lifecycle.kept.retry')}</button>{/if}
                  <button class="btn small" title={t('lifecycle.kept.forgetTitle')} onclick={() => app.forgetUnresolved(hostId, u.name)}>{t('lifecycle.kept.forget')}</button>
                </div>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
      {#if rows === null}<p class="hint">{t('lifecycle.kept.loading')}</p>
      {:else if error}<p class="hint bad">{t('lifecycle.kept.failed', { error })}</p>
      {:else if noTmux}<p class="hint">{t('lifecycle.kept.noTmux')}</p>
      {:else if !rows.length}<p class="hint">{t('lifecycle.kept.none')}</p>
      {:else}
        <ul class="list">
          {#each rows as s (s.name)}
            {@const owner = app.keptOwner(hostId, s.name)}
            {@const inTab = owner ? undefined : app.keptInTab(hostId, s.name)}
            <li class:owned={!!owner}>
              <div class="txt">
                <b>{titleToName(s.title ?? undefined) ?? s.name}</b>
                <small>
                  <code>{s.name}</code>{#if s.cwd} · {s.cwd}{/if}{#if s.activity} · {t('lifecycle.kept.activity', { when: fmtDate(s.activity) })}{/if}
                </small>
                <small>
                  {owner ? t('lifecycle.kept.owned', { title: owner.title }) : inTab ? t('lifecycle.kept.inTab', { name: inTab.name }) : t('lifecycle.kept.orphan')}
                  {#if accountName(s.account)} · {t('lifecycle.kept.account', { name: accountName(s.account) })}{:else if s.account} · {t('lifecycle.kept.unknownAccount')}{/if}
                  {#if s.attached} · {t('lifecycle.kept.attached', { n: s.attached })}{/if}
                  {#if !s.ready} · {t('lifecycle.kept.notReady')}{/if}
                </small>
              </div>
              <div class="acts">
                {#if owner}
                  <button class="btn small" onclick={() => show(s)}>{t('lifecycle.kept.show')}</button>
                {:else if inTab}
                  {#if inTab.savedId}<button class="btn small" onclick={() => { app.openSavedWorkspace(inTab.savedId!); close(); }}>{t('lifecycle.kept.openTab')}</button>{/if}
                {:else}
                  <button class="btn small" disabled={!app.settings.remoteClaude || !s.ready || app.keptUnresolved(hostId, s.name)} title={app.keptUnresolved(hostId, s.name) ? t('lifecycle.kept.unresolvedNoReattach') : s.ready ? undefined : t('lifecycle.kept.notReadyTitle')} onclick={() => reattach(s)}>{t('lifecycle.kept.reattach')}</button>
                  <button class="btn small danger" class:armed={armed === s.name} onclick={() => void end(s)}>
                    {armed === s.name ? (s.attached ? t('lifecycle.kept.endAttached') : t('lifecycle.kept.endConfirm')) : t('lifecycle.kept.end')}
                  </button>
                {/if}
              </div>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
    <div class="foot">
      <button class="btn ghost" onclick={load}>{t('lifecycle.kept.refresh')}</button>
      <button class="btn ghost" onclick={close}>{t('lifecycle.picker.close')}</button>
    </div>
  </div>
</div>

<style>
  .kept { width: min(720px, calc(100vw - 32px)); }
  .list { list-style: none; margin: 0; padding: 0; max-height: 55vh; overflow: auto; display: grid; gap: 2px; }
  .list li { display: flex; gap: 10px; align-items: center; padding: 6px 8px; border-radius: 6px; }
  .list li:hover { background: var(--raise); }
  .list li.owned { opacity: 0.75; }
  .txt { display: flex; flex-direction: column; gap: 2px; min-width: 0; flex: 1; }
  .txt b { font-size: 12.5px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .txt small { color: var(--muted); font-size: 11px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .acts { display: flex; gap: 6px; flex: none; }
  .btn.small { padding: 2px 9px; font-size: 11.5px; }
  .btn.danger { color: var(--bad); }
  .btn:disabled { opacity: 0.4; pointer-events: none; }
  .hint.bad { color: var(--bad); }
  .unresolved { border: 1px solid var(--bad); border-radius: 8px; padding: 8px 10px; margin-bottom: 10px; display: grid; gap: 4px; }
  .unresolved > b { font-size: 12px; color: var(--bad); }
</style>
