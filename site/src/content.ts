// Every sentence on the landing page lives here, so a copy fix is one file. Inline
// `backticks` render as code (see `Rich` in components/ui.tsx). Facts come from
// README.md and the docs pages under src/content/docs/docs/; never claim beyond them.

export const GITHUB = "https://github.com/bartan34/yardmaster";

/**
 * The one switch for downloads. While false, the landing page and the install docs say
 * the first release is coming and show no Download button, no brew / npm / cargo
 * commands, and no Releases link. Set it to true when the first release is published
 * (the assets and package names below must exist by then).
 */
export const RELEASED = true;

/**
 * Whether the npm packages (`yardmaster`, `yardmaster-mcp`) are on npm. While false, the
 * landing page and the install docs leave out npm and npx. Set it to true once
 * `npm view yardmaster version` answers, and put npm back in `public/llms.txt`.
 */
export const NPM_PUBLISHED = false;

const LATEST = `${GITHUB}/releases/latest/download`;

/** Stable direct links to the latest release's assets (they exist once RELEASED is true). */
export const DOWNLOADS = {
  macos: { os: "macOS", label: "DMG, Apple Silicon and Intel", url: `${LATEST}/Yardmaster-macOS-universal.dmg` },
  windows: { os: "Windows", label: "Installer", url: `${LATEST}/Yardmaster-Windows-x64-setup.exe` },
  linuxAppImage: { os: "Linux", label: "AppImage, x86_64", url: `${LATEST}/Yardmaster-Linux-x86_64.AppImage` },
  linuxDeb: { os: "Linux", label: "deb, amd64", url: `${LATEST}/Yardmaster-Linux-amd64.deb` },
} as const;

export type DownloadOs = "macOS" | "Windows" | "Linux";

/** The file the primary Download button gets for each system. */
export const PRIMARY_DOWNLOAD: Record<DownloadOs, (typeof DOWNLOADS)[keyof typeof DOWNLOADS]> = {
  macOS: DOWNLOADS.macos,
  Windows: DOWNLOADS.windows,
  Linux: DOWNLOADS.linuxAppImage,
};

/** Shown instead of the install box and the Download button while RELEASED is false. */
export const COMING_SOON = {
  title: "First release coming soon.",
  body: "There is nothing to download yet. The install commands and downloads appear here when it is published.",
  cta: "Read the docs",
  closingNote: "The first release is not published yet.",
  closingLink: "See what Yardmaster will and will not do",
};

/** Footer line: Yardmaster is independent of the vendors it names. */
export const AFFILIATION =
  "Yardmaster is an independent project, not affiliated with or endorsed by Anthropic, OpenAI, Google, Cursor, or any other vendor named here. Product names and logos belong to their owners.";

export const LINKS = {
  docs: "/docs/",
  github: GITHUB,
  changelog: `${GITHUB}/blob/main/CHANGELOG.md`,
  releases: `${GITHUB}/releases`,
  install: "/docs/getting-started/install/",
  firstLaunch: "/docs/getting-started/install/#unsigned-builds",
  mcpDocs: "/docs/reference/mcp/",
  safety: "/docs/safety/",
  architecture: `${GITHUB}/blob/main/docs/architecture.md`,
  contributing: `${GITHUB}/blob/main/CONTRIBUTING.md`,
  goodFirstIssues: `${GITHUB}/labels/good%20first%20issue`,
  discussions: `${GITHUB}/discussions`,
  security: `${GITHUB}/security/policy`,
  license: `${GITHUB}/blob/main/LICENSE`,
  editThisPage: `${GITHUB}/edit/main/site/src/content.ts`,
  docsSource: `${GITHUB}/tree/main/site/src/content/docs/docs`,
} as const;

/* ---------- hero ---------- */

