<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { fly } from 'svelte/transition';
  import { app } from '../lib/store.svelte.ts';
  import type { AgentInfo, Tokens } from '../lib/backend.ts';
  import { cacheThresholds } from '../lib/settings.ts';
  import { t } from '../lib/i18n.ts';
  import { kindOf } from '../lib/agentkinds.ts';
  import { agentStatusText, consultText } from '../lib/agentstatus.ts';
  import Icon from './Icon.svelte';
  import { gitState } from '../lib/gitstate.svelte.ts';
  import { truncateBranch } from '../lib/gitinfo.ts';
  import AgentCard from './AgentCard.svelte';
  import { trackStatus } from '../lib/agentcard.ts';
  import type { StatusMark } from '../lib/agentcard.ts';

  /** Super Intelligence mode line of an agent's pane (null = not in the mode). */
  const siOf = (paneId: string) => { const p = app.paneById(paneId); return p ? app.siLineOf(p) : null; };
  let now = $state(Date.now() / 1000);
  let closed = $state<Record<string, boolean>>({});
  let armedId = $state<string | null>(null);
  let armTimer = 0;
  const dur = (ms: number) => (typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : ms);
  onMount(() => {
    // With the card open, the clock ticks every second (durations); otherwise every 5 s is enough for the cache.
    const t = setInterval(() => {
      if (card || Date.now() / 1000 - now >= 5) now = Date.now() / 1000;
      if (card) app.wantAgentCard(card.id); // a remote agent refreshes its card while it is open (throttled in the store)
    }, 1000);
    // Any scroll (sidebar included; the event does not bubble, hence capture) moves the row somewhere else.
    const onScroll = () => { if (card) hideCard(); };
    window.addEventListener('scroll', onScroll, true);
    // Esc in capture: the focused terminal (xterm) keeps the key and does not let it bubble.
    window.addEventListener('keydown', onKey, true);
    return () => { clearInterval(t); clearTimeout(armTimer); clearTimeout(openTimer); clearTimeout(closeTimer); window.removeEventListener('scroll', onScroll, true); window.removeEventListener('keydown', onKey, true); };
  });

  // ---------- floating card (AgentCard) ----------
  /** Since when each agent has been in its status: updated on every scan, even with the card closed. */
  let marks = $state<Record<string, StatusMark>>({});
  $effect(() => {
    const list = app.agents;
    marks = trackStatus(untrack(() => marks), list, Date.now() / 1000);
  });
  /** Open card: the agent's pane and the rectangle of its row. Only one at a time. */
  let card = $state<{ id: string; top: number; bottom: number; sideRight: number } | null>(null);
  let openTimer = 0;
  let closeTimer = 0;
  /** After Esc the card of the same agent does not reopen until the mouse leaves it. */
  let dismissed: string | null = null;
  const CLOSE_GRACE_MS = 150;

  function show(id: string, rowEl: HTMLElement) {
    const r = rowEl.getBoundingClientRect();
    const side = rowEl.closest('aside')?.getBoundingClientRect().right ?? r.right;
    card = { id, top: r.top, bottom: r.bottom, sideRight: side };
    app.wantAgentCard(id);
  }
  function enterAgent(id: string, rowEl: HTMLElement | null) {
    clearTimeout(closeTimer);
    if (!app.settings.agentCard || !rowEl || dismissed === id) return;
    if (card?.id === id) return;
    clearTimeout(openTimer);
    // If another card is already open, switch at once (no need to wait again).
    if (card) { show(id, rowEl); return; }
    openTimer = window.setTimeout(() => show(id, rowEl), app.settings.agentCardDelayMs);
  }
  function leaveAgent(id: string) {
    clearTimeout(openTimer);
    if (dismissed === id) dismissed = null;
    clearTimeout(closeTimer);
    closeTimer = window.setTimeout(() => (card = null), CLOSE_GRACE_MS);
  }
  function hideCard() { clearTimeout(openTimer); clearTimeout(closeTimer); card = null; }
  /** Keyboard: focusing the row with Tab opens it right away. */
  function focusAgent(e: FocusEvent, id: string, rowEl: HTMLElement | null) {
    const tgt = e.target as HTMLElement;
    if (!app.settings.agentCard || !rowEl || !tgt.matches(':focus-visible')) return;
    clearTimeout(closeTimer);
    show(id, rowEl);
  }
  function onKey(e: KeyboardEvent) {
    // Keep it: with the card open, Esc only closes it (in Claude's terminal, Esc would interrupt the agent).
    if (e.key === 'Escape' && card) { e.preventDefault(); e.stopPropagation(); dismissed = card.id; hideCard(); }
  }
  const rows: Record<string, HTMLElement> = {};
  // If the agent disappears or the setting is turned off, the card goes away.
  $effect(() => {
    if (card && (!app.settings.agentCard || !app.agents.some((a) => a.paneId === card?.id))) card = null;
  });

  /** Closes the agent's pane; with «confirmClose» a second click is needed (same as the pane button). */
  function closeAgent(id: string) {
    if (armedId === id || !app.settings.confirmClose) { armedId = null; app.closePane(id); return; }
    armedId = id;
    clearTimeout(armTimer);
    armTimer = window.setTimeout(() => (armedId = null), 2200);
  }

  const norm = (p?: string) => (p ?? '').replace(/\\/g, '/').toLowerCase();
  const accountOf = (a: AgentInfo) => app.claudeAccounts.find((x) => norm(x.dir) === norm(a.configDir));
  const k = (n: number) =>
    n >= 1e9 ? `${(n / 1e9).toFixed(1)}B` : n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1000 ? `${Math.round(n / 1000)}k` : String(n);
  /** New input = fresh input + cache writes (what you actually pay full price for). */
  const fresh = (t: Tokens) => t.input + t.cacheCreate;

  /** Text of the agent status (if the status has no key, it is shown as is). */

  /** Prompt cache: how long it has left before going cold and what rewriting it would cost. */
  function cache(a: AgentInfo) {
    if (!a.lastRequestAt || a.agent !== 'claude') return null;
    const left = a.cacheTtl - (now - a.lastRequestAt);
    if (left <= 0) return { cls: 'cold', text: t('agents.cache.cold', { n: k(a.ctxTokens) }) };
    const min = Math.ceil(left / 60);
    const th = cacheThresholds(app.settings.cacheWarnMin);
    return { cls: left < th.hot ? 'hot' : left < th.warm ? 'warm' : 'ok', text: t('agents.cache.minutes', { min }) };
  }

  const done = (a: AgentInfo) => a.todos.filter((t) => t.status === 'completed').length;
  const running = (a: AgentInfo) => a.subagents.filter((s) => s.state === 'running').length;
  const label = (a: AgentInfo) => app.paneById(a.paneId)?.title ?? kindOf(a.agent).name; // kinds: the product name of the descriptor
