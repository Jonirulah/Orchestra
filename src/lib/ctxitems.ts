// Which items each context menu carries. Pure: receives the actions already built (the store's) and returns the model.
// Tested with node --test; the component (ContextMenu.svelte) only paints.
import { ACCOUNT_COLORS, PRESETS, PROVIDERS, accountTitle, providerOf } from './model.ts';
import { kindOf } from './agentkinds.ts';
import type { Account, Provider } from './model.ts';
import { ACCOUNTS_SORTS, providerGroupLabel } from './accountview.ts';
import type { AccountsFilter, AccountsSort } from './accountview.ts';
import { HOSTS_SORTS } from './hostview.ts';
import type { HostsSort } from './hostview.ts';
import { sep, tidy } from './ctxmenu.ts';
import type { MenuItem } from './ctxmenu.ts';
import { t, tk } from './i18n.ts';
import type { ClaudeTarget } from './hostclaude.ts';

export interface AccountMenuCtx {
  account: Account;
  /** Claude: has a session (profile read from its folder). Codex / opencode: saved verdict. */
  signedIn: boolean;
  /** A session check is in progress (Codex / opencode only). */
  checking: boolean;
  openTerminal(): void;
  /** Claude: opens `claude` (/login is typed there). Codex / opencode: opens its sign-in. */
  signIn(): void;
  check(): void;
  rename(): void;
  /** Shortcut shown next to "Rename" (only where it exists: the sidebar has F2). */
  renameHint?: string;
  setColor(color: string): void;
  openFolder(): void;
  copyPath(): void;
  remove(): void;
  /** A usage-limit notice marked the account as limited: offers to clear that mark (e.g. it was wrong, or the plan changed). */
  clearLimit?: () => void;
}

/** An account's menu. Only offers what exists for its provider (Claude has no session check). */
export function accountMenu(c: AccountMenuCtx): MenuItem[] {
  // kinds: what an account's menu offers depends on its descriptor: who manages it (Claude profile) and whether it has
  // a command to check the session.
  const kind = kindOf(providerOf(c.account));
  const claude = kind.account.manager === 'claude';
  const items: MenuItem[] = [
    { id: 'open', label: t('ctx.account.newTerminal'), run: c.openTerminal },
    claude
      ? { id: 'signin', label: c.signedIn ? t('ctx.account.signInAgain') : t('ctx.account.signIn'), hint: '/login', run: c.signIn }
      : { id: 'signin', label: c.signedIn ? t('ctx.account.signInAgain') : t('ctx.account.signIn'), run: c.signIn },
  ];
  if (kind.sessionStatus) {
    items.push({ id: 'check', label: c.checking ? t('ctx.account.checking') : t('ctx.account.check'), disabled: c.checking, run: c.check });
  }
  if (c.clearLimit) items.push({ id: 'clearLimit', label: t('ctx.account.clearLimit'), run: c.clearLimit });
  items.push(
    sep('s1'),
    { id: 'rename', label: t('ctx.account.rename'), hint: c.renameHint, run: c.rename },
    {
      id: 'color',
      label: t('ctx.account.color'),
      swatch: c.account.color,
      children: ACCOUNT_COLORS.map((col, i) => ({
        id: `color:${col}`,
        label: tk(`ctx.color.${COLOR_KEYS[i] ?? 'other'}`),
        swatch: col,
        checked: col === c.account.color,
        run: () => c.setColor(col),
      })),
    },
    sep('s2'),
    { id: 'folder', label: t('ctx.account.openFolder'), run: c.openFolder },
    { id: 'copy', label: t('ctx.account.copyPath'), run: c.copyPath },
    sep('s3'),
    { id: 'remove', label: t('ctx.account.remove'), danger: true, confirm: t('ctx.confirm'), run: c.remove },
  );
  return tidy(items);
}

/** Names of the 8 ACCOUNT_COLORS colors, in the same order. */
export const COLOR_KEYS = ['amber', 'blue', 'green', 'purple', 'red', 'cyan', 'orange', 'pink'] as const;

