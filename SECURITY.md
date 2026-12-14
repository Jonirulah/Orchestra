# Security policy

## Supported versions

Only the latest release receives security fixes. Orchestra is currently at 0.1.x.

## Reporting a vulnerability

Please **do not open a public issue** for a security problem.

Use GitHub's **private vulnerability reporting**: on the repository page open the **Security** tab and choose **Report a
vulnerability** (a private security advisory). Include the Orchestra version (Settings → Data), what you did, what you expected and
what happened, and a proof of concept if you have one. Do not include real passwords, tokens or private keys.

This is a one-person project, so please be patient; the maintainer will acknowledge the report as soon as possible, work on a fix
and credit you in the release notes if you wish.

## What is in scope

Anything in this repository that could expose secrets (SSH passwords and passphrases, Claude / Codex / opencode credentials, the MCP
token), run commands (including through the MCP `run_command` tool without the approval its access level requires) or read files the user did not intend, or make Orchestra talk to an unexpected host. The local MCP server, the
SSH askpass helper, backup import and the opt-in usage query are the most sensitive parts.

## Security model

How Orchestra stores data, what it protects and what it deliberately does not is described in
[docs/SECURITY.md](docs/SECURITY.md). In short: no telemetry, no secrets in the state file or in plain backups (only the opt-in
encrypted backup carries them, encrypted with your passphrase), secrets live in the Windows Credential Manager, the MCP server
listens on `127.0.0.1` only, and besides SSH, the update check and the DNS lookups below, Orchestra's own outbound requests are
the opt-in usage query, the Second Opinion addon when enabled, and the MCP view's server tests when you press *Test* (see
[docs/SECURITY.md](docs/SECURITY.md)). The country flags of SSH hosts
resolve the host names with the system resolver (DNS queries, as `ssh` makes when it connects) and look the addresses up in the
DB-IP Lite databases built into the app; no address goes to any geolocation service.
