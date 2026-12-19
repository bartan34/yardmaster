import { useState } from "react";
import { useT } from "../i18n";
import { patchSettings, refreshClaudeLimits, refreshVendorLimits } from "../lib/ipc";
import { agentId, type UsageLimits, type UsageMeter } from "../types";
import { ThinMeter } from "./charts";
import { ClaudeSignIn, GeminiConnect } from "./LimitsPanel";
import { Button, LevelNote, levelColor } from "./ui";

/** The tool's name and its plan, from Rust's title (`Codex · Plus plan`). */
export function splitTitle(title: string): { name: string; plan: string | null } {
  const [name = title, ...rest] = title.split(" · ");
  return { name, plan: rest.length > 0 ? rest.join(" · ") : null };
}

/** A reading the tool reports only while used, or one a refresh could not renew. */
export const isStale = (row: UsageLimits) => row.stale !== null;

/** Settings turn this tool's fetch on, and it is off (Cursor, Gemini). */
export const isOff = (row: UsageLimits) => row.side !== null && !row.side.enabled && row.windows.length === 0;

/**
 * One limit window, text first: "5 h window · 46% used · resets 17:00" (it breaks only
 * between the three parts), a 2 px meter with the pace tick, then the level's words with
 * a warning mark, or the pace in `muted-foreground`. A window that reset since its reading, or an old
 * reading, draws its meter in `muted-foreground` and says so instead. `compact` (the popover) drops
 * the reserved heights that keep columns aligned. Made of spans only, so a card that is a
 * button can hold it.
 */
export function LimitLine({
  row,
  w,
  compact = false,
  pace = true,
}: {
  row: UsageLimits;
  w: UsageMeter;
  compact?: boolean;
  /** Draw the pace tick and words (the popover's own switch). */
  pace?: boolean;
}) {
  const { t } = useT();
  const stale = isStale(row);
  const p = pace ? w.pace : null;
  const reset = w.reset_clock ? t("usage.page.limit.resets", { time: w.reset_clock }) : w.reset;
  const dot = <span className="text-muted-foreground"> ·</span>;
  const color = w.reset_since || stale ? "var(--muted-foreground)" : levelColor(w.level);
  const warn = !w.reset_since && (w.level_label !== null || (p?.deficit ?? false));
  const quiet = stale && !warn ? row.as_of : (p?.label ?? null);
  return (
    <span className="flex flex-col gap-[5px]" title={[row.title, w.label, row.as_of].filter(Boolean).join(" · ")}>
      <span className={`text-fine leading-[1.45] text-soft-foreground ${compact ? "" : "min-h-[2.9em]"}`}>
        <span className="whitespace-nowrap">
          {w.short}
          {dot}
        </span>{" "}
        <span className="whitespace-nowrap">
          <b className="font-semibold text-foreground">{w.used}</b>
          {dot}
        </span>{" "}
        <span className="whitespace-nowrap">{reset}</span>
      </span>
      <ThinMeter
        fill={w.fill}
        color={color}
        marker={stale ? null : p?.marker}
        markerTitle={t("usage.page.limit.paceTitle")}
        label={`${row.title} · ${w.short}`}
        valueText={[w.used, w.level_label, p?.label, reset, stale ? row.as_of : null].filter(Boolean).join(", ")}
      />
      {warn ? (
        <span className="text-fine leading-[1.45]">
          {/* Each half stays whole, so a narrow column breaks between them, never inside one. */}
          <LevelNote level={w.level_label ? w.level : "near"}>{[w.level_label, p?.label].filter(Boolean).join(" · ")}</LevelNote>
          {p?.detail && (p.deficit || w.level === "over") && (
            <>
              {" "}
              <span className="whitespace-nowrap text-muted-foreground">· {p.detail}</span>
            </>
          )}
        </span>
      ) : quiet ? (
        <span className="truncate text-fine text-muted-foreground">{quiet}</span>
      ) : (
        !compact && <span className="text-fine text-muted-foreground"> </span>
      )}
    </span>
  );
}

/**
 * A tool without a reading, by kind, never 0 % and never a red error: its source is off
 * (Turn on), Claude Code needs a sign-in, Gemini's CLI needs connecting, or simply "No
 * plan limit read" with Rust's reason.
 */
