<script lang="ts">
  // New session (+ Session, Ctrl+Shift+N, the palette, an empty cell, a host's "Folder, name and arguments…"): where, what, folder,
  // name, conversation, account, keep alive and arguments of ONE pane. The decisions are in newsession.ts; the launch goes through
  // the store's usual paths (`runNewSession`), so the rules about accounts and tokens are the ones that already apply.
  import { onMount, tick, untrack } from 'svelte';
  import { app } from '../lib/store.svelte.ts';
  import { t } from '../lib/i18n.ts';
  import * as be from '../lib/backend.ts';
  import * as sb from '../lib/sftpbackend.ts';
  import { sftpDest, errorKey } from '../lib/sftp.ts';
  import { accountTitle, displayName, providerLabel, providerOf } from '../lib/model.ts';
  import { limitText } from '../lib/acclimits.ts';
  import { BYPASS_FLAG, argsText, hasFlag, parseClaudeArgs, toggleFlag } from '../lib/claudeargs.ts';
  import { argsIssueText } from '../lib/claudeargstext.ts';
  import { AGENT_BYPASS_FLAG, parseAgentArgs } from '../lib/agentargs.ts';
  import { agentName } from '../lib/remoteagents.ts';
  import { conversationTitle } from '../lib/conversations.ts';
  import type { ConversationRow } from '../lib/backend.ts';
  import {
    LOCAL, browseRow, cwdOk, draftFor, enterOpens, initialDraft, isShell, localAccountChoices, localWhats, memoryOf, nameToSend,
    paneNames, pickable, planOf, remember, remoteAccountChoices, remoteAgentOf, remoteWhats, resumeAccount, suggestName, accountFor, homeRel,
  } from '../lib/newsession.ts';
  import type { Choice, DraftCtx, Place, What } from '../lib/newsession.ts';
  import ConversationPicker from './ConversationPicker.svelte';
  import Icon from './Icon.svelte';

  const req = app.newSession!;
  const openedAt = Date.now();

  // ---------- the choices (newsession.ts) ----------
  const hostOf = (p: Place) => (p === LOCAL ? undefined : app.hosts.find((h) => h.id === p));
  const whatsFor = (p: Place): Choice[] => p === LOCAL
    ? localWhats({
      claudeAccounts: app.claudeAccounts.length,
      otherKinds: [...new Set(app.accounts.map(providerOf).filter((x) => x !== 'claude'))].map((pv) => ({ provider: pv, label: providerLabel(pv), accounts: app.accounts.filter((a) => providerOf(a) === pv).length })),
      hasDefaultCodex: app.hasDefaultAccount('codex'),
      shells: app.shells.map((s) => ({ id: s.id, name: s.name })),
      text: { claude: t('new.session.what.claude'), codex: t('new.session.what.codexPlain'), shell: (name) => t('new.session.what.shell', { name }), noClaude: t('new.session.what.noClaude') },
    })
    : remoteWhats({ remoteClaude: app.settings.remoteClaude, text: { claude: t('new.session.what.claude'), codex: t('remote.agent.codex'), opencode: t('remote.agent.opencode'), shell: t('new.session.what.remoteShell'), remoteOff: t('new.session.what.remoteOff') } });
  const accountsFor = (p: Place, w: What): Choice[] => {
    if (p === LOCAL) {
      if (w === 'claude') return localAccountChoices({
        accounts: app.claudeAccounts.map((a) => ({ id: a.id, name: displayName(a.name), limit: limitText(app.limitOf(a.id)) })),
        tags: app.localTags.map((tg) => ({ id: tg.id, name: tg.name })), auto: app.settings.accountPolicy !== 'manual',
        text: { auto: t('remote.session.dialog.auto'), tag: (tag) => t('remote.session.dialog.tag', { tag }) },
      });
      if (w.startsWith('kind:')) return app.accounts.filter((a) => providerOf(a) === w.slice(5)).map((a) => ({ value: `acc:${a.id}`, label: accountTitle(a) }));
      return [];
    }
    const h = hostOf(p);
    if (!h || w !== 'claude') return [];
    const m = app.remoteClaudeMenu(h, false);
    return remoteAccountChoices({
      accounts: m.accounts, tags: m.tags, auto: m.auto, hostDefault: m.hostDefault,
      text: {
        hostDefault: (name) => t('remote.session.dialog.hostDefault', { name }), auto: t('remote.session.dialog.auto'), tag: (tag) => t('remote.session.dialog.tag', { tag }),
        server: `${t('remote.session.serverLogin')} · ${t('remote.session.serverLoginHint')}`, login: t('remote.login.menuHint'), sshOnly: t('ctx.host.sshOnlyHint'),
      },
    });
  };
  const ctx: DraftCtx = {
    places: new Set([LOCAL, ...app.hosts.map((h) => h.id)]),
    whatsFor, accountsFor,
    hostCwd: (p) => hostOf(p)?.claudeDir,
    defaultCwd: (p) => (p === LOCAL ? app.settings.agentCwd || app.home : '~'),
    memory: app.settings.newSessionLast,
  };

  // ---------- the draft ----------
  const first = initialDraft(req.preset, ctx);
  let place = $state<Place>(first.place);
  let what = $state<What>(first.what);
  let cwd = $state(first.cwd);
  let account = $state(first.account);
  let keep = $state(first.keep);
  let typedName = $state('');
  let argsInput = $state('');
  let saveDefaults = $state(false);
  let resume = $state<{ id: string; title?: string } | null>(null);
  let attach = $state<string | null>(null);
  let error = $state('');
  let busy = $state(false);
  let picking = $state(false);
  let checking = $state(false);

  const host = $derived(hostOf(place));
  const local = $derived(place === LOCAL);
  const whats = $derived(whatsFor(place));
  const accounts = $derived(accountsFor(place, what));
  const remoteAgent = $derived(remoteAgentOf(what));
  const shell = $derived(isShell(what));
  const claude = $derived(what === 'claude');
  /** On a host that shares one account with a Claude pane open there: the account it will take. */
  const shared = $derived(!local && claude ? app.sharedPickOn(place) : undefined);

  /** Arguments: on a host, Claude starts from the host's defaults and Codex / opencode from nothing (never the Claude ones). */
  function argsFor(p: Place, w: What): string { return p !== LOCAL && w === 'claude' ? argsText(hostOf(p)?.claudeArgs) : ''; }
  argsInput = argsFor(first.place, first.what);

  function setPlace(p: Place) {
    const d = draftFor(p, ctx);
    place = p; what = d.what; cwd = d.cwd; account = d.account; keep = d.keep;
    argsInput = argsFor(p, d.what); saveDefaults = false; clearResume(); closeBrowse(); error = ''; missing = false;
  }
  function setWhat(w: What) {
    what = w;
    account = accountFor(place, w, ctx, ctx.memory?.per[place]?.accounts?.[w]);
    argsInput = argsFor(place, w); if (w !== 'claude') saveDefaults = false;
    clearResume(); error = ''; missing = false;
  }
  function clearResume() { resume = null; attach = null; }

  // ---------- arguments (hosts only) ----------
  const parsed = $derived(remoteAgent ? parseAgentArgs(remoteAgent, argsInput) : parseClaudeArgs(argsInput));
  const usesArgs = $derived(!local && (claude || !!remoteAgent));
  const bypassFlag = $derived(remoteAgent ? AGENT_BYPASS_FLAG[remoteAgent] : BYPASS_FLAG);
  const skip = $derived(!!bypassFlag && hasFlag(argsInput, bypassFlag));

  // ---------- folder ----------
  const folderOk = $derived(cwdOk(place, what, cwd));
  const needsFolder = $derived(!shell);
  let missing = $state(false);
  async function chooseLocal() {
    const [dir] = await sb.sftpPick(true);
    if (dir) { cwd = dir; clearResume(); missing = false; }
  }

  // Remote folder browser (sftp_list, the Files drawer's listing): only folders, those Orchestra can't quote shown but not usable.
  let browse = $state<{ path: string; home: string; rows: { path: string; shown: string; ok: boolean; name: string }[]; loading: boolean; error: string } | null>(null);
  let browseToken = 0;
  async function openBrowse() {
    const h = host;
    if (!h || !(await app.ensureHostKey(h))) return;
    // From the folder typed (or the home folder); one that isn't there opens the home folder instead.
    const start = folderOk && cwd.trim() ? cwd.trim() : '~';
    if (!(await loadBrowse(start)) && start !== '~') await loadBrowse('~');
  }
  /** Lists folder `p` (false when it couldn't: the error is shown, and Up still goes from `p`). */
  async function loadBrowse(p: string): Promise<boolean> {
    const h = host;
    if (!h) return false;
    const my = ++browseToken;
    browse = { path: browse?.path ?? p, home: browse?.home ?? '', rows: browse?.rows ?? [], loading: true, error: '' };
    try {
      const l = await sb.sftpList(sftpDest(h), p);
      if (my !== browseToken || !browse) return false;
      const rows = l.entries.filter((e) => e.isDir).map((e) => { const r = browseRow(l.path, l.home, e.name); return r ? { ...r, name: e.name } : null; })
        .filter((r): r is NonNullable<typeof r> => !!r).sort((a, b) => a.name.localeCompare(b.name));
      browse = { path: l.path, home: l.home, rows, loading: false, error: '' };
      return true;
    } catch (e) {
      if (my !== browseToken || !browse) return false;
      const k = errorKey(String(e));
      browse = { ...browse, path: p, rows: [], loading: false, error: k.detail || String(e) };
      return false;
    }
  }
  function closeBrowse() { browseToken++; browse = null; }
  function useBrowsed(p: string) { cwd = p; clearResume(); closeBrowse(); }
  const browseHere = $derived(browse ? homeRel(browse.path, browse.home) : '');
  const parentOf = (p: string) => p.replace(/\/+$/, '').replace(/\/[^/]*$/, '') || '/';

  // ---------- name ----------
  const taken = $derived(app.workspaces.flatMap((w) => w.panes.flatMap((p) => paneNames(p, app.home || undefined))));
  const fallback = $derived(local
    ? (what === 'codex' ? 'Codex' : what.startsWith('shell:') ? (app.shells.find((s) => `shell:${s.id}` === what)?.name ?? '') : (whats.find((c) => c.value === what)?.label ?? '')) // i18n-ignore: product name
    : shell ? (host ? host.name || host.host : '') : remoteAgent ? agentName(remoteAgent) : t('new.session.what.claude'));
  // Only Claude and the agents on a host are named after their folder; a shell or a local agent is named after what runs.
  const suggestion = $derived(suggestName({ cwd, fallback, taken, home: app.home || undefined, title: resume?.title, noFolder: shell || (local && !claude) }));

  // ---------- conversation ----------
  const canResume = $derived(claude && folderOk && !!cwd.trim() && (local ? !!resumeAccount(account) : app.settings.remoteClaude));
  const pickWhere = $derived(local ? (resumeAccount(account) ? { accountId: resumeAccount(account)! } : null) : { hostId: place });
  async function picked(c: ConversationRow) {
    picking = false;
    resume = { id: c.id, ...(conversationTitle(c) ? { title: conversationTitle(c)! } : {}) };
    attach = null;
    error = '';
    if (local || !host) return;
    // On a host, the conversation may still run in a kept-alive session: reattach to it (never a second Claude on it). If the
    // sessions can't be listed, the resume is refused rather than risk a second Claude on a live transcript.
    const hostId = host.id;
    const still = () => place === hostId && resume?.id === c.id;
    checking = true;
    try {
      const l = await app.listKept(hostId);
      if (!still()) return;
      const s = l.sessions.find((x) => x.sessionId === c.id);
      if (s) {
        const tab = app.keptInTab(hostId, s.name);
        if (app.keptOwner(hostId, s.name)) { clearResume(); error = t('new.session.err.taken'); }
        else if (tab) { clearResume(); error = t('new.session.convTakenTab', { name: tab.name }); }
        else if (s.ready && req.canKeep) { attach = s.name; keep = true; }
      }
    } catch (e) {
      if (still()) { clearResume(); error = t('new.session.convKeptFailed', { error: e instanceof Error ? e.message : String(e) }); }
    } finally { checking = false; }
  }

  // ---------- open ----------
  const overlay = $derived(picking || !!browse || !!app.hostKeyPrompt || app.sshPrompts.length > 0 || app.mcpApprovals.length > 0 || app.paletteOpen || app.settingsOpen);
  const plan = $derived(planOf({
    place, what, cwd, account, keep, whats, accounts, args: usesArgs ? parsed.args : [], canKeep: req.canKeep,
    ...(resume ? { resumeId: resume.id } : {}), ...(attach ? { attach } : {}),
    name: nameToSend(typedName, suggestion), saveDefaults: saveDefaults && claude && !local, shared: !!shared,
  }));
  const valid = $derived(!!plan && !(usesArgs && parsed.issue) && !busy && !checking);

  async function open() {
    if (!valid || !plan) { if (!plan) error = t('new.session.err.cantOpen'); return; }
    // What is opened is what was on screen when Open was pressed (the fields are disabled while busy).
    const p = plan;
    const draft = { place, what, cwd, account, keep };
    const isShared = !!shared;
    error = '';
    busy = true;
    try {
      // A local folder is checked first: a pane can't start in a folder that isn't there.
      if (local && 'cwd' in p && p.cwd && !(await be.dirExists(p.cwd))) { missing = true; return; }
      // Closed meanwhile (a slow network folder): nothing opens. Changed meanwhile: nothing opens either, and it says so.
      if (app.newSession !== req) return;
      if (JSON.stringify(plan) !== JSON.stringify(p)) { error = t('new.session.err.cantOpen'); return; }
      const r = app.runNewSession(p, req.cell);
      if (r !== 'opened') { error = ERR[r]; return; }
      app.rememberNewSession(remember(app.settings.newSessionLast, draft.place, memoryOf(draft, !isShared)));
      close();
    } finally {
      busy = false;
      // The locked fields dropped the focus: back to the name, so Enter works again after a refusal.
      if (app.newSession === req) void tick().then(() => nameField?.focus());
    }
  }
  function close() { app.newSession = null; }
  const ERR = {
    manual: t('new.session.err.manual'), taken: t('new.session.err.taken'), off: t('new.session.err.off'), gone: t('new.session.err.gone'), failed: t('new.session.err.failed'),
  } as const;

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      // Another dialog on top closes first.
      if (picking || app.hostKeyPrompt || app.sshPrompts.length || app.mcpApprovals.length || app.paletteOpen || app.settingsOpen) return;
      if (browse) { closeBrowse(); return; }
      close();
      return;
    }
    const target = e.target as HTMLInputElement | null;
    // Only an Enter typed in this dialog (never one meant for the palette, a terminal or another dialog).
    if (!dialogEl || !target || !dialogEl.contains(target)) return;
    if (enterOpens({ key: e.key, targetType: target?.tagName === 'INPUT' ? target.type : undefined, isComposing: e.isComposing, repeat: e.repeat },
      { overlay, valid, sinceOpenMs: Date.now() - openedAt })) { e.preventDefault(); void open(); }
  }

  // Keep the choices valid while the dialog is open (an account or host removed meanwhile, remote Claude turned off).
  $effect(() => {
    const list = accounts;
    untrack(() => { if (account && !pickable(list, account)) account = accountFor(place, what, ctx); });
  });
  $effect(() => {
    const list = whats;
    untrack(() => { if (!pickable(list, what)) { const w = list.find((c) => !c.why)?.value; if (w) setWhat(w); } });
  });

  let dialogEl = $state<HTMLElement>();
  let nameField = $state<HTMLInputElement>();
  // The name field first, so Ctrl+Shift+N, Enter opens the remembered choice (Enter is ignored for its first 400 ms: keys typed
  // ahead for a terminal never launch anything).
  onMount(() => nameField?.focus());

  const accountHint = $derived(shared ? t('new.session.accountShared', { name: app.remoteAccountName(shared.accountId) })
    : account === 'auto' ? t('new.session.accountHint.auto') : account.startsWith('tag:') ? t('new.session.accountHint.tag')
    : account === 'default' ? t('new.session.accountHint.default') : account === 'server' ? t('new.session.accountHint.server')
    : account ? t('new.session.accountHint.account') : t('new.session.accountNone'));
  const convHint = $derived(attach ? t('new.session.convHintAttach') : resume ? t('new.session.convHintResume')
    : !folderOk || !cwd.trim() ? t('new.session.convNeedsFolder') : local && !resumeAccount(account) ? t('new.session.convNeedsAccount') : t('new.session.convHintNew'));
