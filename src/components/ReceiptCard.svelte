<script lang="ts">
  // Receipt of a subagent inside its drawer: facts computed by the backend from the transcript (no model). All text is
  // painted as text nodes; warnings are highlighted.
  import * as be from '../lib/backend.ts';
  import { t, tk } from '../lib/i18n.ts';
  import { fmtDuration, receiptWarnings, receiptLevel, moreCount, warningKey, type Receipt, type WarningCode } from '../lib/guard.ts';
  import Icon from './Icon.svelte';

  let { paneId, subId, running }: { paneId: string; subId: string; running: boolean } = $props();

  let r = $state<Receipt | null>(null);
  let open = $state(true);

  // Loaded when the drawer opens, refreshed every 5 s while the subagent runs and once more when it finishes. Hidden, the
  // refresh pauses; visible again, it reads at once and goes on (one read at a time).
  $effect(() => {
    const [p, s, live] = [paneId, subId, running];
    let alive = true;
    let timer = 0;
    let busy = false;
    async function load() {
      if (busy) return;
      busy = true;
      clearTimeout(timer); timer = 0;
      try {
        const x = await be.agentReceipt(p, s);
        if (alive) r = x;
      } catch {
        if (alive) r = null;
      } finally {
        busy = false;
      }
      if (alive && live && !document.hidden) timer = window.setTimeout(() => void load(), 5000);
    }
    const onVis = () => { if (alive && live && !document.hidden) void load(); };
    if (live) document.addEventListener('visibilitychange', onVis);
    void load();
    return () => { alive = false; clearTimeout(timer); document.removeEventListener('visibilitychange', onVis); };
  });

  const warns = $derived(receiptWarnings(r));
  const level = $derived(receiptLevel(r));

  function warnText(c: WarningCode, x: Receipt): string {
    const n = c === 'dirty-after-test' ? x.dirtyCount : c === 'no-tests' ? x.codeEdits : c === 'failed-unretried' ? x.failedCount
      : c === 'test-erosion' ? (x.erosionCount ?? 0) : c === 'risky-unvalidated' ? (x.riskyCount ?? 0) : x.outsideCount;
    return tk(`guard.receipt.w.${warningKey(c)}`, { n, root: x.root });
  }
  function details(c: WarningCode, x: Receipt): { items: string[]; more: number } {
    if (c === 'test-erosion') return { items: x.erosionFiles ?? [], more: moreCount((x.erosionFiles ?? []).length, x.erosionCount ?? 0) };
    if (c === 'risky-unvalidated') return { items: x.risky ?? [], more: moreCount((x.risky ?? []).length, x.riskyCount ?? 0) };
    if (c === 'zero-tests' || c === 'no-test-evidence' || c === 'output-truncated') return { items: x.unproven ? [x.unproven.cmd] : [], more: 0 };
    if (c === 'dirty-after-test') return { items: x.dirtyAfterTest, more: moreCount(x.dirtyAfterTest.length, x.dirtyCount) };
    if (c === 'outside-writes') return { items: x.outside, more: moreCount(x.outside.length, x.outsideCount) };
    if (c === 'failed-unretried') return { items: x.failedUnretried.map((f) => (f.exit == null ? f.cmd : `${f.cmd} (${t('guard.receipt.exit', { code: f.exit })})`)), more: moreCount(x.failedUnretried.length, x.failedCount) };
    return { items: [], more: 0 };
  }
  function runText(x: Receipt): string {
    const l = x.lastRun;
    if (!l) return '';
    const how = tk(`guard.receipt.outcome.${l.outcome}`);
    const extra = l.masked ? t('guard.receipt.masked') : l.exit != null ? t('guard.receipt.exit', { code: l.exit }) : '';
    return extra ? `${how} · ${extra}` : how;
  }
</script>

