<script lang="ts">
  import { tick } from 'svelte';
  import { app, type OpenReq } from '../lib/store.svelte.ts';
  import { PRESETS, accountTitle, displayName, providerOf } from '../lib/model.ts';
  import { t, tk } from '../lib/i18n.ts';
  import { agentStatusText } from '../lib/agentstatus.ts';
  import { groupMatches, paneEntries, type PalGroup } from '../lib/palette.ts';
  import Icon from './Icon.svelte';

  /** `alt`: what Shift+Enter (or Shift+click) does instead (a host: the shell when Enter opens Claude). `id`: stable key. */
  interface Cmd { id: string; group: PalGroup; label: string; hint?: string; icon: string; run: () => void; alt?: () => void }
  type CmdIn = Omit<Cmd, 'id' | 'group'>;

  let q = $state('');
  let sel = $state(0);
  let input = $state<HTMLInputElement>();

  const all = $derived.by<Cmd[]>(() => {
    const open = (req: OpenReq) => () => app.open(req);
    const out: Cmd[] = [];
    const into = (group: PalGroup) => ({ push: (x: CmdIn) => { out.push({ ...x, group, id: `${group}:${out.length}` }); } });
    const c = into('open'); // open something new: accounts, hosts, shells
    const k = into('commands'); // layouts, dialogs, settings…
    for (const a of app.accounts) {
      const claude = providerOf(a) === 'claude';
      c.push({ label: accountTitle(a), hint: claude ? app.profileOf(a)?.email : undefined, icon: 'bot', run: open(claude ? { kind: 'claude', accountId: a.id } : { kind: 'account', accountId: a.id }) });
      if (!claude) c.push({ label: t('palette.signIn', { name: accountTitle(a) }), icon: 'user', run: () => app.signIn(a.id) });
    }
    if (!app.hasDefaultAccount('codex')) c.push({ label: 'Codex', icon: 'bot', run: open({ kind: 'codex' }) }); // i18n-ignore: product name
    // With "a click on a host opens Claude", Enter opens Claude there (the host's default) and Shift+Enter the shell.
    const claudeClickOn = (h: (typeof app.hosts)[number]) => app.clickOpensClaudeOn(h);
    for (const h of app.hosts) {
      if (!claudeClickOn(h)) { c.push({ label: `SSH · ${h.name || h.host}`, hint: h.group, icon: 'server', run: open({ kind: 'host', id: h.id }) }); continue; }
      c.push({
        label: `SSH · ${h.name || h.host}`, hint: [h.group, t('palette.hostClaudeHint')].filter(Boolean).join(' · '), icon: 'bot',
        // Automatic under the manual policy has no account to pick: say so (the sidebar's row menu offers the list).
        run: () => { if (app.clickHost(h.id) === 'manual') app.toast(t('palette.hostManual')); },
        alt: open({ kind: 'host', id: h.id }),
      });
    }
    for (const h of app.sshConfig) c.push({ label: `SSH · ${h.alias}`, hint: 'ssh config', icon: 'server', run: open({ kind: 'sshconfig', alias: h.alias }) });
    for (const s of app.shells) c.push({ label: s.name, icon: 'terminal', run: open({ kind: 'shell', id: s.id }) });
    // Open panes of every tab: Enter jumps there (switching tab and bringing it out of the background if needed).
    for (const e of paneEntries(app.workspaces)) {
      const ag = app.agentOf(e.paneId);
      out.push({
        id: `pane:${e.paneId}`, group: 'panes', label: e.title, icon: e.icon, run: () => app.focusPane(e.paneId),
        hint: [displayName(e.tab), ag ? agentStatusText(ag) : '', app.unseen[e.paneId] ? t('attention.pane.done') : ''].filter(Boolean).join(' · '),
      });
    }
    k.push({ label: t('palette.layoutAuto'), icon: 'grid', run: () => app.setLayoutId('auto') });
    k.push({ label: t('palette.layoutOneTwo'), icon: 'grid', run: () => app.setLayoutId('1+2') });
    for (const p of PRESETS) k.push({ label: t('palette.layout', { cols: p.cols, rows: p.rows }), icon: 'grid', run: () => app.setLayout(p.cols, p.rows) });
    k.push({ label: t('palette.newSession'), hint: 'Ctrl+Shift+N', icon: 'plus', run: () => app.openNewSession() });
    k.push({ label: t('palette.newHost'), icon: 'plus', run: () => app.newHost() });
    k.push({ label: t('palette.addAccount'), icon: 'user', run: () => (app.accountDialog = true) });
    k.push({ label: t('palette.newWorkspace'), icon: 'plus', run: () => app.addWorkspace() });
    const focused = app.active.focusId;
    if (focused) k.push({ label: t('palette.movePaneNew'), icon: 'layers', run: () => app.movePaneToWorkspace(focused, 'new') });
    for (const sw of app.savedWorkspaces) out.push({ id: `saved:${sw.id}`, group: 'saved', label: t('palette.openSaved', { name: sw.name }), hint: t('palette.savedHint'), icon: 'layers', run: () => app.openSavedWorkspace(sw.id) });
    k.push({ label: t('palette.equalize'), icon: 'grid', run: () => app.equalize() });
    k.push({ label: t('palette.settings'), hint: 'Ctrl+,', icon: 'gear', run: () => (app.settingsOpen = true) });
    k.push({ label: t('palette.toggleSidebar'), hint: 'Ctrl+Shift+B', icon: 'sidebar', run: () => app.toggleSidebar() });
    return out;
  });

  // Matches grouped (palette.ts: case and accents ignored); `list` is the same entries flattened, in the order shown.
  const groups = $derived(groupMatches(all, q));
  const list = $derived(groups.flatMap((g) => g.items));
  const firstOf = $derived(new Set(groups.map((g) => g.items[0].id)));

  $effect(() => { void tick().then(() => input?.focus()); });
  $effect(() => { void q; sel = 0; });
  // The list is rebuilt on every agent scan (states in the hints): keep the selection in range and on screen.
  $effect(() => { if (sel > list.length - 1) sel = Math.max(0, list.length - 1); });
  $effect(() => { void sel; void tick().then(() => document.querySelector('.pal .opt.sel')?.scrollIntoView({ block: 'nearest' })); });

  function run(c?: Cmd, shift = false) { app.paletteOpen = false; if (shift && c?.alt) c.alt(); else c?.run(); }
  function key(e: KeyboardEvent) {
    if (e.key === 'Escape') app.paletteOpen = false;
    else if (e.key === 'ArrowDown') { sel = Math.min(sel + 1, list.length - 1); e.preventDefault(); }
    else if (e.key === 'ArrowUp') { sel = Math.max(sel - 1, 0); e.preventDefault(); }
    else if (e.key === 'Enter') run(list[sel], e.shiftKey);
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="modal-back" onpointerdown={(e) => { if (e.target === e.currentTarget) app.paletteOpen = false; }}>
  <div class="modal pal">
    <input bind:this={input} bind:value={q} placeholder={t('palette.placeholder')} onkeydown={key} />
    <div class="list">
      {#each list as c, i (c.id)}
        {#if firstOf.has(c.id)}<div class="gh">{tk(`palette.group.${c.group}`)}</div>{/if}
        <button class="opt" class:sel={i === sel} onpointermove={() => (sel = i)} onclick={(e) => run(c, e.shiftKey)}>
          <Icon name={c.icon} /> <span class="l">{c.label}</span> {#if c.hint}<span class="h">{c.hint}</span>{/if}
        </button>
      {/each}
      {#if !list.length}<div class="none">{t('palette.empty')}</div>{/if}
    </div>
  </div>
</div>

<style>
  .pal { padding: 10px; }
  .pal input { width: 100%; font-size: 14px; padding: 9px 11px; }
  .list { margin-top: 8px; max-height: 50vh; overflow-y: auto; }
  .opt { display: flex; align-items: center; gap: 10px; width: 100%; padding: 7px 10px; border-radius: 6px; text-align: left; }
  .opt.sel { background: var(--accent-soft); }
  .l { flex: 1; }
  .h { color: var(--muted); font-size: 11.5px; }
  .none { padding: 14px; color: var(--muted); text-align: center; }
  .gh { padding: 8px 10px 3px; font-size: 11px; color: var(--muted); font-weight: 600; }
  .gh:first-child { padding-top: 2px; }
</style>
