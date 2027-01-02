# Architecture

This document describes the code as it is: the crates, each module's responsibility,
and the invariants every client keeps. Yardmaster covers ports and their owners, live
agent sessions (Now), agent and dev-disk cleanup through the system Trash (Reclaim),
a cross-vendor session browser (History), token usage and plan limits (Usage), what each
agent loads (Config), and credentials and risky actions agents left behind (Hygiene),
across Claude Code, Codex, Gemini CLI, OpenCode, Cursor, Antigravity, Pi, Qwen Code, and
Kimi Code. It grows as modules land.

## Principles

1. **One core, thin clients.** `yardmaster-core` owns all facts and all side effects. The
   CLI, MCP server, and Tauri app format and present; they do not compute.
2. **Cheap polling.** Discovery reads OS socket tables directly (`listeners` crate) and
   refreshes only the PIDs that own sockets plus their ancestors (`sysinfo` with
   `ProcessesToUpdate::Some`). No subprocess is spawned per poll. Target: a 2-second
   poll loop with negligible idle CPU.
3. **Safe by construction.** Termination has exactly one engine in `kill` with refusal
   rules, identity checks, and graceful-then-forceful escalation. `kill_safely` (a
   port's owner) adds verification that the port is actually free afterwards;
   `stop_process_safely` (a session or a leftover) is the same engine without a port.
4. **Secrets never leave the core.** Only an allowlist of environment variable names is
   read from other processes; command lines are redacted before they reach any client.
5. **Cross-platform first.** Everything must build and pass tests on macOS, Linux, and
   Windows in CI. OS-specific code sits behind `cfg` with a documented fallback.

## Crate: `yardmaster-core`

| Module | Responsibility | Status |
|---|---|---|
| `model` | `Snapshot`, `PortEntry`, `Protocol`, `BindScope`. Serde wire format shared by all clients. | done |
| `discovery` | `Discovery` engine: enumerate sockets, merge dual-stack binds, build the process table, run project/agent/classification enrichment, redact. | done |
| `process` | `ProcessTable`: facts for listener PIDs and their ancestors (bounded), allowlisted env markers, macOS argv/env overrun sanitiser. `collect_all` reads every visible process without markers; `load_markers` adds them for chosen PIDs; `descendants` walks the tree breadth first (a child never older than its parent, ≤ 4096). `ProcessScanner` owns the `sysinfo` state so other crates need not depend on it. | done |
| `project` | `infer()`: bounded manifest walk, monorepo `repo/package` naming, `git` (file-based branch/worktree) and `framework` (cmdline basename rules, dependency tables) submodules. | done |
| `agent` | Attribution to Claude Code / Codex / Cursor / … via env markers merged up the launcher chain and ancestor signatures; session liveness; orphan reasons. `signature` is public; the Claude desktop app (`…/Claude.app/Contents/…` outside `…/claude-code/`, or `AnthropicClaude` on Windows) is `ClaudeDesktop`, a host like an editor, never Claude Code. | done |
| `classify` | `Category` (Dev/Database/Docker/Editor/System/Other) with hidden-by-default, helper-port, and protected-by-default flags. | done |
| `kill` | One private engine (`terminate`): refuse → identify → tree snapshot → graceful → backoff wait → verify → optional force. `taskkill` on Windows. Two entry points: `kill_safely(&PortEntry)` (verifies the port is free, `KillReport`) and `stop_process_safely(&ProcessTarget)` (`StopReport`; a `ProcessTarget` is pid + name + exe + start time + same-user, built from a `PortEntry` or a `ProcessFacts`). Supervisor hints. | done |
| `redact` | Secret masking (`KEY=…`, `--flag=…`, URL credentials, bearer tokens) and control-character stripping. | done |
| `free_port` | First free TCP port in a range, checked against the snapshot and a real bind. `stable(snapshot, dir, from, to) -> StablePort { port, preferred, running_here }` gives a folder (or worktree) the same port every run: it starts at `preferred_port` (`from + fnv1a64(folder) % span`; the folder canonicalised, trailing separators stripped, lowercase on Windows) and walks upward with wrap-around to the first port held by a TCP listener whose cwd is inside the folder (`running_here`) or free and bindable. Nothing is stored. A port below 1024 that cannot be bound gets the "needs elevated rights" hint, not "another user". | done |
| `verdict` | "I want to bind this port": `verdict(snapshot, port, &VerdictContext { me, cwd, extra_protected }) -> Verdict { port, kind, action, message, alternative, pid, same_project }`. Looks up the TCP listener, bind-probes when nothing visible listens, then the pure `classify` decides in order: nothing listens → `free` / `bind` or `unbindable` / `use_another_port`; another user's process → `other_user`; protected (built-in list + `Config.protected`) → `protected`; the caller's own session (`AgentOwner::same_session`) → `own_session` / `reuse`; another live agent session → `other_live_session` / `use_another_port`; a leftover (dead agent session, `CwdDeleted`, `AgentSessionEnded`; never the weak `LauncherGone`) → `ended_session` / `stop_then_retry`; anything else → `human`, `reuse` in the caller's project, else `use_another_port`. `same_project`: the listener's project root is the caller's cwd or an ancestor, or its cwd is inside the caller's; false when either side is unknown or a filesystem root, and `verdict()` ignores a caller cwd that is home or above. For `use_another_port` and `stop_then_retry` it adds `alternative` (first free port above, up to +100, else the default range). It never stops anything. | done |
| `error` | `Error` / `Result`. | done |
| `config` | One JSON file in the OS config dir (`~/Library/Application Support/yardmaster/config.json`, `$XDG_CONFIG_HOME/yardmaster/`, `%APPDATA%\yardmaster\`; override with `YARDMASTER_CONFIG_DIR`; a `portkit/config.json` from before the rename is carried over on the first load when the new file is missing). Holds extra protected substrings, per-port labels, pins, user-hidden ports (all keyed `tcp:3000`, not by PID), and `AppSettings` (shortcut, notification toggles for new ports, orphans, agents, and plan limits (80 %/90 %), show-hidden, theme, accent, panel opacity, text size and weight, window size, tray icon/count/pulse/attention, menu-bar slots (`menu_bar`: an ordered list of `MenuSlot { module, style }`, `None` until the user arranges it, when `tray_count` decides; read through `AppSettings::menu_bar`, which keeps each module once, never returns an empty list, and skips slots a later version added), assistant, search engine, Reclaim's `auto_clean` (off by default), `auto_clean_targets`, `low_space_gb`, the Reclaim notices (`notify_low_space`, `notify_reclaim_worth` with `reclaim_worth_gb`, `notify_reclaim_growth` with `reclaim_growth_gb`; all off by default, sizes 1–1000 GB), and the folders it looks for project build output in (`reclaim_agent_folders`, on by default, `reclaim_roots`, and `reclaim_downloads`, off by default); enums serialise lowercase, numeric fields are clamped by `AppSettings::clamped` on load and update). Missing file → defaults; corrupt file → `Error::Config`, never silently reset: the CLI stops, and the app runs on the defaults and renames the file to `config.json.bad` before its first save (`Config::set_aside`; no save when that fails). Saves are atomic (temp file + rename). Shared by CLI (`kill` honours `protected`, `list` shows labels, `yardmaster settings` prints it) and app. `data_dir()` is the app's own data folder (the Reclaim archive lives there): `~/Library/Application Support/yardmaster`, `$XDG_DATA_HOME/yardmaster` or `~/.local/share/yardmaster`, `%LOCALAPPDATA%\yardmaster`; override with `YARDMASTER_DATA_DIR`. | done |

### Data flow

```
OS socket tables ──listeners──▶ raw Listener set
                                   │ filter TCP LISTEN (+ UDP), drop port 0
                                   │ group by (port, protocol, pid), merge bind addrs
                                   ▼
             ProcessTable::collect(listener pids → ancestors, ≤ 24 hops)
                                   │ + ensure(session pids named by markers)
                                   ▼
     per entry: project::infer ─▶ agent::attribute ─▶ classify ─▶ orphan_reason
                                   ▼
                          Snapshot { entries: Vec<PortEntry> }   (cmdline redacted)
                                   │
              ┌────────────────────┼─────────────────────┐
              ▼                    ▼                     ▼
        CLI table / JSON      MCP tool results      Tauri poller → PortRow diffs → React
```

### Invariants

- Every termination goes through the `kill` engine, reached only via `kill_safely` or
  `stop_process_safely`. It refuses PID ≤ 1, our own process, other users' processes,
  and the protected list (unless `allow_protected`), re-checks name and start time so a
  recycled PID is never signalled, and reports `PermissionDenied` rather than erroring.
- `process::MARKER_KEYS` is the only set of environment variables ever read from other
  processes. Marker *values* are used for attribution and then dropped; the wire format
  carries only agent name, confidence, evidence, and an 8-character session id.
- `PortEntry.cmdline` is always the redacted form.
- `agent::orphan_reason` never treats "parent is PID 1" alone as an orphan: agent-started
  servers routinely daemonise (Astro 7 does it deliberately). The `LauncherGone` hint
  additionally requires a recognised dev runtime and no known owner, and is informational.

### Heuristics worth knowing

- **Project name**: walk up from cwd at most 8 levels, stopping at `/` and below `$HOME`.
  Per directory, check every manifest (package.json, Cargo.toml, go.mod, pyproject.toml,
  composer.json, Gemfile, mix.exs, requirements.txt, pom.xml, build.gradle, *.csproj);
  when several exist, the process runtime breaks the tie (a Tauri app is `package.json`
  for `node` and `Cargo.toml` for `cargo`). Keep walking to find a workspace root
  (pnpm-workspace.yaml, `workspaces` in package.json, `[workspace]`, go.work, lerna,
  nx, turbo) and name packages `repo/package`. Throwaway cwds (`/`, `$HOME`, `/tmp`,
  `~/Library`, `/Applications`, …) fall back to the executable's directory, then the
  parent process's cwd.
- **Framework**: match argv tokens by *basename* only (`vite`, `next`, `manage.py
  runserver`), including the parent's argv because `next-server` rewrites its own; then
  dependency tables per manifest kind; major version from the dependency string or a
  `(v14.2.3)` title suffix.
- **Git**: `.git` may be a file. `gitdir:` pointing into `…/worktrees/<name>` is a
  linked worktree; `…/modules/<name>` is a submodule. `HEAD` is read from the linked
  gitdir, not the main one. A missing gitdir means the worktree was pruned.
- **Agent markers**: `CLAUDECODE=1` + `CLAUDE_CODE_SESSION_ID` + `CLAUDE_PID`,
  `CODEX_THREAD_ID`, `CURSOR_AGENT`, `GEMINI_CLI`, `TERM_PROGRAM=vscode` (fork resolved
  via `VSCODE_GIT_ASKPASS_*`), and others in `process::MARKER_KEYS`. Markers are merged
  from the listener up to 10 ancestors (nearest wins) and never read through `tmux`,
  `screen`, `zellij`, `sshd`, or init. Session liveness = the session PID exists *and*
  still matches the agent's signature.

### Known platform notes

- **macOS**: unprivileged users see only their own processes' sockets. Root-owned or
  other users' listeners are missing; a privileged helper is a v1.x item. When a
  process rewrites its own `argv` (`next-server (v14.2.3)`), `sysinfo` reads past the
  real arguments into the environment block; `process::sanitize_cmdline` cuts the
  trailing `UPPER_CASE=value` run. Apple-signed platform binaries expose no environment.
- **Linux**: same restriction via `/proc`; `listeners` uses procfs; environments come
  from `/proc/<pid>/environ` for own-user processes.
- **Windows**: `listeners` uses `GetExtendedTcpTable`; environments are read from the
  PEB by `sysinfo` and are unavailable for elevated processes. Ports reserved by Hyper-V
  appear "in use" with no owning process (`netsh int ipv4 show excludedportrange`).
  Kill uses `taskkill /PID <pid> /T` then `/F`; "Access is denied" maps to
  `PermissionDenied`.

## Crate: `yardmaster-space` (`crates/space`)

Reclaim v2: what development left on this disk. Depends on `yardmaster-core` and
`sysinfo` (volume totals; already in the tree through core); std threads, no tokio.
On Windows also `trash` (MIT, Byron/trash-rs) for the Recycle Bin. Cleaning follows
the deletion invariant in CLAUDE.md: a dry run, then a move into the system Trash that
is re-checked before it happens and recorded so it can be undone.

| Module | What it does |
|---|---|
| `env` | `Env { home, os }` plus the environment variables a catalog may read, the project roots (`with_projects`, cleaned up by `projects::roots`: absolute, never `/`, the home folder, or a folder above it, each once, none inside another), and whether Downloads is offered (`with_downloads`, off by default). Every catalog path comes from it (`cache_dir`, `app_support`, `data_dir`, `local_app_data`, `path_var` resolving `~` and relative values against home), never from `std::env`, so tests resolve the whole catalog inside a temporary home for any `Os`. |
| `model` | `Class` (`safe`: re-created on demand, nothing user-made; `review`: costly or impossible to get back; `elsewhere`: its owner tracks it, never moved, with a `Handoff { command, app, how }`), `Group` (list order: agent data, Xcode, Android, package caches, toolchains, test browsers, editors, local AI, containers, projects, Downloads, app caches), `Target` (stable kebab-case `id`, name, `about`, `after`, class, `Unit`, resolved `paths`, `owners` process names), `Unit` (`Whole`, `Children { only, label }`, `Custom(fn(&Path, &Env) -> Vec<ItemSpec>)`), `ItemSpec` / `Item` (paths that move together, label, `keep` reason for items never offered, e.g. the default toolchain; `class`, only ever stricter than the target's; `note`, one phrase on why or how it comes back; `owner`, a process name that keeps this one item while it runs, as an Electron app's folder name), `Measure`, `TargetReport`, `Disk`, `SpaceReport`. |
| `catalog` | `catalog(&Env) -> Vec<Target>`: every target for the OS in list order, each honouring its tool's own variables first (`npm_config_cache`, `GOMODCACHE`, `GRADLE_USER_HOME`, `ANDROID_AVD_HOME`, `PLAYWRIGHT_BROWSERS_PATH`, …). Xcode DerivedData folders are named after the workspace their `info.plist` records (`WorkspacePath`, 64 KB cap), marked "(project gone)" when that folder no longer exists. IntelliJ-based IDEs (JetBrains, Android Studio) keep one system folder per product and version that also holds the IDE's `LocalHistory`, plugins, and project settings: their items are only that version's rebuilt sub-folders (`caches`, `index`, `tmp`, `compile-server`, `compiler`, `global-model-cache`, `gmaven.index`, `jcef_cache`, `vcs-log`, `log`), and only in folders whose name is a known product followed by a version (so JetBrains Toolbox and Chrome under `Google` are never items). Yarn Berry's global cache is review: Plug'n'Play projects load packages from it. Xcode device support and IntelliJ-based IDE versions mark the newest per platform or product for review ("Newest iOS here") and note the rest ("Older than iOS 18.2"), comparing versions numerically. macOS app caches: `wallpaper-cache` (safe) is `com.apple.wallpaper.caches` in the per-user cache folder, the `C` sibling of a `TMPDIR` shaped `…/folders/<xx>/<yyyy>/T`, canonicalised so no linked `/var` is in the path (no `TMPDIR` of that shape, no target); `wallpaper-aerials` and `crash-reports` (`~/Library/Logs/DiagnosticReports`, files only) are review. `electron-app-caches` (safe) is one item per app-support folder with a regular `Local State` file (the editors with their own targets left out), holding only `Cache`, `Code Cache`, `GPUCache`, the Dawn caches, and `Crashpad/{completed,pending}` (never cookies, `Local Storage`, `IndexedDB`, or `Service Worker`), each item owned by its folder's name so it stays while that app runs. `cursor-state-db` (elsewhere, Cursor) shows `globalStorage/state.vscdb` with its `-wal`/`-shm` and hands off to Cursor: it holds the chats and settings. Tests check unique ids, a handoff exactly for `elsewhere`, group order, that Safe and Review paths stay inside the user's folders, and that no Safe target reaches what an IDE keeps. |
| `projects` | Project build output under the roots only; the home folder is never crawled. `find(root)` walks breadth first, at most 4 levels and 5,000 folders per root, never following links or entering hidden folders, output folders, or dependency trees. A folder counts as output only when a marker file next to it names it (`Cargo.toml` → `target`; `package.json` → `node_modules`, `.next`, `.nuxt`, `.svelte-kit`, `.turbo`, `.parcel-cache`, `.angular`, `.nx`, `.astro`, `.docusaurus`, `.expo`; `angular.json` → `.angular`; `nx.json` → `.nx`; `pyproject.toml` / `requirements.txt` → `.venv`, `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `.tox`, `.nox`; `tox.ini` → `.tox`; `noxfile.py` → `.nox`; `Podfile` → `Pods`; `pubspec.yaml` → `.dart_tool`, `build`; Gradle files → `build`, `.gradle`; a `*.xcodeproj` → `build`; `Package.swift` → `.build`; `pom.xml` / `build.sbt` → `target`; `mix.exs` → `_build`, `deps`, `.elixir_ls`; Gradle also → `.cxx`; `composer.json` → `vendor`; `Gemfile` → `.bundle`, `vendor/bundle`; `elm.json` → `elm-stuff`; `deps.edn` → `.cpcache`; Cabal → `dist-newstyle`; `pixi.toml` → `.pixi`; `*.ipynb` → `.ipynb_checkpoints`; `*.tf` → `.terraform`; `project.godot` → `.godot`; `*.uproject` → `Intermediate`, `Saved`, `DerivedDataCache`, `Binaries`; Unity's `ProjectSettings/ProjectVersion.txt` → `Library`, `Temp`, `obj`; `package.json` also → `coverage`, `storybook-static`, `.vite`, `.output`, `.vercel/output`; gated, offered only with a proof file: .NET project files → `bin`, `obj` (with `obj/project.assets.json`), `CMakeLists.txt` → `build`, `cmake-build-*` (with `CMakeCache.txt` inside); a folder holding a `CACHEDIR.TAG` with the standard signature counts whatever its name; `build.zig` → `.zig-cache`, `zig-cache`, `zig-out`; `stack.yaml` → `.stack-work`; never `dist` or `.cache`, which can be deliverables or shared; adapted from kondo, MIT) and it is a real folder. A `target`, `.venv`, or `node_modules` without the file its tool leaves inside (`CACHEDIR.TAG` or `.rustc_info.json`; `pyvenv.cfg`; npm's, pnpm's, or Yarn's lock record) is review with "No build marker inside"; the others carry how they come back ("Comes back with pnpm install", by lockfile). Inside a git repository it must also be ignored and hold no tracked file: one `git -C <repo> -c core.fsmonitor=false check-ignore -- <paths>` per repository, then one `git ls-files -z --` over what it named (no optional locks, no prompt, ended by handle after 5 s); a tracked folder, a tracked file inside an ignored one, a failed git, or a missing git drops the repository's outputs. A project's activity is the newest change in its tree (up to 8 levels and `MAX_ACTIVITY_ENTRIES` (10,000) entries, skipping the outputs, hidden folders, and dependency trees) and its repository's `index`, `HEAD`, and `logs/HEAD`; 30 days without one is `Idle` (target `project-output-idle`, safe), anything newer is `Recent` (`project-output-recent`, review), and so is a project too big or partly unreadable to tell, and any output outside a git repository. `check-ignore` runs with `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, and `GIT_CEILING_DIRECTORIES` removed. Items are named by their path from the root's own folder (`code/site/node_modules`). `downloads-installers` (review, only with `with_downloads`) offers regular files in `~/Downloads` ending in an installer or archive extension and unchanged for 30 days by the newest of modification and status-change time (creation time on Windows), since browsers often keep the server's date as the modification time. |
| `size` | `measure_all(&[Vec<PathBuf>], threads) -> Vec<Measure>`: one pool of walker threads (default: CPU count clamped to 2–8) over a shared queue of folders tagged with their item. Sizes are allocated blocks (`st_blocks * 512`) on Unix, file lengths on Windows; links are never followed; a walk never crosses into another file system; a file with several hard links counts once per item and adds to `frees` only when every link is inside the item (pnpm, Bun, uv). APFS clones are not detected. Unreadable folders are counted, not fatal; a folder whose walk panics counts as unreadable and never stalls the pool. `SpaceReport::frees_of(class)` sums `frees` of the items not kept: every "safe to clean" total (app overview, low-space notice, MCP) uses it, so a hard link shared between targets is never promised twice. |
| `disk` | `disk_for(path) -> Option<Disk>`: the longest mount point holding the path, from `sysinfo::Disks`; on macOS the Data volume takes the `/` volume's name. |
| `scan` | `scan(&[Target], &Env, &ScanOptions { only, threads }) -> SpaceReport`: resolves each target's existing folders into items (`resolve`, shared with `clean`), drops any item outside its folder (a `Whole` item must be the folder itself, others strictly below it with no `..`), measures all items in one walk, sorts items largest first, and adds the disk. Project discovery runs once per scan (`projects::session`: the idle and recent targets share one walk per root and one `git check-ignore` per repository, the per-project activity walks run in parallel and stop at the first change that makes a project recent; nothing outlives the call, so the cleaner's re-check reads the disk again). `SpaceReport::drop_moved` takes what a clean moved out of a report (by target and the item's paths) and `merged(ids, fresh, catalog)` swaps in a scan of just those targets (`only`), so the app keeps one report without measuring everything again. |
| `snapshot` | The last report on disk, so the app shows numbers at once after a restart: `save(path, &SpaceReport)` writes `data_dir()/reclaim/last-scan.json` (`FILE`; folder 0700, file 0600, temporary file, sync, rename) and `load(path, &catalog)` reads it back (`VERSION` 1, at most 64 MiB; a missing, broken, or older file is nothing) and re-attaches each target to today's catalog, dropping ids it no longer has. It holds what the report holds (target ids, item paths, sizes, ages, the disk), never file contents. |
| `busy` | What keeps an item in place: `Busy::scan()` (every process but this one, from core's `ProcessScanner`, and the moment it was read; an empty list means it could not be read, `known()` is false, and every item is refused); `owner(&[name])` matches a process name, executable name, or the script `node` / `bun` / `deno` runs (`pnpm.cjs` → `pnpm`; case-insensitive, `.exe` ignored) or, on macOS, an executable inside `<owner>.app/`; `working_inside(&[path])` finds a process whose working folder or executable is in the item (component-wise, also against the item's resolved path, so a linked folder counts); `recent(newest_ms)` is a write within `RECENT_WRITE_MS` (10 min; a time in the future counts). Open files are not checked (no `lsof`). |
| `clean` | The only way a catalog item leaves. `plan_clean(&[Target], &Env, &Selection) -> CleanPlan` is the dry run: `Selection::Safe { targets }` (Quick clean: safe targets, items not kept), `Target { id }` (every item of one target), or `Items { items: [Pick { target, path }] }` (by main path); items are resolved from the catalog now, never from a stored report, measured, and vetted. `CleanRefusal`: `elsewhere` (the owner tracks it), `kept` (the catalog keeps it, or it lies inside a folder the user excluded in `reclaim_exclude` or holds one: `scan::resolve` marks it "You excluded this folder", so scan, plan, clean, and auto clean all see the same keep), `not_listed`, `now_review` (an item-level class, which may only be stricter than its target's, now asks for a review), `gone`, `link`, `linked_folder` (a folder between the item and the home folder, or up to `/` for a path outside home, is a symbolic link or unreadable: the move could land somewhere the catalog never named), `other_volume` (a path on another device than home: the Trash is a rename), `owner_running`, `in_use` (a process works or runs from inside; for project build output, anywhere in its project), `recently_written`, `unreadable` (some folders in it could not be read, so its size and age are not known), `processes_unknown` (the process list could not be read). `owner_running`, `in_use`, and `recently_written` together are "in use" (`CleanRefusal::is_in_use`), the one kind of refusal the user may overrule: `vet` runs every other check and `in_use` collects all three reasons (in that order). `plan_clean_confirmed(…, confirmed: &[Pick])`, the app's planner, marks those refusals `CleanRefused.confirmable` with every reason in `CleanRefused.in_use`, and plans the picks the user confirmed with `CleanItem.confirmed` and the reasons found, so `clean_safely` skips the in-use checks again for that item while running every other check. `plan_clean` and `plan_clean_with_threads` (the CLI, auto clean) never mark anything confirmable. `plan_clean_with_threads` caps the walk's threads (auto clean uses 2); `clean_safely` walks again with the same cap. `CleanPlan` has private fields and no `Deserialize`. `clean_safely(&CleanPlan, &Trash) -> CleanReport { batch, moved, refused, failed, bytes }` takes a fresh process list, resolves each planned target again once (each item must still be one of its catalog items with the same paths), walks every item again, re-vets it, and moves it through one `BatchWriter`; each `Cleaned` names the item's target and paths so a client can drop exactly those from what it shows. |
| `trash` | The only mover (agent data uses it too, through `yardmaster-agents::prune`). `Trash::new(&Env, state)` / `default_location()` (journal in `data_dir()/reclaim`). macOS: a rename into `~/.Trash` with Finder-style `name 2` names. Linux: the freedesktop Trash in `$XDG_DATA_HOME/Trash` (`info/<name>.trashinfo` reserved with `create_new` before the rename into `files/<name>`, path percent-encoded, deletion date in UTC where the spec asks for local time: only a file manager's "trashed on" column shows it). Windows: the `trash` crate's Recycle Bin, restored through `os_limited::restore_all`. Same volume only: a rename that crosses volumes (`EXDEV`) is reported, never copied. Refused before any move: relative paths, `..`, the root, home and its ancestors, the Trash itself, and Yardmaster's records. `batch()` gives a `BatchWriter` (`<ms>-<pid>-<n>` ids); `move_item(what, label, &[(path, bytes)])` moves an item's paths all or nothing (moved paths come back on failure) and appends one `moved` line per path to `trash.jsonl` (0600, append-only) in one write after the move, starting a new line when an earlier write stopped halfway; each line keeps what identifies the path in the Trash (`Ident`: device, inode, creation time where known); a journal write that fails moves the item back, never over something that took its place. `batches()` reads the journal newest first, each item `in_trash`, `restored { at_ms }`, `gone` (emptied, moved away, or another item has its name in the Trash now: never put back in its place), or `unknown` (macOS without Full Disk Access cannot look into the Trash). `restore(batch, item)` puts items back all or nothing, never over something that is there, and appends a `restored` line; when macOS refuses the rename it says to drag the item back in Finder. |
| `history` | Growth over time: `History::new(state)` / `default_location()` (`data_dir()/reclaim/history.jsonl`). `Point::of(&SpaceReport, day)` keeps a local day, the scan time, disk total and free, and bytes per target id; no paths. `record` keeps one point per day (the last scan of a day wins), drops points more than 400 days before the newest day on file (a point dated after the new one, as when the time zone moved west, stays), and rewrites the file atomically; `load` skips bad lines. `buckets(points, Span, today)` makes 30 daily, 13 weekly (ending today), or 12 monthly buckets, each holding the last point inside it; `changes(points, since)` compares the first point in the span with the latest, per target. Day numbers and weekdays are Hinnant's civil-date algorithms, so no date crate. |
| `spotlight` | macOS Spotlight page: which dev folders Spotlight indexes, and keeping chosen ones out through Spotlight's own privacy list (the policy is in CLAUDE.md). `run`: every outside program goes through a `Runner` (`SystemRunner`: stdin piped, `LC_ALL=C`, output capped, ended by handle on timeout; tests use a fake). `exclusions`: the list through `_MDCopyExclusionList` / `_MDSetExclusion` in Metadata.framework, run by `/usr/bin/osascript -l JavaScript -` (script on stdin, paths as arguments); `set` refuses newlines and relative paths, reads the whole list before and after, and fails when another entry disappeared or the change did not show. `record`: the entries Yardmaster added (`data_dir()/spotlight/applied.json`, 0600, atomic; a bad file is renamed aside). `probe`: `mdfind -count -onlyin DIR -name .`, up to eight at a time from a shared queue (a full measure takes seconds; `mds` itself is the bottleneck). `candidates`: known tool folders (editor data, agent folders, package stores, toolchains, local models), project build output and dependencies from Reclaim's last scan (no walk), and the user's own; every one passes `forbidden_name` (never the home folder, a top folder such as `~/Library` or `~/Documents`, Xcode Archives, or outside home; `forbidden` also refuses links and non-folders). `report`: `report`/`measure` build `SpotlightReport { api, enabled, rows, others, lost, potential }`, each row with a measured `Status`, `chosen`, and `pending` (folders on the privacy list are not counted and read 0: `mdfind` stalls while Spotlight purges them); `restate` recomputes choices without counting; `settle` applies an apply's results to a report without counting; `save_last_report` / `load_last_report` keep the last page in `spotlight/last-report.json` (0600, a cache only) so the app opens it at once; `preview_folder` for the Add folder sheet. `choices`: settings edits shared by the app and the CLI (`choose`, `forget`, `discard`, `expand`, and `recommended` / `preselect`: the app's first Turn on chooses the catalog rows Spotlight indexes, never hand-added folders or the user's own entries, and applies nothing). `apply`: `plan` / `plan_undo_all` (the only ways to build a `Plan`), then `apply`, which re-checks each step, changes one entry, verifies, and records it (no count afterwards: an excluded folder reads 0 and the next measurement tells the rest); only recorded entries are removed. `impact`: `/bin/ps` samples of `mds`, `mds_stores`, `mdworker*`, `corespotlightd`, `mdbulkimport` summed per hour into `spotlight/impact.jsonl` (with on/off marks and an `applied` mark after each apply that changed the list, with whether anything stays kept and how many folders it put back, `included`); an hour's CPU seconds come from consecutive sample pairs at most 2.5 minutes apart, so a gap (the Mac asleep) adds nothing, `summarize` before vs after over today (since local midnight, passed in by the caller from `yardmaster_agents::usage::local_day_start_ms`), 7 days, 30 days, or all: the after window starts with the first hour a folder is kept out since the latest turn-on (`kept_since_ms`; hours before that, or while nothing is kept out, are still before, and kept hours of an earlier run are in neither), samples taken while Yardmaster itself measures (and for 90 s after) are left out, hours overlapping the 2 h after an apply that starts or stops keeping folders out or puts one back (`apply_settles`; keeping one more folder out while others already are does not), or after a turn-off (`SETTLE_MS`, Spotlight clearing or re-reading folders), count in neither window (`Point::settling`, `settle_until_ms`), once there are after hours the before CPU is matched to their local hours of day (`matched_before`: Spotlight works when the Mac is used, so idle nights must not lower the baseline), the windows are compared only from 6 h each (`comparable`; memory from one before reading and 1 h after, `memory_comparable`; before that `cpu_saved_secs` is an early estimate and the app's cards show the live reading, so they are never empty), CPU is reported with the core count (`cores`, so the UI shows a share of the whole Mac), an hourly `series` feeds the cards' sparks, and the CPU time saved comes from `cpu_saved_secs`, the sum over the after hours of each hour's matched before rate minus its own rate times its hours; `Point::saved_secs` is that running total, so the saved chart ends on the headline number; `changes_since` / `churn.json`: files changed per folder in 24 h from a bounded mtime walk (re-measured after 30 minutes), also bucketed into 24 hourly counts per folder (`hourly`); `changes_by_hour` sums them into `Impact::changes_by_hour` (all measured folders vs the ones Yardmaster keeps out), which the app fills in. After an apply that changed the list the app's sampler holds for 30 minutes (Yardmaster's own reading of the list ends then), and its open hour is written as soon as the kept state changes (`Recorder::close_if_changed`), so the readings before an apply reach the log. The open hour also counts in the box before it is written (`Recorder::open_line`) and is written when the app quits (`Recorder::flush`); a round after which clock time ran more than 30 s ahead of awake time (`Instant`, which stops while the Mac sleeps: a sleep or a dark wake, not a slow round) takes no sample. `powerlog`: Spotlight's CPU history from the energy log macOS keeps (`/private/var/db/powerlog/…/CurrentPowerlog.PLSQL`, world-readable), so "before" is there the moment the page is turned on: `/usr/bin/sqlite3` opens it read-only (`file:…?mode=ro`, which still reads the write-ahead log, where the last hours are) and, only when that fails, read-only and immutable (`&immutable=1`, which skips the log), with one fixed query, SQL on stdin, the only inputs a number, returning per interval in `PLCoalitionAgent_EventInterval_CoalitionInterval` the summed `cpu_time` of the Spotlight coalitions only (`com.apple.metadata.*`, `com.apple.mdworker.*`, `com.apple.corespotlightd`) and the total `cpu_time` of all coalitions, a number with no app name; intervals are spread over clock hours (`CpuHour`), over-long ones (2 h), overlaps, and intervals the Mac slept through (the whole Mac under 0.05 cores, `MIN_AWAKE_CORES`) left out, so sleep is not a covered hour at 0 % CPU. Any surprise (no file, no table, a column renamed, a value out of bounds) returns `None`, and `summarize` falls back to the samples; per hour it takes CPU from powerlog when it covers at least a minute, else from the samples, and memory always from the samples (powerlog has no memory history for `mds`). `Impact::cpu_source`, `history_from_ms`. The app reads it at most every 5 minutes, the CLI on each `impact`. Clients: the app (`app/src-tauri/src/spotlight_view.rs`: the commands, the cached page, the once-a-minute sampler, and the Add folder sheet's Choose…, the system folder picker through `tauri-plugin-dialog` called from Rust only, so no WebView capability is added; apply plans from the cached page restated from the settings, settles the cache, and measures again in the background; turning off plans from the record with `apply::plan_undo_recorded`, without measuring; `spotlight_choose_many` saves a group's choices in one update and applies nothing), the CLI (`yardmaster spotlight` with `on`, `off --yes`, `exclude`, `include`, `apply --yes`, `impact`), and the MCP server's read-only `spotlight_status`. |

## Crate: `yardmaster-agents` (`crates/agents`)

Read-only adapters for the files AI coding agents keep on disk. Depends on
`yardmaster-core` for the `Agent` enum (so sessions and port owners share one vocabulary);
no other dependencies beyond serde, serde_json (`raw_value` feature), thiserror,
chrono (`clock` only; MIT/Apache-2.0, already in the tree through rmcp) for RFC 3339
timestamps and local calendar days in `usage`, and toml (`parse` only; MIT/Apache-2.0,
already in the tree through Tauri) for Codex's `config.toml` in `config`, and rusqlite
(MIT; `bundled`, so SQLite (public domain) is compiled in and every OS reads the same
way) for OpenCode's `opencode.db`, opened read-only.
No credentials and no writes to vendor files outside `write`. No network either, except
requests the user starts by hand (`health` checking a remote MCP server with the system
`curl` and no credentials, `write::install` and `write::update` fetching a skill from
GitHub with the system `git`, `skill_search`) and the vendor limits sources
(`claude_limits`, `cursor_limits`, `cursor_usage`, `codex_resets`, `gemini_limits`),
which the app runs. Of those, only the Claude Code limits source is on by default
(`Auto`); the site's safety page lists every call. `hygiene` reads the most
sensitive data in the crate (credentials in transcripts) and copies none of it out: a
hit is a fingerprint, a key name, and a masked preview. Three side effects, each behind one
module: `stop` (ending sessions, sweeping leftovers) only calls
`yardmaster_core::stop_process_safely`; `prune` (moving session data, leftover caches,
and agent worktrees to the system Trash through `yardmaster_space::trash`; restoring
and deleting batches archived before the Trash) is the only code that moves or removes
agent data; `write` (adding an MCP server through
the vendor's own CLI, linking skills from `~/.agents/skills`, installing a skill from
GitHub into that folder, editing `CLAUDE.md` / `AGENTS.md` / `GEMINI.md`) is the only
code that changes what an agent loads. `health` starts a configured MCP server once on
request and ends only that child (`Child::kill`, the one process ending outside
`yardmaster_core::kill`, because the process is our own and never anyone else's). `caches` and `worktrees` only find
candidates and answer shape and safety questions for `prune`; they never move anything.

| Module | Responsibility |
|---|---|
| `lib` | `Vendor` trait (`agent()`, `root()`, `sessions() -> Scan`), `vendors()` at default roots, `scan_all()` merging every vendor newest first; a failing vendor becomes a note. |
| `model` | `Session` (agent, id, title, `first_prompt` (one line, 240 chars, injected context removed), cwd, branch, agent version, models, first/last timestamp, mtime, turns, `TokenTotals`, subagents folded in, `subagent`/`archived` flags, `paths` on disk with total `bytes`, `store` (the database holding a session that has no files of its own: OpenCode; `paths` is then empty and `bytes` is the size of its rows), `skipped_lines`) and `Scan { sessions, notes }`. Not serialised: `usage: Vec<UsageSlot>` (tokens per 15-minute UTC slot (`USAGE_SLOT_MS`) and model, so they sum to `tokens`; 15 minutes is the smallest UTC offset step, so a slot never straddles local midnight) and `rate_limits: Option<RateLimits>` (Codex: `at_ms`, plan, windows of `used_percent` / `window_minutes` / `resets_at_ms`, shortest first). `absorb` folds a subagent's slots and keeps the newer limits. |
| `paths` | Default roots: `$CLAUDE_CONFIG_DIR` or `~/.claude`, `$CODEX_HOME` or `~/.codex`, `$GEMINI_CLI_HOME/.gemini` or `~/.gemini` (`GEMINI_CLI_HOME` stands in for the home folder), `~/.cursor` and Cursor's user folder (`workspaceStorage`), `claude_desktop_dir` (`~/Library/Application Support/Claude`, `%APPDATA%\Claude`, `$XDG_CONFIG_HOME/Claude`), `~/.gemini/antigravity` (and `antigravity_session_roots()`: it plus `antigravity-cli` and `antigravity-ide`, then `t3_antigravity_roots(~/.t3)`: T3 Code's private `userdata/providers/antigravity/<hash>/antigravity-acp` folders, plain directories only, read for session lists and usage only), `$PI_CODING_AGENT_DIR` or `~/.pi/agent` (sessions: `$PI_CODING_AGENT_SESSION_DIR` or its `sessions/`), `$QWEN_HOME` or `~/.qwen` (transcripts: `$QWEN_RUNTIME_DIR` or the same), `$KIMI_CODE_HOME` or `~/.kimi-code`, OpenCode's data folder (`$XDG_DATA_HOME` or `~/.local/share`, + `/opencode`, on every OS) and config folder (`$XDG_CONFIG_HOME` or `~/.config`, + `/opencode`), and Claude Code's cache folder (`~/Library/Caches/claude-cli-nodejs`, `%LOCALAPPDATA%\claude-cli-nodejs\Cache`, `$XDG_CACHE_HOME` or `~/.cache` + `/claude-cli-nodejs`). |
| `claude` | `projects/<encoded-cwd>/<uuid>.jsonl` plus the sidecar `<uuid>/` (`subagents/*.jsonl`, `tool-results/`). Usage is deduplicated per `(message.id, requestId)` keeping the largest counts, because Claude repeats it per content block. A resumed or forked session's new transcript copies earlier answers (same ids and timestamps), so `ClaudeCode::sessions` reads every transcript first, settles them oldest first (first timestamp, then the transcript file's creation time, since a fork copies the first line too, then id, then path), and shares one set of counted keys across the whole `projects/` folder: a later transcript leaves out any answer an earlier one counted, even when its copy is larger. Only `tokens` and `usage` are deduplicated (turns, models, and History stay each session's own); `read_session` on one transcript alone counts everything in it. Sessions the ledger recorded before this keep their old, larger numbers (the ledger keeps the field-wise maximum); see `ledger`. Each answer lands in the slot of its first timestamp under its model (`<synthetic>` has none; no timestamp → the transcript's mtime). A turn is a non-meta, non-sidechain `user` line whose content is text (decided by a visitor that never materialises the content). Title: last `custom-title`, else last `ai-title`. `memory/` is never a session. Per-session data outside `projects/` joins `paths` when present: `file-history/<uuid>/` (edit snapshots), `session-env/<uuid>/`, `debug/<uuid>.txt`; links are skipped. |
| `codex` | `sessions/YYYY/MM/DD/rollout-*.jsonl` and `archived_sessions/`. Current `{timestamp, type, payload}` lines and the legacy (≤ 0.4x) header-plus-bare-items format. Only `session_meta`, `turn_context`, and `event_msg` payloads are parsed (`RawValue`), the rest is skipped unallocated. Tokens: the field-wise largest cumulative `total_token_usage` (cached input subtracted from `input`); each growth of it is a usage event in the slot of its line's timestamp, attributed to the model of the latest `turn_context`, so slots sum to the session's tokens. `token_count` events also carry `rate_limits` (primary / secondary window, plan); the newest snapshot is kept. Turns: `task_started` events. Subagent rollouts with `source.subagent.thread_spawn.parent_thread_id` fold into their top-most ancestor; others stay standalone with `subagent: true`. Titles from `session_index.jsonl`. |
| `opencode` | `opencode.db` in the data folder, opened `SQLITE_OPEN_READ_ONLY` with `PRAGMA query_only` (readers of a WAL database may still update its `-shm` index; no row is written); the credential tables are never queried. Two schemas, read by column name so added or dropped columns do not matter: v1 (1.x: `session`, `message`, `part`) and v2 (2.x: `session_v2`, `session_message` with `user` / `assistant` / … rows ordered by `seq`, answers carrying `content` blocks). OpenCode 2 copies 1.x sessions into v2, so v2 wins and v1 fills in the rest. Tokens: OpenCode's `output` leaves reasoning out and its `input` leaves cache out, so `output` here is `output + reasoning`; each answer lands in the slot of its `time.created` under its model. Turns are user messages; the first prompt is the first user text (v1: the first non-synthetic `text` part of the first five user messages). `New session - …` / `Child session - …` placeholder titles count as none; `time_archived` sets `archived`. Child sessions (`parent_id`, from the `task` tool) fold into their top-most parent like Codex subagents. Sessions get `store` = the database, no `paths`, and `bytes` = their rows' size. `entries(db, id)` gives `transcript` the conversation (v2 content blocks, or v1 parts: non-synthetic text and tool calls; reasoning and tool output left out). `for_each_scan_row(db, visit)` gives `hygiene` every stored message as a `ScanRow { root, message, place, text }`: v2 rows in `seq` order (a prompt whole; an answer as its fields without `content`, then one piece per content block, tool blocks as tool output), and for sessions only in v1 the `message` rows then their `part` rows (tool parts as tool output, text as prompt or reply by the message's role); `root` is the top-level session (children resolve through `parent_id`, cycle-safe) and `message` the 1-based position in the row's own session. Roles are parsed in Rust, not with `json_extract`, which fails a whole query on one malformed row. Checked against OpenCode 1.1.25 – 2.0.32. |
| `gemini` | Gemini CLI (checked against its Apache-2.0 sources). `tmp/<project>/chats/session-<time>-<first 8 of id>.jsonl`, one project folder per working folder: a slug registered in `projects.json` and confirmed by a `.project_root` file (the cwd), or an older SHA-256 name that cannot be reversed (no cwd). JSONL records are replayed the way Gemini CLI loads them: a metadata line, message records keyed by `id` (a later version replaces an earlier one in place), `$set` (metadata; `summary` is the title; `messages` replaces the history), `$rewindTo` (drops that message and the rest), `$patch` (content, removals, order); files from before JSONL are one JSON object. Thought parts and Gemini's injected `<session_context>` / `<hook_context>` are left out; `displayContent` is preferred over `content` (no expanded `@file` contents); turns skip `/` and `?` prompts. Tokens per answer, latest version, rewound ones included (they were used): `input` = `input + tool − cached`, `cache_read` = `cached`, `output` = `output + thoughts`, `reasoning` = `thoughts`. Subagents (`chats/<parent id>/*.jsonl`) fold into the parent. `paths` adds `logs/session-<id>.jsonl`, `tool-outputs/session-<id>/`, and `<id>/` (plans, tasks): what Gemini CLI deletes with a session. |
| `cursor` | Cursor, the editor's agent and `cursor-agent` alike: `~/.cursor/projects/<slug>/agent-transcripts/<id>/<id>.jsonl`, subagents in `<id>/subagents/` folded into the parent. The slug (the folder with non-alphanumerics turned into `-`) loses information, so the folder is found by matching it against the folders in Cursor's `workspaceStorage/*/workspace.json`, then by walking the file system one matching name at a time. Lines are `role` + `message.content` (`text`, `tool_use`) or `turn_ended`; no timestamps (times from the file), models, or tokens. Only what the user typed inside `<user_query>` is kept. `state.vscdb` and `store.db` are not read. |
| `antigravity` | Antigravity: `<root>/brain/<id>/.system_generated/logs/transcript.jsonl` under each of `paths::antigravity_session_roots()` (the Gemini app's `~/.gemini/antigravity`, the `agy` CLI's `~/.gemini/antigravity-cli`, the Antigravity IDE's `~/.gemini/antigravity-ide`, then each of T3 Code's private `~/.t3/userdata/providers/antigravity/<hash>/antigravity-acp` folders, same layout, another app's data read for session lists and usage only; one vendor instance per root, and `scan_all` keeps one copy per agent and id, so a conversation id seen in two roots counts once and the ledger key `antigravity:<id>` stays unique), one step per line (`source`, `type`, `created_at`, `content`, `tool_calls`, and on model steps `input_tokens` (cached excluded), `cache_read_tokens`, `output_tokens`, and on the CLI's steps `model`, which names the usage slots). Title, folders (`workspace_uris`), and parent come from `conversation_summaries.db` opened read-only, those columns only. `conversations/<id>.db` (protobuf beside `executor_metadata`, which must never be read) is counted in the size and never opened; OAuth files are never touched. Never live (no per-conversation process), never a Reclaim candidate (`prune::Roots` has no Antigravity root, so `plan_prune` refuses every one as `UnsupportedAgent`, T3 Code's folders included), no resume command. |
| `pi` | Pi (checked against its MIT sources): `sessions/--<folder>--/<time>_<id>.jsonl`, append-only with branches, so every line counts. Header `session` (id, cwd), `message` (user prompts; assistant `model`/`responseModel`, `usage`, `stopReason`), `session_info.name` (title), `usage`, `compaction`, and `branch_summary` usage. Tokens: `input`, `cacheRead`, `cacheWrite` (`cacheWrite1h` is part of it), `output`, `reasoning`; costs ignored. Resume: `pi --session <id>`. |
| `qwen` | Qwen Code (checked against its Apache-2.0 sources): `projects/<folder>/chats/<id>.jsonl` under the runtime folder plus the `<id>.runtime.json` sidecar. `ChatRecord` lines; a prompt is a `user` record without `subtype`; the title is the latest `system` / `custom_title`. Tokens like Gemini CLI's (`prompt + toolUse − cached`, `cached`, `candidates + thoughts`, `thoughts`). Live sessions come from the registry `~/.qwen/sessions/<pid>[-<hex>].json` (symlinks refused, 64 KiB cap), reading only `sessionId`, `cwd`, and `startedAt`: the record's IPC token is never deserialised. Resume: `qwen --resume <id>`. |
| `kimi` | Kimi Code: `sessions/<wd_…\|wm_…>/<id>/` with `state.json` (title, last prompt, times, archived, cwd; 1 MiB cap, symlinks refused) and one `agents/<name>/wire.jsonl` per agent (main first; the others count as subagents). Tokens from each reply's `message.usage` (`inputOther`, `inputCacheRead`, `inputCacheCreation`, `output`) under the latest `llm.request` model; a wire without any falls back to its `usage.record` lines; `subagent.completed` is skipped (it repeats the subagent's total). Live state from the wire's tail (an open `interaction.request` is waiting). Not a Reclaim candidate (the folder is indexed by Kimi Code). Resume: `kimi --session <id>`. |
| `live` | `LiveScanner::scan(ports)` → `LiveScan { sessions: Vec<LiveSession> }`: agent, root pid, session id, title, cwd, `LiveStatus` (working / waiting / idle / unknown), since, entrypoint, transcript, `Footprint` (root + descendants: pids, memory, CPU, ports joined from the port snapshot, common child names). Claude Code: `sessions/<pid>.json`, kept only when the pid is alive, looks like Claude Code, belongs to this user, and started no later than the session (stale files with recycled pids are dropped); `status` busy/idle/waiting mapped. Codex: `codex` processes; thread id from the `CODEX_THREAD_ID` marker of up to 64 descendants, else newest rollout from the last two day dirs with the same cwd; state from the last turn event in the rollout's 64 KiB tail (`task_started`, `task_complete`/`turn_aborted`, `*approval_request`). OpenCode (`opencode_live`): the newest top-level, non-archived session in `opencode.db` whose `directory` is the process's cwd and that was updated no more than 60 s before the process started (v2 wins a tie); state from that session's newest rows: v2, the first `idle` (idle) or `user` / `assistant` (working) among the 20 newest `session_message` rows, looking past `system` / `synthetic` / `model-switched`; v1, the newest `message` (user, or an assistant without `time.completed`: working; completed: idle). Pending permission prompts live in OpenCode's memory, so an OpenCode session is never `waiting`; any database error leaves the session as found by signature. Other agents: process signature only. After the sessions' own trees are known, `leftovers` sorts out reparented trees (below); detached ones join their session (`LiveSession.detached`, counted in `Footprint`), the rest become `LiveScan.leftovers`. `LiveSession.process` records the agent's identity for a safe stop; `terminal` and `worktree` (from `terminal::detect` and `checkout::worktree_of` on the session's folder) say where it runs. Markers are loaded for the sessions' own pids too. Cost on the maintainer's Mac (690 processes): ~10 ms per scan, ~22 ms for the first (markers of ~380 candidates are read once and cached). Gemini CLI: the newest `chats/session-*` file of the project folder registered for the process's cwd, written since the process started (less a minute); the id from its first line, title (`$set.summary`) and state from the last records of a 64 KiB tail (a user message → working, a tool call `awaiting_approval` or a running `ask_user` → waiting, `scheduled` / `validating` / `executing` → working, a finished answer → idle). |
| `terminal` | Which terminal (or editor) a live session runs in: `detect(&ProcessTable, pid) -> Option<Terminal { kind, label, pid, session, tmux_pane }>` from the agent process's markers (`TERM_PROGRAM`, `ITERM_SESSION_ID`, `TERM_SESSION_ID`, `WT_SESSION`, `KITTY_WINDOW_ID`, `WEZTERM_PANE`, `TMUX_PANE`; all on the core allowlist) and the names of its ancestors (the emulator's own process gives `pid`). `TerminalKind`: Terminal.app, iTerm2, kitty, WezTerm, Alacritty, Ghostty, Hyper, Warp, Windows Terminal, conhost, GNOME Terminal, Konsole, VS Code / Cursor / Windsurf (by the askpass path, as `agent::attribute` does), Zed, Other. `session` is the tab identity the emulator can be asked for (iTerm2's UUID from `w0t1p0:UUID`). |
| `checkout` | `worktree_of(&Path) -> Option<Worktree { path, repo, branch }>`: walks up from a folder to a `.git` *file* (`gitdir: <repo>/.git/worktrees/<name>`), reads the branch from `<gitdir>/HEAD`; a `.git` directory means the main checkout (`None`). No git command runs. |
| `focus` | `focus_session(&LiveSession) -> Result<Focused { what, exact }, FocusError>`: brings the session's terminal to the front, only on a user's action (it spawns helpers). macOS: iTerm2 by session UUID and Terminal.app by the agent's tty (from `ps -o tty=`) through `osascript` (one-time Automation prompt), else `open -a <app>` for a known emulator or editor, else the `.app` bundle of the emulator process; Linux: `xdotool search --pid … windowactivate` (an error says to install xdotool); Windows: `WScript.Shell.AppActivate(pid)` via PowerShell. Inside tmux the pane is selected first. `NoTerminal` when the session has none (Claude Desktop sessions). |
| `leftovers` | Trees an agent session started that are no longer below it. Candidates (`detached_roots`): the user's processes whose launcher is gone (parent ≤ 1, missing, started after the child, or an adopter such as `launchd` / `systemd --user`), never multiplexers (`tmux`, `screen`, `zellij`, `sshd`), not already in a live session. Markers are loaded for these only, then `agent::attribute` names the agent. Matched to a running session by `CLAUDE_PID` (alive, same agent, started before the tree) or session id → *detached*. Otherwise a `Leftover` with `reason`: `session_ended` when the recorded agent PID is gone or recycled, or no session of that agent runs; `session_unknown` when it cannot be decided. `protected` holds the matched protected-list entry. `sweepable()` = ended, same user, not protected. Editor-terminal markers never make a leftover. Windows fallback: no reparenting, so "launcher gone" is a dead or recycled parent PID. |
| `stop` | `end_session(&LiveSession)`: the agent's tree, then each detached tree, via `stop_process_safely` with `kill_tree`; refuses sessions hosted by the Claude desktop app (`EndRefused`). `stop_leftover` (one, user-picked, even `session_unknown`) and `sweep` (only `sweepable`). Graceful unless the caller sets `force_after_grace`. |
| `prune` | Reclaim. `plan_prune(&Roots, &[Session], &Selection) -> PrunePlan` is the dry run: a `Selection` (ids and/or `older_than_ms`, optional agent and project folder, and a `Scope` of groups: sessions, caches, worktrees; picks nothing without ids or an age or with an empty scope, ids name sessions only, and an unknown age is never old) becomes `PruneItem`s and `Refused` entries. Every item has an `ItemKind` (`session`, `debug_log`, `shell_snapshot`, `mcp_logs`, `temp_clone`, `temp_file`, `worktree`), each living in one root (`Roots::fits`) with one path shape (`shape_ok`); a cache whose path already belongs to a picked session goes with the session. Further refusals for caches and worktrees: `in_use` (a shell snapshot taken after a running Claude Code session started, or by one whose start is unknown; MCP logs of a project a Claude Code session is running in; a worktree any process is working in), `uncommitted` and `commits_on_no_branch` (from `worktrees`), `git_failed`. `PruneRefusal`: `live` (the session's id, or a file name containing it, is in a fresh `LiveScanner` scan; a live session with an unknown id protects its agent's sessions in the same folder, or all of them when the folder is unknown too), `recently_written` (newest mtime in the session's tree within `RECENT_WRITE_MS` = 10 min), `not_session_data` (a path outside the whitelist below, or resolving outside its vendor root), `link`, `gone`, `unsupported_agent`. Whitelist (`is_session_shape`): Claude `projects/<dir>/<id>.jsonl`, `projects/<dir>/<id>/`, `file-history/<id>`, `session-env/<id>`, `debug/<id>.txt`; Codex `sessions/…/rollout-*.jsonl`, `archived_sessions/rollout-*.jsonl`; Cursor `projects/<slug>/agent-transcripts/<id>/<id>.jsonl` and `…/<id>/subagents`; Pi `sessions/--<folder>--/<…>_<id>.jsonl`; Qwen Code `projects/<folder>/chats/<id>.jsonl` and `<id>.runtime.json`; no path component may be memory, `CLAUDE.md`, `AGENTS.md`, settings, credentials, `auth.json`, `config.toml`, `.claude.json`, skills, plugins, commands, hooks, or rules. Sessions with a `store` (OpenCode) are never candidates: their rows share one database with every other session, and vendor files are read-only. Kimi Code and Antigravity sessions are never candidates either (`unsupported_agent`): Kimi Code indexes its session folders, and how Antigravity treats a missing conversation database is unknown. `~/.gemini` holds both Gemini CLI and Antigravity, so each shape stays inside its own sub-root. `PrunePlan` has private fields and no `Deserialize`, so the only way to get one is the dry run. `prune_safely(&PrunePlan, &yardmaster_space::Trash) -> PruneReport { batch, moved, refused, failed, bytes }` takes a new live scan, re-vets each item just before it moves, and moves it all or nothing with one `BatchWriter` (journal `what` = `agent-<agent>-<kind>`, e.g. `agent-claude-code-sessions`; label = title or id); restore goes through `Trash::restore`. Batches pruned before the Trash stay in the `Archive` (`<data_dir>/archive/<batch>/manifest.json` + `claude-code/…`, `codex/…`, caches under `<agent>/<kind>/`, worktrees under `<agent>/worktrees/<n>/`, recorded per item as `store`; batch id = epoch ms; manifests without `kind`/`store` read as sessions): `batches()`, `bytes()`, `restore(id)` (never overwrites, re-checks shapes, removes the batch when empty), `purge(id)`, the only hard delete in the repo (batch-id names with a manifest only). Nothing new is written to the archive. Gemini CLI sessions (root `~/.gemini`) need an id of at least 8 characters from `[A-Za-z0-9_-]` that is none of the project folder's own names, and take only `tmp/<project>/chats/session-<time>-<first 8 of id>.jsonl|json`, `chats/<id>/*.jsonl|json` (subagents), `logs/session-<id>.jsonl`, `tool-outputs/session-<id>/`, and `<id>/`; `projects.json`, `.project_root`, the project's prompt history `logs.json`, and the checkpoint repositories in `history/` stay. |
| `reclaim` | `reclaim_env(&AppSettings) -> Option<yardmaster_space::Env>`: the machine Reclaim resolves against, shared by the app and the CLI so both list the same targets. Project roots are `config::known_project_folders` (Claude Code's `projects` and Codex's trusted projects that exist, other than home and the agents' own folders) when `reclaim_agent_folders` is on, plus `reclaim_roots` (`~/x` expanded, relative paths dropped); Downloads follows `reclaim_downloads`. `check_root(home, typed)` vets a folder the user types (a full path or `~/…`, no `..`, exists, is a folder, not home or above it) and returns it as stored (`~/code`); `check_roots(home, saved, asked)` applies it to every root a settings save adds. |
| `owner` | Reclaim's owner commands, the one place Yardmaster runs another tool's cleanup: `xcrun simctl delete unavailable` (`simulator-devices`, macOS, `/usr/bin/xcrun` only), `xcrun simctl runtime delete <uuid>` (`simulator-runtimes`, same `xcrun`; `OwnerCommand::picks`: the preview lists `simctl runtime list --json` with `simctl list devices --json`, each runtime with how many simulators use it, and blocks one Xcode marks not deletable, one already deleting, one with no runtime identifier, and one a simulator that is not shut down (booted, booting, shutting down) runs on; `run_owner(&plan, chosen, home)` takes the ticked UUIDs, refuses any the preview did not offer, lists again and refuses a runtime that went, changed label, or became blocked, then runs one delete per runtime (listing again before each one after the first and stopping when it went or became blocked) and lists again; a runtime counts as freed once it is gone, or while still deleting once its image path is known to be gone: gone, `pending` (still listed as deleting; Xcode finishes later), or left; `touches()` re-measures `simulator-runtimes` and `simulator-devices`) and `pnpm store prune` (`pnpm-store`; pnpm from `PATH`, the vendors' folders, `$PNPM_HOME`, or pnpm's own folders, with `npm_config_update_notifier=false` and `COREPACK_ENABLE_NETWORK=0` so nothing goes online). `OwnerCommand::for_target(id)` names them; every other handoff stays a command to copy. `plan_owner(command, home) -> OwnerPlan` is the dry run and the only way to build a plan: it refuses while pnpm runs (as `pnpm`, or as a script `node`, `bun`, or `deno` runs) or while the process list cannot be read, then runs the owner's read-only listing in the home folder (`simctl list devices unavailable --json`, parsed into name and runtime, each `Devices/<udid>` folder measured, UDIDs checked before they become paths; or `pnpm store path`, whose store is measured). `run_owner(&plan, chosen, home)` refuses a plan older than 10 minutes, a binary that resolves elsewhere now, a running owner, an empty plan, an unavailable simulator the user was not shown, or a pnpm store that moved; then runs the command as Yardmaster's own child (no shell, stdin closed, ended by handle after 5 minutes; output a program it started keeps open is given 2 s after it exits, then cut short) and lists again: `Done`, `Partial` (some still listed), `Refused`, or `Failed`, with bytes freed and the redacted end of the output. A runtime's MobileAsset folder that CoreSimulator's registry (`/Library/Developer/CoreSimulator/Images/images.plist`, matched by folder name in its bytes) does not name is one simctl no longer lists; the catalog notes it on the item ("Xcode no longer lists it") and nothing removes it: the folder is SIP-protected. What the owner removes does not go to the Trash; the preview says so. App only: not in the CLI or the MCP server, never in the background. Tests use fake `xcrun` and `pnpm` scripts in temporary homes. |
| `caches` | Leftovers nothing reads again, as Reclaim candidates: Claude Code `debug/<id>.txt` with no session, `shell-snapshots/snapshot-<shell>-<ms>-<rand>.sh`, and per-project MCP logs in its cache folder (`<encoded-project>/mcp-logs-<server>/*.jsonl|txt`, one item per server folder); Codex `.tmp/git-<id>` (temporary clones) and `..codex-global-state.json.tmp-<hex>` (interrupted writes). Left out on purpose because the agent refills them on its next start: Codex plugin and marketplace caches, `cache/`, Claude `paste-cache`, Claude Desktop `vm_bundles`. |
| `worktrees` | Agent-created git worktrees: Claude Code `<repo>/.claude/worktrees/<name>` (repositories found from session folders) and Codex `$CODEX_HOME/worktrees/<id>/<repo>` (the `<id>` folder is the unit). Only linked worktrees (`.git` is a file into `<repo>/.git/worktrees/`). `check_committed` asks git read-only (`status --porcelain=v1 --branch --untracked-files=normal`, and `for-each-ref --contains HEAD` when detached; `GIT_OPTIONAL_LOCKS=0`, `GIT_TERMINAL_PROMPT=0`, 30 s timeout that ends only its own git child): any change or untracked file, or a detached `HEAD` no branch or tag contains, keeps the worktree. `is_finished` marks a planned worktree `PruneItem.finished`: true when every checkout's `HEAD` is an ancestor of the main line (`origin/HEAD`, `main`, or `master`, local or on `origin`) and no stash names its branch; squash merges and anything git cannot answer read as not finished, so the user looks first. Ignored files move with it. The repository keeps `.git/worktrees/<name>` and the branch, so a restored worktree works again; `git worktree prune` forgets one that stays archived. Cursor and Conductor worktrees are left to those tools. |
| `data_map` | What each agent keeps on disk, by `Category` (sessions, logs, caches, checkpoints, worktrees, other, and `kept`: memory, rule files, settings, skills, agents, commands, plugins, sign-in files). `scan(&DataRoots) -> Vec<VendorMap>`: one walk per vendor through `yardmaster_space::size::measure_all` (allocated bytes, hard links once) over the folders its adapter already knows; each entry is sorted by its place and name alone (Claude Code's `projects` and Gemini CLI's `tmp` are opened one level deeper so a project's `memory` or `chats` land right). Only directory listings are read, never a file, so sign-in files are counted by size and never by content; a result holds category totals only, never a file name. `category_of(ItemKind)` says which categories `prune` can clean today; `kept` is never cleaned and is measured only so the picture adds up. |
| `vendor_archive` | Read-only summary of chats the agents archived themselves, shown beside Yardmaster's own archive: `vendor_archives(&Roots, opencode_root) -> Vec<VendorArchive { agent, sessions, bytes, dir, newest_ms }>`, largest first, empty ones omitted. Codex: `archived_sessions/rollout-*.jsonl` (file sizes and mtimes only, never opened). OpenCode: sessions with `time_archived`, through the adapter. Claude Code and Gemini CLI keep no archived state on disk, so they never appear. Nothing is moved or deleted; these are vendor files. |
| `transcript` | What was said in one session, in order: `Entry::Message { speaker: user / assistant, text, at }` and `Entry::Tool { name, detail, at }` (detail = the command, file path, pattern, URL, or query; `apply_patch` → the files it touches). `read(&Session)` reads the main transcript only (subagents are not included); a session with a `store` is read from that database by `opencode::entries`, a Gemini CLI file is replayed whole by `gemini::entries` (later records replace, patch, and rewind earlier ones), and `search` matches its messages the same way (no raw-line prefilter). Left out: tool output, reasoning, meta / sidechain / compact-summary / transcript-only lines, Claude lines whose `origin` is not human, and injected context, recognised by shape (`<system-reminder>`, `<local-command-stdout>`, `<task-notification>`, Codex `<environment_context>`, `<user_instructions>`, `# AGENTS.md instructions…`). Slash-command wrappers become `/name args`; Codex's `# Context from my IDE setup:` keeps only the request. `claude_prompt` / `codex_prompt` give the adapters their `first_prompt` (a bare `/clear` is not a prompt). |
| `search` | `search(&[Session], query, SearchOptions { limit, snippets }) -> SearchResult`: case-insensitive full-text search of prompts and replies (not tools or their output), up to 8 threads over the transcripts. Each raw line is first checked for the longest plain-ASCII run of the lowered query, ASCII-lowercased (with a slow path folding `İ` and the Kelvin sign), so only candidate lines are parsed. Hits keep the input order (newest first) with a match count (capped at 999) and snippets (60 chars before, 120 after, whitespace collapsed). `İ` folds to `i` so "şirket" finds "ŞİRKET". A Gemini CLI file is checked the same way as a whole and parsed only when it can match. |
| `export` | `session_markdown(&Session, ExportOptions { redact })`: a header (agent and version, folder, branch, started, last activity, models, id, resume command, subagent count) and then `## You · time` / `## <Agent>` sections, consecutive agent output under one heading, tool calls as `- Bash: \`cmd\``. With `redact` (the default everywhere) every string goes through `yardmaster_core::redact::redact_text` and the header says so. `resume_command`: `cd <folder> && claude --resume <id>` / `codex resume <id>` / `opencode --session <id>` (Claude Code and OpenCode look sessions up by folder; the path is single-quoted only when needed). |
| `prompts` | What the user typed, newest first, across agents. `prompts(&PromptRoots, &[Session], &PromptOptions { since_ms, agent, project, query, limit }) -> PromptReport { prompts, total, agents, projects, skipped_lines, notes }`. Sources: Claude Code `history.jsonl` in its root (`display`, `timestamp`, `project`, `sessionId`; `pastedContents` is never read), Codex `$CODEX_HOME/history.jsonl` (`text`, `ts`, `session_id`), and Gemini CLI `tmp/<project>/logs.json` (`type: user` messages; the folder from `.project_root` or the projects registry). Every other agent falls back to each session's first prompt (`PromptSource::FirstPrompt`, `PromptCoverage::FirstPrompts` per agent), so nothing is guessed. A prompt is linked to its session by id, else by agent, folder, and a time inside the session ±60 s. Each `Prompt { agent, text, at_ms, cwd, session_id, session, source }` is masked with `hygiene::mask_secrets` (the scanner's credential spans plus `redact_text`) and cut to 4 000 characters before it leaves the module. |
| `activity` | Commands and file changes from transcripts, for History. `session_activity(&Session) -> SessionActivity { commands: Vec<CommandRun { at_ms, tool, text, risks }>, files: Vec<FileChange { at_ms, tool, kind, path }> }` builds on `hygiene::audit` (same classification and `Risk` flags); command text and paths are masked with `hygiene::mask_secrets`, relative paths are joined to the session folder, and `apply_patch` lists are split per file. `read_many(&[Session], &[usize])` reads sessions in parallel (8 threads); `select(&[Session], &ActivityOptions { since_ms, agent, project, risky_only, query, limit })` picks the sessions by `session_time` (last activity, else modified, else start). `command_report` gives `CommandReport { commands, total, risky, sessions, untimed }` newest first; `file_report` gives `FileReport { projects: Vec<ProjectFiles { project, last_ms, files: Vec<FileSummary { path, relative, last_ms, changes, agents, touches }> }>, files, changes, untimed }`, latest project first, at most 20 touches per file. Agents whose tool calls carry no time (Cursor) are listed in `untimed` and take the session's time. |
| `usage` | `usage(&[Session], &UsageOptions { days, agent, project }) -> UsageReport` (pure `usage_in` takes the time zone and now, for tests): sums the slots that fall on the last `days` local calendar days (today included; 0 = all), zero-filled per day (`DayUsage { date, weekday, tokens, sessions, agents }`), per agent / working folder / model (`GroupUsage`, largest first; empty key = not recorded), per model provider (`provider_of(model)`: the model id's last `/` segment matched by family: Anthropic, OpenAI, Google, DeepSeek, Moonshot AI, Alibaba (Qwen), Zhipu AI (GLM), MiniMax, xAI, Mistral AI, Meta; empty key = unknown), each with its tokens per agent (`AgentTokens`, in `vendor_order`: Claude Code, Codex, Gemini CLI, OpenCode, Cursor, Antigravity, Pi, Qwen Code, Kimi Code, then by label), per session (`SessionUsage` with its index into the input, keeping the session's own agent), the newest Codex `RateLimits` of the selected sessions whatever its age, and `untracked` (`UntrackedAgent { agent, label, sessions }`: agents none of whose sessions on disk has a token slot, such as Cursor, with their selected sessions active in the period, so clients can say what the numbers leave out). Helpers for clients: `rfc3339_ms`, `ms_rfc3339`, `local_format` (strftime in the local zone), `window_label` (`5-hour`, `weekly`, `30-day`). Gemini CLI and Antigravity (the Gemini app's agent) draw on one Gemini quota, so `usage_agent` counts Antigravity's tokens under `Agent::GeminiCli` in every day, group, and agent split, `usage_label` names that group "Gemini", and an `agent` filter of either picks both. Tokens only, no network; the opt-in price estimates are `pricing`, which reads this module's selection and never changes a count. |
| `usage_detail` | The Usage page's aggregation over the same slots, counted the same way (it never changes how a token is counted). `detail(&[Session], &DetailOptions { span, count, hidden }) -> UsageDetail` (pure `detail_in` takes the time zone and now; `detail_utc` for tests). `Span`: `Hours24` (the current local hour and the 23 before, by hour), `Days(n)` (local calendar days, today included), `DayHours(n)` (the same days by hour, up to the current hour; the Prices page's 7 days by hour), `Today` (the local day from midnight by hour, all 24 hours, so hours still to come are zero; `previous` is yesterday; Now's Usage & limits), or `All` (by day under 92 days, else by calendar month); `Step` says which. `Count` picks the kinds every counted number adds up (`All`, `NoCacheReads`, `Fresh` = input + output, `Output`; `kinds()` lists them, `of(&TokenTotals)` sums them). Returns zero-filled `buckets` (`Bucket { start_ms, current, tokens, counted, sessions, agents }`, `current` the bucket the clock is in, not the last one), the same period before (`previous`, none when nothing on disk is that old or for `All`), per agent (`AgentDetail`, hidden ones included, with their own series, so a hidden agent keeps its card), per folder and per model (`GroupDetail` with a per-bucket series and per-agent counts), and a weekday × local-hour grid (`HeatCell`, Monday first). `hidden` agents are left out of every number except their own (Antigravity and Gemini CLI as one, like `usage`). |
| `ledger` | The usage ledger: Yardmaster's own record of the tokens each session used, so totals never drop when a vendor deletes, compacts, or rewrites a transcript (or the user deletes chat history). `data_dir()/usage/ledger.json` (`Ledger::path`), 0600, written atomically (temp file + rename): `Ledger { version, sessions: "<agent>:<id>" → LedgerEntry { agent, id, cwd, seen_ms, usage: Vec<UsageSlot> } }`, ids, folders, model names, and token counts only (never a prompt, title, path, or transcript text). `Ledger::record(&[Session], now_ms) -> bool` merges each session's slots per (start, model) keeping the larger number of every `TokenTotals` field, so a smaller transcript never lowers a count; true only when something was added or raised (`seen_ms` moves only then), and only then is it saved. `Ledger::apply(Vec<Session>)` / `with_ledger(&[Session], &Ledger)` give usage its sessions: on-disk sessions with the field-wise maximum of disk and ledger slots (a key listed twice takes the ledger once), plus one synthetic `Session` per entry no longer on disk (agent, id, cwd, slots, summed tokens; no paths, no `store`, `bytes` 0, no title, not live; `is_recorded_only`), so nothing can open, prune, or stop it and `untracked` still treats its agent as tracked. Only the app writes: `LedgerWriter::open(path)` loads once (a file that does not parse, or is over 512 MiB, is renamed to `ledger.json.bad` (`.bad.1`, … when taken), never deleted; an unreadable file blocks saving until a read succeeds) and `record` saves on change. The CLI (`yardmaster usage`) and the MCP server (`get_usage`) read it with `with_saved(sessions)` and never write it, not even to set a broken file aside. Session lists (Sessions, History, Reclaim, Now) keep showing only what is on disk; only token totals go through the ledger. Not reconciled: a subagent transcript counted standalone (parent unknown) and later folded into its parent counts under both keys. Claude Code answers copied into a resumed or forked transcript: since 2026-12-18 the scan counts them only in the oldest session (`claude`), but a session recorded before that keeps its larger, double-counted slots (history is never rewritten, a count never drops), and when the oldest transcript is later deleted, the copy counts them on disk again while the ledger still holds the original, so they count twice from then on. |
| `pricing` | Opt-in API-price estimates (app only, `AppSettings.prices_enabled`, off by default). Rates come from LiteLLM's public `model_prices_and_context_window.json` (MIT; nothing from its `enterprise/`; model-name ideas from T3 Code's `usagePricing.ts`, MIT, credited in the module). `update_rates(data_dir, now_ms)` makes one GET to `raw.githubusercontent.com` through `claude_limits::http` (`Http::get_document`: system `curl`, config on stdin, `https` only, no redirects, 60 s, 32 MiB body cap, no credentials); a 403 / 429 or any failure keeps the stored table and returns a sentence, nothing retries. `RateTable::from_litellm` trims the table to chat / responses models with finite input and output rates, first-party providers first, then Vertex, then Bedrock's base `anthropic.` keys (no regions), keeping per model only input, output, cache read, cache write 5 m and 1 h, and `above_Nk_tokens` tiers (about 640 entries, 80 KB). It is saved as `data_dir()/pricing/rates.json` (`RateTable { version, source, fetched_ms, models }`, 0600, temp file + rename); a file that does not parse is renamed to `.bad` (`fsutil::set_aside`), never deleted. `PriceBook::new(&table).resolve(model)` lowercases, drops `[1m]`-style suffixes, refuses aliases that name no model (`<synthetic>`, `opus`, `auto`, …), then tries the full id, the part after a provider `/`, the Bedrock-stripped id, and Claude ids in canonical order (`claude-4.5-sonnet` → `claude-sonnet-4-5`), each with date (`-20250929`, `@…`, `-latest`) and effort (`-high`, `-thinking`, …) suffixes stripped, as an exact key, a bare-name alias (best source wins; two equal sources that disagree drop the alias), or the newest dated key. A model it cannot resolve is unpriced (`None`), never $0. `cost_of(tokens, rates)` is tokens × rate per kind; a missing cache-read or cache-write rate falls back to the input rate, a cache write to the 5-minute rate; long-context tiers are stored but not applied (a usage slot sums many requests, so the prompt size of each is unknown; the base rate is used, an estimate that can be low above a tier). `cache_savings` = cache-read tokens × (input − cache-read rate), against the uncached list price, never negative. `price_usage(sessions, &UsageOptions, &PriceBook) -> PriceReport` (pure `price_usage_in` for tests) uses `usage`'s selection and days and returns totals, per day, per agent (`usage_agent`), and per model (with the matched key and rates, or unpriced). The Prices page uses `price_detail` instead; `price_usage` stays for its tests. `unpriced_reason(model)` says why a model has no rate (`Unpriced`: `NoModel`, `NotAModel` such as `<synthetic>`, `Alias` such as `opus`, `NotListed`). **Costs are never stored**: only the rates are on disk, and every report is computed when asked. The CLI and the MCP server never fetch or price. Tests use a hand-written LiteLLM fixture, a fake `Http`, and temporary folders. |
| `quota` | Plan limits now, cheaply. Codex: `codex_limits(root) -> Option<RateLimits>` checks up to 16 recently modified rollouts across all day folders of `sessions/` and `archived_sessions/`. Resumed sessions stay in their original day folders. It reads the last 64 KiB of each file, retrying with up to 1 MiB if a long tool result obscures the reading. The newest `token_count` reading by event time wins across files. The app polls the two latest day folders and its previous candidates, revisiting all folders at startup, on a full refresh, and every five minutes. `Announced::update(agent, limits, now, announce, quiet_new) -> Vec<QuotaAlert { window, threshold, used_percent, resets_at_ms, title, body }>` fires once per window per threshold (80 %, 90 %), only the highest threshold crossed per reading; `agent` names the tool in the title. The record of what was announced is kept per (tool, window length, scope) with the window's reset time, persisted atomically in `data_dir()/limits/announced.json` (labels, thresholds, times only), so a restart or a jittering `resets_at_ms` between sources never announces again; a window is armed again only when its reset time passed, moved later by more than an hour, or its use fell under 50 %. Claude Code writes its limits nowhere (the other sources are `claude_limits`, below); it hands `rate_limits.five_hour` / `seven_day` (`used_percentage`, `resets_at` in Unix seconds; Pro/Max, after the first reply, a window absent once it resets) only to the statusLine command on stdin. `relay_claude(stdin, data_dir, now)` is what the user's statusLine script pipes that input to: it reads at most 1 MiB, deserialises only those two windows (paths, session id, model, cost are never kept or logged), leaves the stored reading alone when the input has none, and writes `RateLimits` atomically (per-process temp file + rename) to `data_dir()/limits/claude.json`. `write_limits` is shared with `claude_limits`, whose readings carry their `source`. `claude_limits(data_dir)` reads it back (64 KiB cap, finite percentages clamped to 0–100, 5-hour and weekly windows, a weekly window's `Sonnet` / `Opus` scope, a plan only when it is a known name). `all_limits(codex_root, data_dir) -> Vec<AgentLimits { agent, limits }>`; `short_line` (`5h 13% · 7d 12%`); `RateWindow::used_at(now)` is 0 once a window's reset has passed. OpenCode and Copilot keep no limits on disk; Cursor's come from `cursor_limits`, Gemini's from `gemini_limits`, and Codex's free resets from `codex_resets` (below), each only when Settings turn it on. `all_limits` adds the Cursor reading and the Gemini reading (under `Agent::GeminiCli`, shown as "Gemini") to the list and folds the stored Codex resets into Codex's reading. The temp file is `.{file name}.{pid}.{seq}.tmp` (`fsutil::unique_temp_path`), so readings sharing `limits/` never collide, even when two commands save at the same moment (the app runs them on a blocking pool). Used by the app poller (every 60 s), `yardmaster limits`, and the MCP server. |
| `price_detail` | The Prices page's numbers, pure like `usage_detail`, whose layout it shares (so token counts agree with Usage). `price_detail(&[Session], &PriceOptions { span, hidden }, &PriceBook) -> PriceDetail` (pure `price_detail_in` takes the time zone and now; `price_detail_utc` for tests). Per zero-filled bucket (`PricedBucket { start_ms, current, cost, cache_savings, priced_tokens, unpriced_tokens, agents, models }`, `cost` split by token kind), totals, the period of the same length just before in buckets of the current step (`PreviousPrices { start_ms, end_ms, cost, cache_savings, buckets }`, none when nothing on disk is that old), per agent (`AgentPrices` with its cost, savings, series, and previous-period cost; hidden agents keep their own row and are left out of every other number), and per model (`ModelPrices` keyed by the matched price key or, unpriced, by the recorded name, with its `Unpriced` reason, agents, and lead agent). A token without a rate is unpriced, never $0. Nothing is stored. |
| `claude_limits` | Claude Code's plan limits from a chosen source, with the fallback order CodexBar uses (MIT, ideas only). `ClaudeLimitsFetcher::fetch(&FetchRequest { source, keychain, user_action, data_dir, claude_root, claude_desktop_dir, home, config_dir_set, now_ms }) -> FetchReport { reading, attempts, needs_click, idle, setup }`. Auto tries OAuth, then CLI, then Web, and if none answered falls back silently to Claude Desktop's `Cookies` database (`desktop::extract_session_key` via `Claude Safe Storage` under the same `KeychainAccess` policy, derived key kept in memory only, all errors swallowed quietly so nothing reaches the user) (a source that cannot run is passed over quietly; one chosen alone reports why; when something else then fails, the reason OAuth could not run leads; the CLI is a skip off macOS and Linux, and a missing `script` command is named). `http`: one GET through the system `curl` (`-q --config -`; URL, headers and token on stdin; `proto =https`; no redirects; 1 MiB body cap, or the caller's cap through `get_document` (the price table's 32 MiB); status, `Retry-After` and `cf-mitigated` from `--write-out`). `credentials`: `parse_lookup` returns `CredentialLookup` (`Token`, `SignedOut` when `accessToken` is `""`, or `Missing`) from `<claude_root>/.credentials.json` or on macOS the best `Claude Code-credentials*` Keychain item (`rank`: a plan with `user:profile` first, then unexpired, then the later expiry) via `/usr/bin/security` (service names from `dump-keychain`, values with `find-generic-password -w`); the refresh token is never parsed. When OAuth sees `SignedOut` in `Auto`, the CLI probe is skipped; when no source answered without a failure, `setup` carries `ClaudeSetup::SignedOut` / `NoSignIn` so the UI shows a calm Sign in guide instead of a red error. `api`: `oauth_usage` (`/api/oauth/usage`, `anthropic-beta: oauth-2025-04-20`, Claude Code's version in the user agent) and `web_usage` (claude.ai `/api/organizations` then `/usage`, Cloudflare challenge detected); `oauth_usage` asks `?cedar_ember=1`, so the answer also carries the free limit resets (`cedar_ember`: count and expiry dates, `ResetCredits`). `parse_usage` keeps `five_hour`, `seven_day` (or `seven_day_oauth_apps`), then each model's own weekly limit from the `limits` list (`kind: "weekly_scoped"`, e.g. Fable; one window per model, "all models" skipped, names checked by `scope_ok`) right under the weekly window, then `seven_day_sonnet` / `seven_day_opus` unless the list named that model. `cli_probe`: `claude` under `script` (160×50, `--allowed-tools ''`, `--strict-mcp-config`, hooks off) in `data_dir()/claude-probe`, folder trust answered there only, cursor queries answered, `/usage` typed, the screen rendered from the ANSI stream and parsed by label (`Current session`, `Current week (all models)`, `… (Sonnet only)`); sign-in prompts (`Not logged in` / `Please run /login`) are checked before `api_billing`, and an API-billing panel is `ProbeError::ApiBilling`, after which the fetcher retries with `CLAUDE_CONFIG_DIR=<claude_root>` (when unset and `<claude_root>/.claude.json` exists; `FetchRequest::config_dir_set`) and remembers the profile that worked; 25 s deadline; the child is ended by handle. The fetcher keeps the token and Desktop derived key in memory, 429 holds (1–60 min), the CLI's last run (15 min floor in the background), and Claude Code's version. A reading is written with `quota::write_limits` to the relay's file with its `source`; a CLI reading (no plan, no resets on its screen) keeps the previous reading's plan, and its resets when that reading is under 24 h old (`carry_over`). Any successful read clears `needs_click` and `setup`. `save_session_key` stores a pasted key at mode 0600; `has_session_key`, `has_credentials_file`, `claude_command_found` tell Settings what can run. |
| `cursor_limits` | Cursor's plan usage, which Cursor keeps only on cursor.com; asked only when Settings pick a source (`CursorLimitsSource`: off by default, `app`, `cookie`). `CursorLimitsFetcher::fetch(&CursorRequest { source, data_dir, user_dir, now_ms, keychain, user_action }) -> CursorReport { reading, error }`. App: the access token from Cursor's own `globalStorage/state.vscdb` (`ItemTable`, key `cursorAuth/accessToken`; opened read-only, `query_only`, 500 ms busy timeout; TEXT or a UTF-8 / UTF-16LE BLOB), its user id from the JWT `sub` (after `\|`, `[A-Za-z0-9._-]`, ≤ 128) and `exp` checked with 60 s slack; never refreshed. Cursor 3.27+ stores that token sealed as `cursor-safe-storage:v1:<base64>` (Chromium safe storage on macOS: `v10` + AES-128-CBC, IV of 16 spaces, PKCS#7; key PBKDF2-HMAC-SHA1 of the Keychain password, salt `saltysalt`, 1003 rounds, 16 bytes; layout from CodexBar, MIT, ideas only). The password comes from Keychain item "Cursor Safe Storage" (account "Cursor Key", then "Cursor") through `claude_limits::credentials::run_security`, gated by the shared `KeychainAccess` setting and `user_action` exactly like Claude Code's sign-in (30 s wait on a click, 3 s in the background); a plaintext that is not a JWT counts as a wrong key. The derived key stays in the fetcher's memory (hidden from `Debug`, dropped under Never or when it stops opening the token); the password, the key, and the token are never written or logged. Other systems report that Cookie is the way. Cookie: a pasted `WorkosCursorSessionToken` (`save_cookie`: `data_dir()/secrets/cursor-session-cookie`, 0600, atomic; `::` normalised to `%3A%3A`). One GET `https://cursor.com/api/usage-summary` through `claude_limits::http` with that cookie on stdin, then one POST `https://cursor.com/api/dashboard/get-current-period-usage` (`Http::post`: body `{}` as a `data-binary` line of the stdin config; `Origin: https://cursor.com`) whose `planUsage.autoPercentUsed` / `apiPercentUsed` become the "Cursor models" / "Other models" windows in place of the summary's (they count when the summary's plan block is the meter or a share is above zero; a personal cap or team pool the summary fell back on stays beside them as "On-demand"; any failure keeps the summary's reading), plus, only when neither is a plan meter, one GET `https://cursor.com/api/usage?user=<id>`, the id taken from the cookie, whose `gpt-4.maxRequestUsage` request quota then becomes the only window (any failure there keeps the reading). After a stored reading the fetcher asks `cursor_usage::refresh` for the token counts with the same cookie (on a click, else every 15 min; a 429 there holds the source too); 401/403/3xx name what to do per source, a Cloudflare challenge is reported, a 429 holds 1–60 min (5 min without `Retry-After`). `parse_summary` reads only percentages and dates: the billing cycle (20–35 days) as a monthly window resetting at its end, `individualUsage.plan` `totalPercentUsed`, and `autoPercentUsed` / `apiPercentUsed` as "Cursor models" / "Other models" scoped windows in place of that total, but only when that plan block is the meter (a positive `limit` or some use); otherwise (Enterprise and team seats send one of zeros) `individualUsage.overall`, then `teamUsage.pooled`, give the share and there are no scoped windows; the plan from `membershipType` (Free, Trial, Pro, Pro+, Ultra, Business, Enterprise). Dollar amounts are never read. The reading goes to `data_dir()/limits/cursor.json` (source `Oauth` for the app, `Web` for the cookie); `cursor_limits(data_dir)` reads it back validated (readings from before 2026-12-05 have "Auto" / "API" renamed and their blended total dropped); `forget_reading` removes it when the source is turned off. Tests use a temporary SQLite file, hand-made JWTs sealed with a hand-made password, a fake Keychain (`SafeStorage`), and a fake HTTP backend. |
| `cursor_usage` | Cursor's token counts, which Cursor no longer writes on disk (its bubbles carry zeros). `refresh(http, cookie, data_dir, now_ms)` (called by `CursorLimitsFetcher` only) pages through POST `https://cursor.com/api/dashboard/get-filtered-usage-events` (`{page, pageSize: 500, startDate, endDate}`, milliseconds as strings; at most 200 pages; done on a short page) from 30 days back the first time, else from two hours before `through_ms`, aligned to a slot. Only `timestamp`, `model`, and `tokenUsage` (`inputTokens`, `outputTokens`, `cacheReadTokens`, `cacheWriteTokens`) are read; costs, the account, and the team never. Rows repeated across a page boundary are dropped only as far as `totalUsageEventsCount` proves them (no event id; CodexBar's `CursorUsageEventsFetcher`, MIT, ideas only); a total that changes between pages, fewer rows than it, or more pages than the cap fail without touching the record. Events become 15-minute slots per model (`SlotSink`) that replace the stored slots from the fetch's start on, in `data_dir()/usage/cursor.json` (`CursorUsage { through_ms, slots, format }`, 0600, atomic, ≤ 8 MiB, slots re-checked on load). A model name is kept when it is at most 120 bytes of ASCII letters, digits, `.-_:/+`, single inner spaces, and `()[]` (Cursor's routed models read `claude-…-thinking-high (Auto Intelligence)`), with no leading `/` or `.` and no `..`; anything else becomes a slot with no model. Format 0 records (before 2026-12-18) stored such routed models with no name; a record below `FORMAT` (1) is fetched again over the whole 30-day first span once, which names the slots the dashboard still reports, while older slots keep no model. `with_account(sessions, data_dir)` / `with_account_here` append them as one session (agent Cursor, id `cursor.com`, no folder, no paths; `is_account`) for usage only: the app adds it after the ledger in `usage_view::recorded`, the CLI and the MCP server after `ledger::with_saved`. Kept when the source is turned off. Tests use a fake `Http` and temporary folders. |
| `gemini_limits` | Gemini's plan quota, asked only when Settings turn a source on (`gemini_local_limits`, `gemini_web_limits`, `gemini_cli_limits`; all off by default). `GeminiLimitsFetcher::fetch(&GeminiRequest { local, web, cli, agy, data_dir, hub_dir, now_ms }) -> GeminiReport { reading, local_error, web_error, cli_error, cli_setup }`. The app's server and agy share one switch in the app (`gemini_local_limits || gemini_cli_limits`; Settings saves both): the app is asked only while it is open and agy only while it is closed, and a closed app is a normal state, never an error (no hub file is filtered out before the report is built). `cli_setup: Option<CliSetup>` (`missing` or `signed_out`, serialized snake case) is set only when agy was asked and could not run for one of those two reasons (it replaces `cli_error` then); any other agy failure stays `cli_error` text. Local: the Gemini Mac app's embedded Antigravity agent server writes `~/.gemini/antigravity/daemon/hub_<port>.json` (0600; `httpPort`, `httpsPort`, `csrfToken`) while it runs; the newest such file (≤ 4 KiB, token `[A-Za-z0-9_-]{8,256}`) gives a loopback Connect JSON POST of `RetrieveUserQuotaSummary` (`{"forceRefresh":true}`) and then `GetUserStatus` (plan name only, the e-mail is never read) to `http://127.0.0.1:<httpPort>/exa.language_server_pb.LanguageServerService/…`, falling back to `https://127.0.0.1:<httpsPort>` with its self-signed certificate (`Http::post_local`: `127.0.0.1` only, `noproxy`, path and body checked, token in a header on curl's stdin). Each enabled bucket's `remainingFraction` becomes a 5-hour or weekly window scoped "Gemini models" or "Claude + GPT"; a bucket that is full with no reset time is a group the plan lacks and is left out (also when a stored reading is read back); a 404 means the app version does not report quota. CLI: when `cli` is asked and the app's server did not answer, `gemini_agy` runs `agy -p /usage --output-format json` (see below) and its snake-case groups become the same windows (source `Cli`); the app being closed is no error. Web: one GET of gemini.google.com's persisted usage query (`executeQuery`, `)]}'` guard) with a `Cookie` header the user pasted (`save_cookie`: `data_dir()/secrets/gemini-cookie`, 0600, atomic, `name=value` pairs with a `*SID` cookie, ≤ 16 KiB); `GXU_FIVE_HOURLY` / `GXU_WEEKLY` pools' `percentageUsed` become windows scoped "Gemini app"; 401/403 ask for a fresh cookie, 429 holds 1–60 min. `merge` writes one `data_dir()/limits/gemini.json` (source `Oauth` or `Cli` for whichever read the agent quota, else `Web`): a failed source keeps its previous windows, a source turned off loses them (`keep_sources`). `gemini_limits(data_dir)` reads it back validated. CodexBar (MIT) for the endpoints, ideas only. Tests use hand-written answers and a fake HTTP backend. |
| `gemini_agy` | Runs the `agy` CLI that ships inside the Gemini app for the Gemini limits' CLI source. `find_agy(home)`: `Gemini.app/Contents/Helpers/agy` in `/Applications` or `~/Applications` on macOS, else `agy` on PATH. `RealAgy` (an `AgyRunner`; tests use fakes) runs it in `data_dir()/gemini-probe` with `AGY_CLI_DISABLE_AUTO_UPDATE=true`, `NO_COLOR=1`, stdin closed, `open` / `xdg-open` / `BROWSER` pointing at stubs that exit 1 (a failed silent sign-in cannot open a browser), output capped at 1 MiB, ended by handle after 90 s. `report_groups` accepts only `status: SUCCESS` with `command.name: usage` and returns `AgyFailure::SignedOut` or `Other(sentence)`; a signed-out agy becomes `CliSetup::SignedOut` (the Limits card shows "Connect CLI": run agy once in Terminal and sign in), a missing one `CliSetup::Missing`; report text is never echoed. agy's own sign-in is never read. Unix only. |
| `codex_resets` | ChatGPT's free limit resets for Codex, asked only when Settings turn `codex_resets` on (off by default). `CodexResetsFetcher::fetch(codex_root, data_dir, now_ms) -> CodexResetsReport`: `tokens.access_token` and `account_id` from Codex's `auth.json` (≤ 64 KiB, checked for header-safe characters; an API-key sign-in is reported, not used; never refreshed), one GET `https://chatgpt.com/backend-api/wham/rate-limit-reset-credits` through `claude_limits::http` (`Authorization`, `ChatGPT-Account-ID`, `OpenAI-Beta: codex-1`, `originator: Codex Desktop`), 401/403 ask the user to run `codex`, 429 holds. `parse_credits` counts credits with status `available` whose expiry has not passed (else `available_count`) and keeps their expiry dates. Stored as `StoredResets { at_ms, resets }` in `data_dir()/limits/codex-resets.json`; `codex_resets(data_dir, now)` drops the count once the soonest expiry has passed; `forget_resets` when turned off. |
| `config` | Config (Claude Code, Codex, Cursor, Gemini CLI, OpenCode, Qwen Code (`settings.json`, Gemini's format), Pi (`~/.pi/agent/mcp.json`, `.pi/mcp.json`), Kimi Code (`~/.kimi-code/mcp.json`, `.kimi-code/mcp.json`), and Antigravity, the agent in Google's Gemini app, `agy`, and the IDE (MCP in `~/.gemini/config/mcp_config.json`, falling back to the older `~/.gemini/antigravity/mcp_config.json`, an empty file meaning no servers, and `.agents/mcp_config.json`; user skills only in `~/.gemini/config/skills`, project skills in `.agents/skills`, never `~/.agents/skills`); Gemini CLI (0.26+), Pi, Qwen Code, and Kimi Code also read `~/.agents/skills` natively): `inventory(&ConfigRoots, project_hints) -> Inventory` (and `inventory_for(&[Session])` with the sessions' folders as hints) reads what every agent loads, read-only, into one structure: `McpServer` (agent, name, `Scope` user / project / local, source file, `Transport` stdio / http / sse / unknown, enabled, env *names*, `has_secrets`, and an `identity` (normalised command line or URL) so `mcp_groups()` shows the same server across tools), `Skill` (name, description from the `SKILL.md` front matter, canonical copy in `~/.agents/skills`, `SkillInstall`s per tool folder: `Link` into the canonical folder, `Copy` with `in_sync` by `SKILL.md` bytes, or `Native`; `skill_hosts` are the installed agents that load skills: Claude Code, Codex, Cursor, Gemini CLI, Antigravity, OpenCode, Pi, Qwen Code, Kimi Code, whether or not a `skills/` folder exists yet), `RuleFile` (`RuleKind` CLAUDE.md / CLAUDE.local.md / `.claude/rules` / AGENTS.md / GEMINI.md / QWEN.md / `.cursor/rules` / `.cursorrules`, readers, lines, bytes, `@` imports, link target) with `Drift` between CLAUDE.md, GEMINI.md, or QWEN.md and AGENTS.md of the same folder (`Same`, `Linked`, `Imported` (one is just an `@` import of the other), `Different`), `Hook` (event, matcher, kind, redacted command, timeout), `Permission` (one row per setting present: Claude `permissions.*`, MCP switches, `allowedTools`, `hasTrustDialogAccepted`; Codex `approval_policy`, `sandbox_mode`, `sandbox_workspace_write.network_access`, `trust_level` per project; Gemini and Qwen Code `tools.sandbox`, `autoAccept`, `mcp.allowed` / `excluded`, `mcpServers.<name>.trust`), `Source` (every file read, with a problem when it could not be parsed), and `Finding`s derived last from the inventory alone (`Severity::Warn`: bypass permissions, blanket `Bash` allow, Codex full access or never ask, Gemini trusted server, a destructive hook, a credential in plain text, rules drift, a stale skill copy, an unreadable file; `Info`: a hook that talks to the network, `enableAllProjectMcpServers`, a user-level server some tools lack, a tool that sees fewer skills than the canonical folder). Files per agent: Claude Code `~/.claude.json` (`mcpServers`, `projects.*` entries; when Claude Code also keeps one inside `$CLAUDE_CONFIG_DIR` or `~/.claude`, as it does when started with `CLAUDE_CONFIG_DIR` set, that second file is read the same way, `ConfigRoots::claude_json_extra` / `Inventory::claude_json_extra`, each entry keeping its file as `source`; `~/.claude.json` is the main file whenever it exists, the one in the folder only when it is alone), `settings.json` / `settings.local.json` at user and project level, project `.mcp.json` (honouring `disabledMcpjsonServers`); Codex `config.toml` (user and project `.codex/`) and `hooks.json`; Cursor `mcp.json` and `hooks.json` (user `~/.cursor` and project `.cursor/`); Gemini `settings.json` (user `~/.gemini` and project `.gemini/`). Projects come from the hints, Claude's `projects` keys, and Codex's `[projects]` table, existing folders only, never `~`, `/`, or an agent's own folder. OpenCode: `~/.config/opencode` and `<project>/opencode.json(c)` / `<project>/.opencode/opencode.json(c)`, JSON with comments and trailing commas (`common::read_jsonc`; `strip_jsonc` is string-aware); both config generations (flat `mcp.<name>` with `enabled`, and `mcp.servers.<name>` with `disabled`; local `command` arrays are stdio, remote `url` is http); environment and header *names* kept, `{env:}` / `{file:}` references are not secrets; `permission` (a string, tool → action, or tool → pattern → action; or the newer `permissions` array of `{action, resource, effect}`) becomes one row per tool, pattern rules as `pattern: action` through `redact_text`, and a last `*` rule of `allow` for `bash` / `shell` / `permission` / `*` is a blanket allow; `AGENTS.md` (project and `~/.config/opencode/AGENTS.md`) counts as an OpenCode rule file; OpenCode reads `~/.agents/skills` directly, so each canonical skill gets a Link install for it when `~/.config/opencode` exists. Skills are checked against the Agent Skills specification once per distinct `SKILL.md` (the canonical copy and every Copy or Native install, never Links): front matter present, a `name` of 1–64 lowercase letters, digits, and single hyphens matching its folder, a `description` of 1–1024 characters, and under 500 lines. `Skill.problems` (`SkillProblem { path, code, detail }`, `SkillProblemCode` no_front_matter / no_name / bad_name / name_mismatch / no_description / long_description / long_body) become `SkillInvalid` (Warn) and `SkillTooLong` (Info) findings. Credential values are never copied out: only key names and `has_secrets`; hook commands go through `redact_text`. **Token estimates and context budget** (`config/budget.rs`, read-only, no tokenizer crate): `estimate_tokens(chars)` is characters / 4 rounded up and every label says it is an estimate (`tokens_label`: `~850 tokens`, `~2.1k tokens`). `RuleFile.tokens` is that estimate for the file and `RuleFile.reach: RuleReach { every_project, projects }` says where it is loaded (user level: every project; project and local: the holder and the known projects below it). `Inventory.budgets: Vec<ProjectBudget { project, agents: Vec<AgentBudget> }>` is what every session in a project starts with, per agent: the rule files that apply (`BudgetRule { path, kind, source: Global / Parent / Project, tokens }`, parent folders that are known projects count, Pi prefers `AGENTS.md` over `CLAUDE.md` in one folder), plus the skills index (name + description of each skill the agent sees), plus a count of enabled MCP servers (their tool schemas are not on disk, so servers are counted, never sized: `~4.2k tokens + 3 MCP servers, not counted`); `AgentBudget.skill_entries` (`BudgetSkill { name, tokens }`, largest first) and `servers` (the names, sorted) say what is behind the skills total and the count. `budget_for(&Inventory, &Path, &Agent)` answers one pair. The app groups agents whose budgets are equal. **Broad permissions**: `FindingCode` also has `SkipPermissionPrompt` (Claude `skipDangerousModePermissionPrompt`) and `NoGuardrails` (Codex `approval_policy = "never"` with `sandbox_mode = "danger-full-access"` in the same file and project; then it replaces the two separate findings); `Bash(*)`, bare `Bash`, `*`, `bypassPermissions`, OpenCode `bash` allow, and the other existing codes stay. Each of those findings has a `RemoveLine` (`Inventory::remove_line(&Finding) -> Option<&str>`): the exact setting text to delete, which the app's "Copy line" copies; nothing is edited. **Hook risks** reuse the audit helpers in `hygiene::audit` (`destructive`, `pipe_to_shell`, `network`, `outside_project`) on each part of a hook command: destructive and pipe-to-shell commands are Warn (`HookDestructive`, `HookPipeToShell`), a command that reaches the network (`HookNetwork`) or writes outside the project (`HookWritesOutside`; targets of `>`, `>>`, `2>`, `&>`, `tee`, with `~` and `$HOME` expanded, `/dev/` ignored) is Info. **Hook flags** (`config/hooks.rs`, read-only, nothing runs): `when_label(event, matcher)` puts the event in plain words ("before every tool call", "after every Edit or Write call", "when a session starts"); `hook_flags(&Hook, home, exists) -> Vec<HookFlag { kind, reason }>` (`flags_on_disk` checks the real filesystem) gives `HookFlagKind` `every_tool_call` (any hook on a tool event, `PreToolUse` / `PostToolUse` / `PostToolUseFailure` / `BeforeTool` / `AfterTool` / `preToolUse` / `postToolUse`, with no matcher or `*`, `.*`, `.+`), and for command hooks `destructive` (`rm -rf`), `pipe_to_shell`, `network` (`curl`, `wget`, `ssh`, `nc`, `scp`, `rsync`, … or a URL), `writes_outside` (redirect, `tee`, `rm`, or the target of `cp` / `mv` / `ln` / `install` outside the project, or for a user hook outside temporary and agent folders), and `missing_script` (an interpreter such as `bash`, `node`, `python3`, `deno`, `bun`, `pwsh` whose script path, after `~`, `$HOME`, `$CLAUDE_PROJECT_DIR` / `$GEMINI_PROJECT_DIR`, or the project folder, is not on disk). The findings use the same `command_risks`. **Usage counts** (`config/usage.rs`, on request only, never part of `inventory`): `usage(&Inventory, &[Session]) -> ConfigUsage { days: 30, sessions, bytes, unreadable, mcp: Vec<UsageCount>, skills: Vec<UsageCount> }` counts, from the main transcripts of sessions modified in the last `USAGE_DAYS`, calls of `mcp__<server>__<tool>` (all agents whose tool names carry the server: Claude Code, Codex, Cursor, Pi, Qwen Code, Kimi Code, Antigravity; Gemini CLI and OpenCode get no entry rather than a false zero) and Claude's `Skill` tool. Lines are prefiltered on raw bytes (`mcp__`, `"Skill"`) before any JSON is parsed, files are read on up to 8 threads, and the result holds counts and the latest call time only, never transcript text. Sub-agent transcripts and skills invoked as slash commands are not counted. CLI: `yardmaster config --usage`; app: the "Count usage" button (command `get_config_usage`). |
| `skill_search` | Config, Skills, Add a skill: `search_skills(query) -> Vec<SkillRepo>` makes one GET to `api.github.com/search/repositories` (`q=<text> in:name,description,topics skill`, 8 results, best match) through `claude_limits::http` (system `curl`, config on stdin, `https` only, no redirects, 10 s, no token). Under 2 characters sends nothing; 403 / 429 become a rate-limit sentence; names that `write::parse_skill_source` would refuse are dropped; descriptions are cut to 160 characters. Runs only for text the user types; picking a result only fills the source box. |
| `health` | MCP health check, only on request (CLI `mcp check`, the app's Check button; not exposed over MCP). `check_server(&McpServer, &CheckOptions) -> HealthCheck` / `check_servers` (6 at a time, same order). stdio: `config::launch::launch_of` re-reads the entry's environment values from its source file (Claude Code `mcpServers` / `projects.<folder>.mcpServers`, OpenCode `environment`, Codex `env` and `cwd`; `${VAR}`, `${VAR:-default}`, `$VAR`, and `{env:VAR}` expanded from Yardmaster's own environment) into a `Launch` whose `Debug` shows names only and which is never serialised; the server starts in `start_folder` (the entry's `cwd`, else its project, else home) with those values given to that child only, its own process group on Unix, stdin/stdout piped, stderr collected without blocking. It gets `initialize` (protocol `2025-06-18`), `notifications/initialized`, and `tools/list` (paginated up to 200 names) as newline-delimited JSON-RPC, and its own requests (`ping`, …) are answered; then stdin closes, it has 1 s to exit, and `Child::kill` ends it. HTTP: the same requests POSTed through the system `curl` (`-q`, `--proto =http,https`, no redirects, `--max-time`), with no configured headers and no credentials, carrying `Mcp-Session-Id` and `MCP-Protocol-Version` from the answer; JSON and SSE bodies are read; 401 / 403 is `needs_sign_in`, 3xx is a failure naming the location. A URL that `redact_text` would change (a credential in it) and non-http(s) URLs are not requested. SSE: one GET for up to 4 s; an `endpoint` event means it answers. `HealthOutcome`: ok, needs_sign_in, failed, timed_out, not_checked. Everything ends within `DEADLINE` (10 s). Output (server name and version, protocol, tool names, a detail line) is scrubbed of the environment values the child got (values of 4 characters or more), then `redact_text`, capped (80 / 400 characters); tool descriptions are not kept. Nothing is written anywhere. |
| `hygiene` | Hygiene, read-only. `secrets::scan_secrets(&[Session], &SecretOptions { files, threads }) -> SecretReport`: every regular file of every session (transcript, `subagents/*.jsonl`, `tool-results/`, `file-history/` snapshots; links and binaries skipped, files above 512 MB noted) plus the caller's config files, read line by line in parallel (up to 8 threads, fewer when `threads` says so (the scheduled scan uses 2), ~1.5 s for 786 MB on the maintainer's Mac). Sessions kept in a database (OpenCode) become one target per database: `opencode::for_each_scan_row` rows of the picked sessions (children count as their root), each scanned as one line, with `line` = the message's position in its session (shown as `opencode.db:<n>`). Each line is cut into words on ASCII separators (JSON escapes `\n`, `\t`, `\"` and runs of backslashes count as separators) and each word is checked for: a known provider prefix (`redact::credential_prefixes` plus Stripe and SendGrid; `sk_test_` is medium), a `-----BEGIN … PRIVATE KEY-----` block, a JWT, `scheme://user:password@host` (placeholder passwords and `example.` hosts excluded), `Bearer <token>`, and a sensitive key with a value (`KEY=value`, `"key": "value"`, `key: value`, `--key value`). A key is sensitive when one of its parts (split on `_`, `-`, `.`, camelCase) is the whole word `token` / `secret` / `password` / `passwd` / `pwd` / `credential(s)` / `authorization` / `apikey`, or `key` next to `api` / `access` / `private` / `secret` / `client` / `consumer` / `signing` / `encryption` / `auth`; parts such as `expires`, `count`, `get`, `use`, a `/`, or a file extension make it not a key (so `accessTokenExpiresAt`, `getAccessToken`, `total_token_usage`, and `change-password.tsx` are not). A value counts when it has letters and digits, is not a date, a placeholder (`<your-key>`, `${VAR}`, `xxx`, `example`, `changeme`…), a reference (`$X`, `process.env.X`), a path, a URL, optional chaining, or followed by `(`. A keyed value that has a known shape is reported by the shape (`GITHUB_TOKEN: ghp_…` is a GitHub token with key `GITHUB_TOKEN`), also when key and value form one word (`TOKEN=ghp_…`, `session:eyJ…`: any key, since the value's shape alone is high confidence). `SecretHit { Location { file, line, session index, Where prompt / reply / tool output / file / config / other }, preview }`: the preview is the line around the hit with every credential span on that line masked `***`, the rest through `redact_text`, control characters stripped, whitespace collapsed, cut to 48 + 32 characters. Hits are grouped by (kind, FNV-1a fingerprint of the value; 12 hex characters, for grouping only) into `SecretGroup { kind, confidence high / medium, label (`GitHub token`, `AWS access key`, the key name), key, hits, sessions, files }`, high confidence first, then the most places. Caps: 8 hits per line, 2 000 per file (noted). `audit::audit(&Session) -> Audit`: the session's tool calls from `transcript::read` classified as `ActionKind` command / write / edit / read / search / fetch / subagent / other (Claude `Bash`, `Write`, `Edit` / `MultiEdit` / `NotebookEdit`, `Read`, `Glob` / `Grep` / `LS`, `WebFetch` / `WebSearch`, `Agent` / `Task`; Codex `shell` / `exec_command` / `local_shell_call` / `exec`, `apply_patch` (each file written), `read_file`, `grep_files` / `list_dir`, `web_search`, `spawn_agent`; OpenCode's lowercase `bash`, `edit` / `patch` / `multiedit`, `write`, `read`, `grep` / `glob` / `list`, `webfetch`, `task`), with `Risk` flags per action: destructive (`rm -rf`, `git reset --hard`, `git clean -f`, `git checkout -- .`, `DROP TABLE`, `mkfs`), privileged (`sudo` / `doas`, `chmod 777`, `chown -R`), pipe to shell (`curl … \| sh`, `bash <(curl …)`), network (`curl`, `wget`, `ssh`, `nc`, `scp host:`, a URL in a non-git command), install (global `npm` / `pnpm` / `yarn`, `pip`, `brew`, `cargo`, `apt`, `gem`, `go install`), git rewrite (`push --force`, `rebase`, `commit --amend`, `filter-branch`), secrets file (`.env*` except templates, `id_rsa`, `.pem`, `.aws/`, `.ssh/`, `.netrc`, `credentials`…), outside project (an absolute path, or `cd`, outside the session's `cwd` and not under a temp dir). Leading `sudo`, `env`, `nohup`, `time`, and `VAR=x` wrappers are skipped before the command is read. Aggregates: distinct commands with counts, files written / read, URLs fetched, risky action indices, `Counts`, user turns. `risks` is the cross-session feed built on `audit`: `sessions_in_window(&[Session], since_ms)` picks sessions by `activity::session_time`, `read_many` audits them in parallel (8 threads) into `SessionRisks { actions: Vec<RiskyAction { index, at_ms, kind, tool, detail, risks }> }` (risky actions only, detail through `mask_secrets`), and `risk_feed(&[Session], &[(usize, &SessionRisks)], unreadable, &RiskOptions { since_ms, risk, agent, project, limit }) -> RiskFeed { rows, total, actions, sessions, scanned, unreadable, by_risk, by_agent, by_project, notes }` keeps actions inside the window (an action without a time takes its session's), collapses the same kind + detail + risks within one session into one `RiskRow` with a `count` (newest occurrence kept), sorts newest first, and counts per risk, agent, and project faceted (each facet applies the other filters, not its own); unreadable sessions are a note. `risk_feed_for` does all three steps without a cache (CLI). `scans::record(data_dir, ScanRun) -> ScanLog`: the app's record of full scans (`data_dir()/hygiene/scans.json`, 0600, atomic, under a lock): 20 runs, groups as fingerprint / kind / confidence / label only, first and last sighting per fingerprint (forgotten after 90 days unseen), the first run a silent baseline; `ScanLog::is_new` / `new_in_latest` / `ScanRun::new_high` answer what is new (see the app's scheduled scan); `ScanLog::is_new_to_record` answers it for a scan that is not recorded (the CLI's `--since-last`, `check_secrets {since_last}`), which only reads the record. That record is the only file this module writes; nothing here writes, purges, or redacts a vendor file. |
| `write` | The vendor-write policy, in one module. Every change is a dry run that returns a sealed plan (private fields, `Serialize` without `Deserialize`) of `Planned { agent, item, kind: write / skip / refuse, detail }` steps, where `detail` is the exact command or link for a write and the reason otherwise; applying it re-checks each step on disk, performs it, and verifies by reading again, giving a `WriteReport` of `Applied { outcome: done / skipped / refused / failed }`. `mcp::plan_mcp_copy(&ConfigRoots, hints, &McpPick { name, agent }, to) -> McpCopyPlan` copies one server from the `config` inventory to other agents' user scope by running each vendor's CLI: `claude mcp add --scope user [--transport http\|sse] <name> <url>` or `… <name> -- <cmd> <args…>` (with `CLAUDE_CONFIG_DIR` removed, so the server lands in `~/.claude.json`, the file the desktop app reads; set to Claude Code's folder only when that holds the only state file. The second state file is never written: its entries neither make a step "already there" nor confirm one (`Inventory::in_written_file`), and the clients label them with the file and leave Claude Code in "not in"), `codex mcp add <name> --url <url>` / `-- <cmd> <args…>` (with `CODEX_HOME`; streamable HTTP only, SSE refused), `opencode mcp add --global <name> --url <url>` / `-- <cmd> <args…>` (with `XDG_CONFIG_HOME`). `gemini mcp add --scope user --transport http\|sse <name> <url>` or `… <name> <cmd> -- <args…>` (with `GEMINI_CLI_HOME` = the folder holding `.gemini`, refused when Yardmaster's Gemini folder is named otherwise; a command starting with `-` is refused, since it would read as an option). `qwen mcp add` takes the same words as Gemini CLI's (with `QWEN_HOME` = Yardmaster's Qwen folder, refused when that path is relative); `pi mcp add <name> --url <url>` / `-- <cmd> <args…>` (with `PI_CODING_AGENT_DIR`, likewise absolute only; streamable HTTP only, SSE refused). Both replace a server of the same name without asking, so the dry run and the apply both refuse a target that has the name with another identity; for Pi a name that differs only in `-` and `_` counts as the same. Cursor, Kimi Code, and Antigravity are refused (no add command). Refused before anything runs: environment values or headers, `has_secrets`, a name outside 1–64 of `[A-Za-z0-9_-]` or starting with `-`, a relative program or argument path, control characters, a command line or URL `redact_text` would change, a non-http(s) URL; a target that already has the name with a different identity. A name that stands for different servers needs `agent` (`Error::AmbiguousServer`). The default targets are the installed agents among Claude Code, Codex, OpenCode, Cursor, Gemini CLI, Qwen Code, Pi, Kimi Code, and Antigravity, minus the source when it is user scope. Binaries are found on `PATH` and in the usual install folders (Homebrew, `/usr/local/bin`, `~/.claude/local`, `~/.npm-global/bin`, `~/.volta/bin`, `~/.local/bin`, `~/.opencode/bin`, `~/.bun/bin`; on Windows `%APPDATA%\npm`, Scoop shims, `.exe` / `.cmd`); the child runs with stdin closed, `NO_COLOR=1`, the home folder as working folder, and a 60 s timeout that ends only that child; its output is kept as a 600-character tail through `redact_text`. Apply re-reads the inventory: the source entry must be unchanged, a target that gained the name since is skipped or refused, and a write is done only when the target's user configuration lists the server afterwards. `skills::plan_skill_links(&ConfigRoots, names, to)` / `plan_skill_unlinks(…, from)` -> `SkillLinkPlan`: `<root>/skills/<name>` as an absolute link to `~/.agents/skills/<name>` for Claude Code (`$CLAUDE_CONFIG_DIR` or `~/.claude`), Codex (`$CODEX_HOME` or `~/.codex`), Cursor, and Antigravity (`~/.gemini/config`, the folder the Gemini app's agent reads); Gemini CLI, OpenCode, Pi, Qwen Code, and Kimi Code read the canonical folder themselves (a link step is skipped, an unlink refused). Empty names = every canonical skill; empty targets = the agents that already have a user-level `skills/` folder (others only when named, and only when installed; the `skills/` folder is then created). A link is made only where nothing exists; an existing link elsewhere, a real folder, or a file is refused. Unlinking removes only a link whose written target, or resolved path, is a direct child of `~/.agents/skills` (`remove_file` on Unix, `remove_dir` on the directory link on Windows), never a folder; the canonical copy stays. On Windows a link needs Developer Mode or elevation (`ERROR_PRIVILEGE_NOT_HELD` is reported with that hint); nothing is copied instead. `install::plan_skill_install(&ConfigRoots, spec) -> SkillInstallPlan`: `parse_skill_source` accepts `owner/repo`, `owner/repo/path`, `@ref` (branch or tag), and `https://github.com/owner/repo[/tree/ref/path]` (owner, repo, folder, and ref checked character by character; no `..`, nothing that starts with `-`), and nothing else. The repository is cloned once into a fresh temporary folder: `git -c protocol.allow=never -c protocol.https.allow=always -c core.hooksPath=/dev/null -c core.fsmonitor=false clone --depth 1 --no-tags --single-branch --no-recurse-submodules [--branch ref] -- https://github.com/<owner>/<repo>.git`, with `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_TERMINAL_PROMPT=0`, `GIT_LFS_SKIP_SMUDGE=1`, and `GIT_ASKPASS` / `GIT_DIR` / `GIT_WORK_TREE` / `GIT_TEMPLATE_DIR` removed, so no user or system configuration, hook, credential helper, or filter applies; 60 s timeout; the commit from `rev-parse HEAD`. The skill folder: the given path, else a folder whose name or `SKILL.md` name matches it, else the root `SKILL.md`, else the only one (depth ≤ 6, `.git` and `node_modules` skipped); several is an error that lists them. The folder is read into memory (≤ 500 files, ≤ 5 MiB each, ≤ 10 MiB in all; a link or a special file refuses the plan) and the clone is deleted before the plan returns. The plan shows source, commit, folder, name (the `SKILL.md` name when valid, else the folder name), description, `SKILL.md` (64 KiB preview), every file with size and executable bit, the Agent Skills problems (`config::skills::check_text`), the other skills in the repository, and the target `~/.agents/skills/<name>`; the step is refused when anything exists there. `apply_skill_install` re-checks the target, writes the bytes into `.<name>.yardmaster-partial-<pid>` in the same folder (files `create_new`, synced, mode 0644 or 0755), checks the target again, renames the partial folder into place, and reads every file back (and nothing extra); on failure it removes only its own partial folder. Nothing from the skill runs; linking it to agents is `plan_skill_links`. `apply_skill_install(&plan, data)` also records the skill's source with the exact folder (`owner/repo/<folder>[@ref]`), the commit, and the folder's git tree hash in `<data_dir>/skill-sources.json` (temp file and rename). `update::skill_origins(&ConfigRoots, data)` joins that record with the `skills` CLI's `~/.agents/.skill-lock.json` (read only; GitHub entries whose `source` + `skillPath` parse back to the same folder; its `skillFolderHash` is the same git tree hash), keeps the one matching the folder on disk, and flags `modified` when the folder no longer hashes to it (`tree_hash` computes git's tree id from the files in Rust). `check_skill_updates(&ConfigRoots, data, names)` runs only on request: one `git clone --depth 1 --filter=blob:none --no-checkout` per repository and branch (same flags and environment as an install; commits and folder listings only), then `rev-parse HEAD:<folder>`, giving current / available / unknown (the folder is gone, the fetch failed). `plan_skill_update(&ConfigRoots, data, name) -> SkillUpdatePlan` fetches the source like an install, reads the installed folder (a link inside, or anything but a plain folder, refuses), and lists files added, changed (bytes or executable bit), and removed, with the `SKILL.md` line diff; refused when the new `SKILL.md` names another skill, skipped when nothing differs. `apply_skill_update(&plan, data)` re-reads the installed folder and refuses when it differs from the dry run, writes the new files into `.<name>.yardmaster-partial-<pid>`, re-checks, renames the installed folder to `<data_dir>/skill-backups/<epoch ms>-<name>` (a failure changes nothing), renames the partial folder into place (a failure moves the old one back), reads every file back, and records the new commit and tree hash. `plan_skill_updates(&ConfigRoots, data, names) -> SkillUpdatesPlan` plans several skills together (every skill with a recorded source when `names` is empty), grouping by `(owner, repo, branch)` so each repository is cloned once and refusing only the skills whose repository or source fails; `apply_skill_updates(&plan, data)` runs `apply_skill_update` per skill independently so each keeps its own re-check, backup, verification, and source record. `rules::plan_rule_edit(&Inventory, path, text)` / `plan_drift_fix(&Inventory, left) -> RuleEditPlan` change only a `CLAUDE.md`, `AGENTS.md`, or `GEMINI.md` the inventory found, when it is a plain file (a link is refused with its target), UTF-8, and ≤ 1 MiB; new text has no NUL and keeps CRLF line endings when the file used them. A drift fix (pairs in state same or different) writes `@<AGENTS.md relative to the file>\n` (`@AGENTS.md`, `@../AGENTS.md`, `@../.codex/AGENTS.md`; GEMINI.md only from the same folder, since Gemini CLI imports nothing outside it) and counts the non-blank lines only the replaced file has. The plan carries a line diff (common prefix and suffix, LCS on the rest up to 4 M cells, hunks with 3 lines of context, `Gap` rows between). `apply_rule_edit(&plan, backups)` re-reads the file and refuses when it changed since the preview, copies the current bytes to `<data_dir>/rule-backups/<epoch ms>-<flattened path>` (`create_new`, synced, read back), writes `.<name>.yardmaster-<pid>.tmp` next to the file with the same permissions, re-checks the file once more, renames over it, and reads it back. `statusline::plan_statusline_relay(claude_dir, exe)` / `plan_statusline_unrelay(claude_dir) -> StatusLinePlan` edit only `statusLine` in `<claude_dir>/settings.json` (Claude Code's folder, `$CLAUDE_CONFIG_DIR` or `~/.claude`): a plain file ≤ 1 MiB that parses as a JSON object without duplicate keys (a link, invalid JSON, a non-`command` status line, or an empty command is refused). No status line: `"statusLine": {"type": "command", "command": "<exe> limits relay --print"}` is inserted before the closing brace in the file's indentation (a missing file is created). A command of the user's is wrapped: `input=$(cat); printf '%s' "$input" \| <exe> limits relay >/dev/null 2>&1; printf '%s' "$input" \| (\n<command>\n)`. Undo removes the inserted entry or restores the wrapped command; a command that already pipes to `limits relay` is skipped on set up and refused on undo unless Yardmaster's own wrapper is recognised. The edit replaces only the string's byte span (the rest of the file is kept as is) and the new text must parse to the expected `serde_json::Value`, else the plan is refused. `apply_statusline(&plan, backups)` re-reads the file and refuses when it changed, backs it up like a rule file, writes a temp file, re-checks, renames, and reads back. `statusline_relayed(claude_dir)` tells the app whether the relay is in place. `permissions::plan_permission_edit(&Inventory, &PermissionEdit { agent, path, setting, values }) -> PermissionPlan` edits one permission setting in a settings file the inventory found for that agent (no recorded problem, a plain file ≤ 1 MiB, not a link): JSON values are replaced at their byte span or inserted as a member (lists one rule per line in the file's indentation, one line in a one-line file); the Codex value is replaced on its top-level `key =` line (a trailing comment kept) or added after the last top-level key, and the result is parsed with `toml` and compared with the expected table. `apply_permission_edit(&plan, backups)` follows `apply_statusline`. `connect` adds and removes Yardmaster's own MCP server: `SelfCommand::app(exe)` (the app binary with `--mcp`, which `main.rs` turns into the stdio server before Tauri starts; on Linux the `$APPIMAGE` path) or `SelfCommand::standalone(yardmaster-mcp)`; `problem()` refuses a relative or missing path, a macOS AppTranslocation copy, a `/Volumes/` disk image, and an AppImage mount. `is_self_entry` recognises an entry by its program's file name (`yardmaster-mcp` with no arguments, or any `yardmaster*` binary with exactly `--mcp`), whatever path or entry name it has. `self_status(&ConfigRoots)` reports connected / broken (the program is gone) / taken (another server is named `yardmaster`) / missing per installed agent. `plan_mcp_connect(&ConfigRoots, &SelfCommand, to)` is an `McpCopyPlan` with a built source (no source entry to re-check; a target that starts another Yardmaster install is refused with "disconnect it first"), applied with `apply_mcp_copy`. `plan_mcp_disconnect(&ConfigRoots, to) -> McpRemovePlan` lists the user-level entries `is_self_entry` accepts and the vendor command that removes each (`claude mcp remove --scope user`, `codex mcp remove`, `gemini` / `qwen mcp remove --scope user`, same environment as an add); OpenCode, Pi, Cursor, Kimi Code, and Antigravity are refused with the file to edit by hand. `apply_mcp_disconnect` re-reads the inventory, refuses an entry that changed or no longer starts Yardmaster, runs the command, and is done only when the entry is gone. This is the only path that removes an MCP server. Transcripts are never edited. |
| `jsonl` / `fsutil` | Byte-oriented line reader (invalid UTF-8 or a half-written last line is a skipped line, never an error); bounded, symlink-free tree sizes; mtimes, newest mtime in a tree; `set_aside` renames a file that does not parse to `.bad` (`.bad.1`, … when taken), used by the ledger and the price table. |

