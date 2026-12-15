<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { app } from '../lib/store.svelte.ts';
  import * as T from '../lib/terminals.ts';
  import { displayName, providerOf, type Pane } from '../lib/model.ts';
  import { kindOf } from '../lib/agentkinds.ts';
  import { t, tk } from '../lib/i18n.ts';
  import { agentStatusText, consultText } from '../lib/agentstatus.ts';
  import { tokSummary } from '../lib/tokfmt.ts';
  import { paneRes, usePaneRes } from '../lib/paneres.svelte.ts';
  import { paneResText } from '../lib/paneres.ts';
  import { fmtMs } from '../lib/latency.ts';
  import { countdownFrac, fmtClock, fmtDowntime, gaveUpText } from '../lib/sshdrop.ts';
  import Icon from './Icon.svelte';
  import { files } from '../lib/files.svelte.ts';
  import GitChip from './GitChip.svelte';
  import PortsChip from './PortsChip.svelte';
  import SiLine from './SiLine.svelte';
  import PaneMetrics from './PaneMetrics.svelte';
  import { siAvailable } from '../lib/simode.ts';
  import { ctxmenu } from '../lib/ctxmenu.svelte.ts';
  import { limitText } from '../lib/acclimits.ts';
  import { paneMenu } from '../lib/ctxitems.ts';
  import { paneMark } from '../lib/attention.ts';
  import { SERVER_LOGIN, hostLogin } from '../lib/remotelaunch.ts';
  import { agentName } from '../lib/remoteagents.ts';
  import { moonAction } from '../lib/lifecycle.ts';
  import { titleToName } from '../lib/panename.ts';

  let { pane, maximized = false }: { pane: Pane; maximized?: boolean } = $props();

  let host: HTMLDivElement;
  let armed = $state(false);
  let armTimer: number | undefined;
  let acctOpen = $state(false);
  let searching = $state(false);
  let query = $state('');
  let searchInput = $state<HTMLInputElement>();
  let dropOver = $state(false);

  const live = $derived(app.live[pane.id]);
  const focused = $derived(app.active.focusId === pane.id);
  const acc = $derived(pane.kind === 'agent' ? app.accountById(pane.ref) : undefined);
  const exited = $derived(live?.state === 'exited');
  const ag = $derived(app.agentOf(pane.id));
  /** Waiting for you (red frame, Orchestra's waiting colour) beats "finished while you were not looking" (green frame). */
  const mark = $derived(paneMark(ag?.status === 'waiting', !!app.unseen[pane.id]));
  /** Super Intelligence level in force in this pane ('off' in anything that is not a Claude terminal). */
  const si = $derived(app.siLevelOf(pane).level);
  const siTitle = $derived(siAvailable(pane) ? t('simode.buttonTitle', { level: tk(`simode.level.${si}`) }) : t('simode.buttonUnavailable'));
  /** Text of the agent status (if the status has no key, it is shown as is). */
  /** Session context and tokens, next to the agent status in the header («289k · ↑4.7M ↓1.5M»). */
  /** CPU / RAM / VRAM of the pane's processes, only when significant (a Godot render, a build…). */
  const resText = $derived(paneResText(paneRes.by[pane.id]));
  onMount(() => usePaneRes(() => app.workspaces.flatMap((w) => w.panes.map((p) => p.id))));
  const toks = $derived(ag ? tokSummary(ag.ctxTokens ?? 0, (ag.tokens?.input ?? 0) + (ag.tokens?.cacheCreate ?? 0), ag.tokens?.output ?? 0) : '');
  const bell = $derived(live?.bell && Date.now() - live.bell < 2500);
  /** SSH that has not written anything yet: it is resolving, connecting or negotiating. Once a prompt or a password arrives there is output. */
  const connecting = $derived(pane.kind === 'ssh' && !pane.sleep && live?.state !== 'exited' && !live?.output);
  let clock = $state(Date.now());
  $effect(() => {
    if (!connecting) return;
    clock = Date.now();
    const iv = window.setInterval(() => (clock = Date.now()), 1000);
    return () => clearInterval(iv);
  });
  const slow = $derived(connecting && !!live?.startedAt && clock - live.startedAt > 8000);

  // Latency badge (TCP connect time to the SSH port) and automatic reconnection: the logic lives in sshconn.ts.
  const badge = $derived(app.conn.view(pane));
  const rc = $derived(app.sshState.reconnecting[pane.id]);
  const flashing = $derived(!!app.sshState.flash[pane.id]);
  // Look of the drop (sshdrop.ts): veil over the terminal, amber/red dot in the header and a strip with the reason.
  const down = $derived(app.sshState.down[pane.id]);
  const gaveUp = $derived(app.sshState.gaveUp[pane.id]);
  const look = $derived(app.sshLookOf(pane));
  const dot = $derived(app.sshDotOf(pane));
  const veil = $derived(app.sshVeiled(pane));
  const unit = $derived(app.settings.latencyShowUnit);
  const latLabel = $derived(badge.mode === 'live' ? fmtMs(badge.stats.last, unit) : '—');
  const latTitle = $derived.by(() => {
    if (badge.mode === 'jump') return t('pane.latency.jumpTitle');
    if (badge.mode === 'idle') return `${t('pane.latency.idle')}\n${t('pane.latency.explain')}`;
    if (badge.mode !== 'live') return '';
    const s = badge.stats;
    const f = (x: number | null) => fmtMs(x, true);
    return `${t('pane.latency.stats', { last: f(s.last), min: f(s.min), avg: f(s.avg), max: f(s.max), loss: s.lossPct, n: s.n })}\n${t('pane.latency.explain')}`;
  });
  $effect(() => {
    if ((!rc || rc.pending) && !down) return;
    clock = Date.now();
    const iv = window.setInterval(() => (clock = Date.now()), 250);
    return () => clearInterval(iv);
  });
  const rcSecs = $derived(rc && !rc.pending ? Math.max(0, Math.ceil((rc.at - clock) / 1000)) : 0);
  const rcFrac = $derived(rc && !rc.pending ? countdownFrac(rc, clock) : 0);
  const downFor = $derived(down ? fmtDowntime(Math.max(0, clock - down.since)) : '');

  onMount(() => {
    const isNew = T.ensure(pane);
    const life = T.life(pane.id); // a pane disposed and created again before the launch below is not launched by this mount
    T.mount(pane.id, host);
    // A Claude pane mounted late (tab not opened since startup) re-checks its --resume first: another pane may have taken that session.
    // A sleeping pane (hibernated or detached) is not launched: its panel offers to wake it.
    if (isNew && !pane.sleep) requestAnimationFrame(() => requestAnimationFrame(() => void app.prepareLaunch(pane.id).then((go) => { if (go && !pane.sleep) void T.launch($state.snapshot(pane) as Pane, life); })));
    const ro = new ResizeObserver(() => T.fitNow(pane.id));
    ro.observe(host);
    const onSearch = (e: Event) => { if ((e as CustomEvent).detail === pane.id) void openSearch(); };
    window.addEventListener('orchestra-search', onSearch);
    // Ctrl+Shift+W (store.handleShortcut): the same as a click on the close button, confirmation included.
    const onClose = (e: Event) => { if ((e as CustomEvent).detail === pane.id) close(); };
    window.addEventListener('orchestra-close', onClose);
    return () => {
      ro.disconnect();
      window.removeEventListener('orchestra-search', onSearch);
      window.removeEventListener('orchestra-close', onClose);
      T.unmount(pane.id);
    };
  });

  $effect(() => { if (focused) T.focus(pane.id); });

  // A kept-alive pane always asks twice: closing it also ends its Claude on the server.
  const kept = $derived(!!pane.remote?.tmux);
  const liveAcc = $derived(pane.remote?.liveAccountId ? app.remoteAccountById(pane.remote.liveAccountId) : undefined);
  const chosenAcc = $derived(pane.remote ? app.remoteAccountById(pane.remote.accountId) : undefined);
  /** The account tag this pane was opened with (rotation and "Next account in tag" stay inside it). */
  const tag = $derived(app.tagOf(pane));
  // "Next account in tag": local and remote Claude panes. A remote one that is busy asks in the strip below the header.
  let nextArmed = $state(false);
  let nextTimer: number | undefined;
  async function nextInTag() {
    if ((await app.nextInTag(pane.id, nextArmed)) === 'busy' && !pane.remote) {
      // A turn is running or there is text in the prompt: relaunching would cut it. A second click goes ahead.
      nextArmed = true;
      clearTimeout(nextTimer);
      nextTimer = window.setTimeout(() => (nextArmed = false), 2600);
      return;
    }
    nextArmed = false;
  }
  // "Restart with a new conversation": a second click when Claude is working (or can't say: a remote pane without status).
  const serverLogin = $derived(pane.remote?.accountId === SERVER_LOGIN);
  /** Account `id` signs in on this pane's host with its own login (plan F6.1). */
  const loginHere = (id: string): boolean => hostLogin(app.hosts.find((x) => x.id === pane.ref), id);
  let newArmed = $state(false);
  let newTimer: number | undefined;
  async function newConversation() {
    if ((await app.newConversation(pane.id, newArmed)) === 'busy') {
      newArmed = true;
      clearTimeout(newTimer);
      newTimer = window.setTimeout(() => (newArmed = false), 2600);
      return;
    }
    newArmed = false;
  }
  // Sleep (lifecycle.ts): the moon hibernates a plain Claude pane and detaches a kept-alive one; "Make it live" asks twice when
  // Claude may be working.
  const moon = $derived(moonAction({ claude: app.isClaudePane(pane), kept, sleeping: !!pane.sleep, running: live?.state === 'running' }));
  let moonArmed = $state(false);
  let moonTimer: number | undefined;
  function moonClick() {
    if (moon === 'detach') { app.detach(pane.id); return; }
    if (app.hibernate(pane.id, moonArmed) === 'busy') {
      moonArmed = true;
      clearTimeout(moonTimer);
      moonTimer = window.setTimeout(() => (moonArmed = false), 2600);
      return;
    }
    moonArmed = false;
  }
  let liveArmed = $state(false);
  let liveTimer: number | undefined;
  async function makeLive() {
    if ((await app.makeLive(pane.id, liveArmed)) === 'busy') {
      liveArmed = true;
      clearTimeout(liveTimer);
      liveTimer = window.setTimeout(() => (liveArmed = false), 2600);
      return;
    }
    liveArmed = false;
  }
  let endArmed = $state(false);
  let endTimer: number | undefined;
  function endDetached() {
    if (!endArmed) { endArmed = true; clearTimeout(endTimer); endTimer = window.setTimeout(() => (endArmed = false), 2600); return; }
    app.closePane(pane.id);
  }
  // Rename (plan F3.6): double-click on the title. Empty = back to the automatic name.
  let renaming = $state(false);
  let renameText = $state('');
  let renameInput = $state<HTMLInputElement>();
  async function startRename() {
    renameText = pane.remote ? pane.remote.name ?? '' : pane.name ?? '';
    renaming = true;
    await tick();
    renameInput?.focus();
    renameInput?.select();
  }
  function commitRename() {
    if (!renaming) return;
    renaming = false;
    app.renamePane(pane.id, renameText);
  }
  function close() {
    if (!kept && (exited || armed || !app.settings.confirmClose)) { app.closePane(pane.id); return; }
    if (kept && armed) { app.closePane(pane.id); return; }
    armed = true;
    clearTimeout(armTimer);
    armTimer = window.setTimeout(() => (armed = false), 2200);
  }

  async function openSearch() {
    searching = true;
    await tick();
    searchInput?.focus();
    searchInput?.select();
  }
  function closeSearch() { searching = false; T.clearSearch(pane.id); T.focus(pane.id); }
  function find(back = false) { T.findNext(pane.id, query, back); }

  function onDragOver(e: DragEvent) {
    const t = e.dataTransfer?.types ?? [];
    if (t.includes('application/x-orchestra-pane') || t.includes('application/x-orchestra-open')) {
      e.preventDefault();
      dropOver = true;
    }
  }
  function onDrop(e: DragEvent) {
    dropOver = false;
    const other = e.dataTransfer?.getData('application/x-orchestra-pane');
    const open = e.dataTransfer?.getData('application/x-orchestra-open');
    if (other) { e.preventDefault(); if (other !== pane.id) app.swap(other, pane.id); }
    else if (open) { e.preventDefault(); app.open(JSON.parse(open), { col: pane.col, row: pane.row }); }
  }
  /** Right click on the header: move the pane to another tab (its terminal keeps running). */
  function headMenu(e: MouseEvent) {
    if ((e.target as HTMLElement).closest('input, .acct-wrap')) return;
    ctxmenu.openFromEvent(e, paneMenu({
      tabs: app.workspaces.map((w) => ({ id: w.id, name: displayName(w.name) })),
      currentId: app.workspaces.find((w) => w.panes.some((p) => p.id === pane.id))?.id ?? app.activeId,
      moveTo: (id) => app.movePaneToWorkspace(pane.id, id),
      moveToNew: () => app.movePaneToWorkspace(pane.id, 'new'),
    }), e.currentTarget as HTMLElement);
  }
  function onDragStart(e: DragEvent) {
    e.dataTransfer?.setData('application/x-orchestra-pane', pane.id);
    if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
  }