export const HERO = {
  status: "Open source · v0.1",
  title: "Mission control for the AI coding agents on your machine.",
  lede: "Yardmaster shows which AI coding agents are running, which one is waiting for you, and the ports, tokens, and disk each of them uses.",
  facts: ["MIT", "No telemetry", "No account", "Cleans into the Trash"],
  tour: {
    label: "A tour of the Yardmaster app in five steps, from real captures of the main window.",
    steps: [
      {
        id: "overview",
        short: "Overview",
        title: "Your agents at a glance",
        text: "Agents running, tokens today, free disk, and plan limits, read from the files each agent keeps.",
        alt: "The main window on Now: three agents running and one waiting for you, tokens today, free disk, and the limits for Claude Code, Gemini, and Codex.",
      },
      {
        id: "waiting",
        short: "Waiting",
        title: "Who is waiting for you",
        text: "One session needs an answer. Go to its terminal, or end it with its processes.",
        alt: "An agent session waiting for you, opened: its folder, worktree, terminal, process, and the Go to terminal and End session buttons.",
      },
      {
        id: "ports",
        short: "Ports",
        title: "Who owns each port",
        text: "Every listening port with its project, framework, branch, and the agent session that started it.",
        alt: "The Listening list: ports 1420, 3000, 5173, 5432, and 8000 with their project, framework, git branch, and owning agent.",
      },
      {
        id: "limits",
        short: "Limits",
        title: "Limits before you hit them",
        text: "Claude Code, Codex, and Gemini limits, with the pace to the next reset.",
        alt: "Claude Code limits: the 5-hour and weekly limits, a near-limit warning, and the pace to the reset.",
      },
      {
        id: "reclaim",
        short: "Reclaim",
        title: "Disk you can take back",
        text: "Caches, simulators, models, and what agents left, sized and sorted. Cleaning moves them to the Trash.",
        alt: "The Reclaim window: the disk split by what is safe to remove, free space, what is safe to clean, and what is in the Trash.",
      },
    ],
  },
};

/* ---------- install ---------- */

export type InstallId = "brew" | "npm" | "scoop" | "app" | "cargo" | "releases";

export interface InstallOption {
  id: InstallId;
  label: string;
  /** What Copy puts on the clipboard. Absent for Releases, which lists downloads. */
  command?: string;
  /** One line under the command: what it installs and where it runs. */
  note: string;
}

const ALL_INSTALL: InstallOption[] = [
  {
    id: "brew",
    label: "Homebrew",
    command: "brew install bartan34/tap/yardmaster",
    note: "The CLI and the MCP server, on macOS and Linux.",
  },
  {
    id: "npm",
    label: "npm",
    command: "npm install -g yardmaster",
    note: "The CLI and the MCP server with prebuilt binaries, on macOS, Windows, and Linux. MCP clients can also run `npx -y yardmaster-mcp`.",
  },
  {
    id: "scoop",
    label: "Scoop",
    command: "scoop install https://github.com/bartan34/yardmaster/releases/latest/download/yardmaster.json",
    note: "The CLI and the MCP server, on Windows.",
  },
  {
    id: "app",
    label: "App",
    command: "brew install --cask bartan34/tap/yardmaster-app",
    note: "The tray app for macOS. Windows and Linux builds are under Releases.",
  },
  {
    id: "cargo",
    label: "Cargo",
    command: "cargo install --git https://github.com/bartan34/yardmaster yardmaster-cli yardmaster-mcp",
    note: "The CLI and the MCP server built from source, on any platform with Rust.",
  },
  {
    id: "releases",
    label: "Releases",
    note: "Builds are not signed yet. On first launch, macOS asks you to allow the app under Privacy & Security, and Windows shows a SmartScreen warning.",
  },
];

export const INSTALL: InstallOption[] = ALL_INSTALL.filter((o) => NPM_PUBLISHED || o.id !== "npm");

/** The downloads listed under the Releases tab, per platform. */
export const RELEASE_ASSETS = [
  { os: "macOS", files: [DOWNLOADS.macos] },
  { os: "Windows", files: [DOWNLOADS.windows] },
  { os: "Linux", files: [DOWNLOADS.linuxAppImage, DOWNLOADS.linuxDeb] },
] as const;

/* ---------- works with ---------- */

export const WORKS_WITH = {
  title: "Reads the sessions of nine agents",
  body: "Copilot CLI, Aider, Windsurf, Zed, and other tools get their ports and processes attributed by name.",
};

/* ---------- do it yourself, or ask your agent ---------- */

/** One tool call in a sample conversation: the tool, its arguments, and what came back. */
export interface ToolCall {
  tool: string;
  args?: string;
  result: string;
}