<section class="rc {level}" aria-label={t('guard.receipt.title')}>
  <button type="button" class="head" title={t('guard.receipt.hint')} aria-expanded={open} aria-label={t('guard.receipt.toggle')} onclick={() => (open = !open)}>
    <Icon name="check" size={12} />
    <span class="ttl">{t('guard.receipt.title')}</span>
    {#if r}
      <span class="sum">{tk(`guard.receipt.ended.${r.ended}`)} · {t('guard.receipt.calls', { n: r.toolCalls })}{r.durationSecs != null ? ` · ${fmtDuration(r.durationSecs)}` : ''}</span>
      {#if warns.length}<span class="badge">{warns.length}</span>{/if}
    {:else}
      <span class="sum">{t('guard.receipt.failed')}</span>
    {/if}
  </button>
  {#if open && r}
    <div class="body">
      {#if r.lastRun}
        <div class="row">{t('guard.receipt.runs', { total: r.runsTotal, passed: r.runsPassed, failed: r.runsFailed, unknown: r.runsUnknown })}</div>
        <div class="row"><span class="k">{t('guard.receipt.last')}</span> <code>{r.lastRun.cmd}</code> <span class="out {r.lastRun.outcome}">{runText(r)}</span></div>
      {:else}
        <div class="row">{t('guard.receipt.noRuns')}</div>
      {/if}
      {#each warns as c (c)}
        {@const d = details(c, r)}
        <div class="warn" role="alert">
          <span class="wi">!</span>
          <div>
            <div>{warnText(c, r)}</div>
            {#if d.items.length}<div class="items">{#each d.items as it, i (i)}<code>{it}</code>{/each}{#if d.more}<span class="more">{t('guard.receipt.more', { n: d.more })}</span>{/if}</div>{/if}
          </div>
        </div>
      {/each}
      {#if !warns.length && r.ended !== 'running'}<div class="row fine">{t('guard.receipt.clean')}</div>{/if}
      {#if r.git.length}
        <div class="row"><span class="k">{t('guard.receipt.git')}</span> {#each r.git as g (g.op)}<code class:danger={g.flags.includes('force') || g.flags.includes('hard')}>{g.op} ×{g.count}{g.flags.length ? ` [${g.flags.join(', ')}]` : ''}</code>{/each}</div>
      {/if}
      {#if r.notCounted?.length}
        <div class="row dim">{t('guard.receipt.notCounted', { n: r.notCountedCount ?? r.notCounted.length })} {#each r.notCounted as c, i (i)}<code>{c}</code>{/each}</div>
      {/if}
      {#if r.unrecognised > 0}<div class="row dim">{t('guard.receipt.unrecognised', { n: r.unrecognised })}</div>{/if}
      <div class="row dim">{t('guard.receipt.hint')}</div>
    </div>
  {/if}
</section>

<style>
  .rc { border: 1px solid var(--border); border-radius: 6px; background: var(--raise); font-size: 11.5px; min-width: 0; }
  .rc.bad { border-color: color-mix(in srgb, var(--bad) 55%, transparent); }
  .rc.ok { border-color: color-mix(in srgb, var(--ok) 45%, transparent); }
  .head { display: flex; align-items: center; gap: 6px; width: 100%; padding: 4px 8px; color: var(--muted); text-align: left; min-width: 0; }
  .ttl { font-weight: 600; color: var(--text); flex: none; }
  .sum { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; flex: 1; }
  .badge { flex: none; min-width: 16px; height: 16px; padding: 0 4px; border-radius: 8px; background: var(--bad); color: #1a0a0b; font-weight: 700; font-size: 10.5px; display: grid; place-items: center; }
  .body { padding: 2px 8px 7px; display: grid; gap: 4px; border-top: 1px solid var(--border); max-height: 38vh; overflow-y: auto; }
  .row { color: var(--muted); overflow-wrap: anywhere; line-height: 1.4; }
  .row.dim { color: var(--faint); font-size: 10.5px; }
  .row.fine { color: var(--ok); }
  .k { color: var(--faint); text-transform: uppercase; font-size: 10px; letter-spacing: 0.06em; }
  code { font-family: var(--mono, ui-monospace, Consolas, monospace); font-size: 11px; color: var(--text); background: color-mix(in srgb, var(--border) 60%, transparent); border-radius: 3px; padding: 0 4px; margin-right: 4px; overflow-wrap: anywhere; }
  code.danger { color: var(--bad); }
  .out.pass { color: var(--ok); }
  .out.fail { color: var(--bad); font-weight: 600; }
  .out.unknown { color: var(--accent); }
  .warn { display: flex; gap: 6px; align-items: flex-start; color: #ffc2c6; background: color-mix(in srgb, var(--bad) 13%, transparent); border-left: 2px solid var(--bad); border-radius: 3px; padding: 3px 6px; line-height: 1.4; overflow-wrap: anywhere; }
  .wi { flex: none; font-weight: 700; color: var(--bad); }
  .items { margin-top: 2px; display: flex; flex-wrap: wrap; gap: 3px 0; }
  .more { color: var(--muted); }
</style>