</script>

<div class="tree">
  {#each app.agents as a (a.paneId)}
    {@const acc = accountOf(a)}
    {@const c = cache(a)}
    <div class="ag" class:wait={a.status === 'waiting'} in:fly={{ x: -10, duration: dur(150) }}
      role="group"
      onpointerenter={() => enterAgent(a.paneId, rows[a.paneId])}
      onpointerleave={() => leaveAgent(a.paneId)}
      onfocusin={(e) => focusAgent(e, a.paneId, rows[a.paneId])}
      onfocusout={() => leaveAgent(a.paneId)}>
      <div class="row" bind:this={rows[a.paneId]}>
        <button class="chev" onclick={() => (closed[a.paneId] = !closed[a.paneId])} aria-label={t('agents.collapseAria')}>
          <Icon name={closed[a.paneId] ? 'right' : 'down'} size={11} />
        </button>
        <button class="main" onclick={() => { hideCard(); app.focusPane(a.paneId); }} title={app.settings.agentCard ? undefined : t('agents.goToTitle')}>
          <span class="st" class:busy={a.status === 'busy'} class:waiting={a.status === 'waiting'} class:idle={a.status === 'idle'}></span>
          <span class="txt">
            <span class="name">{label(a)}</span>
            <span class="sub">
              {#if acc}<span class="adot" style:background={acc.color}></span>{/if}{agentStatusText(a)}{a.ctxTokens ? ` · ${k(a.ctxTokens)}` : ''}{gitState.byPane[a.paneId]?.branch ? ` · ${truncateBranch(gitState.byPane[a.paneId]?.branch ?? '', 18)}` : ''}{a.title ? ` · ${a.title}` : ''}
            </span>
          </span>
        </button>
        <button class="xbtn" class:armed={armedId === a.paneId} title={t('agents.closeTitle')} aria-label={t('agents.closeAria')} onclick={() => closeAgent(a.paneId)}>
          {#if armedId === a.paneId}{t('agents.closeConfirm')}{:else}<Icon name="x" size={12} />{/if}
        </button>
      </div>

      {#if !closed[a.paneId]}
        <div class="det">
          {#if consultText(a)}<button class="cur consult" class:open={app.consultView?.paneId === a.paneId} title={`${consultText(a)}
${t('agents.live.openTitle')}`} onclick={() => app.openConsult(a)}><Icon name="bot" size={11} /> {consultText(a)}</button>{/if}
          {#if siOf(a.paneId)}{@const sl = siOf(a.paneId)!}<div class="cur si {sl.tone}" title={sl.title} data-testid="si-row"><b>{sl.badge}</b> {[sl.reason, sl.counts, sl.state, sl.quota].filter(Boolean).join(' · ')}</div>{/if}
          {#if a.current && !(consultText(a) && a.current.startsWith('Second Opinion:'))}<div class="cur"><Icon name="bolt" size={11} /> {a.current}</div>{/if}
          <div class="meta">
            {#if a.ctxTokens}<span>{t('agents.ctx', { n: k(a.ctxTokens) })}</span>{/if}
            {#if c}<span class="cache {c.cls}" title={app.settings.agentCard ? undefined : t('agents.cache.ttlTitle', { min: a.cacheTtl / 60 })}>{c.text}</span>{/if}
          </div>

          <!-- The main agent's tokens (context, ↑ input, ↓ output) are in its pane header. -->
          {#if a.subTokens?.requests}
            <div class="tok sub" title={app.settings.agentCard ? undefined : t('agents.subTokens.title', { requests: a.subTokens.requests, fresh: k(fresh(a.subTokens)), cached: k(a.subTokens.cacheRead) })}>
              <span>{t('agents.subTokens.label')}</span>
              <span>{t('agents.tokens.out', { n: k(a.subTokens.output) })}</span>
              <span class="dim">{t('agents.subTokens.requests', { n: k(a.subTokens.requests) })}</span>
            </div>
          {/if}

          {#if a.todos.length}
            <div class="h">{t('agents.tasks', { done: done(a), total: a.todos.length })}</div>
            {#each a.todos as t, i (i)}
              <div class="todo" class:okk={t.status === 'completed'} class:now={t.status === 'in_progress'}>
                <span class="mk">{t.status === 'completed' ? '✓' : t.status === 'in_progress' ? '◐' : '○'}</span>
                <span>{t.status === 'in_progress' && t.activeForm ? t.activeForm : t.content}</span>
              </div>
            {/each}
          {/if}

          {#if a.subagents.length}
            <div class="h">{t('agents.subagents', { n: running(a) })}</div>
            {#each a.subagents as s (s.id)}
              <div class="sub-line" class:open={app.subagentView?.paneId === a.paneId && app.subagentView?.subId === s.id}>
                <button class="sub-row" class:run={s.state === 'running'} onclick={() => app.openSubagent(a.paneId, s.id)} title={`${s.description}
${t('agents.sub.openTitle')}`}>
                  <span class="mk">{s.state === 'running' ? '◐' : '✓'}</span>
                  <span class="kind">{s.kind}</span>
                  <span class="desc">{s.description}</span>
                </button>
                <button class="sub-go" title={t('agents.sub.goToPane')} aria-label={t('agents.sub.goToPane')} onclick={() => app.focusPane(a.paneId)}>
                  <Icon name="terminal" size={11} />
                </button>
              </div>
            {/each}
          {/if}
        </div>
      {/if}
    </div>
  {/each}
</div>

{#if card}
  {@const ca = app.agents.find((x) => x.paneId === card?.id)}
  {#if ca}
    {@const acc = accountOf(ca)}
    <AgentCard
      a={ca}
      label={label(ca)}
      anchor={{ top: card.top, bottom: card.bottom }}
      sideRight={card.sideRight}
      account={acc ? { name: acc.name, color: acc.color } : undefined}
      cache={cache(ca)}
      branch={ca.remote ? (ca.remote.branch ?? undefined) : (gitState.byPane[ca.paneId]?.branch ?? undefined)}
      mark={marks[ca.paneId]}
      compactAt={app.settings.autoCompact && kindOf(ca.agent).autoCompact && !ca.remote ? app.settings.autoCompactCtxK * 1000 : null}
      statusText={agentStatusText(ca)}
      {now}
      onenter={() => clearTimeout(closeTimer)}
      onleave={() => leaveAgent(ca.paneId)}
    />
  {/if}
{/if}

<style>
  .ag { margin: 2px 6px 4px; border-radius: 7px; border: 1px solid transparent; }
  .ag.wait { border-color: rgba(239, 107, 115, 0.55); background: rgba(239, 107, 115, 0.06); }
  .row { display: flex; align-items: center; }
  .chev { color: var(--faint); width: 18px; display: grid; place-items: center; align-self: stretch; }
  .main { display: flex; align-items: center; gap: 8px; flex: 1; min-width: 0; padding: 5px 6px 5px 2px; border-radius: 6px; text-align: left; }
  .main:hover { background: var(--raise); }
  .xbtn { flex: none; margin: 0 4px 0 2px; min-width: 22px; height: 22px; padding: 0 5px; border-radius: 5px; display: grid; place-items: center; color: var(--faint); font-size: 11px; opacity: 0.55; }
  .row:hover .xbtn, .xbtn:focus-visible, .xbtn.armed { opacity: 1; }
  .xbtn:hover { color: var(--bad); background: var(--raise); }
  .xbtn.armed { background: var(--bad); color: #1a0a0b; font-weight: 600; }
  .st { width: 9px; height: 9px; border-radius: 50%; background: var(--faint); flex: none; }
  /* The ring goes in an ::after that only animates transform and opacity: the compositor moves it. With an animated box-shadow, every
     busy agent forced a restyle and repaint on the main thread at the monitor's refresh rate (measured at 240 Hz with
     6 agents: main thread 27-34 % → 9-14 %). */
  .st.busy { position: relative; background: var(--accent); animation: pulse 1.2s ease-in-out infinite; }
  .st.busy::after { content: ''; position: absolute; inset: 0; border-radius: 50%; background: var(--accent); opacity: 0; pointer-events: none; animation: ring 1.6s ease-out infinite; }
  @keyframes ring { 0% { transform: scale(1); opacity: 0.55; } 100% { transform: scale(2.55); opacity: 0; } }
  @keyframes orch-spin-mk { to { transform: rotate(360deg); } }
  .sub-row.run .mk { display: inline-block; animation: orch-spin-mk 1.4s linear infinite; }
  .ag { transition: border-color 0.15s, background 0.15s; }
  .ag:hover { background: color-mix(in srgb, var(--raise) 55%, transparent); }
  @media (prefers-reduced-motion: reduce) { .st.busy, .st.busy::after, .st.waiting, .sub-row.run .mk { animation: none; } }
  .st.waiting { background: var(--bad); animation: pulse 0.7s ease-in-out infinite; }
  .st.idle { background: var(--ok); }
  @keyframes pulse { 50% { opacity: 0.35; transform: scale(0.8); } }
  .txt { display: grid; min-width: 0; }
  .name { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sub { color: var(--muted); font-size: 11px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .adot { display: inline-block; width: 7px; height: 7px; border-radius: 50%; margin-right: 5px; vertical-align: 0; }
  .det { padding: 0 8px 6px 26px; display: grid; gap: 3px; }
  .cur { color: var(--accent); font-size: 11.5px; display: flex; gap: 5px; align-items: center; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  .cur.si { color: var(--muted); display: block; }
  .cur.si b { color: var(--accent); font-weight: 700; }
  .cur.si.warn { color: var(--warn); }
  button.cur.consult { font: inherit; font-size: 11.5px; text-align: left; padding: 0; border-radius: 4px; cursor: pointer; width: 100%; }
  button.cur.consult:hover, button.cur.consult.open { text-decoration: underline; }
  .meta { display: flex; gap: 8px; flex-wrap: wrap; font-size: 11px; color: var(--muted); }
  .tok { display: flex; gap: 9px; flex-wrap: wrap; font-size: 11px; color: var(--text); font-variant-numeric: tabular-nums; }
  .tok.sub { color: var(--info); }
  .tok .dim { color: var(--faint); }
  .cache.ok { color: var(--ok); }
  .cache.warm { color: var(--accent); }
  .cache.hot, .cache.cold { color: var(--bad); }
  .h { color: var(--faint); font-size: 10px; letter-spacing: 0.08em; font-weight: 600; margin-top: 5px; }
  .todo { display: flex; gap: 6px; font-size: 11.5px; color: var(--muted); }
  .todo.okk { color: var(--faint); text-decoration: line-through; }
  .todo.now { color: var(--text); }
  .mk { width: 12px; flex: none; text-align: center; }
  .sub-line { display: flex; align-items: center; min-width: 0; border-radius: 4px; }
  .sub-line.open { background: color-mix(in srgb, var(--accent) 14%, transparent); }
  .sub-go { flex: none; width: 20px; height: 20px; display: grid; place-items: center; color: var(--faint); border-radius: 4px; opacity: 0; }
  .sub-line:hover .sub-go, .sub-go:focus-visible { opacity: 0.8; }
  .sub-go:hover { color: var(--accent); background: var(--raise); opacity: 1; }
  .sub-row { flex: 1; display: flex; gap: 6px; align-items: center; font-size: 11.5px; color: var(--faint); text-align: left; padding: 1px 3px; border-radius: 4px; min-width: 0; }
  .sub-row:hover { background: var(--raise); }
  .sub-row.run { color: var(--text); }
  .sub-row.run .mk { color: var(--accent); }
  .kind { color: var(--info); flex: none; }
  .desc { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
