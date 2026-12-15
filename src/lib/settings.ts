// Application settings. Pure module (no Svelte or Tauri): tested with node --test.
import type { AccountPolicy } from './policy.ts';
import { HOST_KEY_POLICIES } from './model.ts';
import type { HostKeyPolicy } from './model.ts';
import { cleanLayoutId } from './gridlayout.ts';
import type { LayoutId } from './gridlayout.ts';
import { THEME_IDS, isCustomThemeId } from './themes.ts';
import { LANGUAGE_SETTINGS, t } from './i18n.ts';
import type { LanguageSetting } from './i18n.ts';
import { RECONNECT_CODES } from './reconnect.ts';
import type { ReconnectCodes } from './reconnect.ts';
import { HIBERNATE_CHOICES } from './lifecycle.ts';
import { ACCOUNTS_FILTERS, ACCOUNTS_SORTS } from './accountview.ts';
import type { AccountsFilter, AccountsSort } from './accountview.ts';
import { HOSTS_SORTS, cleanFolderList } from './hostview.ts';
import { CONFIG_HOSTS_MODES } from './hostrow.ts';
import type { ConfigHostsMode } from './hostrow.ts';
import type { HostsSort } from './hostview.ts';
import { DEFAULT_ITEMS, DEFAULT_INTERVAL, DEFAULT_RM_INTERVAL, INTERVAL_LIMITS, RM_INTERVAL_LIMITS, cleanInterval, cleanItems, cleanRmInterval } from './statusbar.ts';
import type { ItemId } from './statusbar.ts';
import { cleanSoundId } from './sounds.ts';
import type { SoundId } from './sounds.ts';
import { cleanEnvRows } from './agentenv.ts';
import type { EnvRow } from './agentenv.ts';
import { SI_DEFAULT_FILES, SI_DEFAULT_GLOBS, SI_DEFAULT_LINES, SI_LEVELS, SI_LIMITS, cleanGlobs, cleanTrigger } from './simode.ts';
import type { SiLevel, SiTrigger } from './simode.ts';
import { cleanSidebarLayout, defaultSidebarLayout } from './sidebarlayout.ts';
import type { SidebarLayout } from './sidebarlayout.ts';
import { cleanMemory } from './newsession.ts';
import type { NewSessionMemory } from './newsession.ts';

/** Must match `version` in src-tauri/tauri.conf.json (a test watches it). */
export const APP_VERSION = '0.7.0';

export type CursorStyle = 'bar' | 'block' | 'underline';
export type RightClick = 'smart' | 'paste' | 'none';
export type BellMode = 'flash' | 'none';
/** System backdrop behind the translucent window (glass.rs): Mica only on Windows 11 (otherwise it falls back to Acrylic). */
export type WindowEffect = 'none' | 'acrylic' | 'mica';
/** Colors chosen for Claude's markdown (`#rrggbb`); null = automatic (per theme, see mdcolor.ts). */
export interface ClaudeMdColors { h1: string | null; bold: string | null; italic: string | null }
export const MD_COLOR_KEYS = ['h1', 'bold', 'italic'] as const;