</script>

<svelte:window onpointerdown={(e) => { if (acctOpen && !(e.target as HTMLElement).closest('.acct-wrap')) acctOpen = false; }} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<section class="pane" class:focused class:bell class:drop={dropOver} class:flash={flashing} class:markwait={mark === 'waiting'} class:markdone={mark === 'done'}
  style:grid-column={maximized ? '1 / -1' : `${pane.col + 1} / span ${pane.colSpan}`}
  style:grid-row={maximized ? '1 / -1' : `${pane.row + 1} / span ${pane.rowSpan}`}
  onpointerdown={() => app.focus(pane.id)} ondragover={onDragOver} ondragleave={() => (dropOver = false)} ondrop={onDrop}>

  <div class="head" draggable={!renaming} ondragstart={onDragStart} ondblclick={() => app.toggleMaximize(pane.id)} oncontextmenu={headMenu}>
    <span class="state" class:run={live?.state === 'running' && !dot} class:dead={exited && !dot && !pane.sleep} class:amber={dot === 'amber' && !pane.sleep} class:red={dot === 'red' && !pane.sleep}></span>
    <span class="kind"><Icon name={pane.icon} size={13} /></span>
    {#if renaming}
      <input class="rename" bind:this={renameInput} bind:value={renameText} aria-label={t('lifecycle.rename.label')} placeholder={t('lifecycle.rename.label')}
        onkeydown={(e) => { e.stopPropagation(); if (e.isComposing) return; if (e.key === 'Enter') commitRename(); if (e.key === 'Escape') renaming = false; }}
        onblur={commitRename} ondblclick={(e) => e.stopPropagation()} onpointerdown={(e) => e.stopPropagation()} />
    {:else}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <span class="title" title={t('lifecycle.rename.title')} ondblclick={(e) => { e.stopPropagation(); void startRename(); }}>{pane.title}</span>
    {/if}
    {#if mark === 'done'}<span class="donemark" title={t('attention.pane.doneTitle')} aria-label={t('attention.pane.doneTitle')}>{t('attention.pane.done')}</span>{/if}
    {#if dot}<span class="sshdown {dot}" title={dot === 'red' ? t('attention.ssh.dotGaveUp') : t('attention.ssh.dotDown')}><Icon name="unplug" size={11} /></span>{/if}
    {#if live?.title && live.title !== pane.title && pane.kind !== 'agent' && !(pane.autoName && titleToName(live.title) === pane.autoName)}<span class="otitle">{live.title}</span>{/if}
    {#if pane.kind !== 'ssh'}<GitChip {pane} />{/if}
    {#if badge.mode === 'jump'}<span class="lat" title={latTitle}><i class="ld"></i>{t('pane.latency.jump')}</span>
    {:else if badge.mode !== 'none'}<span class="lat {badge.mode === 'live' ? badge.level : 'none'}" title={latTitle}><i class="ld"></i>{latLabel}</span>{/if}

    {#if ag}{@const nRun = ag.subagents.filter((x) => x.state === 'running').length}<span class="agb" class:busy={ag.status === 'busy'} class:waiting={ag.status === 'waiting'}>{nRun ? t('pane.badgeWithSub', { status: agentStatusText(ag), n: nRun }) : agentStatusText(ag)}</span>{#if toks}<span class="agtok" title={t('pane.tokensTitle')}>{toks}</span>{/if}{/if}
    {#if resText}<span class="agtok pres" title={t('pane.resTitle')}>{resText}</span>{/if}

    {#if pane.kind === 'agent' && app.claudeAccounts.length > 0 && pane.ref !== 'codex' && (!acc || providerOf(acc) === 'claude')}
      <span class="acct-wrap">
        <button class="chip" onclick={() => (acctOpen = !acctOpen)} title={t('pane.account.switchTitle')}>
          <span class="cdot" style:background={acc?.color ?? 'var(--faint)'}></span>{acc?.name ?? t('pane.account.fallback')}<Icon name="down" size={11} />
        </button>
        {#if acctOpen}
          {@const head = t('pane.account.menuHead', { flag: '\u0001' }).split('\u0001')}
          <div class="menu">
            <div class="mh">{head[0]}<code>--continue</code>{head[1] ?? ''}</div> <!-- i18n-ignore: CLI flag -->
            {#each app.claudeAccounts as a (a.id)}
              {@const pr = app.profileOf(a)}
              {@const lim = limitText(app.limitOf(a.id))}
              <button class="mi" class:cur={a.id === pane.ref} onclick={() => { acctOpen = false; if (a.id !== pane.ref) void app.switchAccount(pane.id, a.id); }}>
                <span class="cdot" style:background={a.color}></span>
                <span class="mt"><b>{displayName(a.name)}{#if tag?.accounts.includes(a.id)}<i class="intag">{tag.name}</i>{/if}</b><small>{pr?.loggedIn ? [pr.email, pr.plan].filter(Boolean).join(' · ') : t('pane.account.notLoggedIn')}</small>{#if lim}<small class="lim">{lim}</small>{/if}</span>
                {#if a.id === pane.ref}<span class="ck">●</span>{/if}
              </button>
            {/each}
          </div>
        {/if}
      </span>
    {/if}

    {#if pane.remote?.agent}
      <span class="chip" title={t('remote.agent.chipTitle')}>{agentName(pane.remote.agent)}</span>
    {:else if pane.remote && app.settings.remoteClaude}
      <span class="acct-wrap">
        <button class="chip" onclick={() => (acctOpen = !acctOpen)} title={t('pane.account.remoteSwitchTitle')}>
          <span class="cdot" style:background={chosenAcc?.color ?? 'var(--faint)'}></span>{chosenAcc ? displayName(chosenAcc.name) : serverLogin ? t('remote.session.serverLogin') : t('pane.account.fallback')}<Icon name="down" size={11} />
        </button>
        {#if acctOpen}
          <div class="menu">
            <div class="mh">{t('pane.account.remoteMenuHead')}</div>
            {#each app.remoteAccountsFor(pane) as a (a.id)}
              {@const lim = limitText(app.limitOf(a.id))}
              <button class="mi" class:cur={a.id === pane.remote.accountId} onclick={() => { acctOpen = false; if (a.id !== pane.remote?.accountId || app.loginLostOn(pane)) void app.switchRemote(pane.id, a.id); }}>
                <span class="cdot" style:background={a.color}></span>
                <span class="mt"><b>{displayName(a.name)}{#if tag?.accounts.includes(a.id)}<i class="intag">{tag.name}</i>{/if}</b>{#if loginHere(a.id)}<small>{t('remote.login.menuHint')}</small>{:else if 'sshOnly' in a}<small>{t('ctx.host.sshOnlyHint')}</small>{/if}{#if lim}<small class="lim">{lim}</small>{/if}</span>
                {#if a.id === pane.remote.accountId}<span class="ck">●</span>{/if}
              </button>
            {/each}
            <!-- The claude already signed in on the server: no token is sent. -->
            <button class="mi" class:cur={serverLogin} onclick={() => { acctOpen = false; if (!serverLogin) void app.switchRemote(pane.id, SERVER_LOGIN); }}>
              <span class="cdot" style:background="var(--faint)"></span>
              <span class="mt"><b>{t('remote.session.serverLogin')}</b><small>{t('remote.session.serverLoginHint')}</small></span>
              {#if serverLogin}<span class="ck">●</span>{/if}
            </button>
          </div>
        {/if}
      </span>
    {/if}

    {#if tag && (pane.kind === 'agent' || (pane.remote && app.settings.remoteClaude))}
      <button class="iconbtn tagbtn" class:armed={nextArmed} title={t('pane.nextInTagTitle', { tag: tag.name })} aria-label={t('pane.nextInTagTitle', { tag: tag.name })} onclick={() => void nextInTag()}>
        {#if nextArmed}{t('pane.nextInTagConfirm')}{:else}<Icon name="swap" size={12} /><span class="tagname">{tag.name}</span>{/if}
      </button>
    {/if}

    <span class="grow"></span>
    {#if kept}<span class="keptchip" title={t('pane.keptAliveTitle')}>{t('pane.keptAlive')}</span>{/if}
    {#if pane.kind === 'ssh'}<PortsChip {pane} />{/if}
    {#if pane.kind === 'ssh' && pane.ref && !pane.ref.startsWith('cfg:')}<button class="iconbtn" title={t('files.openTitle')} aria-label={t('files.open')} onclick={() => void files.open(pane.ref!, pane.id)}><Icon name="folder" size={13} /></button>{/if}
    {#if pane.kind === 'agent'}<button class="iconbtn sibtn" class:on={si !== 'off'} title={siTitle} aria-label={siTitle} onclick={(e) => ctxmenu.openBelow(e.currentTarget, app.siMenuFor(pane))}>SI</button>{/if} <!-- i18n-ignore: mode initials -->
    {#if ag && !ag.remote && kindOf(ag.agent).consumption}<button class="iconbtn" class:on={app.consumptionPane === pane.id} title={t('consumption.session.openTitle')} aria-label={t('consumption.session.openTitle')} onclick={() => (app.consumptionPane = app.consumptionPane === pane.id ? null : pane.id)}><Icon name="bars" size={13} /></button>{/if}
    <button class="iconbtn" title={t('pane.searchTitle')} onclick={openSearch}><Icon name="search" size={13} /></button>
    {#if exited && !pane.sleep}<button class="iconbtn" title={t('pane.restartTitle')} onclick={() => app.restartPane(pane.id)}><Icon name="refresh" size={13} /></button>{/if}
    {#if app.canMakeLive(pane) && !pane.sleep}<button class="iconbtn" class:armed={liveArmed} title={t('lifecycle.makeLiveTitle')} aria-label={t('lifecycle.makeLiveTitle')} onclick={() => void makeLive()}>
      {#if liveArmed}{t('lifecycle.makeLiveConfirm')}{:else}<Icon name="anchor" size={13} />{/if}
    </button>{/if}
    {#if moon}<button class="iconbtn" class:armed={moonArmed} title={moon === 'detach' ? t('lifecycle.detachTitle') : t('lifecycle.hibernateTitle')} aria-label={moon === 'detach' ? t('lifecycle.detachTitle') : t('lifecycle.hibernateTitle')} onclick={moonClick}>
      {#if moonArmed}{t('lifecycle.hibernateConfirm')}{:else}<Icon name="moon" size={13} />{/if}
    </button>{/if}
    {#if app.canPickConversation(pane)}<button class="iconbtn" title={t('lifecycle.picker.buttonTitle')} aria-label={t('lifecycle.picker.buttonTitle')} onclick={() => (app.conversationPicker = { paneId: pane.id })}><Icon name="history" size={13} /></button>{/if}
    {#if app.canNewConversation(pane)}<button class="iconbtn" class:armed={newArmed} title={t('remote.session.newTitle')} aria-label={t('remote.session.newTitle')} onclick={() => void newConversation()}>
      {#if newArmed}{t('remote.session.newConfirm')}{:else}<Icon name="plus" size={13} />{/if}
    </button>{/if}
    <button class="iconbtn" title={maximized ? t('pane.restoreTitle') : t('pane.maximizeTitle')} onclick={() => app.toggleMaximize(pane.id)}><Icon name={maximized ? 'restore' : 'max'} size={13} /></button>
    <button class="iconbtn danger" class:armed title={kept ? t('pane.closeKeptTitle') : t('pane.closeTitle')} onclick={close}>
      {#if armed}{kept ? t('pane.closeKeptConfirm') : t('pane.closeConfirm')}{:else}<Icon name="x" size={13} />{/if}
    </button>
  </div>

  {#if kept && liveAcc && chosenAcc && !pane.sleep}
    <div class="keptbar" role="status">
      <span>{t('pane.keptOtherAccount', { real: liveAcc.name, chosen: chosenAcc.name })}</span>
      <button class="btn small" onclick={() => app.relaunchWithChosen(pane.id)}>{t('pane.keptRelaunch', { name: chosenAcc.name })}</button>
    </div>
  {/if}
  {#if app.switchAsk?.paneId === pane.id}
    {@const ask = app.switchAsk}
    <div class="keptbar" role="alert">
      <span>{t('pane.switchAsk.text', { panes: ask.busy.join(', '), name: ask.name })}</span>
      <button class="btn small" onclick={() => app.confirmSwitch()}>{t('pane.switchAsk.go', { name: ask.name })}</button>
      <button class="btn small ghost" onclick={() => (app.switchAsk = null)}>{t('pane.switchAsk.cancel')}</button>
    </div>
  {/if}
  <div class="body">
    <!-- Floats over the terminal (it does not take height: a resize would make the agent redraw its whole screen). -->
    {#if si !== 'off'}<SiLine {pane} />
    {:else if ag && consultText(ag)}{@const ct = consultText(ag)}<button class="consult" class:open={app.consultView?.paneId === pane.id} title={`${ct}
${t('agents.live.openTitle')}`} onclick={() => ag && app.openConsult(ag)}><Icon name="bot" size={11} /><span>{ct}</span></button>{/if}
    <div class="term" bind:this={host}></div>
    {#if searching}
      <div class="search">
        <input bind:this={searchInput} bind:value={query} placeholder={t('pane.search.placeholder')}
          oninput={() => find()} onkeydown={(e) => { if (e.key === 'Enter') find(e.shiftKey); if (e.key === 'Escape') closeSearch(); }} />
        <button class="iconbtn" title={t('pane.search.previousTitle')} onclick={() => find(true)}>↑</button>
        <button class="iconbtn" title={t('pane.search.nextTitle')} onclick={() => find()}>↓</button>
        <button class="iconbtn" onclick={closeSearch}><Icon name="x" size={12} /></button>
      </div>
    {/if}
    {#if connecting}
      <div class="connecting" role="status" aria-live="polite">
        <span class="spin" aria-hidden="true"></span>
        <span class="ctext">{t('pane.connecting', { host: pane.title })}</span>
        {#if slow}<span class="cslow">{t('pane.connectingSlow')}</span>{/if}
      </div>
    {/if}
    {#if veil && !pane.sleep}<div class="veil" class:red={look === 'gaveup'} aria-hidden="true"></div>{/if}
    {#if pane.sleep}
      <div class="sleep" role="status">
        <span class="ricon"><Icon name="moon" size={18} /></span>
        {#if pane.sleep === 'detached'}
          <span class="rtext"><b>{t('lifecycle.detached')}</b><small>{t('lifecycle.detachedHint', { name: pane.remote?.tmux ?? '' })}</small></span>
          <span class="sbtns">
            <button class="btn primary" onclick={() => app.wake(pane.id)}><Icon name="refresh" size={13} /> {t('lifecycle.reattach')}</button>
            <button class="btn ghost danger" class:armed={endArmed} onclick={endDetached}>{endArmed ? t('lifecycle.endSessionConfirm') : t('lifecycle.endSession')}</button>
          </span>
        {:else}
          <span class="rtext"><b>{t('lifecycle.hibernated')}</b><small>{t('lifecycle.hibernatedHint')}</small></span>
          <span class="sbtns">
            <button class="btn primary" onclick={() => app.wake(pane.id)}><Icon name="refresh" size={13} /> {t('lifecycle.resume')}</button>
            {#if app.canMakeLive(pane)}<button class="btn" title={t('lifecycle.resumeKeptTitle')} onclick={() => void app.makeLive(pane.id, true)}><Icon name="anchor" size={13} /> {t('lifecycle.resumeKept')}</button>{/if}
          </span>
        {/if}
      </div>
    {:else if look === 'waiting' && rc}
      <div class="dead-bar reconnect" role="status" aria-live="polite">
        <span class="prog" style:width="{rcFrac * 100}%" aria-hidden="true"></span>
        <span class="ricon"><Icon name="unplug" size={15} /></span>
        <span class="rtext"><b>{rc.max > 0 ? t('pane.reconnect.bar', { s: rcSecs, n: rc.attempt, max: rc.max }) : t('pane.reconnect.barUnlimited', { s: rcSecs, n: rc.attempt })}</b>{#if downFor}<small>{t('attention.ssh.downFor', { dur: downFor })}</small>{/if}</span>
        <button class="btn" onclick={() => app.conn.reconnectNow(pane.id)}><Icon name="refresh" size={13} /> {t('pane.reconnect.now')}</button>
        <button class="btn ghost" onclick={() => app.conn.cancel(pane.id)}>{t('pane.reconnect.cancel')}</button>
      </div>
    {:else if (look === 'retrying' || look === 'deciding') && down}
      <div class="dead-bar reconnect" role="status" aria-live="polite">
        <span class="prog indet" aria-hidden="true"></span>
        <span class="ricon"><Icon name="unplug" size={15} /></span>
        <span class="rtext"><b>{t('attention.ssh.retrying', { n: down.attempt ?? 1 })}</b>{#if downFor}<small>{t('attention.ssh.downFor', { dur: downFor })}</small>{/if}</span>
        <button class="btn ghost" onclick={() => app.conn.cancel(pane.id)}>{t('pane.reconnect.cancel')}</button>
      </div>
    {:else if look === 'gaveup' && gaveUp}
      <div class="dead-bar gaveup" role="alert">
        <span class="ricon"><Icon name="unplug" size={15} /></span>
        <span class="rtext"><b>{gaveUpText(gaveUp)}</b><small>{t('attention.ssh.gaveUpWhen', { time: fmtClock(gaveUp.at), dur: fmtDowntime(gaveUp.at - gaveUp.since) })}</small></span>
        <button class="btn" onclick={() => app.restartPane(pane.id)}><Icon name="refresh" size={13} /> {t('attention.ssh.restart')}</button>
        <button class="btn ghost" onclick={() => app.closePane(pane.id)}>{t('attention.ssh.close')}</button>
      </div>
    {:else if exited && !rc}
      <div class="dead-bar">
        {live?.code !== undefined ? t('pane.exitedCode', { code: live.code }) : t('pane.exited')}
        <button class="btn" onclick={() => app.restartPane(pane.id)}><Icon name="refresh" size={13} /> {t('pane.restart')}</button>
        <button class="btn ghost" onclick={() => app.closePane(pane.id)}>{t('pane.closePane')}</button>
      </div>
    {/if}
    {#if dropOver}<div class="dropmark">{t('pane.dropHere')}</div>{/if}
  </div>
  {#if app.settings.paneMetrics}<PaneMetrics {pane} />{/if}
</section>

<style>
  .sleep { position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 10px; padding: 16px; text-align: center; background: color-mix(in srgb, var(--bg) 88%, transparent); z-index: 4; }
  .sleep .ricon { color: var(--muted); }
  .sleep .rtext { display: flex; flex-direction: column; gap: 3px; font-size: 12.5px; }
  .sleep .rtext small { color: var(--muted); font-size: 11.5px; max-width: 340px; }
  .sleep .sbtns { display: flex; gap: 8px; flex-wrap: wrap; justify-content: center; }
  .keptchip { font-size: 10.5px; color: var(--muted); border: 1px solid var(--border-strong); border-radius: 5px; padding: 0 5px; flex: none; }
  .keptbar { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; padding: 4px 10px; font-size: 12px; background: color-mix(in srgb, var(--warn) 14%, transparent); border-bottom: 1px solid var(--border); }
  .keptbar .btn { padding: 2px 9px; font-size: 11.5px; }
  .pane { display: flex; flex-direction: column; min-width: 0; min-height: 0; margin: 3px; background: var(--bg); border: 1px solid var(--border); border-radius: var(--radius); overflow: hidden; position: relative; }
  .pane.focused { border-color: color-mix(in srgb, var(--accent) 70%, transparent); box-shadow: 0 0 0 1px color-mix(in srgb, var(--accent) 25%, transparent); }
  .pane.bell .head { background: var(--accent-soft); }
  /* Attention marks win over the focus frame: they are what the user has to see. */
  .pane.markwait, .pane.markwait.focused { border-color: color-mix(in srgb, var(--bad) 75%, transparent); box-shadow: 0 0 0 1px color-mix(in srgb, var(--bad) 35%, transparent); }
  .pane.markdone, .pane.markdone.focused { border-color: color-mix(in srgb, var(--ok) 75%, transparent); box-shadow: 0 0 0 1px color-mix(in srgb, var(--ok) 35%, transparent); }
  :global(html.glass) .pane.markwait { box-shadow: 0 0 0 1px color-mix(in srgb, var(--bad) 60%, transparent), 0 0 0 3px var(--bg-g); }
  :global(html.glass) .pane.markdone { box-shadow: 0 0 0 1px color-mix(in srgb, var(--ok) 60%, transparent), 0 0 0 3px var(--bg-g); }
  .pane.markwait.focused, .pane.markdone.focused { box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent) 55%, transparent); }
  .donemark { flex: none; font-size: 10.5px; padding: 0 6px; border-radius: 9px; color: #0d1a0b; background: var(--ok); font-weight: 600; white-space: nowrap; }
  /* Glass: the pane does not paint (its header and body do, once each) and its margin is covered by a shadow
     without blur in the background color; square corners so those shadows fit without gaps between panes. */
  :global(html.glass) .pane { background: transparent; border-radius: 0; box-shadow: 0 0 0 3px var(--bg-g); }
  :global(html.glass) .pane.focused { box-shadow: 0 0 0 1px color-mix(in srgb, var(--accent) 25%, transparent), 0 0 0 3px var(--bg-g); }
  :global(html.glass) .head { background: var(--panel-g); }
  :global(html.glass) .body { background: var(--term-bg-g); }
  .head { display: flex; align-items: center; gap: 6px; height: 28px; padding: 0 5px 0 9px; background: var(--panel); border-bottom: 1px solid var(--border); cursor: grab; flex: none; }
  .head:active { cursor: grabbing; }
  .state { width: 7px; height: 7px; border-radius: 50%; background: var(--faint); flex: none; }
  .state.run { background: var(--ok); }
  .state.dead { background: var(--bad); }
  .kind { color: var(--muted); display: grid; }
  .rename { font: inherit; font-size: 12px; font-weight: 600; min-width: 80px; max-width: 260px; flex: 0 1 220px; padding: 1px 5px; border-radius: 4px; }
  .title { font-weight: 600; font-size: 12px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .otitle { color: var(--muted); font-size: 11.5px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; }
  .grow { flex: 1; }
  .agb { font-size: 10.5px; padding: 0 7px; border-radius: 9px; background: var(--raise); color: var(--ok); white-space: nowrap; }
  .agtok { font-size: 10.5px; color: var(--muted); white-space: nowrap; font-variant-numeric: tabular-nums; }
  /* The resource line gives way first (and ellipsizes) when the header is narrow. */
  .pres { min-width: 0; overflow: hidden; text-overflow: ellipsis; flex: 0 1000 auto; }
  /* Latency badge: same visual weight as .agtok, with a dot in the level color. */
  .lat { display: inline-flex; align-items: center; gap: 4px; font-size: 10.5px; color: var(--muted); white-space: nowrap; font-variant-numeric: tabular-nums; flex: none; cursor: default; }
  .lat .ld { width: 6px; height: 6px; border-radius: 50%; background: var(--faint); flex: none; }
  .lat.ok .ld { background: var(--ok); }
  .lat.warn .ld { background: var(--warn); }
  .lat.bad .ld { background: var(--bad); }
  .lat.bad { color: var(--bad); }
  .pane.flash .head { animation: orch-flash 1.5s ease-out; }
  @keyframes orch-flash { 0% { background: color-mix(in srgb, var(--ok) 38%, var(--panel)); } 100% { background: var(--panel); } }
  @media (prefers-reduced-motion: reduce) { .pane.flash .head { animation: none; background: color-mix(in srgb, var(--ok) 22%, var(--panel)); } }
  .dead-bar.reconnect { background: color-mix(in srgb, var(--warn) 14%, var(--panel)); border-top-color: color-mix(in srgb, var(--warn) 55%, transparent); color: var(--text); }
  .dead-bar.gaveup { background: color-mix(in srgb, var(--bad) 16%, var(--panel)); border-top-color: color-mix(in srgb, var(--bad) 60%, transparent); color: var(--text); }
  .dead-bar .rtext { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }
  .dead-bar .rtext b { font-weight: 600; font-size: 12.5px; }
  .dead-bar .rtext small { color: var(--muted); font-size: 11px; }
  .dead-bar .ricon { display: grid; color: var(--warn); flex: none; }
  .dead-bar.gaveup .ricon { color: var(--bad); }
  /* Thin countdown bar, stuck to the top edge of the strip. */
  .dead-bar .prog { position: absolute; left: 0; top: -1px; height: 2px; background: var(--warn); transition: width 0.25s linear; }
  /* transform (not left): the compositor animates it without restyling every frame. 30 % width: -100 %..333 % of itself. */
  .dead-bar .prog.indet { width: 30%; animation: orch-indet 1.2s ease-in-out infinite; }
  @keyframes orch-indet { 0% { transform: translateX(-100%); } 100% { transform: translateX(333.4%); } }
  @media (prefers-reduced-motion: reduce) { .dead-bar .prog { transition: none; } .dead-bar .prog.indet { animation: none; transform: none; left: 0; width: 100%; opacity: 0.5; } }
  /* Veil over the frozen terminal: dims without covering the strip (z 4) and still allows selecting and copying. */
  .veil { position: absolute; inset: 0; z-index: 2; pointer-events: none; background: color-mix(in srgb, var(--bg) 55%, transparent); backdrop-filter: grayscale(0.7); }
  .state.amber { background: var(--warn); box-shadow: 0 0 0 3px color-mix(in srgb, var(--warn) 25%, transparent); }
  .state.red { background: var(--bad); box-shadow: 0 0 0 3px color-mix(in srgb, var(--bad) 25%, transparent); }
  .sshdown { display: inline-grid; place-items: center; width: 18px; height: 16px; border-radius: 5px; flex: none; }
  .sshdown.amber { color: var(--warn); background: color-mix(in srgb, var(--warn) 16%, transparent); }
  .sshdown.red { color: var(--bad); background: color-mix(in srgb, var(--bad) 16%, transparent); }
  .agb.busy { color: var(--accent); background: var(--accent-soft); }
  .agb.waiting { color: #1a0a0b; background: var(--bad); font-weight: 600; }
  .acct-wrap { position: relative; }
  .chip { display: inline-flex; align-items: center; gap: 5px; padding: 1px 7px; border-radius: 10px; border: 1px solid var(--border-strong); font-size: 11.5px; color: var(--text); }
  .chip:hover { border-color: var(--accent); }
  .cdot { width: 8px; height: 8px; border-radius: 50%; flex: none; }
  .menu { position: absolute; top: 24px; left: 0; z-index: 30; min-width: 280px; background: var(--panel); border: 1px solid var(--border-strong); border-radius: 9px; padding: 5px; box-shadow: 0 16px 50px rgba(0, 0, 0, 0.55); cursor: default; }
  .mh { color: var(--muted); font-size: 11px; padding: 5px 8px 7px; }
  .mh code { color: var(--accent); }
  .mi { display: flex; align-items: center; gap: 9px; width: 100%; padding: 6px 8px; border-radius: 6px; text-align: left; }
  .mi:hover { background: var(--raise); }
  .mi.cur { background: var(--accent-soft); }
  .mt { display: grid; flex: 1; min-width: 0; }
  .mt small { color: var(--muted); font-size: 11px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .ck { color: var(--accent); font-size: 10px; }
  .mt small.lim { color: var(--warn); }
  .intag { font-style: normal; font-weight: 400; font-size: 10px; color: var(--muted); border: 1px solid var(--border-strong); border-radius: 4px; padding: 0 4px; margin-left: 6px; }
  /* "Next account in tag": the tag's name, shortened. */
  .tagbtn { width: auto; gap: 4px; padding: 0 6px; font-size: 10.5px; display: inline-flex; align-items: center; }
  .tagname { max-width: 90px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  /* Under the header while the agent waits on a Second Opinion call. */
  .consult { position: absolute; top: 0; right: 10px; z-index: 3; max-width: calc(100% - 20px); display: flex; align-items: center; gap: 5px; height: 20px; padding: 0 9px; font-size: 10.5px; color: var(--accent); background: var(--panel); border: 1px solid var(--border); border-top: none; border-radius: 0 0 7px 7px; box-shadow: 0 2px 6px rgba(0, 0, 0, 0.3); white-space: nowrap; overflow: hidden; }
  .consult span { overflow: hidden; text-overflow: ellipsis; min-width: 0; }
  /* A button now (opens the live viewer): same box as before, still floating, so the terminal never resizes. */
  .sibtn { width: auto; padding: 0 5px; font-size: 10px; font-weight: 700; letter-spacing: 0.04em; }
  .sibtn.on { color: var(--accent); }
  button.consult { font: inherit; font-size: 10.5px; line-height: 1; margin: 0; cursor: pointer; }
  button.consult:hover, button.consult.open { color: var(--text); border-color: color-mix(in srgb, var(--accent) 55%, var(--border)); }
  .body { position: relative; flex: 1; min-height: 0; padding: 4px 0 0 6px; background: var(--term-bg, var(--bg)); }
  .term { position: absolute; inset: 4px 0 0 6px; }
  .search { position: absolute; top: 6px; right: 14px; z-index: 5; display: flex; align-items: center; gap: 2px; background: var(--panel); border: 1px solid var(--border-strong); border-radius: 8px; padding: 4px; box-shadow: 0 8px 30px rgba(0, 0, 0, 0.5); }
  .search input { width: 190px; padding: 3px 7px; }
  .dead-bar { position: absolute; left: 0; right: 0; bottom: 0; z-index: 4; display: flex; align-items: center; gap: 10px; padding: 8px 12px; background: rgba(239, 107, 115, 0.12); border-top: 1px solid rgba(239, 107, 115, 0.4); color: #ffc2c6; backdrop-filter: blur(3px); }
  /* Does not intercept the mouse or the keyboard: if ssh asks for something, output arrives and the notice disappears. */
  .connecting { position: absolute; inset: 0; z-index: 3; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 8px; pointer-events: none; color: var(--muted); font-size: 12.5px; text-align: center; padding: 0 24px; }
  .connecting .ctext { color: var(--text); }
  .connecting .cslow { font-size: 11.5px; max-width: 360px; }
  .spin { width: 22px; height: 22px; border-radius: 50%; border: 2px solid var(--border-strong); border-top-color: var(--accent); animation: orch-spin 0.8s linear infinite; }
  @keyframes orch-spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .spin { animation-duration: 2.4s; } }
  .pane.drop { border-color: var(--accent); }
  .dropmark { position: absolute; inset: 0; z-index: 6; display: grid; place-items: center; background: rgba(245, 185, 66, 0.12); color: var(--accent); font-weight: 600; pointer-events: none; }
</style>