/** A sample conversation with an agent connected to `yardmaster-mcp`. Projects, ports,
 * and numbers are made up; tool names, arguments, and result fields are real. */
export interface Chat {
  id: string;
  /** Short name for the picker. */
  topic: string;
  prompt: string;
  calls: ToolCall[];
  reply: string;
  /** The same job without an agent: where it is in the app, and the CLI command. */
  app: string;
  cli: string;
}

export const ASK = {
  title: "Do it yourself, or ask your agent.",
  lead: "Yardmaster ships an MCP server. The agent that left a server running or a key in a config file can look it up and fix it with you, using the same facts and the same rules as the app.",
  sample: "A sample conversation. Projects and numbers are made up; the tools and their fields are real.",
  chats: [
    {
      id: "port",
      topic: "A port is taken",
      prompt: "Port 3000 is taken. Who has it? Stop it if it's a leftover.",
      calls: [
        {
          tool: "whois",
          args: "port: 3000",
          result: "next dev · shop-web · branch main · Claude Code session ended 52 min ago · action: stop_then_retry",
        },
        { tool: "kill_port", args: "port: 3000", result: "terminated · SIGTERM · port free" },
      ],
      reply: "It was the Next.js dev server for shop-web, left running by a Claude Code session that ended an hour ago. I stopped it gracefully, and 3000 is free now.",
      app: "Now, Ports",
      cli: "yardmaster whois 3000",
    },
    {
      id: "leftovers",
      topic: "Clean up before finishing",
      prompt: "Before you finish, stop anything you left running.",
      calls: [
        { tool: "my_footprint", result: "1 server: vite on 5173 · 184 MB · started by this session" },
        { tool: "kill_port", args: "port: 5173", result: "terminated · SIGTERM · port free" },
      ],
      reply: "I had one server running, Vite on 5173. It's stopped, and nothing from this session is left.",
      app: "Now, Left behind",
      cli: "yardmaster sweep",
    },
    {
      id: "secrets",
      topic: "A key in a config file",
      prompt: "Check the agent config files for leaked keys before I commit.",
      calls: [
        {
          tool: "check_secrets",
          args: "scope: config",
          result: "1 high · GitHub token · key GITHUB_TOKEN · .mcp.json:7 · preview ghp_*** · fingerprint 3f9a1c",
        },
      ],
      reply: "One GitHub token, in .mcp.json on line 7 under GITHUB_TOKEN. I only saw a masked preview. Move it to an environment variable before you commit.",
      app: "Hygiene, Secrets",
      cli: "yardmaster hygiene",
    },
    {
      id: "limits",
      topic: "Plan limits",
      prompt: "How much of my Claude Code limit is left?",
      calls: [
        { tool: "get_limits", result: "Claude Code · 5-hour 62% used, resets 16:40 · weekly 38% used" },
      ],
      reply: "You've used 62% of the 5-hour window, which resets at 16:40, and 38% of the weekly limit.",
      app: "Usage, Limits",
      cli: "yardmaster limits",
    },
  ] satisfies Chat[],
  /** Labels under the conversation. */
  yourselfLabel: "Or do it yourself",
  connectTitle: "Connect it",
  connect: [
    { id: "claude", label: "Claude Code", command: "claude mcp add yardmaster -- yardmaster-mcp" },
    { id: "codex", label: "Codex", command: "codex mcp add yardmaster -- yardmaster-mcp" },
    { id: "all", label: "Every agent", command: "yardmaster mcp connect" },
    { id: "json", label: "Other clients", command: '{ "mcpServers": { "yardmaster": { "command": "yardmaster-mcp" } } }' },
  ],
  connectNotes: {
    claude: "Runs Claude Code's own `mcp add`.",
    codex: "Runs Codex's own `mcp add`.",
    all: "A dry run for every installed agent, through each agent's own `mcp add`. Add `--yes` to apply it.",
    json: "Add this to the client's MCP configuration.",
  } as Record<string, string>,
  noWrites: "The server has no write tools. It cannot change config, install skills, edit rules, or move files.",
};

/* ---------- features ---------- */

export interface Fact {
  term: string;
  text: string;
}