</script>

<svelte:window onkeydown={onKey} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="modal-back" onpointerdown={(e) => { if (e.target === e.currentTarget && !overlay) close(); }}>
  <div class="modal ns" role="dialog" aria-modal="true" aria-labelledby="ns-title" bind:this={dialogEl}>
    <h2 id="ns-title">{t('new.session.title')}</h2>
    <fieldset class="body" disabled={busy}>
      <div class="row2">
        <label class="field"><span>{t('new.session.where')}</span>
          <select value={place} onchange={(e) => setPlace(e.currentTarget.value)}>
            <option value={LOCAL}>{t('new.session.thisPc')}</option>
            {#each app.hosts as h (h.id)}<option value={h.id}>{h.group ? `${h.group} / ` : ''}{h.name || h.host}</option>{/each}
          </select>
        </label>
        <label class="field"><span>{t('new.session.what')}</span>
          <select value={what} onchange={(e) => setWhat(e.currentTarget.value)}>
            {#each whats as c (c.value)}<option value={c.value} disabled={!!c.why}>{c.label}</option>{/each}
          </select>
        </label>
      </div>
      {#each [...new Set(whats.filter((c) => c.why).map((c) => c.why ?? ''))] as why (why)}<span class="hint">{t('new.session.whyOff', { what: whats.filter((c) => c.why === why).map((c) => c.label).join(', '), why })}</span>{/each}

      {#if needsFolder || local}
        <label class="field"><span>{shell ? t('new.session.folderOptional') : t('new.session.folder')}</span>
          <span class="inrow">
            <input class="mono" type="text" bind:value={cwd} oninput={() => { clearResume(); missing = false; }} spellcheck="false" aria-invalid={!folderOk || missing}
              placeholder={local ? (app.settings.agentCwd || app.home) : '~'} />
            {#if local}<button class="btn" type="button" title={t('new.session.chooseTitle')} onclick={() => void chooseLocal()}>{t('new.session.choose')}</button>
            {:else}<button class="btn" type="button" title={t('new.session.chooseTitle')} aria-expanded={!!browse} onclick={() => (browse ? closeBrowse() : void openBrowse())}>{t('new.session.choose')}</button>{/if}
          </span>
        </label>
        <span class="hint" class:bad={!folderOk || missing}>
          {#if missing}{t('new.session.folderMissing')}{:else if local}{folderOk ? t('new.session.folderLocalHint', { dir: shell || what === 'codex' ? app.home : app.settings.agentCwd || app.home }) : t('new.session.folderBad')}{:else}{t('remote.session.dialog.folderHint')}{/if}
        </span>
        {#if browse && host}
          <div class="browse" role="group" aria-label={t('new.session.browse.title', { host: host.name || host.host })}>
            <div class="bhead">
              <button class="iconbtn" type="button" title={t('new.session.browse.up')} aria-label={t('new.session.browse.up')} disabled={browse.path === '/'} onclick={() => void loadBrowse(parentOf(browse!.path))}><Icon name="up" size={13} /></button>
              <code title={browse.path}>{browseHere}</code>
              <button class="btn small" type="button" disabled={!cwdOk(place, what, browseHere)} onclick={() => useBrowsed(browseHere)}>{t('new.session.browse.use')}</button>
              <button class="iconbtn" type="button" title={t('new.session.browse.close')} aria-label={t('new.session.browse.close')} onclick={closeBrowse}><Icon name="x" size={12} /></button>
            </div>
            {#if browse.loading}<p class="hint">{t('new.session.browse.loading')}</p>
            {:else if browse.error}<p class="hint bad">{t('new.session.browse.failed', { error: browse.error })}</p>
            {:else if !browse.rows.length}<p class="hint">{t('new.session.browse.empty')}</p>
            {:else}
              <ul>
                {#each browse.rows as r (r.path)}
                  <li><button type="button" class="brow" disabled={!r.ok} title={r.ok ? r.shown : t('new.session.browse.cantQuote')} onclick={() => void loadBrowse(r.path)} ondblclick={() => r.ok && useBrowsed(r.shown)}>
                    <Icon name="folder" size={12} /> {r.name}</button></li>
                {/each}
              </ul>
            {/if}
          </div>
        {/if}
      {:else}
        <span class="hint">{t('new.session.folderRemoteShell')}</span>
      {/if}

      <label class="field"><span>{t('new.session.name')}</span>
        <input type="text" bind:this={nameField} bind:value={typedName} maxlength="80" placeholder={suggestion.name} />
      </label>
      {#if !shell}<span class="hint">{t('new.session.nameHint')}</span>{/if}

      {#if claude}
        <div class="field"><span>{t('new.session.conversation')}</span>
          <span class="inrow">
            <code class="conv">{attach ? t('new.session.convAttached', { name: attach }) : resume ? (resume.title ?? resume.id) : t('new.session.convNew')}</code>
            {#if resume}<button class="btn ghost" type="button" onclick={clearResume}>{t('new.session.convClear')}</button>{/if}
            <button class="btn" type="button" disabled={!canResume || checking} onclick={() => (picking = true)}>{t('new.session.convResume')}</button>
          </span>
        </div>
        <span class="hint">{checking ? t('new.session.convChecking') : convHint}</span>

        <label class="field"><span>{t('new.session.account')}</span>
          <select value={shared ? '' : account} disabled={!!shared || !accounts.length} onchange={(e) => { account = e.currentTarget.value; if (local) clearResume(); }}>
            {#if shared}<option value="">{app.remoteAccountName(shared.accountId)}</option>{/if}
            {#each accounts as c (c.value)}<option value={c.value}>{c.label}{c.hint ? ` · ${c.hint}` : ''}</option>{/each}
          </select>
        </label>
        <span class="hint">{accountHint}</span>
      {:else if what.startsWith('kind:')}
        <label class="field"><span>{t('new.session.kindAccount')}</span>
          <select bind:value={account}>{#each accounts as c (c.value)}<option value={c.value}>{c.label}</option>{/each}</select>
        </label>
      {:else if what === 'codex'}
        <span class="hint">{t('new.session.codexPlainHint')}</span>
      {:else if remoteAgent}
        <span class="hint">{t('new.session.agentOwnLogin', { agent: agentName(remoteAgent) })}</span>
      {/if}

      {#if !local && !shell && req.canKeep}
        <label class="chk"><input type="checkbox" bind:checked={keep} disabled={!!attach} /> {t('remote.session.dialog.keepAlive')}</label>
      {/if}

      {#if usesArgs}
        {#if bypassFlag}<label class="chk"><input type="checkbox" checked={skip} disabled={!!attach} onchange={(e) => (argsInput = toggleFlag(argsInput, bypassFlag, e.currentTarget.checked))} /> {claude ? t('remote.session.dialog.skip') : bypassFlag}</label>{/if}
        <label class="field"><span>{claude ? t('remote.session.dialog.args') : t('remote.agent.args')}</span>
          <input class="mono" type="text" bind:value={argsInput} disabled={!!attach} placeholder={claude ? '--model=opus' : '--model=gpt-5'} spellcheck="false" aria-invalid={!!parsed.issue} />
        </label>
        <span class="hint" class:bad={!!parsed.issue}>{parsed.issue ? argsIssueText(parsed.issue) : claude ? t('remote.session.dialog.argsHint') : t('remote.agent.argsHint')}</span>
        {#if claude}<label class="chk"><input type="checkbox" bind:checked={saveDefaults} /> {t('remote.session.dialog.remember')}</label>{/if}
      {:else if local && claude}
        <span class="hint">{t('new.session.skipLocal', { state: app.settings.claudeBypass ? t('new.session.skipOn') : t('new.session.skipOff') })} {t('new.session.argsLocal')}</span>
      {/if}
    </fieldset>
    <div class="foot">
      {#if error}<span class="err" role="alert">{error}</span>{/if}
      <button class="btn ghost" type="button" onclick={close}>{t('remote.session.dialog.cancel')}</button>
      <button class="btn primary" type="button" disabled={!valid} onclick={() => void open()}>{busy ? t('new.session.opening') : t('remote.session.dialog.open')}</button>
    </div>
  </div>
</div>

{#if picking && pickWhere}
  <ConversationPicker pick={{ where: pickWhere, cwd: cwd.trim() || '~' }} onpick={(c) => void picked(c)} onclose={() => (picking = false)} />
{/if}

<style>
  .ns { width: min(560px, calc(100vw - 32px)); }
  fieldset.body { border: 0; margin: 0; min-width: 0; }
  .row2 { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
  .inrow { display: flex; gap: 6px; align-items: center; min-width: 0; text-transform: none; letter-spacing: normal; }
  .inrow input { flex: 1; min-width: 0; }
  .mono { font-family: var(--mono, monospace); font-size: 12.5px; }
  select { width: 100%; }
  .chk { display: flex; gap: 8px; align-items: center; color: var(--text); }
  .hint.bad { color: var(--bad); }
  .conv { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--muted); font-size: 12px; }
  .btn:disabled { opacity: 0.4; pointer-events: none; }
  .btn.small { padding: 2px 9px; font-size: 11.5px; }
  .foot .err { margin-right: auto; color: var(--bad); font-size: 12px; }
  .browse { border: 1px solid var(--border); border-radius: 6px; padding: 6px; display: grid; gap: 4px; }
  .bhead { display: flex; gap: 6px; align-items: center; min-width: 0; }
  .bhead code { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 12px; }
  .browse ul { list-style: none; margin: 0; padding: 0; max-height: 180px; overflow: auto; }
  .brow { display: flex; gap: 6px; align-items: center; width: 100%; text-align: left; background: none; border: 0; color: var(--text); padding: 3px 6px; border-radius: 4px; cursor: pointer; font-size: 12.5px; }
  .brow:hover:not(:disabled) { background: var(--raise); }
  .brow:disabled { opacity: 0.45; cursor: not-allowed; }
</style>
