# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Ports and processes started by the Goose CLI are attributed to Goose.
- Reclaim finds the NuGet package cache.

### Fixed

- A config file the app cannot read is kept as `config.json.bad` before the next change saves a new one. It used to be overwritten with the defaults.
- `yardmaster now` shows the start of each session's id, which `end` and `focus` accept.

## [0.2.1] - 2026-12-26

### Added

- **Brazilian Portuguese.** The language picker now offers Português (Brasil).
- Reclaim finds the ccache and sccache compiler caches.

### Changed

- The main window opens on the first launch and says where Yardmaster lives after you close it.
- On macOS, opening Yardmaster again while it runs shows the main window.
- The macOS DMG window shows the command the first launch needs.

### Fixed

- On macOS, the popover opens over full-screen apps and takes the keyboard without switching apps.
- Screen readers now read the hint for the global shortcut field.

## [0.2.0] - 2026-12-19

We rebuilt the app with a Studio redesign of every screen and added signed in-app updates.

### Added

- **In-app updates.** Yardmaster checks daily by default. Turn checks off or check now in Settings → General → Updates. On supported installs, click **Install and restart** to download the update and verify its signature before installation.
- **Spotlight on macOS.** Choose which development folders to exclude from indexing and see how Spotlight CPU use changes.
- **Price estimates.** Opt in to see estimated API costs and cache savings over time.
- **Simulator cleanup.** Review and remove selected simulator runtimes in Reclaim. Yardmaster flags runtimes Xcode no longer lists and leaves them in place.

### Changed

- Now shows hourly token usage, running sessions and plan limits together.
- Reclaim lets you move eligible items to the Trash after reviewing a warning that they may still be in use.

### Fixed

- Refreshed stale Codex limits and stopped counting Claude replies twice in resumed or forked sessions.
- Fixed issues with restoring items from the Trash, stopping processes safely and keeping credentials out of output.

## [0.1.0] - 2026-12-06

First public release: the tray app (macOS, Windows, Linux), the `yardmaster` CLI, and
the `yardmaster-mcp` MCP server. Builds are not yet signed by Apple or Microsoft.

### Added

- **Ports.** Socket discovery from the OS tables (no `lsof`), project detection
  (manifest, monorepo workspace, git branch and linked worktrees), framework labels,
  and the agent session that started each server. `yardmaster list`, `whois`, `kill`,
  `free-port`, `clean`, labels, pins, and hidden ports; `--json` everywhere. Every stop
  goes through one safe-kill path: refuse protected processes, re-check the process,
  stop gracefully, wait, verify, and force only when asked.
- **MCP server** (`yardmaster-mcp`): `list_ports`, `whois`, `get_free_port`,
  `kill_port`, `wait_for_port`, and read-only tools for sessions, usage, limits,
  config, credentials, disk, and history. It refuses protected processes, servers
  another live agent session owns, and anything that is not a dev server unless an
  agent started it.
- **Reclaim for development data.** A catalog of what development leaves on disk
  (package caches, Xcode, Android, toolchains, editors, local models, project build
  output) with sizes, growth, suggestions, Quick clean, and an optional auto clean.
  Everything moves to the system Trash and can be put back from Yardmaster; items
  their owner tracks (simulators, the pnpm store, Docker disks) are handed off with
  the owner's own command instead.
- **Limits from more sources.** Claude Code plan limits from its own sign-in, its CLI,
  or a pasted claude.ai session (Settings → Limits; "Status line only" turns them off),
  and a one-click status line setup that can be undone. Cursor, Gemini, and Codex reset
  credits are off until turned on.
- **Usage ledger.** Token totals no longer drop when a transcript is deleted or
  compacted; Yardmaster keeps counts per session (never prompts or text).
- **Config editing.** Copy MCP servers between agents with each agent's own CLI, link
  and install skills from GitHub (with a preview and updates), edit rule files and
  fix drift, and edit Claude Code and Codex permissions; each change is a dry run first
  and is checked after.
- **Hygiene over time.** An optional scheduled credential scan, a feed of risky
  actions, and `yardmaster hygiene --since-last` for what is new.
- **Languages.** The app speaks English and Turkish (Settings → Appearance →
  Language, or follow the system); files for 18 more languages are ready for
  translators (`docs/translating.md`).

- **Now at a glance.** The main window's Now tab opens with a row of cards: agents
  running and waiting (with what finished today and what was left behind), each tool's
  limit rings, tokens used today split by agent, and the disk the agents' data takes.
  The limits and tokens cards open Usage, the disk card Reclaim. Below them, sessions and ports sit
  side by side in windows 1024 px and wider, each column scrolling on its own;
  sessions that finished today now show there too.
