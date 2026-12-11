import { useMemo } from "react";
import { language, useT } from "../i18n";
import type { SpotlightImpact } from "../types";

/** Hours the stripes cover at most. */
const SLOTS = 48;

/** One stripe: an hour with a folder kept out. `would` is what it would have cost without. */
export interface SparkSlot {
  at: number;
  would: number | null;
  now: number;
}

export type SparkMetric = "cpu" | "memory";

/**
 * The last kept hours, oldest first. The "would have been" value is the average of the
 * hours before anything was kept out that share the slot's local hour of day, else the
 * overall before average (null when there is no before at all).
 */
export function sparkSlots(impact: SpotlightImpact, metric: SparkMetric): SparkSlot[] {
  const read = (p: { cpu_avg: number; rss_avg_mb: number }) => (metric === "cpu" ? p.cpu_avg : p.rss_avg_mb);
  const byHour = new Map<number, { sum: number; n: number }>();
  for (const p of impact.series) {
    if (p.kept || p.hours <= 0) continue;
    const h = new Date(p.at_ms).getHours();
    const agg = byHour.get(h) ?? { sum: 0, n: 0 };
    agg.sum += read(p);
    agg.n += 1;
    byHour.set(h, agg);
  }
  const overall = impact.before ? (metric === "cpu" ? impact.before.cpu_avg : impact.before.rss_avg_mb) : null;
  return impact.series
    .filter((p) => p.kept && p.hours > 0)
    .slice(-SLOTS)
    .map((p) => {
      const agg = byHour.get(new Date(p.at_ms).getHours());
      return { at: p.at_ms, would: agg ? agg.sum / agg.n : overall, now: read(p) };
    });
}

/** Running total of CPU seconds saved over the slots (CPU % of one core times 36 s per hour). */
export function savedRunning(slots: SparkSlot[]): { at: number; total: number }[] {
  let total = 0;
  return slots.map((s) => {
    total += s.would === null ? 0 : (Math.max(0, s.would - s.now) * 3600) / 100;
    return { at: s.at, total };
  });
}

function Stripes({ children, label }: { children: React.ReactNode; label: string }) {
  return (
    <div role="img" aria-label={label} className="mt-2 flex h-[46px] items-end gap-[2px] border-b border-line">
      {children}
    </div>
  );
}

const pctOf = (v: number, max: number) => `${Math.max((v / max) * 100, v > 0 ? 3 : 0)}%`;

/** Before (grey, behind) and now (accent, in front) per kept hour, one scale, with both numbers written under it. */
export function SpotlightSpark({
  impact,
  metric,
  fmt,
  beforeValue,
  nowValue,
}: {
  impact: SpotlightImpact;
  metric: SparkMetric;
  /** Formats a metric value as shown in the card (CPU: whole-Mac share of a raw core percent). */
  fmt: (v: number) => string;
  beforeValue: number | null;
  nowValue: number;
}) {
  const { t } = useT();
  const slots = useMemo(() => sparkSlots(impact, metric), [impact, metric]);
  if (slots.length === 0) return null;
  const when = new Intl.DateTimeFormat(language(), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
  const max = Math.max(...slots.map((s) => Math.max(s.would ?? 0, s.now)), Number.EPSILON);
  const before = beforeValue === null ? null : fmt(beforeValue);
  const now = fmt(nowValue);
  const label = metric === "cpu" ? t("spotlight.impact.cpu") : t("spotlight.impact.memory");
  const aria =
    before === null
      ? t("spotlight.impact.sparkAriaNow", { metric: label, now, count: slots.length })
      : t("spotlight.impact.sparkAria", { metric: label, before, now, count: slots.length });
  return (
    <>
      <Stripes label={aria}>
        {slots.map((s) => (
          <span
            key={s.at}
            className="relative h-full flex-1"
            title={
              s.would === null
                ? t("spotlight.impact.sparkNowTitle", { when: when.format(s.at), now: fmt(s.now) })
                : t("spotlight.impact.sparkTitle", { when: when.format(s.at), before: fmt(s.would), now: fmt(s.now) })
            }
          >
            {s.would !== null && (
              <i className="absolute inset-x-0 bottom-0 rounded-t-[1.5px] bg-ink-3/35" style={{ height: pctOf(s.would, max) }} />
            )}
            <i className="absolute inset-x-0 bottom-0 rounded-t-[1.5px] bg-series-1" style={{ height: pctOf(s.now, max) }} />
          </span>
        ))}
      </Stripes>
      <div className="mt-1 flex items-center gap-3 text-fine text-ink-3" aria-hidden>
        {before !== null && (
          <span className="flex items-center gap-1">
            <i className="size-1.5 rounded-full bg-ink-3/45" />
            {t("spotlight.impact.sparkBefore", { value: before })}
          </span>
        )}
        <span className="flex items-center gap-1">
          <i className="size-1.5 rounded-full bg-series-1" />
          {t("spotlight.impact.sparkNow", { value: now })}
        </span>
      </div>
    </>
  );
}

/** The running total of CPU time saved, accent stripes only. */
export function SpotlightSavedSpark({ impact }: { impact: SpotlightImpact }) {
  const { t } = useT();
  const slots = useMemo(() => sparkSlots(impact, "cpu"), [impact]);
  const running = useMemo(() => savedRunning(slots), [slots]);
  const top = running.length > 0 ? (running[running.length - 1]?.total ?? 0) : 0;
  if (running.length === 0 || top <= 0) return null;
  const when = new Intl.DateTimeFormat(language(), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
  const hours = (secs: number) => (secs / 3600).toFixed(1);
  return (
    <Stripes label={t("spotlight.impact.savedAria", { hours: hours(top), count: running.length })}>
      {running.map((r) => (
        <span key={r.at} className="relative h-full flex-1" title={t("spotlight.impact.savedTitle", { when: when.format(r.at), hours: hours(r.total) })}>
          <i className="absolute inset-x-0 bottom-0 rounded-t-[1.5px] bg-series-1" style={{ height: pctOf(r.total, top) }} />
        </span>
      ))}
    </Stripes>
  );
}
