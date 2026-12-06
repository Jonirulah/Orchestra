# Orchestra — design and roadmap

Terminal, SSH and AI agent manager for Windows. Tauri 2 (Rust) + Svelte 5 + xterm.js.
User priorities: (1) terminals in a resizable grid, (2) an SSH vault "like Termius but better",
(3) **pick and switch the Claude subscription per terminal** (there can be several), (4) see what each agent is doing and
keep an eye on quotas, (5) let the Claude agents connect to the machines.

## Decisions

| Topic | Decision | Why |
|---|---|---|
| Base | Tauri 2 + WebView2 | 12 MB exe, little RAM (coexists with Godot); Rust and MSVC were already installed |
| Terminal | xterm.js 6 + WebGL (max. 12 contexts) | De facto standard; Chromium caps WebGL at ~16 contexts |
| PTY | `portable-pty` (ConPTY) in Rust | The backend owns the processes: closing the window does not kill them |
| SSH | The system `ssh.exe` inside the PTY | Inherits ssh-agent, ~/.ssh/config, ProxyJump, keys; zero home-made crypto |
| Session persistence | Closing with the X hides to the tray if processes are alive | Agents run for hours; quitting only from the tray |
| State | Opaque JSON in `%APPDATA%\dev.orchestra.app\state.json` | The frontend is in charge; the backend only writes atomically |
| Disk | Everything on E: (`CARGO_HOME`, npm cache) | The system drive has little free space |

**Reattach**: each PTY keeps 2 MiB of output in a ring buffer; `pty_attach` replays the history and then the live stream
under the same lock (no gaps, no duplicates). **ConPTY asks `ESC[6n` and does not continue until it gets an answer**: in the
app xterm answers; in tests you have to answer by hand.

## Grid model
`Workspace{cols[], rows[] (fractions), panes[]}`; each pane has `col,row,colSpan,rowSpan,parked`.
Templates = N×M size. When shrinking, panes that no longer fit become `parked` (**they stay alive**, in the
"Background" section). Aligned dividers with a 140 px minimum; double click evens them out. Spans (merging cells) are already
in the model; the UI is missing.

## Claude accounts (done)
Account = a `CLAUDE_CONFIG_DIR` folder. `~/.claude` and `~/.claude-*` are detected and their identity is read from
`.claude.json → oauthAccount` (for `.claude` it lives in `~/.claude.json`). Adding an account creates the folder with
**junctions** to `projects/agents/skills/plugins` of `~/.claude` (no admin needed) and copies `CLAUDE.md`/`settings.json`.
Since `projects` is shared, **a conversation can be continued with another account**: changing a pane's account
relaunches `claude --continue` with the new `CLAUDE_CONFIG_DIR`.
Pending: exact `--resume <sessionId>` instead of `--continue` (needs F1).

## Agents in the sidebar (F1, done)
`agent_scan` (Rust, every 2 s): pane -> PTY pid -> process tree (`sysinfo`) -> `claude.exe` -> `<account>/sessions/<pid>.json`
-> transcript. Returns the state (`busy/idle/waiting/shell`; `new` if the program is running but there is no conversation yet: **the session
is registered when the first message is sent**), title, current tool, context, subagents (`Agent` calls; background ones are
considered active if their `subagents/agent-<id>.jsonl` was touched <25 s ago), tasks (`TodoWrite`, only if Claude uses it) and tokens.
Clicking an agent/subagent focuses its terminal (switches workspace, brings it out of the background). Notifications on going `waiting` and on finishing.
Validated with 8 real live sessions (`cargo test real_claude_link -- --ignored --nocapture`).
- **Tokens per session**: incremental sum (remembers the byte offset read; 44 MB: 0.46 s the first time, 91 µs afterwards), deduplicated by
  `message.id` taking the maximum per field. Matches an independent measurement in Python (927 vs 919 requests, 230.4 vs 229.6 M).
  Subagents are summed separately in a background thread (one session had 16,466 subagent requests: 16.3 M of output versus
  1.5 M for the main thread, 2,360 M read from cache).
- **Prompt cache** (measured on 8 large sessions): all use a **1 h** TTL (5 min: 0). 866 M read vs 21.6 M created. Only 46 of
  3,872 requests arrive after a >60 min gap, but they are ~1/3 of what is created (they rewrite the whole context). A 5-min refresher does not
  help; really refreshing requires sending a message INSIDE the session (the cache depends on the prefix), so it is NOT automated.
  The cache countdown per agent and the cost of rewriting it are shown. Reasoning: 28 % of output (47-55 % in 2 sessions)
  -> pending idea: reasoning effort per terminal (mechanism to be verified: `effortLevel` in settings via `--settings`).
- **Account choice when creating a terminal** (`policy.ts`, tested): manual / round-robin / the one that resets first / the most free.
  Skips accounts without a session or exhausted; if all are, the one that frees up first. Without quota data (until F2) it falls back to round-robin.
- The UI is in **English** (user decision, 2026-11-06); code comments and these documents are in English too (originally written in Spanish, translated 2026-12-06).

## Status as of 2026-11-06 (what is done and what is not)
| Done | How it was verified |
|---|---|
| F0 grid, PTY, hosts, accounts, per-pane account switch | Rust tests (real PTY) and model tests |
| F1 agent tree, tokens per session, cache | 8 real live sessions + demo mode |
| UI in English | svelte-check, grep of strings, screenshot of the real window |
| Settings (6 sections, live changes, themes, import/export) | tests + demo mode in the browser |
| F2 5 h / 7 d usage bars with countdown (statusline wrapper) | end-to-end test with sample payloads; **no real Claude payload** |
| Auto-compact on inactivity (off by default) | tests of the decision + real `GetLastInputInfo`; **no real `/compact`** |
| F4 phase 1: read-only MCP server, per-host permission, audit | 38 tests incl. a real HTTP server and real ConPTY; **no real Claude client** |
| F3 phase 1: secrets in Credential Manager, askpass, key manager | in progress |

