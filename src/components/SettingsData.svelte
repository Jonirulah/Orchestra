<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { app } from '../lib/store.svelte.ts';
  import * as be from '../lib/backend.ts';
  import { APP_VERSION, parseImport } from '../lib/settings.ts';
  import { t } from '../lib/i18n.ts';
  import {
    ALL_PICKS, MAX_BACKUP_BYTES, anyPicked, backupFileName, buildBackup, checkExport, envForBackup, envPreview, exportLossText, restoreEnv, mergeBackup, parseBackup, replaceFromBackup,
  } from '../lib/backup.ts';
  import type { BackupPicks, BackupSection, ParseBackupResult } from '../lib/backup.ts';
  import {
    MAX_ENC_BYTES, encBackupFileName, encErrorKey, encTextTooBig, generatePassphrase, isEncryptedBackup, passphraseProblem, planSecrets, secretCounts,
    shortUtc, shownDevice, uniqueHostIds, withSecretFlags, writtenTokens,
  } from '../lib/encbackup.ts';
  import { finishImport, trustPlan } from '../lib/trustrestore.ts';
  import type { KnownHostInfo, TrustItem, TrustPlan } from '../lib/trustrestore.ts';
  import type { BackupResult, BackupSections } from '../lib/backup.ts';
  import type { EncPeek, PassProblem, SecretName } from '../lib/encbackup.ts';
  import { secretsInUse, staleAfterImport } from '../lib/hostgrants.ts';
  import type { Host } from '../lib/model.ts';
  import Icon from './Icon.svelte';
  import Toggle from './Toggle.svelte';

  const IMPORT_EXAMPLE = '{ "fontSize": 14, "theme": "dracula" }'; // i18n-ignore: JSON example
  let dir = $state('…');
  let importText = $state('');
  let msg = $state<{ ok: boolean; text: string } | null>(null);
  let armed = $state(false);
  let armTimer: number | undefined;

  const build = t('settings.data.build', {
    kind: import.meta.env.DEV ? t('settings.data.buildDev') : t('settings.data.buildRelease'),
    where: be.inTauri ? t('settings.data.buildDesktop') : t('settings.data.buildBrowser'),
  });

  onMount(() => {
    void be.dataDir().then((d) => (dir = d)).catch((e) => (dir = String(e)));
    void be.backupTargets().then((x) => (targets = x)).catch(() => {});
  });

  const snapshot = () => $state.snapshot(app.settings);
  /** What "Copy as JSON" gives: the settings without the New session dialog's memory (this PC's hosts and accounts), and
   *  without the agent variables unless the plain export's «Include their values» is ticked (D9; never secret-named ones). */
  const copyable = () => {
    const s = snapshot() as Record<string, unknown>;
    delete s.newSessionLast;
    if (pEnv) s.agentEnv = envForBackup(app.settings.agentEnv, true); else delete s.agentEnv;
    return s;
  };

  async function copyJson() {
    try {
      await be.copyText(JSON.stringify(copyable(), null, 2));
      msg = { ok: true, text: t('settings.data.copied') };
    } catch (e) {
      msg = { ok: false, text: t('settings.data.copyFailed', { error: String(e) }) };
    } finally {
      pEnv = P_ENV_DEFAULT;
    }
  }
  // ---------- environment variables in an export (D9): the names are shown, the values travel only when ticked ----------
  /** «Include their values», one box per kind, never remembered, back to its default after every attempt. Plain exports (download,
   *  copy, fixed file, Copy as JSON): off (D9). The encrypted one: on, since it is meant as a 1:1 copy and its values are
   *  encrypted (owner decision, plan F0.4); it can be unticked for one export. */
  const P_ENV_DEFAULT = false;
  const E_ENV_DEFAULT = true;
  let pEnv = $state(P_ENV_DEFAULT);
  let eEnv = $state(E_ENV_DEFAULT);
  const envNames = $derived(envPreview({ settings: app.settings, accounts: app.accounts }));
  function apply() {
    const r = parseImport(importText, snapshot());
    if (!r.ok) { msg = { ok: false, text: r.error }; return; }
    // A pasted variable list never carries the secret-named rows (Copy as JSON leaves them out): the ones here stay (D9).
    if (r.applied.includes('agentEnv')) r.settings.agentEnv = restoreEnv(app.settings.agentEnv, r.settings.agentEnv, false);
    app.replaceSettings(r.settings);
    const n = r.applied.length;
    const ignored = r.ignored.join(', ');
    msg = {
      ok: true,
      text: r.ignored.length
        ? (n === 1 ? t('settings.data.appliedOneIgnored', { ignored }) : t('settings.data.appliedManyIgnored', { n, ignored }))
        : (n === 1 ? t('settings.data.appliedOne') : t('settings.data.appliedMany', { n })),
    };
    importText = '';
  }
  // ---------- full backup ----------
  let bMsg = $state<{ ok: boolean; text: string } | null>(null);
  let bText = $state('');
  let parsed = $state<Extract<ParseBackupResult, { ok: true }> | null>(null);
  let picks = $state<BackupPicks>({ ...ALL_PICKS });
  let mode = $state<'merge' | 'replace'>('merge');
  let bArmed = $state(false);
  let bArmTimer: number | undefined;
  let fileInput = $state<HTMLInputElement>();

  /** Builds an export and reads it back with the importer before anything is written (D8): `ok: false` = nothing to write. The
   *  encrypted backup carries the full one (remote panes, conversations, closed tabs, trust settings): see backup.ts. */
  const exportFor = (full: boolean) => {
    const file = buildBackup(app.backupExportState(), { appVersion: APP_VERSION, full, includeEnv: full ? eEnv : pEnv });
    return checkExport(file, { full });
  };
  /** A success message, plus what an import would leave out (if anything). */
  const withLoss = (text: string, loss: Parameters<typeof exportLossText>[0]) => (loss ? `${text} ${exportLossText(loss)}` : text);

  function saveBackup() {
    const c = exportFor(false);
    pEnv = P_ENV_DEFAULT;
    if (!c.ok) { bMsg = { ok: false, text: c.error }; return; }
    const file = backupFileName();
    const url = URL.createObjectURL(new Blob([c.json], { type: 'application/json' }));
    const a = document.createElement('a');
    a.href = url;
    a.download = file;
    document.body.append(a);
    a.click();
    a.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 2000);
    bMsg = { ok: !c.loss, text: withLoss(t('settings.data.backup.saved', { file }), c.loss) };
  }
  // ---------- fixed files ("Export now": Rust keeps the paths, the page only says which kind) ----------
  let targets = $state<be.BackupTargets>({});
  let fMsg = $state<{ ok: boolean; text: string } | null>(null);
  let fBusy = $state(false);
  async function pickFixed(kind: be.BackupKind) {
    try {
      const p = await be.backupPickPath(kind);
      if (p) targets = { ...targets, [kind]: p };
    } catch (e) {
      const m = { ok: false, text: t(encErrorKey(e)) };
      if (kind === 'plain') fMsg = m; else eMsg = m;
    }
  }
  async function forgetFixed(kind: be.BackupKind) {
    try { await be.backupForgetPath(kind); } catch { /* nothing to forget */ }
    const next = { ...targets };
    delete next[kind];
    targets = next;
  }
  async function exportPlainNow() {
    if (fBusy || !targets.plain) return;
    const c = exportFor(false);
    pEnv = P_ENV_DEFAULT;
    if (!c.ok) { fMsg = { ok: false, text: c.error }; return; }
    fBusy = true;
    try {
      const path = await be.backupWritePlain(c.json);
      fMsg = { ok: !c.loss, text: withLoss(t('settings.data.fixed.donePlain', { path }), c.loss) };
    } catch (e) {
      fMsg = { ok: false, text: t(encErrorKey(e)) };
    } finally {
      fBusy = false;
    }
  }

  // ---------- encrypted backup (the file is written by Rust; the passphrase is never kept) ----------
  let ePass = $state('');
  let eConfirm = $state('');
  let eShow = $state(false);
  let eBusy = $state(false);
  let eMsg = $state<{ ok: boolean; text: string } | null>(null);
  /** «Also include Claude account tokens»: off by default, never remembered. */
  let eTokens = $state(false);
  /** The token entries of the accounts that hold one (names only; Rust reads the values, and only with `eTokens`). */
  const tokenEntries = $derived([...app.accounts, ...app.sshOnlyAccounts].filter((a) => a.hasToken).map((a) => `claude-token:${a.id}`));
  /** Host and user names: a passphrase made of them is the first thing an attacker would try. */
  const avoidWords = $derived(app.hosts.flatMap((h) => [h.host, h.user ?? '', h.name]).filter((w) => w.length >= 4));
  const eProblem = $derived(passphraseProblem(ePass, eConfirm, avoidWords));
  function passMsg(p: PassProblem): string {
    switch (p) {
      case 'empty': return '';
      case 'short': return t('settings.data.enc.passShort');
      case 'variety': return t('settings.data.enc.passVariety');
      case 'sequence': return t('settings.data.enc.passSequence');
      case 'word': return t('settings.data.enc.passWord');
      case 'mismatch': return t('settings.data.enc.passMismatch');
    }
  }
  function genPass() {
    const g = generatePassphrase();
    ePass = g;
    eConfirm = g;
    eShow = true;
  }
  /** `fixed`: to the remembered encrypted file ("Export now"), not through the save dialog. The passphrase is asked each time. */
  async function saveEncrypted(fixed = false) {
    if (eProblem || eBusy || (fixed && !targets.encrypted)) return;
    eBusy = true;
    eMsg = null;
    const cleared = t(tokenEntries.length ? 'settings.data.enc.formClearedTokens' : 'settings.data.enc.formCleared');
    try {
      const c = exportFor(true);
      if (!c.ok) { eMsg = { ok: false, text: `${c.error} ${cleared}` }; return; }
      const r = await be.backupEncrypt(c.json, ePass, encBackupFileName(), secretsInUse(app.backupState().hosts),
        { fixed, includeDevice: app.settings.backupDeviceName, includeTokens: eTokens, tokens: tokenEntries });
      eMsg = r
        ? { ok: !c.loss, text: withLoss(t('settings.data.enc.saved', { path: r.path, n: r.secrets.length }), c.loss) }
        : { ok: true, text: `${t('settings.data.enc.cancelled')} ${cleared}` };
    } catch (e) {
      eMsg = { ok: false, text: `${t(encErrorKey(e))} ${cleared}` };
    } finally {
      // Every attempt ends with an empty form: saved, cancelled in the save dialog or failed. The passphrase is typed again
      // and the account tokens are opted into again, never carried over to the next export.
      ePass = '';
      eConfirm = '';
      eShow = false;
      eTokens = false;
      eEnv = E_ENV_DEFAULT;
      eBusy = false;
    }
  }

  async function copyBackup() {
    const c = exportFor(false);
    pEnv = P_ENV_DEFAULT;
    if (!c.ok) { bMsg = { ok: false, text: c.error }; return; }
    try {
      await be.copyText(c.json);
      bMsg = { ok: !c.loss, text: withLoss(t('settings.data.backup.copied'), c.loss) };
    } catch (e) {
      bMsg = { ok: false, text: t('settings.data.backup.copyFailed', { error: String(e) }) };
    }
  }

  // Encrypted file being imported: its text until decrypted, then the token and the secret NAMES (the values stay in Rust).
  let encText = $state('');
  /** Its readable header (export time, PC name), read before the passphrase; not verified until it decrypts. */
  let encPeek = $state<EncPeek | null>(null);
  const peekDate = $derived(shortUtc(encPeek?.exportedAt));
  const peekDevice = $derived(shownDevice(encPeek?.device));
  let dPass = $state('');
  let dBusy = $state(false);
  let enc = $state<{ token: string; secrets: SecretName[]; json: string; knownHosts: KnownHostInfo[]; full: boolean } | null>(null);
  let secretsPick = $state(false);
  /** Addon API keys: their own box, unticked by default (a key decides whose account the addon bills). */
  let addonsPick = $state(false);
  /** Claude account tokens: their own box, unticked by default (a token decides whose account runs on your servers). */
  let tokensPick = $state(false);
  /** «Also restore trust settings»: off by default, and off again whenever the file, the mode or a section changes. */
  let trustPick = $state(false);
  $effect(() => { void mode; void JSON.stringify(picks); void parsed; void tokensPick; void secretsPick; trustPick = false; });

  /** The merge or replace as it would run now (pure), for the trust list. */
  function simulate(): { r: BackupResult; sections: BackupSections } | null {
    if (!parsed) return null;
    const sections = $state.snapshot(parsed.sections) as BackupSections;
    const chosen = $state.snapshot(picks);
    return { r: (mode === 'merge' ? mergeBackup : replaceFromBackup)(app.backupState(), sections, chosen), sections };
  }
  /** Final ids of the accounts whose token the import plans to write. */
  const plannedTokens = (items: { to: string }[]): string[] => writtenTokens(items.map((i) => i.to));
  function planFor(r: BackupResult, sections: BackupSections, e: NonNullable<typeof enc>): { items: ReturnType<typeof planSecrets>; trust: TrustPlan } {
    const chosen = $state.snapshot(picks);
    const items = planSecrets({
      mode, picks: chosen, secrets: secretsPick, addons: addonsPick, tokens: tokensPick, before: app.backupState(), after: r.state, hostMap: r.hostMap,
      fileHosts: sections.hosts, uniqueIds: uniqueHostIds(e.json), names: e.secrets, origin: r.origin, fileAccounts: sections.accounts,
    });
    return { items, trust: trustPlan(r, sections, chosen, plannedTokens(items), e.knownHosts) };
  }
  /** What «Also restore trust settings» would turn on (null: nothing, or not a full file). */
  const trustPreview = $derived.by((): TrustItem[] | null => {
    if (!enc || !parsed?.sections.full) return null;
    void tokensPick; void secretsPick;
    const sim = simulate();
    if (!sim) return null;
    const items = planFor(sim.r, sim.sections, enc).trust.items;
    return items.length ? items : null;
  });
  function trustLine(i: TrustItem): string {
    switch (i.kind) {
      case 'setting': return settingLine(i.key);
      case 'access': return t('settings.data.trust.access', { host: i.host, level: i.level === 'full' ? t('settings.data.trust.levelFull') : i.level === 'ask' ? t('settings.data.trust.levelAsk') : t('settings.data.trust.levelRead') });
      case 'claudeStatus': return t('settings.data.trust.claudeStatus', { host: i.host });
      case 'claudeShared': return t('settings.data.trust.claudeShared', { host: i.host });
      case 'hostArgs': return t(i.bypass ? 'settings.data.trust.hostArgsBypass' : 'settings.data.trust.hostArgs', { host: i.host, args: i.args.join(' ') });
      case 'hostLogins': return t('remote.login.trust.hostLogins', { host: i.host, accounts: i.accounts.join(', ') });
      case 'remotePanes': return t(i.kept ? 'settings.data.trust.remotePanesKept' : 'settings.data.trust.remotePanes', { n: i.n, host: i.host, account: i.account, kept: i.kept });
      case 'paneArgs': return t(i.bypass ? 'settings.data.trust.paneArgsBypass' : 'settings.data.trust.paneArgs', { n: i.n });
      case 'hostKey': return t('settings.data.trust.hostKey', { host: i.host, fps: i.fingerprints.join(', ') });
    }
  }
  function settingLine(k: string): string {
    switch (k) {
      case 'claudeTrustFolder': return t('settings.data.trust.setClaudeTrustFolder');
      case 'claudeBypass': return t('settings.data.trust.setClaudeBypass');
      case 'remoteClaude': return t('settings.data.trust.setRemoteClaude');
      case 'hostClickClaude': return t('settings.data.trust.setHostClickClaude');
      case 'autoRotateRemote': return t('settings.data.trust.setAutoRotateRemote');
      case 'remoteAgentEnv': return t('settings.data.trust.setRemoteAgentEnv');
      default: return t('settings.data.trust.setMcpExposeLocal');
    }
  }
  const encCounts = $derived(enc ? secretCounts(enc.secrets) : null);
  /** Bumped by Discard / a new file / leaving: a decryption that finishes after that is thrown away. */
  let encGen = 0;

  /** Drops decrypted secrets that were not applied (Rust wipes them), including a decryption still running. */
  function dropEnc() {
    encGen++;
    const had = !!enc || dBusy;
    enc = null;
    if (had) void be.backupDiscardSecrets().catch(() => {});
  }
  // Leaving the Data tab or closing Settings: decrypted secrets that were not applied are dropped, and the passphrases cleared.
  onDestroy(() => { dropEnc(); ePass = ''; eConfirm = ''; dPass = ''; });

  function loadBackupText(text: string) {
    bArmed = false;
    dropEnc();
    if (encTextTooBig(text)) { parsed = null; encText = ''; bMsg = { ok: false, text: t('settings.data.enc.errTooBig') }; return; }
    if (isEncryptedBackup(text)) {
      parsed = null;
      encText = text;
      encPeek = null;
      dPass = '';
      bMsg = null;
      void be.backupPeek(text).then((p) => { if (encText === text) encPeek = p; }).catch((e) => { if (encText === text) bMsg = { ok: false, text: t(encErrorKey(e)) }; });
      return;
    }
    encText = '';
    encPeek = null;
    showParsed(parseBackup(text));
  }
  async function decryptBackup() {
    if (!encText || !dPass || dBusy) return;
    dBusy = true;
    const gen = ++encGen;
    try {
      const d = await be.backupDecrypt(encText, dPass);
      if (gen !== encGen) { void be.backupDiscardSecrets().catch(() => {}); return; } // discarded or replaced meanwhile
      dPass = '';
      // A format 3 file holds the full backup; an older one a plain one (read as such).
      const r = parseBackup(d.backup, { full: d.full });
      if (!r.ok) { void be.backupDiscardSecrets().catch(() => {}); showParsed(r); return; }
      encText = '';
      enc = { token: d.token, secrets: d.secrets, json: d.backup, knownHosts: d.knownHosts ?? [], full: d.full };
      showParsed(r);
      const c = secretCounts(d.secrets);
      secretsPick = c.total - c.addons - c.tokens - c.keysElsewhere > 0;
      addonsPick = false;
      tokensPick = false;
      trustPick = false;
    } catch (e) {
      if (gen === encGen) bMsg = { ok: false, text: t(encErrorKey(e)) };
    } finally {
      dBusy = false;
    }
  }
  function showParsed(r: ParseBackupResult) {
    if (!r.ok) { parsed = null; bMsg = { ok: false, text: r.error }; return; }
    parsed = r;
    mode = 'merge';
    picks = {
      settings: r.summary.hasSettings, hosts: r.summary.hosts > 0, accounts: r.summary.accounts > 0,
      themes: r.summary.themes > 0, workspaces: r.summary.workspaces + r.summary.saved > 0,
    };
    bMsg = null;
  }
  async function onBackupFile(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const f = input.files?.[0];
    input.value = '';
    if (!f) return;
    // An encrypted file may be a little bigger (base64); parseBackup still holds the plain one to MAX_BACKUP_BYTES.
    const cap = Math.max(MAX_BACKUP_BYTES, MAX_ENC_BYTES);
    if (f.size > cap) { parsed = null; bMsg = { ok: false, text: t('settings.data.backup.errTooBig', { mb: Math.round(cap / 1048576) }) }; return; }
    try { loadBackupText(await f.text()); } catch (err) { parsed = null; bMsg = { ok: false, text: t('settings.data.backup.errRead', { error: String(err) }) }; }
  }
  function discardBackup() { parsed = null; bText = ''; bArmed = false; encText = ''; encPeek = null; dPass = ''; dropEnc(); }
  function setMode(m: 'merge' | 'replace') { mode = m; bArmed = false; }

  let applying = false; // a second click while the vault is being written must not apply the state twice
  async function applyBackup() {
    if (!parsed || applying) return;
    if (mode === 'replace' && !bArmed) {
      bArmed = true;
      clearTimeout(bArmTimer);
      bArmTimer = window.setTimeout(() => (bArmed = false), 2800);
      return;
    }
    bArmed = false;
    applying = true;
    try { await runImport(); } finally { applying = false; }
  }
  async function runImport() {
    if (!parsed) return;
    const cur = app.backupState();
    const sections = $state.snapshot(parsed.sections);
    const chosen = $state.snapshot(picks);
    const result = (mode === 'merge' ? mergeBackup : replaceFromBackup)(cur, sections, chosen);
    const { state, report } = result;
    // Replacing workspaces: their terminals close and the ones from the file are launched on mount (without reloading the window).
    const closing = mode === 'replace' && chosen.workspaces && sections.workspaces.length ? cur.workspaces.flatMap((w) => w.panes.map((p) => p.id)) : [];
    // Host vault entries the import deletes or rewrites for another destination (hostgrants.ts).
    const dropped = chosen.hosts ? staleAfterImport(cur.hosts, state.hosts) : [];
    // Before anything changes: a copy of the current state (Rust writes it in <data dir>/backups and keeps the last 5), without
    // the secret flags of those entries. If it can't be written, nothing is imported (the decrypted secrets stay for a retry).
    let copyPath: string;
    let prevHosts: Host[];
    try {
      copyPath = await app.safetyCopy(dropped);
    } catch (err) {
      bMsg = { ok: false, text: t('settings.data.backup.safetyCopyFailed', { error: String(err) }) };
      return;
    }
    // Then, before any vault entry is written: the hosts the import lowers lose their agent access, and the flags of `dropped`
    // go, on disk and for agents (awaited; undone if the import stops before writing).
    try {
      prevHosts = await app.prepareImport(state.hosts, dropped);
    } catch (err) {
      bMsg = { ok: false, text: String(err instanceof Error ? err.message : err) };
      return;
    }
    // Saved secrets: Rust writes the planned entries (and checks the plan again); the flags are set only for what was written.
    let next = finishImport(result, { plan: null, tokens: [] }); // no trust: remote panes from a file are plain SSH panes
    let written: string[] = [];
    let secretsLine = '';
    let secretsOk = true;
    if (enc) {
      const e = enc;
      enc = null;
      // The same plan the list showed (same inputs); applied only if ticked. The token writes can only narrow it.
      const { items, trust } = planFor(result, sections, e);
      const plan = trustPick && e.full ? trust : null;
      const hostKeys = plan?.hostKeys ?? [];
      if (items.length || hostKeys.length) {
        try {
          const r = await be.backupApplySecrets(e.token, items, hostKeys);
          written = r.written;
          next = finishImport({ ...result, state: withSecretFlags(state, r.written) }, { plan, tokens: writtenTokens(r.written) });
          secretsLine = t('settings.data.enc.doneSecrets', { written: r.written.length, kept: r.kept.length, skipped: r.mismatched.length });
          if (hostKeys.length) secretsLine = `${secretsLine} ${t('settings.data.trust.doneHostKeys', { written: r.hostsWritten.length, kept: r.hostsKept.length, skipped: r.hostsSkipped.length + r.hostsFailed.length })}`;
          if (r.failed.length) { secretsOk = false; secretsLine = `${secretsLine} ${t('settings.data.enc.secretsFailed', { n: r.failed.length })}`; }
        } catch (err) {
          // Nothing was written (Rust checks the whole plan first): import nothing either, so the user can decrypt and retry.
          await app.undoPrepareImport(prevHosts);
          bMsg = { ok: false, text: t(encErrorKey(err)) };
          discardBackup();
          return;
        }
      } else {
        void be.backupDiscardSecrets().catch(() => {});
        if (plan) next = finishImport(result, { plan, tokens: [] });
      }
      if (plan) secretsLine = `${secretsLine} ${t('settings.data.trust.done', { n: plan.items.length })}`.trim();
    }
    // Nothing is reported as done before the restored state is on disk (ENG-03). If it can't be saved, the import is in this
    // window only: no success message and nothing deleted (the state on disk may still name those entries); the save banner's
    // Retry saves it, and the safety copy holds what was there before.
    try {
      await app.applyBackupState(next, closing, result.origin.workspaces);
    } catch (err) {
      const failed = t('settings.data.backup.commitFailed', { error: String(err instanceof Error ? err.message : err), path: copyPath });
      bMsg = { ok: false, text: secretsLine ? `${failed} ${secretsLine}` : failed }; // the vault entries already written are named
      discardBackup();
      return;
    }
    // Vault entries no host uses any more after the import (a host id that now points elsewhere, or that is new here), except
    // what was just written: deleted, best effort (an encrypted export only carries the entries in use anyway).
    if (chosen.hosts) for (const k of staleAfterImport(cur.hosts, next.hosts, written)) void be.secretDelete(k).catch(() => {});
    const skipped = report.hostsSkipped + report.accountsSkipped + report.themesSkipped + report.workspacesSkipped + report.savedSkipped;
    const vars = { hosts: report.hostsAdded, accounts: report.accountsAdded, themes: report.themesAdded, workspaces: report.workspacesAdded, panes: report.panesAdded, saved: report.savedAdded, skipped };
    const head = t(mode === 'merge' ? 'settings.data.backup.doneMerge' : 'settings.data.backup.doneReplace', vars);
    const withTags = report.tagsAdded + report.tagsMerged > 0 ? `${head} ${t('settings.data.backup.doneTags', { added: report.tagsAdded, merged: report.tagsMerged })}` : head;
    const done = report.settings ? `${withTags} ${t('settings.data.backup.doneSettings')}` : withTags;
    const body = secretsLine ? `${done} ${secretsLine}` : done;
    bMsg = { ok: secretsOk, text: `${body} ${t('settings.data.backup.safetyCopySaved', { path: copyPath })}` };
    discardBackup();
  }
  const sectionRows = $derived(parsed ? ([
    { id: 'settings', label: t('settings.data.backup.secSettings'), n: parsed.summary.hasSettings ? 1 : 0 },
    { id: 'hosts', label: t('settings.data.backup.secHosts', { n: parsed.summary.hosts }), n: parsed.summary.hosts },
    { id: 'accounts', label: parsed.summary.tags
      ? t('settings.data.backup.secAccountsTags', { n: parsed.summary.accounts, tags: parsed.summary.tags })
      : t('settings.data.backup.secAccounts', { n: parsed.summary.accounts }), n: parsed.summary.accounts },
    { id: 'themes', label: t('settings.data.backup.secThemes', { n: parsed.summary.themes }), n: parsed.summary.themes },
    { id: 'workspaces', label: t('settings.data.backup.secWorkspaces', { n: parsed.summary.workspaces, panes: parsed.summary.panes, saved: parsed.summary.saved }), n: parsed.summary.workspaces + parsed.summary.saved },
  ] as { id: BackupSection; label: string; n: number }[]) : []);
  const canApply = $derived(!!parsed && (anyPicked(parsed.sections, picks) || (!!encCounts?.total && (secretsPick || (addonsPick && encCounts.addons > 0) || (tokensPick && encCounts.tokens > 0)))));

  function resetAll() {
    if (!armed) {
      armed = true;
      clearTimeout(armTimer);
      armTimer = window.setTimeout(() => (armed = false), 2800);
      return;
    }
    armed = false;
    app.resetAllSettings();
    msg = { ok: true, text: t('settings.data.resetDone') };
  }
