//! Claude Code on a saved SSH host, with an Orchestra account's `claude setup-token` token (opt-in, off by default).
//!
//! Nothing is installed on the server: the pane runs the system `ssh` with one remote command, a `sh -c '<script>'` built
//! here. The script runs `claude` in the requested folder, resuming the pane's conversation if its transcript exists.
//!
//! **How the token reaches the server.** Never through `ssh`'s arguments, never through the local environment of `ssh`
//! (so `SendEnv`/`SetEnv` cannot carry it), never in a file on the server, never through the frontend:
//!
//! 1. Rust makes a fresh nonce (16 bytes from the OS CSPRNG) for each launch and puts it in the script. `ssh` only sends
//!    the remote command after authentication, so nothing before the login (banner, password prompt) can know it.
//! 2. On the server the script first does what can fail without the token (PATH, `claude` installed, `cd` to the folder),
//!    turns the terminal echo off (and stops, without a marker, if it cannot), then prints the ready marker `ORCH-<nonce>`
//!    (written in two pieces in the script, so the command line never contains it whole) and reads lines until `<nonce>.`. A line `<nonce>:T:<token>` is the token; anything else (keys typed during the login) is
//!    skipped. Then the echo comes back, the marker line is erased, and the token is exported ONLY into the environment of
//!    the `claude` that the script `exec`s.
//! 3. The pane's PTY reader (`pty.rs`) watches the output for that exact marker ([`MarkerWatch`]), for at most
//!    [`WATCH_WINDOW`]. On the first hit, and only if that same session is still the pane's live process, it reads the token
//!    from the vault (Windows Credential Manager) and writes [`handshake_payload`] into the PTY. The watch fires once.
//!
//! The protocol (ready marker with a per-launch nonce, `<nonce>:T:` line, read until `<nonce>.`, echo off) is adapted from
//! Agentrium's `ssh_session.rs` (MIT, see THIRD_PARTY_NOTICES.md). This file is a fresh implementation for Orchestra.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Environment variable Claude Code reads a `claude setup-token` token from.
pub const TOKEN_ENV: &str = "CLAUDE_CODE_OAUTH_TOKEN";
/// Vault entries holding an account token: `claude-token:<account id>`.
pub const TOKEN_KEY_PREFIX: &str = "claude-token:";
/// How long a launch waits for the ready marker (password, 2FA and a slow `.bashrc` included). After that the token is never sent.
pub const WATCH_WINDOW: Duration = Duration::from_secs(10 * 60);

/// Characters that never go into anything interpolated in the remote script (quotes, expansions, history `!`, newlines).
const REMOTE_FORBIDDEN: &[char] = &['\'', '"', '$', '\\', '`', '!', '\0', '\n', '\r'];

/// What the frontend asks for, inside the pane's spawn spec. Only the vault entry NAME travels, never the token.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteClaude {
    /// Vault entry name, `claude-token:<account id>`. Exactly one of this, `server_login` and `login_account`.
    #[serde(default)]
    pub token_key: Option<String>,
    /// The server's own login: the `claude` already signed in on the server runs with no token (the handshake then carries only
    /// the agent variables). Asked for explicitly, so a spec that merely lacks a token entry is refused, never run this way.
    #[serde(default)]
    pub server_login: bool,
    /// The account's own login on this server (plan F6.1): `claude` runs with `CLAUDE_CONFIG_DIR` = [`login_dir`] of this account
    /// id, where Claude keeps the login the user made there. No token is sent and the vault is never read.
    #[serde(default)]
    pub login_account: Option<String>,
    /// Codex or opencode instead of Claude (plan F6.2, remote_agents.rs): only with `server_login` (each CLI's own login on
    /// the server). `session_id` then only names the kept-alive session's conversation mark.
    #[serde(default)]
    pub agent: Option<crate::remote_agents::RemoteAgent>,
    /// The agent's own conversation id when the pane knows it (resumed if it exists), checked per agent.
    #[serde(default)]
    pub agent_session: Option<String>,
    /// Folder on the server (`~`, `~/rel` or `/abs`).
    pub cwd: String,
    /// Conversation id (lowercase UUID) chosen by Orchestra: resumed if its transcript exists on the server, created otherwise.
    pub session_id: String,
    /// "Keep alive": the name of the tmux session (`orch-` + 8 lowercase letters/digits) Claude runs in on the server.
    #[serde(default)]
    pub tmux: Option<String>,
    /// Keep alive only, never saved by the frontend: `fresh` ends the existing session first (relaunch with the chosen account).
    /// Absent = attach to it if it is alive, create it otherwise.
    #[serde(default)]
    pub fresh: bool,
    /// Extra `claude` arguments chosen by the user (validated by [`validate_claude_args`]), after the conversation ones.
    #[serde(default)]
    pub args: Vec<String>,
    /// Agent environment variables (Settings -> Agents and the account's own), sent with the handshake, never saved by the
    /// frontend and never put on a command line (validated by [`validate_remote_env`]).
    #[serde(default)]
    pub env: Vec<(String, String)>,
}

/// Every tmux command of kept-alive panes runs on Orchestra's own tmux server (`-L orchestra`) without the user's config
/// (`-f /dev/null`): the user's hooks, plugins or extra panes can't move where the typed token lands.
pub const TMUX: &str = "tmux -L orchestra -f /dev/null";
/// Lines of history of a kept-alive session's pane (tmux keeps 2000 by default).
pub const TMUX_HISTORY: u32 = 50_000;

/// `orch-` and 8 lowercase letters or digits: the only thing that goes into a `tmux` command.
pub fn is_tmux_name(s: &str) -> bool {
    s.strip_prefix("orch-").is_some_and(|r| r.len() == 8 && r.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
}

/// The account id of a token entry (`claude-token:<id>` -> `<id>`): what a kept-alive session records as its account, so the
/// mark always matches the token that was actually sent.
pub fn account_of(token_key: &str) -> Option<&str> {
    if is_token_key(token_key) { token_key.strip_prefix(TOKEN_KEY_PREFIX) } else { None }
}

/// Any vault entry name that IS an account token, whatever its case (Windows Credential Manager matches target names
/// case-insensitively): the guards in vault.rs use this, never a plain `starts_with`.
pub fn names_token_entry(key: &str) -> bool {
    key.len() >= TOKEN_KEY_PREFIX.len() && key[..TOKEN_KEY_PREFIX.len()].eq_ignore_ascii_case(TOKEN_KEY_PREFIX)
}

/// `claude-token:` followed by a simple id.
pub fn is_token_key(key: &str) -> bool {
    key.strip_prefix(TOKEN_KEY_PREFIX).is_some_and(|id| {
        (1..=80).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    })
}

/// Prefix of the long-lived OAuth tokens `claude setup-token` prints (an API key, `sk-ant-api…`, is not one).
pub const TOKEN_PREFIX: &str = "sk-ant-oat";

/// A `claude setup-token` token: starts with [`TOKEN_PREFIX`], letters, digits, `-` and `_` only, so it can never break the
/// line protocol (no newline, no `<nonce>.`), the shell (no quotes or `$`) or a log line. Error texts never contain the value.
pub fn validate_token(token: &str) -> Result<(), String> {
    let ok = token.starts_with(TOKEN_PREFIX)
        && (20..=1000).contains(&token.len())
        && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err("That does not look like a `claude setup-token` token (sk-ant-oat...; paste it whole, without spaces).".into())
    }
}

