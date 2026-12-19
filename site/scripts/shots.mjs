// Captures the real app UI (app `pnpm dev` with fixture data on :1420) with headless
// Chrome over the DevTools protocol: the docs figures in dark and light, the landing
// figures in dark. Run `pnpm --dir ../app dev`
// first, then `pnpm shots` (everything), `pnpm shots landing`, `pnpm shots docs`, or
// `pnpm shots docs now-ports reclaim-trash` (some shots by name). Node 22+.
//
// Landing figures go to public/shots/<name>-dark.webp, docs figures to
// public/shots/docs/<name>-<scheme>.webp. The picture for link previews
// (og-dark.png) is not the app but a page of its own, og-card.html. A shot's `steps`
// run in the page in order after it settles; each is an expression over the helpers
// in shot-steps.js, e.g. `click("Risks")`, `scrollTo("Agents")`,
// `type("input", "rate limiter")`.
import { spawn } from "node:child_process";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { setTimeout as sleep } from "node:timers/promises";

const CHROME =
  process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const APP = process.env.APP_URL ?? "http://localhost:1420";
const HELPERS = await readFile(new URL("./shot-steps.js", import.meta.url), "utf8");
const PORT = 9333;

const WIN = { width: 1120, height: 720 };
const POP = { url: "/", width: 400, height: 600 };
// The landing shows the popover tall enough that no tab scrolls (Limits is the longest).
const POP_TALL = { ...POP, height: 780 };
const tab = (name) => ({ url: `/?window=dashboard&tab=${name}`, ...WIN });
const SCAN = ["click('Scan now')", "sleep(1800)"];
// Scrolls every scroll area back to the top (a sheet that opened mid-page).
const TOP = "document.querySelectorAll('*').forEach((el) => { el.scrollTop = 0; })";
const SKILL_FIELD = "input[placeholder^='owner/repo']";
// Reclaim's own list of groups and targets: the overview names the same targets again
// (suggestions, the map, the ledger), so a target is clicked inside this list.
const RECLAIM_LIST = "nav[aria-label=\"Reclaim\"]";
const inList = (name) => `click('${name}', 0, '${RECLAIM_LIST}')`;

// The landing page is dark only, so its figures are captured in dark only.
const DARK = { schemes: ["dark"] };
const LANDING = [
  // The tray popover: the hero (Now) and the tray tile (Limits, Disk).
  { name: "pop-now", ...POP_TALL, ...DARK },
  { name: "pop-limits", ...POP_TALL, ...DARK, steps: ["click('Limits')"] },
  { name: "pop-disk", ...POP_TALL, ...DARK, steps: ["click('Disk')"] },
  // The main window: the hero (Now) and one capture per feature tab.
  { name: "now", ...tab("now"), ...DARK },
  { name: "now-open", ...tab("now"), ...DARK, steps: ["scrollTo('Agents')", "click('Add a health check endpoint')", "blur()"] },
  { name: "reclaim", ...tab("reclaim"), ...DARK },
  { name: "history", ...tab("history"), ...DARK },
  { name: "usage", ...tab("usage"), ...DARK },
  // The Safety section also shows a piece of `hygiene` (the finding with its masked
  // value): `.crop` in styles/landing.css places it in percentages of this capture,
  // so check it after a recapture.
  { name: "hygiene", ...tab("hygiene"), ...DARK, steps: [...SCAN, "click('GitHub token')", "blur()"] },
  { name: "config", ...tab("config"), ...DARK, steps: ["click('Skills')"] },
  // Link previews (og:image): og-card.html, the headline beside the `now` capture
  // above (so it comes after it), as a PNG at the size social sites crop to.
  { name: "og", page: new URL("./og-card.html", import.meta.url).href, width: 1200, height: 630, scale: 1, format: "png", ...DARK },
];

