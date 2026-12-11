import { useMemo, useState } from "react";
import { language, useT } from "../i18n";
import type { SpotlightImpact, SpotlightPoint } from "../types";
import { fmtMb, fmtShare } from "./SpotlightParts";
import { Segmented } from "./ui";

type Metric = "cpu" | "memory";

const HOUR = 3_600_000;
const MAX_DAYS = 90;

/** One bar: a local day, or an hour in the 24-hour fallback. */
interface Slot {
  at: number;
  /** Mean and peak of the metric; null when nothing was sampled. */
  avg: number | null;
  peak: number | null;
  /** The slot belongs to the time something was kept out. */
  kept: boolean;
}

const dayStart = (ms: number): number => {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
};

/** The local day `n` days after the one starting at `start`. */
const addDays = (start: number, n: number): number => {
  const d = new Date(start);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + n).getTime();
};

const pick = (p: SpotlightPoint, metric: Metric) =>
  metric === "cpu" ? { avg: p.cpu_avg, peak: p.cpu_peak } : { avg: p.rss_avg_mb, peak: p.rss_peak_mb };

function dailySlots(series: SpotlightPoint[], metric: Metric, days: number, now: number): Slot[] {
  const today = dayStart(now);
  const first = addDays(today, -(days - 1));
  const slots: Slot[] = [];
  for (let i = 0; i < days; i++) slots.push({ at: addDays(first, i), avg: null, peak: null, kept: false });
  const byDay = new Map<number, { sum: number; hours: number; peak: number; kept: number; plain: number }>();
  for (const p of series) {
    if (p.hours <= 0) continue;
    const key = dayStart(p.at_ms);
    const v = pick(p, metric);
    const agg = byDay.get(key) ?? { sum: 0, hours: 0, peak: 0, kept: 0, plain: 0 };
    agg.sum += v.avg * p.hours;
    agg.hours += p.hours;
    agg.peak = Math.max(agg.peak, v.peak);
    if (p.kept) agg.kept += p.hours;
    else agg.plain += p.hours;
    byDay.set(key, agg);
  }
  for (const slot of slots) {
    const agg = byDay.get(slot.at);
    if (!agg || agg.hours <= 0) continue;
    slot.avg = agg.sum / agg.hours;
    slot.peak = agg.peak;
    slot.kept = agg.kept >= agg.plain;
  }
  return slots;
}

function hourlySlots(series: SpotlightPoint[], metric: Metric, now: number): Slot[] {
  const last = Math.floor(now / HOUR) * HOUR;
  const byHour = new Map(series.filter((p) => p.hours > 0).map((p) => [Math.floor(p.at_ms / HOUR) * HOUR, p]));
  const slots: Slot[] = [];
  for (let i = 23; i >= 0; i--) {
    const at = last - i * HOUR;
    const p = byHour.get(at);
    const v = p ? pick(p, metric) : null;
    slots.push({ at, avg: v ? v.avg : null, peak: v ? v.peak : null, kept: p?.kept ?? false });
  }
  return slots;
}

/** Days the chart covers for a range; null when the series has nothing to span. */
function spanDays(impact: SpotlightImpact, now: number): number {
  if (impact.range === "week") return 7;
  if (impact.range === "month") return 30;
  const firstAt = impact.series.reduce<number | null>((m, p) => (m === null || p.at_ms < m ? p.at_ms : m), null);
  if (firstAt === null) return 1;
  const today = dayStart(now);
  let n = 1;
  while (n < MAX_DAYS && addDays(today, -n) >= dayStart(firstAt)) n++;
  return n;
}

/** A rounded-up maximum (1, 2, 2.5, 5, 10 times a power of ten) so the guides read clean. */
function niceMax(v: number): number {
  if (!(v > 0)) return 1;
  const pow = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 2, 2.5, 5, 10]) if (m * pow >= v) return m * pow;
  return 10 * pow;
}

/** Hatched placeholder for a slot without samples. */
const HATCH = { background: "repeating-linear-gradient(135deg, var(--track) 0 3px, transparent 3px 6px)" };

/**
 * Spotlight's load as bars: grey before anything was kept out, accent after, a dashed
 * marker where it began, and a log-scale strip of each slot's peak. Days of the range,
 * or the last 24 hours while there are not two days of data yet (or when `hourly`).
 */