/// Folder on the server. Only `~`, `~/<rel>` or `/<abs>`, without quotes, `$`, backslashes, backticks, `!` or control characters.
pub fn validate_remote_cwd(cwd: &str) -> Result<String, String> {
    let cwd = cwd.trim();
    let shape = cwd == "~" || cwd.starts_with("~/") || cwd.starts_with('/');
    if !shape || cwd.len() > 1024 || cwd.contains(REMOTE_FORBIDDEN) || cwd.chars().any(char::is_control) {
        return Err("Invalid folder on the server: use ~, ~/folder or /folder, without quotes, $, \\, ` or !.".into());
    }
    Ok(cwd.to_string())
}

/// The kept-alive mark (and report) of a session that runs the server's own login: not an account id (`@` is never in one).
pub const SERVER_LOGIN: &str = "@server";

/// Where an account's own login lives on a server, under the user's home: `~/.orchestra/claude-accounts/<account id>`.
pub const LOGINS_DIR: &str = ".orchestra/claude-accounts";

/// An Orchestra account id (as `isAccountId` in sshonly.ts): a letter or digit, then letters, digits, `_`, `.` and `-`, 1..=80
/// in all. So never `.`, `..` or an option.
pub fn is_account_id(id: &str) -> bool {
    id.starts_with(|c: char| c.is_ascii_alphanumeric()) && is_token_key(&format!("{TOKEN_KEY_PREFIX}{id}"))
}

/// How a remote Claude signs in. Exactly one per launch ([`credential`]): a pane meant for one never runs as another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cred<'a> {
    /// An account's `claude setup-token` token (`claude-token:<id>`), typed through the handshake, never on the server's disk.
    Token(&'a str),
    /// The `claude` already signed in on the server (its default folder).
    Server,
    /// The account's own login on this server (plan F6.1), kept by Claude in that account's folder there ([`LOGINS_DIR`]).
    Login(&'a str),
}

impl Cred<'_> {
    /// What a kept-alive session records as its account (`ORCHESTRA_ACCOUNT`): the account id, or [`SERVER_LOGIN`].
    pub fn mark(&self) -> Option<&str> {
        match self {
            Cred::Token(k) => account_of(k),
            Cred::Server => Some(SERVER_LOGIN),
            Cred::Login(id) => Some(id),
        }
    }
}

/// The spec's sign-in: exactly one of a token entry, the server's own login and an account's own login, each well formed.
pub fn credential(rc: &RemoteClaude) -> Result<Cred<'_>, String> {
    // Codex and opencode run with their own login on the server: never an Orchestra account's token or Claude login.
    if rc.agent.is_some() && (!rc.server_login || rc.token_key.is_some() || rc.login_account.is_some()) {
        return Err("Codex and opencode on a server use their own login there, never an account's.".into());
    }
    match (rc.token_key.as_deref(), rc.server_login, rc.login_account.as_deref()) {
        (Some(k), false, None) if is_token_key(k) => Ok(Cred::Token(k)),
        (None, true, None) => Ok(Cred::Server),
        (None, false, Some(id)) if is_account_id(id) => Ok(Cred::Login(id)),
        (None, false, None) => Err("A remote Claude pane needs an account token, the server's own login or the account's login on the server.".into()),
        _ => Err("Invalid remote Claude sign-in (exactly one of a token, the server's login or the account's login).".into()),
    }
}

/// The part of the inner script that prepares an account's own login folder on the server, before the marker (so a failure
/// never reaches the handshake). Ported from Whip (`claude_script_for`, the same author's app).
///
/// - `O` = `$HOME/.orchestra/claude-accounts/<id>`, made with umask 077 and `chmod 700` (its two parents too). Refused when
///   `$HOME` is empty or any of the three is a symlink (`mkdir -p` and `chmod` would follow it).
/// - `projects` is a link to the server's default `projects` (`${CLAUDE_CONFIG_DIR:-$HOME/.claude}/projects`), so every account
///   and mode (token, server login, own login) sees the same conversations: rotation and `--resume` work across them, and the
///   transcript lookup (done in the default folder) agrees with Claude. Anything else there stops the launch.
/// - `settings.json` is a link to the default one when nothing is there yet, so the user's settings on that server and
///   Orchestra's status line (Claude status, quota, kept-alive rotation) apply to this account too.
/// - Nothing else is written: Claude's own first run in that folder asks the user to sign in (and its usual first questions).
///
/// Only `O` survives (the `exec` line uses it); `C` is unset before the marker. Both are reserved agent variable names.
fn login_prep(id: &str, x: &str) -> String {
    let rel = format!("{LOGINS_DIR}/{id}");
    let mut s = format!("[ -n \"$HOME\" ] || {{ echo \"orchestra: HOME is not set on this server.\"; {x} 1; }}; ");
    s.push_str(&format!(
        "for O in \"$HOME/.orchestra\" \"$HOME/.orchestra/claude-accounts\" \"$HOME/{rel}\"; do [ -L \"$O\" ] && {{ echo \"orchestra: $O is a symbolic link; Orchestra does not use it for an account login.\"; {x} 1; }}; done; "
    ));
    s.push_str(&format!("O=\"$HOME/{rel}\"; C=\"${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}\"; "));
    s.push_str(&format!(
        "( umask 077; mkdir -p \"$O\" ) && chmod 700 \"$HOME/.orchestra\" \"$HOME/.orchestra/claude-accounts\" \"$O\" || {{ echo \"orchestra: could not create ~/{rel} on this server.\"; {x} 1; }}; "
    ));
    s.push_str("[ -e \"$O/projects\" ] || [ -L \"$O/projects\" ] || { mkdir -p \"$C/projects\" && ln -s \"$C/projects\" \"$O/projects\"; }; ");
    s.push_str(&format!(
        "[ -L \"$O/projects\" ] || {{ echo \"orchestra: ~/{rel}/projects is not a link to the Claude conversations of this server; move what it holds to $C/projects and remove it.\"; {x} 1; }}; "
    ));
    s.push_str("[ -e \"$O/settings.json\" ] || [ -L \"$O/settings.json\" ] || ln -s \"$C/settings.json\" \"$O/settings.json\"; unset C; ");
    s
}

