# Architecture

## Overview

| Layer | Technology | Notes |
|---|---|---|
| Shell | Tauri 2 + WebView2 | tray icon, close-to-tray, single window, own title bar (Windows' caption optional) |
| UI | Svelte 5 (runes), Vite 8, TypeScript | pure logic lives in `src/lib/*.ts` modules testable with `node --test` |
| Terminal | xterm.js 6 (+ fit, search, web-links, unicode11, WebGL) | WebGL budget of 12 contexts, DOM renderer fallback |
| Processes | `portable-pty` (ConPTY) in Rust | the backend owns the processes, not the window |
| SSH | system `ssh.exe` inside a PTY | inherits ssh-agent, `~/.ssh/config`, `ProxyJump`; no custom crypto |

The Rust backend is deliberately thin: it spawns and buffers PTYs, scans agents, reads/writes a few files and runs the local
MCP server. State (workspaces, hosts, accounts, settings) is an opaque JSON owned by the frontend; the backend only writes it
atomically.

## Terminals and the grid

- `Workspace { cols[], rows[], panes[], layout? }` — track sizes are fractions; each pane has `col,row,colSpan,rowSpan,parked`.
- Layout presets resize the grid. Panes that no longer fit become **parked**: still alive, listed under "Background".
- `layout` is a mode on top of the grid (`src/lib/gridlayout.ts`): `'1+2'` is a 2 × 2 grid with three *slots* (the left one spans
  both rows; `slotsOf` in `model.ts`, so an empty big slot stays one slot and a pane placed there takes it whole); `'auto'` re-fits
  the grid to the pane count (`fitAuto`, called before a pane is added and after one leaves) instead of parking. Absent = the
  plain grid. `normalizeLayout` heals a mode read from disk, a backup, a saved or closed tab or a duplicate.
- Splitters are aligned across the whole grid (minimum 140 px) and cut where a pane or empty slot spans across them
  (`splitSegments`). Reflow, placement, swapping and span-aware neighbor navigation are pure functions in `src/lib/model.ts`;
  the tab helpers (close impact, reorder, `Ctrl+Alt+N`) are in `src/lib/tabs.ts`.
- Moving a pane to another workspace moves the same `Pane` object: its id, and with it the PTY, the xterm (detached by
  `T.unmount`, reattached by `T.mount`) and everything keyed by pane id, stay as they are.
- Each PTY keeps a 2 MiB ring buffer. `pty_attach` replays the buffer and then streams live output under the same lock, so a
  reconnecting view sees no gaps or duplicates. Output travels as raw bytes over a Tauri `Channel`.
- Output is merged before it reaches the window (`pty.rs`, ported from Whip). Each `Channel` message is a script the window thread
  evaluates (from 1 KiB on, plus a fetch round trip through it), and ConPTY hands `ssh` output over in reads of a few KB, so five
  panes redrawing at full speed sent ~1800-2300 messages per second and typing in any pane waited behind them. Each session has a
  reader thread (PTY → queue) and a deliverer thread (queue → ring + `Channel` → token handshake, fed only with delivered batches;
  see SECURITY.md): the first chunk
  after a pause goes out at once, so a key's echo in a quiet pane does not wait; during a burst chunks are merged and sent at most
  every 6 ms (`OUTPUT_GAP`; about 256 KiB at most, the cap plus one read). The ring and the `Channel` move together on the deliverer, so the reattach rule above
  holds (the ring lags the PTY by about the gap). When the process ends, the watcher closes the pseudo-console and waits (up to
  1 s) for the deliverer to hand over the last output before the session reads as finished and `pty-exit` is emitted.
  Benchmark by hand: `perf_output_delivery_over_ssh` (an ignored test; a throwaway sshd running `scripts/perf-tui.py`, see its
  comment).
- **Pane lives and launches** (`panelaunch.ts`, used by `terminals.ts`; audit P-09). Every pane terminal has a *life* (a number
  taken when `T.ensure` creates it, gone at `T.dispose`; the same pane id opened again gets a new one) and every `launch`/`restart`
  attempt a *launch id* `{ page, seq }` (`page` random per page load, `seq` one counter per page for lives, launches and floors).
  `runLaunch` drives an attempt: starting (banner, "connecting…") → prepare (`beforeSpawn`) → `pty_spawn` → `pty_attach`, and after
  **every** await it goes on only while it still owns the pane (newest attempt, not stopped, same life). An attempt with a
  `proceed` check (a rotation's or an account switch's "nothing new started", run synchronously right before the replacement)
  only *reserves* the pane at entry (`reserve`: its life and how many attempts began and stops came): it supersedes nothing while
  it prepares, so declining (`cancelled: declined`) never cancels a Restart already in flight and leaves the pane and its
  generation untouched. It begins, in the same tick as starting and the spawn, only once `proceed` says yes, and gives way if
  another attempt began, a stop came or the pane was closed meanwhile. Per pane the registry keeps the attempt
  in flight (`op`) apart from the launch whose process Rust holds (`proc`): while a restart is in flight the old process's exit is
  only recorded (it no longer ends the new launch), its output is still shown, and a refused restart falls back to it. Every
  attempt ends in one outcome: `running`, `exited` (the process was gone at attach: never reported as running), `failed` (with
  what the pane has instead: its previous process still running, or exited; the store's `onLaunchFailed` puts back what the
  attempt reset, a failed wake goes back to sleep, and it is not an exit, so no reconnection), or `cancelled` (`superseded`,
  `closed`, `stopped`: someone else settles the pane; `declined`: nothing was touched). `T.restart` never creates a terminal (a pane without one is
  `cancelled: closed`) and never rejects. Rust enforces the same ids: `pty_spawn(spec, launch)` refuses a launch not newer than
  the pane's floor (its newest launch, or the fresh floor a `pty_close`/`pty_kill` carried), claims the pane and removes the old
  process in one step, and drops a process spawned across a close; `pty_attach(id, launch)` attaches only to that launch's
  process; `pty_kill`/`pty_close(id, upto)` act only on processes not newer than `upto` (`pty_kill` runs off the main thread, so
  a wake's spawn can get there first); `pty-exit` carries the launch. A page Rust hears from replaces the previous one: the old
  page's floors are dropped, its later messages are refused and its sessions' token handshakes revoked. API for later work:
  `T.life(id)`, `T.phase(id)` (`launching`/`live`/`idle`/`closed`), `T.launchGen(id)` (pasted text checks it), and `T.stop(id)`
  (sleep or a kill on purpose: a pending attempt never spawns, the pane never stays "starting"; `pty_kill` says whether a live
  process was there, and when it wasn't the pane is settled at once) and `T.dispose(id)`, which resolve once Rust has acted.
  A page announces itself at start (`pty_hello`), so the previous page is retired before anything is launched. A failed relaunch
  that a reconnection asked for ends its streak (`SshConn.launchFailed`). Rust's `pty_spawn` relies on `pty_spawn`/`pty_close`
  being synchronous commands between its claim and admit steps (see the comment there).
- ConPTY sends a cursor-position query (`ESC[6n`) and blocks until it is answered; in the app xterm answers, in Rust tests the
  test answers.
- On Windows 10 (build < 22000) the system console host predates mouse support in ConPTY, so Orchestra uses its own:
  `conpty.dll` + `OpenConsole.exe` (vendored in `src-tauri/vendor/conpty`, embedded in the exe) are extracted to
  `<data>/conpty/<version>-<hash>/`, checked against their SHA-256 and preloaded before the first PTY
  (`conpty_bundle.rs`); `portable-pty` then picks the loaded module. `ORCHESTRA_CONPTY=bundled|system` forces either;
  the choice and any failure go to `<data>/conpty.log`. The bundled host also sends `ESC[c` (DA1) at start and waits
  up to 1 s for the answer: xterm answers, a Rust test that only answers `ESC[6n` pays that second.
- Character widths: `@xterm/addon-unicode-graphemes` (Unicode 15 by grapheme cluster), so an emoji with a variation selector
  (`🖥️`) is two columns as ConPTY and Claude Code count it. Terminal fonts: `src/fonts.css` bundles Cascadia Code, JetBrains Mono
  and Fira Code (OFL; Cascadia is Microsoft's unmodified variable woff2 from its v2407.24 release, the other two woff2 subsets
  from `@fontsource`) under their own family names (so they take the place of an installed copy;
  other characters fall to the rest of `fontStack`). xterm measures its cell when it is created or its font changes, so
  `terminals.loadTermFont` loads every face of a bundled family first (at startup before the first xterm, and before a font change
  is applied); `fontlist.ts` lists the bundled ones as always available.

### New session dialog (`newsession.ts`, `NewSessionDialog.svelte`)

One dialog opens any new pane (`app.newSession`, from the top bar, `Ctrl+Shift+N`, the palette, an empty cell or a host's
*Folder, name and arguments…* with `preset`). `newsession.ts` is pure: the choices per place (`localWhats`, `remoteWhats`,
`localAccountChoices`, `remoteAccountChoices` over `remoteClaudeMenu`), the first draft (`initialDraft`: a host's own defaults,
then the remembered choice), the name (`suggestName` numbered against `paneNames` of every open pane; a numbered suggestion goes
in as `autoName`, so Claude's title still replaces it), and the launch plan (`planOf`, only from choices on screen). The store's
`runNewSession` runs a plan through the existing paths (`open`, `openAuto`, `launchRemoteClaude`, `openRemoteAgent`) and checks a
resumed conversation and a reattached tmux session again. The last choice is `settings.newSessionLast` (internal: cleaned by
`cleanMemory`, never exported or imported). `ConversationPicker.svelte` has a pick mode for *Resume one…*
(`listFolderConversations`), the remote folder browser uses `sftp_list`, and a local folder is checked with `dir_exists`.

## Claude accounts

An account is a `CLAUDE_CONFIG_DIR`: `~/.claude` plus any `~/.claude-*`. Identity is read from `.claude.json → oauthAccount`.
Creating an account makes the folder with **junctions** (no admin needed) to `projects/agents/skills/plugins` of the main one
and copies `CLAUDE.md` and `settings.json`. Because `projects` is shared, a conversation can be continued by another account:
switching relaunches the pane's session with the other config dir: `claude --resume <id>` when the pane's session id is known and its
transcript exists under the new account's folder, `claude --continue` otherwise.

### Restoring Claude sessions on restart

Processes do not survive a restart, so every pane is relaunched when it mounts. For Claude panes the store decides what to launch:

1. **Remember.** Each agent scan (`pollOnce`) that reports `sessionId` + `configDir` for a pane stores `pane.lastSession = { id, dir }`
   (`trackSession`; only written when it changes, then the normal debounced `persist()`). It is saved in `state.json`; files saved before
   the field existed simply have no `lastSession` and restore as before.
2. **Ended by the user.** The agent runs inside a PowerShell that stays open, so `/exit` does not make the pane "exited". When a scan stops
   seeing a Claude that an earlier scan saw in a still-running pane, `lastSession.ended` is set and `--resume <id>` is stripped from the pane
   command (*Restart* then starts a fresh conversation). A pane saved while shown as exited with code 0 is also written as `ended`
   (`sessionForSave`). Closing the window with the sessions running (the normal case, it hides to the tray) leaves them resumable.
3. **Decide.** In `init`, after the usage wrapper and MCP config are ready (`resumeSavedSessions`), each `kind: 'agent'` pane whose account
   (`pane.ref`) is a Claude account goes through the pure `restoreSpecFor(pane, { setting, account, exists })`: `resume(id)` only with
   `restoreClaudeSessions` on, a valid UUID id, `lastSession.dir` equal to the pane account's folder, not `ended`, and the backend command
   `claude_session_exists(dir, id)` true; anything else is `fresh`. Resume builds `claudeSpec(acc, { resumeId })`:
   `& claude --resume <id> [--settings …] [--mcp-config …]` (`--mcp-config` is variadic and must stay last).
4. **Each pane its own.** The id, not `--continue`, is what makes two panes in the same folder resume different conversations.
   `stripResume` removes `--continue` too, so no restored or restarted Claude pane ever opens «the latest conversation of the folder»
   (switching a pane to an account that lacks its session starts a new one).
5. **One pane per session.** Two panes remembering the same id (e.g. the user ran `claude -r` in one and picked the other's) would make
   two `claude` processes append to the same `<id>.jsonl`. `duplicateResumeLosers` keeps it for the pane that took it last
   (`lastSession.since`, stamped by `trackSession`; without it, the first in tab order); the others start fresh, forget it, and a toast says so.
6. **Restart = reopen.** *Restart* (and the first launch of a pane mounted later) goes through `refreshClaudeResume`: the command is rebuilt
   from `lastSession` with `withResume`, not from the `--resume` baked when the pane was launched (the session may have changed with
   `/resume`, `/clear` or `claude -r`), and a session another live pane holds is not resumed.
7. **Whose session file.** `scan_one` only takes `<config>/sessions/<pid>.json` when its `procStart` (FILETIME of the process creation;
   `startedAt` on old versions) matches the start time of that pid (`session_file_fits`). Claude Code leaves these files behind when it
   is killed, and Windows reuses pids: without the check, any process in a pane tree with a recycled pid (the PowerShell itself, git, node…)
   made the pane adopt a dead Claude's session, which was then saved and resumed in the wrong pane.

End-to-end check (no quota used, isolated instance, Claude replaced by a stub): `node scripts/e2e-session-resume.mjs <orchestra.exe> <scratch folder>`.

`claude_session_exists` (in `agents.rs`) answers whether `<account dir>/projects/*/<id>.jsonl` exists, the same lookup as `find_transcript`.

`src/lib/policy.ts` picks an account when a terminal is created (manual / round-robin / soonest reset / most free). It skips
logged-out and exhausted accounts and falls back to round-robin when no quota data exists.

`src/lib/acctags.ts` holds the account tags: groups of Claude accounts, each with its own queue (ordered account ids) and policy
(most free / in order / round-robin / soonest reset). `chooseForTag(tag, candidates, now, { exclude, after })` is pure: it only picks
signed-in Claude members of the tag, skips exhausted ones, and breaks ties by the queue starting after the last account used;
`exclude` lets a rotation on a limit stay inside the tag without going back to the exhausted account. Tags are top-level data in
`state.json` (`accountTags`, next to `ignoredDirs`), validated with `normalizeTags` and pruned to existing Claude accounts with
`pruneTags` (folder Claude accounts and token-only ones); they travel in the backup with the accounts section, members remapped
through the account id map. A pane opened with a tag keeps `pane.tagId`; `onLimitNotice` then rotates with
`nextAccountInTag` (autorotate.ts) when `tagRotates(tag, autoRotateOnLimit)`, and `nextInTag` is the header button. Manual switch,
button and rotation share one per-pane lock (`lockPane`). `acclimits.ts` validates the saved `accountLimits` (limit marks and the
remote quota of `RemoteClaudeHub`, seeded with `seedQuota`) and gives the menus `limitState` / `limitText`.

Subscription groups (`subgroups.ts`): `Account.sameAs` / `SshOnlyAccount.sameAs` link accounts of one plan; `quotaGroups` reads
them as undirected groups. The store keeps `limitedUntil` per account and reads it through `marks` (`shareMarks`), and `pollQuota`
/ `applyRemoteQuota` run `shareQuota`, so both are shared at read time. `nextAccountOnLimit` / `nextAccountInTag` take the group of
the account that hit the limit (`sameSub`) and treat it like that account. Backups map links like tag members (`remapSameAs`);
`relinkWithout` keeps a group together when one of its accounts is removed.

## Accounts by provider

`Account.provider` is `'claude' | 'codex' | 'opencode'` (`model.ts`). A state saved before this field existed has accounts without it;
`normalizeAccounts` loads them as `'claude'` and changes nothing else (tested with a realistic old `state.json`). All providers share
one list (`app.accounts`); everything that is Claude-only (quota polling, usage query, the config folders given to the agent scan, the
account policy `pickAccount`, the pane switcher, `~/.claude*` rescans) goes through `app.claudeAccounts`, and `pickAccount` filters
again as a second barrier. Tests scan the store for those call sites.

| Provider | Account = | Env in the pane (PTY spec only) | Command |
|---|---|---|---|
| claude | `CLAUDE_CONFIG_DIR` folder | `CLAUDE_CONFIG_DIR` (none for the default) | `claude` (`claudeSpec`) |
| codex | `CODEX_HOME` folder, e.g. `~\.codex-work` | `CODEX_HOME` (none for the default `~/.codex`) | `codex` / `codex login` |
| opencode | root folder `~\.opencode-work` with `data\` and `state\` | `XDG_DATA_HOME=<root>\data`, `XDG_STATE_HOME=<root>\state` (none for the default) | `opencode --standalone` / `opencode auth login --standalone` (default account: plain `opencode`) |

Verified with the real binaries: `CODEX_HOME` isolates Codex completely (credentials, `config.toml`, temp files), and opencode's data,
state, cache and config paths follow `XDG_*` (`opencode debug paths`). But opencode v2 keeps **one shared background service** per
machine (`opencode service status`); a client with another data folder tries to start its own service on the same port and fails.
`--standalone` makes the pane use a private server that honours `XDG_DATA_HOME`, so isolated opencode accounts always launch with it
(cost: one server per pane). Config (`~/.config/opencode`) and cache are deliberately left shared. The *default* opencode account
(checkbox "use my existing data") shares data and service with the opencode you already run and is labelled as not isolated.

`providers.rs` (Rust) has three commands: `provider_detect` (is `codex` / `opencode` on PATH, do `~/.codex` and the opencode data folder
exist), `provider_prepare` (creates the new folder, validated; writes the Codex `config.toml` line only into a new/empty folder) and
`provider_status` (sign-in verdict, see SECURITY.md). The frontend keeps the verdicts in `app.providerStatus` (`providers.ts`:
allow-list filter, 30 s debounce) and refreshes them when Settings → Accounts opens or on demand.

The old loose "Codex (ChatGPT)" launcher (`{kind: 'codex'}`, panes with `ref: 'codex'`) keeps working as a no-account launcher; its sidebar
and palette entries hide once a *Default Codex* account exists. Sign-in panes (`{kind: 'account', login: true}`) are ordinary agent
panes whose command is the login; like any pane they are relaunched when Orchestra restarts.

**Sidebar layout** (`sidebarlayout.ts`, pure): the `sidebarLayout` setting holds the section order (every section once), the hidden
and collapsed ones and the quota footer switch. `cleanSidebarLayout` drops unknown ids and duplicates and puts a missing section back
next to its default neighbour, so a backup from a newer or older version never loses or invents one; Background is never hidden or
collapsed (it is the only list of parked panes). `shownSections` is what `Sidebar.svelte` paints, in order (each section is a snippet);
the store writes the layout through `setSidebarLayout`, not `setting()`, so a collapse click doesn't re-apply every setting.
`usageBoxRows` builds the quota footer (`SidebarUsage.svelte`) from `app.quota`, the same merged quota the Accounts section shows (quota
file, usage query, remote Claude), one line per subscription group; it never fetches.

**Account list view** (`accountview.ts`, pure): the sidebar's Accounts section can be filtered by provider (chips, plus a menu from the
sort button), grouped by provider (headings appear only when two or more providers have accounts) and sorted (`manual` = stored order,
`name`, `free` = lowest `policy.pressure`, `reset` = earliest `policy.nextReset`; the last two only rank Claude accounts with data, everything
else keeps its relative order at the end). `buildAccountView(accounts, opts, ctx)` returns sections `{provider, labelKey, heading, accounts,
specialRows}`: `Claude · auto` goes in the Claude section and the loose Codex launcher in the Codex one, so the sidebar renders sections
instead of special-casing rows. It never mutates `app.accounts` (so the stored order is untouched). The three choices live in settings
(`accountsFilter`, `accountsSort`, `accountsGroup`, reset by the `accounts` section; a filter whose provider has no accounts any more acts as
All). Settings → Accounts reuses the same sort and grouping but never the provider filter (it is the page to manage every account).
`ctxitems.accountsViewMenu` builds the menu.

MCP: Codex panes of any account are reported to the MCP server as `codex`, opencode panes as `shell` (the server only knows
shell/claude/codex and `mcp.rs` was left alone); both obey "Expose local terminals".

## Agent observation (`agents.rs`, `tokens.rs`)

Every poll (default 2 s):

1. Pane PTY pid → process tree (`sysinfo`) → `claude.exe`. Codex (`codex*.exe`) and opencode (`opencode*.exe`; the npm shim `opencode.cmd` runs `opencode.exe` directly, no node) are detected by process name only (`detect_plain` in `agents.rs`, status `running`, no tokens or session data).
2. `<config>/sessions/<pid>.json` → status (`busy / idle / waiting`), session id. The file is created lazily at the first
   message, so a fresh Claude shows as `new`.
3. `projects/*/<sessionId>.jsonl` (tail) → title, current tool, `TodoWrite` tasks, `Agent` subagent calls (background ones are
   considered running if their `subagents/agent-<id>.jsonl` changed in the last 25 s), context size, last request time,
   cache TTL (1 h unless `ephemeral_5m` is used).
4. Token totals are summed **incrementally** (remembering the byte offset), de-duplicated by `message.id` taking the maximum
   per field. Subagent totals are computed on a background thread and cached.

### Attention: sounds, marks, taskbar and notifications (`attention.ts`, `notify_tap.rs`)

After each scan the store hands the rows (local and remote) to `scanAttention`, which keeps the last status of each agent pane
and since when it has been working (`work`, kept through a permission prompt in the middle of a turn). It returns the
transitions worth a notice (`waiting`; `done` = busy → idle after at least 3 s of work) and the panes that finished unseen. The
pane being looked at (`lookedAt`: focused, in the active tab, on screen, window in front) never fires and never stays unseen;
an effect clears a pane's mark as soon as it is looked at, between scans too. One sound per scan (`loudest`). The taskbar flash
(`flashAction`, setting `flashTaskbar`) uses `UserAttentionType.Critical` (flashes until the window comes to the front), starts
when an agent starts waiting or the window is left with one waiting, and is stopped when nothing waits any more. A Windows
notification carries the pane id in `extra.pane` (at most one per pane every 30 s); `notify_tap.rs` registers
`Notification::on_action`: a click on the toast (`tap`, reported by Windows only while the toast is on screen) shows the
window and emits `orchestra-notification-tap` with the id, checked again (`[A-Za-z0-9_-]{1,64}`); the store focuses that pane
only if it still exists. With a handler registered, the plugin waits for each toast's answer on a thread of its own while it is
on screen.

## Usage capture (`quota.rs`)

Claude Code pipes a JSON payload to the status line command; it includes `rate_limits.five_hour` and `seven_day`
(`used_percentage`, `resets_at`). For Claude panes started by Orchestra, `claudeSpec` adds `--settings <file>` whose `statusLine`
points to a small PowerShell wrapper. The wrapper:

1. writes the rate-limit block atomically to `quota\<accountId>.json`;
2. runs the user's original status line command with the same stdin and relays its output unchanged.

The wrapper never modifies the user's own `settings.json` (only the opt-in Claude theme setting edits its `theme` key, see
SECURITY.md). The frontend polls `quota_read` every 5 s and feeds the sidebar bars and the
account policy. Added latency of the wrapper: about 110 ms in the default (in-process) path.

### Usage query (`usage_query.rs`, opt-in)

When `usageQuery` is on (off by default, explicit confirmation in the UI), the store calls `usage_fetch(accounts, intervalMin)` right
away and then every `usageQueryMin` minutes (2..30). For each signed-in account the backend reads the OAuth token from the account
folder (see `SECURITY.md`), does one `GET /api/oauth/usage`, parses the answer tolerantly (`parse_usage`) and **merges**
the windows into the same `quota\<accountId>.json` the status line wrapper writes (same schema, atomic temp + rename, a window that
did not come back keeps its old value, `at` updated). So `quota_read`, the bars and the account policy need no change: whichever source
wrote last wins. The command returns per-account `{status: ok|expired|nocreds|unauthorized|rate_limited|error, fiveHour?, sevenDay?,
fetchedAt, message?}`; the store keeps it in `app.usageStatus` for Settings → Accounts (status line + *Test now*) and for a "last data
Xm ago" tooltip on the bars when the token is expired. State (60 s floor, backoff) is kept in memory per account. The pure UI helpers
are in `usageQuery.ts`.

Real response shape (seen once, Max 20x account, 2026-11-06; everything not listed is ignored, including ~25 obfuscated keys and
`seven_day_opus/sonnet/oauth_apps/cowork/omelette`, `extra_usage`, `spend`, `seven_day_breakdown`):

- `five_hour`: `null` when no 5 h window is running (= absent, **not** 0 %), otherwise `{utilization, resets_at}`;
- `seven_day`: `{utilization: 29.0, resets_at: "2026-11-13T13:00:00.230794+00:00", …}` (percentage 0..100; ISO-8601 with 6 fractional
  digits and offset; epoch s / ms and `Z` are accepted too);
- `limits`: list of `{kind, group, percent, severity, resets_at, scope, is_active}`; `kind: "weekly_all"` is the general weekly window
  (already in `seven_day`), `kind: "weekly_scoped"` has `scope: {model: {display_name: "Fable"}}` and `is_active`. Any `kind`/`group`
  containing `five`, `hour` or `session` (without a model scope) is read as the 5 h window if `five_hour` is missing. Everything
  else is an extra limit.

Extra limits are stored in `quota\<account>.json` as `limits: [{kind, percent, resetsAt, scope?, active}]` (max 8, texts ≤ 40 chars).
The query replaces them only when the answer has a `limits` field; the status line wrapper never writes them but copies them back
when it rewrites the file, so neither source erases what only the other knows. The UI (`UsageBars`) shows the 5 h row only if
there is 5 h data, the 7 d row, and one thin extra row named after the model when an **active** scoped limit is higher than the
weekly one. `policy.ts` (`pressure`, `exhausted`, `nextReset`) takes the max over the 5 h window, the 7 d window and all active limits.

## MCP server (`mcp.rs`)

MCP **Streamable HTTP**, JSON responses only, on `127.0.0.1:<port>/mcp`, implemented with a minimal `std::net` server (a thread per connection, 32-connection cap, per-phase read deadlines, strict request parser, exclusive port bind) in background threads. Negotiates 2025-11-25, 2025-06-18, 2025-03-26 and 2024-11-05.
The frontend pushes a sanitized snapshot (`mcp_sync`) of hosts and panes — no secrets, key paths or jump hosts. Read tools:
`list_hosts`, `list_terminals`, `read_terminal` (ANSI stripped, tail of the PTY ring buffer). Access is decided per host
(`agentAccess: none | read | ask | full`): `read` allows the read tools; `ask` and `full` add the tools that act on a host,
`run_command` (`mcp.rs`) and the file transfer and job tools (`mcp/host_ops.rs`), with an approval dialog for each command,
transfer, job start and job stop at `ask`. `usage_report`, `machine_status`, `wait_for_resources`, `search_history`,
`read_history`, `agent_receipt` and `list_rules` are read-only, about this PC, and not tied to a host. The full matrix is in SECURITY.md. Every call is appended to an audit
log. Claude panes launched by Orchestra receive `--mcp-config <file>` (always the last argument: the flag is variadic) so no global configuration is touched.
Untrusted text (names, titles, terminal output) is sanitized in the core before it is stored or returned, terminal output is fenced with a per-call nonce, and the host permission is re-checked after the output is read. The token and config files are restricted to the current user via `icacls`; `McpManager::shutdown` (on app exit) stops the server and empties `claude-mcp.json`. See SECURITY.md for the threat model and remaining limits.

## MCP manager (`mcp_manager.rs`, `mcp_manager/write.rs`)

Not the server above: this lists the MCP servers *configured in each account*, probes one on demand and, on *Apply*, changes
them (see *Writes* below).
`mcpm_list` reads, without starting anything: Claude `<CLAUDE_CONFIG_DIR>\.claude.json`
(default account: `%USERPROFILE%\.claude.json`) → `mcpServers` (user) and `projects[<path>].mcpServers` (local); Codex
`codex mcp list --json` with the account's `CODEX_HOME` (10 s, hidden window, accounts in parallel); opencode `mcp` of
`~/.config/opencode/opencode.json(c)` (JSONC, one global account). Each entry becomes an `McpDef`; env and header **values never
leave Rust** (only names), URL query values, URL passwords and key-looking arguments become `•••`. `fingerprint` hashes the real
definition with a per-process random key, so it groups identical definitions during the session without letting anyone test a
guessed key. Per-account failures go in `McpAccount.error`. `mcpm_probe` re-reads the definition, runs `initialize` +
`tools/list` (stdio: spawned suspended into a Job Object with KILL_ON_JOB_CLOSE, so the whole `npx → node` tree dies; http:
POST, JSON or SSE answers; legacy sse: GET stream + endpoint), 10 s total, and returns `ok | needsAuth | failed | timeout`
(the failure message is the first stderr line with known secrets and key-looking words removed). An `ok` result also carries
`toolsBytes` (compact JSON of every tool definition, all pages) and `tokensEst` (≈ bytes / 4): what the server adds to each session.

Also read without starting anything (Claude): `.mcp.json` of the folders of the open local panes (`mcpm_list(projects)`, scope
`project`, approval from `enabled/disabledMcpjsonServers` and `enableAllProjectMcpServers`), `projects[p].disabledMcpServers`
(→ `McpDef.disabledIn`), plugin MCP servers (`plugins/installed_plugins.json` + `enabledPlugins` + the plugin's
`.claude-plugin/plugin.json` or `.mcp.json`, scope `plugin`) and claude.ai connectors seen before (`claudeAiMcpEverConnected`,
scope `claudeai`, name only, cannot be probed). `mcpm_stamp(projects)` hashes path + mtime + size of every file read; the UI
(the MCP view, `McpView.svelte` + pure `src/lib/mcpmatrix.ts`; Settings → MCP servers, `SettingsMcpServers.svelte`, only shows a
summary and opens it) polls it every 4 s while visible and re-lists on change. Probe results live only in memory
(`app.mcpProbeMemo`, `mcpprobememo.ts`): they survive closing and reopening the view while Orchestra stays open, are dropped when
that definition's fingerprint changes, and are never saved.

Writes (`mcp_manager/write.rs`): `mcpm_plan(change)` returns the exact steps per account (commands or JSON edits, secret values as
`•••`, a step that can't be done says why) and `mcpm_apply(change)` runs them. No secret value goes on a command line: Claude's
entries are added and replaced with a minimal JSON edit under Claude's lock (`claude_entry_path`, `oc_apply`); Codex's with
`codex mcp add` given placeholders (`seal_codex`), then filled in `config.toml` with `toml_edit` (`codex_fill`, restored on failure
by `codex_restore`). Removing uses the tool's own CLI without a shell (`claude mcp remove`, `codex mcp remove`, hidden window, the
account's environment, 60 s). opencode's `opencode.json(c)` gets a minimal text edit that keeps comments and formatting. Approving a `.mcp.json` server edits
`enabled/disabledMcpjsonServers` in `<project>\.claude\settings.local.json` (so does turning one on or off); turning any other
Claude server on or off edits `projects[<folder>].disabledMcpServers` of the account's `.claude.json` (opencode: the server's `enabled`). When copying between
accounts the secret values are read in Rust from the source account, never from the UI. Before each change the whole file is copied
to `<data folder>\mcp-backups\files\…` with the content left afterwards (last 10 per file, `journal.json`; the folder is restricted to
the current user by `ensure_private_backups`); `mcpm_undo` restores the
last change only if every file is still byte-identical to what it left, and touches nothing otherwise. `mcpm_reveal` shows an
account's config file in Explorer (only files of a known account, never a path from the UI).

## Remote Claude (`remote_launch.rs`, `remotelaunch.ts`, opt-in)

A remote Claude pane is an `ssh` pane (`ref` = host id) with `pane.remote = { accountId, cwd, sessionId }`. At every launch
`refreshSshSpec` rebuilds its spec from the saved host (`sshArgs` without remote command or tmux) and adds
`spec.remoteClaude = { tokenKey: 'claude-token:<account>', cwd, sessionId }`; `terminals.ts` passes it to `pty_spawn`.
`remote_launch::launch` (Rust) checks the setting (`set_remote_claude`), the vault entry, the arguments' shape and the folder, makes a
nonce, appends `-o StrictHostKeyChecking=yes -t … <remote command>` and arms a `pty::Handshake` on the new `Session`. The output
deliverer feeds what it delivered to its `MarkerWatch` (a failed delivery, a replacement, a close or a newer page revokes it); on the marker `pty::send_token` reads the vault and writes the token line into that session only.
The remote script resumes `<sessionId>` if its transcript exists on the server and creates it otherwise; a clean exit gives the pane
a new id (`endRemoteSession`). Kept alive: `pane.remote.tmux` names a tmux session; the script reattaches to a ready one
(reporting its account with a nonce-bound OSC 7503 that `MarkerWatch` turns into `Hit::Report`, emitted as `remote-account`,
display only: `pane.remote.liveAccountId`) or creates it with the handshake inside; `remote_claude_end` ends it when the pane is
closed. Security model: [SECURITY.md](SECURITY.md#remote-claude-opt-in-an-account-token-on-an-ssh-host).

Session options: `pane.remote` also keeps `args` (extra `claude` arguments, `claudeargs.ts`, checked again by
`remote_launch::validate_claude_args`) and `name`; `build('remoteclaude')` takes them from "Open Claude here…"
(the New session dialog, `NewSessionDialog.svelte` + `newsession.ts` → `runNewSession`, `RemoteOpts`) or the host's `claudeDir` / `claudeArgs`. `accountId` may be `SERVER_LOGIN` (`@server`): the
spec then carries `serverLogin: true` and no `tokenKey`, and Rust's handshake sends no token line. The agent variables
(`agentenv.ts` `remoteEnv`, opt-in `remoteAgentEnv`) are added by the `remoteSpawn` hook of `terminals.ts` to the copy of
`spec.remoteClaude` sent to `pty_spawn` (never saved), validated by `validate_remote_env`, kept in the `pty::Handshake` and typed as
`<nonce>:E:` lines before the token. `RemoteClaudeHub.takeBar` hands the store each status line, and `remotefollow.ts`
`followBar` adopts the conversation id, folder and name (`followRemote`). `newConversation` (the header's **+**) starts a new
conversation: local panes forget `lastSession` (`retiredLocal` keeps the old id out of later scans); remote panes get a new
`sessionId` (the old one is retired) and, kept alive, a new tmux name, the old session being ended with `endOnServer`.
`wheel.ts` drops the wheel of a Claude pane on the alternate screen without mouse reporting (`attachCustomWheelEventHandler`).

Token-only accounts (`sshonly.ts`): `AppState.sshOnlyAccounts`, saved as `sshOnlyAccounts` next to `accounts`, with no `dir`.
Only the remote paths read them: `tokenAccounts(accounts, sshOnly)` (host menu, `build('remoteclaude')`, the policy pick in
`openRemoteClaude`, `onRemoteAccount`), `remoteAccountById` (titles, the kept-alive strip, saving a token) and the remote quota
(`RemoteClaudeHub.claudeAccountIds`, merged in `pollQuota`). Everything else keeps iterating `accounts` / `claudeAccounts`. The
name is `sshOnly` because the backup's `scrub` drops any key matching `/token/i`. Ids share one namespace with `accounts`,
compared with `idKey` (lower case, as Credential Manager compares names). `refreshSshSpec` turns a remote pane whose account
is in neither list into a plain SSH pane (nothing run on the server). `demoteFor(id)`, after the user removes an account or its
token, ends the kept-alive sessions that run with it (`accountId` or `liveAccountId`; `endOnServer` builds its own spec) and
demotes the panes that fail `launchableAccount`. *Automatic* on a host rotates with `settings.lastRemoteAccountId`, not `lastAccountId`.

An account's own login on a server (plan F6.1): `Host.claudeLogins` lists the account ids that run there with their own login;
`signInOf(host, accountId)` (`remotelaunch.ts`) gives `server`, `login` (the host's tick wins over a token) or `token`, and
`remoteClaudeSpec` emits `loginAccount` instead of `tokenKey`. Rust (`remote_launch::credential`) takes exactly one of the three;
`login_prep` makes `~/.orchestra/claude-accounts/<id>` (links `projects` and `settings.json` to the default folder) before the
marker, the handshake carries no token line, and `claude` runs with `CLAUDE_CONFIG_DIR` set to it. Host-aware account lists:
`remoteAccounts(accounts, sshOnly, host)` (token holders plus the host's logins; the store's `remoteAccountsOn`, `launchableOn`) for
menus, switches and launch checks, and `autoRemoteAccounts` (a login only once in `Host.claudeLoginsReady`, set by `noteLoginWorks`
from a status line with usage) for Automatic, tags and rotation. `RemoteClaudePane.loginOf` marks a pane that last ran with its
account's login: set only by what really ran, `markAtLaunch` (a plain pane, in the `remoteSpawn` hook's `noteLaunch`) or
`markFromReport` (a kept-alive one, from the 7503 report, which now carries `ORCHESTRA_SIGNIN`); `loginLost` makes the spec carry
no sign-in when the host dropped it, so Rust refuses instead of typing the token; `saveHost` clears the marks (also in saved and
closed tabs: `clearLoginMarks`) only for an untick made in the host dialog, and re-picking the account in the pane's menu clears it. `signOutOnHost` runs
`remote_claude_logout` (`remote_launch::logout_script` over `remote_claude::run`); `signOutEverywhere` does it when an account is
removed. Backups: `claudeLogins` only in the full backup's trust block (`HostTrust`), mapped through `origin.accMap` by `trustPlan`
(`hostLogins` item) and honoured by `finishImport`'s `remoteAllowed`; Replace keeps them for the same host and destination.

Codex and opencode on a server (plan F6.2, `remote_agents.rs`, `remoteagents.ts`, `agentargs.ts`): a remote pane with
`remote.agent` (`codex` | `opencode`, `accountId` always `SERVER_LOGIN`) and, once learned, `remote.agentSession`; `agentSince`
is when its conversation started. `remoteClaudeSpec` emits `{ serverLogin, agent, agentSession? }`; Rust's `RemoteClaude.agent`
(serde enum) picks the program and `remote_agents::exec_line` (no Claude transcript lookup, no token, no variables).
`isRemoteClaude` excludes them, so `panesToMove`/`sharedAccount` never touch them; `switchRemote`, `followRemote` and the picker
refuse them. `learnAgentSession` asks `remote_agent_sessions` and `pickAgentSession` chooses; it runs after an Enter
(`learnSoon`), in `restartNow` before the launch, in `prepareLaunch` for a restored pane and before hibernating. Kept-alive sessions
carry `ORCHESTRA_AGENT` (also in `remote_tmux_sessions`, so `reattachKept` uses `openRemoteAgent`).

Which account a remote pane uses (`hostclaude.ts`): `openRemoteClaude(hostId, target)` resolves a `ClaudeTarget` (automatic, a tag or
an account; `null` = the host's `claudeAccount`) with `resolveRemote`, whose candidates are `autoRemoteAccounts` of that host (an account asked for by name: `remoteAccounts`). `clickHost` is the
sidebar / palette click, gated by `clickOpensClaude` (remote Claude on, `hostClickClaude` on, a token account). `pruneAccountRefs`
clears pane tags and host defaults that name a removed tag or account (also after a backup restore); `backup.ts` maps host
defaults through the same account / tag maps as tag members (`pruneHostDefaults` at the end).

Switching and rotating a remote pane (`remoterotate.ts`): `switchRemote` (account chip), `nextInTagRemote` and
`onRemoteLimitNotice` all end in `moveRemote(panes, account, tag)`: host key checked once, then per pane `T.drain`, the new
`remote.accountId`, `refreshSshSpec(p, keepSession)` and `T.restart` (kept alive: one-off `fresh`); `moveStep` decides per pane
(only a mounted, running pane is relaunched; an exited kept-alive one has its session ended first and moves only on an ended or
absent outcome); a failed launch rolls the account back and marks the pane exited. A kept-alive relaunch counts only once the new
session's `created` report arrives (`waitCreated`, resolved by `onRemoteAccount` or the pane's exit; 60 s = unconfirmed); an
exit before it rolls the account back. `moveRemote` returns `{ moved, left }`, so callers name the panes that did not move. An
automatic rotation passes a `MoveGuard`: `remoteAutoAllowed` (settings, host, same mates, every tag, `groupScope`, target still
launchable) and `quiet` (`sameTurn` of the per-pane prompt count `submits` and process start, `remoteWorkingNow`), checked after
each wait and as the `proceed` callback of `T.restart`, which runs it synchronously after `prepareSpawn` and right before
`pty_spawn` (false = nothing launched, everything rolled back). Local `onLimitNotice` passes the same kind of `proceed` through
`relaunchOn`. `panesToMove` adds the host's other remote Claude panes when `Host.claudeShared` is on, and `sharedAccount` gives a
new pane there the open one's account. The limit trigger of remote panes is the same `LimitWatch` machine, run by
`remoteLimitCheck` on output settling (`TermHooks.onChunk`, `SETTLE_MS`) and on each agent scan; readiness and "idle" come from
`RemoteClaudeHub.program` (OSC 7501), and `groupScope` (per pane `rotateScope`, intersected over every pane that moves) limits
the candidates.
Kept-alive panes (no OSC 7501 inside tmux, alternate screen) have their own trigger (`KeptWatch` in `remoterotate.ts`): an Enter
arms it (`keptSubmit`), the title glyph moves it (`titleGlyphState`, `keptTitle`: working, then idle), a status line after that
(`keptBarSeen`) with `barPeak` at `KEPT_LIMIT_PCT` is looked at once the output settles (`keptLimitCheck`), which reads the
session's screen (`remote_tmux_capture`) and passes a usage-limit line to the same `onRemoteLimitNotice`. `keptReady` is the idle
rule for kept-alive host-mates (detached = never).

Sleeping panes (`lifecycle.ts`, plan F3): `Pane.sleep` is `hibernated` (Claude closed) or `detached` (a kept-alive pane let go of
its tmux session). `sleepPane` sets it before `be.ptyKill`, so `onState` skips the reconnection and `/exit` handling for that exit;
`restartNow` and the reconnection refuse a sleeping pane, PaneView doesn't launch it on mount, and any launch (`onOutput(id, false)`)
clears it. `wake` runs `restartNow(id, banner, false, keep = true)` (the only call `restartNow` accepts for a sleeping pane): `refreshSshSpec(p, true)` and
`refreshClaudeResume(p, true)` keep the conversation whatever *Resume conversations* says (startup does the same for sleeping
panes). `hibernateTick` (every 30 s, every tab) asks `shouldHibernate` with Claude's own status (agent scan or OSC 7501),
`lastActivity` (`TermHooks.onActivity` per output chunk, non-noise input) and, for local panes, `treeQuiet` (`paneres.ts`): a
`machine_panes` reading taken for that tick (only when a local pane would hibernate otherwise) compared with the previous tick's
(`treeSeen`): CPU now, the same process count and newest start (`PaneUse.procs`, `PaneUse.newest`), the tree's CPU time in between (`PaneUse.cpuMs`, sysinfo `accumulated_cpu_time`) and, with
`hibernateSpareChildren`, processes started late (`PaneUse.late`, `procs::started_late`). Anything missing = busy. `makeLive` checks the server with
`remote_tmux_sessions`, sets a new `remote.tmux` and relaunches; `liveTrialExit` rolls it back if that launch fails within
`LIVE_TRIAL_MS`.

Ending a kept-alive session (`endOnServer` → `remote_claude_end` → `remote_launch::end_session`) returns an `EndOutcome`
(`ended`, `absent` = exit 4, `failed`, `unreachable` = ssh exit 255). When the pane no longer owns the session, the store records
it in `unresolvedKept` (`keptpending.ts`, saved in `state.json`) before the ssh runs and drops it only on ended or absent;
`KeptSessionsDialog` lists the host's entries (*End again* = `endKept`, *Forget*), and `reattachKept` refuses them.

Conversation picker and kept-alive sessions (`conversations.ts`, `conversations.rs`, plan F3.4/F3.5): `ConversationPicker.svelte`
asks `listConversations` (local `claude_conversations` in the account folder, or `remote_conversations` over a no-terminal `ssh`),
then `openConversation`: *here* is `newConversation(id, force, chosen)` (local: `lastSession` = chosen and a forced resume; remote:
`sessionId` = chosen, kept alive gets a new tmux name), *new pane* is `open({ kind: 'claude', resumeId })` (resumed once whatever
the setting: `forcedResume`, read by `prepareLaunch`) or `openRemoteClaude(…, { sessionId })`. `conversationsOpenElsewhere` keeps
a conversation in one pane. `KeptSessionsDialog.svelte` lists `remote_tmux_sessions`; `keptOwnerOf` maps a session to its pane;
`reattachKept` is `openRemoteClaude(host, null, true, …, { tmux: name })`; `endKept` is `remote_claude_end`.

Pane names (`panename.ts`, plan F3.6): `retitle(p)` computes titles (demotion, a failed switch's rollback and new non-Claude panes still set theirs directly). Claude panes: `name` (or `remote.name`),
then `autoName` (from Claude's terminal title, `titleToName`, set by `titleSeen` on `TermHooks.onTitle`), then the folder
(`folderName`), then the old default. Other panes: `name`, with `baseTitle` keeping the title to go back to. `renamePane` is the
double-click.

## SSH hosts: folders, quick connections, imports and dropped files

- **Folders** (`hostview.ts`, `folderpath.ts`): `Host.group` is a path (`a/b/c`), cleaned the same way everywhere (state, settings,
  backups, imports). The manual order is still the `hosts` array plus the `hostFolders` list, now read as a tree (siblings in order
  of first appearance, walked depth first). Folders move among their siblings with their subtree; reparenting is a rename of the
  path.
- **Sidebar rows** (`hostrow.ts`, pure): which buttons a host row has (saved: Claude here, Shell, Edit, Delete; quick: Shell,
  Save), what a click on *Claude here* does (`clickOpensClaudeOn` decides between a launch and the choices menu) and the row's
  Delete guard (refused while the host has open panes). It also decides how the `~/.ssh/config` hosts paint (`sshConfigView`:
  shown, folded or hidden; header, rows, the hidden-count note and the empty text), with the sidebar filter opening a folded list.
- **Quick connections** (`quickhost.ts`): `user@host:port` makes a Host record in `AppState.quickHosts`, a list nothing persists,
  exports or sends to the MCP server. `hostById` / `allHosts` give the by-id lookups (Files, forwards, metrics, latency, drops)
  both lists; everything that saves or exports reads `hosts`. Remote Claude reads only `hosts`. Saving moves the record to
  `hosts` with the same id; its last pane closing drops it.
- **Imports** (`hostimport.ts`, `HostImport.svelte`): `~/.ssh/config` rows from `sshcfg.rs` (Include, first value wins, `Host *`)
  and JSON hosts files, both through backup.ts `sanitizeHost`; updates go through `saveHost` (hostgrants.ts drops).
- **Dropped files** (`sftp_drop.rs`, `dropupload.ts`, `imagepasterun.ts`): the Files drawer's SFTP client uploads into a private
  folder per drop; the store remembers, per pane, the destination it was launched for and what it uploaded, and deletes it when
  the pane closes (grouped per server). A drop or pasted image records a ticket when it starts (`typeTicket`: the pane's launch
  generation from `terminals.ts` `launchGen`, its destination, the tab and focused pane) and types its result only if
  `canTypeNow` still matches it.
- **Files drawer targets** (`sftp.ts` `dirBase` / `dirBaseValid` / `nextGen`, `transferDest`): every drawer action and transfer
  carries the host, the SFTP target it was listed from, the folder and the listing generation it started on, and is dropped
  rather than run elsewhere. The editor's in-place save needs an explicit `inPlaceOk` (`sftp_text.rs` `E_NOTATOMIC`; the
  accepted servers live in memory in `files.svelte.ts`).

## Instances, single instance, reload guard (`instance.rs`, `single.rs`, `reloadguard.ts`)

- `instance.rs` decides which Orchestra the process is, once, at the top of `main()` (after the askpass / hook early exits, which
  resolve it the same way from the environment they inherit): the normal one, or a separate instance named by `ORCHESTRA_INSTANCE` or by a
  custom `ORCHESTRA_DATA_DIR` (its name saved in `<folder>/instance-name`; a folder an older version used is the normal instance).
  It gives the data folder (`store::base_dir`), the vault service (`vault::service`), the WebView2 profile (via
  `WEBVIEW2_USER_DATA_FOLDER`, set before the window exists and removed from pane environments) and the paste cache, and the page
  shows its name (`instance_info`). The normal instance keeps every name it had.
- `single.rs`: one process per data folder. The first holds `instance.lock` (no sharing) and listens on a random loopback port
  written to `instance.json`; a second launch asks it to show its window and exits (it waits up to 10 s for a copy that is closing).
  A lock that cannot be opened or tested at all (`Lock::Unavailable`: the folder can't be created, `instance.lock` is a folder, no
  file locks) is retried for 3 s and then refuses the start (`Start::Refused`, a Retry / Cancel box naming the folder and the
  reason); it never starts without the check. A read-only `instance.lock` is opened for reading, still with no sharing.
  `main()` hands the lock to `single::hold`; the shutdown's last step (`single::release`) removes `instance.json` and closes it.

## Window chrome (`titlebar.rs`, `titlebar.ts`, `WindowControls.svelte`)

- The main window is undecorated (`tauri.conf.json`: `decorations: false`, `shadow: true`, `visible: false`). tao keeps
  `WS_CAPTION | WS_SYSMENU | WS_SIZEBOX` in the real style and only hides the caption (`WM_NCCALCSIZE`), so Aero Snap, Win+arrows and
  Alt+Space work; the shadow gives the outer resize borders and the Windows 11 corners, and tauri-runtime-wry's
  `TAURI_DRAG_RESIZE_BORDERS` child gives the top resize band inside the client area (removed while maximized; a maximized window is
  clamped to the work area).
- Dragging uses Tauri's `data-tauri-drag-region` (bare: only direct hits on a marked element; buttons, inputs and `role=button`
  never drag): `header.top`, its `.grow` and the instance badge, the sidebar `.brand` row, its logo and name. Never on `.tabs` (its
  scrollbar) and never `deep` (the layout picker lives inside the header).
- `WindowControls.svelte` is fixed to the window's top-right corner (z-index 75: over every `.modal-back` and drawer, 50 or 70,
  under the toast, 80) and the top bar keeps 148 px for it (`.top.owncap`); with the session usage drawer docked (≥ 1200 px) it
  spans the drawer as a draggable strip, and with a dialog open it spans the window (the backdrop covers the bar). A press on a
  drag region blurs a focused text field first (`App.svelte`): Tauri's drag script prevents the press, so a field that commits on
  blur would stay open. Drawers start at `--caption-h` (40 px with `html.owntitle`). Before the top bar exists (start, state recovery) it is a
  full-width draggable strip. Its buttons never take the focus (`tabindex=-1`, `mousedown` prevented). Close calls
  `getCurrentWindow().close()`, which raises the same `CloseRequested` as Windows' X, so `main.rs`'s tray / quit decision applies.
  The middle button follows `isMaximized()` on every resize (one query per frame).
- "Use the system title bar" (`systemTitleBar`): at start `titlebar.rs` reads it from `state.json` (only a literal `true`), turns the
  caption on keeping the page's size, then shows the window, so it never appears with the wrong chrome. Live changes go through the
  `set_system_title_bar` command (main window only), which returns the window's state afterwards. The page draws its buttons only
  on an undecorated window (`showWindowControls`; nothing while that is unknown and the settings are not loaded yet).
- Not done: the Snap Layouts flyout on hovering maximize needs `WM_NCHITTEST` → `HTMAXBUTTON` over a cross-process WebView2 child
  (an overlay HWND forwarding hover and clicks back to the page); right-click on the bar doesn't open the window menu (Alt+Space does).

## Saving the state (`persistence.ts`, `statefile.ts`, `store.rs`)

- **Writes.** Every `state.json` write goes through one `SaveQueue` in the store (`persistence.ts`): `persist()` asks for a write
  (debounced 400 ms, never later than 2 s after the first unsaved change); only one write is on its way at a time and its snapshot
  is taken when it starts, so the newest state is always what gets written. A failed write keeps the state dirty, shows a banner
  with Retry (`saveError`) and is retried with a backoff (2 s, 5 s, 15 s, then every 30 s); a write that does not answer in 20 s
  counts as failed.
- **Awaiting a write.** `app.flushState()` writes the state as it is now and resolves once it is on disk, or rejects with the
  error. Callers that must not go on before the state is saved use it (a backup restore before its success message and secret
  cleanup, a new account before it is reported, quit and update before the process ends). `persistAndWait()` is the same call;
  `persistNow()` starts it without waiting.
- **Unload.** `beforeunload` cannot wait, so `sendNow()` always posts the newest snapshot at once, past a write already on its
  way (parts of the state change without `persist()`: an ended conversation, usage figures, autosaved tabs). Every snapshot
  carries the page load's `epoch` (registered by `load_state`) and a growing `seq`; `store.rs` writes under one mutex, skips a
  snapshot older than the last it wrote (a newer one is on disk) and refuses one from a page load that is no longer the current
  one (an error: that page must not believe it was saved).
- **On disk** (`save_into`): checked to be a JSON object, written to `state.json.tmp`, flushed to disk and renamed over
  `state.json` (a rename refused for a moment by an antivirus or the indexer is retried). The command runs off the main thread;
  exit and the updater wait up to 3 s for the saves that reached the backend (`settle_saves`, a pending counter). That does
  not cover a save still on its way from the page: quit and update await `flushState()` first (see "Closing panes, quitting and
  shutdown"). The shutdown then seals the gate (`seal_saves`): a save after it is refused.
- **Generations.** Before `state.json` is replaced, a copy of it is kept in `<data dir>/recovery/state-<ms>-<nn>.json` when the
  page would load it (`is_loadable_state`, the Rust side of `classifyState`) and it differs from the newest copy: at the first
  save of a run (if the newest copy is at least 5 minutes old; one dated in the future waits for the clock) and then every 30
  minutes at most; the newest 5 are kept.
- **Startup** (`store.svelte.ts` `acceptState`, `statefile.ts`). `load_state` tells missing, text, non-text and unreadable apart;
  a missing file with previous copies present is asked about too (a first start has none);
  `classifyState` checks only what would break the start (a JSON object, a known `version`, workspaces with a list of panes);
  each part then goes through its normalizer into a temporary object before anything is assigned. Anything else stops at the
  recovery screen (`StateRecovery.svelte`): restore a generation or a pre-import safety copy (`state_restore_generation`: a copy
  of the current file is kept first, `state.json` is replaced atomically, and the restored hosts lose their saved-secret flags),
  start with an empty workspace (`state_quarantine`: the current file is copied to `recovery/damaged-<ms>-<nn>.json`, newest 3
  kept, never twice the same bytes), retry, open the data folder or quit. A start that throws later shows the same screen
  (Retry reloads; a fresh start then moves the file aside and keeps it as a generation too, so it can still be restored). The queue writes nothing until the start has finished
  (`saver.enable()` at the end of `init`), so a damaged file is never overwritten while the user decides.
- The page blocks reload keys, the native menu and stray drops (`reloadguard.ts`, listeners in `App.svelte`); release builds turn
  WebView2's browser keys off (`no_browser_keys` in `main.rs`).

## Closing panes, quitting and shutdown (`closepane.ts`, `exitguard.ts`, `lifecycle.rs`)

**Closing a pane** (audit P-08). Every user-facing close calls `app.requestClosePane(id)`: the pane's ×, Ctrl+Shift+W
(`closeKeyAction` drops auto-repeats and presses under a dialog), the overlays of a dropped or exited connection, a detached
session's *End*, a held pane's *Remove*, and the sidebar (host sessions, background panes, agents tree). `closepane.ts` `closeStep`
decides: a held pane closes (it never ran here), a kept-alive (tmux) pane always needs a second request because closing ends its
session on the server, an exited pane closes, any other one asks with *Ask before closing*. The store keeps the one arm (`closeArm`,
one pane at a time, ~2.2 s, a second request within 300 ms does not confirm) that every surface shows. The destructive
`closePaneNow` and `closeWorkspace` are private: svelte-check refuses a component that calls them. Tabs go through
`requestCloseTabs` (the same rule family, `closeNeedsAsk`, with a dialog); closing a tab detaches its kept sessions instead of ending
them, since the tab can be reopened from the recently closed ones. Outside this decision on purpose: an account switch, a new
conversation or keep-alive turned off end the old tmux session as part of what the user asked for (`endOnServer` callers), and a
closed tab evicted from the list leaves its kept sessions running with a notice.

**The close path** (audit P-07). The window's close (X, Alt+F4, the taskbar, and `getCurrentWindow().close()` from page code such
as the title bar's × in `WindowControls.svelte`) raises `WindowEvent::CloseRequested`; `main.rs` always prevents it. With *Hide to tray* and live terminals
the window hides; otherwise, and for the tray's *Quit*, `lifecycle::request_exit` emits `orchestra-exit-request` to the page.
UI code never calls `destroy()`, `app.exit()` or registers its own `onCloseRequested` (that would hand the close to JS and skip
this path): to close the window it calls `getCurrentWindow().close()`, to quit `app.requestExit('window')`.

- The page acknowledges at once (`exit_ack`); a page that does not within 5 s (hung, reloading) or never said it listens
  (`exit_listening`, sent by `App.svelte` at mount; the boot and recovery screens quit at once) does not keep Orchestra alive.
- `app.requestExit(reason)` (`exitguard.ts` `exitStep`, read again at each step): wait for an editor save on its way; open editors
  with unsaved text (each `FileEditor` registers an `ExitGuard`) ask *Save* / *Quit without saving* / *Cancel*; busy agents ask with
  *Ask before closing*; then `flushState()` is awaited (a failure offers *Try again* / *Quit anyway* / *Cancel*). Only then
  `app_quit`. A second request while one is open brings the window up and shares its answer.
- An update downloads and verifies first (`update_download`), then goes through `requestExit('update')`, then installs
  (`update_apply`); a cancelled exit installs nothing (`update_cancel` keeps it offered).
- Windows sign-out and shutdown (`WM_ENDSESSION`) go straight to `RunEvent::Exit` without asking the page (tao), so only the
  backend shutdown runs. In-flight SFTP transfers and a kept session's `tmux kill-session` still on its way are not exit guards:
  the shutdown stops their ssh (an unconfirmed end stays in the unresolved list for the next start).

**The shutdown** (audit P-25). `lifecycle::shutdown` runs once (a second caller waits for the first to finish) from
`RunEvent::Exit` and from the updater's `on_before_exit` (the plugin exits the process itself right after it on Windows):

| Step | What |
|---|---|
| 1. exiting | `single::set_exiting` (a new launch waits for the lock); `pty_spawn` is refused by `admit`; the SFTP, tunnel and metrics spawners refuse new ssh |
| 2. state | `store::seal_saves`: new writes refused, one on its way waited for (3 s at most) |
| 3. services | MCP (approvals denied, server stopped, `claude-mcp.json` emptied), server metrics, login prompts (their ssh killed), SFTP transfers, port forwards |
| 4. terminals | `PtyManager::shutdown`: every tree killed in parallel (`taskkill /T /F`), exits not reported, a `pty_spawn` under way waited for, 3 s at most |
| 5. instance | `single::release`: `instance.json` removed, lock closed |

Remote tmux sessions are not ended (only their local ssh). A crash or a kill from Task Manager runs none of this; Job Objects for
terminals are not used (decision D13: measure first). If the installer cannot start after step 1 ran, `update_apply` restarts the
current version rather than going on without terminals or a state file.

## SSH vault (`vault.rs`)

Secrets are stored in the Windows Credential Manager (`keyring` crate, service `dev.orchestra.app`; a separate instance uses
`dev.orchestra.app-<name>`, see below) and are write-only from the UI. To log in without typing, the Orchestra executable doubles as an `SSH_ASKPASS` helper (`--askpass`): the PTY environment
holds only the *name* of the credential, never the secret. A key manager lists `~/.ssh/*.pub`, generates ed25519 keys and
installs a public key on a server.

**In-app login (`sshprompt.rs`, `src/lib/sshprompt.ts`, `SshPrompt.svelte`).** Background ssh calls the user started (Files drawer,
transfers, editor, dropped files, pasted images, the Claude status action) get a per-call ticket: the child's environment carries a
loopback port and 32 random bytes, and the askpass helper sends each prompt there instead of deciding alone. The broker in the main
process allows only ssh's own prompt shapes, tells the helper to use the vault once when the saved secret fits, and otherwise emits
`ssh-prompt` and waits for `ssh_prompt_answer` (one dialog on screen at a time; Cancel or timeout kill that ssh first). The call
site passes the ticket's kill handle and pauses its watchdog while a prompt is pending; `ssh-login-end` tells the UI whether a
call whose login was typed got in, which is when a "save in the vault" choice is applied. `Conn::open` (no ticket) stays for calls
nobody watches (clean-ups, MCP); `Conn::open_login` is the user-started path. Hosts with a jump host or proxy get no ticket.

## Settings

`src/lib/settings.ts` is a pure module: the `Settings` type, `DEFAULTS`, `clampSettings` (never throws; unknown keys are dropped,
out-of-range values clamped; old saved states load with defaults for new fields) and per-section reset. The store applies
changes live (terminal options through `terminals.applyOptions`, accent through CSS variables, timers re-armed).

### Full backup (`backup.ts`)

`src/lib/backup.ts` is a pure module behind *Settings -> Data -> Full backup*: `buildBackup(state)` -> `{ app:'orchestra-backup', format:1, appVersion,
exportedAt, settings, hosts, accounts, customThemes, workspaces, activeId, ignoredDirs }`; `parseBackup(text)` validates a file without touching
anything and returns a summary plus sanitized sections; `mergeBackup` / `replaceFromBackup(current, sections, picks)` return the next state and a
report (they never mutate their inputs). The store only writes the result (`AppState.backupState()` / `applyBackupState()`), then re-syncs
accounts, MCP and usage like `init()` does. Merge dedupes by id, then by `user@host:port` (hosts), account folder (accounts) or theme
content, and gives colliding entries new ids, remapping pane `ref`s. Replace swaps the ticked sections. Workspaces are applied **in place**,
not with a window reload: the panes being replaced are disposed (`T.dispose` kills their PTY) and the new ones launch when mounted; a reload
would leave the old PTYs running in the backend. The `format` number gates future changes (a newer file is refused with a clear message).
`applyBackupState()` is async and resolves only once `flushState()` has the restored state on disk; the page reports success and
deletes stale vault entries after that. Every export goes through `checkExport(file, { full })`, which reads the generated JSON back with
`parseBackup` in the same mode and refuses (or names the losses of) what the importer would not take; the environment rows an export
carries come from `envForBackup` (D9), and an import merges them with the rows here through `restoreEnv`.

Account tokens (`vaultops.ts`, pure): `verifyTokenFlags` (three-state, on top of `secret_exists`, which errors when Credential
Manager can't be read), `deleteTokenFor` (the awaited token delete of an account removal) and `createWithSecret` (token, account,
acknowledged save, rollback) are what the store calls; the Rust side maps a `keyring` result with `vault::presence_of`.

Before applying, the page awaits `AppState.safetyCopy()`: the state as `state.json` holds it (faithful; only the secret flags of hosts the
import moves are cleared: `safetycopy.ts`), goes to the Rust command `state_safety_copy` (`store.rs`), which writes `<data dir>/backups/state-….json` and keeps
the newest 5; a failure stops the import. Host grants follow `hostgrants.ts` (`sameDestination`, `hostEditDrops`): the same rule
drives the host dialog, `AppState.saveHost` (any caller), the replace carry of secret flags and agent access (`importedAccess`), and
the cleanup of stale vault entries after an import (`staleAfterImport`).

### Encrypted backup (`encbackup.ts` + `encbackup.rs`)

The opt-in encrypted backup wraps the same plain backup. The page builds it with `buildBackup` and sends it with the passphrase to
`backup_encrypt` with the host entries in use (`secretsInUse`); Rust reads the allowlisted vault entries of that backup (`classify`: `host:<id>:*` in use, `key:<name>:passphrase` bound to
the public-key fingerprint, the Second Opinion key), seals `{v, backup, secrets}` (Argon2id 64 MiB/3/1, XChaCha20-Poly1305, the header
as associated data, base64 armour) and writes the file behind a native save dialog, or to the fixed file (`backup_file.rs`, below).
Format 2 puts a small public part (export time, optional PC name) after the fixed header, inside the associated data:
`backup_peek` reads it before the passphrase is asked; format 1 files are still read. `backup_decrypt` returns the plain backup JSON
(the page runs `parseBackup` on it as on any file) and the secret names; the values wait in Rust behind a single-use token.
After `mergeBackup` / `replaceFromBackup` (which also return the host id map), `planSecrets` maps each secret to the host it belongs to,
`backup_apply_secrets` checks and writes the plan, and `withSecretFlags` sets `hasPassword` / `hasPassphrase` for what was written
before the store applies the state. Rules and threat model: [SECURITY.md](SECURITY.md#encrypted-backup-with-saved-secrets).

Format 3 (header 3 with payload `v: 2`; header 1 and 2 only with payload 1) seals the **full** backup (`buildBackup(…, { full: true })`:
remote panes, conversations, saved and closed tabs, a `trust` block) and `knownHosts` (Rust `collect_known_hosts`, through the
`KnownHosts` trait: `hostkey::key_place` + `known_keys`). `claude-token:<id>` entries join the allowlist only when `backup_encrypt`
gets `include_tokens`. `backup_decrypt` says `full` and lists the host keys as fingerprints; the page parses a full file with
`parseBackup(json, { full: true })`. `mergeBackup` / `replaceFromBackup` map the full fields (`mapFull`) and return `origin` (the
file's tabs, saved and closed tabs, the hosts it added, the account map and the accounts it added). `trustrestore.ts` `trustPlan`
lists what *Also restore trust settings* would turn on; `backup_apply_secrets(token, items, hosts)` writes the secrets and appends the
planned host keys; `finishImport` then resolves the file's remote panes (plain SSH without the opt-in or when the invariant fails,
held `imported` otherwise) and applies the plan, before `applyBackupState`.

### Saved tabs, closed tabs and held panes (`savedws.ts`)

`toSaved` / `normalizeSaved` keep, per pane, `remote` (with `dest`, the host's `destinationKey`), `tagId`, `si` and `session` (a
local conversation id) when read `full` (this computer's state.json; a trusted restore); a file is read without it. The store links a
tab to its saved entry (`Workspace.savedId`), rewrites the entry in `persistNow` when it changed (`autosaveTabs` -> `autosaveInto`),
keeps closed tabs in `closedTabs` (`pushClosed`, 20), and rebuilds a saved or closed tab with `restoreTab`: conversations become
`lastSession` (with this PC's account folder) or stay in `remote`, a remote pane whose host changed destination is demoted, and
panes that can't open are **held** (`Pane.held`: `host`, `account`, `elsewhere`, `imported`). `openConflicts` / `convKeys` find a
conversation (local by account and id, remote by destination and id or tmux name) already open; `prepareLaunch` holds a remote pane
whose conversation is open in another live pane. A held pane is rendered by `HeldPane.svelte` instead of `PaneView`, never launched
(`refreshSshSpec`, `restartNow` and `prepareLaunch` skip it) and keeps its data for autosave; `startHeld` checks it again and launches
it (through the host-key gate). `demoteFor` also sweeps saved and closed tabs.

### Fixed backup files (`backup_file.rs`)

*Export now* writes the plain or the encrypted backup to a file picked once in a native save dialog. Rust validates and remembers the
path (`backup-targets.json` in the data folder); the page only names the kind (`backup_write_plain(json)`, `backup_encrypt(…, fixed)`),
so no page code or imported data chooses where Orchestra writes. Writes go to a new temp file renamed over the target, keeping the
replaced one as `<name>.previous.<ext>`.

## Internationalization

English base + Spanish; `src/lib/i18n.ts` (`t`, `tk`) with per-area dictionaries in `src/lib/locales/`. The UI is re-mounted when
`settings.language` changes. See `docs/i18n.md` and `npm run i18n:check`.

### Subagent viewer (`subtranscript.rs`, `SubagentDrawer.svelte`, `subtranscript.ts`)

Clicking a subagent row in the sidebar's Active Agents tree opens a read-only drawer (right side, ~420 px, Esc / X closes) with
that subagent's transcript, live. The small terminal icon on the row is the old "go to pane" action.

Data flow: `agent_scan` records, per pane, the main transcript path and session id it just found (`subtranscript::track`;
panes without an agent are forgotten). While the drawer is open and the window visible, the frontend calls
`agent_transcript(paneId, subagentId, afterOffset)` every 1.5 s (5 s once the subagent is done). The backend derives
`<projects>/<proj>/<sessionId>/subagents/agent-<id>.jsonl` from the tracked agent and reads it **by byte offset**:
the first call (`afterOffset = null`) returns only the tail (last ~100 events, plus the first prompt), later calls return what
was appended since `nextOffset` (cap 200 events / 256 KB per call). Only whole lines are consumed: a half-written last line
is left for the next call (the offset does not move past it); a missing file returns an empty chunk. The result is a list of
reduced `SubEvent`s (`prompt | text | tool | result`, truncated text, tool name + one-line summary, timestamp) and `done`
(file idle for 25 s). The raw JSON lines never reach the frontend. `subtranscript.ts` is a pure reducer (max 500 events in memory,
tool results paired with their call, offset going backwards = file rebuilt) and the drawer renders everything as text nodes.
State: `app.subagentView = { paneId, subId } | null`; it is cleared when its agent disappears from the scan.

## Compositor reset (`compositor_reset.rs`)

WebView2's compositor can get into a state where it keeps every finished animation and walks all of them on each frame, so a window
open for hours lags more and more while its page thread is idle. Hiding the webview clears it, so a thread hides and shows it in one
call every 10 minutes: only with the window on screen, with another program in front or in a 3 s pause of keyboard and mouse (or after 5 minutes without one),
and only if the page agrees (`compositorreset.ts`: no field being edited, no open menu, no button held). The page
sees `visibilitychange` twice; a handler of that event must stay cheap and must not close anything. `ORCHESTRA_COMPOSITOR_RESET_SEC`
shortens the interval for tests.

## Auto-compact (`autocompact.ts`, `idle.rs`)

`decideCompact` is a pure function: agent is a Claude and idle, context above a threshold, time since the last request is
inside the window `[afterMin, cacheTtl − 3 min)`, the user has been away (Windows `GetLastInputInfo`), and this
`(sessionId, lastRequestAt)` was not handled yet. If everything holds, `/compact` is typed once. Off by default.

- **Unsent draft (`user-typed`).** `terminals.ts` reports every `term.onData` chunk (keyboard and paste only; what the app writes with
  `ptyWrite` does not go through it) and `nextDraft` keeps per pane whether there is unsent text: a chunk ending in Enter submits,
  Ctrl+C alone clears (Claude empties its prompt), terminal replies (focus, mouse, cursor/DA reports, OSC) and a lone Esc change
  nothing, anything else (text, paste, Backspace, arrows that recall history) leaves a draft. Time alone is not enough: a draft typed
  while the agent was busy is older than `lastRequestAt` and still in the prompt. Conservative: deleting a draft with Backspace still
  counts as a draft until Enter or Ctrl+C.
- **`ttl-too-short`.** When `afterMin ≥ ttl − 3` (the 5 min cache) the window is empty and the reason says so instead of
  too-early/too-late.
- **Settings** shows, per running Claude agent, the last reason in plain words (`app.compactReasons`, refreshed each scan).
- **Dev override.** `ORCHESTRA_DEV_AUTOCOMPACT=ctxK=1,afterSec=15,idleSec=0` (read by `dev_autocompact_override`) bypasses the
  Settings limits so the real flow can be tested in seconds; with it set, decisions and writes are appended to
  `<data dir>/autocompact-dev.log`. Without the variable nothing changes.

## SSH latency badge and auto-reconnect (`sshconn.ts`, `latency.ts`, `reconnect.ts`, `net.rs`)

Pure, parameterised modules (all numbers come from Settings; tested with `node --test`): `latency.ts` (target resolution from the
stored Host / `cfg:` alias / quick-connect args, dedupe by `host:port`, ring buffer, stats, level) and `reconnect.ts` (`backoff`,
`decide`, `isAuthFailure`). `sshconn.ts` is the controller (plain TS, a context object instead of the store, fake timers in tests).

- **Latency.** One `net_ping` call per tick (default 5 s) for all running, visible SSH panes; skipped while the document is hidden or
  the badge is off. `net_ping` is a TCP `connect_timeout` that sends nothing: ≤ 32 targets, ≤ 8 threads, generic errors only.
  Panes behind ProxyJump/ProxyCommand show "via jump" and are not measured.
- **Reconnect.** Only for ssh panes, non-zero exit code, a session that produced output at least `minUp` s before dropping, and not
  user-initiated (Cancel, parked, other workspace, app shutdown). A wrong-password / host-key failure is detected from the terminal
  tail at exit time and never loops. It goes through the same restart path as the Restart button (host-key gate, askpass,
  `refreshSshSpec`). Within a streak quick failures keep retrying with backoff until the cap; a session that stays up resets it.

## Country flags of SSH hosts (`geoflag.ts`, `geocache.ts`, `geo.svelte.ts`, `HostFlag.svelte`, `geoip.rs`, `sshroute.rs`)

- **Target.** `geoflag.ts` (pure, `node --test`) sends the target as Orchestra passes it to ssh (`user@host` for a saved host,
  the alias for a `~/.ssh/config` entry; case kept, since ssh's `Host` matching is case-sensitive); a saved host with its own
  ProxyJump, or an alias the sidebar list already knows has ProxyJump / ProxyCommand, gets none. It also classifies the
  returned address (LAN, Tailscale/CGNAT, loopback, link-local, reserved, NAT64 by its IPv4 → a neutral mark, never a flag) and builds
  the tooltip (`Intl.DisplayNames`).
- **Route.** ssh itself decides: `sshroute::ssh_g` runs `ssh -G [-F file] -- <target>` (the `ssh` on PATH, as a connection;
  3 s cap, `CREATE_NO_WINDOW`), which prints the configuration ssh would use and never connects; `hostname`, `proxyjump`,
  `proxycommand` and `addressfamily` are read from it. A failed, timed-out or missing ssh means `skipped`. Because `ssh -G` runs
  `Match exec` commands and canonicalises names with DNS, it is only run when `sshroute::scan` finds neither in the user config,
  the system `%PROGRAMDATA%\ssh\ssh_config` and every file they could `Include` (a superset of what ssh reads: Includes in
  inactive blocks, globs case-insensitive and with dotfiles, symlinks followed, lossy UTF-8, BOM stripped; an Include it can't
  expand safely, an unreadable file or depth > 16 also stops it). Otherwise every name is `skipped`. The scan is cached on the
  sizes and modification times of what it read; its fingerprint (`geo_config_stamp`) tells the UI to re-check every entry after
  an edit. `geoip::plan`: behind a jump → `jump`, unsure → `skipped`, single-label or `.local` / `.lan` / `.home.arpa` / `.internal` / `.localdomain` → `skipped` (they'd be broadcast by
  LLMNR / mDNS). None of those reach the resolver.
- **Lookup.** `geo_lookup` (Rust) resolves the rest with the system resolver and takes the first address in its order (ssh's first try;
  only IPv4 / IPv6 with `AddressFamily inet` / `inet6`), then reads country and ASN from the DB-IP Lite MaxMind databases that
  `build.rs` embeds with `include_bytes!` when `src-tauri/geoip/*.mmdb` exist (`scripts/geoip-update.mjs`; cfg `geoip_country` /
  `geoip_asn`; only the folder and the files present are `rerun-if-changed`). Embedded rather than a Tauri resource so the portable exe
  has them too; `release.mjs` checks the built exe contains both. ≤ 64 names, ≤ 8 threads, 6 s deadline, generic errors. Nothing goes
  on the network but the DNS query.
- **Cache.** `geocache.ts` (pure, clock / timer / backend injected) keeps results in a `Map` per name: an address for 24 h; failures back
  off 15 min, 1 h, 6 h, 24 h; a failed refresh keeps the previous address; `jump` / `skipped` are re-checked every 15 min (no DNS).
  Editing the host (its `rev` changes) or the ssh config files (the scan fingerprint, polled every 5 min) re-checks it at once, good
  entries too, and an answer that was in flight across such a change is asked again. One batch in flight; each batch is worked out from the names wanted at that
  moment, so `want([])` (setting off, or the Sidebar unmounting: its `$effect` cleans up) stops the lookups and the 5-min re-check.
  `geo.svelte.ts` makes it reactive. Flags are `country-flag-icons` 3x2 SVGs, one lazy Vite asset per country (`flagassets.ts`).

## Status bar (`metrics.rs`, `statusbar.ts`, `StatusBar.svelte`)

Bottom bar, mounted only while `statusBar` is on. `StatusBar.svelte` uses the shared local poller (`localload.svelte.ts`), which calls the
Rust command `metrics_sample` every `statusBarInterval` seconds (1–10, default 2) while the window is visible (ticks are skipped while
hidden and one runs on show) and only if at least one item needs OS data (the `agents` and `usage` items read the store). The poller is
shared with the pane footers (*Machine load in each pane* below) because the Rust sampler measures CPU and rates between consecutive calls: a second
timer would give one of them a window of a few ms. It is ref-counted and calls `metrics_reset` 1.5 s after its last user leaves. `metrics.rs` keeps ONE `sysinfo` `System`/`Networks`/`Disks` behind a mutex and
refreshes only CPU, memory, interface counters and per-disk I/O counters. Rates (disk, network) are deltas of the cumulative counters
divided by the real elapsed time (`rate_per_sec`: zero elapsed or a counter that goes down = 0). Loopback interfaces are excluded.
The first sample after start has `ready:false` and zero rates. Disk figures are bytes/s: Windows exposes bytes (`IOCTL_DISK_PERFORMANCE`
via sysinfo), so there is no real IOPS. `statusbar.ts` is pure (formatting, `cleanItems`, `fitItems`, `levelFor`); `clampSettings` validates
`statusBar`, `statusBarItems` (unknown ids and duplicates dropped) and `statusBarInterval`. Items drop from the right when the bar is narrower
than the fixed slot widths. In the browser demo `backend.ts` returns invented metrics. Remote (SSH) metrics: see the next section.

Per tab: `Workspace.statusBarItems?` is an optional own list (absent = the global `statusBarItems`). `itemsFor(workspace, settings, focusCtx)`
resolves the list: own list, else (with `statusBarAdapt`, default off) the set for the focused pane (SSH: target, latency, cpu, ram, net;
local pane in a repo: branch, cpu, ram, net, uptime), else global. `toggleFor`/`moveFor` edit the own list when there is one, never both.
`cleanOverride` is the single validator (store load, backup import and export). Context items (`pane`, `target`, `branch`, `latency`,
`account`, `agentState`) are built from the focused pane of the active tab (`ws.focusId`, else the first visible pane) and are hidden
when they have nothing to show; git comes from `gitState` (the bar refreshes it itself when the header chip is off), latency from
`app.conn.view`. cpu/ram/disk/net/uptime stay local: with an SSH pane focused their tooltip says so. Changed context slots re-mount on
tab/focus change and fade in (120 ms, 0 with prefers-reduced-motion); slots have fixed widths so nothing jitters.

## Remote (server) metrics (`remote_metrics.rs`, `remotemetrics.ts`, `statusbar.ts`)

Opt-in per saved host (`Host.remoteMetrics`, default off; global `remoteMetricsInterval` 2-10 s, default 3). Flow: `StatusBar.svelte`
computes `desiredMonitors(workspaces, hosts, live, interval)` (pure): one entry per distinct destination `user@host:port|jump` that has at
least one live (not exited) SSH pane of a host with the flag on, in ANY tab, visible or parked, focus-independent. `RmController.sync`
diffs that set against what it already started and calls `rmetrics_start` / `rmetrics_stop` once per destination. In Rust a `Manager`
keeps one `Mon` per key with a reference count: `start` creates the monitor (a supervisor thread that spawns the system `ssh`) or just bumps
the count and cancels a pending stop; `stop` decrements and, at 0, arms a 10 s grace; `reap` (a 500 ms thread) kills and removes monitors
whose grace expired. Switching tabs or panes of the same host changes nothing: the bar polls `rmetrics_sample(key)` (1 s) and the key
is unchanged, so the last sample is reused with no reconnect. `metricSource(remoteOn, snap)` (pure) chooses local vs remote vs a dim
`...` / `n/a` placeholder with the reason as tooltip (never fake zeros, never a silent fall back to local values).

Process lifecycle: the ssh child lives in a `ChildGuard` (kill + wait on drop). It is killed on `reap` after the grace, on `shutdown`
(app exit, `RunEvent::Exit`), when the window has been hidden for more than 60 s (`rmetrics_hidden`; the link is resumed on show) and
when the interval changes (reconnects with the new one). If the app dies hard, ssh writes to a closed pipe on its next tick (at most
10 s) and exits. Transient network failures retry with backoff 5 -> 60 s; host key, auth, unsupported and spawn errors do not retry.
States: `connecting | ok | unavailable(kind, reason) | stale` (no line for 3 x interval).

Transport: `ssh -T -o BatchMode=yes|no -o ConnectTimeout=8 -o ServerAliveInterval=5 -o ServerAliveCountMax=2 -o StrictHostKeyChecking=yes
-o LogLevel=ERROR -o ControlPath=none ... -p PORT [-i KEY] [-J JUMP] -- user@host sh -s`; arguments are an array, the destination is
validated (no leading `-`, no whitespace). The POSIX script is sent on stdin (the remote command is the constant `sh -s`) and loops
`awk` over `/proc/{stat,meminfo,net/dev,diskstats,uptime,loadavg}` printing one `key=value;...;end=1` line per tick (only the sleep
integer is substituted, after clamping). No `/proc/stat`: it prints `unsupported`. Parsing (`parse_line`, `compute`) is strict and pure:
a line must have every key once, unsigned integers, end with `end=1` and be at most 4 KB; at most one line per 500 ms is processed;
CPU % comes from /proc/stat deltas (busy = user+nice+system+irq+softirq vs idle+iowait+steal), RAM used = total - available, net and
disk rates use the REAL local time between received lines, a counter that goes down gives 0 and the first line has no rates.
The demo (`backend.ts`) fakes samples, and a host named `bad.*` fakes a host-key failure.

## Machine load in each pane (`panemetrics.ts`, `PaneMetricsHost.svelte`, `PaneMetrics.svelte`)

Setting `paneMetrics` (default off). `PaneView` adds an 18 px footer (`PaneMetrics.svelte`) under every pane while it is on, whatever it
shows, so a reading arriving never resizes the terminal. `paneMachine(pane, hosts, interval)` (pure) says where the pane runs: `local`
(shell and agent panes), `remote` (an SSH pane, remote Claude panes included, of a saved host with `remoteMetrics`; key = `rmKey`) or `off`
(host without the flag, a `cfg:` alias, a deleted host), which shows a hint and never local numbers. `footerView` adds the state: data, `…`
(also while a sample has `ready:false`, so no fake 0 %), stale, unavailable with the reason in the tooltip.

`PaneMetricsHost.svelte` renders nothing and is mounted in `App.svelte` outside the language `{#key}` (a remount would drop its state).
`footerDemand(activeWs, hosts, live, interval, {enabled, covered})` gives what must be read: this computer if a visible, live local pane
exists, and one `RmReq` per distinct server among the visible, live SSH panes. Visible = `visiblePanes(ws)`, the same function
`Grid.svelte` renders from; `covered` = the MCP or Usage view is over the grid. This computer goes through the shared local poller. Servers
go through `FooterMonitors`, its own references on the same Rust monitors as the status bar (the Rust count adds both up): a key no longer
wanted lingers `LINGER_MS` (60 s) before its stop; a key whose snapshot is `unavailable` is kept while `desiredMonitors` (any live pane of
that host, any tab) still lists it, so a failed host is not retried on every tab switch; and a key's `start` / `stop` are chained so a
stop never reaches Rust before its start (a stop with no reference is a no-op there, so the start would leak). Snapshots of the held keys
are read every second with `rmetrics_sample` (local IPC) into `paneLoad` (`panemetrics.svelte.ts`) while the window is visible.

## Claude on SSH hosts (`remoteclaude.ts`, `remoteclaudehub.ts`, `remotestatusline.ts`, `remote_claude.rs`)

Opt-in per saved host (`Host.claudeStatus`). Nothing runs on the server for the status itself; everything comes from the pane's
output, which already reaches xterm through ConPTY unchanged (measured: ConPTY passes OSC 7501/7502 from `ssh.exe`).

1. **Status (OSC 7501).** Claude Code probes with `ESC ] 7501 ; ? ESC \`; when answered it reports `state=<working|blocked|idle|…>
   :app=claude-code[:kind][:title][:msg]` and `state=clear` when it leaves; statuses with `:id=` are the CLI's children (a child ending sends
   `state=clear:id=…`) and are ignored. The session id comes only from the status line (7502). `terminals.ts` registers xterm OSC handlers for 7501 and
   7502 on every pane and tracks ConPTY's win32-input-mode (`CSI ? 9001 h/l`). The store hands them to `RemoteClaudeHub`, which
   ignores panes that are not SSH panes of a host with the setting, answers the probe (at most once per 5 s per pane) and keeps a
   `RemoteAgent` per pane. **ConPTY swallows an OSC written to its input**, so the answer is written as win32-input-mode key events
   (`ESC [ 0 ; 0 ; <char> ; 1 ; 0 ; 1 _` and its key-up), which ConPTY turns into the exact characters for `ssh.exe` (verified with
   `od -c` on the server). Mapping: working → `busy`, blocked → `waiting`, done/idle/stopped/failed → `idle`, clear → row removed;
   only the status line seen (no 7501, e.g. inside tmux) → `running`, dropped after 30 min without news.
2. **Status line (OSC 7502).** `remotestatusline.ts` builds the one `statusLine` entry the host dialog can write (with `rslView`
   deciding install / update / wrap / remove from the file read); `remote_claude.rs` reads and writes `~/.claude/settings.json` over
   `ssh … sh -s` (compare-and-swap in one script). The command sends `ESC ] 7502 ; <base64 JSON> ; <branch> BEL` to `/dev/tty`
   (DCS-wrapped inside tmux) and prints a line drawn by a POSIX `awk` JSON walker (gawk, mawk and busybox awk).
3. **Rows.** On every agent scan the store asks the hub for the rows of the running panes and appends them after the local ones
   (`AgentInfo.remote = { host, costUsd, branch }`, `pid` 0, no `configDir`, no tokens, no subagents). Transitions notify like local
   agents; auto-compact, session tracking/resume, Super Intelligence and Antigravity bookkeeping only use the local list.
4. **Card.** Opening a remote agent's card calls `remote_agent_card(dest, sessionId)`: the transcript is found by UUID under
   `~/.claude/projects/*/`, its last 900 KB are parsed with the same `agents::parse_transcript` as local ones, and `cleanCard`
   checks the result. One in flight per pane, 15 s minimum gap, none after a host-key or login failure.
5. **Quota.** `rate_limits` of a pane whose spec carries `ORCHESTRA_ACCOUNT` (a known Claude account; never `pane.ref`, which is the
   host id) are kept in memory per account and merged by `mergeQuota` over the file data in `pollQuota` (newest `at` wins).

## Git branch chip (`git.rs`, `gitinfo.ts`, `GitChip.svelte`, `SettingsGit.svelte`)

Phase 1: local panes only (`pane.kind !== 'ssh'`). The design has three independent parts so a remote phase can reuse two of them.

1. **Which folder.** `terminals.ts` registers xterm OSC handlers for **9** (`9;9;<path>`, ConEmu / Windows Terminal) and **7** (`file://host/path`).
   `gitinfo.ts` parses and validates them (`parseOsc9`, `parseOsc7`: percent-decoding, `/C:/x` to `C:\x`, no UNC, no `..`, no control characters,
   no leading `-`, max 1 KB) and the store keeps the result in `LiveInfo.cwd`. Fallback chain (`cwdForPane`): shell report, then the agent's folder
   from the session scan (`AgentInfo.cwd`), then `PaneSpec.cwd`. Only Windows drive paths are used (a WSL `/home/x` cannot be handed to the Windows `git`).
   Default PowerShell emits no OSC, so `withCwdTracking` (setting `gitTrackFolder`, default on) relaunches a **plain** PowerShell shell pane as
   `powershell -NoLogo -NoExit -Command <wrapper>`. The wrapper saves `$function:prompt` and defines a new `prompt` that calls it and appends
   `ESC ] 9;9;<ProviderPath> BEL` (FileSystem locations only). It applies only when `kind === 'shell'`, the program is powershell/pwsh and the args are
   nothing but `-NoLogo`; agents, login flows, `-Command ...` panes and SSH keep their exact command line. The saved `PaneSpec` is never mutated.
   *Why not poll the process cwd from Rust:* reading another process's current directory needs `NtQueryInformationProcess` + `ReadProcessMemory`
   on its PEB (undocumented structures, breaks across bitness, needs a process handle with VM-read rights) and follows only the shell, not a
   `cd` inside a sub-shell. The prompt wrapper is documented, user-visible and degrades to the start folder.
2. **Git state (Rust).** `git_info(cwd)` validates the folder (`validate_cwd`: absolute, exists, directory, canonicalized, no leading `-`, no NUL, <= 1 KB),
   then runs two commands through `run_capped` (no shell; hidden window; 2 s hard timeout that kills the child; 1 MiB output cap):
   `rev-parse --path-format=absolute --show-toplevel --absolute-git-dir --git-common-dir` (root; linked worktree = git dir differs from common dir) and
   `status --porcelain=v2 --branch -z --no-renames --ignore-submodules=dirty`. `parse_status` is pure and tested on fixtures. The in-progress state is
   read from marker files in the git dir (`rebase-merge`, `rebase-apply`, `MERGE_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `BISECT_LOG`). The result is cached
   1.5 s per canonical folder (not per repo root: the root is only known after the first call). `git_available` runs `git --version` once.
3. **UI.** `GitChip.svelte` (one per mounted = visible pane) refreshes on folder change, on focus, and every `gitIntervalSec` (2-30, default 5) while
   `document.visibilityState === 'visible'`. Results land in `gitstate.svelte.ts` (`gitState.byPane`), which the sidebar `AgentTree` reads for its sub-line.
   Settings: `gitChip`, `gitCounts`, `gitIntervalSec`, `gitTrackFolder` (Settings -> Terminal -> Git, `SettingsGit.svelte`). Browser demo: `backend.ts`
   returns invented states keyed by the folder name and the demo shell announces a folder with a real OSC 9;9.
   The command palette has no per-pane entries today, so the branch is not added there.
   Remote phase (not built): a remote pane needs its own folder source (OSC 7 from the remote shell works unchanged) and a way to run git
   on the server; `GitInfo` and `gitinfo.ts` are transport-agnostic.

## Testing strategy

- Pure TypeScript modules (`model`, `policy`, `settings`, `autocompact`, `usage`, `usageQuery`, `mcpsync`, `i18n`) → `node --test`, no DOM.
- Rust → real ConPTY processes, a real loopback HTTP server for MCP, a real wrapper script run end to end for the quota capture,
  and "plant a bug and see the test fail" checks for the security-relevant tests. The usage query is tested only against fake
  credentials in temp folders and a fake server on 127.0.0.1; no test touches a real credential file or the real endpoint.
- UI → demo mode in a normal browser (`backend.ts` returns fake data when Tauri is absent).

## Directory map

```
src/            Svelte app (components/, lib/)
src-tauri/src/  main.rs, pty.rs, shells.rs, sshcfg.rs, accounts.rs, agents.rs, tokens.rs,
                quota.rs, usage_query.rs, providers.rs, mcp.rs, vault.rs, idle.rs, store.rs, commands.rs,
                net.rs, geoip.rs, sshroute.rs, metrics.rs, remote_metrics.rs, git.rs, subtranscript.rs
docs/           ARCHITECTURE.md, SECURITY.md, DESIGN.md (design notes), screenshots/
```
