import { language, useT } from "../i18n";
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
    <div className="flex flex-wrap items-center justify-between gap-2 pt-1 pb-2.5">
      <h2 className="font-display text-heading font-strong tracking-[-0.01em] text-foreground">{title}</h2>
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
      <div className="grid grid-cols-[repeat(auto-fit,minmax(176px,1fr))] gap-3">
        <StatCard
          label={t("spotlight.now.cpu")}
          value={now ? fmtShare(now.cpu_pct, cores) : DASH}
          detail={before ? t("spotlight.now.peak", { value: fmtShare(before.cpu_peak, cores) }) : undefined}
        />
        <StatCard
          label={t("spotlight.now.memory")}
          value={now ? fmtMb(now.rss_kb / 1024) : DASH}
          detail={before && before.mem_hours > 0 ? t("spotlight.now.avg", { value: fmtMb(before.rss_avg_mb) }) : undefined}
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
          detail={
            baseline >= BASELINE_HOURS
              ? impact?.cpu_source === "powerlog"
                ? t("spotlight.now.baselineHistory")
                : t("spotlight.now.baselineReady")
              : t("spotlight.now.baselineCollecting")
          }
        >
          <div className="h-1 overflow-hidden rounded-[2px] bg-chart-1/22">
            <div className="h-full rounded-[2px] bg-chart-1" style={{ width: `${(baseline / BASELINE_HOURS) * 100}%` }} />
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
  const now = impact?.now ?? null;
  const cores = impact?.cores ?? 1;
  const compare = impact?.comparable === true;
  const memCompare = impact?.memory_comparable === true;
  const collecting = t("spotlight.impact.collecting");
  const clock = new Intl.DateTimeFormat(language(), { hour: "2-digit", minute: "2-digit" });
  // Memory needs one hour after: "0.6 of 1 h", not "0 of 1 h" for most of it.
  const tenths = new Intl.NumberFormat(language(), { maximumFractionDigits: 1 });
  const settlingText = impact?.settle_until_ms != null ? t("spotlight.impact.settling", { time: clock.format(impact.settle_until_ms) }) : null;
  const days = impact?.history_from_ms != null ? Math.max(1, Math.round((Date.now() - impact.history_from_ms) / 86_400_000)) : 0;
  const source =
    impact?.cpu_source === "powerlog" ? t("spotlight.impact.sourcePowerlog", { days }) : t("spotlight.impact.sourceSamples");
  const need = impact?.min_hours ?? 6;
  const have = Math.floor(Math.min(before?.hours ?? 0, after?.hours ?? 0));
  // Until there are hours after (Spotlight settling, or the first hour still open) the
  // cards show the live reading, marked "now", so they are never empty.
  const cpuStatus = settlingText ?? (compare ? null : after ? t("spotlight.impact.early", { have, need }) : t("spotlight.impact.gathering", { have, need }));
  const cpuValue = after ? after.cpu_avg : now?.cpu_pct;
  const memAfter = after && after.mem_hours > 0 ? after : null;
  const memValue = memAfter ? memAfter.rss_avg_mb : now ? now.rss_kb / 1024 : undefined;
  const memStatus = settlingText ?? (memCompare || !memAfter ? null : t("spotlight.impact.early", { have: tenths.format(Math.floor(memAfter.mem_hours * 10) / 10), need: 1 }));
  const saved = impact?.cpu_saved_secs ?? null;
  const savedStatus = saved == null ? cpuStatus : compare ? null : t("spotlight.impact.early", { have, need });
  // A status takes a second line in its card; when any card has one, every card keeps
  // two lines so the charts under them stay level.
  const twoLines = cpuStatus !== null || memStatus !== null || savedStatus !== null;
  /** A card's detail: the facts on one line, the status (with the how-it-works tip) on the next, each cut short when narrow. */
  const line = (parts: (string | null)[], status: string | null) => {
    const facts = parts.filter(Boolean).join(" · ");
    return (
      <span className="flex min-w-0 flex-col">
        {facts && <span className="truncate" title={facts}>{facts}</span>}
        {status && (
          <span className="flex min-w-0 items-center gap-1">
            <span className="truncate" title={status}>
              {status}
            </span>
            <span className="shrink-0">
              <InfoTip text={t("spotlight.impact.gatheringInfo")} label={t("spotlight.impact.gatheringInfoLabel")} />
            </span>
          </span>
        )}
        {twoLines && (!facts || !status) && <span aria-hidden>&nbsp;</span>}
      </span>
    );
  };
  return (
    <section aria-label={t("spotlight.impact.title")}>
      <SecHead
        title={t("spotlight.impact.title")}
        trailing={
          <span className="flex items-center gap-1.5">
            {impact && <InfoTip text={source} label={t("spotlight.impact.sourceLabel")} />}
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
          </span>
        }
      />
      <div className="grid grid-cols-[repeat(auto-fit,minmax(176px,1fr))] gap-3">
        <StatCard
          label={t("spotlight.impact.cpu")}
          value={cpuValue == null ? DASH : fmtShare(cpuValue, cores)}
          detail={
            impact
              ? line(
                  [
                    after ? t("spotlight.impact.average") : t("spotlight.impact.now"),
                    before ? t("spotlight.impact.was", { value: fmtShare(before.cpu_avg, cores) }) : null,
                  ],
                  cpuStatus,
                )
              : collecting
          }
        >
          {impact && cpuValue != null && impact.series.some((p) => p.hours > 0) && (
            <SpotlightSpark
              impact={impact}
              metric="cpu"
              fmt={(v) => fmtShare(v, cores)}
              beforeValue={before ? before.cpu_avg : null}
              nowValue={cpuValue}
              average={after != null}
            />
          )}
        </StatCard>
        <StatCard
          label={t("spotlight.impact.memory")}
          value={memValue == null ? DASH : fmtMb(memValue)}
          detail={
            impact
              ? line(
                  [
                    memAfter ? t("spotlight.impact.average") : t("spotlight.impact.now"),
                    before && before.mem_hours > 0 ? t("spotlight.impact.was", { value: fmtMb(before.rss_avg_mb) }) : null,
                  ],
                  memStatus,
                )
              : collecting
          }
        >
          {impact && memValue != null && impact.series.some((p) => p.memory) && (
            <SpotlightSpark
              impact={impact}
              metric="memory"
              fmt={(v) => fmtMb(v)}
              beforeValue={before && before.mem_hours > 0 ? before.rss_avg_mb : null}
              nowValue={memValue}
              average={memAfter != null}
            />
          )}
        </StatCard>
        <StatCard
          label={t("spotlight.impact.skipped")}
          value={impact?.skipped_changes == null ? DASH : fmtCount(impact.skipped_changes)}
          detail={line([t("spotlight.impact.skippedDetail")], null)}
        >
          {impact && <ChangesChart hours={impact.changes_by_hour} pick="kept" label={t("spotlight.impact.skippedAria")} />}
        </StatCard>
        <StatCard
          label={t("spotlight.impact.saved")}
          value={saved == null ? DASH : t("spotlight.impact.savedValue", { hours: (saved / 3600).toFixed(1) })}
          detail={
            !impact
              ? collecting
              : line([saved != null && compare ? t("spotlight.impact.savedDetail") : null], savedStatus)
          }
        >
          {impact && saved != null && <SpotlightSavedSpark impact={impact} />}
        </StatCard>
      </div>
    </section>
  );
}