export interface BgMenuCtx {
  accounts: Account[];
  /** There is some local terminal to launch "New terminal here". */
  hasShell: boolean;
  cols: number;
  rows: number;
  /** Current layout as gridlayout.ts `layoutIdOf` gives it ('auto', '1+2' or 'CxR'). */
  layoutId: string;
  newTerminal(): void;
  newSsh(): void;
  newClaudeAuto(): void;
  hasClaude: boolean;
  openAccount(a: Account): void;
  setLayout(cols: number, rows: number): void;
  /** Automatic or "1+2" (gridlayout.ts). */
  setLayoutId(id: 'auto' | '1+2'): void;
  equalize(): void;
}

/** Menu of the grid background (empty cell or gap between panes). Seven choosable rows at most. */
export function backgroundMenu(c: BgMenuCtx): MenuItem[] {
  const items: MenuItem[] = [
    { id: 'term', label: t('ctx.bg.newTerminal'), disabled: !c.hasShell, run: c.newTerminal },
    { id: 'ssh', label: t('ctx.bg.newSsh'), run: c.newSsh },
    { id: 'claude', label: t('ctx.bg.newClaude'), disabled: !c.hasClaude, run: c.newClaudeAuto },
    {
      id: 'accounts',
      label: t('ctx.bg.withAccount'),
      disabled: !c.accounts.length,
      children: c.accounts.map((a) => ({
        id: `acc:${a.id}`,
        label: accountTitle(a),
        swatch: a.color,
        run: () => c.openAccount(a),
      })),
    },
    sep('s1'),
    {
      id: 'layout',
      label: c.layoutId === 'auto' ? t('ctx.bg.layoutAuto') : c.layoutId === '1+2' ? t('ctx.bg.layoutOneTwo') : t('ctx.bg.layout', { cols: c.cols, rows: c.rows }),
      children: [
        { id: 'layout:auto', label: t('ctx.bg.auto'), checked: c.layoutId === 'auto', run: () => c.setLayoutId('auto') },
        { id: 'layout:1+2', label: t('ctx.bg.oneTwo'), checked: c.layoutId === '1+2', run: () => c.setLayoutId('1+2') },
        ...PRESETS.map((p) => ({
          id: `layout:${p.id}`,
          label: p.label,
          checked: c.layoutId === p.id,
          run: () => c.setLayout(p.cols, p.rows),
        })),
      ],
    },
    { id: 'equalize', label: t('ctx.bg.equalize'), run: c.equalize },
  ];
  return tidy(items);
}

export interface PaneMenuCtx {
  /** Every open tab, in order (the pane's own one included: it is left out of the list). */
  tabs: readonly { id: string; name: string }[];
  /** The tab the pane is in. */
  currentId: string;
  moveTo(tabId: string): void;
  moveToNew(): void;
}

/** Most tabs listed under "Move to workspace" (the rest are reached by moving to a new one or with the tab bar). */
export const PANE_MENU_TABS = 12;

/** Menu of a pane's header (right click): "Move to workspace ▸" with the other tabs and a new one. The terminal keeps running. */
export function paneMenu(c: PaneMenuCtx): MenuItem[] {
  const others = c.tabs.filter((tb) => tb.id !== c.currentId).slice(0, PANE_MENU_TABS);
  return tidy([
    {
      id: 'moveToTab',
      label: t('pane.menu.moveToTab'),
      children: [
        ...others.map((tb): MenuItem => ({ id: `tab:${tb.id}`, label: tb.name, run: () => c.moveTo(tb.id) })),
        ...(others.length ? [sep('s1')] : []),
        { id: 'tab:new', label: t('pane.menu.newTab'), run: c.moveToNew },
      ],
    },
  ]);
}

export interface SidebarMenuCtx {
  addAccount(): void;
  newHost(): void;
  importable: number;
  importHosts(): void;
  settings(): void;
  /** Settings → General, at the sidebar layout card. */
  layout?: () => void;
  /** Sections the user hid: with any, "Show hidden sections" brings them all back. */
  hiddenCount?: number;
  showHidden?: () => void;
}

