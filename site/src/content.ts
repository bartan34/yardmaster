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
  firstLaunch: "/docs/getting-started/install/#first-launch-on-macos",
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
  /** The headline: two lines, the last words set in the accent. */
  title: { first: "Mission control for the AI", second: "coding agents", accent: "on your machine." },
  lede: "See which agents are running, which one is waiting for you, and the ports, tokens, and disk each one holds.",
  /** The one command the hero shows; every other way to install is at the end of the page. */
  command: "brew install bartan34/tap/yardmaster",
  download: "Download the app",
  window: {
    shot: "now",
    alt: "The Yardmaster main window on Now: three agents running and one waiting for you, five listening ports, 184M tokens today, 71.2 GB free, and the Claude Code, Gemini, Cursor, and Codex plan limits above the session list.",
  },
  popover: {
    shot: "pop-now",
    alt: "The menu bar popover on Now: the same sessions, limits, tokens, and disk at a glance.",
  },
};

/* ---------- install ---------- */

export type InstallId = "brew" | "npm" | "app" | "scoop" | "cargo";

export interface InstallOption {
  id: InstallId;
  label: string;
  /** What Copy puts on the clipboard. */
  command: string;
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
    note: "The CLI and the MCP server with prebuilt binaries. MCP clients can also run `npx -y yardmaster-mcp`.",
  },
  {
    id: "app",
    label: "Cask (app)",
    command: "brew install --cask bartan34/tap/yardmaster-app",
    note: "The tray app for macOS. Its first launch needs the command below.",
  },
  {
    id: "scoop",
    label: "Scoop",
    command: "scoop install https://github.com/bartan34/yardmaster/releases/latest/download/yardmaster.json",
    note: "The CLI and the MCP server, on Windows.",
  },
  {
    id: "cargo",
    label: "Cargo",
    command: "cargo install --git https://github.com/bartan34/yardmaster yardmaster-cli yardmaster-mcp",
    note: "The CLI and the MCP server built from source, on any platform with Rust.",
  },
];

export const INSTALL: InstallOption[] = ALL_INSTALL.filter((o) => NPM_PUBLISHED || o.id !== "npm");

/** The download buttons at the end of the page, one per system. */
export const DOWNLOAD_BUTTONS: { os: DownloadOs; url: string; label: string }[] = [
  { os: "macOS", url: DOWNLOADS.macos.url, label: DOWNLOADS.macos.label },
  { os: "Windows", url: DOWNLOADS.windows.url, label: DOWNLOADS.windows.label },
  { os: "Linux", url: DOWNLOADS.linuxAppImage.url, label: DOWNLOADS.linuxAppImage.label },
];

/* ---------- works with ---------- */

export const WORKS_WITH = {
  title: "Reads the sessions of nine agents",
};

/* ---------- features ---------- */

/** One tab of the features block. `shot` is a capture in public/shots (`<shot>-dark.webp`);
 * the tab's number key is its place in the list. */
export interface Feature {
  id: string;
  name: string;
  question: string;
  lead: string;
  docs: { href: string; label: string };
  shot: string;
  alt: string;
}

export const FEATURES_TITLE = "Each tab answers one question.";