export interface AskLine {
  prompt: string;
  tools: string[];
  note?: string;
}

/** A capture from public/shots (`<shot>-dark.webp`, `<shot>-light.webp`). */
export interface Figure {
  shot: string;
  alt: string;
  caption: string;
}

export interface Feature {
  id: string;
  name: string;
  kbd: string;
  question: string;
  lead: string;
  facts: Fact[];
  ask: AskLine;
  docs: { href: string; label: string };
  figure: Figure;
}

export const FEATURES: Feature[] = [
  {
    id: "now",
    name: "Now",
    kbd: "⌘1",
    question: "Which agent is waiting for me?",
    lead: "Every agent session on the machine in one list, marked working, waiting for you, or idle. Each row shows what that session holds: its project and worktree, its processes and memory, the ports it opened. When a session ends, whatever it left running shows up as left behind.",
    facts: [
      {
        term: "Sessions",
        text: "Live for Claude Code, Codex, Gemini CLI, OpenCode, Pi, Qwen Code, Kimi Code, and `cursor-agent`.",
      },
      {
        term: "Ports",
        text: "Each listening port with its project, framework, git branch, and the session that started it.",
      },
      { term: "Stop", text: "A session, a port, or every leftover. Graceful first; force only when you ask." },
    ],
    ask: { prompt: "Something already listens on 5173. Is it our dev server or a leftover?", tools: ["whois"] },
    docs: { href: "/docs/features/now/", label: "Docs: Now and ports" },
    figure: {
      shot: "now",
      alt: "The Now window: three agents running, one waiting for you, tokens today by agent, free disk space with the biggest targets, and the Claude Code, Gemini, and Codex plan limits.",
      caption: "Now, in the main window. The tray popover shows the same list.",
    },
  },
  {
    id: "reclaim",
    name: "Reclaim",
    kbd: "⌘2",
    question: "What is filling my disk, and can I get it back?",
    lead: "Package caches, Xcode data, Android tooling, toolchains, editor caches, local models, build output in the folders agents worked in, and the transcripts and worktrees they leave behind. Each is measured and marked safe to remove, review first, or clean up elsewhere.",
    facts: [
      {
        term: "Trash",
        text: "Files Yardmaster removes go to the system Trash, so you can put them back. Simulators and the pnpm store are cleaned by their own tool, after a preview.",
      },
      {
        term: "Refusals",
        text: "Nothing moves while its app runs, a process works inside it, or it was written in the last 10 minutes.",
      },
      { term: "Growth", text: "Size history per target, a map of the disk, and auto clean, which is off until you choose targets." },
    ],
    ask: {
      prompt: "What is filling my disk, and what is safe to clear?",
      tools: ["disk_footprint"],
      note: "Read-only. Cleaning stays with you and is never available over MCP.",
    },
    docs: { href: "/docs/features/reclaim/", label: "Docs: Reclaim" },
    figure: {
      shot: "reclaim",
      alt: "The Reclaim view: dev data by group with sizes, the disk split into safe to remove, review first, and clean up elsewhere, and 30 days of growth.",
      caption: "Reclaim: what is safe to clear, and how fast it grows.",
    },
  },
  {
    id: "usage",
    name: "Tokens and limits",
    kbd: "⌘4",
    question: "How much is left before I hit the limit?",
    lead: "Tokens per day, agent, project, model, and session, counted from the files each agent writes. Plan limits sit above them, with the time each window resets. Prices are an opt-in estimate at API list price, worked out on your machine.",
    facts: [
      { term: "Tokens", text: "By day, agent, project, model, provider, or session, for today, 7 days, 30 days, or all." },
      {
        term: "Limits",
        text: "Claude Code, Codex, Cursor, and Gemini. Claude Code's are read with its own sign-in unless you choose Status line only; Cursor and Gemini stay off until you turn them on.",
      },
      { term: "Alerts", text: "A notification at 80 and 95 percent of a limit, with the percentage and nothing else." },
    ],
    ask: {
      prompt: "Which model used most of this repo's tokens this week?",
      tools: ["get_usage"],
    },
    docs: { href: "/docs/features/usage/", label: "Docs: Usage and limits" },
    figure: {
      shot: "usage",
      alt: "The Usage view: plan limits as rings for Claude Code, Gemini, and Codex, with the Claude Code weekly limit near its end and the time each window resets.",
      caption: "Plan limits for every agent, above the token counts.",
    },
  },
  {
    id: "hygiene",
    name: "Hygiene",
    kbd: "⌘6",
    question: "Did an agent leave a key lying around?",
    lead: "Agents paste tokens into transcripts and write them into config files. Hygiene finds them and tells you where they are without showing them: the kind, the key name, a fingerprint, and a masked preview.",
    facts: [
      { term: "Scan", text: "Transcripts, tool output, edit snapshots, and config files. The value never leaves the scanner." },
      { term: "Schedule", text: "An optional scheduled scan that notifies you with a count, never with credential text." },
      {
        term: "Audit",
        text: "Per session: commands, files written, and flags for deletes, force pushes, and pipes to a shell.",
      },
    ],
    ask: {
      prompt: "Did an agent leave a key in a transcript? Do not show me the value.",
      tools: ["check_secrets"],
      note: "The server returns the kind, the place, and a masked preview, never the value.",
    },
    docs: { href: "/docs/features/hygiene/", label: "Docs: Hygiene" },
    figure: {
      shot: "hygiene",
      alt: "The Hygiene Secrets tab: four credentials in ten places, the GitHub token opened to the three transcripts that hold it, every preview masked.",
      caption: "Hygiene, Secrets: where a key leaked, without the key.",
    },
  },
  {
    id: "config",
    name: "Config",
    kbd: "⌘5",
    question: "What does each agent actually load?",
    lead: "MCP servers, skills, rule files, hooks, and permissions, agent by agent. See where Claude Code and Codex disagree, and bring them in line without hand-editing anyone's config.",
    facts: [
      {
        term: "MCP",
        text: "Start a server once to check it and list its tools. Copy it to other agents through each agent's own `mcp add`, after a dry run.",
      },
      { term: "Skills", text: "Install from GitHub after a preview of every file, share by symlink, update with a diff." },
      { term: "Rules", text: "Drift between CLAUDE.md, AGENTS.md, and GEMINI.md, fixed after a diff and a backup." },
    ],
    ask: {
      prompt: "Codex is not following our AGENTS.md. Why?",
      tools: ["check_rules", "doctor"],
      note: "Agents can diagnose with `doctor`, `check_rules`, and `check_skills`. They report the fix; the change happens in the app or the CLI.",
    },
    docs: { href: "/docs/features/config/", label: "Docs: Config" },
    figure: {
      shot: "config",
      alt: "The Config Skills tab: six skills, each marked linked, shared, copy, differs, or missing for Claude Code, Codex, Cursor, and OpenCode.",
      caption: "Config, Skills: which agent loads which skill, and where copies drifted.",
    },
  },
  {
    id: "history",
    name: "History",
    kbd: "⌘3",
    question: "How did we fix this last month?",
    lead: "Every session from every agent in one list, newest first. Search what you asked and what came back, read the transcript, and pick up where you left off.",
    facts: [
      { term: "Search", text: "Full text across prompts and replies, with secrets masked in the snippets." },
      { term: "Export", text: "A session as Markdown, secrets masked unless you choose otherwise." },
      { term: "Resume", text: "The exact command to continue a session. Yardmaster shows it and does not run it." },
    ],
    ask: {
      prompt: "Find the session where we fixed the flaky checkout test.",
      tools: ["search_history"],
    },
    docs: { href: "/docs/features/history/", label: "Docs: History" },
    figure: {
      shot: "history",
      alt: "The History view: sessions from Claude Code, Codex, Gemini CLI, Qwen Code, and Pi, newest first, with project, branch, model, turns, tokens, and size.",
      caption: "History, across agents.",
    },
  },
];