export interface Settings {
  // --- General ---
  closeToTray: boolean;
  /** Windows' own title bar above Orchestra's top bar (the old look). Off: the window buttons live in the top bar (WindowControls.svelte). */
  systemTitleBar: boolean;
  /** Ask for a second click when closing a pane whose process is alive (and ask before closing a tab with busy agents). */
  confirmClose: boolean;
  /** A tab saved (or opened from a saved tab) keeps its saved copy up to date by itself (savedws.ts `autosaveInto`). */
  autosaveTabs: boolean;
  /** Layout a new tab starts with: 'auto', '1+2' or a uniform preset id (gridlayout.ts LAYOUT_IDS). */
  defaultLayout: LayoutId;
  /** Accent color (#rrggbb). */
  accent: string;
  /** Opacity of the window background in % (30..100); 100 = opaque (as always). Text is never transparent. */
  windowOpacity: number;
  /** Effect behind the window when it isn't opaque. */
  windowEffect: WindowEffect;
  /** UI language: 'en', 'es' or 'system' (the system's). */
  language: LanguageSetting;
  /** Bottom status bar with machine metrics (see statusbar.ts). */
  statusBar: boolean;
  /** Bar items, in order. */
  statusBarItems: ItemId[];
  /** Seconds between samples (1..10). */
  statusBarInterval: number;
  /** Without a custom list in the tab, adapt the bar to the focused pane (SSH / git repo). */
  statusBarAdapt: boolean;
  /** Seconds between lines of the server's remote metrics (2..10). */
  remoteMetricsInterval: number;
  /** Compact footer under each visible pane with the load of its machine (see panemetrics.ts). */
  paneMetrics: boolean;
  /** Look for new versions on GitHub at startup and every 6 h (see updatecheck.ts). */
  autoUpdate: boolean;
  /** Sidebar sections (shown, order, collapsed) and the quota footer (sidebarlayout.ts). */
  sidebarLayout: SidebarLayout;
  // --- Terminal ---
  /** Name of a font (or a CSS list if custom). */
  fontFamily: string;
  fontSize: number;
  lineHeight: number;
  /** Extra (or fewer) pixels between letters; xterm rounds them to whole pixels. */
  letterSpacing: number;
  /** Install the Claude Code themes (one per terminal theme + the one that follows it) in the Claude accounts. */
  claudeThemes: boolean;
  /** With `claudeThemes`: set "Orchestra · Terminal theme" in each account's settings.json (without /theme). */
  claudeThemeSet: boolean;
  /** Color headings, bold and italics of Claude's markdown in its panes with the theme palette (mdcolor.ts). */
  claudeMarkdownColor: boolean;
  /** Custom colors for Claude's markdown (heading, bold, italic); null = the theme's automatic one. */
  claudeMdColors: ClaudeMdColors;
  cursorStyle: CursorStyle;
  cursorBlink: boolean;
  scrollback: number;
  copyOnSelect: boolean;
  /** Ctrl+V with an image in the clipboard: Claude receives it through its shortcut; the rest, the path of a PNG (see imagepaste.ts). */
  pasteImages: boolean;
  rightClick: RightClick;
  bell: BellMode;
  theme: string;
  // --- Agents ---
  /** How the account is chosen when creating a Claude terminal with "automatic". */
  accountPolicy: AccountPolicy;
  /** When a Claude pane shows its usage-limit notice, continue its conversation on another account (autorotate.ts). Off by default. */
  autoRotateOnLimit: boolean;
  /** Working folder of new agents (empty = user folder). */
  agentCwd: string;
  /** Environment variables for EVERY agent terminal (Claude, Codex, opencode, MCP sign-in); see agentenv.ts. */
  agentEnv: EnvRow[];
  /** Claude: marks the pane's folder as trusted in its account's .claude.json before launching it (no "Yes, I trust this folder"). See claudelaunch.ts. */
  claudeTrustFolder: boolean;
  /** Claude: launches with --dangerously-skip-permissions (computed at launch, never saved in the pane). */
  claudeBypass: boolean;
  scanIntervalSec: number;
  notifyPermission: boolean;
  notifyDone: boolean;
  /** Flash the taskbar button while an agent waits for you and the window is behind (until you come back or nothing waits). */
  flashTaskbar: boolean;
  /** Sound when an agent needs the user (goes to 'waiting'). Independent of the on-screen notice; 'none' turns it off. */
  soundAttention: SoundId;
  /** Sound when an agent finishes (busy → idle). Independent of the on-screen notice. */
  soundDone: SoundId;
  /** Sound volume (0..100). */
  soundVolume: number;
  /** When Orchestra reopens, each Claude pane resumes its conversation (`claude --resume <id>`) instead of starting a new one. */
  restoreClaudeSessions: boolean;
  /** Minutes without output or input after which an idle Claude pane hibernates (its process closes, a click resumes the same
   *  conversation; lifecycle.ts). 0 = never. Kept-alive panes never hibernate by themselves. */
  hibernateMinutes: number;
  /** Automatic hibernation never closes a local Claude pane in which a process was started later on (a build, a test watcher, a
   *  dev server waiting for requests), even one using no CPU (paneres.ts `treeQuiet`). Off: only CPU use keeps a pane awake. */
  hibernateSpareChildren: boolean;
  /** Cache minutes below which it is marked "about to go cold". */
  cacheWarnMin: number;
  /** Floating card when hovering an agent in the sidebar. */
  agentCard: boolean;
  /** Delay (ms) before opening the card. */
  agentCardDelayMs: number;
  /** Adds a statusline wrapper to Claudes launched from Orchestra to read the usage limits (5 h / 7 d). */
  captureUsage: boolean;
  /** Notice when crossing 80 % and 95 % of an account's 5 h window. */
  notifyQuota: boolean;
  /** Optional query to Anthropic (reads each account's token; see docs/SECURITY.md). Off by default; only turned on from the dialog, with confirmation. */
  usageQuery: boolean;
  /** How many minutes between usage queries (2..30). */
  usageQueryMin: number;
  /** If an account's token expired, the automatic query asks Claude Code to renew it (`claude auth status`). */
  usageRenew: boolean;
  /** Run Claude Code on SSH hosts with an account's `claude setup-token` token (delivered by a handshake; see docs/SECURITY.md).
   *  Off by default; never imported from a pasted JSON or a backup (except the encrypted backup's trust restore, trustrestore.ts). */
  remoteClaude: boolean;
  /** With `remoteClaude` on and an account holding a token, a click on a saved host opens Claude there (the host's default
   *  account or tag); Shift+click, Shift+Enter in the palette and "Connect (shell)" open the shell. No effect otherwise.
   *  Turned on whenever remote Claude is turned on; off for states that had remote Claude on before it existed. */
  hostClickClaude: boolean;
  /** Rotation on usage limit also for Claude on SSH hosts (remoterotate.ts): a limit notice in a remote pane relaunches it with
   *  ANOTHER account's token, sent to that host without a click. Needs `autoRotateOnLimit` and `remoteClaude` too. Off by
   *  default, turned on through a confirmation; never imported from a pasted JSON or a backup, never exported (except the encrypted
   *  backup's trust restore, trustrestore.ts). */
  autoRotateRemote: boolean;
  /** Send the agent variables (`agentEnv` and the account's own) to Claude on SSH hosts, inside the token handshake (never on
   *  a command line or in a file). Off by default: they were written for this computer's agents and may hold keys; never
   *  imported, never exported. */
  remoteAgentEnv: boolean;
  /** Auto-compact when idle (experimental, off by default). */
  autoCompact: boolean;
  /** Minimum context (thousands of tokens) to compact. */
  autoCompactCtxK: number;
  /** Minutes since the last request after which it compacts. */
  autoCompactAfterMin: number;
  /** Minutes without touching keyboard or mouse on the system to consider the user away. */
  autoCompactUserIdleMin: number;
  // --- MCP (local server so agents can see your hosts and terminals) ---
  mcpEnabled: boolean;
  /** Also show local terminals (shell, Claude, Codex) to agents, read-only. */
  mcpExposeLocal: boolean;
  /** Super Intelligence mode (simode.ts): default level, when a consult is required, the risk rules and whether new
   *  Claude terminals are started with the hooks. */
  siDefault: SiLevel;
  siTrigger: SiTrigger;
  siGlobs: string[];
  siMaxLines: number;
  siMaxFiles: number;
  siHooks: boolean;
  /** codex-x: start new Codex terminals with Orchestra's hooks (experimental: not verified live). */
  codexHooks: boolean;
  // --- SSH keys ---
  /** Fingerprint of servers with a saved password/passphrase: 'confirm' = Orchestra asks with the fingerprint; 'accept-new' = trust the first time. */
  sshHostKeyPolicy: HostKeyPolicy;
  // --- File browser (SFTP) ---
  /** Local folder for SFTP downloads. Empty = the Windows Downloads folder. */
  sftpDownloadDir: string;
  /** Ask for the folder on every download instead of using the one above. */
  sftpAskDownload: boolean;
  /** The text editor never saves in place: a server that can't replace the file atomically gets nothing (audit P-21). Off:
   *  it asks before the first in-place save on each server (files.svelte.ts `inPlaceOk`, this session only). */
  sftpAtomicOnly: boolean;
  // --- SSH: port forwarding (see portdetect.ts) ---
  /** Look in SSH panes' output for servers starting on a port and offer to open them through a tunnel. */
  portsDetect: boolean;
  /** When one is detected, create the tunnel and open the browser without asking. */
  portsAutoOpen: boolean;
  // --- SSH: automatic reconnection (see reconnect.ts) ---
  /** Only reconnect an SSH pane whose established session drops. */
  sshAutoReconnect: boolean;
  /** Maximum attempts per streak (0 = no limit). */
  sshReconnectMaxAttempts: number;
  /** Wait before the first attempt (s). */
  sshReconnectFirstDelaySec: number;
  /** Each attempt waits "factor" times the previous one (1 = fixed wait). */
  sshReconnectFactor: number;
  /** Wait cap (s). */
  sshReconnectMaxDelaySec: number;
  /** Seconds the session must have lasted for its drop to count as "dropped" and not as "never connected". */
  sshReconnectMinUpSec: number;
  /** Which exit codes trigger reconnection: 'nonzero' = any ≠ 0; '255' = only ssh connection errors. */
  sshReconnectCodes: ReconnectCodes;
  /** Brief flash of the header when a reconnection connects again. */
  sshReconnectFlash: boolean;
  // --- SSH: latency badge (see latency.ts) ---
  /** TCP connect time to the SSH port in the header of SSH panes. */
  latencyBadge: boolean;
  latencyIntervalSec: number;
  /** Maximum time of each probe (s). */
  latencyTimeoutSec: number;
  /** From here (ms) the badge turns amber. */
  latencyWarnMs: number;
  /** From here (ms) it turns red. Always greater than `latencyWarnMs`. */
  latencyBadMs: number;
  /** Samples kept per pane (the window for min/avg/max/loss). */
  latencySamples: number;
  /** Consecutive failures for the badge to turn red. */
  latencyFailsBad: number;
  /** "42 ms" (true) or just "42" (false). */
  latencyShowUnit: boolean;
  /** Country flag next to each SSH host in the sidebar, with the network (ASN) in its tooltip. Local lookup only:
   *  system resolver + the DB-IP Lite databases built into the app (geoflag.ts, geoip.rs). */
  sshFlags: boolean;
  // --- Git (chip with the branch in the pane header; local panes only) ---
  /** Show the git branch chip in the header of local panes. */
  gitChip: boolean;
  /** Show the number of changed files and the ahead/behind arrows in the chip. */
  gitCounts: boolean;
  /** Seconds between refreshes of the visible panes (2..30). */
  gitIntervalSec: number;
  /** Make PowerShell shell panes report their folder (OSC 9;9 from the prompt). */
  gitTrackFolder: boolean;
  // --- Accounts: list view (sidebar and Settings → Accounts; see accountview.ts) ---
  /** Which provider is shown ('all' = all). If there are no accounts of that provider anymore, it behaves like 'all'. */
  accountsFilter: AccountsFilter;
  /** Order within each group: the saved one, by name, most free or the one that renews soonest (the last two only sort Claude). */
  accountsSort: AccountsSort;
  /** Split by provider, with headers when there are several. */
  accountsGroup: boolean;
  // --- SSH hosts: sidebar view (see hostview.ts) ---
  /** Host order: the one saved by dragging ('manual') or by name ('name', folders also A-Z). */
  hostsSort: HostsSort;
  /** Folder order (missing ones go last, A-Z). Also stores empty folders created by hand. */
  hostFolders: string[];
  /** Folders collapsed in the sidebar. */
  hostFoldersCollapsed: string[];
  /** Hosts read from ~/.ssh/config, at the end of the SSH section: shown, folded under their header, or hidden (hostrow.ts). */
  sshConfigView: ConfigHostsMode;
  /** Agent accounts Second Opinion was registered in when it was switched off (its switch turns it back on there). */
  soLastTargets: string[];
  // --- Data ---
  /** Encrypted backups carry this PC's name in their readable header, shown before the passphrase is asked (encbackup.rs). */
  backupDeviceName: boolean;
  // --- Internal (not shown in the dialog) ---
  sidebarWidth: number;
  sidebarOpen: boolean;
  lastAccountId?: string;
  /** Last account "Open Claude here → Automatic" picked (round-robin and ties among the accounts with a token). Its own
   *  pointer, so a remote pick (maybe a token-only account) never moves the local rotation. */
  lastRemoteAccountId?: string;
  /** The New session dialog's last choice (newsession.ts): the place and, per place, what, folder, account and keep alive, so a
   *  repeat is just Enter. Internal: never exported in a backup nor taken from one (it names hosts and accounts of this PC). */
  newSessionLast?: NewSessionMemory;
}