- **Five more agents.** Cursor (the editor's agent and `cursor-agent`), Antigravity,
  Pi, Qwen Code, and Kimi Code sessions appear in History, search, export, the action
  audit, Usage, and the credential scan; their configuration (MCP servers, skills,
  rule files including `QWEN.md`) in Config. `cursor-agent`, Pi, Qwen Code, and Kimi
  Code sessions show live in Now. Reclaim moves Cursor, Pi, and Qwen Code sessions to
  the Trash; Antigravity and Kimi Code sessions are left alone. `qwen mcp add` and
  `pi mcp add` join the copy targets; Kimi Code and Antigravity have no such command
  and are refused. Pi, Qwen Code, and Kimi Code read `~/.agents/skills` themselves, so
  they need no links. `--agent cursor|antigravity|pi|qwen|kimi` works in the CLI and
  the MCP server.
- **Usage by provider.** Tokens are grouped by the model's maker as well (Anthropic,
  OpenAI, Google, DeepSeek, Moonshot AI, Alibaba (Qwen), Zhipu AI, MiniMax, xAI,
  Mistral AI, Meta), worked out from the model id, so DeepSeek, Kimi, or Qwen used
  through any agent is visible. Read from local files only.
- **Popover tabs.** The menu-bar panel has Limits, Sessions, and Ports tabs (⌘1–⌘3).
  Limits shows every tool's windows with the reset time and how old the reading is; a
  tool without local limit data says so instead of showing 0 %. Sessions adds the
  sessions that finished today (while Yardmaster was running). Typing `kill 3000` jumps
  to Ports. The main window is unchanged.
- **Limits in the right-click menu.** One line per tool above the usual items, e.g.
  `Codex: 5-hour 44% (resets 16:00) · Weekly 12%` or `Claude Code: no local data`.
  Rescan now also re-reads the limits.
- **Menu-bar item you arrange.** Settings → Menu bar lists modules to show next to the
  mark: agents running and waiting, ports, dev servers, tokens today, and the Claude
  Code and Codex limits, each as text, a label over the value, two bars (5-hour over
  weekly), or a ring. Drag to order, four presets, and a live preview drawn by the same
  code as the menu bar. On macOS the item is one template image that keeps its width as
  numbers change and stops at 150 pt; on Linux the slots are the indicator label, and
  everywhere they are in the tooltip. Settings from before keep their port count.
- **Claude Code limits.** `yardmaster limits relay` keeps Claude Code's 5-hour and
  weekly limits from the JSON its status line receives (add one line to your status
  line script, or use `limits relay --print` as the status line); the app binary takes
  the same arguments, and Settings shows the line with its path and the last reading.
  Only the percentages and reset times are kept; the optional one-click setup changes
  only Claude Code's `statusLine.command`, with a backup and Undo. `yardmaster limits`, the Usage tab, the tray tooltip, the 80 %/95 %
  notifications, and MCP `get_usage` (`claude_limits`) now cover Claude Code next to
  Codex; tools that keep no limits on disk (Gemini CLI, OpenCode) say so instead of
  showing 0 %.

- **MCP health check.** `yardmaster mcp check <name>` (or `--all`) and a Check button in
  the Config tab start a configured server once, the way its agent would (its command,
  folder, and environment values, given to that process only), ask for its tools, and
  stop it within 10 seconds. Remote servers get the same requests with no credentials;
  a 401 or 403 reads as "needs sign-in". Results show the server's name, version, and
  tools; `mcp check` exits 2 when a server failed or timed out.
- **Install skills from GitHub.** `yardmaster skills add owner/repo[/path][@ref]` and Add
  skill in the Config tab fetch one skill (`git clone --depth 1`, with git's user and
  system configuration off), show the commit, `SKILL.md`, every file, and what the
  Agent Skills checks find, and only then write it to `~/.agents/skills/<name>`. An
  existing skill is never replaced and nothing from the skill runs; `skills link`
  shares it with the agents.
- **Edit rules and fix drift.** `yardmaster rules edit <file> --from <file|->`,
  `yardmaster rules fix <file>`, and the Rules section of the Config tab change a
  `CLAUDE.md`, `AGENTS.md`, or `GEMINI.md` after a diff preview. Fixing drift makes
  `CLAUDE.md` (or `GEMINI.md`) import the `AGENTS.md` next to it (`@AGENTS.md`) and
  says how many lines would stop loading. The old file is backed up to Yardmaster's
  data folder first, the new one is written atomically and read back.
