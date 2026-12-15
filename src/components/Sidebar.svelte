<script lang="ts" module>
  /** Hosts whose open-sessions list is folded. Module state: it survives the sidebar being hidden and shown again. */
  const foldedSessions = $state<Record<string, boolean>>({});
</script>

<script lang="ts">
  import { app, type OpenReq } from '../lib/store.svelte.ts';
  import { slide, fly } from 'svelte/transition';
  import { flip } from 'svelte/animate';
  import { tick } from 'svelte';
  import Icon from './Icon.svelte';
  import Logo from './Logo.svelte';
  import AgentTree from './AgentTree.svelte';
  import NeedsAttention from './NeedsAttention.svelte';
  import UsageBars from './UsageBars.svelte';
  import AgyBars from './AgyBars.svelte';
  import HostFlag from './HostFlag.svelte';
  import SidebarUsage from './SidebarUsage.svelte';
  import { UNCOLLAPSIBLE, UNHIDEABLE, canMoveSection, moveSection, sectionFolded, sectionOpen, setSectionHidden, shownSections, toggleSectionCollapsed } from '../lib/sidebarlayout.ts';
  import type { SidebarSection } from '../lib/sidebarlayout.ts';
  import { POLICIES } from '../lib/policy.ts';
  import { tagPolicyLabel } from '../lib/acctags.ts';
  import { PROVIDERS, accountTitle, displayName, providerOf } from '../lib/model.ts';
  import { kindOf } from '../lib/agentkinds.ts';
  import { buildAccountView, effectiveFilter, providerChipLabel, providerCounts } from '../lib/accountview.ts';
  import type { AccountsFilter } from '../lib/accountview.ts';
  import type { Account } from '../lib/model.ts';
  import { statusLabel } from '../lib/providers.ts';
  import { t, tk } from '../lib/i18n.ts';
  import { ctxmenu } from '../lib/ctxmenu.svelte.ts';
  import { files } from '../lib/files.svelte.ts';
  import { forwards } from '../lib/forwards.svelte.ts';
  import { isMenuKey } from '../lib/ctxmenu.ts';
  import { accountsViewMenu, configHostsMenu, hostFolderMenu, hostMenu, hostsViewMenu, remoteClaudeChoices, sectionMenu, sidebarMenu, unsavedHostMenu } from '../lib/ctxitems.ts';
  import { anythingAbove, claudeButtonClick, configHostsView, configRowsPainted, hostRowActions, rowCanRemove, rowRemoveClick, toggleConfigHosts, toggleConfigHostsShown } from '../lib/hostrow.ts';
  import { UNGROUPED, buildHostView, canStepFolder, canStepHost, folderOf, folderOrder, hostMatches } from '../lib/hostview.ts';
  import { parseQuickTarget } from '../lib/quickhost.ts';
  import type { Host } from '../lib/model.ts';
  import { accountMenuFor } from '../lib/ctxaccount.ts';
  import * as be from '../lib/backend.ts';
  import { geo } from '../lib/geo.svelte.ts';
  import { sidebarGeoWants } from '../lib/geoflag.ts';
  import { closeNeedsSecondClick, sessionsByHost, stateTone } from '../lib/hostsessions.ts';
  import type { HostSessionRow } from '../lib/hostsessions.ts';

  let quick = $state('');
  let armedClose = $state<string | null>(null);
  let closeTimer = 0;
  /** Closes a background pane; with «confirm on close» a second click is needed (same as the other close buttons). */
  function closeParked(id: string) {
    if (armedClose === id || !app.settings.confirmClose) { armedClose = null; app.closePane(id); return; }
    armedClose = id;
    clearTimeout(closeTimer);
    closeTimer = window.setTimeout(() => (armedClose = null), 2200);
  }
  // Open sessions under each saved host (hostsessions.ts): its SSH and remote Claude panes, with their state.
  const sessions = $derived(sessionsByHost(app.workspaces, app.allHosts.map((h) => h.id), {
    agentStatus: (id) => app.agentOf(id)?.status,
    look: (id) => { const p = app.paneById(id); return p ? app.sshLookOf(p) : 'none'; },
    silent: (id) => app.live[id]?.state !== 'exited' && !app.live[id]?.output,
    unseen: (id) => !!app.unseen[id],
  }));
  /** Close (or, kept alive, end on the server) a host's session; a second click confirms when hostsessions.ts says so. */
  function closeSession(r: HostSessionRow) {
    if (armedClose === r.paneId || !closeNeedsSecondClick(r, app.settings.confirmClose)) { armedClose = null; app.closePane(r.paneId); return; }
    armedClose = r.paneId;
    clearTimeout(closeTimer);
    closeTimer = window.setTimeout(() => (armedClose = null), 2200);
  }
  const sessionText = (r: HostSessionRow) => {
    const st = tk(`sidebar.ssh.session.state.${r.state}`);
    return r.kept ? t('sidebar.ssh.session.kept', { state: st }) : st;
  };
  // ---------- sections: which show, in which order, folded (sidebarlayout.ts; the `sidebarLayout` setting) ----------
  const layout = $derived(app.settings.sidebarLayout);
  /** Folded, unless something is typed in the filter (a match must never hide in a section folded weeks ago). */
  const isFolded = (id: SidebarSection) => sectionFolded(layout, id, !!q);
  /** While filtering every section is open: a click would change the saved state without showing it, so it does nothing. */
  const toggle = (id: SidebarSection) => { if (!q) app.setSidebarLayout(toggleSectionCollapsed(layout, id)); };
  /** Duration of an animation; 0 if the system asks for reduced motion. */
  const dur = (ms: number) => (typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : ms);

  const q = $derived(app.filter.trim().toLowerCase());
  const match = (...s: (string | undefined)[]) => !q || s.some((x) => x?.toLowerCase().includes(q));

  // Hosts by folder, in the chosen order (hostview.ts, pure). With text in the filter only folders with results show up.
  const hostView = $derived(buildHostView(app.hosts, {
    sort: app.settings.hostsSort, folders: app.settings.hostFolders, collapsed: app.settings.hostFoldersCollapsed, text: q,
  }));
  const anyHost = $derived(hostView.some((f) => f.hosts.length || f.name));
  /** Unsaved quick connections (quickhost.ts): their own section, not in folders, not reorderable. */
  const quickShown = $derived(app.quickHosts.filter((h) => hostMatches(h, q)));
  /** Named folders in the order they are shown (for Move up/Move down and for dropping folders). */
  const shownFolders = $derived(hostView.filter((f) => f.name).map((f) => f.name));
  /** «No folder» gets a header only if there are named folders (otherwise the list is flat as before). */
  const hasNamed = $derived(shownFolders.length > 0);
  const cfgHosts = $derived(app.sshConfig.filter((h) => match(h.alias, h.hostname, h.user)));
  // ~/.ssh/config hosts: shown, folded under their header or hidden (hostrow.ts; the `sshConfigView` setting).
  const cfgMode = $derived(app.settings.sshConfigView);
  const cfgView = $derived(configHostsView(cfgMode, { total: app.sshConfig.length, matching: cfgHosts.length, anySaved: anythingAbove(anyHost, quickShown.length), filtering: !!q }));
  const setCfgMode = (m: typeof cfgMode) => app.setting('sshConfigView', m);
  /** A folded list still says when one of its hosts has a dropped connection (the dot its row would show). */
  const cfgDot = $derived.by(() => {
    if (cfgView.open) return undefined;
    const dots = cfgHosts.map((h) => app.hostDot('cfg:' + h.alias));
    return dots.includes('red') ? 'red' : dots.find(Boolean);
  });
  /** Hiding removes the header that had focus (and showing, the note's button): focus goes to what takes their place. */
  function hideCfg() { setCfgMode('hidden'); void refocus('[data-sshmenu]'); }
  function showCfg() { setCfgMode('show'); void refocus('.fold.cfg, [data-cfg]'); }
  function cfgMenu() {
    return configHostsMenu({
      collapsed: cfgMode === 'collapsed', canToggle: cfgView.canToggle,
      toggle: () => setCfgMode(toggleConfigHosts(cfgMode)),
      hide: hideCfg,
    });
  }
  function cfgCtx(ev: MouseEvent) { ctxmenu.openFromEvent(ev, cfgMenu(), ev.currentTarget as HTMLElement); }
  function cfgKey(ev: KeyboardEvent) {
    if (isMenuKey(ev)) { ev.preventDefault(); ctxmenu.openBelow(ev.currentTarget as HTMLElement, cfgMenu()); }
  }
  // Accounts view: provider filter + grouping + order (accountview.ts, pure). `app.accounts` is not touched.
  const counts = $derived(providerCounts(app.accounts));
  const provList = $derived(PROVIDERS.filter((p) => counts[p] > 0));
  const filterEff = $derived(effectiveFilter(app.settings.accountsFilter, app.accounts));
  /** With the MCP view open, the account under the mouse / focus highlights its column. */
  const mcpHover = (id: string | null) => { if (app.mcpOpen || id === null) app.mcpHover = id; };
  const sections = $derived(buildAccountView(
    app.accounts,
    { filter: app.settings.accountsFilter, sort: app.settings.accountsSort, group: app.settings.accountsGroup },
    { quota: app.quota, now: app.nowSec, text: q, emailOf: (a) => app.profileOf(a)?.email, hasDefaultCodex: app.hasDefaultAccount('codex') },
  ));
  /** The button is highlighted when the view is not the default one (order or filter changed). */
  const viewCustom = $derived(app.settings.accountsSort !== 'manual' || filterEff !== 'all');
  const setFilter = (f: AccountsFilter) => app.setting('accountsFilter', f);
  function openViewMenu(ev: MouseEvent) {
    ctxmenu.openBelow(ev.currentTarget as HTMLElement, accountsViewMenu({
      filter: filterEff, sort: app.settings.accountsSort, group: app.settings.accountsGroup, counts,
      setSort: (v) => app.setting('accountsSort', v),
      setGroup: (v) => app.setting('accountsGroup', v),
      setFilter,
    }));
  }
  /** What opens when an account is clicked or dragged: Claude ones as always (with their resume), the rest per provider. */
  const reqOf = (a: Account): OpenReq => (providerOf(a) === 'claude' ? { kind: 'claude', accountId: a.id } : { kind: 'account', accountId: a.id });
  const shells = $derived(app.shells.filter((s) => match(s.name)));
  const parked = $derived(app.active.panes.filter((p) => p.parked));
  const shown = $derived(shownSections(layout, { agents: app.agents.length, parked: parked.length }));
  const showHidden = () => app.setSidebarLayout({ ...layout, hidden: [] });
  // Country flags (geoflag.ts): the target each host is reached at; looked up in the background, the list never waits.
  const flags = $derived(app.settings.sshFlags);
  // Only the rows on screen (geoflag.ts sidebarGeoWants): none while the SSH section is hidden or folded (sidebarlayout.ts),
  // none in a folded folder at any depth or hidden by the filter; quick connections like saved hosts; the ~/.ssh/config hosts
  // only while their own list is open (not folded or hidden: `sshConfigView`).
  const geoOn = $derived(flags && sectionOpen(layout, 'ssh', { agents: app.agents.length, parked: parked.length }, !!q));
  const geoWants = $derived(sidebarGeoWants(geoOn ? { quick: quickShown, folders: hostView, cfgRows: configRowsPainted(cfgView, cfgHosts) } : null, app.sshConfig));
  // Unmounted (sidebar hidden) = nothing wanted: the lookups stop until it shows again.
  $effect(() => {
    geo.want([...geoWants.hosts.values(), ...geoWants.cfg.values()]);
    return () => geo.want([]);
  });
  /** A section header's menu: fold, move (past the sections not shown, so it always moves visibly), hide, layout settings. */
  function sectionMenuFor(id: SidebarSection) {
    // Past every section not painted right now (hidden, or Active agents / Background with nothing in them).
    const skip = layout.order.filter((x) => !shown.includes(x));
    return sectionMenu({
      collapsible: !UNCOLLAPSIBLE.includes(id) && !q, collapsed: isFolded(id), hideable: !UNHIDEABLE.includes(id),
      canUp: canMoveSection(layout, id, -1, skip), canDown: canMoveSection(layout, id, 1, skip),
      toggle: () => toggle(id),
      up: () => app.setSidebarLayout(moveSection(layout, id, -1, skip)),
      down: () => app.setSidebarLayout(moveSection(layout, id, 1, skip)),
      hide: () => app.setSidebarLayout(setSectionHidden(layout, id, true)),
      layout: () => app.openSidebarLayout(),
    });
  }
  function secCtx(ev: MouseEvent, id: SidebarSection) { ctxmenu.openFromEvent(ev, sectionMenuFor(id), ev.currentTarget as HTMLElement); }
  function secKey(ev: KeyboardEvent, id: SidebarSection) {
    if (isMenuKey(ev)) { ev.preventDefault(); ctxmenu.openBelow(ev.currentTarget as HTMLElement, sectionMenuFor(id)); }
  }

  function dragStart(ev: DragEvent, req: OpenReq) {
    ev.dataTransfer?.setData('application/x-orchestra-open', JSON.stringify(req));
    if (ev.dataTransfer) ev.dataTransfer.effectAllowed = 'copy';
  }

  function submitQuick(ev: KeyboardEvent) {
    if (ev.key !== 'Enter' || !quick.trim()) return;
    if (!parseQuickTarget(quick)) { app.toast(t('store.toast.quickInvalid')); return; }
    app.open({ kind: 'quick', text: quick });
    quick = '';
  }

  // SSH section menu: order, new folder, import / export
  const importable = $derived(
    app.sshConfig.filter((c) => !app.hosts.some((h) => h.name.toLowerCase() === c.alias.toLowerCase())).length,
  );
  function doImport() { app.hostImport = 'config'; }
  function doExport() { void app.exportHosts(); }
  function openSshMenu(ev: MouseEvent) {
    ctxmenu.openBelow(ev.currentTarget as HTMLElement, hostsViewMenu({
      sort: app.settings.hostsSort, configHosts: app.sshConfig.length, hostCount: app.hosts.length,
      configShown: cfgMode !== 'hidden', toggleConfig: () => setCfgMode(toggleConfigHostsShown(cfgMode)),
      setSort: (v) => app.setting('hostsSort', v),
      newFolder: () => startFolderRename(app.newHostFolder()),
      importConfig: doImport, importFile: () => (app.hostImport = 'file'), exportHosts: doExport,
    }));
  }
  /** Save a quick connection: the host dialog with its data; saving there makes it a saved host (same id). */
  const saveQuick = (h: Host) => (app.hostDialog = { ...$state.snapshot(h) as Host, tags: [...h.tags] });
  const quickMenuFor = (h: Host) => unsavedHostMenu({
    connect: () => app.open({ kind: 'host', id: h.id }),
    files: () => void files.open(h.id),
    forward: () => forwards.openDialog(h.id),
    save: () => saveQuick(h),
  });
  function quickCtx(ev: MouseEvent, h: Host) { ctxmenu.openFromEvent(ev, quickMenuFor(h), ev.currentTarget as HTMLElement); }

  // ---------- hosts: folders, dragging and keyboard ----------
  /** With text in the filter there is no reordering (the list is trimmed): dragging only opens in the grid. */
  const reorderable = $derived(!q);
  type Drag = { kind: 'host'; id: string } | { kind: 'folder'; name: string };
  /** Where it will land: `mark` = row or header that paints the line; `after` = line below (otherwise above). */
  type Drop = { kind: 'host'; folder: string; beforeId: string | null; mark: string; after: boolean }
    | { kind: 'folder'; before: string | null; mark: string; after: boolean };
  let drag = $state<Drag | null>(null);
  let drop = $state<Drop | null>(null);
  /** Over the top or bottom half of a row. A host's row is measured without its open sessions listed below it. */
  const lowerHalf = (ev: DragEvent) => {
    const el = ev.currentTarget as HTMLElement;
    const r = (el.querySelector(':scope > .hrow') ?? el).getBoundingClientRect();
    return ev.clientY > r.top + r.height / 2;
  };

  function hostDragStart(ev: DragEvent, h: Host) {
    dragStart(ev, { kind: 'host', id: h.id }); // still used to open it in the grid
    if (!reorderable || !ev.dataTransfer) return;
    ev.dataTransfer.setData('application/x-orchestra-host', h.id);
    ev.dataTransfer.effectAllowed = 'copyMove';
    drag = { kind: 'host', id: h.id };
  }
  function folderDragStart(ev: DragEvent, name: string) {
    if (!reorderable || !ev.dataTransfer) { ev.preventDefault(); return; }
    ev.dataTransfer.setData('application/x-orchestra-folder', name);
    ev.dataTransfer.effectAllowed = 'move';
    drag = { kind: 'folder', name };
  }
  function dragEnd() { drag = null; drop = null; }
  const accept = (ev: DragEvent) => { ev.preventDefault(); if (ev.dataTransfer) ev.dataTransfer.dropEffect = 'move'; };

  /** A dragged folder lands before `before` (null = at the end); the line is painted above that header (or at the end). */
  function folderDropBefore(before: string | null) {
    drop = { kind: 'folder', before, mark: before !== null ? `f:${before}` : hostView.some((f) => !f.name) ? 'f:' : 'f:end', after: false };
  }
  const nextFolder = (name: string): string | null => shownFolders[shownFolders.indexOf(name) + 1] ?? null;
  /** Over a host: the dragged one lands before (top half) or after (bottom half). A folder over another's body lands after it. */
  function overHost(ev: DragEvent, folder: string, list: Host[], i: number) {
    if (drag?.kind === 'folder') { accept(ev); folderDropBefore(folder ? nextFolder(folder) : null); return; }
    if (drag?.kind !== 'host') return;
    accept(ev);
    const after = lowerHalf(ev);
    drop = { kind: 'host', folder, beforeId: after ? (list[i + 1]?.id ?? null) : list[i].id, mark: list[i].id, after };
  }
  /** Over a folder header: a host lands at the end of that folder; a folder, before or after it. */
  function overFolder(ev: DragEvent, name: string) {
    if (!drag) return;
    accept(ev);
    if (drag.kind === 'host') { drop = { kind: 'host', folder: name, beforeId: null, mark: `f:${name}`, after: false }; return; }
    if (name === UNGROUPED) { folderDropBefore(null); return; }
    folderDropBefore(lowerHalf(ev) ? nextFolder(name) : name);
  }
  function doDrop(ev: DragEvent) {
    const d = drag, to = drop;
    dragEnd();
    if (!d || !to) return;
    ev.preventDefault();
    if (d.kind === 'host' && to.kind === 'host') app.moveHostTo(d.id, to.folder, to.beforeId);
    else if (d.kind === 'folder' && to.kind === 'folder') app.moveHostFolder(d.name, to.before);
  }
  /** On leaving the list no spot is marked. */
  function leaveList(ev: DragEvent) {
    const to = ev.relatedTarget as Node | null;
    if (!to || !(ev.currentTarget as HTMLElement).contains(to)) drop = null;
  }
  const markOf = (key: string) => (drop && drop.mark === key ? (drop.after ? 'after' : 'before') : '');

  async function refocus(sel: string) { await tick(); (document.querySelector(sel) as HTMLElement | null)?.focus(); }
  const hostSel = (id: string) => `[data-host="${CSS.escape(id)}"]`;
  const folderSel = (name: string) => `[data-folder="${CSS.escape(name)}"]`;
  function stepHost(h: Host, dir: -1 | 1) { app.stepHost(h.id, dir); void refocus(hostSel(h.id)); }
  function stepFolder(name: string, dir: -1 | 1) { app.stepHostFolder(name, dir); void refocus(folderSel(name)); }
  /** With A-Z, Move up/Move down first freezes that order (there is always something to do); with Manual, only if not at the edge. */
  const canStep = (h: Host, dir: -1 | 1) => app.settings.hostsSort !== 'manual' || canStepHost(app.hosts, app.settings.hostFolders, h.id, dir);
  const editHost = (h: Host) => (app.hostDialog = { ...h, tags: [...h.tags] });

  function hostMenuFor(h: Host) {
    return hostMenu({
      folder: folderOf(h), folders: folderOrder(app.hosts, app.settings.hostFolders),
      canUp: reorderable && canStep(h, -1), canDown: reorderable && canStep(h, 1),
      connect: () => app.open({ kind: 'host', id: h.id }),
      files: () => void files.open(h.id),
      forward: () => forwards.openDialog(h.id),
      // keepAlive: the browser demo has no server to keep anything alive on
      claude: app.settings.remoteClaude ? app.remoteClaudeMenu(h, be.inTauri) : undefined,
      kept: app.settings.remoteClaude ? () => (app.keptDialog = { hostId: h.id }) : undefined,
      clickClaude: app.clickOpensClaudeOn(h),
      edit: () => editHost(h),
      up: () => stepHost(h, -1), down: () => stepHost(h, 1),
      moveTo: (f) => app.moveHostTo(h.id, f, null),
      moveToNew: () => { const f = app.newHostFolder(); app.moveHostTo(h.id, f, null); startFolderRename(f); },
      openSessions: app.hostPaneCount(h.id),
      remove: () => app.deleteHost(h.id),
    });
  }
  /** Click on a host row: Claude with the host's default when that is on, the shell with Shift (or when it is off). When
   *  automatic would need the manual policy to pick, the account list opens at the row instead. */
  function hostClick(ev: MouseEvent, h: Host) {
    const el = ev.currentTarget as HTMLElement;
    if (app.clickHost(h.id, ev.shiftKey) === 'manual') ctxmenu.openBelow(el, remoteClaudeChoices(app.remoteClaudeMenu(h, false), false));
  }
  // ---------- host row buttons (hostrow.ts): Claude here, Shell, Edit, Delete; a quick connection's Shell and Save ----------
  /** Shift: "Folder, name and arguments…". Otherwise the host's default only where a click on the row would open it
   *  (`clickOpensClaudeOn`); elsewhere the choices of "Open Claude here", so the button never sends a token in one click when a
   *  row click wouldn't. When automatic would need the manual policy to pick, the choices open too (as for a row click). */
  function claudeHere(ev: MouseEvent, h: Host) {
    const el = ev.currentTarget as HTMLElement;
    const menu = app.remoteClaudeMenu(h, be.inTauri);
    claudeButtonClick(ev.shiftKey, app.clickOpensClaudeOn(h), {
      dialog: () => menu.dialog?.(false),
      launch: () => app.openRemoteClaude(h.id, null, false),
      choices: () => ctxmenu.openBelow(el, remoteClaudeChoices(menu, false)),
    });
  }
  /** Right click (or menu key) on "Claude here": every choice of "Open Claude here" (account, tag, the server's login, the dialog). */
  function claudeCtx(ev: MouseEvent, h: Host) {
    ev.stopPropagation();
    ctxmenu.openFromEvent(ev, remoteClaudeChoices(app.remoteClaudeMenu(h, be.inTauri), false), ev.currentTarget as HTMLElement);
  }
  function claudeKey(ev: KeyboardEvent, h: Host) {
    if (isMenuKey(ev)) { ev.preventDefault(); ctxmenu.openBelow(ev.currentTarget as HTMLElement, remoteClaudeChoices(app.remoteClaudeMenu(h, be.inTauri), false)); }
  }
  /** Right click on the other buttons: the row's own menu. The row takes focus first, so the menu gives it back to the row. */
  function actsCtx(ev: MouseEvent, menu: () => ReturnType<typeof hostMenuFor>) {
    const row = (ev.currentTarget as HTMLElement).closest('.hrow')?.querySelector<HTMLElement>(':scope > .item') ?? (ev.currentTarget as HTMLElement);
    row.focus();
    ctxmenu.openFromEvent(ev, menu(), row);
  }
  /** Delete from the row: always a second click (whatever «confirm on close» says), with its own timer; leaving the row or the
   *  button disarms it. Never while the host has panes open (rowCanRemove). */
  let armedDel = $state<string | null>(null);
  let delTimer = 0;
  function removeHost(ev: MouseEvent, h: Host) {
    // After a delete, focus goes to the next row (or the previous one at the end), not to the page.
    const wrap = (ev.currentTarget as HTMLElement).closest('.item-wrap');
    const near = (wrap?.nextElementSibling ?? wrap?.previousElementSibling)?.querySelector<HTMLElement>('.hrow > .item');
    armedDel = rowRemoveClick(armedDel, h.id, (sessions[h.id] ?? []).length, () => {
      if (!app.deleteHost(h.id)) return;
      if (near) void tick().then(() => near.focus());
    });
    clearTimeout(delTimer);
    if (armedDel) delTimer = window.setTimeout(() => (armedDel = null), 2600);
  }
  const disarmDel = (id: string) => { if (armedDel === id) { armedDel = null; clearTimeout(delTimer); } };

  function hostCtx(ev: MouseEvent, h: Host) { ctxmenu.openFromEvent(ev, hostMenuFor(h), ev.currentTarget as HTMLElement); }
  function hostKey(ev: KeyboardEvent, h: Host) {
    if (ev.altKey && (ev.key === 'ArrowUp' || ev.key === 'ArrowDown')) {
      ev.preventDefault();
      if (reorderable) stepHost(h, ev.key === 'ArrowUp' ? -1 : 1);
    } else if (isMenuKey(ev)) { ev.preventDefault(); ctxmenu.openBelow(ev.currentTarget as HTMLElement, hostMenuFor(h)); }
  }

  function folderMenuFor(name: string, collapsedNow: boolean) {
    const manual = app.settings.hostsSort === 'manual';
    // Among its siblings only (a folder moves with its subfolders; into another folder = rename its path).
    const can = (dir: -1 | 1) => reorderable && (!manual || canStepFolder(app.hosts, app.settings.hostFolders, name, dir));
    return hostFolderMenu({
      collapsed: collapsedNow,
      canUp: can(-1), canDown: can(1),
      toggle: () => app.toggleHostFolder(name),
      rename: () => startFolderRename(name),
      up: () => stepFolder(name, -1), down: () => stepFolder(name, 1),
      newFolder: () => startFolderRename(app.newHostFolder()),
      newSubfolder: () => {
        if (app.settings.hostFoldersCollapsed.includes(name)) app.toggleHostFolder(name);
        startFolderRename(app.newHostFolder(name));
      },
      remove: () => app.deleteHostFolder(name),
    });
  }
  function folderCtx(ev: MouseEvent, name: string, c: boolean) { ctxmenu.openFromEvent(ev, folderMenuFor(name, c), ev.currentTarget as HTMLElement); }
  function folderKey(ev: KeyboardEvent, name: string, c: boolean) {
    if (ev.altKey && (ev.key === 'ArrowUp' || ev.key === 'ArrowDown')) {
      ev.preventDefault();
      if (reorderable) stepFolder(name, ev.key === 'ArrowUp' ? -1 : 1);
    } else if (ev.key === 'F2') { ev.preventDefault(); startFolderRename(name); }
    else if (isMenuKey(ev)) { ev.preventDefault(); ctxmenu.openBelow(ev.currentTarget as HTMLElement, folderMenuFor(name, c)); }
  }
  // Rename a folder in place (like accounts: Enter saves, Esc cancels).
  let renamingFolder = $state<string | null>(null);
  let folderRenameCancelled = false;
  function startFolderRename(name: string) { folderRenameCancelled = false; renamingFolder = name; }
  function finishFolderRename(name: string, ev: Event) {
    if (renamingFolder !== name) return;
    const v = (ev.currentTarget as HTMLInputElement).value;
    renamingFolder = null;
    if (!folderRenameCancelled) app.renameHostFolder(name, v);
    void refocus(folderSel(folderRenameCancelled ? name : v.trim() || name));
  }

  // ---------- context menu ----------
  let renaming = $state<string | null>(null);
  let renameCancelled = false;
  function startRename(id: string) { renameCancelled = false; renaming = id; }
  function finishRename(a: Account, ev: Event) {
    if (renaming !== a.id) return;
    const v = (ev.currentTarget as HTMLInputElement).value;
    renaming = null;
    if (!renameCancelled) app.renameAccount(a.id, v);
  }
  function renameKey(ev: KeyboardEvent) {
    ev.stopPropagation();
    if (ev.key === 'Enter') (ev.currentTarget as HTMLInputElement).blur();
    else if (ev.key === 'Escape') { renameCancelled = true; (ev.currentTarget as HTMLInputElement).blur(); }
  }
  function focusSelect(el: HTMLInputElement) { el.focus(); el.select(); }

  function accountCtx(ev: MouseEvent, a: Account) { ctxmenu.openFromEvent(ev, accountMenuFor(a, () => startRename(a.id), { renameHint: 'F2' }), ev.currentTarget as HTMLElement); }
  function accountKey(ev: KeyboardEvent, a: Account) {
    if (isMenuKey(ev)) { ev.preventDefault(); ctxmenu.openBelow(ev.currentTarget as HTMLElement, accountMenuFor(a, () => startRename(a.id), { renameHint: 'F2' })); }
    else if (ev.key === 'F2') { ev.preventDefault(); startRename(a.id); }
  }
  /** Right click on an empty spot of the sidebar (not on a row, a button or a field). */
  function sideCtx(ev: MouseEvent) {
    if ((ev.target as Element).closest?.('button, input, a, .item-wrap')) return;
    ctxmenu.openFromEvent(ev, sidebarMenu({
      addAccount: () => (app.accountDialog = true),
      newHost: () => app.newHost(),
      importable,
      importHosts: doImport,
      settings: () => (app.settingsOpen = true),
      layout: () => app.openSidebarLayout(),
      hiddenCount: layout.hidden.length,
      showHidden,
    }));
  }