export const FEATURES: Feature[] = [
  {
    id: "now",
    name: "Now",
    question: "Which agent is waiting for me?",
    lead: "Every agent session on the machine in one list, marked working, waiting for you, or idle.",
    docs: { href: "/docs/features/now/", label: "Now and ports" },
    shot: "now-open",
    alt: "Now with a waiting Claude Code session opened: its folder, worktree, terminal, process, and port, with Go to terminal and End session.",
  },
  {
    id: "reclaim",
    name: "Reclaim",
    question: "What is filling my disk, and can I get it back?",
    lead: "Each place is measured and marked safe to remove, review first, or clean up elsewhere.",
    docs: { href: "/docs/features/reclaim/", label: "Reclaim" },
    shot: "reclaim",
    alt: "Reclaim: 138 GB of dev data by group, the disk split into safe to remove, review first, and clean up elsewhere, and suggestions that move caches to the Trash.",
  },
  {
    id: "history",
    name: "History",
    question: "How did we fix this last month?",
    lead: "Every session from every agent in one list. Search what you asked and what came back.",
    docs: { href: "/docs/features/history/", label: "History" },
    shot: "history",
    alt: "History: sessions from Claude Code, Codex, Gemini CLI, Qwen Code, and Pi by day, each with its project, branch, model, turns, tokens, and size.",
  },
  {
    id: "usage",
    name: "Usage",
    question: "How much is left before I hit the limit?",
    lead: "Tokens per day, agent, project, and model, with plan limits and the time each window resets.",
    docs: { href: "/docs/features/usage/", label: "Usage and limits" },
    shot: "usage",
    alt: "Usage: 228M tokens over seven days charted per agent, cache hit rate, output tokens, and the Claude Code 5-hour and weekly limits.",
  },
  {
    id: "config",
    name: "Config",
    question: "What does each agent actually load?",
    lead: "MCP servers, skills, rule files, hooks, and permissions, agent by agent.",
    docs: { href: "/docs/features/config/", label: "Config" },
    shot: "config",
    alt: "Config on Skills: six skills, each marked linked, shared, copy, differs, or missing for Claude Code, Codex, Cursor, and OpenCode.",
  },
  {
    id: "hygiene",
    name: "Hygiene",
    question: "Did an agent leave a key lying around?",
    lead: "Hygiene finds the keys agents left in transcripts and config files, and never shows the value.",
    docs: { href: "/docs/features/hygiene/", label: "Hygiene" },
    shot: "hygiene",
    alt: "Hygiene: four credentials in ten places, the GitHub token opened to the transcripts that hold it, every preview masked.",
  },
];

/* ---------- interfaces ---------- */

export const INTERFACES = {
  title: "One core, three ways in.",
  app: {
    bin: "Yardmaster.app",
    title: "The tray app",
    body: "A count in the menu bar, a popover for a glance, and a main window with a tab per feature.",
    /** Two captures of the popover, side by side. */
    popovers: [
      {
        shot: "pop-limits",
        alt: "The menu bar popover on Limits: each plan window with how much is used and when it resets.",
      },
      {
        shot: "pop-disk",
        alt: "The menu bar popover on Disk: free space, what is safe to clean, and the largest places.",
      },
    ],
  },
  cli: {
    bin: "yardmaster",
    title: "The CLI",
    body: "Every command takes `--json`. Anything that changes files prints a dry run first and needs `--yes`.",
    sample: [
      ["yardmaster now", "live sessions"],
      ["yardmaster whois 3000", "who holds a port"],
      ["yardmaster usage --by project", "tokens"],
      ["yardmaster reclaim", "read-only"],
    ] as const,
    link: { href: "/docs/reference/cli/", label: "CLI reference" },
  },
  mcp: {
    bin: "yardmaster-mcp",
    title: "The MCP server",
    body: "Seventeen tools that give your agents the same view. None of them changes a file; `kill_port` is the one that stops a process.",
    link: { href: "#agent", label: "See an agent use it" },
  },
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
}

export const ASK = {
  title: "Do it yourself, or ask your agent.",
  lead: "Yardmaster ships an MCP server. Your agent gets the same facts and the same rules as the app.",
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
          result: "next dev, shop-web, branch main, Claude Code session ended 52 min ago",
        },
        { tool: "kill_port", args: "port: 3000", result: "terminated, SIGTERM, port free" },
      ],
      reply: "It was the Next.js dev server for shop-web, left running by a Claude Code session that ended an hour ago. I stopped it gracefully, and 3000 is free now.",
    },
    {
      id: "leftovers",
      topic: "Clean up before finishing",
      prompt: "Before you finish, stop anything you left running.",
      calls: [
        { tool: "my_footprint", result: "1 server: vite on 5173, 184 MB, started by this session" },
        { tool: "kill_port", args: "port: 5173", result: "terminated, SIGTERM, port free" },
      ],
      reply: "I had one server running, Vite on 5173. It's stopped, and nothing from this session is left.",
    },
    {
      id: "secrets",
      topic: "A key in a config file",
      prompt: "Check the agent config files for leaked keys before I commit.",
      calls: [
        {
          tool: "check_secrets",
          args: "scope: config",
          result: "1 high, GitHub token, key GITHUB_TOKEN, .mcp.json:7, preview ghp_***",
        },
      ],
      reply: "One GitHub token, in .mcp.json on line 7 under GITHUB_TOKEN. I only saw a masked preview. Move it to an environment variable before you commit.",
    },
    {
      id: "limits",
      topic: "Plan limits",
      prompt: "How much of my Claude Code limit is left?",
      calls: [{ tool: "get_limits", result: "Claude Code: 5-hour 62% used, resets 16:40, weekly 38% used" }],
      reply: "You've used 62% of the 5-hour window, which resets at 16:40, and 38% of the weekly limit.",
    },
  ] satisfies Chat[],
  connect: [
    { id: "claude", label: "Claude Code", command: "claude mcp add yardmaster -- yardmaster-mcp" },
    { id: "codex", label: "Codex", command: "codex mcp add yardmaster -- yardmaster-mcp" },
    { id: "all", label: "Every agent", command: "yardmaster mcp connect --yes" },
  ],
  noWrites: "The server has no write tools. It cannot change config, install skills, edit rules, or move files.",
  reference: "MCP reference",
};

