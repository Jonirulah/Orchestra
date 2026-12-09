<script lang="ts">
  import { app } from '../lib/store.svelte.ts';
  import { t } from '../lib/i18n.ts';
  import type { Host } from '../lib/model.ts';
  import { answerError, introKey, maskedByDefault, saveOffer, secondsLeft, titleKey } from '../lib/sshprompt.ts';

  // Oldest first, one at a time. Escape cancels (that ssh is stopped before it sends anything); clicking outside does nothing.
  const r = $derived(app.sshPrompts[0]);
  const more = $derived(app.sshPrompts.length - 1);
  const host = $derived(r?.hostId ? (app.hosts.find((h) => h.id === r.hostId) as Host | undefined) : undefined);
  const hostName = $derived(host ? host.name || host.host : r?.target ?? '');
  const offer = $derived(!!r && saveOffer(r, host));

  let value = $state('');
  let save = $state(false);
  let reveal = $state(false);
  let shownAt = $state(0);
  let now = $state(Date.now());
  let input = $state<HTMLInputElement | undefined>();
  let box = $state<HTMLDivElement | undefined>();
  const err = $derived(answerError(value));
  const left = $derived(r ? secondsLeft(shownAt, r.expiresInSecs, now) : 0);

  // A new prompt: empty field, its own defaults. The field is focused only if a terminal did not have the keyboard: keys
  // typed into a terminal must never end up as a password (nor a password in a terminal).
  let lastId = '';
  $effect(() => {
    const id = r?.id ?? '';
    if (id === lastId) return;
    lastId = id;
    value = ''; save = false; shownAt = Date.now(); now = shownAt;
    reveal = r ? !maskedByDefault(r.kind) : false;
    if (!r) return;
    const typing = document.activeElement?.closest?.('.xterm');
    queueMicrotask(() => { if (typing) box?.focus(); else input?.focus(); });
  });
  $effect(() => {
    if (!r) return;
    const iv = setInterval(() => { now = Date.now(); }, 1000);
    return () => clearInterval(iv);
  });

  function cancel() { if (r) void app.answerSshPrompt(r, null); }
  function submit(e?: Event) {
    e?.preventDefault();
    if (!r || err) return;
    const v = value;
    value = '';
    void app.answerSshPrompt(r, v, offer && save);
  }
</script>

<svelte:window onkeydown={(e) => { if (e.key === 'Escape' && r) { e.preventDefault(); cancel(); } }} />

{#if r}
  <div class="modal-back">
    <div class="modal" role="dialog" aria-modal="true" aria-label={t(titleKey(r), { host: hostName })} tabindex="-1" bind:this={box}>
      <h2>{t(titleKey(r), { host: hostName })}</h2>
      <form class="body" onsubmit={submit}>
        <p class="hint">{t(introKey(r), { target: r.target })}</p>
        <!-- Plain text only: it came from ssh or the server. -->
        <pre class="said" data-testid="ssh-prompt-text">{r.text}</pre>
        {#if r.vaultRejected}<p class="warn">{t('ssh.prompt.vaultRejected')}</p>
        {:else if r.retry}<p class="warn">{t('ssh.prompt.retry')}</p>{/if}
        <div class="row">
          <input bind:this={input} bind:value type={reveal ? 'text' : 'password'} autocomplete="off" spellcheck="false"
            aria-label={t('ssh.prompt.answerLabel')} aria-invalid={!!err} data-testid="ssh-prompt-input" />
          <button type="button" class="btn ghost" onclick={() => (reveal = !reveal)}>{reveal ? t('ssh.prompt.hide') : t('ssh.prompt.show')}</button>
        </div>
        {#if err}<p class="err">{t(err)}</p>{/if}
        {#if offer}
          <label class="chk"><input type="checkbox" bind:checked={save} data-testid="ssh-prompt-save" /> {t('ssh.prompt.save')}</label>
        {/if}
        <p class="note">{t(offer ? 'ssh.prompt.note' : 'ssh.prompt.noteNoSave')} {t('ssh.prompt.expires', { secs: left })}</p>
        {#if more > 0}<p class="note">{t('ssh.prompt.queue', { n: more })}</p>{/if}
        <div class="foot">
          <button type="button" class="btn ghost" onclick={cancel}>{t('ssh.prompt.cancel')}</button>
          <button type="submit" class="btn primary" disabled={!!err}>{t('ssh.prompt.submit')}</button>
        </div>
      </form>
    </div>
  </div>
{/if}

<style>
  .said { margin: 0; padding: 9px 11px; border-radius: 8px; background: var(--panel-2); border: 1px solid var(--border); font: 12.5px 'Cascadia Mono', Consolas, monospace; white-space: pre-wrap; overflow-wrap: anywhere; max-height: 30vh; overflow: auto; user-select: text; }
  .row { display: flex; gap: 8px; align-items: center; }
  .row input { flex: 1; min-width: 0; }
  .chk { display: flex; gap: 8px; align-items: flex-start; font-size: 12.5px; line-height: 1.4; }
  .note { margin: 0; color: var(--muted); font-size: 12px; }
  .err { margin: 0; color: var(--danger, #e5484d); font-size: 12px; }
  .warn { margin: 0; padding: 8px 11px; border-radius: 7px; font-size: 12px; line-height: 1.4; color: var(--text); background: rgba(245, 185, 66, 0.1); border: 1px solid rgba(245, 185, 66, 0.4); }
  .foot { display: flex; justify-content: flex-end; gap: 8px; }
</style>