**Pending**: MCP phase 2 (`send_input`, `run_command`, `open_ssh`, UI confirmation for `ask`), tunnels, snippets and
broadcast, SFTP, restoring agents with `--resume` on reopen, handover note when switching accounts, reasoning effort per
terminal (`--effort` exists in the CLI), reading Codex sessions, installer, start with Windows, license.

**Known limits**: output of full-screen applications (Claude included) reaches `read_terminal` with repetitions
(ConPTY rewrites the screen); the MCP token is in clear text in the user's data folder; Claude terminals opened
before enabling MCP or usage capture do not carry the parameters until reopened; the statusline wrapper adds ~110 ms.

## Roadmap

- **F0 (done)**: grid, workspaces, PTY, shells, basic host vault, accounts and per-pane switching,
  palette, search, tray. Backend: 5 Rust tests; model: 9 tests; svelte-check clean.
- **F1 — What each agent is doing.** Verified sources:
  - `~/.claude/sessions/<pid>.json`: live registry (`pid, sessionId, cwd, status, name, updatedAt`). It is linked to the
    pane by walking the process tree from the shell pid (or via `ORCHESTRA_TERM_ID`).
  - Transcripts `projects/*/<id>.jsonl`: `tool_use` (which tool and arguments), `message.usage` (tokens),
    `session-owner{accountUuid}` (**attributes each session to its account even though `projects` is shared**), `ai-title`.
  - Codex: `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl` (`task_started/complete`, `function_call`, `token_count`).
  - Claude hooks via our own `--settings` (without touching the global one): `PreToolUse`, `Notification` (asks for permission),
    `Stop`, `SubagentStop` → event files that Orchestra watches; native helper `orchestra-hook.exe` (fast).
  - UI: status badge per pane, timeline side panel, "mission control" view with one card per
    agent, Windows notification on finishing or asking for permission.
- **F2 — Quotas.**
  - Claude: the statusline script receives `rate_limits.five_hour` and `seven_day` (`used_percentage`, `resets_at`).
    A statusline wrapper is injected with `--settings` that forwards the JSON to Orchestra and then runs the
    user's own. No credentials or undocumented endpoints.
  - Codex: `token_count.rate_limits` (`used_percent`, `window_minutes`, `resets_at`, credits, plan) is already in its files.
  - Panel: 5 h / 7 d bars per account with countdown to reset, tokens per account, history, alerts at 80/95 %,
    and "best account now" to switch a pane in one click.
  - **Auto-compact on inactivity (optional, off by default; Settings → Agents).** User's idea: if they are AFK >1 h nobody
    compacts. Compacting BEFORE the cache expires (reads the warm context + writes a summary) is cheaper than rewriting the
    whole context cold on return. Conditions (all of them): agent `idle`, ~50 min without requests, context > threshold (150 k by
    default), user system inactivity (GetLastInputInfo). Types `/compact` once and notifies; the transcript stays on disk.
    Risks: typing into a terminal the user might be using (mitigated by the conditions) and losing detail if they come back
    before 1 h. NOT verified how the subscription counts cache reads vs writes: evaluate with the usage bars (A/B).
    **Status: implemented (off by default); cost A/B missing.** Code: `idle.rs`, `autocompact.ts`, block in Settings → Agents.
- **F3 — Termius+ level SSH vault.** Passwords and passphrases in the Windows Credential Manager
  (`keyring` crate), never in the JSON; key manager (generate, import, copy to server); **tunnels**
  (-L/-R/-D) with status; two-pane **SFTP**; **snippets** with variables and sending to several panes
  (broadcast); automatic reconnection with tmux; import/export (`~/.ssh/config`, encrypted JSON); nested groups.
- **F4 — Connecting the agents to the machines (MCP).** Local MCP server (127.0.0.1 + token) with tools
  `list_hosts`, `list_terminals`, `open_ssh`, `run_command`, `read_terminal`, `send_input`. Per-host permission
  (`agentAccess`: none / read / ask / full, already in the model and the dialog), UI confirmation for `ask`,
  audit log. **Credentials never leave Orchestra**: the agent acts on your session without seeing them.
- **F5**: agents from other sources (Gemini, Qwen, Copilot), watching agents inside remote SSH, web/mobile view
  over Tailscale, themes.

## Projects and shared memory (user's idea, 2026-11-06; big ones: voice-service, BackseatDrivers)
Principle: **do not create a second memory system**; the user already has `CLAUDE.md`, `memory/`, `_estado/` and briefs.
Orchestra adds a *Project* layer that links them, without copying them:
- Project = working folder + saved grid + usual accounts + agents/terminals. Opening it rebuilds everything.
- Project panel: lists and opens its `CLAUDE.md`, `memory/*.md`, `_estado/`; search over them.
- **Handover**: when switching accounts or when an agent is cut off by a limit, it generates a status note (what it was doing, tasks,
  live subagents, files touched) so the next account does not start from scratch.
- Via MCP (F4): read/add project notes with permissions and query what the other agents of the project are doing
  (prevents two agents from stepping on the same files; fits with "few fronts").

## Known risks
- The statusline `rate_limits` only exists on subscription accounts and after the first response of the session: validate
  with a real payload when starting F2 (the strings are in the binary, no payload has been seen).
- 16 terminals on WebGL are at the limit; the 12-context budget and the DOM fallback are implemented but not measured.
- Switching accounts with `--continue` takes the latest conversation in that folder, not necessarily the pane's (F1 fixes it).