- **Copy MCP servers and share skills.** `yardmaster mcp copy <name>` adds a server
  one agent has to the others by running each agent's own command (`claude mcp add`,
  `codex mcp add`, `gemini mcp add`, `opencode mcp add`); Yardmaster never edits their config files.
  Servers that carry environment values, headers, or credentials are not copied.
  `yardmaster skills link` / `unlink` share skills from `~/.agents/skills` with Claude
  Code, Codex, Cursor, and Gemini CLI as symbolic links, never replacing a folder and
  removing only links into that folder. Both are a dry run until `--yes`; the Config
  tab offers the same with a preview before anything changes.
- **Gemini CLI sessions.** Sessions Gemini CLI keeps in `~/.gemini/tmp/<project>/chats/`
  (JSONL and the older JSON files; `GEMINI_CLI_HOME` honoured) appear in `sessions`,
  History, search, Markdown export with `gemini --resume <id>`, `audit`, Usage, and the
  credential scan, with subagents folded into their parent and rewound turns left out
  of the transcript (their tokens still count). A running `gemini` shows its session,
  title, and working / waiting / idle state in Now. Reclaim moves a Gemini session
  with its log, tool output, and plan files to the Trash, and restores it. `mcp copy` now adds
  servers to Gemini CLI with `gemini mcp add --scope user`.
- **OpenCode sessions.** Sessions OpenCode keeps in `opencode.db` (1.x and 2.x schemas)
  appear in `sessions`, History, search, Markdown export, `audit`, and Usage, with
  tokens per model and child sessions folded into their parent. The database is opened
  read-only; Reclaim leaves these sessions alone (they share one file). A running
  `opencode` shows its session, title, and working / idle state in Now, and the
  credential scan (`hygiene`, the Hygiene tab) reads OpenCode's stored messages,
  reporting each place as `opencode.db:<message>`.
- **Bind verdict and stable ports.** `whois` (CLI and MCP) answers "what holds this
  port and what should I do": free, your own session, another live session, a leftover
  of an ended session, protected, another user, or a person's server, with the action
  (bind, reuse, stop then retry, use another port) and a free alternative.
  `free-port --stable` and MCP `get_free_port { stable_for }` give each folder or
  worktree the same port every run.
- **Config: OpenCode and skill checks.** `yardmaster config` and the Config tab read
  OpenCode's MCP servers, permissions, `AGENTS.md` rules, and skill folders (both config
  generations, JSON with comments), and check every `SKILL.md` against the Agent Skills
  specification (front matter, name, description, length).