/* ---------- interfaces ---------- */

export const INTERFACES = {
  title: "One core, three ways in.",
  lead: "The tray app, the CLI, and the MCP server sit on the same Rust core. They show the same facts and keep the same rules.",
  app: {
    bin: "Yardmaster.app",
    title: "The tray app",
    body: "A count in the menu bar, a popover for a glance, and a main window with a tab per feature. Notifications when an agent needs you, a server is left behind, or a limit passes 80 percent.",
    menubar: {
      label: "The tray popover as it opens from the macOS menu bar",
      icon: "Yardmaster in the menu bar: 3 agents running",
      clock: "10:42",
      hint: "Pick a tab here or in the popover.",
    },
    /** The popover's tabs, in its own order; each has a capture `pop-<id>`. */
    tabs: [
      { id: "now", name: "Now", note: "Agents, limits, tokens, and disk at a glance.", alt: "The tray popover on Now: three agents running and one waiting for you, the Claude Code, Gemini, and Codex limits, tokens today, and free disk." },
      { id: "limits", name: "Limits", note: "Every plan window with its pace and reset.", alt: "The tray popover on Limits: the Claude Code and Gemini windows with how much is used, the pace, and when each resets, then Cursor and Codex." },
      { id: "sessions", name: "Sessions", note: "Who is working, who is waiting for you.", alt: "The tray popover on Sessions: the session waiting for you at the top, then the working and idle ones with their folders." },
      { id: "ports", name: "Ports", note: "Servers with their project and branch.", alt: "The tray popover on Ports: listening servers with their project, framework, and port." },
      { id: "tokens", name: "Tokens", note: "Today, 7 or 30 days, by agent, project, or model.", alt: "The tray popover on Tokens: 29.0M tokens today, the input, output, and cache counts, and the split between Claude Code and Codex." },
      { id: "disk", name: "Disk", note: "Free space and what is safe to clean.", alt: "The tray popover on Disk: free space on the disk, what is safe to clean, and the largest places." },
    ] as const,
  },
  cli: {
    bin: "yardmaster",
    title: "The CLI",
    body: "Every command takes `--json`. Anything that changes files prints a dry run first and needs `--yes`.",
    sample: [
      ["yardmaster now", "live sessions"],
      ["yardmaster whois 3000", "who holds a port"],
      ["yardmaster usage --by project", ""],
      ["yardmaster reclaim", "read-only"],
      ["yardmaster hygiene", "masked"],
    ] as const,
  },
  mcp: {
    bin: "yardmaster-mcp",
    title: "The MCP server",
    body: "Sixteen tools that give your agents the same view. Pick one to see what it returns. None of them changes a file; `kill_port` is the one that stops a process.",
  },
};