const DOCS = [
  // Now
  { name: "now", ...tab("now") },
  { name: "now-agents", ...tab("now"), steps: ["scrollTo('Agents')"] },
  { name: "now-session", ...tab("now"), steps: ["scrollTo('Agents')", "click('Add a health check endpoint')"] },
  { name: "now-terminal", ...tab("now"), steps: ["scrollTo('Agents')", "click('Add a health check endpoint')", "click('Go to terminal')", "blur()"] },
  { name: "now-end", ...tab("now"), steps: ["scrollTo('Agents')", "click('Add a health check endpoint')", "click('End session')", "blur()"] },
  { name: "now-leftovers", ...tab("now"), steps: ["scrollTo('Left behind')"] },
  { name: "now-ports", ...tab("now"), steps: ["scrollTo('Ports')"] },
  { name: "now-stop", ...tab("now"), steps: ["click('storefront/web')", "click('Stop', 0, 'main')", "scrollTo('5173', 0, 8)", "blur()"] },
  { name: "now-protected", ...tab("now"), steps: ["click('postgres')", "scrollTo('5432', 0, 8)", "blur()"] },
  { name: "now-menu", ...tab("now"), steps: ["rightClick('storefront/web')"] },
  // Reclaim
  { name: "reclaim-overview", ...tab("reclaim") },
  { name: "reclaim-target", ...tab("reclaim"), steps: [inList("npm cache")] },
  { name: "reclaim-quick", ...tab("reclaim"), steps: ["click('Quick clean')", "sleep(800)", TOP] },
  { name: "reclaim-chosen", ...tab("reclaim"), steps: [inList("Android virtual devices"), "css('main [role=checkbox]', 0)", "css('main [role=checkbox]', 1)", "blur()"] },
  { name: "reclaim-elsewhere", ...tab("reclaim"), steps: [inList("Docker virtual disk")] },
  { name: "reclaim-simulator", ...tab("reclaim"), steps: [inList("Simulator devices"), "click('Run…')", "sleep(800)", "blur()"] },
  { name: "reclaim-idle", ...tab("reclaim"), steps: [inList("Idle projects")] },
  {
    name: "reclaim-downloads",
    ...tab("settings"),
    steps: [
      "css('[aria-label=\"Old installers in Downloads\"]')",
      "click('Reclaim', 0, 'aside')",
      // The overview on screen was measured before the setting changed.
      "css('[aria-label=\"Measure again\"]')",
      "sleep(1500)",
      inList("Old installers and archives"),
      "css('main [role=checkbox]', 1)",
      "blur()",
    ],
  },
  { name: "reclaim-agents", ...tab("reclaim"), steps: ["click('AI agent data')", "sleep(800)"] },
  { name: "reclaim-trash", ...tab("reclaim"), steps: ["click('Moved to the Trash')"] },
  { name: "reclaim-growth", ...tab("reclaim"), steps: ["scrollTo('Growth')"] },
  { name: "settings-reclaim", ...tab("settings"), steps: ["scrollTo('Reclaim')"] },
  // History
  { name: "history-sessions", ...tab("history"), steps: ["click('Add a health check endpoint')", "blur()"] },
  { name: "history-search", ...tab("history"), steps: ["type(\"input[placeholder^='Search']\", 'rate limiter')", "sleep(800)", "blur()"] },
  { name: "history-prompts", ...tab("history"), steps: ["click('Prompts')", "sleep(800)"] },
  { name: "history-commands", ...tab("history"), steps: ["click('Commands')", "click('Risky only')", "sleep(600)", "blur()"] },
  // Usage
  { name: "usage-tokens", ...tab("usage"), steps: ["click('7 d')", "blur()"] },
  { name: "usage-limits", ...tab("usage"), steps: ["scrollTo('Limits', 0, 36)"] },
  { name: "popover-limits", ...POP, steps: ["click('Limits')"] },
  { name: "popover-sessions", ...POP, steps: ["click('Sessions')"] },
  // Config
  { name: "config-overview", ...tab("config") },
  { name: "config-budget", ...tab("config"), steps: ["click('Budget')", "sleep(800)", "click('Claude Code ~5.2k')", "blur()"] },
  { name: "config-mcp", ...tab("config"), steps: ["click('MCP')", "sleep(600)"] },
  { name: "config-mcp-check", ...tab("config"), steps: ["click('MCP')", "sleep(600)", "click('Check', 1)", "sleep(2500)", "click('github')", "sleep(600)", "blur()"] },
  { name: "config-mcp-copy", ...tab("config"), steps: ["click('MCP')", "sleep(600)", "click('Add to Codex, Cursor…')", "sleep(1000)", "blur()"] },
  { name: "config-mcp-self", ...tab("config"), steps: ["click('Connect')", "sleep(600)"] },
  { name: "config-rules", ...tab("config"), steps: ["click('Rules')"] },
  { name: "config-rules-drift", ...tab("config"), steps: ["click('Rules')", "click('Fix drift…')", "sleep(1200)", "blur()"] },
  { name: "config-rules-edit", ...tab("config"), steps: ["click('Rules')", "click('Edit…', 1)", "sleep(800)", "blur()"] },
  { name: "config-rules-backups", ...tab("config"), steps: ["click('Rules')", "click('Backups', 1)", "sleep(600)", "blur()"] },
  { name: "config-skills", ...tab("config"), steps: ["click('Skills')"] },
  { name: "config-skill", ...tab("config"), steps: ["click('Skills')", "click('frontend-design')", "sleep(800)"] },
  { name: "config-skills-link", ...tab("config"), steps: ["click('Skills')", "click('Link missing everywhere…')", "sleep(1000)", "blur()"] },
  { name: "config-skills-search", ...tab("config"), steps: ["click('Skills')", `type("${SKILL_FIELD}", 'agent skills')`, "sleep(1000)"] },
  { name: "config-skills-install", ...tab("config"), steps: ["click('Skills')", `type("${SKILL_FIELD}", 'anthropics/skills/pdf')`, "click('Preview')", "sleep(1600)", "blur()"] },
  { name: "config-skills-update", ...tab("config"), steps: ["click('Skills')", "click('Check for updates')", "sleep(2000)", "click('Update…')", "sleep(1400)", "blur()"] },
  // Hygiene
  { name: "hygiene-secrets", ...tab("hygiene"), steps: [...SCAN] },
  { name: "hygiene-finding", ...tab("hygiene"), steps: [...SCAN, "click('GitHub token')", "blur()"] },
  { name: "hygiene-archive", ...tab("hygiene"), steps: [...SCAN, "click('Move all 2 chats with findings to the Trash')", "sleep(800)", "blur()"] },
  { name: "hygiene-risks", ...tab("hygiene"), steps: ["scrollTo('Risky actions')", "sleep(600)"] },
  { name: "hygiene-audit", ...tab("hygiene"), steps: ["scrollTo('Session audit')", "click('Pick a session')", "sleep(800)", "click('Add a health check endpoint')", "sleep(1000)", "scrollTo('Session audit')", "blur()"] },
  { name: "settings-hygiene", ...tab("settings"), steps: ["click('Notifications')", "scrollTo('Hygiene')"] },
  { name: "settings-appearance", ...tab("settings"), steps: ["click('Appearance')"] },
];

