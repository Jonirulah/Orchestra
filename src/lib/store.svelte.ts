import * as be from './backend.ts';
import * as T from './terminals.ts';
import { SaveQueue } from './persistence.ts';
import { classifyState, errorText, type StateProblem } from './statefile.ts';
import { decidePaste, pasteTarget } from './imagepaste.ts';
import { runDrop, runImagePaste } from './imagepasterun.ts';
import type { DropIO, PasteIO } from './imagepasterun.ts';
import { addDrop, cleanupJobs, dropDest, dropXferId } from './dropupload.ts';
import type { DropResult, PaneDrops } from './dropupload.ts';
import { isQuickId, pruneQuick, quickHostFor, withoutQuickRefs } from './quickhost.ts';
import { cleanFolderPath } from './folderpath.ts';
import { changesHost, updatedHost } from './hostimport.ts';
import type { ImportRow } from './hostimport.ts';
import { errorKey } from './sftp.ts';
import { dropPrompt, enqueue, parsePromptReq, rejectedId, saveOffer, destKeyOf, stillSaveable, SAVE_WAIT_MS } from './sshprompt.ts';
import type { PendingSave, SshPromptReq } from './sshprompt.ts';
import { sftpCancel } from './sftpbackend.ts';
import { classifyInput, compactKey, decideCompact, nextDraft, parseDevOverride, pushLog } from './autocompact.ts';
import { freshWatch, LIMIT_COOLDOWN_MS, limitLines, limitUntilSec, nextAccountInTag, withLimitNotice, nextAccountOnLimit, pruneLimited, watchLaunch, watchScan, watchSubmit } from './autorotate.ts';
import type { RotationChoice } from './autorotate.ts';
import { limitState, limitText, normalizeLimits } from './acclimits.ts';
import type { RemoteClaudeMenu } from './ctxitems.ts';
import type { LimitState } from './acclimits.ts';
import { clickOpensClaude, resolveRemote, targetOf } from './hostclaude.ts';
import type { ClaudeTarget } from './hostclaude.ts';
import { pruneHostDefaults } from './backup.ts';
import type { LimitWatch } from './autorotate.ts';
import type { CompactLogEntry, DevOverride, DraftState } from './autocompact.ts';
import {
  ACCOUNT_COLORS, accountDir, accountTitle, claudeSpec, codexSpec, emptyHost, equalTracks, movePaneToCell, neighbor,
  newWorkspace, placePane, reflow, removePane, resizeTracks, slug, sshAliasArgs,
  swapPanes, uid, restorableSpec,
  exportHosts, hostSecretKey, normalizeHost, sshInstallKeySpec, sshSpec,
  hostKeyAction, normalizeAccounts, providerOf, providerSpec,
  isSessionId, resumeCandidate, restoreSpecFor, sessionForSave, stripResume, trackSession, mcpLoginSpec, duplicateResumeLosers, withResume } from './model.ts';
import type { Account, Dir, HeldReason, Host, Pane, PaneSpec, Provider, Workspace } from './model.ts';
import { HELD_REASONS } from './model.ts';
import { claudeAccountName, displayName, hostKeyBlockedMsg } from './model.ts';
import { freeCell, occupancy } from './model.ts';
import { applyLayout, currentShape, fitAuto, newTabLayout, normalizeLayout } from './gridlayout.ts';
import { moveItem, tabShortcut } from './tabs.ts';
import { closeImpact, closeKeyAction, closeNeedsAsk, closeStep, isArmed } from './closepane.ts';
import type { CloseArm } from './closepane.ts';
import type { CloseImpact } from './tabs.ts';
import { agentKind, defaultDirOf, kindOf } from './agentkinds.ts'; // kinds: per-agent facts come from the descriptors
import { exhausted, fmtDuration, fmtWhen, nextAlert, pickAccount } from './policy.ts';
import type { AccountPolicy, AlertState, Quota } from './policy.ts';
import * as TG from './acctags.ts';
import type { AccountTag, TagError, TagPolicy } from './acctags.ts';
import { buildMcpSnapshot } from './mcpsync.ts';
import { agentName, cleanListing, pickAgentSession } from './remoteagents.ts';
import { cleanAgentArgs } from './agentargs.ts';
import type { RemoteAgentKind } from './remotelaunch.ts';
import { SERVER_LOGIN, autoRemoteAccounts, cleanPaneName, cleanRemote, hostLogin, isRemoteSessionId, isServerLogin, launchableAccount, loginLost, markAtLaunch, markFromReport, newSessionId, nextRemoteSession, remoteAccountById, remoteAccounts, remoteClaudeSpec, remoteDirOf, tokenAccounts, tokenKey, validRemoteDir, validToken } from './remotelaunch.ts';
import type { RemoteClaudePane, RemoteClaudeSpawn } from './remotelaunch.ts';
import { cleanClaudeArgs } from './claudeargs.ts';
import { asksBeforeNew, followBar } from './remotefollow.ts';
import { cleanName, freeId, isSshOnly, normalizeSshOnly, SSH_ONLY_LIMITS } from './sshonly.ts';
import { pruneSameAs, quotaGroup, quotaGroups, relinkWithout, sameSubscription, shareMarks, shareQuota } from './subgroups.ts';
import { barPeak, groupScope, keptMateIdle, keptShouldCheck, keptSubmit, keptTitle, keptWaitMore, keptWatchFresh, moveStep, panesToMove, remoteBusy, remoteIdle, rotateScope, sameTurn, scopeAllows, SETTLE_MS, sharedAccount, titleGlyphState } from './remoterotate.ts';
import type { GroupScope, TurnMark } from './remoterotate.ts';
import type { KeptWatch } from './remoterotate.ts';
import type { RemoteAccount, SshOnlyAccount } from './sshonly.ts';
import { isTmuxName, liveAccountFor, newTmuxName } from './tmuxaccount.ts';
import { addUnresolved, endedOk, normalizeUnresolved, pruneHosts, removeUnresolved, type EndOutcome, type UnresolvedKept } from './keptpending.ts';
import { HIBERNATE_TICK_MS, LIVE_TRIAL_MS, canMakeLive, cleanSleep, shouldHibernate } from './lifecycle.ts';
import type { Sleep } from './lifecycle.ts';
import { claudeName, cleanUserName, folderName, titleToName } from './panename.ts';
import { cleanConversations, cleanKeptSessions, keptOwnerOf } from './conversations.ts';
import { liveKeys } from './solive.ts';
import { AGY_MIN_GAP_MS, STATUS_MIN_GAP_MS, agyAccountsToAdd, checkable, shouldRefresh, toProviderEntry } from './providers.ts';
import type { ProviderEntry } from './providers.ts';
import { applyPass, clampIntervalMin, queryTargets } from './usageQuery.ts';
import type { QueryEntry, UsageResult } from './usageQuery.ts';
import { DEFAULTS, TERMINAL_KEYS, clampSettings, settingPatch, fontStack, hexAlpha, resetSection } from './settings.ts';
import { cleanSidebarLayout } from './sidebarlayout.ts';
import type { SidebarLayout } from './sidebarlayout.ts';
import type { SectionId, Settings, WindowEffect } from './settings.ts';
import { glassAlpha, windowLook } from './glass.ts';
import { showWindowControls } from './titlebar.ts';
import { cleanOverride } from './statusbar.ts';
import { playSound } from './sounds.ts';
import type { ItemId } from './statusbar.ts';
import { hostPaneCount, hostPanesIn } from './hostsessions.ts';
import * as NS from './newsession.ts';
import { canDeleteHost } from './hostrow.ts';
import { DEFAULT_THEME, MAX_CUSTOM_THEMES, hasTheme, resolveTheme } from './themes.ts';
import type { ThemeDef } from './themes.ts';
import { sanitizeCustomThemes, sanitizeName, withUniqueIds } from './themeimport.ts';
import { getLocale, resolveLanguage, setLocale, t } from './i18n.ts';
import { cleanDismissed, dismissedFromState } from './consumption.ts';
import { FOLLOW_SLUG, claudeThemeFiles } from './claudetheme.ts';
import { isClaudePane, mdPalette } from './mdcolor.ts';
import type { MdPalette } from './mdcolor.ts';
import { cleanEnvRows, remoteEnv, setCodeMode, spawnEnv } from './agentenv.ts';
import { isClaudeLaunch, launchArgs, setSubagents, type SubagentEnv } from './claudelaunch.ts';
import { PANE_ENV, cleanLevel, levelOf, siAvailable, siConfig, siExperimental, siLine, siMenu, withSiSettings, type SiLevel, type SiLineView, type SiSource } from './simode.ts';
import { codexHookedPane, codexHooksMissing, codexHooksProblem, codexHooksSource, codexOffMenu, codexPane, withCodexHooks, type CodexHooksInfo } from './codexhooks.ts'; // codex-x
import * as cxbe from './codexhooksbe.ts'; // codex-x
import type { MenuItem } from './ctxmenu.ts';
// agents-x (agy-x): Orchestra's hooks for Antigravity (opt-in plugin per account)
import { agyAccountOf, agyHookedPane, agyHooksSource, agyInstalled, agyMenu, agyPaneEnv, type AgyHooksInfo, type AgyHooksStatus } from './agyhooks.ts';
import * as agybe from './agyhooksbe.ts';
import type { EnvRow } from './agentenv.ts';
import { SshConn } from './sshconn.ts';
import type { ConnState } from './sshconn.ts';
import { dotOf, separatorText, sshLook, veiled, worstDot } from './sshdrop.ts';
import type { SshLook } from './sshdrop.ts';
import { alertPlan, flashAction, lookedAt, loudest, nextWaiting, notifyDue, paneOrder, sameMarks, scanAttention, trackWaiting } from './attention.ts';
import type { SeenStatus } from './attention.ts';
import type { BackupState } from './backup.ts';
import * as SW from './savedws.ts';
import type { ClosedTab, SavedPane, SavedWorkspace } from './savedws.ts';
import * as HV from './hostview.ts';
import { RemoteClaudeHub, claudeStatusHost, mergeQuota } from './remoteclaudehub.ts';
import { cleanCard, parseClaudeBar } from './remoteclaude.ts';
import { uploadDest } from './imagepaste.ts';
import { afterFailedLaunch, restartStillWanted, type PreLaunch } from './panelaunch.ts';
import type { UploadDest } from './imagepaste.ts';
import { byPane, treeQuiet, type PaneUse, type TreeReading } from './paneres.ts';
import { safetyCopyJson } from './safetycopy.ts';
import { ExitGuards, exitStep } from './exitguard.ts';
import type { ExitReason } from './exitguard.ts';
import { createWithSecret, deleteTokenFor, verifyTokenFlags } from './vaultops.ts';
import type { DeleteOutcome } from './vaultops.ts';
import { applyDrops, destinationKey, hostEditDrops, lostGrants, sameDestination } from './hostgrants.ts';
import type { HostDrops } from './hostgrants.ts';

export type { Settings };

export interface LiveInfo {
  state: 'starting' | 'running' | 'exited';
  code?: number;
  title?: string;
  bell?: number;
  /** The process has already written something (until then an SSH pane shows "connecting…"). */
  output?: boolean;
  /** When the process was launched (ms), for the SSH pane's "still trying…". */
  startedAt?: number;
  /** When the first process output arrived (ms): marks the start of an "established" SSH session (automatic reconnection). */
  firstOutputAt?: number;
  /** Current folder reported by the pane's shell (OSC 9;9 / OSC 7); feeds the git branch label. */
  cwd?: string;
}

/** SSH fingerprint confirmation dialog (ConfirmHostKey.svelte). */
export interface HostKeyPrompt {
  host: Host;
  /** 'checking' = querying; 'confirm' = fingerprints on screen; anything else = just a message, no connection. */
  phase: 'checking' | 'confirm' | 'error' | 'jump' | 'alias';
  probe?: be.HostKeyProbe;
  message?: string;
  /** Writing to known_hosts. */
  busy?: boolean;
}

/** `name`: the pane's own name from the New session dialog (as a double-click on its title would give it); `cwd` for a shell or
 *  plain Codex: the folder it starts in (the home folder otherwise). */
export type OpenReq =
  | { kind: 'shell'; id: string; cwd?: string; name?: string }
  | { kind: 'host'; id: string; name?: string }
  | { kind: 'sshconfig'; alias: string }
  /** `tagId`: opened through that account tag (the pane remembers it for rotation). */
  | { kind: 'claude'; accountId: string; resume?: boolean; cwd?: string; tagId?: string; resumeId?: string; name?: string; autoName?: boolean }
  | { kind: 'codex'; cwd?: string; name?: string }
  /** Codex or opencode account (or any): `login` = its sign-in instead of the agent. */
  | { kind: 'account'; accountId: string; login?: boolean; cwd?: string; name?: string }
  | { kind: 'quick'; text: string }
  | { kind: 'sshinstall'; hostId: string; pubPath: string }
  /** Claude Code ON a saved host, with that account's `claude setup-token` token (opt-in; see remotelaunch.ts). */
  | { kind: 'remoteclaude'; hostId: string; accountId: string; keepAlive?: boolean; tagId?: string; opts?: RemoteOpts }
  /** MCP view: sign in to an MCP server with that account (no account = the usual Codex). */
  | { kind: 'mcplogin'; provider: Provider; accountId: string | null; name: string; cwd?: string; hint?: string };

/** "Open Claude here…": this pane's folder, name and `claude` arguments (absent = the host's defaults). */
/** A remote pane's part for a NEW conversation (a copy, a held pane's "new conversation"): a new id and tmux name, and a Codex /
 *  opencode pane forgets its learned conversation (it starts again from now). */
function freshRemote(r: RemoteClaudePane): RemoteClaudePane {
  const { agentSession: _a, ...rest } = r;
  return { ...rest, sessionId: newSessionId(), ...(r.tmux ? { tmux: newTmuxName() } : {}), ...(r.agent ? { agentSince: Date.now() } : {}) };
}

/** `autoName`: a numbered suggestion from the New session dialog, kept as the name Claude gave the pane (its title replaces it). */
export interface RemoteOpts { cwd?: string; name?: string; autoName?: string; args?: string[]; sessionId?: string; tmux?: string; agent?: RemoteAgentKind }
/** What a remote pane can switch to: an account holding a token, or the server's own login. */
type SwitchTarget = { id: string; name: string };

/** The start stopped on the saved state (statefile.ts) or failed: what the recovery screen shows. */
export interface BootIssue {
  problem: StateProblem;
  generations: be.StateGeneration[];
  dataDir: string;
  busy: boolean;
  error: string | null;
}

/** What `moveRemote` did: how many panes moved, and the titles of those it was asked to move that did not. */
interface MoveResult { moved: number; left: string[] }
/** How long a kept-alive switch waits for the new session's `created` report before saying it is not confirmed yet. */
const KEPT_CREATED_MS = 60_000;

/** What an automatic switch rechecks right before it replaces each pane (`moveRemote`). */
interface MoveGuard {
  /** Still allowed (settings, scope, which panes move together). */
  allowed: () => boolean;
  /** This pane started nothing since the decision. */
  quiet: (p: Pane) => boolean;
  withdrawn: () => string;
  busy: (p: Pane) => string;
}

class AppState {
  ready = $state(false);
  /** Not null while the start waits for a recovery choice or has failed (StateRecovery.svelte). */
  bootIssue = $state<BootIssue | null>(null);
  /** The last state write failed (persistence.ts retries; the banner offers Retry). Null = saved. */
  saveError = $state<string | null>(null);
  /** Name of this Orchestra instance (instance.rs); null for the normal one. Shown as a badge in the top bar. */
  instanceName = $state<string | null>(null);
  shells = $state<be.ShellProfile[]>([]);
  sshConfig = $state<be.SshConfigHost[]>([]);
  profiles = $state<be.ClaudeProfile[]>([]);
  hosts = $state<Host[]>([]);
  /** Unsaved quick connections (quickhost.ts): host records that are never persisted, exported or shown to agents. */
  quickHosts = $state<Host[]>([]);
  /** All accounts, from any provider. Claude-only features (quota, policy, profiles) use `claudeAccounts`. */
  accounts = $state<Account[]>([]);
  /** Claude accounts that exist only as a token for SSH hosts (sshonly.ts). Their own list: nothing local iterates it. */
  sshOnlyAccounts = $state<SshOnlyAccount[]>([]);
  /** What is installed of Codex / opencode (null = not queried yet). */
  providers = $state<be.ProviderDetect | null>(null);
  /** Session of each Codex / opencode account, by id (verdict only; refreshed when opening Settings → Accounts or on demand). */
  providerStatus = $state<Record<string, ProviderEntry>>({});
  /** Accounts with a session check in progress. */
  statusChecking = $state<Record<string, boolean>>({});
  workspaces = $state<Workspace[]>([]);
  /** Named saved workspaces (savedws.ts): they open as new tabs. */
  savedWorkspaces = $state<SavedWorkspace[]>([]);
  /** Recently closed tabs, newest first (savedws.ts `pushClosed`): reopened exactly as they were. */
  closedTabs = $state<ClosedTab[]>([]);
  activeId = $state('');
  settings = $state<Settings>({ ...DEFAULTS });
  /** Effect actually applied to the window (Mica falls back to Acrylic outside Windows 11); null = not requested yet. */
  windowEffectApplied = $state<WindowEffect | null>(null);
  /** Whether the window shows Windows' own caption (`isDecorated()`, titlebar.ts); null until it answered. */
  windowDecorated = $state<boolean | null>(null);
  /** Orchestra's own window buttons in the top bar (only when the window has no caption: never two sets). */
  get ownTitleBar(): boolean {
    return showWindowControls({ inTauri: be.inTauri, decorated: this.windowDecorated, systemTitleBar: this.settings.systemTitleBar,
      settled: this.ready || !!this.bootIssue });
  }
  /** Last look requested from the window (so the call isn't repeated while the slider is dragged). */
  private lookSent = '';
  live = $state<Record<string, LiveInfo>>({});
  /** Latency and reconnection badge of SSH panes (the logic lives in sshconn.ts). */
  sshState = $state<ConnState>({ latency: {}, reconnecting: {}, flash: {}, down: {}, gaveUp: {} });
  readonly conn = new SshConn({
    // Browser demo with ?drop=N: the session "counts" as established before dropping and gives up quickly (demo only).
    settings: () => (be.demoDrop() ? { ...this.settings, ...be.demoDropSettings(this.settings) } : this.settings),
    hosts: () => this.allHosts,
    sshConfig: () => this.sshConfig,
    pane: (id) => {
      const p = this.paneById(id);
      return p ? { pane: p, visible: !p.parked && this.active.panes.includes(p) } : undefined;
    },
    visiblePanes: () => this.active.panes.filter((p) => !p.parked),
    live: (id) => this.live[id],
    // Never wakes a pane put to sleep on purpose (its reconnection was cancelled then; this is the belt to those braces).
    restart: (id, attempt) => { if (!this.paneById(id)?.sleep) this.restartNow(id, attempt ? t('attention.ssh.retryBanner', { n: attempt }) : undefined); },
    reconnected: (id, at, downMs) => T.noteAbove(id, separatorText(at, downMs)),
    toast: (m) => this.toast(m),
    tailText: (id) => T.tailText(id),
    ping: (targets, timeoutSec) => be.netPing(targets, timeoutSec),
    pageVisible: () => typeof document === 'undefined' || !document.hidden,
    now: () => Date.now(),
    gaveUpText: (name, n) => t('store.toast.reconnectGaveUp', { name, n }),
  }, this.sshState);
  agents = $state<be.AgentInfo[]>([]);
  /** Read-only viewer of a subagent (agent pane + subagent id); null = closed. */
  subagentView = $state<{ paneId: string; subId: string } | null>(null);
  /** Read-only viewer of a Second Opinion consult: agent pane, its session folders (captured when opened, so it stays open
   *  after the consult ends) and the call being watched (null until the first file of the newest call is seen). */
  consultView = $state<{ paneId: string; keys: string[]; callMs: number | null } | null>(null);
  /** Global Usage view (layer over the pane area). */
  consumptionOpen = $state(false);
  /** Usage drawer for a pane's session; null = closed. */
  consumptionPane = $state<string | null>(null);
  /** Usage drawer opened by a transcript path (evidence for a tip from the global view). */
  consumptionPath = $state<string | null>(null);
  /** Dismissed tips ("I know"): rule:case ids. Persisted; the MCP reads it too. */
  consumptionDismissed = $state<string[]>([]);
  /** Quota per account (5 h / 7 d limits saved by the statusline wrapper; empty = no data). */
  quota = $state<Record<string, Quota>>({});
  /** Result of the last usage query to Anthropic per account (empty = off or not queried yet). */
  usageStatus = $state<Record<string, QueryEntry>>({});
  /** The sidebar refresh button is working. */
  usageRefreshing = $state(false);
  /** "Now" in seconds, refreshed every 30 s so countdowns advance without re-reading anything. */
  nowSec = $state(Math.floor(Date.now() / 1000));
  /** Path of Orchestra's `--settings` for new Claudes (empty = don't capture). */
  private usageSettings = $state('');
  /** Path of the `--settings` that carries the Super Intelligence hooks (empty = not armed). */
  private siSettings = $state('');
  /** codex-x: what a Codex launch needs to carry Orchestra's hooks (null: the setting is off or the backend has not answered). */
  codexHooksInfo = $state<CodexHooksInfo | null>(null);
  /** Fraction of Google quota left for Second Opinion (null = unknown). */
  siQuota = $state<number | null>(null);
  /** State of the local MCP server (null = not queried yet). */
  mcp = $state<be.McpInfo | null>(null);
  /** Commands an agent wants to run on `ask` hosts, waiting for your answer (the first one is shown). */
  mcpApprovals = $state<be.McpApprovalReq[]>([]);
  /** Login prompts of user-started background ssh calls (sshprompt.rs), oldest first. The dialog shows the first one. */
  sshPrompts = $state<SshPromptReq[]>([]);
  /** Passwords typed with "Save in the vault" on, waiting for their call to log in (memory only, never persisted). */
  private pendingSaves = new Map<string, PendingSave>();
  private mcpTimer: number | undefined;
  private mcpLast = '';
  private quotaTimer: number | undefined;
  private quotaTicks = 0;
  private usageTimer: number | undefined;
  /** Generation the backend gave for the current arming of the usage query (null = off, or not answered yet). */
  private usageGen: number | null = null;
  /** Counts armings: an answer to an older one is ignored. */
  private usageArm = 0;
  /** Generation of the full pass in progress (null = none). A pass of an older generation (the switch went off, or
   *  polling was armed again) does not hold back the passes of the current one. */
  private usageBusyGen: number | null = null;
  private get usageBusy(): boolean { return this.usageBusyGen !== null && this.usageBusyGen === this.usageGen; }
  private quotaAlerts = new Map<string, AlertState>();
  /** Claude on SSH hosts with «Claude status» on: per-pane state from their terminal output (remoteclaudehub.ts). */
  readonly remote = new RemoteClaudeHub({
    target: (id) => {
      const pane = this.paneById(id);
      const host = claudeStatusHost(pane, this.hosts);
      return pane && host ? { pane, host } : undefined;
    },
    // Local Claude accounts and SSH-only ones: a remote pane of either reports its account's quota (kept in `accountLimits`).
    claudeAccountIds: () => [...this.claudeAccounts.map((a) => a.id), ...this.sshOnlyAccounts.map((a) => a.id)],
    write: (id, data) => be.ptyWrite(id, data),
    fetchCard: async (host, sid) => cleanCard(await be.remoteAgentCard(uploadDest(host), sid)),
    nowMs: () => Date.now(),
  });
  filter = $state('');
  paletteOpen = $state(false);
  hostDialog = $state<Host | null>(null);
  /** Pending SSH fingerprint to confirm (null = none). */
  hostKeyPrompt = $state<HostKeyPrompt | null>(null);
  private hostKeyToken = 0;
  private hostKeyResolve: ((ok: boolean) => void) | null = null;
  accountDialog = $state(false);
  settingsOpen = $state(false);
  /** MCP view (full-screen layer over the panes). */
  mcpOpen = $state(false);
  /** Sidebar account under the mouse or focus while the MCP view is open (account id or
   *  'codex-launcher'): the view highlights its column and scrolls it into view. */
  mcpHover = $state<string | null>(null);
  /** Sidebar collapsed while the MCP view has its panel open and the table doesn't fit (not saved in settings). */
  mcpFold = $state(false);
  /** "Test" results of the MCP view (key = probeKey): survive closing the view; dropped if the fingerprint changes. */
  mcpProbeMemo: Record<string, import('./mcpprobememo.ts').ProbeMemo> = {};
  /** Section open in Settings; lives here to survive the remount caused by changing language. */
  settingsTab = $state<string>('general');
  /** Account folders the user removed from the list: not re-added when scanning. */
  ignoredDirs = $state<string[]>([]);
  /** Account tags (acctags.ts): groups of Claude accounts with their own queue and policy. Data, not a setting. */
  accountTags = $state<AccountTag[]>([]);
  /** Color themes imported by the user. Kept apart from `settings` so "copy settings" doesn't carry them. */
  customThemes = $state<ThemeDef[]>([]);
  /** Claude markdown colors for the current theme (they change with the theme). */
  private mdPal = $derived(mdPalette(resolveTheme(this.settings.theme, this.customThemes), this.settings.claudeMdColors));
  toastMsg = $state('');
  /** Auto-compact: last 20 compactions (in memory only). */
  compactLog = $state<CompactLogEntry[]>([]);
  private compactDone = new Set<string>();
  /** Auto-compact: last reason of each pane with Claude ("ok" = it was compacted in that scan). For Settings. */
  compactReasons = $state<Record<string, string>>({});
  /** What the user typed in each pane (unsent draft). Not reactive: only the scan reads it. */
  private drafts = new Map<string, DraftState>();
  /** Rotation on usage limit (autorotate.ts): trigger state of each pane, panes being switched right now, and accounts whose
   *  limit notice was seen (`limitedUntil`, below). The trigger state is in memory only. */
  private limitWatch = new Map<string, LimitWatch>();
  private rotating = new Set<string>();
  /** Panes whose Claude has been seen idle with a conversation since it (re)started: only then does an Enter arm the trigger. */
  private limitReady = new Set<string>();
  /** Remote Claude panes (remoterotate.ts): last output (ms) and the settle timer. */
  private lastOut = new Map<string, number>();
  private settleTimers = new Map<string, number>();
  /** The account a pane's deferred limit notice belongs to (set when it is seen): acted on only while the pane still runs on it. */
  private limitFrom = new Map<string, string>();
  /** Remote panes switching account: OSC 7502 ignored until the new process's first output. */
  private barMuted = new Set<string>();
  /** Remote panes: the last conversation name their Claude reported, and the conversation ids they left on purpose
   *  (remotefollow.ts). In memory only. */
  private barNames = new Map<string, string>();
  private retiredIds = new Map<string, Set<string>>();
  /** Local Claude panes restarted with a new conversation: the id they left, never taken back from a late scan. */
  private retiredLocal = new Map<string, string>();
  /** Kept-alive panes (remoterotate.ts, plan F1.5b): the prompt → working → idle sequence of each, the newest status line seen
   *  after it (when and its highest window) with the timer that looks at it once the output settles, and the panes whose
   *  screen is being read on the server right now. In memory only. */
  private keptWatch = new Map<string, KeptWatch>();
  private keptBar = new Map<string, { at: number; peak: number | null; timer: number }>();
  private keptChecking = new Set<string>();
  /** The usage-limit line a kept-alive pane last rotated on: the same line redrawn by `--resume` on the next session never
   *  counts again. Kept across relaunches (cleared when the pane closes). */
  private keptActed = new Map<string, { line: string; n: number }>();
  /** Prompts sent in each pane (Enter), counted: a rotation records it when it decides and does not replace a pane that got a
   *  new prompt meanwhile (its draft is already empty then). In memory only. */
  private submits = new Map<string, number>();
  /** Panes whose wake is under way (host-key dialog, resume check): a second click on Resume does nothing. */
  private waking = new Set<string>();
  /** Per pane, what its launch attempt in flight reset (see `onOutput` and `onLaunchFailed`). */
  private preLaunch = new Map<string, PreLaunch>();
  /** When the agent scan last succeeded (ms): the automatic hibernation never acts on a stale scan. */
  private scanOkAt = 0;
  /** The last reading of each local pane's process tree the automatic hibernation took (paneres.ts `treeQuiet`). In memory only. */
  private treeSeen = new Map<string, TreeReading>();
  /** Last output or input of each pane (ms), for the automatic hibernation (lifecycle.ts). Not reactive, in memory only. */
  private lastActivity = new Map<string, number>();
  /** The conversation picker is open for this pane (conversations.ts, ConversationPicker.svelte). */
  conversationPicker = $state<{ paneId: string } | null>(null);
  /** "Kept-alive sessions…" is open for this host (KeptSessionsDialog.svelte). */
  keptDialog = $state<{ hostId: string } | null>(null);
  /** Kept-alive sessions Orchestra could not confirm ended on their server (keptpending.ts): that host's "Kept-alive
   *  sessions…" lists them to end again. Saved in `state.json`. */
  unresolvedKept = $state<UnresolvedKept[]>([]);
  /** Panes opened from the picker: their first launch resumes the chosen conversation even with "Resume conversations" off. */
  private forcedResume = new Set<string>();
  /** The New session dialog is open (NewSessionDialog.svelte, newsession.ts): from "+ Session", Ctrl+Shift+N, the palette, an
   *  empty cell (`cell`), or a host's "Folder, name and arguments…" (`preset`: that host, Claude, the menu's keep alive). */
  newSession = $state<{ preset: NS.Preset; canKeep: boolean; cell?: { col: number; row: number } } | null>(null);
  /** Opens the New session dialog. Keep alive is only offered in the app (the browser demo has no server). */
  openNewSession(preset: NS.Preset = {}, cell?: { col: number; row: number }): void {
    this.newSession = { preset, canKeep: be.inTauri, ...(cell ? { cell } : {}) };
  }
  /** The New session dialog's last choice (settings.ts `newSessionLast`: internal, never in a backup). */
  rememberNewSession(m: NS.NewSessionMemory | undefined): void {
    if (!m) return;
    this.settings.newSessionLast = m;
    this.persist();
  }
  /** Some dialog is open (Ctrl+Shift+N doesn't open another one over it). */
  get anyModalOpen(): boolean {
    // A New session preset to a host that is gone is not shown (App.svelte): it doesn't count.
    const ns = !!this.newSession && (!this.newSession.preset.place || this.hosts.some((h) => h.id === this.newSession?.preset.place));
    return !!(ns || this.paletteOpen || this.settingsOpen || this.hostDialog || this.hostImport || this.accountDialog || this.hostKeyPrompt
      || this.conversationPicker || this.keptDialog || this.sshPrompts.length || this.mcpApprovals.length || this.exitDialog);
  }
  /** A remote account switch that would cut a running turn or unsent text: the pane shows a strip that asks first. */
  switchAsk = $state<{ paneId: string; accountId: string; name: string; busy: string[]; next?: boolean } | null>(null);
  /** Accounts whose usage-limit notice was seen: id -> epoch s until it resets. Saved in `state.json` (`accountLimits`,
   *  acclimits.ts) so the rotation and the account menus still know after a restart. */
  private limitedUntil = $state<Record<string, number>>({});
  /** The limit marks as every reader sees them: an account's own mark, or the latest of its subscription group (subgroups.ts).
   *  Computed when read, so unlinking an account or clearing a mark undoes the sharing at once. */
  /** The groups of accounts linked as one subscription (more than one account each; subgroups.ts). */
  readonly subGroups = $derived(quotaGroups([...this.accounts.filter((a) => providerOf(a) === 'claude'), ...this.sshOnlyAccounts]));
  private marks = $derived(shareMarks(this.limitedUntil, this.subGroups));
  /** Ids of the remote Claude panes (their output feeds the limit trigger). */
  private remotePaneIds = $derived(new Set(this.workspaces.flatMap((w) => w.panes.filter((p) => p.remote).map((p) => p.id))));
  /** Development only (`ORCHESTRA_DEV_AUTOCOMPACT`): thresholds without the Settings limits. */
  compactDev = $state<DevOverride | null>(null);
  home = '';
  /** This page load, for the backend's save order (store.rs `SaveOrder`). */
  private readonly saveEpoch = typeof crypto !== 'undefined' && 'randomUUID' in crypto ? crypto.randomUUID() : `${Date.now()}-${Math.random()}`;
  /** Every `state.json` write goes through here: one at a time, acknowledged, the last change never lost (persistence.ts). */
  private readonly saver = new SaveQueue({
    snapshot: () => { this.autosaveTabs(); return this.stateJson(); },
    write: (json, seq) => be.saveState(json, { epoch: this.saveEpoch, seq }),
    setTimer: (fn, ms) => window.setTimeout(fn, ms),
    clearTimer: (h) => window.clearTimeout(h as number),
    now: () => Date.now(),
    onChange: (st) => { this.saveError = st.error; },
  });
  private scanTimer: number | undefined;
  private toastTimer: number | undefined;

  get active(): Workspace {
    return this.workspaces.find((w) => w.id === this.activeId) ?? this.workspaces[0];
  }

  // ---------- startup / persistence ----------

  async init(): Promise<void> {
    // Whether Windows' caption is on (titlebar.rs applied the saved choice): the start and recovery screens need the answer too.
    void be.windowDecorated().then((d) => { if (this.windowDecorated === null) this.windowDecorated = d; });
    // What is found on this computer: a failure is not a reason to stop (nothing found).
    const [shells, cfg, profiles, home] = await Promise.all([
      be.detectShells().catch(() => []), be.sshConfigHosts().catch(() => []), be.claudeProfiles().catch(() => []), be.homeDir().catch(() => ''),
    ]);
    this.shells = shells;
    this.sshConfig = cfg;
    this.profiles = profiles;
    this.home = home;
    this.instanceName = await be.instanceName().catch(() => null);
    // The saved state: a damaged, unreadable or newer one waits for the user's choice (recovery screen); it is never replaced
    // by an empty workspace on its own. Nothing is saved until the start has finished.
    const { st, read } = await this.acceptState();
    let savedLimits: unknown;
    if (st && read) {
      this.workspaces = read.workspaces;
      this.activeId = read.activeId;
      this.hosts = read.hosts;
      this.accounts = read.accounts;
      this.sshOnlyAccounts = read.sshOnlyAccounts;
      this.settings = read.settings;
      this.ignoredDirs = read.ignoredDirs;
      this.accountTags = read.accountTags;
      this.consumptionDismissed = dismissedFromState(st);
      this.customThemes = read.customThemes;
      savedLimits = read.savedLimits; // validated below, once every account is in
      this.savedWorkspaces = read.savedWorkspaces;
      this.closedTabs = read.closedTabs;
      this.unresolvedKept = pruneHosts(normalizeUnresolved(st.unresolvedKept), this.hosts.map((h) => h.id));
    }
    // A custom theme that can no longer be loaded: fall back to the built-in one silently.
    if (!hasTheme(this.settings.theme, this.customThemes)) this.settings = { ...this.settings, theme: DEFAULT_THEME };
    this.applyLanguage(); // before the first render: no flash of English
    // Migration: saved Spanish default names become English.
    for (const a of this.accounts) if (a.isDefault && a.name === 'Principal') a.name = 'Main';
    for (const w of this.workspaces) if (w.name === 'Principal') w.name = 'Main';
    // Limit marks and remote usage first: a save scheduled by anything below must not write them empty.
    this.seedLimits(savedLimits);
    // Layout mode (gridlayout.ts): unknown values drop to the plain grid, Automatic tabs fit their panes, a broken "1+2" is redone.
    for (const w of this.workspaces) normalizeLayout(w);
    // Per-tab status bar list: cleaned like the global one (unknown and duplicates out); no list = the global one.
    for (const w of this.workspaces) { const own = cleanOverride(w.statusBarItems); if (own) w.statusBarItems = own; else delete w.statusBarItems; }
    // Held panes and saved-tab links: only known reasons and links to saved tabs that exist.
    for (const w of this.workspaces) this.cleanTabLinks(w);
    // SSH panes of a vault host are relaunched with the host's current access method.
    // A sleeping pane keeps its conversation whatever "Resume conversations" says (it was put to sleep to be resumed).
    for (const w of this.workspaces) for (const p of w.panes) this.refreshSshSpec(p, !!p.sleep);
    for (const w of this.workspaces) for (const p of w.panes) this.normalizeSleep(p);
    for (const w of this.workspaces) for (const p of w.panes) this.normalizeNames(p);
    this.syncAccounts();
    // Remote Claude: Rust refuses it until it knows the setting (before any pane mounts), and a token flag only stays if
    // its vault entry still exists (deleted by hand in Credential Manager, or another computer's state).
    await be.setRemoteClaude(this.settings.remoteClaude);
    await this.checkTokens();
    for (const d of be.demoProviderAccounts()) { // browser demo only
      if (!this.accounts.some((a) => a.dir === d.dir)) this.accounts.push({ id: uid('acc'), name: d.name, dir: d.dir, isDefault: false, provider: d.provider, color: d.color });
    }
    this.accountTags = TG.pruneTags(this.accountTags, this.accounts, this.sshOnlyAccounts); // after every account is in: members that no longer exist go
    this.pruneAccountRefs(); // pane tags and host defaults that name what no longer exists
    await this.prepareUsage();
    await this.prepareSi();
    await this.prepareAgyHooks(); // agents-x (agy-x)
    await this.prepareCodexHooks(); // codex-x
    await this.applyMcp();
    void be.onRemoteAccount((id, account, login) => this.onRemoteAccount(id, account, login));
    void be.onSshPrompt(
      (v) => {
        const r = parsePromptReq(v);
        if (r) { this.sshPrompts = enqueue(this.sshPrompts, r); return; }
        // Malformed: never shown half-built, but answered (Cancel) so that ssh is stopped now instead of in 90 s.
        const id = rejectedId(v);
        if (id) void be.sshPromptAnswer(id, null).catch(() => {});
      },
      (id) => { this.sshPrompts = dropPrompt(this.sshPrompts, id); },
      (loginId, ok) => void this.sshLoginEnded(loginId, ok),
    );
    void be.onMcpApproval(
      (r) => { if (!this.mcpApprovals.some((x) => x.id === r.id)) this.mcpApprovals = [...this.mcpApprovals, r]; },
      (id) => { this.mcpApprovals = this.mcpApprovals.filter((x) => x.id !== id); },
    );
    await this.resumeSavedSessions();
    // Second Opinion on: check its advisors soon after start (cheap, the server keeps the result 10 minutes), so a broken
    // one is refused with the reason at the first consult instead of failing in the middle of it.
    if (be.inTauri) setTimeout(() => void import('./secondopinionbe.ts').then(async (so) => { if ((await so.soStatus()).agents.some((a) => a.state === 'ours')) await so.soDoctor(false); }).catch(() => {}), 15_000);
    if (!this.workspaces.length) {
      const ws = this.freshWorkspace('Main');
      this.workspaces = [ws];
      this.activeId = ws.id;
      const sh = shells[0];
      if (sh) this.placeNew(ws, this.shellPane(sh));
    }
    // A bundled terminal font (src/fonts.css) is loaded before the first xterm measures its cells (at most 3 s).
    await T.loadTermFont(this.termOptions().fontFamily);
    // Processes from a previous session no longer exist: panes are relaunched when mounted.
    T.initTerminals(
      {
        onTitle: (id, t) => { this.setLive(id, { title: t }); this.keptTitleSeen(id, t); this.titleSeen(id, t); },
        onState: (id, state, code) => {
          this.preLaunch.delete(id); // the attempt settled
          this.destBefore.delete(id);
          const was = this.live[id]?.state;
          if (state === 'exited') this.remote.forget(id); // no `state=clear` comes from a dropped connection
          // A kept-alive switch whose new process ended without creating its session.
          if (state === 'exited') { const w = this.createdWaiters.get(id); if (w?.armed) w.done('exited'); }
          this.setLive(id, { state, code });
          // Put to sleep on purpose (hibernated or detached): its exit is neither a drop to reconnect nor an `/exit`.
          if (state === 'exited' && this.paneById(id)?.sleep) return;
          if (state === 'exited' && was !== 'exited') this.liveTrialExit(id, code);
          if (state === 'exited' && was !== 'exited') void this.conn.onExit(id, code); // SSH: reconnect? (the exit sometimes arrives twice)
          if (state === 'exited' && code === 0) this.endRemoteSession(id);
        },
        // A failed launch (audit TERM-11): not an exit of the pane's process (no reconnection, no liveTrial, no `/exit`). The
        // pane goes back to what it had: its previous process still running, or exited (a failed wake goes back to sleep).
        onLaunchFailed: (id, settle) => {
          const back = afterFailedLaunch(this.preLaunch.get(id), settle);
          this.preLaunch.delete(id);
          const p = this.paneById(id);
          if (p && back.sleep && !p.sleep) { p.sleep = back.sleep as Sleep; this.persist(); }
          this.waking.delete(id);
          // Still on its previous process: drops and pasted images go where that one is connected.
          if (settle.kind === 'running' && this.destBefore.has(id)) { const d = this.destBefore.get(id); if (d) this.paneDests.set(id, d); else this.paneDests.delete(id); }
          this.destBefore.delete(id);
          this.setLive(id, back.live);
          if (settle.kind === 'exited') this.conn.launchFailed(id); // a reconnection's relaunch: its streak ends with a reason
        },
        onBell: (id) => this.setLive(id, { bell: Date.now() }),
        onOutput: (id, seen) => {
          if (!seen) { this.limitWatch.set(id, watchLaunch(this.limitWatch.get(id))); this.limitReady.delete(id); } // a new process: nothing on screen counts yet
          if (!seen) this.remote.forget(id); // (re)launch: a new process says everything again
          if (!seen) { this.lastOut.delete(id); this.limitFrom.delete(id); this.forgetKept(id); }
          // What the attempt resets, kept until it settles: a failed one puts it back (afterFailedLaunch). The first attempt of a
          // chain keeps it (a restart that supersedes a pending one must not record that one's "starting").
          if (!seen && !this.preLaunch.has(id)) {
            const l = this.live[id];
            this.preLaunch.set(id, { output: l?.output, startedAt: l?.startedAt, firstOutputAt: l?.firstOutputAt, sleep: this.paneById(id)?.sleep });
          }
          // Any launch wakes a sleeping pane (an account switch or a new conversation relaunches it too).
          if (!seen) { this.waking.delete(id); const sp = this.paneById(id); if (sp?.sleep) { delete sp.sleep; this.persist(); } }
          this.setLive(id, seen ? { output: true, firstOutputAt: Date.now() } : { output: false, state: 'starting', code: undefined, startedAt: Date.now(), firstOutputAt: undefined });
          if (seen) this.conn.outputSeen(id);
          // The new process is talking: from now on its reports are its own. A program status (OSC 7501) the old process sent
          // while the new one was being spawned is forgotten, so it can't make the new process look ready.
          if (seen && this.barMuted.delete(id)) this.remote.forget(id);
        },
        onShortcut: (ev) => this.handleShortcut(ev),
        onImagePaste: (id, clip) => this.imagePaste(id, clip),
        onDropUnavailable: () => this.toast(t('imagepaste.noDrop')),
        onCopy: (_id, r) => this.toast(!r.ok ? t('terminals.copy.failed', { error: r.error })
          : r.via === 'osc52' ? t('terminals.copy.doneApp', { n: r.chars })
          : r.chars === 1 ? t('terminals.copy.doneOne') : t('terminals.copy.done', { n: r.chars })),
        onShiftHint: () => this.toast(t('terminals.copy.shiftHint')),
        onCwd: (id, cwd) => { if (this.live[id]?.cwd !== cwd) this.setLive(id, { cwd }); },
        onProgramStatus: (id, data, win32) => this.remote.status(id, data, win32),
        // While a remote pane switches account, a report still queued from the old process must not be credited to the new one.
        onClaudeBar: (id, data) => { if (this.barMuted.has(id)) return; const acc = this.remote.bar(id, data); if (acc) this.applyRemoteQuota(acc); this.followRemote(id); this.keptBarSeen(id, data); },
        watchChunks: (id) => this.remotePaneIds.has(id),
        onChunk: (id, b) => this.remoteChunk(id, b),
        trackFolder: () => this.settings.gitTrackFolder,
        mdColors: (id) => this.mdColorsFor(id),
        // agents-x (agy-x): agyEnv adds the hook variables of an Antigravity pane whose account has the plugin
        spawnEnv: (pane) => this.agyEnv(pane, this.siEnv(pane, spawnEnv(pane, this.settings.agentEnv, this.accounts))),
        launchArgs: (pane, args) => this.siLaunchArgs(pane, launchArgs(pane, args, { bypass: this.settings.claudeBypass })),
        remoteSpawn: (pane) => this.remoteSpawnOf(pane),
        claudePane: (id) => { const p = this.paneById(id); return !!p && (!!p.remote || isClaudeLaunch(p)); },
        beforeSpawn: async (pane) => { await this.agyBeforeSpawn(pane); /* agents-x (agy-x) */ await this.syncSi(); await this.trustClaudeFolder(pane); },
        onActivity: (id) => this.lastActivity.set(id, Date.now()),
        onInput: (id, data) => {
          if (classifyInput(data) !== 'noise') this.lastActivity.set(id, Date.now()); // focus and mouse reports are not activity
          this.drafts.set(id, nextDraft(this.drafts.get(id), data, Date.now()));
          if (classifyInput(data) === 'submit' && this.paneById(id)?.remote?.agent) this.learnSoon(id);
          if (classifyInput(data) === 'submit') {
            this.submits.set(id, (this.submits.get(id) ?? 0) + 1);
            this.limitArm(id);
            if (this.paneById(id)?.remote?.tmux) this.keptWatch.set(id, keptSubmit(Date.now()));
          }
        },
      },
      this.termOptions(),
    );
    void be.devAutocompactOverride().then((raw) => {
      this.compactDev = parseDevOverride(raw);
      if (this.compactDev) be.devAutocompactLog(`${new Date().toISOString()} dev override ${JSON.stringify(this.compactDev)}`);
    }).catch(() => {});
    this.applyAppearance();
    void be.onFileDrop((id, paths) => this.fileDrop(id, paths));
    be.setCloseToTray(this.settings.closeToTray);
    void this.applyTitleBar();
    // The page is going: the newest state is posted now (a write already on its way can't be waited for; the backend keeps the newer).
    window.addEventListener('beforeunload', () => { this.conn.shutdown(); this.saver.sendNow(); });
    document.addEventListener('visibilitychange', () => { if (!document.hidden) void this.conn.tick(); });
    this.watchWindowFocus();
    this.conn.arm();
    void this.detectProviders();
    void this.pollAgents();
    this.armScan();
    this.armQuota();
    this.armUsageQuery();
    this.armAgyQuota();
    window.setInterval(() => void this.hibernateTick(), HIBERNATE_TICK_MS);
    this.syncMcp();
    // The start went through: from now on the state is saved, starting with everything it normalized.
    this.saver.enable();
    this.saver.request();
    this.ready = true;
  }

  /** The saved state as parsed (statefile.ts), each part through its normalizer, before anything is applied: a state that
   *  throws here goes to the recovery screen instead of half-loading. */
  private readState(st: Record<string, any>) { // JSON from disk: each part is checked by its normalizer
    const workspaces: Workspace[] = Array.isArray(st.workspaces) ? st.workspaces : [];
    const accounts = normalizeAccounts(st.accounts);
    const savedWorkspaces = SW.normalizeSaved(st.savedWorkspaces, { full: true }); // older states: no key = empty list
    let settings = clampSettings(st.settings);
    // Updating with saved tabs already there: opening one used to make an independent copy (maybe a template), so autosave
    // starts off for them; new installs get it on.
    if (st.settings && typeof st.settings === 'object' && !('autosaveTabs' in st.settings) && savedWorkspaces.length) settings = { ...settings, autosaveTabs: false };
    return {
      workspaces,
      activeId: typeof st.activeId === 'string' ? st.activeId : (workspaces[0]?.id ?? ''),
      hosts: Array.isArray(st.hosts) ? st.hosts.map(normalizeHost) : [],
      accounts,
      sshOnlyAccounts: normalizeSshOnly(st.sshOnlyAccounts, accounts.map((a) => a.id)), // older states: none
      settings,
      ignoredDirs: Array.isArray(st.ignoredDirs) ? st.ignoredDirs.filter((d: unknown) => typeof d === 'string') as string[] : [],
      accountTags: TG.normalizeTags(st.accountTags), // older states: no key = no tags
      customThemes: sanitizeCustomThemes(st.customThemes),
      savedLimits: st.accountLimits as unknown,
      savedWorkspaces,
      closedTabs: SW.normalizeClosed(st.closedTabs, { full: true }),
    };
  }

  /** Reads `state.json` until there is a state to start with: a valid one, none (first start) or the user's recovery choice. */
  private async acceptState(): Promise<{ st: Record<string, unknown>; read: ReturnType<AppState['readState']> } | { st: null; read: null }> {
    for (;;) {
      let problem: StateProblem;
      const loaded = await be.loadState(this.saveEpoch).catch((e): be.LoadedState => ({ kind: 'unreadable', error: errorText(e) }));
      if (loaded.kind === 'missing') {
        // A first start has no previous copies. With some, state.json went missing: ask instead of starting empty.
        const copies = await be.stateGenerations().catch(() => []);
        if (!copies.length) return { st: null, read: null };
        if (await this.askRecovery({ kind: 'missing' }) === 'fresh') return { st: null, read: null };
        continue;
      }
      if (loaded.kind === 'ok') {
        const c = classifyState(loaded.json);
        if (c.kind === 'ok') {
          try { return { st: c.state, read: this.readState(c.state) }; } catch (e) { problem = { kind: 'malformed', detail: errorText(e) }; }
        } else problem = c;
      } else problem = loaded.kind === 'damaged' ? { kind: 'malformed', detail: loaded.error } : { kind: 'unreadable', detail: loaded.error };
      if (await this.askRecovery(problem) === 'fresh') return { st: null, read: null };
    }
  }

  private recoveryChoice: ((c: 'fresh' | 'again') => void) | null = null;

  /** Shows the recovery screen and waits: 'fresh' = start empty (the file was kept aside), 'again' = read `state.json` again. */
  private askRecovery(problem: StateProblem): Promise<'fresh' | 'again'> {
    setLocale(resolveLanguage('system', navigator.language)); // the saved language is in the state that did not load
    return new Promise((resolve) => {
      this.recoveryChoice = resolve;
      this.showBootIssue(problem);
    });
  }

  private showBootIssue(problem: StateProblem): void {
    this.bootIssue = { problem, generations: [], dataDir: '', busy: false, error: null };
    const shown = this.bootIssue; // the $state proxy: what a later read returns while this screen is up
    void Promise.all([be.stateGenerations().catch(() => []), be.dataDir().catch(() => '')]).then(([generations, dataDir]) => {
      if (this.bootIssue === shown) { shown.generations = generations; shown.dataDir = dataDir; }
    });
  }

  /** The start threw (App.svelte): the same screen, with a reload as Retry (the start can't be resumed half-way). */
  bootFailed(e: unknown): void {
    if (this.ready) return;
    this.showBootIssue({ kind: 'failed', detail: errorText(e) });
  }

  /** Recovery screen: puts a previous state back (a copy of the current file is kept first). */
  recoveryRestore(g: be.StateGeneration): Promise<void> {
    return this.recoveryAct(async () => { await be.stateRestoreGeneration(g); return 'again'; });
  }
  /** Recovery screen: starts with an empty workspace; the current file is kept in `recovery/` (moved, if it made the start fail). */
  recoveryFresh(): Promise<void> {
    return this.recoveryAct(async () => { await be.stateQuarantine(this.bootIssue?.problem.kind === 'failed'); return 'fresh'; });
  }
  /** Recovery screen: reads the file again (after fixing its permissions, closing what held it, updating Orchestra...). */
  recoveryRetry(): Promise<void> {
    return this.recoveryAct(async () => 'again');
  }
  recoveryQuit(): void { be.bootQuit(); }

  private async recoveryAct(run: () => Promise<'fresh' | 'again'>): Promise<void> {
    const b = this.bootIssue;
    if (!b || b.busy) return;
    b.busy = true;
    b.error = null;
    try {
      const next = await run();
      if (b.problem.kind === 'failed') { window.location.reload(); return; } // no terminal exists yet: nothing is lost
      this.bootIssue = null;
      const resolve = this.recoveryChoice;
      this.recoveryChoice = null;
      resolve?.(next);
    } catch (e) {
      b.error = errorText(e);
    } finally {
      b.busy = false;
    }
  }

  // ---------- resume Claude conversations on reopen ----------

  /**
   * Processes from the previous session no longer exist: each Claude pane is relaunched when mounted. With `restoreClaudeSessions`
   * on, a pane that remembers its session (`lastSession`) is relaunched with `claude --resume <id>` (its own conversation, even if
   * another pane is in the same folder) as long as the transcript is still on disk; otherwise, a new Claude.
   */
  private async resumeSavedSessions(): Promise<void> {
    const setting = this.settings.restoreClaudeSessions;
    const panes: { p: Pane; acc: Account }[] = [];
    for (const w of this.workspaces) {
      for (const p of w.panes) {
        // A held pane runs nothing: it never takes a conversation from the pane that really has it.
        const acc = p.kind === 'agent' && !p.held ? this.accountById(p.ref) : undefined;
        // kinds: every agent whose conversation Orchestra learns (`launch.sessions` of its descriptor), not only Claude.
        if (acc && kindOf(providerOf(acc)).launch.sessions !== 'none') panes.push({ p, acc });
      }
    }
    // Two panes remembering the same session: only one resumes it (otherwise two claudes write to the same .jsonl at once).
    const losers = duplicateResumeLosers(panes.flatMap(({ p, acc }) => {
      const id = resumeCandidate(p, setting, acc);
      return id ? [{ paneId: p.id, id, since: p.lastSession?.since }] : [];
    }));
    await Promise.all(panes.map(async ({ p, acc }) => {
      const id = resumeCandidate(p, setting, acc);
      const kind = kindOf(providerOf(acc));
      let exists = false;
      if (id) { try { exists = await be.sessionExists(kind.launch.sessions, acc.dir, id); } catch { /* unchecked = not resumed */ } }
      const plan = restoreSpecFor(p, { setting, account: acc, exists, taken: losers.has(p.id) });
      if (losers.has(p.id)) delete p.lastSession; // neither on mount nor on restart does it go after another pane's session
      // kinds: another agent is relaunched with its own command and the resume arguments of its descriptor.
      if (kind.launch.adapter !== 'claude') { p.spec = this.otherResumeSpec(p, acc, plan.mode === 'resume' ? plan.id : null); return; }
      p.spec = plan.mode === 'resume'
        ? claudeSpec(acc, { cwd: p.spec.cwd, resumeId: plan.id, settingsPath: this.usageSettings || undefined, mcpConfig: this.mcpConfigPath })
        : stripResume(p.spec);
    }));
    if (losers.size) this.toast(t('store.toast.sessionShared', { n: losers.size }));
  }

  /**
   * "Restart" (or reconnection) of a Claude pane: the command is rebuilt from `lastSession`, the session the pane has NOW
   * (it may have changed with /resume, /clear or `claude -r` since launch), not from the `--resume` baked in when it opened.
   * Does not resume a session that another pane currently has open.
   */
  /** Before the first launch of a mounted pane (see PaneView): same check as "Restart". */
  async prepareLaunch(id: string): Promise<boolean> {
    const p = this.paneById(id);
    const forced = this.forcedResume.delete(id); // opened from the conversation picker: resume the chosen one
    if (!p || p.held) return false;
    if (this.holdIfElsewhere(p)) return false; // its conversation is open in another pane: held, not launched
    // A remote pane launches with its host as it is NOW (a login unticked or signed out since its spec was built).
    if (p.remote) this.refreshSshSpec(p, true);
    try { await this.refreshClaudeResume(p, forced); } catch { /* launch with whatever command it has */ }
    // A Codex / opencode pane restored before it learned its conversation (Orchestra closed meanwhile): look for it now.
    // (Not a pane just opened: nothing to learn yet, and it must not adopt another pane's fresh conversation.)
    if (p.remote?.agent && !p.remote.agentSession && p.remote.agentSince && Date.now() - p.remote.agentSince > 15_000) await this.learnAgentSession(id);
    return !this.paneById(id)?.held;
  }

  private async refreshClaudeResume(p: Pane, force = false): Promise<void> {
    const acc = p.kind === 'agent' ? this.accountById(p.ref) : undefined;
    const kind = kindOf(providerOf(acc));
    if (!acc || kind.launch.sessions === 'none') return; // kinds: the agents whose conversation Orchestra learns
    const setting = this.settings.restoreClaudeSessions || force;
    const id = resumeCandidate(p, setting, acc);
    let exists = false;
    if (id) { try { exists = await be.sessionExists(kind.launch.sessions, acc.dir, id); } catch { /* unchecked = not resumed */ } }
    const taken = !!id && this.workspaces.some((w) => w.panes.some((o) =>
      o.id !== p.id && o.lastSession?.id === id && !o.lastSession.ended
      && (this.claudeSeen.has(o.id) || o.sleep === 'hibernated' || (!!this.live[o.id]?.state && this.live[o.id].state !== 'exited'))));
    const plan = restoreSpecFor(p, { setting, account: acc, exists, taken });
    if (kind.launch.adapter !== 'claude') { p.spec = this.otherResumeSpec(p, acc, plan.mode === 'resume' ? plan.id : null); return; } // kinds
    p.spec = withResume(p.spec, plan.mode === 'resume' ? plan.id : null);
  }

  /** kinds: the command of a pane of an agent other than Claude, resuming the conversation `id` (its own command with the
   *  resume arguments of its descriptor) or, with `null`, the one it had without them. */
  private otherResumeSpec(p: Pane, acc: Account, id: string | null): PaneSpec {
    if (!id) return stripResume(p.spec, providerOf(acc));
    return kindOf(providerOf(acc)).launch.adapter === 'agy'
      ? providerSpec(acc, { cwd: p.spec.cwd, agyExe: this.providers?.antigravityExe, resumeId: id })
      : withResume(p.spec, id, providerOf(acc));
  }

  /** Pane ids where the last scan saw a Claude: if it later disappears while the pane is alive, the user quit (/exit). */
  private claudeSeen = new Set<string>();

  /** Remembers each Claude pane's session and marks as closed the ones the user ended. */
  private trackSessions(found: be.AgentInfo[], runningIds: string[]): void {
    let changed = false;
    const alive = new Set<string>();
    for (const a of found) {
      if ((agentKind(a.agent)?.launch.sessions ?? 'none') === 'none') continue; // kinds: was `a.agent !== 'claude'`
      alive.add(a.paneId);
      const pane = this.paneById(a.paneId);
      if (!pane || pane.sleep) continue;
      // "Restart with a new conversation": the old process (still alive for a moment) never hands its id back.
      const left = this.retiredLocal.get(a.paneId);
      if (left && left === a.sessionId) continue;
      if (left) this.retiredLocal.delete(a.paneId);
      this.claudeSeen.add(a.paneId);
      const next = trackSession(pane.lastSession, a);
      if (next) {
        if (pane.lastSession?.id && pane.lastSession.id !== next.id && pane.autoName) { delete pane.autoName; this.retitle(pane); }
        pane.lastSession = next; changed = true;
      }
    }
    for (const id of [...this.claudeSeen]) {
      if (alive.has(id)) continue;
      this.claudeSeen.delete(id);
      if (!runningIds.includes(id)) continue; // the pane is restarting or already died: not a user exit
      const pane = this.paneById(id);
      // Hibernated on purpose: its Claude disappearing from a scan (taken while it was being closed) is not `/exit`.
      if (!pane?.lastSession || pane.lastSession.ended || pane.sleep) continue;
      pane.lastSession = { ...pane.lastSession, ended: true };
      pane.spec = stripResume(pane.spec, providerOf(pane.kind === 'agent' ? this.accountById(pane.ref) : undefined)); // "Restart" after quitting starts a new conversation
      changed = true;
    }
    if (changed) this.persist();
  }

  // ---------- usage limits (quotas) ----------

  /** Prepares the statusline wrapper and remembers the `--settings` path (empty if off or on failure). */
  private async prepareUsage(): Promise<void> {
    // With usage capture off, the hooks of receipts and guard rules still need a (hooks-only) settings file.
    this.usageSettings = (this.settings.captureUsage ? await be.quotaPrepare(this.settings.claudeBypass) : await be.guardSettingsPath()) ?? '';
  }
  /** Receipts or guard rules were switched: the `--settings` file of the Claude panes launched from now on may change. */
  refreshClaudeSettings(): void { void this.prepareUsage(); }

  // ---------- Super Intelligence mode (simode.ts) ----------

  /** Prepares (or removes) the settings file that carries the hooks, according to "start new Claudes with the hooks". */
  private async prepareSi(): Promise<void> {
    if (this.settings.siHooks) this.siSettings = (await be.siPrepare(this.settings.captureUsage, this.settings.claudeBypass)) ?? '';
    else { this.siSettings = ''; await be.siRemove(); }
  }

  /** A Super Intelligence setting changed: arms the hooks when a level is on, rewrites the hooks' config. */
  private applySi(): void {
    if (this.settings.siDefault !== 'off' && !this.settings.siHooks) { this.patchSettings({ siHooks: true }); return; }
    void this.prepareSi();
    void this.syncSi();
  }

  /** Writes the levels per pane and the trigger rules where the hooks read them. */
  private async syncSi(): Promise<void> {
    try {
      await be.siSync(siConfig(this.workspaces.flatMap((w) => w.panes), this.accounts, this.settings));
    } catch (e) {
      this.toast(t('simode.toast.failed', { error: e instanceof Error ? e.message : String(e) }));
    }
  }

  /** The pane's process gets its pane id: it is how the hooks know which level applies. */
  private siEnv(pane: Pane, env: Record<string, string> | undefined): Record<string, string> | undefined {
    return pane.kind === 'agent' ? { ...env, [PANE_ENV]: pane.id } : env;
  }

  /** codex-x: asks the backend for the hook commands while "hooks in Codex terminals" is on; the capability lookup
   *  (simode.ts) and the launch read the result. Nothing is written anywhere: the hooks travel on the command line. */
  private async prepareCodexHooks(): Promise<void> {
    codexHooksSource(() => ({ on: this.settings.codexHooks, info: this.codexHooksInfo }));
    this.codexHooksInfo = this.settings.codexHooks ? await cxbe.codexHooksInfo() : null;
  }

  /** Launch command with the hooks' settings file while the mode is armed; remembers whether this process has them. */
  private siLaunchArgs(pane: Pane, args: string[]): string[] {
    if (agyAccountOf(pane, this.accounts)) return args; // agents-x (agy-x): its hooks are the account's plugin (see agyEnv)
    // codex-x: a Codex pane gets Orchestra's hooks on its command line while the setting is on, whatever its level
    // (the guard rules use them too); with the setting off the command is the one of today.
    if (codexPane(pane)) {
      const out = codexHookedPane(pane) ? withCodexHooks(args, this.codexHooksInfo) : args;
      const has = out[out.length - 1] !== args[args.length - 1];
      const mine = this.paneById(pane.id);
      if (mine && !!mine.siHooked !== has) { if (has) mine.siHooked = true; else delete mine.siHooked; this.persist(); }
      return out;
    }
    if (!siAvailable(pane)) return args;
    const hooked = !!this.siSettings;
    const own = this.paneById(pane.id);
    if (own && !!own.siHooked !== hooked) { if (hooked) own.siHooked = true; else delete own.siHooked; this.persist(); }
    return hooked ? withSiSettings(args, this.siSettings) : args;
  }

  /** Level in force in a pane and where it comes from (pane, account or the global default). */
  siLevelOf(pane: Pane): { level: SiLevel; source: SiSource } {
    return levelOf(pane, this.accounts, this.settings.siDefault);
  }

  /** Sets a pane's own level (`undefined` = follow the account / the default). Applies at once if its process has the hooks. */
  setPaneSi(id: string, level: SiLevel | undefined): void {
    const p = this.paneById(id);
    if (!p || !siAvailable(p)) return;
    if (level) p.si = level; else delete p.si;
    this.persist();
    const now = this.siLevelOf(p).level;
    if (now !== 'off' && !this.settings.siHooks) this.patchSettings({ siHooks: true }); // applySi syncs
    else void this.syncSi();
    if (now !== 'off' && !p.siHooked && this.live[id]?.state === 'running') this.toast(t('simode.toast.restart'));
  }

  /** Default level of an account's terminals (`undefined` = follow the global default). */
  setAccountSi(id: string, level: SiLevel | undefined): void {
    const a = this.accountById(id);
    if (!a) return;
    if (level) a.si = level; else delete a.si;
    this.persist();
    if (level && level !== 'off' && !this.settings.siHooks) this.patchSettings({ siHooks: true });
    else void this.syncSi();
  }

  /** The mode line of a pane (second line of its indicator, agent tree row), or null when the pane is not in the mode. */
  siLineOf(pane: Pane): SiLineView | null {
    return siLine(this.siLevelOf(pane).level, this.agentOf(pane.id)?.si, {
      quota: this.siQuota, trigger: this.settings.siTrigger,
      hooked: !!pane.siHooked || this.live[pane.id]?.state !== 'running',
      experimental: siExperimental(pane), // si-a: from the capability lookup ("experimental (not verified live)")
    });
  }

  /** Menu of a pane's Super Intelligence button. */
  siMenuFor(pane: Pane): MenuItem[] {
    // agents-x (agy-x): an Antigravity pane whose account has no plugin yet: where to get it
    if (agyAccountOf(pane, this.accounts) && !agyHookedPane(pane)) return agyMenu({ openSettings: () => { this.settingsTab = 'addons'; this.settingsOpen = true; } });
    // codex-x: a Codex pane without the hooks says where they are turned on, not "not available for this agent".
    const missing = codexHooksMissing(pane);
    if (missing) return codexOffMenu(missing, () => { this.settingsTab = 'addons'; this.settingsOpen = true; }, codexHooksProblem(this.codexHooksInfo) ?? undefined);
    const { level, source } = this.siLevelOf(pane);
    const own = cleanLevel(pane.si);
    return siMenu({
      level, source, own,
      inherited: levelOf({ ...pane, si: undefined }, this.accounts, this.settings.siDefault).level,
      available: siAvailable(pane),
      experimental: siExperimental(pane), // si-a: from the capability lookup
      set: (l) => this.setPaneSi(pane.id, l),
      openSettings: () => { this.settingsTab = 'addons'; this.settingsOpen = true; },
    });
  }

  // ───── agents-x (agy-x): Orchestra's hooks for Antigravity (opt-in plugin per account; agyhooks.ts, hooks_agy.rs) ─────

  /** Plugin state per Antigravity account id (not in the map = not checked yet). */
  agyHooks = $state<Record<string, AgyHooksStatus>>({});
  /** The pane variables of this Orchestra and what is supported there (null = not asked yet). */
  agyInfo = $state<AgyHooksInfo | null>(null);

  /** At start: where the mode's availability reads the plugin states from, and a first look at every account. */
  private async prepareAgyHooks(): Promise<void> {
    agyHooksSource(() => this.agyHooks);
    this.agyInfo = await agybe.agyHooksInfo();
    await this.refreshAgyHooks();
  }

  /** Re-reads the plugin state of one Antigravity account, or of all. Reading only: nothing is ever installed from here. */
  async refreshAgyHooks(accountId?: string): Promise<void> {
    const next = { ...this.agyHooks };
    let changed = false;
    await Promise.all(this.agyAccounts.filter((a) => !accountId || a.id === accountId).map(async (a) => {
      try {
        const s = await agybe.agyHooksStatus(a.id);
        if (next[a.id]?.state !== s.state || next[a.id]?.dir !== s.dir || String(next[a.id]?.modified ?? '') !== String(s.modified ?? '')) { next[a.id] = s; changed = true; }
      } catch { /* an account that is not saved yet: asked again on the next refresh */ }
    }));
    for (const id of Object.keys(next)) if (!this.agyAccounts.some((a) => a.id === id)) { delete next[id]; changed = true; }
    if (!changed) return;
    this.agyHooks = next;
    void this.syncSi(); // a pane's level counts only while its account has the plugin
  }

  /** "Install Orchestra hooks" / "Remove" of an Antigravity account in Settings: the only thing that writes the plugin. */
  async setAgyHooks(accountId: string, install: boolean, confirmEdits = false): Promise<void> {
    const acc = this.accountById(accountId);
    if (!acc || providerOf(acc) !== 'antigravity') return;
    try {
      const s = await agybe.agyHooksSet(accountId, install, confirmEdits);
      this.agyHooks = { ...this.agyHooks, [accountId]: s };
      await this.syncSi();
      if (agyInstalled(s) === install) this.toast(t(install ? 'agyhooks.toast.installed' : 'agyhooks.toast.removed', { name: displayName(acc.name) }));
      if (s.backup) this.toast(t('agyhooks.toast.backup', { dir: s.backup }));
    } catch (e) {
      this.toast(t('agyhooks.toast.failed', { error: e instanceof Error ? e.message : String(e) }));
      // The files may have changed since the row was read (an edit made meanwhile): show what is there now.
      await this.refreshAgyHooks(accountId);
    }
  }

  /** Before a pane launches: its account's plugin state as it is on disk now (it decides the pane's environment). */
  private async agyBeforeSpawn(pane: Pane): Promise<void> {
    const acc = agyAccountOf(pane, this.accounts);
    if (!acc) return;
    if (!this.agyInfo) this.agyInfo = await agybe.agyHooksInfo();
    await this.refreshAgyHooks(acc.id);
  }

  /** Launch environment: the hook variables when the pane's account has the plugin; remembers whether this process got them. */
  private agyEnv(pane: Pane, env: Record<string, string> | undefined): Record<string, string> | undefined {
    if (agyAccountOf(pane, this.accounts)) {
      const hooked = !!this.agyInfo && agyHookedPane(pane);
      const own = this.paneById(pane.id);
      if (own && !!own.siHooked !== hooked) { if (hooked) own.siHooked = true; else delete own.siHooked; this.persist(); }
    }
    return agyPaneEnv(pane, env, this.agyInfo);
  }

  /** Google quota left for Second Opinion (for the low-quota warning); asked at most once a minute, only while a pane is in the mode. */
  private siQuotaAt = 0;
  private async refreshSiQuota(): Promise<void> {
    if (Date.now() - this.siQuotaAt < 60_000 || !this.agents.some((a) => a.si)) return;
    this.siQuotaAt = Date.now();
    this.siQuota = await be.siQuota();
  }

  /** "Don't ask whether you trust the folder": before launching a Claude, its folder is marked trusted in its account's
   *  .claude.json (claude_trust.rs). Time-capped and never blocks the launch: on failure, Claude asks as usual. */
  private async trustClaudeFolder(pane: Pane): Promise<void> {
    if (!this.settings.claudeTrustFolder || !isClaudeLaunch(pane)) return;
    const job = be.claudeTrustFolder(pane.spec.env?.CLAUDE_CONFIG_DIR, pane.spec.cwd);
    const late = new Promise<'late'>((ok) => window.setTimeout(() => ok('late'), 3000));
    try {
      await Promise.race([job, late]);
    } catch (e) {
      this.toast(t('store.claudeTrust.failed', { error: e instanceof Error ? e.message : String(e) }));
    }
  }

  /** Reads saved quotas every 5 s and advances the countdown clock every 30 s. */
  armQuota(): void {
    window.clearInterval(this.quotaTimer);
    void this.pollQuota();
    this.quotaTimer = window.setInterval(() => {
      if (++this.quotaTicks % 6 === 0) this.nowSec = Math.floor(Date.now() / 1000);
      void this.pollQuota();
    }, 5000);
  }

  async pollQuota(): Promise<void> {
    try {
      const list = await be.quotaRead(this.claudeAccounts.map((a) => ({ id: a.id, dir: a.dir })));
      const next: Record<string, Quota> = {};
      for (const e of list) {
        if (this.accountById(e.accountId)) next[e.accountId] = { fiveHour: e.fiveHour, sevenDay: e.sevenDay, at: e.at, limits: e.limits };
      }
      // Claude on SSH hosts reports the quota of the pane's account (kept across restarts); the newer of the two wins.
      for (const a of this.claudeAccounts) {
        const q = mergeQuota(next[a.id], this.remote.remoteQuota(a.id));
        if (q) next[a.id] = q;
      }
      // SSH-only accounts have no quota file: only what their remote panes reported.
      for (const a of this.sshOnlyAccounts) {
        const q = mergeQuota(undefined, this.remote.remoteQuota(a.id));
        if (q) next[a.id] = q;
      }
      const shared = shareQuota(next, this.subGroups); // one subscription, one quota (subgroups.ts)
      if (JSON.stringify(shared) !== JSON.stringify($state.snapshot(this.quota))) this.quota = shared;
      this.checkQuotaAlerts();
    } catch { /* no data: bars are not shown */ }
  }

  /** A remote Claude reported its account's quota: shown at once (pollQuota keeps merging it). */
  private applyRemoteQuota(accountId: string): void {
    const old = $state.snapshot(this.quota[accountId] ?? null);
    const q = mergeQuota(this.quota[accountId], this.remote.remoteQuota(accountId));
    if (!q || JSON.stringify(q) === JSON.stringify(old)) return;
    this.quota = shareQuota({ ...this.quota, [accountId]: q }, this.subGroups);
    this.checkQuotaAlerts();
    // The remote report survives a restart (accountLimits); saved when a window changes, not on every report.
    const windows = (x: Quota | null) => JSON.stringify([x?.fiveHour ?? null, x?.sevenDay ?? null]);
    if (windows(q) !== windows(old)) this.persist();
  }

  /** The card of an agent is open: a remote one reads its transcript tail (throttled; see remoteclaudehub.ts). */
  wantAgentCard(paneId: string): void {
    if (this.agents.some((a) => a.paneId === paneId && a.remote)) void this.remote.wantCard(paneId).then((read) => { if (read) void this.pollAgents(); });
  }

  /** Warning (once) when an account crosses 80 % and 95 % of its 5 h window. */
  private checkQuotaAlerts(): void {
    if (!this.settings.notifyQuota) return;
    const now = Math.floor(Date.now() / 1000);
    for (const acc of this.claudeAccounts) {
      const w = this.quota[acc.id]?.fiveHour;
      if (!w) continue;
      const r = nextAlert(this.quotaAlerts.get(acc.id), w, now);
      this.quotaAlerts.set(acc.id, r.state);
      if (r.fire) this.toast(t('store.toast.quotaUsed', { name: displayName(acc.name), pct: r.fire, time: fmtDuration(w.resetsAt - now) }));
    }
  }

  // ---------- usage query to Anthropic (optional; see docs/SECURITY.md) ----------

  /** Signed-in accounts: only those are queried. */
  private usageTargets(only?: string): { id: string; dir: string }[] {
    return queryTargets(this.claudeAccounts.filter((a) => !only || a.id === only), (a) => !!this.profileOf(a)?.loggedIn);
  }

  /** Turns polling on or off per `usageQuery` / `usageQueryMin`: one query when turned on, then every N minutes.
   *  The backend hears every change first (`usage_consent`): off stops its batch in flight before the next credential
   *  read, renewal or request, and a pass only runs with the generation the backend gave for this arming. */
  armUsageQuery(): void {
    window.clearInterval(this.usageTimer);
    this.usageTimer = undefined;
    const arm = ++this.usageArm;
    const on = !!this.settings.usageQuery;
    this.usageGen = null;
    if (!on) this.usageStatus = {};
    void be.usageConsent(on).then((gen) => {
      if (arm !== this.usageArm || !on || !this.settings.usageQuery) return;
      this.usageGen = gen;
      void this.runUsageQuery();
      this.usageTimer = window.setInterval(() => void this.runUsageQuery(), clampIntervalMin(this.settings.usageQueryMin) * 60_000);
    }).catch(() => { /* the backend did not answer: nothing runs until the next arming */ });
  }

  /** One query pass (all accounts, or only `only`). `manual` = requested by the user (button): 10 s floor and,
   *  if a token expired, Claude Code is always asked to renew it; the automatic one only with `usageRenew`. Never throws. */
  async runUsageQuery(only?: string, manual = false): Promise<UsageResult[]> {
    const gen = this.usageGen;
    if (!this.settings.usageQuery || gen === null || (!only && this.usageBusy)) return [];
    const targets = this.usageTargets(only);
    if (!targets.length) return [];
    if (!only) this.usageBusyGen = gen;
    try {
      const list = await be.usageFetch(targets, clampIntervalMin(this.settings.usageQueryMin), { force: manual, renew: manual || this.settings.usageRenew, generation: gen });
      const now = Math.floor(Date.now() / 1000);
      // Turned off (or armed again) meanwhile: what came back is not shown (applyPass returns null).
      const next = applyPass({ on: !!this.settings.usageQuery, gen, current: this.usageGen }, $state.snapshot(this.usageStatus), list, now, (id) => !!this.accountById(id));
      if (!next) return [];
      this.usageStatus = next;
      await this.pollQuota(); // the new percentages are already in quota/<account>.json
      return list;
    } catch {
      return [];
    } finally {
      if (!only && this.usageBusyGen === gen) this.usageBusyGen = null;
    }
  }

  /** "Test now" for one account (only with the query on). */
  testUsage(accountId: string): Promise<UsageResult[]> {
    return this.runUsageQuery(accountId, true);
  }

  /** Sidebar refresh button: re-reads the accounts (session, email, plan) and, with the query on,
   *  requests usage for all of them now (renewing expired tokens with Claude Code). Reports the result with a toast. */
  async refreshUsage(): Promise<void> {
    if (this.usageRefreshing) return;
    this.usageRefreshing = true;
    try {
      // Antigravity: its quota comes from `agy usage` (not the Anthropic query); manual, no minimum.
      if (this.agyAccounts.length) {
        await this.refreshProviderStatus({ provider: 'antigravity', force: true });
        if (!this.claudeAccounts.length) return;
      }
      try { this.profiles = await be.claudeProfiles(); } catch { /* keep what was there */ }
      if (!this.settings.usageQuery) {
        await this.pollQuota();
        this.toast(t('store.toast.usageRefreshOff'));
        return;
      }
      // If an automatic pass is running, wait for it to finish (at most ~1 min) so it isn't skipped.
      for (let i = 0; this.usageBusy && i < 300; i++) await new Promise((r) => setTimeout(r, 200));
      const list = await this.runUsageQuery(undefined, true);
      // Accounts over the per-pass limit were not asked this time: not counted, and not reported as failures.
      const served = list.filter((r) => r.status !== 'deferred');
      if (!served.length) { this.toast(t('store.toast.usageRefreshNone')); return; }
      const bad = served.filter((r) => r.status !== 'ok');
      const names = bad.map((r) => displayName(this.accountById(r.accountId)?.name ?? r.accountId)).join(', ');
      this.toast(bad.length === 0 ? t('store.toast.usageRefreshOk', { n: served.length })
        : t('store.toast.usageRefreshPartial', { ok: served.length - bad.length, n: served.length, names }));
    } finally {
      this.usageRefreshing = false;
    }
  }

  persist(): void {
    this.saver.request();
    this.syncMcp();
    this.syncClaudeThemes();
    this.syncClaudeThemeOff();
  }

  /** Markdown palette for a pane's output: only Claude panes and with the setting on (called for every chunk). */
  mdColorsFor(id: string): MdPalette | null {
    if (!this.settings.claudeMarkdownColor) return null;
    const p = this.paneById(id);
    return p && isClaudePane(p, this.accounts) ? this.mdPal : null;
  }

  /** Last result of installing the Claude themes (for Settings). */
  claudeThemesStatus = $state<{ ok: number; failed: string[]; at: number } | null>(null);
  private claudeThemesTimer = 0;
  private claudeThemesLast = '';

  /**
   * Claude Code themes in the Claude accounts (`claudeThemes` setting, or `force` with "Install now"): one per terminal
   * theme plus "Orchestra · Terminal theme", which is rewritten when the theme changes. Called on every `persist()`: only
   * writes if the accounts, the theme, the custom themes or the language change.
   */
  syncClaudeThemes(force = false): void {
    if (!force && !this.settings.claudeThemes) return;
    window.clearTimeout(this.claudeThemesTimer);
    this.claudeThemesTimer = window.setTimeout(() => {
      const dirs = this.claudeAccounts.map((a) => a.dir);
      if (!dirs.length) return;
      const files = claudeThemeFiles($state.snapshot(this.customThemes) as ThemeDef[], this.settings.theme, t('settings.terminal.claudeThemesFollowName'));
      // With "use the terminal theme in Claude", also each account's settings.json (after writing the themes).
      const setTheme = this.settings.claudeThemes && this.settings.claudeThemeSet;
      const sig = JSON.stringify({ dirs, files, setTheme });
      if (!force && sig === this.claudeThemesLast) return;
      this.claudeThemesLast = sig;
      be.claudeThemesWrite(dirs, files).then((r) => {
        const failed = r.filter((x) => !x.ok).map((x) => `${x.dir}: ${x.error ?? '?'}`);
        this.claudeThemesStatus = { ok: r.length - failed.length, failed, at: Date.now() };
        if (failed.length) this.claudeThemesLast = '';
        const ok = r.filter((x) => x.ok).map((x) => x.dir);
        if (setTheme && ok.length) this.runClaudeThemeSet(ok, true);
      }).catch((e) => {
        this.claudeThemesLast = '';
        this.claudeThemesStatus = { ok: 0, failed: [String(e)], at: Date.now() };
      });
    }, force ? 0 : 500);
  }

  /** Result of setting or restoring the theme in the accounts' settings.json (for Settings). */
  claudeThemeSetStatus = $state<{ set: number; manual: number; restored: number; failed: string[] } | null>(null);
  private claudeThemeOffLast = '';

  private runClaudeThemeSet(dirs: string[], on: boolean): void {
    be.claudeThemeSet(dirs, on, `custom:${FOLLOW_SLUG}`).then((r) => {
      const n = (a: string) => r.filter((x) => x.ok && x.action === a).length;
      const failed = r.filter((x) => !x.ok).map((x) => `${x.dir}: ${x.error ?? '?'}`);
      this.claudeThemeSetStatus = { set: n('set') + n('kept'), manual: n('manual'), restored: n('restored'), failed };
      if (failed.length) { if (on) this.claudeThemesLast = ''; else this.claudeThemeOffLast = ''; }
    }).catch((e) => {
      if (on) this.claudeThemesLast = ''; else this.claudeThemeOffLast = '';
      this.claudeThemeSetStatus = { set: 0, manual: 0, restored: 0, failed: [String(e)] };
    });
  }

  /**
   * Option off (or Claude themes off): gives each account back the theme it had before, if it still has the one
   * Orchestra set. Without a saved copy in the account it does nothing, so calling it at startup is cheap.
   */
  syncClaudeThemeOff(): void {
    if (this.settings.claudeThemes && this.settings.claudeThemeSet) { this.claudeThemeOffLast = ''; return; }
    const dirs = this.claudeAccounts.map((a) => a.dir);
    const sig = JSON.stringify(dirs);
    if (!dirs.length || sig === this.claudeThemeOffLast) return;
    this.claudeThemeOffLast = sig;
    this.claudeThemesLast = ''; // when turned back on, it is reapplied even if nothing else changed
    this.runClaudeThemeSet(dirs, false);
  }

  /** Writes the state at once, without waiting (its failure shows in the save banner). Use `flushState()` to wait. */
  persistNow(): void {
    void this.flushState().catch(() => {});
  }

  /** Writes the state as it is now and resolves once it is on disk; rejects with the error if it could not be written
   *  (persistence.ts). For callers that must not go on before that: a restore, a new account's credential, quit or update. */
  flushState(): Promise<void> {
    return this.saver.flush();
  }

  // ---------- quitting (exitguard.ts; Rust side lifecycle.rs) ----------

  /** The open file editors' unsaved work (each editor registers itself). */
  readonly exitGuards = new ExitGuards();
  /** The exit dialog: `wait` (a save on its way), `ask` (unsaved editors or busy agents), `saving`, `flushing` (the final state
   *  write), `failed` (it could not be written). `files` and `working` are read again on every step. */
  exitDialog = $state<{ reason: ExitReason; phase: 'wait' | 'ask' | 'saving' | 'flushing' | 'failed'; files: string[]; working: number; error?: string } | null>(null);
  private exitRun: { reason: ExitReason; done: Promise<boolean>; resolve: (ok: boolean) => void; discarded: boolean; agentsOk: boolean; quitting?: boolean } | null = null;

  /**
   * THE way to quit (or to let an update install): unsaved editors are saved or discarded with the user, busy agents confirmed,
   * then the state is written and awaited (`flushState`). Resolves true when the caller may go on (`update`), and for `window` /
   * `tray` asks Rust to quit; false when the user cancelled. A second request while one is under way gets the same answer and
   * brings the window up. Never called for close-to-tray (the window only hides; nothing is lost).
   */
  requestExit(reason: ExitReason): Promise<boolean> {
    const cur = this.exitRun;
    if (cur) {
      // Already quitting (the page's part is done): ask Rust again, in case that call was lost.
      if (cur.quitting) { be.appQuit(); return cur.done; }
      // A different kind of exit while one is open never inherits its answer: an update during a quit is refused (the quit
      // goes on), and a quit during an update's questions only brings the window up (that dialog decides).
      if ((cur.reason === 'update') !== (reason === 'update')) { be.appShow(); return reason === 'update' ? Promise.resolve(false) : cur.done.then(() => false); }
      be.appShow();
      return cur.done;
    }
    let resolve!: (ok: boolean) => void;
    const done = new Promise<boolean>((r) => { resolve = r; });
    this.exitRun = { reason, done, resolve, discarded: false, agentsOk: false };
    void this.exitNext();
    return done;
  }
  /** Agents working or waiting in any tab: they stop with Orchestra (kept-alive sessions go on on their servers). */
  private exitWorking(): number {
    const i = closeImpact(this.workspaces.flatMap((w) => w.panes), this.agents);
    return i.working + i.waiting;
  }
  private showExit(phase: 'wait' | 'ask' | 'saving' | 'flushing' | 'failed', error?: string): void {
    const run = this.exitRun;
    if (!run) return;
    const shown = !!this.exitDialog;
    this.exitDialog = { reason: run.reason, phase, files: run.discarded ? [] : this.exitGuards.dirty().map((g) => g.label), working: run.agentsOk || run.reason === 'update' || !this.settings.confirmClose ? 0 : this.exitWorking(), ...(error ? { error } : {}) };
    if (!shown) be.appShow(); // a Quit from the tray with the window hidden
  }
  /** One step of the exit, read fresh each time (an editor may have been saved or closed, an agent may have finished). */
  private async exitNext(): Promise<void> {
    const run = this.exitRun;
    if (!run) return;
    const step = exitStep({
      reason: run.reason, busy: this.exitGuards.busy(), dirty: this.exitGuards.dirty().length, discarded: run.discarded,
      working: this.exitWorking(), confirmClose: this.settings.confirmClose, agentsOk: run.agentsOk,
    });
    if (step === 'wait') {
      this.showExit('wait');
      window.setTimeout(() => { if (this.exitRun === run && this.exitDialog?.phase === 'wait') void this.exitNext(); }, 150);
      return;
    }
    if (step === 'ask') { this.showExit('ask'); return; }
    if (this.exitDialog) this.exitDialog = { ...this.exitDialog, phase: 'flushing' };
    // A write that takes a while shows the dialog (with Cancel) instead of a window that seems to ignore the close.
    const slow = window.setTimeout(() => { if (this.exitRun === run && !this.exitDialog) this.showExit('flushing'); }, 300);
    try {
      await this.flushState();
    } catch (e) {
      clearTimeout(slow);
      if (this.exitRun === run) this.showExit('failed', String(e));
      return;
    }
    clearTimeout(slow);
    if (this.exitRun === run) this.finishExit(true);
  }
  private finishExit(ok: boolean): void {
    const run = this.exitRun;
    if (!run) return;
    this.exitDialog = null;
    // Quitting: the run stays, so nothing asks again while the process ends. Cancelled, or an update that goes on: cleared.
    if (!ok || run.reason === 'update') this.exitRun = null;
    else run.quitting = true;
    run.resolve(ok);
    if (ok && run.reason !== 'update') be.appQuit();
  }
  /** «Save all»: every editor dirty NOW is saved; one that does not end saved (a conflict, a refused save) cancels the exit
   *  and its editor shows why. */
  async exitSaveAll(): Promise<void> {
    const run = this.exitRun;
    if (!run || this.exitDialog?.phase !== 'ask') return;
    run.agentsOk = true; // the dialog showed them too
    this.showExit('saving');
    for (const g of this.exitGuards.dirty()) {
      const ok = await g.save().catch(() => false);
      if (this.exitRun !== run) return;
      if (!ok) { this.finishExit(false); this.toast(t('exit.saveFailed', { file: g.label })); return; }
    }
    void this.exitNext();
  }
  /** «Quit without saving» (or «Quit» with busy agents only). */
  exitDiscard(): void {
    const run = this.exitRun;
    if (!run || this.exitDialog?.phase !== 'ask') return;
    run.discarded = true;
    run.agentsOk = true;
    void this.exitNext();
  }
  /** The final state write failed: try it again. */
  exitRetry(): void {
    if (this.exitDialog?.phase === 'failed') void this.exitNext();
  }
  /** The final state write failed and the user quits anyway (what is not on disk is lost; the dialog says so). */
  exitAnyway(): void {
    if (this.exitDialog?.phase === 'failed') this.finishExit(true);
  }
  /** Cancel, at any phase: a save or the state write already on its way finishes on its own; nothing quits. */
  exitCancel(): void {
    if (this.exitDialog) this.finishExit(false);
  }

  /** The save banner's Retry. */
  retrySave(): void {
    void this.flushState().catch(() => {});
  }

  /** The state as `state.json` holds it. */
  private stateData(): Record<string, unknown> {
    const data = $state.snapshot({
      version: 1, workspaces: this.workspaces, activeId: this.activeId,
      hosts: this.hosts, accounts: this.accounts, sshOnlyAccounts: this.sshOnlyAccounts, settings: this.settings, ignoredDirs: this.ignoredDirs, accountTags: this.accountTags,
      customThemes: this.customThemes, savedWorkspaces: this.savedWorkspaces, closedTabs: this.closedTabs, consumptionDismissed: this.consumptionDismissed,
      unresolvedKept: this.unresolvedKept,
      // Limit marks and remote usage (acclimits.ts): no secret, validated again when loaded.
      accountLimits: { limitedUntil: pruneLimited(this.limitedUntil, Date.now() / 1000), remoteQuota: this.remote.quotaSnapshot() },
    });
    // A "Sign in" pane must not repeat the login when restored.
    data.workspaces = data.workspaces.map((w) => ({ ...w, panes: w.panes.map((p) => ({ ...p, spec: restorableSpec(p.spec), ...(p.lastSession ? { lastSession: sessionForSave(p.lastSession, this.live[p.id]) } : {}) })) }));
    return data;
  }
  private stateJson(): string { return JSON.stringify(this.stateData()); }
  /** Writes `state.json` now and waits for it (throws if it fails): before a vault entry is written for a host's new
   *  destination, the state on disk must already have that destination without the old flags. */
  persistAndWait(): Promise<void> {
    return this.flushState();
  }

  /** Safety copy of the current state before a backup import changes it (faithful; `dropped` flags cleared: safetycopy.ts).
   *  Returns the copy's path; throws if it could not be written (the import must not go on). */
  async safetyCopy(dropped: readonly string[] = []): Promise<string> {
    return be.stateSafetyCopy(safetyCopyJson(this.stateData(), dropped));
  }

  /** Options for the tips engine: UI language and dismissals. */
  adviceOpts(): be.ConsumptionAdviceOpts {
    return { lang: getLocale(), dismissed: [...this.consumptionDismissed] };
  }
  /** "I know": that case doesn't come back (not in the UI, the report or the MCP). */
  dismissAdvice(id: string): void {
    this.consumptionDismissed = cleanDismissed([...this.consumptionDismissed, id]);
    this.persist();
  }
  /** Shows all dismissed tips again. */
  restoreAdvice(): void {
    this.consumptionDismissed = [];
    this.persist();
  }

  toast(msg: string): void {
    this.toastMsg = msg;
    clearTimeout(this.toastTimer);
    this.toastTimer = window.setTimeout(() => (this.toastMsg = ''), 3500);
  }

  setLive(id: string, patch: Partial<LiveInfo>): void {
    const cur: LiveInfo = this.live[id] ?? { state: 'starting' };
    this.live[id] = { ...cur, ...patch };
    if (patch.state) this.syncMcp();
  }

  // ---------- running agents ----------

  agentOf(paneId: string): be.AgentInfo | undefined {
    return this.agents.find((a) => a.paneId === paneId);
  }

  /** Opens the live viewer of the Second Opinion consult of that agent (closes the subagent viewer: same place). */
  openConsult(ag: be.AgentInfo): void {
    const keys = liveKeys(ag);
    if (!keys.length) return;
    this.subagentView = null;
    this.consultView = { paneId: ag.paneId, keys, callMs: null };
  }
  openSubagent(paneId: string, subId: string): void {
    this.consultView = null;
    this.subagentView = { paneId, subId };
  }

  /** Panes where `agy` was running in the last scan -> its account (when agy exits or the pane closes, its session is refreshed). */
  private agyPanes = new Map<string, string>();
  private agyTimer: number | undefined;
  /** Since when each agent has been waiting (pane id → ms), for the "Need attention" block. */
  waitSince = $state<Record<string, number>>({});
  /** Last status seen per agent pane and since when (attention.ts `scanAttention`). */
  private attnPrev: Record<string, SeenStatus> = {};
  /** Panes whose agent finished while you were not looking at them (green border, dot on their tab), until you look. */
  unseen = $state<Record<string, true>>({});
  /** The window is in front (webview focus/blur). */
  windowFocused = $state(typeof document === 'undefined' || document.hasFocus());
  /** The taskbar flash this app started and has not stopped (attention.ts `flashAction`). */
  private flashing = false;
  /** Last Windows notification per pane (ms): one every 30 s at most (attention.ts `notifyDue`). */
  private notifiedAt = new Map<string, number>();

  /** The pane you are looking at: focused, in the active tab, on screen, with the window in front. */
  get lookingId(): string | undefined { return lookedAt(this.active, this.windowFocused); }

  private polling = false;

  /** (Re)arms the scan timer with the interval from settings. */
  armScan(): void {
    window.clearInterval(this.scanTimer);
    this.scanTimer = window.setInterval(() => void this.pollAgents(), this.settings.scanIntervalSec * 1000);
  }

  async pollAgents(): Promise<void> {
    if (this.polling) return; // a slow scan must not pile up with the next one
    this.polling = true;
    try { await this.pollOnce(); } finally { this.polling = false; }
  }

  private async pollOnce(): Promise<void> {
    const ids = this.workspaces.flatMap((w) => w.panes.map((p) => p.id)).filter((id) => this.live[id]?.state === 'running');
    if (!ids.length) {
      this.agents = []; this.subagentView = null; this.consultView = null; this.waitSince = {}; this.agyEnded([]);
      this.attnPrev = {}; if (Object.keys(this.unseen).length) this.unseen = {};
      this.flash(false, false, false);
      return;
    }
    try {
      // kinds: the folders of the accounts whose agent says its conversation (Claude: sessions/<pid>.json; Antigravity: its log).
      const found = await be.agentScan(ids, this.accounts.filter((a) => kindOf(providerOf(a)).launch.sessions !== 'none').map((a) => a.dir));
      // Claude on SSH hosts (remote: no process, no files here). They notify like local ones, but nothing below that
      // acts on a pane (auto-compact, resume, Super Intelligence, Antigravity) sees them: those use `found`.
      const remote = this.remote.rows(ids).filter((r) => !found.some((a) => a.paneId === r.paneId));
      this.attend([...found, ...remote], ids);
      this.agents = [...found, ...remote];
      void this.refreshSiQuota();
      this.agyEnded(found);
      this.waitSince = trackWaiting(this.waitSince, [...found, ...remote].filter((a) => a.status === 'waiting').map((a) => a.paneId), Date.now()).since;
      // A subagent's viewer closes if its agent no longer exists.
      if (this.subagentView && !found.some((a) => a.paneId === this.subagentView!.paneId)) this.subagentView = null;
      if (this.consultView && !found.some((a) => a.paneId === this.consultView!.paneId)) this.consultView = null;
      this.trackSessions(found, ids);
      this.scanOkAt = Date.now();
      await this.autoCompactCheck(found);
      this.limitCheck(found);
      for (const id of ids) if (this.paneById(id)?.remote) this.remoteLimitCheck(id);
    } catch { /* the scanner fails silently: it must not bring down the UI */ }
  }

  /** Antigravity: if `agy` stopped running in an account pane (it exited, e.g. after sign-in, or the pane was closed),
   *  agy is asked about that account again: so the state and the bars catch up without pressing "Check". */
  private agyEnded(found: be.AgentInfo[]): void {
    const now = new Map<string, string>();
    for (const a of found) {
      if (a.agent !== 'antigravity') continue;
      const pane = this.paneById(a.paneId);
      const accId = pane?.spec.env?.ORCHESTRA_ACCOUNT ?? pane?.ref;
      if (accId && this.accountById(accId)) now.set(a.paneId, accId);
    }
    const gone = new Set([...this.agyPanes].filter(([pid]) => !now.has(pid)).map(([, acc]) => acc));
    this.agyPanes = now;
    // No session (just signed in): right away. With a session: respect the 60 s minimum (an agy relaunching in a loop
    // can't exceed one automatic query per minute).
    for (const id of gone) void this.refreshProviderStatus({ id, force: this.providerStatus[id]?.status !== 'signedIn' });
  }

  /** Types `/compact` into idle Claude agents whose cache is still warm while the user is away. */
  private async autoCompactCheck(found: be.AgentInfo[]): Promise<void> {
    const s = this.settings;
    const claudes = found.filter((a) => a.agent === 'claude');
    const reasons: Record<string, string> = {};
    const finish = () => {
      if (JSON.stringify(reasons) === JSON.stringify(this.compactReasons)) return;
      if (this.compactDev) {
        for (const [id, r] of Object.entries(reasons)) {
          if (this.compactReasons[id] !== r) be.devAutocompactLog(`${new Date().toISOString()} pane=${id} reason=${r}`);
        }
      }
      this.compactReasons = reasons;
    };
    if (!s.autoCompact) { for (const a of claudes) reasons[a.paneId] = 'disabled'; finish(); return; }
    const nowSec = Math.floor(Date.now() / 1000);
    const dev = this.compactDev;
    const input = (a: be.AgentInfo, userIdleSec: number | null) => ({
      enabled: s.autoCompact, agent: a, nowSec, userIdleSec,
      ctxK: dev?.ctxK ?? s.autoCompactCtxK,
      afterMin: dev?.afterMin ?? s.autoCompactAfterMin,
      userIdleMin: dev?.userIdleMin ?? s.autoCompactUserIdleMin,
      done: this.compactDone, draft: this.drafts.get(a.paneId),
    });
    for (const a of claudes) reasons[a.paneId] = decideCompact(input(a, null)).reason;
    const cands = claudes.filter((a) => reasons[a.paneId] === 'needs-idle-check');
    if (!cands.length) { finish(); return; }
    const idle = await be.systemIdleSeconds(); // a single query per scan
    for (const a of cands) {
      const d = decideCompact(input(a, idle));
      reasons[a.paneId] = d.reason;
      if (!d.compact || this.rotating.has(a.paneId)) continue; // an account switch is replacing this pane's Claude
      this.compactDone.add(compactKey(a));
      // A prompt like any other: a rotation that decided before it does not replace the pane mid-compaction (`turnOf`).
      this.submits.set(a.paneId, (this.submits.get(a.paneId) ?? 0) + 1);
      be.ptyWrite(a.paneId, '/compact\r');
      be.devAutocompactLog(`${new Date().toISOString()} WROTE /compact pane=${a.paneId} session=${a.sessionId} ctx=${a.ctxTokens} lastRequestAt=${a.lastRequestAt} ttl=${a.cacheTtl}`);
      const title = this.paneById(a.paneId)?.title ?? a.title ?? t('store.agentFallback');
      this.compactLog = pushLog(this.compactLog, { at: Date.now(), title, ctxTokens: a.ctxTokens });
      this.toast(t('store.toast.compacted', { title }));
    }
    finish();
  }

  /**
   * Notices of one agent scan (attention.ts `scanAttention`): the pane you are looking at never sounds or toasts; "finished"
   * needs 3 s of work and leaves the pane marked until you look at it; one sound per scan (waiting beats finished; the
   * anti-spam in sounds.ts limits it to one every 1.5 s).
   */
  private attend(rows: be.AgentInfo[], running: string[]): void {
    if (typeof document !== 'undefined') this.windowFocused = document.hasFocus(); // a missed focus/blur event can't leave it stale
    const s = scanAttention(this.attnPrev, this.unseen, rows, running, { now: Date.now(), lookingId: this.lookingId, exists: (id) => !!this.paneById(id) });
    this.attnPrev = s.prev;
    if (!sameMarks(s.unseen, this.unseen)) this.unseen = s.unseen;
    const started: be.AgentInfo[] = [];
    for (const f of s.fired) {
      const name = this.paneById(f.paneId)?.title ?? t('store.agentFallback');
      if (f.tr === 'waiting') {
        const row = rows.find((r) => r.paneId === f.paneId);
        if (row) started.push(row);
        if (this.settings.notifyPermission) this.toast(t('store.toast.needsPermission', { name }));
      } else if (this.settings.notifyDone) this.toast(t('store.toast.finished', { name }));
    }
    const loud = loudest(s.fired.map((f) => f.tr));
    const snd = loud === 'waiting' ? this.settings.soundAttention : loud === 'done' ? this.settings.soundDone : 'none';
    if (snd !== 'none' && playSound(snd, this.settings.soundVolume / 100)) be.demoLog('sound', snd);
    this.flash(rows.some((r) => r.status === 'waiting'), started.length > 0, false);
    // Each pane that started waiting may notify (alertOutside keeps one per pane every 30 s).
    for (const a of started) this.alertOutside(a);
  }

  /** Taskbar flash (attention.ts `flashAction`): starts while the window is behind and an agent waits, stops when none does. */
  private flash(anyWaiting: boolean, newWaiting: boolean, leaving: boolean): void {
    const act = flashAction({ setting: this.settings.flashTaskbar, focused: this.windowFocused, anyWaiting, newWaiting, leaving, flashing: this.flashing });
    if (act === 'start') { this.flashing = true; void be.requestAttention(true); }
    else if (act === 'stop') { this.flashing = false; void be.requestAttention(false); }
  }

  /** An agent just started waiting: if the window isn't in front and the permission alerts setting is on, a Windows
   *  notification (a click on it brings the window up on that pane; one per pane every 30 s at most). Never throws. */
  private alertOutside(a: be.AgentInfo): void {
    const plan = alertPlan(this.windowFocused, this.settings.notifyPermission);
    if (!plan.notify) return;
    const now = Date.now();
    if (!notifyDue(this.notifiedAt.get(a.paneId), now)) return;
    this.notifiedAt.set(a.paneId, now);
    for (const id of this.notifiedAt.keys()) if (!this.paneById(id)) this.notifiedAt.delete(id);
    const name = this.paneById(a.paneId)?.title ?? t('store.agentFallback');
    const what = (a.waitingFor ?? '').trim();
    void be.notify(t('attention.notify.title', { name }), what ? t('attention.notify.body', { what }) : t('attention.notify.bodyGeneric'), a.paneId);
  }

  /** Window focus (webview focus/blur). Leaving with an agent waiting flashes the taskbar; a blur that is not really leaving
   *  (focus still in this window a moment later) is ignored. */
  private watchWindowFocus(): void {
    this.windowFocused = document.hasFocus(); // events during the awaits of init() were not heard
    window.addEventListener('focus', () => { this.windowFocused = true; this.flashing = false; });
    window.addEventListener('blur', () => {
      window.setTimeout(() => {
        if (document.hasFocus()) return;
        this.windowFocused = false;
        this.flash(this.waitingIds.size > 0, false, true);
      }, 150);
    });
    // Looking at a pane (focus, tab switch, coming back to the window, unparking…) clears its "finished, not seen" mark.
    $effect.root(() => {
      $effect(() => {
        const id = this.lookingId;
        if (id && this.unseen[id]) { const u = { ...this.unseen }; delete u[id]; this.unseen = u; }
      });
    });
    void be.onNotificationTap((id) => { if (this.paneById(id)) this.focusPane(id); });
  }

  /** Look of a pane's SSH drop (sshdrop.ts). */
  sshLookOf(p: Pane): SshLook {
    const st = this.sshState;
    return sshLook({ kind: p.kind, state: this.live[p.id]?.state, reconnecting: st.reconnecting[p.id], down: st.down[p.id], gaveUp: st.gaveUp[p.id] });
  }
  sshDotOf(p: Pane): 'amber' | 'red' | null { return dotOf(this.sshLookOf(p), !!this.sshState.down[p.id]); }
  sshVeiled(p: Pane): boolean { return veiled(this.sshLookOf(p), !!this.sshState.down[p.id]); }

  /** Drop dot of a host in the sidebar: the worst of its open SSH panes (ref = host id or "cfg:alias"). */
  hostDot(ref: string): 'amber' | 'red' | null {
    return worstDot(this.workspaces.flatMap((w) => w.panes.filter((p) => p.kind === 'ssh' && p.ref === ref).map((p) => this.sshDotOf(p))));
  }

  /** Panes with an agent waiting for an answer. */
  get waitingIds(): Set<string> {
    return new Set(this.agents.filter((a) => a.status === 'waiting').map((a) => a.paneId));
  }

  /** Ctrl+Shift+A: to the next waiting agent (rotating, switching tab and bringing it out of the background). */
  jumpToWaiting(): void {
    const id = nextWaiting(paneOrder(this.workspaces), this.waitingIds, this.active?.focusId);
    if (!id) { this.toast(t('attention.none')); return; }
    this.focusPane(id);
  }

  /** Image paste output: raw shortcut to the PTY, text through xterm, and notices. */
  private pasteIO: PasteIO = {
    write: (id, data) => be.ptyWrite(id, data),
    paste: (id, text) => { T.paste(id, text); T.focus(id); },
    toast: (m) => this.toast(m),
  };

  /** Files dropped on an SSH pane: the upload, and where its paths go (dropupload.ts). */
  private dropIO: DropIO = {
    ...this.pasteIO,
    dropUpload: (id, h, paths) => this.dropUpload(id, h, paths),
    copy: (text) => be.copyText(text),
  };
  /** Destination each SSH pane of a stored host was launched for (hostgrants.ts `destinationKey`): a drop only goes to the
   *  server the pane is really on, and only while the host still points there. */
  private paneDests = new Map<string, string>();
  /** What each pane uploaded by dropping files, to delete it when the pane closes. In memory only: after a restart the
   *  server-side age sweep takes it. */
  private paneDrops = new Map<string, PaneDrops>();
  /** Drop uploads in progress per pane (transfer ids: closing the pane cancels them). */
  private dropXfers = new Map<string, string[]>();
  private dropSeq = 0;

  /** Where the user was when a paste or drop started (audit TERM-16): the pane's process (launch generation), the tab, the
   *  focused pane and the server the pane was launched for. */
  private typeTicket(id: string): { gen: number | undefined; tab: string; focus: string | undefined; dest: string | undefined } {
    return { gen: T.launchGen(id), tab: this.activeId, focus: this.active.focusId, dest: this.paneDests.get(id) };
  }
  /** May text prepared for that moment still be typed into the pane? Only into the same process (a reconnection, an account
   *  switch or a restart replaces it), still on the same server, with the same tab and pane in front; otherwise it could land in
   *  a login prompt or in whatever has the keyboard by then. */
  private canTypeNow(id: string, at: ReturnType<AppState['typeTicket']>): boolean {
    const p = this.paneById(id);
    return !!p && !p.parked && at.gen !== undefined && T.launchGen(id) === at.gen && this.paneDests.get(id) === at.dest
      && this.activeId === at.tab && this.active.focusId === at.focus && this.active.panes.includes(p);
  }
  /** The destination a pane's next process is built for (its spec was just rebuilt from the host as it is now). */
  private launchDestKey(p: Pane): string | undefined {
    const h = p.kind === 'ssh' && p.ref && !p.ref.startsWith('cfg:') ? this.hostById(p.ref) : undefined;
    return h ? dropDest(h) : undefined;
  }
  /** Recorded together with the relaunch (T.restart gives the process a new launch generation): drops, pasted images and
   *  "paste path" go only to the server the pane's process is really on. */
  private setLaunchDest(id: string, key: string | undefined): void {
    // The destination of the process running now, until the relaunch settles: a relaunch Rust refuses keeps that process
    // (onLaunchFailed puts it back).
    if (!this.destBefore.has(id)) this.destBefore.set(id, this.paneDests.get(id));
    if (key) this.paneDests.set(id, key); else this.paneDests.delete(id);
  }
  private destBefore = new Map<string, string | undefined>();
  /** A relaunch that did not go ahead (declined, closed or stopped; not one a newer launch took over, which set its own):
   *  the destination goes back to `was`, the one it had right before this relaunch recorded its own. */
  private launchNotTaken(id: string, was: string | undefined): void {
    if (was) this.paneDests.set(id, was); else this.paneDests.delete(id);
  }
  /** Is this SSH pane connected to the server the host points to now (the drop rule, for the Files drawer's "paste path")? */
  paneOnHostDest(id: string, h: Host): boolean {
    return this.paneDests.get(id) === dropDest(h);
  }

  private async dropUpload(id: string, h: Host, paths: string[]): Promise<{ r: DropResult; canType: boolean } | null> {
    const dest = dropDest(h);
    // Where the user was when dropping: if the tab, the focused pane or the pane's process changes during the upload, typing the
    // paths could land in whatever is in front by then, so they go to the clipboard instead.
    const at = this.typeTicket(id);
    if (this.paneDests.get(id) !== dest) { this.toast(t('drop.staleDest', { host: h.name || h.host })); return null; }
    const xid = dropXferId(id, ++this.dropSeq);
    this.dropXfers.set(id, [...(this.dropXfers.get(id) ?? []), xid]);
    this.toast(paths.length === 1 ? t('drop.uploadingOne', { host: h.name || h.host }) : t('drop.uploadingMany', { n: paths.length, host: h.name || h.host }));
    const target = uploadDest(h);
    void be.sshLoginRetry(target).catch(() => {}); // a fresh drop may ask again after an earlier Cancel
    try {
      const r = await be.sshDropUpload(xid, target, paths);
      if (r.dir) {
        const dir = { dir: r.dir, files: r.files };
        if (!this.paneById(id)) {
          // Closed during the upload: nothing will type the paths, so the files go now (same server, same login).
          const cur = this.hostById(h.id);
          if (cur && dropDest(cur) === dest) void be.sshDropCleanup(target, [dir]).catch(() => {});
          return null;
        }
        this.paneDrops.set(id, addDrop(this.paneDrops.get(id), h.id, dest, dir));
      }
      return { r, canType: this.canTypeNow(id, at) };
    } catch (e) {
      const k = errorKey(String(e));
      if (k.key !== 'files.err.cancel') this.toast(t('drop.failed', { error: k.key === 'files.err.other' ? k.detail : t(k.key) }));
      return null;
    } finally {
      const left = (this.dropXfers.get(id) ?? []).filter((x) => x !== xid);
      if (left.length) this.dropXfers.set(id, left); else this.dropXfers.delete(id);
    }
  }

  /** Before panes go: their uploads in progress are cancelled and what they dropped is deleted from the servers (dropupload.ts
   *  `cleanupJobs`: one connection per server; skipped when the session survives the close or the host now points elsewhere). */
  private dropsOnClose(ids: readonly string[]): void {
    for (const id of ids) {
      for (const x of this.dropXfers.get(id) ?? []) sftpCancel(x);
      this.dropXfers.delete(id);
    }
    const keeps = (pid: string): boolean => {
      const p = this.paneById(pid);
      if (!p) return false;
      // A kept-alive remote Claude is ended on the server by closePane itself: only a tmux host keeps its session.
      const h = p.ref ? this.hostById(p.ref) : undefined;
      return !!h?.tmux;
    };
    for (const j of cleanupJobs(ids, this.paneDrops, (hid) => this.hostById(hid), keeps)) {
      const h = this.hostById(j.hostId);
      if (h) void be.sshDropCleanup(uploadDest(h), j.dirs).catch(() => {});
    }
    for (const id of ids) { this.paneDrops.delete(id); this.paneDests.delete(id); }
  }

  /** A stored host by id: saved, or an unsaved quick connection. */
  hostById(id: string): Host | undefined {
    return this.hosts.find((h) => h.id === id) ?? this.quickHosts.find((h) => h.id === id);
  }
  /** Saved hosts and quick connections: for everything keyed by host id (never for saving, exporting or agents). */
  get allHosts(): Host[] {
    return this.quickHosts.length ? [...this.hosts, ...this.quickHosts] : this.hosts;
  }
  /** Is it an unsaved quick connection? */
  isQuickHost(id: string): boolean {
    return this.quickHosts.some((h) => h.id === id);
  }
  /** Quick connections whose last pane closed are forgotten. */
  private pruneQuickHosts(): void {
    if (!this.quickHosts.length) return;
    const next = pruneQuick(this.quickHosts, this.workspaces);
    if (next.length !== this.quickHosts.length) this.quickHosts = next;
  }

  /** Paste without text in a pane: if it's an image case (see imagepaste.ts) it handles it and returns true; otherwise xterm goes on. */
  imagePaste(id: string, clip: { hasText: boolean; hasImage?: boolean }): boolean {
    const p = this.paneById(id);
    if (!p) return false;
    const target = pasteTarget(p, this.accounts, this.allHosts);
    const act = decidePaste(target, clip, this.settings.pasteImages);
    if (act === 'text') return false;
    // An upload goes only to the server the pane is connected to, while the host still points there (the file-drop rule),
    // fixed now: a host edited during the upload doesn't move it (audit TERM-01).
    let dest: UploadDest | undefined;
    if (act === 'ssh-upload' && target.kind === 'ssh' && target.host) {
      const h = target.host;
      if (this.paneDests.get(id) !== dropDest(h)) { this.toast(t('imagepaste.staleDest', { host: h.name || h.host })); return true; }
      dest = uploadDest(h);
    }
    const at = this.typeTicket(id);
    void runImagePaste(this.pasteIO, id, target, act, { dest, canType: () => this.canTypeNow(id, at) });
    return true;
  }

  /** Files dropped on a pane from Explorer (Rust event with the real paths). */
  private fileDrop(id: string, paths: string[]): void {
    const p = this.paneById(id);
    if (!p) return;
    void runDrop(this.dropIO, id, pasteTarget(p, this.accounts, this.allHosts), paths);
  }

  paneById(id: string): Pane | undefined {
    for (const w of this.workspaces) { const p = w.panes.find((x) => x.id === id); if (p) return p; }
    return undefined;
  }

  /** Focuses a pane even if it's in another workspace or in the background. */
  focusPane(id: string): void {
    const ws = this.workspaces.find((w) => w.panes.some((p) => p.id === id));
    if (!ws) return;
    if (this.activeId !== ws.id) this.switchWorkspace(ws.id);
    const p = ws.panes.find((x) => x.id === id)!;
    if (p.parked) this.unpark(id);
    if (ws.maximizedId && ws.maximizedId !== id) ws.maximizedId = undefined;
    ws.focusId = id;
    window.setTimeout(() => T.focus(id), 80);
  }

  // ---------- Claude accounts ----------

  /** Ensures one account per detected ~/.claude* folder (without duplicating the saved ones). */
  private syncAccounts(): void {
    const norm = (p: string) => p.replace(/\\/g, '/').toLowerCase();
    for (const pr of this.profiles) {
      if (this.claudeAccounts.some((a) => norm(a.dir) === norm(pr.dir))) continue;
      if (this.ignoredDirs.some((d) => norm(d) === norm(pr.dir))) continue;
      const name = claudeAccountName(pr.dir, pr.isDefault);
      this.accounts.push({
        id: uid('acc'), name, dir: pr.dir, isDefault: pr.isDefault, provider: 'claude',
        color: ACCOUNT_COLORS[this.accounts.length % ACCOUNT_COLORS.length],
      });
    }
  }

  /** Claude accounts: the only ones with profile, quota, usage query and automatic policy. */
  get claudeAccounts(): Account[] { return this.accounts.filter((a) => providerOf(a) === 'claude'); }

  profileOf(acc: Account): be.ClaudeProfile | undefined {
    if (providerOf(acc) !== 'claude') return undefined;
    const norm = (p: string) => p.replace(/\\/g, '/').toLowerCase();
    return this.profiles.find((p) => norm(p.dir) === norm(acc.dir));
  }

  accountById(id?: string): Account | undefined {
    return this.accounts.find((a) => a.id === id);
  }

  /** The account a remote Claude pane names: a local Claude account or an SSH-only one (never used for a local launch). */
  remoteAccountById(id?: string): RemoteAccount | undefined {
    return remoteAccountById(this.accounts, this.sshOnlyAccounts, id);
  }

  /** Is there a live Claude terminal for this account? (to say "send a message to see usage") */
  hasLiveClaude(accountId: string): boolean {
    return this.workspaces.some((w) => w.panes.some((p) => p.kind === 'agent' && p.ref === accountId && this.live[p.id]?.state === 'running'));
  }

  /** Are usage limits being captured in new Claudes? */
  get capturingUsage(): boolean { return this.settings.captureUsage && !!this.usageSettings; }

  // ---------- MCP: local server so agents can see hosts and terminals ----------

  /** `--mcp-config` file for new Claudes (undefined = MCP off or no server). */
  get mcpConfigPath(): string | undefined {
    return this.settings.mcpEnabled && this.mcp?.running && this.mcp.configPath ? this.mcp.configPath : undefined;
  }

  /** Answer to an in-app ssh login prompt (`null` = Cancel). With `save`, the password is kept in memory until that call
   *  logs in, then written to the vault if the host is still the same (`sshLoginEnded`). */
  async answerSshPrompt(r: SshPromptReq, answer: string | null, save = false): Promise<void> {
    this.sshPrompts = dropPrompt(this.sshPrompts, r.id);
    if (answer && save && r.hostId) {
      const h = this.hosts.find((x) => x.id === r.hostId);
      if (h && saveOffer(r, $state.snapshot(h) as Host)) {
        this.pendingSaves.set(r.loginId, { loginId: r.loginId, hostId: h.id, destKey: destKeyOf(h), value: answer, at: Date.now() });
        // Never kept past its time, even if the call's end never arrives.
        setTimeout(() => { const p = this.pendingSaves.get(r.loginId); if (p && Date.now() - p.at >= SAVE_WAIT_MS) this.pendingSaves.delete(r.loginId); }, SAVE_WAIT_MS + 1000);
      }
    } else if (answer !== null && r.kind === 'password') {
      // A later password on the same call without the box ticked: the earlier one (now wrong) must not be saved.
      this.pendingSaves.delete(r.loginId);
    }
    try {
      if (!(await be.sshPromptAnswer(r.id, answer))) this.pendingSaves.delete(r.loginId); // it had expired: nothing to save
    } catch (e) {
      this.pendingSaves.delete(r.loginId);
      this.toast(t('ssh.prompt.err.send', { error: String(e) }));
    }
  }

  private async sshLoginEnded(loginId: string, ok: boolean): Promise<void> {
    const p = this.pendingSaves.get(loginId);
    this.pendingSaves.delete(loginId);
    const now = Date.now();
    for (const [k, v] of this.pendingSaves) if (now - v.at > SAVE_WAIT_MS) this.pendingSaves.delete(k);
    if (!p || !ok) return;
    const cur = this.hosts.find((x) => x.id === p.hostId);
    const snap = cur ? ($state.snapshot(cur) as Host) : undefined;
    if (!stillSaveable(p, snap, now) || !snap) return;
    try {
      await be.secretSet(hostSecretKey(p.hostId, 'password'), p.value);
      // Checked again after the await: an edit made meanwhile (another destination) must not get this password's flag.
      const again = this.hosts.find((x) => x.id === p.hostId);
      if (!again || !stillSaveable(p, $state.snapshot(again) as Host, Date.now())) {
        // Another destination or method meanwhile: this password is not for it. Left alone if the host dialog saved one during
        // this one IPC round trip: the entry then holds one of the two values (a known, tiny window); the host shows "saved"
        // and the dialog can replace it.
        if (!again?.hasPassword) void be.secretDelete(hostSecretKey(p.hostId, 'password')).catch(() => {});
        return;
      }
      this.saveHost({ ...($state.snapshot(again) as Host), hasPassword: true }, { quiet: true });
      this.toast(t('ssh.prompt.saved', { name: again.name || again.host }));
    } catch (e) {
      this.toast(t('ssh.prompt.err.save', { error: String(e) }));
    }
  }

  /** Answer to a `run_command` approval request. Closing the dialog without answering doesn't exist: only Deny or Run. */
  answerMcpApproval(id: string, approve: boolean): void {
    this.mcpApprovals = this.mcpApprovals.filter((x) => x.id !== id);
    void be.mcpApprovalAnswer(id, approve).catch(() => { /* it had already expired */ });
  }

  /** Starts or stops the server according to settings and sends the snapshot. */
  async applyMcp(): Promise<void> {
    try {
      this.mcp = await be.mcpConfigure(this.settings.mcpEnabled, this.settings.mcpExposeLocal);
    } catch (e) {
      this.mcp = { enabled: this.settings.mcpEnabled, running: false, port: null, url: null, error: String(e), configPath: '' };
    }
    this.mcpLast = '';
    this.syncMcp();
  }

  /** Pushes hosts and panes (no secrets, see mcpsync.ts) to the backend, with a 300 ms delay. */
  syncMcp(): void {
    window.clearTimeout(this.mcpTimer);
    this.mcpTimer = window.setTimeout(() => { void this.pushMcp(); }, 300);
  }
  /** Tells the MCP server the current hosts NOW (no debounce) and waits for it: before a vault entry of a host is written
   *  for a new destination, agents must already see that host with its new destination and access. Throws if the MCP
   *  server did not take it (the caller must not write the vault then). */
  async flushMcp(): Promise<void> {
    window.clearTimeout(this.mcpTimer);
    if (!(await this.pushMcp())) throw new Error(t('store.mcpSyncFailed'));
  }
  /** False if the snapshot could not be sent. */
  private async pushMcp(): Promise<boolean> {
    const snap = buildMcpSnapshot({
      hosts: $state.snapshot(this.hosts) as Host[],
      workspaces: $state.snapshot(this.workspaces) as Workspace[],
      live: $state.snapshot(this.live),
      providers: Object.fromEntries(this.accounts.map((a) => [a.id, providerOf(a)])),
    });
    const json = JSON.stringify(snap);
    if (json === this.mcpLast) return true;
    this.mcpLast = json;
    try {
      await be.mcpSync(snap);
      return true;
    } catch {
      this.mcpLast = '';
      return false;
    }
  }

  /** Creates a new account: prepares its folder (shared history) and opens `claude` for the login. */
  async addAccount(name: string): Promise<void> {
    const dir = `${this.home.replace(/\\/g, '/')}/.claude-${slug(name)}`;
    await be.prepareClaudeDir(dir.replace(/\//g, '\\'));
    const acc: Account = {
      id: uid('acc'), name: name.trim(), dir: dir.replace(/\//g, '\\'), isDefault: false, provider: 'claude',
      color: ACCOUNT_COLORS[this.accounts.length % ACCOUNT_COLORS.length],
    };
    this.accounts.push(acc);
    this.ignoredDirs = this.ignoredDirs.filter((d) => d.replace(/\\/g, '/').toLowerCase() !== acc.dir.replace(/\\/g, '/').toLowerCase());
    this.persist();
    this.toast(t('store.toast.accountCreated', { name: acc.name }));
    this.open({ kind: 'claude', accountId: acc.id });
  }

  // ---------- Codex and opencode accounts ----------

  /** Checks what's installed (only whether the program and folders exist; nothing inside is read). */
  async detectProviders(): Promise<void> {
    try { this.providers = await be.providerDetect(); } catch { this.providers = null; }
    if (this.syncAgyAccounts() > 0) this.persist();
  }

  /** Adds the Antigravity accounts found on disk (~/.gemini and ~/.antigravity-*) that aren't listed or removed. Returns how many. */
  private syncAgyAccounts(): number {
    if (!this.providers || !be.inTauri) return 0; // the browser demo has its own made-up accounts
    const found = agyAccountsToAdd(this.accounts, this.ignoredDirs,
      { defaultDir: this.providers.antigravityDir, dirs: this.providers.antigravityDirs }, t('dialogs.account.defaultNameAntigravity'));
    for (const f of found) {
      const acc: Account = {
        id: uid('acc'), name: f.name, dir: f.dir, isDefault: f.isDefault, provider: 'antigravity',
        color: ACCOUNT_COLORS[this.accounts.length % ACCOUNT_COLORS.length],
      };
      this.accounts.push(acc);
      void this.refreshProviderStatus({ id: acc.id, force: true });
    }
    return found.length;
  }

  /** Does the provider's "default" account (no environment variable) already exist? */
  hasDefaultAccount(provider: Provider): boolean {
    return this.accounts.some((a) => providerOf(a) === provider && a.isDefault);
  }

  /**
   * Creates a Codex or opencode account. `useDefault` = the user's usual folder (~/.codex, opencode data)
   * untouched; otherwise a new folder `~.codex-<name>` / `~.opencode-<name>` (Codex: with `cli_auth_credentials_store = "file"`
   * in ITS config.toml). Opens nothing: the dialog offers "Sign in" afterwards.
   */
  async addProviderAccount(provider: Exclude<Provider, 'claude'>, name: string, opts: { useDefault?: boolean } = {}): Promise<Account> {
    const useDefault = !!opts.useDefault && !this.hasDefaultAccount(provider);
    let dir: string;
    if (useDefault) {
      // kinds: the usual folder the backend found for this kind, or the one its descriptor names (~\.codex, ~\.gemini...).
      dir = this.providers?.kinds?.[provider]?.dir ?? defaultDirOf(kindOf(provider), this.home);
    } else {
      dir = accountDir(provider, this.home, name);
      await be.providerPrepare(provider, dir);
    }
    const acc: Account = {
      id: uid('acc'), name: name.trim(), dir, isDefault: useDefault, provider,
      color: ACCOUNT_COLORS[this.accounts.length % ACCOUNT_COLORS.length],
    };
    this.accounts.push(acc);
    this.persist();
    this.toast(t('store.toast.providerAccountCreated', { name: accountTitle(acc) }));
    void this.refreshProviderStatus({ id: acc.id, force: true });
    return acc;
  }

  /** Opens a terminal with the provider's sign-in (codex login / opencode auth login) and that account's environment. */
  signIn(accountId: string, target?: { col: number; row: number }): void {
    this.open({ kind: 'account', accountId, login: true }, target);
  }

  /**
   * Asks the provider whether there is a session (codex login status / opencode auth list, with the account's environment).
   * Only stores the verdict. Without `force` it respects a 30 s minimum per account. Never more than one runs at a time.
   */
  async refreshProviderStatus(opts: { id?: string; force?: boolean; provider?: Provider; gapMs?: number } = {}): Promise<void> {
    const now = Date.now();
    // Antigravity goes to the network (`agy usage`): at most one automatic query per minute and account.
    const gap = (a: Account) => Math.max(opts.gapMs ?? 0, providerOf(a) === 'antigravity' ? AGY_MIN_GAP_MS : STATUS_MIN_GAP_MS);
    const due = checkable(this.accounts).filter((a) =>
      (!opts.id || a.id === opts.id) && (!opts.provider || providerOf(a) === opts.provider)
      && !this.statusChecking[a.id] && shouldRefresh(this.providerStatus[a.id], now, !!opts.force, gap(a)));
    for (const a of due) {
      this.statusChecking[a.id] = true;
      try {
        const raw = await be.providerStatus(providerOf(a) as Exclude<Provider, 'claude'>, a.dir, a.isDefault);
        if (this.accountById(a.id)) this.providerStatus[a.id] = toProviderEntry(raw, Date.now());
      } catch {
        if (this.accountById(a.id)) this.providerStatus[a.id] = toProviderEntry(null, Date.now());
      } finally {
        delete this.statusChecking[a.id];
      }
    }
  }

  get agyAccounts(): Account[] { return this.accounts.filter((a) => providerOf(a) === 'antigravity'); }

  /**
   * Quota of Antigravity accounts: one pass at startup and then every minute it checks which account has gone longer than
   * the usage query interval (`usageQueryMin`, the same pace as the Claude bars) without refreshing. Never more than
   * one automatic query per minute and account (`AGY_MIN_GAP_MS`); manually (Check / refresh) there is no minimum.
   */
  armAgyQuota(): void {
    window.clearInterval(this.agyTimer);
    const tick = () => {
      if (!this.agyAccounts.length) return;
      void this.refreshProviderStatus({ provider: 'antigravity', gapMs: clampIntervalMin(this.settings.usageQueryMin) * 60_000 });
    };
    tick();
    this.agyTimer = window.setInterval(tick, 60_000);
  }

  /** Opens Claude with the account dictated by the chosen policy, or by a tag's queue and policy when `tagId` is given.
   *  `opts`: the folder and name from the New session dialog. Returns whether a pane was opened (no account to pick: a notice). */
  openAuto(target?: { col: number; row: number }, tagId?: string, opts: NS.NameReq & { cwd?: string } = {}): boolean {
    const now = Date.now() / 1000;
    // A limit notice seen earlier (also before a restart) counts like a full window.
    const cands = this.claudeAccounts.map((acc) => ({ acc, loggedIn: !!this.profileOf(acc)?.loggedIn, quota: withLimitNotice(this.quota[acc.id], this.marks[acc.id], now) }));
    let pick;
    if (tagId) {
      const tag = this.accountTags.find((x) => x.id === tagId);
      if (!tag) return false;
      // Token-only members are not candidates here (they have no folder): only the folder ones.
      pick = TG.chooseForTag($state.snapshot(tag) as AccountTag, cands, now);
      if (!pick) { this.toast(t('store.toast.tagNoAccount', { tag: tag.name })); return false; }
      this.setTags(TG.markUsed(this.tagsCopy(), tag.id, pick.acc.id)); // the tag's own pointer; the global one stays as it was
    } else {
      pick = pickAccount(this.settings.accountPolicy, cands, this.settings.lastAccountId, now);
      if (!pick) { this.toast(t('store.toast.noAccountLoggedIn')); return false; }
      this.settings.lastAccountId = pick.acc.id;
    }
    this.toast(t('store.toast.accountPicked', { name: displayName(pick.acc.name), reason: pick.reason }));
    this.open({ kind: 'claude', accountId: pick.acc.id, ...(tagId ? { tagId } : {}), ...(opts.cwd ? { cwd: opts.cwd } : {}), ...(opts.name ? { name: opts.name, autoName: opts.autoName } : {}) }, target);
    return true;
  }

  /** Status bar list of the active tab: a custom list, or `undefined` to go back to the global one. */
  setTabStatusItems(list: ItemId[] | undefined): void {
    const w = this.active;
    if (!w) return;
    if (list) w.statusBarItems = cleanOverride(list); else delete w.statusBarItems;
    this.persist();
  }

  setPolicy(p: AccountPolicy): void { this.settings.accountPolicy = p; this.persist(); }

  // ---------- account tags (the logic is pure: see acctags.ts) ----------

  private tagsCopy(): AccountTag[] { return $state.snapshot(this.accountTags) as AccountTag[]; }
  private setTags(tags: AccountTag[]): void { this.accountTags = tags; this.persist(); }

  /** Creates a tag; returns its id, or why it wasn't created. */
  addTag(name: string): { id: string } | { error: TagError } {
    const r = TG.addTag(this.tagsCopy(), name);
    if (!r.ok) return { error: r.error };
    this.setTags(r.tags);
    return { id: r.id };
  }
  renameTag(id: string, name: string): TagError | null {
    const r = TG.renameTag(this.tagsCopy(), id, name);
    if (!r.ok) return r.error;
    this.setTags(r.tags);
    return null;
  }
  /** Deleting a tag also takes it off the panes opened with it and off the hosts that had it as their default. */
  removeTag(id: string): void {
    this.accountTags = TG.removeTag(this.tagsCopy(), id);
    this.pruneAccountRefs();
    this.persist();
  }
  setTagPolicy(id: string, p: TagPolicy): void { this.setTags(TG.setTagPolicy(this.tagsCopy(), id, p)); }
  setTagRotate(id: string, on: boolean): void { this.setTags(TG.setTagRotate(this.tagsCopy(), id, on)); }
  /** Only Claude accounts can be members, folder or token-only (`pruneTags` drops anything else). */
  setTagMember(id: string, accountId: string, on: boolean): void {
    this.setTags(TG.pruneTags(TG.setMember(this.tagsCopy(), id, accountId, on), this.accounts, this.sshOnlyAccounts));
  }

  /** Tags with at least one folder Claude account: the only ones a LOCAL Claude can be opened with (sidebar and grid chips). */
  get localTags(): AccountTag[] {
    const local = new Set(this.claudeAccounts.map((a) => a.id));
    return this.accountTags.filter((tg) => tg.accounts.some((id) => local.has(id)));
  }

  /** Pane tags and host defaults that name a tag or account that no longer exists are dropped (panes of every tab). */
  private pruneAccountRefs(): void {
    const tags = new Set(this.accountTags.map((x) => x.id));
    for (const w of this.workspaces) for (const p of w.panes) if (p.tagId !== undefined && !tags.has(p.tagId)) delete p.tagId;
    const hosts = pruneHostDefaults({ hosts: this.hosts, accounts: this.accounts, accountTags: this.accountTags, sshOnlyAccounts: this.sshOnlyAccounts });
    hosts.forEach((h, i) => { if (h !== this.hosts[i]) delete this.hosts[i].claudeAccount; });
    // An account's own login on a host names an existing Claude account (removing one by hand also signs it out: removeAccount).
    const claudeIds = new Set(this.linkable.map((a) => a.id.toLowerCase()));
    for (const h of this.hosts) for (const id of h.claudeLogins ?? []) if (!claudeIds.has(id.toLowerCase())) this.forgetHostLogin(h, id);
    // Subscription links to an account that is gone (or that is not a Claude account) go too.
    const ids = this.linkable.map((a) => a.id);
    const keep = (list: { id: string; sameAs?: string }[]) => pruneSameAs(list, ids).forEach((x, i) => { if (x !== list[i]) delete list[i].sameAs; });
    keep(this.accounts.filter((a) => providerOf(a) === 'claude'));
    keep(this.sshOnlyAccounts);
    for (const a of this.accounts) if (a.sameAs !== undefined && providerOf(a) !== 'claude') delete a.sameAs;
  }

  /** The account is limited by something Orchestra keeps (a notice seen, or a remote report): the menus offer to clear it. A
   *  limit that only comes from its quota file is not offered (that file is Claude Code's own and is read again anyway). */
  hasLimitMark(accountId: string): boolean {
    if ((this.marks[accountId] ?? 0) > this.nowSec) return true;
    // `limitOf` reads the merged (reactive) quota, so the button follows a report as soon as it arrives. A subscription group
    // shares its quota: a report of any member counts.
    return this.groupOf(accountId).some((id) => !!this.remote.remoteQuota(id)) && this.limitOf(accountId).limited;
  }
  /** "Clear limit mark": the notice mark and the remote report go, so the account counts as free again for the rotation and
   *  the menus until new data says otherwise (its quota file still applies at the next read). */
  clearLimit(accountId: string): void {
    // The whole subscription group: they share the mark and the quota, so clearing one alone would come back at once.
    const q = { ...this.quota };
    for (const id of this.groupOf(accountId)) { this.forgetLimits(id); delete q[id]; }
    this.quota = q;
    this.persist();
    void this.pollQuota();
  }
  private forgetMark(id: string): void {
    if (id in this.limitedUntil) { const m = { ...this.limitedUntil }; delete m[id]; this.limitedUntil = m; }
  }

  /** An account's limit state for the account menus (a notice seen, or a full window), and when it frees up. */
  limitOf(accountId: string): LimitState {
    return limitState(this.quota[accountId], this.marks[accountId], this.nowSec);
  }
  shiftTagMember(id: string, accountId: string, delta: -1 | 1): void { this.setTags(TG.shiftMember(this.tagsCopy(), id, accountId, delta)); }

  renameAccount(id: string, name: string): void {
    const a = this.accountById(id);
    if (a && name.trim()) { a.name = name.trim(); this.persist(); }
  }

  /** An account's own environment variables (applied to its new or restarted terminals). */
  setAccountEnv(id: string, rows: EnvRow[]): void {
    const a = this.accountById(id);
    if (!a) return;
    const env = cleanEnvRows(rows);
    if (env.length) a.env = env; else delete a.env;
    this.persist();
  }

  /** Settings shortcut: adds or removes CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 from the global list. */
  setCodeMode(on: boolean): void {
    this.setting('agentEnv', setCodeMode($state.snapshot(this.settings.agentEnv) as EnvRow[], on));
  }

  /** Settings shortcut: Claude subagent cap in the global list (empty = remove it; an invalid value changes nothing). */
  setSubagents(key: SubagentEnv, value: string): void {
    this.setting('agentEnv', setSubagents($state.snapshot(this.settings.agentEnv) as EnvRow[], key, value));
  }

  /** Account ids whose removal is waiting for the vault (a second click must not start a second one). */
  private removing = new Set<string>();

  /** Removes the account from Orchestra's list. Doesn't touch the folder; it isn't re-added by itself when scanning. Its token
   *  goes first, awaited (ACC-05): if Credential Manager refuses, the account stays, so its card can still remove the token. */
  async removeAccount(id: string): Promise<void> {
    if (this.removing.has(id) || !this.accountById(id)) return;
    this.removing.add(id);
    let gone: DeleteOutcome;
    try { gone = await deleteTokenFor(tokenKey(id), !!this.accountById(id)?.hasToken, be.secretDelete); } finally { this.removing.delete(id); }
    const acc = this.accountById(id); // read again: the list may have changed meanwhile
    if (!acc) return;
    if (!gone.ok) { this.toast(t('store.toast.removeTokenFailed', { name: displayName(acc.name), error: gone.error })); return; }
    if (gone.warning && providerOf(acc) === 'claude') this.toast(t('store.toast.removeTokenUnsure', { name: displayName(acc.name), error: gone.warning }));
    const loginHosts = this.hostsWithLogin(id), loginPanes = this.livePlainLoginPanes(id); // before the prune and the demotion
    this.relinkBefore(id);
    this.accounts = this.accounts.filter((a) => a.id !== id);
    delete this.providerStatus[id];
    // "Ignored" belongs to the scans (~/.claude*, Antigravity folders): Codex and opencode aren't added by themselves.
    // kinds: the scanned ones are Claude's and the kinds whose signed-in folders are recognised on disk (`ownDirMarker`).
    const kind = kindOf(providerOf(acc));
    const scanned = kind.account.manager === 'claude' || !!kind.account.ownDirMarker;
    if (scanned && !this.ignoredDirs.includes(acc.dir)) this.ignoredDirs.push(acc.dir);
    if (this.settings.lastAccountId === id) this.settings.lastAccountId = undefined;
    if (this.settings.lastRemoteAccountId === id) this.settings.lastRemoteAccountId = undefined;
    this.accountTags = TG.pruneTags(this.tagsCopy(), this.accounts, this.sshOnlyAccounts);
    this.forgetLimits(id);
    this.pruneAccountRefs();
    this.demoteFor(id);
    this.signOutEverywhere(loginHosts, id, displayName(acc.name), loginPanes);
    this.persist();
    this.toast(t('store.toast.accountRemoved', { name: displayName(acc.name) }));
  }

  /** Validated limit marks and remote reports (acclimits.ts) for the Claude accounts that exist now; the others are dropped. */
  private seedLimits(raw: unknown): void {
    const lim = normalizeLimits(raw, [...this.claudeAccounts.map((a) => a.id), ...this.sshOnlyAccounts.map((a) => a.id)], Date.now() / 1000);
    this.limitedUntil = lim.limitedUntil;
    this.remote.replaceQuota(lim.remoteQuota);
  }

  // ---------- subscription groups (subgroups.ts) ----------

  /** Every Claude account that can be linked: folder Claude accounts and token-only ones. */
  private get linkable(): { id: string; sameAs?: string }[] { return [...this.claudeAccounts, ...this.sshOnlyAccounts]; }
  /** `id`'s subscription group, itself included. */
  groupOf(id: string): string[] { return quotaGroup(this.linkable, id); }
  /** The other accounts of `id`'s subscription. */
  private sameSub(id: string): string[] { return sameSubscription(this.linkable, id); }

  /** Before removing account `id`: links that point at it are re-pointed so the rest of its group stays together. */
  private relinkBefore(id: string): void {
    for (const [aid, to] of relinkWithout(this.linkable, id)) {
      const a = this.claudeAccounts.find((x) => x.id === aid) ?? this.sshOnlyAccounts.find((x) => x.id === aid);
      if (!a) continue;
      if (to) a.sameAs = to; else delete a.sameAs;
    }
  }

  /** "Same subscription as…" on an account card: links `id` to `target` (another Claude account, folder or token-only), or
   *  unlinks it (`undefined`). Linked accounts share their quota and limit mark; rotation never moves between them. */
  setSameAs(id: string, target: string | undefined): void {
    const a = this.claudeAccounts.find((x) => x.id === id) ?? this.sshOnlyAccounts.find((x) => x.id === id);
    if (!a) return;
    if (target !== undefined && (target === id || !this.linkable.some((x) => x.id === target))) return;
    if (target) a.sameAs = target; else delete a.sameAs;
    this.persist();
    void this.pollQuota();
  }

  /** A removed account's limit mark and remote usage go with it. */
  private forgetLimits(id: string): void {
    this.forgetMark(id);
    this.remote.dropQuota(id);
  }

  /** Re-reads the ~/.claude* folders and the Antigravity ones, and adds the missing accounts. */
  async rescanAccounts(): Promise<void> {
    try { this.profiles = await be.claudeProfiles(); } catch (e) { this.toast(t('store.toast.scanFailed', { error: String(e) })); return; }
    try { this.providers = await be.providerDetect(); } catch { /* keeps the last detection */ }
    const before = this.accounts.length;
    this.syncAccounts();
    this.syncAgyAccounts();
    this.persist();
    const n = this.accounts.length - before;
    this.toast(n === 0 ? t('store.toast.nothingNew')
      : n === 1 ? t('store.toast.foundAccountsOne', { n }) : t('store.toast.foundAccountsMany', { n }));
  }

  /** Stops ignoring the removed folders and scans them again. */
  async restoreIgnored(): Promise<void> {
    this.ignoredDirs = [];
    await this.rescanAccounts();
  }

  /** Switches a Claude pane's subscription: relaunches `claude --resume <id>` with the other account if it has the session; otherwise, a new Claude. */
  async switchAccount(paneId: string, accountId: string): Promise<void> {
    const acc = this.accountById(accountId);
    const pane = this.paneById(paneId); // any tab, not only the active one
    if (!acc || !pane || pane.kind !== 'agent' || providerOf(acc) !== 'claude') return;
    if (!this.lockPane(pane.id)) return;
    try {
      const from = pane.ref;
      // With a known session and its transcript in the new account's folder, THAT one is resumed (not "the folder's latest").
      const sid = this.liveSessionId(pane);
      let resumeId: string | undefined;
      if (sid) { try { if (await be.claudeSessionExists(acc.dir, sid)) resumeId = sid; } catch { /* new */ } }
      // Closed, switched or on another conversation while the disk was checked.
      if (this.paneById(pane.id) !== pane || pane.ref !== from || this.liveSessionId(pane) !== sid) return;
      // An account outside the pane's tag takes the pane out of it: rotation must not bring it back to the tag you left.
      // Applied before the relaunch, which saves the pane already pointing at the new account.
      const tag = TG.tagAfterSwitch(this.accountTags, pane.tagId, acc.id);
      if (tag) pane.tagId = tag; else delete pane.tagId;
      // Without that session in the new account, a NEW conversation: `--continue` would resume "the folder's latest", which with several
      // panes in the same folder is another pane's.
      await this.relaunchOn(pane, acc, resumeId);
      this.toast(t(resumeId ? 'store.toast.paneSwitched' : 'store.toast.paneSwitchedFresh', { name: displayName(acc.name) }));
    } finally {
      this.rotating.delete(pane.id);
    }
  }

  /** One account change at a time per pane (manual switch, "Next account in tag", rotation on limit): two relaunches racing
   *  could leave the pane naming one account while its process runs on another. false = another one is running (said). */
  private lockPane(id: string): boolean {
    if (this.rotating.has(id)) { this.toast(t('store.toast.paneSwitchBusy')); return false; }
    this.rotating.add(id);
    return true;
  }

  /** The pane's account tag, if it still exists. */
  tagOf(pane: Pick<Pane, 'tagId'>): AccountTag | undefined {
    return pane.tagId ? this.accountTags.find((x) => x.id === pane.tagId) : undefined;
  }

  /**
   * "Next account in tag" (pane header): the pane continues now on the next free account of its tag, by the tag's queue and
   * policy, preferring one that has a copy of its conversation (resumed); if none has it, a new conversation on the first one.
   * It relaunches Claude, so with a turn running or text typed in the prompt it only goes ahead with `force` (the button asks
   * again); returns 'busy' then. Works whether or not rotation on limit is on: it is a manual action.
   */
  async nextInTag(paneId: string, force = false): Promise<'busy' | void> {
    const pane = this.paneById(paneId);
    if (!pane) return;
    if (pane.remote) return this.nextInTagRemote(pane, force);
    const tag = this.tagOf(pane);
    const from = this.accountById(pane.ref);
    if (!tag || !from || !this.rotatable(pane)) return;
    const busy = () => this.agentOf(pane.id)?.status === 'busy' || !!this.drafts.get(pane.id)?.draft;
    if (busy() && !force) return 'busy';
    if (!this.lockPane(pane.id)) return;
    try {
      const nowSec = Date.now() / 1000;
      const sid = this.liveSessionId(pane);
      const cands = this.claudeAccounts.map((acc) => ({ acc, loggedIn: !!this.profileOf(acc)?.loggedIn, quota: withLimitNotice(this.quota[acc.id], this.marks[acc.id], nowSec) }));
      const snap = $state.snapshot(tag) as AccountTag;
      const skipped: string[] = [];
      let first: Account | undefined;
      let to: Account | undefined;
      let resumeId: string | undefined;
      for (let i = 0; i < cands.length && !to; i++) {
        const pick = TG.chooseForTag(snap, cands, nowSec, { exclude: [from.id, ...this.sameSub(from.id), ...skipped], after: from.id });
        if (!pick || pick.exhausted) break;
        first ??= pick.acc;
        if (!sid) { to = pick.acc; break; }
        let exists = false;
        try { exists = await be.claudeSessionExists(pick.acc.dir, sid); } catch { /* unchecked = not this one */ }
        if (exists) { to = pick.acc; resumeId = sid; } else skipped.push(pick.acc.id);
      }
      to ??= first;
      if (!to) { this.toast(t('store.toast.nextInTagNone', { tag: tag.name })); return; }
      // Checked again after the disk checks: closed, switched, out of the tag, another conversation, or busy meanwhile.
      if (this.paneById(pane.id) !== pane || pane.ref !== from.id || pane.tagId !== tag.id || this.liveSessionId(pane) !== sid) return;
      if (busy() && !force) return 'busy';
      this.setTags(TG.markUsed(this.tagsCopy(), tag.id, to.id));
      await this.relaunchOn(pane, to, resumeId);
      this.toast(t(resumeId ? 'store.toast.paneSwitched' : 'store.toast.paneSwitchedFresh', { name: displayName(to.name) }));
    } finally {
      this.rotating.delete(pane.id);
    }
  }

  /** What a rotation records of a pane when it decides: prompts sent so far and the current process. Any change by the time
   *  it would replace the pane means new work started (or the process changed), and that pane is not replaced. */
  private turnOf(id: string): TurnMark { return { submits: this.submits.get(id) ?? 0, startedAt: this.live[id]?.startedAt }; }

  /** The conversation the pane has open now (learnt by the agent scan), if any. */
  private liveSessionId(pane: Pane): string | undefined {
    return pane.lastSession && !pane.lastSession.ended && isSessionId(pane.lastSession.id) ? pane.lastSession.id : undefined;
  }

  /** Relaunches a Claude pane on `acc`, resuming `resumeId` when given. `banner` = the local line written above the new process.
   *  `proceed`: asked right before the new process replaces the old one; false = nothing changes (returns false). */
  private async relaunchOn(pane: Pane, acc: Account, resumeId: string | undefined, banner?: string, proceed?: () => boolean): Promise<boolean> {
    const prev = { spec: pane.spec, ref: pane.ref, title: pane.title, lastSession: pane.lastSession };
    pane.spec = claudeSpec(acc, { cwd: pane.spec.cwd, resumeId, settingsPath: this.usageSettings || undefined, mcpConfig: this.mcpConfigPath });
    pane.ref = acc.id;
    this.retitle(pane);
    // The resumed conversation now lives under the new account: a Restart (or reopening Orchestra) before the next scan
    // must still resume it (`resumeCandidate` compares the folder). And the old claude going away is not "the user quit".
    if (resumeId) pane.lastSession = { id: resumeId, dir: acc.dir, since: Date.now() };
    this.claudeSeen.delete(pane.id);
    this.persist();
    const o = await T.restart($state.snapshot(pane) as Pane, banner, proceed);
    // Failed: the pane already shows it (exited, on the new account's command, so Restart retries it); the callers say so.
    if (o.kind === 'failed') throw new Error(o.error);
    if (!(o.kind === 'cancelled' && o.reason === 'declined')) return true; // (a newer launch or a close took over otherwise)
    if (this.paneById(pane.id) === pane) {
      pane.spec = prev.spec; pane.ref = prev.ref; pane.title = prev.title;
      if (prev.lastSession) pane.lastSession = prev.lastSession; else delete pane.lastSession;
      this.persist();
    }
    return false;
  }

  // ---------- rotation on usage limit (autorotate.ts) ----------

  /** A Claude pane on a Claude account: the only ones that rotate. */
  private rotatable(pane: Pane | undefined): pane is Pane {
    if (!pane || pane.kind !== 'agent') return false;
    const acc = this.accountById(pane.ref);
    return !!acc && providerOf(acc) === 'claude';
  }

  /** The user sent a prompt in a pane: from now on a NEW limit notice may come, below the row where it was sent. Not before
   *  the pane's Claude has been seen idle with a conversation since it started: an Enter while `--resume` is still drawing the
   *  old conversation (or in a startup dialog) would make the replayed notice look new. */
  private limitArm(id: string): void {
    const p = this.paneById(id);
    if (!this.settings.autoRotateOnLimit || !this.limitReady.has(id) || !(this.rotatable(p) || this.remoteRotatable(p))) return;
    T.markSubmit(id);
    const tail = T.tailSinceMark(id);
    if (tail) this.limitWatch.set(id, watchSubmit(this.limitWatch.get(id), limitLines(tail).length, Date.now()));
  }

  /** In each agent scan: looks for a new limit notice in the Claude panes that sent a prompt, and acts on it. */
  private limitCheck(found: be.AgentInfo[]): void {
    if (!this.settings.autoRotateOnLimit) { this.limitWatch.clear(); this.limitReady.clear(); return; }
    const now = Date.now();
    for (const a of found) {
      if (a.agent !== 'claude' || this.rotating.has(a.paneId)) continue;
      if (a.status === 'idle' && a.sessionId) this.limitReady.add(a.paneId);
      const w = this.limitWatch.get(a.paneId);
      if (!w || (!w.armed && !w.pending)) continue; // nothing to look for: the buffer isn't even read
      const pane = this.paneById(a.paneId);
      if (!this.rotatable(pane)) continue;
      const tail = T.tailSinceMark(a.paneId);
      const lines = tail ? limitLines(tail) : [];
      const draft = !!this.drafts.get(a.paneId)?.draft;
      const r = watchScan(w, { count: tail ? lines.length : null, line: lines.at(-1) ?? null, idle: a.status === 'idle', draft, now });
      this.limitWatch.set(a.paneId, r.state);
      // Said once, when the switch starts waiting for the prompt to be empty.
      if (r.state.pending && !w.pending && draft) this.rotateNotice(t('store.autoRotate.deferred', { name: displayName(this.accountById(pane.ref)?.name ?? '') }));
      if (r.act) void this.onLimitNotice(pane, r.act.line, r.act.at);
    }
  }

  /** A Claude pane showed a new usage-limit notice (seen at `seenAt`, ms): its account counts as limited until the time it
   *  says, and the pane continues its conversation on the next free account (or stays, saying why). */
  private async onLimitNotice(pane: Pane, line: string, seenAt: number): Promise<void> {
    const from = this.accountById(pane.ref);
    if (!from || this.rotating.has(pane.id)) return;
    this.rotating.add(pane.id);
    const turn = this.turnOf(pane.id);
    try {
      const nowSec = Date.now() / 1000;
      const until = limitUntilSec(line, this.quota[from.id]?.sevenDay?.resetsAt, new Date(seenAt));
      // Saved for this account only; its subscription group reads it through `marks` (one plan, one quota).
      this.limitedUntil = { ...pruneLimited(this.limitedUntil, nowSec), [from.id]: until };
      this.persist(); // the mark survives a restart (accountLimits)
      const sameSub = this.sameSub(from.id);
      const name = displayName(from.name);
      const time = fmtWhen(until);
      // A pane opened with a tag rotates inside it, and only while that tag's own switch is on too.
      const tag = this.tagOf(pane);
      if (tag && !TG.tagRotates(tag, this.settings.autoRotateOnLimit)) { this.rotateNotice(t('store.autoRotate.tagOff', { name, tag: tag.name, time })); return; }
      const sid = this.liveSessionId(pane);
      if (!sid) { this.rotateNotice(t('store.autoRotate.noSession', { name, time })); return; }
      const cands = this.claudeAccounts.map((acc) => ({ acc, loggedIn: !!this.profileOf(acc)?.loggedIn, quota: this.quota[acc.id] }));
      const snap = tag ? ($state.snapshot(tag) as AccountTag) : undefined;
      // An account without a copy of the conversation is skipped (only for this choice) and the next one is tried.
      const skipped: Record<string, number> = {};
      let to: Account | undefined;
      let missing: Account | undefined;
      for (let i = 0; i < cands.length && !to; i++) {
        const choice: RotationChoice = snap
          ? nextAccountInTag(snap, cands, from.id, this.marks, nowSec, Object.keys(skipped), sameSub)
          : nextAccountOnLimit(this.settings.accountPolicy, cands, from.id, { ...this.marks, ...skipped }, nowSec, sameSub);
        if (choice.kind === 'none') {
          if (missing) { this.rotateNotice(t('store.autoRotate.notInTarget', { name, to: displayName(missing.name), time })); return; }
          const s = choice.soonest;
          this.rotateNotice(s && Number.isFinite(s.at)
            ? (tag ? t('store.autoRotate.allExhaustedInTag', { name, tag: tag.name, soonest: displayName(s.acc.name), wait: fmtDuration(s.at - nowSec) })
              : t('store.autoRotate.allExhausted', { name, soonest: displayName(s.acc.name), wait: fmtDuration(s.at - nowSec) }))
            : tag ? t('store.autoRotate.noOtherInTag', { name, tag: tag.name, time }) : t('store.autoRotate.noOther', { name, time }));
          return;
        }
        let exists = false;
        try { exists = await be.claudeSessionExists(choice.acc.dir, sid); } catch { /* unchecked = not this one */ }
        if (exists) to = choice.acc;
        else { missing ??= choice.acc; skipped[choice.acc.id] = Number.MAX_SAFE_INTEGER; }
      }
      if (!to) return;
      // The pane may have been closed, switched by hand or relaunched while the disk was checked, or the user may have
      // started typing: then the notice goes back to waiting (the next scan decides again).
      if (this.paneById(pane.id) !== pane || pane.ref !== from.id || this.liveSessionId(pane) !== sid || pane.tagId !== tag?.id) return;
      // Still allowed (rotation on limit, the tag's own switch and membership may have changed while the disk was checked)
      // and nothing new started: a prompt sent meanwhile (its draft is gone already) or Claude working again is never cut.
      // Asked now and again right before the new process replaces the old one.
      const target = to;
      const allowed = () => {
        if (!this.settings.autoRotateOnLimit) return false;
        if (!tag) return !pane.tagId;
        const cur = this.tagOf(pane); // read afresh: tags are replaced whole on any change
        return !!cur && cur.id === tag.id && TG.tagRotates(cur, this.settings.autoRotateOnLimit) && cur.accounts.includes(target.id);
      };
      const quiet = () => sameTurn(turn, this.turnOf(pane.id)) && this.agentOf(pane.id)?.status !== 'busy';
      if (!allowed()) { this.rotateNotice(t('store.autoRotate.withdrawn', { name })); return; }
      if (!quiet()) { this.rotateNotice(t('store.autoRotate.workStarted', { name, title: pane.title })); return; }
      if (this.drafts.get(pane.id)?.draft) {
        const w = this.limitWatch.get(pane.id);
        if (w) this.limitWatch.set(pane.id, { ...w, pending: { line, at: seenAt }, cooldownUntil: 0 });
        return;
      }
      const vars = { from: name, to: displayName(to.name), time };
      // A failed relaunch throws (T.restart already settled the pane: exited, so Restart is offered).
      const proceed = () => this.paneById(pane.id) === pane && allowed() && quiet() && !this.drafts.get(pane.id)?.draft;
      if (!(await this.relaunchOn(pane, to, sid, t('store.autoRotate.banner', vars), proceed))) {
        this.rotateNotice(allowed() ? t('store.autoRotate.workStarted', { name, title: pane.title }) : t('store.autoRotate.withdrawn', { name }));
        return;
      }
      if (tag) this.setTags(TG.markUsed(this.tagsCopy(), tag.id, to.id));
      this.rotateNotice(t('store.autoRotate.switched', vars));
    } catch (e) {
      this.rotateNotice(t('store.autoRotate.failed', { name: displayName(from.name), error: e instanceof Error ? e.message : String(e) }));
    } finally {
      this.rotating.delete(pane.id);
    }
  }

  /** Toast, and a Windows notification when the window is not in front (the switch may happen while you are away). */
  private rotateNotice(text: string): void {
    this.toast(text);
    if (this.settings.notifyQuota && typeof document !== 'undefined' && !document.hasFocus()) void be.notify(t('store.autoRotate.notifyTitle'), text).catch(() => {});
  }

  // ---------- Claude on SSH hosts: account switch and rotation (remoterotate.ts) ----------

  /** Every pane of every tab. */
  private get allPanes(): Pane[] { return this.workspaces.flatMap((w) => w.panes); }

  /** Accounts a remote pane can use without knowing its host (they hold a token). */
  get remoteTokenAccounts(): RemoteAccount[] { return tokenAccounts(this.accounts, this.sshOnlyAccounts); }

  /** The saved host of a remote pane. */
  private hostOfPane(p: Pane | undefined): Host | undefined { return p?.ref ? this.hosts.find((x) => x.id === p.ref) : undefined; }
  /** Accounts a remote pane on `h` can use: the ones holding a token and the ones signed in there with their own login. */
  remoteAccountsOn(h: Host | undefined): RemoteAccount[] { return remoteAccounts(this.accounts, this.sshOnlyAccounts, h); }
  /** The same, for what Orchestra picks by itself (Automatic, a tag, a rotation): an own login only once seen working. */
  private autoAccountsOn(h: Host | undefined): RemoteAccount[] { return autoRemoteAccounts(this.accounts, this.sshOnlyAccounts, h); }
  /** Can a remote pane of host `h` launch with account `id` (a token, or its own login there)? */
  private launchableOn(id: string | undefined, h: Host | undefined): RemoteAccount | undefined { return launchableAccount(this.accounts, this.sshOnlyAccounts, id, h); }
  /** The pane last ran with its account's own login, and its host no longer lists it (its launches are refused). */
  loginLostOn(p: Pane): boolean { return !!p.remote && loginLost(this.hostOfPane(p), p.remote); }
  /** The accounts a pane's account menu offers (its host's). */
  remoteAccountsFor(p: Pane): RemoteAccount[] { return this.remoteAccountsOn(this.hostOfPane(p)); }

  /** The panes an account change of `pane` moves (its host's panes too when they share one account). */
  private remoteMates(pane: Pane): Pane[] {
    const h = pane.ref ? this.hosts.find((x) => x.id === pane.ref) : undefined;
    return panesToMove(this.allPanes, pane, !!h?.claudeShared);
  }

  /** Relaunching this remote pane now would cut a turn, an answer Claude waits for, output still coming, or unsent text. */
  private remoteBusyNow(p: Pane): boolean {
    // Detached: its Claude keeps running unseen (maybe mid-turn), and a switch ends its session.
    if (p.sleep === 'detached') return true;
    if (this.live[p.id]?.state !== 'running') return false;
    return remoteBusy({ status: this.remote.program(p.id)?.status, quietMs: Date.now() - (this.lastOut.get(p.id) ?? 0), draft: !!this.drafts.get(p.id)?.draft });
  }

  /** All the locks or none (one account change at a time per pane). Taken synchronously, before any wait. */
  private lockAll(panes: Pane[], quiet = false): boolean {
    if (panes.some((p) => this.rotating.has(p.id))) { if (!quiet) this.toast(t('store.toast.paneSwitchBusy')); return false; }
    for (const p of panes) this.rotating.add(p.id);
    return true;
  }
  private unlockAll(panes: Pane[]): void { for (const p of panes) this.rotating.delete(p.id); }

  /**
   * Manual account switch of a remote Claude pane (its account menu): the same conversation continues with `accountId`'s token
   * (the transcript is on the server, so `--resume` works whatever the token). When its host shares one account, every remote
   * Claude pane of that host moves, each with its own conversation. If any of them is busy (see `remoteBusyNow`) it only goes
   * ahead with `force`: returns 'busy' and the pane shows a strip that lists them and asks.
   */
  async switchRemote(paneId: string, accountId: string, force = false): Promise<'busy' | void> {
    const pane = this.paneById(paneId);
    if (!pane?.remote || pane.remote.agent) return; // Codex / opencode panes have no Orchestra account
    if (!this.settings.remoteClaude) { this.toast(t('store.toast.remoteClaudeOff')); return; }
    // The server's own login is a choice too (no token): it has no quota, is in no tag and is never picked by a rotation.
    const acc: SwitchTarget | undefined = isServerLogin(accountId)
      ? { id: SERVER_LOGIN, name: t('remote.session.serverLogin') }
      : this.launchableOn(accountId, this.hostOfPane(pane));
    if (!acc) { this.toast(t('store.toast.noTokenAccount')); return; }
    const mates = this.remoteMates(pane);
    const busy = mates.filter((p) => this.remoteBusyNow(p));
    if (busy.length && !force) {
      this.switchAsk = { paneId, accountId, name: displayName(acc.name), busy: busy.map((p) => p.title) };
      return 'busy';
    }
    if (this.switchAsk?.paneId === paneId) this.switchAsk = null;
    if (!this.lockAll(mates)) return;
    try {
      // Each pane keeps its own tag when the account is in it, and leaves it otherwise (tagAfterSwitch).
      const { moved, left } = await this.moveRemote(mates, acc, (p) => TG.tagAfterSwitch(this.accountTags, p.tagId, acc.id));
      if (moved > 0) this.toast(moved > 1 ? t('store.toast.hostSwitched', { name: displayName(acc.name), n: moved }) : t('store.toast.paneSwitched', { name: displayName(acc.name) }));
      if (moved > 0 && left.length) this.toast(t('store.toast.switchPartial', { names: left.join(', ') }));
    } finally {
      this.unlockAll(mates);
    }
  }

  /** The busy strip's "Switch anyway": exactly the account the strip named. */
  confirmSwitch(): void {
    const a = this.switchAsk;
    this.switchAsk = null;
    if (!a) return;
    const pane = this.paneById(a.paneId);
    if (a.next && pane) void this.nextInTagRemote(pane, true, a.accountId);
    else void this.switchRemote(a.paneId, a.accountId, true);
  }

  /** "Next account in tag" on a remote pane: the tag's next free member that holds a token (never the pane's subscription).
   *  `to`: the member the busy strip named (it is used if it still is one, holds a token and is free). */
  private async nextInTagRemote(pane: Pane, force: boolean, to?: string): Promise<'busy' | void> {
    const tag = this.tagOf(pane);
    const accs = this.autoAccountsOn(this.hostOfPane(pane));
    const from = pane.remote?.agent ? undefined : pane.remote?.accountId;
    if (!tag || !from || !this.settings.remoteClaude) return;
    const nowSec = Date.now() / 1000;
    const marks = this.marks;
    const cands = accs.map((acc) => ({ acc, loggedIn: true, quota: withLimitNotice(this.quota[acc.id], marks[acc.id], nowSec) }));
    const exclude = [from, ...this.sameSub(from)];
    const named = to && tag.accounts.includes(to) && !exclude.includes(to) ? cands.find((c) => c.acc.id === to) : undefined;
    const pick = named && !exhausted(named.quota, nowSec) ? { acc: named.acc, exhausted: false }
      : TG.chooseForTag($state.snapshot(tag) as AccountTag, cands, nowSec, { exclude, after: from });
    if (!pick || pick.exhausted) { this.toast(t('store.toast.nextInTagNone', { tag: tag.name })); return; }
    const mates = this.remoteMates(pane);
    const busy = mates.filter((p) => this.remoteBusyNow(p));
    if (busy.length && !force) {
      this.switchAsk = { paneId: pane.id, accountId: pick.acc.id, name: displayName(pick.acc.name), busy: busy.map((p) => p.title), next: true };
      return 'busy';
    }
    if (this.switchAsk?.paneId === pane.id) this.switchAsk = null;
    if (!this.lockAll(mates)) return;
    try {
      const { moved, left } = await this.moveRemote(mates, pick.acc, (p) => (p === pane ? tag.id : TG.tagAfterSwitch(this.accountTags, p.tagId, pick.acc.id)));
      if (!moved) return;
      this.setTags(TG.markUsed(this.tagsCopy(), tag.id, pick.acc.id));
      this.toast(t('store.toast.paneSwitched', { name: displayName(pick.acc.name) }));
      if (left.length) this.toast(t('store.toast.switchPartial', { names: left.join(', ') }));
    } finally {
      this.unlockAll(mates);
    }
  }

  /**
   * Moves remote panes (the caller holds their locks) to `acc`, each keeping its own conversation; returns how many moved.
   * The host key is checked once (hosts with a saved secret) BEFORE anything changes: cancelled or refused, nothing moves. An
   * automatic rotation (`auto`) never opens that dialog (it would cancel one the user is answering): it gives up instead.
   * Then, per pane (`moveStep`):
   * - mounted and running: relaunched now (kept alive: `fresh`, so its tmux session holding the old token is ended and a new
   *   one is created with the new token). The account is written right before the launch; if the launch fails it goes back
   *   and the pane shows as exited (Restart is offered);
   * - not running or not mounted: only the account changes (the next launch uses it), and a kept-alive session, which holds
   *   the old token, is ended on the server now. An exited pane is never brought back by someone else's switch.
   */
  private async moveRemote(panes: Pane[], acc: SwitchTarget, tagFor: (p: Pane) => string | undefined, banner?: string, auto = false, guard?: MoveGuard): Promise<MoveResult> {
    const res: MoveResult = { moved: 0, left: [] };
    const h = panes[0]?.ref ? this.hosts.find((x) => x.id === panes[0].ref) : undefined;
    if (!h) return res;
    if (hostKeyAction(h, this.settings.sshHostKeyPolicy) !== 'spawn') {
      if (auto) { this.rotateNotice(t('store.autoRotate.needsHostKey', { host: h.name || h.host })); return res; }
      if (!(await this.hostKeyGate(h))) return res;
    }
    for (const p of panes) {
      // An automatic switch moves the pane that hit the limit first: if it did not move, nothing else does (its host-mates
      // would leave it alone on the limited account).
      if (auto && p !== panes[0] && res.moved === 0) { res.left.push(p.title); continue; }
      // Closed, demoted or already there while waiting.
      if (this.paneById(p.id) !== p || !p.remote) continue;
      const tagId = tagFor(p);
      const prev = { accountId: p.remote.accountId, liveAccountId: p.remote.liveAccountId, loginOf: p.remote.loginOf, tagId: p.tagId, title: p.title, watch: this.limitWatch.get(p.id), from: this.limitFrom.get(p.id) };
      // Already on that account (a host-mate): only its tag follows, nothing is relaunched.
      // (Only the pane picked by hand: never a host-mate, a rotation or "next in tag".)
      const relost = !auto && p === panes[0] && prev.accountId === acc.id && loginLost(h, p.remote);
      if (prev.accountId === acc.id && !prev.liveAccountId && !relost) { if (tagId) p.tagId = tagId; else delete p.tagId; continue; }
      // Picking again, by hand, the account whose own login this host no longer lists: from now on it uses its token.
      if (relost) delete p.remote.loginOf;
      /** Everything back as it was (the old process, if any, still runs). */
      const rollback = () => {
        if (this.paneById(p.id) !== p || !p.remote) return;
        p.remote.accountId = prev.accountId;
        if (prev.liveAccountId) p.remote.liveAccountId = prev.liveAccountId; else delete p.remote.liveAccountId;
        if (prev.loginOf) p.remote.loginOf = prev.loginOf; else delete p.remote.loginOf; // a lost login keeps failing closed
        if (prev.tagId) p.tagId = prev.tagId; else delete p.tagId;
        p.title = prev.title;
        if (prev.watch) this.limitWatch.set(p.id, prev.watch); else this.limitWatch.delete(p.id);
        if (prev.from) this.limitFrom.set(p.id, prev.from); else this.limitFrom.delete(p.id);
        this.barMuted.delete(p.id);
        this.refreshSshSpec(p, true);
      };
      // "Running" includes a launch in progress (`starting`): T.restart supersedes it, so it never comes up with the old token.
      // (A launch still in its preparations counts too: it would come up with the old account otherwise.)
      const alive = () => !p.sleep && ((!!this.live[p.id] && this.live[p.id].state !== 'exited') || T.phase(p.id) === 'launching');
      let step = moveStep({ mounted: T.has(p.id), running: alive(), kept: !!p.remote.tmux });
      if (step === 'relaunch') {
        await T.drain(p.id); // reports already on their way belong to the old account
        // Closed (or demoted) during the drain: never launched (T.restart would create a terminal nobody sees).
        if (this.paneById(p.id) !== p || !p.remote || !T.has(p.id)) continue;
        if (!alive()) step = p.remote.tmux ? 'end' : 'account';
      }
      // An automatic switch: still allowed after the waits, and this pane started nothing new (checked again right before
      // its new process replaces the old one). Withdrawn: nothing more moves. A pane that started work stays on its account.
      if (guard && !guard.allowed()) { this.rotateNotice(guard.withdrawn()); res.left.push(p.title); break; }
      if (guard && !guard.quiet(p)) { this.rotateNotice(guard.busy(p)); res.left.push(p.title); continue; }
      if (step === 'end') {
        // Built from the OLD account (its session); never reads the token. The pane moves only once that session is known to
        // be gone: otherwise it keeps its account (and stays asleep), since its session may still run with the old token and a
        // later launch would reattach it (owner decision D4).
        const name = p.remote.tmux;
        const out = await this.endOnServer(p, undefined, false);
        if (this.paneById(p.id) !== p || !p.remote || p.remote.tmux !== name) continue; // closed or changed meanwhile
        if (!endedOk(out)) { this.toast(t('store.toast.remoteSwitchKept', { name: p.title })); res.left.push(p.title); continue; }
        if (guard && !guard.allowed()) { this.rotateNotice(guard.withdrawn()); res.left.push(p.title); break; }
        delete p.sleep;
      }
      this.barMuted.add(p.id);
      p.remote.accountId = acc.id;
      // Kept alive and relaunched: until the new session reports it was created, the one on the server may still be the old
      // account's (so removing that account still finds it and ends it). Rust's `created` report clears it.
      if (step === 'relaunch' && p.remote.tmux) p.remote.liveAccountId = prev.liveAccountId ?? prev.accountId; else delete p.remote.liveAccountId;
      if (p.remote.liveAccountId === acc.id) delete p.remote.liveAccountId;
      if (tagId) p.tagId = tagId; else delete p.tagId;
      this.remoteTitle(p);
      this.limitWatch.set(p.id, freshWatch(Date.now() + LIMIT_COOLDOWN_MS)); // a notice still on screen belongs to the old account
      this.limitFrom.delete(p.id);
      if (step !== 'relaunch') { this.refreshSshSpec(p, true); res.moved++; continue; }
      this.conn.userRestarted(p.id); // a pending reconnection must not supersede this launch
      this.refreshSshSpec(p, true);
      if (!p.remote) continue; // demoted by the spec rebuild (its host or account is gone)
      const snap = $state.snapshot(p) as Pane;
      const kept = !!snap.spec.remoteClaude?.tmux;
      if (kept) snap.spec.remoteClaude!.fresh = true;
      // Kept alive: the switch counts once the new session says it was created with the new account (a fresh launch first ends
      // the old session and stops if tmux can't confirm it gone). Listened for before the launch: the report can be quick.
      const created = kept ? this.waitCreated(p.id) : undefined;
      // Right before the new process replaces the old one (after every other wait): still this pane, and for an automatic
      // switch still allowed and nothing new started in it.
      const proceed = () => {
        const go = this.paneById(p.id) === p && !!p.remote && (!guard || (guard.allowed() && guard.quiet(p)));
        // From here the new process is launched: its exit and its report are the ones the switch waits for.
        const w = this.createdWaiters.get(p.id);
        if (go && w) w.armed = true;
        return go;
      };
      const destWas = this.paneDests.get(p.id);
      try {
        this.setLaunchDest(p.id, this.launchDestKey(p));
        const o = await T.restart(snap, banner ?? t('store.remoteSwitch.banner', { name: displayName(acc.name) }), proceed);
        if (o.kind === 'failed') throw new Error(o.error);
        if (o.kind === 'cancelled' && o.reason === 'declined') {
          this.cancelCreated(p.id);
          if (this.paneById(p.id) === p) this.launchNotTaken(p.id, destWas);
          rollback();
          if (guard) this.rotateNotice(guard.allowed() ? guard.busy(p) : guard.withdrawn());
          res.left.push(prev.title);
          if (guard && !guard.allowed()) break;
          continue;
        }
        if (o.kind === 'cancelled') {
          // Closed, stopped or taken over by a newer launch before this one went ahead: nothing to wait for (the created
          // report would never come, and the pane's lock would be held for the whole wait). Stopped (a sign-out killed it):
          // nothing was launched, so it keeps its old account. A newer launch set its own account and destination.
          this.cancelCreated(p.id);
          if (o.reason === 'stopped') rollback();
          if (o.reason !== 'superseded' && this.paneById(p.id) === p) this.launchNotTaken(p.id, destWas);
          res.left.push(prev.title);
          continue;
        }
      } catch (e) {
        // Rust refused or the spawn failed (then the old process may be gone too): the account goes back. T.restart already
        // settled the pane: exited (Restart is offered), or still running on its old process when Rust refused before
        // touching it.
        this.cancelCreated(p.id);
        rollback();
        this.toast(t('store.toast.remoteSwitchFailed', { name: prev.title, error: e instanceof Error ? e.message : String(e) }));
        res.left.push(prev.title);
        continue;
      }
      if (created) {
        const r = await created;
        if (r === 'timeout') {
          // Still starting (a slow server, a prompt in the pane): it stays "chosen B, still running A" until the report comes.
          this.toast(t('store.toast.remoteSwitchPending', { name: prev.title }));
          res.left.push(prev.title);
          continue;
        }
        if (r !== 'created') {
          // It ended before creating its session (tmux could not end the old one), or reattached a session of another account:
          // the pane stays on its old account (Restart reattaches that session, which says so).
          rollback();
          this.toast(t('store.toast.remoteSwitchKept', { name: prev.title }));
          res.left.push(prev.title);
          continue;
        }
      }
      res.moved++;
    }
    this.persist();
    return res;
  }

  /** Kept-alive launches waiting for their `created` report (`moveRemote`): resolved by `onRemoteAccount` or, once the new
   *  process is launched (`armed`, set right before `pty_spawn`), by the pane's exit (a report or an exit before that is the old
   *  process's). */
  private createdWaiters = new Map<string, { done: (r: 'created' | 'other' | 'exited') => void; armed: boolean }>();
  private waitCreated(id: string, ms = KEPT_CREATED_MS): Promise<'created' | 'other' | 'exited' | 'timeout'> {
    this.cancelCreated(id);
    return new Promise((resolve) => {
      const timer = window.setTimeout(() => { this.createdWaiters.delete(id); resolve('timeout'); }, ms);
      this.createdWaiters.set(id, { armed: false, done: (r) => { clearTimeout(timer); this.createdWaiters.delete(id); resolve(r); } });
    });
  }
  private cancelCreated(id: string): void { this.createdWaiters.get(id)?.done('exited'); }

  /** A remote pane closed or relaunched by hand: its settle timer and output clock go. */
  private forgetRemoteWatch(id: string): void {
    if (this.switchAsk?.paneId === id) this.switchAsk = null;
    clearTimeout(this.settleTimers.get(id));
    this.settleTimers.delete(id);
    this.lastOut.delete(id);
    this.limitFrom.delete(id);
    this.barMuted.delete(id);
  }

  /** Output of a remote Claude pane: the clock of its last output, and a look at it once it settles. */
  private remoteChunk(id: string, _b: Uint8Array): void {
    this.lastOut.set(id, Date.now());
    if (!this.settings.autoRotateOnLimit || !this.settings.autoRotateRemote) return;
    clearTimeout(this.settleTimers.get(id));
    // A pane that settles may be the last host-mate a shared host's pending switch waits for: they are looked at too.
    this.settleTimers.set(id, window.setTimeout(() => {
      this.settleTimers.delete(id);
      const p = this.paneById(id);
      for (const m of p ? this.remoteMates(p) : []) this.remoteLimitCheck(m.id);
    }, SETTLE_MS));
  }

  /** A kept-alive pane that rotates on its own (plan F1.5b): the same opt-ins and scope as other remote panes (remote Claude,
   *  remote rotation, Claude status on its host: the status line is what triggers it), attached and running, and the account
   *  its session runs with holds a token. */
  private keptRotatable(pane: Pane | undefined): pane is Pane {
    if (!pane?.remote?.tmux || pane.kind !== 'ssh' || pane.sleep) return false;
    const s = this.settings;
    if (!s.autoRotateOnLimit || !s.autoRotateRemote || !s.remoteClaude) return false;
    if (!claudeStatusHost(pane, this.hosts) || this.live[pane.id]?.state !== 'running') return false;
    return !!this.launchableOn(pane.remote.liveAccountId ?? pane.remote.accountId, this.hostOfPane(pane));
  }

  /** A kept-alive pane a rotation may relaunch now: attached, running, its title says idle and the output settled. */
  private keptReady(p: Pane, now: number): boolean {
    // Its current process has spoken (a pane just relaunched has no output yet, and its title is still the old one's).
    if (!this.lastOut.has(p.id) || !this.live[p.id]?.output) return false;
    return keptMateIdle({ sleeping: !!p.sleep, running: this.live[p.id]?.state === 'running', glyph: titleGlyphState(this.live[p.id]?.title), quietMs: now - (this.lastOut.get(p.id) ?? 0) });
  }

  /** A host-mate a rotation may relaunch now: kept alive = `keptReady`; otherwise Claude says idle (OSC 7501) with the output
   *  settled. One that is not running only changes account (a kept-alive one that is not running blocks, see
   *  `onRemoteLimitNotice`). */
  private mateIdle(p: Pane, now: number): boolean {
    if (p.remote?.tmux) return this.keptReady(p, now);
    if (this.live[p.id]?.state !== 'running') return true;
    return remoteIdle(this.remote.program(p.id)?.status, now - (this.lastOut.get(p.id) ?? 0));
  }

  private forgetKept(id: string): void {
    this.keptWatch.delete(id);
    const b = this.keptBar.get(id);
    if (b) clearTimeout(b.timer);
    this.keptBar.delete(id);
  }

  /** A kept-alive pane's title changed: the glyph moves its prompt → working → idle sequence. A status line of this turn
   *  that arrived before the title went idle is looked at now. */
  private keptTitleSeen(id: string, title: string): void {
    const w = this.keptWatch.get(id);
    if (!w) return;
    const next = keptTitle(w, titleGlyphState(title), Date.now());
    this.keptWatch.set(id, next);
    if (next.endedAt !== null && w.endedAt === null) this.keptSchedule(id, 0);
  }

  /** Look at the newest status line of a kept-alive pane once the output settles (a few more tries while it is only the
   *  output that keeps it from acting). */
  private keptSchedule(id: string, tries: number): void {
    const b = this.keptBar.get(id);
    if (!b) return;
    clearTimeout(b.timer);
    b.timer = window.setTimeout(() => void this.keptLimitCheck(id, tries), SETTLE_MS + 200);
  }

  /** A status line from a kept-alive pane: the newest one is looked at once the output settles. */
  private keptBarSeen(id: string, data: string): void {
    const pane = this.paneById(id);
    const w = this.keptWatch.get(id);
    if (!this.keptRotatable(pane) || !w?.working) return; // only status lines of a turn that started after a prompt
    const bar = parseClaudeBar(data);
    if (!bar) return;
    const old = this.keptBar.get(id);
    if (old) clearTimeout(old.timer);
    this.keptBar.set(id, { at: Date.now(), peak: barPeak(bar), timer: 0 });
    if (w.endedAt !== null) this.keptSchedule(id, 0);
  }

  /**
   * The limit trigger of a kept-alive pane: after the prompt → working → idle sequence, a status line newer than the end of
   * the turn with a window at 99 % or more makes Orchestra read the pane's screen on the server (tmux `capture-pane`, no
   * terminal); only a usage-limit notice there acts, through the same path as other remote panes. Once per prompt.
   */
  private async keptLimitCheck(id: string, tries = 0): Promise<void> {
    const bar = this.keptBar.get(id);
    const pane = this.paneById(id);
    const w = this.keptWatch.get(id);
    if (!bar || !w || !this.keptRotatable(pane) || this.rotating.has(id) || this.keptChecking.has(id)) return;
    const now = Date.now();
    const draft = this.remoteMates(pane).some((p) => !!this.drafts.get(p.id)?.draft);
    const facts = { barAt: bar.at, peak: bar.peak, glyph: titleGlyphState(this.live[id]?.title), quietMs: now - (this.lastOut.get(id) ?? 0), draft };
    if (!keptShouldCheck(w, facts)) {
      // Only the output keeps it from acting: look again in a moment (a few times).
      if (keptWaitMore(w, facts) && tries < 6) this.keptSchedule(id, tries + 1);
      return;
    }
    this.keptBar.delete(id);
    // A rotation (or any switch) just relaunched it: the 30 s cooldown of every remote pane.
    if ((this.limitWatch.get(id)?.cooldownUntil ?? 0) > now) return;
    const h = pane.ref ? this.hosts.find((x) => x.id === pane.ref) : undefined;
    const r = pane.remote!;
    const name = r.tmux!;
    const from = r.liveAccountId ?? r.accountId;
    const started = this.live[id]?.startedAt;
    if (!h) return;
    this.keptWatch.set(id, keptWatchFresh()); // one look per prompt
    this.keptChecking.add(id);
    let text = '';
    try { text = await be.remoteTmuxCapture(uploadDest(h), name); } catch { return; } finally { this.keptChecking.delete(id); }
    // The capture took a while: remote rotation (or Claude on hosts, or this pane's eligibility) may have been turned off
    // meanwhile. Checked again before anything acts on the screen it read.
    if (!this.keptRotatable(pane)) return;
    const lines = limitLines(text.split(/\r?\n/));
    const line = lines.at(-1);
    // The notice it rotated on, redrawn by `--resume`, shows the same line as many times as then (or fewer, as it scrolls
    // away); a NEW notice with the same text adds one. Gone from the screen: forgotten.
    const n = line ? lines.filter((l) => l === line).length : 0;
    const acted = this.keptActed.get(id);
    if (!line) this.keptActed.delete(id);
    else if (acted?.line === line && n <= acted.n) { this.keptActed.set(id, { line, n }); return; }
    // Still the same process (not relaunched meanwhile), on the same account, idle, with nothing typed, and every running
    // host-mate idle too: then the notice counts. The very line it already rotated on (redrawn by `--resume`) never does.
    if (!line || this.paneById(id) !== pane || pane.remote?.tmux !== name || (pane.remote.liveAccountId ?? pane.remote.accountId) !== from) return;
    if (this.live[id]?.startedAt !== started) return;
    const t1 = Date.now();
    const mates = this.remoteMates(pane);
    if (!mates.every((p) => this.mateIdle(p, t1)) || mates.some((p) => !!this.drafts.get(p.id)?.draft)) return;
    // Remembered only once it really switched: a refusal (a busy mate, a lock) must not disarm the pane for that notice.
    if (await this.onRemoteLimitNotice(pane, line, t1, from)) this.keptActed.set(id, { line, n });
  }

  /** A remote pane that rotates on its own: remote Claude and remote rotation on, Claude status on its host (Claude's own
   *  idle/working report is what the trigger reads), not kept alive (tmux draws on the alternate screen, where the row of a
   *  prompt can't be told from the replay), and an account that holds a token. */
  private remoteRotatable(pane: Pane | undefined): pane is Pane {
    if (!pane?.remote || pane.remote.tmux || pane.kind !== 'ssh') return false;
    const s = this.settings;
    if (!s.autoRotateOnLimit || !s.autoRotateRemote || !s.remoteClaude) return false;
    if (!claudeStatusHost(pane, this.hosts)) return false;
    return !!this.launchableOn(pane.remote.accountId, this.hostOfPane(pane));
  }

  /** The accounts every one of these panes (of host `h`) may move to automatically (remoterotate.ts `groupScope`, D2). */
  private groupScopeOf(panes: readonly Pane[], h: Host): GroupScope {
    return groupScope(panes.map((p) => p.tagId), h.claudeAccount, (id) => this.accountTags.find((x) => x.id === id)?.accounts);
  }

  /** May an automatic rotation of `pane` (with exactly `mates`) still move them to `to` now? Everything the user may have
   *  changed during a wait, read afresh: the opt-ins, the host's Claude status, which panes move together, every pane's tag
   *  (its switch and its members) and the host default, and whether `to` can still launch there. */
  private remoteAutoAllowed(pane: Pane, mates: readonly Pane[], to: string): boolean {
    const s = this.settings;
    if (!s.autoRotateOnLimit || !s.autoRotateRemote || !s.remoteClaude || this.paneById(pane.id) !== pane) return false;
    const h = claudeStatusHost(pane, this.hosts);
    if (!h) return false;
    const now = this.remoteMates(pane);
    if (now.length !== mates.length || now.some((p) => !mates.includes(p))) return false;
    if (now.some((p) => { const tg = this.tagOf(p); return (!!p.tagId && !tg) || (!!tg && !TG.tagRotates(tg, s.autoRotateOnLimit)); })) return false;
    if (hostKeyAction(h, s.sshHostKeyPolicy) !== 'spawn') return false; // an automatic switch never asks about a host key
    return scopeAllows(this.groupScopeOf(now, h), to) && this.autoAccountsOn(h).some((a) => a.id === to);
  }

  /** A remote pane that is working or waiting right now (its status, its title, or unsent text): an automatic switch skips it. */
  private remoteWorkingNow(p: Pane): boolean {
    if (this.drafts.get(p.id)?.draft) return true;
    if (p.remote?.tmux) return titleGlyphState(this.live[p.id]?.title) === 'working';
    const st = this.remote.program(p.id)?.status;
    return st === 'busy' || st === 'waiting';
  }

  /** On output settling and on each agent scan: the limit trigger of a remote pane (same state machine as local panes). */
  private remoteLimitCheck(id: string): void {
    const pane = this.paneById(id);
    if (!this.remoteRotatable(pane) || this.rotating.has(id)) return;
    const prog = this.remote.program(id);
    // Ready (an Enter may arm the trigger) once Claude itself said it is idle (OSC 7501, answered live, never part of the
    // replayed conversation) since this process started: never on silence alone (a password prompt, the handshake, a slow
    // start), so a notice in the conversation `--resume` draws again can't look new.
    if (prog?.status === 'idle' && remoteIdle(prog.status, Date.now() - (this.lastOut.get(id) ?? 0))) this.limitReady.add(id);
    const w = this.limitWatch.get(id);
    if (!w || (!w.armed && !w.pending)) return;
    const mates = this.remoteMates(pane);
    const now = Date.now();
    const tail = T.tailSinceMark(id);
    const lines = tail ? limitLines(tail) : [];
    // The pane itself must be running and say it is idle. A shared host moves all its panes: its running mates must be idle
    // too (one that is not running only changes account), and none may have unsent text.
    const idleOf = (p: Pane) => (p.remote?.tmux ? this.keptReady(p, now) : remoteIdle(this.remote.program(p.id)?.status, now - (this.lastOut.get(p.id) ?? 0)));
    const idle = this.live[id]?.state === 'running' && idleOf(pane) && mates.every((p) => p === pane || this.live[p.id]?.state !== 'running' || idleOf(p));
    const draft = mates.some((p) => !!this.drafts.get(p.id)?.draft);
    const r = watchScan(w, { count: tail ? lines.length : null, line: lines.at(-1) ?? null, idle, draft, now });
    this.limitWatch.set(id, r.state);
    // The notice belongs to the account the pane runs on NOW: if the pane moves meanwhile (a host-mate rotated), it is dropped.
    if (r.state.pending && !w.pending) {
      this.limitFrom.set(id, pane.remote!.accountId);
      if (draft) this.rotateNotice(t('store.autoRotate.deferred', { name: displayName(this.remoteAccountById(pane.remote!.accountId)?.name ?? '') }));
    }
    if (w.pending && !r.state.pending && !r.act) {
      this.limitFrom.delete(id);
      this.rotateNotice(t('store.autoRotate.dropped', { title: pane.title }));
    }
    if (r.act) {
      const from = this.limitFrom.get(id) ?? pane.remote!.accountId;
      this.limitFrom.delete(id);
      void this.onRemoteLimitNotice(pane, r.act.line, r.act.at, from);
    }
  }

  /** A remote pane showed a new usage-limit notice: its account (and subscription) is marked limited and the pane (with its
   *  host-mates when the host shares one account) continues on the next free account of its scope, or stays saying why.
   *  Returns whether the panes moved. */
  private async onRemoteLimitNotice(pane: Pane, line: string, seenAt: number, fromId: string): Promise<boolean> {
    // Closed meanwhile, or already moved (a host-mate's rotation, or by hand). A kept-alive pane runs the account its session
    // was born with (`liveAccountId`) until it is relaunched.
    if (this.paneById(pane.id) !== pane || !pane.remote || (pane.remote.tmux ? pane.remote.liveAccountId ?? pane.remote.accountId : pane.remote.accountId) !== fromId) return false;
    const h = pane.ref ? this.hosts.find((x) => x.id === pane.ref) : undefined;
    const from = this.remoteAccountsOn(h).find((a) => a.id === fromId);
    // Candidates: what Orchestra may pick by itself there (an own login only once seen working).
    const accs = this.autoAccountsOn(h);
    if (!from || !h) return false;
    const mates = this.remoteMates(pane);
    if (!this.lockAll(mates, true)) return false; // another switch of these panes is under way: it moves this one too
    const name = displayName(from.name);
    try {
      const nowSec = Date.now() / 1000;
      const until = limitUntilSec(line, this.quota[from.id]?.sevenDay?.resetsAt, new Date(seenAt));
      this.limitedUntil = { ...pruneLimited(this.limitedUntil, nowSec), [from.id]: until };
      this.persist();
      const time = fmtWhen(until);
      // A kept-alive pane (or host-mate) is relaunched by a rotation only while attached and idle (its session holds the old
      // token and is ended): a detached one, or one that is not running, may be working unseen. Then nothing rotates.
      if (mates.some((p) => p.remote?.tmux && !this.keptReady(p, Date.now()))) { this.rotateNotice(t('store.autoRotate.remoteKeptMates', { name, time })); return false; }
      const scope = rotateScope(pane.tagId, h.claudeAccount);
      if (scope.kind === 'pinned') { this.rotateNotice(t('store.autoRotate.remotePinned', { name, host: h.name || h.host, time })); return false; }
      const tag = scope.kind === 'tag' ? this.accountTags.find((x) => x.id === scope.tagId) : undefined;
      if (scope.kind === 'tag' && !tag) { this.rotateNotice(t('store.autoRotate.noOther', { name, time })); return false; }
      // Every moved pane's own tag must rotate too.
      const off = [tag, ...mates.map((p) => this.tagOf(p))].find((x) => x && !TG.tagRotates(x, this.settings.autoRotateOnLimit));
      if (off) { this.rotateNotice(t('store.autoRotate.tagOff', { name, tag: off.name, time })); return false; }
      // Only an account EVERY moved pane's scope allows (owner decision D2): one pane's tag never takes a host-mate outside its own.
      const group = this.groupScopeOf(mates, h);
      if (!group.ok) {
        this.rotateNotice(group.why === 'pinned' ? t('store.autoRotate.remotePinned', { name, host: h.name || h.host, time })
          : group.why === 'disjoint' ? t('store.autoRotate.remoteDisjoint', { name, host: h.name || h.host, time })
          : t('store.autoRotate.noOther', { name, time }));
        return false;
      }
      const marks = this.marks;
      const sameSub = this.sameSub(from.id);
      const cands = accs.filter((acc) => scopeAllows(group, acc.id)).map((acc) => ({ acc, loggedIn: true, quota: this.quota[acc.id] }));
      const choice: RotationChoice<RemoteAccount> = tag
        ? nextAccountInTag($state.snapshot(tag) as AccountTag, cands, from.id, marks, nowSec, [], sameSub)
        : nextAccountOnLimit(this.settings.accountPolicy, cands, from.id, marks, nowSec, sameSub);
      if (choice.kind === 'none') {
        const s = choice.soonest;
        this.rotateNotice(s && Number.isFinite(s.at)
          ? (tag ? t('store.autoRotate.allExhaustedInTag', { name, tag: tag.name, soonest: displayName(s.acc.name), wait: fmtDuration(s.at - nowSec) })
            : t('store.autoRotate.allExhausted', { name, soonest: displayName(s.acc.name), wait: fmtDuration(s.at - nowSec) }))
          : tag ? t('store.autoRotate.noOtherInTag', { name, tag: tag.name, time }) : t('store.autoRotate.noOtherRemote', { name, time }));
        return false;
      }
      // Nobody typing (the trigger checked it; this runs in the same task, before any wait).
      if (mates.some((p) => this.drafts.get(p.id)?.draft)) {
        const w = this.limitWatch.get(pane.id);
        if (w) { this.limitWatch.set(pane.id, { ...w, pending: { line, at: seenAt }, cooldownUntil: 0 }); this.limitFrom.set(pane.id, from.id); }
        return false;
      }
      const to = choice.acc;
      const vars = { from: name, to: displayName(to.name), time };
      const newTag = tag ? tag.id : TG.tagAfterSwitch(this.accountTags, pane.tagId, to.id);
      // Checked again before each pane is replaced (the drain of the one before is a wait): still allowed, and that pane started
      // nothing new since this decision.
      const turns = new Map(mates.map((p) => [p.id, this.turnOf(p.id)]));
      const guard: MoveGuard = {
        allowed: () => this.remoteAutoAllowed(pane, mates, to.id),
        quiet: (p) => sameTurn(turns.get(p.id) ?? { submits: -1, startedAt: undefined }, this.turnOf(p.id)) && !this.remoteWorkingNow(p),
        withdrawn: () => t('store.autoRotate.withdrawn', { name }),
        busy: (p) => t('store.autoRotate.workStarted', { name, title: p.title }),
      };
      const { moved, left } = await this.moveRemote(mates, to, (p) => (p === pane ? newTag : TG.tagAfterSwitch(this.accountTags, p.tagId, to.id)), t('store.autoRotate.banner', vars), true, guard);
      if (!moved) return false;
      if (tag) this.setTags(TG.markUsed(this.tagsCopy(), tag.id, to.id));
      // Said for what really moved: host-mates that stayed (busy, or their session could not be ended) are named.
      this.rotateNotice(left.length ? t('store.autoRotate.switchedSome', { ...vars, names: left.join(', ') }) : t('store.autoRotate.switched', vars));
      return true;
    } catch (e) {
      this.rotateNotice(t('store.autoRotate.failed', { name, error: e instanceof Error ? e.message : String(e) }));
      return false;
    } finally {
      this.unlockAll(mates);
    }
  }

  // ---------- opening terminals ----------

  private shellPane(sh: be.ShellProfile): Pane {
    return this.basePane('shell', 'terminal', sh.name, sh.id, { program: sh.program, args: sh.args, cwd: this.home || undefined });
  }

  private basePane(kind: Pane['kind'], icon: string, title: string, ref: string | undefined, spec: Pane['spec']): Pane {
    return { id: uid('t'), col: 0, row: 0, colSpan: 1, rowSpan: 1, parked: false, kind, icon, title, ref, spec };
  }

  private build(req: OpenReq): Pane | null {
    const pane = this.buildPane(req);
    // The New session dialog's name: the same as renaming the pane by hand right after (remote panes take theirs in `opts`). A
    // numbered suggestion ("api 2") is the name Claude gave it instead, so the conversation's own title still replaces it.
    const name = 'name' in req ? cleanUserName(req.name) : req.kind === 'remoteclaude' ? cleanUserName(req.opts?.autoName) : undefined;
    if (pane && name) {
      const auto = req.kind === 'remoteclaude' || ('autoName' in req && req.autoName === true);
      if (auto && (pane.remote || this.isClaudePane(pane))) pane.autoName = name;
      else if (!pane.remote) {
        if (!this.isClaudePane(pane) && pane.baseTitle === undefined) pane.baseTitle = pane.title;
        pane.name = name;
      }
      this.retitle(pane);
    }
    return pane;
  }

  private buildPane(req: OpenReq): Pane | null {
    switch (req.kind) {
      case 'shell': {
        const sh = this.shells.find((s) => s.id === req.id);
        if (!sh) return null;
        const pane = this.shellPane(sh);
        if (req.cwd?.trim()) pane.spec = { ...pane.spec, cwd: req.cwd.trim() };
        return pane;
      }
      case 'host': {
        const h = this.hostById(req.id);
        if (!h) return null;
        const pane = this.basePane('ssh', 'server', h.name || h.host, h.id, sshSpec(h, this.settings.sshHostKeyPolicy));
        this.paneDests.set(pane.id, dropDest(h));
        return pane;
      }
      case 'sshinstall': {
        const h = this.hosts.find((x) => x.id === req.hostId);
        return h ? this.basePane('ssh', 'server', t('store.pane.installKey', { name: h.name || h.host }), undefined, sshInstallKeySpec(h, req.pubPath, this.settings.sshHostKeyPolicy)) : null;
      }
      case 'sshconfig':
        return this.basePane('ssh', 'server', req.alias, `cfg:${req.alias}`, { program: 'ssh', args: sshAliasArgs(req.alias) });
      case 'remoteclaude': {
        const h = this.hosts.find((x) => x.id === req.hostId);
        const agent = req.opts?.agent;
        if (agent) {
          // Codex or opencode (plan F6.2): each CLI's own login on the server, its own arguments (never the host's Claude
          // ones), no account, tag or rotation. Its conversation is learned from the server (`learnAgentSession`).
          if (!h || !isServerLogin(req.accountId)) return null;
          const o = req.opts ?? {};
          const cwd = o.cwd !== undefined && validRemoteDir(o.cwd) ? o.cwd.trim() : remoteDirOf(h);
          const remote: RemoteClaudePane = { accountId: SERVER_LOGIN, cwd, sessionId: newSessionId(), agent, agentSince: Date.now() };
          if (req.keepAlive) remote.tmux = isTmuxName(o.tmux) ? o.tmux : newTmuxName();
          const args = cleanAgentArgs(agent, o.args);
          if (args) remote.args = args;
          const name = cleanPaneName(o.name);
          if (name) remote.name = name;
          const pane = this.basePane('ssh', 'bot', this.remoteTitleText(remote, h) ?? (h.name || h.host), h.id, remoteClaudeSpec(h, remote, this.settings.sshHostKeyPolicy));
          this.paneDests.set(pane.id, dropDest(h));
          pane.remote = remote;
          return pane;
        }
        // The server's own login (no token) or an account that holds a token or signs in there with its own login.
        const acc = isServerLogin(req.accountId) ? undefined : this.remoteAccountsOn(h).find((a) => a.id === req.accountId);
        if (!h || (!acc && !isServerLogin(req.accountId))) return null;
        // Folder, name and `claude` arguments: what "Open Claude here…" asked for, otherwise the host's defaults.
        const o = req.opts ?? {};
        const cwd = o.cwd !== undefined && validRemoteDir(o.cwd) ? o.cwd.trim() : remoteDirOf(h);
        // A conversation picked in the picker, or a kept-alive session reattached from "Kept-alive sessions…" (by its name).
        const sid = isRemoteSessionId(o.sessionId) ? o.sessionId : newSessionId();
        const remote: RemoteClaudePane = { accountId: acc ? acc.id : SERVER_LOGIN, cwd, sessionId: sid };
        if (req.keepAlive) remote.tmux = isTmuxName(o.tmux) ? o.tmux : newTmuxName();
        const args = o.args !== undefined ? cleanClaudeArgs(o.args) : cleanClaudeArgs(h.claudeArgs);
        if (args) remote.args = args;
        const name = cleanPaneName(o.name);
        if (name) remote.name = name;
        const pane = this.basePane('ssh', 'bot', this.remoteTitleText(remote, h) ?? (h.name || h.host), h.id,
          remoteClaudeSpec(h, remote, this.settings.sshHostKeyPolicy));
        this.paneDests.set(pane.id, dropDest(h));
        pane.remote = remote;
        if (req.tagId && this.accountTags.some((x) => x.id === req.tagId)) pane.tagId = req.tagId;
        return pane;
      }
      case 'claude': {
        const acc = this.accountById(req.accountId);
        if (!acc) return null;
        const pane = this.basePane('agent', 'bot', `Claude · ${acc.name}`, acc.id,
          claudeSpec(acc, { cwd: req.cwd ?? (this.settings.agentCwd || this.home || undefined), resume: req.resume, settingsPath: this.usageSettings || undefined, mcpConfig: this.mcpConfigPath }));
        if (req.tagId && this.accountTags.some((x) => x.id === req.tagId)) pane.tagId = req.tagId;
        // From the conversation picker: that conversation, resumed at the first launch whatever "Resume conversations" says.
        if (req.resumeId && isRemoteSessionId(req.resumeId)) {
          pane.lastSession = { id: req.resumeId, dir: acc.dir, since: Date.now() };
          pane.spec = withResume(pane.spec, req.resumeId);
          this.forcedResume.add(pane.id);
        }
        this.retitle(pane);
        return pane;
      }
      case 'codex':
        return this.basePane('agent', 'bot', 'Codex', 'codex', codexSpec({ cwd: req.cwd?.trim() || this.home || undefined }));
      case 'account': {
        const acc = this.accountById(req.accountId);
        if (!acc) return null;
        if (providerOf(acc) === 'claude') return this.buildPane({ kind: 'claude', accountId: acc.id, cwd: req.cwd });
        const title = req.login ? t('store.pane.signIn', { name: accountTitle(acc) }) : accountTitle(acc);
        return this.basePane('agent', 'bot', title, acc.id,
          providerSpec(acc, { cwd: req.cwd ?? (this.settings.agentCwd || this.home || undefined), login: req.login, agyExe: this.providers?.antigravityExe }));
      }
      case 'mcplogin': {
        const acc = req.accountId ? this.accountById(req.accountId) ?? null : null;
        if (req.accountId && !acc) return null;
        return this.basePane('agent', 'bot', t('store.pane.mcpLogin', { name: req.name }), acc?.id,
          mcpLoginSpec(req.provider, acc, req.name, { cwd: req.cwd ?? (this.settings.agentCwd || this.home || undefined), hint: req.hint }));
      }
      case 'quick': {
        // An unsaved host record (quickhost.ts), opened like any host; never a saved host, even one with this address.
        const q = quickHostFor(req.text, this.quickHosts, () => uid('q'));
        if (!q) return null;
        if (!q.reused) this.quickHosts = [...this.quickHosts, q.host];
        return this.buildPane({ kind: 'host', id: q.host.id });
      }
    }
  }

  private placeNew(ws: Workspace, pane: Pane, target?: { col: number; row: number }): void {
    // Automatic tab: the grid grows first, so nothing is sent to the background. A target cell only counts if the grid kept
    // its shape and the cell is still free (the "+" of an empty cell); a drop on a pane, or a reshaped grid, takes the next slot.
    if (ws.layout === 'auto') {
      const shape = currentShape(ws);
      fitAuto(ws, ws.panes.length + 1);
      // A full grid (past 16 panes) keeps the target: the pane dropped on is the one that goes to the background.
      if (target && freeCell(ws) && (currentShape(ws) !== shape || occupancy(ws).has(`${target.col},${target.row}`))) target = undefined;
    }
    const displaced = placePane(ws, pane, target);
    if (displaced) this.toast(t('store.toast.movedToBackground', { title: displaced.title }));
  }

  open(req: OpenReq, target?: { col: number; row: number }): void {
    // Host with a saved password/passphrase and "confirm" policy: the fingerprint is checked first.
    const h = req.kind === 'host' ? this.hostById(req.id)
      : req.kind === 'sshinstall' || req.kind === 'remoteclaude' ? this.hosts.find((x) => x.id === req.hostId) : undefined;
    if (h && hostKeyAction(h, this.settings.sshHostKeyPolicy) !== 'spawn') {
      void this.hostKeyGate(h).then((ok) => { if (ok) this.openNow(req, target); });
      return;
    }
    this.openNow(req, target);
  }

  private openNow(req: OpenReq, target?: { col: number; row: number }): void {
    const pane = this.build(req);
    if (!pane) { this.pruneQuickHosts(); this.toast(t('store.toast.openFailed')); return; }
    this.placeNew(this.active, pane, target);
    this.persist();
  }

  // ---------- server fingerprint (hosts with a saved secret) ----------

  /** Same fingerprint step as when opening a pane (used by the SFTP browser). true = OK to connect. */
  async ensureHostKey(h: Host): Promise<boolean> {
    if (hostKeyAction(h, this.settings.sshHostKeyPolicy) === 'spawn') return true;
    return this.hostKeyGate(h);
  }

  /** true = OK to connect. false = cancelled, blocked or failed (the dialog explains why). */
  private async hostKeyGate(h: Host): Promise<boolean> {
    this.cancelHostKey();
    const token = ++this.hostKeyToken;
    this.hostKeyPrompt = { host: h, phase: 'checking' };
    let probe: be.HostKeyProbe;
    try {
      probe = await be.hostKeyProbe(h.host, h.port, h.user, h.proxyJump);
    } catch (e) {
      if (token === this.hostKeyToken) this.hostKeyPrompt = { host: h, phase: 'error', message: String(e).replace(/^Error: /, '') };
      return false;
    }
    if (token !== this.hostKeyToken) return false; // the user cancelled meanwhile
    const act = hostKeyAction(h, this.settings.sshHostKeyPolicy, probe.status);
    if (act === 'spawn') { this.hostKeyPrompt = null; return true; }
    if (act === 'blocked-jump') { this.hostKeyPrompt = { host: h, phase: 'jump', message: hostKeyBlockedMsg('jump') }; return false; }
    if (act === 'blocked-alias') { this.hostKeyPrompt = { host: h, phase: 'alias', message: hostKeyBlockedMsg('alias') }; return false; }
    return new Promise<boolean>((resolve) => {
      this.hostKeyResolve = resolve;
      this.hostKeyPrompt = { host: h, phase: 'confirm', probe };
    });
  }

  /** "Trust and connect": adds the keys to known_hosts and lets the pane open. */
  async acceptHostKey(): Promise<void> {
    const p = this.hostKeyPrompt;
    if (!p || p.phase !== 'confirm' || !p.probe || p.busy) return;
    p.busy = true;
    p.message = undefined;
    try {
      await be.hostKeyTrust(p.probe.host, p.probe.port, p.probe.keys.map((k) => k.line));
    } catch (e) {
      p.busy = false;
      p.message = String(e).replace(/^Error: /, '');
      return;
    }
    const done = this.hostKeyResolve;
    this.hostKeyResolve = null;
    this.hostKeyPrompt = null;
    done?.(true);
  }

  /** Cancel / close the dialog: no pane opens and nothing changes. */
  cancelHostKey(): void {
    this.hostKeyToken++;
    const done = this.hostKeyResolve;
    this.hostKeyResolve = null;
    this.hostKeyPrompt = null;
    done?.(false);
  }

  // ---------- panes ----------

  focus(id: string): void {
    this.active.focusId = id;
    T.focus(id);
  }

  /** The pane whose close is armed (closepane.ts): one at a time, shared by every close button and Ctrl+Shift+W. */
  closeArm = $state<CloseArm | null>(null);
  private closeArmTimer = 0;

  /**
   * THE way to close a pane on the user's behalf (audit P-08): every close button, the overlays, the sidebar, the agents tree,
   * a held pane's Remove, a detached session's End and Ctrl+Shift+W call this. `closepane.ts` decides: a kept-alive session
   * always asks for a second request (closing ends it on the server), others with «Ask before closing» unless exited, a held
   * pane never. `armed`: this was the first request (the buttons show their confirm text); `closed`: gone; `none`: no such pane.
   */
  requestClosePane(id: string): 'closed' | 'armed' | 'none' {
    const p = this.paneById(id);
    if (!p) return 'none';
    const facts = { held: !!p.held, kept: !!p.remote?.tmux, exited: this.live[id]?.state === 'exited' };
    const step = closeStep(id, facts, this.settings.confirmClose, this.closeArm, Date.now());
    clearTimeout(this.closeArmTimer);
    this.closeArm = step.arm;
    if (step.act === 'close') { this.closePaneNow(id); return 'closed'; }
    const until = step.arm.until;
    this.closeArmTimer = window.setTimeout(() => { if (this.closeArm?.until === until) this.closeArm = null; }, until - Date.now() + 10);
    return 'armed';
  }
  /** Is `id`'s close armed (its buttons show the confirm text)? */
  isCloseArmed(id: string): boolean {
    return isArmed(this.closeArm, id, Date.now());
  }

  /** Closes the pane NOW, with no question: only `requestClosePane` (after its decision) calls it. Private so that no component
   *  can close a pane without that decision (svelte-check refuses it). */
  private closePaneNow(id: string): void {
    // A kept-alive pane: closing it ends its session on the server too (it survives a dropped connection or closing
    // Orchestra, not an explicit close: nothing could reattach it afterwards).
    // A held pane never ran here: its kept-alive session may be another pane's (held `elsewhere`), so it is left alone.
    const kept = this.paneById(id);
    for (const t0 of this.learnTimers.get(id) ?? []) clearTimeout(t0);
    this.learnTimers.delete(id);
    if (kept?.remote?.tmux && !kept.held) void this.endOnServer(kept);
    this.dropsOnClose([id]);
    this.conn.closed(id);
    this.limitWatch.delete(id);
    this.limitReady.delete(id);
    this.forgetRemoteWatch(id);
    this.submits.delete(id); this.treeSeen.delete(id); this.cancelCreated(id);
    this.barNames.delete(id); this.retiredIds.delete(id); this.retiredLocal.delete(id); this.lastActivity.delete(id); this.liveTrial.delete(id); this.forgetKept(id); this.keptActed.delete(id); this.waking.delete(id); this.forcedResume.delete(id); this.preLaunch.delete(id); this.destBefore.delete(id);
    if (this.switchAsk?.paneId === id) this.switchAsk = null;
    void T.dispose(id);
    const ws = this.workspaces.find((w) => w.panes.some((p) => p.id === id)) ?? this.active;
    removePane(ws, id);
    fitAuto(ws);
    delete this.live[id];
    this.pruneQuickHosts();
    this.persist();
  }

  /** Restart requested by the user (Restart button): forgets the countdown and the "Cancel" of automatic reconnection. */
  restartPane(id: string): void {
    const p = this.paneById(id);
    if (p?.sleep) { this.wake(id); return; }
    this.conn.userRestarted(id);
    this.restartNow(id);
  }

  /** The "Restart" path (host fingerprint, vault, refreshSshSpec); automatic reconnection comes in through here. */
  private restartNow(id: string, banner?: string, fresh = false, keep = false): void {
    const p = this.paneById(id);
    // A sleeping pane is only relaunched by `wake` (`keep`); the launch itself clears `sleep` (`onOutput(id, false)`), so a
    // cancelled host-key dialog leaves it asleep.
    if (!p || p.held || (p.sleep && !keep)) return;
    // An account switch is moving this pane: a launch now would race it. Once it is done, a pane still exited (the switch
    // only changed its account) gets this restart or reconnection then; one the switch relaunched does not need it.
    if (p.remote && this.rotating.has(id)) {
      const again = () => {
        if (!this.paneById(id)) return;
        if (this.rotating.has(id)) { window.setTimeout(again, 500); return; }
        const q = this.paneById(id);
        if (this.live[id]?.state === 'exited' || (keep && q?.sleep)) this.restartNow(id, banner, fresh, keep);
      };
      window.setTimeout(again, 500);
      return;
    }
    const h = p.kind === 'ssh' && p.ref && !p.ref.startsWith('cfg:') ? this.hostById(p.ref) : undefined;
    // Taken now, before any await (a host-key dialog, the conversation lookup, Codex/opencode learning): a pane closed or
    // opened again, restarted again or put to sleep meanwhile is left as it is (audit TERM-02; it was only checked for panes
    // that learn their conversation, and not across the host-key dialog).
    const ticket = { life: T.life(id), seq: (this.restartSeq.get(id) ?? 0) + 1 };
    this.restartSeq.set(id, ticket.seq);
    const wanted = () => restartStillWanted(ticket, {
      exists: this.paneById(id) === p, life: T.life(id), seq: this.restartSeq.get(id) ?? 0, asleep: !!p.sleep, wake: keep,
    });
    const go = () => {
      if (!wanted()) return;
      // `keep`: waking a hibernated pane resumes its conversation even with "Resume conversations" off.
      this.refreshSshSpec(p, keep);
      const dest = this.launchDestKey(p); // what the spec was just built for
      const learning = !!p.remote?.agent;
      void this.refreshClaudeResume(p, keep).then(() => (learning ? this.learnAgentSession(p.id) : undefined)).then(() => {
        if (!wanted()) return;
        const snap = $state.snapshot(p) as Pane;
        // `fresh` only goes into this one launch (never saved): restarts, reconnections and reopening always reattach.
        if (fresh && snap.spec.remoteClaude?.tmux) snap.spec.remoteClaude.fresh = true;
        // Relaunched now, with the destination its spec was built for: set together with the new process (T.restart gives it a
        // new launch generation), not before the learning above, while the old process is still the one attached.
        this.setLaunchDest(p.id, dest);
        // Never rejects; every outcome settles the pane (a failed one through `onLaunchFailed`).
        return T.restart(snap, banner, undefined, ticket.life);
      }).catch(() => { /* the lookup failed before any launch: the pane is as it was */ });
    };
    if (h && hostKeyAction(h, this.settings.sshHostKeyPolicy) !== 'spawn') {
      void this.hostKeyGate(h).then((ok) => { if (ok) go(); else this.conn.launchFailed(id); });
      return;
    }
    go();
  }

  /** A pane opened from a vault host takes the host's current access method. */
  private refreshSshSpec(p: Pane, keepSession = false): void {
    // A held pane keeps what it was (it is never launched): demoting it here would lose its remote data for good.
    if (p.held) return;
    // Only a pane with a valid `remote`, rebuilt below from its saved host, may carry a token entry name to Rust.
    if (!p.remote && p.spec.remoteClaude) delete p.spec.remoteClaude;
    // A pane of a quick connection that is gone (restored after a restart, or from a saved tab): a plain SSH pane again.
    if (p.kind === 'ssh' && isQuickId(p.ref) && !this.hostById(p.ref!)) delete p.ref;
    if (p.kind !== 'ssh' || !p.ref || p.ref.startsWith('cfg:')) { if (p.remote) { delete p.remote; delete p.spec.remoteClaude; } return; }
    // Remote Claude only ever runs on a SAVED host (`this.hosts`); a quick connection's pane is a plain SSH pane.
    const h = p.remote !== undefined ? this.hosts.find((x) => x.id === p.ref) : this.hostById(p.ref);
    // Only for a pane whose next launch takes this spec: a live one is still on whatever it was launched for (a restore that
    // changed the host's address must not make a drop go to the new server and type the paths into the old one).
    if (h && !T.has(p.id)) this.paneDests.set(p.id, dropDest(h));
    if (p.remote !== undefined) {
      // Remote Claude: rebuilt from the saved host and account every time (state.json is not trusted for where the token
      // goes). An account that no longer exists in either list (dropped by a restore, or a token-only account an older
      // Orchestra forgot) makes it a plain SSH pane: no token entry is reachable without a card for it. Nothing is run on
      // the server here (no click asked for it): a kept-alive session's name goes in the toast. An account that exists
      // without a token keeps the old behaviour: Rust refuses and the pane says why (pasting a token fixes it).
      // Removals end and demote at once (`demoteFor`).
      const r = cleanRemote(p.remote);
      if (!r || !h || !(isServerLogin(r.accountId) || this.remoteAccountById(r.accountId))) {
        this.demote(p, h);
        if (h && r) {
          this.toast(r.tmux ? t('store.toast.remoteDemotedKept', { host: h.name || h.host, name: r.tmux }) : t('store.toast.remoteDemoted', { host: h.name || h.host }));
          this.persist();
        }
        return;
      }
      // An account switch keeps the conversation whatever "Resume conversations" says: it is the point of the switch.
      p.remote = keepSession ? r : nextRemoteSession(r, { setting: this.settings.restoreClaudeSessions, ended: false });
      // "Resume conversations" off: a Codex / opencode pane starts a new one too.
      if (p.remote.agent && p.remote.sessionId !== r.sessionId) { const { agentSession: _a, ...rest } = p.remote; p.remote = { ...rest, agentSince: Date.now() }; }
      // The account's own login on this host (plan F6.1): when the host no longer lists a login the pane last ran with
      // (`loginOf`, set only by a launch or a session report: `noteLaunch`, `onRemoteAccount`), the spec carries no sign-in and
      // Rust refuses the launch: a lost choice never becomes "type the token".
      p.spec = remoteClaudeSpec(h, p.remote, this.settings.sshHostKeyPolicy);
      return;
    }
    if (h) p.spec = sshSpec(h, this.settings.sshHostKeyPolicy);
  }

  /** A remote Claude pane that ended cleanly (`/exit`: code 0) starts a new conversation next time, like a local one. */
  private endRemoteSession(id: string): void {
    const p = this.paneById(id);
    // Kept alive: exit 0 can also be a failure inside the session or a crash (it can't be told from /exit): keep the id, the
    // server resumes it only if its transcript exists.
    if (!p?.remote || p.remote.tmux) return;
    p.remote = nextRemoteSession(p.remote, { setting: true, ended: true });
    this.leaveAgentSession(p); // Codex / opencode after /exit: the next one is new
    delete p.autoName;
    this.remoteTitle(p);
    this.persist();
  }

  /**
   * "Open Claude here" and a click on a host. `want`: automatic (the account policy), a tag (its queue and policy) or one
   * account; `null` = the host's default (`claudeAccount`, automatic when it has none). The account is always one that holds a
   * token (hostclaude.ts `resolveRemote`). Returns 'manual' when automatic was asked for under the manual policy with several
   * accounts: the caller offers the list instead.
   */
  openRemoteClaude(hostId: string, want: ClaudeTarget | null, keepAlive = false, cell?: { col: number; row: number }, opts?: RemoteOpts): 'manual' | void {
    return this.launchRemoteClaude(hostId, want, keepAlive, cell, opts) === 'manual' ? 'manual' : undefined;
  }
  /** `openRemoteClaude` with the outcome: 'opened' (asked to open: the host key check may still stop it), 'manual', or 'failed'
   *  (a notice said why: remote Claude off, no account, a tag with nobody, a switch under way). */
  private launchRemoteClaude(hostId: string, want: ClaudeTarget | null, keepAlive = false, cell?: { col: number; row: number }, opts?: RemoteOpts): 'opened' | 'manual' | 'failed' {
    if (!this.settings.remoteClaude) { this.toast(t('store.toast.remoteClaudeOff')); return 'failed'; }
    const h = this.hosts.find((x) => x.id === hostId);
    if (!h) return 'failed';
    // "All Claude panes on this host share one account": with one open there, a new pane takes its account (and tag),
    // whatever was picked. Never the tag pointer or the policy's "last" (nothing was chosen).
    // A switch of this host's panes is under way: a new pane now would take the old account and split the host.
    if (h.claudeShared && this.allPanes.some((p) => p.ref === h.id && p.remote && this.rotating.has(p.id))) { this.toast(t('store.toast.paneSwitchBusy')); return 'failed'; }
    const shared = h.claudeShared ? sharedAccount(this.allPanes, h.id, (id) => isServerLogin(id) || !!this.launchableOn(id, h)) : undefined;
    if (shared) {
      this.toast(t('store.toast.hostSharedAccount', { name: this.remoteAccountName(shared.accountId), host: h.name || h.host }));
      this.open({ kind: 'remoteclaude', hostId, accountId: shared.accountId, keepAlive, ...(shared.tagId ? { tagId: shared.tagId } : {}), ...(opts ? { opts } : {}) }, cell);
      return 'opened';
    }
    const target = want ?? targetOf(h.claudeAccount);
    // One account asked for: any that can launch here. Automatic or a tag: what Orchestra may pick by itself.
    const accs = target.kind === 'account' ? this.remoteAccountsOn(h) : this.autoAccountsOn(h);
    const r = resolveRemote(target, {
      tokenAccounts: accs, tags: this.tagsCopy(), quota: this.quota, limitedUntil: this.marks,
      policy: this.settings.accountPolicy, lastRemote: this.settings.lastRemoteAccountId, now: Date.now() / 1000,
    });
    if (!r.ok) {
      if (r.error === 'manual') return 'manual';
      this.toast(r.error === 'tagEmpty' ? t('store.toast.tagNoTokenAccount', { tag: r.tag ?? '' })
        : r.error === 'tagGone' ? t('store.toast.tagGone') : t('store.toast.noTokenAccount'));
      return 'failed';
    }
    const acc = accs.find((a) => a.id === r.accountId);
    if (r.tagId) this.setTags(TG.markUsed(this.tagsCopy(), r.tagId, r.accountId)); // the tag's own pointer
    else if (target.kind === 'auto') this.settings.lastRemoteAccountId = r.accountId;
    if (r.reason && acc) this.toast(t('store.toast.accountPicked', { name: displayName(acc.name), reason: r.reason }));
    this.open({ kind: 'remoteclaude', hostId, accountId: r.accountId, keepAlive, ...(r.tagId ? { tagId: r.tagId } : {}), ...(opts ? { opts } : {}) }, cell);
    return 'opened';
  }

  /** "Open Codex here" / "Open opencode here" (plan F6.2): the agent with its own login on the server. Behind the same *Run
   *  Claude on SSH hosts* opt-in as the remote launch it uses. */
  openRemoteAgent(hostId: string, agent: RemoteAgentKind, keepAlive = false, cell?: { col: number; row: number }, opts?: RemoteOpts): void {
    if (!this.settings.remoteClaude) { this.toast(t('store.toast.remoteClaudeOff')); return; }
    if (!this.hosts.some((x) => x.id === hostId)) return;
    this.open({ kind: 'remoteclaude', hostId, accountId: SERVER_LOGIN, keepAlive, opts: { ...(opts ?? {}), agent } }, cell);
  }

  /** The account a new Claude pane on host `hostId` will take whatever is picked ("All Claude panes on this host share one
   *  account", with one already open there), or undefined. The New session dialog shows it instead of the account list. */
  sharedPickOn(hostId: string): { accountId: string; tagId?: string } | undefined {
    const h = this.hosts.find((x) => x.id === hostId);
    if (!h?.claudeShared) return undefined;
    return sharedAccount(this.allPanes, h.id, (id) => isServerLogin(id) || !!this.launchableOn(id, h));
  }

  /**
   * Runs what the New session dialog asked for (newsession.ts `planOf`) through the paths that already exist, so every rule about
   * accounts, tags, the policy, shared hosts and tokens applies unchanged. A conversation to resume is checked again here: a real
   * id, not open in another pane (locally in any account: their `projects` folders are usually linked), and on a host not held by
   * a kept-alive session another pane or a saved or closed tab owns (two Claudes on one transcript). Returns 'opened', or why
   * nothing opened: 'manual' (automatic under the manual policy), 'taken', 'off' (remote Claude was turned off meanwhile),
   * 'gone' (its host, account, tag or shell is gone) or 'failed' (a notice said why). The dialog stays open unless 'opened'.
   */
  runNewSession(plan: NS.LaunchPlan, cell?: { col: number; row: number }): 'opened' | 'manual' | 'taken' | 'off' | 'gone' | 'failed' {
    const nm = (p: NS.NameReq) => (p.name ? { name: p.name, ...(p.autoName ? { autoName: true } : {}) } : {});
    switch (plan.kind) {
      case 'local-claude': {
        const { target } = plan;
        const at = plan.cwd ? { cwd: plan.cwd } : {};
        if (target.kind === 'account') {
          const acc = this.accountById(target.id);
          if (!acc || providerOf(acc) !== 'claude') return 'gone';
          if (plan.resumeId && (!isRemoteSessionId(plan.resumeId) || this.conversationsOpenOn({ accountId: acc.id }).has(plan.resumeId))) return 'taken';
          this.open({ kind: 'claude', accountId: acc.id, ...at, ...nm(plan), ...(plan.resumeId ? { resumeId: plan.resumeId } : {}) }, cell);
          return 'opened';
        }
        if (target.kind === 'tag' && !this.localTags.some((x) => x.id === target.id)) return 'gone';
        if (target.kind === 'auto' && this.settings.accountPolicy === 'manual') return 'manual';
        if (target.kind !== 'auto' && target.kind !== 'tag') return 'gone';
        return this.openAuto(cell, target.kind === 'tag' ? target.id : undefined, { ...at, ...nm(plan) }) ? 'opened' : 'failed';
      }
      case 'local-account': {
        const acc = this.accountById(plan.accountId);
        if (!acc || providerOf(acc) === 'claude') return 'gone';
        this.open({ kind: 'account', accountId: acc.id, ...(plan.cwd ? { cwd: plan.cwd } : {}), ...(plan.name ? { name: plan.name } : {}) }, cell);
        return 'opened';
      }
      case 'local-codex':
        this.open({ kind: 'codex', ...(plan.cwd ? { cwd: plan.cwd } : {}), ...(plan.name ? { name: plan.name } : {}) }, cell);
        return 'opened';
      case 'local-shell':
        if (!this.shells.some((s) => s.id === plan.shellId)) return 'gone';
        this.open({ kind: 'shell', id: plan.shellId, ...(plan.cwd ? { cwd: plan.cwd } : {}), ...(plan.name ? { name: plan.name } : {}) }, cell);
        return 'opened';
      case 'remote-shell':
        if (!this.hosts.some((x) => x.id === plan.hostId)) return 'gone';
        this.open({ kind: 'host', id: plan.hostId, ...(plan.name ? { name: plan.name } : {}) }, cell);
        return 'opened';
      case 'remote-agent':
        if (!this.settings.remoteClaude) return 'off';
        if (!this.hosts.some((x) => x.id === plan.hostId)) return 'gone';
        this.openRemoteAgent(plan.hostId, plan.agent, plan.keep, cell, { cwd: plan.cwd, args: plan.args, ...this.remoteName(plan) });
        return 'opened';
      case 'remote-claude': {
        if (!this.settings.remoteClaude) return 'off';
        if (!this.hosts.some((x) => x.id === plan.hostId)) return 'gone';
        if (plan.sessionId && (!isRemoteSessionId(plan.sessionId) || this.conversationsOpenOn({ hostId: plan.hostId }).has(plan.sessionId))) return 'taken';
        if (plan.tmux && (!isTmuxName(plan.tmux) || !plan.keep || this.keptOwner(plan.hostId, plan.tmux) || this.keptInTab(plan.hostId, plan.tmux))) return 'taken';
        const r = this.launchRemoteClaude(plan.hostId, plan.target, plan.keep, cell, {
          cwd: plan.cwd, args: plan.args, ...this.remoteName(plan), ...(plan.sessionId ? { sessionId: plan.sessionId } : {}), ...(plan.tmux ? { tmux: plan.tmux } : {}),
        });
        if (r !== 'opened') return r;
        if (plan.saveDefaults) this.setHostClaudeDefaults(plan.hostId, plan.cwd, plan.args);
        return 'opened';
      }
    }
  }
  /** A remote pane's name from the dialog: typed = its own (`remote.name`), numbered = the name Claude gave it. */
  private remoteName(p: NS.NameReq): Pick<RemoteOpts, 'name' | 'autoName'> {
    return p.name ? (p.autoName ? { autoName: p.name } : { name: p.name }) : {};
  }

  /** The panes of host `hostId`'s server (same destination) other than `except` that hold an agent conversation id. */
  private agentIdsElsewhere(p: Pane): string[] {
    const dest = p.ref ? this.destOf(p.ref) : undefined;
    return this.allPanes.filter((o) => o !== p && o.remote?.agent && o.ref && this.destOf(o.ref) === dest && o.remote.agentSession).map((o) => o.remote!.agentSession!);
  }

  /** Learns which of the server's conversations is this Codex / opencode pane's (remoteagents.ts), and keeps it in the pane
   *  so the next launch resumes it. `quiet`: on its own (after an Enter): a failure says nothing. */
  async learnAgentSession(id: string, quiet = true): Promise<void> {
    const p = this.paneById(id);
    const r = p?.remote;
    const h = p ? this.hostOfPane(p) : undefined;
    if (!p || !r?.agent || !h) return;
    const askedAt = Date.now();
    try {
      const listing = cleanListing(r.agent, await be.remoteAgentSessions(uploadDest(h), r.agent, r.cwd, !quiet));
      const q = this.paneById(id);
      if (q !== p || !p.remote || p.remote.agent !== r.agent) return;
      const pick = pickAgentSession(listing, { since: p.remote.agentSince, current: p.remote.agentSession, askedAt, claimed: [...this.agentIdsElsewhere(p), ...(this.agentRetired.get(id) ?? [])] });
      if (pick && pick !== p.remote.agentSession) {
        p.remote.agentSession = pick;
        this.refreshSshSpec(p, true);
        this.persist();
      }
    } catch (e) {
      if (!quiet) this.toast(t('remote.agent.toast.learnFailed', { error: e instanceof Error ? e.message : String(e) }));
    }
  }
  private learnTimers = new Map<string, number[]>();
  /** The latest restart of each pane (a Codex / opencode restart waits for the learning: an older one then gives way). */
  private restartSeq = new Map<string, number>();
  /** Codex / opencode conversations a pane left (`/exit`, "+"): never taken back by its learning. */
  private agentRetired = new Map<string, Set<string>>();
  /** A Codex / opencode pane leaves its conversation: it is never learned back, and pending looks are dropped. */
  private leaveAgentSession(p: Pane): void {
    if (!p.remote?.agent) return;
    for (const t0 of this.learnTimers.get(p.id) ?? []) clearTimeout(t0);
    this.learnTimers.delete(p.id);
    if (p.remote.agentSession) { const r = this.agentRetired.get(p.id) ?? new Set<string>(); r.add(p.remote.agentSession); this.agentRetired.set(p.id, r); }
    delete p.remote.agentSession;
    p.remote.agentSince = Date.now();
  }
  /** After an Enter in a Codex / opencode pane: look at the server a little later (its conversation exists from the first
   *  message), and once more for a slow first answer or a `/new`. */
  private learnSoon(id: string): void {
    for (const t0 of this.learnTimers.get(id) ?? []) clearTimeout(t0);
    this.learnTimers.set(id, [5_000, 30_000].map((ms) => window.setTimeout(() => void this.learnAgentSession(id), ms)));
  }

  /** The name of a host's default (its tag's or account's), or undefined when it has none (automatic). */
  hostDefaultLabel(h: Pick<Host, 'claudeAccount'>): string | undefined {
    const d = h.claudeAccount;
    if (!d) return undefined;
    if ('server' in d) return t('remote.session.serverLogin');
    if ('tag' in d) return this.accountTags.find((x) => x.id === d.tag)?.name;
    const a = this.remoteAccountById(d.account);
    return a ? displayName(a.name) : undefined;
  }

  /** What "Open Claude here" offers on host `h` (ctxitems.ts `remoteClaudeChoices`). */
  remoteClaudeMenu(h: Host, keepAlive: boolean): RemoteClaudeMenu {
    const accs = this.remoteAccountsOn(h);
    const ids = new Set(this.autoAccountsOn(h).map((a) => a.id));
    return {
      accounts: accs.map((a) => ({ id: a.id, name: displayName(a.name), sshOnly: isSshOnly(a), login: hostLogin(h, a.id), limit: limitText(this.limitOf(a.id)) })),
      tags: this.accountTags.filter((tg) => tg.accounts.some((id) => ids.has(id))).map((tg) => ({ id: tg.id, name: tg.name })),
      auto: this.settings.accountPolicy !== 'manual',
      hostDefault: this.hostDefaultLabel(h),
      keepAlive,
      open: (target, keep) => { this.openRemoteClaude(h.id, target, keep); },
      openAgent: (agent, keep) => { this.openRemoteAgent(h.id, agent, keep); },
      dialog: (keep) => { this.openNewSession({ place: h.id, what: 'claude', keep: keep && keepAlive }); },
    };
  }

  /** A plain click (or Enter in the palette) on a saved host opens Claude there (see `clickOpensClaude`). */
  get hostClickOpensClaude(): boolean {
    return clickOpensClaude(this.settings, tokenAccounts(this.accounts, this.sshOnlyAccounts).length + this.hosts.filter((h) => h.claudeLogins?.length).length);
  }

  /** The same for one host: a host whose default is the server's own login opens Claude with no account token at all. */
  clickOpensClaudeOn(h: Pick<Host, 'claudeAccount'>): boolean {
    return clickOpensClaude(this.settings, this.remoteAccountsOn(h as Host).length, false, !!h.claudeAccount && 'server' in h.claudeAccount);
  }

  /** A click on a saved host: Claude with the host's default when `hostClickOpensClaude`, the shell with `shell` (Shift) or
   *  otherwise. 'manual' = the caller offers the account list (automatic under the manual policy). */
  clickHost(hostId: string, shell = false, cell?: { col: number; row: number }): 'manual' | void {
    const h = this.hosts.find((x) => x.id === hostId);
    if (!shell && h && this.clickOpensClaudeOn(h)) return this.openRemoteClaude(hostId, null, false, cell);
    this.open({ kind: 'host', id: hostId }, cell);
  }

  /** Title of a remote pane: the account its session really runs with when the server said so (display only). */
  private remoteTitle(p: Pane): void {
    const h = this.hosts.find((x) => x.id === p.ref);
    const title = p.remote && h ? this.remoteTitleText(p.remote, h, p.autoName) : undefined;
    if (title) p.title = title;
  }

  /** "<name> @ <host>" when the pane has a name (always with its host: the name may come from the server), otherwise
   *  "Claude · <account> @ <host>" with the account its session really runs with. */
  private remoteTitleText(r: RemoteClaudePane, h: Host, auto?: string): string | undefined {
    const host = h.name || h.host;
    // The pane's own name (dialog, double-click or `/rename`), the one Claude gave the conversation, or its folder.
    const name = r.name || auto || folderName(r.cwd);
    if (name) return t('remote.session.paneTitle', { name, host });
    if (r.agent) return t('remote.session.paneTitle', { name: agentName(r.agent), host }); // Codex / opencode in `~`
    const id = r.liveAccountId ?? r.accountId;
    if (isServerLogin(id)) return t('store.pane.remoteClaude', { name: t('remote.session.serverLogin'), host });
    const acc = this.remoteAccountById(id);
    return acc ? t('store.pane.remoteClaude', { name: displayName(acc.name), host }) : undefined;
  }

  /** The display name of a remote pane's account (the server's own login included). */
  remoteAccountName(id: string): string {
    if (isServerLogin(id)) return t('remote.session.serverLogin');
    const a = this.remoteAccountById(id);
    return a ? displayName(a.name) : '';
  }

  /** A remote pane is being launched with `rc` (the only place a launch is certain): a plain pane's `loginOf` follows what this
   *  launch runs with; a launch with no sign-in (a lost own login) says why. */
  private noteLaunch(id: string, rc: RemoteClaudeSpawn | undefined): void {
    const p = this.paneById(id);
    if (!p?.remote || !rc) return;
    if (!rc.tokenKey && !rc.serverLogin && !rc.loginAccount) {
      const h = this.hostOfPane(p);
      this.toast(t('remote.login.toast.lost', { name: this.remoteAccountName(p.remote.accountId), host: h ? h.name || h.host : '' }));
    }
    const mark = markAtLaunch(p.remote, rc);
    if (mark === p.remote.loginOf) return;
    if (mark) p.remote.loginOf = mark; else delete p.remote.loginOf;
    this.persist();
  }

  /** A kept-alive pane reattached and the server said which account its session was born with (Rust checked the nonce). It
   *  only changes what the pane SHOWS, and only to an account that holds a token; the token stays the chosen account's. The
   *  report also says whether that session runs the account's own login on the server, the pane's `loginOf` (plan F6.1). */
  private onRemoteAccount(id: string, account: string | null, login = false): void {
    const p = this.paneById(id);
    if (!p?.remote?.tmux) return;
    // A kept-alive switch waits for this: its new session was created with the account it chose (anything else is not).
    const waiter = this.createdWaiters.get(id);
    if (waiter?.armed) waiter.done(account !== null && account === p.remote.accountId ? 'created' : 'other');
    // A session still running a login its host no longer lists (unticked by hand: its marks were cleared) does not mark the
    // pane again: it keeps that sign-in until it ends, and the pane's later new sessions use the token.
    const mark = markFromReport(p.remote, account, login);
    const keep = !mark || hostLogin(this.hostOfPane(p), mark) || p.remote.loginOf === mark;
    if (keep && mark !== p.remote.loginOf) { if (mark) p.remote.loginOf = mark; else delete p.remote.loginOf; this.persist(); }
    const live = liveAccountFor(account, p.remote.accountId, [...this.remoteAccountsOn(this.hostOfPane(p)).map((a) => a.id), SERVER_LOGIN]);
    if (live === p.remote.liveAccountId) return;
    if (live) p.remote.liveAccountId = live; else delete p.remote.liveAccountId;
    this.remoteTitle(p);
    this.persist();
    const real = live ? this.remoteAccountName(live) : '';
    const chosen = this.remoteAccountName(p.remote.accountId);
    if (real && chosen) this.toast(t('store.toast.keptAliveOtherAccount', { real, chosen }));
  }

  /** "Relaunch with <chosen account>": ends the kept-alive session on the server and starts a new one with the chosen
   *  account's token (resuming the conversation when its transcript is there). */
  relaunchWithChosen(id: string): void {
    const p = this.paneById(id);
    if (!p?.remote?.tmux || p.sleep) return; // detached: Reattach first (it would only lose track of the real account)
    // The pane keeps showing the account its session runs with until the new session reports it was created with the chosen
    // one (a fresh launch stops, saying so, when tmux can't end the old session).
    this.conn.userRestarted(id);
    this.restartNow(id, undefined, true);
  }

  /** The remote part of this launch: the spec's, plus the agent variables when they go to servers (Settings → Agents, off
   *  by default). The global ones under the pane's local account's own; token-only accounts and the server's own login have
   *  none of their own. Only in the copy sent to Rust (never saved), filtered like Rust checks them (agentenv.ts remoteEnv). */
  private remoteSpawnOf(pane: Pane): RemoteClaudeSpawn | undefined {
    const rc = pane.spec.remoteClaude;
    this.noteLaunch(pane.id, rc);
    if (!rc || !pane.remote || !this.settings.remoteAgentEnv || rc.agent) return rc; // never to Codex or opencode
    const acc = isServerLogin(pane.remote.accountId) ? undefined : this.accountById(pane.remote.accountId);
    // Next to a token or the account's own login, another credential in the variables would win over the account's.
    const env = remoteEnv($state.snapshot(this.settings.agentEnv) as EnvRow[], acc?.env, !!rc.tokenKey || !!rc.loginAccount);
    return env.length ? { ...rc, env } : rc;
  }

  /** A status line from a remote pane: it follows the conversation Claude is in (`/clear`, `/resume`) and its name
   *  (`/rename`). See remotefollow.ts. */
  private followRemote(id: string): void {
    const bar = this.remote.takeBar(id);
    const p = this.paneById(id);
    if (!bar || !p?.remote || p.remote.agent) return;
    if (bar.fiveHour || bar.sevenDay) this.noteLoginWorks(p);
    const elsewhere = new Set(this.allPanes.filter((o) => o !== p && o.ref === p.ref && o.remote).map((o) => o.remote!.sessionId));
    // The new process reports the pane's own conversation: the ids it left may be resumed again on purpose from now on.
    if (bar.sessionId && bar.sessionId === p.remote.sessionId) this.retiredIds.delete(id);
    const f = followBar(p.remote, bar, { lastName: this.barNames.get(id), openElsewhere: elsewhere, retired: this.retiredIds.get(id) ?? new Set() });
    if (f.seenName !== undefined) this.barNames.set(id, f.seenName);
    if (!f.sessionId && !f.cwd && f.name === undefined) return;
    if (f.sessionId) { p.remote.sessionId = f.sessionId; delete p.autoName; } // Claude's name was the old conversation's
    if (f.cwd) p.remote.cwd = f.cwd;
    if (f.name !== undefined) { if (f.name) p.remote.name = f.name; else delete p.remote.name; }
    if (f.sessionId || f.cwd || f.name !== undefined) this.remoteTitle(p); // the title also shows the folder
    this.refreshSshSpec(p, true);
    this.persist();
  }

  // ---------- sleep: hibernation, detaching a kept-alive session, "Make it live" (lifecycle.ts) ----------

  /** A Claude pane: local Claude, or Claude on an SSH host. */
  isClaudePane(p: Pane): boolean {
    return (p.kind === 'ssh' && !!p.remote) || (p.kind === 'agent' && isClaudeLaunch(p));
  }

  /** A saved sleep value only stays where it means something: `detached` on a kept-alive pane, `hibernated` on a Claude pane. */
  private normalizeSleep(p: Pane): void {
    const s = cleanSleep(p.sleep);
    const ok = s === 'detached' ? !!p.remote?.tmux : s === 'hibernated' ? this.isClaudePane(p) && !p.remote?.tmux : false;
    if (ok) p.sleep = s; else delete p.sleep;
  }

  /**
   * Hibernate (a plain Claude pane: Claude is closed, the conversation is kept) or detach (a kept-alive pane: the local ssh is
   * closed, the tmux session and its Claude keep running on the server). `sleep` is set BEFORE the kill so the exit that
   * follows is never taken for a drop (no reconnection) or for `/exit` (the conversation is kept).
   */
  private sleepPane(id: string, kind: Sleep): boolean {
    const p = this.paneById(id);
    if (!p || p.sleep || this.rotating.has(id)) return false;
    if (kind === 'detached' ? !p.remote?.tmux : !this.isClaudePane(p) || !!p.remote?.tmux) return false;
    p.sleep = kind;
    this.conn.cancel(id); // a reconnection already counting down must not wake it
    this.claudeSeen.delete(id);
    this.limitWatch.delete(id);
    this.limitReady.delete(id);
    this.forgetRemoteWatch(id);
    this.drafts.delete(id);
    this.liveTrial.delete(id);
    this.restartSeq.set(id, (this.restartSeq.get(id) ?? 0) + 1); // a restart still preparing must not wake it
    this.persist();
    void T.stop(id); // a launch still pending never spawns; the pane never stays "starting"
    return true;
  }

  /** The moon of a plain Claude pane. Returns 'busy' without `force` when Claude is working or waiting for an answer (or, on
   *  a host without Claude status, can't say): the button asks for a second click. */
  hibernate(id: string, force = false): 'busy' | void {
    const p = this.paneById(id);
    if (!p) return;
    const row = p.remote ? undefined : this.agents.find((a) => a.paneId === id);
    const status = p.remote ? this.remote.program(id)?.status : row?.statusKnown ? row.status : undefined;
    // Asks when Claude works or waits, or when it can't say (no status of its own, here or on the host).
    if (!force && (status === 'waiting' || asksBeforeNew({ running: this.live[id]?.state === 'running', status, remote: true }))) return 'busy';
    // Codex / opencode: learn its conversation first, so waking resumes it.
    if (p.remote?.agent) { void this.learnAgentSession(id, false).then(() => { if (this.paneById(id) === p && !p.sleep && !this.drafts.get(id)?.draft) this.sleepPane(id, 'hibernated'); }); return; }
    this.sleepPane(id, 'hibernated');
  }

  /** The moon of a kept-alive pane. */
  detach(id: string): void { this.sleepPane(id, 'detached'); }

  /** Wakes a sleeping pane: the same conversation (even with "Resume conversations" off), or the kept-alive session reattached. */
  wake(id: string): void {
    const p = this.paneById(id);
    // Only once the killed process is gone: its exit, arriving after `sleep` is cleared, would look like a drop.
    if (!p?.sleep || (this.live[id] && this.live[id].state !== 'exited') || this.waking.has(id)) return;
    this.waking.add(id);
    window.setTimeout(() => this.waking.delete(id), 30_000); // a cancelled host-key dialog never launches: allow a new try
    const was = p.sleep;
    this.lastActivity.delete(id);
    this.claudeSeen.delete(id);
    this.conn.userRestarted(id);
    this.restartNow(id, t(was === 'detached' ? 'lifecycle.reattachBanner' : 'lifecycle.wakeBanner'), false, true);
  }

  /** Every 30 s: idle Claude panes in every tab hibernate after `hibernateMinutes` without output or input (lifecycle.ts). */
  private async hibernateTick(): Promise<void> {
    const minutes = this.settings.hibernateMinutes;
    if (!(minutes > 0)) return;
    // A minimized window's timers may run once a minute: a stale scan is refreshed first rather than skipped.
    if (Date.now() - this.scanOkAt > 60_000) { try { await this.pollAgents(); } catch { /* evaluated with what there is */ } }
    // Local panes: whether a process Claude started in the pane (a build, a dev server) is still working comes from readings of
    // the pane's process tree taken by these ticks (the pane headers' reading stops while the window is hidden): this one and an
    // earlier one of the same process (owner decision D11, paneres.ts `treeQuiet`). Only taken when a local pane would hibernate
    // otherwise; no reading, no row for the pane, or no earlier reading to compare leaves it for a later tick.
    let sample: Record<string, PaneUse> | null = null;
    const localIds = this.hibernateCandidates(minutes, () => false).filter((p) => !p.remote).map((p) => p.id);
    if (localIds.length) { try { sample = byPane(await be.machinePanes(localIds)); } catch { sample = null; } }
    // Decided afresh after that wait (a draft, output or a setting may have changed meanwhile).
    const min = this.settings.hibernateMinutes;
    const now = Date.now();
    const quiet = new Map(localIds.map((id) => [id, treeQuiet(this.treeSeen.get(id), sample?.[id], now, this.live[id]?.startedAt, this.settings.hibernateSpareChildren)]));
    // This reading is the earlier one of the next look (a pane that is no longer a candidate starts over when it is again).
    for (const id of [...this.treeSeen.keys()]) if (!localIds.includes(id)) this.treeSeen.delete(id);
    for (const id of localIds) {
      const u = sample?.[id];
      if (u) this.treeSeen.set(id, { at: now, cpuMs: u.cpuMs, startedAt: this.live[id]?.startedAt, procs: u.procs, newest: u.newest }); else this.treeSeen.delete(id);
    }
    if (!(min > 0)) return;
    let left = 3; // a few per tick: each kill runs `taskkill` (Windows) or drops a connection
    for (const p of this.hibernateCandidates(min, (id) => !quiet.get(id))) {
      if (left <= 0) break;
      if (this.sleepPane(p.id, 'hibernated')) { left--; this.toast(t('lifecycle.toast.hibernated', { title: p.title, min })); }
    }
  }

  /** The Claude panes that would hibernate now (everything read afresh). `childBusy` = whether a local pane's own processes may
   *  still be working. */
  private hibernateCandidates(minutes: number, childBusy: (id: string) => boolean): Pane[] {
    const now = Date.now();
    const out: Pane[] = [];
    for (const w of this.workspaces) for (const p of w.panes) {
      if (!this.isClaudePane(p)) continue;
      const live = this.live[p.id];
      const local = !p.remote;
      // Local: only a status Claude wrote itself, from a scan that is not stale.
      const row = local ? this.agents.find((a) => a.paneId === p.id) : undefined;
      // Generous: a minimized window's timers may run only once a minute.
      const scanFresh = now - this.scanOkAt < Math.max(90_000, this.settings.scanIntervalSec * 3000);
      const status = local ? (row?.statusKnown && scanFresh ? row.status : undefined) : this.remote.program(p.id)?.status;
      const go = shouldHibernate({
        minutes, claude: true, kept: !!p.remote?.tmux, running: live?.state === 'running' && !p.sleep && T.has(p.id),
        locked: this.rotating.has(p.id), status: status ?? undefined,
        knowsConversation: local ? !!p.lastSession && !p.lastSession.ended : p.remote?.agent ? !!p.remote.agentSession : true,
        draft: !!this.drafts.get(p.id)?.draft, lastActivity: this.lastActivity.get(p.id), startedAt: live?.startedAt, now,
        // Local: a process Claude started in the pane (a build, a dev server) still using CPU would be closed with it.
        childrenBusy: local && childBusy(p.id),
      });
      if (go) out.push(p);
    }
    return out;
  }

  /** Panes just moved into tmux: a failure of that first launch (no tmux, too old, the handshake) puts them back. */
  private liveTrial = new Map<string, { name: string; until: number }>();

  /** The first launch after "Make it live" ended. A failure (not 0 = Claude exited, not 3 = detached and still alive) within
   *  the trial makes the pane a plain remote pane again, so Restart doesn't fail the same way forever; whatever the failed
   *  launch left on the server under the new name is ended. */
  private liveTrialExit(id: string, code: number | undefined): void {
    const trial = this.liveTrial.get(id);
    this.liveTrial.delete(id);
    const p = this.paneById(id);
    // 255 is a lost connection (the reconnection reattaches), not a failed launch.
    if (!trial || !p?.remote || p.remote.tmux !== trial.name || Date.now() > trial.until || code === 0 || code === 3 || code === 255) return;
    const was = $state.snapshot(p.remote) as RemoteClaudePane;
    delete p.remote.tmux;
    delete p.remote.liveAccountId;
    this.refreshSshSpec(p, true);
    this.remoteTitle(p);
    this.persist();
    void this.endOnServer(p, was);
    this.toast(t('lifecycle.toast.makeLiveFailed', { error: t('lifecycle.toast.exitCode', { code: code ?? '?' }) }));
  }

  /** "Make it live" is offered for this pane. */
  canMakeLive(p: Pane): boolean {
    return canMakeLive({ remote: !!p.remote, kept: !!p.remote?.tmux, sleep: p.sleep, running: this.live[p.id]?.state === 'running', remoteClaude: this.settings.remoteClaude });
  }

  /**
   * "Make it live": a remote Claude pane that is not kept alive moves into a new tmux session on its server with the same
   * conversation. Its `claude` is closed (relaunching kills the local ssh, so the server hangs up on it) and the new launch
   * resumes the conversation inside tmux. Checks first that the server has tmux (nothing changes otherwise). Returns 'busy'
   * without `force` when Claude may be working (or can't say): the button asks for a second click.
   */
  async makeLive(id: string, force = false): Promise<'busy' | void> {
    const p = this.paneById(id);
    if (!p?.remote || !this.canMakeLive(p)) return;
    // From the hibernated panel: only once its killed process is gone (its late exit would end the trial below).
    if (p.sleep && this.live[id] && this.live[id].state !== 'exited') return;
    const running = this.live[id]?.state === 'running';
    if (!force && asksBeforeNew({ running, status: this.remote.program(id)?.status, remote: true })) return 'busy';
    const h = p.ref ? this.hosts.find((x) => x.id === p.ref) : undefined;
    if (!h || !this.lockAll([p])) return;
    const host = h.name || h.host;
    try {
      if (hostKeyAction(h, this.settings.sshHostKeyPolicy) !== 'spawn' && !(await this.hostKeyGate(h))) return;
      // Does the server have tmux 3.2 or later? The check runs without a terminal: a host whose password is typed in the pane
      // can't answer it (`auth`), so that one goes ahead unchecked (a failed launch is rolled back, `liveTrialExit`).
      try {
        const list = await be.remoteTmuxSessions(uploadDest(h));
        if (!list.tmux) { this.toast(t('lifecycle.toast.noTmux', { host })); return; }
        if (!list.versionOk) { this.toast(t('lifecycle.toast.oldTmux', { host })); return; }
      } catch (e) {
        if (String(e) !== 'auth') { this.toast(t('lifecycle.toast.checkFailed', { host, error: String(e) })); return; }
      }
      if (this.paneById(id) !== p || !p.remote || p.remote.tmux || !this.canMakeLive(p)) return;
      if (running) await T.drain(id);
      if (this.paneById(id) !== p || !p.remote) return;
      // Codex / opencode: learn its conversation first, so the session resumes it.
      if (p.remote.agent) { await this.learnAgentSession(id); if (this.paneById(id) !== p || !p.remote || p.remote.tmux) return; }
      const wasAsleep = p.sleep;
      delete p.sleep;
      const name = newTmuxName();
      p.remote.tmux = name;
      this.forgetRemoteWatch(id);
      this.barMuted.add(id); // a status line still on its way belongs to the process being replaced
      this.limitWatch.set(id, freshWatch(Date.now() + LIMIT_COOLDOWN_MS));
      this.limitReady.delete(id);
      this.conn.userRestarted(id);
      this.refreshSshSpec(p, true);
      this.remoteTitle(p);
      this.persist();
      if (!p.remote) return; // demoted by the rebuild (its account is gone)
      try {
        this.liveTrial.set(id, { name, until: Date.now() + LIVE_TRIAL_MS });
        this.setLaunchDest(id, this.launchDestKey(p));
        const o = await T.restart($state.snapshot(p) as Pane, t('lifecycle.makeLiveBanner'));
        if (o.kind === 'failed') throw new Error(o.error);
      } catch (e) {
        this.liveTrial.delete(id);
        // Refused or not spawned: back to a plain remote pane (its old ssh was already replaced: it shows as exited, or asleep).
        if (this.paneById(id) === p && p.remote) {
          delete p.remote.tmux;
          if (wasAsleep) p.sleep = wasAsleep;
          this.refreshSshSpec(p, true);
          this.persist();
        }
        this.barMuted.delete(id);
        // (T.restart already settled it: exited, or still running on its old ssh when Rust refused before touching it.)
        this.toast(t('lifecycle.toast.makeLiveFailed', { error: e instanceof Error ? e.message : String(e) }));
      }
    } finally {
      this.unlockAll([p]);
    }
  }

  // ---------- pane names (panename.ts, plan F3.6) ----------

  /** Saved names cleaned once at start, and every Claude pane titled by the rules below. */
  private normalizeNames(p: Pane): void {
    const n = cleanUserName(p.name), a = cleanUserName(p.autoName);
    if (n) p.name = n; else delete p.name;
    if (a && this.isClaudePane(p)) p.autoName = a; else delete p.autoName;
    if (typeof p.baseTitle === 'string' && p.name) p.baseTitle = p.baseTitle.slice(0, 200); else delete p.baseTitle;
    this.retitle(p);
  }

  /** The one place a pane's title is computed. Claude panes: the user's name, Claude's name for the conversation, the folder,
   *  then the old default ("Claude · <account>", with "@ <host>" on a server). Other panes: the user's name or their own title. */
  retitle(p: Pane): void {
    if (p.remote) { this.remoteTitle(p); return; }
    const acc = p.kind === 'agent' ? this.accountById(p.ref) : undefined;
    if (acc && isClaudeLaunch(p)) {
      p.title = claudeName({ user: p.name, auto: p.autoName, folder: folderName(p.spec.cwd, this.home || undefined), fallback: `Claude · ${acc.name}` });
      return;
    }
    if (p.name) p.title = p.name;
  }

  /** A terminal title: in a Claude pane, a title that names the conversation names the pane (unless the user named it). */
  private titleSeen(id: string, title: string): void {
    const p = this.paneById(id);
    if (!p || !this.isClaudePane(p)) return;
    const name = titleToName(title);
    if (!name || name === p.autoName) return;
    p.autoName = name;
    this.retitle(p);
    this.persist();
  }

  /** Double-click on a pane's title: its own name (empty = back to the automatic one). */
  renamePane(id: string, raw: string): void {
    const p = this.paneById(id);
    if (!p) return;
    const v = cleanUserName(raw);
    if (p.remote) {
      if (v) p.remote.name = v; else delete p.remote.name;
      this.barNames.delete(id); // a later `/rename` still renames it
    } else if (this.isClaudePane(p)) {
      if (v) p.name = v; else delete p.name;
    } else if (v) {
      if (p.baseTitle === undefined) p.baseTitle = p.title;
      p.name = v;
    } else {
      if (p.baseTitle !== undefined) p.title = p.baseTitle;
      delete p.name; delete p.baseTitle;
    }
    this.retitle(p);
    this.persist();
  }

  // ---------- conversation picker (conversations.ts, plan F3.5) ----------

  /** A Claude pane whose folder's conversations can be listed: local Claude (its account folder), or Claude on a host. */
  canPickConversation(p: Pane): boolean {
    if (p.remote?.agent) return false; // Codex / opencode: their own conversations, learned from the server
    if (p.remote) return this.settings.remoteClaude && !!this.hosts.find((x) => x.id === p.ref);
    const acc = p.kind === 'agent' ? this.accountById(p.ref) : undefined;
    return !!acc && isClaudeLaunch(p) && !!p.spec.cwd;
  }

  /** The folder the picker lists for this pane. */
  pickerFolder(p: Pane): string {
    return p.remote ? p.remote.cwd : p.spec.cwd ?? '';
  }

  /** Conversations other panes have open: on the same server (remote), or in any local account (`conversationsOpenOn`). */
  conversationsOpenElsewhere(p: Pane): Set<string> {
    return p.remote ? this.conversationsOpenOn({ hostId: p.ref ?? '' }, p.id) : this.conversationsOpenOn({ accountId: p.ref ?? '' }, p.id);
  }
  /** Conversations open in any pane (but `except`): on host `hostId`'s server, or on this PC. The same keys as restoring a tab
   *  (savedws.ts `convKeys`): a remote conversation by its server's destination, so two saved hosts for one server count as one;
   *  a local one in ANY account, since accounts link their `projects` folder to ~/.claude's (accounts.rs `prepare`), so one
   *  transcript can be reached from several accounts. */
  conversationsOpenOn(where: { hostId: string } | { accountId: string }, except?: string): Set<string> {
    const keys = this.openConversations(except).flatMap(SW.convKeys);
    if ('hostId' in where) {
      const pre = `r|${this.destOf(where.hostId) ?? ''}|`;
      return new Set(keys.filter((k) => k.startsWith(pre)).map((k) => k.slice(pre.length)));
    }
    return new Set(keys.filter((k) => k.startsWith('l|')).map((k) => k.slice(k.lastIndexOf('|') + 1)));
  }

  /** The pane's own conversation now. */
  conversationOf(p: Pane): string | undefined {
    return p.remote ? p.remote.sessionId : p.lastSession && !p.lastSession.ended ? p.lastSession.id : undefined;
  }

  /** The saved conversations of the pane's folder (here, or on its host over one `ssh` with no terminal). */
  async listConversations(paneId: string): Promise<be.ConversationListing> {
    const p = this.paneById(paneId);
    if (!p || !this.canPickConversation(p)) return { conversations: [], missingFolder: false };
    return p.remote ? this.listFolderConversations({ hostId: p.ref ?? '' }, p.remote.cwd) : this.listFolderConversations({ accountId: p.ref ?? '' }, this.pickerFolder(p));
  }
  /** The saved conversations of a folder: on host `hostId` (one `ssh` with no terminal, after the host key check), or in local
   *  account `accountId`'s folder. Also the New session dialog's "Resume one…". */
  async listFolderConversations(where: { hostId: string } | { accountId: string }, cwd: string): Promise<be.ConversationListing> {
    let raw: be.ConversationListing;
    if ('hostId' in where) {
      const h = this.hosts.find((x) => x.id === where.hostId);
      if (!h || !this.settings.remoteClaude || !validRemoteDir(cwd)) return { conversations: [], missingFolder: false };
      if (hostKeyAction(h, this.settings.sshHostKeyPolicy) !== 'spawn' && !(await this.hostKeyGate(h))) throw new Error('hostkey');
      raw = await be.remoteConversations(uploadDest(h), cwd.trim());
    } else {
      const acc = this.accountById(where.accountId);
      if (!acc || providerOf(acc) !== 'claude' || !cwd.trim()) return { conversations: [], missingFolder: false };
      raw = await be.claudeConversations(acc.dir, cwd.trim());
    }
    return { conversations: cleanConversations(raw?.conversations), missingFolder: raw?.missingFolder === true };
  }

  /** Open conversation `convId` of the pane's folder: `here` (this pane continues it; asks first when Claude is working, like
   *  a new conversation) or in a new pane next to it (same account, folder and arguments). Never one another pane has open. */
  async openConversation(paneId: string, convId: string, where: 'here' | 'new', force = false): Promise<'busy' | 'open' | void> {
    const p = this.paneById(paneId);
    if (!p || !isRemoteSessionId(convId) || !this.canPickConversation(p)) return;
    if (this.conversationsOpenElsewhere(p).has(convId)) return 'open';
    if (where === 'here') {
      if (convId === this.conversationOf(p)) return;
      return this.newConversation(paneId, force, convId);
    }
    const cell = { col: p.col, row: p.row };
    if (p.remote) {
      if (!this.settings.remoteClaude) { this.toast(t('store.toast.remoteClaudeOff')); return; }
      // The same account and tag as this pane (already the host's shared one, when it shares one).
      this.open({ kind: 'remoteclaude', hostId: p.ref!, accountId: p.remote.accountId, keepAlive: !!p.remote.tmux, ...(p.tagId ? { tagId: p.tagId } : {}),
        opts: { cwd: p.remote.cwd, sessionId: convId, ...(p.remote.args ? { args: [...p.remote.args] } : {}) } }, cell);
      return;
    }
    this.open({ kind: 'claude', accountId: p.ref!, cwd: p.spec.cwd, resumeId: convId, ...(p.tagId ? { tagId: p.tagId } : {}) }, cell);
  }

  // ---------- kept-alive sessions of a host (conversations.ts, plan F3.4) ----------

  /** Orchestra's kept-alive sessions on the host (one `ssh` with no terminal). */
  async listKept(hostId: string): Promise<be.TmuxListing> {
    const h = this.hosts.find((x) => x.id === hostId);
    if (!h) return { tmux: false, versionOk: false, sessions: [] };
    if (hostKeyAction(h, this.settings.sshHostKeyPolicy) !== 'spawn' && !(await this.hostKeyGate(h))) throw new Error('hostkey');
    const raw = await be.remoteTmuxSessions(uploadDest(h));
    return { tmux: raw.tmux === true, versionOk: raw.versionOk !== false, sessions: cleanKeptSessions(raw.sessions) };
  }

  /** The pane that owns a kept-alive session of this host, if one is open. */
  keptOwner(hostId: string, name: string): Pane | undefined {
    const dest = this.destOf(hostId);
    return keptOwnerOf(name, this.allPanes, (ref) => ref === hostId || (!!ref && !!dest && this.destOf(ref) === dest));
  }

  /** A session Orchestra tried to end (a pane closed or moved on, its account removed) and could not confirm gone: it is never
   *  reattached (it may run with a removed account's token), only ended again or forgotten. */
  keptUnresolved(hostId: string, name: string): boolean {
    return this.unresolvedKept.some((x) => x.hostId === hostId && x.name === name);
  }

  /** A saved or closed tab that names this kept-alive session of the host (it would reattach it when reopened). */
  keptInTab(hostId: string, name: string): { name: string; savedId?: string } | undefined {
    const dest = this.destOf(hostId);
    const hit = (s: SavedWorkspace) => s.panes.some((p) => p.remote?.tmux === name && (!p.remote.dest || p.remote.dest === dest));
    const sv = this.savedWorkspaces.find(hit);
    if (sv) return { name: sv.name, savedId: sv.id };
    const cl = this.closedTabs.find(hit);
    return cl ? { name: cl.name } : undefined;
  }

  /** Reattach a session no pane owns: a new kept-alive pane with that session's name, folder and conversation. The account
   *  is the host's default as for any new pane (the server's report is display only); a ready session is reattached without
   *  sending anything, and only a session that ended meanwhile gets a new one with that account. */
  reattachKept(hostId: string, s: be.KeptSession): 'manual' | void {
    // Only a session that got its token: one that never did would be recreated, which is opening a new pane, not reattaching.
    if (!s.ready || this.keptOwner(hostId, s.name) || this.keptUnresolved(hostId, s.name)) return;
    const cwd = s.cwd && validRemoteDir(s.cwd) ? s.cwd : undefined;
    // Its conversation, unless another pane of that server has it open (if the session died meanwhile, the launch would resume it).
    const h = this.hosts.find((x) => x.id === hostId);
    const dest = h ? this.destOf(h.id) : undefined;
    const taken = !!s.sessionId && this.openConversations().flatMap(SW.convKeys).includes(`r|${dest ?? ''}|${s.sessionId}`);
    const sid = s.sessionId && !taken ? s.sessionId : undefined;
    if (s.agent === 'codex' || s.agent === 'opencode') { this.openRemoteAgent(hostId, s.agent, true, undefined, { ...(cwd ? { cwd } : {}), tmux: s.name }); return; }
    return this.openRemoteClaude(hostId, null, true, undefined, { ...(cwd ? { cwd } : {}), ...(sid ? { sessionId: sid } : {}), tmux: s.name });
  }

  /** End a session no pane owns (`tmux kill-session` over one `ssh`, no token read). */
  async endKept(hostId: string, name: string): Promise<boolean> {
    const h = this.hosts.find((x) => x.id === hostId);
    if (!h || !isTmuxName(name)) return false;
    // A pane, or a saved or closed tab, still names it: ended from there (said, so "End again" never silently does nothing).
    if (this.keptOwner(hostId, name) || this.keptInTab(hostId, name)) { this.toast(t('lifecycle.kept.stillNamed', { name })); return false; }
    const r: RemoteClaudePane = { accountId: SERVER_LOGIN, cwd: '~', sessionId: newSessionId(), tmux: name };
    const s = remoteClaudeSpec(h, r, this.settings.sshHostKeyPolicy);
    if (!s.remoteClaude) return false;
    try {
      const out = await be.remoteClaudeEnd({ id: `kept-${name}`, program: s.program, args: s.args, env: s.env, cols: 80, rows: 24, remoteClaude: s.remoteClaude });
      // Not confirmed gone (still there, tmux answered something else, no connection): said, never taken for ended.
      if (!endedOk(out)) { this.toast(t('store.toast.keptAliveEndFailed', { name, error: out === 'unreachable' ? t('store.toast.keptAliveUnreachable') : '' })); return false; }
      this.forgetUnresolved(hostId, name);
      return true;
    } catch (e) {
      this.toast(t('store.toast.keptAliveEndFailed', { name, error: String(e) }));
      return false;
    }
  }

  /** Is a Claude pane we could start over (local Claude kinds that resume, or Claude on a host)? */
  canNewConversation(p: Pane): boolean {
    if (p.remote) return this.settings.remoteClaude;
    const acc = p.kind === 'agent' ? this.accountById(p.ref) : undefined;
    return !!acc && kindOf(providerOf(acc)).launch.sessions !== 'none';
  }

  /**
   * "Restart with a new conversation": Claude (and, kept alive, its tmux session on the server) is closed and a new
   * conversation starts in the same place, with the same account, folder and arguments. Returns 'busy' without `force` when
   * Claude is working, or when it can't tell (a remote pane without Claude status): the button then asks for a second click.
   */
  async newConversation(id: string, force = false, chosen?: string): Promise<'busy' | void> {
    const p = this.paneById(id);
    if (!p || !this.canNewConversation(p)) return;
    // Just put to sleep: only once its killed process is gone (that exit, after `sleep` is cleared, would look like a drop).
    if (p.sleep && this.live[id] && this.live[id].state !== 'exited') return;
    // The conversation picker (F3.5): continue `chosen` instead of a new one. Never one another pane has open.
    if (chosen !== undefined && (!isRemoteSessionId(chosen) || this.conversationsOpenElsewhere(p).has(chosen))) return;
    const banner = chosen ? t('lifecycle.picker.banner') : t('remote.session.newBanner');
    // A detached pane's Claude keeps running unseen (maybe mid-turn) and a new conversation ends its session: it asks too.
    const running = (!!this.live[id] && this.live[id].state !== 'exited') || p.sleep === 'detached';
    const status = p.sleep ? undefined : p.remote ? this.remote.program(id)?.status : this.agents.find((a) => a.paneId === id)?.status;
    if (!force && asksBeforeNew({ running, status, remote: !!p.remote || p.sleep === 'detached' })) return 'busy';
    if (!p.remote) {
      delete p.sleep; // a new conversation wakes a hibernated pane
      // Local: forget the conversation; the dying process's last scan can't hand it back (`retiredLocal`).
      const was = p.lastSession?.id ?? this.agents.find((a) => a.paneId === id)?.sessionId ?? undefined;
      if (was && was !== chosen) this.retiredLocal.set(id, was);
      const acc = this.accountById(p.ref);
      if (chosen && acc) p.lastSession = { id: chosen, dir: acc.dir, since: Date.now() }; else delete p.lastSession;
      delete p.autoName; // Claude's name was the old conversation's
      this.claudeSeen.delete(id);
      this.retitle(p);
      this.persist();
      this.conn.userRestarted(id);
      // A chosen conversation is resumed even with "Resume conversations" off.
      this.restartNow(id, banner, false, !!chosen);
      return;
    }
    if (!this.lockAll([p])) return;
    try {
      const h = p.ref ? this.hosts.find((x) => x.id === p.ref) : undefined;
      if (!h) return;
      // The host key first (hosts with a saved secret): cancelled, nothing changes.
      if (hostKeyAction(h, this.settings.sshHostKeyPolicy) !== 'spawn' && !(await this.hostKeyGate(h))) return;
      await T.drain(id); // a status line still on its way belongs to the old conversation
      if (this.paneById(id) !== p || !p.remote) return;
      delete p.sleep; // going ahead: it wakes (a detached one's session is ended below)
      const old = $state.snapshot(p.remote) as RemoteClaudePane;
      const retired = this.retiredIds.get(id) ?? new Set<string>();
      retired.add(old.sessionId);
      this.retiredIds.set(id, retired);
      p.remote.sessionId = chosen ?? newSessionId();
      const leftAgent = p.remote.agentSession;
      this.leaveAgentSession(p); // Codex / opencode: a new one
      if (chosen) retired.delete(chosen); // picked on purpose: it may be followed again
      delete p.autoName;
      // Kept alive: a new tmux session (the old one, with the old conversation, is ended on the server), so a failed launch
      // can never reattach to the old conversation.
      if (old.tmux) { p.remote.tmux = newTmuxName(); delete p.remote.liveAccountId; void this.endOnServer(p, old); }
      // A name Claude gave the old conversation goes with it (one given in "Open Claude here…" stays).
      if (old.name && old.name === this.barNames.get(id)) delete p.remote.name;
      this.barNames.delete(id);
      this.barMuted.add(id);
      this.limitWatch.set(id, freshWatch(Date.now() + LIMIT_COOLDOWN_MS));
      this.limitFrom.delete(id);
      this.remoteTitle(p);
      this.conn.userRestarted(id);
      this.refreshSshSpec(p, true);
      this.persist();
      if (!p.remote || !T.has(id)) return; // demoted by the rebuild, or not mounted: its next launch starts the new one
      try {
        this.setLaunchDest(id, this.launchDestKey(p));
        const o = await T.restart($state.snapshot(p) as Pane, banner);
        if (o.kind === 'failed') throw new Error(o.error);
      } catch (e) {
        // Refused or not spawned: a plain pane goes back to its conversation (Restart resumes it). A kept-alive one can't (its
        // old session was ended): it keeps the new id and name for its next launch.
        if (this.paneById(id) === p && p.remote && !old.tmux) {
          p.remote.sessionId = old.sessionId;
          if (leftAgent) { p.remote.agentSession = leftAgent; this.agentRetired.get(id)?.delete(leftAgent); } // Codex / opencode too
          if (old.name) p.remote.name = old.name;
          retired.delete(old.sessionId);
          this.remoteTitle(p);
          this.refreshSshSpec(p, true);
          this.persist();
        }
        this.barMuted.delete(id);
        // (T.restart already settled it: exited, or still running on its old process when Rust refused before touching it.)
        this.toast(t('remote.session.newFailed', { error: e instanceof Error ? e.message : String(e) }));
      }
    } finally {
      this.unlockAll([p]);
    }
  }

  /** A remote pane becomes a plain SSH pane of its host (title and icon too). */
  private demote(p: Pane, h: Host | undefined): void {
    delete p.remote; delete p.spec.remoteClaude; delete p.tagId; delete p.sleep;
    if (p.held === 'account' || p.held === 'elsewhere') delete p.held; // a plain SSH pane of a host that exists can start
    if (!h) return;
    p.spec = sshSpec(h, this.settings.sshHostKeyPolicy);
    p.title = h.name || h.host;
    p.icon = 'server';
  }

  /** The user just removed account `id` or its token. Every kept-alive session that runs with it (chosen, or reported as
   *  the one it was born with) or belongs to a pane of it is ended on the server (one `ssh` running `tmux kill-session`; a
   *  failure toasts the session name), and panes whose chosen account can no longer launch become plain SSH panes. */
  private demoteFor(id: string): void {
    for (const w of this.workspaces) for (const p of w.panes) {
      const r = p.remote;
      if (!r || (r.accountId !== id && r.liveAccountId !== id)) continue;
      // A held pane never ran here: a session named by one held `elsewhere` is another pane's, by one held `imported` the file's.
      // A session that runs the account's own login (it holds no token) stays while the account does.
      const ownLogin = r.loginOf === id && !!this.remoteAccountById(id) && hostLogin(this.hostOfPane(p), id);
      let renamed = false;
      if (r.tmux && p.held !== 'elsewhere' && p.held !== 'imported' && !ownLogin) {
        // Ended by its old name; the pane takes a new one at once (before the wait), so nothing (a Restart, a reconnection)
        // can reattach a session that may still run with the removed account's token. If it can't be confirmed ended, it is
        // listed in its host's "Kept-alive sessions…" to end again.
        const was = $state.snapshot(r) as RemoteClaudePane;
        r.tmux = newTmuxName();
        renamed = true;
        void this.endOnServer(p, was);
        if (p.sleep === 'detached') delete p.sleep;
      }
      if (!isServerLogin(r.accountId) && !this.launchableOn(r.accountId, this.hostOfPane(p))) {
        this.demote(p, p.ref ? this.hosts.find((x) => x.id === p.ref) : undefined);
      } else if (r.liveAccountId || renamed) {
        delete r.liveAccountId; // its session is being ended: the next launch creates one (new name) with the chosen account
        this.refreshSshSpec(p, true);
        this.remoteTitle(p);
      }
    }
    // Saved tabs and closed tabs too: their kept-alive sessions of that account are ended on the server, and their panes that
    // can no longer launch become plain SSH panes there as well (no token entry stays reachable without a card).
    // Only the panes whose host can't launch it any more (a host that lists the account's own login still can).
    const gone = (sp: SavedPane) => sp.remote?.accountId === id && !this.launchableOn(id, sp.ref ? this.hosts.find((x) => x.id === sp.ref) : undefined);
    const sweep = <T extends SavedWorkspace>(list: T[]): T[] => {
      let changed = false;
      const out = list.map((s) => {
        if (!s.panes.some(gone)) return s;
        changed = true;
        return { ...s, panes: s.panes.map((sp) => {
          if (!gone(sp) || !sp.remote) return sp;
          if (sp.remote.tmux) void this.endSavedOnServer(sp);
          const { remote: _r, tagId: _t, ...rest } = sp;
          return { ...rest, icon: 'server' };
        }) };
      });
      return changed ? out : list;
    };
    const saved0 = $state.snapshot(this.savedWorkspaces) as SavedWorkspace[];
    const saved = sweep(saved0);
    if (saved !== saved0) this.savedWorkspaces = saved;
    const closed0 = $state.snapshot(this.closedTabs) as SW.ClosedTab[];
    const closed = sweep(closed0);
    if (closed !== closed0) this.closedTabs = closed;
  }

  /** Ends on the server the kept-alive session a saved or closed tab's pane names (as closing that pane would), on the server
   *  the tab was saved for. */
  private async endSavedOnServer(sp: SavedPane): Promise<void> {
    const p = SW.paneFromSaved(sp);
    if (p.remote?.tmux) await this.endOnServer(p, undefined, true, sp.remote?.dest);
  }

  /**
   * Ends a pane's kept-alive session on the server (`was`: the session it had before a change; default its current one), with
   * one `ssh` running `tmux kill-session` (no terminal, never the token). Ended or already gone: said, and any record of it
   * dropped. Otherwise (the server answered but tmux could not end it or say, ssh failed, no answer in time) it may still be
   * running: said, and with `track` (the pane no longer owns that session: it was closed, or moved on) recorded with its host
   * so that host's "Kept-alive sessions…" lists it to end again (owner decision D4). The record is written BEFORE the ssh
   * runs (quitting Orchestra meanwhile must not lose it) and dropped only on ended or absent. `dest`: the server the session
   * is on (default: where the pane was launched); a host edited since to point elsewhere is not asked (its answer would be
   * about another server). Everything it needs is read before the wait.
   */
  private async endOnServer(p: Pane, was?: RemoteClaudePane, track = true, dest?: string): Promise<EndOutcome> {
    const r0 = was ?? p.remote;
    if (!r0?.tmux || !isTmuxName(r0.tmux)) return 'absent';
    // Built here, not through refreshSshSpec: that one turns the pane of a removed account into a plain SSH pane, and the
    // kept-alive Claude of a removed account (which still holds its token on the server) must be ended all the more.
    const h = p.ref ? this.hosts.find((x) => x.id === p.ref) : undefined;
    const label = `${p.title} (${r0.tmux})`;
    if (!h) { this.toast(t('store.toast.keptAliveEndFailed', { name: label, error: '' })); return 'failed'; }
    const here = destinationKey(h);
    const on = dest ?? this.paneDests.get(p.id) ?? here;
    const entry: UnresolvedKept = { hostId: h.id, dest: on, name: r0.tmux, title: p.title, at: Date.now(), why: 'failed' };
    const record = (why: UnresolvedKept['why']) => {
      if (!track) return;
      this.unresolvedKept = addUnresolved($state.snapshot(this.unresolvedKept) as UnresolvedKept[], { ...entry, why });
      this.persist(); // in the state from now on (quitting saves it at once: `beforeunload`)
    };
    const unresolved = (out: EndOutcome, error = ''): EndOutcome => {
      this.toast(t(track ? 'store.toast.keptAliveUnresolved' : 'store.toast.keptAliveEndFailed', { name: label, host: h.name || h.host, error: out === 'unreachable' ? t('store.toast.keptAliveUnreachable') : error }));
      return out;
    };
    const r = cleanRemote($state.snapshot(r0));
    const s = r?.tmux ? remoteClaudeSpec(h, r, this.settings.sshHostKeyPolicy) : undefined;
    record('failed'); // until the server says it is gone
    if (on !== here || !s?.remoteClaude) return unresolved('failed');
    let out: EndOutcome;
    let error = '';
    try {
      out = await be.remoteClaudeEnd({ id: p.id, program: s.program, args: s.args, env: s.env, cols: 80, rows: 24, remoteClaude: s.remoteClaude });
    } catch (e) {
      out = 'unreachable'; // no answer in time: nothing is known
      error = String(e);
    }
    if (endedOk(out)) {
      this.forgetUnresolved(entry.hostId, entry.name);
      this.toast(t('store.toast.keptAliveEnded', { name: label }));
      return out;
    }
    if (out === 'unreachable') record('unreachable');
    return unresolved(out, error);
  }

  /** A record of a session that may still run is no longer needed (it ended, the server no longer lists it, or the user said so). */
  forgetUnresolved(hostId: string, name: string): void {
    if (!this.unresolvedKept.some((x) => x.hostId === hostId && x.name === name)) return;
    this.unresolvedKept = removeUnresolved($state.snapshot(this.unresolvedKept) as UnresolvedKept[], hostId, name);
    this.persist();
  }



  /** Saves an account's `claude setup-token` token in the vault (only the flag stays in the state). */
  async saveAccountToken(id: string, token: string): Promise<boolean> {
    const a = this.remoteAccountById(id);
    if (!a || !validToken(token)) { this.toast(t('store.toast.tokenInvalid')); return false; }
    try { await be.secretSet(tokenKey(a.id), token.trim()); } catch (e) { this.toast(t('store.toast.tokenSaveFailed', { error: String(e) })); return false; }
    a.hasToken = true;
    this.persist();
    this.toast(t('store.toast.tokenSaved', { name: displayName(a.name) }));
    return true;
  }

  async removeAccountToken(id: string): Promise<void> {
    const a = this.accountById(id); // local accounts only: an SSH-only account without its token is removed whole
    if (!a) return;
    try { await be.secretDelete(tokenKey(a.id)); } catch (e) { this.toast(t('store.toast.tokenSaveFailed', { error: String(e) })); return; }
    delete a.hasToken;
    this.demoteFor(id);
    this.persist();
    this.toast(t('store.toast.tokenRemoved', { name: displayName(a.name) }));
  }

  /** Drops the token flag of accounts whose vault entry is gone. Only an explicit "not there" drops it (ACC-06): when
   *  Credential Manager can't be read the flag stays (checked again at the next start) and the user is told. */
  private async checkTokens(): Promise<void> {
    const flagged = [...this.accounts, ...this.sshOnlyAccounts].filter((a) => a.hasToken);
    const r = await verifyTokenFlags(flagged.map((a) => a.id), tokenKey, be.secretExists);
    for (const a of flagged) if (r.missing.includes(a.id)) delete a.hasToken;
    if (r.unavailable.length) this.toast(t('store.toast.tokensUnchecked', { n: r.unavailable.length }));
  }

  // ---------- SSH-only accounts (only a token; see sshonly.ts) ----------

  /** "SSH hosts only": an account with no local folder. With a token, the token goes to the vault first (same validation as
   *  any account token) and the account is added only if that worked. Without one (plan F6.1) it is used only through its own
   *  login on the servers whose host settings tick it. No folder, no login terminal, nothing local. */
  async addSshOnlyAccount(rawName: string, token: string): Promise<boolean> {
    if (!this.settings.remoteClaude) { this.toast(t('store.toast.remoteClaudeOff')); return false; }
    const name = cleanName(rawName);
    if (!name) return false;
    const withToken = token.trim() !== '';
    if (withToken && !validToken(token)) { this.toast(t('store.toast.tokenInvalid')); return false; }
    if (this.sshOnlyAccounts.length >= SSH_ONLY_LIMITS.count) { this.toast(t('store.toast.sshOnlyFull', { n: SSH_ONLY_LIMITS.count })); return false; }
    const id = freeId([...this.accounts, ...this.sshOnlyAccounts].map((a) => a.id), () => uid('acc'));
    // The token first, then the account, and the state with it saved and acknowledged before reporting success (ENG-04). If
    // that save fails, the account and its token are taken back (a token must never stay behind without its account); if the
    // token can't be deleted either, the account stays, so its card can remove it.
    const key = tokenKey(id);
    const r = await createWithSecret({
      ...(withToken ? { writeSecret: () => be.secretSet(key, token.trim()), deleteSecret: () => be.secretDelete(key) } : {}),
      add: () => this.sshOnlyAccounts.push({
        id, name, provider: 'claude', sshOnly: true, ...(withToken ? { hasToken: true as const } : {}),
        color: ACCOUNT_COLORS[(this.accounts.length + this.sshOnlyAccounts.length) % ACCOUNT_COLORS.length],
      }),
      commit: () => this.flushState(),
      unadd: () => { this.sshOnlyAccounts = this.sshOnlyAccounts.filter((a) => a.id !== id); this.persist(); },
    });
    if (!r.ok) {
      if (r.stage === 'secret') this.toast(t('store.toast.tokenSaveFailed', { error: r.error }));
      else if (r.stage === 'commit') this.toast(t('store.toast.accountNotSaved', { name, error: r.error }));
      else { this.toast(t('store.toast.accountKeptUnsaved', { name, error: r.error, cleanup: r.cleanupError })); return true; } // it exists: its card can remove it
      return false;
    }
    this.toast(t(withToken ? 'store.toast.sshOnlyCreated' : 'remote.login.toast.createdNoToken', { name }));
    return true;
  }

  // ---------- an account's own login on a server (plan F6.1) ----------

  /** How many open panes on host `hostId` last ran with account `id`'s own login there (the host dialog warns on untick). */
  loginPanes(hostId: string, id: string): number { return this.allPanes.filter((p) => p.ref === hostId && p.remote?.loginOf === id).length; }

  /** The hosts that list account `id` as signed in there with its own login. */
  hostsWithLogin(id: string): Host[] { return this.hosts.filter((h) => hostLogin(h, id)); }

  /** A status line with usage from a pane that ran with its account's own login: that login works on that host, so Automatic,
   *  tags and rotations may pick it there from now on. */
  private noteLoginWorks(p: Pane): void {
    const r = p.remote;
    const h = this.hostOfPane(p);
    if (!r || !h || r.loginOf !== r.accountId || r.liveAccountId || !hostLogin(h, r.accountId)) return;
    if ((h.claudeLoginsReady ?? []).includes(r.accountId)) return;
    h.claudeLoginsReady = [...(h.claudeLoginsReady ?? []), r.accountId];
    this.persist();
  }

  /** Account `id` is no longer signed in on host `h` (unticked, signed out, or the account is gone): the host forgets it, and the
   *  open panes there that ran with it lose their mark, so their next launch uses the account's token (or stops without one). */
  private forgetHostLogin(h: Host, id: string): void {
    const drop = (l?: string[]) => { const v = (l ?? []).filter((x) => x.toLowerCase() !== id.toLowerCase()); return v.length ? v : undefined; };
    const logins = drop(h.claudeLogins), ready = drop(h.claudeLoginsReady);
    if (logins) h.claudeLogins = logins; else delete h.claudeLogins;
    if (ready) h.claudeLoginsReady = ready; else delete h.claudeLoginsReady;
    // The panes' marks stay: their next launch fails closed (it never types the token on its own). Only an untick in the host
    // dialog clears them (`clearLoginMarks`).
  }

  /** An untick made by hand in the host dialog (which warned): the panes of host `hostId` that ran account `id` with its own
   *  login lose the mark, in every tab, saved tab and closed tab, so their next launch uses the account's token. */
  private clearLoginMarks(hostId: string, id: string): void {
    for (const p of this.allPanes) if (p.ref === hostId && p.remote?.loginOf === id) delete p.remote.loginOf;
    const hit = (sp: SavedPane) => sp.ref === hostId && sp.remote?.loginOf === id;
    const sweep = <T extends SavedWorkspace>(list: T[]): T[] => list.map((sw) => (sw.panes.some(hit)
      ? { ...sw, panes: sw.panes.map((sp) => { if (!hit(sp) || !sp.remote) return sp; const { loginOf: _l, ...rest } = sp.remote; return { ...sp, remote: rest }; }) }
      : sw));
    if (this.savedWorkspaces.some((sw) => sw.panes.some(hit))) this.savedWorkspaces = sweep($state.snapshot(this.savedWorkspaces) as SavedWorkspace[]);
    if (this.closedTabs.some((sw) => sw.panes.some(hit))) this.closedTabs = sweep($state.snapshot(this.closedTabs) as SW.ClosedTab[]);
  }

  /** The open panes on `h` that run account `id` with its own login and could still write its folder there. */
  private livePanesWithLogin(h: Host, id: string): Pane[] {
    return this.allPanes.filter((p) => p.ref === h.id && p.remote?.accountId === id && p.remote.loginOf === id
      && (p.sleep === 'detached' || (!p.sleep && !!this.live[p.id] && this.live[p.id].state !== 'exited')));
  }

  /** "Sign out on this server": signs account `id` out of its own login on host `hostId` and removes its folder there
   *  (`remote_claude_logout`; it also ends Orchestra's kept-alive sessions that run with it). Refused while a pane here still runs
   *  it. On success the host no longer lists it. */
  async signOutOnHost(hostId: string, id: string): Promise<boolean> {
    const h = this.hosts.find((x) => x.id === hostId);
    if (!h) return false;
    const name = this.remoteAccountName(id) || id;
    const host = h.name || h.host;
    const busy = this.livePanesWithLogin(h, id);
    if (busy.length) { this.toast(t('remote.login.toast.busy', { name, host, panes: busy.map((p) => p.title).join(', ') })); return false; }
    try {
      const r = await be.remoteClaudeLogout(uploadDest(h), id);
      if (r === 'notOurs') { this.toast(t('remote.login.toast.notOurs', { name, host })); return false; }
      const cur = this.hosts.find((x) => x.id === hostId);
      if (cur) this.forgetHostLogin(cur, id);
      this.persist();
      this.toast(t(r === 'removedNoLogout' ? 'remote.login.toast.noLogout' : r === 'missing' ? 'remote.login.toast.missing' : 'remote.login.toast.done', { name, host }));
      return true;
    } catch (e) {
      this.toast(t('remote.login.toast.failed', { name, host, error: e instanceof Error ? e.message : String(e) }));
      return false;
    }
  }

  /** An account was removed from Orchestra: every host forgets its own login, and Orchestra tries to sign it out there (its
   *  credentials would otherwise stay on those servers with no card to remove them). Failures are named in a toast. */
  /** The open plain panes running account `id`'s own login (taken before a removal demotes them). */
  private livePlainLoginPanes(id: string): string[] {
    return this.allPanes.filter((p) => p.remote?.loginOf === id && !p.remote.tmux && !!this.live[p.id] && this.live[p.id].state !== 'exited').map((p) => p.id);
  }

  private signOutEverywhere(hosts: Host[], id: string, name: string, panes: string[]): void {
    // A plain pane still running that login could write the folder again after it is deleted: it is closed first (its ssh
    // goes, and with it that `claude`, before the sign-out's own ssh has even connected).
    for (const pid of panes) void T.stop(pid);
    for (const h of hosts) {
      this.forgetHostLogin(h, id);
      const host = h.name || h.host;
      void be.remoteClaudeLogout(uploadDest(h), id)
        .then((r) => { if (r === 'notOurs' || r === 'removedNoLogout') this.toast(t(r === 'notOurs' ? 'remote.login.toast.notOurs' : 'remote.login.toast.noLogout', { name, host })); })
        .catch((e) => this.toast(t('remote.login.toast.failed', { name, host, error: e instanceof Error ? e.message : String(e) })));
    }
  }

  renameSshOnlyAccount(id: string, rawName: string): void {
    const a = this.sshOnlyAccounts.find((x) => x.id === id);
    const name = cleanName(rawName);
    if (a && name) { a.name = name; this.persist(); }
  }

  setSshOnlyColor(id: string, color: string): void {
    const a = this.sshOnlyAccounts.find((x) => x.id === id);
    if (a && ACCOUNT_COLORS.includes(color)) { a.color = color; this.persist(); }
  }

  /** Removes an SSH-only account and its token. Its token is all it is, so removing the token removes the account. If the
   *  vault entry can't be deleted the account stays (no orphaned token left behind without a way to remove it). */
  async removeSshOnlyAccount(id: string): Promise<void> {
    if (this.removing.has(id) || !this.sshOnlyAccounts.some((x) => x.id === id)) return;
    this.removing.add(id);
    // Without a token (an account used only through its own login on servers) there is no entry to keep it for.
    let gone: DeleteOutcome;
    try { gone = await deleteTokenFor(tokenKey(id), !!this.sshOnlyAccounts.find((x) => x.id === id)?.hasToken, be.secretDelete); } finally { this.removing.delete(id); }
    const a = this.sshOnlyAccounts.find((x) => x.id === id); // read again after the wait
    if (!a) return;
    if (!gone.ok) { this.toast(t('store.toast.removeTokenFailed', { name: displayName(a.name), error: gone.error })); return; }
    if (gone.warning) this.toast(t('store.toast.removeTokenUnsure', { name: displayName(a.name), error: gone.warning }));
    this.relinkBefore(id);
    const loginHosts = this.hostsWithLogin(id), loginPanes = this.livePlainLoginPanes(id); // before the prune and the demotion
    this.sshOnlyAccounts = this.sshOnlyAccounts.filter((x) => x.id !== id);
    if (this.settings.lastRemoteAccountId === id) this.settings.lastRemoteAccountId = undefined;
    if (this.quota[id]) { const q = { ...this.quota }; delete q[id]; this.quota = q; }
    this.accountTags = TG.pruneTags(this.tagsCopy(), this.accounts, this.sshOnlyAccounts);
    this.forgetLimits(id);
    this.pruneAccountRefs();
    this.demoteFor(id);
    this.signOutEverywhere(loginHosts, id, displayName(a.name), loginPanes);
    this.persistNow();
    this.toast(t('store.toast.accountRemoved', { name: displayName(a.name) }));
  }

  toggleMaximize(id: string): void {
    const ws = this.active;
    ws.maximizedId = ws.maximizedId === id ? undefined : id;
    ws.focusId = id;
    this.persist();
  }

  swap(a: string, b: string): void { swapPanes(this.active, a, b); this.persist(); }
  moveTo(id: string, col: number, row: number): void { movePaneToCell(this.active, id, col, row); this.persist(); }

  unpark(id: string): void {
    const ws = this.active;
    const p = ws.panes.find((x) => x.id === id);
    if (!p) return;
    const focus = ws.panes.find((x) => x.id === ws.focusId && !x.parked);
    const free = freeCell(ws); // a whole slot: the big one of "1+2" stays big
    if (free) { Object.assign(p, { col: free.col, row: free.row, colSpan: free.colSpan, rowSpan: free.rowSpan, parked: false }); ws.focusId = id; }
    else if (focus) { swapPanes(ws, id, focus.id); ws.focusId = id; }
    this.persist();
  }

  moveFocus(dir: Dir): void {
    const ws = this.active;
    if (!ws.focusId) return;
    const n = neighbor(ws, ws.focusId, dir);
    if (n) this.focus(n);
  }

  /** Alt+Shift+arrows: the focused pane swaps places with the one that lines up with it in that direction (it keeps the focus). */
  swapWithNeighbor(dir: Dir): void {
    const ws = this.active;
    const id = ws.focusId;
    if (!id || ws.maximizedId) return;
    const n = neighbor(ws, id, dir, { aligned: true });
    if (!n) return;
    swapPanes(ws, id, n);
    this.focus(id);
    this.persist();
  }

  // ---------- grid ----------

  setLayout(cols: number, rows: number): void {
    delete this.active.layout; // a plain cols × rows grid: no Automatic, no "1+2"
    reflow(this.active, Math.max(1, Math.min(8, cols)), Math.max(1, Math.min(8, rows)));
    this.persist();
  }
  /** Picker / background menu: 'auto', '1+2' or a uniform preset id (gridlayout.ts). */
  setLayoutId(id: string): void {
    applyLayout(this.active, id);
    this.persist();
  }
  equalize(): void {
    const ws = this.active;
    ws.cols = equalTracks(ws.cols.length);
    ws.rows = equalTracks(ws.rows.length);
    this.persist();
  }
  resizeTrack(axis: 'col' | 'row', i: number, delta: number, minFrac: number): void {
    const ws = this.active;
    if (axis === 'col') ws.cols = resizeTracks(ws.cols, i, delta, minFrac);
    else ws.rows = resizeTracks(ws.rows, i, delta, minFrac);
    this.persist();
  }

  // ---------- workspaces ----------

  /** An empty tab with the layout of the «New tabs start with» setting. */
  private freshWorkspace(name: string): Workspace {
    const l = newTabLayout(this.settings.defaultLayout);
    const ws = newWorkspace(name, l.cols, l.rows);
    if (l.layout) ws.layout = l.layout;
    return ws;
  }
  addWorkspace(): Workspace {
    const ws = this.freshWorkspace(`Workspace ${this.workspaces.length + 1}`);
    this.workspaces.push(ws);
    this.activeId = ws.id;
    this.persist();
    return ws;
  }
  /** Drag in the tab bar: tab `id` goes to position `to`. The order is the array's, which is persisted. */
  moveWorkspace(id: string, to: number): void {
    const next = moveItem(this.workspaces, this.workspaces.findIndex((w) => w.id === id), to);
    if (next === this.workspaces) return;
    this.workspaces = next;
    this.persist();
  }
  /** Ctrl+Shift+PageUp / PageDown: the active tab one place left / right (no wrap-around). */
  shiftActiveWorkspace(delta: number): void {
    const i = this.workspaces.findIndex((w) => w.id === this.activeId);
    if (i >= 0) this.moveWorkspace(this.activeId, i + delta);
  }
  /** Ctrl+Alt+N: tab number N (from 1), if there are that many. */
  switchWorkspaceAt(n: number): void {
    const ws = this.workspaces[n - 1];
    if (ws) this.switchWorkspace(ws.id);
  }
  /** What closing these tabs cuts (agents working or waiting, kept-alive sessions that disconnect). */
  closeImpactOf(ids: readonly string[]): CloseImpact {
    const panes = this.workspaces.filter((w) => ids.includes(w.id)).flatMap((w) => w.panes);
    return closeImpact(panes, this.agents);
  }
  /**
   * Moves a pane to another tab (or to a new one, `'new'`) without restarting it: its terminal and process stay, only its place
   * changes. The target gets it in a free slot; an Automatic tab grows; a full fixed grid gets it in the background (nothing
   * there is displaced), with a notice. A new tab becomes the active one.
   */
  movePaneToWorkspace(paneId: string, targetId: string | 'new'): void {
    const src = this.workspaces.find((w) => w.panes.some((p) => p.id === paneId));
    const pane = src?.panes.find((p) => p.id === paneId);
    if (!src || !pane || src.id === targetId) return;
    const dst = targetId === 'new' ? this.freshWorkspace(`Workspace ${this.workspaces.length + 1}`) : this.workspaces.find((w) => w.id === targetId);
    if (!dst) return;
    removePane(src, paneId);
    fitAuto(src);
    if (dst.layout === 'auto') fitAuto(dst, dst.panes.length + 1);
    const slot = freeCell(dst);
    if (slot) Object.assign(pane, { col: slot.col, row: slot.row, colSpan: slot.colSpan, rowSpan: slot.rowSpan, parked: false });
    else Object.assign(pane, { col: -1, row: -1, colSpan: 1, rowSpan: 1, parked: true });
    dst.panes.push(pane);
    if (!pane.parked && (!dst.focusId || targetId === 'new')) dst.focusId = paneId; // the target's own focus stays
    if (targetId === 'new') { this.workspaces.push(dst); this.activeId = dst.id; }
    if (pane.parked) this.toast(t('store.toast.movedToTabBackground', { title: pane.title, tab: displayName(dst.name) }));
    else if (targetId !== 'new') this.toast(t('store.toast.movedToTab', { title: pane.title, tab: displayName(dst.name) }));
    this.persist();
  }
  switchWorkspace(id: string): void { this.activeId = id; this.persist(); }
  cycleWorkspace(step: number): void {
    const i = this.workspaces.findIndex((w) => w.id === this.activeId);
    const n = this.workspaces.length;
    this.switchWorkspace(this.workspaces[(i + step + n) % n].id);
  }
  renameWorkspace(id: string, name: string): void {
    const ws = this.workspaces.find((w) => w.id === id);
    const n = SW.cleanName(name);
    if (!ws || !n) return; // empty = keep the previous name
    ws.name = n;
    // A linked tab renames its saved tab too, when that name is free (otherwise the saved one keeps its own).
    if (ws.savedId && this.settings.autosaveTabs) {
      const r = SW.renameSaved($state.snapshot(this.savedWorkspaces) as SavedWorkspace[], ws.savedId, n);
      if (r.ok) this.savedWorkspaces = r.list;
    }
    this.persist();
  }
  /**
   * THE way to close tabs on the user's behalf (a tab's x, its menu's Close and Close others): `ids` closes those tabs, `keep`
   * closes every tab but that one. The same rule family as a pane's close (closepane.ts `closeNeedsAsk`): kept-alive sessions
   * always ask, working or waiting agents with «Ask before closing». `ask`: nothing was closed, the caller shows its dialog and
   * calls again with `confirmed`. A closed tab DETACHES its kept sessions (it goes to Recently closed; reopening reattaches).
   */
  requestCloseTabs(t0: { ids: readonly string[]; keep?: string }, confirmed = false): 'closed' | 'ask' | 'none' {
    if (this.workspaces.length <= 1) return 'none';
    const ids = t0.keep ? this.workspaces.filter((w) => w.id !== t0.keep).map((w) => w.id) : t0.ids.filter((id) => this.workspaces.some((w) => w.id === id));
    if (!ids.length || (t0.keep && !this.workspaces.some((w) => w.id === t0.keep))) return 'none';
    if (!confirmed && closeNeedsAsk(this.closeImpactOf(ids), this.settings.confirmClose)) return 'ask';
    if (t0.keep) this.closeOtherWorkspaces(t0.keep);
    else for (const id of ids) this.closeWorkspace(id);
    return 'closed';
  }
  /** Closes all tabs except `id` (and makes it active). Only `requestCloseTabs` calls it. */
  private closeOtherWorkspaces(id: string): void {
    if (!this.workspaces.some((w) => w.id === id)) return;
    this.activeId = id;
    for (const w of [...this.workspaces]) if (w.id !== id) this.closeWorkspace(w.id);
  }

  // ---------- saved workspaces and closed tabs (pure logic in savedws.ts) ----------

  /** Current folder of each pane according to its terminal, to save where it is and not where it started. */
  private liveCwds(ws: Workspace): Record<string, string | undefined> {
    return Object.fromEntries(ws.panes.map((p) => [p.id, this.live[p.id]?.cwd]));
  }
  /** Destination key of a saved host: stored with its saved remote panes and checked when they are opened again. */
  private destOf = (hostId: string): string | undefined => {
    const h = this.hosts.find((x) => x.id === hostId);
    return h ? destinationKey(h) : undefined;
  };
  /** The tab as a saved entry. `sessions`: with each Claude pane's conversation (one the user ended is left out). */
  private snapshotOf(wsId: string, name: string, sessions = true): SavedWorkspace | null {
    const ws = this.workspaces.find((w) => w.id === wsId);
    if (!ws) return null;
    const [plain] = withoutQuickRefs([$state.snapshot(ws) as Workspace], (id) => this.isQuickHost(id));
    for (const p of plain.panes) if (p.lastSession) p.lastSession = sessionForSave(p.lastSession, this.live[p.id]);
    return SW.toSaved(plain, { name, liveCwd: this.liveCwds(ws), sessions, dest: this.destOf });
  }
  /** Links tab `wsId` to saved entry `savedId` (no other tab stays linked to it: two tabs would write one entry). */
  private linkTab(wsId: string, savedId: string): void {
    for (const w of this.workspaces) {
      if (w.id === wsId) w.savedId = savedId;
      else if (w.savedId === savedId) delete w.savedId;
    }
  }
  /** At startup: held panes keep only known reasons, and a tab's link only to a saved tab that exists (and one tab per entry). */
  private cleanTabLinks(w: Workspace): void {
    for (const p of w.panes) if (p.held !== undefined && !HELD_REASONS.includes(p.held)) delete p.held;
    if (w.savedId !== undefined && (typeof w.savedId !== 'string' || !this.savedWorkspaces.some((s) => s.id === w.savedId)
      || this.workspaces.some((o) => o !== w && o.savedId === w.savedId && this.workspaces.indexOf(o) < this.workspaces.indexOf(w)))) delete w.savedId;
  }

  /** Saves tab `wsId` as `name`. If the name is taken it returns `conflict` (the UI asks and comes back with `overwrite`). */
  saveWorkspace(wsId: string, name: string, overwrite = false): SW.SaveResult {
    const snap = this.snapshotOf(wsId, name);
    if (!snap) return { ok: false, reason: 'empty' };
    const r = SW.upsertSaved($state.snapshot(this.savedWorkspaces) as SavedWorkspace[], snap, overwrite);
    if (r.ok) {
      this.savedWorkspaces = r.list;
      this.linkTab(wsId, r.saved.id);
      this.persist();
      this.toast(t('topbar.saved.toastSaved', { name: r.saved.name }));
    } else if (r.reason === 'full') this.toast(t('topbar.saved.toastFull', { n: SW.SAVED_LIMITS.count }));
    return r;
  }
  /** Overwrites the saved entry `savedId` with tab `wsId` (keeps its name); the tab is linked to it from now on. */
  overwriteSavedWorkspace(savedId: string, wsId: string): void {
    const cur = this.savedWorkspaces.find((s) => s.id === savedId);
    const snap = this.snapshotOf(wsId, cur?.name ?? '');
    if (!cur || !snap) return;
    this.savedWorkspaces = SW.overwriteSaved($state.snapshot(this.savedWorkspaces) as SavedWorkspace[], savedId, snap);
    this.linkTab(wsId, savedId);
    this.persist();
    this.toast(t('topbar.saved.toastSaved', { name: cur.name }));
  }
  renameSavedWorkspace(savedId: string, name: string): SW.RenameResult {
    const r = SW.renameSaved($state.snapshot(this.savedWorkspaces) as SavedWorkspace[], savedId, name);
    if (r.ok) { this.savedWorkspaces = r.list; this.persist(); }
    return r;
  }
  deleteSavedWorkspace(savedId: string): void {
    const cur = this.savedWorkspaces.find((s) => s.id === savedId);
    if (!cur) return;
    this.savedWorkspaces = SW.deleteSaved($state.snapshot(this.savedWorkspaces) as SavedWorkspace[], savedId);
    // Its tab is not linked any more (autosave must not bring it back), nor a closed tab that pointed at it.
    for (const w of this.workspaces) if (w.savedId === savedId) delete w.savedId;
    if (this.closedTabs.some((c) => c.savedId === savedId)) this.closedTabs = this.closedTabs.map((c) => { if (c.savedId !== savedId) return c; const o = { ...c }; delete o.savedId; return o; });
    this.persist();
    this.toast(t('topbar.saved.toastDeleted', { name: cur.name }));
  }

  /** «Keep saved tabs up to date»: every linked tab with panes rewrites its saved entry when its content changed. Called right
   *  before the state is written, so it adds no write of its own. */
  private autosaveTabs(): void {
    if (!this.settings.autosaveTabs || !this.workspaces.some((w) => w.savedId)) return;
    let list = $state.snapshot(this.savedWorkspaces) as SavedWorkspace[];
    const before = list;
    for (const w of this.workspaces) {
      if (!w.savedId) continue;
      const cur = list.find((s) => s.id === w.savedId);
      if (!cur) { delete w.savedId; continue; }
      const snap = this.snapshotOf(w.id, cur.name);
      if (snap) list = SW.autosaveInto(list, w.savedId, snap);
    }
    if (list !== before) this.savedWorkspaces = list;
  }

  /**
   * Prepares the panes of a tab coming from "Duplicate" or "Open a copy": host panes take their current access and account
   * panes are rebuilt from the account (--settings and --mcp-config paths of this session). Claude ALWAYS starts a new
   * conversation, and a kept-alive pane a new tmux session: the source may still be open in another tab.
   */
  private freshPanes(ws: Workspace): void {
    for (const p of ws.panes) {
      delete p.sleep; // a copy starts a new conversation (or session): nothing to wake
      delete p.autoName; // Claude's name was the source conversation's
      // Never two panes on one remote conversation or one kept-alive session.
      if (p.remote) p.remote = freshRemote(p.remote);
      delete p.lastSession;
      if (p.held === 'elsewhere') delete p.held; // a new conversation is open nowhere else
      if (p.held) continue;
      this.refreshSshSpec(p);
      this.rebuildAgentSpec(p);
      this.retitle(p);
    }
  }
  /** An agent pane's command rebuilt from its account (this session's paths); resuming is decided at launch. */
  private rebuildAgentSpec(p: Pane): void {
    if (p.kind !== 'agent') return;
    const acc = this.accountById(p.ref);
    if (!acc) { p.spec = SW.freshAgentSpec(p.spec); return; }
    p.spec = providerOf(acc) === 'claude'
      ? claudeSpec(acc, { cwd: p.spec.cwd, settingsPath: this.usageSettings || undefined, mcpConfig: this.mcpConfigPath })
      : providerSpec(acc, { cwd: p.spec.cwd, agyExe: this.providers?.antigravityExe });
  }

  /** What each open pane's conversation is (savedws.ts `convKeys`), held panes left out (they run nothing). */
  private openConversations(except?: string): (SW.ConvLike & { paneId: string; wsId: string })[] {
    return this.workspaces.flatMap((w) => w.panes.filter((p) => p.id !== except && !p.held).map((p) => ({
      paneId: p.id, wsId: w.id, kind: p.kind, ref: p.ref,
      session: p.lastSession && !p.lastSession.ended ? p.lastSession.id : undefined,
      remoteSession: p.remote?.sessionId, agentSession: p.remote?.agentSession, tmux: p.remote?.tmux, dest: p.remote && p.ref ? this.destOf(p.ref) : undefined,
    })));
  }
  private convOf(p: Pane): SW.ConvLike {
    return {
      kind: p.kind, ref: p.ref, session: p.lastSession && !p.lastSession.ended ? p.lastSession.id : undefined,
      // A Codex / opencode pane is also its own conversation's (never two TUIs on one).
      remoteSession: p.remote?.sessionId, agentSession: p.remote?.agentSession, tmux: p.remote?.tmux, dest: p.remote && p.ref ? this.destOf(p.ref) : undefined,
    };
  }

  /**
   * A tab rebuilt from a saved entry or a closed tab, exactly as it was: each Claude pane keeps its conversation (a local one
   * resumes at launch if its transcript is there and no other pane has it; a remote one, and its kept-alive session, on the
   * server). A remote pane is rebuilt from its saved host only if the host still has the destination it was saved with (if not,
   * it becomes a plain SSH pane of the host: its token must not go to another server). Panes that cannot open as they were are
   * HELD, not dropped: host or account gone, or the conversation open in another pane. Returns the tab, or the id of the open
   * tab that already holds every one of its panes.
   */
  /** A saved remote pane against its host here: held when the host is gone, a plain SSH pane when the host does not have the
   *  destination it was saved with, or none was saved (fail closed: its token must not go to another server). True = still a
   *  remote pane that can be rebuilt. */
  private savedRemoteOk(p: Pane, sp: SavedPane | undefined): boolean {
    if (!p.remote) return false;
    const h = p.ref ? this.hosts.find((x) => x.id === p.ref) : undefined;
    if (!h) { p.held = 'host'; return false; }
    if (!sp?.remote?.dest || sp.remote.dest !== destinationKey(h)) { this.demote(p, h); return false; }
    return true;
  }
  private restoreTab(sw: SavedWorkspace, name?: string): Workspace | { openIn: string } {
    const src = $state.snapshot(sw) as SavedWorkspace;
    const ws = SW.fromSaved(src, name);
    normalizeLayout(ws);
    ws.panes.forEach((p, i) => {
      const sp: SavedPane | undefined = src.panes[i];
      if (p.remote) {
        if (!this.savedRemoteOk(p, sp)) return;
        if (!isServerLogin(p.remote.accountId) && !this.remoteAccountById(p.remote.accountId)) { p.held = 'account'; return; }
        return;
      }
      if (p.kind === 'agent') {
        const acc = this.accountById(p.ref);
        // Held: its conversation stays with it (no folder yet: set when it starts), so autosave writes it back as it was.
        if (!acc) { if (p.ref) { p.held = 'account'; if (sp?.session && isSessionId(sp.session)) p.lastSession = { id: sp.session, dir: '', since: Date.now() }; } return; }
        if (sp?.session && isSessionId(sp.session)) p.lastSession = { id: sp.session, dir: acc.dir, since: Date.now() };
      }
    });
    const conflicts = SW.openConflicts(ws.panes.map((p) => (p.held ? { kind: p.kind } : this.convOf(p))), this.openConversations());
    const whole = SW.wholeTabOpenIn(ws.panes.length, conflicts);
    if (whole) return { openIn: whole };
    for (const [i] of conflicts) {
      const q = ws.panes[i];
      q.held = 'elsewhere';
      if (q.lastSession) q.lastSession = { ...q.lastSession, since: 0 }; // never newer than the pane that really has it
    }
    for (const p of ws.panes) {
      if (p.held) { delete p.sleep; continue; } // a held pane has its own placeholder; once released it launches
      this.refreshSshSpec(p, true); // the saved conversation, whatever «Resume conversations» says: reopening it is the point
      this.rebuildAgentSpec(p);
      this.normalizeSleep(p); // hibernated or detached: reopened asleep (only where it means something)
      this.normalizeNames(p);
    }
    if (conflicts.size) this.toast(t('store.toast.restoreElsewhere', { n: conflicts.size }));
    return ws;
  }
  private addRestored(ws: Workspace, savedId?: string): void {
    this.workspaces.push(ws);
    if (savedId && this.savedWorkspaces.some((s) => s.id === savedId)) this.linkTab(ws.id, savedId);
    this.activeId = ws.id;
    const held = ws.panes.filter((p) => p.held && p.held !== 'elsewhere').length;
    if (held) this.toast(t('store.toast.restoreHeld', { n: held }));
    this.persist();
  }
  /** Opens a saved workspace: its tab if one is open already, otherwise a new tab with its panes and conversations, linked to
   *  it. `copy`: a new, unlinked tab with new conversations (a saved tab used as a template). */
  openSavedWorkspace(savedId: string, copy = false): void {
    const sw = this.savedWorkspaces.find((s) => s.id === savedId);
    if (!sw) return;
    if (copy) {
      const src = $state.snapshot(sw) as SavedWorkspace;
      const ws = SW.fromSaved(src);
      normalizeLayout(ws);
      ws.panes.forEach((p, i) => { if (p.remote) this.savedRemoteOk(p, src.panes[i]); }); // the same destination check
      this.freshPanes(ws);
      this.workspaces.push(ws);
      this.activeId = ws.id;
      this.persist();
      return;
    }
    const open = this.workspaces.find((w) => w.savedId === savedId);
    if (open) { this.switchWorkspace(open.id); this.toast(t('store.toast.savedAlreadyOpen', { name: sw.name })); return; }
    const r = this.restoreTab(sw);
    if ('openIn' in r) { this.switchWorkspace(r.openIn); this.toast(t('store.toast.savedAlreadyOpen', { name: sw.name })); return; }
    this.addRestored(r, savedId);
  }
  /** Copy of an open tab, next to the original: same panes (remote ones with their account, folder, name, arguments and
   *  keep-alive), new conversations. Held panes stay held (a pane whose host or account is gone is still gone). */
  duplicateWorkspace(wsId: string): void {
    const i = this.workspaces.findIndex((w) => w.id === wsId);
    if (i < 0) return;
    const ws = this.workspaces[i];
    const name = SW.uniqueName(t('topbar.copyName', { name: displayName(ws.name) }), this.workspaces.map((w) => displayName(w.name)));
    const copy = SW.duplicateWorkspace($state.snapshot(ws) as Workspace, name, this.liveCwds(ws));
    copy.panes.forEach((p, k) => { const held = ws.panes[k]?.held; if (held) p.held = held; });
    normalizeLayout(copy);
    this.freshPanes(copy);
    this.workspaces.splice(i + 1, 0, copy);
    this.activeId = copy.id;
    this.persist();
  }
  /** Closes a tab now, with no question: only `requestCloseTabs` (after its decision) calls it. */
  private closeWorkspace(id: string): void {
    if (this.workspaces.length <= 1) return;
    const ws = this.workspaces.find((w) => w.id === id);
    // Into the closed-tabs list first (with its conversations and held panes), so it can be reopened as it was.
    const snap = ws ? this.snapshotOf(id, ws.name) : null;
    // A linked tab closed before its autosave ran (UI-11): its saved entry takes this same last snapshot now, since once the
    // tab is gone no save can find it.
    if (ws?.savedId && snap) {
      const list = $state.snapshot(this.savedWorkspaces) as SavedWorkspace[];
      const next = SW.closeIntoSaved(list, ws.savedId, snap, this.settings.autosaveTabs);
      if (next !== list) this.savedWorkspaces = next;
    }
    if (ws && snap && snap.panes.length) {
      const closed: SW.ClosedTab = { ...snap, name: ws.name, closedAt: Date.now(), ...(ws.savedId ? { savedId: ws.savedId } : {}) };
      const r = SW.pushClosed($state.snapshot(this.closedTabs) as SW.ClosedTab[], closed);
      this.closedTabs = r.list;
      const lost = SW.keptSessions(r.evicted);
      if (lost.length) this.toast(t('store.toast.closedEvicted', { names: lost.join(', ') }));
    }
    if (ws) this.dropsOnClose(ws.panes.map((p) => p.id));
    ws?.panes.forEach((p) => {
      this.conn.closed(p.id); this.limitWatch.delete(p.id); this.limitReady.delete(p.id); this.forgetRemoteWatch(p.id); T.dispose(p.id); delete this.live[p.id];
      if (this.consumptionPane === p.id) this.consumptionPane = null;
    });
    this.workspaces = this.workspaces.filter((w) => w.id !== id);
    if (this.activeId === id) this.activeId = this.workspaces[0].id;
    this.pruneQuickHosts();
    this.persist();
  }
  /** Reopens a closed tab exactly as it was (see `restoreTab`), linked again to its saved tab if that one is not open. */
  reopenClosed(closedId: string): void {
    const c = this.closedTabs.find((x) => x.id === closedId);
    if (!c) return;
    const r = this.restoreTab(c, c.name);
    this.closedTabs = this.closedTabs.filter((x) => x.id !== closedId);
    if ('openIn' in r) { this.switchWorkspace(r.openIn); this.toast(t('store.toast.closedAlreadyOpen', { name: displayName(c.name) })); return; }
    const linked = c.savedId && !this.workspaces.some((w) => w.savedId === c.savedId) ? c.savedId : undefined;
    this.addRestored(r, linked);
  }
  /** Forgets a closed tab (its kept-alive sessions, if any, are named: nothing can reattach them any more). */
  forgetClosed(closedId?: string): void {
    const gone = closedId ? this.closedTabs.filter((x) => x.id === closedId) : [...this.closedTabs];
    if (!gone.length) return;
    this.closedTabs = closedId ? this.closedTabs.filter((x) => x.id !== closedId) : [];
    const lost = SW.keptSessions(gone);
    if (lost.length) this.toast(t('store.toast.closedEvicted', { names: lost.join(', ') }));
    this.persist();
  }

  // ---------- held panes (restored, but not launched: see `HeldReason`) ----------

  /** Where the conversation of a pane held as `elsewhere` is open now (null if nowhere any more). */
  heldOpenIn(id: string): { paneId: string; wsId: string } | null {
    const p = this.paneById(id);
    if (!p) return null;
    return SW.openConflicts([this.convOf(p)], this.openConversations(id)).get(0) ?? null;
  }
  /** Why this held pane still can't start (null = it can now). */
  private stillHeld(p: Pane): Exclude<HeldReason, 'imported'> | null {
    if (p.kind === 'ssh' && p.ref && !p.ref.startsWith('cfg:') && !this.hostById(p.ref)) return p.remote || p.held === 'host' ? 'host' : null;
    if (p.remote && !isServerLogin(p.remote.accountId) && !this.remoteAccountById(p.remote.accountId)) return 'account';
    if (p.kind === 'agent' && p.ref && !this.accountById(p.ref) && p.held === 'account') return 'account';
    if (this.heldOpenIn(p.id)) return 'elsewhere';
    return null;
  }
  /** «Start» on a held pane: checked again, then launched like any pane (the host key first, as when opening one). */
  startHeld(id: string): void {
    const p = this.paneById(id);
    if (!p?.held) return;
    const why = this.stillHeld(p);
    if (why) { p.held = why; this.toast(why === 'host' ? t('pane.held.still.host') : why === 'account' ? t('pane.held.still.account') : t('pane.held.still.elsewhere')); return; }
    // Its host came back: but a held pane keeps no destination to check, so it comes back as a plain SSH pane of that host.
    if (p.held === 'host' && p.remote) this.demote(p, p.ref ? this.hostById(p.ref) : undefined);
    const go = () => {
      const q = this.paneById(id);
      if (!q?.held) return;
      delete q.held;
      const acc = q.kind === 'agent' ? this.accountById(q.ref) : undefined;
      if (acc && q.lastSession && !q.lastSession.dir) q.lastSession = { ...q.lastSession, dir: acc.dir };
      T.dispose(id); // a terminal left from before is replaced: the pane launches anew when it mounts
      this.refreshSshSpec(q, true);
      this.rebuildAgentSpec(q);
      this.persist();
    };
    const h = p.kind === 'ssh' && p.ref ? this.hostById(p.ref) : undefined;
    if (h && hostKeyAction(h, this.settings.sshHostKeyPolicy) !== 'spawn') { void this.hostKeyGate(h).then((ok) => { if (ok) go(); }); return; }
    go();
  }
  /** «New conversation here» on a pane held because its conversation is open elsewhere. */
  heldNewConversation(id: string): void {
    const p = this.paneById(id);
    if (p?.held !== 'elsewhere') return;
    if (p.remote) p.remote = freshRemote(p.remote);
    delete p.lastSession;
    this.startHeld(id);
  }
  /** «Open as a plain SSH pane» on a held remote pane whose account is gone (or an imported one). */
  heldAsShell(id: string): void {
    const p = this.paneById(id);
    const h = p?.ref ? this.hostById(p.ref) : undefined;
    if (!p?.held || !p.remote || !h) return;
    if (p.remote.tmux) this.toast(t('store.toast.closedEvicted', { names: `${p.title} (${p.remote.tmux})` }));
    this.demote(p, h);
    p.held = 'imported'; // demote clears some reasons: still held until `startHeld` checks it and launches it (host key, persist)
    this.startHeld(id);
  }
  /** «Go to it»: the tab and pane where the conversation of a held pane is open. */
  heldGoTo(id: string): void {
    const at = this.heldOpenIn(id);
    if (!at) { this.startHeld(id); return; }
    this.switchWorkspace(at.wsId);
    this.focus(at.paneId);
  }
  /** Before a remote pane launches: its conversation or kept-alive session already open in another pane holds it (two
   *  clients on one tmux session, or two Claudes on one conversation, would fight). Whatever brought the pane in: a saved tab,
   *  the closed-tabs list, a backup, a restart. Returns true when it was held. */
  private holdIfElsewhere(p: Pane): boolean {
    if (!p.remote || p.held) return false;
    // Running ones, and mounted ones earlier in tab order (two panes mounting in the same frame: the first one launches).
    const order = this.allPanes.map((x) => x.id);
    const live = this.openConversations(p.id).filter((o) => (!!this.live[o.paneId]?.state && this.live[o.paneId].state !== 'exited')
      || (T.has(o.paneId) && order.indexOf(o.paneId) < order.indexOf(p.id)));
    if (!SW.openConflicts([this.convOf(p)], live).size) return false;
    p.held = 'elsewhere';
    this.persist();
    return true;
  }

  // ---------- hosts ----------

  /**
   * Saves a host. Whoever calls, if its destination changed (hostgrants.ts) what was granted to the old one is dropped here:
   * the flags of its saved secrets (the vault entries are deleted too, best effort: the host dialog already deleted them and
   * waited), its agent access (back to `none`), Claude status (off), and its remote Claude panes become plain SSH panes (their
   * restart would type an account token into the new server). Returns what was dropped. `vaultHandled`: the caller deletes
   * the dropped vault entries itself and waits for it (the host dialog, which then writes the new secret).
   */
  saveHost(next: Host, opts: { vaultHandled?: boolean; quiet?: boolean } = {}): HostDrops {
    // Saving a quick connection (its "Save" button opens the host dialog): it becomes a saved host with the same id, so its
    // open panes keep pointing at it.
    if (this.isQuickHost(next.id)) this.quickHosts = this.quickHosts.filter((x) => x.id !== next.id);
    const group = cleanFolderPath(next.group);
    next = { ...next };
    if (group) next.group = group; else delete next.group;
    const i = this.hosts.findIndex((x) => x.id === next.id);
    const old = i >= 0 ? ($state.snapshot(this.hosts[i]) as Host) : undefined;
    const drops = hostEditDrops(old, next);
    const h = applyDrops(next, drops);
    if (!opts.vaultHandled) {
      for (const kind of ['password', 'passphrase'] as const) {
        if (drops[kind]) void be.secretDelete(hostSecretKey(h.id, kind)).catch(() => {});
      }
    }
    if (i >= 0) this.hosts[i] = h; else this.hosts.push(h);
    // An account's own login unticked here, by hand (the dialog warned): its open panes lose the mark, so their next launch
    // uses the account's token (or stops without one). Paths nobody clicked never clear it (they fail closed instead).
    for (const id of old?.claudeLogins ?? []) if (!hostLogin(h, id)) this.clearLoginMarks(h.id, id);
    if (drops.destination) {
      for (const w of this.workspaces) for (const p of w.panes) if (p.ref === h.id && p.remote) this.demote(p, h);
    }
    if (old && !opts.quiet && lostGrants(old, drops)) {
      this.toast(drops.destination ? t('store.toast.hostGrantsDropped', { name: h.name || h.host }) : t('store.toast.hostKeyPassphraseDropped', { name: h.name || h.host }));
    }
    this.remote.unblock(h.id); // its login may have changed: the agent card may read again
    this.persist();
    return drops;
  }
  /** Updates a host's own data without saving a quick connection (port forwards saved on it live as long as it does). */
  updateHost(next: Host): void {
    const qi = this.quickHosts.findIndex((x) => x.id === next.id);
    if (qi < 0) { this.saveHost(next); return; }
    const q = [...this.quickHosts];
    q[qi] = { ...next, agentAccess: 'none' };
    this.quickHosts = q;
  }

  /** "Use this folder and these arguments as the host defaults" (Open Claude here…): only those two fields change. */
  setHostClaudeDefaults(id: string, cwd: string, args: string[]): void {
    const cur = this.hosts.find((x) => x.id === id);
    if (!cur) return;
    const next = { ...($state.snapshot(cur) as Host) };
    const dir = cwd.trim();
    if (dir && dir !== '~' && validRemoteDir(dir)) next.claudeDir = dir; else delete next.claudeDir;
    const clean = cleanClaudeArgs(args);
    if (clean) next.claudeArgs = clean; else delete next.claudeArgs;
    this.saveHost(normalizeHost(next), { quiet: true });
  }
  /** Panes open on a saved host, in every tab and in any state (hibernated, detached and held included). */
  hostPaneCount(id: string): number { return hostPaneCount(this.workspaces, id); }
  /** Deletes a saved host. Refused (with a notice that says why) while it has any pane open (hostrow.ts `canDeleteHost`): every
   *  way to delete a host comes here, so none can leave a kept-alive tmux session on the server with no way to end it.
   *  Returns whether it was deleted. */
  deleteHost(id: string): boolean {
    const h = this.hosts.find((x) => x.id === id);
    if (!h) return false;
    const n = this.hostPaneCount(id);
    if (!canDeleteHost(n)) {
      this.toast(t(n === 1 ? 'store.toast.hostDeleteBusyOne' : 'store.toast.hostDeleteBusyMany', { name: h.name || h.host, n }));
      return false;
    }
    this.hosts = this.hosts.filter((x) => x.id !== id);
    // Its secrets are deleted from Credential Manager (best effort).
    for (const kind of ['password', 'passphrase'] as const) void be.secretDelete(hostSecretKey(id, kind)).catch(() => {});
    // Saved and recently closed tabs don't block it (nothing there runs), but a kept-alive session one of their panes names
    // keeps running on the server: name them, as forgetting a closed tab does.
    const kept = [...new Set([...SW.keptSessions(hostPanesIn([...this.savedWorkspaces, ...this.closedTabs], id)), ...this.unresolvedKept.filter((x) => x.hostId === id).map((x) => x.name)])];
    this.unresolvedKept = this.unresolvedKept.filter((x) => x.hostId !== id);
    if (kept.length) this.toast(t('store.toast.hostDeletedKept', { name: h.name || h.host, names: kept.join(', ') }));
    this.persist();
    return true;
  }

  // ---------- hosts: folders and order (pure logic in hostview.ts) ----------

  private hostsPlain(): Host[] { return $state.snapshot(this.hosts) as Host[]; }
  /** Before reordering by hand: with A-Z order, that A-Z is saved as manual and the mode switches to Manual (nothing jumps) with a notice. */
  private manualBase(): { hosts: Host[]; folders: string[] } {
    const hosts = this.hostsPlain();
    const folders = [...this.settings.hostFolders];
    if (this.settings.hostsSort === 'manual') return { hosts, folders };
    const f = HV.freezeOrder(hosts, folders, this.settings.hostsSort);
    this.patchSettings({ hostsSort: 'manual', hostFolders: f.folders });
    this.toast(t('store.toast.hostsSortManual'));
    return f;
  }
  /** Saves the reordered hosts. Existing folders stay in the list even if they become empty (they don't disappear when their
   *  last host is moved out; they are deleted with "Delete folder"). */
  private setHostsOrder(before: { hosts: Host[]; folders: string[] }, next: Host[]): void {
    this.hosts = next;
    this.setting('hostFolders', HV.folderOrder(next, HV.folderOrder(before.hosts, before.folders)));
    this.persist();
  }
  /** Drag and drop: the host goes into `folder` before `beforeId` (null = at the end of the folder). */
  moveHostTo(id: string, folder: string, beforeId: string | null): void {
    const b = this.manualBase();
    this.setHostsOrder(b, HV.moveHost(b.hosts, id, folder, beforeId));
  }
  /** Alt+↑/↓ or "Move up" / "Move down". */
  stepHost(id: string, dir: -1 | 1): void {
    const b = this.manualBase();
    this.setHostsOrder(b, HV.stepHost(b.hosts, b.folders, id, dir));
  }
  moveHostFolder(name: string, before: string | null): void {
    const b = this.manualBase();
    this.setting('hostFolders', HV.moveFolder(b.hosts, b.folders, name, before));
  }
  stepHostFolder(name: string, dir: -1 | 1): void {
    const b = this.manualBase();
    this.setting('hostFolders', HV.stepFolder(b.hosts, b.folders, name, dir));
  }
  /** Creates an empty folder at the end with a free name and returns it (the sidebar puts it into rename mode). */
  /** `parent`: create it inside that folder ('' = top level). */
  newHostFolder(parent = ''): string {
    const hosts = this.hostsPlain();
    const name = HV.freeFolderName(hosts, this.settings.hostFolders, t('sidebar.ssh.folder.newName'), parent);
    this.patchSettings({ hostFolders: HV.addFolder(hosts, this.settings.hostFolders, name), hostFoldersCollapsed: this.settings.hostFoldersCollapsed.filter((g) => g !== name) });
    return name;
  }
  renameHostFolder(from: string, to: string): void {
    const r = HV.renameFolder(this.hostsPlain(), this.settings.hostFolders, this.settings.hostFoldersCollapsed, from, to);
    this.hosts = r.hosts;
    this.patchSettings({ hostFolders: r.folders, hostFoldersCollapsed: r.collapsed });
    this.persist();
  }
  /** Deletes the folder; its hosts become "no folder" (they are never deleted). */
  deleteHostFolder(name: string): void {
    const r = HV.deleteFolder(this.hostsPlain(), this.settings.hostFolders, this.settings.hostFoldersCollapsed, name);
    this.hosts = r.hosts;
    this.patchSettings({ hostFolders: r.folders, hostFoldersCollapsed: r.collapsed });
    this.persist();
  }
  toggleHostFolder(name: string): void { this.setting('hostFoldersCollapsed', HV.toggleCollapsed(this.settings.hostFoldersCollapsed, name)); }

  /** Import dialog open (~/.ssh/config or a hosts file). */
  hostImport = $state<'config' | 'file' | null>(null);

  /** Adds hosts built by the ~/.ssh/config import (hostimport.ts), keeping the folder visible. */
  addImportedHosts(list: Host[]): void {
    if (!list.length) { this.toast(t('store.toast.nothingToImport')); return; }
    this.hosts = [...this.hosts, ...list.map(normalizeHost)];
    for (const g of new Set(list.map((h) => cleanFolderPath(h.group)).filter(Boolean))) {
      this.patchSettings({ hostFolders: HV.addFolder(this.hostsPlain(), this.settings.hostFolders, g) });
    }
    this.persist();
    const n = list.length;
    this.toast(n === 1 ? t('store.toast.hostsImportedOne', { n }) : t('store.toast.hostsImportedMany', { n }));
  }

  /** Applies the ticked rows of a hosts file (hostimport.ts): new hosts are added; an update changes only the address, login
   *  and notes of the host it matched, through `saveHost` (a new destination drops that host's saved secrets and agent access).
   *  With any update, a safety copy of the state is written first; if it can't be, nothing is applied. */
  async applyHostsFile(rows: readonly ImportRow[]): Promise<{ added: number; updated: number }> {
    const updates = rows.filter((r) => r.matchId && this.hosts.some((h) => h.id === r.matchId));
    if (updates.length) await this.safetyCopy();
    let added = 0, updated = 0;
    for (const r of updates) {
      const cur = this.hosts.find((h) => h.id === r.matchId);
      if (!cur || !changesHost(cur, r.host)) continue;
      this.saveHost(updatedHost($state.snapshot(cur) as Host, r.host), { quiet: true });
      updated++;
    }
    const fresh = rows.filter((r) => !r.matchId).map((r) => normalizeHost({ ...r.host, id: uid('h') }));
    if (fresh.length) {
      this.hosts = [...this.hosts, ...fresh];
      added = fresh.length;
    }
    if (added || updated) { void this.flushMcp().catch(() => {}); this.persist(); }
    return { added, updated };
  }

  /** Copies the hosts as JSON (no secrets or ids) to the clipboard. */
  async exportHosts(): Promise<void> {
    try {
      await be.copyText(exportHosts($state.snapshot(this.hosts) as Host[]));
      const n = this.hosts.length;
      this.toast(n === 1 ? t('store.toast.hostsCopiedOne', { n }) : t('store.toast.hostsCopiedMany', { n }));
    } catch (e) {
      this.toast(t('store.toast.copyFailed', { error: String(e) }));
    }
  }
  newHost(): void { this.hostDialog = emptyHost(); }

  // ---------- settings and shortcuts ----------

  /** xterm options from the settings. */
  termOptions(): T.TermOptions {
    const s = this.settings;
    return {
      fontFamily: fontStack(s.fontFamily), fontSize: s.fontSize, lineHeight: s.lineHeight, letterSpacing: s.letterSpacing,
      cursorStyle: s.cursorStyle, cursorBlink: s.cursorBlink, scrollback: s.scrollback,
      theme: resolveTheme(s.theme, this.customThemes), copyOnSelect: s.copyOnSelect, rightClick: s.rightClick, bell: s.bell,
      mdColors: { ...s.claudeMdColors }, glass: windowLook(s.windowOpacity, s.windowEffect).glass,
    };
  }

  /** Accent color and terminal background as CSS variables (live). */
  applyAppearance(): void {
    const st = document.documentElement.style;
    st.setProperty('--accent', this.settings.accent);
    st.setProperty('--accent-soft', hexAlpha(this.settings.accent, 0.14));
    st.setProperty('--term-bg', resolveTheme(this.settings.theme, this.customThemes).background);
    this.applyWindowLook();
  }

  /** Window opacity and effect (glass.ts / glass.rs). At 100 % there is no `glass` class and no call: as always. */
  applyWindowLook(): void {
    const look = windowLook(this.settings.windowOpacity, this.settings.windowEffect);
    const root = document.documentElement;
    root.style.setProperty('--win-a', String(look.glass ? glassAlpha(this.settings.windowOpacity) : 1));
    root.classList.toggle('glass', look.glass);
    const key = `${look.glass}|${look.effect}`;
    if (key === this.lookSent || (!look.glass && !this.lookSent)) { this.lookSent = key; return; }
    this.lookSent = key;
    void be.setWindowGlass(look.glass, look.effect).then((applied) => {
      if (this.lookSent === key) this.windowEffectApplied = applied;
    });
  }

  /** Windows' caption on or off as the setting says (titlebar.rs already did it at start; this keeps a restored or changed
   *  setting in step), then reads back what the window has, which is what decides whether the top bar draws its buttons. */
  async applyTitleBar(): Promise<void> {
    const mine = ++this.titleBarSeq;
    const now = await be.setWindowDecorations(this.settings.systemTitleBar); // what the window has after the change
    if (mine === this.titleBarSeq) this.windowDecorated = now ?? (await be.windowDecorated());
  }
  private titleBarSeq = 0;

  /** UI language: sets the dictionary, `<html lang>` and the tray texts. App.svelte remounts everything when `settings.language` changes. */
  applyLanguage(): void {
    const loc = resolveLanguage(this.settings.language, navigator.language);
    setLocale(loc);
    document.documentElement.lang = loc;
    be.setTrayLabels(t('tray.show'), t('tray.quit'));
  }

  /** Applies live whatever depends on the changed keys. */
  private applyEffects(keys: readonly (keyof Settings)[]): void {
    if (keys.some((k) => TERMINAL_KEYS.includes(k))) T.applyOptions(this.termOptions());
    if (keys.includes('accent') || keys.includes('theme')) this.applyAppearance();
    if (keys.includes('windowOpacity') || keys.includes('windowEffect')) {
      this.applyWindowLook();
      // Crossing 100 % changes the xterm background (allowTransparency); moving below it doesn't.
      if (this.termOptions().glass !== T.currentGlass()) T.applyOptions(this.termOptions());
    }
    if (keys.includes('language')) this.applyLanguage();
    if (keys.includes('closeToTray')) be.setCloseToTray(this.settings.closeToTray);
    if (keys.includes('systemTitleBar')) void this.applyTitleBar();
    if (keys.includes('remoteClaude')) void be.setRemoteClaude(this.settings.remoteClaude);
    if (keys.includes('scanIntervalSec')) this.armScan();
    if (keys.includes('captureUsage') || keys.includes('claudeBypass')) void this.prepareUsage();
    if (keys.some((k) => k === 'captureUsage' || k === 'claudeBypass' || k.startsWith('si'))) this.applySi();
    if (keys.includes('codexHooks')) void this.prepareCodexHooks(); // codex-x
    if (keys.includes('usageQuery') || keys.includes('usageQueryMin')) this.armUsageQuery();
    if (keys.includes('latencyBadge') || keys.includes('latencyIntervalSec')) this.conn.arm();
    if (keys.includes('mcpEnabled') || keys.includes('mcpExposeLocal')) void this.applyMcp();
  }

  /** Changes several settings at once (validated), applies them live and saves them. */
  patchSettings(patch: Partial<Settings>): void {
    const next = clampSettings({ ...$state.snapshot(this.settings), ...patch });
    const changed = (Object.keys(DEFAULTS) as (keyof Settings)[]).filter((k) => next[k] !== this.settings[k]);
    if (!changed.length) return;
    this.settings = next;
    this.applyEffects(changed);
    this.persist();
  }

  setting<K extends keyof Settings>(key: K, value: Settings[K]): void { this.patchSettings(settingPatch(this.settings, key, value)); }

  resetSettingsSection(section: SectionId): void { this.replaceSettings(resetSection($state.snapshot(this.settings) as Settings, section)); }

  /** Replaces all settings (import, reset) and applies whatever changed. */
  replaceSettings(next: Settings): void {
    const valid = clampSettings(next);
    const changed = (Object.keys(DEFAULTS) as (keyof Settings)[]).filter((k) => valid[k] !== this.settings[k]);
    this.settings = valid;
    this.applyEffects(changed);
    this.persist();
  }

  resetAllSettings(): void { this.replaceSettings({ ...DEFAULTS }); }

  // ---------- custom color themes ----------

  /** Saves already-validated themes (unique ids, MAX_CUSTOM_THEMES cap). If only one comes in, it becomes selected. */
  addCustomThemes(defs: readonly ThemeDef[]): { added: number; skipped: number } {
    const room = Math.max(0, MAX_CUSTOM_THEMES - this.customThemes.length);
    const fresh = withUniqueIds(defs.slice(0, room), $state.snapshot(this.customThemes) as ThemeDef[]);
    if (fresh.length) {
      this.customThemes = [...this.customThemes, ...fresh];
      this.persist();
      if (fresh.length === 1) this.setting('theme', fresh[0].id);
    }
    return { added: fresh.length, skipped: defs.length - fresh.length };
  }

  renameCustomTheme(id: string, name: string): boolean {
    const clean = sanitizeName(name, '');
    if (!clean || !this.customThemes.some((d) => d.id === id)) return false;
    this.customThemes = this.customThemes.map((d) => (d.id === id ? { ...d, name: clean } : d));
    this.persist();
    return true;
  }

  /** Deletes a custom theme; if it was in use, terminals go back to Orchestra Dark. */
  deleteCustomTheme(id: string): void {
    this.customThemes = this.customThemes.filter((d) => d.id !== id);
    if (this.settings.theme === id) this.setting('theme', DEFAULT_THEME);
    this.persist();
  }

  setFontSize(n: number): void { this.setting('fontSize', n); }
  toggleSidebar(): void { this.settings.sidebarOpen = !this.settings.sidebarOpen; this.persist(); }
  /** Sidebar sections and quota footer (sidebarlayout.ts). Its own setter: a collapse click must not re-apply every setting
   *  the way `setting()` does (that compares objects by reference, so it would re-apply the terminal options too). */
  setSidebarLayout(l: SidebarLayout): void { this.settings.sidebarLayout = cleanSidebarLayout(l); this.persist(); }
  /** Opens Settings → General at the sidebar layout card. */
  openSidebarLayout(): void {
    this.settingsTab = 'general';
    this.settingsOpen = true;
    window.setTimeout(() => document.getElementById('sidebar-layout-settings')?.scrollIntoView({ block: 'start' }), 60);
  }

  handleShortcut(ev: KeyboardEvent): boolean {
    const ws = this.active;
    const id = ws?.focusId;
    const ctrl = ev.ctrlKey && !ev.metaKey;
    if (ctrl && !ev.shiftKey && ev.code === 'Comma') { this.settingsOpen = !this.settingsOpen; return true; }
    if (ctrl && ev.shiftKey && ev.code === 'KeyP') { this.paletteOpen = true; return true; }
    if (ctrl && ev.shiftKey && ev.code === 'KeyB') { this.toggleSidebar(); return true; }
    if (ctrl && ev.shiftKey && ev.code === 'KeyA') { this.jumpToWaiting(); return true; }
    if (ctrl && ev.shiftKey && ev.code === 'Enter' && id) { this.toggleMaximize(id); return true; }
    // Close: the one close decision (closepane.ts), never a direct close.
    if (ctrl && ev.shiftKey && ev.code === 'KeyW' && id) {
      const act = closeKeyAction({ repeat: ev.repeat, modal: this.anyModalOpen || !!document.querySelector('.modal-back, [aria-modal="true"]') });
      if (act === 'request') this.requestClosePane(id); // the same request as the pane's x (it asks exactly as a click does)
      return true;
    }
    if (ctrl && ev.shiftKey && ev.code === 'KeyT') {
      const sh = this.shells[0];
      if (sh) this.open({ kind: 'shell', id: sh.id });
      return true;
    }
    // New session: not over another dialog (an Enter typed for that one must never land in this one).
    if (ctrl && ev.shiftKey && ev.code === 'KeyN') { if (!ev.repeat && !this.anyModalOpen && !document.querySelector('.modal-back')) this.openNewSession(); return true; }
    if (ctrl && ev.shiftKey && ev.code === 'KeyF' && id) { window.dispatchEvent(new CustomEvent('orchestra-search', { detail: id })); return true; }
    if (ctrl && !ev.shiftKey && (ev.code === 'PageDown' || ev.code === 'PageUp')) { this.cycleWorkspace(ev.code === 'PageDown' ? 1 : -1); return true; }
    // Tab and pane moves: not while typing in a field (renaming a tab, searching a pane), where these keys edit text. A terminal's
    // own input is a textarea inside .xterm and does get them.
    const el = ev.target as HTMLElement | null;
    const typing = !!el?.closest?.('input, textarea, select, [contenteditable="true"]') && !el.closest('.xterm');
    if (!typing) {
      // Ctrl+Shift+PageUp / PageDown: move the active tab. Ctrl+Alt+1…9: tab N (only when the key yields its digit: AltGr text passes).
      const tk = tabShortcut(ev);
      if (tk?.type === 'move') { this.shiftActiveWorkspace(tk.delta); return true; }
      if (tk?.type === 'index') { this.switchWorkspaceAt(tk.n); return true; }
      // Alt+Shift+arrows: swap the focused pane with its neighbour (Ctrl+Shift+arrows stays with the shell: it selects words).
      if (ev.altKey && ev.shiftKey && !ev.ctrlKey && !ev.metaKey) {
        const d: Record<string, Dir> = { ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down' };
        if (d[ev.code]) { this.swapWithNeighbor(d[ev.code]); return true; }
      }
    }
    if (ev.altKey && !ctrl && !ev.shiftKey) {
      const d: Record<string, Dir> = { ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down' };
      if (d[ev.code]) { this.moveFocus(d[ev.code]); return true; }
      const m = /^Digit([1-9])$/.exec(ev.code);
      if (m) {
        const vis = ws.panes.filter((p) => !p.parked).sort((a, b) => a.row - b.row || a.col - b.col);
        const p = vis[Number(m[1]) - 1];
        if (p) this.focus(p.id);
        return true;
      }
    }
    if (ctrl && !ev.shiftKey && (ev.key === '+' || ev.key === '=')) { this.setFontSize(this.settings.fontSize + 1); return true; }
    if (ctrl && !ev.shiftKey && ev.key === '-') { this.setFontSize(this.settings.fontSize - 1); return true; }
    if (ctrl && !ev.shiftKey && ev.key === '0') { this.setFontSize(DEFAULTS.fontSize); return true; }
    return false;
  }

  // ---------- full backup (the composition is pure: see backup.ts) ----------

  /**
   * Before an import writes any vault entry: the hosts whose agent access it lowers (or that it removes) lose it now, and the
   * hosts whose entries it deletes or rewrites for another destination (`dropped`, from `staleAfterImport`) lose those flags
   * now; the state is written and agents are told, waiting for both. So no ssh or agent pairs a host's old address with a
   * secret written for its new one. Returns the hosts as they were, for `undoPrepareImport` if the import stops. Throws (after
   * undoing) if the state or the MCP server could not be updated.
   */
  async prepareImport(after: readonly Host[], dropped: readonly string[]): Promise<Host[]> {
    const prev = $state.snapshot(this.hosts) as Host[];
    const next = new Map(after.map((h) => [h.id, h]));
    let changed = false;
    this.hosts = this.hosts.map((h) => {
      const lower = h.agentAccess !== 'none' && next.get(h.id)?.agentAccess !== h.agentAccess;
      const pw = !!h.hasPassword && dropped.includes(hostSecretKey(h.id, 'password'));
      const pp = !!h.hasPassphrase && dropped.includes(hostSecretKey(h.id, 'passphrase'));
      if (!lower && !pw && !pp) return h;
      changed = true;
      const o: Host = { ...h, ...(lower ? { agentAccess: 'none' as const } : {}) };
      if (pw) delete o.hasPassword;
      if (pp) delete o.hasPassphrase;
      return o;
    });
    if (!changed) return prev;
    try {
      await this.persistAndWait();
      await this.flushMcp();
    } catch (e) {
      await this.undoPrepareImport(prev);
      throw e;
    }
    return prev;
  }
  /** The import stopped before writing anything: the hosts go back to what `prepareImport` found. */
  async undoPrepareImport(prev: Host[]): Promise<void> {
    this.hosts = prev;
    this.persist();
    await this.flushMcp().catch(() => {});
  }

  /** Flat copy of what goes into a backup. */
  backupState(): BackupState {
    const st = $state.snapshot({
      settings: this.settings, hosts: this.hosts, accounts: this.accounts, sshOnlyAccounts: this.sshOnlyAccounts, customThemes: this.customThemes,
      workspaces: this.workspaces, activeId: this.activeId, ignoredDirs: this.ignoredDirs, savedWorkspaces: this.savedWorkspaces,
      accountTags: this.accountTags, closedTabs: this.closedTabs,
    }) as BackupState;
    return st;
  }
  /** What a backup FILE gets (plain or encrypted): quick connections are never saved, so their panes go in as plain SSH panes
   *  (quickhost.ts). `backupState` itself stays faithful: an import merges into it and writes it back to the live tabs. */
  backupExportState(): BackupState {
    const st = this.backupState();
    st.workspaces = withoutQuickRefs(st.workspaces, (id) => this.isQuickHost(id));
    return st;
  }

  /**
   * Writes the result of `mergeBackup` / `replaceFromBackup`. `closePanes` = ids of current panes closed first
   * (their processes are killed; the new ones launch by themselves when mounted, without reloading the window: reloading would leave the old PTYs alive and orphaned).
   * Resolves once the restored state is on disk and rejects if it could not be saved (ENG-03): the caller reports success,
   * and deletes what the restore made obsolete, only after that.
   */
  async applyBackupState(next: BackupState, closePanes: readonly string[] = [], fileTabs: readonly string[] = []): Promise<void> {
    const restoredTabs = new Set(fileTabs); // the tabs that came from the file (`origin.workspaces`)
    this.dropsOnClose(closePanes);
    for (const id of closePanes) { this.conn.closed(id); this.forgetRemoteWatch(id); T.dispose(id); delete this.live[id]; }
    const before = new Map(($state.snapshot(this.hosts) as Host[]).map((h) => [h.id, h]));
    this.customThemes = next.customThemes;
    this.hosts = next.hosts;
    // A quick connection never shares an id with a saved host (a restored one would take its panes).
    if (this.quickHosts.some((q) => next.hosts.some((h) => h.id === q.id))) this.quickHosts = this.quickHosts.filter((q) => !next.hosts.some((h) => h.id === q.id));
    this.accounts = next.accounts;
    // A restore never deletes a token (backup.ts keeps the SSH-only accounts that hold one here).
    this.sshOnlyAccounts = normalizeSshOnly(next.sshOnlyAccounts ?? $state.snapshot(this.sshOnlyAccounts), next.accounts.map((a) => a.id));
    this.ignoredDirs = next.ignoredDirs;
    this.accountTags = TG.pruneTags(TG.normalizeTags(next.accountTags ?? this.tagsCopy()), next.accounts, this.sshOnlyAccounts);
    this.workspaces = next.workspaces;
    for (const w of this.workspaces) normalizeLayout(w);
    // In memory and already validated for where it came from (a plain file never brings remote panes or conversations):
    // read `full` like this computer's own state.
    if (next.savedWorkspaces) this.savedWorkspaces = SW.normalizeSaved(next.savedWorkspaces, { full: true });
    if (next.closedTabs) this.closedTabs = SW.normalizeClosed(next.closedTabs, { full: true });
    for (const w of this.workspaces) this.cleanTabLinks(w);
    this.activeId = next.workspaces.some((w) => w.id === next.activeId) ? next.activeId : next.workspaces[0].id;
    // A remote Claude pane whose host now points somewhere else becomes a plain SSH pane (as when the host is edited by hand):
    // its restart must not type an account token into the new server.
    for (const w of this.workspaces) for (const p of w.panes) {
      const b = p.remote && p.ref ? before.get(p.ref) : undefined;
      const a = b ? this.hosts.find((x) => x.id === b.id) : undefined;
      if (b && a && !sameDestination(b, a)) this.demote(p, a);
    }
    for (const w of this.workspaces) for (const p of w.panes) this.refreshSshSpec(p, !!p.sleep); // as at startup: host panes take their access method
    for (const w of this.workspaces) for (const p of w.panes) { this.normalizeSleep(p); this.normalizeNames(p); }
    this.pruneAccountRefs();
    this.seedLimits({ limitedUntil: $state.snapshot(this.limitedUntil), remoteQuota: this.remote.quotaSnapshot() }); // accounts the restore dropped lose theirs
    this.replaceSettings(next.settings);
    // A custom theme with the same id and other colors doesn't change `settings.theme`: apply the theme anyway (if it's the same object, it does nothing).
    T.applyOptions(this.termOptions());
    this.applyAppearance();
    this.syncAccounts();
    this.pruneQuickHosts(); // the panes a Replace closed took their quick connections with them
    // A link a full backup restored (UI-12) stays only while the tab is what its saved entry holds: the import may have changed
    // the tab (remote panes without the trust opt-in, demoted panes), and with autosave on the first save would write that
    // over the saved entry.
    const stale = new Set(SW.staleRestoredLinks(this.workspaces, $state.snapshot(this.savedWorkspaces) as SavedWorkspace[], restoredTabs,
      (id, name) => this.snapshotOf(id, name), this.settings.autosaveTabs));
    for (const w of this.workspaces) if (stale.has(w.id)) delete w.savedId;
    const saved = this.flushState(); // started now; awaited below, after the side jobs are under way
    void this.prepareUsage();
    this.applySi();
    void this.prepareCodexHooks(); // codex-x
    void this.applyMcp();
    await saved;
  }
}

export const app = new AppState();
