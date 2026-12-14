# Contributing to Orchestra

Thanks for helping. Orchestra is a small project with one maintainer ([@jonirulah](https://github.com/Jonirulah)), so small,
focused pull requests with a clear description are the easiest to review. For a big change, open an issue first so we can agree on
the direction.

By contributing you agree that your work is released under the [MIT license](../LICENSE).

## Setup

Requirements: Windows 10/11, Node.js 20.19+ or 22.12+ (CI uses 22), Rust stable with the MSVC toolchain, and the WebView2 runtime.

```powershell
git clone <your fork>
cd Orchestra
npm install
npm run tauri dev          # the real app, hot reload
npm run dev                # UI only, in a browser, demo mode with fake data (http://127.0.0.1:1420/)
```

Demo mode (`src/lib/backend.ts` returns fake data when Tauri is absent) is the fastest way to work on the UI. It cannot exercise PTYs,
SSH, the vault or the MCP server; use `npm run tauri dev` for those.

The country flags of SSH hosts need the DB-IP Lite databases, which are not in git (about 18 MB, new each month).
`npm run tauri …` (dev or build) fetches them first into `src-tauri/geoip/` (`pretauri`: `node scripts/geoip-update.mjs --keep-current --soft`):
no network at all while the ones there are this month's or last month's, and offline or on a bad download it prints one warning
and the build goes on. `npx tauri …` skips that hook: run `node scripts/geoip-update.mjs` by hand. The next Rust build embeds
them. Without them everything builds and works, just with no flags (cargo prints a warning and the real-database test is skipped).
`scripts/release.mjs` always runs the strict update and refuses a release without this month's (or last month's) files. `scripts/geoip-fixture.mjs`
regenerates the tiny test databases in `src-tauri/src/fixtures/`.

Low on disk space on `C:`? Point the caches elsewhere before building, for example
`$env:CARGO_HOME='D:\cache\cargo'; $env:npm_config_cache='D:\cache\npm'` (optionally `CARGO_TARGET_DIR` too).

To try the real app without touching your own data, start it as a separate instance: `$env:ORCHESTRA_INSTANCE='qa'` (data in
`%APPDATA%\dev.orchestra.app-qa`) or `ORCHESTRA_DATA_DIR` set to an empty folder. It gets its own data folder, Credential Manager
service (`dev.orchestra.app-<name>`), WebView2 profile and paste cache, a badge with its name, and runs next to your normal
Orchestra (`src-tauri/src/instance.rs`). Changing `APPDATA` does not isolate anything: Tauri asks Windows for the folder. The MCP
server prefers port 47821, so the second instance takes another one. Things Orchestra writes into agent accounts of your Windows user
(Claude themes, the Antigravity plugin) are not separated: use another `USERPROFILE` too for those.
For tests only, `ORCHESTRA_SSH_CONFIG` (and `ORCHESTRA_SSH_SYSTEM_CONFIG`)
make Orchestra read another ssh config for the *From ~/.ssh/config* list and the country flags (the flags pass the same file to
`ssh -G -F`); connections still use `~/.ssh/config`. They exist only in debug builds and in builds with the cargo feature
`e2e-ssh-config` (`npx tauri build -- --features e2e-ssh-config`, what `scripts/e2e-ssh-flags-ui.mjs` needs); `scripts/release.mjs`
refuses an exe that carries them.

The end-to-end scripts (`scripts/e2e-*.mjs`) take a **scratch folder**, and each run works in a new folder that it makes inside
it (`orchestra-e2e-<script>-<12 hex digits>`, with an ownership marker `.orchestra-e2e-workdir`; the script prints its path).
Nothing given on the command line is deleted: the only folders removed are those that earlier, finished runs of the same
script left in that scratch folder, recognised by their marker (a `--preflight` deletes none). A drive root, your home folder (or a
folder that holds it), the repository or any other git working tree, folders of accounts or configuration (`.claude*`, `.codex*`, `.gemini*`, `.ssh`…), a folder that holds
account files (`.credentials.json`, `auth.json`…), the account folder given to the same script, links (symbolic links,
junctions) and, on Windows, network shares, device paths (`\\?\…`) and names ending in a dot or a space are refused as the
scratch folder. `scripts/e2e-workdir.mjs` does it; a new e2e script must use it too
(`scripts/e2e-workdir.test.mjs` checks that every one does).

## Scripts and checks

| Command | What it does |
|---|---|
| `npm run dev` | Vite dev server on port 1420 (demo mode in a browser) |
| `npm run build` | Build the web UI into `dist/` |
| `npm run tauri dev` | Run the desktop app with hot reload |
| `npx tauri build --debug --no-bundle` | Debug executable without installer |
| `npx tauri build --bundles nsis` | Release build and NSIS installer |
| `npm run check` | `svelte-check`: TypeScript and Svelte types (a missing Spanish key is a type error) |
| `npm test` | `node --test` over `src/lib/*.test.ts` and `scripts/*.test.mjs` |
| `npm run i18n:check` | Dictionary parity, unused or undefined keys, hard-coded text heuristic ([i18n.md](i18n.md)) |
| `cd src-tauri; cargo test` | Rust unit and integration tests (real ConPTY, loopback HTTP, parsers, security checks) |

Run `npm run check`, `npm test`, `npm run i18n:check` and `cargo test` before opening a pull request; CI runs the
first three, `npm run build` and `cargo test`. Some Rust tests are `#[ignore]`d because they need real software (a real sshd, the
real `codex` / `opencode` binaries, live Claude sessions); run them by hand with `cargo test <name> -- --ignored` when you touch that
area, and say so in the PR. If `cargo test` fails because `orchestra.exe` is running and locked, use another target folder:
`$env:CARGO_TARGET_DIR='D:\cache\orchestra-target'`.

`npm run i18n:check` reports hard-coded text as warnings; keep the count from growing (`--strict` makes them fail).

## Code conventions

- **Files:** UTF-8 without BOM, **LF** line endings. Do not commit Latin-1 or CRLF files (set `git config core.autocrlf input` on
  Windows). Non-ASCII text (such as the Spanish dictionaries) must be valid UTF-8.
- **Where logic goes:** pure logic (settings, policies, parsers, formatting, decisions) lives in `src/lib/*.ts`, with no Svelte and no
  Tauri imports, so it can be tested with `node --test` and no DOM. Components stay thin. The Rust backend stays thin as well: it
  owns processes and files, the frontend owns the state.
- **Strings and i18n:** no hard-coded user-visible text. Every string is a key in `src/lib/locales/en/<area>.ts` **and**
  `src/lib/locales/es/<area>.ts` with identical `{vars}`. Key shape `area.component.thing`; no string concatenation; no plurals
  inside keys. Details: [i18n.md](i18n.md). Documentation and code comments are in English.
- **Settings:** new settings go through `src/lib/settings.ts` (type, default, validation and clamping). Imported data is untrusted.
- **Tests:** write tests with a *planted-bug mindset*: a test that cannot fail proves nothing. For anything security-relevant, plant
  the bug (break the check on purpose), confirm that the test fails, then restore the code. Cover the negative case (what must *not*
  happen) as well as the happy path. Tests for pure modules sit next to them as `src/lib/<name>.test.ts`.
- **Security rules** (full model in [SECURITY.md](SECURITY.md)):
  - Secrets (SSH passwords, passphrases, tokens) never go to `state.json`, logs, command-line arguments, environment values,
    backups, error messages or any command's return value. Only the vault entry *name* travels. The one exception is the opt-in
    **encrypted backup** (`encbackup.rs`): it may carry the values of the allowlisted vault entries, only inside the encrypted file
    (Argon2id + XChaCha20-Poly1305), written and read by the backend, never returned to the frontend; account tokens
    (`claude-token:`) only with that export's own opt-in; the plain backup still never carries a secret. Adding a vault entry to its allowlist is a security change: document it in
    [SECURITY.md](SECURITY.md#encrypted-backup-with-saved-secrets). The one exception to
    "environment values" is opt-in remote Claude: an account's `claude setup-token` token is typed by Rust into the pane's SSH
    session after a nonce handshake and ends up in the environment of that one remote `claude` process (never a local one); with
    their own opt-in, the agent variables travel the same way to the same process and nowhere else; see
    [SECURITY.md](SECURITY.md#remote-claude-opt-in-an-account-token-on-an-ssh-host) for how and for the residual risks.
  - Run child processes with an argument array, never through a shell string; validate anything that could be read as an option
    (a leading `-`, whitespace).
  - Treat files the user imports, terminal output, server output and agent transcripts as data: validate, cap sizes, never
    execute or render as HTML.
  - The usage query is the only code that reads a Claude OAuth token from Claude's own files. Outbound requests besides SSH are
    listed at the top of docs/SECURITY.md (update check, DNS for country flags, MCP view tests, and the opt-in usage query and
    Second Opinion). Remote Claude (opt-in) handles a pasted `claude setup-token` token from Orchestra's vault and only types it into an
    SSH session (`remote_launch.rs` / `pty.rs`); it reads no Claude file and makes no request of its own. Do not add another
    network call or another reader of tokens without discussing it first.
  - No telemetry.
- **Commits and PRs:** small, one topic each, with the reason in the message. Update [CHANGELOG.md](../CHANGELOG.md) for
  user-visible changes and the relevant `docs/` page (and `README.md` / `README.es.md` when a feature or limitation changes).

## Project layout

```
src/                 Svelte 5 app (components/) and pure TypeScript (lib/)
src/lib/locales/     en/ (base) and es/ dictionaries, one file per area
src-tauri/src/       Rust backend (pty, ssh helpers, vault, agents, quota, usage_query, mcp, git, metrics ...)
src-tauri/tests/     Rust integration tests
scripts/             i18n checker and its tests
docs/                Documentation (see docs/README.md)
```

See [ARCHITECTURE.md](ARCHITECTURE.md) for how the pieces fit together.

## Reporting bugs and vulnerabilities

Bugs and feature requests go through the issue templates. Security problems do **not**: follow [../SECURITY.md](../SECURITY.md).