</script>

<div class="s-row stack">
  <div class="lbl"><b>{t('settings.data.stateLabel')}</b><small>{t('settings.data.stateHint')}</small></div>
  <div class="s-path"><code>{dir}{dir.includes('\\') ? '\\' : '/'}state.json</code></div> <!-- i18n-ignore: path -->
  <div class="s-actions">
    <button class="btn" onclick={() => be.openDataDir()}><Icon name="layers" size={13} /> {t('settings.data.openFolder')}</button>
    <button class="btn" onclick={copyJson}>{t('settings.data.copyJson')}</button>
  </div>
</div>

{#snippet envChoice(checked: boolean, set: (v: boolean) => void, encrypted: boolean)}
  {#if envNames.custom.length || envNames.secret.length}
    <div class="bk-env">
      <b>{t('settings.data.env.label')}</b>
      {#if envNames.custom.length}
        <ul>
          {#each envNames.custom as g, i (i)}<li>{g.account === undefined ? t('settings.data.env.global') : t('settings.data.env.account', { name: g.account })}: <code>{g.keys.join(', ')}</code></li>{/each}
        </ul>
        <label class="chk"><input type="checkbox" checked={checked} onchange={(e) => set((e.currentTarget as HTMLInputElement).checked)} /> {t('settings.data.env.include')}</label>
        <small class="bk-note">{encrypted
          ? (checked ? t('settings.data.env.encIncludedNote') : t('settings.data.env.encExcludedNote'))
          : (checked ? t('settings.data.env.includedNote') : t('settings.data.env.excludedNote'))}</small>
      {/if}
      {#if envNames.secret.length}<small class="bk-note">{t('settings.data.env.secret', { names: envNames.secret.join(', ') })}</small>{/if}
    </div>
  {/if}
{/snippet}

<h4 class="grp">{t('settings.data.backup.title')}</h4>
<p class="bk-hint">{t('settings.data.backup.hint')}</p>

<div class="s-row stack">
  <div class="lbl"><b>{t('settings.data.backup.exportLabel')}</b><small>{t('settings.data.backup.exportHint')}</small></div>
  <div class="s-actions">
    <button class="btn primary" onclick={saveBackup}>{t('settings.data.backup.save')}</button>
    <button class="btn" onclick={copyBackup}>{t('settings.data.backup.copy')}</button>
  </div>
  <small class="bk-note">{t('settings.data.backup.exportNote')}</small>
  {@render envChoice(pEnv, (v) => (pEnv = v), false)}
  <div class="bk-fixed">
    <b>{t('settings.data.fixed.label')}</b>
    {#if targets.plain}<code class="fx-path">{targets.plain}</code>{:else}<small class="bk-note">{t('settings.data.fixed.none')}</small>{/if}
    <div class="s-actions">
      <button class="btn primary" disabled={!targets.plain || fBusy} onclick={exportPlainNow}>{t('settings.data.fixed.exportNow')}</button>
      <button class="btn" onclick={() => pickFixed('plain')}>{targets.plain ? t('settings.data.fixed.change') : t('settings.data.fixed.choose')}</button>
      {#if targets.plain}<button class="btn" onclick={() => forgetFixed('plain')}>{t('settings.data.fixed.forget')}</button>{/if}
    </div>
  </div>
  {#if fMsg}<p class="s-msg" class:err={!fMsg.ok} role="status">{fMsg.text}</p>{/if}
</div>

<div class="s-row stack">
  <div class="lbl"><b>{t('settings.data.enc.exportLabel')}</b><small>{t('settings.data.enc.exportHint')}</small></div>
  <div class="enc-pass">
    <input type={eShow ? 'text' : 'password'} bind:value={ePass} placeholder={t('settings.data.enc.passPlaceholder')} aria-label={t('settings.data.enc.passPlaceholder')} autocomplete="new-password" spellcheck="false" />
    <input type={eShow ? 'text' : 'password'} bind:value={eConfirm} placeholder={t('settings.data.enc.confirmPlaceholder')} aria-label={t('settings.data.enc.confirmPlaceholder')} autocomplete="new-password" spellcheck="false" />
  </div>
  <div class="s-actions">
    <button class="btn" onclick={genPass}>{t('settings.data.enc.generate')}</button>
    <button class="btn" onclick={() => (eShow = !eShow)}>{eShow ? t('settings.data.enc.hide') : t('settings.data.enc.show')}</button>
    <button class="btn primary" disabled={!!eProblem || eBusy} onclick={() => saveEncrypted(false)}>{eBusy ? t('settings.data.enc.saving') : t('settings.data.enc.save')}</button>
  </div>
  {#if eProblem && eProblem !== 'empty'}<small class="bk-note warn">{passMsg(eProblem)}</small>{/if}
  <small class="bk-note">{t('settings.data.enc.exportNote')}</small>
  {#if tokenEntries.length}
    <label class="chk"><input type="checkbox" bind:checked={eTokens} /> {t('settings.data.enc.tokensLabel', { n: tokenEntries.length })}</label>
    {#if eTokens}<p class="s-msg err" role="alert">{t('settings.data.enc.tokensWarn')}</p>{/if}
  {/if}
  {@render envChoice(eEnv, (v) => (eEnv = v), true)}
  <small class="bk-note">{t('settings.data.enc.fullNote')}</small>
  <div class="bk-fixed">
    <b>{t('settings.data.fixed.label')}</b>
    {#if targets.encrypted}<code class="fx-path">{targets.encrypted}</code>{:else}<small class="bk-note">{t('settings.data.fixed.none')}</small>{/if}
    <div class="s-actions">
      <button class="btn primary" disabled={!targets.encrypted || !!eProblem || eBusy} onclick={() => saveEncrypted(true)}>{t('settings.data.fixed.exportNow')}</button>
      <button class="btn" onclick={() => pickFixed('encrypted')}>{targets.encrypted ? t('settings.data.fixed.change') : t('settings.data.fixed.choose')}</button>
      {#if targets.encrypted}<button class="btn" onclick={() => forgetFixed('encrypted')}>{t('settings.data.fixed.forget')}</button>{/if}
    </div>
    {#if targets.encrypted}<small class="bk-note">{t('settings.data.fixed.encNote')}</small>{/if}
  </div>
  <div class="bk-toggle">
    <span class="bk-t"><b>{t('settings.data.enc.deviceLabel')}</b><small>{t('settings.data.enc.deviceHint')}</small></span>
    <Toggle value={app.settings.backupDeviceName} label={t('settings.data.enc.deviceLabel')} onchange={(v) => app.setting('backupDeviceName', v)} />
  </div>
  {#if eMsg}<p class="s-msg" class:err={!eMsg.ok} role="status">{eMsg.text}</p>{/if}
</div>

<div class="s-row stack">
  <div class="lbl"><b>{t('settings.data.backup.importLabel')}</b><small>{t('settings.data.backup.importHint')}</small></div>
  <div class="s-actions">
    <button class="btn" onclick={() => fileInput?.click()}>{t('settings.data.backup.chooseFile')}</button>
    <input bind:this={fileInput} type="file" accept=".json,.orchbak,application/json" hidden onchange={onBackupFile} />
  </div>
  <textarea rows="3" placeholder={t('settings.data.backup.pastePlaceholder')} bind:value={bText} spellcheck="false"></textarea>
  <div class="s-actions">
    <button class="btn" disabled={!bText.trim()} onclick={() => loadBackupText(bText)}>{t('settings.data.backup.read')}</button>
  </div>

  {#if encText}
    <div class="bk-box">
      <b>{t('settings.data.enc.decryptLabel')}</b>
      {#if encPeek}
        <small class="bk-note">
          {#if !peekDate}{t('settings.data.enc.peekOld')}
          {:else if peekDevice}{t('settings.data.enc.peekDateDevice', { date: peekDate, device: peekDevice })}
          {:else}{t('settings.data.enc.peekDate', { date: peekDate })}{/if}
        </small>
      {/if}
      <small class="bk-note">{t('settings.data.enc.decryptHint')}</small>
      <input type="password" bind:value={dPass} placeholder={t('settings.data.enc.decryptPlaceholder')} aria-label={t('settings.data.enc.decryptPlaceholder')} autocomplete="off" spellcheck="false"
        onkeydown={(e) => { if (e.key === 'Enter') void decryptBackup(); }} />
      <div class="s-actions">
        <button class="btn primary" disabled={!dPass || dBusy} onclick={decryptBackup}>{dBusy ? t('settings.data.enc.decrypting') : t('settings.data.enc.decrypt')}</button>
        <button class="btn" onclick={discardBackup}>{t('settings.data.backup.discard')}</button>
      </div>
    </div>
  {/if}

  {#if parsed}
    <div class="bk-box">
      <b>{t('settings.data.backup.contains', { version: parsed.summary.appVersion, date: parsed.summary.exportedAt.slice(0, 10) || '?' })}</b>
      {#if enc && peekDevice}<small class="bk-note">{t('settings.data.enc.peekVerified', { device: peekDevice })}</small>{/if}
      <div class="bk-checks">
        {#each sectionRows as r (r.id)}
          <label class="chk"><input type="checkbox" bind:checked={picks[r.id]} disabled={r.n === 0} /> {r.label}</label>
        {/each}
        {#if enc && encCounts}
          <label class="chk"><input type="checkbox" bind:checked={secretsPick} disabled={encCounts.total - encCounts.addons - encCounts.tokens === 0} /> {t('settings.data.enc.secSecrets', { n: encCounts.total - encCounts.addons - encCounts.tokens, pw: encCounts.hostPasswords, pp: encCounts.hostPassphrases, keys: encCounts.keyPassphrases })}</label>
          {#if encCounts.addons > 0}
            <label class="chk"><input type="checkbox" bind:checked={addonsPick} /> {t('settings.data.enc.secAddons', { n: encCounts.addons })}</label>
          {/if}
          {#if encCounts.tokens > 0}
            <label class="chk"><input type="checkbox" bind:checked={tokensPick} /> {t('settings.data.enc.secTokens', { n: encCounts.tokens })}</label>
          {/if}
        {/if}
      </div>
      {#if enc && tokensPick}<p class="bk-note">{t('settings.data.enc.tokensHint')}</p>{/if}
      {#if enc && enc.full && trustPreview}
        <div class="trust">
          <label class="chk"><input type="checkbox" bind:checked={trustPick} /> <b>{t('settings.data.trust.label')}</b></label>
          <small class="bk-note">{t('settings.data.trust.hint')}</small>
          <ul>
            {#each trustPreview as it, i (i)}<li class:warn={(it.kind === 'setting' && (it.key === 'claudeBypass' || it.key === 'mcpExposeLocal')) || (it.kind === 'access' && it.level === 'full') || ((it.kind === 'hostArgs' || it.kind === 'paneArgs') && it.bypass) || it.kind === 'hostLogins'}>{trustLine(it)}</li>{/each}
          </ul>
          {#if trustPick}<p class="s-msg err" role="alert">{t('settings.data.trust.warn')}</p>{/if}
        </div>
      {/if}
      {#if enc && addonsPick}<p class="bk-note">{t('settings.data.enc.addonsHint')}</p>{/if}
      {#if enc && secretsPick && encCounts}
        {#if encCounts.hostPasswords + encCounts.hostPassphrases > 0 && !picks.hosts}<p class="bk-note">{t('settings.data.enc.needHosts')}</p>{/if}
        {#if encCounts.keysElsewhere > 0}<p class="bk-note">{t('settings.data.enc.keysElsewhere', { n: encCounts.keysElsewhere })}</p>{/if}
      {/if}
      {#if enc && mode === 'replace' && (secretsPick || addonsPick || tokensPick)}<p class="s-msg err" role="alert">{t('settings.data.enc.warnReplace')}</p>{/if}

      <b>{t('settings.data.backup.modeLabel')}</b>
      <div class="s-radios" role="radiogroup" aria-label={t('settings.data.backup.modeLabel')}>
        <button type="button" role="radio" aria-checked={mode === 'merge'} class:on={mode === 'merge'} onclick={() => setMode('merge')}>
          <span class="dot"></span>
          <span class="bk-t"><b>{t('settings.data.backup.modeMerge')}</b><small>{t('settings.data.backup.modeMergeHint')}</small></span>
        </button>
        <button type="button" role="radio" aria-checked={mode === 'replace'} class:on={mode === 'replace'} onclick={() => setMode('replace')}>
          <span class="dot"></span>
          <span class="bk-t"><b>{t('settings.data.backup.modeReplace')}</b><small>{t('settings.data.backup.modeReplaceHint')}</small></span>
        </button>
      </div>
      <small class="bk-note">{t('settings.data.backup.safetyCopyNote')}</small>

      {#if picks.workspaces && parsed.summary.workspaces + parsed.summary.saved > 0}
        <p class="s-msg err" role="alert">{t('settings.data.backup.warnPanes')}</p>
      {/if}
      {#if picks.hosts && parsed.summary.hostsWithCommand > 0}
        <p class="s-msg err" role="alert">{t('settings.data.backup.warnHosts', { n: parsed.summary.hostsWithCommand })}</p>
      {/if}
      {#if parsed.summary.droppedPanes || parsed.summary.droppedHosts}
        <p class="bk-note">{t('settings.data.backup.dropped', { panes: parsed.summary.droppedPanes, hosts: parsed.summary.droppedHosts })}</p>
      {/if}

      <div class="s-actions">
        {#if mode === 'merge'}
          <button class="btn primary" disabled={!canApply} onclick={applyBackup}>{t('settings.data.backup.apply')}</button>
        {:else}
          <button class="btn danger" class:armed={bArmed} disabled={!canApply} onclick={applyBackup}>{bArmed ? t('settings.data.backup.applyConfirm') : t('settings.data.backup.applyReplace')}</button>
        {/if}
        <button class="btn" onclick={discardBackup}>{t('settings.data.backup.discard')}</button>
      </div>
    </div>
  {/if}
  {#if bMsg}<p class="s-msg" class:err={!bMsg.ok} role="status">{bMsg.text}</p>{/if}
</div>

<div class="s-row stack">
  <div class="lbl"><b>{t('settings.data.importLabel')}</b><small>{t('settings.data.importHint')}</small></div>
  <textarea rows="6" placeholder={IMPORT_EXAMPLE} bind:value={importText} spellcheck="false"></textarea>
  <div class="s-actions">
    <button class="btn primary" disabled={!importText.trim()} onclick={apply}>{t('settings.data.apply')}</button>
  </div>
</div>

{#if msg}<p class="s-msg" class:err={!msg.ok} role="status">{msg.text}</p>{/if}

<div class="s-row stack">
  <div class="lbl"><b>{t('settings.data.resetLabel')}</b><small>{t('settings.data.resetHint')}</small></div>
  <div class="s-actions">
    <button class="btn danger" class:armed onclick={resetAll}>{armed ? t('settings.data.resetConfirm') : t('settings.data.resetButton')}</button>
  </div>
</div>

<div class="s-about">
  <b>Orchestra</b> {APP_VERSION} <span>· {build}</span>
  <div class="s-credit">{t('settings.data.createdBy', { author: '@jonirulah' })}</div> <!-- i18n-ignore: handle -->
</div>

<style>
  .grp { margin: 18px 0 0; font-size: 12px; font-weight: 600; color: var(--muted); text-transform: uppercase; letter-spacing: 0.04em; }
  .bk-hint { margin: 4px 0 0; color: var(--muted); font-size: 11.5px; }
  .bk-note { color: var(--muted); font-size: 11.5px; line-height: 1.4; margin: 0; }
  .bk-box { display: grid; gap: 10px; padding: 11px 13px; border-radius: 9px; border: 1px solid var(--border-strong); background: var(--panel-2); }
  .bk-checks { display: grid; gap: 6px; }
  .chk { display: flex; gap: 8px; align-items: center; color: var(--text); font-size: 12.5px; }
  .bk-t { display: grid; gap: 2px; }
  .bk-t small { color: var(--muted); font-size: 11.5px; line-height: 1.35; }
  .bk-box .s-msg { margin: 0; }
  .bk-note.warn { color: var(--warn, var(--text)); }
  .enc-pass { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; }
  .bk-fixed { display: grid; gap: 6px; padding: 9px 11px; border-radius: 8px; border: 1px dashed var(--border-strong); }
  .fx-path { font-size: 11.5px; overflow-wrap: anywhere; color: var(--text); }
  .trust { display: grid; gap: 6px; padding: 9px 11px; border-radius: 8px; border: 1px solid var(--border-strong); }
  .trust ul { margin: 0; padding-left: 18px; display: grid; gap: 3px; font-size: 12px; color: var(--text); }
  .trust li { overflow-wrap: anywhere; }
  .trust li.warn { color: var(--bad); }
  .bk-env { display: grid; gap: 5px; padding: 8px 11px; border-radius: 8px; border: 1px solid var(--border-strong); }
  .bk-env ul { margin: 0; padding-left: 18px; display: grid; gap: 2px; font-size: 12px; color: var(--text); }
  .bk-env code { overflow-wrap: anywhere; }
  .bk-toggle { display: flex; gap: 12px; align-items: center; justify-content: space-between; }
  @media (max-width: 560px) { .enc-pass { grid-template-columns: 1fr; } }
</style>
