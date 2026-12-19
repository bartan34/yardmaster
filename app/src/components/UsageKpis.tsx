import type { ReactNode } from "react";
import { useT } from "../i18n";
import { fmtPct, fmtTok, fmtWholePct, hourName, weekdayName } from "../lib/format";
import type { UsageKpis as Kpis, UsageRange } from "../types";

/** Big-numeral figure: regular weight, tight tracking (docs/design.md § Usage). */
export const HERO = "tnum whitespace-nowrap font-mono font-normal tracking-[-0.045em] text-hero";

/**
 * The Usage page's KPI row: counted tokens with the change against the period before,
 * sessions, cache hit rate, output, and the busiest weekday-and-hour. Rust sends the
 * numbers (`usage_page::Kpis`); this words them.
 */
export function UsageKpis({ kpis, range, countLabel }: { kpis: Kpis; range: UsageRange; countLabel: string }) {
  const { t, lang } = useT();
  const change = (() => {
    if (kpis.change === null) return range === "all" ? t("usage.page.kpi.everything") : t("usage.page.kpi.noPrevious");
    const arrow = kpis.change >= 0 ? "▲" : "▼";
    const percent = fmtWholePct(Math.abs(kpis.change), lang);
    if (range === "24h") return t("usage.page.kpi.vs24h", { arrow, percent });
    return t("usage.page.kpi.vsDays", { arrow, percent, days: range === "7d" ? 7 : range === "30d" ? 30 : 90 });
  })();
  const busiest = kpis.busiest;
  return (
    <div className="grid grid-cols-2 gap-x-7 gap-y-[18px] @2xl:grid-cols-3 @5xl:grid-cols-5">
      <Kpi label={countLabel} figure={fmtTok(kpis.counted, lang)} detail={change} />
      <Kpi
        label={t("usage.page.kpi.sessions")}
        figure={kpis.sessions.toLocaleString(lang)}
        detail={kpis.per_session === null ? "—" : t("usage.page.kpi.perSession", { value: fmtTok(kpis.per_session, lang) })}
      />
      <Kpi
        label={t("usage.page.kpi.cacheHit")}
        title={t("usage.page.kpi.cacheHitTitle")}
        figure={kpis.cache_hit === null ? "—" : fmtPct(kpis.cache_hit, lang)}
        detail={
          <span className="mt-1.5 block h-[2px] rounded-[1px] bg-track" aria-hidden>
            <span className="block h-full rounded-[1px] bg-chart-1" style={{ width: `${(kpis.cache_hit ?? 0) * 100}%` }} />
          </span>
        }
      />
      <Kpi
        label={t("usage.page.kpi.output")}
        figure={fmtTok(kpis.output, lang)}
        detail={t("usage.page.kpi.outputDetail", {
          share: kpis.output_share === null ? "—" : fmtPct(kpis.output_share, lang),
          reasoning: fmtTok(kpis.reasoning, lang),
        })}
      />
      <Kpi
        label={t("usage.page.kpi.busiest")}
        figure={busiest ? `${weekdayName(busiest.weekday, lang)} ${hourName(busiest.hour, lang)}` : "—"}
        detail={busiest ? t("usage.page.kpi.busiestDetail", { value: fmtTok(busiest.counted, lang) }) : " "}
      />
    </div>
  );
}

function Kpi({ label, figure, detail, title }: { label: string; figure: string; detail: ReactNode; title?: string }) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5 pt-2.5 shadow-[inset_0_1px_0_var(--border)]" title={title}>
      <span className="truncate text-fine text-soft-foreground">{label}</span>
      {/* 5 columns from @5xl: the figure steps down until the row is wide enough again. */}
      <span className={`${HERO} mt-0.5 mb-px leading-[1.1] text-foreground @5xl:text-figure @6xl:text-hero`}>{figure}</span>
      {typeof detail === "string" ? <span className="truncate text-fine text-muted-foreground">{detail}</span> : detail}
    </div>
  );
}
