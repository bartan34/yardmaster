import { useT } from "../i18n";
import { spotlightSetRange } from "../lib/ipc";
import type { ImpactRange, SpotlightImpact as Impact, SpotlightWindow } from "../types";
import { fmtCount, fmtMb, fmtPct } from "./SpotlightParts";
import { Segmented } from "./ui";

const DASH = "—";

function Cell({ value, title }: { value: string; title?: string | undefined }) {
  return (
    <span title={title} className="tnum text-right font-mono text-ui text-ink">
      {value}
    </span>
  );
}

/** Spotlight's own load before and after it was turned on, and what it skipped. */
export function SpotlightImpactBox({
  impact,
  onImpact,
}: {
  impact: Impact | null;
  onImpact: (impact: Impact) => void;
}) {
  const { t } = useT();
  const range = impact?.range ?? "total";
  const empty = !impact || (!impact.before && !impact.after && !impact.now && impact.skipped_changes === null);
  const choose = (next: ImpactRange) => {
    if (impact) onImpact({ ...impact, range: next });
    void spotlightSetRange(next)
      .then(onImpact)
      .catch(() => undefined);
  };
  const hours = (w: SpotlightWindow | null) => (w ? t("spotlight.impact.hours", { hours: Math.round(w.hours) }) : undefined);
  const rows: { label: string; pick: (w: SpotlightWindow) => string }[] = [
    { label: t("spotlight.impact.cpuAvg"), pick: (w) => fmtPct(w.cpu_avg) },
    { label: t("spotlight.impact.cpuPeak"), pick: (w) => fmtPct(w.cpu_peak) },
    { label: t("spotlight.impact.memory"), pick: (w) => fmtMb(w.rss_avg_mb) },
  ];

  return (
    <section className="rounded-row bg-wash px-3 py-2.5" aria-label={t("spotlight.impact.title")}>
      <div className="flex items-center gap-2">
        <h2 className="mr-auto text-ui font-semibold text-ink">{t("spotlight.impact.title")}</h2>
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
      </div>
      {empty ? (
        <p className="pt-1.5 text-meta text-ink-3 [text-wrap:pretty]">{t("spotlight.impact.empty")}</p>
      ) : (
        <div className="flex flex-wrap items-start gap-x-8 gap-y-3 pt-2">
          <div className="grid grid-cols-[auto_72px_72px] items-baseline gap-x-4 gap-y-1">
            <span />
            <span className="text-right text-fine text-ink-3">{t("spotlight.impact.before")}</span>
            <span className="text-right text-fine text-ink-3">{t("spotlight.impact.after")}</span>
            {rows.map((row) => (
              <RowCells
                key={row.label}
                label={row.label}
                before={impact.before ? row.pick(impact.before) : DASH}
                after={impact.after ? row.pick(impact.after) : DASH}
                beforeTitle={hours(impact.before)}
                afterTitle={hours(impact.after)}
              />
            ))}
          </div>
          <dl className="flex flex-col gap-1">
            <div className="flex items-baseline gap-4">
              <dt className="w-[110px] text-meta text-ink-3" title={t("spotlight.impact.skippedTitle")}>
                {t("spotlight.impact.skipped")}
              </dt>
              <dd className="tnum font-mono text-ui text-ink">
                {impact.skipped_changes === null ? DASH : fmtCount(impact.skipped_changes)}
              </dd>
            </div>
            <div className="flex items-baseline gap-4">
              <dt className="w-[110px] text-meta text-ink-3">{t("spotlight.impact.now")}</dt>
              <dd className="tnum font-mono text-ui text-ink">
                {impact.now
                  ? t("spotlight.impact.nowValue", { cpu: fmtPct(impact.now.cpu_pct), memory: fmtMb(impact.now.rss_kb / 1024) })
                  : DASH}
              </dd>
            </div>
          </dl>
        </div>
      )}
    </section>
  );
}

function RowCells({
  label,
  before,
  after,
  beforeTitle,
  afterTitle,
}: {
  label: string;
  before: string;
  after: string;
  beforeTitle: string | undefined;
  afterTitle: string | undefined;
}) {
  return (
    <>
      <span className="text-meta text-ink-3">{label}</span>
      <Cell value={before} title={beforeTitle} />
      <Cell value={after} title={afterTitle} />
    </>
  );
}
