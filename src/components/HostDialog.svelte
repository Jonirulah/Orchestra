<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { app } from '../lib/store.svelte.ts';
  import { t } from '../lib/i18n.ts';
  import * as be from '../lib/backend.ts';
  import { ACCOUNT_COLORS, hostSecretKey } from '../lib/model.ts';
  import type { Host } from '../lib/model.ts';
  import { folderOrder } from '../lib/hostview.ts';
  import RemoteStatusLine from './RemoteStatusLine.svelte';
  import { remoteAccounts, validRemoteDir } from '../lib/remotelaunch.ts';
  import { anyDrop, hostEditDrops, mergeDrops, NO_DROPS } from '../lib/hostgrants.ts';
  import type { HostDrops } from '../lib/hostgrants.ts';
  import type { AgentAccess } from '../lib/model.ts';
  import { displayName } from '../lib/model.ts';
  import { isSshOnly } from '../lib/sshonly.ts';
  import { BYPASS_FLAG, argsText, hasFlag, parseClaudeArgs, toggleFlag } from '../lib/claudeargs.ts';
  import { argsIssueText } from '../lib/claudeargstext.ts';
  import { groupScope, isRemoteClaude } from '../lib/remoterotate.ts';

  let h = $state<Host>({ ...app.hostDialog!, tags: [...app.hostDialog!.tags] });
  /** Folders that already exist (in the sidebar order), to suggest them in the «Folder» field. */
  const folders = folderOrder(app.hosts, app.settings.hostFolders);
  let tagsText = $state(h.tags.join(', '));
  const exists = $derived(app.hosts.some((x) => x.id === h.id));
  /** The status line block talks to the SAVED host (its login and secrets are the ones in the vault). */
  const savedHost = $derived(app.hosts.find((x) => x.id === h.id));
  const claudeDirOk = $derived(!h.claudeDir?.trim() || validRemoteDir(h.claudeDir));

  // ---- "Claude accounts": automatic, a tag or an account (what a click and plain "Open Claude here" use) ----
  /** Select value: '' = automatic, `tag:<id>`, `acc:<id>`. */
  const defaultValue = (d: Host['claudeAccount']): string => (!d ? '' : 'server' in d ? 'server' : 'tag' in d ? `tag:${d.tag}` : `acc:${d.account}`);
  let claudePick = $state(defaultValue(h.claudeAccount));
  // Sharing one account on a host whose open Claude panes have tags with no account in common: an automatic rotation will refuse
  // to move them (remoterotate.ts `groupScope`, owner decision D2), so it is said here.
  const sharedDisjoint = $derived.by(() => {
    if (!h.claudeShared) return false;
    const panes = app.workspaces.flatMap((w) => w.panes).filter((p) => p.ref === h.id && isRemoteClaude(p));
    if (panes.length < 2) return false;
    const def: Host['claudeAccount'] = claudePick.startsWith('tag:') ? { tag: claudePick.slice(4) } : undefined;
    const g = groupScope(panes.map((p) => p.tagId), def, (id) => app.accountTags.find((x) => x.id === id)?.accounts);
    return !g.ok && g.why === 'disjoint';
  });
  // ---- accounts signed in on this server with their own login (plan F6.1; remotelaunch.ts `signInOf`) ----
  let loginPick = $state<string[]>([...(h.claudeLogins ?? [])]);
  /** Every Claude account can be ticked: folder accounts and SSH-only ones (with or without a token). */
  const loginCands = $derived([...app.claudeAccounts, ...app.sshOnlyAccounts]);
  const savedLogins = $derived(savedHost?.claudeLogins ?? []);
  function toggleLogin(id: string, on: boolean) { loginPick = on ? [...loginPick.filter((x) => x !== id), id] : loginPick.filter((x) => x !== id); }
  /** "Sign out on this server": two clicks, on a login the SAVED host lists. */
  let armedOut = $state<string | null>(null);
  async function signOut(id: string) {
    if (busy) return;
    if (armedOut !== id) { armedOut = id; return; }
    armedOut = null;
    busy = true;
    try {
      if (await app.signOutOnHost(h.id, id)) {
        loginPick = loginPick.filter((x) => x !== id);
        if (snapped) snapped.logins = snapped.logins.filter((x) => x !== id); // reverting the address must not tick it again
      }
    } finally { busy = false; }
  }
  const readyNow = (): string[] => (app.hosts.find((x) => x.id === h.id)?.claudeLoginsReady ?? []).filter((id) => loginPick.includes(id));
  /** Accounts a pane here can use: the ones holding a token and the ones ticked above. */
  const pickTokenAccounts = $derived(remoteAccounts(app.accounts, app.sshOnlyAccounts, { claudeLogins: loginPick }));
  /** Tags with a member that holds a token (the others could not open anything on a host), plus the saved one. */
  const pickTags = $derived(app.accountTags.filter((tg) => tg.accounts.some((id) => pickTokenAccounts.some((a) => a.id === id))
    || (h.claudeAccount && 'tag' in h.claudeAccount && h.claudeAccount.tag === tg.id)));
  /** The saved account when it no longer holds a token: still listed, so opening the dialog doesn't change it silently. */
  const savedAccount = $derived(h.claudeAccount && 'account' in h.claudeAccount && !pickTokenAccounts.some((a) => a.id === (h.claudeAccount as { account: string }).account)
    ? app.remoteAccountById(h.claudeAccount.account) : undefined);
  function claudeAccountOf(v: string): Host['claudeAccount'] {
    if (v.startsWith('tag:')) return { tag: v.slice(4) };
    if (v.startsWith('acc:')) return { account: v.slice(4) };
    if (v === 'server') return { server: true };
    return undefined;
  }
  // ---- default `claude` arguments (claudeargs.ts; "skip permissions" is its flag in the text) ----
  let argsInput = $state(argsText(h.claudeArgs));
  const argsParsed = $derived(parseClaudeArgs(argsInput));
  const skip = $derived(hasFlag(argsInput, BYPASS_FLAG));
  const valid = $derived(h.host.trim().length > 0 && claudeDirOk && !argsParsed.issue);

  // ---- access (password / key): the UI only WRITES secrets, never reads them ----
  let keys = $state<be.SshKeyInfo[]>([]);
  let newSecret = $state('');          // what is being typed; sent to the vault on save
  let clearSaved = $state(false);      // «Clear saved secret» pressed: deleted on save
  let usePickedPass = $state(false);   // copy the saved passphrase of the chosen key
  let busy = $state(false);
  let error = $state('');
  const kind = $derived(h.authMethod === 'password' ? 'password' : 'passphrase');
  /** What saving now would drop: what was granted to the saved host's destination (hostgrants.ts). Against the host as it is
   *  saved NOW (not when the dialog opened). */
  const pending = $derived(hostEditDrops(savedHost, cleaned()));
  // A saved secret about to be dropped is not offered as "Saved": the field asks for the new address's one.
  const hasSaved = $derived(!clearSaved && !pending[kind] && (kind === 'password' ? !!h.hasPassword : !!h.hasPassphrase));

  // Another destination: agent access and Claude status snap to off on screen (they were granted to the old address), so
  // turning them on again is a choice made with the new address in view. Back to the saved destination: they come back.
  let snapped: { access: AgentAccess; claudeStatus: boolean; logins: string[] } | null = null;
  $effect(() => {
    const moved = pending.destination;
    untrack(() => {
      if (moved && !snapped) {
        snapped = { access: h.agentAccess, claudeStatus: !!h.claudeStatus, logins: [...loginPick] };
        h.agentAccess = 'none';
        h.claudeStatus = false;
        loginPick = []; // an account's own login was chosen for the old server
      } else if (!moved && snapped) {
        if (h.agentAccess === 'none') h.agentAccess = snapped.access;
        if (!h.claudeStatus) h.claudeStatus = snapped.claudeStatus;
        if (!loginPick.length) loginPick = snapped.logins;
        snapped = null;
      }
    });
  });
  const privKeys = $derived(keys.filter((k) => k.hasPrivate && k.privatePath));
  const picked = $derived(keys.find((k) => k.privatePath && k.privatePath === h.identityFile?.trim()));

  onMount(() => { void be.sshKeysList().then((k) => (keys = k)).catch(() => {}); });

  function pickKey(path: string) { h.identityFile = path || undefined; usePickedPass = false; }
  function clearSecret() { clearSaved = true; newSecret = ''; usePickedPass = false; }

  /** Applies the secret changes in the vault and updates the flags. Dropped entries (another destination or key file) are
   *  deleted first, whatever their flag says, and waited for: a failure stops the save. */
  async function syncSecrets(drops: HostDrops): Promise<void> {
    const pwKey = hostSecretKey(h.id, 'password');
    const ppKey = hostSecretKey(h.id, 'passphrase');
    if (drops.password) { await be.secretDelete(pwKey); h.hasPassword = false; }
    if (drops.passphrase) { await be.secretDelete(ppKey); h.hasPassphrase = false; }
    // A method that is no longer used leaves no orphan secrets.
    if (h.authMethod !== 'password' && h.hasPassword) { await be.secretDelete(pwKey); h.hasPassword = false; }
    if (h.authMethod !== 'key' && h.hasPassphrase) { await be.secretDelete(ppKey); h.hasPassphrase = false; }
    if (h.authMethod === 'agent') return;
    const key = h.authMethod === 'password' ? pwKey : ppKey;
    const flag = h.authMethod === 'password' ? 'hasPassword' : 'hasPassphrase';
    if (clearSaved && !newSecret) { await be.secretDelete(key); h[flag] = false; }
    if (newSecret) { await be.secretSet(key, newSecret); h[flag] = true; }
    else if (usePickedPass && picked) { await be.secretCopy(`key:${picked.name}:passphrase`, key); h[flag] = true; }
    newSecret = '';
  }

  /** The host as it is saved: trimmed, empty fields removed. */
  function cleaned(): Host {
    return {
      ...h,
      tags: tagsText.split(',').map((s) => s.trim()).filter(Boolean),
      name: h.name.trim() || h.host.trim(),
      host: h.host.trim(),
      user: h.user?.trim() || undefined,
      group: h.group?.trim() || undefined,
      identityFile: h.identityFile?.trim() || undefined,
      proxyJump: h.proxyJump?.trim() || undefined,
      command: h.command?.trim() || undefined,
      claudeDir: h.claudeDir?.trim() && h.claudeDir.trim() !== '~' ? h.claudeDir.trim() : undefined,
      claudeAccount: claudeAccountOf(claudePick),
      claudeShared: h.claudeShared ? true : undefined,
      claudeArgs: argsParsed.args.length && !argsParsed.issue ? argsParsed.args : undefined,
      claudeLogins: loginPick.length ? [...loginPick] : undefined,
      // What the saved host knows now (a mark noted, or a sign-out done, while the dialog was open), for the logins still ticked.
      claudeLoginsReady: readyNow().length ? readyNow() : undefined,
      port: h.port ? Number(h.port) : undefined,
      hostKeyPolicy: h.hostKeyPolicy === 'confirm' || h.hostKeyPolicy === 'accept-new' ? h.hostKeyPolicy : undefined,
    };
  }

  /** Drops a failed save still owes: after stage 1 the saved host already has the new address, so a retry compares equal and
   *  would find nothing to drop, yet the old entries may still be in the vault. */
  let owed: HostDrops = { ...NO_DROPS };

  async function save() {
    if (!valid || busy) return;
    busy = true;
    error = '';
    const first = cleaned();
    const old = app.hosts.find((x) => x.id === h.id);
    const oldSnap = old ? ({ ...old } as Host) : undefined;
    const drops = mergeDrops(owed, hostEditDrops(old, first));
    try {
      if (anyDrop(drops)) {
        // What was granted to the old destination goes first: the host is saved with its new address, without the dropped
        // flags, with agent access None and Claude status off; the state is written and agents are told, both awaited. Only
        // then are the old entries deleted and the new secret written, so neither ssh after a crash nor an agent can pair the
        // old address with the new address's secret.
        owed = drops;
        app.saveHost(first, { vaultHandled: true, quiet: true });
        snapped = null; // the new address is the saved one now: nothing comes back if the dialog stays open after an error
        if (drops.password) h.hasPassword = false;
        if (drops.passphrase) h.hasPassphrase = false;
        await app.persistAndWait();
        await app.flushMcp();
      }
      await syncSecrets(drops);
      owed = { ...NO_DROPS };
    } catch (e) {
      const msg = String(e instanceof Error ? e.message : e);
      error = anyDrop(drops) ? t('host.dialog.saveStopped', { error: msg }) : msg;
      busy = false;
      return;
    }
    busy = false;
    // Same destination as just saved: nothing more is dropped; the flags and the access chosen on screen are saved.
    const final = { ...cleaned(), hasPassword: h.hasPassword, hasPassphrase: h.hasPassphrase };
    app.saveHost(final, { vaultHandled: true });
    // Tell what stays dropped after the whole edit (a secret or access set again in the same edit is not "lost").
    if (oldSnap && anyDrop(drops)) {
      const lost = (!!oldSnap.hasPassword && drops.password && !final.hasPassword) || (!!oldSnap.hasPassphrase && drops.passphrase && !final.hasPassphrase)
        || (drops.destination && ((oldSnap.agentAccess !== 'none' && final.agentAccess === 'none') || (!!oldSnap.claudeStatus && !final.claudeStatus)));
      if (lost) app.toast(drops.destination ? t('store.toast.hostGrantsDropped', { name: final.name || final.host }) : t('store.toast.hostKeyPassphraseDropped', { name: final.name || final.host }));
    }
    app.hostDialog = null;
  }
  /** Panes open on this host (hibernated, detached and held ones too): while there is any, Delete is refused (store `deleteHost`). */
  const openSessions = $derived(exists ? app.hostPaneCount(h.id) : 0);
  function remove() { if (busy) return; if (app.deleteHost(h.id)) app.hostDialog = null; }
