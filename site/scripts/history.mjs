// The site's dates come from git: the "Last updated" line of a docs page, the
// article's `dateModified`, and `<lastmod>` in the sitemap. A host that clones only
// the newest commits (Cloudflare Pages, the CI checkout) would give every page the
// date of the last commit, so `pnpm build` runs this file first: on a build host it
// fetches the rest of the history (commits and folders, no file contents). When that
// fails the build goes on, and astro.config.mjs leaves the dates out instead of
// publishing wrong ones.
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";

const SITE_DIR = fileURLToPath(new URL("..", import.meta.url));

/** Runs git in site/; the trimmed output, or null when git is missing or fails. */
function git(args, timeout = 15_000) {
  const run = spawnSync("git", args, {
    cwd: SITE_DIR,
    encoding: "utf8",
    timeout,
    maxBuffer: 32 * 1024 * 1024,
    stdio: ["ignore", "pipe", "ignore"],
  });
  return run.status === 0 ? run.stdout.trim() : null;
}

const shallow = () => git(["rev-parse", "--is-shallow-repository"]);

/** True when every commit is here, so a file's newest commit is its real one. */
export function hasFullHistory() {
  return shallow() === "false";
}

/**
 * The newest commit time (ms) of every file under site/, keyed by its path from
 * site/ (`src/content.ts`). Empty when git cannot say.
 */
export function lastCommitDates() {
  const dates = new Map();
  const log = git(["log", "--format=t:%ct", "--name-only", "-z", "--relative", "--", "."]);
  if (log === null) return dates;
  let time = 0;
  for (const raw of log.split("\0")) {
    const entry = raw.replace(/^\n+/, "");
    if (entry === "") continue;
    const stamp = /^t:(\d+)$/.exec(entry);
    if (stamp) {
      time = Number(stamp[1]) * 1000;
      continue;
    }
    if (time > (dates.get(entry) ?? 0)) dates.set(entry, time);
  }
  return dates;
}

/**
 * Fetches the missing history of a shallow clone. Only on a build host (`CI` is
 * set there), never on a contributor's machine. Never throws.
 */
export function fetchHistory() {
  const state = shallow();
  if (state === null) return "no git history here: pages get no dates";
  if (state === "false") return "full git history";
  if (!process.env.CI) return "shallow clone: pages get no dates (run `git fetch --unshallow`)";
  // Commits and folders are enough for dates; a host that cannot filter gets everything.
  for (const filter of [["--filter=blob:none"], []]) {
    git(["fetch", "--unshallow", "--quiet", ...filter], 180_000);
    if (hasFullHistory()) return "shallow clone: fetched the rest of the history";
  }
  return "shallow clone and the history could not be fetched: pages get no dates";
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  console.log(`[history] ${fetchHistory()}`);
}