Invariants:

- Parsers are version tolerant: unknown line types and fields are ignored, a line that
  does not parse is counted in `skipped_lines` and summarised in `Scan.notes`.
- A missing vendor root is an empty scan, not an error.
- `Session.paths` lists everything on disk that belongs to the session, transcript
  first (empty for a session kept in a database, which names it in `store`); Reclaim
  moves exactly these, and only through `prune_safely` (see CLAUDE.md,
  deletion invariant). Nothing else in the repo moves or removes agent data, and
  vendor files are never edited by Yardmaster itself: the only changes to what agents
  load are `write`'s vendor CLI runs, skill links, skill installs into
  `~/.agents/skills`, and rule-file edits with a backup (see CLAUDE.md, vendor-write
  policy). The only process `agents` ends outside `yardmaster_core::kill` is the MCP
  server `health` started itself. Codex's SQLite thread index
  (`~/.codex/sqlite/state_*.sqlite`) is left alone, so a pruned thread may still be
  listed there until Codex notices the rollout is gone. OpenCode's `opencode.db` is
  only ever read. Gemini CLI's `/resume` list is built from the files themselves, so a
  pruned session is simply gone from it.
- Claude Code's limits arrive through the relay its statusLine command pipes to (a
  line the user adds by hand, or `write::statusline` on a click), or from the source
  the user picked in Settings (`claude_limits`, below): OAuth with Claude Code's own
  sign-in, the CLI's `/usage` screen, or a pasted claude.ai session key. Tokens and
  keys are never logged, refreshed, or put on a command line.
