<script lang="ts">
  // Read-only side drawer with a Second Opinion consult as it happens: what was sent, the model's steps, the answer as it
  // arrives, account rotation, errors and the end. One tab per model when it is a panel. All text is painted as text nodes
  // (never as HTML): the answer comes from an outside model. It stays open with the final state after the consult ends.
  import { tick, untrack } from 'svelte';
  import { fly } from 'svelte/transition';
  import { app } from '../lib/store.svelte.ts';
  import * as be from '../lib/backend.ts';
  import { t } from '../lib/i18n.ts';
  import { atBottom, pollDelay } from '../lib/subtranscript.ts';
  import { pickCall, emptyLive, mergeLive, buildConsult, fmtElapsed, fmtClock, type LiveState, type ConsultStep } from '../lib/solive.ts';
  import Icon from './Icon.svelte';

  const dur = (ms: number) => (typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : ms);

  let files = $state<be.LiveFile[]>([]);
  let states = $state<Record<string, LiveState>>({});
  let selected = $state<string | null>(null);
  let failed = $state(false);
  let emptyPolls = $state(0);
  let follow = $state(true);
  let now = $state(Date.now());
  let listEl = $state<HTMLDivElement>();
  let panel = $state<HTMLElement>();

  const view = $derived(app.consultView);
  // What restarts the polling: another pane or other session folders (not the call time it fills in itself).
  const viewKey = $derived(view ? `${view.paneId}|${view.keys.join(',')}` : null);
  const agent = $derived(view ? app.agentOf(view.paneId) : undefined);
  const stillConsulting = $derived(!!agent && agent.status === 'busy' && (agent.consulting?.length ?? 0) > 0);
  const current = $derived(files.find((f) => f.file === selected) ?? files[0]);
  const cv = $derived(buildConsult(current ? (states[current.file]?.events ?? []) : []));
  const fileRunning = (f: be.LiveFile) => {
    const st = states[f.file];
    const ended = (st?.events ?? []).some((e) => e.kind === 'end');
    return !ended && !(st?.done ?? f.done) && stillConsulting;
  };
  const running = $derived(current ? fileRunning(current) : stillConsulting);
  const endOk = $derived(cv.end ? cv.end.ok !== false : !cv.error);
  const elapsed = $derived(cv.end?.ms ?? (cv.start ? (running ? now : (states[current?.file ?? '']?.events.at(-1)?.t ?? now)) - cv.start.t : 0));
  const tabLabel = (f: be.LiveFile) => buildConsult(states[f.file]?.events ?? []).start?.label ?? f.model;

  // Polls the file list and every file of the call (incrementally) every 1.5 s while open and visible; slower once done.
  $effect(() => {
    if (!viewKey) return;
    const v = untrack(() => app.consultView);
    if (!v) return;
    const paneId = v.paneId, keys = v.keys.slice();
    untrack(() => { files = []; states = {}; selected = null; failed = false; emptyPolls = 0; follow = true; });
    let alive = true;
    let timer = 0;
    const allDone = () => files.length > 0 && files.every((f) => !fileRunning(f));
    const schedule = () => {
      clearTimeout(timer);
      const d = pollDelay(true, !document.hidden, allDone());
      if (d != null) timer = window.setTimeout(() => void poll(), d);
    };
    async function poll() {
      if (!alive) return;
      try {
        const list = await be.soLiveList(keys);
        if (!alive) return;
        const cur = untrack(() => app.consultView);
        if (!cur || cur.paneId !== paneId) return;
        const group = pickCall(list, cur.callMs, untrack(() => stillConsulting));
        if (cur.callMs == null && group.callMs != null) app.consultView = { ...cur, callMs: group.callMs };
        emptyPolls = group.files.length ? 0 : emptyPolls + 1;
        for (const f of group.files) {
          const st = states[f.file] ?? emptyLive();
          if (st.done && st.events.some((e) => e.kind === 'end')) continue;
          const chunk = await be.soLiveRead(f.key, f.file, st.offset);
          if (!alive) return;
          states = { ...states, [f.file]: mergeLive(st, chunk) };
        }
        files = group.files;
        failed = false;
      } catch {
        if (!alive) return;
        failed = true;
      }
      schedule();
    }
    const onVis = () => { if (!document.hidden) { clearTimeout(timer); void poll(); } };
    document.addEventListener('visibilitychange', onVis);
    const clock = window.setInterval(() => { now = Date.now(); }, 1000);
    untrack(() => { void poll(); });
    void tick().then(() => panel?.focus());
    return () => { alive = false; clearTimeout(timer); clearInterval(clock); document.removeEventListener('visibilitychange', onVis); };
  });

  // Demo screenshots: open on load (`?consult=2&consultOpen=1`).
  let demoOpened = false;
  $effect(() => {
    if (demoOpened || !be.demoOpenConsult()) return;
    const a = app.agents.find((x) => (x.consulting?.length ?? 0) > 0);
    if (a) { demoOpened = true; app.openConsult(a); }
  });

  // Auto-scroll to the end while «follow» is on.
  $effect(() => {
    void cv.steps.length; void cv.answer.length;
    if (!follow || !listEl) return;
    void tick().then(() => { if (follow && listEl) listEl.scrollTop = listEl.scrollHeight; });
  });

  function onScroll() {
    if (!listEl) return;
    follow = atBottom(listEl.scrollTop, listEl.clientHeight, listEl.scrollHeight);
  }

  function close() { app.consultView = null; }

  function onWindowKey(e: KeyboardEvent) {
    if (e.key !== 'Escape' || !app.consultView) return;
    if ((e.target as HTMLElement)?.closest?.('.xterm')) return;
    if (app.settingsOpen || app.hostDialog || app.accountDialog || app.paletteOpen || app.hostKeyPrompt) return;
    e.preventDefault();
    close();
  }
  function stepText(s: ConsultStep): string {
    if (s.kind === 'rotate') return t('agents.live.rotate', { account: s.account ?? '?', reason: s.text });
    if (s.kind === 'account') return t('agents.live.account', { account: s.account ?? '?' });
    if (s.kind === 'resume') return t('agents.live.resume', { what: s.text });
    if (s.kind === 'thinking' && !s.text && s.tokens != null) return t('agents.live.thought', { n: s.tokens });
    return s.text;
  }
  const k = (n?: number | null) => (n == null ? '?' : n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));
