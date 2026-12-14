<script lang="ts">
  import SameAsField from './SameAsField.svelte';
  import { limitText } from '../lib/acclimits.ts';
  import { app } from '../lib/store.svelte.ts';
  import { statusText, statusTone } from '../lib/usageQuery.ts';
  import type { UsageResult } from '../lib/usageQuery.ts';
  import { onMount } from 'svelte';
  import { ACCOUNT_COLORS, providerLabel, providerOf } from '../lib/model.ts';
  import { kindOf } from '../lib/agentkinds.ts';
  import type { Account } from '../lib/model.ts';
  import { statusLabel, statusTone as loginTone } from '../lib/providers.ts';
  import { t } from '../lib/i18n.ts';
  import Icon from './Icon.svelte';
  import { ctxmenu } from '../lib/ctxmenu.svelte.ts';
  import { isMenuKey } from '../lib/ctxmenu.ts';
  import { accountMenuFor } from '../lib/ctxaccount.ts';
  import UsageBars from './UsageBars.svelte';
  import AgyBars from './AgyBars.svelte';
  import { buildAccountView } from '../lib/accountview.ts';
  import type { AccountsSort } from '../lib/accountview.ts';
  import Seg from './Seg.svelte';
  import Toggle from './Toggle.svelte';
  import EnvList from './EnvList.svelte';

  let { onclose }: { onclose: () => void } = $props();

  // On opening Settings → Accounts it asks (at most every 30 s per account) whether Codex / opencode are signed in.
  onMount(() => { void app.refreshProviderStatus(); });
  const hasOther = $derived(app.accounts.some((a) => kindOf(providerOf(a)).account.manager !== 'claude'));
  // Same order and grouping as the sidebar; the provider filter is NOT applied here (this screen manages all accounts).
  const sections = $derived(buildAccountView(
    app.accounts,
    { filter: 'all', sort: app.settings.accountsSort, group: app.settings.accountsGroup },
    { quota: app.quota, now: app.nowSec, hasDefaultCodex: true, specialRows: false, emailOf: (a) => app.profileOf(a)?.email },
  ));

  let armed = $state<string | null>(null);
  let armTimer: number | undefined;
  let busy = $state(false);

  function remove(id: string) {
    if (armed === id) { armed = null; void app.removeAccount(id); return; }
    armed = id;
    clearTimeout(armTimer);
    armTimer = window.setTimeout(() => (armed = null), 2600);
  }
  function rename(id: string, ev: Event) {
    const el = ev.currentTarget as HTMLInputElement;
    app.renameAccount(id, el.value);
    el.value = app.accountById(id)?.name ?? el.value;
  }
  function setColor(id: string, c: string) {
    const a = app.accountById(id);
    if (a) { a.color = c; app.persist(); }
  }
  function openClaude(id: string) {
    app.open({ kind: 'claude', accountId: id });
    onclose();
  }
  function openAccount(id: string, login = false) {
    app.open({ kind: 'account', accountId: id, login });
    onclose();
  }
  // «Test now»: one query for that account, with the result in view.
  let testing = $state<string | null>(null);
  let tested = $state<Record<string, UsageResult | undefined>>({});
  async function testNow(id: string) {
    testing = id;
    try {
      const r = await app.testUsage(id);
      tested[id] = r.find((x) => x.accountId === id);
    } finally {
      testing = null;
    }
  }
  const pct = (w?: { used: number }) => (w ? t('settings.usage.testPct', { pct: Math.round(w.used) }) : t('settings.usage.testNoData'));
  /** Context menu of the card header: same as in the sidebar; «Rename» focuses the name field. */
  function cardMenu(a: Account, head: HTMLElement) {
    const sig = kindOf(providerOf(a)).account.manager !== 'claude';
    return accountMenuFor(a, () => { const el = head.querySelector<HTMLInputElement>('input.name'); el?.focus(); el?.select(); }, {
      openTerminal: () => (sig ? openAccount(a.id) : openClaude(a.id)),
      signIn: () => (sig ? openAccount(a.id, true) : openClaude(a.id)),
    });
  }
  function headCtx(ev: MouseEvent, a: Account) {
    const head = ev.currentTarget as HTMLElement;
    ctxmenu.openFromEvent(ev, cardMenu(a, head), head);
  }
  function headKey(ev: KeyboardEvent, a: Account) {
    if (!isMenuKey(ev)) return;
    ev.preventDefault();
    const head = ev.currentTarget as HTMLElement;
    ctxmenu.openBelow(head, cardMenu(a, head));
  }
  // Remote Claude: an account's `claude setup-token` token. Typed here, sent to the vault, never read back.
  let tokenDraft = $state<Record<string, string>>({});
  let tokenBusy = $state<string | null>(null);
  let tokenArmed = $state<string | null>(null);
  async function saveToken(id: string) {
    tokenBusy = id;
    try { if (await app.saveAccountToken(id, tokenDraft[id] ?? '')) tokenDraft[id] = ''; } finally { tokenBusy = null; }
  }
  async function dropToken(id: string) {
    if (tokenArmed !== id) { tokenArmed = id; setTimeout(() => { if (tokenArmed === id) tokenArmed = null; }, 2600); return; }
    tokenArmed = null;
    await app.removeAccountToken(id);
  }

  // Accounts that exist only as a token (sshonly.ts): their own cards. Removing one deletes its token, which is all it is.
  let sshArmed = $state<string | null>(null);
  /** The hosts where this account signs in with its own login (plan F6.1). */
  const loginHostsOf = (id: string): string[] => app.hostsWithLogin(id).map((h) => h.name || h.host);
  function removeSshOnly(id: string) {
    if (sshArmed !== id) { sshArmed = id; setTimeout(() => { if (sshArmed === id) sshArmed = null; }, 2600); return; }
    sshArmed = null;
    void app.removeSshOnlyAccount(id);
  }
  function renameSshOnly(id: string, ev: Event) {
    const el = ev.currentTarget as HTMLInputElement;
    app.renameSshOnlyAccount(id, el.value);
    el.value = app.sshOnlyAccounts.find((a) => a.id === id)?.name ?? el.value;
  }

  async function rescan() {
    busy = true;
    try { await app.rescanAccounts(); } finally { busy = false; }
  }