- The relay: a line the user adds by hand, or `write::statusline` on a click. That and
  permissions (below) are the only vendor settings Yardmaster edits itself (no vendor
  command sets them): only `statusLine.command`, previewed, backed up, written
  atomically, read back, and undone byte for byte; a statusLine script is never edited.
- Permissions: `write::permissions` (the Config → Permissions editor, on Save) changes
  Claude Code's `permissions.allow` / `ask` / `deny` / `defaultMode` in a
  `settings.json` / `settings.local.json` the inventory found, and Codex's top-level
  `approval_policy` / `sandbox_mode` in `config.toml`. Only that one value's byte span
  changes (or one member is inserted); the result must parse to the old document with
  that one value changed. Rules are `Tool` or `Tool(specifier)` on one line, at most
  500 per list. `bypassPermissions` and `danger-full-access` are never written. The relay keeps the window
  numbers and nothing else from its input.
- Fixtures under `tests/fixtures/` are hand-written in the vendors' shapes; real
  transcripts are never committed.

Measured 2026-10-02 on the maintainer's Mac, release build: 318 sessions, 653 MB of
transcripts (Claude Code 219 MB, Codex 434 MB) scanned in 0.67 s wall time. Search,
2026-10-03: 485 MB of main transcripts in 0.06–0.13 s; `yardmaster search` end to end
(scan included) 0.46 s.

