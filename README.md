<p align="center">
  <img src="assets/icon.png" alt="Orchestra logo" width="96" height="96">
</p>

<h1 align="center">Orchestra</h1>

<p align="center">
  A terminal, SSH and AI-agent manager for Windows.<br>
  <a href="README.es.md">Leer en español</a>
</p>

<p align="center">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
  <img alt="Platform: Windows" src="https://img.shields.io/badge/platform-Windows%2010%2F11-0078D4.svg">
  <img alt="Version 0.6.2" src="https://img.shields.io/badge/version-0.6.2-orange.svg">
</p>

Orchestra puts your terminals in an adjustable grid on the right and, on the left, a sidebar with your Claude Code / Codex / Antigravity /
opencode accounts, your SSH hosts, your local shells and, live, what every AI agent is doing. It is built with Tauri 2 (Rust), Svelte 5 and
xterm.js: an executable of about 23 MB, no Electron.

![Orchestra main window (demo data)](docs/screenshots/overview.png)

> Screenshots in this repository are taken in the built-in **demo mode** (fake data, no backend). Orchestra is a young project:
> read [Status and known limitations](#status-and-known-limitations) before relying on a feature.

## Why Orchestra

- **Several AI subscriptions, one window.** Keep as many Claude accounts as you have (and Codex, Antigravity or opencode ones), see how
  much of each 5-hour / 7-day quota is left, and open a terminal with the right account in one click.
- **Agents you can watch.** The sidebar shows every running agent (status, current tool, context size, prompt-cache countdown, tasks,
  subagents, tokens). Click a subagent to follow its transcript live.
- **Terminals that survive.** The Rust backend owns the processes: closing the window hides Orchestra to the tray and your sessions
  keep running.
- **SSH without friction.** It uses the system `ssh.exe`, so your keys, ssh-agent, `~/.ssh/config` and `ProxyJump` just work, plus a
  vault for passwords, auto-reconnect and a latency badge.
- **Honest about privacy.** No telemetry; beyond SSH, Orchestra itself only checks for updates (can be turned off), resolves SSH host
  names for their country flags (can be turned off), contacts an MCP server when you test it and, if you turn them on, asks
  Anthropic for your usage or sends Second Opinion consults to the advisors you pick. See [Security and privacy](#security-and-privacy).

## Super Intelligence: your agent talks it over with other models

> **New in 0.6.0.** The Second Opinion addon is no longer a one-shot question: your agent keeps a **conversation**
> with advisors from other model families (Gemini, GPT, Claude, a local model), and a **panel of them debates itself**, all on
> the subscriptions you already have.

- **It talks back.** Every consult returns a thread id. With `follow_up` the agent answers the advisor in the same conversation:
  it rebuts a claim with evidence from the code, sends the data the advisor asked for (each advisor ends with
  *"What I need from the agent:"*), or shares a project folder it can now read. Advisors are told to change their mind only on
  evidence, and to say so when they do.
- **One conversation per session.** By default (`context: "continue"`) a new consult with the same model carries on this
  session's thread with it: only what happened in the session since the last consult is sent, not the whole transcript again.
  The agent picks another mode when it matters: `"fresh"` starts a new conversation with the whole transcript (when the
  advisor has committed to a position, the topic changed, or before calling something important done), and `"blind"` sends
  no transcript and no plan at all: the advisor gets the question, the files, everything that changed in the repository since
  a base commit (commits, uncommitted changes and new files; `base_ref` sets the base) and your own request, copied by
  Orchestra word for word (to verify a finished change, or when the agent's own framing may be the problem). The caller's
  effort sets the default: at `max` every consult is fresh
  and one panel member goes blind; at `xhigh` a thread starts fresh after 6 turns (configurable). Every answer says which mode
  was used and why. If the session was compacted, the thread expired or the session grew too much since, it starts a new
  thread on its own and says so.
- **Roles.** `role` (or `roles` per model in a panel): `red_team` hunts for the smallest counter-example that breaks the
  proposal; `oracle` writes the invariants and edge cases a correct solution must meet before it looks at the code (two calls:
  the first one gets the problem only).
- **A panel that argues.** `ask_panel` puts all its models in one thread; without `models` it asks two different model
  families whenever two work, and says so when only one does. `follow_up` with `cross: true` gives each one the others' latest
  answers without their names (*Advisor A/B*): it must say what is wrong or missing in them and whether its verdict changes.
  `rounds: 1` runs that crossing on its own (2 or 3 only when you ask for more) and returns every round. An advisor can also
  suggest `Ask <model>:` to have another family check a concrete point.
- **As deep as you ask, and it says what it did.** At effort `xhigh` / `max` advisors get no length limit, more room to read and
  search, and the real effort level where their provider takes it. Every consult opens with one line that can be counted:
  `[context_used=blind by=agent] families=2 answered=2 failed=0 cross=1 truncated=0 avail=2 delta=3` (the families that
  answered, the failures, whether answers were crossed, whether anything was cut, how many families can be asked right now,
  and how many files of the change a blind advisor really got), then the effort really sent. A blind consult with nothing to
  show says `NO DELTA SENT` and why (for a change already committed: pass `base_ref` = the commit before it).
- **Less of you in what is sent.** A privacy filter removes keys, tokens, passwords (quoted values whole, private PEM blocks
  also inside a diff) and e-mails, and writes the home folder (in any spelling) and agent account folder names as `~` /
  `.claude-[account-1]`. New untracked files are capped, and files that usually hold secrets are never sent: `.env` files,
  `auth.json`, Godot's `export_presets.cfg`, `.aws/`, `.ssh/`, key files and others listed in the guide. CLI advisors still get
  the real folder path, and a bare user name outside a path is not filtered.
- **Threads you can find again.** The `threads` tool lists this session's threads (models and turns, age, folder, topic). They
  are kept 14 days.
- **Optional background mode.** With **Settings → Addons → Second Opinion → Consults in the background**, agents that support MCP
  tasks keep working while a consult runs and get the answer later; cancelling a consult stops the model's process.
- **Every advisor checks the code itself.** Each one can read and search the project folder, read-only: Antigravity models
  with `read_file` plus Orchestra's search server, Claude with Read/Grep/Glob, Codex in its read-only sandbox, and now
  OpenAI-style models (OpenRouter, OpenAI, a local server) through a tool loop with `read_file`, `list_dir`, `grep` and
  `glob` confined to that folder (no writes, no commands, secrets and `..`/junction escapes refused). The loop stops at 20
  rounds, 400 KB of tool output or $0.50 per consult (60 rounds, 1.2 MB and $2 at effort `xhigh` / `max`; all configurable,
  under ceilings fixed in code); a model without tool support answers from what was
  sent, and the header says so. The header and the log count tool rounds, files read, searches, cached tokens and cost.
- **It knows which advisors work.** A health check finds, per provider and account, whether the CLI is installed (and
  recent enough), signed in, how much quota or credit is left, which models the account really offers, and what the advisor
  can do in the folder. **Settings → Addons → Second Opinion** shows one row per provider with a status dot, details and the
  fix, and whether each account's write-block was verified by a live test; the `providers` tool gives agents the same. A broken model is refused up front with the reason (or, if you allow it,
  replaced by one of another provider), instead of failing in the middle of a consult.

Real runs, 2026-12-08 (tokens are per turn: new input, then the part read from the provider's cache):

| What | First call | Next turn |
|---|---|---|
| Neon (Antigravity) remembers a code word from the first turn | 6.0 s · 10.1k | follow-up: 5.4 s · 2.5k (+8.0k cached) |
| Neon reviews code, then answers a follow-up about it | 262 s (read the files) | follow-up: 56 s, read 0 files |
| Panel Argon + Neon, then `cross` | 15 s / 28 s · 11.0k / 10.1k | 15 s / 30 s · 3.7k (+9.0k cached) / 4.7k (+8.0k cached) |
| Neon, session of 83k characters, then two `continue` | 13.1 s · 26.8k (+8.4k cached) | 11.1 s and 5.6 s · 27.7k and 29.7k (+8.8k / +8.0k cached) |
| GPT 6 Luna (OpenRouter), session of 96k tokens | 2.4 s · 96k tokens · $0.012 | follow-up: 95 new (+96.5k cached) · $0.0011 |
| Neon, `blind` review of an uncommitted change | | 29.5 s: read the file, found a falsy-value bug, saw no transcript |
| GPT 6 Luna, tool loop on a small project | 2.1 s · 1.9k→89 tokens · $0.0003 · 1 tool round, read 2 files, right `file:line` | |

In a panel on server-authoritative sync against lockstep for 200 zombies in a Godot co-op game, `cross` made each model attack
the other's answer: Argon caught that Neon's single `PackedByteArray` per tick (1.6-2.4 KB) is over the ~1200-byte MTU and
fragments, both flagged that the other had missed lag compensation, and Neon, rebutted with evidence, withdrew a suspicion it had
raised. In the smaller panel of the table (4-player co-op), `cross` had Argon add what Neon missed: redundant recent inputs in
every UDP packet, so a lost packet does not drop a shot or a jump.

**The honest cost:** a follow-up or a `continue` is **faster** (the advisor does not re-read the project or rebuild its
reasoning) and usually **cheaper**: HTTP models (OpenAI, OpenRouter) and Claude read the earlier turns from their prompt cache
(GPT 6 Luna above: a tenth of the price). Antigravity's cache is not guaranteed: in one run it served 30k of a 32k
conversation, in another only its own ~8k system prefix, so each turn paid the conversation again. A continued conversation
also carries the advisor's earlier view; `fresh` and `blind` are independent, and pay the whole context again.

### Super Intelligence mode: the consult happens without you asking

Second Opinion only helps when the agent remembers to use it. **Super Intelligence mode** makes Orchestra check it, per terminal:
click **SI** in the header of a Claude Code terminal (or of a Codex or Antigravity terminal with its hooks on, experimental: see
below) and choose a level (or set a default for every terminal, or per account, in **Settings → Addons → Second Opinion**).

- **When it fires.** By default only when a turn shows **risk**: it touched a sensitive path (`**/net/**`, `**/anticheat/**`,
  `**/vault/**`, `**/physics/**`, auth, migrations, release scripts; the list is yours to edit), the change is large (150+ lines
  or 6+ files by default), the same test or build failed twice in a row, or the agent is about to launch subagents or has done
  long work. A question, a rename or a typo fix is never held back. The other setting, **every turn that changes files**,
  costs a consult on every edit.
- **What it does.** Claude Code hooks that Orchestra adds to the sessions it launches (through its own `--settings` file; your
  account settings are never edited). If a turn that fired ends without a consult, the agent is sent back **once** with the
  reason; launching agents is refused **once** until the plan has been consulted. It never loops: the second time it lets the
  agent finish, and if anything fails the hook allows. Codex and Antigravity terminals reach the same checks through their own
  hooks (below).
- **What counts.** A consult counts only if an advisor
  **answered** (an error, or a panel where nobody answered, does not), and only if it came **after the last code change** of the
  turn: an edit, a shell command that writes a file, or a subagent that comes back having changed code. Change code after the
  consult and another one is due. A *debate* needs answers from **two model families**; when Second Opinion has a single family
  the level can still be met and the indicator says *one family*. For *max*, cold means `blind` and nothing else, and a blind
  advisor that was shown no file (`delta=0`, usually because the changes were committed first) does not count when the turn
  changed code. The hook checks the answers (who answered, which families, blind or not, when); the cross round and what a
  follow-up says are asked of the agent, not checked.
- **The work tree.** In a git repository the hook also looks at the files themselves: it notes the work tree (HEAD, and size
  and time of every file `git status` lists) at the prompt, when an advisor is asked and at the end. A consult counts only if
  no code file changed after it was asked, whatever changed it (a shell, a script, a formatter, an MCP tool, a subagent); a plain
  `git commit` of what was reviewed is not a change. Files the turn changed this way count as risk signals like edits. It
  cannot tell who wrote a file: another agent, a build or you writing in the same work tree during the turn count too.
- **What it cannot see.** Outside a git repository, ignored files, more than 5000 changed paths, or git missing or slower than
  2 s: then only the transcript counts, and changes made by a script or an MCP tool are invisible. Codex and Antigravity
  terminals pass the advisor's call through their adapters (experimental, not verified live). It holds a turn
  once; the second time it lets it go and marks it unvalidated.
- **Its own files.** In a terminal with the mode's hooks (Claude Code; Codex and Antigravity through their adapters), writes into
  Orchestra's `si`, `bin`, `guard` and `agent-hooks` folders are refused,
  in subagents too, so the agent cannot switch the mode off by editing its settings. Reading them is fine. It stops the obvious
  write (file tools, redirections, `rm`, `mv`, `Set-Content`…), not every way around it: it is not a sandbox.
- **What you see.** A second line under the terminal's status: `SI · debate · risk: large diff · 1 this turn · 4 in session ·
  consulted`, also in the agent tree, with a warning when the Google quota for the advisors is low. When the hook let a turn go
  on without the consult its level asks for (it never asks twice), the line says **unvalidated** until a consult that meets the level answers,
  and the hook log records it. It floats over the terminal, so nothing is resized. Your own statusline gets the level in
  `ORCHESTRA_SI_LEVEL`.

| Level | What the agent must do when it fires | What it costs per fired turn |
|---|---|---|
| **consult** | Ask one advisor. It chooses whether to continue the session's thread or ask blind | 1 advisor answer: about 10-30 s; input = the session so far (the 10k-100k tokens of the table above) |
| **debate** | A panel answered by two model families (a cross round is asked for, not checked) | 2 answers per panel model (with two models: 4), about 1-2 min; the cross round re-sends the thread |
| **max** | A debate, at least one advisor asked **blind** that was shown the change (only the diff and your request, none of the agent's story), and a follow-up that answered (the agent is asked to answer every objection with evidence there; the hook checks that the follow-up was answered, not what it says) | A debate plus a blind consult and a follow-up turn: 6 or more advisor answers, 2-4 min or longer when advisors read the project |

It is **off** by default. Which agents it works with comes from what each agent's hooks can do, and Settings lists them: a
terminal whose agent cannot hold back the end of a turn shows the mode as unavailable instead of pretending, and hooks that were
built from an agent's documentation and not yet seen working are labelled *experimental (not verified live)*. The mode cannot make a
weak consult good; it guarantees that one happens when the turn calls for it, and that you can see it did, or that it did not. At
**max**, the blind advisor may be one Second Opinion chose by itself (at effort `max` one panel member goes blind): the hook reads
the `[context_used=…]` tag that every answer carries, and next to it the counters of who answered (`families=`, `answered=`). An
answer from an older Second Opinion without those counters cannot show two families, so it does not meet *debate* or *max*.

**Codex terminals** can get the mode and the guard rules through Codex's own hooks (Settings → Addons → *Hooks in Codex
terminals*, off by default). This is *experimental (not verified live)*: it was built from Codex's documentation and source
code and has not run against an installed Codex yet. Orchestra passes the hooks on the terminal's command line and edits nothing
in your Codex configuration; what it cannot hold shows as *unvalidated*. `scripts/e2e-si-codex.mjs` is the check to run once
Codex is installed (see the [user guide](docs/USER_GUIDE.md#codex-terminals-hooks-experimental-not-verified-live)).

**Antigravity terminals** can get them too, through a small plugin for the agy CLI that you install per account (Settings →
Addons → *Antigravity: Orchestra hooks*; **Remove** leaves the configuration byte for byte as it was). It answers only in
terminals opened by Orchestra. Also *experimental (not verified live)*: one real session of agy 1.5.26 showed the notice, a
block rule's refusal, the hold and the consult working, and that session is replayed by the tests; the same turns typed in an
Orchestra terminal have not been run yet (see the [user guide](docs/USER_GUIDE.md#antigravity-terminals-opt-in-plugin)).

### Also new in this release

- **Subagent receipts.** When a Claude Code subagent returns, the parent gets a receipt computed by code, not by a model: last
  test and build commands with their exit codes, code edited after the last passing run, writes outside the working tree,
  failed commands never retried, git operations, and whether it ended by itself or was cut. A test run counts as passed only
  when its output shows that a test ran (the summaries of the common test runners are read even when a pipe hides the exit
  code); test erosion and, in the Super Intelligence mode, risky edits no Second Opinion reviewed are flagged.
- **Guard rules.** **Settings → Rules** holds your own `warn` / `block` rules, checked before an agent uses a tool (Claude Code,
  and Codex and Antigravity terminals with their hooks on). Agents can read the rules but not write them: the built-in
  protection of the rules folder and of `bin` refuses writes only, so reading the rules from a shell is no longer refused.
- **Machine load, with GPU and VRAM.** The status bar shows VRAM (and, optionally, GPU usage); agents can call
  `machine_status` and `wait_for_resources` before they start something heavy, so two of them do not fill the RAM or the VRAM
  at once.
- **Files and long jobs on SSH hosts, for agents.** `upload_file` / `download_file` over SFTP with SHA-256, and detached jobs
  (`job_start`, `job_status`, `job_tail`, `job_stop`) that survive a dropped connection, under the same per-host permission
  and audit as `run_command`.
- **Search past sessions.** A local full-text index of your Claude Code, Codex and Antigravity transcripts, from the top of
  **Consumption** and, for agents, as `search_history` / `read_history`. Keys, tokens and e-mails are removed before indexing;
  `ORCHESTRA_HISTORY_INDEX=off` turns the index off.

The [user guide](docs/USER_GUIDE.md) has a section for each.

## Features

**Terminals and layouts**
- Adjustable grid (1×1, 2×1, 1×2, 2×2, 3×3, 4×4 …, *1 + 2* and *Automatic*, which grows with the number of panes) with draggable
  aligned splitters, several workspaces (tabs) you can reorder and move panes between, maximize, search in a pane, drag and drop.
- Real PTYs (ConPTY). Output is buffered (2 MiB per terminal) and replayed when the window comes back from the tray.
- PowerShell, cmd, Git Bash and WSL distributions are detected automatically.
- Context menus (sidebar, accounts, grid background, status bar) and a command palette (`Ctrl+Shift+P`) that
  also jumps to any open pane. Each saved SSH host lists its open sessions with their state in the sidebar.
- **Paste images** into a terminal (`Ctrl+V` with an image in the clipboard): local panes get the path of a PNG saved in a cache
  folder; in SSH panes the image is uploaded to the server first. **Drop any file** on a pane: local panes get its path; SSH panes
  upload it into a private folder on the server (deleted when the pane closes) and get the remote path. **Copy** goes through the system
  clipboard with a visible "Copied" / error notice, also from apps that use the mouse (hold `Shift` to select) and via OSC 52.

**SSH**
- Host list with nested folders and tags; import from `~/.ssh/config` (pick the hosts; `Include` and `Host *` resolved like ssh)
  or from a hosts file (Orchestra, Whip, Agentrium); quick connect (`user@host:port`) as an unsaved host with Files and port
  forwarding; optional persistent `tmux` session, jump host, per-host color and notes.
- **Vault**: passwords and key passphrases are stored in the **Windows Credential Manager** (never in the state file) and handed to
  `ssh.exe` through an `SSH_ASKPASS` helper, so nothing is typed into the terminal.
- **Host-key policy** for hosts with a saved secret: *Confirm new host keys* (default; shows the fingerprint first) or *Trust on
  first use*, global with a per-host override.
- SSH key manager: list the keys in `~/.ssh`, generate an ed25519 key, copy the public key, install it on a server.
- **Claude on a server** (opt-in, off by default): *Open Claude here* on a saved host runs Claude Code on that server with one of your
  Claude accounts, through a `claude setup-token` token kept in the Credential Manager. The token is typed by Orchestra into the
  SSH session after a handshake (echo off), never in arguments, files or the state; on the server it is in the environment of the
  remote `claude` process (and of the commands it runs); nothing is installed on the server. Read the
  [risks](docs/SECURITY.md#remote-claude-opt-in-an-account-token-on-an-ssh-host) before turning it on. Optionally *kept alive* in a
  tmux session on the server, so it survives a dropped connection or closing Orchestra; a kept-alive pane can be detached and
  reattached, and a plain one moved into tmux later (*Make it live*). An account can also be **only a token**
  (no folder or sign-in on this computer), used only for this. Each host can have its own account or **account tag**, and a click
  on the host opens Claude there with it (Shift+click: the shell).
- **Auto-reconnect** with backoff when an established session drops (countdown bar, *Reconnect now*, *Cancel*) and a **latency
  badge** in every SSH pane header (green / amber / red; tooltip with last, min, avg, max and loss). Both are on by default and every
  number is adjustable. A dropped SSH pane is veiled with its state (reconnecting, attempt N, or gave up and why) and, when it comes
  back, a separator marks how long it was down.
- A **country flag** next to each SSH host in the sidebar; hover it for the country, the network (`AS13335 · Cloudflare, Inc.`) and
  the address. The host name is resolved with the system resolver (your DNS server sees it, as when `ssh` connects) and the
  address is looked up in a database built into the app: no address goes to any geolocation service. Private and Tailscale
  addresses get a small network mark instead; hosts behind a jump host and local names (`.local`, `.lan`, single-label) are not
  looked up. On by default (Settings → SSH keys).
- **Files** (SFTP) drawer per SSH pane: browse, filter, upload (button or drop), download, create folders, rename and delete, with
  progress and cancel, and **edit** text files up to 2 MB in place (saved atomically when the server allows it, and it asks
  before overwriting a change made on the server meanwhile). It talks SFTP over the same `ssh.exe`, so keys, vault and jump hosts work the same.
- **Port forwarding**: when a program in an SSH pane starts listening (for example a dev server on `localhost:3000`), a notice
  offers to forward it; the pane's ports chip lists the tunnels (open in browser, copy URL, keep for every connection, stop).
  Tunnels reconnect on their own and keep the same local port.
- Optional **server metrics** in the status bar (CPU, RAM, disk, network, uptime of the *server*), read over a second small SSH
  connection; per host, off by default, Linux servers only.
- Optional **Claude status from SSH hosts**: a Claude Code running in an SSH pane shows under *Active agents* (working, needs
  permission, idle) with nothing installed; per host, off by default. Optionally, one confirmed `statusLine` entry on the server adds
  model, context, cost, the agent card and the account's 5 h / 7 d usage.

**AI agents (Claude, Codex, opencode, Antigravity)**
- Accounts for the four agents. Claude: one `CLAUDE_CONFIG_DIR` per subscription (history, agents, skills and plugins are shared via
  folder links). Codex: one `CODEX_HOME` each (two run side by side). opencode: one data folder each. Sidebar accounts can be
  **filtered, grouped by provider and sorted**.
- **Antigravity CLI (`agy`)** accounts: one folder `~\.antigravity-<name>` each (its sign-in is a file inside), or
  your existing `~/.gemini` sign-in; quota bars per model group (5 h and weekly) from `agy usage`. Limits: commands the agent runs
  also see the account folder as their `USERPROFILE`, and `%APPDATA%\antigravity\credential-user-scope` is shared by all accounts.
  Antigravity panes show their account, model and context size, and reopen their conversation after a restart (resuming is
  *experimental*: not verified live).
- **GitHub Copilot CLI and Qwen Code** as *experimental* agents (built from their documentation, not verified live): an account
  and panes when their program is on the `PATH`, nothing more. Each agent is one entry in `src/lib/agentkinds.json`; adding one
  is described in the [user guide](docs/USER_GUIDE.md#adding-an-agent).
- Pick or change the account per terminal; switching relaunches the pane's conversation with the other account (a Claude on an
  SSH host too, optionally one account for every Claude pane of a host). Accounts of the same plan can be linked as one
  subscription: they share usage and limit marks.
- Optional **account switch on usage limit**: when a Claude terminal shows its limit notice, its conversation continues on the
  next free account, inside the pane's tag when it was opened with one (off by default). Limit marks survive a restart and the
  account menus show them. Claude on SSH hosts has its own opt-in for this.
- Claude conversations **resume after a restart** (`claude --resume <id>`).
- Claude panes **hibernate** (the moon button, or by themselves after a while idle; off by default) and resume the same
  conversation with a click. A **conversation picker** opens any saved conversation of the pane's folder (here or in a new pane),
  and panes take their folder's name, Claude's name for the conversation, or yours (double-click the title).
- **Claude startup options**: skip the folder-trust prompt, start in bypass-permissions mode, and cap subagents (all optional).
- **Second Opinion addon** (Settings → Addons, off by default): lets your agents ask models of another family (Gemini through
  Antigravity, GPT through Codex, Claude, OpenRouter or a local server) for an opinion with the session transcript, files, a
  read-only project folder and images as context. Pick the agent accounts where it is available, which accounts it uses (it
  rotates when one runs out of quota) and which models it offers. Consults are conversations: follow-ups, panel debates and
  threads (see [Super Intelligence](#super-intelligence-your-agent-talks-it-over-with-other-models)). Needs Node.js. The card
  explains what is sent where.
- **Usage bars** (5-hour and 7-day windows, time to reset) captured from Claude Code's status line, and an optional, **opt-in**
  query to Anthropic that works even with no terminal open.
- **Active-agents tree** with status, tasks, subagents and tokens per session (main thread and subagents separately); click to
  focus the terminal. **`Ctrl+Shift+A`** jumps to the next agent waiting for you (across tabs) and the *Need attention* list shows
  them all; optional Windows notification when Orchestra is not in front (a click on it goes to that pane), and the taskbar keeps
  flashing while one waits. A pane that **finished while you were not looking** keeps a green frame (and its tab a green dot) until
  you focus it; no sound for the pane you are looking at. **Subagent viewer**: a read-only drawer that follows a subagent's transcript live,
  with the subagent's **receipt** at the top (what it really ran and changed, counted by code).
- **Guard rules** (Settings → Rules): your own `warn` / `block` rules, checked before an agent uses a tool (Claude Code; Codex and
  Antigravity terminals with their hooks on). Agents can list them but not change them.
- **Hooks in Codex terminals** (Settings → Addons; off by default, *experimental: not verified live*): the mode and the guard
  rules for Codex, through Codex's own hooks on the launch command line. No receipts for Codex subagents.
- **Orchestra hooks for Antigravity** (Settings → Addons; opt-in per account, *experimental: not verified live*): the mode and
  the guard rules for Antigravity terminals, through a plugin for the agy CLI that Orchestra installs and removes only when you
  press the button. No receipts for Antigravity subagents.
- **Machine load for agents**: the MCP tools `machine_status` and `wait_for_resources` (CPU, RAM, GPU and VRAM, top processes).
- Account selection policy (manual, round-robin, soonest reset, most free quota), **account tags** (groups of Claude accounts
  with their own queue and policy, including *in order*), and optional **auto-compact** while you are away
  (types `/compact` into an idle Claude shortly before its prompt cache expires; experimental).
- A local **MCP server** lets agents see the hosts and terminals you explicitly allow (per-host permission, audit log). Access per host is
  `read` (agents read terminals), `ask` (they can also run a command with `run_command`, but only after you approve that exact
  command in a dialog) or `full` (they run commands without asking). At `ask`/`full` agents can also upload and download files
  (SFTP, with SHA-256) and run long commands as detached jobs they can follow and stop. Every attempt is audited.
- **MCP view** (top bar → **MCP**): every MCP server of every account in one table (Claude user and local scopes, Codex,
  opencode). Test them (tools found, or why not), install one in several accounts at once from a form or a command pasted from a
  README, see side by side when the same server has two versions and make the others equal to one, remove it, and approve, turn on
  or sign in where the account needs it. Every change shows the exact edit first and can be undone. Each server shows roughly how
  many tokens its tool definitions add to every session.
- **Consumption view** (top bar → **Consumption**): where your Claude Code tokens go, read from the local transcripts (nothing is
  sent anywhere). By period (today, 7 or 30 days), session, project, model and subagent, in input-token equivalents or estimated
  USD at API prices; a drawer per pane shows the current session. **Advice** cards point at the biggest wastes (files read whole
  again and again, caches that expire during pauses, a heavy fixed base…) with the saving as "before → after" and the assumption
  behind it. **Search past sessions** (full text, local index; agents get `search_history`). **Copy report for your AI** gives a Markdown summary to paste into a chat, and the MCP server exposes the same report
  as the `usage_report` tool.

**Status bar**
- A thin bar at the bottom: hostname, CPU, RAM, VRAM and GPU usage, disk read/write, network down/up, uptime, working / waiting agents and the highest
  Claude usage window. Pick, reorder and time the items; right-click it for a quick menu.
- **Per tab**: each tab can have its own items, and context items (focused pane, SSH target, git branch, SSH latency, agent account
  and state) follow the focused pane.

**Git branch chip**
- A chip in the header of every local pane: branch, changed files, commits ahead / behind; amber dot = changes, red = conflicts or a
  rebase / merge in progress. Read-only (`git status` / `rev-parse` only). SSH panes show nothing yet.

**Customization**
- 21 built-in color themes plus import of Windows Terminal, iTerm2, Alacritty and Orchestra themes; export and rename your own.
- Fonts (with an "installed on this PC" check), cursor, scrollback, accent color, notifications, scan intervals.
- **Backup / restore**: *Export everything* to one JSON file (settings, SSH hosts, accounts, themes, workspaces; no passwords or
  logins) and *Import everything* (merge or replace, section by section). Opt-in **encrypted backup** that also carries your saved
  SSH passwords and key passphrases (Argon2id + XChaCha20-Poly1305, your passphrase; never agent logins).
- Interface in **English and Spanish** (follows Windows by default).

## Screenshots

| | |
|---|---|
| ![Sidebar with accounts grouped by provider](docs/screenshots/sidebar-accounts.png)<br>Accounts grouped by provider, with usage bars | ![Subagent viewer drawer](docs/screenshots/subagent-drawer.png)<br>Subagent viewer: a live, read-only transcript |
| ![Status bar of an SSH tab](docs/screenshots/statusbar-ssh.png)<br>Status bar of an SSH tab showing the server's metrics | ![Terminal settings](docs/screenshots/settings-terminal.png)<br>Settings → Terminal |
| ![Backup in Settings → Data](docs/screenshots/settings-data-backup.png)<br>Settings → Data: full backup | ![Settings → Agents, auto-compact](docs/screenshots/settings-autocompact.png)<br>Settings → Agents: auto-compact when away, and why it is not acting now |
| ![MCP view with tested servers](docs/screenshots/mcp-view.png)<br>MCP view: every server of every account, tested, with two versions of one | ![Installing an MCP server in several accounts](docs/screenshots/mcp-install-preview.png)<br>Installing a server in three accounts: the exact change, before applying |
| ![Consumption view, last 7 days](docs/screenshots/consumption-view.png)<br>Consumption, last 7 days: where the tokens go and advice with the saving | ![Session consumption drawer next to the terminal](docs/screenshots/consumption-session.png)<br>Consumption of one session, next to its terminal |

## Install

Get the files from the [Releases](../../releases) page. Two options:

| File | What it is |
|---|---|
| `Orchestra_0.6.2_x64-setup.exe` | NSIS installer, **per-user** (no administrator rights), English / Spanish. |
| `Orchestra_0.6.2_x64-portable.exe` | Portable executable (about 23 MB). Put it anywhere and run it. |

Notes:

- **Windows 10 or 11 (64-bit)** with the **Microsoft Edge WebView2 runtime**. It ships with Windows 11 and current Windows 10;
  if it is missing, install it from Microsoft ("Evergreen Runtime").
- **The binaries are not code-signed**, so Windows SmartScreen may warn ("Windows protected your PC"). If you downloaded the file
  from this repository's Releases page, choose *More info → Run anyway*.
- **Updates:** the installed version checks the Releases page at startup and every 6 hours (Settings → General, can be turned
  off) and shows a notice when there is a new version. *Update* downloads the installer, checks its signature, installs it and
  restarts Orchestra; your panels and Claude sessions are restored. The portable exe only offers to open the download page.
- For SSH you need the OpenSSH client (`ssh.exe`, an optional Windows feature that is usually already installed). For the git chip
  you need `git` on the `PATH`. For agents you need the agent's own CLI (`claude`, `codex`, `opencode`, `agy`) on the `PATH`; Second Opinion also
  needs Node.js.
- **Where your data lives:** `%APPDATA%\dev.orchestra.app\` (`state.json`, `quota\`, `mcp\`, `bin\`). Secrets live in the Windows
  Credential Manager under the service name `dev.orchestra.app`. Opening Orchestra again brings the running one to the front.
  `ORCHESTRA_INSTANCE=<name>` or `ORCHESTRA_DATA_DIR=<new empty folder>` starts a **separate instance** with its own data, saved
  secrets (`dev.orchestra.app-<name>`) and window profile, shown by a badge, that runs next to the normal one; a data folder an
  older version already used stays a portable copy of the normal one, with its saved secrets ([details](docs/USER_GUIDE.md#troubleshooting)).

## Quick start

1. Start Orchestra. Press `Ctrl+Shift+T` (or click a **New terminal** tile in the grid) to open your first shell.
2. **Add an account** if you use an AI agent: the `+` next to **ACCOUNTS** in the sidebar → choose Claude, Codex, opencode or
   Antigravity → create it, then sign in in the terminal that opens (`/login` for Claude, the *Sign in* button for the others).
3. **Add an SSH host**: the `+` next to **SSH**, or type `user@host:port` in the *Connect* box and press Enter. Choose
   *Password (saved securely)* in the host dialog if you want the vault.
4. Change the **layout** from the grid button at the top right (for example 2 × 2) and drag hosts, accounts or panes into the tiles.
5. Open **Settings** (`Ctrl+,`) to pick a theme and font, tune the status bar, auto-reconnect and more. Press `Ctrl+Shift+P` any time
   for the command palette.

More step-by-step recipes are in the [User guide](docs/USER_GUIDE.md).

## Keyboard shortcuts

These work even while a terminal has the focus. They cannot be rebound yet. The same list is in Settings → Shortcuts.

| Shortcut | Action |
|---|---|
| `Ctrl+,` | Open settings (toggle) |
| `Ctrl+Shift+P` | Command palette |
| `Ctrl+Shift+B` | Show / hide the sidebar |
| `Esc` | Close the open dialog |
| `Ctrl+Shift+N` | New session (where, what, folder, account…) |
| `Ctrl+Shift+T` | New terminal (first shell) |
| `Ctrl+Shift+W` | Close the focused pane |
| `Ctrl+Shift+Enter` | Maximize / restore the focused pane |
| `Ctrl+Shift+F` | Search in the focused pane |
| `Alt+←` `Alt+→` `Alt+↑` `Alt+↓` | Move focus between panes |
| `Alt+Shift+←` `→` `↑` `↓` | Swap the focused pane with its neighbour |
| `Alt+1` … `Alt+9` | Go to pane number N |
| `Ctrl+PageUp` / `Ctrl+PageDown` | Previous / next workspace |
| `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` | Move the workspace left / right |
| `Ctrl+Alt+1` … `Ctrl+Alt+9` | Go to workspace number N |
| `Ctrl++` / `Ctrl+-` | Bigger / smaller terminal font |
| `Ctrl+0` | Reset the terminal font size |
| `Ctrl+C` | Copy when there is a selection (otherwise sent to the program) |
| `Ctrl+Shift+C` / `Ctrl+V` | Copy the selection / paste |

## Configuration

Everything is in **Settings** (`Ctrl+,`) and applies live. Tabs: **General** (closing behavior, accent color, language, status bar),
**Terminal** (font, cursor, scrollback, themes, git chip), **Agents** (account policy, switch on usage limit, scan interval, notifications, resume,
usage capture, usage query, auto-compact), **Accounts**, **MCP in your accounts**, **SSH keys** (host-key policy, auto-reconnect,
latency badge, key manager), **Built-in MCP server** (per-host access, audit log), **Addons** (Second Opinion, Super Intelligence
defaults, Codex and Antigravity hooks), **Rules** (guard rules), **Shortcuts** (read-only) and **Data** (state file, settings
import / export, full backup, reset).

Back up with **Settings → Data → Full backup → Export everything**. See the [User guide](docs/USER_GUIDE.md#backup-and-restore) for
what is and is not included.

## Security and privacy

Orchestra runs with your user's permissions. It talks to `127.0.0.1`, to the SSH hosts you configure, to GitHub's Releases page
for the update check (Settings → General, can be turned off), to your DNS server for the country flags of SSH hosts (below), to
the URL of an HTTP or SSE MCP server when you test it in the MCP view (with the headers configured for it) and, only if you turn them
on, to the services below. The agent CLIs it starts (for example `agy usage` for the Antigravity quota bars, or the command of a
stdio MCP server you test) talk to their own services.

- **No telemetry.** The **usage query** is **off by default**, needs an explicit confirmation, and makes one read-only request to
  `api.anthropic.com` per signed-in Claude account.
- **Second Opinion** (off by default) sends the consult (question, files, and, depending on the mode, the session transcript or
  the change) to the advisors you enabled: through their own CLIs, or to OpenRouter, OpenAI or a local server. The privacy
  filter described in [Super Intelligence](#super-intelligence-your-agent-talks-it-over-with-other-models) runs first.
- **Country flags of SSH hosts**: the host name is resolved with the system resolver, so it reaches your DNS server as it does when
  `ssh` connects; the address is then looked up locally in the DB-IP Lite databases built into Orchestra. No address goes to any
  geolocation service. Where a host goes is asked to `ssh` itself (`ssh -G`, which reads the config and never connects). Names that
  `~/.ssh/config` sends through a jump host, and local names that would be broadcast on the LAN (single-label, `.local`, `.lan`,
  `.home.arpa`, `.internal`, `.localdomain`), are not resolved at all; if the ssh config uses `Match exec` or
  `CanonicalizeHostname`, `ssh -G` is not run and nothing is looked up.
- **The state file (`state.json`) holds no secrets**: layout, hosts, accounts and settings only.
- **SSH passwords and passphrases** go to the Windows Credential Manager; no command returns them to the UI.
- **Claude / Codex / opencode / Antigravity sign-ins (their login files and keyring entries) are never copied or modified.** By default Orchestra does not read Claude's OAuth tokens;
  only the opt-in usage query does (two fields of `.credentials.json`, never stored or logged). The opt-in *Claude on a server* uses a
  `claude setup-token` token you paste (Credential Manager) and puts it only in the environment of the remote `claude` process
  (which the commands Claude runs inherit). Orchestra changes Claude's configuration files when you create an account, through opt-in
  settings (folder trust, Claude themes), the MCP view's *Apply* / *Undo* or the Second Opinion addon's registration in the
  accounts you tick.
- The **MCP server** listens on `127.0.0.1` only, behind a secret token, and only exposes hosts and terminals you allow. The tools that can change anything (`run_command`, `upload_file`, `download_file`, `job_start`, `job_stop`) follow the same rule: `read` hosts refuse them, `ask` hosts need your approval each time, `full` hosts run them directly (see [docs/SECURITY.md](docs/SECURITY.md)). On this PC those file tools never touch AppData,
  Orchestra's data, `.ssh` or any agent's account folders (`.claude*`, `.codex*`, `.antigravity*`, `.opencode*` and the rest).
- Backups and exported hosts contain **no secrets**, except the opt-in **encrypted backup**, which carries the saved SSH passwords
  and passphrases encrypted with your passphrase (never agent logins; Claude account tokens only if you tick that option at export);
  an imported backup is treated as untrusted data and validated.

Full model, per feature: [docs/SECURITY.md](docs/SECURITY.md). To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Build from source

Requirements: Windows 10/11, **Node.js 20.19+ or 22.12+** (CI uses 22), **Rust stable** with the MSVC toolchain (Visual Studio Build
Tools, "Desktop development with C++"), and the WebView2 runtime.

```powershell
npm install
node scripts/geoip-update.mjs                  # IP databases for the SSH country flags (not in git; `npm run tauri` fetches them)
npm run tauri dev                              # development with hot reload
npm run build                                  # build the web UI only (output in dist/)
npx tauri build --debug --no-bundle            # debug executable, no installer
npx tauri build --bundles nsis                 # release build + NSIS installer
```

The release executable is written to `src-tauri\target\release\orchestra.exe` and the installer to
`src-tauri\target\release\bundle\nsis\`.

### Checks

```powershell
npm run check                                  # svelte-check (types)
npm test                                       # node --test: pure TypeScript modules
npm run i18n:check                             # dictionaries, unused keys, hard-coded text
cd src-tauri; cargo test       # Rust tests (real ConPTY, loopback HTTP, parsers, security)
```

The UI also runs in a plain browser (`npm run dev`, open http://127.0.0.1:1420/) in **demo mode** with fake data, which is how the
screenshots were made.

To try a real build without touching your own data, start it with `ORCHESTRA_INSTANCE=qa` (or `ORCHESTRA_DATA_DIR` set to an empty
folder): a separate instance with its own data, vault service and WebView2 profile, next to your normal Orchestra. The MCP server
prefers a fixed port (47821), so the second instance takes another one. Contributing
details are in [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md).

## Project layout

```
src/                  Svelte 5 app (components/) and pure TypeScript logic (lib/, tested with node --test)
src/lib/locales/      UI dictionaries: en/ (base) and es/
src-tauri/src/        Rust backend: PTYs, SSH helpers, vault, agents, quota, MCP server, git, metrics, hooks
src-tauri/tests/      Rust integration tests (askpass helper)
addons/               Second Opinion addon (Node.js MCP server), bundled into src-tauri/addons/
scripts/              Release, i18n and addon build tools, end-to-end checks, and their tests
docs/                 Architecture, security, i18n, user guide, contributing, screenshots, internal dev notes
.github/              CI workflow, issue and pull request templates
```

Documentation index: [docs/README.md](docs/README.md).

## Status and known limitations

Orchestra 0.6.2 (0.1.0 was the first public release) is a one-person project, used daily by its author on Windows 11 with live Claude Code sessions and real SSH
servers. It is installed and updated through its own installer and updater, and CI (type checks, unit tests and Rust tests) runs on
every push. What changed in each version, and how each change was tested, is in the [changelog](CHANGELOG.md).

- **Automated tests** cover the grid model, settings, account policies, usage formatting, auto-compact, themes, backup and i18n
  (TypeScript); PTY, `~/.ssh/config` parser, token accounting, MCP protocol and security checks, askpass helper, host-key flow, SFTP,
  port forwarding and the usage query (Rust); receipts, guard rules, the Super Intelligence hooks and write barrier (Rust) and
  the Second Opinion addon (`node --test scripts/*.test.mjs`). Security-relevant tests were checked by planting bugs.
- **Awaiting confirmation**: the Windows 10 mouse fix of 0.4.8 ([#1](https://github.com/Jonirulah/Orchestra/issues/1)) was checked on
  Windows 11 by forcing the bundled console host, not on a Windows 10 machine. The author does not use Windows 10: reports from it
  are welcome.
- **Experimental, not verified live**: the hooks for Codex and Antigravity terminals (Super Intelligence mode and guard rules),
  resuming Antigravity panes, the Codex reader of past sessions, Second Opinion with a real Codex, and the Copilot CLI and Qwen
  Code agents. They were built from documentation, source code or a recorded session; reports are welcome.
- **Super Intelligence mode limits**: the write barrier around Orchestra's own folders stops the obvious write, not every way
  around it (it is not a sandbox); the work-tree check needs a git repository and cannot tell who changed a file. Details in the
  [user guide](docs/USER_GUIDE.md#super-intelligence-mode).
- **Windows only.** No macOS or Linux build. Binaries are not code-signed, so SmartScreen may warn on first run.
- **Not included**: MCP typing into terminals (the MCP server lists hosts and terminals, reads terminals, runs commands, moves
  files and runs jobs), snippets and broadcast, usage bars for Codex / opencode. SSH panes do not show the git chip; remote metrics are
  Linux-only; Codex / opencode sessions are only detected by process name (no tokens or session data); there are no subagent
  receipts for Codex and Antigravity.

## Contributing

Issues and pull requests are welcome. Read [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md) first; user-visible changes go in
[CHANGELOG.md](CHANGELOG.md).

## License

[MIT](LICENSE). Created by [@jonirulah](https://github.com/Jonirulah).

Orchestra includes the Windows console host (`conpty.dll` and `OpenConsole.exe`) from Microsoft's
[Windows Terminal](https://github.com/microsoft/terminal), under the MIT license
([notice](src-tauri/vendor/conpty/LICENSE)). It is used on Windows 10, where the system one does not pass mouse clicks
to terminal apps; set `ORCHESTRA_CONPTY=bundled` or `ORCHESTRA_CONPTY=system` to force either one. Code ported from other
projects is listed with its notices in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