/** Menu of the sidebar background (where there is no row). */
export function sidebarMenu(c: SidebarMenuCtx): MenuItem[] {
  return tidy([
    { id: 'addAccount', label: t('ctx.side.addAccount'), run: c.addAccount },
    { id: 'newHost', label: t('ctx.side.newHost'), run: c.newHost },
    { id: 'import', label: c.importable ? t('ctx.side.importCount', { n: c.importable }) : t('ctx.side.import'), disabled: !c.importable, run: c.importHosts },
    sep('s1'),
    ...(c.hiddenCount && c.showHidden ? [{ id: 'showHidden', label: t('ctx.side.showHidden', { n: c.hiddenCount }), run: c.showHidden }] : []),
    ...(c.layout ? [{ id: 'layout', label: t('ctx.side.layout'), run: c.layout }] : []),
    { id: 'settings', label: t('ctx.side.settings'), hint: 'Ctrl+,', run: c.settings },
  ]);
}

export interface SectionMenuCtx {
  /** Can fold (Background can't). */
  collapsible: boolean;
  collapsed: boolean;
  /** Can be hidden (Background can't: it is the only list of parked panes). */
  hideable: boolean;
  canUp: boolean;
  canDown: boolean;
  toggle(): void;
  up(): void;
  down(): void;
  hide(): void;
  layout(): void;
}

/** Right click on a sidebar section header: fold, move, hide, and the layout settings. */
export function sectionMenu(c: SectionMenuCtx): MenuItem[] {
  return tidy([
    ...(c.collapsible ? [{ id: 'toggle', label: c.collapsed ? t('ctx.section.expand') : t('ctx.section.collapse'), run: c.toggle }] : []),
    { id: 'up', label: t('ctx.section.up'), disabled: !c.canUp, run: c.up },
    { id: 'down', label: t('ctx.section.down'), disabled: !c.canDown, run: c.down },
    ...(c.hideable ? [{ id: 'hide', label: t('ctx.section.hide'), run: c.hide }] : []),
    sep('s1'),
    { id: 'layout', label: t('ctx.side.layout'), run: c.layout },
  ]);
}

export interface AccountsViewMenuCtx {
  /** EFFECTIVE filter (already with `effectiveFilter`), so the mark matches what is shown. */
  filter: AccountsFilter;
  sort: AccountsSort;
  group: boolean;
  /** Accounts per provider: with no accounts, that "Show" option can't be chosen. */
  counts: Record<Provider, number>;
  setSort(s: AccountsSort): void;
  setGroup(on: boolean): void;
  setFilter(f: AccountsFilter): void;
}

/** Menu of the Accounts section's sort/group button: "Sort by" (submenu), "Group by provider" and "Show: …". */
export function accountsViewMenu(c: AccountsViewMenuCtx): MenuItem[] {
  // kinds: one "Show" entry per agent kind that is offered (the stable ones, plus an experimental one once it has accounts).
  const provs: Provider[] = PROVIDERS.filter((p) => kindOf(p).status === 'stable' || (c.counts[p] ?? 0) > 0);
  return tidy([
    {
      id: 'sort',
      label: t('ctx.accountsView.sortBy'),
      children: ACCOUNTS_SORTS.map((s) => ({ id: `sort:${s}`, label: tk(`ctx.accountsView.sort.${s}`), checked: c.sort === s, run: () => c.setSort(s) })),
    },
    sep('s1'),
    { id: 'group', label: t('ctx.accountsView.group'), checked: c.group, run: () => c.setGroup(!c.group) },
    sep('s2'),
    { id: 'show:all', label: t('ctx.accountsView.show', { name: t('ctx.accountsView.all') }), checked: c.filter === 'all', run: () => c.setFilter('all') },
    ...provs.map((p): MenuItem => ({
      id: `show:${p}`,
      label: t('ctx.accountsView.show', { name: providerGroupLabel(p) }),
      checked: c.filter === p,
      disabled: !c.counts[p],
      run: () => c.setFilter(p),
    })),
  ]);
}

// ---------- SSH hosts: header menu, folder menu and host menu (order and folders in hostview.ts) ----------