</script>

<svelte:window onkeydown={(e) => { if (e.key === 'Escape' && !busy) app.hostDialog = null; }} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="modal-back" onpointerdown={(e) => { if (e.target === e.currentTarget && !busy) app.hostDialog = null; }}>
  <div class="modal">
    <h2>{exists ? t('host.dialog.titleEdit') : t('host.dialog.titleNew')}</h2>
    <div class="body">
      <div class="row2">
        <label class="field"><span>{t('host.dialog.nameLabel')}</span><input bind:value={h.name} placeholder={t('host.dialog.namePlaceholder')} /></label>
        <label class="field"><span>{t('host.dialog.groupLabel')}</span><input bind:value={h.group} placeholder={t('host.dialog.groupPlaceholder')} list="host-folders" autocomplete="off" />
          <datalist id="host-folders">{#each folders as f (f)}<option value={f}></option>{/each}</datalist></label>
      </div>
      <div class="row2">
        <label class="field"><span>{t('host.dialog.hostLabel')}</span><input bind:value={h.host} placeholder={t('host.dialog.hostPlaceholder')} /></label>
        <div class="row2">
          <label class="field"><span>{t('host.dialog.userLabel')}</span><input bind:value={h.user} placeholder="root" /></label> <!-- i18n-ignore: example value -->
          <label class="field"><span>{t('host.dialog.portLabel')}</span><input type="number" bind:value={h.port} placeholder="22" /></label>
        </div>
      </div>
      <div class="auth">
        <label class="field"><span>{t('host.dialog.authLabel')}</span>
          <select bind:value={h.authMethod} onchange={() => { newSecret = ''; clearSaved = false; usePickedPass = false; }}>
            <option value="agent">{t('host.dialog.authAgent')}</option>
            <option value="key">{t('host.dialog.authKey')}</option>
            <option value="password">{t('host.dialog.authPassword')}</option>
          </select>
        </label>
        {#if h.authMethod === 'key' || h.authMethod === 'agent'}
          <label class="field"><span>{h.authMethod === 'agent' ? t('host.dialog.keyPathOptionalLabel') : t('host.dialog.keyPathLabel')}</span>
            <input bind:value={h.identityFile} placeholder="C:\Users\you\.ssh\id_ed25519" /> <!-- i18n-ignore: example path -->
          </label>
        {/if}
        {#if h.authMethod === 'key' && privKeys.length}
          <label class="field"><span>{t('host.dialog.browseKeysLabel')}</span>
            <select value={picked?.privatePath ?? ''} onchange={(e) => pickKey((e.target as HTMLSelectElement).value)}>
              <option value="">{t('host.dialog.pickKey')}</option>
              {#each privKeys as k (k.name)}
                <option value={k.privatePath}>{k.name} · {k.keyType}{k.bits ? ' ' + k.bits : ''}{k.comment ? ' · ' + k.comment : ''}</option>
              {/each}
            </select>
          </label>
        {/if}
        {#if h.authMethod !== 'agent'}
          <div class="field secret">
            <span>{h.authMethod === 'password' ? t('host.dialog.secretPasswordLabel') : t('host.dialog.secretPassphraseLabel')}</span>
            {#if hasSaved}
              <div class="saved"><span class="badge">{t('host.dialog.savedBadge')}</span>
                <button type="button" class="btn ghost" onclick={clearSecret}>{t('host.dialog.clearSecret')}</button></div>
            {:else}
              <input type="password" autocomplete="new-password" spellcheck="false" bind:value={newSecret}
                placeholder={clearSaved ? t('host.dialog.secretClearedPlaceholder') : h.authMethod === 'password' ? t('host.dialog.passwordPlaceholder') : t('host.dialog.passphrasePlaceholder')} />
              {#if h.authMethod === 'key' && picked?.hasSavedPassphrase}
                <label class="chk small"><input type="checkbox" bind:checked={usePickedPass} /> {t('host.dialog.usePickedPassphrase', { name: picked.name })}</label>
              {/if}
            {/if}
            <span class="hint">{t('host.dialog.secretHint')}</span>
          </div>
        {/if}
        {#if h.authMethod !== 'agent' && (hasSaved || newSecret || usePickedPass)}
          <label class="field"><span>{t('host.dialog.hostKeyLabel')}</span>
            <select value={h.hostKeyPolicy ?? 'default'} onchange={(e) => { const v = (e.target as HTMLSelectElement).value; h.hostKeyPolicy = v === 'confirm' || v === 'accept-new' ? v : undefined; }}>
              <option value="default">{app.settings.sshHostKeyPolicy === 'confirm' ? t('host.dialog.hostKeyDefaultConfirm') : t('host.dialog.hostKeyDefaultAccept')}</option>
              <option value="confirm">{t('host.dialog.hostKeyConfirm')}</option>
              <option value="accept-new">{t('host.dialog.hostKeyAccept')}</option>
            </select>
            <span class="hint">{t('host.dialog.hostKeyHint')}</span>
          </label>
        {/if}
        {#if savedHost && pending.destination}<p class="warn" role="status">{t('host.dialog.dropDestination')}</p>
        {:else if savedHost?.hasPassphrase && pending.passphrase}<p class="warn" role="status">{t('host.dialog.dropKeyFile')}</p>{/if}
        {#if error}<p class="err" role="alert">{error}</p>{/if}
      </div>
      <div class="row2">
        <label class="field"><span>{t('host.dialog.jumpLabel')}</span><input bind:value={h.proxyJump} placeholder="user@bastion" /></label> <!-- i18n-ignore: example value -->
        <label class="field"><span>{t('host.dialog.tagsLabel')}</span><input bind:value={tagsText} placeholder={t('host.dialog.tagsPlaceholder')} /></label>
      </div>
      <label class="field"><span>{t('host.dialog.commandLabel')}</span><input bind:value={h.command} placeholder="cd /srv/app && bash -l" /></label> <!-- i18n-ignore: example command -->
      <label class="chk"><input type="checkbox" bind:checked={h.tmux} /> {@html t('host.dialog.tmuxLabel')}</label>
      <label class="chk"><input type="checkbox" bind:checked={h.remoteMetrics} /> {t('host.dialog.remoteMetricsLabel')}</label>
      <span class="hint">{t('host.dialog.remoteMetricsHint')}</span>
      <label class="chk"><input type="checkbox" bind:checked={h.claudeStatus} /> {t('host.dialog.claudeStatusLabel')}</label>
      <span class="hint">{t('host.dialog.claudeStatusHint')}</span>
      {#if h.claudeStatus}
        {#if savedHost}<RemoteStatusLine host={savedHost} />{:else}<span class="hint">{t('host.dialog.rsl.saveFirst')}</span>{/if}
      {/if}
      {#if app.settings.remoteClaude}
        <label class="field"><span>{t('host.dialog.claudeDirLabel')}</span><input bind:value={h.claudeDir} placeholder="~" spellcheck="false" aria-invalid={!claudeDirOk} /></label>
        <span class="hint" class:bad={!claudeDirOk}>{t('host.dialog.claudeDirHint')}</span>
        <label class="field"><span>{t('host.dialog.claudeAccountLabel')}</span>
          <select bind:value={claudePick}>
            <option value="">{t('host.dialog.claudeAccountAuto')}</option>
            <option value="server">{t('remote.session.serverLogin')} · {t('remote.session.serverLoginHint')}</option>
            {#if pickTags.length}
              <optgroup label={t('host.dialog.claudeAccountTags')}>
                {#each pickTags as tg (tg.id)}<option value={`tag:${tg.id}`}>{tg.name}</option>{/each}
              </optgroup>
            {/if}
            <optgroup label={t('host.dialog.claudeAccountAccounts')}>
              {#each pickTokenAccounts as a (a.id)}
                <option value={`acc:${a.id}`}>{displayName(a.name)}{isSshOnly(a) ? ` · ${t('ctx.host.sshOnlyHint')}` : ''}</option>
              {/each}
              {#if savedAccount}<option value={`acc:${savedAccount.id}`}>{t('host.dialog.claudeAccountNoToken', { name: displayName(savedAccount.name) })}</option>{/if}
            </optgroup>
          </select>
          <span class="hint">{t('host.dialog.claudeAccountHint')}</span>
        </label>
        <div class="field logins"><span>{t('remote.login.host.label')}</span>
          {#each loginCands as a (a.id)}
            {@const on = loginPick.includes(a.id)}
            {@const was = savedLogins.includes(a.id)}
            {@const panes = was && !on ? app.loginPanes(h.id, a.id) : 0}
            <div class="login-row">
              <label class="chk"><input type="checkbox" checked={on} onchange={(e) => toggleLogin(a.id, e.currentTarget.checked)} />
                <i class="cdot" style:background={a.color}></i>{displayName(a.name)}
                {#if on && was}<small class="hint">· {(savedHost?.claudeLoginsReady ?? []).includes(a.id) ? t('remote.login.host.ready') : t('remote.login.host.notReady')}</small>{/if}
              </label>
              {#if was && exists}
                <button class="btn ghost small danger" class:armed={armedOut === a.id} disabled={busy} title={t('remote.login.host.signOutTitle')} onclick={() => void signOut(a.id)}>
                  {armedOut === a.id ? t('remote.login.host.signOutConfirm') : t('remote.login.host.signOut')}
                </button>
              {/if}
            </div>
            {#if on && !was}<p class="hint warn">{t('remote.login.host.newWarn')}</p>{/if}
            {#if panes}<p class="hint warn">{t('remote.login.host.untickWarn', { n: panes })}</p>{/if}
          {:else}
            <p class="hint">{t('remote.login.host.none')}</p>
          {/each}
          <p class="hint">{t('remote.login.host.hint')}</p>
        </div>
        <label class="chk"><input type="checkbox" bind:checked={h.claudeShared} /> {t('host.dialog.claudeSharedLabel')}</label>
        <span class="hint">{t('host.dialog.claudeSharedHint')}</span>
        {#if sharedDisjoint}<p class="hint warn">{t('host.dialog.claudeSharedDisjoint')}</p>{/if}
        <label class="chk"><input type="checkbox" checked={skip} onchange={(e) => (argsInput = toggleFlag(argsInput, BYPASS_FLAG, e.currentTarget.checked))} /> {t('remote.session.host.skip')}</label>
        <label class="field"><span>{t('remote.session.host.args')}</span><input bind:value={argsInput} placeholder="--model=opus" spellcheck="false" aria-invalid={!!argsParsed.issue} /></label>
        <span class="hint" class:bad={!!argsParsed.issue}>{argsParsed.issue ? argsIssueText(argsParsed.issue) : t('remote.session.host.argsHint')}</span>
      {/if}
      <div class="field"><span>{t('host.dialog.colorLabel')}</span>
        <div class="colors">
          <button class="sw none" class:on={!h.color} onclick={() => (h.color = undefined)} title={t('host.dialog.noColorTitle')}>∅</button>
          {#each ACCOUNT_COLORS as c (c)}
            <button class="sw" class:on={h.color === c} style:background={c} onclick={() => (h.color = c)} aria-label={c}></button>
          {/each}
        </div>
      </div>
      <label class="field"><span>{t('host.dialog.notesLabel')}</span><textarea rows="2" bind:value={h.notes} placeholder={t('host.dialog.notesPlaceholder')}></textarea></label>
      <label class="field"><span>{t('host.dialog.accessLabel')}</span>
        <select bind:value={h.agentAccess}>
          <option value="none">{t('host.dialog.accessNone')}</option>
          <option value="read">{t('host.dialog.accessRead')}</option>
          <option value="ask">{t('host.dialog.accessAsk')}</option>
          <option value="full">{t('host.dialog.accessFull')}</option>
        </select>
        <span class="hint">{t('host.dialog.accessHint')}</span>
      </label>
    </div>
    <div class="foot">
      {#if exists}
        <span class="del">
          <button class="btn ghost" style="color:var(--bad)" aria-disabled={openSessions > 0} aria-describedby={openSessions ? 'host-del-why' : undefined} onclick={remove}>{t('host.dialog.delete')}</button>
          {#if openSessions}<span id="host-del-why" class="hint">{t('sidebar.ssh.act.removeBusy', { n: openSessions })}</span>{/if}
        </span>
      {/if}
      <button class="btn ghost" disabled={busy} onclick={() => (app.hostDialog = null)}>{t('host.dialog.cancel')}</button>
      <button class="btn primary" disabled={!valid || busy} onclick={save}>{t('host.dialog.save')}</button>
    </div>
  </div>
</div>

<style>
  .del { margin-right: auto; display: flex; align-items: center; gap: 4px 8px; flex-wrap: wrap; min-width: 0; flex: 1 1 auto; }
  .del .hint { font-size: 11.5px; }
  .del [aria-disabled='true'] { opacity: .55; cursor: not-allowed; }
  .chk { display: flex; gap: 8px; align-items: center; color: var(--text); }
  .colors { display: flex; gap: 7px; }
  .sw { width: 22px; height: 22px; border-radius: 6px; border: 2px solid transparent; }
  .sw.on { border-color: #fff; }
  .sw.none { background: var(--bg); border: 1px solid var(--border-strong); color: var(--muted); }
  .sw.none.on { border-color: #fff; }
  select { width: 100%; }
  .auth { display: grid; gap: 8px; padding: 8px 10px; border-radius: 8px; background: var(--panel-2); border: 1px solid var(--border); }
  .saved { display: flex; align-items: center; gap: 10px; }
  .badge { color: var(--ok, #8fcf7a); font-size: 12px; }
  .chk.small { font-size: 12px; color: var(--muted); }
  .err { color: var(--bad); font-size: 12px; margin: 0; }
  .warn { color: var(--warn); font-size: 12px; margin: 0; }
  .hint.bad { color: var(--bad); }
  .btn:disabled { opacity: 0.4; pointer-events: none; }
  .logins { display: grid; gap: 4px; }
  .login-row { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .login-row .cdot { width: 8px; height: 8px; border-radius: 50%; display: inline-block; }
  .logins .hint { margin: 0; }
  .login-row small { color: var(--muted); }
  .btn.armed { color: var(--bad); }
</style>