export const DEFAULTS: Settings = {
  closeToTray: true,
  systemTitleBar: false,
  confirmClose: true,
  autosaveTabs: true,
  defaultLayout: '2x2',
  accent: '#f5b942',
  windowOpacity: 100,
  windowEffect: 'none',
  language: 'en',
  statusBar: true,
  statusBarItems: [...DEFAULT_ITEMS],
  statusBarInterval: DEFAULT_INTERVAL,
  statusBarAdapt: false,
  remoteMetricsInterval: DEFAULT_RM_INTERVAL,
  paneMetrics: false,
  autoUpdate: true,
  sidebarLayout: defaultSidebarLayout(),
  fontFamily: 'Cascadia Code',
  fontSize: 13,
  lineHeight: 1.12,
  letterSpacing: 0,
  claudeThemes: false,
  claudeThemeSet: false,
  claudeMarkdownColor: true,
  claudeMdColors: { h1: null, bold: null, italic: null },
  cursorStyle: 'bar',
  cursorBlink: true,
  scrollback: 5000,
  copyOnSelect: false,
  pasteImages: true,
  rightClick: 'smart',
  bell: 'flash',
  theme: 'orchestra',
  accountPolicy: 'manual',
  autoRotateOnLimit: false,
  agentCwd: '',
  agentEnv: [],
  claudeTrustFolder: false,
  claudeBypass: false,
  scanIntervalSec: 2,
  notifyPermission: true,
  notifyDone: true,
  flashTaskbar: true,
  soundAttention: 'chime',
  soundDone: 'bell',
  soundVolume: 60,
  restoreClaudeSessions: true,
  hibernateMinutes: 0,
  hibernateSpareChildren: false,
  cacheWarnMin: 5,
  agentCard: true,
  agentCardDelayMs: 600,
  captureUsage: true,
  notifyQuota: true,
  usageQuery: false,
  usageQueryMin: 5,
  usageRenew: true,
  remoteClaude: false,
  hostClickClaude: true,
  autoRotateRemote: false,
  remoteAgentEnv: false,
  autoCompact: false,
  autoCompactCtxK: 150,
  autoCompactAfterMin: 50,
  autoCompactUserIdleMin: 5,
  mcpEnabled: true,
  mcpExposeLocal: false,
  siDefault: 'off',
  siTrigger: 'risk',
  siGlobs: [...SI_DEFAULT_GLOBS],
  siMaxLines: SI_DEFAULT_LINES,
  siMaxFiles: SI_DEFAULT_FILES,
  siHooks: false,
  codexHooks: false,
  sshHostKeyPolicy: 'confirm',
  sftpDownloadDir: '',
  sftpAskDownload: false,
  sftpAtomicOnly: false,
  portsDetect: true,
  portsAutoOpen: false,
  sshAutoReconnect: true,
  sshReconnectMaxAttempts: 8,
  sshReconnectFirstDelaySec: 2,
  sshReconnectFactor: 2,
  sshReconnectMaxDelaySec: 30,
  sshReconnectMinUpSec: 10,
  sshReconnectCodes: 'nonzero',
  sshReconnectFlash: true,
  latencyBadge: true,
  latencyIntervalSec: 5,
  latencyTimeoutSec: 2,
  latencyWarnMs: 80,
  latencyBadMs: 200,
  latencySamples: 30,
  latencyFailsBad: 3,
  latencyShowUnit: true,
  sshFlags: true,
  gitChip: true,
  gitCounts: true,
  gitIntervalSec: 5,
  gitTrackFolder: true,
  accountsFilter: 'all',
  accountsSort: 'manual',
  accountsGroup: true,
  hostsSort: 'manual',
  hostFolders: [],
  hostFoldersCollapsed: [],
  sshConfigView: 'show',
  soLastTargets: [],
  backupDeviceName: true,
  sidebarWidth: 290,
  sidebarOpen: true,
};