export interface HostsViewMenuCtx {
  sort: HostsSort;
  /** Hosts in ~/.ssh/config (0 = "Import from ~/.ssh/config" disabled). */
  configHosts: number;
  hostCount: number;
  /** Hosts from ~/.ssh/config are listed (shown or folded; false = hidden). */
  configShown: boolean;
  /** Shows or hides them (the `sshConfigView` setting). */
  toggleConfig(): void;
  setSort(s: HostsSort): void;
  newFolder(): void;
  /** Opens the ~/.ssh/config import dialog. */
  importConfig(): void;
  /** Opens the hosts-file import dialog. */
  importFile(): void;
  exportHosts(): void;
}

/** Menu of the SSH header button: "Sort by" (submenu), "New folder", import and export. */
export function hostsViewMenu(c: HostsViewMenuCtx): MenuItem[] {
  return tidy([
    {
      id: 'sort',
      label: t('ctx.hostsView.sortBy'),
      children: HOSTS_SORTS.map((s) => ({ id: `sort:${s}`, label: tk(`ctx.hostsView.sort.${s}`), checked: c.sort === s, run: () => c.setSort(s) })),
    },
    { id: 'newFolder', label: t('ctx.hostsView.newFolder'), run: c.newFolder },
    // Stays offered with no config hosts while they are hidden, so the setting can always be turned back.
    ...(c.configHosts || !c.configShown ? [{ id: 'showConfig', label: t('ctx.hostsView.showConfig'), checked: c.configShown, run: c.toggleConfig }] : []),
    sep('s1'),
    { id: 'import', label: t('sidebar.ssh.importConfig'), disabled: !c.configHosts, run: c.importConfig },
    { id: 'importFile', label: t('sidebar.ssh.importFile'), run: c.importFile },
    { id: 'export', label: t('sidebar.ssh.export'), disabled: !c.hostCount, run: c.exportHosts },
  ]);
}

export interface ConfigHostsMenuCtx {
  collapsed: boolean;
  /** Folding is offered (not while the sidebar filter has text: everything shows open then). */
  canToggle: boolean;
  toggle(): void;
  hide(): void;
}

/** Right click (or menu key) on the "From ~/.ssh/config" header: fold or unfold, or hide them (the SSH menu shows them again). */
export function configHostsMenu(c: ConfigHostsMenuCtx): MenuItem[] {
  return tidy([
    ...(c.canToggle ? [{ id: 'toggle', label: c.collapsed ? t('ctx.hostFolder.expand') : t('ctx.hostFolder.collapse'), run: c.toggle }] : []),
    { id: 'hide', label: t('ctx.configHosts.hide'), run: c.hide },
  ]);
}

export interface HostFolderMenuCtx {
  collapsed: boolean;
  canUp: boolean;
  canDown: boolean;
  toggle(): void;
  rename(): void;
  up(): void;
  down(): void;
  newFolder(): void;
  /** A new folder inside this one. */
  newSubfolder(): void;
  remove(): void;
}

/** Right click on a host folder. Deleting the folder never deletes hosts: they move to "no folder". */
export function hostFolderMenu(c: HostFolderMenuCtx): MenuItem[] {
  return tidy([
    { id: 'toggle', label: c.collapsed ? t('ctx.hostFolder.expand') : t('ctx.hostFolder.collapse'), run: c.toggle },
    { id: 'rename', label: t('ctx.hostFolder.rename'), hint: 'F2', run: c.rename },
    sep('s1'),
    { id: 'up', label: t('ctx.host.moveUp'), hint: 'Alt+↑', disabled: !c.canUp, run: c.up },
    { id: 'down', label: t('ctx.host.moveDown'), hint: 'Alt+↓', disabled: !c.canDown, run: c.down },
    sep('s2'),
    { id: 'new', label: t('ctx.hostsView.newFolder'), run: c.newFolder },
    { id: 'newSub', label: t('ctx.hostFolder.newSub'), run: c.newSubfolder },
    { id: 'remove', label: t('ctx.hostFolder.remove'), danger: true, confirm: t('ctx.hostFolder.removeConfirm'), run: c.remove },
  ]);
}

