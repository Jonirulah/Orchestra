<script lang="ts">
  import { onMount } from 'svelte';
  import { t, tk } from '../lib/i18n.ts';
  import * as be from '../lib/backend.ts';
  import * as so from '../lib/secondopinionbe.ts';
  import { app } from '../lib/store.svelte.ts';
  import Toggle from './Toggle.svelte';
  import SettingsSi from './SettingsSi.svelte';
  import SettingsAgyHooks from './SettingsAgyHooks.svelte'; // agents-x (agy-x)
  import SettingsCodexHooks from './SettingsCodexHooks.svelte'; // codex-x
  import {
    accountRows, canActivate, configWithRows, effortApplies, EFFORTS, healthRows, modelHealth, providerKind, quotaOf, registerPlan, rowsFromConfig, sameFamily, uniqueAccountId, validate, withAccounts, IMAGE_LIMITS,
    type AccountKind, type DoctorReport, type Health, type AccountRow, type ImageLimitKey, type Issue, type ModelRow, type SoConfig, type SoStatus,
  } from '../lib/secondopinion.ts';

  let st = $state<SoStatus | null>(null);
  let cfg = $state<SoConfig | null>(null);
  let rows = $state<ModelRow[]>([]);
  let google = $state<AccountRow[]>([]);
  let codexAcc = $state<AccountRow[]>([]);
  let claudeAcc = $state<AccountRow[]>([]);
  let wanted = $state<Set<string>>(new Set());
  let loadErr = $state('');
  let msg = $state<{ ok: boolean; text: string } | null>(null);
  let busy = $state(false);
  let confirming = $state(false);
  let usage = $state<Record<string, so.UsageInfo | null>>({});
  let agyModels = $state<[string, string][]>([]);
  let newFolder = $state({ agy: '', codex: '', claude: '' });
  let keyInput = $state('');
  let issues = $state<Issue[]>([]);
  let health = $state<DoctorReport | null>(null);
  let checking = $state(false);
  let liveBusy = $state('');
  let liveResult = $state<Record<string, { ok: boolean; text: string }>>({});
  const hRows = $derived(healthRows(health));

  const active = $derived(canActivate(st));
  const plan = $derived(st ? registerPlan(st.agents, wanted) : { on: [], off: [] });
  const anyOurs = $derived(!!st?.agents.some((a) => a.state === 'ours'));
  const providers = $derived(cfg ? Object.keys(cfg.providers) : []);
  const enabledNames = $derived(rows.filter((r) => r.enabled).map((r) => r.name.trim()));
  const localProviders = $derived(cfg ? providers.filter((p) => providerKind(cfg!, p) === 'local') : []);

  async function load() {
    try {
      st = await so.soStatus();
      const c = JSON.parse(await so.soConfigGet()) as SoConfig;
      cfg = c;
      rows = rowsFromConfig(c);
      google = accountRows(st.google, c, 'agy');
      codexAcc = accountRows(st.codexAccounts, c, 'codex');
      claudeAcc = accountRows(st.claudeAccounts, c, 'claude');
      wanted = new Set(st.agents.filter((a) => a.state === 'ours').map((a) => a.id));
      loadErr = '';
      for (const g of google) void refreshUsage(g, false);
      void recheck(false);
    } catch (e) {
      loadErr = t('addons.so.loadFailed', { error: String(e) });
    }
  }
  onMount(() => { void load(); });

  /** Health check of the advisors; force = check again now (otherwise the server's last check, up to 10 minutes old). */
  async function recheck(force: boolean) {
    checking = true;
    try { health = await so.soDoctor(force); } catch (e) { health = { error: String(e) }; } finally { checking = false; }
  }
  const yn = (b: unknown) => (b ? t('addons.so.healthYes') : t('addons.so.healthNo'));
  const healthLabel = (h: Health) => (h === 'ok' ? t('addons.so.healthOk') : h === 'warn' ? t('addons.so.healthWarn') : t('addons.so.healthMissing'));
  async function liveTest(name: string) {
    liveBusy = name;
    try {
      const r = await so.soDoctor(true, name);
      liveResult = { ...liveResult, [name]: r.error ? { ok: false, text: t('addons.so.liveTestFailed', { model: name, error: String(r.error) }) } : { ok: !!r.read && !!r.writeBlocked, text: t('addons.so.liveTestOk', { model: name, read: yn(r.read), write: yn(r.writeBlocked) }) } };
    } catch (e) {
      liveResult = { ...liveResult, [name]: { ok: false, text: t('addons.so.liveTestFailed', { model: name, error: String(e) }) } };
    } finally { liveBusy = ''; }
  }

  async function refreshUsage(a: AccountRow, force: boolean) {
    if (!st?.agy) return;
    try {
      const u = await so.soAgyUsage(a.id, a.dir, force);
      if (u) usage = { ...usage, [a.id]: u };
    } catch (e) {
      usage = { ...usage, [a.id]: { signedIn: false, buckets: {}, error: String(e) } };
    }
  }

  function quotaText(a: AccountRow): string {
    const u = usage[a.id];
    if (!u) return t('addons.so.quotaUnknown');
    if (!u.signedIn) return t('addons.so.notSignedIn');
    const q = quotaOf(u.buckets);
    const p = (n: number | null) => (n == null ? '?' : `${n}%`);
    return t('addons.so.quota', { five: p(q.five), week: p(q.week) });
  }

  function toggleWanted(id: string, on: boolean) {
    const n = new Set(wanted);
    if (on) n.add(id); else n.delete(id);
    wanted = n;
  }

  /** Header switch. Off = unregister from every account it is in (remembered); on = register again in those accounts.
   *  Switching off never needs Node. */
  async function setEnabled(on: boolean) {
    if (!st || busy) return;
    if (!on) {
      app.setting('soLastTargets', st.agents.filter((a) => a.state === 'ours').map((a) => a.id));
      wanted = new Set();
      await apply();
      return;
    }
    if (!active) { msg = { ok: false, text: t('addons.so.noNode') }; return; }
    const last = new Set(app.settings.soLastTargets);
    let ids = st.agents.filter((a) => last.has(a.id) && a.state === 'off').map((a) => a.id);
    // Nothing remembered (never switched off here, or removed from outside Orchestra): every free Claude account.
    if (!ids.length) ids = st.agents.filter((a) => a.provider === 'claude' && a.state === 'off').map((a) => a.id);
    if (!ids.length) { msg = { ok: true, text: t('addons.so.pickAccounts') }; return; }
    wanted = new Set(ids);
    await apply();
  }

  async function apply() {
    if (!st) return;
    if (plan.on.length && !active) return;
    // First time it is switched on in some account: privacy notice first.
    if (plan.on.length && !anyOurs && !confirming) { confirming = true; return; }
    confirming = false;
    busy = true;
    try {
      const res = [...(plan.on.length ? await so.soRegister(plan.on, true) : []), ...(plan.off.length ? await so.soRegister(plan.off, false) : [])];
      const n = (s: string) => res.filter((r) => r.status === s).length;
      const fails = res.filter((r) => r.status === 'failed').map((r) => r.msg).filter(Boolean);
      msg = { ok: !n('failed'), text: t('addons.so.applied', { ok: n('ok'), failed: n('failed'), skipped: n('skipped') }) + (fails.length ? ` — ${fails.join(' · ')}` : '') };
      await load();
    } finally { busy = false; }
  }

  function moveUp(list: AccountRow[], i: number): AccountRow[] {
    if (i <= 0) return list;
    const n = list.slice();
    [n[i - 1], n[i]] = [n[i], n[i - 1]];
    return n;
  }

  async function addFolder(kind: AccountKind) {
    const dir = newFolder[kind].trim();
    if (!dir) return;
    try {
      const base = await so.soCheckDir(kind, dir);
      const list = kind === 'agy' ? google : kind === 'codex' ? codexAcc : claudeAcc;
      const same = (d: string) => d.replace(/\//g, '\\').replace(/\\+$/, '').toLowerCase();
      if (list.some((r) => r.dir && same(r.dir) === same(dir))) { msg = { ok: false, text: t('addons.so.errSameFolder') }; return; }
      // Its own id, even when its name differs from another account's only in punctuation.
      const id = uniqueAccountId(base, dir, new Set(list.map((r) => r.id)));
      const row: AccountRow = { id, label: base, dir, detected: false, enabled: true };
      if (kind === 'agy') { google = [...google, row]; void refreshUsage(row, true); } else if (kind === 'codex') codexAcc = [...codexAcc, row]; else claudeAcc = [...claudeAcc, row];
      newFolder = { ...newFolder, [kind]: '' };
    } catch (e) {
      msg = { ok: false, text: String(e) };
    }
  }

  async function listModels() {
    try {
      const first = google.find((g) => g.enabled) ?? google[0];
      agyModels = await so.soAgyModels(first?.dir ?? null);
      msg = { ok: true, text: t('addons.so.modelsLoaded', { n: agyModels.length }) };
    } catch (e) {
      msg = { ok: false, text: String(e) };
    }
  }

  function addModel() {
    const prov = providers.find((p) => providerKind(cfg!, p) === 'agy') ?? providers[0] ?? '';
    rows = [...rows, { name: '', provider: prov, id: '', enabled: true, effort: '', note: '', extra: {} }];
  }

  function setPanel(name: string, on: boolean) {
    if (!cfg) return;
    const cur = new Set(cfg.panel_default || []);
    if (on) cur.add(name); else cur.delete(name);
    cfg = { ...cfg, panel_default: rows.map((r) => r.name.trim()).filter((n) => cur.has(n)) };
  }

  function setNum(k: 'max_kchars' | 'max_output_tokens' | 'timeout_s' | ImageLimitKey, v: string) {
    if (cfg) cfg = { ...cfg, [k]: Number(v) };
  }

  function setBase(p: string, v: string) {
    if (cfg) cfg = { ...cfg, providers: { ...cfg.providers, [p]: { ...cfg.providers[p], base: v.trim() } } };
  }

  async function save() {
    if (!cfg || !st) return;
    let next = configWithRows(cfg, rows);
    next = withAccounts(next, 'agy', google);
    next = withAccounts(next, 'codex', codexAcc);
    next = withAccounts(next, 'claude', claudeAcc);
    issues = validate(next, rows, st.hasKey);
    if (issues.length) { msg = null; return; }
    try {
      await so.soConfigSet(JSON.stringify(next, null, 2));
      cfg = next;
      msg = { ok: true, text: t('addons.so.saved') };
      void recheck(true);
    } catch (e) {
      msg = { ok: false, text: String(e) };
    }
  }

  /** The key goes in each account's entry: changing it rewrites ours. */
  async function rewriteOurs() {
    const ours = st?.agents.filter((a) => a.state === 'ours').map((a) => a.id) ?? [];
    if (ours.length) await so.soRegister(ours, true);
  }
  async function saveKey() {
    if (!keyInput.trim()) return;
    try {
      await be.secretSet(so.KEY_OPENROUTER, keyInput.trim());
      keyInput = '';
      await rewriteOurs();
      await load();
      msg = { ok: true, text: t('addons.so.keySaved') };
    } catch (e) { msg = { ok: false, text: String(e) }; }
  }
  async function deleteKey() {
    try {
      await be.secretDelete(so.KEY_OPENROUTER);
      await rewriteOurs();
      await load();
    } catch (e) { msg = { ok: false, text: String(e) }; }
  }

  const provLabel = (p: string) => {
    const k = cfg ? providerKind(cfg, p) : 'local';
    return k === 'agy' ? t('addons.so.provAgy') : k === 'codex' ? t('addons.so.provCodex') : k === 'claude' ? t('addons.so.provClaude') : k === 'openrouter' ? t('addons.so.provOpenrouter') : t('addons.so.provLocal');
  };
  const stateLabel = (s: string) => (s === 'ours' ? t('addons.so.stateOurs') : s === 'foreign' ? t('addons.so.stateForeign') : t('addons.so.stateOff'));
</script>

<div class="so-card" data-testid="addon-second-opinion">
  <header class="so-head">
    <div>
      <h4>{t('addons.so.title')}</h4>
      <small>{t('addons.so.subtitle')}</small>
    </div>
    <span class="grow"></span>
    {#if st}<button type="button" class="btn ghost" onclick={() => void so.soReveal()}>{t('addons.so.openData')}</button>
      <span class="so-onoff" class:ok={anyOurs} data-testid="so-switch-state">{anyOurs ? t('addons.so.on') : t('addons.so.off')}</span>
      <Toggle value={anyOurs} label={t('addons.so.switchLabel')} onchange={(v) => void setEnabled(v)} />{/if}
  </header>
  <!-- Right under the switch: the confirmation and the result were at the bottom of a long card, so the switch looked dead. -->
  {#if confirming}
    <div class="so-confirm" role="alertdialog" aria-label={t('addons.so.confirmTitle')}>
      <b>{t('addons.so.confirmTitle')}</b>
      <p>{t('addons.so.privacy')}</p>
      <div class="s-actions">
        <button type="button" class="btn primary" onclick={apply} data-testid="so-confirm">{t('addons.so.confirmYes')}</button>
        <button type="button" class="btn" onclick={() => (confirming = false)}>{t('addons.so.cancel')}</button>
      </div>
    </div>
  {/if}
  {#if msg}<p class="s-state" class:ok={msg.ok} class:bad={!msg.ok} data-testid="so-msg">{msg.text}</p>{/if}
  <p class="hint">{t('addons.so.what')}</p>
  <p class="hint so-privacy">{t('addons.so.privacy')}</p>

  {#if loadErr}<p class="s-state bad" role="alert">{loadErr}</p>{/if}

  {#if st && cfg}
    <h5>{t('addons.so.reqTitle')}</h5>
    <ul class="so-req">
      <li class:ok={!!st.node} data-testid="so-node">{t('addons.so.reqNode')}: {st.node ? t('addons.so.found', { path: st.node }) : t('addons.so.missing')}</li>
      <li class:ok={!!st.agy}>{t('addons.so.reqAgy')}: {st.agy ? t('addons.so.found', { path: st.agy }) : t('addons.so.missing')}</li>
      <li class:ok={!!st.codex}>{t('addons.so.reqCodex')}: {st.codex ? t('addons.so.found', { path: st.codex }) : t('addons.so.missing')}</li>
      <li class:ok={!!st.claude}>{t('addons.so.reqClaude')}: {st.claude ? t('addons.so.found', { path: st.claude }) : t('addons.so.missing')}</li>
    </ul>
    {#if !active}<p class="s-state bad" role="alert" data-testid="so-no-node">{t('addons.so.noNode')}</p>{/if}

    <h5>{t('addons.so.healthTitle')}</h5>
    <small class="note">{t('addons.so.healthHint')}</small>
    <div class="so-add">
      <small class="note" data-testid="so-health-when">{checking ? t('addons.so.healthChecking') : health?.t ? t('addons.so.healthChecked', { age: new Date(health.t).toLocaleTimeString() }) : t('addons.so.healthNever')}</small>
      <button type="button" class="btn" disabled={checking} data-testid="so-recheck" onclick={() => void recheck(true)}>{t('addons.so.healthRecheck')}</button>
    </div>
    {#if health?.error === 'node-missing'}<p class="s-state bad" role="alert" data-testid="so-health-nonode">{t('addons.so.healthNoNode')}</p>
    {:else if health?.error}<p class="s-state bad" role="alert">{t('addons.so.healthFailed', { error: health.error })}</p>{/if}
    <ul class="so-list so-health" data-testid="so-health">
      {#each hRows as h (h.key)}
        <li>
          <details>
            <summary>
              <span class="so-dot {h.status}" aria-hidden="true"></span>
              <span class="so-prov">{provLabel(h.provider)}</span> <b>{h.provider}</b>{#if h.account} <small>{t('addons.so.healthAccount', { id: h.account })}</small>{/if}
              <small class="so-state" class:ok={h.status === 'ok'}>{healthLabel(h.status)}{h.problems[0] ? `: ${h.problems[0].msg}` : ''}</small>
            </summary>
            <div class="so-health-detail">
              {#if h.exe}<small>{h.exe}{h.version ? ` · ${t('addons.so.healthVersion', { v: h.version })}` : ''}</small>{/if}
              {#if h.quota.length}<small>{h.quota.join(' · ')}</small>{/if}
              {#if h.credit !== null}<small>{t('addons.so.healthCredit', { n: h.credit.toFixed(2) })}</small>{/if}
              {#if h.models.length}<small>{t('addons.so.healthModels', { list: h.models.join(', ') })}</small>{/if}
              {#each h.problems as pr, i (i)}<small class="so-fix">{pr.msg.replace(/[.]$/, "")}. {t('addons.so.healthFix', { fix: pr.fix })}</small>{/each}
            </div>
          </details>
        </li>
      {/each}
    </ul>
    {#if health?.self}<small class="note">{t('addons.so.healthSelf', { read: yn(health.self.read), search: yn(health.self.search), confined: health.self.confined ? t('addons.so.healthRefused') : t('addons.so.healthNotRefused') })}</small>{/if}

    <h5>{t('addons.so.whereTitle')}</h5>
    <small class="note">{t('addons.so.whereHint')} {#if !anyOurs}{t('addons.so.offByDefault')}{/if}</small>
    <ul class="so-list" data-testid="so-agents">
      {#each st.agents as a (a.id)}
        <li>
          <label>
            <input type="checkbox" checked={wanted.has(a.id)} disabled={a.state === 'foreign' || (!active && !wanted.has(a.id))} onchange={(e) => toggleWanted(a.id, e.currentTarget.checked)} />
            <span class="so-prov">{a.provider}</span> <b>{a.label}</b> <small>{a.dir}</small>
          </label>
          <small class="so-state" class:ok={a.state === 'ours'}>{stateLabel(a.state)}{a.error ? ` · ${a.error}` : ''}</small>
        </li>
      {/each}
    </ul>
    {#if st.agents.some((a) => a.provider === 'agy' || a.provider === 'opencode')}<small class="note">{t('addons.so.agyNoSession')}</small>{/if}
    <div class="s-actions">
      <button type="button" class="btn primary" disabled={busy || (!plan.on.length && !plan.off.length) || (!active && plan.on.length > 0)} onclick={apply} data-testid="so-apply">{busy ? t('addons.so.applying') : t('addons.so.apply')}</button>
      <small class="note">{t('addons.so.restartHint')}</small>
    </div>

    <h5>{t('addons.so.googleTitle')}</h5>
    <small class="note">{t('addons.so.googleHint')}</small>
    <ul class="so-list" data-testid="so-google">
      {#each google as g, i (g.dir ?? 'default')}
        <li>
          <label>
            <input type="checkbox" checked={g.enabled} onchange={(e) => (google = google.map((x, j) => (j === i ? { ...x, enabled: e.currentTarget.checked } : x)))} />
            <b>{g.dir ? g.label : t('addons.so.default')}</b> <small>{g.dir ?? ''}{!g.detected && g.dir ? ` (${t('addons.so.manual')})` : ''}</small>
          </label>
          <small class="so-state">{quotaText(g)}</small>
          <button type="button" class="iconbtn" title={t('addons.so.refresh')} aria-label={t('addons.so.refresh')} disabled={!st.agy} onclick={() => void refreshUsage(g, true)}>↻</button> <!-- i18n-ignore: icon -->
          <button type="button" class="iconbtn" title={t('addons.so.moveUp')} aria-label={t('addons.so.moveUp')} disabled={i === 0} onclick={() => (google = moveUp(google, i))}>↑</button> <!-- i18n-ignore: icon -->
          {#if !g.detected && g.dir}<button type="button" class="iconbtn" title={t('addons.so.remove')} aria-label={t('addons.so.remove')} onclick={() => (google = google.filter((_, j) => j !== i))}>×</button>{/if} <!-- i18n-ignore: icon -->
        </li>
      {/each}
    </ul>
    <div class="so-add">
      <input type="text" placeholder={t('addons.so.folderPlaceholder')} aria-label={t('addons.so.addFolder')} bind:value={newFolder.agy} />
      <button type="button" class="btn" onclick={() => void addFolder('agy')}>{t('addons.so.add')}</button>
    </div>

    {#if st.codex || codexAcc.some((c) => c.dir)}
      <h5>{t('addons.so.codexTitle')}</h5>
      <small class="note">{t('addons.so.codexHint')}</small>
      <ul class="so-list">
        {#each codexAcc as c, i (c.dir ?? 'default')}
          <li>
            <label>
              <input type="checkbox" checked={c.enabled} onchange={(e) => (codexAcc = codexAcc.map((x, j) => (j === i ? { ...x, enabled: e.currentTarget.checked } : x)))} />
              <b>{c.dir ? c.label : t('addons.so.default')}</b> <small>{c.dir ?? ''}</small>
            </label>
            <button type="button" class="iconbtn" title={t('addons.so.moveUp')} aria-label={t('addons.so.moveUp')} disabled={i === 0} onclick={() => (codexAcc = moveUp(codexAcc, i))}>↑</button> <!-- i18n-ignore: icon -->
          </li>
        {/each}
      </ul>
      <div class="so-add">
        <input type="text" placeholder={t('addons.so.folderPlaceholder')} aria-label={t('addons.so.addFolder')} bind:value={newFolder.codex} />
        <button type="button" class="btn" onclick={() => void addFolder('codex')}>{t('addons.so.add')}</button>
      </div>
    {/if}

    {#if st.claude || claudeAcc.some((c) => c.dir)}
      <h5>{t('addons.so.claudeTitle')}</h5>
      <small class="note">{t('addons.so.claudeHint')}</small>
      <ul class="so-list" data-testid="so-claude-accounts">
        {#each claudeAcc as c, i (c.dir ?? 'default')}
          <li>
            <label>
              <input type="checkbox" checked={c.enabled} onchange={(e) => (claudeAcc = claudeAcc.map((x, j) => (j === i ? { ...x, enabled: e.currentTarget.checked } : x)))} />
              <b>{c.dir ? c.label : t('addons.so.default')}</b> <small>{c.dir ?? ''}</small>
            </label>
            <button type="button" class="iconbtn" title={t('addons.so.moveUp')} aria-label={t('addons.so.moveUp')} disabled={i === 0} onclick={() => (claudeAcc = moveUp(claudeAcc, i))}>↑</button> <!-- i18n-ignore: icon -->
          </li>
        {/each}
      </ul>
      <div class="so-add">
        <input type="text" placeholder={t('addons.so.folderPlaceholder')} aria-label={t('addons.so.addFolder')} bind:value={newFolder.claude} />
        <button type="button" class="btn" onclick={() => void addFolder('claude')}>{t('addons.so.add')}</button>
      </div>
    {/if}

    <h5>{t('addons.so.modelsTitle')}</h5>
    <small class="note">{t('addons.so.modelsHint')}</small>
    <datalist id="so-agy-models">{#each agyModels as [id, name] (id)}<option value={id}>{name}</option>{/each}</datalist>
    <table class="so-models" data-testid="so-models">
      <thead><tr><th>{t('addons.so.colOn')}</th><th>{t('addons.so.colName')}</th><th>{t('addons.so.colProvider')}</th><th>{t('addons.so.colId')}</th><th>{t('addons.so.colEffort')}</th><th></th></tr></thead>
      <tbody>
        {#each rows as r, i (i)}
          {@const k = providerKind(cfg, r.provider)}
          {@const mh = r.enabled ? modelHealth(health, r.name.trim()) : null}
          <tr class:so-broken={mh?.status === 'missing'}>
            <td><input type="checkbox" bind:checked={r.enabled} aria-label={t('addons.so.colOn')} /></td>
            <td class="so-name">{#if mh}<span class="so-dot {mh.status}" title={mh.status === 'missing' ? t('addons.so.brokenModel', { reason: mh.reason }) : t('addons.so.healthCaps', { read: yn(mh.caps.read), search: yn(mh.caps.search), write: yn(mh.caps.writeBlocked) })}></span>{/if}<input type="text" bind:value={r.name} aria-label={t('addons.so.colName')} size="9" /></td>
            <td><select bind:value={r.provider} aria-label={t('addons.so.colProvider')}>{#each providers as p (p)}<option value={p}>{provLabel(p)}</option>{/each}</select></td>
            <td><input type="text" bind:value={r.id} aria-label={t('addons.so.colId')} list={k === 'agy' ? 'so-agy-models' : undefined} placeholder={k === 'codex' ? t('addons.so.codexIdHint') : k === 'claude' ? t('addons.so.claudeIdHint') : ''} /></td>
            <td>{#if effortApplies(k)}<select bind:value={r.effort} aria-label={t('addons.so.colEffort')}>{#each EFFORTS as e (e)}<option value={e}>{e || t('addons.so.effortNone')}</option>{/each}</select>{/if}</td>
            <td class="so-row-actions">{#if r.enabled && mh && mh.status !== 'missing'}<button type="button" class="btn ghost" disabled={!!liveBusy} title={t('addons.so.liveTestHint')} onclick={() => void liveTest(r.name.trim())}>{liveBusy === r.name.trim() ? t('addons.so.healthChecking') : t('addons.so.liveTest')}</button>{/if}<button type="button" class="iconbtn" title={t('addons.so.remove')} aria-label={t('addons.so.remove')} onclick={() => (rows = rows.filter((_, j) => j !== i))}>×</button></td> <!-- i18n-ignore: icon -->
          </tr>
          {#if mh?.status === 'missing'}<tr class="so-broken"><td></td><td colspan="5"><small class="so-fix">{t('addons.so.brokenModel', { reason: mh.reason })}</small></td></tr>{/if}
          {#if liveResult[r.name.trim()]}<tr><td></td><td colspan="5"><small class="so-state" class:ok={liveResult[r.name.trim()].ok}>{liveResult[r.name.trim()].text}</small></td></tr>{/if}
        {/each}
      </tbody>
    </table>
    {#if sameFamily(st.agents, wanted, cfg, rows)}<small class="note" data-testid="so-same-family">{t('addons.so.sameFamily')}</small>{/if}
    <div class="s-actions">
      <button type="button" class="btn" onclick={addModel}>{t('addons.so.addModel')}</button>
      <button type="button" class="btn" disabled={!st.agy} onclick={() => void listModels()}>{t('addons.so.loadModels')}</button>
    </div>

    <div class="s-row">
      <div class="lbl"><b>{t('addons.so.askDefault')}</b></div>
      <div class="ctl"><select value={cfg.ask_default} onchange={(e) => (cfg = { ...cfg!, ask_default: e.currentTarget.value })}>{#each enabledNames as n (n)}<option value={n}>{n}</option>{/each}</select></div>
    </div>
    <div class="s-row stack">
      <div class="lbl"><b>{t('addons.so.panel')}</b></div>
      <div class="so-chips">
        {#each enabledNames as n (n)}
          <label><input type="checkbox" checked={(cfg.panel_default || []).includes(n)} onchange={(e) => setPanel(n, e.currentTarget.checked)} /> {n}</label>
        {/each}
      </div>
    </div>

    <h5>{t('addons.so.limitsTitle')}</h5>
    <div class="s-row"><div class="lbl"><b>{t('addons.so.maxKchars')}</b></div><div class="ctl"><input type="number" min="10" max="2000" value={cfg.max_kchars ?? 320} onchange={(e) => setNum('max_kchars', e.currentTarget.value)} /></div></div>
    <div class="s-row"><div class="lbl"><b>{t('addons.so.maxTokens')}</b></div><div class="ctl"><input type="number" min="256" max="200000" value={cfg.max_output_tokens ?? 32000} onchange={(e) => setNum('max_output_tokens', e.currentTarget.value)} /></div></div>
    <div class="s-row"><div class="lbl"><b>{t('addons.so.timeout')}</b></div><div class="ctl"><input type="number" min="30" max="3600" value={cfg.timeout_s ?? 600} onchange={(e) => setNum('timeout_s', e.currentTarget.value)} /></div></div>
    <div class="s-row"><div class="lbl"><b>{t('addons.so.imagesMax')}</b><small>{t('addons.so.imagesMaxHint')}</small></div><div class="ctl"><input type="number" min={IMAGE_LIMITS.images_max.lo} max={IMAGE_LIMITS.images_max.hi} value={cfg.images_max ?? IMAGE_LIMITS.images_max.def} onchange={(e) => setNum('images_max', e.currentTarget.value)} /></div></div>
    <div class="s-row"><div class="lbl"><b>{t('addons.so.imagesMaxMb')}</b></div><div class="ctl"><input type="number" min={IMAGE_LIMITS.images_max_mb.lo} max={IMAGE_LIMITS.images_max_mb.hi} value={cfg.images_max_mb ?? IMAGE_LIMITS.images_max_mb.def} onchange={(e) => setNum('images_max_mb', e.currentTarget.value)} /></div></div>
    <div class="s-row"><div class="lbl"><b>{t('addons.so.sessionImages')}</b><small>{t('addons.so.sessionImagesHint')}</small></div><div class="ctl"><input type="number" min={IMAGE_LIMITS.session_images.lo} max={IMAGE_LIMITS.session_images.hi} value={cfg.session_images ?? IMAGE_LIMITS.session_images.def} onchange={(e) => setNum('session_images', e.currentTarget.value)} /></div></div>
    <div class="s-row"><div class="lbl"><b>{t('addons.so.freshAfter')}</b><small>{t('addons.so.freshAfterHint')}</small></div><div class="ctl"><input type="number" min={IMAGE_LIMITS.fresh_after_turns.lo} max={IMAGE_LIMITS.fresh_after_turns.hi} value={cfg.fresh_after_turns ?? IMAGE_LIMITS.fresh_after_turns.def} onchange={(e) => setNum('fresh_after_turns', e.currentTarget.value)} /></div></div>
    <div class="s-row"><div class="lbl"><b>{t('addons.so.background')}</b><small>{t('addons.so.backgroundHint')}</small></div><div class="ctl"><input type="checkbox" checked={cfg.background === true} aria-label={t('addons.so.background')} onchange={(e) => cfg && (cfg = { ...cfg, background: e.currentTarget.checked })} /></div></div>
    <div class="s-row"><div class="lbl"><b>{t('addons.so.fallback')}</b><small>{t('addons.so.fallbackHint')}</small></div><div class="ctl"><input type="checkbox" checked={cfg.fallback_on_broken === true} aria-label={t('addons.so.fallback')} onchange={(e) => cfg && (cfg = { ...cfg, fallback_on_broken: e.currentTarget.checked })} /></div></div>
    {#each localProviders as p (p)}
      <div class="s-row">
        <div class="lbl"><b>{t('addons.so.localBase')} ({p})</b><small>{t('addons.so.localBaseHint')}</small></div>
        <div class="ctl col"><input type="text" value={cfg.providers[p].base ?? ''} onchange={(e) => setBase(p, e.currentTarget.value)} /></div>
      </div>
    {/each}

    <div class="s-row stack">
      <div class="lbl"><b>{t('addons.so.keyTitle')}</b><small>{t('addons.so.keyHint')}</small></div>
      <div class="so-add">
        <span class="so-state" class:ok={st.hasKey}>{st.hasKey ? t('addons.so.keySaved') : t('addons.so.keyNone')}</span>
        <input type="password" autocomplete="off" placeholder={t('addons.so.keyPlaceholder')} aria-label={t('addons.so.keyTitle')} bind:value={keyInput} />
        <button type="button" class="btn" disabled={!keyInput.trim()} onclick={() => void saveKey()}>{t('addons.so.keySave')}</button>
        {#if st.hasKey}<button type="button" class="btn danger" onclick={() => void deleteKey()}>{t('addons.so.keyDelete')}</button>{/if}
      </div>
    </div>

    {#if issues.length}
      <ul class="so-issues" role="alert" data-testid="so-issues">{#each issues as is, i (i)}<li>{tk(is.key, is.vars)}</li>{/each}</ul>
    {/if}
    <div class="s-actions">
      <button type="button" class="btn primary" onclick={() => void save()} data-testid="so-save">{t('addons.so.save')}</button>
    </div>
  {/if}
</div>
<SettingsSi />
<SettingsAgyHooks /> <!-- agents-x (agy-x): Orchestra hooks per Antigravity account -->
<SettingsCodexHooks />

<style>
  .so-card { border: 1px solid var(--border); border-radius: 10px; padding: 14px 16px; display: grid; gap: 8px; }
  .so-head { display: flex; align-items: center; gap: 10px; }
  .so-head h4 { margin: 0; font-size: 15px; }
  .so-head small { color: var(--muted); }
  .so-onoff { font-size: 12px; color: var(--muted); }
  .so-onoff.ok { color: var(--ok); }
  h5 { margin: 10px 0 0; font-size: 12.5px; text-transform: uppercase; letter-spacing: 0.04em; color: var(--muted); }
  .so-privacy { border-left: 3px solid var(--accent); padding-left: 8px; }
  .so-req { margin: 0; padding-left: 18px; font-size: 12px; color: var(--muted); }
  .so-req li.ok { color: inherit; }
  .so-list { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; }
  .so-list li { display: flex; align-items: center; gap: 8px; padding: 4px 0; border-bottom: 1px solid var(--border); }
  .so-list label { display: flex; align-items: center; gap: 6px; flex: 1; min-width: 0; }
  .so-list label small { color: var(--faint); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .so-dot { display: inline-block; width: 8px; height: 8px; border-radius: 50%; margin-right: 6px; background: var(--muted); vertical-align: middle; }
  .so-dot.ok { background: var(--ok); }
  .so-dot.warn { background: var(--warn); }
  .so-dot.missing { background: var(--bad); }
  .so-health summary { cursor: pointer; list-style-position: inside; }
  .so-health-detail { display: flex; flex-direction: column; gap: 2px; padding: 4px 0 4px 18px; }
  .so-fix { color: var(--bad); }
  tr.so-broken input[type='text'], tr.so-broken select { opacity: 0.55; }
  .so-name { white-space: nowrap; }
  .so-row-actions { white-space: nowrap; }
  .so-prov { font-size: 10.5px; padding: 1px 5px; border-radius: 4px; background: var(--border); color: var(--muted); }
  .so-state { color: var(--muted); font-size: 11.5px; }
  .so-state.ok { color: var(--accent); }
  .so-add { display: flex; gap: 6px; align-items: center; }
  .so-add input { flex: 1; }
  .so-models { width: 100%; border-collapse: collapse; font-size: 12px; }
  .so-models th { text-align: left; color: var(--muted); font-weight: 500; padding: 2px 4px; }
  .so-models td { padding: 2px 4px; }
  .so-models input[type='text'] { width: 100%; }
  .so-chips { display: flex; flex-wrap: wrap; gap: 10px; }
  .so-confirm { border: 1px solid var(--accent); border-radius: 8px; padding: 10px; display: grid; gap: 6px; }
  .so-confirm p { margin: 0; font-size: 12px; }
  .so-issues { margin: 0; color: var(--red, #e5534b); font-size: 12px; }
  .grow { flex: 1; }
</style>
