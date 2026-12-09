<script lang="ts">
  import { app } from '../lib/store.svelte.ts';
  import { accountDir, displayName, providerLabel } from '../lib/model.ts';
  import type { Account, Provider } from '../lib/model.ts';
  import { addable } from '../lib/providers.ts';
  import { validToken } from '../lib/remotelaunch.ts';
  import { kindOf } from '../lib/agentkinds.ts';
  import { capName, kindOwnText } from '../lib/kindtext.ts';
  import { t, tk } from '../lib/i18n.ts';
  import Seg from './Seg.svelte';

  // Sentences with markup: {dir}, {login}, {line} and {flag} are painted as <code>; **...** as bold (see locales/en/dialogs.ts).
  const SPLIT = '\u0001';
  const hintFolder = t('dialogs.account.hintFolder', { dir: SPLIT }).split(SPLIT);
  const hintShared = t('dialogs.account.hintShared').split('**');
  const hintLogin = t('dialogs.account.hintLogin', { login: SPLIT }).split(SPLIT);
  const codexFolder = t('dialogs.account.codexHintFolder', { dir: SPLIT }).split(SPLIT);
  const codexStore = t('dialogs.account.codexHintStore', { line: SPLIT }).split(SPLIT);
  const codexLogin = t('dialogs.account.codexHintLogin', { login: SPLIT }).split(SPLIT);
  const ocFolder = t('dialogs.account.opencodeHintFolder', { dir: SPLIT }).split(SPLIT);
  const ocIsolation = t('dialogs.account.opencodeHintIsolation', { flag: SPLIT }).split(SPLIT);
  const ocLogin = t('dialogs.account.opencodeHintLogin', { login: SPLIT }).split(SPLIT);
  const agyFolder = t('dialogs.account.agyHintFolder', { dir: SPLIT }).split(SPLIT);
  const agyStore = t('dialogs.account.agyHintStore', { var: SPLIT }).split(SPLIT);
  const agyLogin = t('dialogs.account.agyHintLogin', { login: SPLIT }).split(SPLIT);
  // kinds: an agent kind without wording of its own (a new entry of agentkinds.json) gets these, filled from its descriptor.
  const otherLogin = t('dialogs.account.otherHintLogin', { login: SPLIT }).split(SPLIT);
  const otherLoginInside = t('dialogs.account.otherHintLoginInside', { login: SPLIT }).split(SPLIT);

  let provider = $state<Provider>('claude');
  let name = $state('');
  let useDefault = $state(false);
  let busy = $state(false);
  let error = $state('');
  /** Codex/opencode/Antigravity account already created: the dialog switches to offering «Sign in». */
  let created = $state<Account | null>(null);
  /** Claude only, with remote Claude on: 'local' = a folder signed in on this computer; 'sshOnly' = only a token, for SSH
   *  hosts (no folder, no login terminal; see sshonly.ts). */
  let claudeMode = $state<'local' | 'sshOnly'>('local');
  let token = $state('');

  // kinds: who manages the account, its names, whether it is installed and which agents are offered come from the
  // descriptor of the chosen kind (agentkinds.json); only the long explanations of each agent are written here.
  const kind = $derived(kindOf(provider));
  const isClaude = $derived(kind.account.manager === 'claude');
  const sshOnly = $derived(isClaude && claudeMode === 'sshOnly' && app.settings.remoteClaude);
  const tokenOk = $derived(validToken(token));
  /** The descriptor says only the usual folder can be an account (a second folder would not keep a separate sign-in). */
  const onlyDefault = $derived(!isClaude && !kind.account.ownFolders);
  const dir = $derived(accountDir(provider, app.home, name || 'name'));
  const defaultTaken = $derived(!isClaude && useDefault && app.hasDefaultAccount(provider));
  const defaultName = $derived(kindOwnText(provider, (n) => tk(`dialogs.account.defaultName${capName(n)}`, undefined, ''))
    ?? t('dialogs.account.defaultNameOther', { name: kind.name }));
  const useDefaultLabel = $derived(kindOwnText(provider, (n) => tk(`dialogs.account.${n}UseDefault`, undefined, ''))
    ?? t('dialogs.account.otherUseDefault', { name: kind.name, dir: `~/${kind.account.defaultDir}` }));
  const useDefaultHint = $derived(kindOwnText(provider, (n) => tk(`dialogs.account.${n}UseDefaultHint`, undefined, ''))
    ?? t('dialogs.account.otherUseDefaultHint', { name: kind.name }));
  /** Has this agent a long explanation of its own below? (Codex, opencode, Antigravity.) */
  const ownHints = $derived(provider === 'codex' || provider === 'opencode' || provider === 'antigravity');
  const loginCommand = $derived([kind.launch.command, ...(kind.launch.loginArgs ?? [])].join(' '));
  const finalName = $derived(name.trim() || (useDefault ? defaultName : ''));
  const clash = $derived(!sshOnly && !(useDefault && !isClaude) && app.accounts.some((a) => a.dir.toLowerCase() === dir.toLowerCase()));
  const installed = $derived(isClaude ? true : app.providers?.kinds?.[provider]?.installed);
  // The stable agents always; an experimental one only when its program was found on PATH (or it already has an account).
  const options = $derived(addable(app.providers?.kinds, app.accounts).map((p) => {
    const k = kindOf(p);
    const label = tk(`dialogs.account.option.${k.id}`, undefined, providerLabel(p));
    return { id: p, label: k.status === 'experimental' ? t('dialogs.account.optionExperimental', { name: label }) : label };
  }));

  function pick(p: Provider) {
    const k = kindOf(p);
    provider = p;
    useDefault = k.account.manager !== 'claude' && !k.account.ownFolders; // only its usual folder: nothing else to choose
    error = '';
  }

  async function create() {
    if (!finalName || clash || defaultTaken || busy || (sshOnly && token.trim() !== '' && !tokenOk)) return;
    busy = true;
    error = '';
    try {
      if (sshOnly) {
        // Only the token (or nothing: its own login on servers): no folder, no prepareClaudeDir, no terminal. The field is emptied whatever happens.
        const ok = await app.addSshOnlyAccount(finalName, token);
        token = '';
        if (ok) app.accountDialog = false;
      } else if (isClaude) {
        await app.addAccount(name);
        app.accountDialog = false;
      } else {
        created = await app.addProviderAccount(provider as Exclude<Provider, 'claude'>, finalName, { useDefault });
      }
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  function signIn() {
    if (created) app.signIn(created.id);
    app.accountDialog = false;
  }
</script>

<svelte:window onkeydown={(e) => { if (e.key === 'Escape') app.accountDialog = false; }} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="modal-back" onpointerdown={(e) => { if (e.target === e.currentTarget) app.accountDialog = false; }}>
  <div class="modal">
    <h2>{created ? t('dialogs.account.doneTitle', { name: displayName(created.name) }) : t('dialogs.account.title')}</h2>
    {#if created}
      <div class="body">
        <p class="hint">{t('dialogs.account.doneHint')}</p>
      </div>
      <div class="foot">
        <button class="btn ghost" onclick={() => (app.accountDialog = false)}>{t('dialogs.account.later')}</button>
        <button class="btn primary" onclick={signIn}>{t('dialogs.account.signIn')}</button>
      </div>
    {:else}
      <div class="body">
        <div class="field"><span>{t('dialogs.account.providerLabel')}</span><Seg {options} value={provider} onchange={pick} /></div>
        {#if isClaude && app.settings.remoteClaude}
          <div class="field"><span>{t('dialogs.account.claudeModeLabel')}</span>
            <Seg options={[{ id: 'local', label: t('dialogs.account.claudeModeLocal') }, { id: 'sshOnly', label: t('dialogs.account.claudeModeSshOnly') }]}
              value={claudeMode} onchange={(v) => { claudeMode = v as 'local' | 'sshOnly'; error = ''; }} />
          </div>
        {/if}
        {#if !isClaude}
          <label class="chk">
            <input type="checkbox" bind:checked={useDefault} disabled={app.hasDefaultAccount(provider) || onlyDefault} />
            {useDefaultLabel}
          </label>
          {#if useDefault}
            <p class="hint">{useDefaultHint}</p>
          {/if}
          {#if onlyDefault}<p class="hint">{t('dialogs.account.otherOnlyDefault', { name: kind.name })}</p>{/if}
        {/if}
        <label class="field"><span>{t('dialogs.account.nameLabel')}</span><input bind:value={name} placeholder={useDefault && !isClaude ? defaultName : t('dialogs.account.namePlaceholder')} onkeydown={(e) => e.key === 'Enter' && create()} /></label>

        {#if sshOnly}
          <label class="field"><span>{t('dialogs.account.sshOnlyTokenLabel')}</span>
            <input type="password" autocomplete="off" spellcheck="false" placeholder={t('settings.accounts.tokenPlaceholder')} bind:value={token}
              onkeydown={(e) => e.key === 'Enter' && create()} />
          </label>
          <p class="hint">{t('dialogs.account.sshOnlyHint')}</p>
          <p class="hint">{t('dialogs.account.sshOnlyHowTo')}</p>
          <p class="hint">{t('remote.login.addHint')}</p>
          {#if token.trim() && !tokenOk}<p class="hint" style="color:var(--bad)">{t('store.toast.tokenInvalid')}</p>{/if}
        {:else if isClaude}
          <p class="hint">
            {hintFolder[0]}<code>{dir}</code>{hintFolder[1]}
            {#each hintShared as seg, i}{#if i % 2}<b>{seg}</b>{:else}{seg}{/if}{/each}
            {hintLogin[0]}<code>/login</code>{hintLogin[1]}<!-- i18n-ignore: command name -->
          </p>
        {:else if provider === 'codex' && !useDefault}
          <p class="hint">{codexFolder[0]}<code>{dir}</code>{codexFolder[1]}</p>
          <p class="hint">{codexStore[0]}<code>cli_auth_credentials_store = "file"</code>{codexStore[1]}<!-- i18n-ignore: config line --></p>
          <p class="hint">{codexLogin[0]}<code>codex login</code>{codexLogin[1]}<!-- i18n-ignore: command name --></p>
        {:else if provider === 'opencode' && !useDefault}
          <p class="hint">{ocFolder[0]}<code>{dir}</code>{ocFolder[1]}</p>
          <p class="hint">{ocIsolation[0]}<code>--standalone</code>{ocIsolation[1]}<!-- i18n-ignore: CLI flag --></p>
          <p class="hint">{ocLogin[0]}<code>opencode auth login</code>{ocLogin[1]}<!-- i18n-ignore: command name --></p>
        {:else if provider === 'antigravity' && !useDefault}
          <p class="hint">{agyFolder[0]}<code>{dir}</code>{agyFolder[1]}</p>
          <p class="hint">{agyStore[0]}<code>AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1</code>{agyStore[1]}<!-- i18n-ignore: env var --></p>
          <p class="hint">{agyLogin[0]}<code>agy</code>{agyLogin[1]}<!-- i18n-ignore: command name --></p>
          <p class="hint">{t('dialogs.account.agyHintLimits')}</p>
        {:else if !ownHints}
          <!-- kinds: generic explanation, from the descriptor: the folder and its variables, then how to sign in. -->
          {#if !useDefault}
            <p class="hint">{t('dialogs.account.otherHintFolder', { dir, name: kind.name, vars: kind.account.env.map((r) => r.var).join(', ') })}</p>
          {/if}
          {#if kind.launch.loginArgs}
            <p class="hint">{otherLogin[0]}<code>{loginCommand}</code>{otherLogin[1]}</p>
          {:else}
            <p class="hint">{otherLoginInside[0]}<code>{loginCommand}</code>{otherLoginInside[1]}</p>
          {/if}
        {/if}
        {#if kind.status === 'experimental'}<p class="hint" style="color:var(--warn)">{t('dialogs.account.experimental', { name: kind.name })}</p>{/if}
        {#if !isClaude && installed === false}<p class="hint" style="color:var(--warn)">{t('dialogs.account.notInstalled')}</p>{/if}
        {#if clash}<p class="hint" style="color:var(--bad)">{t('dialogs.account.clash')}</p>{/if}
        {#if defaultTaken}<p class="hint" style="color:var(--bad)">{t('dialogs.account.defaultTaken')}</p>{/if}
        {#if error}<p class="hint" style="color:var(--bad)">{error}</p>{/if}
      </div>
      <div class="foot">
        <button class="btn ghost" onclick={() => (app.accountDialog = false)}>{t('dialogs.account.cancel')}</button>
        <button class="btn primary" disabled={!finalName || clash || defaultTaken || busy || (sshOnly && token.trim() !== '' && !tokenOk)} onclick={create}>{sshOnly ? t('dialogs.account.create') : isClaude ? t('dialogs.account.claudeCreateOpen') : t('dialogs.account.create')}</button>
      </div>
    {/if}
  </div>
</div>

<style>
  code { color: var(--accent); user-select: text; }
  .btn:disabled { opacity: 0.4; pointer-events: none; }
  .chk { display: flex; align-items: center; gap: 8px; font-size: 12.5px; color: var(--text); }
</style>