export interface HostMenuCtx {
  /** "Browse files" (SFTP). Without it, it doesn't show. */
  files?: () => void;
  /** "Forward a port…" (SSH tunnel). Without it, it doesn't show. */
  forward?: () => void;
  /** "Open Claude here" (remote Claude, opt-in). Without it, it doesn't show. */
  claude?: RemoteClaudeMenu;
  /** "Kept-alive sessions…": Orchestra's tmux sessions on the server (plan F3.4). Without it, it doesn't show. */
  kept?: () => void;
  /** A plain click on the host opens Claude: "Connect" says it is the shell and that Shift+click does it. */
  clickClaude?: boolean;
  /** Current folder ('' = no folder). */
  folder: string;
  /** Named folders, in the order they're shown. */
  folders: readonly string[];
  canUp: boolean;
  canDown: boolean;
  connect(): void;
  edit(): void;
  up(): void;
  down(): void;
  moveTo(folder: string): void;
  /** Creates a folder and puts the host in it. */
  moveToNew(): void;
  /** Panes open on the host (hostsessions.ts `hostPaneCount`): with any, "Delete" is disabled and says why. */
  openSessions?: number;
  remove(): void;
}

/** What "Open Claude here" offers on a host. */
export interface RemoteClaudeMenu {
  /** Accounts that hold a token, in the usual order. `limit`: text shown when it is limited or exhausted ("until Mon 14:30"). */
  accounts: readonly { id: string; name: string; sshOnly?: boolean; login?: boolean; limit?: string }[];
  /** Account tags with at least one member that holds a token (the others could not open anything here). */
  tags: readonly { id: string; name: string }[];
  /** The account policy is not manual: "Automatic" is offered. */
  auto: boolean;
  /** The host's own default (a tag's or account's name), when it has one: offered first, it is what a click opens. */
  hostDefault?: string;
  keepAlive: boolean;
  /** `null` = the host's default. */
  open(target: ClaudeTarget | null, keepAlive: boolean): void;
  /** "Open Codex here" / "Open opencode here" (plan F6.2). */
  openAgent?(agent: 'codex' | 'opencode', keepAlive: boolean): void;
  /** "Folder, name and arguments…": the dialog that asks for them (and the account) before opening. */
  dialog?(keepAlive: boolean): void;
}

/** The choices of "Open Claude here": the host's default, automatic (policy), each tag, then each account holding a token.
 *  `keep`: the "kept alive" variant. Also what a click shows when it has to ask (automatic under the manual policy). */
export function remoteClaudeChoices(c: RemoteClaudeMenu, keep: boolean): MenuItem[] {
  const id = keep ? 'claudeKeep' : 'claude';
  const limitHint = (a: RemoteClaudeMenu['accounts'][number]): string | undefined =>
    [a.limit, a.login ? t('remote.login.menuHint') : a.sshOnly ? t('ctx.host.sshOnlyHint') : undefined].filter(Boolean).join(' · ') || undefined;
  return tidy([
    ...(c.dialog ? [{ id: `${id}:options`, label: t('remote.session.ctx.options'), run: () => c.dialog?.(keep) }, sep(`${id}so`)] : []),
    ...(c.hostDefault ? [{ id: `${id}:default`, label: t('ctx.host.openClaudeDefault', { name: c.hostDefault }), run: () => c.open(null, keep) }] : []),
    ...(c.auto ? [{ id: `${id}:auto`, label: t('ctx.host.openClaudeAuto'), run: () => c.open({ kind: 'auto' }, keep) }] : []),
    sep(`${id}s0`),
    // A tag picks among its members that hold a token, with its own queue and policy.
    ...c.tags.map((tg): MenuItem => ({ id: `${id}:tag:${tg.id}`, label: t('ctx.host.openClaudeTag', { tag: tg.name }), run: () => c.open({ kind: 'tag', id: tg.id }, keep) })),
    sep(`${id}s1`),
    // An account that exists only as a token (no folder on this computer) says so; a limited one says until when.
    ...c.accounts.map((a): MenuItem => ({ id: `${id}:${a.id}`, label: a.name, hint: limitHint(a), run: () => c.open({ kind: 'account', id: a.id }, keep) })),
    sep(`${id}s2`),
    // The `claude` already signed in on the server: no token is sent (still kept alive, resumed and restored).
    { id: `${id}:server`, label: t('remote.session.serverLogin'), hint: t('remote.session.serverLoginHint'), run: () => c.open({ kind: 'server' }, keep) },
    ...(c.openAgent ? [sep(`${id}sa`),
      { id: `${id}:codex`, label: t('remote.agent.openCodex'), hint: t('remote.agent.ownLoginHint'), run: () => c.openAgent?.('codex', keep) },
      { id: `${id}:opencode`, label: t('remote.agent.openOpencode'), hint: t('remote.agent.ownLoginHint'), run: () => c.openAgent?.('opencode', keep) }] : []),
  ]);
}