/// The script that signs an account out of a server and removes its folder there (`remote_claude_logout`, run over the
/// no-terminal `sh -s` transport of remote_claude.rs, so it is not inside single quotes; the account id is the only variable
/// part). First it ends Orchestra's kept-alive sessions that run with this account's own login (`ORCHESTRA_ACCOUNT=<id>` and
/// `ORCHESTRA_SIGNIN=login`, on Orchestra's own tmux server only): a Claude still running there would write the folder again.
/// Then `claude auth logout` runs with that folder, the `projects` and `settings.json` links are removed AS LINKS (`rm -f`,
/// never followed) and the folder is deleted. If `$HOME` is empty, the folder or a parent is a link, or `projects` there is not
/// a link, nothing is deleted: the conversations are never touched. Answers `orchestra:nodir`, `orchestra:notours` or
/// `orchestra:removed` (after `orchestra:nologout` when `claude` was missing or its logout failed: the login may still be
/// valid at Anthropic), with one `orchestra:ended` per session it ended.
pub fn logout_script(id: &str) -> Option<String> {
    if !is_account_id(id) {
        return None;
    }
    let rel = format!("{LOGINS_DIR}/{id}");
    Some(format!(
        "[ -n \"$HOME\" ] || {{ echo orchestra:notours; exit 0; }}\n\
         for O in \"$HOME/.orchestra\" \"$HOME/.orchestra/claude-accounts\" \"$HOME/{rel}\"; do if [ -L \"$O\" ]; then echo orchestra:notours; exit 0; fi; done\n\
         O=\"$HOME/{rel}\"\n\
         if [ -d \"$O\" ]; then :; else echo orchestra:nodir; exit 0; fi\n\
         if [ -L \"$O/projects\" ]; then :; elif [ -e \"$O/projects\" ]; then echo orchestra:notours; exit 0; fi\n\
         if command -v tmux >/dev/null 2>&1; then\n\
         for s in $({TMUX} ls -F '#{{session_name}}' 2>/dev/null); do\n\
         case \"$s\" in orch-[a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9]) ;; *) continue;; esac\n\
         a=$({TMUX} show-environment -t \"=$s\" ORCHESTRA_ACCOUNT 2>/dev/null); m=$({TMUX} show-environment -t \"=$s\" ORCHESTRA_SIGNIN 2>/dev/null)\n\
         if [ \"$a\" = \"ORCHESTRA_ACCOUNT={id}\" ] && [ \"$m\" = \"ORCHESTRA_SIGNIN=login\" ]; then {TMUX} kill-session -t \"=$s\" 2>/dev/null; echo orchestra:ended; fi\n\
         done\n\
         fi\n\
         PATH=\"$PATH:$HOME/.local/bin:$HOME/.claude/local:$HOME/.npm-global/bin\"\n\
         CL=$(command -v claude 2>/dev/null)\n\
         if [ -z \"$CL\" ] && [ -s \"$HOME/.nvm/nvm.sh\" ]; then . \"$HOME/.nvm/nvm.sh\" >/dev/null 2>&1; CL=$(command -v claude 2>/dev/null); fi\n\
         if [ -n \"$CL\" ]; then CLAUDE_CONFIG_DIR=\"$O\" \"$CL\" auth logout </dev/null >/dev/null 2>&1 || echo orchestra:nologout; else echo orchestra:nologout; fi\n\
         if [ -L \"$O/projects\" ]; then rm -f \"$O/projects\"; fi\n\
         if [ -L \"$O/settings.json\" ]; then rm -f \"$O/settings.json\"; fi\n\
         rm -rf \"$O\" && echo orchestra:removed\n\
         exit 0\n"
    ))
}

/// What [`logout_script`] answered.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Logout {
    /// Signed out and the folder removed.
    Removed,
    /// The folder was removed, but `claude auth logout` did not run or failed.
    RemovedNoLogout,
    /// There was no folder for that account on the server.
    Missing,
    /// The folder (or its `projects`) is not what Orchestra makes: nothing was deleted.
    NotOurs,
}

/// Reads the answer of [`logout_script`] strictly (whole lines only).
pub fn parse_logout(out: &[u8]) -> Result<Logout, String> {
    let text = String::from_utf8_lossy(out);
    let has = |m: &str| text.lines().any(|l| l.trim() == m);
    if has("orchestra:notours") {
        Ok(Logout::NotOurs)
    } else if has("orchestra:nodir") {
        Ok(Logout::Missing)
    } else if has("orchestra:removed") {
        Ok(if has("orchestra:nologout") { Logout::RemovedNoLogout } else { Logout::Removed })
    } else {
        Err("the server did not confirm the sign-out".into())
    }
}

/// Flags Orchestra manages (the conversation, the mode, where Claude runs) or that would take the pane out of an interactive
/// Claude. Compared on the part before `=`. Same list as `RESERVED_CLAUDE_FLAGS` in src/lib/claudeargs.ts.
pub const RESERVED_CLAUDE_FLAGS: &[&str] = &[
    "--", "--resume", "-r", "--continue", "-c", "--session-id", "--fork-session", "--print", "-p", "--output-format",
    "--input-format", "--settings", "--help", "-h", "--version", "-v", "--worktree", "-w", "--tmux", "--bg", "--background",
    "--cloud", "--teleport", "--remote-control", "--from-pr", "--desktop", "--environment", "--bare", "--no-session-persistence",
    "--remote", "--sdk-url",
];

/// Extra `claude` arguments of a remote pane. They go into the remote script, each in double quotes after the conversation
/// arguments, so the rule is an allowlist: at most 32, 1..=200 characters each, only ASCII letters, digits and `. _ , : / = @
/// + -` (nothing a shell reads inside double quotes, no space, no glob, no `~`), none of [`RESERVED_CLAUDE_FLAGS`], and:
/// - every argument is a flag (starts with `-`) and a value goes with `=` (`--model=opus`): a bare word would be a `claude`
///   subcommand (`update`, `mcp`, `setup-token`) or a prompt sent again on every restart;
/// - a single-dash argument is exactly one flag (`-d`: no `-pc` group, no `-rID` attached value).
pub fn validate_claude_args(args: &[String]) -> Result<(), String> {
    if args.len() > 32 {
        return Err("Too many claude arguments (32 at most).".into());
    }
    for a in args {
        let chars_ok = a.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ',' | ':' | '/' | '=' | '@' | '+' | '-'));
        if a.is_empty() || a.len() > 200 || !chars_ok {
            return Err("A claude argument has a character that is not allowed (letters, digits and . _ , : / = @ + - only).".into());
        }
        if !a.starts_with('-') {
            return Err("Each claude argument must be a flag, with its value after = (--model=opus).".into());
        }
        let flag = a.split('=').next().unwrap_or(a);
        if RESERVED_CLAUDE_FLAGS.contains(&flag) {
            return Err(format!("{flag} is managed by Orchestra (the conversation and the mode): remove it from the arguments."));
        }
        if a.starts_with('-') && !a.starts_with("--") && a.len() != 2 {
            return Err("Give each short claude flag on its own (-d, not -dp).".into());
        }
    }
    Ok(())
}

/// Most agent variables a launch sends, and the longest `<nonce>:E:NAME=value` line. A canonical-mode tty cuts a longer line
/// without a word (4095 bytes on Linux, 1024 on macOS and the BSDs), and a cut value would still be exported: the cap keeps
/// every line whole on all of them.
pub const ENV_MAX_VARS: usize = 64;
pub const ENV_MAX_LINE: usize = 1000;

/// Names a remote agent variable may never have, compared in upper case: what the script or the launch relies on (the token,
/// the folder of the transcript lookup), what changes the shell, the loader or node (an injection point), the terminal, ssh,
/// tmux, Orchestra's own, and the special or read-only variables of bash and zsh (`export` of a read-only one aborts the
/// script after the token was read; under zsh `UID`/`USERNAME` change identity).
fn reserved_env(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    const EXACT: &[&str] = &[
        TOKEN_ENV, "CLAUDE_CONFIG_DIR", "PATH", "HOME", "SHELL", "USER", "LOGNAME", "USERNAME", "TERM", "IFS", "ENV", "CDPATH",
        "PS1", "PS2", "PS3", "PS4", "PROMPT_COMMAND", "SHELLOPTS", "BASHOPTS", "GLOBIGNORE", "MAIL", "MAILPATH", "PWD", "OLDPWD",
        "TMPDIR", "UID", "EUID", "GID", "EGID", "PPID", "STATUS", "ARGV", "RANDOM", "SECONDS", "LINENO", "OPTIND", "OPTARG",
        "HISTFILE", "HISTSIZE", "SAVEHIST", "FPATH", "MODULE_PATH", "MANPATH", "NODE_OPTIONS", "NODE_PATH", "PYTHONPATH",
        "PYTHONSTARTUP", "PERL5LIB", "PERL5OPT", "RUBYOPT", "CODEX_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "USERPROFILE",
        "AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "W", "K", "T", "L", "D", "R", "S", "A", "CL", "O", "C",
    ];
    EXACT.contains(&n.as_str())
        || ["LD_", "DYLD_", "SSH_", "TMUX", "ORCHESTRA_", "BASH", "ZSH", "ZDOTDIR", "HIST"].iter().any(|p| n.starts_with(p))
}