</script>

<!-- ACTIVE AGENTS (only shown while there are agents: shownSections) -->
{#snippet secAgents()}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="sec" oncontextmenu={(e) => secCtx(e, 'agents')}>
        <button class="sec-h" aria-expanded={!isFolded('agents')} onclick={() => toggle('agents')} onkeydown={(e) => secKey(e, 'agents')}><span class="chev" class:closed={isFolded('agents')}><Icon name="down" size={12} /></span> {t('sidebar.activeAgents', { n: app.agents.length })}</button>
      </div>
      {#if !isFolded('agents')}<div class="collapse" transition:slide={{ duration: dur(180) }}><AgentTree /></div>{/if}
{/snippet}


<!-- ACCOUNTS -->
{#snippet secAccounts()}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="sec" oncontextmenu={(e) => secCtx(e, 'accounts')}>
      <button class="sec-h" aria-expanded={!isFolded('accounts')} onclick={() => toggle('accounts')} onkeydown={(e) => secKey(e, 'accounts')}><span class="chev" class:closed={isFolded('accounts')}><Icon name="down" size={12} /></span> {t('sidebar.accounts.title')}</button>
      <span class="sshbtns">
        {#if app.claudeAccounts.length || app.agyAccounts.length}
          <button class="iconbtn" class:spin={app.usageRefreshing} disabled={app.usageRefreshing}
            title={app.usageRefreshing ? t('sidebar.accounts.refreshing') : t('sidebar.accounts.refreshTitle')}
            aria-label={t('sidebar.accounts.refreshTitle')} onclick={() => void app.refreshUsage()}><Icon name="refresh" /></button>
        {/if}
        <button class="iconbtn" class:viewon={viewCustom} title={t('sidebar.accounts.viewTitle')} aria-label={t('sidebar.accounts.viewTitle')} aria-haspopup="menu" onclick={openViewMenu}><Icon name="sort" /></button>
        <button class="iconbtn" title={t('sidebar.accounts.addTitle')} onclick={() => (app.accountDialog = true)}><Icon name="plus" /></button>
      </span>
    </div>
    {#if !isFolded('accounts')}
     <div class="collapse" transition:slide={{ duration: dur(180) }}>
      {#if provList.length >= 2}
        <div class="chips" role="group" aria-label={t('sidebar.accounts.filterAria')}>
          {#each ['all', ...provList] as f (f)}
            <button type="button" class="chip" class:on={filterEff === f} aria-pressed={filterEff === f} onclick={() => setFilter(f as AccountsFilter)}>
              {f === 'all' ? t('sidebar.accounts.chip.all') : providerChipLabel(f)}<span class="n">{f === 'all' ? app.accounts.length : counts[f as keyof typeof counts]}</span>
            </button>
          {/each}
        </div>
      {/if}
      {#each sections as sec (sec.provider ?? 'flat')}
        {#if sec.heading && sec.label}<div class="grp" in:fly={{ x: -10, duration: dur(150) }}>{t('sidebar.accounts.groupHead', { label: sec.label, n: sec.accounts.length })}</div>{/if}
        {#each sec.accounts as a (a.id)}
        {@const pr = app.profileOf(a)}
        {#if renaming === a.id}
        <div class="item renaming">
          <span class="dot" style:background={a.color}></span>
          <input class="rn" value={a.name} aria-label={t('ctx.account.renameAria')} spellcheck="false" use:focusSelect
            onblur={(e) => finishRename(a, e)} onkeydown={renameKey} />
        </div>
        {:else}
        <!-- kinds: what a row shows comes from the account's kind (agentkinds.json): who manages it, its usage source,
             whether its session can be asked. -->
        {@const kind = kindOf(providerOf(a))}
        <button class="item" draggable="true" ondragstart={(e) => dragStart(e, reqOf(a))} in:fly={{ x: -10, duration: dur(150) }}
          oncontextmenu={(e) => accountCtx(e, a)} onkeydown={(e) => accountKey(e, a)}
          onmouseenter={() => mcpHover(a.id)} onmouseleave={() => mcpHover(null)} onfocus={() => mcpHover(a.id)} onblur={() => mcpHover(null)}
          onclick={() => app.open(reqOf(a))} title={t('sidebar.accounts.openTitle')}>
          <span class="dot" style:background={a.color}></span>
          <span class="txt wide">
            <span class="name">{accountTitle(a)}</span>
            {#if kind.account.manager === 'claude'}
              <span class="sub">{pr?.loggedIn ? [pr.email, pr.plan].filter(Boolean).join(' · ') : t('sidebar.accounts.notLoggedIn')}</span>
              <UsageBars accountId={a.id} />
            {:else if !kind.sessionStatus}
              <span class="sub">{kind.status === 'experimental' ? t('sidebar.accounts.experimental') : t('sidebar.accounts.unchecked')}</span>
            {:else}
              <span class="sub">{app.providerStatus[a.id] ? statusLabel(app.providerStatus[a.id]) : t('sidebar.accounts.unchecked')}</span>
              {#if kind.usage === 'agy'}<AgyBars accountId={a.id} />{/if}
            {/if}
          </span>
        </button>
        {/if}
        {/each}
        {#each sec.specialRows as row (row)}
          {#if row === 'auto'}
          <button class="item auto" onclick={() => app.openAuto()} title={t('sidebar.accounts.autoTitle')}>
            <span class="ico" style="color:var(--accent)"><Icon name="swap" /></span>
            <span class="txt"><span class="name">{t('sidebar.accounts.auto')}</span><span class="sub">{POLICIES.find((p) => p.id === app.settings.accountPolicy)?.label}</span></span>
          </button>
          <!-- Account tags (acctags.ts): open with the tag's own queue and policy instead of the global one -->
          {#each app.localTags as tg (tg.id)}
            {@const n = tg.accounts.filter((id) => app.accountById(id)).length}
            <button class="item auto" onclick={() => app.openAuto(undefined, tg.id)} title={t('sidebar.accounts.tagTitle', { tag: tg.name })}>
              <span class="ico" style="color:var(--accent)"><Icon name="swap" /></span>
              <span class="txt"><span class="name">{tg.name}</span><span class="sub">{n === 1
                ? t('sidebar.accounts.tagSubOne', { policy: tagPolicyLabel(tg.policy) })
                : t('sidebar.accounts.tagSubMany', { policy: tagPolicyLabel(tg.policy), n })}</span></span>
            </button>
          {/each}
          {:else}<!-- the usual loose launcher; with a «Default Codex» account it is redundant (buildAccountView already omits it) -->
          <button class="item" draggable="true" ondragstart={(e) => dragStart(e, { kind: 'codex' })} onclick={() => app.open({ kind: 'codex' })}
            onmouseenter={() => mcpHover('codex-launcher')} onmouseleave={() => mcpHover(null)} onfocus={() => mcpHover('codex-launcher')} onblur={() => mcpHover(null)}>
            <span class="dot" style:background="#10a37f"></span>
            <span class="txt"><span class="name">Codex (ChatGPT)</span><!-- i18n-ignore: product name --><span class="sub">{t('sidebar.accounts.codexSub')}</span></span>
          </button>
          {/if}
        {/each}
      {/each}
     </div>
    {/if}
{/snippet}

<!-- SSH -->
{#snippet secSsh()}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="sec" oncontextmenu={(e) => secCtx(e, 'ssh')}>
      <button class="sec-h" aria-expanded={!isFolded('ssh')} onclick={() => toggle('ssh')} onkeydown={(e) => secKey(e, 'ssh')}><span class="chev" class:closed={isFolded('ssh')}><Icon name="down" size={12} /></span> SSH</button>
      <span class="sshbtns">
        <button class="iconbtn" data-sshmenu class:viewon={app.settings.hostsSort !== 'manual' || (cfgMode === 'hidden' && app.sshConfig.length > 0)} title={t('sidebar.ssh.menuTitle')} aria-label={t('sidebar.ssh.menuTitle')} aria-haspopup="menu" onclick={openSshMenu}><Icon name="sort" /></button>
        <button class="iconbtn" title={t('sidebar.ssh.newTitle')} onclick={() => app.newHost()}><Icon name="plus" /></button>
      </span>
    </div>
    {#if !isFolded('ssh')}
     <!-- svelte-ignore a11y_no_static_element_interactions -->
     <div class="collapse hostlist" class:dragging={!!drag} transition:slide={{ duration: dur(180) }} ondragleave={leaveList} ondrop={doDrop}>
      {#if quickShown.length}
        <!-- Unsaved quick connections (quickhost.ts): never saved or exported; they go away with their last pane -->
        <div class="fold none unsaved">{t('sidebar.ssh.unsavedHead')}<span class="fcount">{quickShown.length}</span></div>
        {#each quickShown as h (h.id)}
          {@const sess = sessions[h.id] ?? []}
          <div class="item-wrap" in:fly={{ x: -10, duration: dur(150) }}>
            <div class="hrow">
              <button class="item" data-host={h.id} draggable="true" ondragstart={(e) => dragStart(e, { kind: 'host', id: h.id })}
                oncontextmenu={(e) => quickCtx(e, h)} onclick={() => app.open({ kind: 'host', id: h.id })} title={t('sidebar.ssh.unsavedTitle')}>
                <span class="dot sq quick"></span>
                <span class="txt">
                  <span class="nrow"><span class="name">{h.name || h.host}</span>{#if flags}<HostFlag name={geoWants.hosts.get(h.id)?.name ?? null} />{/if}{#if app.hostDot(h.id)}<span class="hdot {app.hostDot(h.id)}" title={app.hostDot(h.id) === 'red' ? t('attention.ssh.dotGaveUp') : t('attention.ssh.dotDown')}><Icon name="unplug" size={10} /></span>{/if}</span>
                  <span class="sub">{sess.length ? sessionText(sess[0]) : ''}</span>
                </span>
              </button>
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <span class="hacts" oncontextmenu={(e) => actsCtx(e, () => quickMenuFor(h))}>
                {#each hostRowActions({ quick: true, remoteClaude: app.settings.remoteClaude }) as act (act)}
                  {#if act === 'shell'}
                    <button class="iconbtn hbtn" title={t('sidebar.ssh.act.shell')} aria-label={t('sidebar.ssh.act.shell')} onclick={() => app.open({ kind: 'host', id: h.id })}><Icon name="terminal" size={13} /></button>
                  {:else if act === 'save'}
                    <button class="iconbtn save" title={t('sidebar.ssh.saveTitle')} aria-label={t('sidebar.ssh.saveTitle')} onclick={() => saveQuick(h)}><Icon name="save" size={13} /></button>
                  {/if}
                {/each}
              </span>
            </div>
          </div>
        {/each}
      {/if}
      {#each hostView as f (f.name)}
        {#if f.name}
          {#if renamingFolder === f.name}
          <div class="fold renaming" style:margin-left="{f.depth * 12}px">
            <span class="chev" class:closed={f.collapsed}><Icon name="down" size={11} /></span>
            <input class="rn" value={f.name} aria-label={t('sidebar.ssh.folder.renameAria')} spellcheck="false" use:focusSelect
              onblur={(e) => finishFolderRename(f.name, e)} onkeydown={(e) => { if (e.key === 'Escape') folderRenameCancelled = true; renameKey(e); }} />
          </div>
          {:else}
          <button class="fold" data-folder={f.name} draggable={reorderable} title={f.depth ? `${f.name} · ${t('sidebar.ssh.folder.title')}` : t('sidebar.ssh.folder.title')} aria-expanded={!f.collapsed}
            style:margin-left="{f.depth * 12}px" style:width="calc(100% - 12px - {f.depth * 12}px)"
            class:drop-before={drag?.kind === 'folder' && drop?.mark === `f:${f.name}`}
            class:drop-into={drag?.kind === 'host' && drop?.mark === `f:${f.name}`} class:lifted={drag?.kind === 'folder' && drag.name === f.name}
            onclick={() => app.toggleHostFolder(f.name)} oncontextmenu={(e) => folderCtx(e, f.name, f.collapsed)} onkeydown={(e) => folderKey(e, f.name, f.collapsed)}
            ondragstart={(e) => folderDragStart(e, f.name)} ondragend={dragEnd} ondragover={(e) => overFolder(e, f.name)}>
            <span class="chev" class:closed={f.collapsed}><Icon name="down" size={11} /></span>
            <span class="fname">{f.label}</span>
            <span class="fcount" title={t('sidebar.ssh.folderCount', { n: f.total })}>{q && f.hosts.length !== f.total ? `${f.hosts.length}/${f.total}` : f.total}</span>
          </button>
          {/if}
        {:else if hasNamed}
          <!-- «No folder»: fixed header (does not collapse or move); used to drop hosts and to send a folder to the end -->
          <div class="fold none" class:drop-into={drag?.kind === 'host' && drop?.mark === 'f:'} class:drop-before={drag?.kind === 'folder' && drop?.mark === 'f:'}
            ondragover={(e) => overFolder(e, UNGROUPED)}>
            <span class="fname">{t('sidebar.ssh.folder.none')}</span><span class="fcount">{f.total}</span>
          </div>
        {/if}
        {#if !f.collapsed}
        <div class="foldbody" class:indent={!!f.name} style:margin-left={f.name ? `${8 + f.depth * 12}px` : undefined} class:lifted={drag?.kind === 'folder' && drag.name === f.name} transition:slide={{ duration: dur(150) }}>
        {#each f.hosts as h, i (h.id)}
          {@const sess = sessions[h.id] ?? []}
          {@const shown = sess.length > 0 && !foldedSessions[h.id]}
          <div class="item-wrap" animate:flip={{ duration: dur(160) }} in:fly={{ x: -10, duration: dur(150) }}
            class:drop-before={markOf(h.id) === 'before'} class:drop-after={markOf(h.id) === 'after'}
            ondragover={(e) => overHost(e, f.name, f.hosts, i)}>
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div class="hrow" class:hassess={sess.length > 0} onmouseleave={() => disarmDel(h.id)}>
            <button class="item" data-host={h.id} draggable="true" class:lifted={drag?.kind === 'host' && drag.id === h.id}
              ondragstart={(e) => hostDragStart(e, h)} ondragend={dragEnd}
              oncontextmenu={(e) => hostCtx(e, h)} onkeydown={(e) => hostKey(e, h)}
              onclick={(e) => hostClick(e, h)} title={app.clickOpensClaudeOn(h) ? t('sidebar.ssh.hostTitleClaude', { name: app.hostDefaultLabel(h) ?? t('sidebar.ssh.hostAuto') }) : t('sidebar.ssh.hostTitle')}>
              <span class="dot sq" style:background={h.color || 'var(--info)'}></span>
              <span class="txt">
                <span class="nrow"><span class="name">{h.name || h.host}</span>{#if flags}<HostFlag name={geoWants.hosts.get(h.id)?.name ?? null} />{/if}{#if app.hostDot(h.id)}<span class="hdot {app.hostDot(h.id)}" title={app.hostDot(h.id) === 'red' ? t('attention.ssh.dotGaveUp') : t('attention.ssh.dotDown')}><Icon name="unplug" size={10} /></span>{/if}</span>
                <span class="sub">{h.user ? h.user + '@' : ''}{h.host}{h.port ? ':' + h.port : ''}{h.tmux ? ' · tmux' : ''}</span> <!-- i18n-ignore -->
              </span>
            </button>
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <span class="hacts" class:arming={armedDel === h.id} oncontextmenu={(e) => actsCtx(e, () => hostMenuFor(h))}>
              {#each hostRowActions({ quick: false, remoteClaude: app.settings.remoteClaude }) as act (act)}
                {#if act === 'claude'}
                  {@const direct = app.clickOpensClaudeOn(h)}
                  <button class="iconbtn hbtn" title={direct ? t('sidebar.ssh.act.claude', { name: app.hostDefaultLabel(h) ?? t('sidebar.ssh.hostAuto') }) : t('sidebar.ssh.act.claudePick')}
                    aria-label={t('sidebar.ssh.act.claudeAria')} aria-haspopup={direct ? undefined : 'menu'}
                    onclick={(e) => claudeHere(e, h)} oncontextmenu={(e) => claudeCtx(e, h)} onkeydown={(e) => claudeKey(e, h)}><Icon name="plus" size={13} /></button>
                {:else if act === 'shell'}
                  <button class="iconbtn hbtn" title={t('sidebar.ssh.act.shell')} aria-label={t('sidebar.ssh.act.shell')} onclick={() => app.open({ kind: 'host', id: h.id })}><Icon name="terminal" size={13} /></button>
                {:else if act === 'edit'}
                  <button class="iconbtn hbtn" title={t('sidebar.ssh.editTitle')} aria-label={t('sidebar.ssh.editTitle')} onclick={() => editHost(h)}><Icon name="edit" size={13} /></button>
                {:else if act === 'remove'}
                  {@const can = rowCanRemove(sess.length)}
                  {@const label = armedDel === h.id ? t('sidebar.ssh.act.removeArmed', { name: h.name || h.host }) : t('sidebar.ssh.act.remove')}
                  <button class="iconbtn hbtn del" class:armed={armedDel === h.id} aria-disabled={!can} aria-label={label}
                    title={can ? label : t('sidebar.ssh.act.removeBusy', { n: sess.length })} aria-describedby={can ? undefined : `delwhy-${h.id}`}
                    onclick={(e) => removeHost(e, h)} onblur={() => disarmDel(h.id)}>
                    {#if armedDel === h.id}{t('sidebar.ssh.act.removeConfirm')}{:else}<Icon name="trash" size={13} />{/if}
                  </button>
                  {#if !can}<span id="delwhy-{h.id}" class="sronly">{t('sidebar.ssh.act.removeBusy', { n: sess.length })}</span>{/if}
                {/if}
              {/each}
              {#if sess.length}
                <button class="iconbtn sesstog" aria-expanded={shown} title={t('sidebar.ssh.session.toggle', { n: sess.length })} aria-label={t('sidebar.ssh.session.toggle', { n: sess.length })}
                  onclick={() => (foldedSessions[h.id] = !foldedSessions[h.id])}>
                  <span class="scount">{sess.length}</span><span class="chev" class:closed={!shown}><Icon name="down" size={11} /></span>
                </button>
              {/if}
            </span>
            </div>
            {#if shown}
              <div class="sessions" role="list" aria-label={t('sidebar.ssh.session.listAria', { host: h.name || h.host })} transition:slide={{ duration: dur(120) }}>
                {#each sess as r (r.paneId)}
                  <div class="srow" role="listitem">
                    <button class="sitem" class:cur={app.lookingId === r.paneId} onclick={() => app.focusPane(r.paneId)} title={t('sidebar.ssh.session.goTitle', { tab: displayName(r.tab) })}>
                      <span class="sdot {stateTone(r.state)}"></span>
                      <span class="sname">{r.title}</span>
                      <span class="sstate {stateTone(r.state)}">{sessionText(r)}</span>
                    </button>
                    <button class="iconbtn sclose" class:armed={armedClose === r.paneId}
                      title={r.kept ? t('pane.closeKeptTitle') : t('sidebar.background.closeTitle')} aria-label={r.kept ? t('pane.closeKeptTitle') : t('sidebar.background.closeTitle')}
                      onclick={() => closeSession(r)}>
                      {#if armedClose === r.paneId}{r.kept ? t('pane.closeKeptConfirm') : t('agents.closeConfirm')}{:else}<Icon name="x" size={12} />{/if}
                    </button>
                  </div>
                {/each}
              </div>
            {/if}
          </div>
        {/each}
        </div>
        {/if}
      {/each}
      {#if drag?.kind === 'folder' && drop?.mark === 'f:end'}<div class="endmark"></div>{/if}
      {#if drag?.kind === 'host' && hasNamed && !hostView.some((f) => !f.name)}
        <!-- while dragging: a spot to take a host out of its folder even if «No folder» is empty -->
        <div class="fold none" class:drop-into={drop?.mark === 'f:'} ondragover={(e) => overFolder(e, UNGROUPED)}>
          <span class="fname">{t('sidebar.ssh.folder.none')}</span><span class="fcount">0</span>
        </div>
      {/if}
      {#if cfgView.header === 'fold'}
        <button class="fold cfg" class:inert={!cfgView.canToggle} aria-expanded={cfgView.open} title={cfgView.canToggle ? t('sidebar.ssh.fromConfigFoldTitle') : t('sidebar.ssh.fromConfigFilterTitle')}
          onclick={() => { if (cfgView.canToggle) setCfgMode(toggleConfigHosts(cfgMode)); }} oncontextmenu={cfgCtx} onkeydown={cfgKey}>
          <span class="chev" class:closed={!cfgView.open}><Icon name="down" size={11} /></span>
          <span class="fname">{t('sidebar.ssh.fromConfigHead')}{#if cfgDot}<span class="hdot {cfgDot}" title={cfgDot === 'red' ? t('attention.ssh.dotGaveUp') : t('attention.ssh.dotDown')}><Icon name="unplug" size={10} /></span>{/if}</span>
          <span class="fcount">{q && cfgHosts.length !== app.sshConfig.length ? `${cfgHosts.length}/${app.sshConfig.length}` : app.sshConfig.length}</span>
        </button>
      {/if}
      {#if cfgView.open}
       <div class="foldbody" transition:slide={{ duration: dur(150) }}>
        {#each cfgHosts as h (h.alias)}
          <button class="item" data-cfg draggable="true" ondragstart={(e) => dragStart(e, { kind: 'sshconfig', alias: h.alias })}
            onclick={() => app.open({ kind: 'sshconfig', alias: h.alias })} title={t('sidebar.ssh.fromConfigTitle')}>
            <span class="dot sq" style:background="var(--faint)"></span>
            <span class="txt"><span class="nrow"><span class="name">{h.alias}</span>{#if flags}<HostFlag name={geoWants.cfg.get(h.alias)?.name ?? null} />{/if}{#if app.hostDot('cfg:' + h.alias)}<span class="hdot {app.hostDot('cfg:' + h.alias)}" title={app.hostDot('cfg:' + h.alias) === 'red' ? t('attention.ssh.dotGaveUp') : t('attention.ssh.dotDown')}><Icon name="unplug" size={10} /></span>{/if}</span><span class="sub">{h.user ? h.user + '@' : ''}{h.hostname ?? ''} · ssh config</span></span>
          </button>
        {/each}
       </div>
      {/if}
      {#if cfgView.empty}
        <div class="empty">{t('sidebar.ssh.empty')}</div>
      {/if}
      {#if cfgView.note}
        <div class="cfgnote">
          <span>{t('sidebar.ssh.configHidden', { n: cfgView.note })}</span>
          <button type="button" class="linkbtn" onclick={showCfg}>{t('sidebar.ssh.configShow')}</button>
        </div>
      {/if}
     </div>
    {/if}
{/snippet}

<!-- LOCAL -->
{#snippet secLocal()}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="sec" oncontextmenu={(e) => secCtx(e, 'local')}>
      <button class="sec-h" aria-expanded={!isFolded('local')} onclick={() => toggle('local')} onkeydown={(e) => secKey(e, 'local')}><span class="chev" class:closed={isFolded('local')}><Icon name="down" size={12} /></span> {t('sidebar.local.title')}</button>
    </div>
    {#if !isFolded('local')}
     <div class="collapse" transition:slide={{ duration: dur(180) }}>
      {#each shells as s (s.id)}
        <button class="item" draggable="true" ondragstart={(e) => dragStart(e, { kind: 'shell', id: s.id })} onclick={() => app.open({ kind: 'shell', id: s.id })} in:fly={{ x: -10, duration: dur(150) }}>
          <span class="ico"><Icon name="terminal" /></span>
          <span class="txt"><span class="name">{s.name}</span></span>
        </button>
      {/each}
     </div>
    {/if}
{/snippet}

<!-- BACKGROUND (only shown while a pane is parked: shownSections; never hidden or folded) -->
{#snippet secBackground()}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="sec" oncontextmenu={(e) => secCtx(e, 'background')}><span class="sec-h bg"><Icon name="layers" size={12} /> {t('sidebar.background.title', { n: parked.length })}</span></div>
      {#each parked as p (p.id)}
        <div class="item-wrap" in:fly={{ x: -10, duration: dur(150) }}>
          <button class="item" onclick={() => app.unpark(p.id)} title={t('sidebar.background.bringTitle')}>
            <span class="ico"><Icon name={p.icon} /></span>
            <span class="txt"><span class="name">{p.title}</span><span class="sub" class:donesub={!!app.unseen[p.id]}>{app.unseen[p.id] ? t('attention.pane.done') : app.live[p.id]?.state === 'exited' ? t('sidebar.background.exited') : t('sidebar.background.running')}</span></span>
          </button>
          <button class="iconbtn edit closebtn" class:armed={armedClose === p.id} title={t('sidebar.background.closeTitle')} aria-label={t('sidebar.background.closeTitle')} onclick={() => closeParked(p.id)}>
            {#if armedClose === p.id}{t('agents.closeConfirm')}{:else}<Icon name="x" size={13} />{/if}
          </button>
        </div>
      {/each}
    
{/snippet}

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<aside class="side" oncontextmenu={sideCtx}>
  <!-- Left end of the window's title bar (TopBar.svelte): its empty space, the logo and the name drag the window. -->
  <div class="brand" data-tauri-drag-region>
    <span class="brandlogo" data-tauri-drag-region><Logo size={24} /></span>
    <b data-tauri-drag-region>Orchestra</b>
    <span class="grow" data-tauri-drag-region></span>
    <button class="iconbtn" title={t('sidebar.paletteTitle')} onclick={() => (app.paletteOpen = true)}><Icon name="search" /></button>
    <button class="iconbtn" title={t('sidebar.settingsTitle')} onclick={() => (app.settingsOpen = true)}><Icon name="gear" /></button>
  </div>

  <div class="inputs">
    <input placeholder={t('sidebar.filterPlaceholder')} bind:value={app.filter} />
    <!-- Quick connect makes an unsaved host row in the SSH section: without that section it would have nowhere to show -->
    {#if !layout.hidden.includes('ssh')}<input placeholder={t('sidebar.connectPlaceholder')} bind:value={quick} onkeydown={submitQuick} />{/if}
  </div>

  <div class="scroll">
    <!-- NEEDS ATTENTION (only if some agent is waiting) -->
    <NeedsAttention />
    <!-- The sections, in the user's order (Settings → General → Sidebar sections) -->
    {#each shown as sec (sec)}
      {#if sec === 'agents'}{@render secAgents()}
      {:else if sec === 'accounts'}{@render secAccounts()}
      {:else if sec === 'ssh'}{@render secSsh()}
      {:else if sec === 'local'}{@render secLocal()}
      {:else}{@render secBackground()}{/if}
    {/each}
    {#if !shown.length && layout.hidden.length}
      <div class="allhidden">
        <span>{t('sidebar.layout.allHidden')}</span>
        <button type="button" class="btn" onclick={showHidden}>{t('ctx.side.showHidden', { n: layout.hidden.length })}</button>
        <button type="button" class="btn ghost" onclick={() => app.openSidebarLayout()}>{t('ctx.side.layout')}</button>
      </div>
    {/if}
  </div>
  <!-- Quota footer (optional, off by default): pinned under the scrolling list -->
  {#if layout.usageBox}<SidebarUsage />{/if}
</aside>

<style>
  /* min-height: 0 on the container and on the scrolling area: without it a flex child does not shrink below its content and the list
     gets cut instead of scrolling when there are many agents or subagents. */
  :global(html.glass) .side { background: var(--panel-g); }
  .side { background: var(--panel); border-right: 1px solid var(--border); display: flex; flex-direction: column; min-width: 0; min-height: 0; height: 100%; overflow: hidden; }
  .brand { display: flex; align-items: center; gap: 9px; padding: 11px 12px 8px; font-size: 14px; letter-spacing: 0.02em; }
  .brandlogo { display: grid; }
  /* A press on the drawing lands on its span (a drag region only counts direct hits, and SVG parts are not one). */
  .brandlogo :global(svg) { pointer-events: none; }
  .collapse { overflow: hidden; }
  /* The chevron rotates instead of changing icon. */
  .chev { display: inline-grid; transition: transform 0.18s ease; }
  .chev.closed { transform: rotate(-90deg); }
  .sec-h { cursor: pointer; transition: color 0.12s; }
  .sec-h:hover { color: var(--text); }
  .sec-h.bg, .sec-h.bg:hover { cursor: default; color: var(--muted); }
  .grow { flex: 1; }
  .inputs { display: grid; gap: 6px; padding: 4px 10px 8px; }
  .inputs input { font-size: 12px; padding: 5px 8px; transition: border-color 0.15s, box-shadow 0.15s; }
  .inputs input:focus { box-shadow: 0 0 0 3px var(--accent-soft); }
  .scroll { overflow-y: auto; overscroll-behavior: contain; flex: 1; min-height: 0; padding-bottom: 12px; }
  .sec { display: flex; align-items: center; justify-content: space-between; padding: 10px 10px 3px 12px; }
  .sec-h { display: flex; align-items: center; gap: 5px; color: var(--muted); font-size: 10.5px; letter-spacing: 0.08em; font-weight: 600; }
  .grp { padding: 7px 14px 2px; color: var(--faint); font-size: 10.5px; text-transform: uppercase; letter-spacing: 0.06em; }
  .item-wrap { position: relative; }
  .hrow { position: relative; }
  .sub.donesub { color: var(--ok); }
  .hrow.hassess .item { padding-right: 44px; }
  /* A host row's buttons, over the row's right end. The hover ones (Claude here, Shell, Edit, Delete) show on hover or keyboard
     focus, on an opaque strip so the text under them doesn't show through; the session count and a quick host's Save always.
     The row keeps its hover look while the pointer is on the strip. */
  .hacts { position: absolute; right: 6px; top: 1px; bottom: 1px; padding-right: 2px; display: flex; align-items: center; gap: 0; border-radius: 0 6px 6px 0; }
  .hacts .iconbtn { width: 20px; min-width: 20px; height: 22px; }
  .hacts .iconbtn.save { width: 24px; height: 24px; }
  .hacts .hbtn { opacity: 0; }
  .hrow:hover .hacts, .hrow:has(:focus-visible) .hacts { background: var(--raise); box-shadow: -10px 0 8px -4px var(--raise); }
  .hrow:hover .hbtn, .hrow:has(:focus-visible) .hbtn, .hbtn.armed { opacity: 1; }
  .hrow:hover > .item, .hrow:has(:focus-visible) > .item { background: var(--raise); }
  .hrow:hover > .item { transform: translateX(2px); }
  .hrow:hover > .item::before { transform: scaleY(1); }
  .hostlist.dragging .hrow:hover > .item { transform: none; }
  .hacts.arming .hbtn:not(.armed) { display: none; }
  .hbtn.del:hover { color: var(--bad); }
  .hbtn.del[aria-disabled='true'] { cursor: default; }
  .hbtn.del[aria-disabled='true']:hover { color: inherit; }
  .hrow:hover .hbtn.del[aria-disabled='true'], .hrow:has(:focus-visible) .hbtn.del[aria-disabled='true'] { opacity: 0.35; }
  .hacts .hbtn.armed { width: auto; background: var(--bad); color: #1a0a0b; font-weight: 600; font-size: 11px; padding: 0 6px; }
  .hostlist.dragging .hbtn { visibility: hidden; }
  .sronly { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  .hacts .sesstog { width: auto; display: inline-flex; align-items: center; gap: 2px; padding: 0 4px; min-width: 0; }
  .sesstog .scount { font-size: 10.5px; color: var(--muted); font-variant-numeric: tabular-nums; }
  .sessions { margin: 0 6px 3px 22px; border-left: 1px solid var(--border); }
  .srow { display: flex; align-items: center; gap: 2px; padding-left: 6px; }
  .sitem { flex: 1; min-width: 0; display: flex; align-items: center; gap: 7px; padding: 3px 6px; border-radius: 5px; text-align: left; font-size: 12px; }
  .sitem:hover { background: var(--raise); }
  .sitem.cur { background: var(--accent-soft); }
  .sname { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text); }
  .sstate { flex: none; max-width: 48%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 10.5px; color: var(--muted); }
  .sdot { flex: none; width: 7px; height: 7px; border-radius: 50%; background: var(--faint); }
  .sdot.bad { background: var(--bad); } .sstate.bad { color: var(--bad); }
  .sdot.warn { background: var(--warn); } .sstate.warn { color: var(--warn); }
  .sdot.accent { background: var(--accent); } .sstate.accent { color: var(--accent); }
  .sdot.ok { background: var(--ok); } .sstate.ok { color: var(--ok); }
  .sdot.info { background: var(--info); } .sstate.info { color: var(--info); }
  .sclose { flex: none; opacity: 0; min-width: 22px; padding: 0 4px; font-size: 11px; }
  .srow:hover .sclose, .sclose:focus-visible, .sclose.armed { opacity: 1; }
  .sclose:hover { color: var(--bad); }
  .sclose.armed { background: var(--bad); color: #1a0a0b; font-weight: 600; }
  .item-wrap .edit { position: absolute; right: 8px; top: 50%; transform: translateY(-50%); opacity: 0; }
  .item-wrap:hover .edit, .item-wrap .edit:focus-visible { opacity: 1; }
  .item-wrap .closebtn { min-width: 24px; padding: 0 5px; font-size: 11px; }
  .item-wrap .closebtn:hover { color: var(--bad); }
  .item-wrap .closebtn.armed { opacity: 1; background: var(--bad); color: #1a0a0b; font-weight: 600; }
  .item { position: relative; display: flex; align-items: center; gap: 9px; width: calc(100% - 12px); margin: 1px 6px; padding: 5px 8px; border-radius: 6px; text-align: left; transition: background 0.12s, transform 0.12s; }
  /* Small accent bar that grows from the center on hover. */
  .item::before { content: ''; position: absolute; left: 0; top: 18%; bottom: 18%; width: 3px; border-radius: 2px; background: var(--accent); transform: scaleY(0); transition: transform 0.16s ease; }
  .item:hover { background: var(--raise); transform: translateX(2px); }
  .item:hover::before { transform: scaleY(1); }
  .item:active { background: var(--accent-soft); transform: translateX(2px) scale(0.985); }
  .item.renaming::before { display: none; }
  .dot { transition: transform 0.15s; }
  .item:hover .dot { transform: scale(1.25); }
  @media (prefers-reduced-motion: reduce) {
    .chev, .item, .item::before, .dot, .chip { transition: none; }
    .item:hover, .item:active { transform: none; }
  }
  .dot { width: 9px; height: 9px; border-radius: 50%; flex: none; margin: 0 3px; }
  .dot.sq { border-radius: 3px; }
  .ico { color: var(--muted); display: grid; margin: 0 1px; }
  .txt { display: grid; min-width: 0; }
  .txt.wide { flex: 1; }
  .item.renaming:hover { background: none; }
  .rn { flex: 1; min-width: 0; font-size: 12.5px; padding: 3px 6px; }
  .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  /* SSH host name + flag + connection dot: the name shrinks (ellipsis) and the marks after it always stay visible. */
  .nrow { display: flex; align-items: center; min-width: 0; }
  .nrow .name { min-width: 0; }
  .nrow .hdot { flex: none; }
  /* SSH connection down in some pane of this host (amber = reconnecting, red = gave up). */
  .hdot { display: inline-grid; place-items: center; width: 15px; height: 15px; margin-left: 5px; border-radius: 50%; vertical-align: -3px; }
  .hdot.amber { color: var(--warn); background: color-mix(in srgb, var(--warn) 18%, transparent); }
  .hdot.red { color: var(--bad); background: color-mix(in srgb, var(--bad) 18%, transparent); }
  .sub { color: var(--muted); font-size: 11px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .empty { color: var(--muted); font-size: 12px; padding: 6px 14px; }
  .allhidden { display: grid; justify-items: start; gap: 8px; padding: 14px; color: var(--muted); font-size: 12px; }
  .sshbtns { display: inline-flex; gap: 2px; }
  .iconbtn.viewon { color: var(--accent); }
  .iconbtn.spin :global(svg) { animation: orch-acc-spin 0.9s linear infinite; }
  .iconbtn:disabled { cursor: default; }
  @keyframes orch-acc-spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .iconbtn.spin :global(svg) { animation: none; } }
  /* Provider filter chips: small pills, same size as .grp / .sub. */
  .chips { display: flex; flex-wrap: wrap; gap: 4px; padding: 3px 12px 5px; }
  .chip { display: inline-flex; align-items: center; gap: 5px; padding: 1px 8px; border-radius: 999px; border: 1px solid var(--border-strong); color: var(--muted); font-size: 10.5px; line-height: 1.6; transition: background 0.14s, color 0.14s, border-color 0.14s; }
  .chip:hover { color: var(--text); background: var(--raise); }
  .chip.on { color: var(--text); background: var(--accent-soft); border-color: var(--accent); }
  .chip .n { opacity: 0.65; font-variant-numeric: tabular-nums; }
  .chip:focus-visible, .iconbtn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  /* Host folders: header with chevron, name and counter; the body is slightly indented. */
  .fold { position: relative; display: flex; align-items: center; gap: 5px; width: calc(100% - 12px); margin: 3px 6px 0; padding: 4px 8px 3px 6px; border-radius: 5px;
    color: var(--faint); font-size: 10.5px; text-transform: uppercase; letter-spacing: 0.06em; text-align: left; transition: background 0.12s, color 0.12s; }
  button.fold { cursor: pointer; }
  button.fold:hover { color: var(--text); background: var(--raise); }
  .fold:focus-visible, .item:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
  .fold .chev { color: var(--faint); }
  .fname { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .fcount { font-variant-numeric: tabular-nums; font-size: 10px; letter-spacing: 0; padding: 0 6px; border-radius: 999px; background: var(--raise); color: var(--muted); }
  .fold.none { cursor: default; }
  .fold.cfg { text-transform: none; letter-spacing: 0.02em; }
  .fold.cfg.inert { cursor: default; }
  .cfgnote { display: flex; align-items: center; gap: 8px; padding: 4px 14px; color: var(--faint); font-size: 11px; }
  .cfgnote span { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .linkbtn { flex: none; color: var(--accent); font-size: 11px; padding: 1px 4px; border-radius: 4px; }
  .linkbtn:hover { background: var(--raise); }
  .linkbtn:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
  .fold.unsaved { gap: 6px; }
  .dot.quick { background: transparent; border: 1.5px dashed var(--muted); }
  .item-wrap .save { opacity: 1; color: var(--accent); }
  .fold.renaming { text-transform: none; letter-spacing: 0; }
  .foldbody.indent { margin-left: 8px; }
  /* Drop indicator: accent line between rows; the target folder is highlighted whole. */
  .item-wrap.drop-before::after, .item-wrap.drop-after::after, .fold.drop-before::after, .endmark {
    content: ''; position: absolute; left: 10px; right: 10px; height: 2px; border-radius: 2px; background: var(--accent); box-shadow: 0 0 0 2px var(--accent-soft); pointer-events: none; }
  .item-wrap.drop-before::after, .fold.drop-before::after { top: -2px; }
  .item-wrap.drop-after::after { bottom: -2px; }
  .endmark { position: relative; display: block; margin: 2px 0; }
  .fold.drop-into { background: var(--accent-soft); color: var(--text); box-shadow: inset 0 0 0 1px var(--accent); }
  .lifted { opacity: 0.45; }
  .hostlist.dragging .item:hover { transform: none; }
</style>