- **Quota alerts (app).** The tray app reads Codex's plan limits every minute from its
  latest rollout and notifies when a window passes 80 % and 95 % (setting "Notify when
  Codex limits pass 80 % and 95 %"); the tray badge turns on at 95 % and the tooltip
  shows the shortest window.
- **Waiting for you (tray menu).** Sessions waiting for the user are listed in the tray
  menu; clicking one brings its terminal to the front.
- **Limits (CLI).** `yardmaster limits` (`--json`) prints Codex's newest plan limits in
  about 10 ms, without a session scan.
- **MCP: `get_config` and `audit_session`.** Read-only tools: what the agents load (MCP
  servers, skills, rules and drift, hooks, permissions, findings) and what a session did
  (every tool call with risk flags, commands, files written; the calling session by
  default). Secret scanning is deliberately not exposed over MCP.
- **Focus (CLI).** `yardmaster focus <pid | session-id>` brings the terminal of a running
  agent session to the front: the exact tab in iTerm2 and Terminal, else its window.
- **Terminal and worktree in `yardmaster now`.** The live-sessions table shows which
  terminal hosts each session and, for a git worktree, `worktree <branch>` (or
  `(detached)`) next to the project.
- **Hygiene (CLI).** `yardmaster hygiene` (`--agent`, `--sessions-only`, `--config-only`,
  `--limit`, `--all`, `--json`) finds credentials agents left in transcripts, tool output,
  edit snapshots, and config files. Previews are masked; it exits 2 when a
  high-confidence credential is found.
- **Audit (CLI).** `yardmaster audit <session-id>` (`--risky`, `--json`) shows what one
  session did: commands run, files written and read, URLs fetched, and risky actions.
- **Config (CLI).** `yardmaster config` (`--what mcp,skills,rules,hooks,permissions,findings,files`,
  `--project`, `--agent`, `--limit`, `--json`) lists what Claude Code, Codex, Cursor,
  and Gemini CLI load from disk and what deserves a look.
- **Usage.** `yardmaster usage` (`--days`, `--by day|agent|project|model|session`,
  `--agent`, `--project`, `--json`), the MCP tool `get_usage`, and a Usage tab in the
  app (⌘4) show the tokens Claude Code and Codex used per local day, agent, project,
  model, and session, read from their local files. Codex's last reported plan limits
  are shown with their age, and a window that has reset since is marked as out of date.
  Token counts only; Yardmaster shows no prices. Codex session totals now use the largest value of
  each counter so they equal the per-day sums (a difference of a few tokens per
  session).
- **Reclaim leftovers and worktrees.** `yardmaster prune --what caches,worktrees` (and
  a What control in the app's Clean up) also moves what agents leave behind to the Trash:
  Claude Code debug logs with no session, shell snapshots, per-project MCP logs; Codex
  temporary clones and interrupted writes; and git worktrees Claude Code and Codex
  created. Same path as sessions: dry run first, restore any time. Snapshots
  and MCP logs a running session may use stay, a worktree any process works in stays,
  and a worktree moves only when git has all of its work (nothing uncommitted or
  untracked, `HEAD` on a branch or tag).

### Packaging

- **Ways to install.** Homebrew (`brew install bartan34/tap/yardmaster` for the
  CLI and MCP server, `brew install --cask bartan34/tap/yardmaster-app` for the app),
  npm (`npm i -g yardmaster`; `npx -y yardmaster-mcp` starts the MCP server, with
  prebuilt binaries for macOS, Linux (glibc 2.35+), and Windows and no install script),
  `cargo install --git`, and a Scoop manifest on each release. The Linux `deb` depends on
  `libayatana-appindicator3-1`, so it installs on Debian 11+ and Ubuntu 22.04+.
- **Stable download links.** Every release also carries
  `Yardmaster-macOS-universal.dmg`, `Yardmaster-Windows-x64-setup.exe`,
  `Yardmaster-Linux-x86_64.AppImage`, and `Yardmaster-Linux-amd64.deb`, so
  `releases/latest/download/<name>` always points at the newest build, plus a
  `SHA256SUMS` file.

### Changed

- **Charts and limits get colour.** Usage shows each tool's limits as rings coloured by
  level (under 75 %, 75–89 % "Near limit", 90 % and up "At limit", always with the
  words), the per-day chart as thin iStat-style bars, and each agent has its own
  colour dot. The palette (chart series per theme preset, vendor colours, limit
  levels) is checked for contrast and colour blindness in light and dark.
- **Usage tab redesign.** Limits sit on top, one card per tool. The per-day chart
  stacks each day by agent in its colour, or by kind (input + output against cache);
  hovering a day lists each part's tokens in the legend. Agent, project, model, and
  session rows carry the agent's colour dot and a bar split by agent, and the lists sit
  in two columns on a wide window.
- **`yardmaster limits --json`** prints a list of `{agent, limits}`, one per tool,
  instead of Codex's reading alone.
- **A limit window past its reset reads 0 %** (CLI, app, tray), with the time it reset,
  instead of the old percentage struck through as "reset since".

### Fixed

- **The macOS menu-bar item no longer turns invisible after a redraw** (a new count or
  the pulse): every image is set as a template, so it stays readable on a dark menu bar.
- **Reclaim can filter by Gemini CLI**, and the empty state names it.
- **The tray tooltip no longer shows a window's old percentage after it resets.**
- **The ended-agent badge is outlined** instead of struck through; Settings in the main
  window has no Done button.

- **Config sees both Claude Code state files.** When Claude Code keeps a second
  `.claude.json` (started with `CLAUDE_CONFIG_DIR`, for example from a shell alias),
  `yardmaster config` and the Config tab read it too and label its servers with the
  file. `mcp copy` still writes only `~/.claude.json`, the desktop app's file.
- **Main window keeps each tab's work.** Switching tabs no longer drops an apply, a
  clean-up, or a credential scan in progress, or its result; each view keeps its
  filters too. The Hygiene tab can now filter by OpenCode.
- **Credential scan: tokens joined to their key.** `TOKEN=ghp_…` or `session:eyJ…`
  written as one word is now reported as the token it is (high confidence, with its
  key) instead of a medium-confidence key and value.

[Unreleased]: https://github.com/bartan34/yardmaster/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/bartan34/yardmaster/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/bartan34/yardmaster/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/bartan34/yardmaster/releases/tag/v0.1.0