/** "Open Claude here" with its choices. With no account holding a token, the server's own login is still there. */
function remoteClaudeItem(c: RemoteClaudeMenu, keep: boolean): MenuItem {
  const id = keep ? 'claudeKeep' : 'claude';
  const label = keep ? t('ctx.host.openClaudeKeep') : t('ctx.host.openClaude');
  return { id, label, ...(c.accounts.length ? {} : { hint: t('ctx.host.openClaudeNoToken') }), children: remoteClaudeChoices(c, keep) };
}

/** Right click (or menu key) on a saved host. */
export function hostMenu(c: HostMenuCtx): MenuItem[] {
  return tidy([
    c.clickClaude
      ? { id: 'connect', label: t('ctx.host.connectShell'), hint: t('ctx.host.connectShellHint'), run: c.connect }
      : { id: 'connect', label: t('ctx.host.connect'), run: c.connect },
    ...(c.files ? [{ id: 'files', label: t('files.explore'), run: c.files }] : []),
    ...(c.forward ? [{ id: 'forward', label: t('ports.ctx.forward'), run: c.forward }] : []),
    ...(c.claude ? [remoteClaudeItem(c.claude, false)] : []),
    ...(c.claude?.keepAlive ? [remoteClaudeItem(c.claude, true)] : []),
    ...(c.kept ? [{ id: 'kept', label: t('lifecycle.kept.menu'), run: c.kept }] : []),
    { id: 'edit', label: t('ctx.host.edit'), run: c.edit },
    sep('s1'),
    { id: 'up', label: t('ctx.host.moveUp'), hint: 'Alt+↑', disabled: !c.canUp, run: c.up },
    { id: 'down', label: t('ctx.host.moveDown'), hint: 'Alt+↓', disabled: !c.canDown, run: c.down },
    {
      id: 'moveTo',
      label: t('ctx.host.moveTo'),
      children: [
        ...c.folders.map((f): MenuItem => ({ id: `to:${f}`, label: f, checked: c.folder === f, run: () => c.moveTo(f) })),
        { id: 'to:', label: t('sidebar.ssh.folder.none'), checked: c.folder === '', run: () => c.moveTo('') },
        sep('ts'),
        { id: 'toNew', label: t('ctx.host.moveToNew'), run: c.moveToNew },
      ],
    },
    sep('s2'),
    c.openSessions
      ? { id: 'remove', label: t('ctx.host.remove'), danger: true, disabled: true, hint: t('sidebar.ssh.act.removeBusy', { n: c.openSessions }) }
      : { id: 'remove', label: t('ctx.host.remove'), danger: true, confirm: t('ctx.confirm'), run: c.remove },
  ]);
}

export interface UnsavedHostMenuCtx {
  connect(): void;
  files(): void;
  forward(): void;
  /** Opens the host dialog: saving it there makes it a saved host. */
  save(): void;
}

/** Right click on an unsaved quick connection (quickhost.ts): no folders, order, remote Claude or delete (it goes away with
 *  its last pane). */
export function unsavedHostMenu(c: UnsavedHostMenuCtx): MenuItem[] {
  return tidy([
    { id: 'connect', label: t('ctx.host.connect'), run: c.connect },
    { id: 'files', label: t('files.explore'), run: c.files },
    { id: 'forward', label: t('ports.ctx.forward'), run: c.forward },
    sep('s1'),
    { id: 'save', label: t('ctx.host.save'), run: c.save },
  ]);
}