</script>

<svelte:window onkeydown={onWindowKey} />

{#if view}
  <aside class="drawer" bind:this={panel} tabindex="-1" aria-label={t('agents.live.aria')} transition:fly={{ x: 420, duration: dur(180) }}>
    <header>
      <div class="top">
        <span class="mk" class:run={running} class:bad={!running && !endOk}>{running ? '◐' : endOk ? '✓' : '✕'}</span>
        <span class="kind"><Icon name="bot" size={12} /> {cv.start?.label ?? t('agents.live.title')}</span>
        <span class="state" class:run={running} class:bad={!running && !endOk}>{running ? t('agents.live.running') : cv.start ? (endOk ? t('agents.live.done') : t('agents.live.failed')) : ''}</span>
        {#if cv.start}<span class="el">{fmtElapsed(elapsed)}</span>{/if}
        <span class="ro">{t('agents.sub.readOnly')}</span>
        <span class="sp"></span>
        <button class="follow" class:on={follow} aria-pressed={follow} title={t('agents.sub.followTitle')} onclick={() => (follow = !follow)}>{t('agents.sub.follow')}</button>
        <button class="x" title={t('agents.sub.close')} aria-label={t('agents.sub.close')} onclick={close}><Icon name="x" size={13} /></button>
      </div>
      {#if files.length > 1}
        <div class="tabs" role="tablist">
          {#each files as f (f.file)}
            {@const r = fileRunning(f)}
            <button role="tab" class="tab" class:on={f.file === current?.file} aria-selected={f.file === current?.file} onclick={() => (selected = f.file)}>
              <span class="tm" class:run={r}>{r ? '◐' : '✓'}</span>{tabLabel(f)}
            </button>
          {/each}
        </div>
      {/if}
    </header>

    <div class="list" bind:this={listEl} onscroll={onScroll} role="log" aria-live="off">
      {#if !current}
        <div class="note">{emptyPolls >= 3 ? t('agents.live.none') : t('agents.live.waiting')}</div>
      {/if}
      {#if cv.start}
        <div class="ev sent">
          <div class="lbl">{cv.start.thread ? t('agents.live.followUp', { turn: cv.start.turn ?? '?' }) : t('agents.live.sent')}<span class="ts">{fmtClock(cv.start.t)}</span></div>
          {#if cv.start.question}<div class="txt">{cv.start.question}</div>{/if}
          <div class="meta">
            <span>{cv.start.modelId ?? cv.start.model}</span>
            {#if cv.start.thread}<span title={t('agents.live.threadTitle')}>{t('agents.live.thread', { id: cv.start.thread })}</span>{/if}
            {#if cv.start.chars}<span>{t('agents.live.sentMeta', { chars: cv.start.chars.toLocaleString() })}</span>{/if}
            {#if cv.start.images}<span>{t('agents.live.images', { n: cv.start.images })}</span>{/if}
            {#if cv.start.folder}<span class="path" title={cv.start.folder}>{t('agents.live.folder', { folder: cv.start.folder })}</span>{/if}
          </div>
          {#if cv.start.folderNote}<div class="meta">{cv.start.folderNote}</div>{/if}
          {#if cv.start.imagesNote}<div class="meta">{cv.start.imagesNote}</div>{/if}
        </div>
        <div class="lbl sec">{t('agents.live.steps')}</div>
        {#if !cv.steps.length}<div class="note">{t('agents.live.noSteps')}</div>{/if}
        {#each cv.steps as s, i (i)}
          <div class="step {s.kind}">
            {#if s.kind === 'tool'}<Icon name="bolt" size={11} />{:else if s.kind === 'rotate' || s.kind === 'resume'}<span class="ic">↻</span>{:else if s.kind === 'thinking'}<span class="ic">…</span>{:else}<span class="ic">·</span>{/if}
            <span class="st">{stepText(s)}</span>
            <span class="ts">{fmtClock(s.t)}</span>
          </div>
        {/each}
        {#if cv.error}
          <div class="ev"><div class="res err"><div class="lbl">{t('agents.live.error')}</div><pre>{cv.error}</pre></div></div>
        {/if}
        {#if cv.answer || !cv.error}
          <div class="ev answer">
            <div class="lbl">{cv.final || !running ? t('agents.live.answer') : t('agents.live.answering')}</div>
            {#if cv.answer}<div class="txt">{cv.answer}</div>{:else}<div class="note left">{t('agents.live.noAnswer')}</div>{/if}
          </div>
        {/if}
        {#if cv.end}
          <div class="meta end">
            <span>{t('agents.live.endMeta', { s: fmtElapsed(cv.end.ms ?? 0), account: cv.end.account || '-' })}</span>
            {#if cv.end.inputTokens != null || cv.end.outputTokens != null}<span>{t('agents.live.tokens', { inp: k(cv.end.inputTokens), out: k(cv.end.outputTokens) })}</span>{/if}
            {#if cv.end.cachedTokens}<span title={t('agents.live.cachedTitle')}>{t('agents.live.cached', { n: k(cv.end.cachedTokens) })}</span>{/if}
            {#if cv.end.note}<span>{cv.end.note}</span>{/if}
          </div>
        {/if}
      {/if}
      {#if failed}<div class="note bad">{t('agents.live.failedRead')}</div>{/if}
    </div>
  </aside>
{/if}

<style>
  .drawer { position: fixed; top: var(--caption-h); right: 0; bottom: 0; width: min(440px, 100vw); z-index: 50; display: flex; flex-direction: column; background: var(--panel); border-left: 1px solid var(--border-strong); box-shadow: -14px 0 40px rgba(0, 0, 0, 0.45); outline: none; }
  header { padding: 8px 10px 8px 12px; border-bottom: 1px solid var(--border); display: grid; gap: 6px; flex: none; }
  .top { display: flex; align-items: center; gap: 7px; min-width: 0; }
  .sp { flex: 1; }
  .mk { width: 12px; text-align: center; color: var(--ok); }
  .mk.bad, .state.bad { color: var(--bad); }
  .mk.run { color: var(--accent); display: inline-block; animation: orch-spin-live 1.4s linear infinite; }
  @keyframes orch-spin-live { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .mk.run, .tm.run { animation: none; } }
  .kind { color: var(--info); font-weight: 600; font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; display: inline-flex; align-items: center; gap: 4px; min-width: 0; }
  .state { font-size: 11px; color: var(--muted); }
  .state.run { color: var(--accent); }
  .el { font-size: 11px; color: var(--muted); font-variant-numeric: tabular-nums; }
  .ro { font-size: 10px; color: var(--faint); border: 1px solid var(--border); border-radius: 4px; padding: 0 5px; }
  .follow { font-size: 11px; color: var(--muted); border: 1px solid var(--border); border-radius: 5px; padding: 1px 8px; }
  .follow.on { color: var(--accent); border-color: color-mix(in srgb, var(--accent) 50%, transparent); background: var(--accent-soft); }
  .x { width: 22px; height: 22px; display: grid; place-items: center; border-radius: 5px; color: var(--muted); }
  .x:hover { background: var(--raise); color: var(--text); }
  .tabs { display: flex; gap: 4px; flex-wrap: wrap; }
  .tab { font-size: 11.5px; color: var(--muted); border: 1px solid var(--border); border-radius: 5px; padding: 2px 8px; display: inline-flex; gap: 5px; align-items: center; }
  .tab.on { color: var(--text); background: var(--raise); border-color: var(--border-strong); }
  .tm { color: var(--ok); font-size: 10px; }
  .tm.run { color: var(--accent); display: inline-block; animation: orch-spin-live 1.4s linear infinite; }
  .list { flex: 1; min-height: 0; overflow-y: auto; padding: 8px 10px 12px; display: flex; flex-direction: column; gap: 6px; }
  .note { color: var(--faint); font-size: 11.5px; text-align: center; padding: 4px 0; }
  .note.left { text-align: left; }
  .note.bad { color: var(--bad); }
  .ev { font-size: 12px; min-width: 0; }
  .lbl { display: flex; justify-content: space-between; color: var(--faint); font-size: 10px; letter-spacing: 0.06em; text-transform: uppercase; }
  .lbl.sec { margin-top: 4px; }
  .ts { color: var(--faint); font-size: 10px; margin-left: auto; font-variant-numeric: tabular-nums; flex: none; }
  .txt { white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text); line-height: 1.45; }
  .ev.sent { background: var(--raise); border-radius: 6px; padding: 6px 8px; display: grid; gap: 4px; }
  .ev.sent .txt { color: var(--muted); }
  .meta { display: flex; flex-wrap: wrap; gap: 4px 10px; font-size: 11px; color: var(--faint); min-width: 0; }
  .meta .path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 100%; }
  .meta.end { margin-top: 2px; }
  .step { display: flex; align-items: center; gap: 6px; font-size: 11.5px; min-width: 0; color: var(--muted); }
  .step.tool { color: var(--accent); }
  .step.tool .st { font-family: var(--mono, ui-monospace, Consolas, monospace); font-size: 11px; color: var(--muted); }
  .step.rotate, .step.resume { color: var(--warn, #e0b050); }
  .step.text .st { white-space: pre-wrap; overflow-wrap: anywhere; }
  .step .st { overflow: hidden; text-overflow: ellipsis; min-width: 0; }
  .step:not(.text) .st { white-space: nowrap; }
  .ic { width: 11px; text-align: center; flex: none; }
  .ev.answer { border-left: 2px solid color-mix(in srgb, var(--accent) 60%, transparent); padding-left: 8px; margin-top: 4px; display: grid; gap: 3px; }
  .res { border-left: 2px solid var(--border-strong); padding-left: 8px; }
  .res.err { border-left-color: var(--bad); }
  .res pre { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; color: #ffc2c6; font-family: var(--mono, ui-monospace, Consolas, monospace); font-size: 11px; line-height: 1.4; }
</style>