/* ---------- safe by design ---------- */

export const SAFETY = {
  title: "Rules the code keeps, each in one place you can read.",
  rules: [
    {
      title: "One way to stop a process",
      body: "Every stop goes through one engine: SIGTERM, a wait, a check. Databases and editors are refused, and force happens only when you ask.",
    },
    {
      title: "The Trash, not delete",
      body: "Files Yardmaster removes go to the system Trash, so you can put them back. Live sessions and running apps stay where they are.",
    },
    {
      title: "Agents change through their own tools",
      body: "To change what an agent loads, Yardmaster runs that agent's own CLI after a dry run, then reads the result back.",
    },
    {
      title: "Secrets stay masked",
      body: "A credential appears as its kind, key name, fingerprint, and a masked preview. The value is never shown, logged, or stored.",
    },
    {
      title: "No telemetry, no account",
      body: "The app reads Claude Code's plan limits with Claude Code's own sign-in, unless you choose Status line only in Settings, and looks for a new release on GitHub once a day, unless you turn that off; updates install only when you click. Every other network feature stays off until you turn it on or ask for it.",
    },
  ],
  /** A crop of the Hygiene capture beside the rules. */
  proof: {
    shot: "hygiene",
    alt: "A GitHub token found in two sessions, shown as ghp_*** beside its key name, never as the value.",
  },
  linkSafety: "Safety and privacy, in full",
};

/* ---------- open source ---------- */

export const OSS = {
  title: "MIT licensed. Built in the open.",
  lead: "The code, the docs, and this website live in one repository.",
  star: "Star on GitHub",
  links: [
    { href: LINKS.contributing, label: "How to contribute" },
    { href: LINKS.goodFirstIssues, label: "Good first issues" },
  ],
  /** Shown when the build could not read the contributor list from GitHub. */
  wallEmpty: "Everyone who lands a pull request shows up here.",
  wallMore: "All contributors",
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
  note: "First launch on macOS: the app is not signed by Apple yet, so macOS blocks it. With Yardmaster in Applications, paste this in Terminal.",
  windows: "On Windows, choose More info, then Run anyway.",
  noteLink: "More about the first launch",
};

/* ---------- first launch on macOS ---------- */

/** What a macOS download shows until the app is notarized: the DMG alone does not open. */
export const FIRST_LAUNCH = {
  title: "Your download has started",
  lede: "Yardmaster is not signed by Apple yet, so macOS blocks it until you run one command.",
  /** The quarantine mark comes off Yardmaster only, then the app opens. */
  command: "xattr -dr com.apple.quarantine /Applications/Yardmaster.app && open /Applications/Yardmaster.app",
  steps: [
    "Open the DMG and drag Yardmaster to Applications.",
    "Open Terminal (press ⌘ Space and type Terminal), paste this, and press Return.",
    "Yardmaster is now in the menu bar, at the top of the screen. Click its icon.",
  ],
  note: "The command removes the download mark from Yardmaster only.",
  noteLink: "Other ways to open it",
  close: "Close",
};
