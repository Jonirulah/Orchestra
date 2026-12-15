# User guide

Task-oriented recipes for Orchestra 0.1.0. Menu and button names are written as they appear in the English interface
(Spanish names are in [README.es.md](../README.es.md) and in Settings once you switch the language). For the overview see the
[README](../README.md); for how things work inside, [ARCHITECTURE.md](ARCHITECTURE.md); for what is stored where,
[SECURITY.md](SECURITY.md).

Contents: [Accounts](#accounts) · [Workspaces and the grid](#workspaces-and-the-grid) · [SSH](#ssh) · [Sidebar layout](#sidebar-layout) · [Status bar](#status-bar) · [Git chip](#git-branch-chip-and-folder-tracking) ·
[Agents](#agents-subagents-and-usage) · [MCP view](#mcp-view) · [Consumption](#consumption) · [Themes](#themes) · [Backup and restore](#backup-and-restore) ·
[Troubleshooting](#troubleshooting)

## Accounts

Orchestra manages one **account** per agent login. Each account is a folder; the folder is what keeps the accounts apart.

### Add a Claude account

1. In the sidebar, press the `+` next to **ACCOUNTS** (tooltip: *Add account (Claude, Codex or opencode)*). You can also
   right-click the sidebar and choose **Add account…**, use **Add account…** in Settings → Accounts, or use the command palette.
2. Leave **Agent** on Claude and type a **Name** (for example `Work`).
3. Press **Create and open login**. Orchestra creates a new folder for the account (the dialog shows its path) and opens a terminal
   with that account.
4. In that terminal type `/login` and sign in with the subscription you want.

Claude accounts share history, agents, skills and plugins with your main account through folder links, so a conversation can be
continued with any account.

If you already have `~/.claude*` folders, Orchestra finds them by itself; Settings → Accounts → **Rescan folders** looks again.

### Add a Codex or an opencode account

1. Press `+` next to **ACCOUNTS** and change **Agent** to ChatGPT (Codex) or opencode. The dialog warns if the command is *not found
   on PATH*: install it first.
2. **Codex:** each account is its own Codex home (`CODEX_HOME`), so two Codex accounts can run side by side. Or tick *Use my existing
   Codex folder (~/.codex) as it is* to point the account at your current Codex without creating or changing anything.
3. **opencode:** each account gets its own data folder and runs opencode with a private server, so it never touches your main
   opencode data. Or tick *Use my existing opencode data (shared, not isolated)*.
4. Press **Create**, then **Sign in** (also available in Settings → Accounts and in the account's right-click menu). A terminal runs
   `codex login` / `opencode auth login` so you can finish the login in your browser.
5. **Check sign-in** (Settings → Accounts, or *Check sign-in status* in the right-click menu) asks the agent's own status command
   whether the account is signed in. Only the answer is kept; credential files are never read.

Usage bars and automatic account selection are only for Claude accounts.

### Filter, group and sort the accounts list

Next to the `+` of **ACCOUNTS** there is a small sort button (*Sort, group and filter accounts*):

- **Sort by**: Manual order, Name (A to Z), Most free (Claude), Resets soonest (Claude). The last two only sort Claude accounts;
  the others keep their order at the end.
- **Group by provider**: Claude, ChatGPT (Codex) and opencode sections.
- **Show**: one provider or **All accounts**. The chips under the title (`All`, `Claude`, `ChatGPT`, `opencode`) do the same.

The choice is remembered. Settings → Accounts has the same *Account order* and *Group by provider* options.

### Other account actions

Right-click an account: **New terminal with this account**, **Sign in…** / **Sign in again…**, **Check sign-in status**, **Rename**,
**Change color**, **Open folder in Explorer**, **Copy folder path**, **Remove from Orchestra**. Removing only forgets the account
here: its folder and sign-in are never deleted. Settings → Accounts → **Restore N removed** brings them back. If the account has a
token for SSH hosts, the token is deleted from Windows Credential Manager first; if that fails, the account stays (with a message)
so you can try again, instead of leaving a token behind with no card to remove it.

**Same subscription as…** (on a Claude account's card in Settings → Accounts, folder or token-only): link accounts that are the
same Claude plan, for example a folder account and a token-only account made from it. Linked accounts share their usage bars and
limit marks (a limit seen on one marks all of them; *Clear limit mark* clears all), and switching account on a usage limit never
moves between them. Links can chain (A → B, C → B is one group of three). Backups carry them between accounts of the same file.

### Adding an agent

Every terminal agent Orchestra knows is ONE entry of `src/lib/agentkinds.json`, read by the interface and by the backend alike
(both refuse a file with an unknown field or value, so a typo fails at build time and in the tests, never at run time). A new
agent is a new entry; code is only needed for what the data cannot say (an adapter for its hooks, a parser for its transcripts).
The fields:

| Field | What it says |
| --- | --- |
| `id`, `name`, `aliases`, `status`, `docs` | Identity. `status: "experimental"` + `verified: "docs-only"` = built from the vendor's documentation only: it is offered **only when its program is on PATH** (or you already have an account of it) and is labelled *experimental (not verified live)*. |
| `detect`, `process` | Program names looked for on PATH and in the usual install folders; process names that mean "this agent runs in the pane". |
| `launch` | `command`, `loginArgs` (sign-in subcommand, or `null` when it signs in from inside), `isolatedArgs` (extra arguments for an account with its own folder), `resumeArgs` (`{id}` = the conversation) and `sessions` (how Orchestra learns the pane's conversation: `claude`, `agy-log` or `none`). |
| `account` | Config home: `defaultDir`, `dirPrefix` for accounts with their own folder (`ownFolders: false` = only the usual one), and the environment that points the agent at a folder (`env`, e.g. `CODEX_HOME={dir}`; `processEnv` = set only around the agent). |
| `sessionStatus` | The command that tells whether the account is signed in, its parser and timeout (`null` = no **Check sign-in status**). |
| `transcripts` | Where its sessions are written and which parser reads them (search of past sessions). |
| `mcp` | Which reader gives it a column in the **MCP view**, whether Orchestra may write it, and its per-server sign-in command. |
| `usage`, `statusline`, `autoCompact`, `consumption` | Usage bars, status-line capture, auto-compact and the Consumption screen: on only for an agent that really has them. |
| `hooks`, `capabilities`, `secondOpinion` | Kind of hooks (`claude`, `codex`, `agy-plugin`, `none`), what they give (`siMode`, `guardRules`, `receipts`) and the Second Opinion provider it can be asked through. |

Two agents are there as data only, from their documentation and **not verified live**: **GitHub Copilot CLI** (`copilot`, sign-in
with `copilot login`; only its usual folder is offered) and **Qwen Code** (`qwen`, it signs in from inside; own folders through
`QWEN_HOME`). They get an account and panes, nothing else: no entry in the agents tree (their process names are not documented, so
none is listed), no usage, hooks, MCP column or session check.

## New session

**+ Session** in the top bar (or `Ctrl+Shift+N`, *New session…* in the command palette, or *New session…* in an empty cell)
opens one dialog for any new pane. It opens in the current tab (in that cell when opened from an empty cell).

- **Where**: *This PC* or one of your saved hosts.
- **What**: here, *Claude Code*, each other agent you have an account for (Codex, opencode, Antigravity…), *Codex · your own
  login* when no Codex account is the default one, and each shell. On a host, *Claude Code*, *Codex* and *opencode* (each with
  its own login on the server, as *Open Codex here*) and *Shell (SSH)*. A choice that can't be used is greyed out and the line
  under it says why: no Claude account yet, or *remote Claude is off in Settings → Agents*.
- **Project folder**: *Choose…* opens the folder picker here; on a host it lists the server's folders over SFTP (folders Orchestra
  can't pass to the server, with quotes, `$`, `\`, `` ` `` or `!` in their path, are shown but can't be picked). Here the folder is a
  full path and must exist (it starts as the last folder used here, or the agents' folder from Settings → Agents; empty: that
  folder for an agent, your home folder for a shell or plain Codex); on a host the usual
  `~`, `~/app` or `/srv/app`. A shell's folder is optional; an SSH shell starts in the server's home folder.
- **Name**: empty means the folder's name (for a shell or a local agent, its own name), numbered (`api 2`) when a pane with that
  name is open; the title Claude gives the conversation replaces it later. A name you type stays, as if you had renamed the pane.
- **Conversation** (Claude): *new*, or **Resume one…** lists the saved conversations of that folder (the same list as the
  pane's history button) and the pane continues the one you pick. Conversations open in another pane can't be picked. Here it
  needs one account chosen by hand (automatic and tags choose the account when the pane opens). On a host, if the conversation
  is still running in a kept-alive session no pane has, the new pane reattaches to it (keep alive on; it keeps running as it
  was started, and the arguments shown apply to later restarts); one that another pane or a saved or closed tab holds is
  refused, with the tab's name, and so is the resume when the server's kept-alive sessions can't be listed.
- **Account** (Claude): here *Automatic* (the account policy), a tag, or an account. On a host the same choices as *Open Claude
  here*: the host's default, *Automatic*, tags, the accounts that can launch there (including login accounts) and **Server's own
  login**. A host that shares one account among its Claude panes, with one already open, shows that account instead. Another
  agent here asks which of its accounts.
- **Keep alive (tmux)**, **Skip permissions** and **claude arguments** on a host, starting from the host's defaults, with *Use this
  folder and these arguments as the host defaults* (see [Folder, name and arguments of one pane](#folder-name-and-arguments-of-one-pane)).
  On this PC Claude has no per-pane arguments: skipping permissions is Settings → Agents → *Bypass permissions*, for every local pane.

The dialog remembers the last place and, for each place, what you opened, the folder, the account (per kind) and keep alive, so
opening the same thing again is `Ctrl+Shift+N`, Enter. On a host its own default account and Claude folder still come first.
This memory stays on this computer: it is not in backups and not in the settings you copy as JSON. The cursor starts in the
*Name* field. Enter only opens from a text field of the dialog, never in the first moment after the dialog appears (keys you typed ahead for a terminal don't launch anything) and never
while the conversation list or the folder browser is open.

## Workspaces and the grid

Each tab at the top is a workspace: a grid of panes with its own layout.

### The window and its title bar

Orchestra has a single dark bar at the top: the sidebar header (logo, name, search, settings), the tabs, **+ Session**, MCP,
Consumption, the layout button and, at the right end, Windows' **minimize**, **maximize / restore** and **close** buttons.

- **Move** the window by dragging the bar's empty space, the logo or the name; **double-click** there to maximize or restore it.
  Tabs, buttons and fields keep working as before (a tab still drags sideways to reorder).
- Windows' own gestures still work: drag to a screen edge to snap (to the top to maximize), `Win+arrows`, `Alt+Space` for the
  window menu, `Alt+F4`, and the resize borders and corners. The Snap Layouts flyout opens with `Win+Z` (hovering the maximize button
  doesn't show it).
- **Close** does what Windows' X always did: with *When closing the window with running terminals* set to hide, it hides Orchestra
  to the tray while terminals run; otherwise it quits.
- The window buttons stay on top of dialogs and drawers. Side drawers (subagents, Second Opinion, files, session usage) open below
  the bar.
- In a narrow window the bar's buttons show their icons only (hover for their names).

**Settings → General → Use the system title bar** brings Windows' own title bar back above the top bar, as before (off by default).
It applies at once; the next start opens with it directly.

### Layouts

The grid button at the top right (also the grid's right-click menu and the command palette) picks the layout:

- **Uniform grids** (1 × 1 … 4 × 4, or any *Columns × rows*): when a new pane doesn't fit, the focused one moves to the
  **background** (still running, listed in the sidebar) and the new one takes its place.
- **1 + 2**: one big pane on the left, two stacked on the right. Closing the big one leaves one big empty slot; whatever you
  open or drop there fills it.
- **Automatic**: the grid follows the number of panes (1, 1|1, 1 + 2, 2 × 2, 3 × 2, 4 × 2, then 4 × 3 and 4 × 4) and grows
  instead of sending a pane to the background; closing a pane shrinks it again. Your splitter sizes are kept while the shape
  stays the same. Past 16 panes it behaves like a full grid. Every reshape resizes the panes, so full-screen programs redraw.

**Settings → General → New workspaces start with** sets the layout of new workspaces (2 × 2 unless you change it). Saved
workspaces, duplicates and backups keep a workspace's layout.

### Moving panes

- Drag a pane's header onto another pane to swap them, or onto an empty tile to move it there. `Alt+Shift+arrows` swaps the
  focused pane with the one next to it in that direction (in line with it; nothing happens at the edge or while a pane is
  maximized). `Alt+arrows` only moves the focus.
- **To another workspace**: right-click the pane's header → **Move to workspace** → a workspace, or **New workspace** (the palette
  has *Move the focused pane to a new workspace*). The terminal keeps running and its output stays. If that workspace's grid is
  full (and not *Automatic*), the pane arrives in its background, and nothing there is displaced.

### Jump to a pane from the command palette

`Ctrl+Shift+P` also lists the open panes of every tab under **Open panes**, each with its tab and its agent's state. Type part of
the name (or of the tab) and press Enter to go there: Orchestra switches tab and brings it out of the background if needed. The
search ignores case and accents (`senal` finds *Señal*), and the list is grouped: *Open* (accounts, hosts, shells), *Open panes*,
*Saved workspaces* and *Commands*.

### Tabs

- **Reorder** by dragging a tab sideways (Esc cancels), or move the active one with `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown`
  (inside a terminal these no longer scroll; `Shift+PageUp` / `Shift+PageDown` still do). Dragging doesn't scroll the tab bar.
- **Switch** with `Ctrl+PageUp` / `Ctrl+PageDown`, or go straight to tab N with `Ctrl+Alt+1` … `Ctrl+Alt+9`. On Windows *AltGr* is
  *Ctrl+Alt*, so this only acts when the key types its own digit: AltGr characters such as `@` or `#` still reach the terminal.
  On layouts where AltGr turns most digit keys into symbols (Spanish: 1–6), use the numeric keypad.
- **Closing** a workspace (its × or the tab's right-click *Close* / *Close the others*) asks first when an agent there is working
  (Codex and Antigravity agents count as working while they run) or waiting for an answer, with *Ask before closing a running
  pane* on, and always when it holds a kept-alive session: closing the workspace only disconnects that session, and its Claude
  keeps running on the server, and reopening the tab from the recently closed ones reattaches it (see
  [Keep it alive](#keep-it-alive-tmux)). The dialog lists what would be cut.
- **Closing a pane** works the same from every place that offers it: its ×, `Ctrl+Shift+W`, the *Close* button of a dropped or
  exited connection, and the × in the sidebar (host sessions, background panes, the agents tree). With *Ask before closing a running
  pane* on, a running pane needs a second click or press within about two seconds (the button turns into *Close?*); an exited pane
  closes at once; a kept-alive session always asks (*End on server?*). A double-click is not taken as the confirmation, and holding
  `Ctrl+Shift+W` or pressing it while a dialog is open does nothing.

### Saved tabs and recently closed tabs

The **layers** button next to the tabs lists your saved tabs and, below them, the **recently closed** ones.

- **Save** a tab (right-click → *Save workspace…*): it keeps its layout and panes, each Claude pane's **conversation**, and remote
  Claude panes **whole** (account, tag, folder on the server, name, `claude` arguments, kept alive). The tab stays **linked** to it.
- **Open** a saved tab: its panes come back and each Claude resumes its conversation (a local one if its transcript is still on
  this computer). If its tab is already open, Orchestra goes there instead. **Open a copy** (the **+** in the list) makes an unlinked
  tab with new conversations: use it for a tab you keep as a template.
- **Keep saved tabs up to date** (Settings → General, on by default; off if you already had saved tabs when you updated): a linked tab updates its saved copy by itself when you open,
  close or move panes, change the layout or the conversation; renaming the tab renames it too when that name is free. Closing a
  linked tab right after a change still saves that change into it. Off: it only changes when you overwrite it.
- **Duplicate** keeps remote panes too, with new conversations (and new kept-alive sessions).
- **Recently closed**: closing a tab keeps it here (the last 20) with its conversations and kept-alive sessions; click it to
  reopen it exactly as it was. Kept-alive sessions of a closed tab keep running on the server until you reopen it; when a tab
  drops off the list or you forget it, Orchestra names those sessions so you can end them (`tmux -L orchestra kill-session -t <name>`).
- **A pane that can't open as it was stays in the tab**, with what to do: its saved host or account is gone (**Retry** once it is
  back, **Open as a plain SSH pane**, or **Remove**), or its conversation is already open in another pane (**Go to it** or **New
  conversation here**). A remote pane whose host now points to another server comes back as a plain SSH pane.

## SSH

### Open an SSH host

- **Quick connect**: type `user@host:port` in the *Connect* box at the top of the sidebar and press Enter. The connection shows
  under **Unsaved** at the top of the SSH list, so its panes get Files, port forwarding and file drops like a saved host. It is
  never saved, exported or shown to agents, and it goes away when its last pane closes (and when Orchestra restarts). Its save
  button (or right click → *Save host…*) opens the host dialog: save it there to keep it. Remote Claude needs a saved host. Files
  and drops log in with your keys or ssh-agent, or ask you for the password in Orchestra (see *Logging in from the Files drawer*);
  port forwards need keys, ssh-agent or a saved host with its password.
- **Saved host**: press `+` next to **SSH** (*New host*), fill in the dialog (Name, Group, Host or IP, User, Port, Authentication, Tags,
  Command on connect…) and **Save**. Then click the host in the sidebar, or drag it into a free tile of the grid.
- Panes with a lot of output weigh less on the others: while output pours in, Orchestra merges a pane's output into a few updates
  per frame, and it sends the first bytes after a pause (such as the echo of what you type) at once.
- Orchestra runs the system `ssh.exe` inside the pane, so ssh-agent, `ProxyJump` and your `~/.ssh/config` apply as usual. The host
  dialog has a *Jump host (ProxyJump)* field and an optional persistent **tmux** session (after a dropped connection you pick up
  where you left off).
- **Open sessions under each host**: a saved host with panes open lists them under its row, with their state (*waiting for you*,
  *working*, *finished*, *idle*, *connecting…*, *reconnecting*, *disconnected*, *exited*, and *kept alive* for a remote Claude kept
  alive in tmux). Click one to go to it (switching tab and bringing it out of the background). Its × closes it; for a kept-alive
  session it ends it on the server, and always asks for a second click. The count with the arrow next to the host folds the list.
  `~/.ssh/config` aliases are not listed.
- **Buttons on a host row**: hover a saved host (or Tab to it) for **Claude here** (`+`, only with remote Claude on), **Shell**
  (`>_`), **Edit** and **Delete**. *Claude here* opens the host's default when a click on the row would (*Clicking a host opens
  Claude* on and an account that can launch there); otherwise it lists the choices of *Open Claude here*. Shift+click (or
  Shift+Enter) opens *Folder, name and arguments…*, and right-click lists every choice. *Delete* asks for a second click and
  is off while the host has open sessions (close them first). The same holds for *Delete* in the host's right-click menu and in
  the host dialog: a host can't be deleted while any pane of it is open in any tab, hibernated, detached and not yet opened panes
  included (a kept-alive session there could no longer be ended from Orchestra). Saved and recently closed tabs don't count; if
  they name kept-alive sessions on that host, a notice lists them when you delete it. Right-click on the other buttons
  opens the host's menu. An unsaved quick connection shows **Shell** next to its save button.
- **Hosts from ~/.ssh/config** are listed at the end, under *From ~/.ssh/config* (without a header when you have no saved
  host). Click the header to fold them, or right-click it for *Hide these hosts*; the SSH menu's *Show hosts from ~/.ssh/config*
  brings them back. While you type in the filter a folded list opens (clicking its header does nothing then), and a hidden one
  stays hidden with a line that says how many of its hosts match and a *Show* button. Import from ~/.ssh/config keeps working
  while they are hidden, and the command palette still lists them.

### Run Claude on a server (opt-in)

Off by default. It lets a saved host run Claude Code **on the server**, signed in with one of your Claude accounts, without signing
in there and without installing anything.

1. **Settings → Agents → Run Claude on SSH hosts with an account token**, and confirm (the dialog lists the risks; the full list is in
   [SECURITY.md](SECURITY.md#remote-claude-opt-in-an-account-token-on-an-ssh-host)).
2. **Make a token**: open a terminal of the account (Settings → Accounts → *Open Claude*, then exit Claude or open a plain shell with
   that account) and run `claude setup-token`. Copy the token it prints (`sk-ant-oat…`), then close that terminal: the token stays in
   its scrollback until you do.
3. **Settings → Accounts**, on that account's card: paste it in *Token for SSH hosts* and **Save**. It goes to the Windows Credential
   Manager and is never shown again; *Remove token* deletes it (removing the account does too) and turns that account's Claude
   panes into plain SSH panes, ending their kept-alive sessions on the server. If Credential Manager can't be read when Orchestra
   starts, the tokens stay as they were and a message says how many were not checked (they are checked again at the next start).
4. **The host key must already be known**: connect once to the host with a normal pane and accept its fingerprint. Remote Claude panes
   never accept an unknown key.
5. Optional: in the host dialog, **Claude folder on this host** (`~`, `~/app` or `/srv/app`; empty = `~`).
6. Right-click the host → **Open Claude here** → *Automatic* (your account policy, among the accounts with a token), a tag (its
   queue and policy, among its members with a token) or an account. Or just **click the host** (below).

**A click opens Claude.** While remote Claude is on and at least one account holds a token, a click on a saved host (or Enter
on it in the command palette, Ctrl+Shift+P) opens Claude there; **Shift+click**, **Shift+Enter** in the palette or the menu's **Connect (shell)** open the shell.
Dragging a host onto the grid still opens a shell. Turning remote Claude on also turns on Settings → Agents → *Clicking a host
opens Claude* (the confirmation says so); turn it off there to keep clicks as shells. If remote Claude was already on before this
version, the setting starts **off**, so updating never changes what a click does: turn it on there if you want it. Which
account a click uses is the host's **Claude accounts** choice in its dialog: *Automatic* (default: the account policy), a tag or
one account. *Open Claude here* lists that choice first (*Host default (…)*). With the *Manual* policy and *Automatic* as the host's
choice, a click shows the list of accounts instead. A host whose key is not known yet fails in `ssh` with nothing sent: Shift+click
to connect once and accept the key.

**Codex and opencode on a server.** Right-click a saved host → *Open Claude here* (or *…, kept alive*) → **Open Codex here** or
**Open opencode here**, or choose it as **What** in the [New session](#new-session) dialog (folder, name, keep alive and the agent's own
flags, such as `--model=gpt-5`). They run with **their own login on the server**: sign in there once (`codex login`, or
`opencode auth login` / `/connect`), in the pane or a shell; Orchestra sends no account or token. Orchestra learns which
conversation a pane started from the server a few seconds after you send a message, and resumes it on reconnect, restart,
hibernation and when a saved or closed tab reopens. `/exit` or **+** (new conversation) starts a new one. Two panes in the same
folder that start conversations close together may swap them. On a host whose login is typed (no saved password or key) Orchestra
can't look at the server by itself, so those panes start new conversations. They have no account chip, tags, quota, rotation,
automatic hibernation or conversation picker, and never get Claude's agent variables.

**An account signed in on the server itself.** Instead of a token, an account can use **its own Claude login on a server**. In
the host dialog, under **Accounts signed in on this server**, tick it (any Claude account: one with a folder here, or one added
with **Add account → Claude → SSH hosts only** and no token). Then open Claude there with that account: the first pane shows
Claude's own first-run steps and **Select login method**; sign in once, in that pane. Claude keeps that login in
`~/.orchestra/claude-accounts/<id>` **on that server** and renews it there, so unlike a token its credentials stay on the
server's disk: only tick it on servers you trust. Conversations are shared with every account on that server (switching or
rotating between a token and a login keeps the same conversation). The account menus mark it *own login on this server*.
*Automatic*, tags and the rotation on a usage limit pick it on that host only once Orchestra has seen it working there (it
needs *Claude status*: the dialog says *seen working*); choosing it by hand always works. **Sign out on this server** (two
clicks, next to the ticked account) ends its kept-alive sessions there, signs it out (`claude auth logout`) and deletes its
folder (the conversations stay); removing the account from Orchestra does the same on every host that ticks it. Unticking it
only stops using it: its open panes use the account's token from their next launch (or don't start without one), and the
login stays on the server: sign it out first if you want it gone. If a host loses the tick some other way (*Sign out*, a restore,
a new address), the panes that ran with it don't fall back to the token: they don't start and say why; tick it again, or pick
the account again in the pane's account menu to use its token. Backups never carry the tick, except the encrypted
backup's *Also restore trust settings*, which lists it.

**An account that is only a token.** If the Claude account is signed in somewhere else (another computer, the server) and you
don't want a folder for it here, use **Add account → Claude → SSH hosts only**: give it a name and paste the token made
with `claude setup-token`. No folder is created, no terminal opens and nothing of it runs on this computer. It shows up only in
*Open Claude here* (marked *token only*) and in Settings → Accounts under *SSH hosts only*, where you can rename it,
change its color, replace its token or remove it (removing it deletes its token: the token is all it is). It is never offered for
local terminals, *Claude · auto* or switching account on a usage limit of a local terminal, and has no usage bars in the sidebar. It can be in an
account tag: on an SSH host the tag uses it, a local terminal opened with that tag never does.
With the setting off it stays saved but nothing can use it. A plain backup brings its name and color but not its token (an
encrypted backup can bring it too, with its own token options at export and import). Otherwise paste the token again on the other computer (its card says *no token on this computer*). *Automatic* keeps its own rotation, separate
from *Claude · auto*; a token-only account only has usage data once one of its panes reported it (hosts with *Claude status*;
the last report is kept across restarts), so under *Most free* or *Soonest reset* an account without data comes after the ones
with data. Removing it turns its Claude
panes into plain SSH panes and ends their kept-alive sessions on the server; it doesn't revoke the token (do that in your Claude
account if it leaked).

What happens: the pane runs `ssh` to the host with a command that finds `claude` (also in `~/.local/bin` and under nvm), goes to the
folder, turns the echo off and asks for the token; Orchestra types it once and Claude starts with it. If `claude` is missing, the
folder doesn't exist or no token arrives, the pane says so in one line and nothing is sent.

- **Restart and reopening Orchestra** resume the same conversation on the server (`claude --resume`); with *Resume Claude
  conversations on restart* off, or after you quit Claude with `/exit`, a new one starts.
- **Switch the account** with the account chip in the pane's header (accounts that hold a token, with their limit marks): the pane
  is relaunched on the host with the other account's token and **the same conversation** (it lives on the server, so any account
  can resume it). A kept-alive pane gets a new tmux session with the new account; it counts as switched once that session says
  it started with it. If the old session can't be ended on the server, nothing new starts and the pane stays on its old account
  (a detached or stopped kept-alive pane too), and Orchestra says so; a switch that moved only some panes names the others. If
  Claude is working, still writing or you have unsent text, a strip names the panes and asks first. A pane opened with a tag also has **Next account in tag**.
- **One account per host (optional).** In the host dialog, *All Claude panes on this host share one account*: a new Claude pane
  there takes the account of one already open, and switching one (by hand or on a usage limit) moves all of them, each with its
  own conversation. Off by default; it is a setting of this computer (backups and *Export hosts* don't carry it).
- **Switch account on usage limit** works here too, with its own switch: Settings → Agents → *Also switch account on usage limit
  for Claude on SSH hosts* (asks before turning on; needs *Switch account on usage limit* on). It needs *Claude status* on the
  host (Claude says when it is idle) and moves only among the accounts you gave that host: the pane's tag, else the host's
  *Claude accounts* (a tag; a single account never rotates; *Automatic* = every account with a token). On a host whose panes
  share one account it picks only an account every one of those panes allows (their tags, or the host's default); if there is
  none, nothing moves and it says so. If you turn the rotation off (or change a tag or the host) while a switch is being
  prepared, it stops; a pane where you send a new prompt meanwhile is left as it is. Kept-alive panes rotate
  too when Orchestra's status line is installed on the server: after you send a prompt, Claude works and stops, and its status
  line says a usage window is at 99 % or more, Orchestra reads the session's screen on the server and switches only if the
  usage-limit notice is there. A kept-alive pane (or, on a shared host, any kept-alive mate) is relaunched only while it is
  attached and idle; a detached one stops the rotation.
- **Auto-reconnect** only reconnects these panes when the connection is lost (exit code 255).
- **Limits**: the sidebar doesn't show what a remote Claude is doing (the agent scan only sees local processes) and its usage isn't
  captured from the server; the account's usage bars still come from your local sign-in of that account. Saved and duplicated
  workspaces and backups bring these panes back as plain SSH panes. Closing the pane ends the remote Claude.

#### Folder, name and arguments of one pane

Right-click the host → **Open Claude here** → **Folder, name and arguments…** (also under *kept alive*), or Shift+click its
**Claude here** button. It opens the [New session](#new-session) dialog with that host and Claude already chosen. For Claude on a
host it asks for:

- **Account**: the host default, *Automatic*, a tag, an account, or **Server's own login** (below).
- **Folder on the server** (`~`, `~/app`, `/srv/app`), starting from the host's.
- **Name** (optional): the pane shows `<name> @ <host>`. Claude's `/rename` changes it later.
- **Keep alive (tmux)**.
- **Skip permissions** (adds `--dangerously-skip-permissions`) and **claude arguments**: flags only, each value after `=`
  (`--model=opus --effort=high`). Orchestra manages `--resume`, `--session-id`, `--continue`, `--print` and similar, so they are
  refused, and so is a bare word (it would be a `claude` subcommand or a prompt).
- **Use this folder and these arguments as the host defaults** saves them in the host.

The pane keeps its folder and arguments for every relaunch: restart, reconnection, account switch, rotation and reopening
Orchestra. A plain click and the other menu entries use the host's defaults with no dialog. The host dialog has those defaults:
**Claude folder on this host**, **Skip permissions by default** and **Default claude arguments** (set on this computer only:
backups and *Export hosts* don't carry the arguments).

**Server's own login.** If `claude` is already signed in on the server, choose **Server's own login** (in *Open Claude here*, the
dialog, the host's *Claude accounts* default or the pane's account chip). No token is sent; the pane is still resumed, kept alive
and restored like the others. It has no usage bars in Orchestra and switching account on a usage limit never picks it.

**Following the conversation.** With *Claude status* on for the host, the pane follows `/clear`, `/resume` and `/rename`: after a
reconnection or a restart it resumes the conversation you were in (in its folder) and shows its name.

**Restart with a new conversation.** The **+** button in the header of a Claude pane (local or on a server) closes Claude and
starts a new conversation in the same place, with the same account, folder and arguments; a kept-alive pane gets a new tmux
session (the old one is ended). If Claude is working, or a server pane can't say (no *Claude status*), it asks for a second click.

**Agent variables on servers.** Settings → Agents → **Send the agent variables to Claude on SSH hosts** (off by default) sends the
variables of Settings → Agents and of the pane's account to the remote Claude, in the same hidden exchange as the token (never on a
command line or in a file). Names that would change the shell or the launch (`PATH`, `LD_*`, the token variable…) are never sent,
and next to an account token neither are `ANTHROPIC_API_KEY` or `ANTHROPIC_AUTH_TOKEN`. Values must be printable ASCII and short (a
line of at most 1000 bytes). A kept-alive session takes them when it is created.

#### Keep it alive (tmux)

*Open Claude here, kept alive (tmux)* runs Claude inside a tmux session on the server (tmux 3.2 or later must be installed there).
It survives a dropped connection or closing Orchestra; when the pane opens again (or reconnects) it reattaches to the same Claude
instead of starting another one. The pane shows a *kept alive* chip.

- **Closing the pane ends it** on the server, so every way of closing it asks for a second click or press: the pane's ×,
  Ctrl+Shift+W, the *Close* button of a dropped or exited connection, the × in the sidebar (host sessions, background panes, the
  agents tree) and *End session* of a detached one, also with *Ask before closing* off. If the server does not confirm the session
  is gone, a notice says so. Closing Orchestra or losing the
  connection does not. If something fails inside the session (no `claude`, a bad folder), its message stays on screen for 8 s, then
  the session ends.
- If the session was started with another account than the pane's (for example you changed the pane's account while it was kept
  alive), the pane shows the real one and a strip with **Relaunch with <account>**: that ends the session and starts a new one with
  your account, resuming the conversation if its transcript is on the server.
- **Sessions that could not be ended.** When Orchestra ends a kept-alive session (closing its pane, a new conversation, removing
  its account) and the server can't be reached or tmux can't confirm it, the pane still closes or moves on, and the session is
  listed at the top of that host's **Kept-alive sessions…** under *Could not be ended*, with **End again** and **Forget** (which
  only stops listing it). It stays listed, also after restarting Orchestra, until an end succeeds or says it is gone; it is never
  offered for **Reattach**.
- Leftover sessions (a tab closed or replaced by a backup restore, a pane on another computer, or an end that failed): right-click
  the host → **Kept-alive sessions…** lists Orchestra's sessions on that server with the pane that shows each one (**Show**), and
  for the others **Reattach** (a new kept-alive pane on that session, with the account a new pane there gets; a running session
  is reattached without sending anything) or **End** (it asks twice, and says so when someone is attached to it). A session a
  saved or closed tab names says so (**Open the tab**) and can't be ended from here. By hand:
  `tmux -L orchestra ls` on the server, then `tmux -L orchestra kill-session -t <name>`. Orchestra uses its own tmux server
  (`-L orchestra`), separate from yours.
- **The mouse wheel** scrolls the session's history (50 000 lines) instead of reaching Claude as arrow keys. Selecting with the mouse
  is tmux's there; hold Shift to select in the pane as usual.
- Changing the pane's arguments or the agent variables applies when a new session is created (*Restart with a new conversation*,
  an account switch, or after the session ended): reattaching keeps the running Claude as it is.
- **Detach** (the moon button in the header) lets go of the session without ending it: Claude keeps working on the server and the
  pane shows *Detached* with **Reattach** and **End session**. A detached pane stays detached when Orchestra reopens.
- **Make it live** (the anchor button on a Claude pane on a server that is not kept alive): Claude is closed and the same
  conversation continues inside a new tmux session, so it keeps running when you close Orchestra. It asks for a second click
  while Claude may be working (that turn is cut). Orchestra checks first that the server has tmux 3.2 or later; if the first
  launch fails anyway, the pane goes back to a plain one. A hibernated pane offers **Resume kept alive** for the same thing.

#### Other conversations of the folder

The clock button in the header of a Claude pane (local, or on a server) lists the conversations saved for the pane's folder, newest
first: the name `/rename` gave it, Claude's summary or the first prompt, and the date. Type to filter. **Open here** continues that
conversation in this pane (it asks first while Claude may be working: that turn is cut); **New pane** opens it next to it with the
same account, folder and arguments (and kept alive if this one is). A conversation another pane has open is marked and can't be
opened twice. On a server the list comes from one extra SSH connection with no terminal, reading `~/.claude/projects` there.

#### Pane names

A Claude pane is named after its folder (`api`, or `api @ server` on a host) until Claude names the conversation: then it takes
that name (Claude's terminal title, without the status glyph). Double-click a pane's title to give it your own name (any pane,
not only Claude); an empty name goes back to the automatic one. On a server, a `/rename` inside Claude still renames the pane.

#### Hibernate a Claude pane

The moon button in the header of a Claude pane (local or on a server, not kept alive) closes Claude and keeps the conversation:
the pane shows *Hibernated* with **Resume**, which continues the same conversation (also with *Resume Claude conversations on
restart* off). Settings → Agents → **Hibernate idle Claude panes** (off by default: 5 minutes to 2 hours) does it by itself for
panes with no output and no typing for that long, in every tab. It only hibernates a pane Claude itself reports as idle: never
while it works or waits for your answer, never with unsent text in the prompt, never a kept-alive pane, and on a server only with
*Claude status* on (otherwise Orchestra can't tell). Hibernating closes everything the pane runs, so a build or a dev server
Claude started there ends too. The automatic one closes a local pane only after two readings of its processes, at least 20 s
apart, show they did almost no work in between (and one taken just now shows little CPU); with no such evidence (it could not
measure, or it is the first look) it waits for a later pass. **Never hibernate local panes with busy child processes** (shown
when hibernation is on, off by default) also keeps a local pane awake while anything started in it after Claude is still running,
such as a dev server waiting for requests, even with no CPU use (Claude's own MCP servers don't count).
If **Resume** can't start the pane (for example its account has no token), the pane says why in red and stays hibernated, so you
can fix it and try again. Hibernating a pane that is still starting stops that start: nothing is launched behind its back.

### Save a password or a key passphrase in the vault

1. In the host dialog, set **Authentication** to *Password (saved securely)*, or to *Private key file* and fill the optional
   passphrase.
2. Type the secret once and **Save**. The host shows *Saved in Windows Credential Manager*. It is never shown again and never
   written to the settings file; Orchestra passes it to `ssh` without typing it into the terminal.
3. To remove it, use **Clear saved secret** and save.

**Changing where a host points.** A saved secret, the agent access and *Claude status* were granted to one server. If you change
the host's **address, user, port, jump host or authentication method**, the dialog says so and, when you save, Orchestra forgets
the saved password or passphrase (it is deleted from Credential Manager), sets **Agent access** to *None*, turns **Claude status**
off and turns its remote Claude panes into plain SSH panes; a message lists it. Type the secret again and choose the access again for
the new address (you can do it in the same edit). Changing only the **key file** forgets just the key passphrase. Renaming the host,
its folder, tags, color or notes keeps everything.

You can also reuse a passphrase saved for another key (*Use the passphrase saved for «name»*). Settings → SSH keys lists the keys in
`~/.ssh` (*passphrase saved* tag, *Forget saved passphrase*), generates an ed25519 key (*Generate a new key*) and installs a public
key on a server (*Install on server…*).

**First connection to a host with a saved secret.** Because the helper cannot answer ssh's "trust this server?" question, Orchestra
asks first. With the default policy, **Confirm new host keys**, a dialog shows the server's fingerprints; check them against a
trusted source and press **Trust and connect**. The alternative, **Trust on first use**, accepts an unknown key silently the first
time (a *changed* key is always rejected). Choose the policy in Settings → SSH keys (*Host key verification*) or per host in the
dialog (*Host key check*). Hosts without a saved secret behave as ever: ssh asks you in the terminal.

### Host folders

The host dialog's *Group* is the host's folder; `/` nests folders (`Work/Prod/EU`). The sidebar shows them as a tree you can fold,
with the number of hosts inside each one (subfolders included). Drag hosts between folders, or use right click → *Move to*. Drag
a folder (or Alt+↑/↓) to reorder it among its siblings; it moves with everything inside. To move a folder into another one,
rename it with the new path (F2, or right click → *Rename folder*: `Prod` → `Work/Prod`). Right click a folder for *New
subfolder*; *Delete folder* moves its hosts and subfolders up one level (hosts are never deleted).

### Import hosts

The sort button in the **SSH** section header (*Sort, folders, import / export*) has:

- **Import from ~/.ssh/config…**: a list of the hosts in your config with a checkbox each (hosts you already saved start unticked)
  and the folder to put them in (*Imported* by default; empty = no folder). Values are read the way ssh resolves them: `Include`
  files are followed and `Host *` fills in what a host doesn't set. A host reached through a `ProxyCommand` keeps its alias as the
  address, so ssh keeps using your config for it; an `IdentityFile` is used only if that key exists on this computer. `Match`
  blocks are not applied. Right click on the sidebar → *Import from ~/.ssh/config…* opens the same dialog.
- **Import hosts from a file…**: a `.json` exported by *Export hosts*, or a server list from Whip (`whip-ssh-servers`) or
  Agentrium (`agentrium-ssh-servers`). New hosts are ticked; a row whose folder and name match a host you already have is offered
  as an *update*, unticked: it changes only that host's address, login and notes (a new address drops its saved password and agent
  access). Rows that bring a remote command, tmux or a jump host are marked. The dialog lists the rows it could not import and
  why. No secret, agent access or Claude setting is ever imported.
- **Export hosts (JSON, no secrets)** copies your saved hosts to the clipboard.

### Auto-reconnect and latency settings

Both live in Settings → SSH keys and are **on by default**.

- **Auto-reconnect** (*Reconnect dropped SSH sessions*): when an established session drops, the pane shows *Connection lost —
  reconnecting in N s* with **Reconnect now** and **Cancel**. Options: *Maximum attempts* (0 = no limit), *First delay*, *Backoff
  factor*, *Longest delay*, *Minimum uptime*, *Exit codes that reconnect* (*Any non-zero* or *Only 255*) and *Flash the header when it
  reconnects*. It never retries after a clean exit, a wrong password, an unknown host key or a user action such as closing the pane.
- **Latency badge** (*Show latency in SSH panes*): a badge in the pane header (`● 42 ms`) with the TCP connect time to the host's SSH
  port, green / amber / red. Hover for last, min, avg, max and loss. Options: *Measure every*, *Probe timeout*, *Amber from*, *Red
  above*, *Samples kept*, *Failures before red*, *Show the unit*. It opens and closes a connection without sending data, and hosts
  reached through a jump host are not measured.

### Country flags

Each SSH host in the sidebar (saved hosts, unsaved quick connections and the *From ~/.ssh/config* list) shows the **flag of the country** its address is in,
next to the name. Hover the flag for the country, the network that owns the address (`AS13335 · Cloudflare, Inc.`) and the address
itself. Flags appear a moment after the list, as the lookups finish.

- The host name (or the `HostName` its `~/.ssh/config` entry gives it) is resolved with the **system resolver**, as `ssh` does when it
  connects, so your DNS server sees the name. The address is then looked up **on this PC** in the DB-IP Lite database that ships with
  Orchestra: no address is sent to any geolocation service.
- Private addresses (LAN), Tailscale (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`), this computer (`127.0.0.1`, `::1`) and link-local
  ones show a small **network mark** instead, with the kind of address in its tooltip.
- To know where a host really goes, Orchestra asks `ssh` itself (`ssh -G`, which reads your config and never connects).
- Nothing is shown, and **nothing is resolved**, for hosts reached through a jump host (`ProxyJump` / `ProxyCommand`, including
  wildcard blocks such as `Host *.corp` in `~/.ssh/config`), for hosts `ssh -G` can't answer for, for **every** host while your ssh
  config (or a file it includes) has a `Match exec` line or `CanonicalizeHostname`, or an `Include` Orchestra can't follow safely,
  and for local names that would be broadcast on your network (single-label names, `.local`, `.lan`, `.home.arpa`,
  `.internal`, `.localdomain`). Names that don't resolve and addresses the database doesn't know show nothing too.
- With several addresses, the first one the resolver returns is used (the one `ssh` tries first; `AddressFamily inet` / `inet6`
  is respected). Results are kept for a day. A name that doesn't resolve is tried again after 15 minutes, then 1 hour, 6 hours and
  once a day; editing the host, or your ssh config files, checks it again at once. Only the rows on screen are looked up: nothing while the sidebar is hidden, the SSH section is hidden or
  folded, or the setting is off, and nothing for hosts in a folded folder or hidden by the filter (nor for the *From
  ~/.ssh/config* hosts while that list is folded or hidden).
- Turn it off in Settings → SSH keys → *Host list* → **Show country flags for SSH hosts**. The hint there says which month the
  database is from. Country data: [IP Geolocation by DB-IP](https://db-ip.com)
  ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)).

### Server metrics in the status bar

In the host dialog, tick **Show server metrics in the status bar and pane footers**. Then, while a pane of that host is open, the status bar shows the
*server's* CPU, RAM, disk, network and uptime instead of your computer's (marked with `ssh` and the server name). Caveats:

- It opens a **second, small SSH connection** to the server (shared by all panes of that host). It counts toward `fail2ban` and
  `MaxSessions` limits and uses the same saved credentials.
- **Linux servers only.** Other systems show *Remote metrics need a Linux server.*
- **The host key must already be trusted.** The monitor never accepts a new key; if the host is not in `known_hosts` you see *host key
  not trusted yet. Connect with a normal pane first.* Open a normal pane to that host once.
- Logins that need an interactive answer (2FA, keyboard-interactive) are reported once as *needs interactive login* and not retried.
- Off by default and per host. The reading interval is *Server metrics interval* in Settings → General → Status bar (2–10 s).

![Status bar of an SSH tab with the server's metrics](screenshots/statusbar-ssh.png)

When it cannot read the server, the bar shows `n/a` and a tooltip with the reason:

![Server metrics unavailable](screenshots/statusbar-remote-unavailable.png)

### Machine load in each pane

Settings → General → **Show machine load in each pane** (off by default) adds a thin line under every pane with the CPU, RAM and, when
there is a GPU, GPU and VRAM of the machine the pane runs on, so you can watch several servers at once:

- **Local panes** (terminals, agents) show this computer.
- **SSH panes** show the server when its host has **Show server metrics in the status bar and pane footers** on, through the same small connection
  as the status bar (never a second one). Other SSH panes show a hint instead: *Server load off for this host*, or, for
  `~/.ssh/config` hosts and quick connections, a note to save the host first. They never show your computer's numbers.
- Each machine is read once however many panes show it. For the footers, a server is read only while one of its panes is on screen
  (plus a minute after, so switching tabs does not reconnect); with the status bar on, its own rule also applies (any open pane of
  the host). While the window is hidden the footers stop reading; the server connection is released after a minute hidden.
- If the server cannot be read, the line says *Server load unavailable*; hover it for the reason (the same as in the status bar).
  A host that failed is not tried again on every tab switch: close all its panes and open one to retry.
- The intervals are the status bar's (*Interval* and *Server metrics interval*); with the bar off they appear under this setting.

### Claude status from an SSH host

When you run Claude Code inside an SSH pane, Orchestra can show it under **ACTIVE AGENTS** like a local agent. In the host dialog
tick **Show Claude status from this host** (off by default, per saved host; `~/.ssh/config` aliases and quick connects have no
setting). From then on, in that host's SSH panes:

- **Status, with nothing installed.** Claude Code asks the terminal whether it understands its status messages (OSC 7501);
  Orchestra answers, and Claude then reports *working*, *needs permission* (with what it asks), *idle*, and a short title. The row
  appears when Claude starts and goes away when it exits or the connection closes. Notifications, sounds and *Agents that need you*
  work as for local agents. Auto-compact, resume on restart and the Super Intelligence mode never act on remote agents.
- **More with the status line (optional, explicit).** Below the setting, **Check the Claude status line on the server…** reads
  the server's `~/.claude/settings.json` and offers ONE change, showing the exact entry it will write:
  - *Install* when there is no status line (or *Update* an older Orchestra one). The entry is a small POSIX `sh` + `awk` command (no
    `jq`; needs `sh`, `awk` and `base64`, so Linux servers): it draws a short line inside Claude (model, context, cost, branch,
    effort, 5 h usage) and sends the data Claude gives its status line to the terminal, privately (OSC 7502, not painted).
  - *Wrap and install* when you already have a status line. Orchestra never replaces it: your command keeps drawing the line and
    Orchestra's part only sends the data. *Remove* later puts your entry back exactly as it was.
  - *Remove* when Orchestra's is installed.

  The rest of `settings.json` is kept (rewritten as formatted JSON: very large integers or `1.0`-style numbers may change form). The write only happens if the file is still what you were shown; a symlinked
  `settings.json` (dotfiles managers) is never replaced. The entry applies to every Claude Code session of that user on the server,
  including ones you start from other terminals (they just get the short line; outside Orchestra the private data is ignored).

  With it the agent shows its **model, context %, session cost and git branch**, and its card (hover the row) reads the end of the
  session transcript over SSH: **task, todos, current tool and last prompt**. Each card read is a short SSH connection (at most one
  every 15 s per pane, only while the card is open; a host-key or login failure stops them until you save the host again). Token
  totals and subagents are not shown for remote agents.
- **Usage (5 h / 7 d).** If the pane runs with an Orchestra Claude account (its environment names it), the status line's
  `rate_limits` update that account's bars, in memory (newest wins against the local data). A pane without an account shows the
  status but records no usage.

Limits: Claude's config folder on the server must be `~/.claude` (another `CLAUDE_CONFIG_DIR` is not read or written). Inside
**tmux** the status probe is not answered (tmux does not pass it), so the row says *running* and only the status line's data
arrives, and only if tmux has `set -g allow-passthrough on` (tmux 3.3+); Orchestra does not change your tmux options. Over a
nested `ssh` or `docker exec` the status may come from another machine than the host; the card then finds no transcript and shows
what the status said.

### Files (SFTP)

The folder button in an SSH pane header opens the **Files** drawer for that host (hosts added to Orchestra; panes opened straight
from `~/.ssh/config` do not have it). It uses SFTP over the same `ssh.exe`, keys, vault secret and jump host as the pane.

- Browse, go up, type a path, filter by name, show hidden files, refresh.
- **Upload…** or drop files from Explorer onto the drawer; download a file to your Downloads folder (*Show in folder* afterwards).
- New folder, rename and delete (asks first, naming the folder and host it deletes from; it only ever deletes there, and these
  buttons wait while a folder is loading). Transfers show progress and can be cancelled.
- Everything you start in the drawer (delete, rename, new folder, an upload and its *already exists* questions, a download, the
  editor) acts on the folder and server it was started on. If you move to another folder (even away and back) before it runs,
  it is dropped and nothing changes on the server (an upload waiting on its questions, or a delete, rename or new folder you
  confirm, says so). If the host is edited to point to another server while the drawer is open, the drawer says so and changes
  nothing until you refresh or open a folder (which lists the new server); it does not reload by itself. While a folder is
  loading, actions wait (a notice says so). *Paste path into the pane* only types when the pane is connected to the server
  listed.
- A transfer runs, and *Retry* works, only while its host still points to the server it was started for. After the host's
  address, port, user, key or jump host changes, it fails with *the host now points to another server* and Retry is disabled:
  start it again from the drawer (which lists the new server and asks about existing files there).
- **Double-click** (or **Enter**) enters a folder and opens a file of up to 2 MB in the editor below; a bigger file is
  downloaded. The download button in the selection bar still downloads any file.
- **Edit** (the text-file button in the selection bar, one file selected) opens a UTF-8 text file of up to 2 MB in a simple
  editor: a dot in the header marks unsaved changes, **Ctrl+S** or *Save* writes it, *Cancel* or **Esc** closes it (asking first if
  there are unsaved changes). Binary files, files that are not UTF-8 and bigger files are refused, with a *Download instead*
  button. Details:
  - If someone changed (or deleted) the file on the server after you opened it, saving stops and asks: *Overwrite* (or *Save
    anyway* for a deleted file) or *Keep editing*. The check compares the content, not the date.
  - Saving is atomic when the server allows it (OpenSSH does): the new content goes to a temporary file in the same folder, gets
    the original permissions and replaces the file in one step, so a dropped connection does not leave a half-written file. The
    replaced file is a new file on disk: hard links to the old one, a Docker bind mount of that single file, ACLs and extended
    attributes do not follow it. When the atomic route would change the file in other ways (the folder does not let you create
    files, the file belongs to another user or a new copy can't get its permissions, the server lacks
    `posix-rename@openssh.com`), it can only be written in place, which keeps owner, permissions and hard links but is not
    atomic: a connection dropped mid-save can leave the file cut short. Orchestra never does that silently: before the first such
    save on each server it asks (*Save in place* or *Keep editing*; nothing is written until you choose), and remembers your
    answer for that server until Orchestra restarts. The status then says *Saved in place (not atomic)*. With Settings → SSH
    keys → *Atomic saves only* on, such a save is refused and your text stays in the editor. Other failures (disk full, quota)
    stop the save and leave the file as it was.
  - If the host is edited to point to another server while a file is open, saving is refused (copy your text before closing).
  - The conflict check and the save are two steps: a change made on the server in the instant between them is not detected.
  - Saving through a symlink writes to the file it points to; the link stays a link. If the file itself was replaced by a symlink
    after you opened it, saving reports a change on the server first.
  - Line endings (LF or CRLF) and a UTF-8 BOM are kept. A file that mixes line endings is saved with LF, and the editor says so.

**Logging in from the Files drawer.** When the Files drawer, a transfer, the editor, files dropped on a pane, a pasted image or *Show
Claude status from this host* need a password, a key passphrase or a 2FA code that is not saved, Orchestra asks in a dialog:

- The title names the host; the box shows exactly what ssh or the server asks. Text marked *The server asks* is the server's own
  words: answer only what you would type in a terminal for that server.
- Type the answer and press **Log in**. A wrong answer asks again (*That was not accepted*). A code (2FA, OTP) shows as you type;
  **Show** reveals a password. **Cancel** or **Esc** stops that connection at once: nothing more is sent (answers you already
  gave, such as the password before a 2FA code, were). Other transfers already waiting for that server stop too, for a minute;
  anything new you start there (opening the drawer, an upload, a drop, a paste, *Retry*) asks again.
- If something else had the keyboard (a terminal, the editor, a filter box), the dialog does not take it: click the field.
- **Save password in the vault** (only for a host whose login is *Password* and has none saved yet): the password is saved once the
  login works, as if you had typed it in the host dialog. Codes are never saved.
- If a saved password stopped working, the dialog says so and asks for the current one; change the saved one in the host dialog.
- Hosts reached through a jump host (yours, or a `ProxyJump` / `ProxyCommand` in `~/.ssh/config`) and an `ssh.exe` older than 8.5
  cannot ask here: save the password in the host dialog, or connect with a normal pane. Questions only a terminal can answer (a
  security key PIN, changing an expired password) end with a message that sends you to a terminal. Server metrics, port forwards
  and agents never open this dialog.
- An unknown server key is never accepted here: *Open a terminal* and ssh (or Orchestra's fingerprint check) asks you there. A
  server whose key **changed** is refused with a warning.
- **1Password and other agent keys:** set the host's key file to the key's `.pub` (for example the one 1Password exports). ssh then
  offers only that key from the agent, in panes and in every background call, instead of every key the agent holds.

### Agents: files and long jobs on a host

Agents connected to Orchestra's MCP server can also move files and run long commands on hosts whose agent access is **ask** or
**full** (at **ask** you approve each upload, download, job start and job stop in a dialog that shows both paths and the size, or
the exact command):

- `upload_file` / `download_file`: one file at a time over SFTP, up to 2 GiB, with its SHA-256 (checked against the host's
  `sha256sum`). Use them to send a build, a repo bundle or a tarball, or to fetch a big log, instead of pasting it through
  `run_command` (16 KB command, 64 KB output). Big transfers keep going in the background; the agent polls `transfer_status`.
- `job_start` for anything longer than about a minute (builds, test suites, backups): it starts the command detached on the host
  and returns at once; `job_status`, `job_tail` (reads the log bit by bit) and `job_stop` follow it. Jobs keep running if the
  connection drops or Orchestra closes; their logs stay in `~/.orchestra-jobs/<id>/out.log` on the host and are deleted 7 days
  after they finish. `job_list` with a host shows every job there.
- On this PC agents may only read or write files inside the non-system disks and your Desktop, Documents and Downloads, and never
  in AppData, Orchestra's data, `.ssh`, `.claude*` or other credential folders. To change the folders, the size limit or the jobs
  folder, create `%APPDATA%\dev.orchestra.app\mcp\host-ops.json`, for example
  `{"localRoots": ["E:\work"], "maxTransferBytes": 5368709120, "jobsDir": "~/.orchestra-jobs", "jobRetentionDays": 14}`.
  Every transfer and job is in the MCP audit log (Settings → MCP). Details: [SECURITY.md](SECURITY.md).

### Port forwarding

When a program in an SSH pane starts listening on a port (for example a dev server printing `http://localhost:3000`), a notice
offers **Forward**, **Open in browser** or **Ignore**. Forwarding starts an SSH tunnel to `127.0.0.1:<port>` on your PC (another
local port if that one is busy). The ports chip in the pane header lists the tunnels: open in browser, copy the URL, **keep** it
(start it every time you connect to that host) or stop it. A tunnel that drops reconnects on its own and keeps its local port
if that port is still free; if another program took it meanwhile, the tunnel gets another free local port and the chip shows the new
one, so an open browser tab on the old URL stops working.

### When an SSH connection drops

The pane is veiled with its state: reconnecting (attempt N, with the countdown), or *gave up* with the cause (login rejected, host
key, network unreachable, refused, timeout…) and **Restart** / **Close**. When it comes back, a separator line in the terminal says
when it reconnected and how long it was down.

## Sidebar layout

Settings → General → **Sidebar sections** lists the sidebar's sections in their order: tick to show, arrows to reorder.

- **Active agents** only appears while an agent runs, and **Background** only while a pane is parked. Background can be moved but
  not hidden: it is the only list of parked panes.
- **Quota at the bottom** pins a compact box under the sections: one line per Claude account with usage data (folder accounts and
  SSH-only ones; accounts linked as the same subscription share a line), with its 5 h and 7 d bars and percentages. Hover a line
  for the reset times and any model limits; click it to open Settings → Accounts. The refresh button is the Accounts section's one.
  The box stays hidden until some account has usage data (see [Usage bars](#usage-bars)).
- **Presets**: *Servers + quota* shows only the SSH hosts with the quota box below them; *Default* brings back the usual sidebar.
  Neither changes what is collapsed.

Right-click a section header for *Collapse* / *Expand*, *Move up* / *Move down*, *Hide section* and *Sidebar layout…*. Right-click an
empty part of the sidebar for *Show hidden sections* and *Sidebar layout…*. When hidden sections leave nothing to show, the sidebar
shows the same two as buttons. Which sections are collapsed is remembered across restarts; while you type in the filter, collapsed sections open so no
match is hidden (hidden sections stay hidden).

What hiding a section takes away, and where it still is:

- **Accounts**: the account rows, *Claude · auto*, the tag launchers and the usage bars. Accounts still open from the command palette
  (Ctrl+Shift+P) and from the chips of an empty pane; Settings → Accounts manages them; the quota box can show their usage.
- **SSH hosts**: the host rows with their menu (edit, files, port forwarding, kept-alive sessions, *Open Claude here*), folders,
  open sessions and the *Connect* box. Hosts still open from the command palette; *New SSH host* is in the palette and in the
  sidebar's right-click menu.
- **Local terminals**: the shell list. Shells still open from the command palette and from an empty pane.
- **Active agents**: the agent tree. Agents waiting for you still show in *Needs attention* at the top.

The layout is a normal setting: *Reset section* in Settings → General restores it (keeping what is collapsed), and it travels in
backups with the other settings.

## Status bar

Settings → General → **Status bar**: *Show status bar*, the list of **Items** (tick to show, arrows to reorder), *Update every* (1–10 s)
and a live *Preview*. Items: Hostname, CPU, RAM, GPU usage, VRAM, Disk R/W, Network down / up, Uptime, Agents, Claude usage, and the *context* items
Focused pane, Target (user@host:port), Git branch, SSH latency, Agent account and Agent state. On narrow windows the items on the right
are dropped first. Right-click the bar for **Hide status bar** and **Status bar settings…**.

### GPU usage and VRAM

**VRAM** (on by default) shows the dedicated memory in use on the main graphics card and its share of the total; **GPU usage** (off by
default, tick it in the list or in the right-click menu) shows the load of the busiest engine, the figure Task Manager shows. The VRAM
tooltip lists the programs using the most. Both read Windows' own GPU counters (no admin rights, nothing to install); on a computer
without a graphics card they are not shown. The usage history (the chart button at the left of the bar) adds a GPU chart with the load
and, dashed, the VRAM.

![Status bar with VRAM and GPU usage (demo data)](screenshots/statusbar-gpu.png)

For an SSH tab with server metrics on, the same two items show the server's first NVIDIA card when `nvidia-smi` is installed there; on a
server without it they are left out instead of showing an empty field.

### Customize it for one tab

1. Right-click the bar while that tab is active and choose **Customize for this tab**.
2. Edit the items in the settings that open. The note says *This tab has its own list of items. Changes here edit this tab only.*
3. To go back, choose **Use default for all tabs** in the right-click menu, or **Reset this tab to default** in the settings.

**Adapt bar to the pane** makes tabs without their own list show target and latency for SSH panes, or the git branch for panes
inside a repository. Local items always describe *this computer*, not the server, unless server metrics are on for that host.

## Git branch chip and folder tracking

Each local pane shows a chip with its git branch, plus `±N` changed files and `↑`/`↓` commits ahead / behind. Hover for the
repository path and staged / unstaged / untracked counts; click to copy the branch name. An amber dot means changes; red means
conflicts or a rebase / merge / cherry-pick / revert / bisect in progress.

Settings → Terminal → **Git**: *Show the branch in pane headers*, *Show change counts*, *Refresh every*, and **Track the folder in
PowerShell panes**. Orchestra learns a pane's folder from the shell itself (OSC 9;9 / OSC 7); plain PowerShell panes get a tiny
prompt wrapper that reports the folder at each prompt so the chip follows `cd`. Your own prompt is kept and panes with custom
commands are not touched. Turn the option off if you prefer; it applies to panes opened afterwards. If `git` is not installed the
settings say so and the chip stays hidden. SSH panes show no chip.

## Agents, subagents and usage

### The active-agents tree and the subagent viewer

**ACTIVE AGENTS** lists every running agent with its status (*working*, *needs permission*, *idle* …), the current tool, context size
(`ctx`), prompt-cache countdown (`cache 58 min`; red and amber when it is about to go cold), tasks, subagents and tokens per session
(main thread and subagents separately). Click an agent to focus its terminal.

An **Antigravity** pane says more than "running": its account, the model and the context of the conversation it has open, read
from what `agy` itself writes (its launch log names the conversation; the conversation's transcript has the model and the tokens
of the last answer). There is no percentage, because agy does not write the size of the model's window; and no *working* / *idle*.
With **Resume Claude conversations on restart** on, an Antigravity pane also reopens the conversation it had
(`agy --conversation <id>`) while that conversation is still on disk and you did not quit agy yourself. *Experimental*: the flag is
the one `agy --help` documents, but resuming in a pane has not been verified live.

Click a **subagent** to open the **subagent viewer**, a read-only drawer on the right that shows its prompt, assistant text, tool
calls, results and errors as they happen. **Follow** keeps the view at the latest event (it switches off if you scroll up);
**Show more** expands long outputs; **Go to pane** jumps to its terminal; `Esc` or the close button closes it.

![Subagent viewer](screenshots/subagent-drawer.png)

### Subagent receipts

A subagent ends with a summary such as "done, tests pass". A **receipt** is what Orchestra can check about that claim without asking
any model: it reads the subagent's transcript and counts. It costs no tokens.

- **Where you see it:** at the top of the subagent viewer. Warnings are highlighted in red.
- **Where the agent sees it:** when the subagent returns, the parent agent receives the receipt as a short note (at most 8 lines)
  next to the subagent's own answer. For background subagents it arrives with the "finished" notification.
- **What it says:** the last test and build commands and their results (`cargo`, `npm`, `pytest`, `go test`, Godot with GUT or
  gdUnit4 …); `dirty-after-test` — code files edited **after** the last passing run, so the passing run did not test the final
  code (`.md` and state files do not count); files written outside the working folder or worktree; commands that failed and were
  never retried successfully; git operations (commit, push, merge, reset; forced pushes and `reset --hard` are flagged); number
  of tool calls, duration, and whether the agent ended by itself or was cut.
- **A pass needs a test that ran:** a test command counts as passed only when its output shows that at least one test ran
  (`3 passed`, `test result: ok. 12 passed`, `# pass 4` …). A run of zero tests — "0 passed", "no tests ran", a filter that
  matched nothing — is reported as `zero-tests`, and an exit 0 whose output shows no test at all (it was sent to a file, for
  example) as `no-test-evidence`: neither is a pass. Builds, linters and type checkers (`cargo build`, `tsc`, `eslint`,
  `npm run lint`, `cargo test --no-run`) go by their exit code.
- **What counts as the runner's output:** text that the same command line prints itself (`echo`, `printf`, `Write-Output`,
  `Write-Host`) is never evidence, and when another command prints into the same output, the runner's own "0 tests" is not
  overridden by a count that could be that command's text. When the exit code is hidden (`| tail`, `;`), a summary that counts
  passed tests (`test result: ok. 9 passed`, `Tests 41 passed`) wins over incidental words such as `panicked at` (a
  `should_panic` test), Godot's `SCRIPT ERROR` or "2 errors" in a log line; a summary that says failed (`1 failed`,
  `ℹ fail 1`, `test result: FAILED`) is a failure.
- **Long outputs:** when Claude Code keeps only the start of a long output, the receipt reads the end of the saved file (the
  last 64 KB, only from the session's `tool-results` folder). If it cannot, the run is `output-truncated` (unknown), not
  `no-test-evidence`.
- **Test erosion:** `test-erosion` — what the subagent's own edits did to tests that were already there: test files deleted,
  tests removed, tests ignored or skipped (`#[ignore]`, `@pytest.mark.skip`, `it.skip`, `xit`, `test.todo`, GUT's `pending()`,
  `t.Skip()` …), assertions removed, numeric tolerances widened, lint allows added in test code — with the files (three at
  most, then a count). A renamed test file, a test moved to another file in the same piece of work or a tolerance made
  tighter does not raise it. Edits made through scripts or `sed` are not followed.
- **Risky edits nobody reviewed:** when the terminal that launched the subagent is in the
  [Super Intelligence mode](#super-intelligence-mode), `UNVALIDATED risky-edits` names the files the subagent edited on the
  mode's risk paths, or as part of a diff over the mode's size limits, with no Second Opinion consult that answered after the
  last such edit. The paths and the limits are the mode's own settings.
- **How much it edited:** every receipt states `edits: <n> code file(s)`. It says 0 only when nothing the subagent ran could
  have changed files unseen; after a script or a tool that Orchestra cannot follow it says "none seen" instead.
- **Refused is not failed:** a call that a guard rule or the Super Intelligence mode refused never ran, so it is not listed as a
  failed command or a failed run. Second Opinion consults a subagent makes count as tool calls and nothing else.
- **Honest limits:** exit code 0 is not coverage. A command that is not recognised is reported as "not recognised", never as
  "passed". When the exit code is hidden by a pipe or `;`, the receipt says so and reads the result from the output if it can.
- **Ask for one:** agents connected to Orchestra's MCP server can call `agent_receipt {session, agent}`.
- **Your own commands:** a script of your project (`tools/run_all.sh`, `check_release.ps1`, Godot running one of your scripts
  without a window) is not a test or a build that Orchestra knows, so the receipt lists it as "command(s), not counted as a
  test". To have it counted, add `testPatterns` to the file of the project in `guard/projects/` inside Orchestra's data folder
  — the files of the project rules, which only you can edit (**Settings → Rules → Add project rules…** creates one; keep its
  `"rules"` list, even empty):

  ```json
  {
    "project": "E:/my-game",
    "rules": [],
    "testPatterns": [
      { "command": "tools/tests/run_all\\.sh", "evidence": "(\\d+) passed, 0 failed" },
      { "command": "godot.*--headless.*run_tests\\.gd", "evidence": "ALL TESTS PASSED" },
      { "command": "tools/lint/run_lint\\.sh", "kind": "build" }
    ]
  }
  ```

  `command` is a regular expression on the command; `kind` is `test` (the default) or `build`. A `test` passes when it exits
  with 0 and its output matches `evidence` (a number captured by the expression must be greater than 0) or shows the tests of a
  known runner; a `build` goes by its exit code. A plain string is a `test` without an `evidence` of its own. The list applies
  to work done inside the `project` folder and in git worktrees of that repository. `testPatterns` in `guard/config.json`
  (plain regular expressions) apply everywhere, and `ignoreEdits` there lists globs of files that never count as code.

![Subagent receipt](screenshots/subagent-receipt.png)

### Guard rules

**Settings → Rules** holds rules of yours that are checked **before** an agent uses a tool — also plain code, no model. Use them for
things you have had to say more than once: "nothing is written under this drive", "this repo runs with that engine", "no commit
with these words".

- A **warn** rule adds its note to what the agent reads; a **block** rule denies the action and gives the agent your message.
- Rules live in JSON files that **only you** edit: `guard/rules.json` (everywhere) and one file per project in `guard/projects/`
  (**Add project rules…** creates it). **Open rules folder** shows them; **Reload** reads them again. Three disabled samples are
  included.
- A rule has an `id`, `action` (`warn` or `block`), `message`, and `when`: one condition or a list (any of them). Inside a condition
  every field must match: `tool` (name or glob), `path` (glob on the file a tool writes, or on the write targets of a shell
  command), `command` and `commandNot` (regular expressions on a shell command), `cwd` (glob) and `diff` (regular expression on the
  added lines of the staged diff). A regular expression matches anywhere in the command: `node` also matches `node --test`; write
  `^node +--version$` to match only that. Optional: `source`, `date`, `expires` (`YYYY-MM-DD`, the rule stops after that day) and
  `repeat` (a warn rule fires once per session unless `repeat` is true; a block rule always fires).
- The page shows, for each rule, its switch, how many times it fired and when it last did, plus the recent firings (rule, tool and
  what was stopped). Rules with mistakes are listed and ignored.
- Agents can read the rules (`list_rules` MCP tool, or the files themselves) but cannot add, edit or disable them: writes to the rules
  folder, and to the settings and programs agents start with, are denied (judged by the path they resolve to; reading is never refused).
  This holds as soon as the rules switch is on, before the first rule exists: the hook is there with no rule and says nothing
  to tool calls that do not touch that folder.
- Rules and receipts reach Claude Code agents **launched from Orchestra** through hooks in Orchestra's own settings file (the one it
  already passes with `--settings`). Your Claude settings are not modified. Switching them applies to agents launched afterwards.
  The hooks of the [Super Intelligence mode](#super-intelligence-mode) travel in that same file: a terminal in the mode gets all of
  them, and a rule of yours and the mode can both answer the same tool call (a refusal by either one stands).
- **Codex terminals** can get the rules too, through Codex's own hooks: opt-in and *experimental (not verified live)*, without
  receipts. See [Codex terminals: hooks](#codex-terminals-hooks-experimental-not-verified-live).
- If anything goes wrong (a broken rules file, an unreadable transcript), the agent simply continues: a rule never blocks by
  accident. Shell commands are matched by their text, so a rule is a guard against mistakes, not a sandbox.

### Usage bars

Claude accounts show **5 h** and **7 d** bars with time to reset in the sidebar. They come from two sources:

1. **Capture** (Settings → Agents → *Capture usage limits*, on by default): Orchestra adds a small status-line wrapper to Claude
   started from Orchestra and records the percentages. It applies to terminals started after you change it, and only covers accounts
   that have a running session.
2. **Usage query** (opt-in; Settings → Agents → *Usage from Anthropic* → *Check usage for all accounts*): works for every signed-in
   account, even with no terminal open. Turning it on needs an explicit confirmation, because this is the only feature that reads
   Claude's sign-in token and asks Anthropic's servers for your usage (read-only). Choose the interval (2–30 min); **Test now** shows
   the answer. Turning it off stops a pass that is running (before the next account). At most 32 accounts are asked per pass; with
   more, the rest show *Queued* and go first in the next pass. Details: [SECURITY.md](SECURITY.md#usage-query-opt-in).

Related Agents settings: *Account selection policy* (also in the sidebar via **Claude · auto**), *Warn when an account nears its 5 h
limit*, *Resume Claude conversations on restart* and *Auto-compact when away* (experimental). Auto-compact never types over a
prompt with unsent text; *Why it is not compacting now* shows the last decision for each running Claude agent.

![Settings → Agents, auto-compact](screenshots/settings-autocompact.png)

### Account tags

A **tag** is a group of Claude accounts with its own **queue** and **policy**, for example "Work" (two paid accounts, most free)
and "Night jobs" (a spare account first, the paid ones as reserve, *In order*). Create them in Settings → Agents → *Account tags*.

- **Members and queue**: add accounts with the chips under each tag; an account can be in several tags. The arrows move an
  account up or down that tag's queue (each tag keeps its own order); the cross takes it out of the tag.
- **Policy** of the tag: *Most free* (default; the account that has used the least quota, and one without quota data yet counts as
  0 % so a new member gets used), *In order* (always the first free account of the queue: the ones below are a reserve),
  *Round-robin* (the next one in the queue after the last one opened through the tag) or *Soonest reset*. Ties go round the queue.
  Exhausted and signed-out accounts are skipped; if all are exhausted, the one that frees up first is used (when its limiting
  window renews).
- **Open with a tag**: the sidebar shows one row per tag under **Claude · auto**; an empty cell shows a chip per tag when there are
  three or fewer. **Claude · auto** itself keeps using the global *Account selection policy*, and opening with a tag does not move
  the global round-robin.
- **On SSH hosts**: *Open Claude here* offers each tag that has a member with a token, and a host can use a tag as its
  default (*Claude accounts* in the host dialog). There the tag picks only among its members that hold a token, token-only
  accounts included (they are listed in the tag editor marked *token only*). A local terminal opened with a tag only uses its
  members that have a folder here; a tag without any is not shown under *Claude · auto*.
- **The pane remembers its tag** (local and remote, also in duplicated and saved tabs). For a local Claude
  pane, rotation on a usage limit then stays inside the tag, with its queue and policy (for a Claude on an SSH host too, when
  remote rotation is on; see *Run Claude on a server*). Each tag has its own **Rotate on usage limit** switch (on by default); the global *Switch account on usage limit*
  must be on too. A Claude pane opened with a tag has a button with the tag's name in its header: **Next account in tag**
  moves it now to the tag's next free account (resuming the conversation when that account has a copy; on an SSH host, the
  conversation always continues and only members that hold a token count). While Claude is busy or you have text typed, it asks
  for a second click (on an SSH host, a strip asks). Switching the pane by hand to an account outside the tag takes it out of the
  tag. Deleting a tag takes it off its panes and off the hosts that used it.
- Tags hold Claude accounts only: other agents have no quota to choose by. Removing an account takes it out of every tag.
- Tags travel in the full backup with *Accounts*. **Merge** adds the new members to a tag with the same name (keeping its policy)
  and adds the other tags; **Replace** brings the file's tags. A host's *Claude accounts* choice travels with the host, mapped to
  the accounts and tags of the same file (dropped when *Accounts* is not ticked).

### Switch account on usage limit

Settings → Agents → *Switch account on usage limit* (off by default). When a Claude terminal shows Claude Code's usage-limit
notice (*You've hit your limit · resets 3pm*, *5-hour limit reached*, *Claude usage limit reached*…) after you send a prompt, the
terminal continues the same conversation on another account with `claude --resume`, the same as switching by hand. The account
that hit the limit counts as limited until the time the notice gives (when it gives none: the end of the 7-day window for a
weekly notice if the usage bars know it, otherwise 5 h).

- **Which account:** the *Account selection policy* above (with *Manual*, the next account in the list), among the signed-in Claude
  accounts, skipping the one that hit the limit, the ones whose usage bars say they are exhausted and the ones that showed the notice
  earlier. So it never goes back and forth between two exhausted accounts.
- **All exhausted:** it does not switch; the notice says which account frees up first and when.
- **Panes opened with a tag** stay inside the tag (see *Account tags*), and only rotate while that tag's own switch is on.
- **Same subscription:** accounts linked with *Same subscription as…* count as one: when one hits its limit, none of them is picked.
- **Claude on SSH hosts** rotates only with its own switch (see *Run Claude on a server*).
- **Limit marks last:** an account that showed the notice counts as limited until the time the notice gave, also after you restart
  Orchestra. The account menus (the pane's account switcher and *Open Claude here*) mark limited and exhausted accounts with the
  time they free up. If a mark is wrong, the account's right-click menu has **Clear limit mark** (a token-only account has it on
  its card in Settings → Accounts; it also drops the usage its remote Claude reported). Notices are only watched for
  while this setting is on; exhausted usage bars count either way.
- **When it does not switch:** the terminal has no conversation yet, or no other free account has a copy of it (an account
  without it is skipped and the next one is tried) (accounts added
  by Orchestra link the shared `projects` folder, so this is rare; an account folder made by hand without that link never
  qualifies). A notice says why.
- **What you see:** a notice (also a Windows notification when Orchestra is not in front and *Warn when an account nears its 5 h
  limit* is on) saying what happened; when it switches, also a line in the terminal saying from which account to which and
  why. The prompt that hit the limit is not sent again: type it (or *continue*) yourself.
- **Safe by design:** only a notice that appears below the line where you pressed Enter in that terminal counts (what is
  already on screen, the replayed conversation after `--resume` included, never does), and only until that prompt's turn is
  over; an Enter before the terminal's Claude has settled after starting does not count. At most one switch per prompt and
  none within 30 s of the last one. It only acts while Claude is idle (never mid-turn), and waits while you have unsent text in
  the prompt, because the relaunch would lose it (a notice says so; after 10 minutes it gives up). Codex, opencode and
  Antigravity terminals are never switched.
- **Limits:** it reads the terminal as Claude Code draws it inline; with Claude Code's full-screen renderer (alternate screen) it
  does not act, nor when the screen is cleared after the prompt. Prompts that Orchestra types itself (auto-compact) do not arm it. Several terminals on the same account that hit
  the limit together each move on, in turn, with the same policy (so usually to the same next account).

## Machine load for agents

Agents often start heavy jobs at the same time (a Godot render, a model in ComfyUI, two `cargo build`) and run out of RAM or VRAM.
Orchestra's MCP server offers two read-only tools so they can look before starting one:

- **`machine_status`** — CPU (total and per core), RAM, commit (RAM + page file), GPU load and VRAM per card, and the top processes by
  CPU, RAM and VRAM, each with a rough kind (godot, cargo/rustc, node, python, comfyui, agy, claude, codex, other) and the Orchestra pane
  it belongs to (title, workspace, agent and session). Readings are cached for 2 s, so calling it often costs nothing.
- **`wait_for_resources`** — waits until thresholds hold (for example *RAM below 80 % and 6 GB of free VRAM for 10 s*) and answers
  either way, at most 10 minutes per call, with the status at the end and the threshold that failed. Waiting agents are served
  **oldest first**, and after one is let through the next waits 10 s so the first job can start using its memory. At most 8 agents
  wait at once; the rest get *busy* and should try later.

Privacy: process folders and pane details are only given for panes the agents may see (*Let agents see local terminals* in the MCP
settings); the home folder is shown as `~`, and command lines are never returned. VRAM per process can add up to more than the card's
total: memory shared between programs is counted in each.

The pane header shows the same reading for its own processes (*CPU 12% · 3.1 GB · VRAM 2.0 GB*) when it is significant (5 % of the
CPU, 1.5 GB of RAM or 256 MB of VRAM); in a narrow pane it is the first thing to give way.

## MCP view

**MCP** in the top bar opens a table with every MCP server (rows) of every account (columns): Claude user and local scopes, Codex
and opencode. Each cell says whether the server is there, on or off, and, once tested, how many tools it offers or why it failed.

- **Test all** (or a single cell) starts each server the way the agent would and lists its tools. Results are kept while Orchestra
  stays open. The bottom row is a rough estimate of the tokens the tool definitions add to every session of that account.
- **Add MCP**: fill the form or paste the install command or JSON from a server's README (**Read it**), pick the target accounts and
  press **Preview**. The preview shows the exact change per account (secret values masked); **Apply** writes it.
  Secret values never go on a command line: Orchestra writes Claude's entries and Codex's HTTP entries itself, and a Codex stdio
  server gets placeholders that Orchestra then replaces with the real values in `config.toml` (details in
  [SECURITY.md](SECURITY.md)). A Codex HTTP server that needs OAuth is not signed in when it is added: its cell offers
  **Sign in** once a test shows it needs one.
- When the same server has **two versions** (A/B) in different accounts, open its row to see what differs and **Make all A**.
- **Remove** takes a server out of the chosen accounts and scopes. Cells that need something from you show the action: approve a
  project server, turn it on, or sign in.
- **Undo last change** restores the files as they were before the last apply, only if none of them changed since (otherwise it
  changes nothing and names the file that changed).

![MCP view](screenshots/mcp-view.png)

## Addons: Second Opinion

**Settings → Addons → Second Opinion** gives your agents the MCP tools `ask` (one model), `ask_panel` (several in parallel), `threads` and `providers`,
to get the opinion of a model from another family on what they are doing. It is a small Node.js server (`node <script>`, so
Node.js must be on PATH) that Orchestra registers at user level in the agent accounts you tick; it keeps working when Orchestra is
closed. It is **off** until you tick an account and confirm.

- **Where it is available**: the agent accounts (Claude Code, Codex, opencode, Antigravity) where the `second-opinion` server is
  registered. Unticking removes only the entry Orchestra added; an existing entry with that name that Orchestra did not write, and
  any other server (for example one called `consejo`), are left alone. Sessions already open see the change after a restart.
- **Which Google accounts it uses**: the Antigravity accounts (Default and every `~/.antigravity-<name>` folder, or a folder you
  add) used for the Gemini models, in order. When one has its 5-hour quota used up (`agy usage`, read at most once a minute unless
  you press refresh), the next one is used; if none is left, the agent gets an error that lists the accounts tried.
- **Which account an advisor runs as**: always the one ticked in the card, whatever account the asking session is. *Default*
  means your own `~\.codex` (or a `CODEX_HOME` you set for your whole user), `~\.claude` or profile, even when a session of
  another Codex, Claude or Antigravity account asks.
  Each account has its own id; two folders whose names differ only in punctuation (`.codex-team.one`, `.codex-team-one`) get
  different ids, and a config where two accounts share one is repaired when you open the card.
- **Models**: turn models on or off, rename them, pick the provider (Antigravity, Codex, OpenRouter or a local OpenAI-compatible
  server), the model id (the Antigravity list comes from `agy models`) and the effort; choose the default for `ask` and the panel
  of `ask_panel`, and the limits (context size, output tokens, timeout). Changes apply on the next call; the model list shown in
  the tool descriptions refreshes when the agent session restarts.
- **OpenRouter key** (optional): kept in the Windows Credential Manager and also written into the MCP config of each account where
  the server is registered, because the server needs it when Orchestra is closed.
- **When the agent consults by itself**: the server gives the agent short usage instructions (MCP server instructions), so
  it asks on its own before big or risky work, before calling something important done and when a failure resists two
  attempts, with no rule needed in your CLAUDE.md or AGENTS.md. The Super Intelligence mode is only needed to *require* it.
- **Session context**: from Claude Code and Codex the server reads the current session transcript; from Antigravity and opencode
  there is no transcript, so the agent has to put the context in the question or pass files.

### Conversations: follow-ups, debates and threads

A consult is the start of a conversation. Every answer ends with a line like
`[thread neon-4f2a9c: pass follow_up: "neon-4f2a9c" ...]`; the agent uses that id to answer back.

- **`follow_up: "<id>"`** (on `ask` or `ask_panel`): sends only the new question, plus any new `files`, `images` or `folder`; the
  advisor already has everything before. Use it to rebut a claim with evidence, to send the data the advisor asked for under
  *"What I need from the agent:"*, or to open a project folder it could not read before (the folder checks run again on every turn).
  On a panel thread, `ask` needs `model` to say which member to follow up; `ask_panel` follows up all of them, or the `models` you
  name, in parallel.
- **`cross: true`** (panel threads): each model also gets the latest answer of the others, without their names (*Advisor A*,
  *Advisor B*, the same letters for the whole thread), and must say what is wrong or missing in them and whether its verdict
  changes. An answer that is empty, refused or failed is not shown to the others.
- **`rounds`** (`ask_panel`, also with `follow_up`): 0 by default (no crossing). `1` runs one `cross` round after the answers and
  returns both (`=== CROSSING ROUND 1/1 ===`); that is what a debate needs. `2` or `3` only when you ask for more rounds: each
  one takes about as long as a consult and later rounds mostly converge. It does not start when fewer than two advisors
  answered or when an answer shows the question did not arrive, and it stops early if a round fails or the call is cancelled.
- **The default panel is two model families.** `ask_panel` without `models` asks the panel set in the card; when its models are
  all of one family (two Gemini, say) and the health check has seen a model of another family working, that one takes the
  repeated seat (the asking agent's own family only when no other works) and the first line says so. With one usable family
  the panel still answers and the first line says `ONE model family only`. A family is the lab that trained the model, worked
  out from its id; `"family"` on a model in `models.json` overrides it. A broken member of any panel gives its seat to a
  usable model when **Replace a broken advisor** is on.
- **`threads`**: lists this session's threads (id, models × turns, age, folder, topic); `all: true` lists every thread.
- Advisors may end with `Ask <model>:` when another family should check a concrete point; the agent decides whether to do it.

**One thread per session and model (`context`)**: a consult without `follow_up` does not always start from zero. With
`context: "continue"` (the default) it carries on this session's thread with that model, or with that set of models on
`ask_panel`: the first consult sends the transcript, the next ones only what happened in the session since the last consult
(under `<session_since_last_consult>`), so the advisor keeps what it read. It starts a new thread on its own, and says why in
the first line of the answer, when the session was compacted or rewound, the thread expired, a model is not in it, the session
grew too much since the last consult, or the conversation could not be resumed. The agent can choose:

- `"continue"`: keep iterating on the same work. Cheap and fast, but the advisor carries its earlier view.
- `"fresh"`: a new conversation with the whole transcript. Use it when the advisor has committed to a position, the topic
  changed, or before declaring something important done.
- `"blind"`: a new conversation with **no** transcript and no plan. The advisor gets the question, files and images; everything
  that changed in the folder's repository from a base commit to the working tree (the commits since then, uncommitted changes
  and new untracked files with their contents, without `.env`, key or certificate files); and your own request and later
  corrections, copied by the server word for word from the messages you typed (never the agent's summary of them). The base
  is `base_ref` (a branch, tag or commit), else the commit the session was on at its first consult, else the merge-base with
  the default branch. What does not fit (120 KB, 300 KB at effort `xhigh` / `max`; `blind_delta_bytes` and `deep_delta_bytes`
  in `models.json`) is listed with its `--stat` and the first line says `truncated=1`. Use it to verify a finished change, or
  when the agent's own framing may be the problem. A blind consult never becomes the session thread.

  New untracked files are held to more: at most 30 files and 60 KB of their text (60 files and 200 KB at `xhigh` / `max`),
  the most recently modified first; the rest are named with their size. Their contents are never sent when the name or the
  path looks like keys or local settings: `.env*` and `*.env`, `.dev.vars`, `.netrc`, `.pgpass`, `.my.cnf`, `.git-credentials`,
  `.htpasswd`, `.npmrc`, `.pypirc`, `.yarnrc.yml`, `auth.json`, `credentials*`, `service-account*.json`, `*-key.json`,
  `kubeconfig`, key and certificate stores (`*.pem` / `.key` / `.p12` / `.pfx` / `.jks` / `.keystore` / `.kdbx` / `.ovpn` /
  `.asc` / `.der`…), SSH key names (`id_rsa*`, `id_<x>` without an extension), anything under `secrets/`, `.ssh/`, `.gnupg/`,
  `.aws/`'s credential files, `.docker/config.json`, `.kube/config`, `*.local.json|yaml|toml|ini|env`, `*.tfvars`,
  `*.tfstate`, database dumps (`*dump*.sql`, `*.dump`), Godot's `export_presets.cfg` and `.godot/export_credentials.cfg`
  (signing and notarization passwords), and any name with *token*, *password*, *api_key*, *private_key*… that is not
  source code (scripts and docs count: `set_api_key.ps1`, `passwords.md` are named only). They are named only. A new file
  whose real place is outside the repository (reached through a junction or a linked folder inside it) is never read.
  Changed tracked files with key-file names (`.env`, `*.env`, `.ssh/…`, `export_credentials.cfg`…) are named, never shown;
  the other tracked files go through the filter below (a tracked `export_presets.cfg` loses its password values).
  Anything named only, cut, over the cap or unreadable sets `truncated=1`; binaries are named, not counted as cut.

  When there is nothing to show (no folder, not a repository, or nothing differs from the base), the advisor is told plainly
  that it has NOT seen the change, and the first line says `NO DELTA SENT: <reason>` with `delta=0`. The usual cause is a
  change already committed while the base is that same commit: pass `base_ref` = the commit before your changes, or attach
  the files.

**What is filtered before anything is sent**: keys, tokens and passwords become `[key]`: `name = value` pairs whose name says
what they hold (`API_KEY=…`, `"password": "…"`, YAML `token: …`, PowerShell `$env:X_TOKEN = "…"`, cmd `set "X_SECRET=…"`,
`--password …`), a quoted value always whole (double, single or backtick quotes, `\"…\"` inside JSON; a quote that does not
close takes the rest of the line); `.netrc` lines; `Authorization:` headers of any scheme; URLs with `user:password@`; tokens
known by their prefix (`sk-` with a digit, `sk-ant-`, `sk-or-`, `ghp_` / `gho_` / `ghs_` / `ghu_` / `ghr_`, `github_pat_`,
`glpat-`, `xox?-`, `xapp-`, `AIza`, `AKIA`, `npm_`, `pypi-`, `hf_`, `whsec_`, `ya29.`, `AGE-SECRET-KEY-1`, SendGrid, JWTs);
private PEM blocks (also as removed or added diff lines, escaped in one JSON string, or cut without their END line: then the rest of that tool output or file goes too). E-mails
become `[email]`. An identity filter writes your home folder as `~` in every spelling tools use (`C:\Users\<you>`,
`C:/Users/<you>`, doubled backslashes inside JSON, `/c/Users/<you>`, `/mnt/c/Users/<you>`, the 8.3 short name
`C:\Users\<YOUNAM>~1`, URL-encoded `C%3A%5CUsers%5C…` and `file:///C:/Users/<you%20name>`, UNC shares `\\localhost\c$\Users\…`
and `\\?\C:\Users\…`, and `\Users\<you>` without the drive), Claude Code's encoded form of it as `[home]`, agent account
folders (`.claude-<name>`, `.codex-<name>`, `.antigravity-<name>`, `.opencode-<name>`, `.gemini-<name>`) as
`.claude-[account-1]` and so on, also after `$HOME`, `${HOME}`, `%HOME%`, `%USERPROFILE%`, `$env:HOME`… and the folders of
the accounts configured in the Second Opinion card or named by `CLAUDE_CONFIG_DIR` / `CODEX_HOME`, wherever they live and
under any name, as `[account-dir-1]`. Account folders created while the server runs are picked up without a restart. This
applies to the transcript, the delta, file headers and tool errors; an API advisor is shown the folder through the same
filter. A huge session transcript is read bounded (its first 2 MB and last 16 MB), and a huge diff is cut before it is
filtered. Limits: CLI advisors (Antigravity, Claude, Codex) are given the real folder path, because they open files by it,
and Antigravity gets the real paths of attached images; your user name on its own, outside a path, is not filtered; nor is
a secret with no telling name or prefix (`x = "hunter2"`), an unquoted value that looks like a plain word
(`password: correcthorse`), a short name of another folder than the home, or a key split across two tool outputs.

When the agent does not pass `context`, its effort decides (Claude Code tells the addon through `CLAUDE_EFFORT`; other hosts
count as the default): `low` to `high` continue; `xhigh` continues until the thread has **Fresh thread after N turns** turns
(Settings → Addons → Second Opinion, 6 by default) and then starts fresh; `max` always starts fresh and, on a panel, sends the
last model blind. An explicit `context` always wins.

**Roles**: `role` on `ask`, or `roles` on `ask_panel` (for example `{"argon": "red_team", "neon": "oracle"}`):
`red_team` looks for the smallest concrete counter-example that makes the proposal fail; `oracle` writes the invariants and
edge cases a correct solution must meet before it looks at the code, then checks each one. The oracle is asked in two calls:
the first one carries only the problem (your request and the question; no transcript, diff, files or solution), the second
one, in the same thread, brings the code to compare. An oracle always starts its own conversation (no `follow_up`).

**The first line of an answer**: a consult that was sent opens with
`[context_used=<mode> by=<agent|default>] families=<n> answered=<n> failed=<n> cross=<0|1> truncated=<0|1> avail=<n> delta=<n>`:
the context mode and who chose it, how many model families answered, how many advisors answered and failed, whether answers
were crossed in this call, whether anything was cut (transcript, changes, files, an answer stopped by a limit), how many
families can be asked right now (by the latest health check), and how many files of the change a `blind` advisor that
answered really got (the files whose text was in the delta plus the files attached; on a panel, the least among its blind
members; 0 in other modes, in follow-ups and when nobody answered). The first note after the counts is the effort really
sent (`effort high`, `effort xhigh (asked max)`, `effort default`). Hooks read it (Super Intelligence mode counts consults with it), so it is always the first
thing of the line and nothing an agent writes can pass for it; a dry run or a refused call carries no tag, and a consult
nobody answered is an error.

**Depth at effort `xhigh` / `max`** (asked in the call, or the effort of the session): the advisor is not told to be brief,
the limits rise (60 tool rounds, 1.2 MB of tool output, $2 and 20 minutes per consult by default: `deep_tool_rounds`,
`deep_tool_bytes`, `deep_cost_cap`, `deep_search_calls`, `deep_timeout_s` in `models.json`, never above the ceilings fixed in
code) and the level is passed as it is where the provider takes it: Antigravity's `--effort` when the installed CLI has the
flag and the model id does not already name a level; OpenAI-style APIs up to the provider's `"max_effort"` (`xhigh` by
default). When a level was sent lower or could not be passed, or a limit stopped the advisor, the answer's header says so.

**How each provider continues**: Antigravity models resume their own conversation, on the same account (it does not rotate: if
that account is out of quota or no longer enabled, the agent is told to start a new consult). Claude and Codex advisors get the
earlier turns again as text (no session is saved in your accounts). HTTP models (OpenRouter, local server) get the whole message
history, always in the same order, so the provider's prompt cache can serve it.

**Cost and when to start fresh**: the answer header shows each turn's tokens: the new input, then in brackets the part read
from the provider's cache (`2.5k (+8.0k cached)→99 tokens`). A follow-up or a `continue` is faster than a new consult because
the advisor does not read the project again (a code review took 262 s; its follow-up 56 s), and usually cheaper: OpenRouter
and Claude serve the earlier turns from their cache (GPT 6 Luna on a 96k-token session: $0.0011 for a follow-up against $0.012
for a new consult). Antigravity's cache varies: in some runs it served almost the whole earlier conversation, in others only its
own ~8k prefix, and then each turn pays the conversation again. Start fresh when the topic changes, when the thread is long and
the earlier turns no longer matter, or when the advisor's account has run out of quota. Threads are kept 14 days
(`addons/second-opinion/threads` in the data folder); a turn that was cancelled or failed for every model is not recorded.

**Every advisor can verify in the code.** When the agent passes `folder` (or the session has a repository), the advisor reads
and searches the project itself instead of trusting the summary it was sent. All of it is read-only:

| Provider | Reads | Searches | Writing blocked by |
|---|---|---|---|
| Antigravity (Gemini, Claude/GPT through agy) | `read_file` | Orchestra's search server (`grep`, `glob`) | its settings deny writes, commands and URLs |
| Claude Code | Read | Grep, Glob | only those tools are allowed; no MCP servers, safe mode |
| Codex | read-only sandbox | `rg`, `git grep` in the sandbox | read-only sandbox without network |
| OpenRouter, OpenAI, local server | `read_file`, `list_dir` | `grep`, `glob` | there is no write tool |

**Codex is not verified with a real Codex.** It was not installed where this was built, so everything about it is tested
against a stand-in of its CLI. What the server does: it runs the consult with `--ephemeral` when the installed CLI lists that
flag, so the prompt is not kept in Codex's sessions folder (otherwise the header says the session was kept); effort `max` goes
as `max` from Codex 0.174.0 on and as `xhigh` before it, said in the header (a CLI that refuses `max` is asked once more with
`xhigh`); and the header shows the total tokens Codex reports. One thing it does **not** do yet: Codex starts the MCP servers
and the `notify` or hook programs of its own `config.toml` with every run, the advisor's included, and its read-only sandbox
does not cover them. The health check warns on that account and names them; disable them there (`enabled = false` under each
`[mcp_servers.<name>]`) if the advisor must have no side effects.

OpenAI-style models get those four tools in a loop (several calls per round, in parallel), confined to the folder: `..`, junctions
and links out of it, absolute paths elsewhere, `.env`/key/certificate files and very large or binary files are refused. The loop
stops at `http_tool_rounds` rounds (20), `http_tool_bytes` of tool output (400 KB) or `http_cost_cap` dollars per consult
($0.50, for models with a price), then the model must answer with what it has. A model that does not support tools (or has
`"tools": false` in `models.json`) answers only from what was sent, and the header says so. The header and the log show the tool
rounds, files read and searches, cached tokens and the cost. **Paid models cost per call**: a tool round re-sends the
conversation (mostly from the provider's cache), so a consult that reads many files costs several times a plain one; keep the
cap low if you share a key.

### Checking your advisors

The card's **Advisors: are they ready?** section checks every provider in use, without spending quota:

- **Installed**: where the CLI (`agy`, `claude`, `codex`) is, its version and whether it is older than the oldest one checked;
  a PATH entry that points to a folder that no longer exists is named.
- **Signed in**: `agy usage` for each Google account, the sign-in files of Claude and Codex (for Codex also `codex login
  status`, because a sign-in kept in the OS keyring leaves no file), and for an API key a free check
  (OpenRouter `/key`, other APIs `/models`). An OpenRouter key put where another API is expected, or a key OpenRouter does
  not know ("User not found"), is reported with the fix.
- **Quota or credit**: what is left in each Antigravity quota family (Gemini, Claude/GPT) and of an OpenRouter key's limit.
- **Models**: whether the account still offers each model id (`agy models`).
- **Node.js**: without it no advisor can run, and the card says so.
- **Tools**: a self-test of the read-only tools (read, search, and an escape attempt that must be refused).

Each provider (and each account, when there are several) is a row with a green, amber or red dot; open it for the details and
the fix. The check runs when the card opens and soon after Orchestra starts, and is kept 10 minutes; **Re-check** runs it again.
In the model table, a broken model has a red dot and its reason, and the server refuses it with that same reason. With
**Replace a broken advisor** ticked, a consult to a broken model goes to a usable one of another provider instead, and the
answer says so; a model that works with a problem (one quota family at 0, an old version) answers with a one-line health
warning in its header. **Live test** on a model makes one real call (it uses quota), one per enabled account when the advisor is
a CLI with several: the model must read a file in a temporary folder and fail to write another. What it saw is kept per account
and CLI version. Until an account has been tried, "writes blocked" rests on the settings Orchestra passes to the CLI and the
`providers` tool says so (`write-blocked yes (not live-tested)`); if a test ever writes the file, that account gets a warning
with the fix, its models show write-blocked: no, and their answers carry the warning in the header until a later test passes.
Agents can ask the same with the `providers` tool (`refresh: true` checks again).

**Consults in the background** (off by default): when ticked, `ask` and `ask_panel` accept MCP tasks, so an agent that supports
them gets the call back at once and the answer when it is ready; agents that do not support tasks wait as always. It applies to
agent sessions started after saving. Cancelling a consult, in either mode, stops the model's process.

**Privacy**: when an agent uses it, the session transcript (system reminders, emails and keys stripped) and the question are
sent to Google (Antigravity), OpenAI (Codex), OpenRouter or your local server, depending on the model. Every model, HTTP ones
included, may also read the project folder the agent passes (or the session's repository), read-only: what it reads is sent to
that provider too. The addon's settings, quota cache and log live in `addons/second-opinion` in
Orchestra's data folder (**Open data folder**).

### Super Intelligence mode

The mode makes the consult happen when a turn calls for it, instead of leaving it to the agent's memory. It is per terminal.
The Settings card lists the agents it works with: a terminal whose agent has no hook that can hold a turn shows the mode as
unavailable, and one whose hooks were built from the agent's documentation and not yet seen working says *experimental (not
verified live)*.

- **Levels**: the default is **On demand**: nothing is enforced and the agent consults Second Opinion on its own when it judges
  it worthwhile (the addon tells it when: before big work, before calling something done, when stuck).
- **Turn it on**: the **SI** button in the terminal's header → *Consult*, *Debate* or *Max* (*On demand* to stop enforcing; *Follow the default*
  to go back to the account's or the global level). **Settings → Addons → Second Opinion → Super Intelligence mode** has the
  default level for new and existing terminals, a default per account, and the rules below. Second Opinion must be registered in
  that Claude account.
- **Restart once**: the checks are Claude Code hooks passed with Orchestra's own `--settings` file when the terminal starts. A
  terminal that was already running when you first turned the mode on says **restart to apply**; after that, changing the level
  applies at once. Unticking **Start new Claude terminals with the Super Intelligence hooks** in Settings removes them from new terminals (nothing is ever written
  to your account's settings).
- **When a consult is required**: *Only on risk* (default) or *Every turn that changes files*. Risk signals: a touched
  path matches the **sensitive paths** list (one glob per line, `*` and `**`), the turn changed at least **Large diff from (lines)**
  or **(files)**, the same test or build command failed twice in a row, the agent launches agents or a workflow, a subagent
  comes back with a receipt that says `UNVALIDATED risky-edits`, or the turn is long work (25 or more commands and edits).
- **What happens**: when such a turn ends without the consult its level asks for, the agent is sent back once with the reason and
  what the level expects; launching agents is refused once until the plan has been consulted. The second time it always passes.
- **What counts as a consult**: one that an advisor **answered** (a call that ends in an error, or a panel where nobody
  answered, does not count) **after the last code change** of the turn. Code changes are edits of files that are not notes
  (`.md`, `.txt` and the like do not count; `state.*`, `_state*`, `estado.*` and `_estado*` are notes only with a notes or data
  extension such as `.json`, `.yaml`, `.toml`, or none, so `state.rs` is code), shell commands that write a file (`>`, `tee`, `sed -i`, `Set-Content`…; a program
  that writes files by itself is not seen) and a subagent that comes back having changed code. A later change makes the earlier
  consults stale: at *Consult* and *Debate* a follow-up on the same thread covers it, *Max* needs its blind advisor and its
  follow-up again. *Debate* needs a panel in which **two model families** answered (leave `models` out and Second Opinion
  picks them); with a single family available the level can still be met and the indicator says *one family*. *Max* is that,
  plus one advisor asked **blind** and a follow-up answering the objections. Blind means `context: "blind"`, asked for by the
  agent or picked by Second Opinion itself (its default at effort `max`); `fresh`, or leaving the session out, is not blind.
  The hook reads this on the first line of each answer: the `[context_used=…]` tag and the counters after it (`families=`,
  `answered=`, `failed=`, `avail=`, `delta=`). Answers of an older Second Opinion, without counters, still count for *Consult*
  when they are not errors, but cannot show two families, so they do not meet *Debate* or *Max*. `avail=` (families usable right
  now) says whether one family is all there is; without it, a panel of Second Opinion's own choosing in which one family answered
  and nobody failed is taken as that. A blind advisor with `delta=0` (it was shown no file, usually because the changes were
  committed before the consult and the diff against HEAD is empty) is not the cold look of *Max* when the turn changed code: ask
  blind again with `base_ref` set to the commit before your changes, or attach the files. With no code change in the turn (a plan
  reviewed before any edit) it still counts; without a `delta=` counter the tag decides as before. `cross=`, `rounds` and
  `truncated=` are read but not checked, and a follow-up counts whatever it says.
- **The work tree**: when the terminal's folder is in a git repository, the hook takes a snapshot of the work tree (`HEAD`, and
  the size and modification time of every path `git status` lists: modified, added, deleted, untracked and not ignored) when the
  prompt is sent, when a Second Opinion advisor is asked (`ask`, `ask_panel`: what the advisor could see) and at the end of the
  turn or the launch check. A consult with a snapshot counts only if no code file (or file under a sensitive path) changed since
  it was asked, whatever changed it: an edit tool, a shell command, a script, a formatter, an MCP tool, a subagent. A file that
  was changed and then committed unchanged keeps its size and time, so a plain `git commit` does not make the consult stale; a
  change and a commit does. An edit tool's change in a later message still counts (it may be outside the repository). The files
  the snapshot shows changed in the turn join the risk signals (sensitive paths, file count; lines from `git diff --numstat`
  against the turn's starting commit, untracked files by their lines). The text the agent gets names the reason; `si/hook.log`
  carries a `tree` code per call (`ok`, `none`, `notrepo`, `nogit`, `timeout`, `cap`…). Cost per snapshot (debug build): ~35 ms
  in a small repository, ~60 ms in one of 31k files, ~100 ms with 5000 changed paths. The snapshot cannot tell who wrote a
  file: another agent, a build or the user writing in the same work tree during the turn makes a consult stale and counts as
  this turn's change too. An edit that keeps a file's size and restores its modification time is not seen.
- **What it cannot see**: outside a git repository, ignored files, a tree with more than 5000 changed paths, git missing or a git
  call slower than 2 s: no snapshot, and the transcript decides as before (changes made by a script, a program, a shell command it
  does not recognise as a write, or an MCP tool are then neither risk signals nor do they make a consult stale). Consults from
  before this version, or whose call the hook did not see, are judged by the transcript. A subagent working in a separate
  worktree is seen only through its receipt. Codex and Antigravity terminals pass the advisor's call through their adapters
  (experimental, not verified live); if only the answer arrives, the snapshot is taken then and a change made while the
  advisor worked counts as seen. The indicator in the pane header still reads
  the transcript only. It holds a turn once: the second time it lets it go and the turn is recorded as unvalidated.
- **Orchestra's own files**: in a terminal with the mode's hooks (Claude Code; Codex and Antigravity through their adapters), a call that writes into `si`, `bin`, `guard` or `agent-hooks`
  (where the Codex and Antigravity adapters keep the shadow transcripts the mode reads) of Orchestra's data folder is refused
  with code `SI-P1` (the detail goes to `si/hook.log`), also inside subagents and when the terminal's level is off. File tools
  are judged by the path they write (relative, other case, `/` or `\`, `\\?\`, Git Bash `/c/…`, `\Users\…` without a drive
  letter, `~`, `%APPDATA%`, `$env:USERPROFILE`, `${env:APPDATA}`, `FileSystem::`…). Shell commands are judged by redirections
  and write or remove verbs: `rm`, `del`, `Remove-Item`, the source of `mv`/`Move-Item`, the destination of `cp`/`Copy-Item`/
  `mv`/`ln`/`install`/`rsync`, `Set-Content`, `Out-File`, `Export-Csv`, `tee`, `sed -i`/`perl -i`, `New-Item`, `truncate`,
  `dd of=`, `curl -o`, `Expand-Archive`, `tar -x -C`, `unzip -d`, `7z x -o`, `find -delete`, `xargs rm`, `git checkout`/
  `restore`/`clean`/`apply`/`reset --hard` (also with `-C`), and .NET calls (`[IO.File]::WriteAllText`/`Open`/`Delete`…,
  `StreamWriter`). Parameter forms such as `-Path:<p>`, `--output=<p>` and `-o<p>` count, and so do the commands inside
  `bash -c`, `powershell "…"`, `cmd /c`, `$(…)`, backticks, `( … )`, `{ …; }`, `if`/`for`/`while` bodies, `env`, `sudo` and
  `xargs`, after `cd /d`, a bare `cd`, `Set-Location` or `pushd` in the same call. Comments and heredoc bodies are not commands.
  Reading, listing, searching or copying from them is never refused; nor is moving a file into a folder above them (`mv notes.md
  ~`), a wildcard that cannot reach them (`rm ~/*.tmp`, while `rm -rf ~/*` is refused), or a search for a .NET call (`rg
  "[IO.File]::Delete(…)"`). It is a barrier against the obvious write, not a sandbox: a `cd` in one call and a relative write in
  the next, paths built from variables or subexpressions, encoded commands, a script that writes the file, 8.3 names,
  junctions, abbreviated PowerShell parameter names (`-Pa`), `$(…)` inside double quotes, `env -S`, commands piped or
  fed as a heredoc into a shell (`… | pwsh -c -`, `bash <<EOF`) and anything after an unclosed `(` get through. In Codex and Antigravity terminals it is experimental (not
  verified live). Each file or shell call now starts the hook once (about 25-30 ms); it decides
  from the call alone, reads no transcript and logs nothing unless it refuses.
- **The indicator**: the status line of the terminal gets a second line, for example
  `SI · consult · risk: sensitive path · 0 this turn · 2 in session · consult due`. States: *consult due* (the turn fired and no
  consult counts yet), *consult requested* (the hook held the end of the turn once), *consulted*, *consulted (one family)*,
  *objections pending* (the advisor asked for something and no follow-up answered it) and **unvalidated**: the hook had already
  asked once and the turn (or a launch of agents) went on without the consult. It stays until a turn whose consults meet the
  level answers after it (one advisor about something else does not lift a *Max* mark). Hover the line for the detail (which path, how many lines, what is missing); click it to change the
  level. The same line is in the agent tree. *Google quota low* appears when the Antigravity accounts of Second Opinion are under 15 %.
- **Your statusline**: the level is in the environment variable `ORCHESTRA_SI_LEVEL` (`consult`, `debate`, `max`; empty when off).
- **Cost**: each fired turn spends advisor calls from the same subscriptions Second Opinion uses: one answer at *Consult*, two per
  panel model at *Debate*, six or more at *Max*. The decisions of the hooks are logged in `si/hook.log` in Orchestra's data
  folder, one JSON line each; a turn or a launch that was let through without the consult carries `"unvalidated":true` with the
  reason and what was missing.

### Codex terminals: hooks (experimental, not verified live)

Orchestra can bring the Super Intelligence mode and your guard rules to **Codex** terminals through Codex's own hooks. This part
was **built from Codex's documentation and source code (Codex CLI 0.174.0) on a machine without Codex installed**: it is tested
with recorded payloads and with stand-in programs written from that source, and it has **never run against a real Codex**. So
everything about it says *experimental (not verified live)* until the check at the end of this section passes on your machine.

- **Turn it on**: **Settings → Addons → Hooks in Codex terminals → Start new Codex terminals with Orchestra's hooks**. Off by
  default; while it is off, a Codex terminal starts exactly as before and its **SI** menu says where to turn this on. Terminals
  that are already open need a restart. With it on, the **SI** button of a Codex terminal offers the levels, marked experimental.
  Orchestra does not look at your Codex version when it starts a terminal: if Codex refuses the added options (an older Codex
  may not know `--no-daemon` or hooks given with `-c`), the terminal shows Codex's own error and you turn the setting off or
  update Codex. **Check** tells you which.
- **How the hooks get there**: on the terminal's own command line, at every launch: `codex --no-daemon -c hooks.<Event>=[…]`
  for `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Stop` and `PreModelRequest`, each one running Orchestra's own
  executable. `PreToolUse` runs for every tool call (a guard rule may name no tool); `PostToolUse` only for the shell,
  `apply_patch`, `spawn_agent` and MCP tools, the ones whose result the mode reads, so a reading tool such as `update_plan`
  starts one program and not two. `PreModelRequest` runs once per request to the model, so that the tool calls of one answer
  are taken as made together, as in Claude Code. **Orchestra writes
  nothing in `~/.codex` or in an account's folder.** A Codex config folder of Orchestra's own was not used because it would hide
  your settings, sign-in and trust decisions; `-c` values are a layer of their own, which Codex adds to the hooks you already
  have. `--no-daemon` is there because a session that runs in Codex's shared background server does not have the terminal's
  environment, and the hook would not know which terminal it answers for. Left as they are: `codex login`, `codex mcp …`, a
  command with `--remote`, and a command that already sets `-c hooks.…` itself.
- **The trust step**: the first time, Codex shows **Hooks need review**. Choose *Review hooks* or *Trust all and continue*: with
  *Continue without trusting* the hooks do not run and Orchestra holds nothing. Codex records your choice in its own
  configuration and asks again when the hook commands change (Orchestra installed in another folder, for example). Orchestra
  never skips the review for you, with one exception: a terminal whose command you already run with `--yolo` or
  `--dangerously-bypass-approvals-and-sandbox` also gets `--dangerously-bypass-hook-trust`.
- **What the hooks are written to do** once Codex runs them: a `block` guard rule denies the tool call and gives the agent your
  message; a `warn` rule adds its note to what the agent reads; the end of a turn that calls for a consult is held **once**
  with the reason (the second time it always passes); launching agents is refused once until the plan has been consulted.
  Codex's tools are read as the ones your rules already name: its shell tool as `Bash`, `apply_patch` as an `Edit` or `Write`
  of each file in the patch, `spawn_agent` as `Agent`, and MCP tools by their own name (`mcp__second-opinion__ask` is a consult).
  Each shell call and each file change is also put to the mode's own checks, whether the terminal is in the mode or not: a call
  that would change Orchestra's own files (the mode's folder, its programs, the guard rules, the adapters' shadow transcripts) is refused with code `SI-P1`.
  When a guard rule and the mode answer the same call, a refusal wins and both notes reach the agent.
- **What they cannot do**, shown as **unvalidated** and never as held: a turn that Codex or another hook of yours continues
  anyway. Also: a Codex subagent that came back is counted as a change of the turn whatever it did (Codex says nothing of
  what it changed), and it gets **no receipts**; *the same test failed twice* is read from the command's output (Codex gives a
  hook no exit code), the way receipts read a run whose exit code is hidden, so a test runner that prints no failure is not
  seen; a shell command passed as a list of words is always treated as work; and an install or data folder that cannot be
  written into a hook command (characters such as `%` or quotes, and no short name to use instead) gets no hooks at all: the
  card and the SI menu say so with a code (`cx-path-chars`, `cx-path-form`).
  As everywhere else, any failure lets the agent continue.
- **Check** (button on the card) says the first thing that is missing: Codex CLI not found, a Codex older than the release the
  hooks were written for, Codex's `hooks` feature turned off, hooks that Codex has not run yet (not accepted in *Hooks need
  review*), hooks that ran without knowing their terminal, or hooks that ran.
- **Receipts for Codex subagents are not there.** They would need Codex's `SubagentStop` hook with the subagent's own transcript,
  a reader for Codex's session files (which its documentation calls *not a stable interface for hooks*) and the results of its
  spawn and wait tools.
- **Verifying it for real**, once you have installed Codex CLI yourself and signed in a **test** account in a folder of its own:

  ```
  node scripts/e2e-si-codex.mjs <orchestra.exe> <scratch folder> <test CODEX_HOME> --preflight
  node scripts/e2e-si-codex.mjs <orchestra.exe> <scratch folder> <test CODEX_HOME>
  ```

  The first line only says what is missing (Codex CLI absent, too old for these hooks, hooks turned off, test account not
  signed in) and starts nothing. The second opens a separate Orchestra with its own data folder, one Codex terminal in a scratch
  repository, and types three prompts: a trivial question (must not be held), a small edit of an ordinary file (must not be
  held) and an edit under `net/` (must be held once until Second Opinion is consulted). It prints each check as PASS or FAIL and
  writes `result.json` in the folder of the run (a new one inside the scratch folder; the script prints it). It spends a few thousand tokens of that test account; the script itself writes
  nothing in the account's folder (Codex keeps its sessions there as always). It runs Codex without approvals in the scratch
  repository, so Orchestra also passes Codex's flag that skips the hook review; add `--review` to go through *Hooks need
  review* by hand instead (only the first prompt is run then). `--help` lists the options. Until this has passed, nothing above
  is known to work with a real Codex.

<!-- agents-x (agy-x): Antigravity section -->
### Antigravity terminals (opt-in plugin)

The mode and the [guard rules](#guard-rules) also reach **Antigravity** (`agy`) terminals, through a small plugin for the agy CLI
that you install per account. Orchestra never installs it by itself.

- **Why a plugin**: Antigravity loads hooks only from its own configuration folder; Orchestra cannot hand them over when it starts
  the terminal, as it does for Claude Code. This is the one place where Orchestra writes inside an agent's configuration, and it
  does so only when you press the button.
- **Install**: **Settings → Addons → Antigravity: Orchestra hooks** lists your Antigravity accounts. **Install Orchestra hooks**
  writes one folder, `.gemini\config\plugins\orchestra\` inside that account's folder (your user folder for the default account),
  with four files: `plugin.json`, `hooks.json`, `hook.cmd` and `.orchestra-install.json` (the note of which folders the install had
  to create). The card shows the exact path. Nothing else is changed: no settings file, no other plugin. The account must have
  been opened with Antigravity at least once.
- **Remove**: **Remove** on the same card deletes those files and the folders the install created, so the configuration is byte
  for byte what it was. Files you added to that folder yourself are kept. Deleting the folder by hand has the same effect.
- **Your edits are kept**: `.orchestra-install.json` also holds a SHA-256 of each file Orchestra wrote. If you edit one of them (for
  example to adapt `hook.cmd` to a new agy), the card says *installed, with files you edited* and names them. **Update** and
  **Remove** then ask first and copy your files to `agy-plugin-backups\<account>\<time>\` in Orchestra's data folder before
  replacing or deleting them (the toast gives the path); a plugin you did not edit updates without asking. An install that was
  interrupted shows *partly installed* and **Install** finishes it.
- **Restart once**: agy reads its plugins when it starts, and a terminal gets Orchestra's variables when it is opened. Restart the
  account's Antigravity terminals after installing or removing; one that was already open and is in the mode says
  **restart to apply**.
- **Only in Orchestra's terminals**: `hook.cmd` exits at once unless the three variables that Orchestra sets on its own Antigravity
  terminals are present (`ORCHESTRA_AGENT_HOOKS`, `ORCHESTRA_AGENT_HOOK_EXE`, `ORCHESTRA_AGENT_HOOK_DIR`). An `agy` you start in
  any other terminal, and the `agy` a Second Opinion consult launches, run as if the plugin were not there. The plugin holds no
  path of its own: the variables say which Orchestra answers, so it never goes stale when Orchestra is updated or moved.
- **What it does there**: the same checks as in Claude Code, by the same code. A turn that calls for a consult is held once with
  the reason; a **block** rule refuses the tool call with your message; the SI button, the second status line and the agent tree
  show the same states. The level is chosen the same way (the SI button, the account's default on the card, the global default).
- **Differences from Claude Code**:
  - agy cannot attach a note to a tool call: the note of a **warn** rule, like the mode's reminder, reaches the agent as a system
    message with its next step.
  - Orchestra never approves a tool call in your place: when no rule objects it says nothing, and agy's own permission flow
    decides as usual.
  - A turn that ended in an error (quota, network) or that you cancelled is never held.
  - Inside Antigravity subagents the rules apply and the mode asks for nothing.
  - [Subagent receipts](#subagent-receipts) are not available for Antigravity.
  - In agy, Second Opinion's `ask` and `ask_panel` are reached through its `call_mcp_tool` tool; the mode's texts tell the
    agent how. As with any agent that is asked to consult, the Second Opinion addon must be installed for that account.
- **How far it is verified**: for now every line of the card, and the mode line of an Antigravity terminal, says
  **experimental (not verified live)**. What has been seen for real is one session of the installed agy 1.5.26 with this
  plugin answering, run on its own (headless, outside an Orchestra terminal, in a configuration folder of its own): the
  mode's notice reached the agent, a **block** rule refused a write with its message and nothing was written, the turn
  that changed a file under `net/` was held once, the agent consulted Second Opinion through `call_mcp_tool`, and the turn
  then ended as consulted. What agy sent to the hooks in that session is kept and replayed by the tests, and through the
  plugin as the card installs it in an Orchestra terminal, where the indicator goes through *consult due*, *consult
  requested* and *consulted*. Not seen in a real session yet: those turns typed in an Orchestra terminal from start to
  end, the refusal to launch agents before the plan is consulted, subagents, the same test failing twice, and the note
  of a **warn** rule.
- **What it relies on**: agy telling its hooks the result of each tool call. agy 1.5.26 does; its documentation does not
  promise it. With an agy that does not, a consult is never counted (after its one hold the turn is let go and shown as
  **unvalidated**) and a failing test goes unnoticed; the rules work the same.
- **Verifying it for real** costs four short model turns of the Google account signed in on this machine (cheapest
  model by default):

  ```
  node scripts/e2e-si-agy.mjs <orchestra.exe> <scratch folder> --dry --replay
  node scripts/e2e-si-agy.mjs <orchestra.exe> <scratch folder>
  ```

  The first line spends nothing: a separate Orchestra with its own data folder and a scratch agy configuration folder,
  the plugin installed and removed with the card's buttons, and the recorded session replayed through it. The second
  also types four prompts in an Antigravity terminal (a trivial question, a small edit, a write a block rule forbids,
  an edit under `net/`) and prints each check as PASS or FAIL; `--floor=0.06` stops before a turn when less than that
  fraction of the weekly quota is left. Neither writes in your real agy configuration (checked file by file).
- If anything goes wrong (Orchestra is closed or was moved, a file cannot be read), the agent simply continues. The decisions are
  in the same `si/hook.log`: the mode's lines look as they do for Claude Code, and what the adapter decided without the mode (a
  rule's refusal or note, a turn that ended in an error) is marked `"agent":"agy"`.

## Consumption

**Consumption** in the top bar shows where the tokens of Claude Code go, computed from the transcripts on this PC (nothing is sent).

- Pick **Today**, **7 days** or **30 days**, and the unit: *Input-token equiv.* (one plain input token of the model that used it) or
  *USD (estimate)* at API prices. Breakdowns by origin (reads, Bash, fixed base, skills and memory, output, thinking), session,
  project, model and subagent.
- **Advice** cards are sorted by estimated saving. Each one says what to do, the saving as "before → after" and the assumption it
  makes; **Hide** dismisses one, **see its row** jumps to the data behind it.
- The chart button in a pane header opens the same analysis for that pane's session, next to the terminal.
- **Copy report for your AI** copies a Markdown summary (short or full) to paste into a chat. Agents can get the same report from
  Orchestra's MCP server with the `usage_report` tool.

![Consumption view](screenshots/consumption-view.png)

### Search past sessions

At the top of **Consumption**, **Search past sessions** searches what you and your agents wrote in earlier sessions: Claude Code,
Codex and Antigravity, every account Orchestra detects. Click a result to read the stretch of the session around it.

- **What is indexed**: your messages, the agents' replies, tool calls (name and a short input) and tool results (first 1,500
  characters), with date, account, project folder and whether it was a subagent. Injected text that repeats in every session
  (system reminders, CLAUDE.md, environment blocks) and thinking are left out.
- **Where**: a local SQLite index in `history/index.sqlite` in Orchestra's data folder, about 30 MB per GB of transcripts and at
  most 1 GB (the oldest sessions are dropped first; `ORCHESTRA_HISTORY_CAP_MB` changes the cap and `ORCHESTRA_HISTORY_MAX_DAYS`
  indexes only recent sessions; `ORCHESTRA_HISTORY_INDEX=off` turns the index off). Indexing pauses while that drive has less than 5 GB free. It is built in the background a few
  seconds after start and then updated every few minutes, reading only files that changed. Keys, tokens and e-mail addresses are
  removed **before** indexing, and results show `~` for your home folder and the account name for account folders; nothing is
  sent anywhere.
- **Query syntax**: plain words (all must appear; if nothing matches, any of them), `"an exact phrase"`, `word*` for prefixes and
  `OR` between alternatives. Accents and case are ignored, so `programacion` finds *programación*.
- **Agents** get the same search from Orchestra's MCP server: `search_history` (with filters by account, project, dates and who
  wrote it) and `read_history` to read more of a session. It complements an agent's memory notes; it does not replace them. Good
  questions for it: "how did we fix X last time?", "what exactly did the user say about Y?", "which command worked for Z?". The
  session making the call is left out of its own results.
- **Accounts**: results show the account name you gave in Orchestra (for example *Claude · Work*), never the folder. Claude
  accounts that share `projects` are told apart by the account recorded in each session.
- **Codex**: read from `sessions/` and `archived_sessions/` under each `CODEX_HOME`; this parser was built from Codex's documented
  format and has not been checked against a live install yet.

## Pasting images and copying

- **Paste an image**: with an image in the clipboard, `Ctrl+V` (or right click) in a pane pastes it. In a local pane Orchestra saves
  it as a PNG in a cache folder (cleaned after 24 hours, up to 25 MB) and types its path; in an SSH pane it uploads it to
  `~/.cache/orchestra-paste/` on the server and types the remote path. The upload goes to the server the pane is connected to:
  if its host was edited to point elsewhere, nothing is uploaded until you restart the pane. The path is typed only if the
  pane is still the same session (not reconnected, restarted or switched to another account meanwhile) and you are still on
  that pane and tab; otherwise a notice shows the path instead.
- **Drop files on a pane**: in a local pane Orchestra types their paths. On the SSH pane of a saved host or a quick connection it
  uploads them first, any type, into a private folder of their own on the server (`~/.cache/orchestra-paste/drop-…`, only you
  can read it) and types the remote paths, quoted for the shell. Up to 200 MB per file, 1 GB and 64 files per drop; folders are
  not uploaded this way (use *Files*), and a notice says what was skipped. Closing the pane deletes what it uploaded (except
  files you changed, or anything you added to that folder); leftovers are deleted after 3 days. If you switch pane or tab while it
  uploads, or the pane reconnects or restarts meanwhile, the paths go to the clipboard instead of being typed.
- **Copy**: `Ctrl+Shift+C`, right click with a selection, copy on select, or OSC 52 from a remote app all go through the system
  clipboard and show a short *Copied (N)* notice, or the error if it failed. In apps that capture the mouse (Claude Code, opencode)
  hold `Shift` while dragging to select.

## Agents that need you

`Ctrl+Shift+A` jumps to the next agent that is waiting for you, switching tab if needed; press it again for the next one. The
*Need attention* block in the sidebar lists them.

- **Marks.** A pane whose agent waits for you has a red frame. A pane whose agent **finished while you were not looking** keeps a
  green frame and a *finished* badge until you focus it (or it starts working again); its tab, if it is not the active one, gets a
  green dot and a green tint. A tab with an agent waiting is tinted red and shows how many wait.
- **Sounds and notices** (Settings → Agents) are quieter: nothing sounds or pops up for the pane you are looking at (the focused
  pane of the active tab, with Orchestra in front), and *finished* only counts after at least 3 s of work (with the default 2 s
  scan, two scans in a row seeing it work), so a quick blip is silent.
- **Taskbar.** With Orchestra behind other windows, its taskbar button flashes while an agent waits, also when you leave
  Orchestra with one already waiting, until you come back or nothing waits any more. Settings → Agents → *Flash the taskbar while
  an agent waits* turns it off. When Orchestra is hidden in the tray there is no button to flash: only the notification shows.
- **Windows notification.** With *Notify when an agent needs permission* on and Orchestra not in front, a notification says which
  agent waits (at most one per pane every 30 s). **Clicking it** brings Orchestra to the front on that pane, switching tab if
  needed. Windows only reports the click while the notification is on screen, not from the notification center.

## Quitting

The window's close button (also Alt+F4 and the taskbar's *Close*) hides Orchestra to the tray while terminals are running, if
*Hide to tray* is chosen in Settings → General; your terminals and open file editors stay as they are. Otherwise it quits, the
same as **Quit** in the tray icon's menu. Before quitting, Orchestra:

- waits for a file save that is on its way;
- lists the files open in the editor (Files drawer) with unsaved changes: **Save and quit**, **Quit without saving** or **Cancel**.
  If a file cannot be saved (it changed on the server, the host changed, the save failed), nothing quits and its editor says why;
- with *Ask before closing a running pane* on, says how many agents are working or waiting for you (they stop when Orchestra
  quits; Claude sessions kept alive on a server keep running there and reattach next time) and asks to confirm;
- writes its state (tabs, panes, settings) and waits until it is on disk. If that fails, it says why: **Try again**, **Quit
  anyway** (losing what changed since the last good save) or **Cancel**.

Then it closes SSH tunnels, server metrics, SFTP transfers and pending logins, stops every terminal (a few seconds at most) and
releases its data folder. If the window does not answer within 5 seconds (it hung), Orchestra quits without it, and unsaved
editor text is lost. Signing out of Windows or shutting it down does not go through these questions: save your files first.

## Updates

The installed version checks the GitHub releases at startup and every 6 hours (Settings → General: turn it off or *Check now*).
When there is a new version the top bar shows it; **Update** shows the release notes, warns if agents are working or SSH sessions
are open, downloads the installer and checks its signature. Then it asks about unsaved files and saves the state exactly as
quitting does (see [Quitting](#quitting); *Cancel* installs nothing and keeps the update offered), installs it and restarts
Orchestra (Claude sessions are restored). If the installer cannot start (for example the permission prompt was declined),
Orchestra restarts on the current version. The
portable exe only offers to open the download page. Versions 0.2.0 and 0.3.0 have no updater: install 0.4.0 by hand once.

## Themes

Settings → Terminal → **Color theme**. There are 21 built-in themes (dark and light) and applying one affects every open terminal at
once.

- **Import**: *Import theme file…*, drop files on the zone, or **Paste theme text**. Supported: Windows Terminal color schemes
  (`.json`), iTerm2 (`.itermcolors`), Alacritty (`.toml`) and Orchestra JSON. Files over 256 KB are refused. Ready-made themes:
  windowsterminalthemes.dev and iterm2colorschemes.com. Orchestra warns about low contrast or missing colors.
- **Export**: select a custom theme, then **Export** (downloads a JSON file) or **Copy JSON**. Custom themes can also be renamed and deleted.

Fonts (with an installed-on-this-PC check), cursor, scrollback and the rest are in the same tab. Settings → General holds the accent
color and the language (English / Español / System default).

**Fonts that come with Orchestra.** **Cascadia Code** (the default), **JetBrains Mono** and **Fira Code** are bundled (SIL Open
Font License), so a terminal looks the same on any PC whether they are installed or not; they are always in the font list. The
bundled copy is used even when the font is also installed. Cascadia Code is Microsoft's complete file; JetBrains Mono and Fira Code
cover Latin, Cyrillic, Greek, box drawing and the like;
other characters (Powerline symbols, Arabic, Hebrew…) come from the next fonts in the list (Cascadia Mono, Consolas…), and italics
are drawn slanted (a *Nerd Font* variant, which has its own name, is not affected). Emoji and other wide characters take the same number of columns as in the console and in
Claude Code (Unicode 15 widths by grapheme, so `🖥️` and `⚠️` are two columns), and full-screen programs redraw without leftovers.

## Backup and restore

Settings → Data → **Full backup**.

- **Export everything → Save to file…** (or **Copy**): one JSON file with your **settings, SSH hosts, accounts (with their
  tags), themes and workspaces** (layout and panes).
- **Fixed file → Export now**: pick a file once with **Choose file…** (for example `G:\My Drive\Orchestra\orchestra-backup.json`
  in your Google Drive folder, which Drive then uploads by itself) and from then on **Export now** overwrites it in one click. The
  file it replaces is kept once as `orchestra-backup.previous.json`. **Change…** picks another file, **Forget** stops using it (the
  file stays). Orchestra remembers the path itself (in `backup-targets.json` in its data folder); it is not a setting, so a backup or
  a pasted JSON never changes where it writes. Only `.json` files in an existing folder are accepted, never inside `.ssh`,
  `.claude…` or similar credential folders.
- **Not included**: saved passwords and key passphrases (they stay in Windows Credential Manager), your Claude / Codex / opencode
  logins and tokens, the usage-query switch, and the live state of open panes. On the new computer you enter the passwords again and
  sign in to each agent again, or use the encrypted backup below.
- **Agent environment variables**: the box under the export buttons lists the names of your own variables (Settings → Agents and
  each account; never their values). Their values are **left out** unless you tick **Include their values in this export**, which
  counts for the next export only (Save, Copy, Export now and *Copy settings as JSON*, which otherwise leaves the variables out) and
  then clears itself. (The encrypted backup below has its own box, ticked by default.) Leaving them out is the
  recommended choice: an import keeps the variables already on that computer. Variables whose name looks like a secret (`…TOKEN`,
  `…PASSWORD`, `…_KEY`…) are never exported. The code-mode and subagent switches always travel.
- **Every export is checked**: Orchestra reads the file back the way an import would before saving it. If an import would refuse it
  (for example over the 5 MB limit), nothing is written and the message says why; if an import would leave something out, the file is
  saved and the message names what. Up to 500 tabs with 256 panes each fit (a saved or recently closed tab keeps at most 64).
- **Import everything → Choose file…** (or paste the JSON and **Read pasted backup**). The file is checked first and a summary lists
  what it contains with a checkbox per section. Choose **Merge** (add what is missing; duplicates are skipped) or **Replace** (the
  ticked sections become the file's; running terminals in replaced workspaces are closed; needs a second click).
- Only import backups you made yourself: workspace panes **launch the commands stored in the file**. Orchestra warns while
  *Workspaces* is ticked.
- A plain backup never brings **Agent access** (MCP): imported hosts keep the level they already have here (same host, same address)
  or get *None*. Turn it on again by hand in the host dialog. Remote Claude panes come back as plain SSH panes of their host, in tabs
  and saved tabs, without their conversations. The encrypted backup can bring all of that back (below).
- **Safety copy before an import.** Before *Import selected* or *Replace selected* changes anything, Orchestra saves a copy of your
  current state in `%APPDATA%\dev.orchestra.app\backups\state-<time>.json` (the `backups` folder next to `state.json`; with
  `ORCHESTRA_DATA_DIR`, inside that folder) and keeps the **last 5**. The result line shows the file's path. If the copy cannot be
  written, nothing is imported. To go back: quit Orchestra, copy that file over `state.json`, and start Orchestra again.
- **Done means saved.** The import reports success only once the restored state is on disk. If it can't be written, the message
  says so: the import is in the window but not saved yet; press **Retry** in the save banner (until then, restarting brings back the
  previous state).
- The copy is the same as `state.json`, so treat it the same way: it is **as sensitive as `state.json`** and lives next to it. It holds
  your custom agent environment variables exactly as you typed them (an `ANTHROPIC_API_KEY` you set there is in it too). Saved
  passwords, passphrases and tokens are never in it (they stay in Credential Manager), and an import that wrote some is not undone
  by the copy: hosts the import pointed elsewhere come back without their saved secret, so type it again. A variable you delete
  from the settings can remain in the last 5 copies; delete the `backups` folder to remove them.

### Encrypted backup (with saved secrets)

Opt-in, next to the plain export: **Encrypted backup, with saved secrets**.

- **What it adds**, for a 1:1 copy of your setup on another computer: the same content as *Export everything* plus your saved **SSH
  host passwords and passphrases**, the **passphrases of keys in `~/.ssh`** saved by the key manager, the **Second Opinion
  OpenRouter key**, **remote Claude panes whole** with their **conversations** (tabs and saved tabs), the **recently closed tabs**,
  your **trust settings** (MCP access, skip permissions, remote Claude switches, each host's Claude settings) and the **known host
  keys** of your hosts.
- **Claude account tokens** only if you tick **Also include Claude account tokens** when exporting (off by default): anyone with the
  file and its passphrase can use those accounts until you revoke the tokens.
- **Agent environment variables**: here **Include their values in this export** (its own box, with the same list of names) is
  **ticked by default**, so the encrypted file is a 1:1 copy; the values are encrypted with it. Untick it to leave them out of one
  export; it is ticked again for the next one.
- **Saved-tab links**: a tab linked to a saved tab stays linked after a restore (with *Keep saved tabs up to date* on, only while the
  restored tab still matches its saved copy). *Merge* links it only to the saved tab it brought in, never to one you already had.
- **Never included**: SSH private keys, local Claude / Codex / opencode / Antigravity sign-ins and local conversations. On the new
  computer, copy your keys and sign in again.
- **Export**: type a passphrase twice (at least 12 characters with 6 different ones; avoid runs like `abcd`, the word "orchestra" and
  your host names) or press **Generate** for a random one, then **Save encrypted…** and pick where. The file is
  `orchestra-backup-YYYY-MM-DD.orchbak`. Orchestra never stores the passphrase: write it down somewhere safe, because without it the
  file cannot be opened and nobody can recover it.
- **Fixed file → Export now** works here too, with its own `.orchbak` file: the passphrase fields above are still required each
  time (never stored), and the replaced file is kept as `….previous.orchbak`.
- **Readable header**: the file says when it was exported and, unless you turn off **Show this PC's name in encrypted backups**, on
  which PC. The import screen shows that before asking for the passphrase (*"Exported 2026-12-09 10:11 UTC on DESKTOP-1, according to
  its header"*) and confirms it once the file decrypts; a changed header makes decryption fail. Anyone who has the file can read
  those two things, nothing else. Files made by older versions still open (the date shows after decrypting); older versions of
  Orchestra cannot open files made by this one.
- **Import**: **Choose file…** (or paste the file's text) in *Import everything*. Orchestra sees it is encrypted and asks for the
  passphrase; a wrong passphrase or a modified file says so and imports nothing. Then the usual summary and checkboxes appear, plus
  **Saved secrets** with how many of each kind the file has.
  - Host passwords and passphrases are restored only for the SSH hosts you import (tick **SSH hosts** too), and only when the host
    has the same address, user, port, jump host and access method.
  - **Merge** adds secrets that are missing and never overwrites one an existing host already uses; **Replace** overwrites the saved
    secrets that the file also has (Orchestra warns).
  - The **Second Opinion OpenRouter key** has its own checkbox, off by default: tick it only for a backup you made yourself.
  - **Claude account tokens** have their own checkbox, off by default. A token goes only to an account the import adds (or, when
    merging, the same account here if it has no token yet).
  - **Also restore trust settings (only for backups you made yourself)**, off by default, lists everything it would turn on:
    settings, each host's MCP access, Claude status, shared account and default arguments, remote Claude panes (with the server and
    account whose token they send) and their arguments, and the host keys it would trust (with their fingerprints). It applies only
    to hosts this import adds. Without it, remote panes come back as plain SSH panes and nothing of that is turned on. With it,
    remote panes come back as they were but wait for a click on **Start**. Jump hosts' keys are not included: connect to them once.
  - A key passphrase is restored only if the same key (same fingerprint) is in `~/.ssh` on this computer; copy your key files first.
  - The decrypted secrets wait at most 10 minutes for **Import selected**; **Discard** drops them.
- Treat the file and its passphrase like the passwords themselves: anyone with both can read them. See
  [SECURITY.md](SECURITY.md#encrypted-backup-with-saved-secrets) for the format and the threat model.

![Full backup in Settings → Data](screenshots/settings-data-backup.png)

The same tab can copy your settings as JSON and import them on another computer (*Copy settings as JSON* / *Import settings from
JSON*; workspaces and hosts are not included), open the data folder, and **Reset ALL settings** (workspaces, hosts and accounts are kept).

## Troubleshooting

| Problem | What to check |
|---|---|
| **Terminal colors look wrong, washed out or unreadable** | Pick another theme in Settings → Terminal → *Color theme*. A custom theme may have been imported with missing colors (Orchestra fills them from the default and warns about low contrast). Programs that draw their own colors still use them. |
| **Windows says "Windows protected your PC" (SmartScreen)** | The binaries are not code-signed. If you downloaded them from this repository's Releases page, choose *More info → Run anyway*. |
| **The window is blank or Orchestra does not start** | Orchestra needs the Microsoft Edge WebView2 runtime. It is part of Windows 11 and current Windows 10; if it is missing, install the "Evergreen Runtime" from Microsoft. |
| **An SSH pane says `ssh` is not recognized** | The OpenSSH client is missing or not on the `PATH`. Install it from Windows → Settings → Optional features → *OpenSSH Client*, then open a new pane. |
| **Saving a password fails: "Credential store unavailable" or "Could not save to Windows Credential Manager"** | Orchestra uses the Windows Credential Manager of your user. Check that you are signed in to a normal Windows session and that the Credential Manager is not blocked by policy. Without the vault you can still use ssh-agent or a key without passphrase. |
| **The git chip does not appear** | Install Git for Windows and restart Orchestra (Settings → Terminal → Git says when `git` is not found). The chip is only for local panes and can be switched off. |
| **Server metrics show `n/a`** | Hover the item for the reason: host key not trusted yet (open a normal pane first), needs interactive login, not a Linux server, or the server is unreachable. |
| **A host with a saved password will not connect after a restart** | Panes restored at startup are not host-key-scanned and fail if the key is no longer in `known_hosts`. Use the pane's restart button to go through the confirmation dialog again. |
| **Claude/Codex/opencode account says not signed in** | Settings → Accounts → *Sign in*, then *Check sign-in*. Usage bars need a Claude account. |
| **Opening Orchestra again only shows the running window** | Intended: one Orchestra per data folder. A second launch (Start menu, shortcut) brings the running one to the front, also from the tray. If the running one does not answer within 10 seconds, a message says so: quit it from the tray icon (or Task Manager) and choose **Retry**. To run a second, separate Orchestra, see the next row. |
| **Running a second Orchestra (testing, a separate profile)** | Start it with `ORCHESTRA_INSTANCE=<name>` (letters, digits and `-`; data in `%APPDATA%\dev.orchestra.app-<name>`) or with `ORCHESTRA_DATA_DIR` set to a new, empty folder. That instance has its own data, its own saved secrets (Credential Manager service `dev.orchestra.app-<name>`), window profile and paste cache, and shows its name in the title bar, the tray tooltip and a badge in the top bar. A data folder that an older Orchestra already used keeps the normal saved secrets (it is a portable profile, not a separate instance). Its MCP server takes another port when 47821 is taken (Settings → MCP says so). What Orchestra writes into agent accounts (Claude themes, the Antigravity plugin) is per Windows user and shared. |
| **"Your saved state is damaged" (or can't be read, or is from a newer Orchestra) when Orchestra starts** | `state.json` (your tabs, hosts, accounts and settings) could not be loaded, and nothing has been changed. Choose **Restore** on a previous copy (Orchestra keeps the last 5 valid states in `recovery\` inside the data folder, plus the safety copies made before backup imports), **Start with an empty workspace**, **Try again** (after closing what held the file, fixing its permissions or updating Orchestra), **Open data folder** or **Quit without changing anything**. Whatever you choose, the current file is kept in `recovery\damaged-<time>.json` (last 3). After a restore, saved SSH passwords and key passphrases are asked for again. |
| **"Your changes could not be saved"** | A banner at the top: Orchestra could not write `state.json` (disk full, the folder became read-only, another program holds it). It keeps your changes and tries again; **Retry now** tries at once. The banner goes away once a save succeeds. |
| **"Orchestra cannot lock its data folder"** | Orchestra refuses to start when it cannot make sure no other copy uses the same data folder. Check that the folder exists and you can write to it, that `instance.lock` in it is a normal file (not a folder), and that no antivirus, backup or sync tool blocks it; then choose **Retry**. There is no setting to start without this check: if the folder is on a drive that cannot lock files, use a local folder (`ORCHESTRA_DATA_DIR`). |
| **Starting over** | Close Orchestra and move `%APPDATA%\dev.orchestra.app\` aside (or try a clean profile as a separate instance, row above). Saved passwords stay in Windows Credential Manager under `dev.orchestra.app`. |
| **F5 or Ctrl+R does nothing outside a terminal** | Intended: reloading the window would close every terminal view. Inside a terminal they still reach the program (Ctrl+R is reverse search in most shells). The browser's own right-click menu (with *Refresh*) is not shown either; text fields keep theirs. |

Found a bug? [Open an issue](../../../issues/new/choose) with your Orchestra version (Settings → Data, bottom of the page), what you
did and what you expected. Do not paste secrets.
