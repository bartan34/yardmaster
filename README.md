<div align="center">

<a href="https://getyardmaster.app">
  <img alt="Yardmaster logo" src="docs/images/logo.png" width="96">
</a>

# Yardmaster

**Mission control for the AI coding agents on your machine.**

See which agents are running and what they hold, then clean up what they leave behind:<br>
dev servers nobody stopped, old worktrees, transcripts, caches, and keys in plain text.<br>
Local-first. No telemetry, no accounts.

[![CI](https://img.shields.io/github/actions/workflow/status/bartan34/yardmaster/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/bartan34/yardmaster/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/bartan34/yardmaster?include_prereleases&style=flat-square&label=release)](https://github.com/bartan34/yardmaster/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-green?style=flat-square)](LICENSE)
![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-informational?style=flat-square)
![MCP server](https://img.shields.io/badge/MCP-server-blueviolet?style=flat-square)
![Rust](https://img.shields.io/badge/rust-stable-orange?style=flat-square&logo=rust)
[![Website](https://img.shields.io/badge/web-getyardmaster.app-blue?style=flat-square)](https://getyardmaster.app)
[![Sponsored by IronBee](https://console.ironbee.ai/badges/sponsored-by-ironbee.svg)](https://ironbee.ai/?utm_source=github&utm_medium=badge&utm_campaign=opensource&utm_content=bartan34/yardmaster)

[Website](https://getyardmaster.app) · [Docs](https://getyardmaster.app/docs) · [Install](#install) · [CLI reference](https://getyardmaster.app/docs/reference/cli/) · [MCP reference](https://getyardmaster.app/docs/reference/mcp/) · [Contributing](CONTRIBUTING.md)

```bash
brew install --cask bartan34/tap/yardmaster-app   # the app (macOS)
brew install bartan34/tap/yardmaster              # CLI + MCP server
```

macOS blocks the app's first launch until you run [one more command](#install).<br>
Windows (Scoop), Linux, and direct downloads: [Install](#install).

</div>

<p align="center">
  <img alt="Yardmaster tour showing a live session, disk cleanup suggestions, session history, token usage, MCP health checks, and credential scan results" src="docs/images/demo.gif" width="900">
</p>

<details>
<summary>Screenshots</summary>
<br>

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/now-dark.webp">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/now-light.webp">
  <img alt="The Now tab: live agent sessions with their project, processes, and listening ports" src="docs/images/now-light.webp" width="900">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/pop-now-dark.webp">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/pop-now-light.webp">
  <img alt="The menu-bar popover on the Now tab" src="docs/images/pop-now-light.webp" width="260">
</picture>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/pop-disk-dark.webp">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/pop-disk-light.webp">
  <img alt="The menu-bar popover with disk use" src="docs/images/pop-disk-light.webp" width="260">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/reclaim-dark.webp">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/reclaim-light.webp">
  <img alt="Reclaim: disk space by category, safe cleanup suggestions, and items to review" src="docs/images/reclaim-light.webp" width="900">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/usage-dark.webp">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/usage-light.webp">
  <img alt="Usage: daily tokens by agent, cache hit rate, and plan limits" src="docs/images/usage-light.webp" width="900">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/hygiene-dark.webp">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/hygiene-light.webp">
  <img alt="Hygiene: scan results with credential fingerprints, confidence levels, and affected sessions" src="docs/images/hygiene-light.webp" width="900">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/config-dark.webp">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/config-light.webp">
  <img alt="Config: skills linked, missing, or different across agents" src="docs/images/config-light.webp" width="900">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/history-dark.webp">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/history-light.webp">
  <img alt="History: sessions across agents with full-text search" src="docs/images/history-light.webp" width="900">
</picture>

</div>
</details>

## What it is

Yardmaster shows which AI coding agents are running on your machine, what they hold,
how many tokens they used, and what they left behind. It reads the files the agents
already keep on disk. It comes as a tray app (menu-bar popover and main window), a CLI
(`yardmaster`, every command takes `--json`), and an MCP server your agents can ask.
It is MIT licensed, has no telemetry and no accounts. The app makes two requests on its
own: reading Claude Code's plan limits with Claude Code's own sign-in (Settings → General →
Limits, "Status line only" turns it off), and looking for a new Yardmaster release on
GitHub once a day (Settings → General → Updates; nothing installs until you click). Every
other network feature is off until you turn it on.

> **Unsigned builds.** v0.1 is not yet signed by Apple or Microsoft, so your system asks
> you to confirm the app's first launch ([one command on macOS](#install)). The CLI and MCP server installed
> with Homebrew, npm, Scoop, the release archives, or cargo are not affected (Windows Smart
> App Control aside).

## Features

| | What you get | Docs |
|---|---|---|
| **Now** | Live agent sessions, working or waiting for you, with their project, worktree, processes, and listening ports. Stop a session or a port safely. | [Now](https://getyardmaster.app/docs/features/now/) |
| **Usage and limits** | Tokens per day, project, and model, with opt-in price estimates at API list price (off by default). Plan limits for Claude Code (read by default), Codex, Cursor, and Gemini (each opt-in). | [Usage](https://getyardmaster.app/docs/features/usage/) |
| **Reclaim** | What development left on your disk: package caches, Xcode and Android data, toolchains, editor caches, local models, project build output, old installers, and agent transcripts and worktrees. Each item is safe, review first, or left to its owner. Everything moves to the system Trash after a preview and can be put back. Growth history; auto clean is off by default. | [Reclaim](https://getyardmaster.app/docs/features/reclaim/) |
| **Hygiene** | Credentials agents left in transcripts and config files, shown masked, never the value. Scheduled scan, risky actions, per-session audit. | [Hygiene](https://getyardmaster.app/docs/features/hygiene/) |
| **Config** | What each agent loads: MCP servers (health check, copy between agents), skills (search, install, update, link), rule files and drift. | [Config](https://getyardmaster.app/docs/features/config/) |
| **History** | Sessions across agents, full-text search, Markdown export, and the command to resume one. | [History](https://getyardmaster.app/docs/features/history/) |

## Supported agents

| Agent | History | Usage | Live in Now | Reclaim | Config | Copy MCP servers to it |
|---|---|---|---|---|---|---|
| Claude Code | yes | yes | yes | yes | yes | yes |
| Codex | yes | yes | yes | yes | yes | yes |
| Gemini CLI | yes | yes | yes | yes | yes | yes |
| OpenCode | yes | yes | yes | no (one shared database) | yes | yes |
| Cursor | yes | no (nothing on disk) | `cursor-agent` only | yes | yes | no (no add command) |
| Antigravity | yes | yes (no model names) | no | no | MCP servers only | no (no add command) |
| Pi | yes | yes | yes | yes | yes | yes |
| Qwen Code | yes | yes | yes | yes | yes | yes |
| Kimi Code | yes | yes | yes | no (indexed folders) | yes | no (no add command) |

Other agents and editors (Copilot CLI, Aider, Windsurf, Zed, and more) get ports and
processes attributed by process signature, without sessions. Missing one you use? Open an
[agent support request](https://github.com/bartan34/yardmaster/issues/new?template=agent-support.yml).

## Install

**Homebrew** (macOS and Linux)

```bash
brew install bartan34/tap/yardmaster                      # CLI + MCP server
brew install --cask bartan34/tap/yardmaster-app           # tray app (macOS)
```

**npm** (macOS, Windows, and Linux; prebuilt binaries)

```bash
npm install -g yardmaster                                 # CLI + MCP server
npx -y yardmaster-mcp                                     # run the MCP server without installing
```

**Scoop** (Windows)

```powershell
scoop install https://github.com/bartan34/yardmaster/releases/latest/download/yardmaster.json
```

**Direct downloads** (latest release)

| Tray app | File |
|---|---|
| macOS (universal) | [Yardmaster-macOS-universal.dmg](https://github.com/bartan34/yardmaster/releases/latest/download/Yardmaster-macOS-universal.dmg) |
| Windows (x64) | [Yardmaster-Windows-x64-setup.exe](https://github.com/bartan34/yardmaster/releases/latest/download/Yardmaster-Windows-x64-setup.exe) |
| Linux (AppImage) | [Yardmaster-Linux-x86_64.AppImage](https://github.com/bartan34/yardmaster/releases/latest/download/Yardmaster-Linux-x86_64.AppImage) |
| Linux (deb) | [Yardmaster-Linux-amd64.deb](https://github.com/bartan34/yardmaster/releases/latest/download/Yardmaster-Linux-amd64.deb) |

CLI and MCP archives for each platform are on the [Releases](https://github.com/bartan34/yardmaster/releases) page.

**First launch on macOS.** The app is not signed by Apple yet, so macOS blocks it, whether
it came from the DMG or from Homebrew. Move it to Applications, then paste this in Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/Yardmaster.app && open /Applications/Yardmaster.app
```

It removes the download mark from Yardmaster only and opens it. Yardmaster then runs in the
menu bar, at the top of the screen. Without Terminal: open the app once, click Done, then
System Settings > Privacy & Security > Open Anyway. In-app updates do not ask again.

**First launch on Windows and Linux.** On Windows, choose
More info > Run anyway (with Smart App Control on, Windows blocks unsigned programs, the
CLI included, until builds are signed). On Linux, `sudo apt install ./Yardmaster-Linux-amd64.deb`, or
`chmod +x` the AppImage (it needs FUSE 2: `libfuse2`, on Ubuntu 24.04 `libfuse2t64`).
More in the [install guide](https://getyardmaster.app/docs/getting-started/install/).

**From source with cargo**

```bash
cargo install --git https://github.com/bartan34/yardmaster yardmaster-cli yardmaster-mcp
```

The tray app also needs Node 22+, pnpm, and the Tauri 2 prerequisites; see
[CONTRIBUTING.md](CONTRIBUTING.md).

## Quick start

```bash
yardmaster now                       # live agent sessions and what each holds
yardmaster whois 3000                # what holds a port, and what to do about it
yardmaster usage --by project        # tokens per project (--by day, model, agent, ...)
yardmaster limits                    # plan limits that were read (nothing is fetched)
yardmaster reclaim                   # what development left on this disk (read-only)
yardmaster reclaim --clean           # dry run: the safe items that would go to the Trash
yardmaster prune                     # dry run: old agent data that could go to the Trash
yardmaster trash                     # what Yardmaster moved to the Trash; `trash restore` puts it back
yardmaster hygiene                   # credentials left on disk, masked
yardmaster config                    # what each agent loads
```

Commands that change files show a dry run first and need `--yes`. The full list is in
the [CLI reference](https://getyardmaster.app/docs/reference/cli/).

## Connect the MCP server

Give your agents the same view you have:

```bash
claude mcp add yardmaster -- yardmaster-mcp
codex mcp add yardmaster -- yardmaster-mcp
```

Other clients, with the binary installed:

```json
{ "mcpServers": { "yardmaster": { "command": "yardmaster-mcp" } } }
```

Or without installing anything, through npm:

```json
{ "mcpServers": { "yardmaster": { "command": "npx", "args": ["-y", "yardmaster-mcp"] } } }
```

It has 17 tools: `list_ports`, `whois`, `get_free_port`, `kill_port`, `wait_for_port`,
`my_footprint`, `get_usage`, `get_limits`, `get_config`, `audit_session`,
`check_secrets`, `check_rules`, `check_skills`, `doctor`, `search_history`,
`spotlight_status` (macOS: which dev folders Spotlight indexes), and
`disk_footprint` (what fills the disk and what is safe to remove; the agent asks you to
clean in the app or with `yardmaster reclaim --clean`).
`kill_port` is graceful unless the agent passes `force`, and it refuses protected
processes (databases, Docker, editors, OS services), other users' processes, and
servers started by a different live agent session. The server has no write tools: it
cannot change configuration, install skills, edit rules, or move or delete files. See the
[MCP reference](https://getyardmaster.app/docs/reference/mcp/).

## Safe by design

- **One kill engine.** Every stop goes through a protected-process list, an identity
  re-check, SIGTERM, a wait, and a verify. SIGKILL needs a second, explicit step.
- **Trash, not delete.** Cleanup only moves files to the system Trash, after a dry run,
  and records them so you can restore. Live sessions, running owner apps, and recent
  writes are refused. The one exception is three owner commands in the app,
  `xcrun simctl delete unavailable`, `xcrun simctl runtime delete` (the runtimes you
  tick), and `pnpm store prune`: the app shows the command and what it removes, and runs
  it only on a second click; what they remove skips the Trash.
- **Vendor CLIs only.** Agent configuration changes through each agent's own `mcp add`
  command. The one vendor-file edit is Claude Code's `statusLine.command`, when you click
  "Set up": dry run, backup, and an exact undo.
- **Masked secrets.** The scanner reports a kind, a key name, a fingerprint, and a masked
  preview. The value never leaves it.
- **No telemetry, no accounts.** The app reads Claude Code's plan limits from
  Anthropic with Claude Code's own sign-in unless you choose "Status line only" in
  Settings, and looks for a new release on GitHub once a day unless you turn that off
  (an update is signed, verified, and installed only on your click). Every other
  request is opt-in: Cursor limits, Codex reset credits, Gemini
  limits, GitHub skill search and install, the health check of a remote MCP server, and
  price estimates (one download of LiteLLM's public price list from
  `raw.githubusercontent.com`; nothing about your usage is sent).

More in [Safety](https://getyardmaster.app/docs/safety/) and
[docs/architecture.md](docs/architecture.md).

## Contributing

Small, focused pull requests are the easiest to review. See
[CONTRIBUTING.md](CONTRIBUTING.md) and the
[good first issues](https://github.com/bartan34/yardmaster/labels/good%20first%20issue).
The website and docs live in this repo under `site/`, so fixing a page needs no Rust
build. Questions: [Discussions](https://github.com/bartan34/yardmaster/discussions) and
[SUPPORT.md](SUPPORT.md). Everyone taking part follows the
[Code of Conduct](CODE_OF_CONDUCT.md).

## Security

Report vulnerabilities privately, as described in [SECURITY.md](SECURITY.md). Do not
attach real transcripts or credentials to reports.

## Acknowledgements

Yardmaster adapts ideas and tables from MIT and Apache-2.0 projects, credited in the
code comments where they are used: [CodexBar](https://github.com/steipete/CodexBar)
(plan limit sources), portman, PortNanny, chrisstampar/ports, WhatThePort, PortPilot,
runhq, portiye, fkill, kondo, portless, and am-i-vibing (port discovery, project and agent
detection, redaction, safe stop, and build-output cleanup).

Yardmaster is an independent project, not affiliated with or endorsed by Anthropic,
OpenAI, Google, Cursor, or any other vendor named here. Product names and logos belong to
their owners. The plan-limit readers use the same endpoints the vendors' own apps use;
those endpoints are not documented public APIs and may change or stop working.

## License

MIT. See [LICENSE](LICENSE).
