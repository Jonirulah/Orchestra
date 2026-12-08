<script lang="ts">
  // Settings → Rules: the switches of subagent receipts and guard rules, the list of rules (on/off, times fired, last
  // time) and the recent firings. Rules are edited by the user in their JSON files; here they are only turned on or off.
  import { onMount } from 'svelte';
  import { app } from '../lib/store.svelte.ts';
  import * as be from '../lib/backend.ts';
  import { sftpPick } from '../lib/sftpbackend.ts';
  import { t, tk } from '../lib/i18n.ts';
  import { fmtWhen, type GuardState, type GuardRule } from '../lib/guard.ts';
  import Toggle from './Toggle.svelte';

  let st = $state<GuardState | null>(null);
  let msg = $state('');

  async function run(job: () => Promise<GuardState>) {
    try {
      st = await job();
      msg = '';
      // The --settings path of new Claude panes may change (hooks-only file when usage capture is off).
      app.refreshClaudeSettings();
    } catch (e) {
      msg = t('guard.failed', { error: e instanceof Error ? e.message : String(e) });
    }
  }
  const reload = () => run(() => be.guardState());
  onMount(() => { void reload(); });

  function meta(r: GuardRule): string {
    return [
      r.project ? t('guard.scope.project', { path: r.project }) : t('guard.scope.global'),
      r.repeat ? t('guard.repeat.always') : t('guard.repeat.once'),
      r.expires && !r.expired ? t('guard.expires', { date: r.expires }) : '',
      r.source,
      r.date,
    ].filter(Boolean).join(' · ');
  }

  async function addProject() {
    const p = await sftpPick(true);
    if (p[0]) await run(() => be.guardAddProject(p[0]));
  }
</script>

<p class="hint intro">{t('guard.intro')}</p>