/** Terminal fonts offered in the list (those not installed are flagged with a notice). */
export const FONT_PRESETS = [
  'Cascadia Code', 'Cascadia Mono', 'JetBrains Mono', 'JetBrainsMono Nerd Font', 'JetBrainsMono NF', 'Consolas', 'Fira Code', 'FiraCode Nerd Font',
  'Source Code Pro', 'Hack', 'IBM Plex Mono', 'Ubuntu Mono', 'DejaVu Sans Mono', 'Liberation Mono', 'Iosevka', 'Victor Mono', 'Geist Mono',
  'Monaspace Neon', 'Inconsolata', 'Roboto Mono', 'Lucida Console', 'Courier New',
] as const;
export const SCROLLBACK_CHOICES = [1000, 5000, 10000, 25000, 50000] as const;
export const CURSOR_STYLES: readonly CursorStyle[] = ['bar', 'block', 'underline'];
export const RIGHT_CLICKS: readonly RightClick[] = ['smart', 'paste', 'none'];
export const BELL_MODES: readonly BellMode[] = ['flash', 'none'];
export const WINDOW_EFFECTS: readonly WindowEffect[] = ['none', 'acrylic', 'mica'];
export const POLICY_IDS: readonly AccountPolicy[] = ['manual', 'round-robin', 'reset-soonest', 'most-free'];

