# Security policy

## Reporting a vulnerability

Please report privately. Do not open a public issue, pull request, or discussion.

1. Open the [Security tab](https://github.com/bartan34/yardmaster/security/advisories/new) of the repository.
2. Choose "Report a vulnerability" and describe what you found.

Include the version (`yardmaster --version`), your OS, and steps to reproduce.
**Never attach real transcripts, tokens, session keys, or credential files.** Describe
them with fake values instead.

## What counts

Yardmaster reads sensitive files and can stop processes, so these are in scope:

- A credential value leaking out of the hygiene scanner: to the UI, a log, a report, or the MCP server.
- A process being stopped without going through the kill engine (protected list, identity re-check, graceful first).
- A removal that skips the system-Trash mover, or hard-deletes user or vendor files.
- A write to an agent's configuration outside that agent's own CLI.
- A network call the user did not turn on, other than the documented defaults (the app's
  Claude Code limits source starts in Auto, and the app looks for a new release once a
  day; see the [safety page](https://getyardmaster.app/docs/safety/)), or any request that
  carries usage data (the opt-in price list download and the update check send nothing).
- An update installed without a click, or one whose signature does not match the public
  key in `app/src-tauri/tauri.conf.json`.
- A price estimate written to disk: only the public rate table is stored, never a cost.
- The MCP server stopping a process it should refuse, such as a server owned by another live agent session.

Out of scope: problems that need local admin access already, and credentials that agents
themselves left on disk (finding those is what the scanner is for).

## Supported versions

Yardmaster is pre-1.0. Only the latest release gets fixes.

## What to expect

This is a one-maintainer project. I aim to reply within a week and to share a fix or a
plan within a month. I will credit you in the advisory if you like. There is no bug bounty.