export function NoLimitLine({ row, compact = false }: { row: UsageLimits | undefined; compact?: boolean }) {
  const { t } = useT();
  const [problem, setProblem] = useState<string | null>(null);
  if (row && isOff(row)) {
    const agent = agentId(row.agent);
    const turnOn = () => {
      setProblem(null);
      patchSettings(
        agent === "gemini-cli" ? { gemini_local_limits: true, gemini_cli_limits: true } : { cursor_limits_source: "app" },
      ).catch((e: unknown) => setProblem(String(e)));
    };
    return (
      <span className="flex flex-col gap-1" title={row.missing ?? undefined}>
        <span className="flex items-center justify-between gap-2">
          <span className="min-w-0 truncate text-fine text-muted-foreground">{t("now.usage.off")}</span>
          <Button
            size="sm"
            onClick={turnOn}
            title={agent === "gemini-cli" ? t("usage.limits.turnOnGeminiHint") : t("usage.limits.turnOnCursorHint")}
          >
            {t("usage.limits.turnOn")}
          </Button>
        </span>
        {problem && <span className="text-fine text-destructive-ink">{problem}</span>}
      </span>
    );
  }
  if (row?.fetch?.setup && !row.fetch.error) {
    return <ClaudeSignIn setup={row.fetch.setup} onCheck={() => void refreshClaudeLimits().catch(() => undefined)} />;
  }
  if (row?.gemini_setup) {
    return (
      <GeminiConnect
        setup={row.gemini_setup}
        onCheck={() => void refreshVendorLimits(agentId(row.agent)).catch(() => undefined)}
      />
    );
  }
  const why = row?.missing ?? row?.fetch?.error ?? t("usage.page.limit.noneDetail");
  return (
    <span className="flex flex-col gap-[5px]" title={why}>
      <span className={`text-fine leading-[1.45] text-muted-foreground ${compact ? "" : "min-h-[2.9em]"}`}>{t("usage.page.limit.none")}</span>
      {!compact && <ThinMeter fill={null} color="var(--track)" label={t("usage.page.limit.none")} />}
      <span className="truncate text-fine text-muted-foreground">{why}</span>
    </span>
  );
}

/**
 * An old reading or a refresh that failed, quiet and without colour: the stale note, or
 * the fetch's error with Refresh while older windows are still shown.
 */
export function StaleNote({ row }: { row: UsageLimits }) {
  const { t } = useT();
  const [busy, setBusy] = useState(false);
  const error = row.windows.length > 0 ? (row.fetch?.error ?? row.side?.error ?? null) : null;
  const text = row.stale ?? error;
  if (!text) return null;
  const refresh = () => {
    setBusy(true);
    const run = row.fetch ? refreshClaudeLimits() : refreshVendorLimits(agentId(row.agent));
    void run.catch(() => undefined).finally(() => setBusy(false));
  };
  const canRefresh = row.stale === null && (row.fetch !== null || row.side?.enabled === true);
  return (
    <span className="flex min-w-0 items-start gap-1.5 text-fine leading-[1.45] text-muted-foreground">
      <svg width="11" height="11" viewBox="0 0 16 16" aria-hidden fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" className="mt-[2px] shrink-0">
        <circle cx="8" cy="8" r="5.6" />
        <path d="M8 4.8V8l2.2 1.5" />
      </svg>
      <span className="min-w-0 flex-1 [text-wrap:pretty]">{text}</span>
      {canRefresh && (
        <button
          type="button"
          disabled={busy}
          onClick={refresh}
          className="shrink-0 rounded-sm text-fine text-soft-foreground underline-offset-2 hover:text-foreground hover:underline disabled:opacity-50"
        >
          {busy ? t("usage.limits.refreshing") : t("usage.limits.refresh")}
        </button>
      )}
    </span>
  );
}

/** As of and source, the caveat, and free resets: what an opened row adds. */
export function LimitExtra({ row }: { row: UsageLimits }) {
  const asOf = [row.as_of, row.source].filter(Boolean).join(" · ");
  if (!asOf && !row.detail && !row.resets) return null;
  return (
    <span className="flex flex-col gap-0.5 text-fine leading-[1.45] text-muted-foreground">
      {asOf && <span className="truncate">{asOf}</span>}
      {row.detail && <span className="[text-wrap:pretty]">{row.detail}</span>}
      {row.resets && <span className="tnum text-soft-foreground">{row.resets}</span>}
    </span>
  );
}
