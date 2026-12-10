<script lang="ts">
  // Import hosts: from ~/.ssh/config (a checkbox per host, into a folder) or from a hosts file (JSON). The logic is pure
  // (hostimport.ts); this only shows the rows and applies the ticked ones.
  import { app } from '../lib/store.svelte.ts';
  import { t, tk } from '../lib/i18n.ts';
  import { configRows, importConfig, parseHostsFile } from '../lib/hostimport.ts';
  import type { HostsFilePlan } from '../lib/hostimport.ts';
  import { folderOrder } from '../lib/hostview.ts';
  import { MAX_BACKUP_BYTES } from '../lib/backup.ts';
  import type { Host } from '../lib/model.ts';

  const mode = $derived(app.hostImport!);
  const close = () => (app.hostImport = null);
  const plainHosts = () => $state.snapshot(app.hosts) as Host[];

  // ---------- ~/.ssh/config ----------
  let folder = $state(t('hostimport.defaultFolder'));
  const rows = $derived(configRows(app.sshConfig, app.hosts, folder));
  // Already-saved ones start unticked; the user can still tick them (a copy is added).
  let picked = $state<Set<string>>(new Set(configRows(app.sshConfig, app.hosts).filter((r) => !r.saved && r.host).map((r) => r.alias)));
  const togglePick = (alias: string) => { const s = new Set(picked); if (s.has(alias)) s.delete(alias); else s.add(alias); picked = s; };
  const importable = $derived(rows.filter((r) => r.host));
  function doConfig() {
    app.addImportedHosts(importConfig(app.sshConfig, new Set(importable.filter((r) => picked.has(r.alias)).map((r) => r.alias)), folder));
    close();
  }

  // ---------- hosts file ----------
  let plan = $state<HostsFilePlan | null>(null);
  let fileErr = $state('');
  /** Ticked row indexes: new hosts start ticked, updates unticked. */
  let ticks = $state<Set<number>>(new Set());
  let busy = $state(false);
  async function onFile(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const f = input.files?.[0];
    input.value = '';
    if (!f) return;
    plan = null; fileErr = '';
    if (f.size > MAX_BACKUP_BYTES) { fileErr = t('hostimport.err.tooBig'); return; }
    let text: string;
    try { text = await f.text(); } catch (err) { fileErr = t('hostimport.err.read', { error: String(err) }); return; }
    const r = parseHostsFile(text, plainHosts());
    if (!r.ok) { fileErr = tk(`hostimport.err.${r.key}`); return; }
    plan = r.plan;
    ticks = new Set(r.plan.rows.map((row, i) => (row.matchId ? -1 : i)).filter((i) => i >= 0));
  }
  const toggleTick = (i: number) => { const s = new Set(ticks); if (s.has(i)) s.delete(i); else s.add(i); ticks = s; };
  const nameOf = (id: string | undefined) => { const h = id ? app.hosts.find((x) => x.id === id) : undefined; return h ? h.name || h.host : ''; };
  const targetOf = (h: Pick<Host, 'user' | 'host' | 'port'>) => `${h.user ? `${h.user}@` : ''}${h.host}${h.port ? `:${h.port}` : ''}`;
  /** An update row shows where the host goes now and where it would go, so a file that retargets it is seen before ticking. */
  const currentTarget = (id: string | undefined) => { const h = id ? app.hosts.find((x) => x.id === id) : undefined; return h ? targetOf(h) : ''; };
  /** Only rows that can still be imported count (the list can change while the dialog is open). */
  const pickedCount = $derived(importable.filter((r) => picked.has(r.alias)).length);
  const FORMAT_NAMES = { orchestra: 'Orchestra', whip: 'Whip', agentrium: 'Agentrium' } as const; // i18n-ignore: product names
  async function doFile() {
    if (!plan || busy) return;
    busy = true;
    try {
      const r = await app.applyHostsFile(plan.rows.filter((_, i) => ticks.has(i)));
      const n = plan.errors.length;
      app.toast(n ? t('hostimport.doneErrors', { added: r.added, updated: r.updated, n }) : t('hostimport.done', { added: r.added, updated: r.updated }));
      close();
    } catch (e) {
      fileErr = t('hostimport.failed', { error: e instanceof Error ? e.message : String(e) });
    } finally {
      busy = false;
    }
  }

  const folders = $derived(folderOrder(app.hosts, app.settings.hostFolders));
  function focusMe(el: HTMLElement) { el.focus(); }
</script>