export interface McpTool {
  name: string;
  /** One plain sentence: what an agent gets from it. */
  summary: string;
  /** Arguments, `name?` when optional. */
  args: string[];
  /** `kill_port` is the one tool that acts; every other one only reads. */
  acts?: boolean;
}

/** The server's tools, as `crates/mcp/src/` registers them (see docs/reference/mcp.mdx). */
export const MCP_TOOLS: McpTool[] = [
  { name: "list_ports", summary: "Every listening port with its process, project, framework, branch, and the agent session that started it.", args: ["include_hidden?", "include_udp?", "only_orphans?"] },
  { name: "whois", summary: "Everything known about one port, and a verdict for an agent that wants it: bind, reuse, stop a leftover, or use another port.", args: ["port"] },
  { name: "get_free_port", summary: "A free port, checked by binding it. With a folder, the same port for that folder every run.", args: ["from?", "to?", "stable_for?"] },
  { name: "wait_for_port", summary: "Waits until a port is listening, or free, after starting or stopping a server.", args: ["port", "timeout_ms?", "until_free?"] },
  { name: "kill_port", summary: "Stops what listens on a port: SIGTERM, a wait, a check. Refuses databases, editors, OS services, apps that are not dev servers, and servers another live agent session started.", args: ["port", "force?", "grace_ms?"], acts: true },
  { name: "my_footprint", summary: "What the calling session holds: processes, memory, ports, and what earlier sessions left in the same project.", args: [] },
  { name: "disk_footprint", summary: "What fills the disk, by group and target, each marked safe, review, or cleaned elsewhere. It never cleans.", args: ["group?", "top?"] },
  { name: "get_usage", summary: "Tokens per day, agent, project, and model, read from the files agents keep. No prices (those are in the app only).", args: ["days?", "agent?", "project?"] },
  { name: "get_limits", summary: "The last plan-limit readings: percent used per window and when each resets. Local files only.", args: [] },
  { name: "get_config", summary: "What each agent loads: MCP servers, skills, rule files, hooks, permissions, and findings.", args: ["what?", "project?"] },
  { name: "audit_session", summary: "What a session did: each tool call with risk flags, the commands it ran, the files it wrote.", args: ["session_id?", "risky_only?"] },
  { name: "doctor", summary: "One health summary of the agent setup, with a fix hint for each finding.", args: ["project?"] },
  { name: "check_secrets", summary: "Credentials in agent config files or one transcript: kind, key, fingerprint, masked preview. Never the value.", args: ["scope?", "session_id?", "since_last?"] },
  { name: "check_rules", summary: "Which agents read each rule file, and where CLAUDE.md and AGENTS.md have drifted, with a preview of the fix.", args: ["project?"] },
  { name: "check_skills", summary: "Broken links, stale copies, and invalid SKILL.md files, with the command that fixes each.", args: [] },
  { name: "search_history", summary: "Full-text search over earlier sessions' prompts and replies, with secrets masked in the snippets.", args: ["query", "agent?", "project?", "limit?"] },
];

