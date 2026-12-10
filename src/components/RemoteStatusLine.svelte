<script lang="ts">
  // "Claude status line" block of the host dialog: reads the server's ~/.claude/settings.json, says what is there and
  // offers ONE explicit, confirmed change (install / update / wrap / remove), showing exactly the entry that is written.
  // Logic in remotestatusline.ts; bytes over SSH in remote_claude.rs.
  import * as be from '../lib/backend.ts';
  import { t } from '../lib/i18n.ts';
  import { uploadDest } from '../lib/imagepaste.ts';
  import type { Host } from '../lib/model.ts';
  import { rslView } from '../lib/remotestatusline.ts';
  import type { RslView } from '../lib/remotestatusline.ts';

  interface Props { host: Host }
  let { host }: Props = $props();

  const PATH = '~/.claude/settings.json';
  let busy = $state(false);
  let view = $state<RslView | null>(null);
  let note = $state('');
  let error = $state('');

  function errText(e: unknown): string {
    const m = e instanceof Error ? e.message : String(e);
    if (m === 'hostkey') return t('host.dialog.rsl.errHostKey');
    if (m === 'auth') return t('host.dialog.rsl.errAuth');
    return t('host.dialog.rsl.error', { error: m });
  }

  async function check(): Promise<void> {
    busy = true; error = ''; note = ''; view = null;
    try {
      await be.sshLoginRetry(uploadDest(host)).catch(() => {}); // a fresh check may ask for the login again after a Cancel
      view = rslView(await be.remoteClaudeSettingsRead(uploadDest(host)));
    } catch (e) { error = errText(e); }
    busy = false;
  }

  async function apply(next: string, expected: string | null): Promise<void> {
    const removing = view?.kind === 'installed';
    busy = true; error = '';
    try {
      const r = await be.remoteClaudeSettingsWrite(uploadDest(host), expected, next);
      if (r === 'ok') { note = removing ? t('host.dialog.rsl.removed') : t('host.dialog.rsl.done'); view = null; }
      else if (r === 'changed') { error = t('host.dialog.rsl.changed'); view = null; }
      else { view = { kind: 'refuse', why: 'link' }; }
    } catch (e) { error = errText(e); }
    busy = false;
  }
</script>

<div class="rsl">
  <div class="top">
    <button type="button" class="btn ghost" disabled={busy} onclick={check}>{busy ? t('host.dialog.rsl.checking') : t('host.dialog.rsl.check')}</button>
  </div>
  {#if note}<p class="ok" role="status">{note}</p>{/if}
  {#if error}<p class="err" role="alert">{error}</p>{/if}
  {#if view}
    {#if view.kind === 'refuse'}
      <p class="msg">{view.why === 'link' ? t('host.dialog.rsl.link') : view.why === 'notFile' ? t('host.dialog.rsl.notFile') : view.why === 'notRunnable' ? t('host.dialog.rsl.notRunnable') : t('host.dialog.rsl.invalid', { error: view.error ?? '' })}</p>
    {:else if view.kind === 'installed'}
      {@const v = view}
      <p class="msg">{v.wrapped ? t('host.dialog.rsl.installedWrapped') : t('host.dialog.rsl.installed')}</p>
      <p class="msg dim">{v.wrapped ? t('host.dialog.rsl.willRemoveWrapped', { path: PATH }) : t('host.dialog.rsl.willRemove', { path: PATH })}</p>
      <div class="acts">
        <button type="button" class="btn ghost" disabled={busy} onclick={() => (view = null)}>{t('host.dialog.rsl.cancel')}</button>
        <button type="button" class="btn primary" disabled={busy} onclick={() => apply(v.next, v.expected)}>{t('host.dialog.rsl.remove')}</button>
      </div>
    {:else}
      {@const v = view}
      <p class="msg">{v.mode === 'wrap' ? t('host.dialog.rsl.other', { command: v.foreign ?? '' }) : v.mode === 'update' ? t('host.dialog.rsl.outdated') : t('host.dialog.rsl.none')}</p>
      <p class="msg dim">{t('host.dialog.rsl.willWrite', { path: PATH })}</p>
      <pre class="entry" data-testid="rsl-entry">{JSON.stringify({ statusLine: v.entry }, null, 2)}</pre>
      <div class="acts">
        <button type="button" class="btn ghost" disabled={busy} onclick={() => (view = null)}>{t('host.dialog.rsl.cancel')}</button>
        <button type="button" class="btn primary" disabled={busy} onclick={() => apply(v.next, v.expected)}>
          {v.mode === 'wrap' ? t('host.dialog.rsl.wrap') : v.mode === 'update' ? t('host.dialog.rsl.update') : t('host.dialog.rsl.install')}
        </button>
      </div>
    {/if}
  {/if}
</div>

<style>
  .rsl { display: grid; gap: 6px; padding: 8px 10px; border-radius: 8px; background: var(--panel-2); border: 1px solid var(--border); }
  .top, .acts { display: flex; gap: 8px; justify-content: flex-end; }
  .top { justify-content: flex-start; }
  .msg { margin: 0; font-size: 12px; color: var(--text); overflow-wrap: anywhere; }
  .msg.dim { color: var(--muted); }
  .ok { margin: 0; font-size: 12px; color: var(--ok, #8fcf7a); }
  .err { color: var(--bad); font-size: 12px; margin: 0; }
  .entry { margin: 0; max-height: 160px; overflow: auto; padding: 6px 8px; border-radius: 6px; background: var(--bg); border: 1px solid var(--border);
    font-size: 11px; white-space: pre-wrap; word-break: break-all; color: var(--muted); }
  .btn:disabled { opacity: 0.4; pointer-events: none; }
</style>