{#if st}
  <div class="s-row">
    <div class="lbl"><b>{t('guard.receipts.label')}</b><small>{t('guard.receipts.hint')}</small></div>
    <div class="ctl"><Toggle value={st.receipts} label={t('guard.receipts.label')} onchange={(v) => run(() => be.guardSetConfig({ receipts: v }))} /></div>
  </div>
  <div class="s-row">
    <div class="lbl"><b>{t('guard.rules.label')}</b><small>{t('guard.rules.hint')}</small></div>
    <div class="ctl"><Toggle value={st.rulesOn} label={t('guard.rules.label')} onchange={(v) => run(() => be.guardSetConfig({ rules: v }))} /></div>
  </div>

  <div class="s-row stack">
    <div class="lbl"><b>{t('guard.rules.title')}</b><small>{t('guard.howto')}</small></div>
    {#if st.rules.length}
      <table class="rules" class:off={!st.rulesOn}>
        <thead><tr><th></th><th>{t('guard.col.rule')}</th><th>{t('guard.col.when')}</th><th>{t('guard.col.fired')}</th></tr></thead>
        <tbody>
          {#each st.rules as r (r.key)}
            <tr class:disabled={!r.enabled || r.expired}>
              <td class="sw"><Toggle value={r.enabled} label={t('guard.ruleToggle', { id: r.id })} onchange={(v) => run(() => be.guardSetRule(r.key, v))} /></td>
              <td>
                <div class="id"><span class="act {r.action}">{tk(`guard.action.${r.action}`)}</span> <code>{r.id}</code></div>
                <div class="m">{r.message}</div>
                <div class="meta">{meta(r)}{#if r.expired} <span class="bad">{t('guard.expired', { date: r.expires })}</span>{/if}</div>
              </td>
              <td class="when"><code>{r.when}</code></td>
              <td class="fired">
                {#if r.count > 0}<b>{t('guard.firedCount', { n: r.count })}</b><small>{t('guard.firedLast', { when: fmtWhen(r.last) })}</small>{:else}<small>{t('guard.never')}</small>{/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {:else}
      <p class="s-state">{t('guard.rules.empty')}</p>
    {/if}
    {#if st.errors.length}
      <div class="errs" role="alert">
        <b>{t('guard.errors.title')}</b>
        {#each st.errors as e, i (i)}<div><code>{e.file}</code> <code>{e.rule || t('guard.errors.file')}</code> {e.message}</div>{/each}
      </div>
    {/if}
    <div class="s-actions">
      <button type="button" class="btn" onclick={() => void be.guardOpenDir()}>{t('guard.openDir')}</button>
      <button type="button" class="btn" onclick={addProject}>{t('guard.addProject')}</button>
      <button type="button" class="btn" onclick={reload}>{t('guard.reload')}</button>
    </div>
    <small class="note">{t('guard.applies')} {st.hookReceipts ? t('guard.hooks.receipts') : ''} {st.hookRules ? t('guard.hooks.rules') : ''}{!st.hookReceipts && !st.hookRules ? t('guard.hooks.none') : ''}</small>
    <div class="s-path"><code>{st.dir}</code></div>
  </div>

  {#if msg}<p class="s-msg err" role="status">{msg}</p>{/if}

  <div class="s-row stack">
    <div class="lbl"><b>{t('guard.log.title')}</b></div>
    {#if st.log.length}
      <table class="log">
        <tbody>
          {#each st.log as f, i (f.ts + i)}
            <tr>
              <td class="ts">{fmtWhen(f.ts)}</td>
              <td><span class="act {f.action}">{f.action === 'block' ? t('guard.action.block') : t('guard.action.warn')}</span> <code>{f.rule}</code></td>
              <td><code>{f.tool}</code></td>
              <td class="what" title={f.what}>{f.what}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {:else}
      <p class="s-state">{t('guard.log.empty')}</p>
    {/if}
  </div>
{/if}

<style>
  .intro { margin: 0 0 6px; line-height: 1.5; }
  table { width: 100%; border-collapse: collapse; font-size: 12px; }
  th { text-align: left; font-weight: 600; color: var(--faint); font-size: 10.5px; text-transform: uppercase; letter-spacing: 0.06em; padding: 4px 8px 4px 0; border-bottom: 1px solid var(--border); }
  td { padding: 7px 8px 7px 0; border-bottom: 1px solid var(--border); vertical-align: top; min-width: 0; }
  .rules.off { opacity: 0.55; }
  tr.disabled .m, tr.disabled .when code, tr.disabled .id code { color: var(--faint); }
  .sw { width: 44px; }
  .id code { font-weight: 600; color: var(--text); }
  .m { color: var(--text); margin: 2px 0; overflow-wrap: anywhere; line-height: 1.4; }
  .meta { color: var(--faint); font-size: 11px; overflow-wrap: anywhere; }
  .meta .bad { color: var(--bad); }
  .when { width: 34%; }
  .when code, .what { color: var(--muted); overflow-wrap: anywhere; word-break: break-word; font-size: 11px; }
  .fired { width: 110px; white-space: nowrap; }
  .fired b { display: block; color: var(--text); }
  .fired small { color: var(--faint); }
  code { font-family: var(--mono, ui-monospace, Consolas, monospace); font-size: 11px; }
  .act { font-size: 10px; text-transform: uppercase; letter-spacing: 0.05em; border-radius: 4px; padding: 0 5px; border: 1px solid var(--border-strong); color: var(--accent); }
  .act.block { color: var(--bad); border-color: color-mix(in srgb, var(--bad) 55%, transparent); }
  .errs { border-left: 2px solid var(--bad); padding: 4px 8px; font-size: 11.5px; color: #ffc2c6; display: grid; gap: 3px; background: color-mix(in srgb, var(--bad) 10%, transparent); border-radius: 3px; overflow-wrap: anywhere; }
  .log .ts { width: 118px; color: var(--faint); font-variant-numeric: tabular-nums; white-space: nowrap; }
  .log .what { max-width: 0; width: 45%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .note { color: var(--faint); }
</style>