export const LIMITS = {
  fontSize: [9, 24],
  lineHeight: [1.0, 1.6],
  letterSpacing: [-2, 8],
  windowOpacity: [30, 100],
  scanIntervalSec: [1, 10],
  soundVolume: [0, 100],
  cacheWarnMin: [1, 30],
  agentCardDelayMs: [300, 2000],
  usageQueryMin: [2, 30],
  sshReconnectMaxAttempts: [0, 50],
  sshReconnectFirstDelaySec: [1, 60],
  sshReconnectFactor: [1, 4],
  sshReconnectMaxDelaySec: [5, 600],
  sshReconnectMinUpSec: [0, 300],
  latencyIntervalSec: [2, 60],
  latencyTimeoutSec: [1, 10],
  latencyWarnMs: [1, 2000],
  latencyBadMs: [2, 5000],
  latencySamples: [5, 120],
  latencyFailsBad: [1, 10],
  gitIntervalSec: [2, 30],
  autoCompactCtxK: [50, 800],
  autoCompactAfterMin: [20, 55],
  autoCompactUserIdleMin: [1, 60],
  sidebarWidth: [210, 520],
  statusBarInterval: INTERVAL_LIMITS,
  remoteMetricsInterval: RM_INTERVAL_LIMITS,
} as const;

/** Keys that "Reset section" resets in each section with settings. */
export const SECTION_KEYS = {
  general: ['closeToTray', 'systemTitleBar', 'confirmClose', 'autosaveTabs', 'defaultLayout', 'accent', 'windowOpacity', 'windowEffect', 'language', 'statusBar', 'statusBarItems', 'statusBarInterval', 'statusBarAdapt', 'remoteMetricsInterval', 'paneMetrics', 'autoUpdate', 'sidebarLayout'],
  terminal: ['fontFamily', 'fontSize', 'lineHeight', 'letterSpacing', 'claudeThemes', 'claudeThemeSet', 'claudeMarkdownColor', 'claudeMdColors', 'cursorStyle', 'cursorBlink', 'scrollback', 'copyOnSelect', 'pasteImages', 'rightClick', 'bell', 'theme', 'gitChip', 'gitCounts', 'gitIntervalSec', 'gitTrackFolder'],
  agents: ['accountPolicy', 'autoRotateOnLimit', 'agentCwd', 'agentEnv', 'claudeTrustFolder', 'claudeBypass', 'scanIntervalSec', 'notifyPermission', 'notifyDone', 'flashTaskbar', 'soundAttention', 'soundDone', 'soundVolume', 'restoreClaudeSessions', 'hibernateMinutes', 'hibernateSpareChildren', 'cacheWarnMin', 'agentCard', 'agentCardDelayMs', 'captureUsage', 'notifyQuota', 'usageQuery', 'usageQueryMin', 'usageRenew', 'remoteClaude', 'hostClickClaude', 'autoRotateRemote', 'remoteAgentEnv', 'autoCompact', 'autoCompactCtxK', 'autoCompactAfterMin', 'autoCompactUserIdleMin'],
  accounts: ['accountsFilter', 'accountsSort', 'accountsGroup'],
  sshkeys: [
    'sshHostKeyPolicy', 'sftpDownloadDir', 'sftpAskDownload', 'sftpAtomicOnly', 'portsDetect', 'portsAutoOpen',
    'sshAutoReconnect', 'sshReconnectMaxAttempts', 'sshReconnectFirstDelaySec', 'sshReconnectFactor', 'sshReconnectMaxDelaySec',
    'sshReconnectMinUpSec', 'sshReconnectCodes', 'sshReconnectFlash',
    'latencyBadge', 'latencyIntervalSec', 'latencyTimeoutSec', 'latencyWarnMs', 'latencyBadMs', 'latencySamples', 'latencyFailsBad', 'latencyShowUnit',
    'sshFlags',
  ],
} as const satisfies Record<string, readonly (keyof Settings)[]>;
export type SectionId = keyof typeof SECTION_KEYS;

/** Those that affect open xterms (applying them is more expensive than the rest). */
export const TERMINAL_KEYS: readonly (keyof Settings)[] = [...SECTION_KEYS.terminal];

// ---------- validation ----------

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);
const bool = (v: unknown, d: boolean): boolean => (typeof v === 'boolean' ? v : d);
const oneOf = <T extends string>(v: unknown, list: readonly T[], d: T): T => (list.includes(v as T) ? (v as T) : d);

function num(v: unknown, [lo, hi]: readonly [number, number], d: number, digits = 0): number {
  if (typeof v !== 'number' || !Number.isFinite(v)) return d;
  const x = Math.min(hi, Math.max(lo, v));
  const k = 10 ** digits;
  return Math.round(x * k) / k;
}

