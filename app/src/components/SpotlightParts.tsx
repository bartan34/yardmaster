import type { ReactNode } from "react";
import { language, t } from "../i18n";
import type {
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
    <span aria-hidden className="shrink-0 text-ink-3">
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
  indexed: "bg-accent",
  excluded_by_yardmaster: "bg-live",
  excluded_by_user: "bg-level-ok",
  not_indexed: "shadow-[inset_0_0_0_1px_var(--ink-3)] opacity-70",
  pending: "shadow-[inset_0_0_0_1.5px_var(--accent)]",
  unknown: "bg-ink-3/40",
};

/** Status as a 6 px square and a word; a pending change replaces the word. */
export function StatusMark({ status, pending }: { status: SpotlightStatus; pending: "exclude" | "include" | null }) {
  const word = pending ? t(`spotlight.status.pending.${pending}`) : t(`spotlight.status.${status}`);
  return (
    <span className="inline-flex shrink-0 items-center gap-[5px] whitespace-nowrap text-fine text-ink-3">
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
