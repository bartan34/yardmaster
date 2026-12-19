import type { ReactNode } from "react";
import { language, t } from "../i18n";
import type {
  SpotlightChangeHour,
  SpotlightForbidden,
  SpotlightGroup,
  SpotlightListError,
  SpotlightStatus,
  SpotlightStepError,
} from "../types";
import { Icon } from "./icons";

/** Groups in the order the page lists them (the order of `SpotlightGroup`). */
export const GROUP_ORDER: readonly SpotlightGroup[] = [
  "build_output",
  "dependencies",
  "editor_data",
  "agent_data",
  "package_cache",
  "toolchain",
  "local_models",
  "custom",
];

const GROUP_GLYPH: Record<SpotlightGroup, () => ReactNode> = {
  build_output: Icon.Hammer,
  dependencies: Icon.Layers,
  editor_data: Icon.Code,
  agent_data: Icon.Chat,
  package_cache: Icon.Package,
  toolchain: Icon.Wrench,
  local_models: Icon.Sparkle,
  custom: Icon.Folder,
};

export function SpotlightGroupIcon({ group }: { group: SpotlightGroup }) {
  const Glyph = GROUP_GLYPH[group];
  return (
    <span aria-hidden className="shrink-0 text-muted-foreground">
      <Glyph />
    </span>
  );
}

/** An item count in the language's own short form: 22.7k, 1.18M, 958. */
export function fmtCount(n: number): string {
  return new Intl.NumberFormat(language(), { notation: "compact", maximumFractionDigits: n >= 1_000_000 ? 2 : 1 }).format(n);
}

/** A percentage with one decimal under 10, none above. */
export function fmtPct(n: number): string {
  return `${n < 10 ? n.toFixed(1) : Math.round(n)}%`;
}

/** Spotlight's CPU as a share of the whole Mac: `pct` is of one core, summed over cores. */
export function fmtShare(pct: number, cores: number): string {
  return fmtPct(pct / Math.max(cores, 1));
}

/** Megabytes, as GB from 1024. */
export function fmtMb(mb: number): string {
  return mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : `${Math.round(mb)} MB`;
}

export function forbiddenText(reason: SpotlightForbidden): string {
  return t(`spotlight.forbidden.${reason}`);
}

function listErrorText(error: SpotlightListError): string {
  switch (error.kind) {
    case "run":
      return t("spotlight.err.list.run", { detail: error.detail });
    case "garbled":
      return t("spotlight.err.list.garbled", { detail: error.detail });
    case "missing":
      return t("spotlight.err.list.missing");
    case "unreadable":
      return t("spotlight.err.list.unreadable");
    case "bad_path":
      return t("spotlight.err.list.bad_path");
    case "not_changed":
      return t("spotlight.err.list.not_changed");
    case "lost_others":
      return t("spotlight.err.list.lost_others");
  }
}

/** Why a step did not apply, in words. */
export function stepErrorText(error: SpotlightStepError): string {
  switch (error.kind) {
    case "not_chosen":
      return t("spotlight.err.not_chosen");
    case "user_entry":
      return t("spotlight.err.user_entry");
    case "not_ours":
      return t("spotlight.err.not_ours");
    case "forbidden":
      return forbiddenText(error.detail);
    case "list":
      return listErrorText(error.detail);
    case "record":
      return t("spotlight.err.record", { detail: error.detail });
  }
}

type Mark = SpotlightStatus | "pending";

const MARK_CLASS: Record<Mark, string> = {
  indexed: "bg-primary",
  excluded_by_yardmaster: "bg-success",
  excluded_by_user: "bg-level-ok",
  not_indexed: "shadow-[inset_0_0_0_1px_var(--muted-foreground)] opacity-70",
  pending: "shadow-[inset_0_0_0_1.5px_var(--primary)]",
  unknown: "bg-muted-foreground/40",
};

/** Status as a 6 px square and a word; a pending change replaces the word. */
export function StatusMark({ status, pending }: { status: SpotlightStatus; pending: "exclude" | "include" | null }) {
  const word = pending ? t(`spotlight.status.pending.${pending}`) : t(`spotlight.status.${status}`);
  return (
    <span className="inline-flex shrink-0 items-center gap-[5px] whitespace-nowrap text-fine text-muted-foreground">
      <span aria-hidden className={`h-1.5 w-1.5 shrink-0 rounded-[1px] ${MARK_CLASS[pending ? "pending" : status]}`} />
      {word}
    </span>
  );
}

/** `/Users/me/code` as `~/code`, for display only. */
export function tildePath(path: string): string {
  const m = /^\/Users\/[^/]+(\/.*)?$/.exec(path) ?? /^\/home\/[^/]+(\/.*)?$/.exec(path);
  return m ? `~${m[1] ?? ""}` : path;
}

/** Last path segment, the name used in tooltips and labels of a custom row. */
export function baseName(path: string): string {
  const parts = path.split("/").filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/** A small ⓘ that explains itself on hover or focus (title for the pointer, a popover for the keyboard). */
export function InfoTip({ text, label }: { text: string; label: string }) {
  return (
    <span className="group relative inline-flex align-middle">
      <button
        type="button"
        aria-label={label}
        title={text}
        className="inline-flex size-4 items-center justify-center rounded-full text-muted-foreground hover:text-foreground focus-visible:text-foreground"
      >
        <svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" strokeWidth="1.4" aria-hidden>
          <circle cx="8" cy="8" r="6.3" />
          <path d="M8 7.2v3.6" strokeLinecap="round" />
          <circle cx="8" cy="5.1" r="0.5" fill="currentColor" />
        </svg>
      </button>
      <span
        role="tooltip"
        className="pointer-events-none absolute top-full left-0 z-20 mt-1 hidden w-64 rounded-md bg-card p-2 text-meta font-normal text-soft-foreground shadow-lg group-focus-within:block"
      >
        {text}
      </span>
    </span>
  );
}

/** Height of an hour with no changes: a stub, so the 24 hours read as one continuous strip. */
const ZERO_BAR = 1.5;
/** Shortest bar for an hour with changes, so it stands above the stubs. */
const MIN_BAR = 3;

/** Thin bars of files changed per hour over the last 24 hours (stubs for quiet hours); hidden when there are no hours. */
export function ChangesChart({ hours, pick, label }: { hours: SpotlightChangeHour[]; pick: "all" | "kept"; label: string }) {
  const values = hours.map((h) => h[pick]);
  const max = Math.max(0, ...values);
  if (hours.length === 0) return null;
  const hm = new Intl.DateTimeFormat(language(), { hour: "2-digit", minute: "2-digit" });
  const W = 240;
  const H = 34;
  const step = W / hours.length;
  const bar = step * 0.7;
  return (
    <svg role="img" aria-label={label} viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="mt-1 block h-[34px] w-full">
      {hours.map((h, i) => {
        const v = h[pick];
        const height = v > 0 ? Math.max((v / max) * H, MIN_BAR) : ZERO_BAR;
        return (
          <rect
            key={h.at_ms}
            x={i * step + (step - bar) / 2}
            y={H - height}
            width={bar}
            height={height}
            rx={0.6}
            fill="var(--chart-1)"
            opacity={v > 0 ? (i === hours.length - 1 ? 1 : 0.55) : 0.3}
          >
            <title>{t("spotlight.impact.changesHour", { time: hm.format(h.at_ms), count: fmtCount(v) })}</title>
          </rect>
        );
      })}
    </svg>
  );
}
