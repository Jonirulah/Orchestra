# Changelog

All notable changes to Orchestra are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
the project follows [Semantic Versioning](https://semver.org/) (0.x: anything may change between minor versions).

## [Unreleased]

### Added
- **Use the system title bar** (Settings → General, off by default): brings Windows' own title bar back, as before. It applies at
  once, and a window that starts with it on shows it from the first moment.

### Changed
- **One title bar.** Windows' title bar above Orchestra's top bar is gone: minimize, maximize / restore and close sit at the right
  end of the top bar (46 px Windows 11 buttons, red close), like VS Code or Windows Terminal. The bar's empty space and the sidebar
  header (logo and name) drag the window, a double-click maximizes or restores it, and Aero Snap, Win+arrows, Alt+Space, the
  resize borders, the shadow and the rounded corners keep working. Close does exactly what the old X did (hide to the tray while
  terminals run, if so set; otherwise quit). The buttons stay usable over dialogs and drawers, and the side drawers now open below
  the bar. In a narrow window the top bar's buttons show their icons only.

### Security
- **The remote token handshake stops when the window can't see the pane** (audit P-11, TERM-07). The marker watch no longer sees
  output the window's channel refused: a refused delivery, a replaced, closed or killed process, or a reloaded window (as soon as
  the new page starts) revokes the handshake at once (its agent variables wiped). A close while the vault is being read writes no token, only the line that ends
  the remote read. The token and the line typed with it are wiped from memory when no longer needed. The test that claimed this
  before used a panicking destination; it now uses one that refuses like a real failed channel, plus one that fails on the
  marker's own batch.

### Fixed
- **The window got slower and slower after hours open.** A bug in WebView2's compositor: at some point it stops cleaning up after
  finished animations and walks all of them on every frame. A window open for 43 h on a 279 Hz monitor had 560,000 of them and its
  compositor used a whole core. Orchestra now resets it every 10 minutes, when keyboard and mouse pause and no
  field or menu is open: a gap of 12-17 ms, and terminals keep running.
- **Quitting no longer loses unsaved files or the last state change** (audit P-07: UI-06, ENG-10). The window's close (when it
  does not hide to the tray), the tray's *Quit* and installing an update now ask first about files open in the editor with unsaved
  changes (*Save and quit*, *Quit without saving*, *Cancel*), wait for a file save on its way, ask about busy agents with *Ask
  before closing* on, and quit only once Orchestra's state is written to disk (a failed write offers *Try again*, *Quit anyway*,
  *Cancel*). An update now downloads first and only then asks and installs; cancelling installs nothing. If the installer cannot
  start, Orchestra restarts on the current version.
- **Every way of closing a pane asks the same** (audit P-08: UI-05). The *Close* button of a dropped or exited connection, the
  sidebar's × (host sessions, background panes, agents tree), a detached session's *End* and Ctrl+Shift+W now go through one
  decision: a kept-alive (tmux) session always asks before it is ended on the server, also with *Ask before closing* off and
  also after its connection dropped (one click used to end it). A double-click no longer confirms, and the confirmation is shared
  by every place that shows the pane. Closing a tab still only detaches its kept sessions (reopening the tab reattaches them).
- **One shutdown for quitting and for updates** (audit P-25: ENG-02, SEC-I05, TERM-09). Installing an update used to stop only MCP
  and server metrics; it now also closes SSH tunnels, SFTP transfers and pending logins, like a normal quit. Both now also stop
  every terminal (each process tree, a few seconds at most), refuse new terminals and ssh processes while closing, refuse state
  writes after the final one, and release the data folder's lock last. Kept-alive tmux sessions on servers keep running.
- **A closed, restarted or sleeping pane can no longer get a process it doesn't show** (audit P-09: TERM-02, TERM-10, TERM-11).
  Each pane terminal has a life and each launch an id shared with Rust: a launch still preparing (a slow host-key check, a
  conversation lookup) when its pane is closed, launched again or put to sleep never spawns, and Rust refuses it too. *Restart* no
  longer recreates a pane that was closed. The exit of the process a restart replaced no longer ends the new one, and a command
  that exits before the window attaches is shown as exited, not running. Every launch ends with a result: a refused relaunch (a
  remote account without its token) leaves the pane on its previous process if that one still runs, a failed one shows exited
  (never stuck on "starting"), a failed wake puts the pane back to sleep, and an automatic reconnection whose relaunch fails
  stops with a reason instead of hanging.

## [0.7.0] - 2026-12-15

### Highlights

Most of this release comes from the contributions of **YisusOnDev** (Jesús T.): 41 pull requests that make Orchestra much better for people who live on SSH servers.

- **Remote work, first class:** Claude, Codex and opencode on SSH hosts with folder, name and arguments per pane; an account's own Claude login on a server; kept-alive (tmux) sessions you can detach, reattach, hibernate and switch account on a usage limit; panes that follow `/clear`, `/resume` and `/rename`; server load shown in each pane.
- **Files and logins:** double-click a file to edit it; log in (password, passphrase, 2FA) from the Files drawer; drop any file on an SSH pane; the editor never saves in place without asking.
- **Workspace:** new-session dialog (`Ctrl+Shift+N`), automatic and 1 + 2 layouts, move panes between workspaces, swap panes with the keyboard, reorder workspaces, arrange or hide sidebar sections, quota footer, saved tabs that keep their conversations, command palette listing open panes.
- **SSH hosts:** country flags with network info, buttons on host rows, nested folders, import from `~/.ssh/config` or a file, open sessions listed under each host.
- **Backups and safety:** 1:1 encrypted backup (format 2), safety copy before an import, plain backups leave agent secrets out, MCP secrets never on a command line, a damaged state is never replaced by an empty workspace, saves are acknowledged and never overlap, and a long list of audit fixes (rotation, hibernation, Files drawer, transfers).
- **Smoother:** terminals stay responsive under heavy output, bundled terminal fonts, quieter sounds, separate instances per data folder, "finished and not seen" mark, taskbar keeps flashing, clicking the Windows notification focuses the pane.

The full list follows.

### Added
- **Never hibernate local panes with busy child processes** (Settings → Agents, shown when hibernation is on, off by default): a
  local Claude pane in which a process was started after Claude (a dev server waiting for requests, a test watcher) is never
  hibernated automatically, even when that process uses no CPU.
