<script lang="ts">
  // Settings → Agents → Account tags: groups of Claude accounts, each with its own queue (order) and policy (acctags.ts).
  import { app } from '../lib/store.svelte.ts';
  import { TAG_LIMITS, TAG_POLICY_IDS, tagPolicyHint, tagPolicyLabel } from '../lib/acctags.ts';
  import type { AccountTag, TagError, TagPolicy } from '../lib/acctags.ts';
  import { displayName } from '../lib/model.ts';
  import { isSshOnly } from '../lib/sshonly.ts';
  import type { RemoteAccount } from '../lib/sshonly.ts';
  import { t, tk } from '../lib/i18n.ts';
  import Icon from './Icon.svelte';
  import Seg from './Seg.svelte';
  import Toggle from './Toggle.svelte';

  const policyOptions = $derived(TAG_POLICY_IDS.map((id) => ({ id, label: tagPolicyLabel(id) })));
  /** Folder Claude accounts and token-only ones (marked): a local launch uses the first, a launch on an SSH host the ones
   *  with a token. */
  const claude = $derived<RemoteAccount[]>([...app.claudeAccounts, ...app.sshOnlyAccounts]);
  type Account = RemoteAccount;

  let newName = $state('');
  let error = $state<{ tag: string | null; code: TagError } | null>(null);
  let armed = $state<string | null>(null);
  let armTimer: number | undefined;

  const errText = (code: TagError) => tk(`settings.agents.tags.error.${code}`, { n: TAG_LIMITS.tags });
  const accountOf = (id: string): Account | undefined => claude.find((a) => a.id === id);
  const members = (tg: AccountTag): Account[] => tg.accounts.map(accountOf).filter((a): a is Account => !!a);
  const others = (tg: AccountTag): Account[] => claude.filter((a) => !tg.accounts.includes(a.id));

  function create(ev: SubmitEvent) {
    ev.preventDefault();
    const r = app.addTag(newName);
    if ('error' in r) { error = { tag: null, code: r.error }; return; }
    error = null;
    newName = '';
  }
  function rename(tg: AccountTag, ev: Event) {
    const el = ev.currentTarget as HTMLInputElement;
    const code = app.renameTag(tg.id, el.value);
    error = code ? { tag: tg.id, code } : null;
    el.value = app.accountTags.find((x) => x.id === tg.id)?.name ?? el.value;
  }
  function remove(id: string) {
    if (armed === id) { armed = null; app.removeTag(id); return; }
    armed = id;
    clearTimeout(armTimer);
    armTimer = window.setTimeout(() => (armed = null), 2600);
  }
</script>