/// In a launch with an account token, the variables that would make Claude use another credential than the account chosen.
const OTHER_CREDENTIALS: &[&str] = &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"];

/// The agent variables of a remote launch: at most [`ENV_MAX_VARS`], names `[A-Za-z_][A-Za-z0-9_]*` (at most 128) that are not
/// reserved (nor, with a `token`, another credential) and appear once (case-insensitively); values of printable ASCII only (a
/// control byte would act on the server's tty: Ctrl+C, erase, end of file; non-ASCII crosses ConPTY, ssh and tmux untested)
/// and each line within [`ENV_MAX_LINE`]. Anything wrong refuses the launch: the frontend filters with the same rule
/// (agentenv.ts `remoteEnv`), so a bad variable here means something bypassed it.
pub fn validate_remote_env(env: &[(String, String)], token: bool) -> Result<(), String> {
    if env.len() > ENV_MAX_VARS {
        return Err("Too many agent variables for a remote Claude.".into());
    }
    let mut seen = std::collections::HashSet::new();
    for (k, v) in env {
        let name_ok = !k.is_empty()
            && k.len() <= 128
            && !k.starts_with(|c: char| c.is_ascii_digit())
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let other = token && OTHER_CREDENTIALS.contains(&k.to_ascii_uppercase().as_str());
        if !name_ok || reserved_env(k) || other || !seen.insert(k.to_ascii_uppercase()) {
            return Err("An agent variable has a name a remote Claude cannot take.".into());
        }
        if !v.bytes().all(|b| (0x20..0x7f).contains(&b)) || 32 + 3 + k.len() + 1 + v.len() + 1 > ENV_MAX_LINE {
            return Err(format!("The agent variable {k} has a value a remote Claude cannot take (printable ASCII, short lines only)."));
        }
    }
    Ok(())
}

/// Lowercase UUID (`8-4-4-4-12`), the only thing that becomes a `claude` argument.
pub fn is_session_id(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12].iter().zip(&parts).all(|(n, p)| p.len() == *n)
        && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)))
}