## Crate: `yardmaster-cli`

```
yardmaster [--json] list [--all] [--udp]
yardmaster [--json] label <port> (<text> | --clear) [--udp]     # a name of your own; pin / unpin / hide / unhide <port> [--udp] likewise
yardmaster [--json] whois <port>
yardmaster [--json] kill <port> [--grace N] [--force] [--no-tree] [--allow-protected]
yardmaster [--json] free-port [--from N] [--to N] [--stable [--dir PATH]]
yardmaster [--json] sessions [--agent claude|codex|gemini|opencode] [--limit N] [--resume]
yardmaster [--json] now
yardmaster [--json] sweep [--yes] [--force] [--grace N]
yardmaster [--json] end <pid | session-id prefix> [--force] [--grace N]
yardmaster [--json] prune [--what sessions,caches,worktrees|all] [--older-than 30d] [--session <id prefix>]… [--agent claude|codex|gemini|opencode] [--project DIR] [--yes]
yardmaster [--json] archive [list | restore <batch> | empty [<batch>…] [--older-than AGE] [--yes]]
yardmaster [--json] reclaim [--group G] [--target ID] [--items] [--threads N]
yardmaster [--json] reclaim --clean [--group G | --target ID [--item NAME|PATH]…] [--yes]
yardmaster [--json] trash [list | restore <batch> [--item N]]
yardmaster [--json] search <text>… [--agent claude|codex|gemini|opencode] [--limit N]
yardmaster [--json] export <session-id prefix> [-o FILE] [--no-redact]
yardmaster [--json] prompts [<text>…] [--agent AGENT] [--project DIR] [--days N] [--limit N]   # what you typed, newest first, masked
yardmaster [--json] activity (--commands [--risky] | --files) [--agent AGENT] [--project DIR] [--days N] [--query TEXT] [--limit N]
yardmaster [--json] usage [--days N] [--by day|agent|project|model|session] [--agent claude|codex|gemini|opencode] [--project DIR] [--limit N]
yardmaster [--json] limits                 # each tool's plan limits: Codex from recent rollout tails, Claude Code from the relay (no scan)
yardmaster limits relay [--print]          # statusLine relay: keep Claude Code's limits from stdin; silent unless --print (`5h 13% · 7d 12%`)
yardmaster [--json] limits relay (--install | --uninstall) [--yes]   # set up / undo the relay in Claude Code's settings.json; dry run + diff unless --yes
yardmaster [--json] limits claude [--source auto|oauth|cli|web|off]  # where Claude Code's limits are read from (no secrets here: web needs the app)
yardmaster [--json] limits gemini [--web | --web-only]
yardmaster [--json] config [--what mcp,skills,rules,hooks,permissions,findings,files] [--project DIR] [--agent claude|codex|gemini|opencode] [--limit N]
yardmaster [--json] hygiene [--agent claude|codex|gemini|opencode] [--sessions-only | --config-only] [--limit N] [--all] [--since-last]
yardmaster [--json] hygiene risks [--days N] [--agent claude|codex|gemini|opencode] [--limit N]   # 7 days default, 0 = all
yardmaster [--json] audit <session-id prefix> [--risky]
yardmaster [--json] mcp copy <name> [--from AGENT] [--to AGENT,…] [--yes]          # AGENT: claude|codex|opencode|cursor|gemini
yardmaster [--json] skills link (<name>… | --all) [--to AGENT,…] [--yes]
yardmaster [--json] skills unlink (<name>… | --all) [--from AGENT,…] [--yes]
yardmaster [--json] mcp check (<name> | --all) [--agent AGENT]                       # starts each server once; stops within 10 s
yardmaster [--json] skills add <owner/repo[/path][@ref]> [--yes]                      # GitHub only
yardmaster [--json] skills search <text>…                                             # one GitHub request (api.github.com), only when run
yardmaster [--json] skills show <name>                                                # where a skill is installed, link state, SKILL.md head
yardmaster [--json] rules fix <CLAUDE.md|GEMINI.md> [--yes]
yardmaster [--json] rules edit <file> --from <PATH|-> [--yes]
yardmaster rules show <file>
yardmaster [--json] rules backups [<file>]                        # backups kept before each rule-file change
yardmaster [--json] rules restore <backup name | number prefix> [--yes]
yardmaster [--json] settings [get <key> | set <key> <value> | keys | protect add|remove <name>]
```