<div class="s-row stack">
  <div class="lbl">
    <b>{t('settings.agents.tags.label')}</b>
    <small>{t('settings.agents.tags.hint')}</small>
  </div>
  <form class="newtag" onsubmit={create}>
    <input bind:value={newName} placeholder={t('settings.agents.tags.newPlaceholder')} aria-label={t('settings.agents.tags.newPlaceholder')} spellcheck="false" maxlength={TAG_LIMITS.name} />
    <button class="btn" type="submit" disabled={!newName.trim()}><Icon name="plus" size={13} /> {t('settings.agents.tags.add')}</button>
  </form>
  {#if error && error.tag === null}<p class="hint err" role="alert">{errText(error.code)}</p>{/if}

  {#each app.accountTags as tg (tg.id)}
    {@const list = members(tg)}
    {@const addable = others(tg)}
    <div class="s-acct">
      <div class="top">
        <input class="name" value={tg.name} aria-label={t('settings.agents.tags.nameAria')} spellcheck="false" maxlength={TAG_LIMITS.name}
          onchange={(e) => rename(tg, e)} onkeydown={(e) => { if (e.key === 'Enter') e.currentTarget.blur(); }} />
        <span class="count">{list.length === 1 ? t('settings.agents.tags.countOne') : t('settings.agents.tags.countMany', { n: list.length })}</span>
        <button class="btn ghost danger small" class:armed={armed === tg.id} onclick={() => remove(tg.id)}>
          {armed === tg.id ? t('settings.agents.tags.removeConfirm') : t('settings.agents.tags.remove')}
        </button>
      </div>
      {#if error && error.tag === tg.id}<p class="hint err" role="alert">{errText(error.code)}</p>{/if}
      <Seg options={policyOptions} value={tg.policy} onchange={(p: TagPolicy) => app.setTagPolicy(tg.id, p)} />
      <p class="hint">{tagPolicyHint(tg.policy)}</p>
      <div class="rot">
        <span class="hint"><b>{t('settings.agents.tags.rotateText')}</b> · {app.settings.autoRotateOnLimit ? t('settings.agents.tags.rotateHint') : t('settings.agents.tags.rotateHintOff')}</span>
        <Toggle value={tg.rotate !== false} label={t('settings.agents.tags.rotateLabel', { tag: tg.name })} onchange={(v) => app.setTagRotate(tg.id, v)} />
      </div>

      {#if list.length}
        <ol class="queue" aria-label={t('settings.agents.tags.queueAria', { tag: tg.name })}>
          {#each list as a, i (a.id)}
            <li>
              <span class="pos">{i + 1}</span>
              <span class="cdot" style:background={a.color}></span>
              <span class="nm">{displayName(a.name)}{#if isSshOnly(a)}<small class="tok">{t('ctx.host.sshOnlyHint')}</small>{/if}</span>
              <button class="ib" disabled={i === 0} title={t('settings.agents.tags.upTitle')} aria-label={t('settings.agents.tags.upAria', { name: displayName(a.name) })}
                onclick={() => app.shiftTagMember(tg.id, a.id, -1)}><Icon name="up" size={12} /></button>
              <button class="ib" disabled={i === list.length - 1} title={t('settings.agents.tags.downTitle')} aria-label={t('settings.agents.tags.downAria', { name: displayName(a.name) })}
                onclick={() => app.shiftTagMember(tg.id, a.id, 1)}><Icon name="down" size={12} /></button>
              <button class="ib" title={t('settings.agents.tags.removeMemberTitle')} aria-label={t('settings.agents.tags.removeMemberAria', { name: displayName(a.name) })}
                onclick={() => app.setTagMember(tg.id, a.id, false)}><Icon name="x" size={12} /></button>
            </li>
          {/each}
        </ol>
      {:else}
        <p class="hint">{t('settings.agents.tags.emptyQueue')}</p>
      {/if}

      {#if addable.length}
        <div class="addrow">
          <span class="hint">{t('settings.agents.tags.addMember')}</span>
          {#each addable as a (a.id)}
            <button class="chip" onclick={() => app.setTagMember(tg.id, a.id, true)} title={t('settings.agents.tags.addMemberTitle', { name: displayName(a.name) })}>
              <span class="cdot" style:background={a.color}></span>{displayName(a.name)}{#if isSshOnly(a)}<small class="tok">{t('ctx.host.sshOnlyHint')}</small>{/if}
            </button>
          {/each}
        </div>
      {/if}
    </div>
  {/each}
  {#if app.accountTags.length && !claude.length}<p class="hint">{t('settings.agents.tags.noClaude')}</p>{/if}
</div>

<style>
  .newtag { display: flex; gap: 8px; }
  .newtag input { flex: 1; min-width: 0; }
  .err { color: var(--bad); margin: 0; }
  .s-acct .name { flex: 1; min-width: 0; }
  .count { font-size: 11.5px; color: var(--muted); flex: none; }
  .small { padding: 2px 9px; font-size: 11.5px; flex: none; }
  .hint { margin: 0; }
  .queue { list-style: none; margin: 0; padding: 0; display: grid; gap: 3px; }
  .queue li { display: flex; align-items: center; gap: 8px; padding: 3px 6px; border-radius: 6px; background: var(--panel); }
  .pos { width: 16px; text-align: right; font-size: 11px; color: var(--faint); font-variant-numeric: tabular-nums; flex: none; }
  .cdot { width: 9px; height: 9px; border-radius: 50%; flex: none; display: inline-block; }
  .nm { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .ib { background: none; border: 0; color: var(--muted); padding: 2px 4px; border-radius: 4px; cursor: pointer; display: inline-flex; }
  .ib:hover:not(:disabled) { color: var(--text); background: var(--raise); }
  .ib:disabled { opacity: 0.3; cursor: default; }
  .tok { margin-left: 6px; font-size: 10.5px; color: var(--muted); }
  .rot { display: flex; align-items: center; gap: 10px; justify-content: space-between; }
  .addrow { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .chip { display: inline-flex; align-items: center; gap: 6px; font-size: 11.5px; padding: 2px 9px; border-radius: 12px;
    border: 1px dashed var(--border-strong); background: none; color: var(--text); cursor: pointer; }
  .chip:hover { background: var(--raise); }
</style>
