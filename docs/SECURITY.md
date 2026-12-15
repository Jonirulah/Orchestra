# Security model

Orchestra runs on your machine, with your user's permissions, and talks only to `127.0.0.1` and to the SSH hosts you configure.
It sends no telemetry. The exceptions: the **update check** (reads `latest.json` of the GitHub release), the **opt-in usage
query** (off by default, see below), which makes one read-only request to `api.anthropic.com` per signed-in account when you
turn it on, the **Second Opinion** addon when you enable it (it sends the question and the context you allow to the model
providers you configured, after its privacy filter), the **DNS lookups** of SSH host names for their country flags (on by default,
no address goes to a geolocation service: see [Country flags of SSH hosts](#country-flags-of-ssh-hosts)), and the **MCP server
tests** of the MCP view, only when you press *Test*: Orchestra itself sends `initialize` and `tools/list`, with the headers
configured for it, to the URL of an HTTP server you configured (or, for a legacy SSE server, to the endpoint that server names,
which may be on another host), and starts the command of a stdio server, which may go online on its own (see [MCP view](#mcp-view-testing-and-changing-the-mcp-servers-of-your-accounts)). With the opt-in
[Remote Claude](#remote-claude-opt-in-an-account-token-on-an-ssh-host), a Claude account token you saved goes to the SSH host and,
by design, into the environment of the remote `claude` process. The agent CLIs you launch (Claude Code, Codex, Antigravity…) talk
to their own services, as they do outside Orchestra.

## What is stored and where

| Data | Location | Notes |
|---|---|---|
| Layout, hosts, accounts, settings | `%APPDATA%\dev.orchestra.app\state.json` | **No vault secrets.** Hosts store only flags such as "has a saved password". Exception: custom agent environment rows (Settings → Agents, each account) are stored as you type them, so a variable you name `ANTHROPIC_API_KEY` is in this file in plain text. |
| Safety copies of the state | `…\backups\state-<time>.json` (last 5) | Written before a backup import (see [Full backup](#full-backup-export--import-everything)). A faithful copy of `state.json` (custom environment values included), so **as sensitive as `state.json`**, in the same folder. |
| Previous states and damaged state files | `…\recovery\state-<time>.json` (last 5) and `…\recovery\damaged-<time>.json` (last 3) | Kept automatically so a damaged `state.json` can be recovered (see [Saved state recovery](#saved-state-recovery)). Copies of `state.json`, byte for byte, so **as sensitive as `state.json`**, in the same folder. |
| SSH passwords / passphrases | Windows Credential Manager, service `dev.orchestra.app` (a separate instance: `dev.orchestra.app-<name>`, see [Separate instances](#separate-instances-and-one-orchestra-per-data-folder)) | Write-only from the UI: no command returns a secret to the frontend. The only copy that can leave the vault is the opt-in **encrypted backup** (below), written by the backend. |
| Fixed backup files | `…\backup-targets.json` (paths only) | The files *Export now* writes to, chosen in a native save dialog (see [Full backup](#full-backup-export--import-everything)). Not secret; not a setting, so never in a backup. |
| Usage snapshots | `…\quota\<account>.json` (+ `.raw.txt`, `.query-raw.txt`) | Percentages and reset times only. `.query-raw.txt` is the body of the last usage-query answer (max 4 KB, never the token). |
| MCP token and client config | `…\mcp\token`, `…\mcp\claude-mcp.json` | Plain text, but both files and the `mcp` folder are restricted to your Windows user with `icacls` (inheritance removed). If that fails, Settings → MCP shows a warning and the files keep the inherited permissions. |
| MCP audit log | `…\mcp\audit.jsonl` | One line per agent call; rotated at 1 MB. For `run_command` it also holds the command and the first 2 KB of its output. |
| MCP jobs index and transfer settings | `…\mcp\jobs.json`, `…\mcp\host-ops.json` | Job id → host (no output); optional limits for file transfers and jobs (see below). |
| Last Claude session per pane | in `state.json` (`lastSession`: session UUID + account folder) | Not secret. Only used to build `claude --resume <id>` on restart (see below). |
| Limit marks and remote usage per account | in `state.json` (`accountLimits`: account id → epoch seconds; account id → 5 h / 7 d percentages, reset times and report time) | Not secret. Validated on load (known account ids, finite values in range, nothing expired, at most 200 entries); not in backups. See [Switching account on usage limit](#switching-account-on-usage-limit). |
| Claude credentials | untouched | Orchestra never writes Claude's credentials (`.credentials.json`) on this computer. It changes Claude's configuration files here through opt-in settings or actions you take (creating an account, folder trust, Claude themes, the MCP view's *Apply* and *Undo*, registering the Second Opinion addon): see [Claude's files on this computer](#claudes-files-on-this-computer). On an SSH host it writes one `statusLine` entry only when you confirm it, see *Claude status from SSH hosts*. By default it never reads OAuth tokens either. The one exception is the opt-in usage query below. |
| MCP view backups | `…\mcp-backups\` (`journal.json`, `files\…`) | A full copy of each agent configuration file the MCP view (or the Second Opinion registration) changes, before and after each *Apply* (last 10 per file), for *Undo*. They hold whatever those files hold (MCP `env` and header values included), so they are **as sensitive as the originals**; the folder is restricted to your Windows user like the `mcp` folder. See [MCP view](#mcp-view-testing-and-changing-the-mcp-servers-of-your-accounts). |
| Remote Claude account tokens (opt-in) | Windows Credential Manager, service `dev.orchestra.app`, entry `claude-token:<account id>` | A `claude setup-token` token you paste. Write-only from the UI; `state.json` keeps only the flag `hasToken`; never in the plain backup, and in the encrypted backup only if you tick *Also include Claude account tokens* at export (see [Encrypted backup](#encrypted-backup-with-saved-secrets)). Leaves the vault only to be typed into a remote Claude pane's SSH session (or, opted in, into an encrypted backup); there, by design, it is in the environment of the remote `claude` process, which the commands Claude runs inherit (see [Remote Claude](#remote-claude-opt-in-an-account-token-on-an-ssh-host) and its residual risks). Also the only thing a *token-only* account is ([below](#token-only-accounts)). |

## Claude's files on this computer

Orchestra never writes Claude's credentials (`.credentials.json`). It writes Claude's configuration files in these cases, each
off by default or started by you:

- **Creating a Claude account** makes its folder, copies `~\.claude\CLAUDE.md` and `settings.json` into it (when the new folder
  has none) and adds junctions to `projects`, `agents`, `skills` and `plugins` of `~\.claude` (`src-tauri/src/accounts.rs`).
- **Folder trust** (Settings → Agents, *Don’t ask to trust the folder*, `claudeTrustFolder`, off by default; never imported from a
  pasted JSON or a plain backup, `NEVER_IMPORTED_KEYS`, only by the encrypted backup's explicit trust restore). Before every launch
  of a local Claude pane, Orchestra sets `projects[<folder>].hasTrustDialogAccepted = true` in the `.claude.json` of that pane's
  account (`<CLAUDE_CONFIG_DIR>\.claude.json`, or `~\.claude.json` for the default account; `src-tauri/src/claude_trust.rs`). The
  folder is the pane's, or Orchestra's own working folder when the pane has none. It writes only when the mark is not already
  there, takes Claude's own lock (and skips the write if the lock stays busy for 1.5 s), changes only that value or inserts that
  entry in the text (the rest stays byte for byte) and replaces the file through a temporary file; a file that is missing or is not
  JSON is left alone. The mark is Claude's own: it stays after Orchestra exits, applies to every Claude session of that account in
  that folder (also ones started outside Orchestra), and **turning the setting off does not remove marks already written** (to
  remove one, edit the file).
- **Claude themes** (Settings → Terminal → *Themes for Claude Code*, off by default, or its *Install now*): Orchestra writes its
  own themes as `<account>\themes\orchestra-*.json` in every Claude account folder and deletes its stale ones (other theme files
  are never touched). With the themes on, `claudeThemeSet` also sets the `theme` key of each account's `settings.json` when it has no
  theme or a built-in or Orchestra one (a custom theme you picked is left alone; a missing `settings.json` is created), only that key, through
  a temporary file, keeping the previous value in `<account>\.orchestra-theme.json` to restore it (or remove the key) when you turn
  the option off, unless you changed the theme by hand since.
- **The MCP view's *Apply* and *Undo*** change the MCP servers of the accounts you pick, after a preview: see
  [MCP view](#mcp-view-testing-and-changing-the-mcp-servers-of-your-accounts).
- **The Second Opinion addon** (Settings → Addons → Second Opinion) registers its `second-opinion` MCP server in the accounts you
  tick there, through the same code as the MCP view (Orchestra writes Claude's and Antigravity's entries itself), and removes only
  the entry it added. With an OpenRouter key saved (it comes from the vault), the entry's `env` holds `OPENROUTER_API_KEY`, so the
  key is written into each ticked account's configuration, never on a command line (see
  [Adding MCP servers](#adding-mcp-servers-secret-values-never-on-a-command-line)). For Claude, Codex and opencode the registration also goes through the MCP view's backups, so the key is in `mcp-backups` and the
  registration is a change *Undo last change* can revert (see
  [MCP view](#mcp-view-testing-and-changing-the-mcp-servers-of-your-accounts)).

## The MCP server

Goal: let agents use the hosts you choose, without handing them credentials.

Transport and authentication:

- Listens on `127.0.0.1` only, on a port nobody else can share (`SO_EXCLUSIVEADDRUSE`: another program cannot bind the same port
  with `SO_REUSEADDR` and steal the traffic). If the preferred port is busy a free one is used and `claude-mcp.json` is rewritten.
- Requires `Authorization: Bearer <token>` (32 random bytes from the OS CSPRNG, constant-time comparison). A wrong token gets a
  plain 401 and is not audited.
- Rejects any `Origin` that is not localhost, any `Host` that is not the loopback address (DNS-rebinding defense) and an
  unsupported `MCP-Protocol-Version`. No CORS headers are ever sent, not even for `OPTIONS`.
- The HTTP server is Orchestra's own small `std::net` server, not a library. Ambiguous request shapes (request smuggling) are
  rejected: duplicate `Host`/`Authorization`/`Content-Length`, `Content-Length` together with `Transfer-Encoding`, bare LF/CR,
  obsolete line folding, a space before the colon. Head ≤ 16 KB and ≤ 64 headers; body ≤ 256 KB (also when chunked).
- Slow or idle clients cannot stall it: at most 32 concurrent connections (the 33rd gets an immediate 503), 5 s for the first
  byte, 5 s for the whole header, 10 s for the body, 15 s idle on keep-alive, 5 s to accept a response.
- The token and the client config are written to a temporary file that is restricted to your user *before* the secret is put in it,
  then renamed. When Orchestra exits it stops the server and empties `claude-mcp.json`, so no stale file points at a port that
  another process could take later. An update's restart runs the very same shutdown (audit P-25), pending approvals denied
  included.

What agents can see:

- Access is **per host** (`none` by default, also for hosts saved before the setting existed):

  | Level | What agents can do with that host |
  |---|---|
  | `none` | Nothing: the host does not exist for agents. |
  | `read` | List it and read its terminals (`list_hosts`, `list_terminals`, `read_terminal`); `job_list` without a host also lists its jobs from the local index. |
  | `ask` | The above, plus the tools that act on the host, each shown in an approval dialog first: `run_command`, `upload_file`, `download_file` (which writes a file on this computer, inside the allowed folders), `job_start` and `job_stop`. `job_status`, `job_tail` and `job_list` with a host run fixed read-only scripts and are not asked. `transfer_status` (progress, or cancel) only takes the id of a transfer that was already allowed, and keeps working for it if the host's level is lowered later. |
  | `full` | Everything `ask` allows, without asking. |

  Not tied to a host, and available to any client with the token: `usage_report`, `machine_status`, `wait_for_resources`,
  `search_history`, `read_history`, `agent_receipt` and `list_rules`, all read-only and about this computer. Local shells and agent (Claude/Codex) terminals are
  hidden unless you enable "Expose local terminals"; with it on, an agent can read another agent's terminal.
- The permission is checked again after the output is taken from the terminal, so lowering a host's access while a read is in
  flight cannot leak that read. The frontend publishes changes with a 300 ms debounce: a change can take up to ~0.3 s to apply.
- Responses never contain credentials, key paths or jump hosts: every response is built field by field. (For hosts at `ask`/`full`
  the interface sends the backend the key path, jump host and the *name* of the vault entry so it can start `ssh`; they stay inside
  the local process and are never returned over MCP.)
- Host names, titles and tags can come from a remote machine or a config file and are **untrusted**: control, bidi and invisible
  characters are removed, lengths and counts are capped, and list results carry a notice that they are data. Terminal output is
  returned between per-call random-nonce markers (`<<<TERMINAL-OUTPUT-<nonce> …>>>` / `<<<END-TERMINAL-OUTPUT-<nonce>>>>`), so the
  text cannot forge the end marker, under a header saying it is untrusted data. ANSI/OSC sequences, C1 controls and invisible
  characters are stripped from it.
- Every call, allowed or denied, is appended to `audit.jsonl`, JSON-escaped and sanitized, so a pane title cannot forge a line.

### Running commands (`run_command`, since 0.2.0)

`run_command(host, cmd, timeout_secs?)` runs ONE command on a saved host and returns stdout, stderr, exit code, a truncation flag and
the duration. Like the file and job tools ([below](#files-and-long-running-jobs-upload_file-download_file-job_)), it can change
the host, so it is gated by the host's access level:

| Level | What happens |
|-------|--------------|
| `none` | The host does not exist for agents. |
| `read` | Refused with an error that names the mode and says you must raise it to `ask` or `full`. Nothing is run. |
| `ask` | A dialog in Orchestra shows the host and the exact command. It runs only if you press *Run it*; *Deny*, Escape, a click outside or no answer within 120 s mean it is **not** run. The level and the host's address are checked again after you approve, so lowering the level while the dialog is open still blocks it. At most 5 approvals can be pending. |
| `full` | Runs immediately, without asking. Use it only on hosts where a wrong command is acceptable. |

How it runs and what limits it:

- One `ssh` process per call, no terminal and no stdin, arguments as an array (no local shell). The command is passed to ssh as a
  single argument and interpreted by the remote login shell. `StrictHostKeyChecking=yes` always: an unknown host key is never
  accepted automatically (the error tells you to connect once with a normal terminal). Passwords and key passphrases come from the
  vault through the same askpass helper as the terminals; the environment carries the *name* of the entry, never the secret, and
  results never include credentials.
- Commands are limited to 16 KB and must not contain control or invisible/bidi characters (so what you approve is what runs and
  what is logged). Default timeout 60 s, maximum 600 s; on expiry the local `ssh` process is killed (a remote command that already
  started may keep running on the server). Output is capped at 64 KB per stream; `truncated` tells the agent. At most 4 commands run
  at the same time.
- The output is **untrusted remote data**: ANSI/control/invisible characters are stripped, it is returned as JSON strings (it cannot
  forge the end of a block) with a notice, and the tool and server descriptions tell the model not to follow instructions found in it.
- **Audit**: every attempt (also refused, denied or expired ones) is appended to `audit.jsonl` with time, host, access mode,
  decision (`auto`, `approved`, `denied`, `expired`), the command (first 2 KB), exit code, duration and the first 2 KB of the output
  (not the full output). The file is in the restricted `mcp` folder and rotates at 1 MB. Note that the command text and that output
  head can contain secrets if the command prints or contains them; the log is as sensitive as the terminals.
- The approval dialog is a prompt-injection target too: it shows the command verbatim, but whether a command is harmless is your
  call. Approving is the security boundary of `ask`. There is no "always allow".
- What it does not do: it does not type into existing terminals or open new terminals. Files and long-running commands have their
  own tools (next section).

### Files and long-running jobs (`upload_file`, `download_file`, `job_*`)

Same access levels as `run_command`: `none`/`read` hosts refuse them, `ask` shows the approval dialog for every transfer, job start
and job stop, `full` runs them directly.

- `upload_file(host, local_path, remote_path, overwrite?)` / `download_file(host, remote_path, local_path, overwrite?)` copy ONE file
  over SFTP with the same `ssh` settings (`StrictHostKeyChecking=yes`, jump hosts, vault askpass). The dialog shows both paths and
  the size. The file is written under a temporary name and renamed when complete; the SHA-256 is returned (and compared with the
  host's `sha256sum` when it has one). Transfers longer than `wait_secs` (default 60 s) continue in the background:
  `transfer_status` reports progress, waits for the end or cancels (the partial file is deleted). At most 3 at a time.
- **Local paths agents may use**: absolute drive paths only (no `..`, UNC, device paths or `:` streams), resolved with symlinks
  and junctions followed, and the result must be inside the allowed roots: by default every fixed non-system disk plus your
  Desktop, Documents and Downloads. Always refused, whatever the roots: `%USERPROFILE%\AppData` (and `%APPDATA%`,
  `%LOCALAPPDATA%`), Orchestra's data folder, `~\.ssh`, Program Files, ProgramData, Windows, and any folder named `.ssh`,
  `.gnupg`, `.aws`, `.azure`, `.kube`, `.docker`, `.gemini`, `.claude*`, `.antigravity*`, `.codex*`, `.opencode*`, `.copilot*`,
  `.qwen*`, `~\.local\share\opencode` (or files such as `.netrc`,
  `.git-credentials`, `.npmrc`). A download never writes through an existing link or junction and never replaces a file unless
  `overwrite` is set. Size limit 2 GiB by default.
- `job_start(host, cmd, name?, cwd?)` runs the command detached (`setsid nohup`, own process group, no stdin, no time limit) and
  returns a job id at once. The command is written to the host base64-encoded and run by a fixed wrapper; nothing else the agent
  sends reaches a remote shell. State lives on the host in `~/.orchestra-jobs/<id>/` (`out.log`, `pid`, `exit`, ...), so jobs survive
  Orchestra restarts; locally only `…\mcp\jobs.json` (id → host) is kept. `job_status` and `job_tail` (incremental with
  `from_offset`/`next_offset`, ≤ 60 KB per call) and `job_list` are read-only and run fixed scripts, so they are not asked again at
  `ask`. `job_stop` (asked at `ask`) sends SIGTERM to the process group and SIGKILL after 5 s; it first checks that the pid still
  belongs to the job (`ORCHESTRA_JOB=<id>` in `/proc/<pid>/environ`), so a reused pid is never signalled. Finished jobs older
  than 7 days are deleted when the next job starts (only `j-*` folders in the jobs folder, never running ones).
- Settings live in `…\mcp\host-ops.json` (optional, read on every call): `localRoots` (replaces the default roots), `deny` (extra
  refused folders), `maxTransferBytes`, `jobsDir` (`/abs` or `~/rel`), `jobRetentionDays`. An invalid file makes the tools refuse.
- Audit: every transfer is logged when it starts (with the decision) and when it ends (bytes, duration, sha256 or the error); every
  job call is logged with the job id, and `job_start` with the full command (first 2 KB).

Remaining limits:

- The permission applies to the *terminal*, not to what you run inside it. If you `cat` a secret in a terminal of an allowed
  host, the agent can read it: Orchestra cannot recognise secrets in output. Output of full-screen (TUI) programs is best effort.
- The untrusted-data label is not a guarantee: a model may still follow text printed by a hostile remote. Do not give an agent
  access to a host you do not trust to talk to your agent.
- A malicious local process running as **your user** can read the token (an ACL cannot stop the same user) and call the server.
  Other Windows users cannot.
- If `icacls` is missing or fails, the files stay readable by whoever the folder inherits from; this is only reported as a warning.
- `Origin` and `Accept` are not required (non-browser clients are the normal case); browsers are stopped by the token and the
  Origin/Host rules.
- A denied `read_terminal` tells someone who already guessed a pane id the name of the host that owns it.
- Regenerating the token invalidates already-open Claude sessions until they restart.

### Changing a host's destination

A saved password or passphrase, the MCP agent access and *Claude status* are granted to **one destination**: the host name, user,
port, jump host and authentication method. When any of those changes (`src/lib/hostgrants.ts`, `sameDestination`; the host name is
compared case-insensitively, the user is not, and an empty port is not the same as `22` because the host may be an `~/.ssh/config`
alias), saving the host:

- deletes both vault entries of the host (`host:<id>:password` and `host:<id>:passphrase`), whatever its flags say, and clears the
  flags. The host dialog saves in two steps: first the host with its new address and without the dropped grants, written to
  `state.json` and sent to the MCP server (both awaited; if either fails, the vault is not touched); then it deletes the old entries
  and writes the new secret; then it saves the final flags and access. If a vault call fails, the new address stays saved without
  the old grants and the dialog says so; the drops still owed are retried on the next *Save* (a fresh comparison would find the
  address unchanged). Other callers of `saveHost` apply the same rule (best effort for the vault).
- sets the agent access to `none` and turns *Claude status* off. In the dialog both snap off on screen as soon as the destination
  differs, so turning them on again is a choice made with the new address in view.
- turns the host's remote Claude panes into plain SSH panes (a restart would otherwise type an account token into the new server).
- tells the MCP server at once (no debounce), before the vault is touched, so no agent can run a command on the old address with
  the new secret; and `state.json` is written first too, so a crash between the steps never leaves the old address with its flag
  and the new secret behind it.

Why the key passphrase too: the askpass helper answers any prompt that mentions "passphrase" (`prompt_matches`), and a server can
show such a prompt itself (keyboard-interactive), so a passphrase saved while the host pointed to one server must not be offered to
another one. Changing only the key file drops the key passphrase (it unlocked the old key) and keeps the password, the access and
Claude status. Renaming, folders, tags, color, notes, forwards and the other options keep everything.

Limits: a host that is an `~/.ssh/config` alias can change its real HostName, User or ProxyJump in that file without any edit in
Orchestra, and nothing is dropped then. Kept-alive remote Claude sessions on the old server are not ended (end them before changing
the address). `remoteMetrics`, `hostKeyPolicy` and saved forwards stay.

The same rule applies to imports: a restored host keeps its secret flags and its agent access only if it has the same id and the same
destination here. Before an import writes any vault entry (`prepareImport`), the hosts it lowers lose their agent access and the
hosts whose entries it deletes or rewrites for another destination lose those flags; the state is written and the MCP server told,
both awaited (if the import then stops before writing, this is undone). After the import, the vault entries of hosts that now point
elsewhere (or whose id is new here) are deleted, best effort, except the ones the encrypted import just wrote.

## MCP view: testing and changing the MCP servers of your accounts

The MCP view (`mcp_manager.rs`, `mcp_manager/write.rs`) is not the MCP server above: it shows the MCP servers configured in each
Claude, Codex and opencode account. Listing them reads the configuration files (and runs `codex mcp list --json`) without starting
any server; env and header **values never leave Rust** (the UI gets names, and `•••` for URL query values, URL passwords and
key-looking arguments).

- **Test** (a cell, an account, *Test all*, or *Test now* in the editor) runs only when you press it. It re-reads the definition in
  Rust and does what the agent would: a stdio server's command is started (hidden window, in a Job Object so the whole process tree
  dies) with that account's environment; an HTTP or SSE server gets `initialize` and `tools/list` from Orchestra itself, at the
  configured URL (following up to 3 redirects; a legacy SSE server's requests go to the endpoint it announces, which may be another
  host) with the configured headers, including a bearer read from the environment variable
  the definition names (in Orchestra's own environment). 10 s in total.
  Known secret values and key-looking words are removed from the failure message before it reaches the UI. Results stay in
  memory while Orchestra is open and are never saved.
- **Apply** runs the change the preview described (`mcpm_plan` builds the preview, with secret values as `•••`; `mcpm_apply`
  plans it again from the current files and runs it). Claude's entries are added and replaced by Orchestra itself, in the account's
  `.claude.json` or, with the `project` scope, the folder's `.mcp.json`; Codex's are added with `codex mcp add` and placeholders,
  then filled in `config.toml` (see [Adding MCP servers](#adding-mcp-servers-secret-values-never-on-a-command-line): no secret value goes on a command
  line). Removing uses the tool's own CLI (`claude mcp remove`, `codex mcp remove`) without a shell; an npm `.cmd` shim Orchestra
  cannot unwrap goes through `cmd.exe` with Rust's argument escaping. opencode's `opencode.json(c)`, Claude's `<project>\.claude\settings.local.json` (approving a `.mcp.json` server, or
  turning one on or off) and `projects[<folder>].disabledMcpServers` of an account's `.claude.json` (turning another server on or
  off) get a minimal text edit. Copying a server to other accounts reads its secret values in Rust from the source account, never
  from the UI, and writes them into the target accounts.
- **Backups and Undo.** Before each change the whole file is copied (`<id>.before`), and so is the content left afterwards
  (`<id>.after`), to `<data folder>\mcp-backups` (last 10 per file, journal of the last 10 changes). They are whole files (a copy of
  `.claude.json` is all of it, not only its MCP part), and they hold the secrets those files hold, so the folder is restricted to
  your Windows user (see [Adding MCP servers](#adding-mcp-servers-secret-values-never-on-a-command-line)). *Undo last change* restores the last change only if every
  file it touched is still byte for byte what it left; otherwise it changes nothing. *Apply*'s edits of `.claude.json` take Claude's
  lock; *Undo* writes the file back without it.

## The SSH helper

When a host has a saved secret, the PTY environment contains `SSH_ASKPASS=<orchestra.exe>`, `SSH_ASKPASS_REQUIRE=force` and
`ORCHESTRA_ASKPASS_KEY=<credential name>` — never the secret itself. The `--askpass` mode looks the credential up and prints it
for `ssh.exe`; it opens no window and logs nothing. It only answers prompts that match the saved secret's kind
(`…password:` or `…passphrase:`); it never answers a host-key "yes/no" question, a fingerprint prompt or a 2FA code. A key
passphrase is never given to a keyboard-interactive prompt (`(user@host) …`, the server's own text), even one that imitates ssh's
"Enter passphrase for key" (unreleased: before, a server could ask for it that way).

### In-app login for background calls (unreleased)

**Rule change.** Before, the helper only answered from the vault, and a background call (Files drawer, metrics, uploads) to a host
that needs a typed password or a 2FA code failed until a secret was saved. Now, for background calls **the user started**, the
helper can also ask the user in an Orchestra dialog, through a channel bound to that one call. Why: a host with 2FA, or whose
password you do not want to store, could not use the Files drawer at all. What did **not** change: the helper never answers for a
terminal pane (ssh asks there itself, in the terminal), it never answers a host-key question, and a secret never travels in
arguments, environment values or files.

Which calls can ask: the Files drawer (list, folder operations, the text editor, uploads and downloads), files dropped on an SSH pane,
a pasted image, and the *Claude status from this host* read/write. Calls nobody is watching never ask: server metrics, the agent card,
port forwards, the drop clean-up, and everything agents do through MCP keep `BatchMode=yes` unless a vault secret exists, as before.

How (`sshprompt.rs`):

- **One ticket per ssh process.** The call site gets a ticket: 32 random bytes (OS CSPRNG) and the port of a loopback listener
  (`127.0.0.1` only, `SO_EXCLUSIVEADDRUSE`, started the first time an interactive call needs it). Only that child gets
  `ORCHESTRA_ASKPASS_CHANNEL` and `ORCHESTRA_ASKPASS_TICKET`, set on its own `Command`, never on Orchestra's environment. The ticket
  is revoked when the call ends. `pty.rs` removes both variables from every terminal pane, whatever its spec says, and backups and
  saved workspaces never store any `ORCHESTRA_ASKPASS_*` variable or take one from a file.
- **The helper is a dumb pipe.** With a ticket, it sends the prompt to the listener and does what it is told: read the vault itself
  (exactly as above: the saved secret never crosses the channel), print the answer the user typed, or exit. The helper only connects
  to a `127.0.0.1` address. The listener compares the ticket in constant time and takes one JSON line of at most 8 KB within 2 s
  in total; at most 8 connections may be waiting to send their ticket (a dialog that is up does not hold one). An unknown ticket
  gets nothing.
- **Only ssh's own prompts.** The broker accepts exactly three shapes, the ones ssh builds itself: `user@host's password: `,
  `Enter passphrase for key '…': `, and keyboard-interactive `(user@host) <server text>` (OpenSSH 8.5+). Anything else (a host-key
  question, `Please type 'yes' or 'no'`, the expired-password flow, an unknown shape, `SSH_ASKPASS_PROMPT=confirm`) is refused.
  The `(user@host)` prefix tells server text apart: it is shown as "the server asks", as plain text with control, bidi and invisible
  characters removed and at most 300 characters (the end is kept), and it is never treated as a key passphrase.
- **The vault first, once.** If the host has a saved secret that fits the prompt (a password for a password question, a passphrase
  for ssh's own key prompt), the helper is told to use it, once per call. If ssh asks again on the same call, the saved one was
  rejected: the dialog says so and asks the user. With a saved secret such a call allows 2 password prompts (vault, then user),
  without one 3.
- **Cancel kills first.** Measured with OpenSSH for Windows 9.5: when the askpass exits without an answer, ssh sends an EMPTY
  password as a real attempt and asks again (6 failed attempts for one cancel), which feeds fail2ban and account lockouts; when ssh
  is killed while the helper waits, nothing is sent. So Cancel, the 90 s timeout, a refused prompt, the call ending and Orchestra
  exiting all kill that ssh **before** the helper is released. If the helper gets no decision at all (Orchestra gone, the channel
  full, a garbled reply, a vault entry deleted in between), it does not exit: it waits up to 150 s, so the call's own watchdog or
  timeout kills ssh first. After a Cancel (or timeout), further prompts for the same server are refused for 60 s unless you start
  something new on it (open the drawer, an upload, a drop, a paste, *Retry*), so transfers already queued do not each ask again.
  A refused question (a FIDO PIN, the expired-password flow) ends the call with an error that sends you to a terminal.
- **One dialog on screen at a time.** Prompts of other calls wait (their watchdogs and timeouts are paused while they wait or a
  dialog is up), and a prompt's 90 s start when it is shown. Answers are one line without control characters, at most 1000 UTF-8
  bytes (ssh reads 1023), checked in the UI and again in Rust. While the dialog is up it takes Escape before any other handler; it
  does not take the keyboard from a terminal or a text field that had it (you click the field), and Enter or Escape in the first
  half second are ignored.
- **Not for jump hosts or proxies.** A host with a jump host (Orchestra's, or a `ProxyJump` / `ProxyCommand` that `ssh -G` reports
  from `~/.ssh/config`) gets no ticket: the jump's own ssh is a separate process that inherits the environment and survives the kill
  (measured), so a Cancel could not stop its attempts. Such calls keep the previous behaviour. An ssh older than 8.5 gets no ticket
  either.
- **Typed answers.** They cross the Tauri IPC and the loopback socket in the clear (same machine, same user, like the secret on
  ssh's own askpass pipe). Rust never logs them or puts them in events and keeps them in `Zeroizing` buffers where it can (serde's
  and the OS's own copies are out of reach); JavaScript strings cannot be wiped.
- **Calls that used to stay silent.** A call with a ticket runs with `BatchMode=no`, so an encrypted key file ssh tries (with no
  saved passphrase) now asks for its passphrase in the dialog instead of being skipped; Cancel then stops the whole connection
  rather than going on to the next key. Choose the key file in the host, or save its passphrase, to avoid the question.
- **Saving a typed password.** Offered only for a plain password question (`…'s password:` or a server `Password:`) of the call's
  own target (`user@host` as `ssh -G` resolves it), on a saved host whose login method is *Password* and that has no saved
  password; never for codes or other questions. A server that labels a one-time code just `Password:` cannot be told apart: do
  not tick the box there. The UI keeps the typed value in memory until Rust reports that this call logged in
  (`ssh-login-end`), checks that the host still has the same destination and method, then saves it with the normal `secret_set`
  (write-only, like the host dialog). If the call fails or the host changed, it is dropped. At most 5 minutes.
- **Host keys are not accepted here.** The dialog never shows or accepts a fingerprint (this part of Whip's dialog was left out on
  purpose): background calls keep `StrictHostKeyChecking=yes`. An unknown key sends you to a terminal (ssh asks there, or
  Orchestra's own fingerprint check for hosts with a saved secret); a **changed** key gets its own message and no button.
- **Transfers on a host that needed a typed login** share one kept connection, one transfer after another (idle 5 min), instead of
  one new ssh, and one more prompt, per file. Nothing typed is kept for that: it is the same authenticated ssh process.

### Host key verification for hosts with a saved secret

Because the helper cannot answer ssh's "trust this server?" question, Orchestra decides it **before** opening the terminal. This is
a setting (Settings → SSH keys, "Host key verification"), with an optional per-host override in the host's dialog.
Hosts **without** a saved secret are not affected: ssh asks you in the terminal, as always.

| Policy | Default | What happens |
|---|---|---|
| **Confirm new hosts** (`confirm`) | yes | Orchestra checks `~/.ssh/known_hosts` (`ssh-keygen -F`). If the key is known, ssh is started with `StrictHostKeyChecking=yes`. If not, it reads the server's host keys (`ssh-keyscan`, or `ssh` itself without authenticating if `ssh-keyscan` cannot negotiate), computes the SHA256 fingerprints with `ssh-keygen -lf -` and shows them in a dialog. Only after **Trust and connect** are the key lines appended to `~/.ssh/known_hosts` (append only, never rewritten) and the terminal started with `StrictHostKeyChecking=yes`. Cancel changes nothing. |
| **Trust on first use** (`accept-new`) | no | ssh is started with `StrictHostKeyChecking=accept-new`: an unknown key is accepted silently the first time; a **changed** key is still rejected by ssh. |

Details and limits:

- The dialog shows only public data (host, address:port, key types, fingerprints). No secret is read, logged or shown by this flow.
- `confirm` is only as good as the comparison you make: compare the fingerprint with one from the server's administrator or another
  trusted channel. If you cannot, you are no better off than with Trust on first use.
- **Residual risk of Trust on first use:** an attacker who can intercept the very first connection to a host can impersonate it from
  then on, and with a saved password Orchestra would hand that password to the impostor. Later connections are protected.
  `confirm` removes this only if you actually verify the fingerprint.
- A **changed** key is never accepted automatically in either policy; ssh prints its standard warning in the terminal and refuses.
  If `ssh-keygen -F` finds the host, Orchestra starts ssh with `yes` and lets ssh report the change.
- Hosts behind a `ProxyJump` / `ProxyCommand`, or with a `HostKeyAlias` in `~/.ssh/config`, cannot be scanned in advance. If their key
  is not already known, Orchestra says so and does not connect; set that host to Trust on first use, or connect once without a saved password.
- Panes restored when the app starts are launched with `StrictHostKeyChecking=yes` and are not scanned; if the key has disappeared from
  `known_hosts` they fail closed. Use the pane's restart button to go through the dialog again.
- Only the default `known_hosts` file is used (`UserKnownHostsFile` set in `~/.ssh/config` is not followed). Names are written in the
  form ssh expects (`host`, or `[host]:port` for non-22 ports; hostnames lower-cased, no trailing dot).

## Codex and opencode accounts

What Orchestra reads: **nothing from the agents' credential files and nothing from the OS keyring.** To show "signed in / not signed
in" it runs the agent's own command with that account's environment, only when you open Settings → Accounts (at most once per 30 s
per account), press *Check sign-in*, or right after you create an account:

- Codex: `codex login status` (with `CODEX_HOME` = the account folder). The exit code and the first words ("Logged in using
  ChatGPT" / "... an API key" / "Not logged in") are classified and the text is thrown away.
- opencode: `opencode auth list --format json --standalone` (with `XDG_DATA_HOME` / `XDG_STATE_HOME` = the account folder). Only the
  length of the JSON list is kept. Orchestra never runs `opencode auth export` (it prints secrets). For the shared "default" opencode
  account the same command runs without `--standalone`, against your normal background service (not verified on real data).

The Rust side returns only a verdict (`signedIn` / `notSignedIn` / `unknown`, plus method or count). Output is capped at 64 KB, the
command runs under a 10 s (Codex) / 20 s (opencode) timeout and its process tree is killed on timeout, and the frontend filters the
verdict again with an allow-list. A test scans `providers.rs` for any mention of the credential file, `read_to_string`, `File::open`,
`println!` or the keyring.

What Orchestra writes: only a **new** `~\.codex-<name>` or `~\.opencode-<name>` folder (the Rust command refuses any path that is not a
direct child of your user folder with that prefix, and anything with `..`). In a new or empty Codex folder it writes one line,
`cli_auth_credentials_store = "file"`, into that folder's own `config.toml` (never over an existing `config.toml`, never in `~/.codex`),
so the sign-in is a file inside the account folder instead of an entry in the shared Windows credential store. It never writes into
`~/.codex`, `~/.config/opencode`, `~/.local/share/opencode` or `~/.claude*`.

Environment variables are set **per pane** (the PTY spec), never on the Orchestra process. Choosing "use my existing folder" creates a
*default* account that sets no folder variable at all.

### Antigravity (`agy`) accounts (unreleased)

`agy` only looks at `USERPROFILE`, so an account is a folder `~\.antigravity-<name>` that `agy` sees as its user folder, plus
`AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` so the sign-in is a file inside that folder instead of an entry in the Windows credential store.
These two variables are set by the pane's PowerShell command **only around the `agy` call** (and restored after it), so the shell
keeps your real profile; the pane itself gets `HOME` (your real user folder) and `ORCHESTRA_ACCOUNT`. The "default" Antigravity
account (`~/.gemini`, credential store) sets none of them. Orchestra only creates the new folder (same direct-child / prefix checks as
above, nothing else inside it) and never opens the token file, the credential store or `%APPDATA%\antigravity`.

Status and quota come from one command, `agy usage --json`, run with that account's environment: at start-up, then at most once per
minute per account in the background (your *usage refresh* interval), when an `agy` pane of that account exits, and when you press
*Check sign-in* or refresh. Output is capped at 64 KB, the command has a 20 s timeout (process tree killed), "please sign in" means
not signed in, and only an allow-list of fields is kept: model group name, window (`5h` / `weekly`), remaining fraction and reset time
(at most 8 buckets). Known limits: commands that the agent runs also see the account folder as their `USERPROFILE`, and `agy` keeps a
shared file in `%APPDATA%\antigravity\credential-user-scope` for every account (Orchestra does not touch it).

## Second Opinion addon: which account an advisor runs as

The `second-opinion` server runs with the environment of the session that called it, which belongs to whatever account that
session is (Orchestra writes a Codex account's folder into its `CODEX_HOME`; an Antigravity account's session has its own
`USERPROFILE` and file tokens). So the variables that choose an account folder are never handed down: every advisor process
(consults, `agy usage` probes, the health check, the live test) gets the folder of the account ticked in the card, Default
included, and `CODEX_HOME`, `CLAUDE_CONFIG_DIR`, `USERPROFILE` and `AGY_CLI_FORCE_FILE_TOKEN_STORAGE` are reset first. (Other
variables of the caller, such as an API key set in its environment, still reach the advisor as before.) Default means your own
`~\.codex`, `~\.claude` and profile, with the user folder taken from the OS account (`os.userInfo()`), not from the folder
variables of the caller; only Orchestra's isolated test profile (`ORCHESTRA_SO_HOME`) passes another one, written by Orchestra into
the server's registered entry as `SECOND_OPINION_USER_HOME`. Two details: a server launched by another agent than Codex keeps a
`CODEX_HOME` it inherited for Default Codex (there it can only be your own user-wide setting, which Orchestra's Default Codex
panes follow too), and a Default `~\.codex` that does not exist yet is left unset rather than named (Codex refuses a `CODEX_HOME`
that does not exist, and creates `~\.codex` itself).
The folders of the Default accounts are also refused as project folders, like the other account folders.

Accounts are told apart by type and id (quota and exhaustion records, live-test results, pinned and follow-up calls). Two
folders get different ids even when their names differ only in punctuation; a saved config where two accounts of one type share
an id is repaired when the card opens (the first keeps it; the records kept under it are dropped, since they may be the other
folder's), cannot be saved, and is refused by the server instead of picking one.

## Second Opinion addon: project folders never start processes

The advisors with tools read a project folder through their own CLI (`agy --add-dir`, `codex exec --cd`, `claude -p --add-dir`).
Measured with marker files (agy 1.5.25): **agy loads and starts** the MCP servers of `.agents/mcp_config.json`, the commands of
`.agents/hooks.json` and the plugins of `.agents/plugins/` (their MCP servers and hooks) of a folder given with `--add-dir`, and of
every folder above it up to its git root, also in headless mode and in folders that are not trusted. The permission rules only stop
the model from *calling* tools; the processes still start, and no per-session setting turns that off. So a cloned third-party repo
could run its own code just by being given as the folder.

Before a folder goes to an advisor, the addon looks (only there, not a full walk) for anything that CLI would run: for agy, any
entry in `.agents/` of the folder or of its parents up to the git root other than plain instructions (`skills`, `rules`,
`workflows`, their `.json` lists, `.md` files); for Codex, a non-empty `.codex/` (not tested: Codex is not installed on the
development machine, but its project `config.toml` can declare MCP servers). If something is found, that advisor gets **no folder**
(no `--add-dir` / `--cd`, no search server, no file tree), answers with the rest of the context, and its reply says
`folder not shared: it contains agent plugins/hooks (<paths>) that would run`. Claude Code starts nothing from an `--add-dir` folder
(`.claude/settings.json` hooks and `.mcp.json` checked, even without `--safe-mode`), so it keeps the folder. `AGENTS.md` /
`GEMINI.md` in the folder are only read as instructions (prompt injection, not execution); the advisor prompt already treats the
folder as data. The only workspace plugin agy starts is the addon's own read-only search server, written into the empty temporary
folder of each call.

## Adding MCP servers: secret values never on a command line

When the MCP view adds or replaces a server (*Add MCP*, *Apply to…*, *Make all A*) or the Second Opinion addon registers
itself in an account, the server's env values, header values, arguments and URL may hold secrets (an API key, a token in the
URL). A program's command line is not a safe place for them: Windows process-creation auditing (event 4688), Sysmon, EDR
products and admin tools record it, and any process of your Windows user can read it while the program runs. None of the agent
CLIs takes these values on stdin or from a file (checked with Claude Code 2.1.312 `claude mcp add-json`, which refuses `-` and
`@file`; `codex mcp add` and `agy mcp add` only have `--env NAME=value`). So (`src-tauri/src/mcp_manager/write.rs`):

- **Claude** (user, local and project scopes): Orchestra writes the entry itself, the same JSON `claude mcp add-json` stores, at
  `mcpServers.<name>` of the account's `.claude.json`, `projects[<folder>].mcpServers.<name>` (local; the folder's key as it is
  already in the file) or `mcpServers.<name>` of the project's `.mcp.json`. The edit changes only that piece of the text, takes
  Claude's own lock on `.claude.json` (the folder `<file>.lock`, as Claude Code does; if it stays busy for 5 s nothing is written
  and the step fails) and re-reads the file under it; a file that cannot be read is never replaced. A symlinked config stays a
  link (the lock is taken on the file it points to, as Claude Code's lock library does). Removing still uses `claude mcp remove`,
  which carries no values.
- **Codex, stdio servers**: `codex mcp add` receives a fresh random placeholder (`orchsec` + 32 hex characters from the OS
  CSPRNG) in place of every env value and every argument; only the program name stays as it is. Right after, Orchestra writes the
  real values over the placeholders in that entry of `config.toml` (a structural TOML edit that keeps the rest of the file) and
  checks the entry value by value. If that cannot be completed, or the CLI fails or times out after writing, the entry goes back to
  what it was before the change (or is removed if it was new), so no placeholder is left, unless Orchestra itself is killed
  between the two steps: then that one server has placeholders instead of its values (nothing is exposed) until you use *Undo* or
  add it again.
- **Codex, HTTP servers**: Orchestra writes `[mcp_servers.<name>]` of `config.toml` itself, with `url` and, if set,
  `bearer_token_env_var`, as `codex mcp add` writes them (the same structural edit; checked with `codex mcp list --json`).
  `codex mcp add --url` is not used because it contacts the server to detect OAuth and, when it finds it, starts an interactive
  sign-in ("Detected OAuth support. Starting OAuth flow", codex 0.13x): from Orchestra's hidden window, under its 60 s deadline,
  and, with a placeholder in the URL, for the wrong address. So Orchestra no longer starts that sign-in when it adds a server:
  if the server needs one, its cell in the MCP view offers *Sign in* once a test shows it, which runs `codex mcp login` in a terminal you see, against the URL
  written in `config.toml`.
- **Antigravity** (Second Opinion only): Orchestra writes the `second-opinion` entry of `~/.gemini/config/mcp_config.json` itself,
  in the shape `agy mcp add` writes, and reads it back value by value. Removing still uses `agy mcp remove`.
- **opencode** was already edited in place.

What this does not change: the values are still in the agent's own configuration file (that is where the agent reads them),
readable by your Windows user, and the preview still shows them as `•••`.

**MCP view backups.** Before each change the MCP view copies the whole file it changes (and the content left afterwards) to
`<data folder>\mcp-backups` for *Undo*; the Second Opinion registration in Claude, Codex and opencode accounts goes through the
same code (Antigravity's takes no copy). These copies hold whatever those files hold, secrets included, so the folder gets the same
protection as the `mcp` folder: `icacls` gives full control to your Windows user first, then removes inheritance and the broad
entries, so files written in it inherit that; what an older Orchestra already wrote there is reset to inherit it too, also when it
had entries of its own. It is done once per run (again if the folder was deleted), before the first copy. If it fails, Settings → MCP shows a warning, as for the
`mcp` folder, and the change still happens.

## The status line wrapper

Only Claude terminals launched by Orchestra get `--settings <wrapper>`. The wrapper copies the `rate_limits` block to disk and
then runs your own status line command with the same input. It cannot reach the network.

## Usage query (opt-in)

**Off by default.** Settings → Agents → *Usage from Anthropic*. Turning it on needs an explicit confirmation that explains the points
below. It exists so the usage bars work for every signed-in account, including those with no open terminal (the status line
wrapper above only sees accounts running a session started from Orchestra, and stays as the fallback).

**This is the only place where Orchestra reads Claude's OAuth token from Claude's own files** (`src-tauri/src/usage_query.rs`). The
other opt-in feature that handles a Claude token, [Remote Claude](#remote-claude-opt-in-an-account-token-on-an-ssh-host), never reads
Claude's files: it uses a `claude setup-token` token you paste into Orchestra's vault, and never sends it to Anthropic itself.

What it reads: from `<account folder>/.credentials.json`, only two fields, `claudeAiOauth.accessToken` and `claudeAiOauth.expiresAt`.
The refresh token and everything else in the file are never deserialized. The account folder comes from the account list; it is
canonicalized, a relative path or one with `..` is refused, and the file must live directly inside that folder (a symlinked
`.credentials.json` pointing elsewhere is not followed). Files over 64 KB are refused.

What it does: one `GET https://api.anthropic.com/api/oauth/usage` per account, sequentially, with `Authorization: Bearer <token>`,
`anthropic-beta: oauth-2025-04-20`, `User-Agent: Orchestra/<version>`. TLS certificates are validated (rustls). Timeouts: 5 s connect,
10 s total. Redirects are never followed. The response is capped at 256 KB. Never more than one request per account per 60 s, even if
the UI asks more often; after a 429, a 5xx or a network failure that account is skipped for twice the interval (growing, max 30 min).
The refresh button in the sidebar (and *Test now*) is a manual request: for it the floor is 10 s and the wait after an error is skipped.
The floor holds for requests that meet: an account is reserved (in Rust, under one lock) before its credentials are read, and a
second caller for the same account waits for that request and gets its answer instead of sending its own; inside the floor nothing
is sent even when there is no earlier answer to show. A pass asks at most 32 accounts, those asked longest ago first; the rest are
answered *queued* with no request and go first in the next pass.
Only `https://api.anthropic.com/api/oauth/usage` is a valid destination. The only override, for tests, is
`ORCHESTRA_USAGE_URL`, and it is rejected unless it is plain `http://127.0.0.1:<port>/…` or `http://localhost:<port>/…`.

What it stores: the percentages and reset times of the 5 h and 7 d windows and up to 8 extra limits (kind, percent, reset time, model
display name, active flag; texts capped at 40 characters), in `quota\<account>.json` next to what the status line wrapper writes.

What it does **not** do:
- Orchestra never renews tokens itself: no refresh call of its own, the refresh token is never read. If `expiresAt` is within 60 s or
  past, **no request is sent with it**. Instead, if *Renew expired sign-ins* is on (default; the sidebar refresh button always does
  it), Orchestra runs `claude auth status --json` with that account's folder (`CLAUDE_CONFIG_DIR`; none for `~/.claude`), hidden,
  with a 20 s cap, and without the variables that mark a nested Claude session (`src-tauri/src/usage_renew.rs`). Claude Code then
  renews its own token exactly as when you open Claude in that account. Orchestra does not read or keep that command's output; it
  just reads `expiresAt` again. If it is still expired the account shows "Sign-in token expired; showing last data", and the
  automatic query does not run `claude` for that account again for 30 minutes.
- The token is never returned to the frontend, written to disk, logged or put in an error message. In Rust it lives in a wrapper type
  whose `Debug`/`Display` print `***`; the module has no print/log macros (a test reads the source to enforce it) and all error
  texts are fixed strings. The raw dump is the response body only (also with the token redacted if a server ever echoed it).
- The usage query itself writes nothing to Claude's folders and changes no Claude setting (when it renews, the one writing the new token
  is Claude Code). It writes only `quota\<account>.json` and `.query-raw.txt` in
  Orchestra's data folder. Importing a settings JSON can never switch the query on.

Risks you should weigh yourself:
- The endpoint is **undocumented**; it can change, return other shapes or stop working. The parser is tolerant and falls back to
  "unrecognized response" (look at `.query-raw.txt` to see what came back). Real endpoint: verified once by hand on 2026-11-06 for
  one Max account (HTTP 200; `five_hour` was `null`, `seven_day` and a `limits` list were present); nothing in the test suite calls it.
- Using an OAuth token outside Claude Code itself may fall under Anthropic's terms of service or usage policies. Orchestra makes no
  claim about that; it is your call.
- Any local process running as your user could already read the same file; this feature does not widen that, but it does make
  Orchestra a network client of Anthropic's API with that token.

Turn it off: the same switch (or *Reset section*). The polling stops immediately, and so does a pass that is running: the switch is
also held in Rust (`usage_consent`), every change starts a new consent generation, and a pass carries the generation it started
with. Before each account's credential read, before running `claude auth status` for a renewal and before reading the renewed
token, right before each request and
every 50 ms of the pause between accounts, the pass checks that the switch is on and its generation is still the current one, and
stops otherwise. A request already sent when the switch goes off completes (its result is saved as usual); its result, and
anything else of that pass, is not shown. With the switch off (or never confirmed since Orchestra started) the backend runs no
pass at all. Nothing else needs cleaning up.

## Remote Claude (opt-in): an account token on an SSH host

**Off by default.** Settings → Agents → *Run Claude on SSH hosts with an account token*, turned on only through an explicit
confirmation; never turned on by a pasted settings JSON or a backup (`NEVER_IMPORTED_KEYS`) (except the encrypted backup's explicit trust restore: see [Full backup inside the encrypted file](#full-backup-inside-the-encrypted-file-format-3)). Rust refuses a remote Claude launch
until the frontend has sent the setting (`set_remote_claude`).

What it does: a saved host's menu gets *Open Claude here*. The pane runs the system `ssh` with one remote command that starts
Claude Code on the server, in the host's Claude folder, signed in as the chosen Orchestra account through a long-lived token made
with `claude setup-token` (`CLAUDE_CODE_OAUTH_TOKEN`). Nothing is installed on the server.

**Rule change.** (A second one, per account and host, lets an account's own Claude login live on a server's disk: see
[An account's own login on a server](#an-accounts-own-login-on-a-server-unreleased).) Elsewhere, vault secrets never go into environment values, except the Second Opinion OpenRouter key in its MCP entry (see
[Claude's files on this computer](#claudes-files-on-this-computer)); environment rows you type yourself are yours. Here the token (and, with their own opt-in, the agent
variables: see [Session options](#session-options-folder-name-claude-arguments-the-servers-own-login-agent-variables)) goes, by
design, into the environment of **one remote process**: the `claude` that the remote script `exec`s (it is set only on that `exec` line, so no other program the
script runs inherits it). It never goes into a local environment value, `ssh`'s arguments, `state.json`, the plain backup, logs, error
messages or a file on the server (the encrypted backup carries it only with its own export opt-in: see
[Encrypted backup](#encrypted-backup-with-saved-secrets)). The frontend only sees it once, when you paste it: it goes from the field to `secret_set` and is
never returned.

How the token travels (`src-tauri/src/remote_launch.rs`, `pty.rs`):

1. You paste the token once in Settings → Accounts. It goes straight to the vault (`secret_set`), which for `claude-token:` entries
   only accepts a token-shaped value (`sk-ant-oat…`; letters, digits, `-`, `_`). No command returns it to the UI, it can't be
   copied to or from another entry (`secret_copy` refuses both directions) and the SSH askpass never answers with it. These
   guards compare the prefix case-insensitively, as Credential Manager does with names.
2. The frontend sends Rust only the entry **name**, the remote folder and a conversation id (plus the pane's `claude` arguments
   and, opted in, the agent variables: see [Session options](#session-options-folder-name-claude-arguments-the-servers-own-login-agent-variables)). Rust validates all of them, makes a
   fresh nonce per launch (16 bytes from the OS CSPRNG; the launch fails if there is none) and builds the remote command itself:
   one single-quoted `sh -c '…'` word with nothing interpolated that is not validated (no quotes, `$`, backslashes, backticks, `!`).
3. The `ssh` arguments must have the exact shape built from a saved host (keep-alive, port, identity, `IdentitiesOnly`, one
   password prompt, `StrictHostKeyChecking`, jump host, destination); anything else (`-F`, `-o ProxyCommand=`, `-v`, extra words)
   is refused. Rust puts `-o StrictHostKeyChecking=yes` first (ssh keeps the first value), so **the token only goes to a host whose
   key is already in `known_hosts`**, also for hosts set to *trust on first use* and on automatic reconnections. The local folder
   and every environment variable except the host's own askpass entry name are dropped.
4. `ssh` sends the remote command only after authentication, so nothing before the login (banner, password prompt) can know the
   nonce. On the server the outer `sh` first turns the echo off and refuses `write`/`wall` messages (`mesg n`). Then, inside an
   interactive `bash`/`zsh` (so `.bashrc` PATH entries count), the script turns xtrace and allexport off, finds the real `claude`
   program (not an alias or function), `cd`s to the folder, checks whether the conversation's transcript exists, turns the echo
   off again (and exits without a marker if it can't), prints the ready marker `ORCH-<nonce>` (written in two pieces in the script,
   so the command line never holds it whole) and reads lines until `<nonce>.`.
5. The pane's output deliverer watches the output for that exact marker (escape sequences and line breaks removed, so a wrap in a
   narrow pane doesn't hide it), once, for at most 10 minutes. It feeds the watch **only output the window was actually handed**:
   each merged batch goes to the window first, and only a batch that was delivered (or kept in the ring while no window is
   attached) reaches the watch. A delivery the window's channel refuses, or a history it fails to take at attach, **revokes the
   handshake for good** (audit P-11, TERM-07): the batch with the marker, and everything after it, never sends the token. The
   handshake is also revoked when the process is replaced (restart, account switch), closed or killed, and when a newer page of
   the window (a webview reload or crash) starts: it announces itself to Rust right away (`pty_hello`), and every session started
   by an older page has its handshake revoked, because a Tauri send to a reloaded page's channel does not fail and nobody can see
   those panes. Output produced while no window is attached yet (the moment between a launch and its attach) still goes to the
   ring and the watch: a launch the window gives up on before attaching is killed by the window, and one whose page died is
   revoked by the next page. A revoked handshake is dropped at once
   (its agent variables wiped). On the hit, a thread checks that **this same process** is still the pane's
   live one and its handshake was never revoked, reads the token from the vault, checks again (a close while Credential Manager
   answers), and writes `\r<nonce>:T:<token>\r<nonce>.\r` into that PTY in one write after a last check. Without a token, or
   when the handshake was revoked during the vault read, it writes only `<nonce>.` (the script reports "no token" and exits instead
   of waiting). The token and the payload are held in buffers wiped on drop (the payload is built in one buffer sized up front, so
   no reallocation leaves a copy). What is not covered: no lock is held across the write itself (a ConPTY write can block until
   the pane's output is read by the very thread that would revoke), so a revocation that lands during the OS write cannot recall
   it; and a remote script whose handshake was revoked before its marker waits at its read until its own end (TERM-08, unchanged).
6. The script keeps the line in an unexported shell variable, turns the echo back on, erases the marker line and runs
   `CLAUDE_CODE_OAUTH_TOKEN="$T" exec <claude> --resume=<id>` (if that conversation's transcript exists on the server) or
   `… --session-id <id>`.

Why it doesn't show: the echo is off while the token is typed, so it is not in the terminal output, the 2 MiB ring buffer, xterm's
scrollback or MCP `read_terminal`. It is read by the `read` builtin, not typed at a shell prompt, so it is not in the server's shell
history (the `-c` script isn't recorded either). Failures that don't need the token (no `claude`, a bad folder) happen before the
marker, so they never receive it.

Residual risks (also stated in the confirmation):

- **The server can read it.** Root on the server, and any process running as your user there, can read `/proc/<pid>/environ` of the
  remote `claude`. Every command Claude runs inherits it, so an `env` or a debug print by the agent puts it in the terminal, in the
  conversation transcript on the server (`~/.claude/projects/…`) and in whatever reads them (MCP `read_terminal` for an agent with
  access to that host; `run_command` on that host can read `/proc`). Only use hosts you trust as much as the account.
- **A long-lived token.** A `setup-token` token stays valid for a long time and is not tied to a server. If it leaks, revoke it in
  your Claude account and paste a new one. Orchestra doesn't know when it expires.
- **The frontend decides the destination.** Rust checks the shape of the `ssh` arguments and requires a known host key, but the
  host itself comes from the saved host the frontend sends; code running in the window could already start any program.
- **The nonce is visible on the server** (it is in the `ps` line of the remote `sh`, and locally in `ssh.exe`'s command line). A process that can write to your terminal could
  print the marker; `mesg n` blocks other users' `write`/`wall`, the echo is turned off before anything else runs, and root or your own
  user can read the token anyway. A marker forged while the echo is still on is the only way the token could be echoed.
- **Trust on first use no longer applies** to these panes: an unknown host key makes `ssh` fail. Connect once with a normal pane and
  check the fingerprint.
- **Your `.bashrc`.** If it replaces the shell (`exec zsh`, `exec tmux`…) the script never runs and nothing is sent; if it turns the
  echo back on, the script turns it off again right before the marker.
- **Not verified with a real `claude` and a real `setup-token` token**: the tests and the manual check use a stand-in `claude` that
  reports its arguments, folder and whether the variable is set.

### Token-only accounts

An account can exist only as its token (*Add account → Claude → SSH hosts only*, offered only while the setting is on), or, since
plan F6.1, with no token at all, used only through its own login on the servers that tick it (see
[An account's own login on a server](#an-accounts-own-login-on-a-server-unreleased)). It changes nothing in how the token travels; it only removes the local side:

- **Its own list.** These accounts are saved under `sshOnlyAccounts` in `state.json` (id, name, color, `provider: 'claude'`,
  the `sshOnly` marker and `hasToken`), never in `accounts`, and their type has no folder field. Everything that works with
  local accounts (launching Claude, the folder scans, quota files, the usage query and its token reader, hooks and the status
  line wrapper, Super Intelligence, automatic choice and switching on a usage limit for local panes, and the Rust code
  that reads `accounts` from `state.json`) never sees them. Remote panes can switch to them (by hand, or by remote rotation when it
  is on; see [Switching a remote pane's account](#switching-a-remote-panes-account-and-rotating-it)). Account tags may list them, but a local launch with a tag only takes the
  tag's folder members (see [Which account a host uses](#which-account-a-host-uses-tags-host-default-click)). An `accounts` entry marked `sshOnly`/`tokenOnly` is dropped when the state
  loads, so it can't turn into a folder account.
- **The token first.** Creating one writes the token to the vault first (same `claude-token:` validation in Rust) and saves the
  state at once; the account is added only if that worked (at most 100). No folder is created and no process starts. Removing
  it deletes the vault entry first; if that fails, the account stays, so no token is left behind without a card to remove it
  from. Removing it does not revoke the token (only your Claude account can), and a Claude running in an open pane keeps it in
  its environment until it exits.
- **No token without a card.** Removing an account or its token (by hand) ends, on the server, every kept-alive session that
  runs with it or belongs to one of its panes (one `ssh` running `tmux kill-session`, as when such a pane is closed; it never
  reads the token; if it fails, the toast gives the session name to end by hand), and turns the panes whose account can no
  longer launch into plain SSH panes of their host. A remote pane whose account is in neither list any more (a restore dropped
  it, or an older Orchestra forgot the list) becomes a plain SSH pane at its next launch, without running anything on the
  server: if it was kept alive, the toast gives the session name. A pane whose account exists but lost its token flag without
  you removing it (the vault entry is gone or unreadable) keeps the old behaviour: Rust refuses and the pane says why.
- **Ids.** An id must be a simple id (as for any token entry) and unique across both lists, compared case-insensitively like
  Credential Manager compares names (`ACC-x` and `acc-x` are one entry). A token-only account whose id a folder account uses is
  dropped when the state loads and when a backup file gives that id to one of its own folder accounts; on Merge or Replace it
  gets a new id (without the token flag) if a folder account here uses it, and a folder account from the file never takes a
  token-only account's id. So two accounts never share one vault entry, and a folder account's token never ends up behind a
  token-only card (Replace keeps the flag only for an id that was token-only here).
- **Off switch.** With the setting off they stay saved, Settings → Accounts shows them dimmed with only rename, color and
  Remove, and nothing can launch them (the store and Rust refuse as for any remote Claude pane).
- **Backups** (plain and encrypted) carry `sshOnlyAccounts` with id, name, color, `provider` and the marker only: never
  `hasToken`, never the token (except the encrypted backup with its own token opt-in: see [Encrypted backup](#encrypted-backup-with-saved-secrets)). On import they are
  matched by id only, never by folder, and never become folder accounts. A restore never deletes a token: Replace keeps the
  token-only accounts here when the file has none, and keeps those that hold a token here when the file brings others. Their
  usage, when a remote pane reports it, is kept in `state.json` (`accountLimits`, percentages and times only), never in a backup.
- **Token lifecycle (P-12).** A token is never left behind without a card to remove it, and a flag is never dropped on a guess:
  - Reading Credential Manager has three answers (`vault.rs` `presence_of`): there, explicitly not there (`NoEntry`), or unknown
    (any other error; an entry that exists but can't be decoded counts as there). At start-up a token flag goes only on
    "not there"; when Credential Manager can't be read, every flag stays, a notice says how many were not checked, and they are
    checked again at the next start (ACC-06). The encrypted restore treats "unknown" as "there", so an entry the plan keeps is never
    overwritten on a guess.
  - Removing an account (folder or token-only) deletes its `claude-token:<id>` entry first and waits for it. If Credential Manager
    refuses and the account holds a token, the account stays (with a message), so its card can still remove the token (ACC-05).
    Without the flag it goes, and the message says an old entry may be left.
  - A new token-only account: the token is written, the account added, and the state saved and acknowledged before the dialog
    reports success. If that save fails, the token is deleted and the account taken back; if the token can't be deleted either, the
    account stays, so its card can remove it (ENG-04). A crash in the moment between the token write and the save landing can
    still leave an entry with no account (not reconciled at start-up; delete `claude-token:<id>` in Credential Manager).
  - Not changed here: entries without a flag are not probed at start-up (that would turn on token use for entries the state does not
    know); a *Replace* that drops a folder account holding a token leaves its entry; host passwords and passphrases are still
    deleted best effort on host edits and removals.
- **Downgrade.** An older Orchestra doesn't know the list and drops it on its next save, but keeps launching the remote panes
  that name those accounts (it doesn't check that the account exists; Rust only checks that the vault entry does), with no card
  to remove their tokens. Back on this version those panes become plain SSH panes. To remove the tokens without going back,
  delete the `claude-token:<id>` entries in Credential Manager. An older Orchestra also drops token-only members from tags and
  ignores hosts' *Claude accounts* default and the panes' tag (a click on a host is a shell there).

### Which account a host uses (tags, host default, click)

**Rule change (stated and justified here).** Until now a token only went to a host from an explicit menu choice: *Open Claude
here* → an account, or → *Automatic* (the account policy among the accounts with a token). Three things now choose the account
too, and one more action sends it:

- **Tags** may hold token-only accounts, and *Open Claude here* offers each tag with a member that holds a token. A tag picks
  with its own queue and policy, but **only among its members that hold a token** (`hostclaude.ts` `resolveRemote`; the
  candidates are `tokenAccounts` and nothing else). A local launch with a tag only takes its folder members, so a token-only
  account never reaches a local terminal.
- **A host's default** (*Claude accounts* in the host dialog: automatic, a tag or an account), saved by id in `state.json`
  (`claudeAccount`). It is what plain *Open Claude here* and a click use. It can only narrow the same set: an account named there
  that has no token (or was removed) is refused at launch as before, and removing a tag or account clears it.
- **A click on a saved host** (Settings → Agents → *Clicking a host opens Claude*, only effective while remote
  Claude is on and some account holds a token; turned on when remote Claude is turned on through its confirmation, which says
  so, and off after updating a state that already had remote Claude on, so an update never makes a click send a token) opens Claude there with the host's default, so it **sends a token without a
  menu**. Shift+click, Shift+Enter in the command palette (Ctrl+Shift+P) and *Connect (shell)* open the shell. Like `remoteClaude`, this setting is never
  imported from a pasted JSON or a backup (`NEVER_IMPORTED_KEYS`) and is not exported (except the encrypted backup's explicit trust restore: see [Full backup inside the encrypted file](#full-backup-inside-the-encrypted-file-format-3)). Dragging a host onto the grid stays a shell.
  The host row's **Claude here** button (shown on hover while remote Claude is on) follows the same rule and adds no path: it
  launches the host's default in one click only where a click on the row would (`clickOpensClaudeOn`); otherwise it opens the
  *Open Claude here* choices, and Shift+click opens the *Folder, name and arguments…* dialog (`hostrow.ts` `claudeButtonAction`).
  The **New session** dialog (+ Session, `Ctrl+Shift+N`, the palette, an empty cell; it is also that *Folder, name and
  arguments…* dialog) adds no launch path either: it builds a plan (`newsession.ts` `planOf`, only from choices on screen) and
  `runNewSession` runs it through `launchRemoteClaude` (the body of `openRemoteClaude`) / `openRemoteAgent` / `openAuto` / `open`, so the shared-account, tag, policy and login
  rules, the opt-in and the Rust checks all apply. What it adds is a **remembered choice** (`newSessionLast`): the last place and,
  per place, what, folder, account and keep alive. So `Ctrl+Shift+N` then Enter can open Claude with a token on the remembered
  host. That is still a deliberate open of a dialog that shows the host and the account, like *Folder, name and arguments…*
  (which already preselected the host's default); on a host, its own default account and folder come before the remembered ones.
  Guards: Enter opens only from a text field inside the dialog, not repeated, never in the first 400 ms after the dialog appears
  (keys typed ahead for a terminal), never while the conversation list, the folder browser, a host-key, SSH or MCP approval
  prompt, the palette or Settings is open; `Ctrl+Shift+N` does nothing over another dialog; what opens is the plan on screen when
  Open was pressed (the fields are locked while a local folder is checked, and nothing opens if the dialog closed meanwhile). The memory is internal: never exported in a backup (plain or encrypted), never taken from a backup
  or a pasted settings JSON (`importedSettings`, `parseImport` keep this computer's), and cleaned field by field on load. It holds
  no secret and no arguments (the bypass flag is never remembered; arguments start from the host's defaults each time).
  *Resume one…* checks again at launch that the conversation is not open in another pane (locally in any account, as their
  `projects` folders are linked) and, on a host, the dialog lists the kept-alive sessions when a conversation is picked: one held
  by another pane or a saved or closed tab is refused, a free one is reattached by name (`isTmuxName`, checked again at launch),
  sending nothing while it is ready; if that list can't be read the resume is refused.

Why this is acceptable: every one of these paths ends in the same launch as before (`open({ kind: 'remoteclaude' })`), with the
same Rust checks: the setting, a `claude-token:` entry, the exact `ssh` argument shape, and `StrictHostKeyChecking=yes`, so a
token still only reaches a host whose key is already in `known_hosts` (a first click on a never-connected host fails in `ssh`
and sends nothing; connect once with Shift+click). Automatic already sent a token to any saved host from one menu click; a click
on the host is the same action one level up, and only for users who turned remote Claude on and pasted a token.

What a file can do: the host default travels in the full backup with the hosts (exported as is, ids only). On import it is mapped
exactly like tag members: through the accounts the same file brings (Merge maps a file account onto the one here with the same
folder, or the default account onto the default; a token-only one onto the one here with that id) and the tags it brings (a
tag with the same name here is that tag); any id the file does not own is dropped, and without *Accounts* ticked every imported
default is dropped (on *Replace*, a host that was already here keeps its own). Replace sends members and defaults through one
file-id → final-id map, so a file account re-IDed because a token-only account here holds that id never lands on that account.
So a backup can make a click on **one of its own hosts** use **one of your accounts that holds a token** (the one it maps to)
instead of the account policy. That is the delta over what an imported host could already get (an automatic pick among the same
accounts); under the *Manual* policy, where Automatic would ask, a file default does pick. As before, only import backups you
made yourself, and an unknown host key still stops the token. A Merge can also add your token-only accounts to a local tag of the
same name when the file names their ids; the tag still only picks among accounts that hold a token, on hosts you point at it.
`exportHosts` (*Export hosts*) never writes the default: it names this computer's ids.

### Kept alive (tmux)

*Open Claude here, kept alive* runs the same thing inside a named tmux session on the server (`orch-` + 8 random characters,
saved with the pane), so Claude survives a dropped connection or closing Orchestra and the pane reattaches to it.

- **Orchestra's own tmux server.** Every tmux command uses `tmux -L orchestra -f /dev/null`: a separate server without your
  `~/.tmux.conf`, so your hooks or plugins can't add panes or move where the typed token lands.
- **Where the token lives.** The handshake runs inside the new session's own window (its pty gets `stty -echo` and `mesg n` too). The
  token is typed through the tmux client and server as keystrokes to that window's `read`, and only that window's `claude` gets it
  in its environment; no tmux environment (session or global) ever holds it (checked live). The script itself travels to the
  window as `S` (no token) and is removed from the shell and the session environment before the handshake.
- **The account mark.** When the session is created, Rust's script records `ORCHESTRA_ACCOUNT=<account id>` in the session
  environment: the id taken from the token entry name that is being sent, never the token. A session becomes "ready"
  (`ORCHESTRA_READY=1`) only after its token arrived; one left waiting (a drop during the handshake) is ended and recreated.
- **Reattaching sends nothing.** For a ready session the script prints, before anything else, a private
  `OSC 7503 ; <this launch's nonce> ; ORCHESTRA_ACCOUNT=<id> BEL` and attaches. Rust only accepts that report with the launch's
  nonce, once; it **disarms the token handshake** for that launch (a ready marker printed later, by Claude or anyone, sends
  nothing) and passes the id to the window as the `remote-account` event. The terminal stream itself is never trusted for it: an
  OSC 7503 typed by a program without the nonce is ignored.
- **Creating is the only way to get the token.** A kept-alive launch accepts the ready marker only after the script's
  `OSC 7503 ; <nonce> ; created` (printed once the session exists; its window's marker only reaches the pane through the
  attach that follows). If that report were lost, or a marker were printed
  before it, nothing is sent (the pane waits and fails closed).
- **A new session only once the old one is gone.** Before creating a session (and before `created`), the script ends any leftover
  session of that name and checks with `tmux has-session` that it is gone (an unclear answer, such as the tmux server shutting
  down, is asked again twice, a second apart); a session still there, or an answer tmux words in any other way (a socket it may
  not open), stops the launch with a message and nothing is created or reported. A `fresh` launch (an
  account switch, *Relaunch with <chosen>*) does the same before it even looks for a ready session to reattach, so it can never
  reattach the old account's session.
- **The report is display only.** Anything running as your user on the server can change the session environment, so the report
  only changes what the pane *shows* (title and a strip "started with X, not Y"), and only to an existing account that holds a
  token. It never picks the token: the next new session still gets the account you chose. *Relaunch with <chosen>* ends the
  session on the server and creates a new one with your choice (one-off; restarts and reconnections always reattach).
- **Lifetime.** A kept-alive `claude` keeps its token in its environment on the server until it exits (`/exit`) or the session is
  ended. *Detach* (the pane's moon button) closes only the local `ssh`: the session and its `claude` keep running. Closing the pane ends it (the pane's close button asks twice, and Ctrl+Shift+W goes through that button, so it asks too; every
  other way of closing that one pane ends it too): Orchestra runs one `ssh` with no terminal (`-T`, `BatchMode=yes` without a saved
  secret, same argument checks and known host key) that runs `tmux kill-session -t =<name>`; it never reads the token. Rust
  returns one of four outcomes: **ended**, **absent** (tmux can't find it, no Orchestra tmux server, no tmux; exit 4), **failed**
  (the server answered, but the session is still there or tmux could not say) or **unreachable** (ssh itself failed, exit 255; a
  20 s timeout counts the same). Only ended or absent count as gone. The same happens when you remove the pane's account or its
  token, or the account the session was born with (see [Token-only accounts](#token-only-accounts)).
- **A session that may still run is never forgotten** (owner decision D4). When the pane no longer owns the session (it was
  closed, started a new conversation, rolled back from *Make it live*, or its account was removed), the pane goes on locally, but
  the host and session name (never a token) are written to `state.json` (`unresolvedKept`) **before** the `ssh` runs, and dropped
  only on ended or absent. The host's *Kept-alive sessions…* lists them under *Could not be ended* (*End again*, or *Forget*,
  which stops listing it and ends nothing); such a session is never offered for *Reattach*. An entry is not retried on a host
  since edited to point to another server (it says so), and the end itself is never run against a host whose destination changed
  since the pane was launched. Removing an account gives its still-remote kept-alive panes a new session name at once, so nothing
  can reattach a session that may still hold the removed token. Deleting a host names its unresolved sessions in the notice and
  drops them. Closing Orchestra, a lost connection or a restart do not end it. Panes dropped by *Replace* in a backup restore or by closing a whole
  tab are not ended (a closed tab waits in *Recently closed* to reattach them; see [Saved tabs](#saved-tabs-and-closed-tabs)), nor is
  that of a held pane you remove. A session whose end failed (no network, or a typed-password host) stays listed to end again. A saved host can't be deleted
  while any of its panes is open in any tab (hibernated, detached and held ones included; `deleteHost` refuses whatever the caller,
  so the row button, the context menu and the host dialog all do), so deleting a host never takes it from a pane that would need
  it to end its session; kept-alive sessions named only by saved or recently closed tabs don't block it and are listed in a notice
  when the host is deleted. Two older paths are unchanged: *Replace* in a backup restore swaps the whole host list, and changing a
  host's address in its dialog turns its remote panes into plain SSH panes; neither ends a kept-alive session on the old server. List leftovers on the server with
  `tmux -L orchestra ls` and end them with `tmux -L orchestra kill-session -t <name>`.
- **Unattended token delivery.** If the server rebooted, an automatic reconnection (exit 255) finds no session and creates a new
  one, so it sends the token again without you clicking, to the same host with the same checks.
- **tmux options** set on the session: `status off`, `allow-passthrough on` (OSC sequences of Claude's status line reach the pane
  through DCS passthrough), `set-titles on`, `mouse on`, and `history-limit 50000` on Orchestra's own tmux server. tmux 3.2 or later is needed (`new-session -e`); without tmux the pane says so and
  nothing is sent. Targets are always exact (`-t =name`), never a prefix match on another session.

What it never does: put the token in `ssh` arguments, in `SendEnv`/`SetEnv` (the local `ssh` has no such variable), in a file on the
server, in `state.json` (only the vault entry name and `hasToken`), saved or closed tabs, plain backups, logs or error texts (none of
them contains it; the encrypted backup carries it only with its own opt-in, encrypted). A plain backup brings a remote Claude pane back
as a plain SSH pane of its host, and so does an encrypted one without its trust opt-in; saved tabs keep it (rebuilt from the saved
host and account at launch, see [Saved tabs](#saved-tabs-and-closed-tabs)); `hasToken` and the setting don't travel. The tests plant each of these bugs.

### Switching a remote pane's account and rotating it

**Rule change (stated and justified here).** Until now a remote pane kept the account it was opened with. Now three more things
send a token to a host **again, without you typing it** (each one the token of the account the pane moves to, to the same host):

- **The pane's account menu** (*Switch account*) and *Next account in tag* in its header. The pane is relaunched with the same
  conversation id: the transcript is on the server (`~/.claude/projects` of the server user), so `--resume` works whatever the
  token, and Orchestra does not check for a copy as it does locally (it can't read the server's disk; the remote script already
  resumes only if the transcript exists). The new token goes through the same launch as before (`remoteClaudeSpec` rebuilt from the
  saved host, Rust's checks, `StrictHostKeyChecking=yes`, the nonce handshake). A kept-alive pane is relaunched with the one-off
  `fresh` flag, so its tmux session (which holds the old token) is ended on the server before a new one gets the new token; the
  switch of that pane counts only once the new session reports `created` with the new account. If the launch stops because the
  old session could not be ended (or reattaches another account's session), the pane goes back to its old account; with no
  report within 60 s it is said to be unconfirmed and the pane keeps showing the account its session runs with. Only
  a pane that is shown and running is relaunched: one that exited (your `/exit`, a lost connection) or sits in a tab not opened
  yet only changes account for its next launch, and if it is kept alive its session is ended first (`remote_claude_end`), since
  it holds the old token: only an ended or absent outcome changes its account; otherwise it keeps the old one (and stays asleep)
  and says so. If the launch fails, the pane goes back to its old account and shows as exited. A switch that moved only some
  panes of a shared host names the ones that did not move. If Claude
  is working, waiting for an answer, still writing or there is unsent text, a strip asks first and names the panes.
- **A host shared by its panes** (*All Claude panes on this host share one account*, host dialog, off by default (except the encrypted backup's explicit trust restore: see [Full backup inside the encrypted file](#full-backup-inside-the-encrypted-file-format-3)), never imported
  or exported). A new pane there takes the account of one already open (its chosen account, never the host-reported one), and a
  switch or a rotation moves every remote Claude pane of that host, each resuming its own conversation: one token send per pane,
  same host, same account. The host key is checked once, before anything changes. An automatic rotation never opens that
  check's dialog (it would cancel one you are answering): on a host with a saved secret it does not switch by itself and says so.
- **Rotation on a usage limit for remote panes**: its own setting, *Also switch account on usage limit for Claude on SSH hosts*
  (`autoRotateRemote`), off by default, turned on only through a confirmation that says what follows, never imported from a pasted
  JSON or a backup and never exported (except the encrypted backup's explicit trust restore: see [Full backup inside the encrypted file](#full-backup-inside-the-encrypted-file-format-3)). It also needs the global *Switch account on usage limit* and remote Claude.

Why the rotation has its own opt-in: its trigger is a line the **host** prints. A host (or anything printing in that pane) decides
when it fires, so it can make Orchestra send the token of another account to that host once per prompt you send there. Automatic
in *Open Claude here* sends one token per deliberate click; this one is timed by the host. What bounds it:

- **Only accounts you pointed at that host, for every pane it moves** (owner decision D2). A pane opened with a tag rotates inside
  that tag; an untagged pane follows the host's *Claude accounts* default: a tag rotates inside it, one account **never rotates**,
  *Automatic* uses the account policy among the accounts that hold a token (`rotateScope`). On a shared host the rotation picks
  only an account **every** moved pane's scope allows (`groupScope`: the intersection of their tags; an untagged pane on a host
  pinned to one account pins the group); when no account is in all of them, nothing rotates and it says so. Before, the
  pane that hit the limit chose by its own tag alone and a host-mate with another tag silently lost it. Each tag's own *Rotate on
  usage limit* applies, for every pane the switch would move.
- **Consent is read again at every wait.** After the tmux screen capture, after each pane's drain and ended session, and right
  before each new process replaces the old one (inside the launch, after its last wait), the rotation checks again that remote
  Claude, rotation on limit and remote rotation are on, that the host still has Claude status and needs no host-key prompt, that
  the same panes still move together, that every pane's tag still exists, still rotates and still contains the target, and that the
  target can still launch there. Anything withdrawn stops it (nothing further moves) and says so. Local rotation does the same
  after its transcript checks.
- **New work is never cut.** Each prompt sent in a pane (Enter, and Orchestra's own `/compact`) is counted; a rotation records
  the count and the process when it decides and, right before replacing a pane, skips any pane that got a new prompt, was
  relaunched, is working or waiting, or has unsent text. When that is the pane that hit the limit, nothing moves; a host-mate
  that started work stays on its account and is named. Auto-compact does not write into a pane while a switch is replacing it.
- **The same safeguards as local rotation**, on the pane's own terminal buffer: an anchored notice at most 240 characters long,
  below the row where you pressed Enter in that pane, at most one switch per prompt and none within 30 s of the previous one, never
  while there is unsent text, and accounts marked limited (with their subscription group) are never picked again until their
  mark ends, so it stops once every allowed account is marked.
- **Claude must say it is idle.** The host needs *Claude status* on: Claude Code's own status (OSC 7501, answered live and never
  part of the replayed conversation) is what makes the pane ready after a launch and what lets it act. Silence alone never counts
  (a stalled network, a password prompt or the handshake are silent too), so a notice in the conversation `--resume` draws again
  can't look new and a busy turn isn't cut because the connection hung.
- **Kept-alive panes rotate through their own trigger** (since plan F3, see
  [Sleeping panes and kept-alive rotation](#sleeping-panes-hibernate-detach-make-it-live-and-kept-alive-rotation)): tmux draws on
  the alternate screen, where the row of a prompt can't be told from a redraw, and drops OSC 7501, so the trigger above can't run
  there. On a shared host, a rotation relaunches a kept-alive host-mate only while it is attached and idle; with one detached or
  busy, nothing rotates (it would end that session).
- A notice is acted on only while the pane still runs the account it was seen on; a stale notice of a host-mate that already moved
  is dropped. While a pane switches, usage reports (OSC 7502) still queued from the old process are ignored, so they never count
  for the new account.

What did not change: the token still only goes through Rust's launch (never in arguments, environment values, files or logs),
only to a saved host whose key is already known, and only from an account that holds one. The account menus only offer accounts
with a token.

### Session options: folder, name, `claude` arguments, the server's own login, agent variables

**Rule change (stated and justified here).** The rule above allowed **exactly one secret** (the account token) into the
environment of one remote process. It now reads: **the account token and the agent variables** go into the environment of that
one remote `claude`, through the same handshake, and nowhere else. Why: the agent variables (Settings → Agents and each
account's own) already reach every local agent; Claude on a server needs the same ones (a model, a proxy, an API base) and the
handshake is the only channel that keeps them off command lines and disks. What bounds it:

- **Off by default, its own switch.** *Send the agent variables to Claude on SSH hosts* (`remoteAgentEnv`), never imported from a
  pasted JSON or a backup and never exported (`NEVER_IMPORTED_KEYS`) (except the encrypted backup's explicit trust restore: see [Full backup inside the encrypted file](#full-backup-inside-the-encrypted-file-format-3)). The variables were written for this computer's agents and may
  hold keys; a file never decides they go to servers.
- **Same channel as the token.** After the ready marker, Orchestra types `<nonce>:E:NAME=value` lines before the token line, in the
  same single write, with the echo off. The script only collects them while reading (as words: `set -- "$@" …`), checks each name
  again, and exports them **right before `exec claude`**, after the token check and the tmux "ready" mark, so no other program on
  the server (`stty`, `printf`, the tmux client) inherits them. Values are never evaluated (`export "K=V"`). They are never in
  `ssh`'s arguments, the remote command, `state.json` (the frontend adds them only to the copy of the spawn spec it sends to
  Rust), logs or files; they are in the `claude` process environment on the server, with the same residual risks as the token.
- **Checked twice, refused whole.** The frontend sends only what `agentenv.ts` `remoteEnv` lets through, and Rust
  (`validate_remote_env`) refuses the launch on anything else: at most 64 variables; names `[A-Za-z_][A-Za-z0-9_]*` that are not
  reserved (the token variable, `CLAUDE_CONFIG_DIR`, `PATH`, `HOME`, `IFS`, `ENV`, `BASH*`, `ZSH*`, `LD_*`, `DYLD_*`, `NODE_OPTIONS`
  and other loader or interpreter hooks, `SSH_*`, `TMUX*`, `ORCHESTRA_*`, the special and read-only variables of bash and zsh, and the
  script's own variable names); next to an account token also `ANTHROPIC_API_KEY` and `ANTHROPIC_AUTH_TOKEN` (they would make
  Claude use another credential than the account chosen); values of printable ASCII only (a control byte would act on the server's
  tty: Ctrl+C, erase, end of file) and each line at most 1000 bytes (a BSD tty cuts a longer line without a word).
- **Kept-alive sessions** take the variables (and the arguments) when they are created; reattaching sends nothing, so a change
  applies on the next new session (*Restart with a new conversation*, an account switch, or a session that ended).

**The server's own login (no token).** *Open Claude here → Server's own login* (also a host default and a choice in the pane's
account menu) runs the `claude` already signed in on the server. It is still a managed pane: resumed, kept alive, restored. It is
behind the same *Run Claude on SSH hosts* opt-in: it sends no account token, but it runs the same remote launch (and, with the
switch above, the agent variables), so one switch covers both. The frontend asks for it explicitly (`serverLogin: true`); Rust
refuses a spec with neither a token entry nor that flag, or with both, so a pane meant for an account never degrades into the
server's login when its entry name is missing, and a missing token still ends the script ("did not reach the server"). The
handshake is the same nonce protocol without the token line, and the vault is never read. It has no Orchestra quota and no limit
marks, is in no tag, and is never chosen by *Automatic*, a tag or a rotation (their candidates are the accounts that hold a token);
a pane on it never rotates. Its id, `@server`, can't be an account id (`isAccountId` needs a leading letter or digit), so no
account, backup or vault entry name can stand for it. A kept-alive session born with it is marked `ORCHESTRA_ACCOUNT=@server`
(display only, as before).

**`claude` arguments.** "Open Claude here…" (the New session dialog on a host) and the host dialog take extra `claude` arguments ("skip permissions" is
`--dangerously-skip-permissions` in that list). They end up inside the remote `sh -c`, so Rust (`validate_claude_args`) checks them
again at every launch: at most 32; each a flag (a bare word would be a `claude` subcommand such as `update` or `setup-token`, or a
prompt sent again on every restart), its value after `=`; only ASCII letters, digits and `. _ , : / = @ + -` (nothing a shell reads
inside double quotes, no space, glob or `~`); a single-dash flag on its own (`-d`, not a `-pc` group); none of the flags Orchestra
manages or that take the pane out of an interactive Claude (`--resume`, `--continue`, `--session-id`, `--fork-session`, `-p`,
`--print`, `--settings`, `--worktree`, `--tmux`, `--bare`, `--no-session-persistence`, `--cloud`, `--remote-control`, …). Each
goes in double quotes after the conversation arguments. A host's default arguments are set on this computer only: never exported
(plain backup or *Export hosts*) and never imported, so a file can't make a click run Claude with permissions bypassed (the encrypted
backup carries them for its explicit, default-off trust restore, which lists them).

**Following the conversation (OSC 7502).** With *Claude status* on, a remote pane adopts the conversation id its Claude reports
(after `/clear` or `/resume`) with that conversation's folder, and the name from `/rename`, so reconnecting, restarting and
reopening resume what you are in. The status line comes from the host, so: only a valid id, not open in another pane of that host
and not one the pane just left; its folder only if the remote script accepts it; the name is display text (cleaned, capped, and
the title keeps the host: `<name> @ <host>`). At worst a forged report makes the pane resume another conversation of the same
server user on the same server.

**Restart with a new conversation.** Closes Claude (and, kept alive, ends its tmux session on the server, `remote_claude_end`) and
starts a new conversation with the same account, folder and arguments; a kept-alive pane gets a new tmux session name, so a failed
launch can never reattach to the old conversation. It asks first (a second click) when Claude is busy, or on a remote pane whose
host has no *Claude status* (it can't tell).

**tmux mouse and history.** Kept-alive sessions get `mouse on` (the wheel scrolls tmux's history instead of reaching Claude as
arrow keys; selecting with the mouse is then tmux's, and Shift+drag selects in the pane as with any program that uses the mouse)
and a 50 000-line history, set with `-g` on Orchestra's own tmux server only (`-L orchestra`), before the session's pane is
created. A Claude pane on the alternate screen with no mouse reporting drops the wheel instead of sending arrow keys.

### An account's own login on a server (unreleased)

**Rule change (stated and justified here).** Until now nothing Orchestra does leaves a credential on a server's disk: an account
token is typed into the environment of one remote `claude` and never written there. Now, **per account and per host, as an
explicit choice**, an account can run on a server with **its own Claude login there**, and that login is then a file on the
server's disk, written by Claude, not by Orchestra. Why: some accounts can't or shouldn't be used through a long-lived
`setup-token` token (it is not tied to a server, and Orchestra types it at every launch); signing in once on a server you trust
gives that server Claude's own renewable login, as running `claude` there by hand would, while Orchestra keeps managing the
pane (folder, resume, keep alive, rotation, restore). What bounds it:

- **Explicit, per account and host, off by default.** Host dialog → *Accounts signed in on this server* lists every Claude account
  with a checkbox; ticking one says that its login will be saved on that server's disk. It is saved on the host
  (`claudeLogins`, account ids only) on this computer only: never in a plain backup or *Export hosts*, never imported from them.
  The encrypted backup carries it for its explicit, default-off trust restore, which lists it (*Full backup inside the encrypted
  file*). Changing the host's destination drops it (it was chosen for the old server), like agent access and Claude status.
  It is still behind *Run Claude on SSH hosts*.
- **Orchestra never sees the credentials.** The pane runs `claude` with `CLAUDE_CONFIG_DIR=~/.orchestra/claude-accounts/<id>` on the
  server, and the user signs in **inside the pane**, in Claude's own first-run flow (checked with Claude Code 2.1.197: a new folder
  shows the theme step and then *Select login method*). Claude writes and renews `.credentials.json` there. Orchestra sends no token
  for that account on that host (the login wins over a token the account may also hold there), never reads the vault for it, and
  never reads, copies or transfers anything from that folder. On macOS servers Claude keeps the login in the Keychain instead.
- **The folder.** Made by the launch script before the handshake marker (`remote_launch.rs` `login_prep`): refused if `$HOME` is
  empty or `~/.orchestra`, `~/.orchestra/claude-accounts` or the account folder is a symlink (`mkdir -p` and `chmod` would follow
  it); created with umask 077 and `chmod 700` on all three. Inside it, `projects` is a link to the server's default
  `projects` (so every account and sign-in sees the same conversations; a real folder there stops the launch) and
  `settings.json` a link to the default `settings.json` when nothing is there (Claude writes through the link, checked on 2.1.197,
  and a dangling link is fine), so Orchestra's status line and your settings apply. Nothing else is written: no `.claude.json`
  seeding (a seeded "onboarding done" shows only *Not logged in · Run /login* instead of the login flow). The account id is the
  only variable part, checked in Rust (`is_account_id`: a letter or digit first, then letters, digits, `_`, `.`, `-`; never `..`).
- **Exactly one sign-in per launch.** The spec carries one of `tokenKey`, `serverLogin` or `loginAccount`; Rust (`credential`)
  refuses none or several. In the script, the server's own exported `CLAUDE_CODE_OAUTH_TOKEN`, `ANTHROPIC_API_KEY` and
  `ANTHROPIC_AUTH_TOKEN` are unset before `exec`, and the agent variables may not name them (as next to a token), so the pane
  really runs that account's login. `O` and `C` join the reserved variable names.
- **A lost choice never sends the token.** A pane remembers that it last ran with its account's own login (`remote.loginOf`, in
  `state.json`, saved tabs and the full backup, remapped with the account id). The mark comes only from what really ran: a plain
  pane's launch that carried the login, or a kept-alive session's nonce-bound report (`ORCHESTRA_SIGNIN=login`; a session born
  with the token never marks the pane, even after the host ticks the login). If its host no longer lists that login when the pane
  launches again (reconnect, restart, restore, a replace, a sign-out), the spec carries no sign-in and Rust refuses the launch; the
  pane says why. Only an untick in the host dialog, which warns about the open panes (and also clears the marks of saved and
  closed tabs), or picking that same account again by hand in the pane's menu, lets those panes use the account's token.
- **Automatic choices.** *Automatic*, a tag, *Next account in tag* and the rotation on a usage limit pick an account's own login on a
  host only once Orchestra saw it working there: a status line with usage from a pane that ran with it (needs *Claude status*;
  `claudeLoginsReady`, this computer only, never in a backup). A fresh folder stops at Claude's sign-in, and a rotation would leave
  the pane there. Choosing the account by hand is always possible.
- **Sign out.** The host dialog's *Sign out on this server* (two clicks; refused while an open pane here still runs it) runs one
  no-terminal `ssh` with a constant script (`logout_script`, the account id is its only variable part): it ends Orchestra's
  kept-alive sessions marked with that account and `ORCHESTRA_SIGNIN=login` (on Orchestra's own tmux server only), runs
  `claude auth logout` with that folder, removes the `projects` and `settings.json` links as links, and deletes the folder. If the
  folder or a parent is a link, or `projects` is not a link, nothing at all happens (checked first). Panes that ran with it keep
  their mark, so they fail closed instead of switching to the token. If `claude` is missing or its logout fails, the
  folder is still deleted and the toast says the login may still be valid at Anthropic. **Removing an account** from Orchestra
  tries the same on every host that lists it and names the failures (its plain panes still running there are closed first, so
  none writes the folder again), so its credentials don't stay on a server with no card to remove them. A Replace restore keeps
  the SSH-only accounts a host here signs in with. A backup restore that drops an account only unlists it (nothing runs on a server without a click): sign it out
  there by hand (`rm -rf ~/.orchestra/claude-accounts/<id>` after `claude auth logout` with that folder).
- **Kept alive.** A session records how it signs in (`ORCHESTRA_SIGNIN=token|server|login`, next to `ORCHESTRA_ACCOUNT`) and reports
  it on reattach (OSC 7503, nonce-bound). A session keeps the sign-in it was born with until it ends (reattaching sends nothing), so
  ticking or unticking applies to new sessions; a token session stays a token session (removing the token still ends it).
- **Residual risks.** The account folder shares the server's `settings.json` (by design: the status line), so an `apiKeyHelper` or
  an `env` block there, or a variable such as `ANTHROPIC_BASE_URL` exported by the server's shell, still applies, as it would to a
  `claude` you run there by hand. Anyone who is root on that server, or runs as your user there, can read the credentials file, use the
  account and keep its login after you remove the account here (revoke it from your Claude account). A server you share or don't
  trust should use a token, or nothing. Conversations of all accounts on a server are one folder, as before.

### Codex and opencode on a server (unreleased)

*Open Codex here* / *Open opencode here* (host menu, also kept alive) and the *Agent* choice of *Open Claude here…* run that CLI on
the server through the same remote launch (`remote_agents.rs`): the same `ssh` argument check, known host key, `sh -c` wrapper and
kept-alive tmux script. **No rule change:** nothing secret is sent or written. Each CLI uses **its own login on the server**
(`codex login` keeps `~/.codex/auth.json` there, `opencode auth login` its own file), exactly as if you ran it there by hand;
Orchestra never reads or moves it. Bounds:

- **Never an account.** The spec carries `serverLogin` and `agent` (a serde enum: `codex` or `opencode`); Rust refuses an agent with a
  token entry or an account's own login, and refuses any agent variables for it (they were written for Claude, and the remote
  opt-in says "to Claude"). The handshake still runs (it only ends the read), the vault is never read.
- **Arguments** have the same allowlist as Claude's (flags with `=` values, safe characters, checked again in Rust at every launch),
  with each agent's reserved flags: for Codex `resume`, `--last`, `--all`, `--no-daemon`, `--cd`/`-C`, `--remote`, and `--config`/`-c`,
  `--profile`/`-p`, `--oss`, `--local-provider`, `--add-dir`, `--image`/`-i` (a config or profile can name commands); for opencode
  `--continue`/`-c`, `--session`/`-s`, `--fork`, `--prompt`, `--port`, `--hostname`, `--mdns`, `--mdns-domain`, `--cors`,
  `--print-logs`, `--log-level` (and `--help`/`--version` for both). Codex's
  `--dangerously-bypass-approvals-and-sandbox` is allowed (a checkbox), and the encrypted restore lists it like Claude's
  skip-permissions flag. The host's default `claude` arguments never apply to them.
- **Their conversations.** Neither CLI can be given the id of a new conversation, so Orchestra learns it from the server: after an
  Enter in the pane (5 s and 30 s later), before a relaunch or "Make it live", before hibernating and when restoring a pane that
  hadn't learned it, one no-terminal `ssh` (`remote_agent_sessions`, the constant `sh -s` transport) lists the folder's
  conversations: for Codex the start of the first line of the 100 newest rollouts, for opencode `opencode session list --format
  json --max-count 500`. These automatic looks never ask for a login (a host whose login is typed can't be looked at: its panes
  start new conversations); hibernating by hand may. The script runs without the server's `.bashrc`, so a `CODEX_HOME` or
  `XDG_DATA_HOME` exported only there is not seen. The folder goes as base64, every
  server line comes back as base64 and is parsed as data (ids checked per agent, only the resolved folder's). The pane takes the
  newest one created since it started its conversation (the server's clock corrected with its own time) that no other pane of
  that server holds, and resumes it next time (`codex resume <id>` only if that rollout exists; `opencode --session <id>`). This
  is host-controlled data like the Claude status line: at worst a pane resumes another conversation of the same server user in
  the same folder. A conversation a pane left (`/exit`, *+*) is never taken back. Known limit: two panes in the same folder that
  start conversations close together can swap them, since the newest one not held by another pane wins.
- **No residual processes.** `codex` gets `--no-daemon` when its own `--help` lists it (codex-cli 0.175; older versions have no
  background server). Closing or hibernating the pane ends the TUI with the ssh; ending a kept-alive session kills it.
- **Kept alive.** The session records `ORCHESTRA_AGENT` (`claude`, `codex`, `opencode`). A pane never attaches to a session of another
  agent (the script stops with a message and leaves it running); *Kept-alive sessions…* reattaches each with its own agent.
- **What they don't get:** no account, tag, quota, rotation, status line, conversation picker or agent variables; *Automatic*,
  tags and the shared-host account ignore them.

### Sleeping panes (hibernate, detach, "Make it live") and kept-alive rotation

Plan F3. Two rule changes, stated and justified below; the rest only closes processes or reuses the launch above.

- **Hibernate** (the moon on a Claude pane, or *Hibernate idle Claude panes* in Settings → Agents, off by default) closes the
  pane's process: locally the process tree (`taskkill /T`; so a build or dev server Claude started in that pane ends too, and the
  automatic one skips a pane whose processes still use CPU, or that a fresh reading taken for that decision does not cover), on a host the local `ssh` (the server hangs up on the shell and the
  `claude` it ran). Nothing is sent anywhere. The automatic one acts only when Claude itself reports idle (locally a status
  Claude wrote in its session file, from an agent scan that is not stale; on a host OSC 7501, so never on a host without *Claude
  status*), never while it works or waits for an answer, never with unsent text, never on a kept-alive pane. The moon asks for a
  second click when Claude is working or waiting, or can't say (no status of its own locally, or a host without *Claude status*). *Resume* is a click: the normal launch, which on a host sends the token again exactly like
  *Restart*. A sleeping pane is never relaunched by anything else: an automatic reconnection is cancelled when it falls asleep and
  refused while it sleeps.
- **Saved and closed tabs, and the encrypted backup,** keep a pane's sleep (`hibernated` or `detached`, nothing else), so it reopens
  asleep and nothing launches until you click; a plain backup and a copy of a tab drop it. It is checked again where it is used
  (`detached` only on a kept-alive pane).
- **Detach** (the moon on a kept-alive pane) closes the local `ssh` only; *Reattach* is the normal kept-alive launch, which sends
  nothing for a ready session. If the session ended meanwhile (the server rebooted), that click creates a new one and sends the
  token, as reopening the pane would. *End session* ends it like the close button.
- **Make it live** moves a plain remote pane into a new kept-alive session (same conversation): one click, after the same busy
  check as *Restart with a new conversation*. First one `ssh` with no terminal asks whether the server has tmux 3.2 or later
  (`remote_tmux_sessions`, a constant `sh -s` script on Orchestra's own tmux server, below). It is a call you started, so a host
  whose login is typed asks for it in the app ([in-app login](#in-app-login-for-background-calls-unreleased)); if the login is
  refused, it goes ahead unchecked. The relaunch is the normal launch (one token send). If that first launch fails within a minute (no tmux,
  the handshake; a lost connection, exit 255, is not a failure), the pane goes back to a plain remote pane and the half-made
  session is ended (`remote_claude_end`).
- **New no-terminal reads on a host** (same transport as the card's transcript read: system `ssh`, vault/askpass, known host key,
  the constant remote command `sh -s` with the script on stdin):
  - `remote_tmux_sessions`: a constant script. It lists only the sessions of `tmux -L orchestra -f /dev/null` (never your own tmux
    server) whose name is `orch-` + 8 lowercase letters or digits, with their activity, folder, title and the `ORCHESTRA_ACCOUNT`,
    `ORCHESTRA_SESSION` and `ORCHESTRA_READY` marks (never a token: the token is only in the `claude` process). Every field is
    printed on its own line with newlines flattened, and parsed strictly (shape-checked ids, control characters out, capped).
  - `remote_tmux_capture`: `tmux capture-pane -p` of one kept-alive session, last 80 lines, capped at 64 KB. It runs on its
    own (a rotation), so it never asks for a login: on a host whose login is typed it fails and nothing rotates. Its only variable
    part is the session name, checked against the same `orch-[a-z0-9]{8}` rule as every tmux command (a third kind of variable
    part next to base64 text and a session UUID). The text is data: only the usage-limit line patterns read it.
  - A kept-alive session now also records `ORCHESTRA_SESSION=<conversation id>` (a checked UUID) next to its account mark.

- **The conversation picker** (plan F3.5) lists the conversations of a pane's folder. Here, `claude_conversations(dir, cwd)`
  reads only under `<dir>/projects/<encoded folder>/`: `dir` must be the folder of an account saved in `state.json` (same rule as
  `claude_session_exists`), the encoded folder name can only hold letters, digits and `-` (so it can't leave `projects/`), only
  files named `<session UUID>.jsonl` are read, the newest 60, and of each only the first 256 KB and the last 128 KB. On a host,
  `remote_conversations` uses the same no-terminal transport (a call you started, so a typed login may be asked for in the
  app); the folder (checked like the launch's) travels only as base64 and is decoded on the server; the script reads only the
  first 256 KB and the last 128 KB of each of the newest 60 transcripts, and every line it prints from them (the title lines,
  the first user line, cut at 12 KB) comes back base64-encoded, so a transcript can't forge the framing. Texts are cleaned
  (control, bidi and zero-width characters out) and cut before the UI shows them. Opening a conversation is the normal launch with that id (`--resume`); one another pane has open is never
  opened twice.
- **Kept-alive sessions of a host** (plan F3.4): *Reattach* opens a kept-alive pane with the session's name; its account is the
  one a new pane on that host gets (the host's default, or the shared one), never the server's `ORCHESTRA_ACCOUNT` mark (display
  only, as before; a mark this computer doesn't know is shown as such). Only a ready session can be reattached, and it is
  reattached without any handshake; if it ended meanwhile, that click creates one and sends that account's token. Its
  conversation is resumed only if no other pane of that server has it open. *End* runs `remote_claude_end` for that name (no
  token read) after a second click, which warns when clients are attached. A session a pane or a saved or closed tab names
  (same server, by destination) is never offered to end or reattach.

**Rule change 1: kept-alive panes rotate on a usage limit by themselves.** Until now they never did (the trigger above can't run
inside tmux). With the same opt-ins as other remote panes (*Also switch account on usage limit for Claude on SSH hosts*, the global
switch, remote Claude, and *Claude status* on the host) and the same scope (`rotateScope`), a kept-alive pane rotates after this
sequence, each step newer than the one before: you send a prompt (Enter) in that pane; Claude's terminal title (forwarded by tmux
`set-titles`) spins (◐◑◒◓, working); a status line from Orchestra's status line on the server (OSC 7502, wrapped in DCS
passthrough) arrives once Claude is working (so it carries this turn's numbers, never an earlier turn's) with a usage window at
99 % or more; the title goes back to ✳ (idle; an unknown title is never idle); the output settles. Only then does Orchestra read the pane's screen on the server (`remote_tmux_capture`) and act only if a usage-limit notice
(the same anchored patterns, at most 240 characters) is there; its reset time comes from the notice as for other panes. At most
one look per prompt. Acting relaunches the pane with the one-off `fresh` flag: its session (which holds the old token) is ended and
a new one gets the next account's token, with the same conversation. It acts only while the pane is attached, its process has
spoken since its launch (a pane relaunched meanwhile never counts), its title says idle, the output is settled and nothing is
typed; on a shared host every running host-mate must be idle too (a plain one by OSC 7501, a kept-alive one by the same title
rule), and a kept-alive mate that is detached or not running blocks it. Not within 30 s of the pane's last switch, and never twice
on the same notice: the notice a rotation acted on, which `--resume` draws again on the next session's screen, never counts again
(a later notice with the same text does: the screen then shows that line once more). A refused rotation (a busy mate, a lock) does
not use up the notice.

Why: kept-alive panes are the ones left working on long tasks, and they were the only Claude panes a usage limit stopped for good.
What a host can do with it: the title, the status line and the screen are all printed by the host (or anything running in that
pane), so a host can still make Orchestra send the token of another account you allowed there, once per prompt you send, exactly
as with plain remote panes; and, new, make Orchestra end that kept-alive session on its own server. Bounded by the same opt-in,
scope, cooldown, unsent-text rule and limit marks as before, plus the order of the sequence (a replayed conversation or an old
status line never starts it: both come before your Enter or before Claude works), and the notice already acted on is ignored.

**Rule change 2: hibernation closes Claude without you clicking** (*Hibernate idle Claude panes*, off by default). Why: idle
Claude panes hold memory and, on a host, a connection, for nothing. What it can lose: nothing of the conversation (it is resumed
with `--resume`); a background process Claude started in that pane ends with it. The automatic one closes a local pane only on
fresh evidence (owner decision D11): Claude's own idle status from a scan that is not stale, a reading of the pane's process tree
taken for that decision with little CPU, **and** an earlier reading of the same process 20 s to 5 min before, with the tree's CPU
time between the two at most 3 % of one core and the same processes (count and newest start: a build that keeps forking
compilers changes them; a short job that starts and ends entirely between two readings is not seen) (a 300 ms sample can miss a bursty or I/O-bound build; its CPU time can't). No
reading, no row, no earlier reading, another process, or CPU time going down (a process ended) defers the pane to a later look.
*Never hibernate local panes with busy child processes* (off by default) also spares a pane while any process of its tree was
started more than 30 s after the pane's own process (a dev server waiting for requests, a test watcher), whatever CPU it uses.
It never sends a token by itself: only your *Resume* does.

## SSH latency probe

`net_ping` only contacts `host:port` pairs of the user's own open SSH panes (stored Host, `~/.ssh/config` alias or the quick-connect
address): the frontend builds the list, the backend validates it (host charset, port 1–65535, at most 32 targets, 8 threads,
timeout clamped to 1–10 s). It opens a TCP connection and closes it **without sending a single byte** (a Rust test asserts that a
listener receives nothing), returns only a time or a generic error (`timeout` / `unreachable` / `invalid`) and logs nothing. Hosts
behind a jump host are never probed. Turn it off with *Latency badge* (polling stops at once).

## Country flags of SSH hosts

`geo_lookup` (src-tauri/src/geoip.rs) gives the sidebar a country and a network (ASN) for each SSH host name. What leaves the PC
is **the DNS query for the host name**, made with the system resolver as `ssh` does when it connects (so the configured DNS server
sees the name); the country and network are then looked up **locally** in the DB-IP Lite country and ASN databases (CC BY 4.0) that
the build embeds in the executable (`scripts/geoip-update.mjs`, refreshed at release time). **No address is sent to any geolocation
service**, nothing is connected to and no host is logged.

Before resolving anything Orchestra **asks ssh itself** how it would reach the host (src-tauri/src/sshroute.rs): it runs
`ssh -G <target>` with the same `ssh` and the same target a connection uses. `ssh -G` reads the configuration (`~/.ssh/config`,
the system `%PROGRAMDATA%\ssh\ssh_config`, their `Include`s, `Host` and `Match` blocks), prints the result and exits: it **never
connects**. Orchestra takes `hostname`, `proxyjump`, `proxycommand` and `addressfamily` from it. A target ssh reaches through
`ProxyJump` / `ProxyCommand` (a saved host's own jump, an alias, or a wildcard block such as `Host *.corp`) is **not resolved**: a
local lookup would leak an internal name and say nothing about the real destination. If `ssh -G` fails, times out (3 s) or ssh
is missing, the name is not resolved either.

`ssh -G` would run the commands of `Match exec` lines and, with `CanonicalizeHostname`, make DNS queries of its own. So Orchestra
first scans the config files itself, more widely than ssh reads them (every `Include`, also inside inactive blocks; globs in any
case and with dotfiles; symlinks; any encoding). If any `Match` line mentions `exec`, `CanonicalizeHostname` is on anywhere, or an
`Include` can't be followed safely (brackets, `~user`, `%` / `$` tokens, an unreadable file or folder, more than 16 levels),
**`ssh -G` is not run and no host is looked up at all** until the config changes. Single-label names and names under `.local`, `.lan`, `.home.arpa`, `.internal` and `.localdomain` are not
resolved (Windows would broadcast them with LLMNR / mDNS) and show nothing.

The address used is the first the resolver returns (the one `ssh` tries first), only IPv4 or only IPv6 when `AddressFamily` says so;
a NAT64 address (`64:ff9b::/96`) is looked up as the IPv4 it carries. Private, loopback, link-local, Tailscale/CGNAT (100.64.0.0/10,
fd7a:115c:a1e0::/48) and reserved addresses are classified in the UI and never get a flag. At most 64 names per call, 8 resolutions in
parallel, 6 s per call; errors are generic (`invalid` | `jump` | `skipped` | `unresolved` | `timeout`). Results live in memory only:
a day for an address; failures are retried after 15 min, 1 h, 6 h and then once a day (editing the host retries at once). Nothing is
looked up while the sidebar is hidden, the SSH section is hidden or folded, or the setting is off; hosts in a folded folder (at any
depth), hidden by the filter, or in the *From ~/.ssh/config* list while it is folded or hidden (`sshConfigView`) are not looked
up either. Turn it off in Settings → SSH keys → *Show country flags for SSH hosts*.

## SSH auto-reconnect

Re-runs the pane's own, already-approved launch spec through the normal Restart path, so the host-key policy and askpass flow are
unchanged. It never reconnects after a clean exit (code 0), a short/never-established session, an authentication or host-key failure,
a user action (close, Restart, Cancel) or while the app is closing. The number of attempts is capped (default 8).

## Files drawer text editor

The editor reads a remote file over the drawer's own SFTP connection (same `ssh` options and askpass as the rest). What comes back
is data: at most 2 MiB is read even if the file grows while it is read, files with a NUL byte or invalid UTF-8 are refused, and the
text is shown in a plain `<textarea>` (never as HTML). Only regular files are opened or saved, so a FIFO or device cannot hang the
connection. Saving asks before overwriting a change made on the server: Rust re-reads the file and compares its SHA-256 with the
one it opened (a change in the instant between that check and the write is not caught). The atomic route creates the temporary
file `0600` (never more readable than the original), checks its owner and applies the original mode through the open handle
(FSTAT/FSETSTAT, so a swapped path cannot redirect the chmod) only after writing, and renames it with
`posix-rename@openssh.com`; a symlink is never replaced. Writing in place (truncate + write) is the only other route, when the folder
refuses new files (permission denied), the new file would get another owner, the server refuses the mode, the path is a link, or
the server lacks the extension. That route is not atomic: a connection cut mid-write can leave the file truncated (the automatic
retry of the same save completes it; if that retry fails too, the next *Save* reports a change on the server and *Overwrite*
completes it, with the text still in the editor). Other failures (quota, full disk) leave the original as it was. The temporary
file has a fixed name per path, so the next save removes one left by a dropped connection.

**Rule change (audit P-21, owner decision D5): in place is never silent.** Before, the editor fell back to writing in place on
its own. Now Rust writes in place only when the save says it may (`in_place_ok`); otherwise it stops with `E_NOTATOMIC: <reason>`
before a byte of the file is written (the temporary file of a refused atomic attempt is removed). The editor asks before the first
such save on each server (`sftpedit.ts` `inPlaceKey`: the fields `sameDest` compares, never the vault entry name) and remembers the
answer in memory until Orchestra restarts; nothing about it is saved, so no list of servers reaches `state.json` or a backup.
Settings → SSH keys → *Atomic saves only* refuses every in-place save, an earlier answer included. The conflict check runs first,
so a changed or deleted file still asks as before. Two related changes: a path that became a symlink after the file was opened
(the editor saves to the `realpath` it read; this relies on the server's `realpath` resolving the final link, as OpenSSH's does)
is reported as a change on the server (`E_CHANGED`) instead of being written through, and recreating a deleted file opens it `CREAT|EXCL`, so a file or link that appeared there since the check is reported as
a change, never truncated or followed (any other failure of that create is reported as it is). A file replaced by a symlink to
nothing is a change as well; overwriting it writes through the link like any other link, so only as an in-place save. Why: the save's durability differed between servers with no sign of it, and the in-place
route is exactly the one a dropped VPN connection turns into a truncated configuration file. What stays: the conflict check and
the replacement are still two steps, so a change made on the server in the instant between them is not detected (with either
route).

## Files drawer actions and transfers keep their target

**Rule (audit P-01, P-02).** Every Files drawer action fixes, when it starts, the host, the SFTP target the listing on screen was
fetched with, the folder and the listing generation (`sftp.ts` `dirBase`), and runs only while all four still hold
(`dirBaseValid`): delete, rename, new folder, uploads (taken at the click or drop, before the file picker or Rust's path reply,
and rechecked after every *already exists* question), downloads and the editor's save. Navigation, a listing of another folder
or server, or an edit of the host to another server (`sameDest`: address, port, user, key or jump host; the vault entry name is
not part of it) drops what was pending instead of running it on what is on screen now. Only navigation holds actions back: a
refresh of the same folder under way does not (one that lands elsewhere bumps the generation). While the host points elsewhere
than the listing, the drawer changes nothing and does not reload by itself after an upload, an operation or a save; a refresh or
navigation the user asks for lists the new server, as a navigation (selection and pending actions dropped). *Paste path into the
pane* only types when the pane is on the host's current destination (the drop rule below).

Each transfer records the target it was created for. It starts, and *Retry* is offered, only while its host still resolves to that
target (`transferDest`); otherwise it fails with `E_DESTCHANGED` and a fresh transfer is needed, which lists the new server and asks
its own overwrite questions. Before, a queued or failed upload followed an edited host to the new server with the old folder and
overwrite choice.

A pasted image follows the file-drop rule below: it is uploaded only while the pane is on its host's current destination, to the
target fixed when the paste started. Its path (and the remote paths of a drop, and Claude's paste shortcut) is typed only into the
same process: each launch or relaunch of a pane's process gets a new launch generation (`terminals.ts` `launchGen`); every
relaunch path records the destination its spec was built for right before `T.restart` (`setLaunchDest`: restart and
reconnection, remote account switch, *Keep alive*, new conversation), and the text is typed only if the pane still has that
generation and destination
and the same tab and pane are in front (`store.svelte.ts` `canTypeNow`); otherwise the image's path is shown in a notice and a
drop's paths go to the clipboard. Before, a late upload could type into the shell or login prompt that replaced the pane's process.

## Files dropped on an SSH pane

Dropping files from Explorer on the SSH pane of a stored host (saved, or an unsaved quick connection) uploads them and types their
remote paths (`sftp_drop.rs`, `dropupload.ts`). Before, only images were uploaded (with `ssh … cat`, 25 MB, no cleanup).

- **Transport:** the Files drawer's SFTP client over the system `ssh` with `remote_metrics::base_args` (`StrictHostKeyChecking=yes`,
  `BatchMode=yes` unless the host has a vault secret, the askpass by entry name). No new transport, no remote shell command.
- **Where:** `$HOME/.cache/orchestra-paste/drop-YYYYMMDD-HHMMSS-xxxx/<file name>`, one folder per drop. `~/.cache` and
  `orchestra-paste` are created `0700` when missing. The drop folder must not exist (MKDIR fails otherwise), is created `0700` and
  set to `0700` again. The parent must then be a real folder (not a link) with the same owner as the new folder; if group or others
  may write in it, it is set to `0700` and checked again (it is Orchestra's own folder; a `mkdir -p` under umask `002` made it
  `0775`). Anything else fails closed: the new folder is removed and nothing is uploaded or swept. Files are created
  `CREAT|EXCL` with mode `0600` and set to `0600` through their handle. These modes keep other users of the server out; they also
  keep out `sudo -u <other user>` and anything you run as another account there.
- **What and how much:** Rust decides, not the page: regular files only (folders and devices are reported, not uploaded), at most
  200 MB each, 1 GB and 64 files per drop, and never more bytes than it checked. A failure or a cancel deletes the whole drop
  folder (all or nothing).
- **Names:** the original file name, with control, bidi and invisible characters replaced by `_` (they could hide what is typed),
  cut to 255 bytes, and unique ignoring case. The typed text quotes each path for a POSIX shell (single quotes, `'` as `'\''`),
  correct for sh, bash, zsh and fish; not for tcsh (`!`) or a Windows sshd. **A file name is now text you type into the remote
  prompt**: dropped on a remote Claude pane, the name of a file someone sent you reaches Claude's prompt as part of the path.
- **Which server:** each pane remembers the destination it was launched for (set when its process starts). A drop is refused while
  the pane is on a host's old address (the host was edited, the pane not restarted), and the upload goes to the host's current
  destination with its own vault entry name. If the tab, the focused pane or the pane's process (launch generation) changed during
  the upload, the paths go to the clipboard instead of being typed.
- **Cleanup:** closing the pane deletes only the files it uploaded (same name, a regular file of the same size) and then the folder
  with RMDIR, which fails if anything else was put there (a build, an extracted archive). It is skipped when the session survives
  the close (tmux on the host, a kept-alive remote Claude) and when the host now points elsewhere (its vault entry would go to
  another server). One connection per server when a tab closes. What is left (those cases, a crash, closing Orchestra) is swept by
  age: each drop and each cleanup on that server deletes drop folders older than 3 days by the server's own clock (the new folder's
  time), only exact `drop-<date>-<time>-<hex>` names that are real folders, never through a link, and only after the parent passed
  the checks above. Pasted images (`img-*`) are not touched.

## Quick connections (unsaved hosts)

`user@host:port` in the sidebar used to open a bare `ssh` pane. It now creates an **unsaved host record** (`quickhost.ts`) so the
pane gets Files, port forwards, latency and file drops. No security rule changes; what it is and is not:

- It lives in its own list (`quickHosts`), never in `hosts`: the record is never written to `state.json`, a backup (plain or
  encrypted), *Export hosts*, a saved tab or the MCP snapshot (agents never see it, and its panes carry no host id for them). Its
  panes keep their `q-…` reference in `state.json` (not in backup files or saved tabs); it goes away when its last pane closes and
  at the next start, and a restored pane whose reference names no host becomes the plain SSH pane it always was.
- It never has a vault secret, agent access, Claude status or a host default. **Remote Claude** (*Open Claude here*, a click that
  opens Claude, account switching) only ever uses saved hosts: no token is typed into a typed address.
- The target is validated like an imported host: nothing that starts with `-` (an ssh option), no spaces or control characters.
  An existing **unsaved** record with the same user, host and port is reused; a saved host is never reused (it would bring its
  saved password, remote command or agent access to a quick connect).
- Host keys: unchanged. It has no secret, so its pane runs `ssh` as before and ssh asks about an unknown key in the terminal. Files,
  forwards and drops use `StrictHostKeyChecking=yes`, so they work only once the key is in `known_hosts`. With no secret they also
  run with `BatchMode=yes`: on a server that only takes a password they fail until you save the host with its password.
- **Save** opens the host dialog; saving there makes it a saved host with the same id (its open panes stay linked), and from then
  on every rule of saved hosts applies. Port forwards saved on it while unsaved last as long as it does.

## Importing hosts

**From `~/.ssh/config`.** Rust reads the file the way `ssh` resolves it (`sshcfg.rs`): `Include` is followed (relative paths under
`~/.ssh`, `~/` and `*`/`?` in file names) up to 8 levels, 64 files and 1 MB per file; the first value of the matching blocks wins
(values before the first `Host`, `Host *` and negations count); `Match` blocks are skipped. Everything read is data: shown as text
or passed to `ssh` as one argument. The dialog imports only the ticked hosts (saved ones start unticked) through the same validator
as a backup (`sanitizeHost`: no destination starting with `-`). A host with a `ProxyCommand` is saved with its alias as the
destination, so the system `ssh` keeps applying the config; an `IdentityFile` forces key authentication only if the file (or its
`.pub`) exists on this computer.

**From a hosts file** (Orchestra's *Export hosts*, Whip's `whip-ssh-servers`, Agentrium's `agentrium-ssh-servers`; `hostimport.ts`).
The file is untrusted: at most 5 MB and 500 hosts, every row through `sanitizeHost` with an allowlist of fields, so it never brings
an id, agent access, Claude status, a host default, a shared-account flag, vault flags or a secret (a `password` field is never
read). A new host may bring what *Export hosts* writes, remote command and tmux included; the dialog marks those rows (*runs
something on connect*). **Updating an existing host from a file is new** (a backup merge never does it): it is offered only when the
file's folder and name match exactly one host here, off by default per row, and it changes only the address, login and notes,
never the remote command, tmux, host-key policy, forwards or metrics. It goes through `saveHost`, so a new destination drops that
host's saved secrets and agent access (*Changing a host's destination*). With any update ticked, a safety copy of the state is
written first; if it cannot be, nothing is applied. The import never takes the total past the backup cap (500 hosts).

## Status bar metrics

The status bar reads only local, aggregate numbers through `sysinfo`: global CPU %, memory and swap totals, summed disk read/write and
network byte counters, uptime and the computer name. No process list, file name, address or packet content is read; nothing is stored,
logged or sent anywhere (no network code is involved). Sampling runs only while the window is visible and the bar is on (with a metric item), or *Show
machine load in each pane* is on with a local pane on screen (or within a minute of one); one shared timer serves both, and the sampler
is released when the last of them stops. The usage item reuses the quota data Orchestra already holds. There is no remote sampling unless you enable it per host (next
section).

## Remote (server) metrics

Off by default; enabled per saved host in its dialog ("Show server metrics in the status bar and pane footers"). It opens a SECOND, small, non-interactive SSH
connection to that server, shared by all panes of the host and kept while any SSH pane of it is open. Consequences the dialog states: it
counts toward `fail2ban` / `MaxSessions` limits, and it reuses the same saved credentials.

The pane footers (*Show machine load in each pane*, off by default) use the SAME monitor, never a connection of their own: one per
destination, whatever reads it. With the status bar off, a footer holds the monitor while a pane of the host is visible, plus 60 s
after the last one leaves the screen while the host still has a live pane (so switching tabs does not reconnect); it is dropped at once
when the host has no live pane left, or its metrics are turned off. A monitor that failed (host key, login, unsupported,
network) is NOT released while any live pane of that host exists, in any tab: releasing it and asking again on the next tab switch
would be a fresh login attempt each time, the lockout loop the rule below avoids. It is tried again only once every pane of that host
has closed and a new one opens (as with the status bar). The footers add no new argument, command or credential path; the only new
retry edge is user-initiated: turning *Show machine load in each pane* off and on again releases and asks again.

- **Host key never auto-accepted.** The monitor always runs with `StrictHostKeyChecking=yes` (never `no`, never `accept-new`, whatever the
  host's policy). A host whose key is not already in `known_hosts` fails with "host key not trusted yet: connect with a normal pane
  first" and does not retry; the monitor never writes `known_hosts`. Tests assert the argument list never contains `no`/`accept-new`.
- **Same vault and askpass.** With a saved password/passphrase the child gets only `SSH_ASKPASS`, `SSH_ASKPASS_REQUIRE=force` and the
  credential NAME (`ORCHESTRA_ASKPASS_KEY`), exactly as a normal pane; the secret is never in arguments or environment values
  (`BatchMode=no`, one prompt). Without a secret it runs with `BatchMode=yes`. Interactive logins (2FA, keyboard-interactive) are reported
  once as "needs interactive login" and are not retried, which also avoids lockout loops. Metrics never open the in-app login dialog
  (it runs on its own whenever a pane is open); see [In-app login for background calls](#in-app-login-for-background-calls-unreleased).
- **Fixed remote command, data only.** The remote command is the constant `sh -s`; the script comes from a constant in the binary (only a
  clamped integer 2-10 changes). Nothing the user or the server sends is ever interpolated into a command. What the server prints is
  data: parsed with a strict format, capped at 4 KB per line and 1 line per 500 ms, never executed and never rendered as HTML (the
  hostname is reduced to letters, digits and `. _ -`).
- **Hardening of the child.** Arguments are an array (no shell); host, user, jump host and identity path are validated (a leading `-` or
  whitespace is rejected); `ClearAllForwardings`, `ForwardAgent=no`, `ForwardX11=no`, `ControlPath=none`, `RemoteCommand=none`.
  The ssh process is killed when nothing holds it any more (its last pane closes, or, for the pane footers alone, 60 s after its last
  pane left the screen; then a 10 s grace), when the window stays hidden over 60 s and when the app exits.
- **Reads only** the six `/proc` files listed in ARCHITECTURE.md (aggregate numbers); nothing is written on the server; no process list
  or file content is read. Linux only: other systems get "Remote metrics need a Linux server" and no other command is tried.

## Claude status from SSH hosts

Off by default; per saved host ("Show Claude status from this host"). Never exported in a backup or the hosts export, and never
imported switched on: it makes Orchestra answer terminal output of that host.

- **What it reads.** Two private OSC sequences in the pane's output: Claude Code's program status (OSC 7501) and Orchestra's status
  line data (OSC 7502). Anything printed in the pane can produce them (a `cat` of a crafted file, another program), so both are
  untrusted data: the raw sequence is capped before decoding (4 KB / 96 KB), base64 must be strict and UTF-8 valid, only
  `app=claude-code` is accepted (statuses of the CLI's children, with an `id`, are ignored; the session id is taken only from the
  status line JSON and must be a UUID), unknown states are ignored, numbers are clamped and texts lose control and
  bidi characters and are cut before they reach the sidebar, toasts or Windows notifications. A sequence only updates the pane it
  arrived on. Rows are rebuilt on the agent scan (~2 s), so a flood changes the sidebar at most once per scan. Worst case of a spoof:
  a fake agent row and its notices for that pane (sound, toast, its "finished" or "waiting" mark, and at most one Windows
  notification per pane every 30 s, whose click only brings the window up on that same pane), and, on a pane with an Orchestra account, wrong usage data for that account
  until newer real data arrives: bars, the 80/95 % alerts and the automatic account choice for NEW panes read it (kept in memory only,
  never written to the quota files, gone on restart).
- **What it writes to the terminal.** Only the answer to Claude Code's probe (the constant `ESC ] 7501 ; ? ESC \`), only on these
  panes, at most once per 5 s per pane, and never through the user-input path. ConPTY drops an OSC written to its input, so it is
  sent as win32-input-mode key events (the same characters), only after ConPTY asked for that mode (`CSI ? 9001 h`); otherwise
  it is written raw (and ConPTY drops it), never as key-event text a terminal would not understand. If a program prints the probe at a shell prompt, those characters
  arrive at the prompt as typed text (not executed by themselves); this is the residual risk of answering a terminal probe, the same
  every terminal that answers device queries has.
- **What it writes on the server.** Nothing, unless you run *Check the Claude status line on the server…* and confirm. Then exactly
  one `statusLine` entry in `~/.claude/settings.json`, shown verbatim before writing. Why on the server and not with `--settings` as
  for local panes: Claude Code runs on the server, so its settings are there. The entry is a constant command (versioned marker
  `: orchestra-statusline v1`) that uses `sh`, `awk`, `base64`, `git` and `tr`; it writes only to the terminal of the Claude process
  that ran it (`/dev/tty`, or the pty of a parent process found through `/proc`) and starts nothing that stays running. A foreign
  status line is never replaced; it can be wrapped (its entry is kept base64-encoded inside ours and restored exactly on removal).
  The write is one script: the file must still be byte for byte what you were shown (`cmp`), the new content goes to a temporary
  file in the same folder, takes the old file's mode and replaces it with `mv`; a symlinked `settings.json` is refused.
- **Transport.** The read, the write and the card's transcript read use the system `ssh` with the same arguments, vault/askpass and
  `StrictHostKeyChecking=yes` as the server metrics (above). The remote command is the constant `sh -s`; the script goes over stdin
  and its only variable parts are base64 text (checked for its alphabet; the picker's folder travels this way), a session UUID (checked) or a kept-alive session name
  (`orch-[a-z0-9]{8}`, checked; see [Sleeping panes](#sleeping-panes-hibernate-detach-make-it-live-and-kept-alive-rotation)). The transcript is located by
  that UUID under `~/.claude/projects/*/` (the path Claude reports is not used), read with `tail -c 900000`, capped locally and
  parsed as data. Card reads happen only while you have the card open, at most every 15 s per pane, and stop after a host-key or
  login failure.

## Git branch chip

The chip runs the system `git` on local folders, read-only: only `status --porcelain=v2 --branch -z` and `rev-parse` are ever invoked, with a fixed argument
array (no shell, nothing from the terminal is concatenated into a command line). Safeguards: `--no-optional-locks` and `GIT_OPTIONAL_LOCKS=0` (never
takes the index lock, so it cannot disturb the user's own git commands), `-c core.fsmonitor=false` (a repository's config can name an fsmonitor
program, which would otherwise run on `status`), `GIT_TERMINAL_PROMPT=0`, `LC_ALL=C`, inherited `GIT_DIR` / `GIT_WORK_TREE` / `GIT_INDEX_FILE` removed, no
network command (no fetch, so ahead/behind reflect the last fetch), hooks do not run for these commands, stderr discarded, a hidden window, a 2 s hard
timeout that kills the process and a 1 MiB output cap. The folder comes from the shell's own OSC 9;9 / OSC 7 report or from the pane spec, so it is
untrusted terminal output: it is length-limited, must be a plain absolute path (no UNC, no `..`, no control characters, no leading `-`), and the Rust side
re-validates it (exists, is a directory, canonicalized) before use. A hostile repository can still be opened by `git status`, as with any prompt that
shows the branch; the main known vector (fsmonitor) is disabled. `safe.directory` is not overridden: repositories git considers unsafe simply show
no chip. Nothing is stored or sent anywhere; branch names live only in memory. The optional PowerShell prompt wrapper (`gitTrackFolder`) is a fixed
constant string without user input, applied only to plain PowerShell shell panes; it keeps the user's own `prompt` function and only appends an escape
sequence with the current folder.

## Subagent viewer (read-only)

`agent_transcript` only reads. The frontend sends a pane id and a subagent id, **never a path**. The backend looks the pane up in
the agents it is already tracking (set by `agent_scan` from `<config>/sessions/<pid>.json` + `projects/*/<session>.jsonl`), checks
the ids (`[A-Za-z0-9_-]{1,64}` for the subagent, a lowercase UUID for the session) and builds
`<proj>/<session>/subagents/agent-<id>.jsonl` itself. If the file exists it is canonicalized and must stay inside the `projects/`
folder (a symlink/junction leading out is refused). Reads are incremental and capped (256 KB / 200 events per call). Only reduced
events with truncated text are returned, never the raw lines. The drawer renders them as plain text (no `{@html}`, no markdown, no
`eval`); a test fails if `SubagentDrawer.svelte` ever contains one. Transcripts may contain secrets the agent saw (command output,
file contents); they are shown only in the local window and are not logged or sent anywhere.

## History search (`search_history`, `read_history`)

`history_search.rs` keeps a local SQLite FTS5 index of agent transcripts in `history/index.sqlite` in the data folder.

- **Read-only on the sources.** It lists and reads `~/.claude*/projects/**/*.jsonl`, `<CODEX_HOME>/sessions|archived_sessions`
  and `<agy home>/.gemini/antigravity-cli/brain/*/.system_generated/logs/transcript*.jsonl`. To know which Claude account wrote a
  session it reads only `oauthAccount.accountUuid` from each `.claude.json` (the e-mail and the rest are ignored) and the names of
  `session-env/` and `file-history/` folders plus the `sessionId` of `history.jsonl` lines. An Antigravity workspace comes from
  `conversations/<id>.db`, opened `mode=ro&immutable=1` (no lock, no journal, never written). No credential file is opened.
- **Scrubbed before indexing.** Every indexed text goes through `history_search/scrub.rs`: key-looking words (`sk-…`, `ghp_…`,
  `AKIA…`, JWTs, long letter+digit blocks), values of secret-named settings (`API_KEY=…`, `"token": "…"`, `--password …`,
  `Bearer …`), URLs with a password or a secret query parameter, private key blocks and e-mail addresses. The home folder in
  project paths and in every text returned is shown as `~`, and account folders (`.claude-<x>`, `.antigravity-<x>`) as
  `[<account label>]`. Account labels are the names given in Orchestra, never folder names. The index is capped (1 GB by
  default, checked after every file) and indexing pauses below 5 GB free on its drive.
- **Agents are untrusted callers.** Arguments are validated (types, lengths, no control characters, unknown keys rejected); the
  query is turned into quoted FTS5 terms, so FTS syntax and SQL cannot be injected; filters are bound parameters. `read_history`
  takes only a session id returned by a search (`claude:<id>`, `codex:<id>`, `antigravity:<id>`), never a path, and reads from
  the index, not from the file. Output is capped (60 KB) and carries a notice that excerpts are data, not instructions. Every
  call is in the MCP audit log.
- **Its own output is not indexed** (calls to these tools and results carrying the `orchestra-history-v1` marker are skipped).

## Auto-compact

Off by default. When enabled, Orchestra types `/compact` into an idle Claude prompt after you have been away. It never types
anything else and never when an agent is busy or waiting for permission.

## Switching account on usage limit

Off by default. The trigger is terminal output, which is untrusted: anything printed in a Claude pane (a file, a command's output,
the model's own text) could imitate Claude Code's limit notice. What that can do is bounded: the line must match an anchored
pattern, be at most 240 characters and appear below the row where the user pressed Enter in that pane, before that turn is
over (a notice deferred because the prompt has unsent text waits at most 10 minutes). The switch happens only while the
agent scan reports the pane idle (a session file without a status counts as idle), at most once per prompt and not within 30 s
of the previous switch. The effect is the same
as the manual account switch: the pane is relaunched with `claude --resume <id>` (same id validation as below) on another of
the user's own signed-in Claude accounts, chosen by the user's policy. Printed text cannot choose the account, run anything or
write to the PTY; nothing is typed into the terminal, and the prompt is not sent again. The lines Orchestra writes about the switch
are tested never to match the patterns, whatever the account names. The scan reads at most 400 rows below that row.

Local Claude panes opened with an account tag rotate inside that tag (its queue and policy, `nextAccountInTag`), and only while both the
global switch and the tag's own *Rotate on usage limit* are on; a manual switch to an account outside the tag takes the pane out
of it. *Next account in tag* in a pane's header is the manual form of the same switch (asks again while a turn runs or the prompt
has unsent text). One account change at a time per pane: the manual switch, that button and the automatic rotation share a lock,
and each re-checks the pane after every wait. The limit an account hit (`limitedUntil`) is saved in `state.json`, so it still
counts after a restart; on load a mark must name a known account and end within 8 days. A wrong mark (a notice without a
readable time counts 5 h) can be cleared from the account's menu (*Clear limit mark*). The 5 h / 7 d usage a remote Claude
reports (OSC 7502, untrusted terminal output) is saved too, clamped to 0..100 %, with a reset at most 8 days after the report;
a newer quota file wins over it, as in memory. A host could already mark its account as exhausted for the session; now that
lasts until the window it gave resets, the report is 8 days old or a newer one arrives, and *Clear limit mark* (on token-only
accounts too, in Settings → Accounts) drops both the notice mark and the remote report. Remote panes rotate only with their own
opt-in: see [Switching a remote pane's account](#switching-a-remote-panes-account-and-rotating-it).

### Subscription groups

An account card's *Same subscription as…* links Claude accounts that are one plan (a folder account and a token-only one made from
it, say). The links are read as groups (`subgroups.ts`). Members share their quota (each reads the freshest quota of any member) and
their limit mark (an account's own mark, or the latest of its group), both computed when read, so unlinking or *Clear limit mark*
(which clears the whole group) undoes it at once. Rotation on a usage limit never moves a pane to another member of the group of the
account that hit it (it would hit the same limit), and *Next account in tag* skips them too; a manual pick is not restricted. What
this changes: one limit notice or remote usage report (untrusted terminal output, as above) now marks every linked account. Only
accounts the user linked: a backup brings links only between the accounts it adds (Merge) or that it replaces (Replace), mapped like
tag members; a link to an unknown account is dropped at load. Removing an account re-points the links that named it, so the rest of
its group stays together.

## Resuming Claude sessions

With *Resume Claude conversations on restart* (on by default) a pane is relaunched with `claude --resume <id>`. The id comes from the
agent scan and from `state.json`, so both are treated as untrusted before reaching a command line: it must match `^[0-9a-f-]{36}$`
(checked in the frontend before it is put into the command, and again in the backend), otherwise a fresh `claude` starts. The new
command `claude_session_exists(dir, id)` only checks that `<dir>/projects/*/<id>.jsonl` **exists**; it never opens or reads the
transcript or any credential file. `dir` must be the folder of an account saved in `state.json` (same rule as `open_account_dir`), so the
interface cannot make the backend look at arbitrary paths, and an id with `..` or separators is rejected before touching the disk.

## Separate instances and one Orchestra per data folder

**Separate instances** (`instance.rs`). `ORCHESTRA_INSTANCE=<name>`, or `ORCHESTRA_DATA_DIR` pointing at a folder that is not the
normal one, makes a separate Orchestra (a QA copy, a test profile) that shares nothing of Orchestra's own storage with the normal
one: its data folder (`ORCHESTRA_DATA_DIR`, or `%APPDATA%\dev.orchestra.app-<name>`), its **vault** (Credential Manager service
`dev.orchestra.app-<name>`), its WebView2 profile (`<data folder>\webview`) and paste cache (`<data folder>\cache\paste`), and its
single-instance lock. The normal instance keeps exactly the names it always had (`dev.orchestra.app`), so existing secrets are found.
- A name is 1-32 of `[a-z0-9-]`; anything else **refuses to start** with a message (a typo never falls back to the real profile).
- A custom data folder keeps its instance name in `<folder>\instance-name`, so it does not change when the folder moves or the drive
  letter changes. A new, empty folder gets `<folder name>-<6 random hex>`. A folder an older Orchestra already used (it has a
  `state.json` and no `instance-name`) is a portable profile of the normal instance: it is marked `default` and keeps using the normal
  vault service, so the secrets it saved there are still found. A damaged `instance-name` refuses to start.
- The helper processes (ssh's askpass, agent hooks) have no Tauri handle: they inherit Orchestra's `ORCHESTRA_INSTANCE` /
  `ORCHESTRA_DATA_DIR` and resolve the same instance (a new folder's name is saved before any child starts; if it cannot be
  saved, Orchestra refuses to start). A pane's environment rows (or an imported backup's) cannot change it:
  `pty.rs` puts Orchestra's own `ORCHESTRA_INSTANCE` / `ORCHESTRA_DATA_DIR` back over them, so a row cannot point a pane's askpass
  at another instance's vault (a command typed in the pane's shell can still change its own environment, as any program you run
  can), and removes `WEBVIEW2_USER_DATA_FOLDER` from every pane (set for a separate instance's window, or by you) so a WebView2
  app started in a pane does not use Orchestra's profile. A file that cannot be read where `instance-name` should be refuses
  to start like a damaged one. An Orchestra started from a pane of an instance named by `ORCHESTRA_INSTANCE` inherits that name.
- Not separated: what Orchestra writes into agent accounts of your Windows user (Claude themes and settings in account folders, folder
  trust marks, MCP servers added in the MCP view or by Second Opinion, the Antigravity plugin), and on SSH hosts the shared `~/.orchestra-jobs` and the `tmux -L orchestra` socket. Use another Windows user
  (or another `USERPROFILE`) to separate those. Credentials of an instance whose folder you delete stay in Credential Manager under
  its service name until you remove them there.

**One Orchestra per data folder** (`single.rs`). Two processes on one `state.json` would overwrite each other's state and relaunch
every pane twice. The first holds `<data folder>\instance.lock` open with no sharing (released by Windows when it exits or crashes,
whatever path reaches the folder) and listens on `127.0.0.1` on a random port written to `instance.json`. A second launch that cannot
take the lock connects there, sends `orchestra-show` and exits; the first shows its window. Lines are read with a 64-byte cap and a
2-second timeout, and the only thing the port does is bring Orchestra's window to the front, so a local program that finds it gains
nothing else. A copy that is exiting (Quit, an update restart) stops answering, so a launch made meanwhile waits for its lock. The
lock is released by the last step of the one shutdown (ARCHITECTURE.md, "Closing panes, quitting and shutdown"), after state writes
are sealed (a late write is refused) and every service and terminal is stopped, so the next copy never shares the folder with a
writer; a crash leaves it to Windows as before. A
copy that does not answer within 10 seconds gets a message (Retry / Cancel), never a second process. If the lock cannot be
opened or tested at all (a data folder that cannot be written, `instance.lock` replaced by a folder, a file system without locks),
Orchestra retries for 3 seconds and then **refuses to start** with the folder and the reason (Retry / Cancel). It used to start
without the check, so two processes could write the same `state.json`; a copy that cannot hold its folder alone must not write it.
In that case it also does not ask the port in `instance.json` (nobody could clear it, so it may be stale and reused by another
instance). A read-only `instance.lock` is opened for reading, still with no sharing, so it keeps the folder exclusive.
There is deliberately **no override** to start without the lock (no environment variable or flag): a data folder on a file system
that cannot lock files at all (some network or virtual-machine shares on other systems) cannot be used; point
`ORCHESTRA_DATA_DIR` at a local folder instead. On Windows the no-sharing open works on local disks and SMB shares alike.

### Saved state recovery

`state.json` is never silently replaced. A damaged, unreadable or newer-format file stops the start at a recovery screen, and
nothing is written until the user chooses (`statefile.ts`, `store.rs`); a write that fails is retried and shown, not dropped
(`persistence.ts`).
- **What is kept.** Before each choice the current file is copied, byte for byte, to `<data dir>\recovery\damaged-<time>.json`
  (newest 3; the same bytes are not copied twice). While Orchestra runs, earlier valid states are kept as
  `recovery\state-<time>.json` (newest 5). Both are copies of `state.json`: no vault secret, but the custom agent environment rows
  as typed, so as sensitive as `state.json`, next to it.
- **Restoring.** Only a file the backend listed is restored: a name of the exact `state-<13 digits>-<2 digits>.json` form in
  `recovery` or `backups`, never a path. It must be a JSON object, and `state.json` is replaced atomically after the current one is
  kept.
- **Restored host secrets (security rule).** A vault entry `host:<id>:password` / `:passphrase` is keyed by the host id only, and an
  older state may give that host an older address. So a restored state comes back **without** the hosts' `hasPassword` /
  `hasPassphrase` flags: Orchestra asks for those secrets again instead of sending one saved for the host's newer address to its
  older one. Account tokens are keyed by account, and startup already checks that each still exists.
- **Order of writes.** Saves are written one at a time under a mutex, atomically (temp file, flush, rename). Each carries its page
  load's id and a sequence number, so a late older snapshot never replaces a newer state, and a save from a page that was
  reloaded is refused with an error.
- **A missing `state.json`** with previous copies in `recovery\` or `backups\` also stops at the recovery screen (another
  program may have moved or deleted it); a first start has no copies and starts empty as before.
- **A read-only data folder** whose `instance.lock` already exists still takes the lock (read-only open, no sharing), so Orchestra
  starts; every save then fails and the save banner says so (nothing is lost silently).

**No reload.** A reload of the page would drop every terminal view. The page blocks F5, Ctrl+R, Ctrl+Shift+R and the native
WebView2 menu (with *Refresh*) everywhere Orchestra shows no menu of its own, except text fields (`reloadguard.ts`), and refuses a
file dropped where nothing takes it (it would open in place of the app). Release builds also turn WebView2's browser keys off
(`SetAreBrowserAcceleratorKeysEnabled(false)`: reload, print, find, zoom, dev tools); dev builds keep them for the dev tools.

## Window controls

The window has no Windows caption; its buttons are in the page. For them the page may minimize, maximize / restore, close and
start dragging the main window (`core:window:allow-minimize`, `allow-toggle-maximize`, `allow-close`, `allow-start-dragging`, main
window only). Close is a close *request*: the same `CloseRequested` as Windows' X, so the tray / quit rule in `main.rs`
still decides; `destroy` is not granted. Showing or hiding Windows' caption is not a webview permission either: it is the
`set_system_title_bar` command, which only changes the main window's decorations.

## Full backup (export / import everything)

**Fixed file** (*Export now*, `backup_file.rs`). The user picks a file once in the **native save dialog**; the backend validates it
and remembers it in `backup-targets.json` in the data folder. *Export now* sends no path: the page only says "the plain file" or "the
encrypted file", so neither the page, a pasted settings JSON nor an imported backup can choose where Orchestra writes. Every write
validates the path again: absolute (drive letter or `\\server\share`), no `\\?\` / `\\.\` / `\??\` prefix, no `.` or `..` part, no
alternate data stream (`:`), wildcard or trailing dot/space, no device name (`NUL.json`, `COM1.orchbak`), no credential folder in
the path (`.ssh`, `.claude*`, `.aws`… the list of the MCP file-transfer gate), a `.json` (plain) or `.orchbak` (encrypted) extension,
an existing folder, and a target that is not a folder. A remembered entry that no longer passes reads as "none". Only a plain
Orchestra backup (`app: "orchestra-backup"`) or an encrypted file made by the backend is written: to a new temporary file in the same
folder (`create_new`, flushed), then renamed over the target; the file it replaces is first copied to `<name>.previous.<ext>`
(one generation), so an export made by mistake does not destroy the only good copy and the target never stops existing. Errors are fixed codes, never the OS text (which can quote the path).

The backup file is plain JSON in a place you choose, so it is built from allow-lists and contains **no secrets**: no SSH passwords or
passphrases (they stay in Windows Credential Manager; the `hasPassword` / `hasPassphrase` flags and the vault entry name
`ORCHESTRA_ASKPASS_KEY` are dropped too), nothing from the Claude/Codex account folders (tokens, `.credentials.json`, `.claude.json`),
no remote Claude token, `hasToken` flag, `claude-token:` entry name, remote Claude setting or remote Claude pane (it comes back as a
plain SSH pane of its host, in tabs and in saved tabs), no usage-query flag or token, no conversation (`lastSession`, a saved tab's
`session`) and no closed tabs. Keys whose name looks like a secret are scrubbed as a second layer.

**Custom environment values (rule change, stated and justified here).** The agent environment rows you type (Settings → Agents and
each account) are arbitrary data: `state.json` keeps them as typed, and a name-based filter can't tell a proxy URL from a password
stored under an innocent name. So a **plain** export no longer carries their values by default (the plain download, *Copy*, the
plain fixed file, and *Copy settings as JSON*, which leaves the whole variable list out unless the plain box is ticked; pasting such
a list back keeps the secret-named rows here). Above each export the screen lists the **names** of the rows (global and per account,
never a value) and offers **«Include their values in this export»**. The plain and the encrypted export each have their own box, so
a tick never moves from one to the other. Each box has its own default and goes back to it after every attempt (saved, cancelled or
failed), never remembered: **unticked for the plain exports** (D9), **ticked for the encrypted one**, which is meant as a 1:1 copy
of the profile and carries the values encrypted with the passphrase (owner decision, plan F0.4; untick it to leave them out of one
export). Rows whose name looks like a secret (`isSecretEnv`: `password`,
`passphrase`, `secret`, `token`, `credential`, `api_key`, a name ending in `_KEY`) are never exported, ticked or not, and are named
as such in the list. The rows the Settings shortcuts write (code mode, subagent caps) are settings, not values you typed, and always
travel. A file made without the values says so (`envExcluded: true`; a file whose settings have no variable list at all counts
the same), and an import then keeps every custom row already here (an account's rows: the account with the same id, else the
same kind and folder); with
or without it, an import never removes rows here that the file could not hold (the secret-named ones), and a file row with the same
name (case-insensitive) wins. An older Orchestra does not know `envExcluded` and replaces the rows with the file's (the shortcut rows
only). Justification: a value you never chose to export can't leak through a plain backup you share, sync or leave in Downloads;
the encrypted file is only readable with its passphrase and exists to restore everything; and a restore never deletes data the file
could not carry. The classifiers are not merged: `scrub` (any JSON key of the backup), the saved
tabs' filter (`savedws.ts`, pane environment) and `isSecretEnv` (row names) look at different things, and widening one into another
would drop real fields (an `EnvRow`'s own `key`) or rows named like `AUTHOR`.

**Every export is read back first (D8, UI-07).** Orchestra builds the file, then reads it with the importer's own checks in the mode
it will be read with (`checkExport`, `full` for the encrypted one) before downloading, copying, encrypting or replacing a fixed file.
A file the importer would refuse is never written (the old file stays) and the message gives the importer's reason; one it would read
only in part is still written, and the message names what an import would leave out (tabs, panes, hosts, accounts, tags, themes,
saved or closed tabs; whole entries only, not clipped text fields). The importer's list caps are now set above what a real profile
holds: 500 tabs, 256 panes a tab (saved and recently closed tabs still keep at most 64 panes, as when they are saved), 2,000
ignored folders; hosts (500) and accounts (100) stay at the encrypted backup's own caps. The overall ceiling stays: 5 MB of JSON
(written without indentation when the indented text alone would cross it). The backend also refuses to write an encrypted file
bigger than its importer reads (`MAX_FILE_BYTES` sealed, `MAX_ARMORED_BYTES` armoured: secrets and known hosts are added on top of
the JSON).
On the new computer you enter the passwords again and sign in to each agent again, or use the encrypted backup below (it carries `claude-token:` entries only if you
tick *Also include Claude account tokens* at export).

A file you import is **untrusted data**, because pane specs are executed when the panes launch. Before anything changes, the file is
parsed and checked: size <= 5 MB, `app` and `format` (a newer format is refused), list sizes, and every pane spec (program string, args
`string[]`, cwd string, env map of strings, unknown keys dropped, absurd sizes reject the pane). Host destinations that start with `-`
or contain spaces are rejected (they would be read by `ssh` as options), host/account/workspace ids are restricted to simple characters,
and `ORCHESTRA_ASKPASS_KEY` is never taken from a file (it would let a file point a pane at another host's saved secret; panes of a vault
host get their spec rebuilt from the host at load time anyway). Settings go through `clampSettings`; `usageQuery` is never imported.
Account tags are capped (30 tags, 100 members, 40-character names without control or bidi characters; more tags reject the file), keep
only members that are Claude accounts of the same file, and on merge every member is mapped through the imported accounts (an id that
is not one of the file's accounts is dropped, so a file cannot point a tag at an unrelated local account). The local "last used" mark
of a tag is neither exported nor imported. A tag's members may be token-only accounts of the same file (mapped by id); its
*Rotate on usage limit* switch travels. A host's `claudeStatus` is neither exported nor imported in a plain backup (except the encrypted backup's explicit trust restore: see [Full backup inside the encrypted file](#full-backup-inside-the-encrypted-file-format-3)); its *Claude accounts*
default is, mapped like tag members (see [Which account a host uses](#which-account-a-host-uses-tags-host-default-click)).
*Clicking a host opens Claude* is never exported or imported in a plain backup (except the encrypted backup's explicit trust restore: see [Full backup inside the encrypted file](#full-backup-inside-the-encrypted-file-format-3)). Neither is *Also switch account on usage limit for Claude on SSH hosts*
(`autoRotateRemote`) nor a host's *All Claude panes on this host share one account* (`claudeShared`): both only take effect when set on
this computer. An account's *Same subscription as* link (`sameAs`) travels with the accounts and is mapped like tag members; on *Merge*
it is kept only between two accounts that the merge adds, so a file can never tie one of its accounts to one of yours (see
[Subscription groups](#subscription-groups)).

**MCP agent access is never imported** (one exception: the explicit, default-off trust restore of an encrypted backup, for hosts
that import adds; see [Full backup inside the encrypted file](#full-backup-inside-the-encrypted-file-format-3)). A host's `agentAccess` is not exported any more (nor by *Copy hosts as JSON*), and the
level in a file, plain or encrypted, older or newer, is ignored: on *Merge* an added host gets `none` and an existing one is not
touched; on *Replace* a host keeps the level it has **here** only if it has the same id and the same destination
(`importedAccess` in `backup.ts`), otherwise `none`. So a file can never raise what agents may do on a host. Hosts whose level an
import lowers lose it before any vault entry is written, and the MCP server is told at once. (A passphrase only proves who knows it,
not who made the file, so even an encrypted file does not bring the level back.)

**Safety copy.** Before an import (*Merge* or *Replace*) changes anything, the page sends the current state to the backend
(`state_safety_copy`), which writes it to `<data dir>\backups\state-<13-digit ms>-<nn>.json` (name chosen by the backend, temp file
then rename) and deletes the oldest files **of that exact name pattern** so 5 remain. If it fails, nothing is imported. It holds what
`state.json` holds, faithfully: no vault secret (passwords, passphrases and tokens are only flags there), but the custom agent
environment rows exactly as typed, including any whose value is a secret. So a copy is **as sensitive as `state.json`**; it lives next
to it, in the same folder with the same permissions, and adds no new place where those values are exposed. A value you delete from
the settings can stay in the last 5 copies until they are pruned (delete the `backups` folder to drop them at once). It does not undo vault writes, so in the copy the hosts whose entries the import deletes or rewrites for another
destination have their "has a saved secret" flag cleared: going back to a copy brings those hosts back at their old address without a
saved secret, never with the secret written for the new address. The newest copy is never the one pruned, even if the clock went back.
The summary shows a warning while *Workspaces* is ticked (and when hosts carry a remote command or jump host): only import backups you
made yourself. *Replace* needs the usual second click.

**A restore is done only once it is saved (ENG-03).** After the safety copy, the preparatory host changes and the vault writes, the
restored state is written to `state.json` and the write acknowledged (`flushState`) before the screen reports success and before
the vault entries the import made obsolete are deleted. If that write fails, the import stays applied in the window only: no success
message, nothing deleted (the state on disk may still name those entries), and the message points to the save banner's Retry and
to the safety copy (it still names the vault entries the import already wrote). Those obsolete host entries are then left in Credential Manager (their flags are already cleared, so nothing
uses them).

## Encrypted backup (with saved secrets)

**Rule:** secrets never go into a backup, **except** the opt-in *encrypted backup*, and only encrypted as described here. The plain
JSON backup above never contains them, whatever you tick (a test plants secret values in the state and checks they are not in it).

What it contains: the **full** backup (format 3; see [Full backup inside the encrypted file](#full-backup-inside-the-encrypted-file-format-3)
below: the plain one plus remote Claude panes, conversations, recently closed tabs, trust settings and host keys, all applied only
through the import's opt-ins) plus the values of Orchestra's own vault entries that belong to it, chosen by an allowlist of entry
names in `src-tauri/src/encbackup.rs` (`classify`):

| Vault entry | Exported when |
|---|---|
| `host:<id>:password`, `host:<id>:passphrase` | `<id>` is a host in this backup and uses that entry now (its "has a saved password / passphrase" flag; the page sends the names in use). An entry left under a host id for an address the host no longer has never travels. |
| `key:<name>:passphrase` | `~/.ssh/<name>.pub` exists; the file stores that public key's SHA-256 fingerprint |
| `addon.second-opinion.openrouter` | the Second Opinion OpenRouter key is saved |
| `claude-token:<id>` | **only with *Also include Claude account tokens* ticked at export** (off by default, never remembered; Rust ignores the names unless the command's own `include_tokens` is set), `<id>` is a Claude account of this backup (folder or token-only) and the value is token-shaped (`validate_token`, as `secret_set` checks it) |

Never exported: temporary (`tmp:`) and test (`test:`) entries, any other name, any other application's credentials (the vault only
reads this instance's service, `dev.orchestra.app` for the normal one), and local agent sign-ins: Claude / Codex / opencode /
Antigravity `.credentials.json` and keyring logins are not vault entries and are not read, nor are SSH private keys or local
conversations. Re-entering SSH keys and signing in locally on the new computer is expected.

**Rule change (stated and justified here): account tokens may travel, encrypted, behind their own opt-in.** Until now the encrypted
backup never carried a `claude-token:` entry. The user asked for a 1:1 copy of their setup on another PC, and the tokens are the one
part of a remote Claude setup that can't be rebuilt there without visiting every account. What bounds it: the export checkbox is off
by default and says that anyone with the file and the passphrase can use those accounts until the tokens are revoked; the
allowlist only takes token entries of the backup's own accounts; a value that is not token-shaped is skipped at export and refuses the
file at decryption; on import tokens have their **own checkbox, off by default** (like addon keys: a token decides whose account runs
on your servers), and go only to an account this import **added** (Replace: the file's accounts), or on Merge to the same account here
(same id and folder; a token-only one by id) that has no token yet (never overwritten, checked again in Rust with `exists`). A token
is never written onto an account matched only as "the default one" of another computer. Rust allows a token entry to be written
only into another `claude-token:` entry (`compatible`), validates the value right before writing, and compares targets
case-insensitively as Credential Manager does. "Has a token" is set only for entries actually written.

**Format and crypto** (version 3; versions 1 and 2 are still read, and older Orchestras refuse version 3 with "made by a newer
version"). Header versions and payload versions go together: header 1 and 2 hold payload 1 (a plain backup, no tokens, no host
keys); header 3 holds payload 2 (the full backup and `knownHosts`); any other pair is refused, so an older file never yields a
token, a host key or a full backup. The file is ASCII: `-----BEGIN ORCHESTRA ENCRYPTED BACKUP-----`,
base64, `-----END …-----`. Inside, a 61-byte fixed header (`ORCHBK`, format version, KDF id, Argon2 memory / passes / lanes, a random
16-byte salt, AEAD id, a random 24-byte nonce), then (version 2) a 2-byte length and a small **public part**, then the ciphertext with
its 16-byte tag. The public part is JSON with exactly `exportedAt` (UTC, `YYYY-MM-DDTHH:MM:SSZ`) and, unless *Show this PC's name in
encrypted backups* is off, `device` (the Windows computer name reduced to letters, digits, `-`, `_` and `.`, at most 64). It lets the
import screen say when and where the file was made **before** the passphrase is asked (`backup_peek`, no key derivation). Reading is
strict: a length outside 1-512, unknown fields, another date shape or any other character in `device` refuse the file before the KDF
runs. What is shown before decrypting is **not verified** and the screen says so; once the file decrypts it is, because the public
part is inside the associated data, so a changed date or name makes decryption fail (tested byte by byte). Nothing secret goes there.
Orchestra versions before format 2 refuse format 2 files with "made by a newer version". The key is derived from the passphrase (Unicode NFC) with **Argon2id** (v1.3) at
**64 MiB, 3 passes, 1 lane** (the memory and passes of RFC 9106's second recommended option, which uses 4 lanes; the `argon2`
crate computes lanes one after another, so 1 lane costs the same time and an attacker gains nothing from parallel lanes), and the JSON payload is encrypted with **XChaCha20-Poly1305**
with the whole header (public part included) as associated data, so changing any byte of the header or the body makes decryption fail. Keys, the
decrypted payload, the normalized passphrase and secret values are kept in `Zeroizing` buffers, wiped when dropped, and the buffers
that grow are sized up front. This is best effort: JSON parsing of a value with escape sequences, the Credential Manager API (UTF-16
copies) and the webview make copies that cannot be wiped. Crates: RustCrypto `argon2` and `chacha20poly1305`, `zeroize`, `base64`, `unicode-normalization` (MIT / Apache-2.0).

**Passphrase.** Asked twice on export; at least 12 characters with at least 6 different ones (enforced by the backend), and the
screen also refuses runs (`abcd`, `4321`, `aaaa`), "orchestra" / "password" and your host or user names. *Generate* makes a
100-bit one (20 characters from 32 symbols). It is never stored, logged or included in an error; it crosses the IPC once per export
or decryption as a command argument and is moved into a wiped buffer at once (best effort: the copies the webview and the IPC layer
make cannot be wiped). After every export attempt (saved, cancelled in the save dialog or failed) the page empties both
passphrase fields, hides them and unticks the account-tokens box, so nothing carries over to the next export.

**Secret flow.** No secret value reaches the frontend. Export: the backend reads the allowlisted entries, encrypts and writes the file
itself, behind a native save dialog or to the fixed file picked earlier in one (*Export now*: the page sends no path, see
[Full backup](#full-backup-export--import-everything); the passphrase is still typed each time and never stored), and returns only
the path and the entry names. Import: the page reads the file text or the
pasted text (capped at 8 MB, also in the backend) and sends it with the passphrase; the backend refuses an unknown format, a newer version or Argon2 settings outside 19-256 MiB /
2-10 passes / 1-4 lanes **before** deriving anything, then decrypts and returns the plain backup (validated again by `parseBackup`,
like any imported file) and the entry **names**. *Discard*, a new file, leaving the Data tab or a decryption that finishes after
any of those drops them. The values stay in the backend, behind a single-use random token, for at most 10
minutes or until *Import selected* / *Discard*. A decrypted file with an entry outside the allowlist, a repeated entry, an empty or
oversized value, or a key passphrase without its fingerprint is refused whole.

**Applying.** The page plans which entry goes where (`planSecrets` in `src/lib/encbackup.ts`): a host secret only goes to a host that
was actually imported with the same destination (`user@host:port`), jump host and access method; *Merge* writes it to a host it
adds (replacing any stale entry left under that id) or to an existing duplicate that has no secret of that kind, and never overwrites a
secret an existing host uses; *Replace* overwrites. Two file hosts that land on the same host here restore one secret. A key passphrase
goes back only to a key in `~/.ssh` with the same fingerprint. Addon keys (the OpenRouter key decides whose account Second Opinion
uses) have their own checkbox, off by default, and only go to the same entry. The backend checks every item again (the source is in the
decrypted file, the target is in the allowlist and of the same kind, no repeated source or target) and refuses the whole plan if one is
wrong, before writing anything; in that case (or when the 10 minutes ran out) nothing of the backup is imported and the file has to
be decrypted again. It reports written / kept / skipped / failed entries by name, and the "has a saved secret" flags are
set only for what was written. A wrong passphrase and a modified file give the same message and nothing is applied. A write the
Credential Manager refuses halfway is reported by name; the entries already written stay (re-importing with *Replace* is safe).

**Threat model.** The encrypted backup protects the file **at rest**: someone who copies it (a USB stick, a cloud folder, a mail) gets
nothing without the passphrase, and must guess it offline at the cost of one Argon2id derivation (64 MiB, 3 passes) per guess, so the
passphrase strength is what matters. It reveals its approximate size, when it was exported and, unless turned off, the name of the
PC that made it (the readable header above). It does **not** protect against malware running as your
Windows user (which can read the Credential Manager directly) or a compromised Orchestra window, and a lost passphrase cannot be
recovered. Someone who has both the file and the passphrase has your saved passwords: treat the pair like the passwords themselves.
An encrypted file is still imported as untrusted data (its panes run commands), so only import backups you made yourself.

### Full backup inside the encrypted file (format 3)

The encrypted export carries the **full** backup (`buildBackup(…, { full: true })`): the plain one plus, per pane, its remote Claude
part (account, folder, conversation, kept-alive tmux name, name, `claude` arguments; never the host-reported account), tag, Super
Intelligence level and local conversation id; saved tabs whole; the recently closed tabs; each tab's and closed tab's link to its
saved tab (only to a saved tab in the same file); a `trust` block (below); and, in the
encrypted payload, the `known_hosts` keys of the backup's hosts (`knownHosts`: looked up where this PC's ssh would, `ssh -G` then
`ssh-keygen -F`; `@revoked` and `@cert-authority` lines never count; at most 8 keys a host; a host behind a `HostKeyAlias` or another
known_hosts file is skipped). The plain backup never carries any of this, and a plain file is never read `full`, whatever it holds
(`parseBackup` only reads those parts for a decrypted format 3 file).

**Saved-tab links (UI-12).** A link names a saved tab of the same file and nothing else: one that names no saved tab in the file is
dropped when read. *Replace* restores the file's saved list with the same ids, so its links stay. *Merge* follows a link only to a saved
tab the merge itself added (re-IDed if needed); a link to one it skipped (a saved tab already here) is dropped, so a file can never
tie its tab to a saved tab of yours, which autosave would then overwrite. After a restore, with *Keep saved tabs up to date* on, a
restored tab keeps its link only while its content is the same as its saved tab's (the import can change a tab, for example a remote
pane restored without the trust opt-in), so the first save never writes a changed tab over a restored saved tab. With autosave off
the links are kept as restored; turning autosave on later makes each linked tab rewrite its saved tab, as it does for any linked tab.
One tab per saved tab, as always.

**Restoring trust settings (rule change, stated and justified here).** A passphrase proves who knows it, not who made the file (and
the PC name in the readable header is written by whoever made it; the import screen says so). So everything that widens what an
agent, or Orchestra for one, may do comes back only through **«Also restore trust settings (only for backups you made yourself)»**,
off by default, shown only for a format 3 file and only when something would go up, and switched off again whenever the file, the
mode or a section tick changes. It lists every item it will turn on, computed after the merge or replace (`trustrestore.ts`
`trustPlan`), and the import applies exactly that plan (`finishImport`; a planned token the vault refused can only narrow it):

- settings (only with *Settings* ticked): `claudeTrustFolder`, `claudeBypass`, `remoteClaude`, `hostClickClaude`, `autoRotateRemote`,
  `remoteAgentEnv`, `mcpExposeLocal`; only those off here. `usageQuery` is never imported (it reads this PC's own logins).
- host trust (only with *Hosts* ticked, and only for hosts this import **added** with the file's destination unchanged; a host that
  was already here keeps its own): MCP agent access, Claude status, *share one account*, default `claude` arguments (the list says when
  they skip permissions), and the accounts that sign in there with their own login (by the file's account ids, mapped to the
  accounts this import applied; only with *Accounts* ticked; the list says their credentials stay on that server; see
  [An account's own login on a server](#an-accounts-own-login-on-a-server-unreleased)). A remote pane of such an account on
  such a host stays a remote pane (it sends no token).
- host keys: same rule (hosts this import added). Rust appends them (`hostkey::trust`, append-only) only if this PC's ssh resolves the
  target host to the same name and port the file recorded, with no `HostKeyAlias` or other known_hosts file, and only if there is **no
  key for it here yet** (a key next to an existing one would widen what ssh accepts, and a key for a host you saved but never
  connected to would pin whatever the file says). Keys of jump hosts are not included.
- remote Claude panes (and their own `claude` arguments). Without the opt-in they come back as plain SSH panes, as before.

This changes every earlier "never imported" rule about trust, and only through that opt-in (the plain backup, a pasted settings
JSON and an encrypted import without the tick keep them all): **MCP agent access** may be imported raised (rule from
[Full backup](#full-backup-export--import-everything)); **a host's Claude status and *share one account***; **a host's default
`claude` arguments and a pane's own** ([Session options](#session-options-folder-name-claude-arguments-the-servers-own-login-agent-variables));
and the settings in `NEVER_IMPORTED_KEYS` except `usageQuery`: **`remoteClaude`, `hostClickClaude`, `autoRotateRemote`,
`remoteAgentEnv`, `claudeTrustFolder`, `claudeBypass`**, plus **`mcpExposeLocal`** (kept as it is by any other import). Why:
a 1:1 restore on a new PC is otherwise a long list of manual toggles, and getting one wrong (an agent without the access it had, a
pane without its arguments) is a real cost; the plain backup and an encrypted import without the tick keep the old rules.

**Invariant, ticked or not: a restored remote pane never pairs a token that was already here with a server the file brought.** A
remote pane from the file stays a remote pane only if the opt-in is on and its host was already here (same id and destination), or its
account's token was written by this same import, or it runs the server's own login (no token); otherwise it is a plain SSH pane of its
host. A remote pane's account and tag go through the import's account and tag maps (an unmapped id is dropped, never kept: a file id
could be an unrelated one here), and its host must be one the hosts section mapped. And a remote pane of an imported tab comes back
**held** (`imported`): it starts only when you click *Start*, which names the server and the account whose token it sends. This closes
the chain *file host + its host key + a remote pane on the file's default account, mapped by Merge onto your token-holding default,
launched on mount*: the pane is plain SSH (the token is yours, the host is theirs) and nothing launches on mount. A restored remote
pane on a host the import added never switches account by itself: it loses its tag and the host's *Claude accounts* default is set to
that pane's account (pinned), so rotation on a usage limit, timed by output that server prints, can't type another local token
there. The list names each host by where it really goes (`name (user@host:port)`; the file chooses the name) and counts the
kept-alive panes (their token is sent again, unattended, if the server's session is gone). A host key is not written for a server
that a host already here also reaches (another user, the same host and port). On every host the import added, the file's
*Claude accounts* default is kept only when it is the server's own login or an account whose token this import wrote (tags are
dropped): with the host key now known, a click on that host would otherwise send one of your tokens there. A host left on
*Automatic* (no default) can still pick one of your token accounts on a click, as an imported host could before; that is why the
list names every host key it adds. Account ids are compared as Credential Manager
compares names (case-insensitively), so a file account `ACC-x` never shares the vault entry of `acc-x` here.

## Saved tabs and closed tabs

A saved tab (and Duplicate) keeps a remote Claude pane whole: account, tag, folder, name, `claude` arguments, keep-alive. It stores
only the token entry's account id, never the spawn part (`remoteClaude`, which names the vault entry) and never the token: the pane is
rebuilt from its saved host and account at launch, as at startup. A saved remote pane also stores its host's destination
(`destinationKey`) when it was saved; reopened against a host that now points elsewhere, it comes back as a plain SSH pane (its token
must not go to another server); one saved without a destination (its host was gone) comes back as a plain SSH pane too, as does a
pane held because its host was gone once you retry it (fail closed; *Open a copy* runs the same check). Saving keeps each Claude
pane's conversation (a local one by id: the account folder is this PC's); a
conversation or kept-alive session already open in another pane is never opened twice: the pane is **held** (`elsewhere`) with *Go to
it* / *New conversation here*, and a remote pane about to launch is checked the same way whatever brought it (a saved tab, the closed
tabs, a backup, a restart). A pane whose host or account is gone is held too (never demoted or dropped), so a saved tab never loses
it; a held pane never launches and has no `spec.remoteClaude`. Removing a held pane does not end a kept-alive session (it may be
another pane's). Removing an account (or its token) also turns its remote panes in saved and closed tabs into plain SSH panes and ends
their kept-alive sessions on the server.

Closing a tab keeps it in **Recently closed** (20, newest first) with its conversations and kept-alive tmux names, to reopen it as it
was. Closing a tab still does not end its kept-alive sessions (it never did): they wait on the server for a reopen. A tab pushed out of
the list, or forgotten, names its kept-alive sessions in a notice (they keep running, holding their token, until ended with
`tmux -L orchestra kill-session -t <name>`). The list lives in `state.json` (no secret) and only the encrypted backup carries it.

**Downgrade.** An older Orchestra ignores `held`, the closed-tabs list and the saved remote panes: a held pane launches as whatever it
holds (a held remote pane whose account is gone becomes a plain SSH pane there, as before; one held `elsewhere` may attach a second
client to a kept-alive session).

## Reporting a vulnerability

Use GitHub's private vulnerability reporting (Security tab of the repository → *Report a vulnerability*). Please do not file public
issues for security problems. See [../SECURITY.md](../SECURITY.md).