`hygiene` scans the sessions' files and the config files `config` knows and prints a
summary (credentials, places, bytes, files, time), a table per credential (kind, label
and key, confidence, places, sessions, files, first seen) and, for the first `--limit`
of them, up to five hits each as `where  ~/file:line  preview`; previews are masked by
the library. Exits 2 when a high-confidence credential was found. `--since-last`
compares the scan with the app's scan record (`hygiene::scans`) and only reads it: the
CLI never records a run, so it cannot move the app's baseline or hide a finding from
the next scheduled notification. A group is new when `ScanLog::is_new_to_record` says
so (no run on record has seen its fingerprint in 90 days, or the app still marks it
new); the text adds a sentence (how many are new since the last recorded scan, its
time in UTC, scheduled or not) and a NEW column, `--json` adds `is_new` per group and
`since_last { recorded, last_scan_at, last_scan_scheduled, new }`. With a record, it
exits 2 only for a new high-confidence credential; with none, it says no earlier scan
is on record, marks nothing, and exits as without the flag. `hygiene risks` prints
`hygiene::risks::risk_feed_for` over the sessions active in the last `--days`: a
header (risky actions, sessions, time), the counts per risk, and a table newest first
(when, agent, project, why, the masked action with its count, `session#index` for
`audit`); `--json` gives the rows with `session_id` and the per-risk, agent, and
project counts. `audit` prints one
session's header, counts, the risky actions with their flags, distinct commands with
counts, files written and read, URLs, and (without `--risky`) every action in order.

`config` prints one summary line (MCP servers, skills, rule files, hooks, warnings,
projects), then the selected sections: findings (warnings first, with the file), MCP
servers grouped across tools (name, command or URL, which agents have it with scope,
off, and secret-in-file marks), the skills matrix (one column per tool with a skills
folder: link / copy / copy, stale / own / —), rule files with a drift line per
CLAUDE.md ↔ AGENTS.md pair, hooks, permissions, and the files read. `--project`
keeps user-level items plus that folder's; `--json` prints the `Inventory`.
`settings` prints Yardmaster's own config file (labels, pins, hidden ports, protected
names, app settings). `settings keys` lists the scalar app settings with their values;
`get <key>` prints one; `set <key> <value>` validates the value through the same serde
types as the app (an enum names its allowed values in the error, numbers are clamped to
their range, `none` unsets an optional text) and saves; `protect add|remove <name>`
edits the extra protected process names (kept lowercase, no duplicates). Lists and
`menu_bar` stay with the app. No command accepts a secret. `label`, `pin`, `unpin`,
`hide`, and `unhide` write the same `tcp:3000` / `udp:5353` keys the app's port rows
do and are idempotent (`pin` twice stays pinned); `list` leaves out ports you hid unless
`--all`, and `whois` shows the label and the pin / hidden flags.

`usage` counts the sessions on disk plus the app's usage ledger (read only; a session
whose transcript is gone shows "(transcript deleted)" under `--by session`) and prints the period's total and session count, a table broken down by `--by`
(total, input, output, cache read, cache write, sessions; newest day first; default the
last 7 days by day, `--days 0` for everything on disk; empty days and zero counts read "–"), a per-agent split when several
agents contributed, and Claude Code's and Codex's last plan limits as "as of <time>";
a window whose reset time has passed reads 0 % with "reset <time>" (a reading is only
written while the tool runs). `limits` prints one line per tool, says how to set up
the relay when Claude Code has no reading, and names the tools that keep none on disk;
`--json` prints `Vec<AgentLimits>`. Limits print one line per window
(`5-hour`, `weekly (Fable)`, label, percent, reset) under a heading with the plan and
the reading's time, plus a line for free resets, so nothing is wider than 80 columns.
`limits relay --install` plans `write::plan_statusline_relay` (a `--uninstall` plans
`plan_statusline_unrelay`) for `~/.claude/settings.json` with the relay command pointing
at this very binary, prints the redacted diff and plan, and applies it through
`apply_statusline` only with `--yes` (backup in the data folder; exit 1 when the step
did not happen). `limits claude --source` sets the same `claude_limits_source` as the
app's Settings → Limits; without `--source` it prints the current one. `--json` prints the `UsageReport`.

