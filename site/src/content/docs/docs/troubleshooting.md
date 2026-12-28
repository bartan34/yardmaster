---
title: Troubleshooting
description: "Fixes for Yardmaster problems: the macOS unidentified developer warning, ports with no project, sessions not detected, empty limits, a missing MCP server."
---

Most problems come down to a permission the operating system asked for, a source that is off
until you turn it on, or an agent that needs a restart. Find your symptom below.

## macOS says Yardmaster is from an unidentified developer

Builds are not signed yet. With Yardmaster in Applications, paste this in Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/Yardmaster.app && open /Applications/Yardmaster.app
```

It removes the download mark from Yardmaster only and opens it. You can also open the app
once, dismiss the message, and click **Open Anyway** in System Settings, **Privacy &
Security**. That button is there only after macOS has blocked the app. On
Windows, SmartScreen shows a warning: choose **More info**, then **Run anyway**. See [Install](/docs/getting-started/install/#first-launch-on-macos) for the details.

## The app opened but I see no window

Yardmaster runs in the menu bar on macOS (top of the screen) and in the system tray on
Windows and Linux. Click its icon there. On a Mac with a notch, a full menu bar can hide the
icon: quit another menu-bar app to make room.

## Linux: no tray icon

The tray icon needs a desktop with AppIndicator support. GNOME shows no tray icons by
default. Install and turn on an AppIndicator or KStatusNotifierItem extension.

## A port shows no project

Yardmaster finds the project from the process's working directory. It shows nothing when:

- The process runs from a throwaway folder (`/tmp`, `~/Library`, `/Applications`) or from `/`.
  It then tries the executable's folder and the parent process's folder.
- The folder has no project file (`package.json`, `Cargo.toml`, `go.mod`, and the others) and
  no `.git` within 8 levels.
- The process belongs to another user, or you cannot inspect it. Without elevated rights,
  macOS and Linux hide other users' sockets and details.
- On macOS, you declined a folder-access prompt (Desktop, Documents, removable volumes).
  Yardmaster only reads those folders to detect projects. Allow it in System Settings, Privacy
  and Security, Files and Folders.

Run `yardmaster whois <port>` to see what is known. You can always name the port yourself:
`yardmaster label <port> "my service"`. The full rules are in
[how attribution works](/docs/concepts/attribution/).

## A session is not detected, or shows no state

- Run `yardmaster now`. If the session is missing there too, the app is not the problem.
- Sessions are matched by process and by the files the agent keeps on disk. The agent has to
  be running as its own process: a chat inside the Cursor editor or Antigravity has no process
  and is not shown as live.
- Agents that keep no state file (Copilot CLI, Aider, `agy`) show as running with no working or
  waiting state. OpenCode never shows as waiting. See
  [supported agents](/docs/concepts/supported-agents/).
- A process that runs under `nohup`, `setsid` or a supervisor can lose its link to the agent.
- Terminal focus (**Go to terminal**) needs a terminal it can find. On macOS the first use asks
  for Automation permission for iTerm2 or Terminal. On Linux it needs `xdotool`. Sessions in
  Claude Desktop have no terminal.

## Limits show nothing

Limits are read only from sources you can see and control, and several are off until you turn
them on.

- **Claude Code.** In <kbd>Settings</kbd> → General → Limits, the source is **Auto** by default (OAuth,
  then CLI, then Web). If it reports no sign-in, run `claude` in a terminal, then `/login`
  with your Claude account. An expired sign-in says to run `claude` once to renew it. If you set
  `CLAUDE_CONFIG_DIR` in your shell, the app does not see it: set the folder in the same
  Limits panel. You can also use the status line relay (**Claude Code status line**,
  or `yardmaster limits relay --install`, a dry run until `--yes`), which keeps percentages
  and reset times only.
- **Cursor.** Off by default. Turn it on in Settings → Limits (Cursor app, or a pasted cookie).
- **Codex reset credits and Gemini.** Off by default, turned on in Settings → Limits. The Gemini
  app source needs the Gemini app to be running. The `agy` source runs only while the Gemini
  app is closed.
- **Codex plan limits.** Read from your newest Codex session, so there is nothing until you have
  used Codex.
- A reading that is old is marked stale. Click refresh, or check the refresh interval in
  Settings. Under **Manual**, nothing is fetched in the background.

Run `yardmaster limits` to see the kept readings and their sources.

## macOS asks for Keychain access

Claude Code keeps its sign-in in the macOS Keychain, and Cursor encrypts its token with a key
there. Yardmaster reads them only under **Keychain access** in Settings → Limits: **Never**,
**On open** (the default), or **Always**. **On open** reads them when you open the popover or
main window, never in the background. macOS asks first. Choose **Never** if you do not want
Yardmaster to look, and use another source or the status line relay. The CLI key is
`keychain_access` (`never`, `on_click`, `always`).

## Windows differences

- The Claude Code **CLI** limits source needs the `script` tool, which Windows does not have.
  The option is hidden in Settings on Windows. Use OAuth, Web, or the status line relay.
- The Gemini `agy` source is Unix only. On Windows it is reported as unavailable, not faked.
- The Claude Code sign-in is kept in `.credentials.json` in the Claude Code folder, not in a
  Keychain.
- Processes are stopped with `taskkill` (graceful first, then `/F` only when you force).
- Ports reserved by Hyper-V or WSL appear in use with no owning process. `yardmaster whois
  <port>` explains it. `netsh int ipv4 show excludedportrange` lists the ranges.
- Use Ctrl where this documentation says ⌘.

## The MCP server does not show up in my agent

1. Check the connection: `yardmaster mcp status` lists each agent and whether it starts
   Yardmaster's server.
2. Connect it: `yardmaster mcp connect` previews the change (a dry run), and `--yes` applies it
   through the agent's own CLI. Agents without an `mcp add` command are told where to add it by
   hand.
3. Restart the agent. Agents read their MCP servers when they start.
4. For a manual setup, point the agent at the `yardmaster-mcp` binary. It takes no arguments
   and speaks MCP over stdio. For Claude Code: `claude mcp add yardmaster -- yardmaster-mcp`.
5. A tool can be turned off. `yardmaster mcp tools` shows which are on, and `--enable` turns
   one back on.
6. If the `yardmaster-mcp` path changed (for example after moving the app), `mcp disconnect`
   then `mcp connect` repairs a broken entry.

Remember the MCP server is read-only apart from `kill_port`. It has no tools to change
configuration, install skills, or edit rules, so it will not appear to do those things.

## Where logs and data live

The app keeps a short local log of launches, window events and exits at `logs/app.log` in its
data folder (rotated at 128 KiB). It never contains a project path, a setting or scan output.
Labels, pins, hidden ports and settings live in one config file. The data folder also holds
Reclaim records and the skill and rule backups. The exact folders per operating system, and
what Yardmaster reads and writes, are on [Where data lives](/docs/concepts/data/). The
Settings panel shows the config file's path under **Config file**.

## Report a bug safely

Do not paste transcripts, config files, `--json` output or screenshots that show real project
paths, command lines or tokens into a public issue. Yardmaster masks credentials in its own
output, but your agents' files can hold secrets it cannot see. Describe what you did, the
Yardmaster version (`yardmaster --version`), your operating system, and a trimmed, edited
excerpt. For a security problem, do not open a public issue: follow the
[security policy](https://github.com/bartan34/yardmaster/blob/main/SECURITY.md). For other
help, see [SUPPORT](https://github.com/bartan34/yardmaster/blob/main/SUPPORT.md).

## Next

- [Install](/docs/getting-started/install/)
- [Where data lives](/docs/concepts/data/)
- [Safety](/docs/safety/)
- [Contributing](/docs/contributing/)