- **New session dialog.** A **+ Session** button in the top bar, `Ctrl+Shift+N`, *New session…* in the command palette and in
  every empty cell open one dialog for a new pane: **Where** (this PC or a saved host), **What** (Claude Code, the other agents
  you have accounts for, plain Codex, a shell; on a host Claude, Codex, opencode or the SSH shell), the **folder** (*Choose…*: the
  folder picker here, a small folder browser over SFTP on a host), the **name** (the folder's, numbered when one with that name is
  open), the **conversation** (new, or *Resume one…* from the saved ones in that folder; on a host, one still running kept alive
  is reattached), the **account** (automatic, a tag or an account; on a host the same choices as *Open Claude here*, the server's
  own login and its login accounts included), **keep alive**, **skip permissions** and the **arguments** (on a host, starting from
  its defaults). It remembers the last place and, per place, what, folder, account and keep alive, so a repeat is just Enter (a
  host's own default account and folder still come first). Choices that can't be used say why (for example *remote Claude is off
  in Settings → Agents*). It replaces the *Folder, name and arguments…* dialog of *Open Claude here*, which now opens it preset to
  that host. Ported from Whip.
- **Country flags for SSH hosts.** Each host in the sidebar (saved hosts, quick connections and the *From ~/.ssh/config* list) shows the flag of the
  country its address is in; the flag's tooltip gives the country, the network (`AS13335 · Cloudflare, Inc.`) and the address.
  Where a host really goes is asked to ssh itself (`ssh -G`, which reads the config and never connects); the host name it gives is
  resolved with the system resolver (a DNS query, as when ssh connects) and the address is looked up in the DB-IP Lite databases
  built into the app; no address goes to any geolocation service. Hosts behind a jump host, hosts `ssh -G` can't answer for, every
  host while the ssh config has `Match exec` or `CanonicalizeHostname` (ssh -G would run or resolve something), and local names (single-label, `.local`, `.lan`, `.home.arpa`, `.internal`, `.localdomain`) are not resolved and get nothing. Private,
  Tailscale, loopback and link-local addresses get a neutral network mark. Failed names back off (15 min → 1 h → 6 h → 24 h);
  only rows on screen are looked up (none while the sidebar or the SSH section is hidden or folded, none in a folded host folder).
  On by default; Settings → SSH keys → *Host list*.
  Flags: `country-flag-icons` (MIT), loaded on demand. Data: IP Geolocation by DB-IP (CC BY 4.0), refreshed by
  `scripts/geoip-update.mjs` before each release.
- **Buttons on SSH host rows.** Hovering (or tabbing to) a saved host shows **Claude here** (with remote Claude on: the host's
  default where a click on the row would open it, otherwise the *Open Claude here* choices; Shift+click for *Folder, name and
  arguments…*; right-click for every choice), **Shell**, **Edit** and **Delete** (a second click confirms; not while the host has
  open sessions). An unsaved quick connection gets **Shell** next to its save button. The open-sessions count now sits at the
  row's right end.
- **Fold or hide the hosts from ~/.ssh/config.** Their header at the end of the SSH section now folds like a host folder (click,
  keyboard, right-click for *Collapse* / *Hide these hosts*), and the SSH menu (*Sort, folders, import / export*) has *Show hosts
  from ~/.ssh/config*. While you type in the filter a folded list opens; a hidden one stays hidden, and a line says how many of
  its hosts match, with *Show*. *Import from ~/.ssh/config…* works either way. The choice is kept (`sshConfigView`). Folded or
  hidden, those hosts get no country-flag lookup, like a folded host folder.
- **Arrange the sidebar.** Settings → General → **Sidebar sections**: show or hide Active agents, Accounts, SSH hosts and Local
  terminals, and reorder them (Background can be moved but not hidden: it is the only list of parked panes, and it still only shows
  while one exists). Right-click a section header for *Collapse*, *Move up* / *Move down*, *Hide section* and *Sidebar layout…*;
  right-click an empty part of the sidebar for *Show hidden sections*. Which sections are collapsed is now kept across restarts.
  The layout is a normal setting: *Reset section* in General restores it (keeping what is collapsed), and it travels in plain and
  encrypted backups. The default is today's sidebar.
- **Quota footer in the sidebar** (off by default): a compact box pinned at the bottom with one line per Claude account Orchestra has
  usage data for (folder accounts and SSH-only ones; linked accounts share a line), its 5 h and 7 d bars, and the refresh button.
  Click it to open Settings → Accounts. Hidden while no account has data. The **Servers + quota** preset shows only the SSH hosts
  with this box below them.
- **Codex and opencode on SSH hosts.** *Open Codex here* / *Open opencode here* (and the *Agent* choice in *Open Claude here…*)
  run them on the server with their own login there: folder, name, flags, kept alive, hibernation by hand and restore like Claude. Orchestra
  learns each pane's conversation from the server and resumes it (`codex resume <id>`, `opencode --session <id>`). Nothing is
  installed and no account or token is sent. See [SECURITY.md](docs/SECURITY.md#codex-and-opencode-on-a-server-unreleased).
- **An account's own Claude login on a server.** In the host dialog, *Accounts signed in on this server* lets a Claude account run
  on that server with its own Claude login instead of its token: sign in once inside its first pane; Claude keeps the login in
  `~/.orchestra/claude-accounts/<id>` on that server (so, unlike a token, its credentials stay on that server's disk: a stated
  security rule change, see [SECURITY.md](docs/SECURITY.md#an-accounts-own-login-on-a-server-unreleased)). Conversations stay
  shared with the other accounts there; rotation, tags, kept-alive sessions, hibernation and restore work with it. *Sign out on
  this server* removes it there; removing the account does too. *Add account → Claude → SSH hosts only* (was *Token only*) no
  longer needs a token.
- **Conversation picker.** A new header button on Claude panes (local or on a server) lists the saved conversations of the pane's
  folder (name, summary, first prompt, date; filter as you type) and opens one **here** or in a **new pane**. A conversation another
  pane has open is shown but can't be opened twice.
- **Kept-alive sessions of a host.** Right-click a host → **Kept-alive sessions…** lists Orchestra's tmux sessions on that server:
  which pane shows each one, and for those no pane shows (closed tabs, another computer), **Reattach** or **End**.
- **Pane names.** Claude panes are named after their folder by default and take the name Claude gives the conversation (its
  terminal title); double-click a pane's title to rename it (any pane; empty goes back to the automatic name).
- **Log in from the Files drawer.** When the Files drawer, a transfer, the text editor, files dropped on an SSH pane, a pasted image
  or *Show Claude status from this host* need a password, a key passphrase or a 2FA code that is not saved, Orchestra asks in a
  dialog instead of failing with "needs interactive login". The answer goes only to that connection; a plain password can be saved
  in the vault once the login works (codes never). Cancel stops that ssh before it sends anything. Hosts behind a jump host,
  metrics, port forwards and agents keep the previous behaviour. See [SECURITY.md](docs/SECURITY.md#in-app-login-for-background-calls-unreleased).
- **1Password / agent keys by `.pub`.** A host whose key file is a `.pub` now gets `IdentitiesOnly=yes` with any login method, in
  the terminal and in background calls, so ssh offers only that agent key.
- **Saved tabs keep their conversations and remote panes.** Saving a tab keeps each Claude pane's conversation and remote Claude
  panes whole (account, tag, folder, name, arguments, kept alive); opening it resumes them, or goes to its tab if it is already open.
  *Duplicate* keeps remote panes too, with new conversations. **Open a copy** makes an unlinked tab from a saved one.
- **Saved tabs keep themselves up to date** (Settings → General, on by default; off after updating a state that already has saved
  tabs, which may be templates) and **recently closed tabs** (the last 20) reopen
  exactly as they were, from the saved-tabs list.
- **Panes that can't open as they were stay in the tab** (host or account gone, conversation already open elsewhere) with Retry,
  Go to it, New conversation here, Open as a plain SSH pane or Remove, instead of being dropped or turned into plain SSH panes.
- **Encrypted backup 1:1** (format 3): remote Claude panes with their conversations, closed tabs, trust settings and the known
  host keys of your hosts; Claude account tokens only with their own export checkbox (off by default). On import, tokens and
  **«Also restore trust settings»** have their own checkboxes, off by default; the trust one lists exactly what it turns on. Files
  of format 1 and 2 still import. See SECURITY.md (rule changes: tokens in the encrypted backup, MCP access and `claude` arguments
  restorable through that opt-in).
- **Hibernate Claude panes.** The moon button in a Claude pane's header closes Claude and keeps the conversation; **Resume**
  continues it. Settings → Agents → **Hibernate idle Claude panes** (off by default) does it by itself after 5 minutes to 2 hours
  with no output and no typing, only when Claude itself reports idle (never working or waiting for an answer, never with unsent
  text, never a kept-alive pane; on a server only with *Claude status*).
- **Detach a kept-alive session**: the moon on a kept-alive pane closes only the connection; Claude keeps running in tmux on the
  server, and **Reattach** or **End session** come back to it.
- **Make it live**: a Claude pane on a server that was not kept alive moves into tmux with the same conversation (anchor button,
  or **Resume kept alive** on a hibernated one). Checks for tmux 3.2 or later first and rolls back if the first launch fails.
- **Kept-alive panes switch account on a usage limit** too (same opt-in as other remote panes, and Orchestra's status line on the
  server): after a prompt, a finished turn and a status line at 99 % or more, Orchestra reads the session's screen and acts only on
  the usage-limit notice. See SECURITY.md (rule change).
- **Machine load in each pane.** Settings → General → **Show machine load in each pane** (off by default) adds a thin line under every
  visible pane with the CPU, RAM and GPU/VRAM of the machine it runs on: this computer for local panes, the server for SSH hosts with
  *Show server metrics in the status bar and pane footers* on (the same connection the status bar uses, read once per server and only while one of its
  panes is on screen). Other SSH panes show a hint, never local numbers. The status bar and the footers now share one local sampler,
  which also keeps the bar's disk and network rates right while the Settings preview is open; it is released (with its history) when
  neither uses it any more.
- **Claude on SSH hosts: folder, name and arguments per pane.** *Open Claude here* → **Folder, name and arguments…** asks for the
  account, the folder on the server, a name, keep alive, **Skip permissions** and free `claude` arguments (flags with `=` values;
  the ones Orchestra manages are refused, here and again in Rust). The pane keeps them for every restart, reconnection, account
  switch, rotation and restore. The host dialog has the defaults a plain click uses (**Skip permissions by default**, **Default
  claude arguments**; never exported or imported), and the dialog can save its choice as those defaults.
- **Server's own login**: run the `claude` already signed in on the server, with no token, as a managed pane (resumed, kept
  alive, restored). Offered in *Open Claude here*, the dialog, the host default and the pane's account chip; never picked by
  *Automatic*, a tag or a rotation. Same *Run Claude on SSH hosts* opt-in.
- **Remote panes follow `/clear`, `/resume` and `/rename`** (hosts with *Claude status*): a reconnection or restart resumes the
  conversation you are in, in its folder, and the pane shows its name.
- **Restart with a new conversation**: a **+** button in the header of Claude panes, local or on a server (a kept-alive pane gets a
  new tmux session). It asks for a second click while Claude is working.
- **Agent variables on servers** (Settings → Agents, off by default, never imported or exported): the agent variables go to the
  remote Claude inside the token handshake, never on a command line or in a file; names that would change the shell or the launch
  are never sent. See SECURITY.md (rule change).
- **Kept-alive sessions** get tmux `mouse on` and a 50 000-line history (on Orchestra's own tmux server only): the wheel scrolls
  the history instead of reaching Claude as arrow keys. A Claude pane on the alternate screen drops the wheel instead of turning it
  into arrow keys.
- **Automatic and 1 + 2 layouts.** *Automatic* follows the number of panes (1, 1|1, 1+2, 2×2, 3×2, 4×2, then 4×3 and 4×4) and
  grows instead of sending a pane to the background; *1 + 2* is one big pane on the left and two stacked on the right. Both are
  in the grid picker, the grid's right-click menu and the command palette. Settings → General → **New workspaces start with**
  chooses the layout of new workspaces (2 × 2 by default, as before). Saved workspaces and backups keep the layout.
- **Move a pane to another workspace**: right-click its header → *Move to workspace* → another workspace or *New workspace*
  (also *Move the focused pane to a new workspace* in the palette). The terminal keeps running. A full grid gets it in its
  background without displacing anything.
- **Reorder workspaces** by dragging their tabs (Esc cancels) or with `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown`. `Ctrl+Alt+1`…`9`
  goes to workspace N (only when the key types its own digit, so AltGr characters such as `@` or `#` still reach the terminal).
- **Swap panes with the keyboard**: `Alt+Shift+arrows` swaps the focused pane with its neighbour.
- **Closing a busy workspace asks first**: its × and *Close* / *Close the others* ask when an agent there is working or waiting
  for an answer (with *Ask before closing a running pane* on), and always when it holds a kept-alive session, saying what would be
  cut.
- **Token-only Claude accounts for SSH hosts** (with *Run Claude on SSH hosts with an account token* on). *Add account* →
  Claude → **Token only (SSH hosts)** asks for a name and a `claude setup-token` token and nothing else: no folder is created, no
  login terminal opens and nothing runs on this computer. The account is offered only in a saved host's *Open Claude here*
  (marked *token only*; also for *Automatic*, which picks by your account policy among the accounts with a token) and is listed
  in Settings → Accounts in its own section, *Token only · SSH hosts*. It never appears in local terminals, *Claude · auto*,
  switching account on a usage limit, the sidebar's usage bars or the usage query. Removing it deletes its token. With the
  setting off the accounts stay saved but can't be used. Backups carry the name and color, never the token.
- **A click on a saved host opens Claude there** (with *Run Claude on SSH hosts* on and an account holding a token). Shift+click,
  Shift+Enter in the command palette (Ctrl+Shift+P) or *Connect (shell)* open the shell. Settings → Agents → *Clicking a host opens Claude* turns it off.
  It is turned on when you turn remote Claude on (the confirmation says so). **Updating does not change what a click does:** if
  remote Claude was already on, the new setting starts off; turn it on in Settings → Agents.
- **Claude accounts per host**: the host dialog chooses what a click and *Open Claude here* use: *Automatic* (the account
  policy), a tag or one account. It travels in backups, mapped to the file's own accounts and tags.
- **Account tags on SSH hosts**: *Open Claude here* offers each tag, and tags can hold token-only accounts (marked in the tag
  editor). On a host a tag picks among its members that hold a token; a local terminal still uses only its folder members.
- **Panes remember their tag**: for a local Claude pane, rotation on a usage limit stays inside it (remote panes keep the tag
  for a later remote rotation). Each tag has its own *Rotate on usage limit* switch, and a local Claude pane opened with a tag
  has **Next account in tag** in its header.
- **Switch the account of a Claude on an SSH host**: its pane now has the account chip (accounts that hold a token, with their
  limit marks) and, when opened with a tag, **Next account in tag**. The pane is relaunched with the other account's token and
  the same conversation (it lives on the server); a kept-alive pane gets a new tmux session. If Claude is busy or the prompt has
  unsent text, a strip asks first.
- **Switch account on usage limit for Claude on SSH hosts**, with its own switch (Settings → Agents, off by default, asks before
  turning on, never imported). It needs *Claude status* on the host and moves only among the accounts given to that host (the
  pane's tag, else the host's *Claude accounts*; a single account never rotates). Kept-alive panes don't rotate by themselves.
- **One account per host** (host dialog, off by default): all Claude panes on that host share one account; a new one takes it,
  and a switch or a rotation moves all of them, each with its own conversation.
- **Subscription groups**: *Same subscription as…* on a Claude account's card links accounts of one plan (e.g. a folder account
  and a token-only one). They share usage and limit marks, and rotation never moves between them. Backups carry the links.
- **Limit marks in the account menus**: the pane's account switcher and *Open Claude here* mark limited or exhausted accounts
  and when they free up. *Clear limit mark* (an account's menu; token-only accounts in Settings → Accounts) removes a wrong one.

- **"Finished and not seen" mark**: a pane whose agent finished while you were not looking keeps a green frame and a *finished*
  badge until you focus it, and its tab gets a green dot and tint. A pane whose agent waits for you has a red frame, and a
  background tab with one waiting is tinted red. Works for local and remote Claude panes.
- **The taskbar keeps flashing** while an agent waits and Orchestra is behind (also when you leave it with one already waiting),
  until you come back or nothing waits. Settings → Agents → *Flash the taskbar while an agent waits* turns it off.
- **Clicking the Windows notification** of a waiting agent brings Orchestra to the front on that pane (while the notification is
  on screen; Windows does not report clicks from the notification center).
- **The command palette lists the open panes** of every tab (with the tab and the agent's state); Enter jumps there. Its search
  ignores case and accents, and the results are grouped.
- **Open sessions under each host** in the sidebar: a saved host lists its open SSH and remote Claude panes with their state
  (waiting, working, finished, kept alive…); click to go there, × to close or, for a kept-alive session, end it on the server
  (always with a second click). The list folds with the count next to the host.
- **Drop any file on an SSH pane.** Dropping files on the pane of a saved host or a quick connection uploads them over SFTP (the
  Files drawer's transport) into a private folder per drop on the server (`~/.cache/orchestra-paste/drop-…`, folder `0700`,
  files `0600`) and types the remote paths, quoted for the shell. Any file type, up to 200 MB each and 1 GB / 64 files per drop;
  folders are skipped with a notice. Closing the pane deletes what it uploaded; leftovers are deleted after 3 days. Before, only
  images were uploaded, with no cleanup.
- **Quick connections are hosts.** `user@host:port` creates an unsaved host listed under **Unsaved** in the SSH section, with a
  save button: its panes get Files, port forwarding, latency and file drops. It is never saved, exported, backed up or shown to
  agents, and it goes away when its panes close or Orchestra restarts.
- **Import from `~/.ssh/config` picks hosts.** A dialog with a checkbox per host (already-saved ones unticked) and a target folder.
  The config is read like ssh does: `Include` is followed, `Host *` and other patterns fill in what a host doesn't set (the first
  value wins), `~` is expanded. A `ProxyCommand` host keeps its alias as the address; an `IdentityFile` that doesn't exist here no
  longer forces key authentication.
- **Import hosts from a file**: Orchestra's own *Export hosts* JSON, Whip's `whip-ssh-servers` and Agentrium's
  `agentrium-ssh-servers`, with added / updated counts and the rows that could not be imported. Validated like a backup; never
  brings secrets, agent access or Claude settings. Updating a host already here is opt-in per row and changes only its address,
  login and notes.
- **Nested host folders**: a host's group can be a path (`Work/Prod/EU`), shown as a tree with counts; right click a folder for
  *New subfolder*.
- **One Orchestra per data folder**: opening Orchestra again brings the running window to the front, also when it is hidden in
  the tray, instead of starting a second copy on the same state.
- **Separate instances**: `ORCHESTRA_INSTANCE=<name>` (or `ORCHESTRA_DATA_DIR` pointing at a new, empty folder) runs a separate
  Orchestra next to the normal one, with its own data folder, saved secrets (Credential Manager service
  `dev.orchestra.app-<name>`), window profile and paste cache. Its name is shown in the title bar, the tray tooltip and a badge in
  the top bar. An invalid name refuses to start. The normal Orchestra keeps every name it had, so its saved secrets are found.
- **Bundled terminal fonts**: Cascadia Code, JetBrains Mono and Fira Code ship with Orchestra (woff2, SIL Open Font License), so a
  terminal looks the same on any PC; they are always in the font list.
- **Export now to a fixed file**: Settings → Data → *Choose file…* once (for example in a Google Drive folder), then *Export now*
  overwrites it in one click, for the plain and the encrypted backup (the passphrase is still asked each time). The replaced file is
  kept as `.previous`. Orchestra remembers the path itself; backups and pasted settings never change it.
- **Encrypted backups say when and where they were made** before the passphrase is asked: the export time and, unless you turn off
  *Show this PC's name in encrypted backups*, the PC name, in a readable header that is checked when the file decrypts.

### Changed
- The conversation picker (a Claude pane's history button) now also marks a local conversation as open when a pane of another
  account has it: accounts share `~/.claude/projects`, so opening it again would put two Claudes on one transcript.
- **Double-click on a file in the Files drawer opens it in the editor** (files of up to 2 MB; binary or non-UTF-8 files show
  *Download instead*), as Enter does; bigger files are still downloaded, and the download button downloads any file.
- **Terminals stay responsive under heavy output.** A pane's output is merged before it reaches the window instead of going as one
  message per read; the first bytes after a pause still go at once, so the echo of a key in a quiet pane is not held back (typing
  into a pane that is itself redrawing can wait a few ms more). With five SSH panes redrawing at full speed, a key's echo in another
  pane went from 290-500 ms (p50) to ~24 ms and the window from ~11 to ~140 frames per second (measured, see the pull request); at
  Claude-like output rates nothing changes. A process's exit notice now waits (up to 1 s) until its last output has been handed to
  the window.
- **Security: the SSH helper's rules.** For background calls the user started, the askpass helper may now ask you in the app
  through a channel bound to that one call (it still never answers for a terminal pane, never answers a host-key question and never
  puts a secret in arguments, environment values or files). A saved key passphrase is no longer given to a server's
  keyboard-interactive prompt that imitates ssh's passphrase prompt. A server whose host key CHANGED gets its own error in the Files
  drawer, without the "open a terminal" button.
- The host dialog option now reads **Show server metrics in the status bar and pane footers**: since *Machine load in each pane*
  it feeds both.
- **Emoji and wide characters** take the columns the console and Claude Code give them (Unicode 15 widths by grapheme, with
  `@xterm/addon-unicode-graphemes` instead of `@xterm/addon-unicode11`): `🖥️` and `⚠️` are two columns and full-screen programs
  redraw without leftovers.
- **Nothing reloads the window**: F5, Ctrl+R, Ctrl+Shift+R and the browser's right-click menu (with *Refresh*) are blocked outside
  the terminals (inside, the keys still reach the program), and a file dropped where nothing takes it no longer replaces the app.
- **`ORCHESTRA_DATA_DIR` with a new folder is now a separate instance** with its own saved secrets. A folder an older Orchestra
  already used (it has a `state.json`) is kept as a portable copy of the normal Orchestra and still finds the secrets it saved;
  `ORCHESTRA_INSTANCE=default` forces that for any folder.
- **Encrypted backup format 2** (the readable header). Files made by older versions still open; older versions of Orchestra cannot
  open files made by this one.
- *Delete folder* on a host folder now moves its hosts and subfolders up one level (a top-level folder's hosts still go to
  *No folder*). An existing group name with `/` in it is now read as nested folders, and folder names are cut to 60 characters
  per level (8 levels, 200 characters in all).
- The sidebar's SSH menu has *Import from ~/.ssh/config…* (the dialog) instead of *Import all*.
- **Quieter sounds and notices**: nothing sounds or toasts for the pane you are looking at (focused, active tab, Orchestra in
  front), and *finished* only counts after at least 3 s of work, so quick blips are silent. A turn interrupted by a permission
  prompt still counts as one. At most one Windows notification per pane every 30 s.
- The taskbar flash is now the persistent kind (until the window comes to the front) instead of a few flashes.
- Moving the focus with `Alt+arrows` follows what is on screen when a pane spans two rows, and prefers a pane in line with the
  focused one over a nearer diagonal one.
- Closing a pane from the active-agents list now removes it from its own workspace even when that is not the active one.
- **Changing a host's address drops what was granted to the old one.** Saving a host with another address, user, port, jump host
  or authentication method forgets its saved password or passphrase (deleted from Credential Manager), sets its agent access to
  *None*, turns *Claude status* off and turns its remote Claude panes into plain SSH panes; the dialog warns before saving and a
  message says what was dropped. Changing only the key file forgets the key passphrase. Restores follow the same rule, and the
  encrypted backup only exports the host secrets in use.
- **Backups never bring MCP agent access.** It is no longer exported, and an import keeps the level a host already has here (same
  host and address) or sets *None*, plain or encrypted, merge or replace.
- **Safety copy before an import.** *Import selected* and *Replace selected* first save a copy of the current state in the
  `backups` folder next to `state.json` (last 5 kept; as sensitive as `state.json`, next to it). If it can't be written,
  nothing is imported.
- The limit an account hit (seen on screen) and the usage a remote Claude reported are kept across restarts (`state.json`), so
  the rotation and the menus still know them. A limit notice seen earlier now also counts for *Claude · auto* and tags.
- Switching a pane's account by hand, *Next account in tag* and the rotation on a limit can no longer run at the same time on one
  pane.
- *Open Claude here → Automatic* keeps its own round-robin pointer, so a remote pick no longer moves the rotation of local
  *Claude · auto*.
- Removing an account or its token ends the kept-alive sessions that run with it on the server and turns its Claude panes into
  plain SSH panes. A remote Claude pane whose account no longer exists opens as a plain SSH pane of its host instead of trying
  to send a token.
- *Replace* in a backup restore: a file with only token-only accounts keeps your folder accounts, and one without token-only
  accounts keeps yours. A restore never deletes a token.
- Tests: the Windows argv quoting test of remote Claude waits for node's output file and answers ConPTY's cursor query whenever it
  comes, instead of fixed timeouts (it timed out once on CI).
- CI also runs `npm run i18n:check`.

### Security
- **Plain backups leave your agent environment values out by default** (P-41, SEC-I01). Each export lists the names of your own
  agent variables and has its own **Include their values** box: unticked for the plain exports (*Copy as JSON* follows it), ticked
  for the encrypted backup, which is meant as a 1:1 copy; each box goes back to its default after every export. Secret-looking names
  are never exported. A backup without the values
  says so, and an import then keeps the variables already here; any import keeps the secret-looking ones here.
- **Secret values of MCP servers no longer go on a command line.** Adding or replacing a server in the MCP view (and the Second
  Opinion addon's registration) passed its env values, headers, arguments and URL to `claude mcp add-json`, `codex mcp add` or
  `agy mcp add` as arguments, where process-creation logs, EDR and any process of your Windows user can see them; no CLI accepts
  them another way. Now Orchestra writes Claude's and Antigravity's entries itself (only that piece of the file, under Claude's
  lock for `.claude.json`) and Codex's HTTP entries too; for a Codex stdio server, `codex mcp add` gets random placeholders that
  Orchestra replaces with the real values in `config.toml` right after, putting the entry back as it was if that cannot be
  completed. The preview shows the file edit, and for Codex stdio a line saying the values are written afterwards. Adding a Codex
  HTTP server no longer starts Codex's own OAuth sign-in from a hidden window: when the server needs it, use *Sign in* in the MCP
  view.
- **The MCP view's backups are restricted to your Windows user**, like the `mcp` folder: `mcp-backups` holds whole copies of
  the changed config files, secrets included.

### Fixed
- **Account tokens are never lost track of** (P-12). Removing an account now deletes its token from Windows Credential Manager first
  and waits: if that fails, the account stays so you can retry (before, the account went and the token stayed with no card to remove
  it). A Credential Manager that can't be read at start-up no longer makes saved tokens look missing for good: the flags stay, a
  message says how many were not checked, and they are checked again next start. A new token-only account is reported as added only
  once it is saved; if the save fails, its token is deleted again.
- **A backup restore reports success only once it is saved** (ENG-03). If the restored state can't be written, the screen says so
  and points to the save banner's Retry, and nothing the import made obsolete is deleted.
- **Orchestra never exports a backup its own import refuses** (P-13). Every export (Save, Copy, Export now, encrypted) is read back
  with the importer first: a file it would refuse is not written and the message says why; one it would read only in part is saved
  and the message names what would be left out. The import now accepts up to 500 tabs (was 50), 256 panes a tab (was 64) and 2,000
  ignored folders; the 5 MB ceiling stays, and a large backup is written without indentation to fit it. An encrypted export bigger
  than its import accepts is refused before it is written.
- **Saved tabs keep their last change and their links** (P-33). Closing a linked tab right after changing it saves that change
  into its saved tab (before, the change was lost). The encrypted backup keeps the links between tabs (open and recently closed) and
  their saved tabs; *Merge* links only to saved tabs it brought in.
- **A damaged saved state is never replaced by an empty workspace.** When `state.json` could not be parsed, Orchestra opened an
  empty workspace and its next save wrote over the file; a file it could not read left it on the "Orchestra…" screen forever. Now
  a damaged, unreadable or newer-format `state.json` stops the start at a recovery screen that says what is wrong and offers:
  restore a previous copy, start with an empty workspace, try again, open the data folder, or quit without changing anything.
  The damaged file is always kept (`recovery\damaged-<time>.json`, last 3), and Orchestra now keeps earlier valid states on its
  own (`recovery\state-<time>.json`, last 5; at most one every 30 minutes, and one per start). A restored state asks again for
  saved SSH passwords and passphrases (they may belong to a newer address). A start that fails later shows the same screen, and
  a `state.json` that went missing while earlier copies exist is asked about instead of starting empty.
- **A saved state with no tabs keeps its hosts, accounts and settings.** A `state.json` whose tab list was empty was loaded as if
  there were no state at all.
- **Saves are acknowledged and never overlap.** State writes go through one queue: one at a time, the newest state each time,
  never losing the last change, and atomic on disk (temp file, flushed, renamed). A failed save is retried and shown in a banner
  with *Retry now* instead of being ignored. `app.flushState()` lets the code that must wait for the state to be on disk (backup
  restore, new accounts, quit and update) do so.
- **Orchestra no longer starts without its one-copy-per-folder check.** If the data folder's lock could not be opened at all (an
  unwritable folder, `instance.lock` replaced by a folder), Orchestra started anyway, so two copies could write the same state.
  It now retries for a few seconds and then refuses to start with the folder and the reason, offering *Retry*. A lock held by
  another program (Orchestra still closing, an antivirus) also offers *Retry*.
- **Kept-alive sessions: ending and switching tell the truth (audit P-06).** Ending a session now reports one of *ended*,
  *absent*, *failed* or *unreachable*; only the first two count as gone. A session Orchestra could not confirm ended (closing its
  pane, a new conversation, removing its account, a *Make it live* rollback) is recorded before the `ssh` runs and listed in
  the host's *Kept-alive sessions…* under *Could not be ended*, with *End again* and *Forget*; it is never offered for
  *Reattach*, and removing an account renames its panes' sessions so none can reattach the old one. A launch ends any leftover
  session and checks it is gone before it creates one or reports `created`; an account switch (fresh launch) stops instead of
  reattaching the old account's session. An account switch of a kept-alive pane counts only once its new session reports it was
  created with the new account; a detached or stopped pane keeps its old account when its session can't be ended.
- **Automatic rotation stays inside every pane's scope and your current consent (audit P-05).** On a host whose panes share one
  account, a rotation only picks an account every moved pane's tag (or the host default) allows, and refuses with a notice when
  there is none, instead of moving a host-mate out of its tag. The settings, tags, host and target are checked again after each
  wait and right before each new process starts; anything withdrawn stops the switch.
- **Rotation and hibernation don't cut new work (audit P-10, P-20).** A rotation records each pane's prompt count and process
  when it decides and leaves alone a pane that got a new prompt (auto-compact's `/compact` included), was relaunched or is working
  by the time it would be replaced, checked right before the new process starts. Automatic hibernation of a local pane needs two
  readings of its process tree, 20 s to 5 min apart, with the same processes and almost no CPU time in between; anything missing
  defers it.
- **The end-to-end scripts no longer delete the folder they are given.** `scripts/e2e-*.mjs` deleted their work folder whole
  before each run, so an account folder given by mistake (two arguments swapped) or a project folder was lost. The argument is
  now a scratch folder: each run makes a new folder of its own inside it, with an ownership marker, and only folders with that
  marker left by earlier finished runs of the same script are deleted. Roots, the home folder, the repository and other git
  working trees, account and configuration folders, links and network shares are refused. One shared helper, `scripts/e2e-workdir.mjs`, with tests.
- **The Files drawer deletes only where you asked.** A delete confirmation opened in one folder could, after you moved to another
  folder holding items with the same names, delete those instead. The confirmation now keeps the host, folder and names it was
  opened for and shows the folder; moving to another folder cancels it, and delete, rename and new folder wait while a folder
  is loading.
- **Every Files drawer change acts where you started it.** Rename, new folder, uploads (button, drop, clash questions), downloads
  and the editor now keep the host, server, folder and listing they were started on, like delete. Moving to another folder (or
  away and back), or editing the host to point to another server, drops what was pending (an upload in the middle of its
  questions, or a confirmed action, says so) instead of running it on what is on screen now. After such an edit the drawer says
  so and changes nothing until you refresh or open a folder (which lists the new server); it no longer reloads by itself after
  an upload or a save. While a folder loads, actions that have to wait say so instead of doing nothing. *Paste path into the
  pane* is refused when the pane is not on the listed server.
- **Transfers and pasted images stay on their server.** A queued or failed transfer whose host was edited to point to another
  server no longer runs or retries there (with the old folder and overwrite choice): it fails with *the host now points to another
  server* and its Retry is disabled. A pasted image goes only to the server the pane is connected to (the file-drop rule), to the
  address it had when you pasted; and its path is typed only into the same process, tab and pane it was pasted in, never into a
  pane that reconnected, switched account or restarted meanwhile (the path is shown instead). Dropped files follow the same rule,
  and every relaunch of a pane (restart, account switch, *Keep alive*, new conversation) records the server it now runs on.
- **The file editor never saves in place without asking.** When a server can't replace a file in one step (no
  `posix-rename@openssh.com`, a folder that doesn't let you create files, a file whose owner or permissions a new copy would not
  keep, or a path that became a symlink), Orchestra used to write over the file silently, which a dropped connection can leave
  cut short. It now asks before the first such save on each server (until Orchestra restarts), says *Saved in place* afterwards,
  and Settings → SSH keys → *Atomic saves only* refuses them altogether (your text stays in the editor). A path swapped for a
  symlink after you opened it is now reported as a change on the server, and recreating a deleted file never truncates one that
  appeared meanwhile.
- **Ctrl+Shift+W asks as the close button does.** It closed the focused pane at once, a kept-alive one included (which ends its
  session on the server). It now goes through the pane's close button and asks when that button does (always for a kept-alive
  pane, otherwise with *Ask before closing a running pane* on): the first press arms it, a second one closes. Holding the keys,
  or pressing them with a dialog open, does nothing.
- **Ending a kept-alive session no longer reports success when it failed.** The command always exited 0, so Orchestra said
  *ended on the server* even when tmux did not end it. Now only an ended session, or one that was already gone, counts; when the
  server answers anything else, the failure notice shows (also in *Kept-alive sessions…*).
- **Automatic rotation of a kept-alive pane checks again after reading its screen.** Turning remote rotation off (or Claude on
  hosts) while Orchestra read the pane's screen on the server no longer lets that check switch the account.
- **Automatic hibernation no longer takes an unmeasured pane as idle.** A local pane whose processes had no recent reading (the
  window hidden, or the pane line off) counted as 0 % CPU and could hibernate, ending a build Claude had started. Orchestra now
  takes a fresh reading before hibernating a local pane, and a pane it can't measure waits for a later pass.
- **Small fixes from the code audit.** A terminal unmounted before its first frame no longer takes a WebGL context back. The
  encrypted export clears both passphrases, hides them and unticks *Also include Claude account tokens* after every attempt,
  also when the save dialog is cancelled or the export fails, and says so. In history search, a slow read of one hit no longer shows under
  another. The status bar drops a server's metrics as soon as the focused pane moves to another server, and a late reply for
  the old one is ignored. A running subagent's receipt goes on refreshing when the window is shown again. The file editor
  encodes the text once per change for both the size it shows and the save limit.
- **Second Opinion runs a Default advisor as Default.** Asked from a session of another Codex account, the Default Codex advisor ran
  in the calling account's `CODEX_HOME` (and its health check looked there) while the answer said *default*. Every advisor now runs
  with its own account named explicitly: Default Codex in your `~\.codex`, Default Claude in `~\.claude`, Default Antigravity in
  your profile, and the variables that pick an account (`CODEX_HOME`, `CLAUDE_CONFIG_DIR`, `USERPROFILE`, agy's file-token switch)
  are never handed down from the calling session. The user folder comes from the OS account, not from the caller's environment.
  Asked from another agent, Default Codex still follows a `CODEX_HOME` you set for your whole user, as Orchestra's Default Codex
  panes do.
- **Second Opinion accounts whose folder names differ only in punctuation get their own ids.** `.codex-team.one` and
  `.codex-team-one` both became `codex-team-one`, so one could be skipped as exhausted for the other or run a pinned call meant for
  it. A new account whose id is taken now gets one made from its folder; a saved config that already has two accounts with one id is
  repaired when the card opens (the first keeps it, and the quota and live-test records of that id are dropped, since they may be the
  other folder's), saving such a config is refused, and the server refuses to guess between them.
- **Turning *Usage from Anthropic* off stops the pass in flight.** The batch running in the background used to carry on reading
  sign-ins, running `claude auth status` for expired ones and asking Anthropic until it reached the end of the list. Now the backend
  is told at once and stops before the next sign-in it would read, the next renewal and the next request; what was already sent
  completes, and nothing of that pass is shown.
- **The usage query keeps its floor when two requests for one account meet.** *Test now* during an automatic pass (or right after
  start, before any answer) could send a second request for the same account; the account is now reserved before its sign-in is
  read and the second caller gets the first one's answer. With more than 32 signed-in accounts the same 32 were asked every time;
  now those asked longest ago go first, and the ones left for the next pass say *Queued*.
- **Updating or removing the Antigravity plugin never discards your edits.** Orchestra now records a SHA-256 of each plugin file it
  writes. A file you changed shows as *installed, with files you edited*; *Update* and *Remove* ask first and copy your version to
  `agy-plugin-backups\` in Orchestra's data folder before replacing or deleting it. An untouched plugin updates without asking. An
  install that was interrupted is still recognised as Orchestra's and finished by the next *Install*.
- **A host with open sessions can't be deleted from its menu or its dialog either.** Only the row's Delete button refused it;
  *Delete* in the host's right-click menu and in the host dialog still deleted it, which could leave a kept-alive tmux session
  (with an account token in its environment) running on the server with no way to end it from Orchestra. Now every way refuses
  while the host has any pane open in any tab (hibernated, detached and not yet opened panes count too) and says why: the menu item
  is disabled with the count, the dialog's *Delete* explains it. Saved and recently closed tabs don't block a delete; if their panes
  name kept-alive sessions on that host, a notice lists them.
- **The armed close button of a pane went blank under the mouse**: after the first click, *Close?* was painted red on red while
  the pointer stayed on it (`.iconbtn.danger:hover` beat `.iconbtn.armed`). It now keeps its dark text.
- **Server metrics come back after a hidden window.** When the window came back just as Orchestra was releasing the metrics link
  (hidden for over a minute), the server's metrics could stay at *unavailable: ssh failed* until the pane was reopened
  (Windows: a killed ssh exits with code 1 and was taken for a failure).
- Processes are no longer left out of their pane, now and then, when another process sits more than 64 levels deep below that
  pane (a walk cut at that depth marked every process it went through as having no pane).
- Tests that failed at random on CI or depended on the machine: the remote status line command gets a 120 s deadline (one run took
  over 15 s on a busy CI runner) and says when it ran out of time; the MCP probe timeout test repeats with twice the time when
  PowerShell did not even start in time, and waits for the grandchild to die instead of sleeping 300 ms; the port forward test
  holds a port outside Windows' dynamic range and its fake ssh fails a taken port in ssh's own words; the single-instance test
  accepts the reset of an over-long line; the Second Opinion tests no longer find the codex installed next to node (nvm for
  Windows) or expect a live-file folder under the home folder not to be written as `~`.
- **The security and user docs now match what Orchestra does.** SECURITY.md said Orchestra never writes Claude's files on this
  computer; it now lists the opt-in and user-started cases (new account folders, folder trust in `.claude.json`, Claude themes,
  the MCP view's *Apply* and *Undo*, Second Opinion's registration), and the `mcp-backups` copies, which are as sensitive as the files they copy. The
  network summary now names the DNS lookups for SSH country flags and the MCP view's *Test* requests. The MCP access levels are one
  table: `ask` and `full` also allow file transfers and jobs, not only `run_command`. The remote Claude token summaries say it is in
  the remote `claude` process environment and can be in the encrypted backup when you tick that option. ARCHITECTURE.md no longer
  calls the MCP manager read-only, and the user guide says a reconnected tunnel keeps its local port only while it is free, and that
  *Undo* in the MCP view changes nothing if a file changed since. No behavior changed.
- The live Second Opinion test clears its file polling timer in `finally`, so a failed call no longer keeps the test process alive.

## [0.6.2] - 2026-12-08

Second Opinion tells the agent when to consult by itself, and the Super Intelligence level that enforces nothing is now
called *On demand*.

### Added
- **Second Opinion tells the agent when to consult.** The addon now sends MCP server instructions: the agent asks on its own
  before big or risky work, before calling something important done and when a failure resists two attempts (follow-ups,
  `blind` to verify, `folder` outside the session's folder), with no rule needed in CLAUDE.md or AGENTS.md.

### Changed
- The Super Intelligence level that enforces nothing is now called **On demand** (was *Off*): the agent consults when it judges
  it worthwhile. It stays the default; saved levels are unchanged.

## [0.6.1] - 2026-12-08

Claude on your servers: its status from SSH hosts, Claude Code run on a saved host with an Orchestra account token (opt-in), kept
alive in tmux. Also account tags, switching account when one hits its usage limit (opt-in), editing remote text files in the
Files drawer and an encrypted backup that carries the saved secrets. Contributed by @YisusOnDev (#2-#8).

### Added
- **Account tags** (Settings → Agents → *Account tags*): groups of Claude accounts, each with its own **queue** (the order of
  its accounts; an account can be in several tags, each with its own order) and its own **policy**: *Most free* (default; an
  account without quota data yet counts as 0 % so a new member gets used), *In order* (the first free account of the queue; the
  ones below are a reserve), *Round-robin* (the next one in the queue after the last used) or *Soonest reset*. Ties go round the
  queue. Open a terminal with a tag from its row under **Claude · auto** in the sidebar, or from its chip in an empty cell (up to
  three tags). Without a tag nothing changes: the global account selection policy applies as before. Tags hold Claude accounts
  only (the only ones with quota). They travel in the full backup with the accounts section (merge adds new members to a tag
  with the same name; replace brings the file's tags).
- **Switch account on usage limit** (Settings → Agents, off by default). When a Claude terminal shows Claude Code's usage-limit
  notice after you send a prompt, its conversation continues on another signed-in account with `claude --resume`. The account is
  chosen with the account selection policy (*Manual* takes the next one), skipping the one that hit the limit, the ones the usage
  bars show exhausted and the ones that showed the notice earlier (until the reset time it gave; without one, the end of the
  7-day window for a weekly notice when known, otherwise 5 h), so it does not bounce between exhausted accounts. With every
  account exhausted it does not switch and says which one frees up first. A toast (and a Windows notification when Orchestra
  is not in front and quota warnings are on) and a line in the terminal say from which account to which and why. Only a notice
  that appears below the line where a prompt was sent counts (never scrollback or the conversation `--resume` draws again), at
  most one switch per prompt, only while Claude is idle, and it waits while the prompt has unsent text. Notice patterns and reset-time parsing ported from Agentrium (MIT, see
  [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).
- **Edit text files in the Files (SFTP) drawer.** An *Edit* button in the selection bar opens a UTF-8 text file of up to 2 MB
  in a simple monospace editor (unsaved-changes dot, Save / Cancel, Ctrl+S, Esc asks before discarding). Binary, non-UTF-8 and
  bigger files are refused with a *Download instead* button. Saving compares the file's current content (SHA-256) with what was
  opened and, if it changed or was deleted on the server meanwhile, asks whether to overwrite or keep editing. With OpenSSH the
  save is atomic (temporary file in the same folder, original permissions, `posix-rename@openssh.com`); it writes in place when
  that would change owner or permissions, or the folder does not let you create files. Line endings (LF/CRLF) and a BOM are
  kept; symlinks are followed, not replaced.
- **Encrypted backup, with saved secrets** (Settings → Data → Full backup), opt-in next to the plain export, which does not change.
  It carries the same sections plus your saved SSH host passwords and passphrases, the passphrases of keys in `~/.ssh` (restored
  only onto the same key, by fingerprint) and the Second Opinion OpenRouter key; never agent sign-ins or tokens. Argon2id (64 MiB,
  3 passes) and XChaCha20-Poly1305 with a passphrase asked twice (12+ characters, or *Generate*), written by the backend behind a
  native save dialog; secret values never reach the page. Import asks for the passphrase, then offers the usual Merge / Replace and
  per-section picks plus *Saved secrets*; a wrong passphrase or a modified file imports nothing. See docs/SECURITY.md for the rule
  change (only this backup may carry secrets) and the threat model.
- **Claude on a server (opt-in, off by default).** A Claude account can hold a long-lived `claude setup-token` token (Settings →
  Accounts, saved in the Windows Credential Manager), and a saved host's menu gets *Open Claude here* (automatic by the account
  policy, or a chosen account). The pane runs Claude Code on the server in the host's *Claude folder*, resumes its conversation on
  restart and when Orchestra reopens, and installs nothing there. The token is typed by Orchestra into the SSH session only after the
  server's script prints a per-launch nonce marker with the echo off; it never goes into `ssh` arguments, a local environment, a
  file on the server, the state or backups. Only hosts whose key is already known. Security model and residual risks (root on the
  server, commands Claude runs inherit it) in [docs/SECURITY.md](docs/SECURITY.md#remote-claude-opt-in-an-account-token-on-an-ssh-host).
  With *Show Claude status from this host* on, the usage it reports goes to the account the pane was opened with.

- **Keep a remote Claude alive (tmux).** *Open Claude here, kept alive* runs Claude inside a named tmux session on the server:
  it survives a dropped connection or closing Orchestra and the pane reattaches to it (no token is sent on reattach). The
  session records which account it was born with (the id, never the token); a reattached pane that finds another account shows
  it and offers *Relaunch with <account>*. Closing the pane ends the session on the server; a normal remote pane leaves nothing
  running when closed. `allow-passthrough on` lets Claude's status-line OSC sequences through.

- **Claude status from SSH hosts.** A Claude Code running inside an SSH pane now shows under *Active agents* like a local one:
  *working*, *needs permission* (with what it asks), *idle*, its title and context, with the usual notifications. New per-host
  setting **Show Claude status from this host** (off by default): in that host's SSH panes Orchestra answers Claude Code's status
  probe (OSC 7501) and reads what it reports. Nothing is installed on the server for this part.
- **Claude status line on a server (explicit, confirmed).** From the same host dialog, *Check the Claude status line on the
  server…* reads `~/.claude/settings.json` over SSH and offers one change, showing the exact entry: a `statusLine` (POSIX `sh` +
  `awk`, no `jq`) that sends Claude's status line data to the terminal in a private OSC 7502 and draws a short line in Claude. With
  it the agent shows its model, context %, session cost and branch; its card reads the tail of the session transcript over SSH
  (task, todos, current tool, last prompt); and, when the pane runs with an Orchestra account, the 5 h / 7 d usage of that account
  is updated (in memory). A status line that is not Orchestra's is never replaced: it can only be wrapped, and removing Orchestra's
  puts it back exactly. Linux servers; inside tmux only the status line works, with tmux `allow-passthrough on`.

### Changed
- **Security rules.** "Secrets never go into environment values" now has one stated exception (the remote `claude` of an opt-in
  remote Claude pane), and "the usage query is the only code that reads a Claude OAuth token" now reads "…from Claude's own files".
- The vault refuses to copy `claude-token:` entries, the SSH askpass never answers with one, and they only accept a token-shaped value.

### Fixed
- **Backup → Replace hosts** kept a host's "has a saved password" flag when the file had a host with the same id and access method
  but another address or jump host, so ssh could send that password to the file's server. The destination and jump host must match
  now.

## [0.6.0] - 2026-12-08

Second Opinion becomes a conversation (follow-ups, panel debates, threads) that Orchestra can require by itself ("Super
Intelligence" in the README). Around it: subagent receipts and guard rules, machine load and VRAM for agents and in the status
bar, files and long jobs on SSH hosts for agents, and a search of past sessions. Codex and Antigravity terminals get the mode
and the rules through their own hooks (experimental, not verified live).

### Added
- **Super Intelligence mode: checked against the work tree.** In a git repository, "a consult after the last change" is checked
  against snapshots of the work tree (taken at the prompt, when an advisor is asked and at the end): edits made with a shell, a
  script, a formatter, an MCP tool or a subagent now make a consult stale and count as risk signals; a plain `git commit` of
  what was reviewed does not. Bounded (2 s per git call, 5000 paths); without git, outside a repository or past the bounds the
  transcript decides as before. A stale blind consult is now told that, not the empty-diff hint.
- **Super Intelligence mode: Orchestra's own files are off limits.** While a terminal has the mode's hooks (Claude Code; Codex and Antigravity through their adapters), a file or shell call
  that writes into `si`, `bin`, `guard` or `agent-hooks` (the Codex and Antigravity adapters' shadow transcripts) of
  Orchestra's data folder is refused (code `SI-P1`, the detail in `si/hook.log`), in subagents and with the terminal's level off
  too, so an agent cannot switch the mode off by rewriting its settings. Reading, listing, searching or copying from those
  folders is never refused, nor is moving a file into a folder above them (`mv notes.md ~`), a wildcard that cannot reach them
  (`rm ~/*.tmp`; `rm -rf ~/*` is refused), `perl -Ilib`/`sed -e` reads, a shell comment, or a .NET call that is only a
  search pattern (`rg "[IO.File]::Delete(…)"`). Caught besides the plain forms: `-Path:<p>`, `--opt=<p>`, `curl -o<p>`,
  `Copy-Item -Path a <dest>`; `bash -c`/`powershell "…"`/`cmd /c`, `$(…)`, backticks, `( … )`, `{ …; }`, `if`/`for`
  bodies, `env`/`sudo`/`xargs`; `cd /d`, a bare `cd`; `\Users\…` (root of the current drive), `${env:APPDATA}`,
  `FileSystem::`; `[IO.File]::Open`, `StreamWriter`, `Export-Csv`, `Expand-Archive`, `find -delete`, `git apply`/
  `reset --hard`, `tar -x -C`, `unzip -d`, `7z x -o`. A barrier against the obvious write, not a sandbox: a `cd` in one call
  and a relative write in the next, paths built from variables or subexpressions, encoded commands, scripts, 8.3 names,
  junctions, abbreviated PowerShell parameters, `$(…)` inside double quotes and commands piped into a shell
  (`… | pwsh -c -`, `pwsh - <<EOF`) get through. The hook now also sees Write, Edit, MultiEdit, NotebookEdit, Bash and PowerShell calls; it answers those from the
  call alone (no transcript read, no log line unless it refuses). In Codex and Antigravity terminals their adapters pass the
  same writes and shell commands to it (experimental, not verified live).
- **Super Intelligence mode: an empty blind is not cold.** At *max*, a blind advisor that Second Opinion says got no file
  (`delta=0`) does not count as the cold look when the turn changed code; the agent is told it probably committed before
  consulting and to pass `base_ref` or attach the files. `avail=` decides whether one model family is all there is. Without
  those counters (an older Second Opinion) nothing changes. An *unvalidated* mark is lifted only by consults that meet the
  level, not by any later consult; `statusline-setup` agents count as work; `state.rs`, `_state.ts` or `estado.py` are code
  (`state.*`, `_state*`, `estado.*`, `_estado*` are notes only with a notes or data extension, or none).

- **Second Opinion follow-ups**: every consult returns a thread id; `follow_up: "<id>"` answers the advisor in the same
  conversation and sends only the new question, files, images or folder. Antigravity models resume their own conversation on the
  same account (no rotation: if that account is out of quota the agent is told to start a new consult); Claude and Codex advisors
  get the earlier turns again as text; HTTP models get the whole message history.
- **Panel debate**: `ask_panel` creates one thread for all its models; `follow_up` resumes all of them (or the `models` named) in
  parallel, and `cross: true` gives each the others' latest answers. `rounds` (0-3) runs that many debate rounds on its own and
  returns every round.
- **`threads` tool**: lists this session's threads (models × turns, age, folder, topic), or all with `all: true`. Threads are kept
  14 days in `addons/second-opinion/threads` in the data folder.
- Advisors are told the consult is a conversation (change your mind only on evidence and say so), to end with
  "What I need from the agent:" when they need data, and to suggest "Ask <model>:" when another family should check a point.
- **Consults in the background** (Settings → Addons → Second Opinion, off by default): the tools accept MCP tasks, so agents that
  support them keep working while a consult runs. Cancelling a consult (plain call or task) stops the model's process tree, and a
  cancelled or completely failed turn is not recorded in the thread.
- The live consult drawer labels a follow-up with its turn and thread, and "consulting with" names the models of the thread.
- **One thread per session and model** (`context`): a consult without `follow_up` continues this session's thread with that
  model (or panel) and sends only what happened in the session since the last consult (`"continue"`, the default); `"fresh"`
  starts a new conversation with the whole transcript; `"blind"` sends no transcript or plan, only the question, files and the
  folder's `git diff`. The caller's effort sets the default (`max`: fresh, and one panel member blind; `xhigh`: fresh after
  **Fresh thread after N turns**, 6 by default). The answer says which mode was used and why, and falls back to a new thread when
  the session was compacted, the thread expired or the session grew too much.
- **Roles** for advisors: `role` / `roles` with `red_team` (find the smallest counter-example) or `oracle` (invariants and edge
  cases before looking at the code).
- GPT 6.2 Sol and GPT 6 Luna (OpenRouter) in the default model list, with their prices.
- Second Opinion: OpenAI-style advisors (OpenRouter, OpenAI, local server) can read and search the project folder themselves,
  read-only, through a tool loop (`read_file`, `list_dir`, `grep`, `glob`) with limits on rounds, output and cost per consult.
- Second Opinion: a health check of every advisor (installed and version, signed in, quota or credit, models offered, what it can
  do in the folder), shown per provider in **Settings → Addons → Second Opinion** with a Re-check button and a live test, and to
  agents as the `providers` tool. Broken models are refused with the reason, or replaced by another provider when allowed.
- Second Opinion: every consult without `follow_up` states the context it used in a fixed tag, `[context_used=… by=agent|default]`.
- Second Opinion: a consult that was sent **opens** with that tag and its counts, on one line a hook can read:
  `[context_used=<mode> by=<agent|default>] families=<n> answered=<n> failed=<n> cross=<0|1> truncated=<0|1> avail=<n>
  delta=<n>` (model families that answered, advisors that answered and that failed, whether answers were crossed, whether
  anything was cut, how many families can be asked right now, and how many files of the change a `blind` advisor that answered
  really got: 0 in other modes). The first note after the counts is the effort really sent (`effort xhigh (asked max)`).
  Follow-ups carry it too (`continue by=agent`); a dry run or a refused call carries no tag, a consult nobody answered is an
  error, and nothing the agent wrote (a question, a thread id, a folder name) can read as the tag or a count.
- Second Opinion `blind`: `base_ref` (a branch, tag or commit) sets where the reviewed change starts.
- Second Opinion `blind` with nothing to show (no folder, not a repository, nothing differs from the base) tells the advisor it
  has NOT seen the change and opens with `NO DELTA SENT: <reason>` and `delta=0`; for a change already committed it says to
  pass `base_ref` = the commit before it, or to attach the files.
- **Super Intelligence mode** (per terminal, off by default; Claude Code, and Codex and Antigravity terminals with their hooks on, experimental): the **SI** button of a terminal sets a level
  (*consult*, *debate*, *max*) and Orchestra starts that terminal's Claude with hooks, through its own `--settings` file, that
  check the turn: when it shows risk (sensitive paths, a large change, the same test failing twice, launching agents, long work;
  or every turn that changes something, if you prefer) and ends without the Second Opinion consult its level asks for, the agent
  is sent back once; launching agents without a consulted plan is refused once. A second line under the terminal's status and
  in the agent tree shows the level, why it fired, the consults of the turn and the session, the state and a low Google quota.
  Default level, per-account default, trigger and sensitive paths in Settings → Addons → Second Opinion; the level reaches your
  statusline as `ORCHESTRA_SI_LEVEL`. At *max* the advisor asked blind may be one Second Opinion picked by itself: the hook reads
  the `[context_used=…]` tag of the answer, not only the `context` argument.
- **Super Intelligence mode checks what a consult really was.** A consult counts only if an advisor answered (an error, or a panel
  where nobody answered, does not) and only after the last code change of the turn: an edit, a shell command that visibly writes a
  file, or a subagent that comes back having changed code or with `UNVALIDATED risky-edits` in its receipt (which is also a
  risk signal of its own). *Debate* needs answers from two model families, read from the `families=` and `answered=` counters
  next to the `[context_used=…]` tag; with a single family available the level can still be met and the indicator says *one
  family*. For *max*, cold means `blind` only: `fresh`, or leaving the session out, no longer counts. When the hook lets a turn
  or a launch go on without the consult (it holds once per turn, never twice), the indicator says **unvalidated** until a turn
  whose consults meet the level answers, and `si/hook.log` records it with what was missing. What the hook checks is the
  consults' answers (who answered, which families, blind or not, after the last change); the cross round and what a
  follow-up says are asked of the agent, not checked. Changes it cannot see (a script, a program, an MCP tool) are not risk
  signals. Which agents the mode is offered for comes from a capability
  lookup, and hooks built from an agent's documentation alone are labelled *experimental (not verified live)*.
- **Subagent receipts.** When a subagent returns, Orchestra computes a receipt from its transcript with plain code (no model, no
  tokens) and hands it to the parent agent in at most 8 lines: last test/build commands and exit codes, `dirty-after-test` (code
  edited after the last passing run), files written outside the working tree, commands that failed and were never retried, git
  operations, tool calls, duration and whether it ended by itself or was cut. Also at the top of the subagent viewer (warnings
  highlighted) and as the `agent_receipt` MCP tool. Unrecognised commands are never counted as passed.
- **Receipts that a green cannot fool.** A test run counts as passed only when its output shows that at least one test ran: "0
  passed", "no tests ran" and an exit 0 with no sign of a test are reported as `zero-tests` / `no-test-evidence`, never as
  passed (builds, linters and type checkers go by their exit code). Scripts of your own (`run_all.sh`, `check_x.ps1`, Godot
  running a script) count only through `testPatterns` in the project's file in `guard/projects/` — yours to edit, not the
  agents' — and are otherwise listed as "not counted as a test". `test-erosion` flags what the subagent's own edits did to
  existing tests (test files deleted, tests removed, ignored or skipped, assertions removed, tolerances widened, lint allows in
  test code), and `UNVALIDATED risky-edits` the files it edited on the Super Intelligence risk paths, or in a large diff, with
  no Second Opinion consult after. Every receipt states how many code files were edited. Still plain code, no tokens, at most
  8 lines. Text that the command line prints itself (`echo`, `Write-Host` …) is never evidence; with a hidden exit code a
  passing summary wins over incidental words (`panicked at`, `SCRIPT ERROR`) and a failing one (`ℹ fail 1`) is a failure;
  a long output kept as a preview is read from its saved file, or reported as `output-truncated`.
- **Guard rules (Settings → Rules).** Your own rules, checked before an agent uses a tool: `warn` adds a note, `block` denies the
  action with your message. Conditions on tool, path glob, command regex, folder and staged diff; optional expiry; global and
  per-project files that only you edit. The page shows each rule's switch, times fired and last time, and the recent firings.
  Agents can read them (`list_rules` MCP tool) but cannot change them, also before the first rule exists (the hook is there
  whenever the rules switch is on). Three disabled samples are included.
- **One settings file, every hook.** Receipts, guard rules and the Super Intelligence mode reach the Claude Code agents Orchestra
  launches through hooks in Orchestra's own `--settings` file, all in the same file (a terminal takes one); your Claude settings
  are untouched. Each hook is Orchestra's own executable, works offline and lets the agent continue on any failure. A call
  refused by a rule or by the mode is not counted as a failed command in the receipt.
- **Super Intelligence mode and guard rules in Antigravity terminals** (opt-in, per account): Settings → Addons →
  *Antigravity: Orchestra hooks* installs a small plugin for the agy CLI in that account's configuration
  (`.gemini\config\plugins\orchestra\`, four files) and removes it again leaving the configuration byte for byte as it was. The
  same checks answer agy's hooks, only in terminals opened by Orchestra. *Experimental (not verified live)*: one real session of
  agy 1.5.26 showed the notice, a block rule's refusal, the hold and the consult through `call_mcp_tool` working, and that
  session is replayed by the tests and through the installed plugin; the same turns typed in an Orchestra terminal have not
  been run yet (User guide → *Antigravity terminals*). Subagent receipts are not available for Antigravity. <!-- agents-x (agy-x) -->
- **Machine load for agents.** Two read-only MCP tools: `machine_status` (CPU, RAM, commit, GPU load and VRAM per card, top
  processes with a rough kind and the Orchestra pane they belong to) and `wait_for_resources` (waits until thresholds hold, oldest
  caller first, at most 10 minutes per call). Command lines are never returned. The pane header shows the same reading for its
  own processes when it is significant.
- **GPU usage and VRAM in the status bar** (VRAM on by default, GPU usage optional), from Windows' own GPU counters, with the
  programs using the most VRAM in the tooltip and a GPU chart in the usage history; for an SSH tab with server metrics, the
  server's first NVIDIA card when `nvidia-smi` is there.
- **Files and long jobs on a host, for agents.** On hosts at `ask` or `full`: `upload_file` / `download_file` (SFTP, one file up
  to 2 GiB, SHA-256 checked; `transfer_status` follows big ones) and `job_start` / `job_status` / `job_tail` / `job_stop` /
  `job_list` (a command detached on the host that survives a dropped connection; logs kept 7 days). At `ask` you approve each
  one; local paths are limited to non-system disks and your Desktop, Documents and Downloads; everything is audited.
- **Search past sessions.** A local full-text index (SQLite FTS5) of the Claude Code, Codex and Antigravity transcripts of every
  detected account: user messages, agent replies, tool calls and truncated tool results, with date, account, project and
  subagent. Keys, tokens and e-mails are removed before indexing; built in the background and updated incrementally (only
  files that changed). Search it from the top of **Consumption** (a result opens the stretch of the session around it) or, for
  agents, with the new MCP tools `search_history` and `read_history`; the calling session is left out of its own results.
  The Codex parser is built from the documented format and is not yet verified against a live install. Set the environment
  variable `ORCHESTRA_HISTORY_INDEX=off` to start Orchestra without the index (no indexing, no index file).
- **One descriptor per agent** (`src/lib/agentkinds.json`): what Orchestra knows about each terminal agent (program, process
  names, launch, sign-in and resume arguments, config home and its environment, session check, transcripts, MCP reader, usage,
  hooks and capabilities) is one entry read by the interface and the backend, instead of lists spread over the code. Adding an
  agent is adding an entry (User guide → *Adding an agent*). Nothing changes for Claude, Codex, opencode and Antigravity.
- **GitHub Copilot CLI and Qwen Code** as *experimental* agents, built from their documentation only and not verified live:
  offered when their program is on PATH; an account and panes, nothing else (not even an entry in the agents tree: their
  process names are not documented).
- **Antigravity panes** show their account, model and context size, and reopen their conversation on restart
  (`agy --conversation <id>`) under the existing *Resume conversations* setting. Read from the files agy writes; no percentage
  (agy does not write the model's window). Resuming in a pane is *experimental*: not verified live.
- **Hooks in Codex terminals** (Settings → Addons, off by default; *experimental: not verified live*): the Super Intelligence
  mode and the guard rules for Codex terminals, through Codex's own hooks. Orchestra passes them on the terminal's command line
  at each launch (`codex --no-daemon -c hooks.<Event>=…`): nothing is written in `~/.codex` or in an account's folder, and
  Codex's own *Hooks need review* step stays with you. Built from Codex's documentation and source (Codex CLI 0.174.0) on a
  machine without Codex, so it has never run against a real one: the card's **Check** says what is missing, and
  `scripts/e2e-si-codex.mjs` is the live check to run once Codex is installed. A turn that Codex or another hook continues
  anyway shows as *unvalidated*; there are no receipts for Codex subagents (User guide → *Codex terminals: hooks*).

### Changed

- **Guard rules: the folder protection refuses writes only.** Writes to the rules folder and to the settings and programs
  agents start with (`bin` of Orchestra's data folder) are still refused, judged by the path they resolve to (the same barrier as
  the Super Intelligence mode); reading the rules through a shell (`cat`, `rg`) or a command that merely names a `guard/` path
  is no longer refused.
- Token counts are **per turn**: Antigravity reports the totals of a conversation, so the header, the log and the live drawer
  now show this turn's new input and, apart, what was read from the provider's cache (`2.5k (+8.0k cached)→99 tokens`). HTTP
  models report and bill the cached part apart too.
- **Second Opinion's default panel is two model families** whenever the health check has seen two working: a second model of a
  family the panel already has, or a broken member, gives its seat to a model of another family (the asking agent's own family
  only when no other one works), and the first line says what changed. With one family it still answers and says "ONE model
  family only". A broken member of any panel gives its seat to a usable model when **Replace a broken advisor** is on, as `ask` already did.
- **`blind` reviews the whole change**: the delta from a base to the working tree (commits, uncommitted changes and new untracked
  files with their contents, without the files that usually hold keys), with a `--stat` of anything cut for size. The base is
  `base_ref`, else the commit the session was on at its first consult, else the merge-base with the default branch. The
  developer's own request and later amendments are attached by the server from the transcript, word for word and labelled as
  such; the advisor still gets nothing of the agent's plan.
- **Real depth at effort `max` / `xhigh`**: no ~500-word limit, higher limits for reading, searching, rounds, time and cost (the
  `deep_*` keys of `models.json`, under ceilings fixed in code), and the level is passed as it is to the providers that take it
  (Antigravity's `--effort` when the installed CLI has it and the model id does not already name a level; OpenAI-style APIs up to
  the provider's `max_effort`, `xhigh` by default). Whatever was sent lower, could not be passed or was cut is said in the header.
- **Crossing rounds are anonymous, and one is the norm**: each advisor reads the others as *Advisor A/B* (stable within the
  thread) and is asked what is wrong or missing, no longer to agree in one line; `rounds` is 0 by default, 1 is one crossing,
  and 2 or 3 are for when the developer asks for more.
- **The `oracle` role is asked in two calls**: first the invariants and edge cases from the problem alone (no transcript, diff or
  solution), then, in the same thread, the comparison with the code.
- **Second Opinion's live test tries every enabled account** of a CLI advisor (one real call each, at the same time) and keeps
  what it saw per account and CLI version. The health check and the `providers` tool now say whether the write-block of an
  account was verified by a live test, is *not live-tested* (it rests on the settings passed to the CLI) or *FAILED* (the test
  wrote a file: a warning on the account, write-blocked: no on its models and in the header of their answers).
- Second Opinion's health check **warns when a Codex account's config starts MCP servers or a `notify`/hook program**: Codex
  runs them next to the advisor too and its read-only sandbox does not cover them. They are named with the fix; turning them
  off for the advisor is not done yet.

### Fixed

- **Receipts: more failures read when the exit code is hidden by a pipe.** GUT's `Failing: 2`, `Failing Tests: 2` and an
  indented `Failing 2`, a cancelled `node --test` test (`cancelled 2` with `fail 0`) and nextest's `1 timed out` now make
  the run fail; a spec reporter's pass line whose test name says "3 failed requests" no longer does; a `go test -run`
  package whose filter matched nothing is not "0 tests" next to one that ran.
- **Second Opinion with Codex** (tested against a stand-in of its CLI only: not verified with a real Codex): a sign-in kept in the
  OS keyring is no longer reported as "not signed in" (`codex login status` is asked when there is no `auth.json`); the tokens
  Codex reports reach the header (they were looked for in the wrong stream) as the total they are; effort `max` is no longer
  lowered to `xhigh` without a word (sent as `max` from Codex 0.174.0 on, else `xhigh` and said, and a CLI that refuses it is
  asked once more with `xhigh`); and the consult runs with `--ephemeral` when the CLI has it, so it is not kept in Codex's
  sessions folder.

- **Long sessions lost the question with Antigravity models** (also in 0.5.x): agy silently cuts a message over ~191 KB, so a
  long transcript could push the question out. The whole message is now kept under 175 KB (the transcript shrinks to the first
  message and the latest part), the question also goes first, files that alone are too big are refused with a clear reason, and
  automatic debate rounds do not start when an answer shows the question did not arrive.
- A transcript with a very long run of characters without spaces (a pasted blob, a long id) could hang a consult for tens of
  seconds while removing emails; it now takes milliseconds.
- A very long first message no longer pushes the latest messages out of the transcript sent to the advisor.
- Second Opinion threads: an empty or refused answer is no longer saved as a turn nor shown to the other advisors as an answer;
  a follow-up that names a folder that cannot be used is refused instead of going on without the thread's folder; an expired
  thread can no longer be followed; a consult cancelled while it ran in the background leaves no turn behind; and two
  processes following the same thread no longer overwrite each other's turn.
- Second Opinion: an attached file is no longer read whole before its size limit applies, and what is not a regular file (a
  pipe, a device) is refused instead of hanging the server. Stopping an advisor (time limit or cancel) now ends the processes it
  started too. File names with accents or other non-ASCII characters are no longer garbled in the `blind` diff.

### Security

- **Host file tools refuse every agent's account folders.** `upload_file` and `download_file` refuse, as local paths,
  `.codex*`, `.opencode*`, `.copilot*`, `.qwen*` and `~/.local/share/opencode` too, as they already refused `.claude*`,
  `.antigravity*` and `.gemini`.
- **Second Opinion's privacy filter and blind delta close the leaks an independent review found.** A quoted secret goes whole
  (`MY_PASSWORD="two words 123"` used to lose only its first word; also single, backtick and `\"…\"` quotes, YAML, PowerShell,
  `set "X=…"`, `--password …`, short values such as Godot's `release_password="abc123"`). Private PEM blocks go also as
  removed/added diff lines, escaped in one JSON string or cut without their END. The home folder goes in its 8.3 short
  name, URL-encoded, through UNC shares and without the drive; account folders go also after `%HOME%`, `$env:HOME`,
  `$USERPROFILE`…, wherever the configured accounts, `CLAUDE_CONFIG_DIR` or `CODEX_HOME` live, and when they were created
  after the server started. More token prefixes (`npm_`, `pypi-`, `hf_`, `whsec_`, `ya29.`, `AGE-SECRET-KEY-1`, `xapp-`,
  SendGrid) and `Authorization:` with any scheme. New files never sent by path (`secrets/`, `.ssh/`, `.gnupg/`, `.aws/`,
  `.docker/config.json`, `.kube/config`) and by name (`*.env`, `.dev.vars`, `.my.cnf`, `.yarnrc.yml`, `auth.json`,
  `service-account*.json`, `*-key.json`, `*.ovpn` / `.asc` / `.der`, SQL dumps, Godot's `export_presets.cfg`), and
  scripts or docs named after a secret (`set_api_key.ps1`, `passwords.md`); a new file reached through a junction or a
  linked folder to outside the repository is not read. Session transcripts are read bounded (first 2 MB + last 16 MB),
  git's diff output is bounded and the delta is cut before it is filtered (a large diff used to be filtered whole). The
  filter is also faster: 10 MB in ~0.15 s instead of ~1.3 s.
- Second Opinion rejects a project folder that **contains** one of its protected folders (for example a parent of Orchestra's data
  folder, where the keys and threads live), not only one inside them.
- Second Opinion: `session_id` can no longer name a file outside the session folders (`../`); a thread is never continued with
  another backend than the one that held it (a model alias edited to another address or model starts a new consult); protected
  folders are recognised through a junction, a link or a network path to the same place; and keys are also removed from what
  is sent when they are written in lower case, camelCase or inside JSON, or are PEM blocks.
- Second Opinion `blind`: new untracked files are capped (30 files / 60 KB, 60 / 200 KB at `xhigh` / `max`; newest first, the
  rest named with their size) and never sent when the name looks like keys or local settings (`.netrc`, `.pgpass`,
  `.git-credentials`, `.npmrc`, `kubeconfig`, `*.local.json`, `*.tfvars`, SSH key names (`id_rsa*`, `id_<x>`), names with *token* / *password* /
  *api_key* that are not source…); what is held back is named and sets `truncated=1`. `.netrc` passwords are removed too.
- Second Opinion: an identity filter writes the home folder as `~` (every spelling, also inside JSON), Claude Code's encoded
  form of it as `[home]` and agent account folders (`.claude-<name>`, `.codex-<name>`…) as `.claude-[account-1]`… in the
  transcript, the delta, file headers and tool errors; API advisors are shown the folder filtered. Not covered: CLI advisors
  get the real folder path (they open files by it) and Antigravity the real paths of attached images; a user name on its
  own outside a path.

## [0.5.2] - 2026-12-07

Second Opinion: see who an agent is consulting and watch the consult live; the addon can be switched off.

### Added
- **"Consulting …" under the agent status.** While a Claude session waits on a Second Opinion call, a tab under the pane header
  (and a line in the agent tree) says which models it is asking: "consulting Gemini 4 Neon", or "consulting several: Gemini 4
  Neon, Claude Opus" for a panel or parallel calls. The status badge keeps saying "working". Calls without models show the
  configured defaults. Models get an optional `label` (the template sets it for the built-in ones).
- **Watch a consult live.** Clicking that tab opens a read-only drawer, like the subagent viewer: model, elapsed time, what was
  sent (question, size, folder, images), the steps (account used or skipped, thinking, files read, searches), the answer as it
  arrives and any error, with one tab per model for a panel. The addon writes one event file per consulted model in its data
  folder (`live/`, scrubbed like everything it sends, deleted after 24 h); Orchestra only reads files of that session.
  Antigravity and Claude show step by step; Codex and OpenRouter show the start and the answer. Agent sessions already open keep
  the old addon until they restart.
- **On/off switch for Second Opinion.** The card header has a switch: off unregisters the addon from every account it is in
  (and remembers them); on registers it there again.

### Fixed
- Without Node.js the Second Opinion accounts and *Apply* were locked, so the addon could not be removed. Unticking and applying
  no longer need Node; only registering does.
- **Antigravity accounts show up in the account list by themselves.** Like the `~/.claude*` folders, the default Antigravity
  session (`~/.gemini` with `antigravity-cli`) and every `~/.antigravity-<name>` folder agy has signed in to are added at
  startup and with *Scan again*. Removing one from the list keeps it out (*Restore removed* brings it back).

## [0.5.1] - 2026-12-06

Second Opinion: Google advisors can search the code, and a security fix for project folders.

### Added
- **Second Opinion: advisors search the code.** With a project folder the advisors can also **search the code**, not only open files: the Antigravity models get two read-only
  tools, `grep` (regular expression over the file contents, optionally under a path or for a glob) and `glob` (files by path
  pattern), from a small search server that the addon starts for each call (the same script, confined to the folder: no ignored,
  binary or key files, no links out of it, capped output, linear-time regular expressions, at most 40 searches). Only those two
  tools are allowed; writing, commands, URLs and any other MCP tool stay blocked. Claude keeps Read/Grep/Glob and Codex is told it
  can search with read-only commands in its sandbox.

### Security
- **Second Opinion: a project folder no longer starts processes.** `agy` loads and starts the MCP servers, hooks and plugins of
  `.agents/` in a folder given with `--add-dir` (and in the folders above it up to the git root), even headless; the permission rules
  only stopped the model from calling them. Now a folder with any of that (anything in `.agents/` beyond skills, rules, workflows and
  `.md` files; for Codex, a `.codex/` folder) is not given to that advisor: it answers without the folder and the reply says
  "folder not shared: it contains agent plugins/hooks (...) that would run". Claude, which starts nothing from the folder, keeps it.

### Changed
- CI: `actions/checkout` and `actions/setup-node` v5 (Node 20 is deprecated on GitHub runners).

## [0.5.0] - 2026-12-06

A big one: Antigravity accounts, the Second Opinion addon, Claude startup options, and the whole codebase now in English.

### Added
- **Antigravity CLI (`agy`) accounts**: a fourth provider next to Claude, Codex and opencode. A new account is a folder
  `~\.antigravity-<name>`; its terminals start `agy` with that folder as `USERPROFILE` and `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`, so
  each account keeps its own sign-in in a file inside its folder (only around the `agy` call: the shell keeps your real profile).
  "Use my existing sign-in" makes a default account on `~/.gemini` that sets nothing. The sidebar and Settings → Accounts show the
  sign-in state and quota bars per model group (5 h and weekly, used share and time to reset) from `agy usage --json`, at most once
  a minute per account in the background, when an `agy` pane exits, and on *Check sign-in*. Running `agy` panes count as agents.
- Known limits: commands that the agent runs from an `agy` account also see the account folder as their `USERPROFILE`; and `agy`
  keeps one shared file in `%APPDATA%\antigravity\credential-user-scope` for all accounts, which Orchestra leaves alone.
- **Addons → Second Opinion** (off by default): an MCP server with two tools, `ask` and `ask_panel`, that lets Claude Code, Codex,
  opencode and Antigravity agents ask models of another family (Gemini through Antigravity, GPT through Codex, OpenRouter or a
  local OpenAI-compatible server) for a second opinion, with the session transcript as context. Orchestra ships it as one Node.js
  script and registers it at user level in the agent accounts you tick (only if Node.js is on PATH); unticking removes only the
  entry it added. The card picks which Antigravity accounts it uses (rotating to the next when one runs out of quota) and which
  models are offered, and keeps an optional OpenRouter key in the vault. A privacy note explains what is sent where.
  The models can also **see images**: `images` takes absolute paths (png, jpg, webp, gif) and the latest images of the session go
  too (`[image n]` stays in the transcript); limits per call, per image and from the session are set in the card, and `dry_run`
  lists the images that would be sent. Claude models are offered as well (`claude -p`, read-only, with account rotation), with a
  note that the same family shares more blind spots. Everything the addon sends and logs is in English (answers follow the
  language of the question); a config with the earlier Spanish keys is migrated without losing anything.
- **Claude startup options** (Settings → Agents): *Don't ask to trust the folder* (Orchestra marks the pane's folder as trusted in
  that account before launching, so the yes/no prompt no longer appears every time), *Bypass permissions* (adds
  `--dangerously-skip-permissions` when the pane starts, without the warning screen; off by default) and *Subagents at once* /
  *Subagents per session* (shortcuts for `CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS` and `CLAUDE_CODE_MAX_SUBAGENTS_PER_SESSION`).
  The two switches are never imported from a backup.

### Changed
- **The codebase is in English**: comments, test names, log and error messages, scripts and docs (`docs/DISENO.md` is now
  `docs/DESIGN.md`). The Spanish UI translation and `README.es.md` stay. Internal work notes left the repository.
- The consumption view's internals were renamed (`consumo` → `consumption`). Your data is migrated on first start: the list of
  dismissed advice and the index folder keep working. If you go back to 0.4.8 afterwards it rebuilds its index and shows the
  dismissed advice again.
- Settings → Terminal: the *Themes for Claude Code* hints are one line; the full explanation is in the tooltip.
- New account folders get `account` as the fallback name instead of `cuenta` (existing accounts keep their folders).

## [0.4.8] - 2026-11-24

### Fixed
- **Right-click pasted twice in Claude Code**: with a terminal app that uses the mouse, the right-click was sent to the app and
  also handled by Orchestra. Claude Code (full-screen renderer) pastes the clipboard on its own when it gets a right-click, a couple
  of seconds later, so the text arrived twice. When *Right-click* is set to *Copy or paste* or *Paste*, the click is now handled by
  Orchestra only and the app does not receive it; with *Nothing* the app gets it as before, and Shift+right-click is unchanged.
- **Mouse clicks did not reach terminal apps on Windows 10** ([#1](https://github.com/Jonirulah/Orchestra/issues/1)): the console
  host of Windows 10 predates mouse support in ConPTY and drops the clicks, so the clickable controls of Claude Code did nothing.
  Orchestra now ships Microsoft's current console host (`conpty.dll` + `OpenConsole.exe` from Windows Terminal, MIT) and uses it
  on Windows 10; Windows 11 keeps the system one. `ORCHESTRA_CONPTY=bundled` or `system` forces either, and the choice is written
  to `conpty.log` in the data folder. Checked on Windows 11 by forcing the bundled host; not yet confirmed on a Windows 10 machine.
- **Mouse reports in the legacy encoding** (apps that do not ask for SGR mouse mode) were not forwarded to the app.
- Copying the same text from the same pane twice within 0.6 s counts as one copy (one clipboard write, one notice).

## [0.4.7] - 2026-11-18

### Fixed
- **The window got sluggish with busy agents**: the «busy» ring next to each agent in the sidebar was animated with `box-shadow`,
  which makes the page restyle and repaint at the monitor's refresh rate (240 times a second on a 240 Hz screen) for as long as any
  agent is busy. It now runs on the compositor (transform/opacity) and looks the same; the indeterminate progress bar of a starting
  pane too. Measured with 6 busy panes: main thread from 32-35 % to 11-14 %. A test now rejects endless animations of anything else.
- **Terminals that lost GPU rendering kept drawing on the CPU forever**: when WebView2 dropped a terminal's WebGL context (busy GPU),
  the pane stayed on xterm's DOM renderer until it was remounted. Orchestra now tries again after 1 s, 5 s, 30 s, 2 min and then
  every 5 min.
- **Each Claude pane resumes its own conversation**, also after *Restart*. Restart used the `--resume` baked when the pane was launched,
  so a pane where you had switched conversation (`/resume`, `claude -r`) went back to the old one, and that one was then remembered for
  the next reopen. A pane switched to another account (or an older saved one) could keep `--continue` and reopen «the latest
  conversation of the folder», which with several panes in one folder belongs to another pane. Two panes remembering the same
  conversation no longer both resume it (only the one that took it last does). Leftover Claude session files whose pid Windows had given
  to another process could make a pane adopt someone else's session: they are now matched by process start time.

## [0.4.6] - 2026-11-18

### Added
- **Agent environment variables** (Settings → Agents): a list of `NAME = value` pairs added to every agent terminal Orchestra
  starts (Claude, Codex, opencode and MCP sign-in terminals, also restored ones). Each account can have its own list (Settings →
  Accounts → *Environment variables*), which wins over the global one when a name is in both. Names are checked (letters, digits
  and `_`, not starting with a digit, no repeats) and the variables Orchestra sets itself to keep accounts apart
  (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `ORCHESTRA_ACCOUNT`) cannot be overridden: such a row
  says so and is not applied. The variables are worked out each time a terminal starts or restarts, so removing one also
  removes it from restored panes. They are included in *Export everything*, except names that look secret (`…TOKEN`, `…KEY`,
  `…SECRET`, `…PASSWORD`).
- **Claude Code experimental code mode** switch (Settings → Agents): adds or removes `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1` in
  that list. Applies to new or restarted terminals; open ones do not change.
- **Window transparency** (Settings → General): *Window opacity* from 30 to 100 % (100, the default, looks as before) and a
  *Background effect* of None, Acrylic or Mica. It applies live, is saved and is included in export/import; text, menus and
  dialogs stay opaque.

### Fixed
- **Subagent list was incomplete**: only the last 1.5 MB of a transcript was read, so in long sessions subagents started earlier
  were missing, and a subagent waiting on a long command was marked finished after 25 s and disappeared. Orchestra now reads
  Claude Code's `subagents/agent-<id>.meta.json` files for the type, description and whether it finished; a subagent is active
  while it has not finished and was written to in the last hour.

## [0.4.5] - 2026-11-14

### Added
- **Markdown colours of your choice** (Settings → Terminal → *Markdown colours*, shown when Claude markdown colouring is on):
  pick the colour of headings, bold and italic, or leave each one on *Automatic (from the theme)*. Includes a preview and a
  button to go back to automatic.

### Fixed
- **Claude markdown kept the old colours after changing theme**: text already on screen now repaints with the new theme (and
  with your own colours) right away, instead of only new output.

## [0.4.4] - 2026-11-13

### Added
- **Refresh button** in the sidebar, next to sorting in *Accounts*: re-reads the accounts and, with *Usage from Anthropic* on,
  asks for the usage of every account right away. A toast says how many were updated and which ones were not.
- **Renew expired sign-ins** (Settings → Agents → *Usage from Anthropic*, on by default): an account that has been idle has an
  expired token, so its bars kept showing data from hours before. Orchestra now runs `claude auth status` in that account and
  Claude Code renews its own token, exactly as when you open Claude there. Orchestra still never reads the refresh token. If the
  renewal fails, the automatic query waits 30 minutes before trying that account again; the refresh button always tries.

### Fixed
- **The Fable (per-model) weekly bar was often missing**: it only showed when Anthropic marked that limit as active and it was
  above the general weekly limit. Anthropic's *active* flag means "the limit that binds right now", so with the weekly limit at
  100 % Fable came as not active even at 100 %. Every per-model weekly limit now has its own row (up to two per account).

## [0.4.3] - 2026-11-11

### Added
- **Color in Claude's markdown** (Settings → Terminal, on by default): Claude Code only gives its markdown a style (# titles are
  bold + italic + underlined, other titles and **bold** are bold, *italic* is italic) in the plain text color. In Claude panes,
  Orchestra now paints them on the way to the terminal with colors from the terminal theme's palette: one for # titles, one
  for bold, one for italic, each readable on the background (≥ 4.5:1) and told apart from the text, and they change with the
  theme. Only text without a color of its own is painted: inline code, errors, diffs and everything else Claude colors stays
  as it is. Codex, opencode, shells and SSH are never touched. Affects new output.
- **Use the terminal theme in Claude** (Settings → Terminal, under *Themes for Claude Code*): Orchestra sets
  `"theme": "custom:orchestra-terminal"` in each Claude account's `settings.json`, so there is no need to pick it with
  `/theme`. It only replaces one of Claude's built-in themes or an Orchestra one, never a theme you chose yourself (also if you
  change it later with `/theme`); the rest of the file is left exactly as it was. Turning it off puts the previous theme back.
  New accounts get it when they sync. Claude reads the theme when a session starts: open sessions keep theirs until restarted.

## [0.4.2] - 2026-11-10

### Added
- **Themes for Claude Code** (Settings → Terminal): Orchestra writes a Claude Code theme for every terminal theme (built-in and
  your own) into each Claude account, plus *Orchestra · Terminal theme*, which is rewritten whenever you change the terminal
  theme. Pick one in Claude with `/theme` (new sessions). Each theme keeps what every Claude color is for (text, inline code and
  permission prompts, Claude's orange, borders, diffs, your message background…) and takes it from the theme's palette, readable
  on its background. Turn on *Keep them installed and up to date* to keep them in sync and add them to new accounts, or use
  *Install now*. Only `orchestra-*.json` files in each account's `themes` folder are written. Headings, bold and italic have no
  color of their own in Claude Code: they use the text color.

## [0.4.1] - 2026-11-10

### Added
- **Letter spacing** for the terminal (Settings → Terminal), from -2 to +8 px.

### Fixed
- **Installed fonts missing from the font list**: it only offered a fixed set of 22 fonts, so any other font you installed
  (Asterisk Mono, for example) never showed up. It now lists every installed font, monospaced ones first (measured, not taken
  from the font's own flag, which is often wrong), then the rest. A font installed while Orchestra is open is shown apart with a
  note: Windows only hands new fonts to Orchestra when it starts, so quit it from the tray and open it again.

## [0.4.0] - 2026-11-07

### Added
- **Automatic updates** from the GitHub releases (installed version): checks at startup and every 6 hours, shows a notice in the
  top bar with the release notes, and *Update* downloads the installer, verifies its signature, installs it and restarts
  Orchestra, warning first if agents are working or SSH sessions are open. Settings → General: turn the automatic check off or
  *Check now*. The portable exe only offers to open the download page.
- **MCP view** (top bar → MCP): one table with every MCP server of every account (Claude user and local scopes, Codex, opencode).
  Test servers and see their tools or why they fail; install one in several accounts at once from a form or a command pasted from a
  README; compare two versions of the same server and make the others equal to one; remove it; approve, turn on or sign in where an
  account needs it. Every change shows the exact edit first and the last one can be undone. Each server shows roughly how many
  tokens its tool definitions add to every session.
- **Consumption view** (top bar → Consumption): where Claude Code tokens go, computed locally from the transcripts, by period
  (today, 7 or 30 days), session, project, model and subagent, in input-token equivalents or estimated USD. A drawer per pane shows
  the current session. Advice cards rank the biggest wastes with the saving as "before → after" and the assumption behind it.
- **Copy report for your AI**: a Markdown summary of the consumption analysis to paste into a chat, also available to agents as the
  read-only MCP tool **`usage_report`**.
- **Paste images into terminals**: `Ctrl+V` / right click with an image in the clipboard, or drop image files on a pane. Local
  panes get the path of a PNG saved in a cache folder (cleaned after 24 hours, 25 MB limit); SSH panes upload it to
  `~/.cache/orchestra-paste/` on the server first and get the remote path.
- **Reliable copy**: copying goes through the system clipboard (Rust, with the browser API as fallback) and always shows a
  *Copied (N)* notice or the error. Works in apps that capture the mouse (hold `Shift` to select; a hint says so), with right
  click on a selection, and with OSC 52 sent by remote apps (write only, 1 MiB limit).
- **Visible SSH reconnection**: a dropped pane is veiled with its state (reconnecting, attempt N, countdown; or gave up and why:
  login rejected, host key, refused, timeout, unreachable) with *Restart* / *Close*, and a separator in the terminal marks when it
  came back and how long it was down.
- **Need attention**: `Ctrl+Shift+A` jumps to the next agent waiting for you, across tabs; a sidebar block lists them all. When the
  window is not in front, Orchestra flashes the taskbar and can show a Windows notification.
- **Files drawer (SFTP)** per SSH host: browse, filter, hidden files, upload (button or drop), download, new folder, rename, delete,
  with progress and cancel. Own SFTP v3 client over the same `ssh.exe` (keys, vault, jump host, strict host-key checking).
- **Port forwarding**: ports announced in an SSH pane's output (for example a dev server on `localhost:3000`) offer *Forward* /
  *Open in browser* / *Ignore*; the ports chip lists tunnels (open, copy URL, keep for every connection, stop). One `ssh -N` per
  tunnel bound to `127.0.0.1`, reconnects with backoff and keeps the same local port; another one is picked if it is busy.
- Release tooling: `scripts/release.mjs` (version bump, signed build, `latest.json`, the `gh release create` line),
  `bump-version.mjs` and `latest-json.mjs` with tests; process in `docs/dev-notes/actualizaciones.md`.

### Fixed
- `Ctrl+Shift+C` with nothing selected no longer empties the clipboard, and copy errors are no longer silently lost.
- Auto-compact no longer types `/compact` over a prompt that has unsent text, and Settings → Agents now explains why it is not
  acting on each running agent.

### Known limitations / not yet tested on real hardware
- 0.2.0 and 0.3.0 do not include the updater: install 0.4.0 by hand once; from then on updates are offered automatically.
- Tested with unit tests, fake servers, a local sshd and the browser demo, but not yet in the real window against real servers:
  the Files drawer (SFTP) from the interface, port-forwarding tunnels in the app window, uploading a pasted image over SSH, a
  real network drop during reconnection, the Windows notification and taskbar flash, and Codex with these features.
- If Orchestra is killed abruptly (crash, Task Manager), the helper `ssh` processes of tunnels, SFTP and server metrics can be left
  running.
- Clicking the Windows notification does not focus the pane. Uploads over SFTP with Windows' `ssh.exe` are slow (about 12 MB/s).

## [0.3.0] - 2026-11-07

### Added
- **Usage history** in the status bar: a chart button next to the host name opens the last 60 minutes (or as long as the app has
  been open) of CPU, RAM and swap, network and disk, with current, max and average values and a shared cursor. Samples are taken
  every 5 s in the background while the status bar is on; gaps are shown as gaps. On an SSH pane with server metrics enabled it
  shows the server's history.
- **SSH host folders and ordering**: drag hosts within and between folders, drag folders, or use Alt+↑/↓ and the context menu.
  Sort by manual order or name A-Z. Folders can be created, renamed, collapsed (remembered) and deleted (their hosts move to
  "No folder"). The host dialog suggests existing folders.
- **Saved workspaces**: right-click a tab to rename (also F2 or double-click), duplicate, save, close or close the others. Saved
  workspaces keep the grid and how each pane starts (folder, command, host, account), never secrets or terminal output, and can be
  opened, renamed, overwritten or deleted from the button next to "+" and from the command palette. Claude panes start a new
  conversation when a saved workspace is opened. Included in the full backup.
- **Agent card**: hovering an active agent for a moment shows its model, state and for how long, context use against the model
  window, cache time left, current tool, your last prompt, todos, subagents and session totals. Delay configurable in Settings →
  Agents, can be turned off.
- **Notification sounds** (synthesised, no audio files) when an agent needs attention or finishes, with choice of sound and volume.

## [0.2.0] - 2026-11-07

### Added
- MCP tool **`run_command`**: agents can run one command on a saved SSH host and get stdout, stderr, exit code, a `truncated` flag
  and the duration back. It follows the host's agent access level: `read` refuses (naming the mode), `ask` shows a dialog with the
  host and the exact command and runs only if you approve (denied or unanswered after 120 s means it does not run), `full` runs
  directly. Default timeout 60 s (max 600 s, then `ssh` is killed), output capped at 64 KB per stream, host keys are never accepted
  automatically, credentials never leave the vault or appear in results.
- Every `run_command` attempt, including refused ones, is written to the MCP audit log (time, host, mode, decision, command, exit
  code, duration, first 2 KB of output). Settings → MCP shows the command and the decision.
- English and Spanish text for the approval dialog and the new access level descriptions.

### Changed
- The MCP server is no longer read-only: its instructions and tool descriptions say so, and tell the model that command output is
  untrusted data. Host access levels `ask` and `full` now mean what their labels say.
- For hosts at `ask`/`full` the interface now also sends the local backend the key path, jump host and vault entry name needed to
  start `ssh`. They are never returned over MCP.

## [0.1.0] - 2026-11-07

First public release. Windows 10/11 only. Distributed as a portable `Orchestra.exe` and a per-user NSIS installer
(`Orchestra_0.1.0_x64-setup.exe`, English / Spanish). The binaries are not code-signed.

### Terminals and layouts
- Adjustable grid with draggable aligned splitters, workspaces, maximize, in-pane search, drag and drop.
- Real PTYs (ConPTY) owned by the Rust backend: closing the window hides Orchestra to the tray and keeps processes running;
  output is buffered (2 MiB per terminal) and replayed.
- Automatic detection of PowerShell, cmd, Git Bash and WSL distributions.
- Context menus, command palette, 21 built-in color themes, theme import (Windows Terminal, iTerm2, Alacritty, Orchestra JSON) and
  export, fonts, cursor, scrollback, accent color, notifications.

### SSH
- Host list with groups, tags, jump host, optional tmux persistence, `~/.ssh/config` import and quick connect.
- Vault: passwords and key passphrases in the Windows Credential Manager, delivered to `ssh.exe` through an `SSH_ASKPASS` helper.
- Host-key policy (confirm new host keys, or trust on first use) with per-host override.
- SSH key manager (list, generate ed25519, copy public key, install on a server).
- Auto-reconnect with backoff and a latency badge in every SSH pane (both on by default, fully adjustable).
- Optional per-host server metrics (Linux) in the status bar over a second SSH connection.

### AI agents
- Claude accounts (one config folder per subscription), Codex accounts (`CODEX_HOME`) and opencode accounts, with sign-in and
  sign-in check from inside Orchestra; sidebar accounts can be filtered, grouped by provider and sorted.
- Account chosen per terminal; Claude conversations resume after a restart.
- Active-agents tree (status, tool, context size, cache countdown, tasks, subagents, tokens) and a read-only live subagent viewer.
- Usage bars (5 h and 7 d) captured from Claude Code's status line; optional, opt-in usage query to Anthropic.
- Account selection policies and experimental auto-compact while away.
- Local MCP server (read-only) exposing the hosts and terminals you allow, with an audit log.

### Status bar and git
- Status bar with local metrics, agent counts and Claude usage; per-tab item lists; context items that follow the focused pane.
- Git branch chip in local panes (changes, ahead / behind, conflicts, operation in progress), read-only.

### Data
- Full backup: export / import of settings, hosts, accounts, themes and workspaces (no secrets), merge or replace.
- State in `%APPDATA%\dev.orchestra.app\`, overridable with `ORCHESTRA_DATA_DIR`.
- Interface in English and Spanish.

### Known limitations
- Real SSH drop reconnect, server metrics against real servers and the installer on a clean machine have not been verified in the
  field; CI has not run yet. No SFTP, no MCP write access. See the README for the full list.

[0.1.0]: ../../releases/tag/v0.1.0