/** Removes whatever would break a CSS font list. */
export function cleanFont(v: unknown, d: string): string {
  if (typeof v !== 'string') return d;
  const s = v.replace(/[;{}<>"\\\u0000-\u001f]/g, '').trim().slice(0, 200);
  return s || d;
}

export function isHexColor(v: unknown): v is string {
  return typeof v === 'string' && /^#[0-9a-fA-F]{6}$/.test(v);
}

/** Markdown colors: each one `#rrggbb` (lowercase) or null (automatic); anything else falls back to null. Always a new object. */
export function cleanMdColors(v: unknown): ClaudeMdColors {
  const r = isObj(v) ? v : {};
  const c = (x: unknown) => (isHexColor(x) ? x.toLowerCase() : null);
  return { h1: c(r.h1), bold: c(r.bold), italic: c(r.italic) };
}

/**
 * Validates anything and returns complete, valid settings. Never throws:
 * invalid values fall back to the default, out-of-range ones are clamped and unknown
 * keys are ignored.
 */
export function clampSettings(raw: unknown): Settings {
  const r = isObj(raw) ? raw : {};
  const D = DEFAULTS;
  const s: Settings = {
    closeToTray: bool(r.closeToTray, D.closeToTray),
    systemTitleBar: bool(r.systemTitleBar, D.systemTitleBar),
    confirmClose: bool(r.confirmClose, D.confirmClose),
    autosaveTabs: bool(r.autosaveTabs, D.autosaveTabs),
    defaultLayout: cleanLayoutId(r.defaultLayout, D.defaultLayout),
    accent: isHexColor(r.accent) ? r.accent.toLowerCase() : D.accent,
    windowOpacity: num(r.windowOpacity, LIMITS.windowOpacity, D.windowOpacity),
    windowEffect: oneOf(r.windowEffect, WINDOW_EFFECTS, D.windowEffect),
    language: oneOf(r.language, LANGUAGE_SETTINGS, D.language),
    statusBar: bool(r.statusBar, D.statusBar),
    statusBarItems: cleanItems(r.statusBarItems),
    statusBarInterval: cleanInterval(r.statusBarInterval),
    statusBarAdapt: bool(r.statusBarAdapt, D.statusBarAdapt),
    remoteMetricsInterval: cleanRmInterval(r.remoteMetricsInterval),
    paneMetrics: bool(r.paneMetrics, D.paneMetrics),
    autoUpdate: bool(r.autoUpdate, D.autoUpdate),
    sidebarLayout: cleanSidebarLayout(r.sidebarLayout),
    fontFamily: cleanFont(r.fontFamily, D.fontFamily),
    fontSize: num(r.fontSize, LIMITS.fontSize, D.fontSize),
    lineHeight: num(r.lineHeight, LIMITS.lineHeight, D.lineHeight, 2),
    letterSpacing: num(r.letterSpacing, LIMITS.letterSpacing, D.letterSpacing),
    claudeThemes: bool(r.claudeThemes, D.claudeThemes),
    claudeThemeSet: bool(r.claudeThemeSet, D.claudeThemeSet),
    claudeMarkdownColor: bool(r.claudeMarkdownColor, D.claudeMarkdownColor),
    claudeMdColors: cleanMdColors(r.claudeMdColors),
    cursorStyle: oneOf(r.cursorStyle, CURSOR_STYLES, D.cursorStyle),
    cursorBlink: bool(r.cursorBlink, D.cursorBlink),
    scrollback: (SCROLLBACK_CHOICES as readonly unknown[]).includes(r.scrollback) ? (r.scrollback as number) : D.scrollback,
    copyOnSelect: bool(r.copyOnSelect, D.copyOnSelect),
    pasteImages: bool(r.pasteImages, D.pasteImages),
    rightClick: oneOf(r.rightClick, RIGHT_CLICKS, D.rightClick),
    bell: oneOf(r.bell, BELL_MODES, D.bell),
    // A custom theme may come from another machine: the id is accepted and, if it doesn't exist here, themes.resolveTheme falls back to Orchestra Dark.
    theme: isCustomThemeId(r.theme) ? r.theme : oneOf(r.theme, THEME_IDS as readonly string[], D.theme),
    accountPolicy: oneOf(r.accountPolicy, POLICY_IDS, D.accountPolicy),
    autoRotateOnLimit: bool(r.autoRotateOnLimit, D.autoRotateOnLimit),
    agentCwd: typeof r.agentCwd === 'string' ? r.agentCwd.slice(0, 500) : D.agentCwd,
    agentEnv: cleanEnvRows(r.agentEnv),
    claudeTrustFolder: bool(r.claudeTrustFolder, D.claudeTrustFolder),
    claudeBypass: bool(r.claudeBypass, D.claudeBypass),
    scanIntervalSec: num(r.scanIntervalSec, LIMITS.scanIntervalSec, D.scanIntervalSec),
    notifyPermission: bool(r.notifyPermission, D.notifyPermission),
    notifyDone: bool(r.notifyDone, D.notifyDone),
    flashTaskbar: bool(r.flashTaskbar, D.flashTaskbar),
    soundAttention: cleanSoundId(r.soundAttention, D.soundAttention),
    soundDone: cleanSoundId(r.soundDone, D.soundDone),
    soundVolume: num(r.soundVolume, LIMITS.soundVolume, D.soundVolume),
    restoreClaudeSessions: bool(r.restoreClaudeSessions, D.restoreClaudeSessions),
    hibernateMinutes: typeof r.hibernateMinutes === 'number' && HIBERNATE_CHOICES.includes(r.hibernateMinutes) ? r.hibernateMinutes : D.hibernateMinutes,
    hibernateSpareChildren: bool(r.hibernateSpareChildren, D.hibernateSpareChildren),
    cacheWarnMin: num(r.cacheWarnMin, LIMITS.cacheWarnMin, D.cacheWarnMin),
    agentCard: bool(r.agentCard, D.agentCard),
    agentCardDelayMs: num(r.agentCardDelayMs, LIMITS.agentCardDelayMs, D.agentCardDelayMs),
    captureUsage: bool(r.captureUsage, D.captureUsage),
    notifyQuota: bool(r.notifyQuota, D.notifyQuota),
    usageQuery: bool(r.usageQuery, D.usageQuery),
    usageQueryMin: num(r.usageQueryMin, LIMITS.usageQueryMin, D.usageQueryMin),
    usageRenew: bool(r.usageRenew, D.usageRenew),
    remoteClaude: bool(r.remoteClaude, D.remoteClaude),
    // Migration: a state from before this setting that already had remote Claude on gets it OFF, so updating never turns a
    // click into a token send by itself. Turning remote Claude on from now on sets it on (store `setting`).
    hostClickClaude: bool(r.hostClickClaude, r.hostClickClaude === undefined && r.remoteClaude === true ? false : D.hostClickClaude),
    autoRotateRemote: bool(r.autoRotateRemote, D.autoRotateRemote),
    remoteAgentEnv: bool(r.remoteAgentEnv, D.remoteAgentEnv),
    autoCompact: bool(r.autoCompact, D.autoCompact),
    autoCompactCtxK: num(r.autoCompactCtxK, LIMITS.autoCompactCtxK, D.autoCompactCtxK),
    autoCompactAfterMin: num(r.autoCompactAfterMin, LIMITS.autoCompactAfterMin, D.autoCompactAfterMin),
    autoCompactUserIdleMin: num(r.autoCompactUserIdleMin, LIMITS.autoCompactUserIdleMin, D.autoCompactUserIdleMin),
    mcpEnabled: bool(r.mcpEnabled, D.mcpEnabled),
    mcpExposeLocal: bool(r.mcpExposeLocal, D.mcpExposeLocal),
    siDefault: oneOf(r.siDefault, SI_LEVELS, D.siDefault),
    siTrigger: cleanTrigger(r.siTrigger),
    siGlobs: cleanGlobs(r.siGlobs),
    siMaxLines: num(r.siMaxLines, SI_LIMITS.lines, D.siMaxLines),
    siMaxFiles: num(r.siMaxFiles, SI_LIMITS.files, D.siMaxFiles),
    siHooks: bool(r.siHooks, D.siHooks),
    codexHooks: bool(r.codexHooks, D.codexHooks),
    sshHostKeyPolicy: oneOf(r.sshHostKeyPolicy, HOST_KEY_POLICIES, D.sshHostKeyPolicy),
    sftpDownloadDir: typeof r.sftpDownloadDir === 'string' ? r.sftpDownloadDir.slice(0, 500) : D.sftpDownloadDir,
    sftpAskDownload: bool(r.sftpAskDownload, D.sftpAskDownload),
    sftpAtomicOnly: bool(r.sftpAtomicOnly, D.sftpAtomicOnly),
    portsDetect: bool(r.portsDetect, D.portsDetect),
    portsAutoOpen: bool(r.portsAutoOpen, D.portsAutoOpen),
    sshAutoReconnect: bool(r.sshAutoReconnect, D.sshAutoReconnect),
    sshReconnectMaxAttempts: num(r.sshReconnectMaxAttempts, LIMITS.sshReconnectMaxAttempts, D.sshReconnectMaxAttempts),
    sshReconnectFirstDelaySec: num(r.sshReconnectFirstDelaySec, LIMITS.sshReconnectFirstDelaySec, D.sshReconnectFirstDelaySec),
    sshReconnectFactor: num(r.sshReconnectFactor, LIMITS.sshReconnectFactor, D.sshReconnectFactor, 1),
    sshReconnectMaxDelaySec: num(r.sshReconnectMaxDelaySec, LIMITS.sshReconnectMaxDelaySec, D.sshReconnectMaxDelaySec),
    sshReconnectMinUpSec: num(r.sshReconnectMinUpSec, LIMITS.sshReconnectMinUpSec, D.sshReconnectMinUpSec),
    sshReconnectCodes: oneOf(r.sshReconnectCodes, RECONNECT_CODES, D.sshReconnectCodes),
    sshReconnectFlash: bool(r.sshReconnectFlash, D.sshReconnectFlash),
    latencyBadge: bool(r.latencyBadge, D.latencyBadge),
    latencyIntervalSec: num(r.latencyIntervalSec, LIMITS.latencyIntervalSec, D.latencyIntervalSec),
    latencyTimeoutSec: num(r.latencyTimeoutSec, LIMITS.latencyTimeoutSec, D.latencyTimeoutSec),
    latencyWarnMs: num(r.latencyWarnMs, LIMITS.latencyWarnMs, D.latencyWarnMs),
    latencyBadMs: num(r.latencyBadMs, LIMITS.latencyBadMs, D.latencyBadMs),
    latencySamples: num(r.latencySamples, LIMITS.latencySamples, D.latencySamples),
    latencyFailsBad: num(r.latencyFailsBad, LIMITS.latencyFailsBad, D.latencyFailsBad),
    latencyShowUnit: bool(r.latencyShowUnit, D.latencyShowUnit),
    sshFlags: bool(r.sshFlags, D.sshFlags),
    gitChip: bool(r.gitChip, D.gitChip),
    gitCounts: bool(r.gitCounts, D.gitCounts),
    gitIntervalSec: num(r.gitIntervalSec, LIMITS.gitIntervalSec, D.gitIntervalSec),
    gitTrackFolder: bool(r.gitTrackFolder, D.gitTrackFolder),
    accountsFilter: oneOf(r.accountsFilter, ACCOUNTS_FILTERS, D.accountsFilter),
    accountsSort: oneOf(r.accountsSort, ACCOUNTS_SORTS, D.accountsSort),
    accountsGroup: bool(r.accountsGroup, D.accountsGroup),
    hostsSort: oneOf(r.hostsSort, HOSTS_SORTS, D.hostsSort),
    hostFolders: cleanFolderList(r.hostFolders),
    hostFoldersCollapsed: cleanFolderList(r.hostFoldersCollapsed),
    sshConfigView: oneOf(r.sshConfigView, CONFIG_HOSTS_MODES, D.sshConfigView),
    soLastTargets: cleanFolderList(r.soLastTargets),
    backupDeviceName: bool(r.backupDeviceName, D.backupDeviceName),
    sidebarWidth: num(r.sidebarWidth, LIMITS.sidebarWidth, D.sidebarWidth),
    sidebarOpen: bool(r.sidebarOpen, D.sidebarOpen),
  };
  // The badge thresholds are ordered: "bad" always above "warn".
  if (s.latencyBadMs <= s.latencyWarnMs) s.latencyBadMs = s.latencyWarnMs + 1; // warn ≤ 2000 < 5000: always fits
  if (typeof r.lastAccountId === 'string' && r.lastAccountId) s.lastAccountId = r.lastAccountId.slice(0, 100);
  if (typeof r.lastRemoteAccountId === 'string' && r.lastRemoteAccountId) s.lastRemoteAccountId = r.lastRemoteAccountId.slice(0, 100);
  const ns = cleanMemory(r.newSessionLast);
  if (ns) s.newSessionLast = ns;
  return s;
}

/** Returns `cur` with a section's keys set to their default value. */
export function resetSection(cur: Settings, section: SectionId): Settings {
  const out: Settings = { ...cur };
  for (const k of SECTION_KEYS[section]) (out as unknown as Record<string, unknown>)[k] = DEFAULTS[k];
  // DEFAULTS is shared: the layout gets its own copy (a later change must never write into DEFAULTS). What is collapsed is
  // not a setting one resets: it stays.
  if (out.sidebarLayout !== cur.sidebarLayout) out.sidebarLayout = { ...cleanSidebarLayout(out.sidebarLayout), collapsed: [...cleanSidebarLayout(cur.sidebarLayout).collapsed] };
  return out;
}

export type ImportResult =
  | { ok: true; settings: Settings; applied: string[]; ignored: string[] }
  | { ok: false; error: string };

/** What changing one setting writes: turning remote Claude on (always through its confirmation, which says so) also turns
 *  "Clicking a host opens Claude" on. */
export function settingPatch<K extends keyof Settings>(cur: Pick<Settings, 'remoteClaude'>, key: K, value: Settings[K]): Partial<Settings> {
  const patch = { [key]: value } as Partial<Settings>;
  if (key === 'remoteClaude' && value === true && !cur.remoteClaude) patch.hostClickClaude = true;
  return patch;
}

/** Settings that neither a pasted JSON nor a backup change: they grant access or free rein, only changed by hand. */
export const NEVER_IMPORTED_KEYS = ['usageQuery', 'claudeTrustFolder', 'claudeBypass', 'remoteClaude', 'hostClickClaude', 'autoRotateRemote', 'remoteAgentEnv'] as const;

/** Reads a JSON pasted by the user and merges it over the current settings (validated with clampSettings). */
export function parseImport(text: string, cur: Settings): ImportResult {
  let raw: unknown;
  try { raw = JSON.parse(text); } catch (e) { return { ok: false, error: t('store.import.invalidJson', { message: (e as Error).message }) }; }
  if (!isObj(raw)) return { ok: false, error: t('store.import.notAnObject') };
  const known = new Set(Object.keys(DEFAULTS).concat('lastAccountId'));
  // The usage query reads a token: it is only turned on from the dialog (with its confirmation), never through a pasted JSON.
  // Trusting folders and skipping permissions give Claude free rein: only turned on by hand in Settings (see NEVER_IMPORTED_KEYS).
  // Remote Claude sends an account token to a server: same rule, and so does making a click on a host send one.
  const NEVER_IMPORTED: string[] = [...NEVER_IMPORTED_KEYS];
  const applied = Object.keys(raw).filter((k) => known.has(k) && !NEVER_IMPORTED.includes(k));
  const ignored = Object.keys(raw).filter((k) => !known.has(k) || NEVER_IMPORTED.includes(k));
  if (!applied.length) return { ok: false, error: t('store.import.noKnownSettings') };
  const merged = { ...cur, ...raw, usageQuery: cur.usageQuery, claudeTrustFolder: cur.claudeTrustFolder, claudeBypass: cur.claudeBypass, remoteClaude: cur.remoteClaude, hostClickClaude: cur.hostClickClaude, autoRotateRemote: cur.autoRotateRemote, remoteAgentEnv: cur.remoteAgentEnv };
  // The New session dialog's last choice is this PC's own (its hosts and accounts): never from a pasted JSON.
  if (cur.newSessionLast) merged.newSessionLast = cur.newSessionLast; else delete (merged as Record<string, unknown>).newSessionLast;
  return { ok: true, settings: clampSettings(merged), applied, ignored };
}

// ---------- derived ----------

/** CSS font list: the chosen one first and the usual fallbacks behind. */
export function fontStack(family: string): string {
  const parts = family.split(',').map((p) => p.replace(/['"]/g, '').trim()).filter((p) => p && p.toLowerCase() !== 'monospace');
  const all = [...parts, 'Cascadia Code', 'Cascadia Mono', 'JetBrains Mono', 'Consolas'];
  const seen = new Set<string>();
  const out: string[] = [];
  for (const f of all) {
    if (seen.has(f.toLowerCase())) continue;
    seen.add(f.toLowerCase());
    out.push(`'${f}'`);
  }
  return [...out, 'monospace'].join(', ');
}

/** `#rrggbb` -> `rgba(r, g, b, a)`. */
export function hexAlpha(hex: string, alpha: number): string {
  const h = isHexColor(hex) ? hex : DEFAULTS.accent;
  const n = parseInt(h.slice(1), 16);
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${alpha})`;
}

/** Prompt cache thresholds (seconds): `hot` = N min, `warm` = 4×N min. */
export function cacheThresholds(warnMin: number): { hot: number; warm: number } {
  const m = num(warnMin, LIMITS.cacheWarnMin, DEFAULTS.cacheWarnMin);
  return { hot: m * 60, warm: m * 4 * 60 };
}