`search` prints matching sessions newest first (agent · project · title · age · match
count · short id) with up to three snippets each, the match in bold on a terminal and in
brackets otherwise; snippets are redacted and stripped of control characters. `export`
prints the Markdown export to stdout, or writes it to `-o FILE`, which must not exist
(never overwritten); `--json` gives the session and its entries instead. Both redact
unless `--no-redact`.

`prompts` prints what was typed, newest first (time · agent · project · prompt), with a
per-agent coverage line (history file or first prompts only) and notes; `activity
--commands` prints shell commands newest first with their risk flags (`--risky` keeps
flagged ones), `activity --files` prints the files agents wrote or edited, per project.
`--days` defaults to 30 (0 is everything on disk). Text is masked by the library;
`--json` prints the reports.

`mcp copy` and `skills link` / `unlink` print the `write` plan (agent, item, action,
and the exact command or link, never shortened) and change nothing unless `--yes`,
which applies it and prints one result per step (`done`, `skipped`, `refused`,
`failed`); the exit code is 1 when a step failed. `--json` prints the plan or the
`WriteReport`.

`mcp check` takes the servers from the inventory (the folders sessions ran in and the
current folder as project hints): a name picks every entry with that name, disabled or
not; `--all` picks the enabled ones and says how many disabled ones it left out. It
prints one row per server (agent, scope, result, tool count, time, and the server's own
name and version or the reason it failed) and the first twelve tool names of each, and
exits 2 when a server failed or timed out (a server that needs a sign-in is not a
failure). `skills add` refuses a bad spec before fetching, then prints the plan:
source and commit, folder, description, target, every file with size and an executable
mark, the problems, the other skills in the repository, and the first 40 lines of
`SKILL.md`; `--yes` installs and points at `skills link`. `rules fix` and `rules edit`
find the file in the inventory (a project's file when run inside that project), print
what it is and who reads it, for a drift fix what it becomes and how many lines stop
loading, then the diff in hunks (red and green on a terminal unless `NO_COLOR`) and
`+added −removed`; `--yes` writes it with a backup in the data folder. `rules edit`
reads at most one byte more than the 1 MiB limit from the file or standard input;
`rules show` prints a rule file as stored. Text from a fetched skill, a server's
answer, and the diff passes through `strip_control` before it reaches the terminal.
`skills add` and `rules` exit 1 when `--yes` was given and the step did not happen.

`reclaim` measures dev data by group and target (read-only), with the project folders
and Downloads choice from the app's settings (`reclaim::reclaim_env`); `--items` lists each
target's items, `--target` prints an `elsewhere` target's handoff. `reclaim --clean` is
a dry run of `plan_clean`: the safe items of everything (or of `--group`), every item of
`--target` that may move, or only the `--item`s named (by name or main path; a name
several items share needs the path). `--yes` runs `clean_safely` and prints the batch
with its undo. `trash` lists what Yardmaster moved to the Trash (agent data and dev
data), batch by batch with each item's state; `trash restore <batch> [--item N]` puts
items back and exits 1 when one stays in the Trash.

`prune` is a dry run (what would move, largest first, with a kind column when the plan
holds more than sessions; size; what stays and why) unless `--yes`, which runs
`prune_safely` on that plan and prints the batch id with the undo
(`yardmaster trash restore <batch>`). `--what` picks the
groups (comma-separated, default `sessions`). At least one of `--older-than` and
`--session` is required; `--session` needs sessions in `--what`. Ages take `m`, `h`, `d`,
`w` (a bare number is days); session prefixes need four characters and must be
unambiguous. `archive empty` is likewise a dry run until `--yes`. Both exit 1 when
something failed.

`now` lists the agent sessions running right now with status, process count, memory,
CPU (two scans 300 ms apart so CPU is a real delta), and held ports, then a "Left
behind by agent sessions" table (from, pid, redacted command, project, processes,
memory, ports, state: ended / unsure / kept). `sweep` is a dry run of the same table;
`--yes` stops the sweepable ones. `end` stops one live session and everything it
started (refused for Claude Desktop sessions). Both exit 1 when something survives.

`sessions` lists agent sessions newest first (agent, id (first 8 characters), project, title (else the first
prompt in quotes) with subagent / archived tags, last activity, turns, tokens, size; the last three right-aligned; `--resume` adds the command that reopens the session, `resume_command`) and a footer with the total on-disk
size per agent; `--limit 0` shows all. `audit` also prints the resume command under its counts.

`rules backups [<file>]` lists the backups kept before rule-file changes (file, backup name, taken,
size, lines a restore adds and removes) or only those of one rule file; `rules restore <backup>` takes a full name or
a unique number prefix of at least six digits, plans `plan_rule_edit` back to the
backup's text (diff and backup first, as `rules edit`) and writes only with `--yes`.
`archive list` prints the batches Yardmaster archived before prune moved to the Trash and, below them, the archives the
agents keep themselves (`vendor_archives`: for example Codex's `archived_sessions`;
counted, never touched). Its `--json` is now `{"batches": [...], "vendor_archives":
[...]}` instead of a bare array.

Shared terminal behaviour lives in `crates/cli/src/ui.rs`. Colour (severity words in
`config` and `hygiene`, `refused` / `failed` steps, the bold match in `search`) is used
only when stdout is a terminal and `NO_COLOR` is unset or empty, decided in one place.
Tables are built by `ui::table()`: on a terminal the library measures the window; when
stdout is a pipe or file the width is `COLUMNS` when set. Every "the rest is not shown"
line reads `… and N more[ noun] (hint)` (`ui::more`). A closed stdout pipe
(`yardmaster config | head`) ends with exit code 0: a panic hook recognises the
`println!` broken-pipe panic (resetting SIGPIPE would need `unsafe`) and
`main` treats a `BrokenPipe` error the same way. Top-level `--help` lists the commands
in groups (ports, agents now, reclaim, history, usage and limits, config and writes,
hygiene, settings) built from each command's one-line summary; a test keeps every
command in exactly one group. Detail text lives in each command's long help.

`list` hides `hidden_by_default` rows (system daemons, editors, other users) unless
`--all`; orphans are never hidden. `kill` exits 1 when the port is not free afterwards.

All three clients stop processes the same way since week 6: graceful signal, wait,
verify; escalation to SIGKILL / `taskkill /F` only with an explicit `--force` (CLI,
`clean`), a second click (app), or `force: true` (MCP).

