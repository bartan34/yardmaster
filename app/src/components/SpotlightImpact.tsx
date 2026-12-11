import { useT } from "../i18n";
import { spotlightSetRange } from "../lib/ipc";
import type { ImpactRange, SpotlightImpact as Impact, SpotlightPotential } from "../types";
import { ChangesChart, fmtCount, fmtMb, fmtShare, InfoTip } from "./SpotlightParts";
import { SpotlightSavedSpark, SpotlightSpark } from "./SpotlightSpark";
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
  const cores = impact?.cores ?? 1;
  return (
    <section aria-label={t("spotlight.now.title")}>
      <SecHead title={t("spotlight.now.title")} />
      <div className="grid grid-cols-4 gap-2">
        <StatCard
          label={t("spotlight.now.cpu")}
          value={now ? fmtShare(now.cpu_pct, cores) : DASH}
          detail={before ? t("spotlight.now.peak", { value: fmtShare(before.cpu_peak, cores) }) : undefined}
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
        >
          {impact && <ChangesChart hours={impact.changes_by_hour} pick="all" label={t("spotlight.now.changesAria")} />}
        </StatCard>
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
  const cores = impact?.cores ?? 1;
  const compare = impact?.comparable === true;
  const collecting = t("spotlight.impact.collecting");
  const gathering = impact ? (
    <span className="inline-flex items-center gap-1">
      {t("spotlight.impact.gathering", {
        have: Math.floor(Math.min(before?.hours ?? 0, after?.hours ?? 0)),
        need: impact.min_hours,
      })}
      <InfoTip text={t("spotlight.impact.gatheringInfo")} label={t("spotlight.impact.gatheringInfoLabel")} />
    </span>
  ) : (
    collecting
  );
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
              { value: "today", label: t("spotlight.impact.today") },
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
          value={after ? fmtShare(after.cpu_avg, cores) : DASH}
          detail={before ? (compare ? t("spotlight.impact.was", { value: fmtShare(before.cpu_avg, cores) }) : gathering) : collecting}
        >
          {impact && after && (
            <SpotlightSpark
              impact={impact}
              metric="cpu"
              fmt={(v) => fmtShare(v, cores)}
              beforeValue={before ? before.cpu_avg : null}
              nowValue={after.cpu_avg}
            />
          )}
        </StatCard>
        <StatCard
          label={t("spotlight.impact.memory")}
          value={after ? fmtMb(after.rss_avg_mb) : DASH}
          detail={before ? (compare ? t("spotlight.impact.was", { value: fmtMb(before.rss_avg_mb) }) : gathering) : collecting}
        >
          {impact && after && (
            <SpotlightSpark
              impact={impact}
              metric="memory"
              fmt={(v) => fmtMb(v)}
              beforeValue={before ? before.rss_avg_mb : null}
              nowValue={after.rss_avg_mb}
            />
          )}
        </StatCard>
        <StatCard
          label={t("spotlight.impact.skipped")}
          value={impact?.skipped_changes == null ? DASH : fmtCount(impact.skipped_changes)}
          detail={t("spotlight.impact.skippedDetail")}
        >
          {impact && <ChangesChart hours={impact.changes_by_hour} pick="kept" label={t("spotlight.impact.skippedAria")} />}
        </StatCard>
        <StatCard
          label={t("spotlight.impact.saved")}
          value={!compare || impact?.cpu_saved_secs == null ? DASH : t("spotlight.impact.savedValue", { hours: (impact.cpu_saved_secs / 3600).toFixed(1) })}
          detail={!compare || impact?.cpu_saved_secs == null ? (impact && !compare ? gathering : collecting) : t("spotlight.impact.savedDetail")}
        >
          {impact && compare && <SpotlightSavedSpark impact={impact} />}
        </StatCard>
      </div>
    </section>
  );
}