/* ---------- safe by design ---------- */

export const SAFETY = {
  title: "Rules the code keeps, each in one place you can read.",
  lead: "A tool that can stop processes and move files should be easy to audit. These are the rules.",
  rules: [
    {
      title: "One way to stop a process",
      body: "Every stop goes through one engine. Protected processes such as databases and editors are refused, the target is checked again, then it gets SIGTERM, a wait, and a check. Force happens only when you ask. The MCP server also refuses servers another live agent session started.",
    },
    {
      title: "The Trash, not delete",
      body: "Files Yardmaster removes go to the system Trash, so you can put them back. Simulators and the pnpm store are cleaned by their own tool, after a preview. Live sessions, running apps, and anything written in the last 10 minutes stay where they are.",
    },
    {
      title: "Agents change through their own tools",
      body: "To change what an agent loads, Yardmaster runs that agent's own CLI, such as `claude mcp add`, after a dry run, then reads the result back. The one exception is Claude Code's status line setting, changed when you click Set up, with a backup and an exact undo.",
    },
    {
      title: "Secrets stay masked",
      body: "A credential appears as its kind, key name, fingerprint, and a masked preview. The value is never shown, logged, or stored.",
    },
    {
      title: "No telemetry, no account",
      body: "The app reads Claude Code's plan limits with Claude Code's own sign-in, unless you choose Status line only in Settings. Cursor and Gemini limits, Codex reset credits, GitHub skill search and install, checks of remote MCP servers, and the price list download stay off until you turn them on.",
    },
  ],
  linkSafety: "Safety and privacy, in full",
  linkArch: "Architecture notes",
};

/* ---------- open source ---------- */

export const OSS = {
  title: "MIT licensed. Built in the open.",
  lead: "The code, the docs, and this website live in one repository. Read how a feature works before you trust it, fix a sentence in the docs, or pick up an issue.",
  items: [
    {
      title: "Contribute",
      body: "Start with CONTRIBUTING.md. Small, focused pull requests are the easiest to review.",
      link: { href: LINKS.contributing, label: "CONTRIBUTING.md" },
    },
    {
      title: "Fix the docs",
      body: "Every docs page has an edit link. The site lives in `site/`, so a fix needs no Rust build.",
      link: { href: LINKS.docsSource, label: "The docs on GitHub" },
    },
    {
      title: "Report a vulnerability privately",
      body: "Use GitHub's private reporting, as the security policy describes. Please do not open a public issue.",
      link: { href: LINKS.security, label: "Security policy" },
    },
  ],
  wallTitle: "Contributors",
  /** Shown when the build could not read the contributor list from GitHub. */
  wallEmpty: "Everyone who lands a pull request shows up here.",
  wallMore: "All contributors on GitHub",
};

/** A contributor as the site build read it from GitHub (bots left out). */
export interface Contributor {
  login: string;
  avatar: string;
  href: string;
}

/* ---------- closing ---------- */

export const CLOSING = {
  title: "See what your agents are up to.",
  note: "Builds are not signed yet, so macOS and Windows warn on first launch.",
  noteLink: "How to open it",
};