<svelte:window onkeydown={(e) => { if (e.key === 'Escape') { e.preventDefault(); close(); } }} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="modal-back" onpointerdown={(e) => { if (e.target === e.currentTarget) close(); }}>
  <div class="modal wide" role="dialog" aria-modal="true" aria-label={mode === 'config' ? t('hostimport.configTitle') : t('hostimport.fileTitle')} tabindex="-1" use:focusMe>
    <h2>{mode === 'config' ? t('hostimport.configTitle') : t('hostimport.fileTitle')}</h2>
    <div class="body">
      {#if mode === 'config'}
        <p class="hint">{t('hostimport.configHint')}</p>
        <label class="field"><span>{t('hostimport.folderLabel')}</span>
          <input bind:value={folder} list="import-folders" autocomplete="off" spellcheck="false" />
        </label>
        <datalist id="import-folders">{#each folders as f (f)}<option value={f}></option>{/each}</datalist>
        <p class="hint small">{t('hostimport.folderHint')}</p>
        {#if !rows.length}
          <p class="hint">{t('hostimport.configEmpty')}</p>
        {:else}
          <div class="bulk">
            <button class="btn ghost small" onclick={() => (picked = new Set(importable.map((r) => r.alias)))}>{t('hostimport.all')}</button>
            <button class="btn ghost small" onclick={() => (picked = new Set())}>{t('hostimport.none')}</button>
          </div>
          <div class="rows" role="group" aria-label={t('hostimport.configTitle')}>
            {#each rows as r (r.alias)}
              <label class="row" class:off={!r.host}>
                <input type="checkbox" disabled={!r.host} checked={!!r.host && picked.has(r.alias)} onchange={() => togglePick(r.alias)} />
                <span class="name">{r.alias}</span>
                <span class="target">{r.target}</span>
                {#if !r.host}<span class="tag bad">{t('hostimport.invalid')}</span>
                {:else if r.saved}<span class="tag">{t('hostimport.saved')}</span>{/if}
                {#if r.proxy}<span class="tag">{t('hostimport.proxy')}</span>{/if}
              </label>
            {/each}
          </div>
        {/if}
      {:else}
        <p class="hint">{t('hostimport.fileHint')}</p>
        <label class="btn ghost pick">{t('hostimport.pick')}<input type="file" accept=".json,application/json" onchange={onFile} hidden /></label>
        {#if fileErr}<p class="err" role="alert">{fileErr}</p>{/if}
        {#if plan}
          <p class="hint small">{t('hostimport.format', { name: FORMAT_NAMES[plan.format] })}</p>
          {#if plan.rows.some((r) => r.matchId)}<p class="hint small">{t('hostimport.updateHint')}</p>{/if}
          <div class="rows">
            {#each plan.rows as r, i (i)}
              <label class="row">
                <input type="checkbox" checked={ticks.has(i)} onchange={() => toggleTick(i)} />
                <span class="name">{r.label}</span>
                <span class="target">{r.matchId && currentTarget(r.matchId) !== targetOf(r.host) ? `${currentTarget(r.matchId)} → ${targetOf(r.host)}` : targetOf(r.host)}</span><!-- i18n-ignore -->
                {#if r.matchId}<span class="tag warnt" title={nameOf(r.matchId)}>{t('hostimport.update')}</span>{:else}<span class="tag">{t('hostimport.new')}</span>{/if}
                {#if r.runs}<span class="tag warnt" title={t('hostimport.runsTitle')}>{t('hostimport.runs')}</span>{/if}
              </label>
            {/each}
          </div>
          {#if plan.errors.length}
            <details class="errs"><summary>{t('hostimport.errorsHead', { n: plan.errors.length })}</summary>
              <ul>{#each plan.errors as e, i (i)}<li><b>{e.label}</b>: {tk(`hostimport.rowErr.${e.key}`)}</li>{/each}</ul>
            </details>
          {/if}
        {/if}
      {/if}
    </div>
    <div class="foot">
      <button class="btn ghost" onclick={close}>{t('hostimport.cancel')}</button>
      {#if mode === 'config'}
        <button class="btn primary" disabled={!pickedCount} onclick={doConfig}>{t('hostimport.importBtn', { n: pickedCount })}</button>
      {:else}
        <button class="btn primary" disabled={!plan || !ticks.size || busy} onclick={doFile}>{t('hostimport.importBtn', { n: ticks.size })}</button>
      {/if}
    </div>
  </div>
</div>

<style>
  .modal.wide { width: min(640px, 92vw); }
  .hint { margin: 0; color: var(--muted); font-size: 12px; line-height: 1.4; }
  .hint.small { font-size: 11px; }
  .bulk { display: flex; gap: 6px; }
  .btn.small { padding: 2px 8px; font-size: 11px; }
  .rows { display: grid; gap: 1px; max-height: 46vh; overflow-y: auto; border: 1px solid var(--border); border-radius: 8px; padding: 4px; }
  .row { display: flex; align-items: center; gap: 8px; padding: 4px 6px; border-radius: 5px; font-size: 12.5px; cursor: pointer; }
  .row:hover { background: var(--raise); }
  .row.off { opacity: 0.55; cursor: default; }
  .name { font-weight: 600; white-space: nowrap; }
  .target { flex: 1; min-width: 0; color: var(--muted); font: 11.5px 'Cascadia Mono', Consolas, monospace; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tag { flex: none; font-size: 10.5px; padding: 0 6px; border-radius: 999px; background: var(--raise); color: var(--muted); }
  .tag.bad { color: var(--bad); }
  .tag.warnt { color: var(--warn); background: color-mix(in srgb, var(--warn) 14%, transparent); }
  .pick { align-self: start; cursor: pointer; }
  .err { margin: 0; color: var(--bad); font-size: 12px; }
  .errs { font-size: 12px; color: var(--muted); }
  .errs ul { margin: 4px 0 0; padding-left: 18px; }
</style>
