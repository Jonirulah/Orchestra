<script lang="ts">
  // "Open Claude here…" on a saved host: the account, the folder, a name, keep alive and the `claude` arguments of ONE pane
  // (remotelaunch.ts), starting from the host's defaults; it can also save the folder and arguments as those defaults.
  import { app } from '../lib/store.svelte.ts';
  import { t } from '../lib/i18n.ts';
  import { validRemoteDir } from '../lib/remotelaunch.ts';
  import type { ClaudeTarget } from '../lib/hostclaude.ts';
  import { BYPASS_FLAG, argsText, hasFlag, parseClaudeArgs, toggleFlag } from '../lib/claudeargs.ts';
  import { argsIssueText } from '../lib/claudeargstext.ts';

  const req = app.openClaudeDialog!;
  const host = app.hosts.find((x) => x.id === req.hostId)!;
  const menu = app.remoteClaudeMenu(host, true);
  let pick = $state(menu.hostDefault ? 'default' : menu.auto && menu.accounts.length ? 'auto' : menu.accounts[0] ? `acc:${menu.accounts[0].id}` : 'server');
  let cwd = $state(host.claudeDir ?? '~');
  let name = $state('');
  let keep = $state(req.keepAlive);
  let argsInput = $state(argsText(host.claudeArgs));
  let remember = $state(false);
  const parsed = $derived(parseClaudeArgs(argsInput));
  const skip = $derived(hasFlag(argsInput, BYPASS_FLAG));
  const cwdOk = $derived(validRemoteDir(cwd.trim() || '~'));
  const valid = $derived(cwdOk && !parsed.issue);

  function targetOf(v: string): ClaudeTarget | null {
    if (v === 'default') return null;
    if (v === 'auto') return { kind: 'auto' };
    if (v === 'server') return { kind: 'server' };
    if (v.startsWith('tag:')) return { kind: 'tag', id: v.slice(4) };
    return { kind: 'account', id: v.slice(4) };
  }
  function close() { app.openClaudeDialog = null; }
  function open() {
    if (!valid) return;
    const dir = cwd.trim() || '~';
    const r = app.openRemoteClaude(host.id, targetOf(pick), keep, undefined, { cwd: dir, name: name.trim() || undefined, args: parsed.args });
    if (r === 'manual') { app.toast(t('palette.hostManual')); return; }
    if (remember) app.setHostClaudeDefaults(host.id, dir, parsed.args);
    close();
  }
</script>

<svelte:window onkeydown={(e) => { if (e.key === 'Escape') close(); else if (e.key === 'Enter' && valid && (e.target as HTMLInputElement)?.type === 'text') open(); }} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="modal-back" onpointerdown={(e) => { if (e.target === e.currentTarget) close(); }}>
  <div class="modal" role="dialog" aria-label={t('remote.session.dialog.title', { host: host.name || host.host })}>
    <h2>{t('remote.session.dialog.title', { host: host.name || host.host })}</h2>
    <div class="body">
      <label class="field"><span>{t('remote.session.dialog.account')}</span>
        <select bind:value={pick}>
          {#if menu.hostDefault}<option value="default">{t('remote.session.dialog.hostDefault', { name: menu.hostDefault })}</option>{/if}
          {#if menu.auto && menu.accounts.length}<option value="auto">{t('remote.session.dialog.auto')}</option>{/if}
          {#each menu.tags as tg (tg.id)}<option value={`tag:${tg.id}`}>{t('remote.session.dialog.tag', { tag: tg.name })}</option>{/each}
          {#each menu.accounts as a (a.id)}<option value={`acc:${a.id}`}>{a.name}{a.limit ? ` · ${a.limit}` : ''}</option>{/each}
          <option value="server">{t('remote.session.serverLogin')} · {t('remote.session.serverLoginHint')}</option>
        </select>
      </label>
      <label class="field"><span>{t('remote.session.dialog.folder')}</span><input bind:value={cwd} placeholder="~" spellcheck="false" aria-invalid={!cwdOk} /></label>
      <span class="hint" class:bad={!cwdOk}>{t('remote.session.dialog.folderHint')}</span>
      <label class="field"><span>{t('remote.session.dialog.name')}</span><input bind:value={name} maxlength="60" placeholder={t('remote.session.dialog.namePlaceholder')} /></label>
      {#if req.canKeep}<label class="chk"><input type="checkbox" bind:checked={keep} /> {t('remote.session.dialog.keepAlive')}</label>{/if}
      <label class="chk"><input type="checkbox" checked={skip} onchange={(e) => (argsInput = toggleFlag(argsInput, BYPASS_FLAG, e.currentTarget.checked))} /> {t('remote.session.dialog.skip')}</label>
      <label class="field"><span>{t('remote.session.dialog.args')}</span><input bind:value={argsInput} placeholder="--model=opus" spellcheck="false" aria-invalid={!!parsed.issue} /></label>
      <span class="hint" class:bad={!!parsed.issue}>{parsed.issue ? argsIssueText(parsed.issue) : t('remote.session.dialog.argsHint')}</span>
      <label class="chk"><input type="checkbox" bind:checked={remember} /> {t('remote.session.dialog.remember')}</label>
    </div>
    <div class="foot">
      <button class="btn ghost" onclick={close}>{t('remote.session.dialog.cancel')}</button>
      <button class="btn primary" disabled={!valid} onclick={open}>{t('remote.session.dialog.open')}</button>
    </div>
  </div>
</div>

<style>
  .chk { display: flex; gap: 8px; align-items: center; color: var(--text); }
  select { width: 100%; }
  .hint.bad { color: var(--bad); }
  .btn:disabled { opacity: 0.4; pointer-events: none; }
</style>
