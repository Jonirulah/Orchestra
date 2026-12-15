<script lang="ts">
  // Text editor of the Files drawer: a remote file in a plain monospace textarea. The text is shown as text (never
  // HTML). Saving never clobbers a file that changed on the server meanwhile: Rust compares the content and the user
  // chooses. The logic is in sftpedit.ts; reading and the atomic save in sftp_text.rs.
  import { onMount, tick } from 'svelte';
  import * as sb from '../lib/sftpbackend.ts';
  import { app } from '../lib/store.svelte.ts';
  import { files } from '../lib/files.svelte.ts';
  import { t } from '../lib/i18n.ts';
  import { baseName, errorKey, fmtSize } from '../lib/sftp.ts';
  import type { ErrKey, SftpDest } from '../lib/sftp.ts';
  import { detectEol, eolLabel, fromEditor, inPlaceAllowed, inPlaceKey, isSaveKey, lineCount, notAtomicReason, overEditLimit, savedBytes, toEditor } from '../lib/sftpedit.ts';
  import type { Eol, NotAtomicReason, TextFile } from '../lib/sftpedit.ts';
  import Icon from './Icon.svelte';

  let { dest, stale, hostName, path, ondownload, onclose, onsaved }: {
    /** The server the file was listed on: reading and saving go only there. */
    dest: SftpDest;
    /** The host no longer resolves to `dest` (edited to point elsewhere, or removed): a save is refused, the text stays. */
    stale: boolean;
    hostName: string;
    path: string;
    /** Offered when the file can't be edited (too big, binary, not UTF-8). */
    ondownload: () => void;
    onclose: () => void;
    /** After each save (the drawer reloads the folder: size and date changed). */
    onsaved: () => void;
  } = $props();

  let file = $state<TextFile | null>(null);
  let eol = $state<Eol>('lf');
  let original = $state('');
  let text = $state('');
  let loading = $state(true);
  let openErr = $state<{ key: ErrKey; detail: string } | null>(null);
  let saving = $state(false);
  let msg = $state<{ text: string; bad: boolean } | null>(null);
  let conflict = $state<'changed' | 'gone' | null>(null);
  /** The save can't be atomic on this server (D5): asks before writing in place; `force` is the attempt's own. */
  let notAtomic = $state<{ reason: NotAtomicReason; force: boolean } | null>(null);
  const WHY = {
    norename: 'files.editor.why.norename', link: 'files.editor.why.link', denied: 'files.editor.why.denied', owner: 'files.editor.why.owner',
  } as const satisfies Record<NotAtomicReason, string>;
  let confirmClose = $state(false);
  let area = $state<HTMLTextAreaElement>();
  let box = $state<HTMLElement>();

  const name = $derived(baseName(file?.path ?? path));
  const dirty = $derived(!!file && text !== original);
  /** Bytes a save would write: the whole text is encoded once per change, for the size shown and the save check alike. */
  const bytes = $derived(file ? savedBytes(text, eol, file.bom) : 0);
  const tooBig = $derived(!!file && overEditLimit(bytes));
  const canOffer = $derived(openErr?.key === 'files.err.toobig' || openErr?.key === 'files.err.binary' || openErr?.key === 'files.err.notutf8');

  // Quitting or updating with unsaved text (audit P-07): the exit dialog lists this file and can save it (exitguard.ts).
  onMount(() => app.exitGuards.add({
    label: `${hostName}: ${path}`,
    dirty: () => dirty,
    busy: () => saving,
    // Saved only if nothing is left unsaved afterwards: a conflict, the in-place question, a refused or failed save stay here.
    save: async () => { await save(); return !dirty && !conflict && !notAtomic; },
  }));

  onMount(() => {
    box?.focus(); // keys go to the editor (not the app) while the file loads
    void (async () => {
      try {
        const f = await sb.sftpReadText(dest, path);
        file = f;
        eol = detectEol(f.text);
        original = toEditor(f.text);
        text = original;
      } catch (e) {
        openErr = errorKey(String(e));
      } finally {
        loading = false;
      }
      await tick();
      if (area) { area.focus(); area.setSelectionRange(0, 0); area.scrollTop = 0; }
      else box?.focus();
    })();
  });

  /** `inPlace`: the user just accepted writing in place on this server (the warning's button). */
  async function save(force = false, inPlace = false) {
    const f = file;
    if (!f || saving || tooBig || (!dirty && !force)) return;
    // Only to the server the file came from: a host edited to point elsewhere gets nothing (audit P-01/P-02).
    if (stale) { notAtomic = null; conflict = null; msg = { text: t('files.editor.destChanged'), bad: true }; return; }
    const key = inPlaceKey(dest);
    if (inPlace && !app.settings.sftpAtomicOnly) files.inPlaceOk.add(key);
    saving = true; msg = null;
    const sent = text;
    try {
      const r = await sb.sftpWriteText(dest, f.path, fromEditor(sent, eol), f.bom, f.sha256, force, f.perm, inPlaceAllowed(app.settings.sftpAtomicOnly, files.inPlaceOk, key));
      file = { ...f, size: r.size, mtime: r.mtime, sha256: r.sha256 };
      original = sent;
      if (eol === 'mixed') eol = 'lf'; // what was written
      const hadPrompt = !!conflict || !!notAtomic;
      conflict = null; notAtomic = null; confirmClose = false;
      if (hadPrompt) void tick().then(() => area?.focus());
      msg = { text: r.inPlace ? t('files.editor.savedInPlace') : t('files.editor.saved'), bad: false };
      onsaved();
    } catch (e) {
      const k = errorKey(String(e));
      if (k.key === 'files.err.changed') { notAtomic = null; conflict = 'changed'; }
      else if (k.key === 'files.err.gone') { notAtomic = null; conflict = 'gone'; }
      else if (k.key === 'files.err.notatomic') {
        // Nothing was written. "Atomic saves only": that's it; otherwise ask once for this server.
        const reason = notAtomicReason(k.detail);
        conflict = null;
        if (app.settings.sftpAtomicOnly) { notAtomic = null; msg = { text: t('files.editor.atomicOnly', { host: hostName, reason: t(WHY[reason]) }), bad: true }; }
        else notAtomic = { reason, force };
      } else msg = { text: t(k.key, { detail: k.detail }), bad: true };
    } finally {
      saving = false;
    }
  }

  /** Prompts take the focus (the safe choice), so typing can't go on underneath them. */
  function focusMe(el: HTMLElement) { el.focus(); }

  function requestClose() {
    if (saving) return; // the save finishes first (it may still be writing the file)
    if (dirty) confirmClose = true;
    else onclose();
  }

  function keepEditing() {
    conflict = null; notAtomic = null; confirmClose = false;
    void tick().then(() => area?.focus());
  }

  // Keys stay inside the editor: no app shortcut and no Escape for the drawer while it is open.
  function onKey(e: KeyboardEvent) {
    e.stopPropagation();
    if (isSaveKey(e)) { e.preventDefault(); if (!conflict && !notAtomic && !confirmClose) void save(); return; }
    if (e.key !== 'Escape') return;
    e.preventDefault();
    if (conflict || notAtomic || confirmClose) keepEditing();
    else requestClose();
  }

  const status = $derived.by(() => {
    if (!file) return '';
    const parts = [t('files.editor.lines', { n: lineCount(text) }), eol === 'mixed' ? t('files.editor.eolMixed') : eolLabel(eol), file.bom ? 'UTF-8 BOM' : 'UTF-8', fmtSize(bytes)];
    return parts.join(' · ');
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="modal-back" role="presentation" onpointerdown={(e) => { if (e.target === e.currentTarget) requestClose(); }}>
  <div class="modal ed" class:compact={!!openErr} role="dialog" aria-modal="true" aria-label={t('files.editor.aria', { name })} tabindex="-1" bind:this={box} onkeydown={onKey}>
    <header>
      <Icon name="filetext" size={14} />
      <span class="nm" title={file?.path ?? path}>{file?.path ?? path}</span>
      {#if dirty}<span class="dirty" title={t('files.editor.unsaved')} aria-label={t('files.editor.unsaved')}></span>{/if}
      <span class="sp"></span>
      <button class="ib" title={t('files.close')} aria-label={t('files.close')} onclick={requestClose}><Icon name="x" size={13} /></button>
    </header>

    {#if loading}
      <div class="note">{t('files.editor.loading')}</div>
    {:else if openErr}
      <div class="err">
        <b>{t(openErr.key, { detail: openErr.detail })}</b>
        <div class="btns">
          {#if canOffer}<button class="btn" onclick={() => { ondownload(); onclose(); }}><Icon name="download" size={13} />{t('files.editor.downloadInstead')}</button>{/if}
          <button class="btn primary" onclick={onclose}>{t('files.close')}</button>
        </div>
      </div>
    {:else}
      <textarea bind:this={area} bind:value={text} spellcheck="false" autocomplete="off" autocapitalize="off" wrap="off" aria-label={t('files.editor.aria', { name })} readonly={saving || !!conflict || !!notAtomic || confirmClose}></textarea>
      <footer>
        <span class="st">{status}</span>
        {#if eol === 'mixed'}<span class="hint">{t('files.editor.mixedHint')}</span>{/if}
        {#if tooBig}<span class="msg bad" role="alert">{t('files.editor.tooBigToSave')}</span>
        {:else if msg}<span class="msg" class:bad={msg.bad} role={msg.bad ? 'alert' : 'status'}>{msg.text}</span>{/if}
        <span class="sp"></span>
        <button class="btn ghost" onclick={requestClose}>{t('files.cancel')}</button>
        <button class="btn primary" title={t('files.editor.saveTitle')} disabled={!dirty || saving || tooBig} onclick={() => void save()}>
          {saving ? t('files.editor.saving') : t('files.editor.save')}
        </button>
      </footer>
    {/if}

    {#if conflict}
      <div class="modal-in" role="alertdialog" aria-modal="true" aria-label={conflict === 'gone' ? t('files.editor.goneTitle') : t('files.editor.changedTitle')}>
        <div class="box">
          <b>{conflict === 'gone' ? t('files.editor.goneTitle') : t('files.editor.changedTitle')}</b>
          <small>{conflict === 'gone' ? t('files.editor.goneBody', { name }) : t('files.editor.changedBody', { name })}</small>
          <div class="btns">
            <button class="btn ghost" use:focusMe onclick={keepEditing}>{t('files.editor.keepEditing')}</button>
            <button class="btn danger armed" disabled={saving} onclick={() => void save(true)}>{conflict === 'gone' ? t('files.editor.recreate') : t('files.overwrite')}</button>
          </div>
        </div>
      </div>
    {:else if notAtomic}
      {@const na = notAtomic}
      <div class="modal-in" role="alertdialog" aria-modal="true" aria-label={t('files.editor.notAtomicTitle')}>
        <div class="box">
          <b>{t('files.editor.notAtomicTitle')}</b>
          <small>{t('files.editor.notAtomicBody', { host: hostName, name, reason: t(WHY[na.reason]) })}</small>
          <small>{t('files.editor.notAtomicHint')}</small>
          <div class="btns">
            <button class="btn ghost" use:focusMe onclick={keepEditing}>{t('files.editor.keepEditing')}</button>
            <button class="btn danger armed" disabled={saving} onclick={() => void save(na.force, true)}>{t('files.editor.saveInPlace')}</button>
          </div>
        </div>
      </div>
    {:else if confirmClose}
      <div class="modal-in" role="alertdialog" aria-modal="true" aria-label={t('files.editor.discardTitle')}>
        <div class="box">
          <b>{t('files.editor.discardTitle')}</b>
          <small>{t('files.editor.discardBody', { name })}</small>
          <div class="btns">
            <button class="btn ghost" use:focusMe onclick={keepEditing}>{t('files.editor.keepEditing')}</button>
            <button class="btn danger armed" onclick={onclose}>{t('files.editor.discard')}</button>
          </div>
        </div>
      </div>
    {/if}
  </div>
</div>

<style>
  .modal-back { z-index: 70; }
  .ed { position: relative; width: min(1100px, 96vw); height: min(82vh, 900px); max-height: none; display: flex; flex-direction: column; overflow: hidden; outline: none; }
  /* Nothing to edit: only the message and its buttons. */
  .ed.compact { width: min(560px, 92vw); height: auto; }
  header { display: flex; align-items: center; gap: 8px; padding: 9px 10px 9px 14px; border-bottom: 1px solid var(--border); color: var(--accent); flex: none; min-width: 0; }
  .nm { color: var(--text); font-family: var(--mono, ui-monospace, Consolas, monospace); font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
  .dirty { width: 8px; height: 8px; border-radius: 50%; background: var(--warn, var(--accent)); flex: none; }
  .sp { flex: 1; }
  .ib { width: 24px; height: 24px; display: grid; place-items: center; border-radius: 5px; color: var(--muted); flex: none; }
  .ib:hover { background: var(--raise); color: var(--text); }
  textarea { flex: 1; min-height: 0; width: 100%; resize: none; border: none; border-radius: 0; padding: 10px 14px; background: var(--bg); color: var(--text);
    font-family: var(--mono, 'Cascadia Mono', Consolas, monospace); font-size: 12.5px; line-height: 1.5; tab-size: 4; white-space: pre; overflow: auto; }
  textarea:focus { outline: none; }
  footer { display: flex; align-items: center; gap: 10px; padding: 8px 12px; border-top: 1px solid var(--border); flex: none; min-width: 0; font-size: 11.5px; }
  .st { color: var(--muted); font-variant-numeric: tabular-nums; white-space: nowrap; }
  .hint { color: var(--warn, var(--muted)); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .msg { color: var(--ok); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .msg.bad { color: var(--bad); }
  .note { flex: 1; display: grid; place-items: center; color: var(--faint); font-size: 12.5px; }
  .err { margin: 18px; padding: 12px 14px; border: 1px solid color-mix(in srgb, var(--bad) 45%, transparent); border-radius: 8px; display: grid; gap: 10px; font-size: 12.5px; }
  .err b { color: var(--bad); font-weight: 600; overflow-wrap: anywhere; }
  .err .btn { display: inline-flex; align-items: center; gap: 6px; }
  .modal-in { position: absolute; inset: 0; background: rgba(5, 6, 8, 0.55); display: grid; place-items: center; z-index: 4; padding: 16px; }
  .box { width: min(420px, 100%); background: var(--panel); border: 1px solid var(--border-strong); border-radius: 10px; box-shadow: 0 18px 60px rgba(0, 0, 0, 0.55); padding: 14px 16px 12px; display: grid; gap: 8px; }
  .box b { font-size: 13.5px; overflow-wrap: anywhere; }
  .box small { color: var(--muted); font-size: 12px; overflow-wrap: anywhere; }
  .btns { display: flex; justify-content: flex-end; gap: 6px; margin-top: 4px; }
</style>
