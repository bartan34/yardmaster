import { useT } from "../i18n";
import { spotlightSetRange } from "../lib/ipc";
import type { ImpactRange, SpotlightImpact as Impact, SpotlightPotential } from "../types";
import { fmtCount, fmtMb, fmtPct } from "./SpotlightParts";
import { Segmented, StatCard } from "./ui";

const DASH = "—";
/** A day of samples makes a fair "before". */
const BASELINE_HOURS = 24;

function SecHead({ title, trailing }: { title: string; trailing?: React.ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-2 pt-1 pb-1.5 pl-0.5">
      <h3 className="text-meta font-semibold text-ink">{title}</h3>
      {trailing}
    </div>
  );
}

/** Before and now as two thin bars on one scale. */
function Twin({ before, now, beforeText, nowText }: { before: number; now: number; beforeText: string; nowText: string }) {
  const { t } = useT();
  const max = Math.max(before, now, Number.EPSILON);
  return (
    <div className="mt-1 grid grid-cols-[36px_1fr_44px] items-center gap-x-1.5 gap-y-1 text-fine text-ink-3">
      <span>{t("spotlight.impact.before")}</span>
      <span className="h-1 overflow-hidden rounded-[2px] bg-track">
        <i className="block h-full rounded-[2px] bg-ink-3/45" style={{ width: `${(before / max) * 100}%` }} />
      </span>
      <span className="tnum text-right font-mono text-ink-2">{beforeText}</span>
      <span>{t("spotlight.impact.now")}</span>
      <span className="h-1 overflow-hidden rounded-[2px] bg-track">
        <i className="block h-full rounded-[2px] bg-series-1" style={{ width: `${(now / max) * 100}%` }} />
      </span>
      <span className="tnum text-right font-mono text-ink-2">{nowText}</span>
    </div>
  );
}

function hoursText(h: number): string {
  const whole = Math.floor(h);
  const min = Math.round((h - whole) * 60);
  return whole > 0 ? (min > 0 ? `${whole} h ${min} min` : `${whole} h`) : `${min} min`;
}

/** Off: what Spotlight costs right now and what it holds from tool folders. */
export function SpotlightNow({ impact, potential }: { impact: Impact | null; potential: SpotlightPotential }) {
  const { t } = useT();
  const now = impact?.now ?? null;
  const before = impact?.before ?? null;
  const baseline = Math.min(before?.hours ?? 0, BASELINE_HOURS);
  return (
    <section aria-label={t("spotlight.now.title")}>
      <SecHead title={t("spotlight.now.title")} />
      <div className="grid grid-cols-4 gap-2">
        <StatCard
          label={t("spotlight.now.cpu")}
          value={now ? fmtPct(now.cpu_pct) : DASH}
          detail={before ? t("spotlight.now.peak", { value: fmtPct(before.cpu_peak) }) : undefined}
        />
        <StatCard
          label={t("spotlight.now.memory")}
          value={now ? fmtMb(now.rss_kb / 1024) : DASH}
          detail={before ? t("spotlight.now.avg", { value: fmtMb(before.rss_avg_mb) }) : undefined}
        />
        <StatCard
          label={t("spotlight.now.files")}
          value={fmtCount(potential.indexed)}
          detail={t("spotlight.now.filesDetail", { count: potential.folders, changes: fmtCount(potential.changes_24h) })}
        />
        <StatCard
          label={t("spotlight.now.baseline")}
          value={hoursText(baseline)}
          detail={baseline >= BASELINE_HOURS ? t("spotlight.now.baselineReady") : t("spotlight.now.baselineCollecting")}
        >
          <div className="h-1 overflow-hidden rounded-[2px] bg-series-1/22">
            <div className="h-full rounded-[2px] bg-series-1" style={{ width: `${(baseline / BASELINE_HOURS) * 100}%` }} />
          </div>
        </StatCard>
      </div>
    </section>
  );
}

/** On: Spotlight's load before and since, over the chosen span. */
export function SpotlightSince({ impact, onImpact }: { impact: Impact | null; onImpact: (impact: Impact) => void }) {
  const { t } = useT();
  const range = impact?.range ?? "total";
  const choose = (next: ImpactRange) => {
    if (impact) onImpact({ ...impact, range: next });
    void spotlightSetRange(next)
      .then(onImpact)
      .catch(() => undefined);
  };
  const before = impact?.before ?? null;
  const after = impact?.after ?? null;
  const collecting = t("spotlight.impact.collecting");
  return (
    <section aria-label={t("spotlight.impact.title")}>
      <SecHead
        title={t("spotlight.impact.title")}
        trailing={
          <Segmented
            size="sm"
            label={t("spotlight.impact.range")}
            value={range}
            onChange={choose}
            options={[
              { value: "week", label: t("spotlight.impact.week") },
              { value: "month", label: t("spotlight.impact.month") },
              { value: "total", label: t("spotlight.impact.total") },
            ]}
          />
        }
      />
      <div className="grid grid-cols-4 gap-2">
        <StatCard
          label={t("spotlight.impact.cpu")}
          value={after ? fmtPct(after.cpu_avg) : DASH}
          detail={before ? t("spotlight.impact.was", { value: fmtPct(before.cpu_avg) }) : collecting}
        >
          {before && after && (
            <Twin before={before.cpu_avg} now={after.cpu_avg} beforeText={fmtPct(before.cpu_avg)} nowText={fmtPct(after.cpu_avg)} />
          )}
        </StatCard>
        <StatCard
          label={t("spotlight.impact.memory")}
          value={after ? fmtMb(after.rss_avg_mb) : DASH}
          detail={before ? t("spotlight.impact.was", { value: fmtMb(before.rss_avg_mb) }) : collecting}
        >
          {before && after && (
            <Twin
              before={before.rss_avg_mb}
              now={after.rss_avg_mb}
              beforeText={fmtMb(before.rss_avg_mb)}
              nowText={fmtMb(after.rss_avg_mb)}
            />
          )}
        </StatCard>
        <StatCard
          label={t("spotlight.impact.skipped")}
          value={impact?.skipped_changes == null ? DASH : fmtCount(impact.skipped_changes)}
          detail={t("spotlight.impact.skippedDetail")}
        />
        <StatCard
          label={t("spotlight.impact.saved")}
          value={impact?.cpu_saved_secs == null ? DASH : t("spotlight.impact.savedValue", { hours: (impact.cpu_saved_secs / 3600).toFixed(1) })}
          detail={impact?.cpu_saved_secs == null ? collecting : t("spotlight.impact.savedDetail")}
        />
      </div>
    </section>
  );
}
