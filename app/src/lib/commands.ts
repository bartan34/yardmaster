import { SOURCE_LOCALE, language, t, withLanguage } from "../i18n";
import { keys } from "./keys";
import type { DashboardTab } from "../types";

/** The popover's tabs (kept here so the command list and `App.tsx` agree on the names). */
export type PopoverTab = "now" | "limits" | "sessions" | "ports" | "tokens" | "disk";

/** What a palette command can do. Each member maps to an existing action; none stops a process. */
export interface CommandContext {
  /** Switch the popover to a tab. */
  goTab: (tab: PopoverTab) => void;
  /** Open (or focus) the main window on a tab. */
  openWindow: (tab: DashboardTab) => void;
  /** Read ports, sessions, and limits again. */
  refresh: () => void;
  /** Measure the dev disk again (Reclaim's `rescan`), then open Reclaim. */
  measureDisk: () => void;
  /** Show the Ports tab filtered to a port number (stopping stays with the row's own actions). */
  findPort: (port: number) => void;
  /** Open the popover's Settings. */
  openSettings: () => void;
}

export interface Command {
  id: string;
  title: string;
  /** Right-hand hint: where it goes. */
  hint: string;
  /** Extra words that find it. */
  keywords: string[];
  run: (ctx: CommandContext) => void;
}

/** What each static command runs; its words come from `shell.palette.<id>.*`. */
const RUN: { id: CommandId; hint: () => string; run: (c: CommandContext) => void }[] = [
  { id: "now", hint: () => t("shell.palette.hintPopover"), run: (c) => c.goTab("now") },
  { id: "ports", hint: () => t("shell.palette.hintPopover"), run: (c) => c.goTab("ports") },
  { id: "sessions", hint: () => t("shell.palette.hintPopover"), run: (c) => c.goTab("sessions") },
  { id: "limits", hint: () => t("shell.palette.hintPopover"), run: (c) => c.goTab("limits") },
  { id: "tokens", hint: () => t("shell.palette.hintPopover"), run: (c) => c.goTab("tokens") },
  { id: "disk", hint: () => t("shell.palette.hintPopover"), run: (c) => c.goTab("disk") },
  { id: "measure", hint: () => t("shell.nav.reclaim"), run: (c) => c.measureDisk() },
  { id: "reclaim", hint: () => t("shell.palette.hintWindow"), run: (c) => c.openWindow("reclaim") },
  { id: "history", hint: () => t("shell.palette.hintWindow"), run: (c) => c.openWindow("history") },
  { id: "usage", hint: () => t("shell.palette.hintWindow"), run: (c) => c.openWindow("usage") },
  { id: "config", hint: () => t("shell.palette.hintWindow"), run: (c) => c.openWindow("config") },
  { id: "hygiene", hint: () => t("shell.palette.hintWindow"), run: (c) => c.openWindow("hygiene") },
  { id: "window", hint: () => t("shell.palette.hintWindow"), run: (c) => c.openWindow("now") },
  { id: "refresh", hint: () => keys("⌘R"), run: (c) => c.refresh() },
  { id: "settings", hint: () => keys("⌘,"), run: (c) => c.openSettings() },
];

type CommandId =
  | "now"
  | "ports"
  | "sessions"
  | "limits"
  | "tokens"
  | "disk"
  | "measure"
  | "reclaim"
  | "history"
  | "usage"
  | "config"
  | "hygiene"
  | "window"
  | "refresh"
  | "settings";

/** The comma-separated words that also find a command, as `shell.palette.<id>.keywords` lists them. */
function keywordsOf(id: CommandId): string[] {
  // English words always find a command too: people type them in any language.
  const own = t(`shell.palette.${id}.keywords`);
  const english = language() === SOURCE_LOCALE ? "" : withLanguage(SOURCE_LOCALE, () => `${t(`shell.palette.${id}.title`)},${t(`shell.palette.${id}.keywords`)}`);
  return `${own},${english}`.split(",").map((k) => k.trim()).filter(Boolean);
}

/**
 * Every static command, in the current language. A function, not a constant: the titles
 * must follow the language, so call it while rendering.
 */
export function commands(): Command[] {
  return RUN.map((r) => ({
    id: r.id,
    title: t(`shell.palette.${r.id}.title`),
    hint: r.hint(),
    keywords: keywordsOf(r.id),
    run: r.run,
  }));
}

/** `port 3000`, `kill 3000`, `:3000`, or a bare 2 to 5 digit number. */
const PORT_QUERY = /^(?:(?:kill|stop|port|free|who|whois|find|open)\s+|:)?(\d{2,5})$/i;

/**
 * Case-insensitive score of a command for a query: a title that starts with a word
 * ranks first, then a title word that starts with it, then any substring of the title,
 * then a keyword. Every query word must match somewhere; 0 means no match.
 */
export function score(command: Command, query: string): number {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return 1;
  const title = command.title.toLowerCase();
  const titleWords = title.split(/\s+/);
  const keys = command.keywords.map((k) => k.toLowerCase());
  let total = 0;
  for (const w of words) {
    let s: number;
    if (title.startsWith(w)) s = 100;
    else if (titleWords.some((tw) => tw.startsWith(w))) s = 60;
    else if (title.includes(w)) s = 40;
    else if (keys.some((k) => k.split(/\s+/).some((kw) => kw.startsWith(w)))) s = 25;
    else if (keys.some((k) => k.includes(w))) s = 10;
    else return 0;
    total += s;
  }
  return total;
}

const RECENT_KEY = "yardmaster.palette.recent";

/** Ids of the last commands run, newest first. */
export function recentCommands(): string[] {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string").slice(0, 5) : [];
  } catch {
    return [];
  }
}

/** Remember a command as the most recent. */
export function rememberCommand(id: string): void {
  try {
    const next = [id, ...recentCommands().filter((x) => x !== id)].slice(0, 5);
    localStorage.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    // Storage unavailable: recents are a convenience.
  }
}

/**
 * The commands to list for a query. Empty input: the recent ones, then the rest in the
 * order above. A port number (`kill 3000`, `port 3000`, `3000`) adds "Find who owns port
 * N" first; it only filters the Ports tab, so stopping stays with the row's own actions.
 */
export function commandsFor(query: string, recent: string[]): Command[] {
  const q = query.trim();
  const out: Command[] = [];
  const port = PORT_QUERY.exec(q)?.[1];
  if (port && Number(port) >= 1 && Number(port) <= 65535) {
    const n = Number(port);
    out.push({
      id: `find-port-${n}`,
      title: t("shell.palette.findPort", { port: n }),
      hint: t("shell.tabs.ports"),
      keywords: [],
      run: (c) => c.findPort(n),
    });
  }
  const all = commands();
  if (!q) {
    const byId = new Map(all.map((c) => [c.id, c]));
    const first = recent.flatMap((id) => byId.get(id) ?? []);
    return [...out, ...first, ...all.filter((c) => !first.includes(c))];
  }
  const ranked = all.map((c, i) => ({ c, s: score(c, q), i }))
    .filter((x) => x.s > 0)
    .sort((a, b) => b.s - a.s || a.i - b.i)
    .map((x) => x.c);
  return [...out, ...ranked];
}