const [set = "all", ...only] = process.argv.slice(2);
// `pnpm shots readme` captures both themes, with room for all popover controls.
const OUT = new URL(set === "readme" ? "../../docs/images/" : "../public/shots/", import.meta.url);
const README = [
  { name: "now", ...tab("now"), height: 768, steps: ["click('Add a health check endpoint')", "blur()"] },
  { name: "pop-now", ...POP, width: 424, height: 840 },
  { name: "pop-disk", ...POP, width: 424, height: 840, steps: ["click('Disk')"] },
  ...["reclaim", "history", "usage"].map((name) => ({ name, ...tab(name) })),
  { name: "config", ...tab("config"), height: 800, steps: ["click('Skills')"] },
  { name: "hygiene", ...tab("hygiene"), steps: SCAN },
];
const jobs = [
  ...(set === "readme" ? README.map((s) => ({ ...s, format: "webp", dir: "" })) : []),
  ...(set === "all" || set === "landing" ? LANDING.map((s) => ({ format: "webp", ...s, dir: "" })) : []),
  ...(set === "all" || set === "docs" ? DOCS.map((s) => ({ ...s, dir: "docs/", format: "webp" })) : []),
].filter((s) => only.length === 0 || only.includes(s.name));
if (jobs.length === 0) throw new Error(`no shots match: ${process.argv.slice(2).join(" ")}`);