`whois` ends with a "Verdict:" block (kind, action, message, alternative) for the
caller (`Discovery::self_owner()`, the current folder, `Config.protected`), also as
`verdict` in `--json`. `free-port --stable [--dir PATH]` prints the folder's stable port
(`--json`: `{port, preferred, running_here}`; on a terminal a note on stderr when the
folder's own server already holds it).

Week 5 additions to the CLI: `whois` on a port with no visible listener now bind-probes it
(`free_port::probe`) and says "free" or "bound by something you cannot see" with a
platform hint (other user on macOS/Linux, Hyper-V/WSL reserved range on Windows);
`clean` lists orphans (`cwd deleted`, `agent session ended`; never the weak
`launcher gone`) as a dry run and stops them with `--yes` (graceful; `--force` escalates);
`list` prints `Snapshot.notes` to stderr. On Linux, `notes` reports how many listening
sockets belong to processes the current user cannot inspect (counted from
`/proc/net/tcp*` LISTEN rows minus attributed entries), because the `listeners` crate
silently drops those.

## Crate: `yardmaster-mcp` (`crates/mcp`)

stdio MCP server on the official Rust SDK (`rmcp`, Apache-2.0). One `Discovery` behind a
mutex, every call runs the sync core in `spawn_blocking`. Binary `yardmaster-mcp`; stdout is
the protocol, stderr is logs. It has no tool that changes what agents load (`write`); an
agent cannot add MCP servers or skills to other agents through it, deliberately. Nor
does it move or delete files: `disk_footprint` reads Reclaim's sizes, and cleaning
stays with the user (the app, or `yardmaster reclaim --clean`).

| Tool | Does | Annotations |
|---|---|---|
| `list_ports {include_hidden?, only_orphans?, include_udp?}` | `PortSummary[]` + `notes` | read-only, idempotent |
| `whois {port}` | summary, or `listening:false` + bind probe; always a `verdict` (core `Verdict`, enums as strings) for the server's own session, cwd, and `config.protected` | read-only, idempotent |
| `get_free_port {from?, to?, stable_for?}` | first bindable port in range (default 3000-3999); with `stable_for` (a folder) the folder's stable port plus `preferred` and `running_here` | read-only |
| `kill_port {port, force?, grace_ms?}` | `kill_safely` with `force_after_grace = force` | destructive |
| `wait_for_port {port, timeout_ms?, until_free?}` | poll every 250 ms, cap 300 s | read-only |
| `get_usage {days?, agent?, project?}` | tokens per day, agent, project (top 10), model, the 10 largest sessions (sessions on disk plus the app's usage ledger, read only), and Codex's and Claude Code's (relayed) last limits with `reset_since`; default 7 days, token counts only | read-only, idempotent |
| `get_config {what?, project?}` | what the agents load, from `yardmaster_agents::inventory`: MCP servers grouped by identity (transport shown as command or bare URL, never args, env, query strings, or userinfo), skills with hosts and stale flag, rule files and drift, hooks, permissions, findings; `what` = `mcp|skills|rules|hooks|permissions|findings|all`, `project` keeps user-level items plus those under the folder | read-only, idempotent |
| `audit_session {session_id?, risky_only?}` | `hygiene::audit` of one stored session: actions in order (kind, tool, target, risk flags; capped at 500), distinct commands (capped at 200), files written, counts; targets and commands pass through `redact_text`. Defaults to the calling session (found like `my_footprint`); `found: false` with a hint otherwise. Secret scanning is limited to `check_secrets` below | read-only, idempotent |
| `check_secrets {scope?, session_id?, since_last?}` | `hygiene::scan_secrets` over the agents' config files (`scope: config`, default) or exactly one stored session (`scope: session`, id or unique prefix; defaults to the calling session). Never all transcripts. Each credential is a kind, confidence, key name, fingerprint, masked preview, and up to a few places (file, line); the value never leaves the scanner. Capped list, `found:false` with a hint for an unknown session. `since_last: true` reads the app's scan record (`data_dir()/hygiene/scans.json`, never written here): each credential gains `is_new` (`ScanLog::is_new_to_record`), the output `new_total` and `last_scan { at, scheduled, files_scanned, high, medium, new_count, new }`, where `new` lists the latest run's new groups as kind, label, confidence, and fingerprint only (at most 50; never a value, preview, or path). Without a record, `last_scan` is absent and `advice` says so. A flag on this tool rather than a tool of its own, so no client pays for one more tool description | read-only, idempotent |
| `check_rules {project?}` | rule files and drift from the inventory; each differing pair carries the dry-run `write::plan_drift_fix` diff (capped, redacted) and the `yardmaster rules fix <file> --yes` command. Nothing is written | read-only, idempotent |
| `check_skills {}` | skill problems from the inventory: `broken_link`, `out_of_sync`, `invalid`, `too_long`, `missing_in`, `only_in_one_agent`, warnings first, each with the command or app place that fixes it (the user applies it) | read-only, idempotent |
| `doctor {project?}` | one health summary: credential counts by kind (config only), drifted rules, skill problems, live-session notes, stored limit windows at 80% or more; at most 15 findings with `high/warn/info` severity and a next step; `status` `ok` or `attention` | read-only, idempotent |
| `get_limits {}` | the stored limit windows per agent (Claude Code, Codex, Cursor, Gemini) with `stale` flags and the tools that gave no reading; percentages and reset times only | read-only, idempotent |
| `search_history {query, agent?, project?, limit?}` | full-text `search` over stored sessions: at least 2 characters, default 10 sessions, cap 30, at most 3 snippets per session; snippets pass through `redact_text` and `strip_control` | read-only, idempotent |
| `disk_footprint {group?, top?}` | `disk.rs`: a fresh `yardmaster_space::scan` of the catalog (`reclaim::reclaim_env` from the config's settings, so the same project roots and Downloads choice as the app), never recorded in the growth history; one scan runs at a time per server (`ScanGate`: a second call while one runs gets an "already running" error) and a result under 60 s old is reused for the same group; `group` narrows it to one group (snake_case, `-` accepted; an unknown one, or agent data, is `invalid_params` listing the valid names), `top` lists the largest targets (default 10, 1–50). Returns the home volume (name, total, free, free %), bytes measured and per class (safe and review as what would come free, elsewhere as bytes; kept items are not safe), groups largest first with their safe bytes (what would come free), and each listed target's id, name, group, class, bytes, item count, days since it changed, what happens after it goes, and for `elsewhere` targets the owner's command or app; `more_targets`, `took_ms` (a full scan takes seconds), and a hint that it cleans nothing and the user cleans in Reclaim or with `yardmaster reclaim --clean --target <id>`. Agent data is not included | read-only, idempotent |
| `my_footprint {}` | the calling session (the live session whose tree contains the server): processes, memory, ports, detached trees, and leftovers of ended sessions under its folder, with a hint | read-only, idempotent |

Tools can be switched off in the one config file: `Config.mcp.disabled_tools` (names). At
startup the server removes those routes from its `ToolRouter`, so `tools/list` hides them
and a call fails as an unknown tool. `tool_catalog() -> Vec<ToolInfo>` (name, first-sentence
summary, `read_only`, `destructive`; in a fixed order) is built from the same router so
clients (the app's settings) list exactly what the server offers.

The MCP server never ends sessions or sweeps leftovers; `my_footprint` tells the agent to
ask the user (`yardmaster sweep`, the app).

`PortSummary` (`summary.rs`) is a flat, token-cheap projection of `PortEntry` with the
user label applied; agents never see raw bind addresses or manifest deps.

Agent policy (`policy.rs`, pure and unit-tested) runs before the core's own refusals:

1. **Graceful by default.** `force` is opt-in, and the tool description tells the agent to
   pass it only after a `still_running` result. (Decision 2026-09-26.)
2. **Protected is final.** Built-in list plus `config.protected`; no override parameter.
   The result is `outcome: "refused"` with a sentence telling the agent to ask the user.
3. **Other live agent sessions are off limits.** At startup the server attributes its own
   process (`Discovery::self_owner`), which is the calling agent's session when launched by
   Claude Code, Codex, etc. A target owned by a different session that is still alive is
   refused; the agent's own servers and ended sessions are allowed, and so is anything an
   editor terminal or a launcher only *looks* like an agent for (`Confidence::Agent` is
   required to count as an owner, so a non-dev process behind such a hint is refused).
   Only a session known to be alive (`session_alive == Some(true)`) counts: `None` (no
   session pid, i.e. an env-only attribution whose agent is gone) is a leftover like
   `Some(false)`.
   The core still refuses other users and system PIDs.
4. **Only dev servers.** A process no agent started is stopped only when it is a dev
   server (`Category::Dev`: a project folder or a dev runtime). Anything else, such as a
   music app or a sync client that listens on a port, is refused with "ask the user".

Refusals are structured results, not JSON-RPC errors, so agents can read `detail` and act.
`tests/stdio.rs` spawns the real binary, performs the handshake, lists tools, and calls
`whois`/`list_ports`/`get_free_port` against a port the test holds; it also proves the
server exits when stdin closes.

Client setup:

```bash
claude mcp add yardmaster -- yardmaster-mcp          # Claude Code
```

```json
{ "mcpServers": { "yardmaster": { "command": "yardmaster-mcp" } } }
```

## Crate: `yardmaster-app` (`app/`)

Tauri 2 tray app. Rust in `app/src-tauri`, React + TypeScript + Vite + Tailwind in
`app/src`. The crate is a workspace member, so `cargo clippy`/`cargo test` cover it; it
embeds `app/dist` at compile time, so run `pnpm build` in `app/` once before building
the workspace (CI does this).

| Module | Role |
|---|---|
| `view` | `PortRow { key, display, entry }` sent to the WebView. `display` holds every label the UI shows (title, `Next.js 14`, branch, agent label, orphan text, URL, memory), all computed from core methods. Keyed diff `(pid, port, protocol)` gated by a stable signature (name, cwd, scope, bind addrs, memory in whole MB, project/branch/agent/orphan) so CPU jitter emits nothing. |
| `poller` | One thread owns one `Discovery` for the app's lifetime. Cadence: 2 s visible, 10 s hidden, ×1.5 after 6 unchanged ticks, ×2 after 12, cap 30 s. Sleeps in 100 ms slices and wakes early on a rescan request or when the popover opens (which also forces a full `ports://snapshot`). Emits `ports://snapshot`, `ports://changed` (a `Diff`), `ports://error`, `config://changed`, `agents://snapshot`, and `limits://snapshot`. `Shared` also owns the `Config`: `update_config` mutates, saves, requests a full re-derive of rows, and emits; a save error is kept in the payload so the UI can show "config not saved". Notifications are decided here by the pure `notifications()`: new shown ports only while the popover is hidden (bursts above 3 collapse to one summary), orphan transitions once per row, both gated by `AppSettings`, first scan suppressed. |
| `tray` | Runtime-drawn item, tooltip, right-click menu. `refresh(rows, agents, settings, quota_hot)` runs after every scan: builds `menubar::Readings` (live sessions, waiting, listening and dev ports, tokens today, each tool's windows as used now, and free space on the home volume while a Disk slot is on the bar, read at most once a minute; under `low_space_gb` it sets the attention badge) and a `menubar::Frame` (slots, readings, mark shape, attention, mark alpha), redraws only when the frame changed, and pulses (six mark-alpha frames on a helper thread, guarded so pulses never overlap) when the listening count changes. macOS gets the whole frame as one template image; Windows and Linux the square mark (`glyph`) with the slots as `menubar::text_line` in the title (the indicator label on Linux; Windows has none). `apply_size` resizes the popover and re-anchors it if visible. Left click toggles the popover positioned under the icon on the icon's monitor (or above it for bottom taskbars), clamped to the work area. Pure `popover_origin` is unit-tested. |
| `menubar` | The menu-bar item as one image (macOS): the mark, then the user's slots (agents `3·1`, ports, dev servers, tokens today, Claude Code and Codex limits, free disk `212G`) in four styles (text, stacked label over value, two bars for the 5-hour over the weekly window, ring; bars and ring only for limits). 36 px high (18 pt at 2×), black ink with meaning in the alpha channel so macOS tints it; text is the bundled Geist Mono Medium (OFL-1.1, `assets/fonts/`) rasterised with `ab_glyph`, sized by cap height (ab_glyph's pixel scale spans ascent to descent, 1.3 em), widened by one pixel, on even-pixel advances; every baseline, bar edge and slot width is an even pixel so the 1× copy macOS downsamples stays sharp. Every slot reserves the width of its widest value (`100%`, four-character token counts like `235M`), so the item does not shift as numbers change; slots past 300 px (150 pt) are left out. `preview` returns the same drawing as an alpha mask for Settings plus how many slots fit. Pure; unit-tested for stable widths, even-pixel sizes, the cap, and the readings; an ignored `dump` test writes light/dark, 2×/1× contact sheets for checking by eye. |
| `glyph` | Dependency-free supersampled rasteriser for the tray icon: the mower mark (flattened outlines sampled once and cached) or a dot, optional attention badge with a transparent moat, alpha multiplier. Black (template) on macOS, brand amber elsewhere. Exists because a template image is tinted by alpha alone; the earlier opaque PNG showed as a white square. |
| `explain` | "What is this?": a prompt describing a row (port, bind scope, process, redacted command, folder, project, age and agent, memory, the safety sentence), a short search query, and the URLs that open them in the configured assistant (Claude, ChatGPT, Perplexity) or search engine (DuckDuckGo, Google, Kagi). Only the user's click opens a URL. |
| `app_icon` | Real icons for openers: macOS `Info.plist` → `.icns` → the PNG member nearest 32 px, Linux hicolor/pixmaps; returned as `data:` URLs. Windows falls back to a glyph in the UI. |
| `commands` | `get_snapshot`, `rescan` (a full scan: everything is sent again and the limits are re-read), `get_limits`, `hide_window`, `quit_app`, `set_pinned`, `reveal_cwd`, `stop_port`, `get_config`, `set_label`, `toggle_pin`, `toggle_hidden`, `update_settings`, `autostart_enabled`, `set_autostart`, `list_openers`, `open_in`, `stop_all_dev`, `explain_prompt`, `explain_open`, `open_dashboard`, `take_dashboard_tab`, `menu_bar_preview` (the item for a slot list with the current numbers, slots normalised by `AppSettings::menu_bar`), `list_sessions` (runs the agent scan in `spawn_blocking` and keeps the sessions in `SessionCache`), `search_sessions`, `export_session` (History, below), `get_usage` (Usage, below), `preview_prune`, `run_prune`, `get_archive`, `restore_archive`, `empty_archive`, `space_overview`, `space_target`, `space_size_label`, `space_make_room` (plans only), `preview_clean`, `run_clean` (the result carries free space before and after), `trash_list`, `restore_trash`, `auto_clean_include` (Reclaim, below). `stop_port` runs `kill_safely` in `spawn_blocking` with the config's extra protected names; the first attempt is graceful only (`force_after_grace: false`) and the UI offers an explicit force-stop when the process survives. `update_settings` clamps sizes, registers the new shortcut before saving and restores the old one if the OS rejects it, resizes the window when the size changed, and refreshes the tray. |
| `popover_panel` | macOS only: `install` turns the popover window into a non-activating `NSPanel` (`tauri-nspanel`; can join all spaces, full-screen auxiliary, floating level) so it opens over another app's full-screen space, which macOS does not reliably allow for an `NSWindow`; `show` orders it front and makes it key without activating the app. No panel event handler is set, so Tauri keeps its window delegate and hide-on-blur works as before. When `install` fails the popover stays a plain window and the lifecycle log says so. The `unsafe` calls live in the plugin's macros. |
| `shortcut` | Global hotkey (default `Alt+Shift+P`, chosen to avoid editor command palettes) registered from Rust via `tauri-plugin-global-shortcut`; bare keys without a modifier are rejected. Toggles the popover at the last tray-click position, or top-centre of the monitor under the cursor before any click. |
| `openers` | Editors and terminals installed on this machine (Cursor, VS Code, Zed, Sublime, Ghostty, iTerm, Warp, kitty, Alacritty, WezTerm, Terminal, Windows Terminal, x-terminal-emulator). Detection is a bundle/`PATH` lookup, never a subprocess; opening spawns one detached process with the folder as argument. Each opener carries its icon from `app_icon` when available. |
| `dashboard` | The main window (label `dashboard`): created on demand with `WebviewWindowBuilder` (1040×700, min 760×480, decorated, resizable), destroyed on close. While it exists macOS switches to `ActivationPolicy::Regular` (Dock icon, ⌘-Tab) and back to `Accessory` on `Destroyed`; the switch comes before the window shows, or it would open stuck to another app's full-screen space. Opening hides the popover and tells the poller someone is watching. It also opens on the first launch (`open_welcome`, with a note that the app stays in the tray; on macOS it asks for the focus again for up to a minute, until it has it once, because the system ignores the first request or a permission prompt is in front) and, on macOS, when the running app is opened again (`RunEvent::Reopen`). A request (`TabRequest { tab, focus?, welcome? }`) made before the WebView listens is parked in `PendingTab` and fetched once with `take_dashboard_tab`; an open window gets `dashboard://tab` with the same payload (parked as well, in case it was made a moment ago). Only known tabs pass. `focus` comes only with `reclaim` (`reclaim_request`): `{ target }` is a catalog target id checked against `catalog()` (anything else becomes the overview, `target: null`), and the Reclaim view switches to that page. |
| `agents_view` | `AgentsPayload` for live sessions: `AgentRow { key: pid:session, display, live }` with title (session title, else project, else agent), status label, `for 4 minutes`, host (`in a terminal`, `in Claude Desktop`, …), `5 processes · 520 MB · 7% CPU` (CPU from 1 %), ports; summary `2 agents · 1 waiting`. `signature` rounds memory to 16 MB and CPU to tens of percent. `notifications`: "<agent> finished" on working → idle and "<agent> needs you" on → waiting, only between two scans, only while the popover is hidden, gated by `notify_agents`, never for `claude-desktop` sessions (the desktop app notifies itself), at most 3 per scan.; `per_agent` (`AgentRunning { key, running, waiting }`, live sessions counted per usage agent, keyed like `Limits`, so Now's agent columns read "2 running"). |
| `now_usage` | `get_now_usage`: today's tokens for Now's Usage & limits, from `usage_detail::detail` with `Span::Today` over the same recorded sessions as `get_usage` (all kinds, nothing hidden). `NowUsage { today, yesterday, hours, current, agents }`: 24 `NowHour { start_ms, counted, agents }` from local midnight, the index of the hour the clock is in, and `NowAgent { agent, key, label, counted, share, series }` most first (ties in vendor order), `key` matching `Limits`. Pure `now_usage(&UsageDetail)`, read-only. |
| `sessions` | `SessionsPayload` for History and Reclaim, built from one `yardmaster_agents::scan_all()`: `SessionRow { key, display, session }` with every label computed here (title or `Untitled`, project, `~`-shortened folder, age at scan time, size, tokens, models, tags, `title` falling back to the first prompt with `from_prompt`, `prompt`, resume command from `yardmaster_agents::resume_command`), and `Storage` grouped by agent and by folder (largest first, tail beyond 12 folded into "N other projects", percent of total). Read-only. |
| `util` | Shared plumbing for the commands: `blocking(f)` runs a synchronous command body on the blocking pool (so blocking I/O never stalls the async runtime), `write_atomic_private(path, bytes)` writes a secret file atomically through a unique sibling temp file with `0o600`, and `Pending<T>` / `next_plan_id()` keep the last dry run per id (a preview can only be applied once, by the id it was given). |
| `space_cache` | Reclaim v2 state: `SpaceCache` (the last `SpaceReport`, saved to `last-scan.json` after every change and loaded at launch; one scan at a time; patched after a clean and re-measured per target, see below), `PendingClean` (the last clean dry run, taken once by its id), and `PendingOwner` (the last dry run of each owner command, taken by its id, put back when a run is refused). |
| `space_view` | Reclaim v2 payloads with every label made in Rust: the overview (`SpacePayload`: disk, class totals, one sentence, Quick clean label, start here, suggestions, the drill rows behind the totals, groups with their safe targets, and target rows), a target page (`TargetDetail`: about, after, hand-off, busy notice, items), the clean preview and result, the Trash list and restore result, the growth chart (`GrowthPayload`: bars split by class, a summary, the targets that grew or shrank most), and auto clean's status for Settings (`AutoCleanStatus`). Groups and the targets in them are ordered by size, largest first, ties by name. `trash_note` says how much sits in the Trash and that it comes free once the Trash is emptied. `headline` is the overview's sentence (safe now, and what the review items would add); `freed` totals the Trash journal (moved and not put back, ever and this calendar year); `clean_outcome` adds the measured free-space change to a clean's result; each item carries a `note` (why it can go, how it comes back) and a `via` (the tool that owns it). `make_room(report, free_now, goal, unticked, now)` plans Make room from the cached report: movable safe items largest first until the goal is met, only then review items oldest first, never kept, elsewhere, or empty items; unticked picks stay listed but leave the totals; it moves nothing and its picks go to the clean preview. Pure functions over `yardmaster-space` types. |
| `reclaim_schedule` | Reclaim in the background (thread `yardmaster-reclaim`): loading the saved scan, the scheduled scan (`reclaim_scan`), the daily growth point, the low-space notice, and auto clean; see below. `record_history` is also called by every overview scan. |
| `reclaim_notify` | The worth-cleaning and fast-growth decisions (pure, tested), what went out (`data_dir()/reclaim/notices.json`), and the clickable sender every Reclaim notice uses; see below. |
| `popover_disk` | Small commands behind the popover's Disk tab: `popover_disk_note` (the last auto clean as one line, `Auto clean moved 1.1 GB on Monday`, only for a run in the last 7 days that moved something; reads the run record, never scans), `open_reclaim_target` (the main window on one target's page through `dashboard::reclaim_request`), `reveal_trash` (opens the Trash folder with the opener plugin; Yardmaster never empties it; Windows has no folder and says so). Nothing here scans, moves, or deletes. |
| `agent_data_map` | `agent_data_map(rescan)`: `data_map::scan` per agent for Reclaim's AI agent data page, plus, where `prune` can clean a category, what a 30-day clean-up would move (the prune planner's own dry run, never a number of its own). Kept until `reclaim://changed` or Scan again. |
| `lib` | Builder: opener, clipboard, notification, global-shortcut, autostart (`MacosLauncher::LaunchAgent`) plugins; `ActivationPolicy::Accessory` on macOS. Window events go to `dashboard::on_window_event` first; the popover keeps hide-on-blur unless pinned and close → hide. The run loop refuses Tauri's "last window closed" exit request (`code: None`); only Quit (`app.exit`) ends the app. |
| `lifecycle` | `keep_running(code)` (pure, unit-tested) decides the exit request above. `on_start` tells the first launch by the log being absent. One line per launch (version, build), main-window open and close, exit request, exit (Quit, or ended by the system: app-menu ⌘Q, Dock, logout, a quit Apple Event), and panic (thread and source location only, never the message) is appended to `data_dir()/logs/app.log`, rotated at 128 KiB to `app.log.1`; a log that stops without an `exit` line means the process was killed. Local only; never a project path, a setting, or scan output. |

Each poll tick also runs one `LiveScanner` scan with the fresh port snapshot, stores the
`AgentsPayload` in `Shared`, emits `agents://snapshot` when the signature changes (or on a
full snapshot), and refreshes the tray: tooltip `Yardmaster — 5 ports listening · 2 agents ·
1 waiting · Claude Code 5-hour 13 % · Codex 5-hour 0 %` (each tool's shortest window, 0 %
once it has reset), attention badge also while a session waits or a live limit window is
at 95 % (`tray_attention`). Every 60 s the poll thread also reads
`yardmaster_agents::all_limits`, keeps each tool's newest reading in
`Shared` (a tool missing this time keeps its last one), and turns `Announced::update` into
notifications per tool (gated by `notify_quota`, which still records the thresholds while off; a window the record has never seen on a tool's first reading after launch is recorded, not announced; quota notices come first in the per-tick cap of 3). A second thread (`yardmaster-tokens-today`) recounts tokens since local midnight (`scan_all`, recorded into and merged with the usage ledger, + `usage` for one day) every 5 minutes, only while a menu-bar slot shows them, and asks the poll loop for a tick so the item picks the number up. `main.rs` runs
A third thread (`claude_fetch`, `yardmaster-claude-limits`) owns the `ClaudeLimitsFetcher`: it wakes every 5 s, fetches on the `limits_refresh` cadence (skipped while the relay's reading is fresh, but an active source still runs at least every 15 min so the plan and resets the relay lacks stay current) or at once on `refresh_claude_limits` (a click: it may read the Keychain when Settings allow it on click; opening the popover or the main window calls `Shared::opened`, which asks for the same click-fetch only while `needs_click` is set, so the "On open" read happens while the user looks and never in the background; waiting on the Keychain or showing `setup` (`ClaudeSetup::SignedOut` / `NoSignIn`) leaves `error` empty and the card shows a gray hint or "Sign in" guide), forgets the token when the source or Keychain setting changes, keeps a `ClaudeFetchStatus` (source, refreshing, error, attempts, needs_click, setup, what each source can use; never a token or key), and marks the limits dirty so the poll loop re-reads and emits them. `AppSettings.claude_config_dir` (Settings → Limits) is applied as `CLAUDE_CONFIG_DIR` at the very top of `run()`, before any thread, when the environment has none, because a Dock or Finder launch does not see a shell's value. Commands `claude_limits_status`, `refresh_claude_limits`, `set_claude_session_key {key}` (saved or removed; never sent back). A fourth thread (`vendor_fetch`, `yardmaster-vendor-limits`) owns the `CursorLimitsFetcher`, `CodexResetsFetcher`, and `GeminiLimitsFetcher`: it fetches whichever Settings turn on, at once on a setting change or `refresh_vendor_limits` (with a card's agent id, `Vendor::of_agent`, it wakes only that vendor: a Cursor card's Refresh never asks Gemini; without one, all of them), else on the `limits_refresh` cadence with floors of 5 min (Cursor, the Gemini app while it is open), 15 min (gemini.google.com; agy, only while the Gemini app is closed, and on a click), and 30 min (resets), never under Manual; turning one off removes its stored reading (never Cursor's token counts; for Gemini, `keep_sources` drops only that source's windows; the app and agy share the agent windows, which go only when both are off). Its `VendorFetchStatus` (source, whether Cursor's app data and a cookie are there, whether Codex is signed in, whether the Gemini app is installed and running and a gemini.google.com cookie is saved, and a `SideFetch { enabled, refreshing, error, needs_click, checked_ms }` (Cursor's `needs_click` is the same on-open Keychain wait) each, Gemini's three as `gemini_local`, `gemini_web`, and `gemini_cli`, plus `gemini_cli_found`, `gemini_agy_path`, and `gemini_cli_setup` (the last agy run's `CliSetup`, cleared when agy or the app answers or the source is turned off); never a token or cookie) is command `vendor_limits_status`; `set_cursor_cookie {cookie}` and `set_gemini_cookie {cookie}` save or remove a cookie and ask for a fetch. `live_limits` shows one "Gemini" card (under `Agent::GeminiCli`, listed once the Gemini app is installed, a source is on, or a reading is stored; a running Antigravity counts as Gemini) whose `side` combines both sources, each error prefixed by its source. While the source is on, the Gemini app is closed, and `gemini_cli_setup` is set, the card's `Limits.gemini_setup { reason, command }` (command: the agy path, shell-quoted; none when agy is missing) makes the Limits card show a neutral note and a "Connect CLI" step list instead of an error. `usage_view::Display` (used or left, countdown or clock, pace line) shapes every meter; a pace compares use with an even spread over the window (from 3 % of it on) and projects a run-out time, after CodexBar's usage pace. `main.rs` runs
`relay::from_args` before Tauri starts, so `<app binary> limits relay [--print]` is the
statusLine relay for users without the CLI; command `limits_relay` gives Settings the
line to copy (with the app's own path, shell-quoted), the last reading, and `installed`
(the relay is in `statusLine`). Command `plan_statusline {undo}` returns a rule-edit
preview (`change: "status_line"`) of `write::statusline` that `apply_write` applies;
`components/StatusLineSetup.tsx` shows Copy line, Copy command, Set up (or Undo setup),
and a "?" that opens the step-by-step guide (`components/RelayGuide.tsx`). Command
`get_agents`. The main window's Now shows an Agents section above the port list
(`components/AgentsSection.tsx`), filtered by the same query, then "Left behind"
(leftovers). The popover has five tabs instead (⌘1–⌘5, kept in React state, not
saved; a search button or ⌘K opens `components/CommandPalette.tsx`, a list of
navigation and read-only commands defined as data in `lib/commands.ts`, which never stops
a process; the Now tab's Customize sits at the right end of the tab row): **Limits** (`components/LimitsPanel.tsx`: one block per tool from
`usage_view::live_limits`, a thin meter per window with the reset time, "Updated 2m ago"
from `at_ms`, and the `missing` note for a tool without a reading, never 0 %),
**Sessions** (Agents, Left behind, then "Finished today"), **Ports** (the list
alone), **Tokens** (today's usage), and **Disk** (`components/DiskTab.tsx`: free space
on the home volume, "Safe to clean" with Quick clean through the compact `CleanSheet`,
the four largest targets, and a link to Reclaim; it reads `space_overview` on mount
and rescans only after a move, never polls). A typed command (`kill 3000`) jumps to Ports. "Finished today" is
`AgentsPayload::ended`: `agents_view::ended_between` compares two scans by pid and
`merge_ended` keeps today's (local date), newest first, at most 12; it lives in
`Shared`, so it only knows sessions that ended while the app was running.
`Shared::limits()` is `live_limits(quota, running agents, display, claude status, vendor status)`: Claude Code and Codex always,
Cursor once it can have a reading (one stored, its source on, or its app data here; while off, a quiet line with Turn on),
then any other running tool with its "keeps no limit data" note; a row carries `resets` (`2 free resets · 1 expires Thu 20 Nov`)
and `side` (the vendor fetch's state). A tool not used for 7 days is `collapsed` (one line, meters on click) and sorts last; the poller emits it as
`limits://snapshot` after a full scan, a quota read, or a change in the agents, and
command `get_limits` returns it. The tooltip adds `2 left behind · 380 MB` and the attention badge also
shows while something is sweepable. `leftover_notifications` sends one notice when an
ended session leaves new sweepable trees ("Claude Code left 2 processes running").
Commands `end_agent_session {key, force}` and `stop_leftovers {keys | null, force}` run
`yardmaster_agents::stop` in `spawn_blocking` and return a `StopSummary` (`result`,
`message`, `can_force`) labelled in `agents_view`.

Reclaim (`reclaim` module, commands in `commands`): `preview_prune {request}` runs
`plan_prune` over a fresh scan (`request.what`: `sessions`, `caches`, `worktrees`, or
`all`; sessions when absent), keeps the `PrunePlan` in the managed `PendingPlan`
under a new id, and returns a `PrunePreview` (summary such as "2 sessions, 3 leftovers,
and 1 worktree · 168.8 MB", each item with its kind and a detail line, refused line such as "3 stay:
2 running now, 1 written in the last 10 minutes", the 50 largest items, the Trash
folder (`trash_dir`, empty on Windows)). `run_prune {planId}` moves exactly that stored plan to the Trash, or refuses with
"that preview is out of date; review again"; the WebView never sends paths.
`get_archive`, `restore_archive {id}`, and `empty_archive {ids | null}` wrap `Archive` (batches from before the Trash).
All run in `spawn_blocking` and answer with a labelled `ReclaimResult`
(`done` / `partial` / `nothing`).

Dev data (`space_cache` and `space_view` modules, commands in `commands`): the managed
`SpaceCache` keeps the last `SpaceReport`. Every command builds its `Env` through
`yardmaster_agents::reclaim::reclaim_env` from the current settings, so the project
roots and Downloads follow Settings → Reclaim; `update_settings` vets every new root
with `reclaim::check_roots` (a root already saved stays; a bad new one fails the save),
marks the cache stale, and emits `reclaim://changed` when those settings change. `check_reclaim_root {path}`
vets a folder typed into "Also look in" and returns it as stored (`~/code`), or a
sentence for the user. At launch the cache loads `last-scan.json` (`snapshot`), and it
saves the report there after every scan, refresh, or patch. `space_overview {rescan}`
and `space_target {id}` show whatever report the cache holds (stale-while-revalidate):
when it is an hour old or more (`MAX_AGE_MS`, also one loaded from disk), they answer
with it at once and start one background scan (`SpaceCache::queue`: one slot, so
opening several pages starts one scan); only an empty cache (first launch) or one
marked stale (below) waits for a scan. `rescan`
(Measure again) always scans. One scan runs at a time, and a caller that waited for a
running scan gets its result. `SpacePayload.scanning` is true while a scan runs, is
queued, or targets wait to be measured again, so the window keeps the numbers on screen
with "Measuring…" beside them; `disk` is read again on every call. `space_target {id}` is one target's page from the same report, plus whether its
owner is running now (named as the catalog names it). `preview_clean {selection, recentOk}` runs
`plan_clean_confirmed` (`{kind: "safe", targets}` for Quick clean, `{kind: "target", id}`, or
`{kind: "items", items: [{target, path}]}`; `recentOk` are the picks the user confirmed
after a `RefusedRow.confirm` warning: "Move anyway…", then "Written 3 minutes ago.
Whatever wrote it may still be using it." with Keep it / Move anyway, then the dry run
again with the Move button as the second yes) and keeps the `CleanPlan` in the managed
`PendingClean` under its `planned_at_ms`; `run_clean {planId}` runs exactly that plan
through `clean_safely` or refuses an out-of-date id. The paths in a pick are names
only: `plan_clean` keeps a pick only when the catalog resolves that very item on this
machine. `trash_list` lists the Trash journal (dev data and agent data, target ids named
from the catalog) and `restore_trash {batch, item | null}` puts a batch or one item
back, never over something already there. After a clean the cache is patched, not
thrown away: `SpaceCache::patch` drops exactly the items that moved (`Cleaned` target
and paths), sets the free space read just now, and marks those targets dirty; a Trash
restore of dev data or an owner command marks its targets dirty the same way
(`touch`). The command then emits `reclaim://changed` (every readout in the window and
the popover reloads the patched numbers: sidebar, Now Disk tile, Disk tab, Trash list)
and, off the command thread, `SpaceCache::refresh` scans only the dirty targets and
merges them in (`SpaceReport::merged`); a target dirtied again during that scan stays
dirty for the next round. `SpaceCache::current` (what notices and the history point
use) is `None` while anything is dirty, a scan runs, or the report is a snapshot from
disk an hour old or more.
An agent-data prune, an archive restore or purge, a restore that includes agent data,
and a change to the Reclaim settings still mark the whole report stale.
`preview_owner_command {target}` runs `owner::plan_owner` for a target whose handoff is
`runnable` and keeps the plan in `PendingOwner` (one slot per command, so previewing
pnpm keeps the simulator preview); `run_owner_command {planId}` takes it (an unknown id
is refused, as is a second click while it runs), runs `owner::run_owner`, puts a refused
plan back so Run works once the reason is gone, and otherwise marks the report stale and
emits `reclaim://changed`. An error the command printed beside a result the listing
confirms is shown with the result.
Every label (sizes, ages, the overview sentence, class words, refusal reasons) is made
in `space_view`. `SpacePayload` also carries, per group, its safe bytes and
`safe_targets` (the ids of its targets with something safe), so a group's Clean is
`{kind: "safe", targets: safe_targets}`, the same Quick clean dry run limited to one
group; `suggestions` (eight at most: up to five safe targets by safe bytes, then review
targets of at least 1 GB untouched for 30 days, then targets whose owner command
Yardmaster can run, then the remaining safe ones), each with the action the card offers
(`clean`, `review`, `elsewhere`) and its headline and why; and `drill`, the rows behind
Free now (free, the Trash, measured dev data, everything else), Safe to clean, and Worth
reviewing (targets with group, item count, and age, `cleanable` only for safe ones). An
`ItemRow` lists every path that moves with it, `~`-shortened. A scan that ends emits
`reclaim://measured` (from the cache's guard, so also when it fails); the window then
reloads the overview (and an open target page reloads too), and "Measure again" spins
until it arrives.

The Reclaim pillar (`views/ReclaimView.tsx`) is two columns: a list of every target
with a size, by group (`ReclaimList.tsx`, with "AI agent data" and "Moved to the
Trash" at the end), and a page; each group folds, opens its own page (`ReclaimGroup.tsx`: size, safe share,
"Clean this group", targets as rows), and offers Clean on hover, which opens that page
with the dry run showing. The overview (`ReclaimOverview.tsx`) has the disk bar
split into safe / review / elsewhere / other, the class totals (Free now, Safe to
clean, and Worth reviewing open the drill list behind them, safe rows cleaning through
a `CleanSheet` under the row), Quick clean, the suggestions as a carousel, the growth
chart, a treemap coloured by group (`components/groups.tsx`), and everything by group
or by size, as target rows that open in place on their largest items
(`ReclaimRows.tsx`, read through `space_target`). A target page (`ReclaimTarget.tsx`) says
what it is, what happens after it goes, the owner command and app for "clean up
elsewhere" targets (Copy; for the two runnable ones also Run…, which opens the dry
run: the exact command line with the resolved binary, the simulators it deletes with
their sizes or the pnpm store and its size, a note that nothing goes to the Trash, then
Cancel or Delete / Run, and afterwards the result with the end of the output), and lists items with
checkboxes for the ones that may move ("Select all safe", or "Select all" on a review
target); a kept item shows its reason instead. "AI agent data" is the agent view from
before (`ReclaimAgents.tsx`), and the Trash page (`ReclaimTrash.tsx`) lists journal
batches with Put back per batch and per item. Every move goes through one component,
`CleanSheet` (`ReclaimClean.tsx`): it asks `preview_clean` for the dry run of a
selection, shows what moves and what stays and why, and its button runs that plan's
id; the result stays as a `ResultNote` until dismissed. The WebView never sends a path
that is not an item the catalog resolves.

Growth and auto clean (`reclaim_schedule`; commands `space_growth {span}` and
`auto_clean_status`, neither of which scans). Every scan the app makes, clicked or in
the background, records its local day's point in `history.jsonl`; the overview shows
the chart (30 d / 90 d / 1 y, stacked safe / review / elsewhere, "not measured" days
left empty), the fastest growers, and a treemap of every target coloured by class.
The worker waits 2 min after launch (30 s when a scheduled scan is due) and checks every 5 min:
- **Scheduled scan** (`AppSettings.reclaim_scan`: `off` / `launch` / `daily`, the
  default / `every_6_hours`; Settings → Reclaim → "Measure in the background"). `launch`
  scans once per launch, `daily` when the last measurement is a day old, `every_6_hours`
  when it is six hours old (`scan_due`, pure and tested), with 2 walker threads, and
  records the history point. `off` scans only when the user opens Reclaim or clicks
  Measure again, and skips the history scan below.
- **Low space.** When free space on the home volume falls under
  `AppSettings.low_space_gb` (default 15, 1–1000) and `notify_low_space` (default off,
  like every Reclaim notice) allows it, one notice gives the free space and the safe
  total (what would come free); it re-arms only after free space rises 2 GB above the
  limit, and a notice that was off while space was low still goes out once it is
  turned on.
- **Worth cleaning** (`reclaim_notify`, `notify_reclaim_worth`, off by default). The
  cached report (`SpaceCache::current`: never while a clean or restore made it stale or
  a scan is replacing it; nothing is scanned for a notice) gives the safe total
  (`frees_of(Safe)`, the overview's number) and each target's safe bytes. When the total,
  or one target alone, reaches `reclaim_worth_gb` (default 10), one notice goes out:
  led by the target (its page opens on click) when one crossed by itself, else by the
  total (the overview). Each re-arms only after falling under three quarters of the
  size; re-arming happens with the notice off too, and a notice that was off while
  above the size goes out once it is turned on.
- **Fast growth** (`notify_reclaim_growth`, off by default). When the newest history
  point is today's, the one before it is yesterday's (a gap of several days is not
  fast growth), and the targets together grew by `reclaim_growth_gb` (default 5) or
  more, one notice a day names the target that grew most (`history::changes`) and
  opens its page.
- **What went out** is kept in `data_dir()/reclaim/notices.json` (the total flag, the
  target ids notified, the growth day; no sizes, no paths), so a restart repeats
  nothing. Notices carry sizes and catalog target names only.
- **Clicks.** `tauri-plugin-notification` reports no clicks on desktop, so on macOS and
  Linux Reclaim notices go through `notify-rust` (the crate the plugin uses, same
  version) with one "Open Reclaim" action; a thread per notice waits for the answer
  (at most 4 at once; beyond that the plain notice goes out) and a click runs
  `dashboard::open_with(reclaim_request(target))` on the main thread. Windows shows the
  plugin's notice, which opens nothing.
- **Auto clean.** Off by default (`AppSettings.auto_clean`: `off` / `daily` / `weekly` /
  `monthly` / `low_space`). It moves only the safe targets the user ticked
  (`auto_clean_targets`; turning it on in Settings ticks every safe target found) with
  the same `Selection::Safe` plan (`plan_clean_with_threads`, 2 walker threads) then
  `clean_safely` as Quick clean, so every item is re-checked and refused when in use or
  written in the last 10 minutes, and everything goes to the Trash. Daily, weekly, and
  monthly run one interval after the last run, or one interval after the mode was turned
  on when none is on record (a machine that slept runs once when it wakes, never a
  burst); `low_space` runs
  while free space is under the limit, at most once a day, and not while the last run's
  Trash batch still holds anything (space comes free only once the Trash is emptied).
  The first due run after auto clean was turned on, or after a new target was ticked, is
  a preview: it builds the plan, keeps counts, sizes, and target names in the schedule
  state (`auto-armed.json`, never a path), and sends one notice; the next due run moves.
  The state also keeps the batch ids of auto runs: when the user puts an item of one back
  from the Trash, its target is skipped from then on until "Include again"
  (`auto_clean_include`); the ticked list itself is never edited. Settings' "Never touch"
  list is `reclaim_exclude` (below `clean`). The run is kept in `data_dir()/reclaim/auto-clean.json` (time, moved, bytes, refused,
  the Trash batch id; no paths). When something moved, the cache is patched as after a
  clicked clean, a notice gives the size and count only, `reclaim://changed` tells the
  window to reload, and the touched targets are measured again with 2 walker threads.
- **History.** When today has no point yet, the cached report records one if it was
  measured today; otherwise a background scan with 2 walker threads does (at most one
  forced scan a day; none under `reclaim_scan: off`).

Config (`config_view` module): `get_agent_config {request: {agent?}}` runs
`yardmaster_agents::inventory_for` over the sessions of the last scan (their working
folders are the project hints) in `spawn_blocking` and answers with an
`AgentConfigPayload` where every label is made in Rust: a summary line, the warning
count (the Config nav badge, filled only once the Config tab has opened, so opening the
window reads no project folder and raises no macOS folder prompt), findings (severity, code, message, file in `~` form, the
absolute path), MCP servers grouped across agents (how, members with scope / off /
secret-in-file, which agents lack it), the skills matrix (one column per installed agent that loads skills, `skill_columns`, with
`can_link` and `reads_shared`; each cell has a state, a one-word `label`, and a `detail`
sentence made in Rust: link / shared / copy / stale / own / none / unsupported, plus a
`skill_legend`; the columns the user hides are `AppSettings.skills_hidden_agents`), rule files with a drift list,
hooks, permissions (grouped per agent: `PermissionGroup` with a header summary, the warnings
that make it risky, sections per file in user / project / local order, and the per-project
folder-trust rows folded apart), and the files read. A finding carries `section` and `target`
(a permission group's key, a hook's or rule's row key, a skill's file path) so the view can
open the section it is about and flash the row; the mapping is `finding_focus`. `agent` keeps that agent's servers, hooks,
permissions, files, and findings (plus findings without an agent) and the rules it
reads. The view (⌘5) shows one section at a time: Overview, MCP, Skills, Rules,
Hooks, Permissions. The app never writes an agent's files itself; changes go through
`write` (`write_view` module) in two calls. `plan_mcp_copy {request: {name, from?, to}}`
and `plan_skill_links {request: {names, agents, unlink}}` build the sealed plan in
`spawn_blocking`, keep it in `PendingWrite` under a fresh plan id (one pending plan at a
time), and answer with a `WritePreview` (title, number of writes, one labelled row per
step, changes first). `apply_write {planId}` takes that plan only when the id matches
(a stale or reused id is refused with "review again"), applies it in `spawn_blocking`,
and answers with a `WriteResult` (done / failed counts, summary, rows). The view offers
"Copy to other agents…" on an MCP server, "Link to agents…" / "Remove links…" on a
skill, and "Link missing everywhere…" above the matrix (one `plan_skill_links` with no names and the shown linkable agents; copies and real folders come back as refused steps); the preview docks above the section and
nothing changes before Apply. Afterwards the inventory is read again. `get_skill_detail
{request: {name}}` (`skill_view` module, read-only) answers with the text of `SKILL.md`
(at most 256 KiB; the view builds every element itself, no HTML), front matter, files
with sizes, the token estimate from `config::budget`, which agents load it and how, and
its spec problems. `search_skill_repos {query}` calls `skill_search` (below).

The same pending-plan flow carries the other `write` plans: `plan_skill_install
{request: {spec}}` (the clone runs in `spawn_blocking`; the preview's `extra` holds
source, short commit, description, target, size, problems, other skills, files, and
`SKILL.md`), `plan_skill_update {request: {spec}}` and `plan_skill_updates {request: {names}}` (single and batch skill updates; `extra` holds the files, `SKILL.md` diff, local-edit warnings, and backup path, with batch updates showing expandable per-skill rows and triggered by the prominent "Update all N…" button on the Skills update bar), `plan_rule_edit {request: {path, text}}` and `plan_drift_fix {request:
{path}}` (the backup folder is resolved at plan time and kept with the plan; `extra`
holds the diff rows, `+added −removed`, and for a drift fix what the file becomes and
how many lines stop loading). `read_rule_file {request: {path}}` gives the editor its
starting text. `WritePlan` has `Mcp`, `Skills`, `SkillInstall`, and `Rule {plan,
backups}`, and `apply_write` applies whichever is pending. In the view: "Add a skill"
(input, Preview, Install, then "Share with agents…" into the link flow) at the top of
Skills; "Edit…" on an editable rule row (a plain `CLAUDE.md`, `AGENTS.md`, or
`GEMINI.md` under 1 MiB) opens a text editor, "Preview changes" shows the diff, Save
applies; "Fix drift…" on a drift pair that is the same or different.

Rule backups: `list_rule_backups {request: {path}}` answers a `RuleBackupsPayload`
(file, backup folder, a note, and up to 20 rows, newest first: when, size, `+added
−removed` against the current file, `same` when restoring would change nothing) from
`write::list_rule_backups`, which reads only the backups named `<epoch ms>-<flattened
path>` of that file. `plan_rule_restore {request: {path, backup}}` reads the backup's
text with `write::read_rule_backup` (a single file name that is a backup of that path,
plain, ≤ 1 MiB, UTF-8) and hands it to `plan_rule_edit`: a restore is an ordinary rule
edit with the same diff preview, backup of the text it replaces, atomic rename, and
read-back; its preview says which backup it came from. "Backups" on an editable rule row
lists them, each with "Compare and restore…".

The Config view is split by section: `ConfigView.tsx` (shell, Overview, Skills,
Permissions), `ConfigMcp.tsx`, `ConfigBudget.tsx`, `ConfigRules.tsx`, `ConfigHooks.tsx`,
and shared pieces in `ConfigParts.tsx` (`Row`, `RowActions`, `UsageBar`, `Empty`,
`AgentMarks`). MCP rows carry `state` / `state_label` (on in every entry, partly, off),
the transport as an icon with `kind_label`, agents as vendor marks (an entry that is off
struck through; its file in the tooltip and the expanded view), the use count from
`get_config_usage`'s `mcp_groups`, and the last check's result; `copy_label` ("Add to
Codex, Gemini CLI…"), `copy_note`, `copy_from`, and `missing_ids` drive the copy. Budget
rows are `BudgetGroup`s with `total_label` and `components` (rule files, then the skills
index; each with its items largest first, the rest folded into `more`), drawn as a
stacked bar in series-1 / series-2, with MCP servers named and counted, not sized. Rule
rows carry `reader_ids`, `scope_label`, and `drift` (the partner file and its state);
the separate drift list is folded into them. Hook rows carry `when` (the event in plain
words), `scope_label`, and `flags` from `config::hooks::hook_flags`.

Health (`health_view` module): `check_mcp_servers {request: {identities}}` runs only on
a click ("Check" on a server group, "Check all" above the list). For each group it
starts the first enabled entry (a group switched off everywhere gets a "not checked"
row without starting anything), calls `health::check_servers` in `spawn_blocking`, and
answers with a `HealthPayload`: per group the outcome, a one-line summary (`ok · 12
tools · 340 ms · figma 1.2.0`, `needs sign-in`, `failed: …`), agent, file, transport,
the redacted target, protocol, tools, and the library's detail. No environment value is
part of the payload. Results stay in the view's state across tab switches.

Yardmaster MCP panel (`mcp_view` module, top of Config → MCP, `ConfigYardmasterMcp.tsx`):
`get_mcp_overview` reads the command agents will run (`self_command`: the AppImage path
on Linux, else the running executable, with `--mcp`; `problem` disables connecting),
`write::self_status` per installed agent, and `yardmaster_mcp::tool_catalog` with each
tool's switch. `plan_mcp_connect` / `plan_mcp_disconnect {to}` return the usual
`WritePreview` (stored as `WritePlan::Mcp` / `WritePlan::McpDisconnect`, applied by
`apply_write` through each vendor's own `mcp add` / `mcp remove`); agents without such a
command show where to add it by hand and a copyable JSON entry. `set_mcp_tool_enabled`
edits `Config.mcp.disabled_tools` (unknown names refused) and applies the next time an
agent starts the server. `test_mcp_server` runs `health::check_server` on that command
once, on a click.

Hygiene (`hygiene_view` module): `scan_secrets {request: {agent?}}` runs
`hygiene::scan_secrets` over the cached sessions (filtered by agent) plus the config
files from `inventory_for`, in `spawn_blocking`, on demand only (the view shows a
"Scan now" button, never scans by itself), and answers with a `SecretsPayload`
(summary, detail with bytes / files / time, high-confidence count, groups with up to
50 hits each as `where`, `~/file:line`, the session's `agent:id` key and label, the
masked preview). `audit_session {key}` finds the session by key in `SessionCache`
and answers with an `AuditPayload` (header, counts, risky actions with risk labels,
every action with an `HH:MM` as written by the vendor, distinct commands, files
written / read, URLs). `list_risks {request: {days, risk?, agent?, project?}}`
(`days` 1 / 7 / 30, default 7) runs `risks::risk_feed` in `spawn_blocking` over the
`SessionCache` sessions active in the window, through the managed `RiskCache`: each
session's `SessionRisks` kept in memory, keyed by `agent:id` and valid while the
transcript's mtime and size are unchanged, so only new or changed sessions are read
again. It answers with a `RisksPayload` (summary, detail, at most 500 rows keyed
`agent:id#index` with risk labels, masked detail, project, agent, kind, tool, age, and
`more`; risk, agent, and project facets with counts). The view (⌘6) has Secrets, Risks,
and Audit sections; a Risks row opens Audit on that session with the action
highlighted. "Open in History" switches tabs only. Nothing a vendor keeps is changed; the one file written
is the scan record below.

Scheduled scan (`hygiene_schedule` module, thread `yardmaster-hygiene-scan`): off by
default; `AppSettings.hygiene_scan` (`off` / `six_hours` / `daily` / `weekly`,
Settings → Hygiene) turns it on. The thread waits 3 min after launch, then checks
every minute and runs a full scan (every agent, `scan_all` sessions plus the
`inventory_for` config files, 2 worker threads) once the interval has passed since the
last full scan on record, clicked or scheduled, so a restart never rescans at once; a
pass is skipped while another full scan runs (`Running` guard, shared with
`scan_secrets`), and a failed record write still counts as an attempt. Every full scan
(a click with no agent filter, or a scheduled one) goes into the record
(`hygiene::scans`, `data_dir()/hygiene/scans.json`, 0600, written atomically under a
lock): at most 20 `ScanRun`s (time, duration, scheduled, files, bytes, high / medium
counts, the groups new in that run) with the full group list on the latest run only,
plus `known`: each fingerprint's first and last sighting, forgotten after 90 days
unseen. A group is a fingerprint, kind, confidence, and label; never a value, preview,
key, or path. The first run on record is a silent baseline (nothing new). "New" in the
view means first seen after the run before the latest scheduled one (with no
scheduled run, the run before the latest), so "Scan now" after a scheduled run keeps
its marks. When `AppSettings.notify_hygiene` (default on) allows it, a scheduled run
with new high-confidence groups sends one notification with a count only; medium ones
get the "New" mark only. `scan_secrets` answers with a `ScanStatus { last, schedule,
running }` and an `is_new` per group; `hygiene_scan_status` returns the status alone,
and the thread emits `hygiene://scan` with it when a scheduled scan starts and ends.

History (`history` module): `list_sessions` stores its scan in the managed
`SessionCache`, so `search_sessions {query}` and `export_session {key, redact}` work on
exactly the rows the window shows (keyed `agent:id`; the WebView never sends paths).
`search_sessions` returns `SearchPayload { hits: [{ key, matches, snippets }], summary }`
with two snippets per session, redacted and control-stripped in Rust, the lead-in cut to
28 chars so the match stays visible. `export_session` writes
`<agent>-<project>-<id8>.md` into the Downloads folder (home if unknown) with
`create_new`, adding `-2`, `-3`… instead of overwriting, then reveals it.
A "Show" control at the top of History switches between Sessions (the default),
Prompts, Commands, and Files. `list_prompts`, `list_commands`, and `list_files` take an
`ActivityRequest { days, agent?, project?, query?, risky_only }` and work on the
`SessionCache` sessions: `list_prompts` runs `prompts::prompts` with the vendor roots
(`PromptsPayload`), `list_commands` and `list_files` read `activity::session_activity`
for the selected sessions in parallel and keep each result in the managed
`ActivityCache` (keyed `agent:id`, dropped when the session's modified time or size
changes), then build `CommandsPayload` / `FilesPayload`. Every label (summary, when,
age, project, risk words, agent and project `Facet`s, the "not recorded by" notes) is
made in Rust; rows carry the session key, so a click opens that session in the
Sessions list. Prompt and command text are masked in `yardmaster-agents` before any
client sees them; at most 500 rows (200 files per project) are sent. Read-only.

Usage (`usage_view` module): `get_usage {request: {days, agent?}}` runs
`yardmaster_agents::usage` over the `SessionCache` sessions merged with the usage ledger
(`usage_view::recorded`: one process-wide `LedgerWriter` behind a mutex records the
sessions, saves only on change, and returns them with deleted sessions added back; the
poller's tokens-today counter goes through it too; both run off the UI thread; such
sessions are titled "Transcript deleted" and do not add a Limits card). Scan again
refreshes the session cache and requests a new limits reading from the poller.
The popover's Now and Tokens tabs share one session scan and refresh on focus
and every minute while focused. Manual refresh bypasses the minute interval.
The command returns a `UsagePayload` with Rust-formatted labels for the total and
"tokens in N sessions · 27 Sep – 3 Oct", the input / output / cache split, bars (per day,
or per month for all time; none for today) with heights relative to the largest, each
split into `agents` and `kinds` (`Part { key, label, agent, tokens, value }`: per agent
in vendor order, and input + output / cache) with the period's `chart_agents` and
`chart_kinds` as legends, `Share` rows for agents, projects (`~`-shortened folder),
models, and the largest sessions (title or first prompt, control-stripped), each with
its `agent` (when the row belongs to one) and `parts` per agent, and `limits: Vec<Limits>`: Claude
Code and Codex first, then every agent with sessions (Antigravity as Gemini), filtered like the
rest, each from the stored readings (`all_limits` under `data_dir()`) or Codex's report; each with
"As of …", a stale hint after a day, per window "43% used", "Resets 16:00" / "Resets
Thu 22 Oct" / "Reset at 16:00" (then 0 %), or `missing` ("Keeps no limit data on
disk.", or how to get a first reading) instead of windows.
Each window (`Meter`) also carries `short` ("Weekly window", "Weekly · Fable"), `percent`
as reported (not clamped: past 100 the level is over and `level_label` reads "Over
limit"; only `fill` stops at 100), `reset_clock` (the reset as a clock time whatever the
reset setting: `16:00`, `Mon 09:00`, `22 Oct`; none once past), and `resets_at_ms`. Each
`Limits` has `closest`: its window keys nearest the limit first (most used; a window
that reset since the reading last), hidden windows included, so the popover's one-line
summary and the Usage page's agent cards show the same window (`lib/limits.ts`,
`closestWindow`, takes the first key still shown).

Usage page (`usage_page` module): `get_usage_page {request: {range, count, hidden}}`
(`range`: `24h`, `7d`, `30d`, `90d`, `all`; `count`: `all`, `no-cache-reads`,
`fresh`, `output`; `hidden`: agents switched off with their chips) runs
`usage_detail::detail` over the same recorded sessions (session cache plus ledger) and
returns `UsagePage`: `step`; `kinds` (the counted kinds, the table shows "—" for the
rest); `kpis` (`Kpis { counted, previous, change, sessions, per_session, cache_hit,
output, output_share, reasoning, busiest }`, raw numbers the UI words; cache hit counts
every kind whatever the preset); `buckets` (`PageBucket { start_ms, current, counted,
sessions, tokens, agents, cache_hit }`); `agents` (`AgentCard { agent, label, counted,
sessions, share, model, series, hidden }`, one per agent with tokens or a limit
reading, in vendor order); `running` (cumulative counted tokens per shown agent with
use); `heat` (seven `HeatRow`s of 24 `HeatSpot { hour, counted, step, agents }`, the
step 0–4 on a square-root scale against the busiest cell, -1 for none); `projects` and
`models` (`PageGroup`, at most 50, with `cache_hit`, `lead` agent, per-agent counts, and
a series); `limits` (as `get_usage` builds them); and `untracked` lines. Read-only,
like `get_usage`.

Prices (`pricing_view` module, opt-in): `price_status` returns `PriceStatus { enabled, refreshing, error, checked_ms, fetched_ms, entries, source }`; `set_prices_enabled {enabled}` saves `prices_enabled` under the settings lock and downloads the table once when turned on; `refresh_prices` downloads it on a click (only while on); `get_price_view {request}` (`PricePageRequest { range: "7d" | "30d" | "90d", hourly, hidden }`; `hourly` only for 7 days) prices the same sessions `get_usage` counts (`usage_view::recorded`) with `price_detail` and returns a `PriceView`: `enabled`, `has_rates`, `status`, `range`, `days`, `hourly`, `step`; `total_usd`, `cache_savings_usd`, `list_usd` (estimate plus savings: the uncached list price), `savings_share`, `split` (`PriceSplit { input_usd, output_usd, cache_read_usd, cache_write_usd }`); `priced_tokens`, `unpriced_tokens`, `unpriced_share`; `previous` (`PricePrevious { from_ms, to_ms, total_usd, cache_savings_usd, change, buckets }`, each `PreviousBucket { cost_usd, cumulative_usd }`); `buckets` (`PriceBucket { start_ms, current, cost_usd, split, cache_savings_usd, list_usd, cumulative_usd, previous_usd, unpriced_tokens, agents, models, other_models_usd }`, `models` in `chart_models` order); `chart_models` (the five costliest priced models, `ChartModel { key, label, lead, shade }`: the lead agent and a 0–3 shade step, so the UI picks a colour without computing anything) and `other_models` (how many more, summed in `other_models_usd`); `agents` (`PriceAgent { agent, label, hidden, tokens, unpriced_tokens, cost_usd, cache_savings_usd, previous_usd, change, series, savings_series }`, `cost_usd` null when nothing it used is priced); `unpriced` (`UnpricedModel { key, model, reason, agents, tokens }`, largest first). Amounts are estimates in US dollars, shares and changes ratios; the UI only formats them. While off, or before a table exists, it reads nothing and returns an empty view. A worker thread (`yardmaster-prices`) checks every 30 min and downloads only while prices are on, the refresh setting is not Manual, and both the table and the last attempt are a day old. One download runs at a time (`Prices::fetch`); each start and end emits `prices://changed`. Costs live only in the returned view, never on disk. The Usage header's Prices button opens a consent sheet while off (source, what is sent: nothing) and, while on, the Prices page in place of Usage (`UsagePrices`, breadcrumb back) at Usage's range (24 h opens 7 days by hour, All opens 90 days): the estimate note and rates line, agent chips, three KPIs (this period, the period before, cache saved), bars split by agent, model, or token type with the period before as ticks and unpriced dots, a running total beside the cache savings band, a row per agent (clicking one shows only that agent), the unpriced models (never $0), and a footnote; Settings has the switch, the last update, the entry count, Update prices, and the last error.

The poller's cadence follows `Shared::is_watched()` (popover visible *or* main window open); notifications still key off the popover alone (`is_visible()`).

Updates (`updater` module, `tauri-plugin-updater` with native TLS and the system proxy): `update_status` returns `UpdateStatus { current, auto_check, install: "in_app" | "download", checking, installing, downloaded_bytes, total_bytes, available: Option<Available { version, date_ms, release_url }>, error, checked_ms }`; `check_for_update` asks now (a click: no notification); `install_update` downloads, verifies, installs, and restarts (`app.request_restart()`), only in `in_app` mode and only the version the last check found; `open_release_page {version}` opens the release page (a tag of at most 64 letters, digits, `.`, `-`, else `/latest`). The plugin reads `latest.json` from the newest published release (`plugins.updater.endpoints` in `tauri.conf.json`) and accepts a bundle only when its minisign signature matches `plugins.updater.pubkey` and names the version (`requireSignedVersion`); the plugin has no JavaScript permission, so only these commands reach it. `mode_for` picks `in_app` for a macOS `.app` (unless it runs translocated), the NSIS installer, and an AppImage, `download` (open the release page) for `.deb`, `.rpm`, MSI, and debug builds. A worker thread (`yardmaster-updates`, release builds only) checks 3 minutes after launch and then every 30 minutes whether `update_check` (on by default) is on and a day has passed since the last check (`due`); a background check that finds a version not announced before sends one notification. `data_dir()/updates/state.json` (0600, atomic) keeps the last check time and the last announced version, nothing else. A failed check keeps what the last one found and reports a short message; nothing retries. Every change emits `updates://changed`. Settings → General → Updates has the switch, Check now, Install and restart with progress, What's new, and a note on macOS that an unsigned update may ask again for folder access; the popover shows a banner for a new version until dismissed for that version.

Main window: one bundle, two windows. `main.tsx` renders `Dashboard` when the WebView's
window label is `dashboard`, else the popover `App`. The Dashboard owns the window's
single port subscription (`usePorts`) and session list (`useSessions`, on mount and
explicit refresh). Now shares the initial scan and refreshes token usage on focus,
once a minute while focused, and on Refresh. Usage scans leave the session list
unchanged so an open Reclaim preview keeps its inputs. Sidebar: Now (⌘1, the popover's
`PortsView` in `window` mode: no arrow, pin, quit, or blur-hide; ⌘, opens the window's
Settings tab; `PortsView` hands its two lists to `NowBoard`, which lays out the tiles
of `NOW_TILES` in the order and visibility of `now_tiles` / `now_tiles_hidden`:
agents from the poller, Usage & limits (today's tokens by hour and per agent from
`get_now_usage` over the window's scan, running sessions from `per_agent`, each agent's
closest window), free space and the biggest targets
from `space_overview` (`useSpace`, shared with the popover's Disk tab and the
sidebar's Reclaim readout), each leading to Usage or Reclaim; then sessions and ports in two columns
that scroll on their own from 1024 px, stacked below that; `NowCustomize` in the
header reorders and hides tiles (`OrderList`, shared with the popover) and sets
`popover_now` (on by default), which adds a Now tab (`NowPopover`) in front of the
popover's tabs: sections from `POPOVER_SECTIONS` in the order, visibility, and fold
state of `popover_sections` / `_hidden` / `_collapsed` (its own Customize menu, a
chevron per section); Usage & limits: today's tokens and hours from `useNowUsage`
(`get_now_usage`, the last reading kept during a refresh, the scan shared with Tokens),
then a row per agent with its tokens and the window nearest its limit, opened to every
window (open by default when `popover_limit_windows` is `all`), with or without the pace
line (`popover_pace`), filtered by `popover_limits_hidden` / `popover_windows_hidden`
(the section's gear). The section and tile ids are `usage` (the older `limits` and
`tokens` ids in a saved order read as `usage`, at the position of `limits`;
`now_limit_style` / `popover_limit_style` are kept for old configs and no longer used
on Now); the disk as one stacked bar
(used, safe to clean, free) from `space_overview`), Reclaim (⌘2, below), History (⌘3,
session list filtered by labels and, from 3 characters after a 300 ms pause, by what
was said; detail with the first prompt, id and resume command to copy, and Markdown
export), Usage (⌘4, period Today / 7 d / 30 d / All and agent filter; total and split,
limits per tool, bars, by agent, projects, models, largest sessions), Config (⌘5),
Hygiene (⌘6), Settings. The sidebar is a 48 px rail of icons that widens to 188 px over the
view while the pointer (or keyboard focus) is on it; its pin button or Settings →
Appearance → "Keep the sidebar open" (`sidebar_pinned`) keeps it open beside the view.
Readouts: shown ports, what Reclaim can clean safely (`useSpace`, reloaded on
`reclaim://changed`), session count, config warnings (a dot on the rail). Reclaim, History, Usage, Config, and Hygiene stay mounted
(hidden with `display: none`) once opened, so a running apply, clean-up, or scan and
its result survive a switch to another tab; History's keyboard shortcuts are off while
it is hidden. Now and Settings mount only while shown. The tray menu is described below; the popover
header has an open-window button.

Popover window: 400×520 logical by default (user-set 340–560 × 360–900, applied at startup and
on change), undecorated, transparent (`macOSPrivateApi` for the rounded popover),
always on top, hidden from the Dock and taskbar, hidden until the tray is clicked. Capabilities (shared by the popover and the main window): `core:default`, window hide/is-visible, clipboard write, and
`opener:allow-open-url` restricted to `http(s)://localhost`, `127.0.0.1`, `[::1]`.
Everything else (reveal folder, stop) is a Rust command, so the WebView never gets a
broad permission.

Frontend rules: strict TypeScript, no `any`; `src/types.ts` mirrors the serde shapes by
hand; `src/lib/ipc.ts` is the only file that talks to Tauri. In `pnpm dev` inside a
plain browser (no Tauri internals) it swaps in `src/lib/mock.ts`, a fixture backend, so
the UI can be developed and screenshotted without launching the tray app.

Rows carry `display.label`, `display.pinned`, `display.user_hidden` derived from the
config in `view::row`, so pinning or renaming is a config change followed by a full
re-derive; the frontend only sorts pinned rows first and renders. Two more labels are
computed in Rust so the UI stays dumb: `display.safety`, one plain sentence on whether
stopping the process is a good idea (category, owner session, age), and
`display.lan_url`, present only for sockets bound to all interfaces when the machine's
private IPv4 is known (read from the OS interface table via `sysinfo::Networks`; no
socket is opened). Commands added with the redesign: `quit_app`, `list_openers`,
`open_in`, `stop_all_dev` (shown, unprotected, same-user rows; graceful unless forced).
Events: `window://anchor` (arrow x under the tray icon) and `window://navigate` (tray
menu → Settings). The tray menu starts with one disabled line per tool from
`Shared::limits()` (`tray::limit_line`: `Codex: 5-hour 44% (resets 16:00) · Weekly 12%`,
or `Claude Code: no local data`), then Open · Open Window… · Rescan Now · "Waiting for you"
(one item per waiting session that can be focused, id `focus:<key>`, label cut to 40
characters, or a disabled "Nothing waiting for you") · Launch at Login (check item) ·
Settings… · Quit. The menu is rebuilt with `tray.set_menu` only when its content (limit
lines and waiting sessions, `MenuContent`) changes; a fresh Launch at Login item is created each time (a native item cannot
sit in two menus) and kept in `TrayState`. A `focus:` click runs
`commands::focus_by_key` on a helper thread. Appearance settings (theme, accent, opacity, text size and weight)
never reach Rust logic: `hooks/useAppearance.ts` writes them onto `<html>` and the
stylesheet does the rest. "What is this?" (context menu and detail panel) copies a
prompt or opens the configured assistant or search engine through `explain_open`, so
the WebView's opener capability stays limited to localhost URLs. Visual language:
`docs/design.md`. Keyboard: ↑/↓ select,
Enter expands, ⌘O opens, ⌘⇧C copies the port, ⌘P pins, ⌘, opens settings, Esc collapses,
clears the filter, then hides.

Dependencies (all Apache-2.0 OR MIT, Tauri working group): `tauri` (features
`tray-icon`, `image-png`, `macos-private-api`), `tauri-build`, `tauri-plugin-opener`,
`tauri-plugin-clipboard-manager`, `tauri-plugin-notification`,
`tauri-plugin-global-shortcut`, `tauri-plugin-autostart`; plus `base64` (app icons as
`data:` URLs) and `percent-encoding` (assistant and search URLs), both MIT OR Apache-2.0
and already in the tree through Tauri; `notify-rust` (MIT OR Apache-2.0, macOS and
Linux only; already in the tree through `tauri-plugin-notification`, same version and
features) shows the Reclaim notices that open the main window when clicked; `ab_glyph` (Apache-2.0, pure Rust; with
`ttf-parser`/`owned_ttf_parser`, MIT OR Apache-2.0) turns the bundled Geist Mono
(OFL-1.1) into coverage for the menu-bar item's text. All plugin calls happen on the Rust side, so the
WebView capability set did not grow. Note: macOS shows notifications
only from a bundled `.app` with a bundle identifier; in `tauri dev` they are silently
dropped.

### Interface language (`app/src/i18n`, `app/src/locales`)

The WebView's own text is translatable; Rust-made labels (`view`, `sessions`,
`space_view`, …), the tray menu, and notifications are still English. Strings live in
i18next JSON v4 files, one folder per language and one file per area
(`locales/<lang>/{common,shell,settings,now,ports,usage,reclaim,config,history,hygiene}.json`,
flat keys, `{{name}}` placeholders, `key_one` / `key_other` plural forms picked by
`Intl.PluralRules`). `i18n/index.ts` (no dependency) bundles every file, merges a language
over English (missing or empty strings fall back), and exposes `t`, `rich` (markup inside
a sentence), and `useT()`, which re-renders a component on a switch. Keys are typed from
the English files, so a missing key fails `tsc`. The setting is `AppSettings::language`
(`system` by default, else a BCP 47 tag; anything else is reset on load) and reaches the
DOM only through `useLanguage` in `hooks/useAppearance.ts`, which resolves `system`
against `navigator.languages`, follows `languagechange`, and sets `<html lang>`. The
picker offers languages at least 60 % translated. `i18n/locales.json` lists the languages;
`scripts/i18n.mjs` (`pnpm i18n:check` in CI, `pnpm i18n:sync`) keeps every language's
keys in English order, adds each language's own plural forms, rejects placeholders and
tags English does not have, and fails on an empty string in a `required` language (`en`,
`tr`). Contributor guide: `docs/translating.md`.

## Packaging and release

`.github/workflows/release.yml` runs on `v*` tags: CLI + MCP archives for five targets,
tray-app bundles for three OSes via `tauri-action` (macOS universal DMG, Windows MSI +
NSIS, Linux deb + AppImage), all attached to a draft GitHub Release together with
rendered Homebrew files from `packaging/homebrew/`. `scripts/bump-version.sh` keeps the
four version fields in sync. Apple signing/notarization is driven by repository secrets
and skipped when absent. With the updater key (`TAURI_SIGNING_PRIVATE_KEY`), the app
builds also sign updater bundles (`app/src-tauri/tauri.updater.conf.json`, CI only) and
the attach job writes `latest.json` from their signatures with
`packaging/updater-json.sh`; the app's `updater` module reads it. Details and the
pre-launch checklist: `docs/release.md`.

`app/src-tauri/Info.plist` sets `LSUIElement` so the bundled app never shows a Dock
icon; the runtime `ActivationPolicy::Accessory` covers `tauri dev`. It also carries the
purpose strings for macOS privacy prompts: Desktop, Documents, Downloads, File Provider
(iCloud Drive), removable and network volumes (project folders of running agents and
servers are read, never written, e.g. by project detection and the Config inventory),
and Apple Events (focus via `osascript`). The bundle is signed even without a Developer
ID: `signingIdentity: "-"` (ad-hoc) seals `Info.plist` and the resources with the
identifier `dev.yardmaster.app`, so macOS reads the purpose strings and can bind the
user's answer to the app; a binary carrying only the linker's ad-hoc signature has
neither. The hardened runtime is on, with `Entitlements.plist` granting only
`com.apple.security.automation.apple-events`. Blocking file checks on a project folder
run off the main thread (a privacy prompt blocks the caller until answered).

Measured on an Apple Silicon Mac, release build, 2026-09-26: tray app 7.7 MB on disk,
about 33 MB physical footprint and 0.4 % average CPU while hidden (10 s cadence before
backoff). An installed build checked on 2026-11-07 showed about 95 MB RSS and 0.3 % CPU
(after the dashboard, Usage, and agent views were added; the 33 MB figure predates them); CLI 1.3 MB, MCP server 2.4 MB, a full `list --json` scan in 0.36 s wall time.

## Website (`site/`)

https://getyardmaster.app is one Astro build. The landing page is a single React island
(`src/App.tsx`, sections in `src/sections/`, every string in `src/content.ts`, styles in
`src/styles/landing.css`; dark only, with the app's dark captures as its pictures). The
docs at `/docs/` are Starlight pages in `src/content/docs/docs/`: one page per feature
with App / CLI / MCP tabs, and the shared components `UiPath`, `Shot`, and `SafetyNote`
in `src/components/docs/`.
`reference/cli.mdx` and `reference/mcp.mdx` are generated by `site/scripts/gen-reference.mjs`
(`pnpm gen:reference`, with `YARDMASTER_BIN` and `YARDMASTER_MCP_BIN` pointing at built
binaries): it walks `--help` for every command and asks the MCP server for `tools/list`
(never `tools/call`); the hand-written part of the MCP page sits between
`hand-written:start` and `hand-written:end` markers and is kept. Screenshots in
`public/shots/` come from the real UI with fixture data (`scripts/shots.mjs`), never from
someone's machine. For search engines the build writes a sitemap, `public/robots.txt`
points at it, and every page carries a canonical URL, a description, link-preview tags,
and JSON-LD (`src/pages/index.astro` for the landing, `src/components/docs/Head.astro` for
the docs). Page dates ("Last updated", `dateModified`, the sitemap's `lastmod`) are the
newest commit of the page's file; `pnpm build` first runs `scripts/history.mjs`, which
fetches the missing history on a build host that cloned shallow, and
`astro.config.mjs` publishes no dates when the history is not complete. `.github/workflows/site-check.yml` builds the site and checks links on
pull requests; deployment is described in `docs/release.md`.