/// A fresh nonce: 16 bytes from the OS CSPRNG, as 32 lowercase hex characters.
pub fn new_nonce() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| format!("No secure random source: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

pub fn is_nonce(s: &str) -> bool {
    s.len() == 32 && s.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// What the script prints when it is ready to read the token.
pub fn ready_marker(nonce: &str) -> String {
    format!("ORCH-{nonce}")
}

/// What Orchestra writes into the PTY after seeing [`ready_marker`]: a bare `\r` first (ends any half line typed during the
/// login, so it can't glue itself to the token line), the token line and the end line. One write: user keys can't land
/// in the middle.
/// The agent variables (validated at launch, [`validate_remote_env`]) go first as `<nonce>:E:NAME=value` lines; a launch with
/// the server's own login has no token line.
///
/// Built in one buffer sized up front (no `format!` copies and no regrowth leave pieces of the token or the variables behind)
/// and wiped when dropped.
pub fn handshake_payload(nonce: &str, token: Option<&str>, env: &[(String, String)]) -> zeroize::Zeroizing<String> {
    let line = nonce.len() + 4; // nonce + ":E:" / ":T:" + "\r"
    let size = 1 + env.iter().map(|(k, v)| line + k.len() + 1 + v.len()).sum::<usize>() + token.map_or(0, |t| line + t.len()) + nonce.len() + 2;
    let mut s = zeroize::Zeroizing::new(String::with_capacity(size));
    s.push('\r');
    for (k, v) in env {
        for part in [nonce, ":E:", k, "=", v, "\r"] {
            s.push_str(part);
        }
    }
    if let Some(t) = token {
        for part in [nonce, ":T:", t, "\r"] {
            s.push_str(part);
        }
    }
    s.push_str(nonce);
    s.push_str(".\r");
    debug_assert_eq!(s.len(), size, "the payload buffer grew (a copy of the secret left behind)");
    s
}

/// Destination of the `cd`: `~` unquoted so it expands, the rest in double quotes.
fn cd_arg(cwd: &str) -> String {
    if cwd == "~" {
        "~".into()
    } else if let Some(rest) = cwd.strip_prefix("~/") {
        format!("~/\"{rest}\"")
    } else {
        format!("\"{cwd}\"")
    }
}

/// Double-quoted literal of `s` for the outer script: escapes the only characters the shell reads inside double quotes.
fn dq(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`"))
}

/// The inner script (run by an interactive `bash`/`zsh` when there is one, so `.bashrc` PATH entries such as nvm count).
/// Everything that can fail without the token (PATH, `claude` missing, the folder, the transcript lookup) runs BEFORE the
/// marker, so a failed launch never receives it; the token is exported only on the line that `exec`s `claude`, so no other
/// program on the server inherits it.
fn inner_script(cwd: &str, session_id: &str, nonce: &str, tmux: Option<&str>, args: &[String], cred: Cred<'_>, agent: Option<(crate::remote_agents::RemoteAgent, Option<&str>)>) -> String {
    let n = nonce;
    let bin = agent.map_or("claude", |(a, _)| a.bin());
    let token = matches!(cred, Cred::Token(_));
    // Inside a kept-alive session a failure ends the session (and the attached pane): leave the message on screen first.
    let x = if tmux.is_some() { "sleep 8; exit" } else { "exit" };
    let mut s = String::new();
    // A `set -x` in `.bashrc` would trace `T=<token>` to the terminal; a `set -a` would export it to `stty`.
    s.push_str("set +xva 2>/dev/null; ");
    if let Some(name) = tmux {
        // Inside the kept-alive session's own pty: refuse `write`/`wall` there too, and drop the script copy (`S`, no token)
        // from this shell and from the session environment. Targets quoted: zsh expands a bare `=word`.
        s.push_str(&format!("mesg n 2>/dev/null; unset S; {TMUX} set-environment -t \"={name}\" -u S >/dev/null 2>&1; "));
    }
    // `claude` from the native installer lives in ~/.local/bin, which a non-login shell may lack; npm under nvm needs nvm.sh.
    s.push_str("PATH=\"$PATH:$HOME/.local/bin:$HOME/.claude/local:$HOME/.npm-global/bin\"; ");
    if agent.is_some() {
        // opencode's installer and bun put it here.
        s.push_str("PATH=\"$PATH:$HOME/.opencode/bin:$HOME/.bun/bin\"; ");
    }
    // The real program, not an alias or function (`exec` ignores those): `type -P` (bash), `whence -p` (zsh), `command -v` (sh).
    let find_claude = format!("CL=$(type -P {bin} 2>/dev/null || whence -p {bin} 2>/dev/null || command -v {bin} 2>/dev/null); ");
    s.push_str(&find_claude);
    s.push_str("case \"$CL\" in /*) ;; *) [ -s \"$HOME/.nvm/nvm.sh\" ] && . \"$HOME/.nvm/nvm.sh\" >/dev/null 2>&1; ");
    s.push_str(&find_claude);
    s.push_str(";; esac; ");
    s.push_str(&format!("case \"$CL\" in /*) ;; *) echo \"orchestra: {bin} is not installed on this server (or it is not on its PATH).\"; {x} 127;; esac; "));
    s.push_str(&format!("cd {} || {{ {x} 1; }}; ", cd_arg(cwd)));
    // One id for both cases: resumed when its transcript exists, otherwise a new conversation with that id. No glob (zsh aborts
    // on a glob with no match) and `command` so an alias can't stand in.
    if agent.is_none() {
        s.push_str(&format!(
            "R=; command find \"${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}/projects\" -mindepth 2 -maxdepth 2 -name \"{session_id}.jsonl\" 2>/dev/null | command grep -q . && R=1; "
        ));
    }
    // The account's own login: its folder is ready before the marker (the lookup above already used the shared `projects`).
    if let Cred::Login(id) = cred {
        s.push_str(&login_prep(id, x));
    }
    // Handshake. Echo off (again: `.bashrc` may have turned it on), and no marker (so no token) if it cannot be turned off.
    s.push_str(&format!("stty -echo 2>/dev/null || {{ echo \"orchestra: cannot turn the terminal echo off; nothing was sent.\"; {x} 1; }}; "));
    let what = if token { "the account token" } else if agent.is_some() { "the launch" } else { "the agent settings" };
    s.push_str(&format!("printf \"orchestra: delivering {what}...\\r\\n%s%s\" \"ORCH-\" \"{n}\"; T=; D=; set --; "));
    // `<nonce>:E:` lines (agent variables) are only collected here, as positional parameters (`set -- "$@" …` appends one word
    // whatever it holds); they are exported right before `exec`, so nothing else on the server inherits them.
    s.push_str(&format!(
        "while IFS= read -r L; do case \"$L\" in {n}.) D=1; break;; {n}:T:*) T=\"${{L#{n}:T:}}\";; {n}:E:*) set -- \"$@\" \"${{L#{n}:E:}}\";; esac; done; "
    ));
    s.push_str("stty echo 2>/dev/null; printf \"\\r\\033[2K\"; unset L; ");
    if token {
        s.push_str(&format!("[ -n \"$T\" ] || {{ echo \"orchestra: the account token did not reach the server.\"; {x} 1; }}; "));
    } else {
        // The server's own login: no token is expected (one that arrives anyway is dropped), only the end line.
        s.push_str(&format!("T=; [ -n \"$D\" ] || {{ echo \"orchestra: the agent settings did not reach the server.\"; {x} 1; }}; "));
    }
    if let Some(name) = tmux {
        // Only a session that got its handshake is "ready": one left waiting for it (a drop during the handshake) is recreated.
        s.push_str(&format!("{TMUX} set-environment -t \"={name}\" ORCHESTRA_READY 1 >/dev/null 2>&1; "));
    }
    // The agent variables, never evaluated: `export "K=V"`. Names were checked in Rust (`validate_remote_env`); no `case` check
    // here: its `[!…]` negation is a history event for a csh/tcsh login shell, even inside single quotes, and `[^…]` is not read
    // by dash. Then only `exec` runs.
    // The account's own login: a credential the server's shell exported (`.bashrc`) would win over the folder's login.
    if matches!(cred, Cred::Login(_)) {
        s.push_str("unset CLAUDE_CODE_OAUTH_TOKEN ANTHROPIC_API_KEY ANTHROPIC_AUTH_TOKEN; ");
    }
    s.push_str("for W in \"$@\"; do K=\"${W%%=*}\"; [ -n \"$K\" ] && export \"$K=${W#*=}\"; done; unset W K D; set --; ");
    if let Some((a, session)) = agent {
        s.push_str(&crate::remote_agents::exec_line(a, session, args));
        return s;
    }
    let extra: String = args.iter().map(|a| format!(" \"{a}\"")).collect();
    let tok = match cred {
        Cred::Token(_) => format!("{TOKEN_ENV}=\"$T\" "),
        Cred::Login(_) => "CLAUDE_CONFIG_DIR=\"$O\" ".to_string(),
        Cred::Server => String::new(),
    };
    s.push_str(&format!(
        "if [ -n \"$R\" ]; then {tok}exec \"$CL\" --resume={session_id}{extra}; else {tok}exec \"$CL\" --session-id {session_id}{extra}; fi"
    ));
    s
}

/// The remote command: ONE single-quoted word for the user's login shell (bash, zsh, fish), `sh -c '<outer>'`. Everything
/// interpolated is validated so that it holds no quote, `$`, backslash, backtick or `!`. The outer `sh` turns the echo off
/// and refuses `write`/`wall` messages (`mesg n`) before anything else, so text from other users can't fake the marker
/// while the echo is on.
pub fn remote_command(rc: &RemoteClaude, nonce: &str) -> Result<String, String> {
    if !is_nonce(nonce) {
        return Err("Invalid handshake nonce.".into());
    }
    if !is_session_id(&rc.session_id) {
        return Err("Invalid conversation id.".into());
    }
    let cwd = validate_remote_cwd(&rc.cwd)?;
    let tmux = match rc.tmux.as_deref() {
        Some(t) if !is_tmux_name(t) => return Err("Invalid tmux session name.".into()),
        t => t,
    };
    match rc.agent {
        Some(a) => crate::remote_agents::validate_agent_args(a, &rc.args)?,
        None => validate_claude_args(&rc.args)?,
    }
    let cred = credential(rc)?;
    let agent = match (rc.agent, rc.agent_session.as_deref()) {
        (Some(a), Some(id)) if crate::remote_agents::is_agent_session(a, id) => Some((a, Some(id))),
        (Some(_), Some(_)) => return Err("Invalid conversation id.".into()),
        (Some(a), None) => Some((a, None)),
        (None, Some(_)) => return Err("Invalid conversation id.".into()),
        (None, None) => None,
    };
    let inner = inner_script(&cwd, &rc.session_id, nonce, tmux, &rc.args, cred, agent);
    let outer = match tmux {
        None => format!(
            "stty -echo 2>/dev/null; mesg n 2>/dev/null; S={}; if command -v bash >/dev/null 2>&1; then exec bash -ic \"$S\"; elif command -v zsh >/dev/null 2>&1; then exec zsh -ic \"$S\"; fi; eval \"$S\"",
            dq(&inner)
        ),
        Some(name) => {
            // The session's mark: the id from the token entry actually sent, the account whose login runs, or the server's own.
            let account = cred.mark().ok_or("Invalid account token name.")?;
            let signin = match cred {
                Cred::Token(_) => "token",
                Cred::Server => "server",
                Cred::Login(_) => "login",
            };
            keep_alive_script(name, account, signin, rc.agent.map(|a| a.bin()), &rc.session_id, nonce, &inner, rc.fresh)
        }
    };
    if outer.contains('\'') {
        return Err("Internal error building the remote command.".into());
    }
    Ok(format!("sh -c '{outer}'"))
}

/// The outer script of a kept-alive pane, on Orchestra's own tmux server ([`TMUX`]).
///
/// - A session that already holds its token (`ORCHESTRA_READY=1`) is reattached with NO handshake: the script first prints the
///   report `OSC 7503 ; <nonce> ; ORCHESTRA_ACCOUNT=<id> BEL`, which disarms the pane's watch for good and tells Orchestra the
///   account the session was born with.
/// - Otherwise it ends any leftover session (and stops if tmux can't confirm it gone), creates a new one that runs the inner
///   script and then prints `OSC 7503 ; <nonce> ; created BEL` (the only thing that lets the watch accept the ready marker of a
///   kept-alive launch: if this report is lost, the token is never sent; the window's marker only reaches the pane through the
///   attach that follows). The handshake happens inside that window: the token is typed through the tmux client to that
///   window's `read`, and only that window's `claude` gets it in its environment (no tmux environment ever holds it). The
///   session records the account id (never the token) as `ORCHESTRA_ACCOUNT`.
/// - When claude exits the session is gone and the script exits 0; detached with the session still alive, it exits 3.
#[allow(clippy::too_many_arguments)]
fn keep_alive_script(name: &str, account: &str, signin: &str, agent: Option<&str>, session_id: &str, nonce: &str, inner: &str, fresh: bool) -> String {
    let n = nonce;
    let t = format!("-t \"={name}\"");
    let mut s = String::from("stty -echo 2>/dev/null; mesg n 2>/dev/null; ");
    s.push_str("command -v tmux >/dev/null 2>&1 || { echo \"orchestra: tmux is not installed on this server, so the session cannot be kept alive.\"; exit 1; }; ");
    if fresh {
        // The old session (the old account's token) must be gone before a new one is made: if tmux could not end it (or can't
        // say), nothing is started, so the pane can never reattach it and claim the new account (a reattach would report the
        // old one, but the switch would already have been announced).
        s.push_str(&format!(
            "{TMUX} kill-session {t} >/dev/null 2>&1; {} || {{ echo \"orchestra: the previous kept-alive session could not be ended, so no new one was started.\"; exit 1; }}; ",
            gone_check(&t)
        ));
    }
    // A session of another agent (Claude, Codex, opencode: `ORCHESTRA_AGENT`, absent = Claude) is never attached to this pane.
    let want = agent.map_or(String::from("-ORCHESTRA_AGENT|ORCHESTRA_AGENT=claude|\"\""), |a| format!("ORCHESTRA_AGENT={a}"));
    s.push_str(&format!(
        "G=$({TMUX} show-environment {t} ORCHESTRA_AGENT 2>/dev/null); if {TMUX} has-session {t} 2>/dev/null; then case \"$G\" in {want}) ;; *) echo \"orchestra: this kept-alive session runs another agent; it was left as it is.\"; exit 1;; esac; fi; "
    ));
    s.push_str(&format!("if [ \"$({TMUX} show-environment {t} ORCHESTRA_READY 2>/dev/null)\" = ORCHESTRA_READY=1 ]; then "));
    s.push_str(&format!("A=$({TMUX} show-environment {t} ORCHESTRA_ACCOUNT 2>/dev/null); "));
    // Also how it signs in (`ORCHESTRA_SIGNIN`, sessions made by this version): a pane only takes the "own login" mark from a
    // session that really runs with it.
    s.push_str(&format!("M=$({TMUX} show-environment {t} ORCHESTRA_SIGNIN 2>/dev/null); "));
    s.push_str(&format!("printf \"\\033]7503;%s;%s;%s\\007\" \"{n}\" \"$A\" \"$M\"; "));
    s.push_str("else ");
    // A leftover session (one that never got its token) is ended first, and the `created` report (the pane then shows its chosen
    // account) only goes out once it is known to be gone: a session tmux could not end is never reported as replaced.
    s.push_str(&format!(
        "{TMUX} kill-session {t} >/dev/null 2>&1; {} || {{ echo \"orchestra: an earlier kept-alive session of this pane could not be ended, so no new one was started.\"; exit 1; }}; ",
        gone_check(&t)
    ));
    s.push_str(&format!("S={}; ", dq(inner)));
    s.push_str("if command -v bash >/dev/null 2>&1; then R=\"exec bash -ic \\\"\\$S\\\"\"; elif command -v zsh >/dev/null 2>&1; then R=\"exec zsh -ic \\\"\\$S\\\"\"; else R=\"exec sh -c \\\"\\$S\\\"\"; fi; ");
    // A pane's history size is fixed when the pane is made (tmux keeps 2000 lines by default), so it is set before the session
    // exists, in the same tmux command list: `-g` here is the global of Orchestra's own tmux server only (`-L orchestra`).
    s.push_str(&format!(
        "{TMUX} start-server \";\" set-option -g history-limit {TMUX_HISTORY} \";\" new-session -d -s {name} -e \"S=$S\" \"$R\" || {{ echo \"orchestra: could not start the tmux session (tmux 3.2 or later is needed).\"; exit 1; }}; "
    ));
    // Reported only once the session exists (its window's ready marker only reaches the pane through the attach below, so the
    // watch still sees `created` first).
    s.push_str(&format!("printf \"\\033]7503;%s;created\\007\" \"{n}\"; "));
    s.push_str(&format!("{TMUX} set-environment {t} ORCHESTRA_ACCOUNT {account} >/dev/null 2>&1; "));
    // How it signs in (`token`, `server` or `login`): "Sign out on this server" ends exactly that account's login sessions.
    s.push_str(&format!("{TMUX} set-environment {t} ORCHESTRA_SIGNIN {signin} >/dev/null 2>&1; "));
    s.push_str(&format!("{TMUX} set-environment {t} ORCHESTRA_AGENT {} >/dev/null 2>&1; ", agent.unwrap_or("claude")));
    // The conversation it was started with (a checked UUID), so "Kept-alive sessions…" can offer it back once no pane owns it.
    s.push_str(&format!("{TMUX} set-environment {t} ORCHESTRA_SESSION {session_id} >/dev/null 2>&1; unset S R; "));
    s.push_str("fi; ");
    // Also on reattach: no tmux status bar, OSC sequences of Claude's status line through (DCS passthrough), and Claude's title
    // forwarded to the pane header.
    // `mouse on`: the wheel scrolls tmux's own history (copy mode) instead of reaching Claude as arrow keys (xterm turns the
    // wheel into Up/Down on the alternate screen when nobody asked for the mouse).
    for o in ["status off", "allow-passthrough on", "set-titles on", "set-titles-string \"#{pane_title}\"", "mouse on"] {
        // Options take a pane target: `=name:` (exact session, its current window); a bare `=name` is refused there.
        s.push_str(&format!("{TMUX} set-option -t \"={name}:\" {o} >/dev/null 2>&1; "));
    }
    s.push_str(&format!("{TMUX} attach-session {t}; {TMUX} has-session {t} 2>/dev/null && exit 3; exit 0"));
    s
}

/// Exit code of [`end_command`] when the session was not there (tmux can't find it, no Orchestra tmux server, no tmux at all).
pub const END_ABSENT: i32 = 4;

/// A shell condition, true only when tmux says the session `t` (`-t "=name"`) does not exist: `has-session` fails with one of
/// the "not there" messages (it can't find the session, no Orchestra tmux server is running, no socket). Still there: false.
/// Any other answer (a socket it may not open, or the tmux server answering "server exited unexpectedly" while it shuts down
/// right after its last session was killed) is asked again twice, a second apart, and stays false if it never says "not there".
fn gone_check(t: &str) -> String {
    format!(
        "{{ Z=1; for I in 1 2 3; do if E=$(LC_ALL=C {TMUX} has-session {t} 2>&1); then Z=1; break; fi; case \"$E\" in *\"find session\"*|*\"session not found\"*|*\"no server running\"*|*\"No such file or directory\"*) Z=0; break;; esac; [ \"$I\" = 3 ] || sleep 1; done; [ \"$Z\" = 0 ]; }}"
    )
}

/// The command that ends a kept-alive session (and its `claude`) on the server: run by `remote_claude_end` without a terminal.
///
/// Exit 0: tmux ended it. Exit [`END_ABSENT`]: it was not there (tmux says it can't find the session, no Orchestra tmux server
/// is running, or there is no tmux at all: the launch makes the same `command -v tmux` check over the same kind of ssh command,
/// so no session can be running). Anything else (the session still there, a socket it may not open, an error tmux words
/// differently) exits 1, so Orchestra says the session may still be running instead of "ended".
pub fn end_command(name: &str) -> Result<String, String> {
    if !is_tmux_name(name) {
        return Err("Invalid tmux session name.".into());
    }
    let t = format!("-t \"={name}\"");
    Ok(format!(
        "sh -c 'command -v tmux >/dev/null 2>&1 || exit {END_ABSENT}; {TMUX} kill-session {t} 2>/dev/null && exit 0; {} && exit {END_ABSENT}; exit 1'",
        gone_check(&t)
    ))
}

/// What ending a kept-alive session came to (the frontend's `EndOutcome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EndOutcome {
    /// tmux ended it.
    Ended,
    /// It was not there.
    Absent,
    /// The server answered, but the session is still there or tmux could not say: it may still be running.
    Failed,
    /// ssh itself failed (exit 255: no connection, host key, authentication): nothing is known about the session.
    Unreachable,
}

/// The outcome of [`end_command`] run over ssh, from ssh's exit code (`None` = killed by a signal).
pub fn end_outcome(code: Option<i32>) -> EndOutcome {
    match code {
        Some(0) => EndOutcome::Ended,
        Some(END_ABSENT) => EndOutcome::Absent,
        Some(255) => EndOutcome::Unreachable,
        _ => EndOutcome::Failed,
    }
}

/// `-o` options the frontend may pass for a remote Claude pane (what `sshArgs` in model.ts builds), with their values.
fn allowed_option(o: &str) -> bool {
    let (k, v) = o.split_once('=').unwrap_or((o, ""));
    let digits = !v.is_empty() && v.len() <= 5 && v.chars().all(|c| c.is_ascii_digit());
    match k {
        "ServerAliveInterval" | "ServerAliveCountMax" => digits,
        "IdentitiesOnly" => v == "yes",
        "NumberOfPasswordPrompts" => v == "1",
        "StrictHostKeyChecking" => v == "yes" || v == "accept-new",
        _ => false,
    }
}

/// A word ssh must not read as an option or split: no leading `-`, no whitespace or control characters.
fn plain_word(w: &str) -> bool {
    !w.is_empty() && w.len() <= 300 && !w.starts_with('-') && !w.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Full `ssh` argument list for a remote Claude pane. The frontend's arguments must follow the exact shape `sshArgs`
/// builds from a saved host (allowed `-o` options, `-p`, `-i`, `-J`, the destination last); anything else (`-F`,
/// `-o ProxyCommand=`, `-v`, a remote command, extra words) is refused: no option can redirect the connection or the
/// command. (The destination itself comes from the frontend's saved host; the host key must already be trusted, below.)
/// Rust then puts `StrictHostKeyChecking=yes` FIRST (ssh keeps the first value: the host key must already be trusted, also
/// for hosts set to "trust on first use" and on automatic reconnections), a remote TTY (`-t`), and the remote command last.
pub fn ssh_args(pane_args: &[String], remote: String) -> Result<Vec<String>, String> {
    let bad = || Err::<Vec<String>, String>("A remote Claude pane only accepts the ssh arguments of a saved host.".into());
    let Some((dest, opts)) = pane_args.split_last() else { return bad() };
    if !plain_word(dest) {
        return bad();
    }
    let mut it = opts.iter();
    while let Some(flag) = it.next() {
        let Some(val) = it.next() else { return bad() };
        let ok = match flag.as_str() {
            "-o" => allowed_option(val),
            "-p" => val.parse::<u16>().is_ok_and(|p| p > 0),
            "-i" => !val.is_empty() && val.len() <= 500 && !val.starts_with('-') && !val.chars().any(char::is_control),
            "-J" => plain_word(val),
            _ => false,
        };
        if !ok {
            return bad();
        }
    }
    let mut a: Vec<String> = vec!["-o".into(), "StrictHostKeyChecking=yes".into(), "-t".into()];
    a.extend(pane_args.iter().cloned());
    a.push(remote);
    Ok(a)
}

/// The only environment a remote Claude pane keeps from the frontend: the NAME of the host's own askpass entry
/// (`host:<id>:password|passphrase`). Anything else (PATH, SSH_* overrides...) is dropped.
pub fn clean_env(env: &std::collections::HashMap<String, String>) -> std::collections::HashMap<String, String> {
    env.iter()
        .filter(|(k, v)| {
            k.as_str() == crate::vault::ENV_KEY
                && v.starts_with("host:")
                && (v.ends_with(":password") || v.ends_with(":passphrase"))
                && v.len() <= 160
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Remote Claude pane: checks everything BEFORE anything is spawned (feature on, plain `ssh`, a `claude-token:` vault entry
/// that exists, valid folder and conversation id), makes a fresh nonce, appends the remote command to the ssh arguments
/// (`remote_launch::ssh_args`) and returns the armed handshake. Any other spec passes through untouched. The token is only
/// looked up here (`exists`, nothing is kept); it is read to be sent only when the server prints the ready marker
/// (`pty::send_token`).
pub fn launch(
    mut spec: crate::pty::SpawnSpec,
    enabled: bool,
    exists: &dyn Fn(&str) -> bool,
) -> Result<(crate::pty::SpawnSpec, Option<crate::pty::Handshake>), String> {
    let Some(r) = spec.remote_claude.take() else {
        return Ok((spec, None));
    };
    if !enabled {
        return Err("Running Claude on SSH hosts is turned off (Settings -> Agents).".into());
    }
    if spec.program != "ssh" {
        return Err("A remote Claude pane must run ssh.".into());
    }
    // Exactly one of a token entry, the server's own login and the account's own login on this server (nothing is read from
    // the vault for the last two). A launch meant for an account never degrades into another sign-in: a missing entry name is
    // refused, and so is a missing token.
    let cred = credential(&r)?;
    if let Cred::Token(key) = cred {
        if !exists(key) {
            return Err("This account has no saved token: add one in Settings -> Accounts.".into());
        }
    }
    // Another credential in the variables would replace the account's (its token or its own login).
    validate_remote_env(&r.env, !matches!(cred, Cred::Server))?;
    // The agent variables were written for Claude (Settings -> Agents' remote opt-in says so): never to Codex or opencode.
    if r.agent.is_some() && !r.env.is_empty() {
        return Err("Agent variables are only sent to Claude on SSH hosts.".into());
    }
    let born = cred.mark().ok_or("Invalid account token name.")?.to_string();
    let born_login = matches!(cred, Cred::Login(_));
    let nonce = new_nonce()?;
    let remote = remote_command(&r, &nonce)?;
    spec.args = ssh_args(&spec.args, remote)?;
    // Nothing else from the frontend: no local folder, no environment but the host's own askpass entry NAME.
    spec.cwd = None;
    spec.env = clean_env(&spec.env);
    let hs = crate::pty::Handshake {
        watch: if r.tmux.is_some() { MarkerWatch::new_keep_alive(&nonce) } else { MarkerWatch::new(&nonce) },
        nonce,
        token_key: r.token_key,
        born,
        born_login,
        env: r.env,
        deadline: std::time::Instant::now() + WATCH_WINDOW,
        report: None,
    };
    Ok((spec, Some(hs)))
}

/// The full `ssh` argument list that ends a kept-alive session: like a pane's ([`ssh_args`], host key already trusted) but
/// with no terminal (`-T`) and, without a saved secret, `BatchMode=yes` (nothing can prompt).
pub fn end_args(spec: &crate::pty::SpawnSpec) -> Result<Vec<String>, String> {
    let r = spec.remote_claude.as_ref().ok_or("Not a remote Claude pane.")?;
    let name = r.tmux.as_deref().ok_or("This pane is not kept alive.")?;
    if spec.program != "ssh" {
        return Err("A remote Claude pane must run ssh.".into());
    }
    let mut args = ssh_args(&spec.args, end_command(name)?)?;
    args[2] = "-T".into();
    if !clean_env(&spec.env).contains_key(crate::vault::ENV_KEY) {
        args.splice(0..0, ["-o".to_string(), "BatchMode=yes".to_string()]);
    }
    Ok(args)
}

/// Runs [`end_args`] (20 s at most). Never reads the account token.
pub fn end_session(spec: &crate::pty::SpawnSpec) -> Result<EndOutcome, String> {
    let args = end_args(spec)?;
    let mut cmd = std::process::Command::new("ssh");
    cmd.args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    if let Some(key) = clean_env(&spec.env).get(crate::vault::ENV_KEY) {
        for (k, v) in crate::vault::askpass_env(key) {
            cmd.env(k, v);
        }
    }
    let mut child = cmd.spawn().map_err(|e| format!("Could not run ssh: {e}"))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(end_outcome(st.code()));
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            return Err("The server did not answer in 20 s.".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

// ---------- the marker watch ----------

/// What the output said, once.
#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    None,
    /// The ready marker: send the token.
    Ready,
    /// A kept-alive session was reattached: send nothing, ever. `Some(id)` = the account it was born with (a valid id); `true` =
    /// it runs that account's own login on the server (`ORCHESTRA_SIGNIN=login`).
    Report(Option<String>, bool),
}

/// Watches a PTY's output for the ready marker `ORCH-<nonce>` or the reattach report `OSC 7503 ; <nonce> ; <account> BEL`.
/// Pure (no I/O): `pty.rs` feeds it and acts on [`MarkerWatch::feed`]. Fires once.
///
/// ConPTY output is a screen redraw: the marker is compared on the text without escape sequences and without CR/LF, so a cursor
/// move or a wrap in a narrow pane does not split it; a sequence cut between two reads is still skipped. The report must carry
/// THIS launch's nonce, so nothing printed by another program (or replayed from an earlier session) counts.
pub struct MarkerWatch {
    marker: Vec<u8>,
    report: Vec<u8>,
    /// Tail of the cleaned output (at most the marker's length), so a marker split between reads still matches.
    seen: Vec<u8>,
    esc: Esc,
    /// Body of the OSC being read (capped).
    osc: Vec<u8>,
    fired: bool,
    /// Kept-alive launch: the ready marker only counts after `OSC 7503 ; <nonce> ; created` (fails closed if it is lost).
    gated: bool,
    /// The `created` report was seen and not yet taken (see [`MarkerWatch::take_created`]).
    created: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Esc {
    None,
    /// After ESC.
    Start,
    /// ESC followed by intermediate bytes (`ESC ( B` and the like): until a final byte 0x30..=0x7E.
    Inter,
    /// CSI: until a final byte 0x40..=0x7E.
    Csi,
    /// OSC: until BEL or ESC \ (its body is kept, capped).
    Osc,
    OscEsc,
    /// DCS/APC/PM/SOS string: until BEL or ESC \.
    Str,
    /// ESC inside a string (maybe the ST terminator).
    StrEsc,
}

const OSC_CAP: usize = 256;

impl MarkerWatch {
    pub fn new(nonce: &str) -> Self {
        Self {
            marker: ready_marker(nonce).into_bytes(),
            report: format!("7503;{nonce};").into_bytes(),
            seen: Vec::new(),
            esc: Esc::None,
            osc: Vec::new(),
            fired: false,
            gated: false,
            created: false,
        }
    }

    /// `true` once, after the `created` report of a kept-alive launch (the pane then shows its chosen account again).
    pub fn take_created(&mut self) -> bool {
        std::mem::take(&mut self.created)
    }

    /// The watch of a kept-alive launch: see [`MarkerWatch::gated`].
    pub fn new_keep_alive(nonce: &str) -> Self {
        Self { gated: true, ..Self::new(nonce) }
    }

    fn osc_end(&mut self) -> Hit {
        let body = std::mem::take(&mut self.osc);
        match body.strip_prefix(self.report.as_slice()) {
            Some(b"created") if self.gated => {
                self.gated = false;
                self.created = true;
                Hit::None
            }
            Some(b"created") => Hit::None,
            Some(rest) => {
                let v = String::from_utf8_lossy(rest);
                // `ORCHESTRA_ACCOUNT=<id>` and, from sessions made by this version, `;ORCHESTRA_SIGNIN=<how>`.
                let (acc, how) = v.split_once(';').map_or((v.as_ref(), ""), |(a, b)| (a, b));
                let id = acc
                    .strip_prefix("ORCHESTRA_ACCOUNT=")
                    .filter(|id| *id == SERVER_LOGIN || is_token_key(&format!("{TOKEN_KEY_PREFIX}{id}")));
                let login = id.is_some_and(|id| id != SERVER_LOGIN) && how == "ORCHESTRA_SIGNIN=login";
                Hit::Report(id.map(str::to_string), login)
            }
            None => Hit::None,
        }
    }

    /// Feeds a chunk of output. Returns something other than [`Hit::None`] exactly once.
    pub fn feed(&mut self, data: &[u8]) -> Hit {
        if self.fired {
            return Hit::None;
        }
        for &b in data {
            let mut hit = Hit::None;
            self.esc = match (self.esc, b) {
                (Esc::None, 0x1b) => Esc::Start,
                (Esc::None, b'\r' | b'\n') => Esc::None,
                (Esc::None, _) => {
                    self.seen.push(b);
                    if self.seen.len() > self.marker.len() {
                        self.seen.remove(0);
                    }
                    if self.seen == self.marker && !self.gated {
                        hit = Hit::Ready;
                    }
                    Esc::None
                }
                (Esc::Start, b'[') => Esc::Csi,
                (Esc::Start, b']') => {
                    self.osc.clear();
                    Esc::Osc
                }
                (Esc::Start, b'P' | b'_' | b'^' | b'X') => Esc::Str,
                (Esc::Start, 0x20..=0x2f) | (Esc::Inter, 0x20..=0x2f) => Esc::Inter,
                (Esc::Start, _) | (Esc::Inter, _) => Esc::None,
                (Esc::Csi, 0x40..=0x7e) => Esc::None,
                (Esc::Csi, _) => Esc::Csi,
                (Esc::Osc, 0x07) => {
                    hit = self.osc_end();
                    Esc::None
                }
                (Esc::Osc, 0x1b) => Esc::OscEsc,
                (Esc::Osc, _) => {
                    if self.osc.len() < OSC_CAP {
                        self.osc.push(b);
                    }
                    Esc::Osc
                }
                (Esc::OscEsc, b'\\') => {
                    hit = self.osc_end();
                    Esc::None
                }
                (Esc::OscEsc, _) => Esc::Osc,
                (Esc::Str, 0x07) => Esc::None,
                (Esc::Str, 0x1b) => Esc::StrEsc,
                (Esc::Str, _) => Esc::Str,
                (Esc::StrEsc, b'\\') => Esc::None,
                (Esc::StrEsc, _) => Esc::Str,
            };
            if hit != Hit::None {
                self.fired = true;
                self.seen.clear();
                return hit;
            }
        }
        Hit::None
    }
}

#[cfg(test)]
#[path = "remote_launch_tests.rs"]
mod tests;