</script>

<div class="s-row">
  <div class="lbl"><b>{t('settings.accounts.sortLabel')}</b><small>{t('settings.accounts.sortHint')}</small></div>
  <div class="ctl">
    <Seg value={app.settings.accountsSort}
      options={[{ id: 'manual', label: t('settings.accounts.sortManual') }, { id: 'name', label: t('settings.accounts.sortName') }, { id: 'free', label: t('settings.accounts.sortFree') }, { id: 'reset', label: t('settings.accounts.sortReset') }]}
      onchange={(v) => app.setting('accountsSort', v as AccountsSort)} />
  </div>
</div>
<div class="s-row">
  <div class="lbl"><b>{t('settings.accounts.groupLabel')}</b></div>
  <div class="ctl"><Toggle value={app.settings.accountsGroup} label={t('settings.accounts.groupLabel')} onchange={(v) => app.setting('accountsGroup', v)} /></div>
</div>

{#each sections as sec (sec.provider ?? 'flat')}
{#if sec.heading && sec.label}<h4 class="acc-grp">{t('sidebar.accounts.groupHead', { label: sec.label, n: sec.accounts.length })}</h4>{/if}
{#each sec.accounts as a (a.id)}
  {@const pr = app.profileOf(a)}
  {@const prov = providerOf(a)}
  <!-- kinds: what a card shows comes from the account's kind (agentkinds.json): who manages it, its usage source and
       whether its session can be asked. -->
  {@const kind = kindOf(prov)}
  {@const claude = kind.account.manager === 'claude'}
  <div class="s-acct">
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="top" oncontextmenu={(e) => headCtx(e, a)} onkeydown={(e) => headKey(e, a)}>
      <span class="cdot" style:background={a.color}></span>
      <input class="name" value={a.name} aria-label={t('settings.accounts.nameAria')} spellcheck="false"
        onchange={(e) => rename(a.id, e)} onkeydown={(e) => { if (e.key === 'Enter') e.currentTarget.blur(); }} />
      <span class="tag">{kind.status === 'experimental' ? t('dialogs.account.optionExperimental', { name: providerLabel(prov) }) : providerLabel(prov)}</span>
      {#if claude}
        <span class="status" class:ok={pr?.loggedIn}>
          {pr?.loggedIn ? [pr.email, pr.plan].filter(Boolean).join(' · ') || t('settings.accounts.signedIn') : t('settings.accounts.notSignedIn')}
        </span>
      {:else if kind.sessionStatus}
        {@const e = app.providerStatus[a.id]}
        <span class="status" class:ok={loginTone(e) === 'ok'} class:warn={loginTone(e) === 'warn'}>{statusLabel(e, !!app.statusChecking[a.id])}</span>
      {/if}
    </div>
    {#if kind.usage === 'claude'}<div style="max-width: 340px"><UsageBars accountId={a.id} /></div>{/if}
    {#if kind.usage === 'agy'}<div style="max-width: 340px"><AgyBars accountId={a.id} /></div>{/if}
    {#if kind.usage === 'claude' && app.settings.usageQuery}
      {@const q = app.usageStatus[a.id]}
      {@const r = tested[a.id]}
      <div class="uq">
        <span class="uq-line {statusTone(q)}">{statusText(q, app.nowSec, !!pr?.loggedIn)}</span>
        <button class="btn ghost small" disabled={testing === a.id || !pr?.loggedIn} onclick={() => testNow(a.id)}>
          {testing === a.id ? t('settings.usage.testing') : t('settings.usage.testNow')}
        </button>
      </div>
      {#if r}
        <div class="uq-res {statusTone({ status: r.status, at: r.fetchedAt })}">
          <span>{statusText({ status: r.status, at: r.fetchedAt }, app.nowSec, true)}</span>
          {#if r.status === 'ok'}<span class="uq-pct">{t('settings.usage.testResult', { five: pct(r.fiveHour), seven: pct(r.sevenDay) })}</span>{/if}
        </div>
      {/if}
    {/if}
    <div class="s-swatches small">
      {#each ACCOUNT_COLORS as c (c)}
        <button type="button" class="sw" class:on={a.color === c} style:background={c} title={c} aria-label={t('settings.accounts.colorAria', { color: c })} onclick={() => setColor(a.id, c)}>
          {#if a.color === c}<Icon name="check" size={11} />{/if}
        </button>
      {/each}
    </div>
    <div class="path"><span>{t('settings.accounts.folderLabel')}</span><input readonly value={a.dir} aria-label={t('settings.accounts.folderAria')} /></div>
    {#if claude}<SameAsField id={a.id} value={a.sameAs} />{/if}
    {#if claude && app.settings.remoteClaude}
      <div class="tok">
        <span class="tok-lbl">{t('settings.accounts.tokenLabel')}</span>
        <span class="tok-st" class:ok={a.hasToken}>{a.hasToken ? t('settings.accounts.tokenSaved') : t('settings.accounts.tokenNone')}</span>
        <input type="password" autocomplete="off" spellcheck="false" placeholder={a.hasToken ? t('settings.accounts.tokenReplacePlaceholder') : t('settings.accounts.tokenPlaceholder')}
          aria-label={t('settings.accounts.tokenLabel')} value={tokenDraft[a.id] ?? ''} oninput={(e) => (tokenDraft[a.id] = e.currentTarget.value)}
          onkeydown={(e) => { if (e.key === 'Enter') void saveToken(a.id); }} />
        <button class="btn small" disabled={tokenBusy === a.id || !(tokenDraft[a.id] ?? '').trim()} onclick={() => void saveToken(a.id)}>{t('settings.accounts.tokenSave')}</button>
        {#if a.hasToken}
          <button class="btn ghost small danger" class:armed={tokenArmed === a.id} onclick={() => void dropToken(a.id)}>
            {tokenArmed === a.id ? t('settings.accounts.removeConfirm') : t('settings.accounts.tokenRemove')}
          </button>
        {/if}
      </div>
      <p class="hint">{t('settings.accounts.tokenHint')}</p>
    {/if}
    {#if prov === 'opencode' && a.isDefault}<p class="hint">{t('settings.accounts.sharedNote')}</p>{/if}
    <details class="acc-env" open={!!a.env?.length}>
      <summary>{t('settings.accounts.envLabel', { n: a.env?.length ?? 0 })}</summary>
      <p class="hint">{t('settings.accounts.envHint')}</p>
      <EnvList rows={a.env ?? []} label={t('settings.accounts.envLabel', { n: a.env?.length ?? 0 })} onchange={(rows) => app.setAccountEnv(a.id, rows)} />
    </details>
    <div class="acts">
      {#if claude}
        <button class="btn" onclick={() => openClaude(a.id)}><Icon name="bot" size={13} /> {pr?.loggedIn ? t('settings.accounts.openClaude') : t('settings.accounts.openLogin')}</button>
      {:else}
        {@const e = app.providerStatus[a.id]}
        <button class="btn" onclick={() => openAccount(a.id)}><Icon name="bot" size={13} /> {t('settings.accounts.openAgent', { name: providerLabel(prov) })}</button>
        {#if e?.status !== 'signedIn'}<button class="btn" onclick={() => openAccount(a.id, true)}>{t('settings.accounts.signIn')}</button>{/if}
        {#if kind.sessionStatus}
        <button class="btn ghost" disabled={!!app.statusChecking[a.id]} title={t('settings.accounts.checkTitle')} onclick={() => void app.refreshProviderStatus({ id: a.id, force: true })}>
          {app.statusChecking[a.id] ? t('settings.accounts.checking') : t('settings.accounts.check')}
        </button>
        {/if}
      {/if}
      <button class="btn ghost danger" class:armed={armed === a.id} onclick={() => remove(a.id)}
        title={t('settings.accounts.removeTitle')}>
        {armed === a.id ? t('settings.accounts.removeConfirm') : t('settings.accounts.remove')}
      </button>
    </div>
  </div>
{/each}
{/each}
{#if !app.accounts.length && !app.sshOnlyAccounts.length}<p class="hint">{@html t('settings.accounts.empty')}</p>{/if}

{#if app.sshOnlyAccounts.length}
<h4 class="acc-grp">{t('settings.accounts.sshOnlyHead', { n: app.sshOnlyAccounts.length })}</h4>
{#if !app.settings.remoteClaude}<p class="hint warn">{t('settings.accounts.sshOnlyOff')}</p>{/if}
{#each app.sshOnlyAccounts as a (a.id)}
  <div class="s-acct" class:off={!app.settings.remoteClaude} data-testid="ssh-only-account">
    <div class="top">
      <span class="cdot" style:background={a.color}></span>
      <input class="name" value={a.name} aria-label={t('settings.accounts.nameAria')} spellcheck="false"
        onchange={(e) => renameSshOnly(a.id, e)} onkeydown={(e) => { if (e.key === 'Enter') e.currentTarget.blur(); }} />
      <span class="tag">{t('settings.accounts.sshOnlyTag')}</span>
      <span class="status" class:ok={a.hasToken || loginHostsOf(a.id).length > 0}>{a.hasToken ? t('settings.accounts.tokenSaved') : loginHostsOf(a.id).length ? t('remote.login.cardHosts', { hosts: loginHostsOf(a.id).join(', ') }) : t('remote.login.cardNothing')}</span>
    </div>
    <div class="s-swatches small">
      {#each ACCOUNT_COLORS as c (c)}
        <button type="button" class="sw" class:on={a.color === c} style:background={c} title={c} aria-label={t('settings.accounts.colorAria', { color: c })} onclick={() => app.setSshOnlyColor(a.id, c)}>
          {#if a.color === c}<Icon name="check" size={11} />{/if}
        </button>
      {/each}
    </div>
    <SameAsField id={a.id} value={a.sameAs} />
    {#if app.settings.remoteClaude}
      <div class="tok">
        <span class="tok-lbl">{t('settings.accounts.tokenLabel')}</span>
        <input type="password" autocomplete="off" spellcheck="false" placeholder={a.hasToken ? t('settings.accounts.tokenReplacePlaceholder') : t('settings.accounts.tokenPlaceholder')}
          aria-label={t('settings.accounts.tokenLabel')} value={tokenDraft[a.id] ?? ''} oninput={(e) => (tokenDraft[a.id] = e.currentTarget.value)}
          onkeydown={(e) => { if (e.key === 'Enter') void saveToken(a.id); }} />
        <button class="btn small" disabled={tokenBusy === a.id || !(tokenDraft[a.id] ?? '').trim()} onclick={() => void saveToken(a.id)}>{t('settings.accounts.tokenSave')}</button>
      </div>
    {/if}
    <div class="acts">
      {#if app.hasLimitMark(a.id)}
        <span class="hint">{limitText(app.limitOf(a.id))}</span>
        <button class="btn ghost" onclick={() => app.clearLimit(a.id)}>{t('ctx.account.clearLimit')}</button>
      {/if}
      <button class="btn ghost danger" class:armed={sshArmed === a.id} onclick={() => removeSshOnly(a.id)} title={t('settings.accounts.sshOnlyRemoveTitle')}>
        {sshArmed === a.id ? t('settings.accounts.removeConfirm') : t('settings.accounts.remove')}
      </button>
    </div>
  </div>
{/each}
<p class="hint">{t('settings.accounts.sshOnlyHint')}</p>
{/if}

<div class="s-actions">
  <button class="btn" disabled={busy} onclick={rescan}><Icon name="refresh" size={13} /> {t('settings.accounts.rescan')}</button>
  <button class="btn primary" onclick={() => (app.accountDialog = true)}><Icon name="plus" size={13} /> {t('settings.accounts.add')}</button>
  {#if app.ignoredDirs.length}
    <button class="btn ghost" onclick={() => void app.restoreIgnored()} title={t('settings.accounts.restoreTitle')}>{t('settings.accounts.restore', { n: app.ignoredDirs.length })}</button>
  {/if}
</div>
<p class="hint">{t('settings.accounts.removeHint')}</p>
{#if hasOther}<p class="hint">{t('settings.accounts.claudeOnlyHint')}</p>{/if}

<style>
  .acc-env summary { cursor: pointer; font-size: 12px; color: var(--muted); user-select: none; }
  .acc-env[open] summary { margin-bottom: 4px; }
  .acc-env .hint { margin: 0 0 6px; }
  .acc-grp { margin: 10px 0 2px; color: var(--faint); font-size: 10.5px; font-weight: 600; text-transform: uppercase; letter-spacing: 0.06em; }
  .tag { font-size: 10.5px; color: var(--muted); border: 1px solid var(--border-strong); border-radius: 5px; padding: 0 6px; flex: none; }
  .status.warn { color: var(--warn); }
  .uq { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  .uq-line, .uq-res { font-size: 11.5px; color: var(--muted); }
  .uq-line.ok, .uq-res.ok { color: var(--ok); }
  .uq-line.warn, .uq-res.warn { color: var(--warn); }
  .uq-line.bad, .uq-res.bad { color: var(--bad); }
  .uq .btn { padding: 2px 9px; font-size: 11.5px; flex: none; }
  .uq-res { display: flex; gap: 10px; flex-wrap: wrap; }
  .uq-pct { color: var(--text); font-variant-numeric: tabular-nums; }
  .tok { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; font-size: 12px; }
  .tok-lbl { color: var(--muted); }
  .tok-st { color: var(--faint); }
  .tok-st.ok { color: var(--ok); }
  .tok input { flex: 1; min-width: 160px; }
  .tok .btn { padding: 2px 9px; font-size: 11.5px; }
  .s-acct.off { opacity: 0.6; }
  .hint.warn { color: var(--warn); }
</style>