const chrome = spawn(
  CHROME,
  [
    "--headless=new",
    "--disable-gpu",
    "--hide-scrollbars",
    `--remote-debugging-port=${PORT}`,
    `--user-data-dir=/tmp/yardmaster-shots-${process.pid}`,
    "about:blank",
  ],
  { stdio: "ignore" },
);

async function waitForChrome() {
  for (let i = 0; i < 50; i++) {
    try {
      const res = await fetch(`http://127.0.0.1:${PORT}/json/version`);
      if (res.ok) return res.json();
    } catch {
      /* not up yet */
    }
    await sleep(100);
  }
  throw new Error("Chrome did not expose the DevTools port");
}

class Cdp {
  constructor(ws) {
    this.ws = ws;
    this.id = 0;
    this.pending = new Map();
    ws.addEventListener("message", (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        msg.error ? reject(new Error(msg.error.message)) : resolve(msg.result);
      }
    });
  }
  static async connect(url) {
    const ws = new WebSocket(url);
    await new Promise((resolve, reject) => {
      ws.addEventListener("open", resolve, { once: true });
      ws.addEventListener("error", reject, { once: true });
    });
    return new Cdp(ws);
  }
  send(method, params = {}) {
    const id = ++this.id;
    this.ws.send(JSON.stringify({ id, method, params }));
    return new Promise((resolve, reject) => this.pending.set(id, { resolve, reject }));
  }
}

/** Runs one step expression in the page, with the shot-steps.js helpers in scope. */
async function step(cdp, expression) {
  const { exceptionDetails } = await cdp.send("Runtime.evaluate", {
    expression: `(async () => {
      const { find, click, css, rightClick, type, scrollTo, scrollBy, blur, sleep } = window.__shot;
      await (${expression});
    })()`,
    awaitPromise: true,
  });
  if (exceptionDetails) {
    throw new Error(`${expression}: ${exceptionDetails.exception?.description ?? exceptionDetails.text}`);
  }
}

async function capture(shot, scheme) {
  const target = await fetch(`http://127.0.0.1:${PORT}/json/new?about:blank`, {
    method: "PUT",
  }).then((r) => r.json());
  const cdp = await Cdp.connect(target.webSocketDebuggerUrl);
  try {
    await cdp.send("Page.enable");
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: shot.width,
      height: shot.height,
      deviceScaleFactor: shot.scale ?? 2,
      mobile: false,
    });
    await cdp.send("Emulation.setEmulatedMedia", {
      features: [{ name: "prefers-color-scheme", value: scheme }],
    });
    await cdp.send("Page.navigate", { url: shot.page ?? APP + shot.url });
    await sleep(2500); // first scan + skeleton settle in the mock backend
    await cdp.send("Runtime.evaluate", { expression: HELPERS });
    for (const expression of shot.steps ?? []) await step(cdp, expression);
    await sleep(500);
    const { data } = await cdp.send("Page.captureScreenshot", {
      format: shot.format,
      ...(shot.format === "webp" ? { quality: 88 } : {}),
    });
    const file = new URL(`${shot.dir}${shot.name}-${scheme}.${shot.format}`, OUT);
    await writeFile(file, Buffer.from(data, "base64"));
    console.log(`wrote ${shot.dir}${shot.name}-${scheme}.${shot.format}`);
  } finally {
    cdp.ws.close();
    await fetch(`http://127.0.0.1:${PORT}/json/close/${target.id}`);
  }
}

const failed = [];
try {
  await mkdir(set === "readme" ? OUT : new URL("docs/", OUT), { recursive: true });
  await waitForChrome();
  for (const shot of jobs) {
    for (const scheme of shot.schemes ?? ["dark", "light"]) {
      try {
        await capture(shot, scheme);
      } catch (err) {
        failed.push(`${shot.name}-${scheme}: ${err.message}`);
        console.error(`FAILED ${shot.name}-${scheme}: ${err.message}`);
      }
    }
  }
} finally {
  chrome.kill();
}
if (failed.length) {
  console.error(`\n${failed.length} failed:\n${failed.join("\n")}`);
  process.exitCode = 1;
}
