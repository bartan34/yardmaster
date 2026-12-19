import type { ReactNode } from "react";
import { useT } from "../i18n";
import { fmtPct, fmtTok, fmtWholePct, hourName, weekdayName } from "../lib/format";
import type { UsageKpis as Kpis, UsagePage, UsageRange } from "../types";
import { BarStrip, ThinMeter } from "./charts";

/** Big-numeral figure: regular weight, tight tracking (docs/design.md § Usage). */
export const HERO = "tnum whitespace-nowrap font-mono font-normal tracking-[-0.045em] text-hero";

/** The change against the period before, in words: `▲ 12% vs the 7 days before`. */
export function useChangeLine(kpis: Kpis, range: UsageRange): string {
  const { t, lang } = useT();
  if (kpis.change === null) return range === "all" ? t("usage.page.kpi.everything") : t("usage.page.kpi.noPrevious");
  const arrow = kpis.change >= 0 ? "▲" : "▼";
  const percent = fmtWholePct(Math.abs(kpis.change), lang);
  if (range === "24h") return t("usage.page.kpi.vs24h", { arrow, percent });
  return t("usage.page.kpi.vsDays", { arrow, percent, days: range === "7d" ? 7 : range === "30d" ? 30 : 90 });
}

/**
 * The hero card's four stats beside the chart: sessions, cache hit, output, and the
 * busiest weekday-and-hour, each with a small mark from the same buckets. Rust sends
 * the numbers (`usage_page::Kpis`); this words them. One column beside the chart in a
 * wide page, two under it in a narrow one.
 */
export function UsageStats({ page }: { page: UsagePage }) {
  const { t, lang } = useT();
  const kpis = page.kpis;
  const busiest = kpis.busiest;
  const flagged = page.buckets.findIndex((b) => b.current);
  const current = flagged >= 0 ? flagged : Math.max(0, page.buckets.length - 1);
  return (
    <dl className="grid grid-cols-2 gap-x-5 gap-y-4 @[760px]:grid-cols-1 @[760px]:gap-y-0 @[760px]:divide-y @[760px]:divide-border">
      <Stat
        label={t("usage.page.kpi.sessions")}
        figure={kpis.sessions.toLocaleString(lang)}
        detail={kpis.per_session === null ? "—" : t("usage.page.kpi.perSession", { value: fmtTok(kpis.per_session, lang) })}
        mark={<BarStrip values={page.buckets.map((b) => b.sessions)} color="var(--chart-1)" height={16} current={current} />}
      />
      <Stat
        label={t("usage.page.kpi.cacheHit")}
        title={t("usage.page.kpi.cacheHitTitle")}
        figure={kpis.cache_hit === null ? "—" : fmtPct(kpis.cache_hit, lang)}
        mark={
          <ThinMeter
            fill={kpis.cache_hit === null ? null : kpis.cache_hit * 100}
            color="var(--chart-1)"
            label={t("usage.page.kpi.cacheHit")}
            valueText={kpis.cache_hit === null ? undefined : fmtPct(kpis.cache_hit, lang)}
          />
        }
      />
      <Stat
        label={t("usage.page.kpi.output")}
        figure={fmtTok(kpis.output, lang)}
        detail={t("usage.page.kpi.outputDetail", {
          share: kpis.output_share === null ? "—" : fmtPct(kpis.output_share, lang),
          reasoning: fmtTok(kpis.reasoning, lang),
        })}
        mark={<BarStrip values={page.buckets.map((b) => b.tokens.output)} color="var(--chart-1)" height={16} current={current} />}
      />
      <Stat
        label={t("usage.page.kpi.busiest")}
        figure={busiest ? `${weekdayName(busiest.weekday, lang)} ${hourName(busiest.hour, lang)}` : "—"}
        detail={busiest ? t("usage.page.kpi.busiestDetail", { value: fmtTok(busiest.counted, lang) }) : undefined}
      />
    </dl>
  );
}

function Stat({ label, figure, detail, mark, title }: { label: string; figure: string; detail?: string | undefined; mark?: ReactNode; title?: string }) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5 @[760px]:py-2.5 @[760px]:first:pt-0 @[760px]:last:pb-0" title={title}>
      <dt className="truncate text-fine text-muted-foreground">{label}</dt>
      <dd className="numeral truncate text-heading leading-[1.2] text-foreground">{figure}</dd>
      {detail && <dd className="truncate text-fine text-muted-foreground">{detail}</dd>}
      {mark && <dd className="mt-1">{mark}</dd>}
    </div>
  );
}
