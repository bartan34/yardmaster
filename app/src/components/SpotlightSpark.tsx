import { useMemo } from "react";
import { language, useT } from "../i18n";
import type { SpotlightImpact } from "../types";

/** Hours the stripes cover at most. */
const SLOTS = 48;

/** One stripe: an hour. `kept` hours had a folder kept out and carry `would`, what they would have cost without. */
export interface SparkSlot {
  at: number;
  kept: boolean;
  /** Spotlight was settling after a change of the list: drawn faint, not counted as saved. */
  settling: boolean;
  would: number | null;
  now: number;
}

export type SparkMetric = "cpu" | "memory";

/**
 * The last hours with data, oldest first, before-hours (grey only) then kept hours. A kept
 * hour's "would have been" value is the average of the before hours that share its local hour
 * of day, else the overall before average (null when there is no before at all). Memory reads
 * only hours with memory samples; settling hours never feed the before averages.
 */
export function sparkSlots(impact: SpotlightImpact, metric: SparkMetric, limit = SLOTS): SparkSlot[] {
  const read = (p: { cpu_avg: number; rss_avg_mb: number }) => (metric === "cpu" ? p.cpu_avg : p.rss_avg_mb);
  const has = (p: { hours: number; memory: boolean }) => (metric === "cpu" ? p.hours > 0 : p.memory);
  const byHour = new Map<number, { sum: number; n: number }>();
  for (const p of impact.series) {
    if (p.kept || p.settling || !has(p)) continue;
    const h = new Date(p.at_ms).getHours();
    const agg = byHour.get(h) ?? { sum: 0, n: 0 };
    agg.sum += read(p);
    agg.n += 1;
    byHour.set(h, agg);
  }
  const overall = impact.before ? (metric === "cpu" ? impact.before.cpu_avg : impact.before.rss_avg_mb) : null;
  return impact.series
    .filter(has)
    .slice(-limit)
    .map((p) => {
      const agg = byHour.get(new Date(p.at_ms).getHours());
      return { at: p.at_ms, kept: p.kept, settling: p.settling, would: p.kept ? (agg ? agg.sum / agg.n : overall) : null, now: read(p) };
    });
}

/** Running total of CPU seconds saved over the kept slots (CPU % of one core times 36 s per hour). */
export function savedRunning(slots: SparkSlot[]): { at: number; total: number }[] {
  let total = 0;
  return slots
    .filter((s) => s.kept)
    .map((s) => {
      total += s.would === null || s.settling ? 0 : (Math.max(0, s.would - s.now) * 3600) / 100;
      return { at: s.at, total };
    });
}

function Stripes({ children, label }: { children?: React.ReactNode; label: string }) {
  return (
    <div role="img" aria-label={label} className="mt-2 flex h-[46px] items-end justify-end border-b border-line">
      {children}
    </div>
  );
}

const pctOf = (v: number, max: number) => `${Math.max((v / max) * 100, v > 0 ? 3 : 0)}%`;

/**
 * A fixed timeline of hourly slots, right-aligned: grey bars for the hours before anything was
 * kept out, then for each kept hour grey behind (would have been) and accent in front (now).
 * Both numbers are written under it.
 */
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
            className="relative h-full shrink-0 px-px"
            style={{ width: `${100 / SLOTS}%` }}
            title={
              s.settling
                ? t("spotlight.impact.sparkSettlingTitle", { when: when.format(s.at), now: fmt(s.now) })
                : !s.kept
                  ? t("spotlight.impact.sparkBeforeTitle", { when: when.format(s.at), value: fmt(s.now) })
                  : s.would === null
                    ? t("spotlight.impact.sparkNowTitle", { when: when.format(s.at), now: fmt(s.now) })
                    : t("spotlight.impact.sparkTitle", { when: when.format(s.at), before: fmt(s.would), now: fmt(s.now) })
            }
          >
            {!s.kept && <i className="absolute inset-x-px bottom-0 rounded-t-[1.5px] bg-ink-3/35" style={{ height: pctOf(s.now, max) }} />}
            {s.kept && s.would !== null && (
              <i className="absolute inset-x-px bottom-0 rounded-t-[1.5px] bg-ink-3/35" style={{ height: pctOf(s.would, max) }} />
            )}
            {s.kept && (
              <i
                className={`absolute inset-x-px bottom-0 rounded-t-[1.5px] ${s.settling ? "bg-series-1/40" : "bg-series-1"}`}
                style={{ height: pctOf(s.now, max) }}
              />
            )}
          </span>
        ))}
      </Stripes>
      <div className="mt-1 flex flex-wrap items-center gap-x-3 whitespace-nowrap text-fine text-ink-3" aria-hidden>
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

/** Most points the saved-time line carries; longer ranges are thinned (the last point is always kept). */
const LINE_POINTS = 120;

/** The running total of CPU time saved across the range: an accent line over a faint area, no axes. */
export function SpotlightSavedSpark({ impact }: { impact: SpotlightImpact }) {
  const { t } = useT();
  const running = useMemo(() => {
    const all = savedRunning(sparkSlots(impact, "cpu", Number.POSITIVE_INFINITY));
    if (all.length <= LINE_POINTS) return all;
    const stride = Math.ceil(all.length / LINE_POINTS);
    return all.filter((_, i) => i % stride === 0 || i === all.length - 1);
  }, [impact]);
  const top = running.length > 0 ? (running[running.length - 1]?.total ?? 0) : 0;
  if (running.length < 2 || top <= 0) return <Stripes label={t("spotlight.impact.savedEmpty")} />;
  const when = new Intl.DateTimeFormat(language(), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
  const hours = (secs: number) => (secs / 3600).toFixed(1);
  const W = 100;
  const H = 46;
  const step = W / (running.length - 1);
  const pts = running.map((r, i) => `${(i * step).toFixed(2)},${(H - 2 - (r.total / top) * (H - 4)).toFixed(2)}`);
  return (
    <div role="img" aria-label={t("spotlight.impact.savedAria", { hours: hours(top), count: running.length })} className="mt-2 border-b border-line">
      <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="block h-[46px] w-full">
        <polygon points={`0,${H} ${pts.join(" ")} ${W},${H}`} className="fill-series-1/15" />
        <polyline points={pts.join(" ")} fill="none" className="stroke-series-1" strokeWidth={1.5} vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
        {running.map((r, i) => (
          <rect key={r.at} x={Math.max(0, i * step - step / 2)} y={0} width={step} height={H} fill="transparent">
            <title>{t("spotlight.impact.savedTitle", { when: when.format(r.at), hours: hours(r.total) })}</title>
          </rect>
        ))}
      </svg>
    </div>
  );
}