export function SpotlightChart({ impact, cores, hourly = false }: { impact: SpotlightImpact; cores: number; hourly?: boolean }) {
  const { t } = useT();
  const [metric, setMetric] = useState<Metric>("cpu");
  const lang = language();

  const { slots, mode, days } = useMemo(() => {
    const t0 = Date.now();
    const days = spanDays(impact, t0);
    const daily = dailySlots(impact.series, metric, days, t0);
    const distinct = daily.filter((s) => s.avg !== null).length;
    if (hourly || distinct < 2) return { slots: hourlySlots(impact.series, metric, t0), mode: "hours" as const, days };
    return { slots: daily, mode: "days" as const, days };
  }, [impact, metric, hourly]);

  const scale = metric === "cpu" ? 1 / Math.max(cores, 1) : 1;
  const fmt = (v: number) => (metric === "cpu" ? fmtShare(v * Math.max(cores, 1), cores) : fmtMb(v));
  const shown = (v: number | null) => (v === null ? null : v * scale);
  const values = slots.map((s) => shown(s.avg));
  const peaks = slots.map((s) => shown(s.peak));
  const top = niceMax(Math.max(0, ...values.map((v) => v ?? 0)));
  const peakTop = Math.max(0, ...peaks.map((v) => v ?? 0));

  const firstKept = !hourly ? slots.findIndex((s) => s.kept) : -1;
  const hasBefore = slots.slice(0, Math.max(firstKept, 0)).some((s) => s.avg !== null);
  const marker = firstKept > 0 && hasBefore && impact.kept_since_ms !== null;

  const dayLabel = new Intl.DateTimeFormat(lang, slots.length <= 7 && mode === "days" ? { weekday: "short" } : { day: "numeric", month: "short" });
  const hourLabel = new Intl.DateTimeFormat(lang, { hour: "2-digit", minute: "2-digit" });
  const fullDay = new Intl.DateTimeFormat(lang, { weekday: "short", day: "numeric", month: "short" });
  const fullHour = new Intl.DateTimeFormat(lang, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
  const slotName = (s: Slot) => (mode === "days" ? fullDay.format(s.at) : fullHour.format(s.at));
  const shortName = (s: Slot) => (mode === "days" ? dayLabel.format(s.at) : hourLabel.format(s.at));
  const showLabel = (i: number) => slots.length <= 7 || i === 0 || i === slots.length - 1 || i === Math.floor((slots.length - 1) / 2);

  const title = mode === "hours" ? t("spotlight.chart.hours") : t(`spotlight.chart.${impact.range}`, { count: days });
  const metricLabel = metric === "cpu" ? t("spotlight.chart.cpu") : t("spotlight.chart.memory");
  const aria = `${title}, ${metricLabel}`;
  const keptDate = impact.kept_since_ms === null ? "" : new Intl.DateTimeFormat(lang, { day: "numeric", month: "short" }).format(impact.kept_since_ms);

  return (
    <div className="rounded-row bg-wash px-4 pt-3 pb-2.5">
      <div className="flex items-center justify-between gap-2 pb-5">
        <h4 className="text-meta font-semibold text-ink">{title}</h4>
        <Segmented
          size="sm"
          label={t("spotlight.chart.metric")}
          value={metric}
          onChange={setMetric}
          options={[
            { value: "cpu", label: t("spotlight.chart.cpu") },
            { value: "memory", label: t("spotlight.chart.memory") },
          ]}
        />
      </div>
      <div role="img" aria-label={aria}>
        <div className="relative">
          <div className="relative flex h-32 items-end gap-1.5 border-b border-line">
            {[1, 0.5].map((f) => (
              <span
                key={f}
                aria-hidden
                className="pointer-events-none absolute right-0 left-0 border-t border-dashed border-line"
                style={{ bottom: `${f * 100}%` }}
              >
                <span className="tnum absolute right-0 -top-3.5 font-mono text-badge text-ink-3">{fmt(top * f)}</span>
              </span>
            ))}
            {slots.map((s, i) => {
              const v = values[i] ?? null;
              const name = slotName(s);
              if (v === null)
                return (
                  <div key={s.at} className="relative flex h-full flex-1 items-end justify-center" title={`${name}: ${t("spotlight.chart.noData")}`}>
                    <i className="block h-full w-full max-w-[22px] rounded-[2px] opacity-70" style={HATCH} />
                  </div>
                );
              const peak = peaks[i] ?? v;
              return (
                <div
                  key={s.at}
                  className="relative flex h-full flex-1 items-end justify-center"
                  title={t("spotlight.chart.bar", { when: name, value: fmt(v), peak: fmt(peak) })}
                >
                  <i
                    className={`block w-full max-w-[22px] rounded-t-[2px] ${s.kept ? "bg-series-1" : "bg-ink-3/45"}`}
                    style={{ height: `${Math.max((v / top) * 100, 1.5)}%` }}
                  />
                </div>
              );
            })}
            {marker && (
              <span
                aria-hidden
                className="pointer-events-none absolute -top-1.5 -bottom-1 w-0 border-l-[1.5px] border-dashed border-accent"
                style={{ left: `${(firstKept / slots.length) * 100}%` }}
              >
                <span className="absolute -top-3 left-1.5 text-badge font-medium whitespace-nowrap text-accent-ink">
                  {t("spotlight.chart.since", { date: keptDate })}
                </span>
              </span>
            )}
          </div>
          <div className="mt-1.5 flex h-[22px] items-end gap-1.5" aria-hidden>
            {slots.map((s, i) => {
              const p = peaks[i] ?? null;
              const h = p === null || peakTop <= 0 ? 0 : Math.max((Math.log1p(p) / Math.log1p(peakTop)) * 100, 4);
              return (
                <div key={s.at} className="flex h-full flex-1 items-end justify-center">
                  {p !== null && (
                    <i className={`block w-full max-w-[22px] rounded-[1px] ${s.kept ? "bg-series-1/60" : "bg-ink-3/35"}`} style={{ height: `${h}%` }} />
                  )}
                </div>
              );
            })}
          </div>
          <div className="mt-1 flex gap-1.5" aria-hidden>
            {slots.map((s, i) => (
              <span key={s.at} className="flex-1 text-center font-mono text-badge whitespace-nowrap text-ink-3">
                {showLabel(i) ? shortName(s) : ""}
              </span>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}
