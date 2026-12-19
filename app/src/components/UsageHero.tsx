import { useState } from "react";
import { useT, type TKey } from "../i18n";
import { bucketLabel, fmtTok } from "../lib/format";
import { agentId, type UsageCount, type UsagePage, type UsageRange } from "../types";
import type { TipRow } from "./charts";
import { StackedArea } from "./usage/StackedArea";
import { AgentChip } from "./UsageAgents";
import { agentLabel } from "./UsageHeat";
import { UsageStats, useChangeLine } from "./UsageKpis";
import { UsageRunning } from "./UsageRunning";
import { Segmented, vendorColor } from "./ui";

export const COUNTS: readonly { value: UsageCount; label: TKey; title: TKey; kpi: TKey }[] = [
  { value: "all", label: "usage.page.count.all", title: "usage.page.count.allTitle", kpi: "usage.page.count.allKpi" },
  { value: "no-cache-reads", label: "usage.page.count.noCacheReads", title: "usage.page.count.noCacheReadsTitle", kpi: "usage.page.count.noCacheReadsKpi" },
  { value: "fresh", label: "usage.page.count.fresh", title: "usage.page.count.freshTitle", kpi: "usage.page.count.freshKpi" },
  { value: "output", label: "usage.page.count.output", title: "usage.page.count.outputTitle", kpi: "usage.page.count.outputKpi" },
];

type Chart = "buckets" | "running";

const PER: Record<UsagePage["step"], TKey> = {
  hour: "usage.page.hero.perHour",
  day: "usage.page.hero.perDay",
  month: "usage.page.hero.perMonth",
};

/**
 * The Usage overview card: counted tokens with the change against the period before and
 * the Count preset; one chart, per bucket (stacked by agent) or the running total per
 * agent; the agent chips that switch series; and four stats beside it. Every number
 * comes from Rust (`usage_page.rs`); this lays it out.
 */
export function UsageHero({
  page,
  range,
  count,
  setCount,
  onToggle,
}: {
  page: UsagePage;
  range: UsageRange;
  count: UsageCount;
  setCount: (c: UsageCount) => void;
  onToggle: (id: string) => void;
}) {
  const { t, lang } = useT();
  const [chart, setChart] = useState<Chart>("buckets");
  const change = useChangeLine(page.kpis, range);
  const countKpi = COUNTS.find((c) => c.value === count)?.kpi ?? "usage.page.count.allKpi";
  const shown = page.agents.filter((a) => !a.hidden && a.counted > 0).map((a) => agentId(a.agent));
  const flagged = page.buckets.findIndex((b) => b.current);
  const current = flagged >= 0 ? flagged : Math.max(0, page.buckets.length - 1);
  const tip = (i: number) => {
    const b = page.buckets[i];
    if (!b) return { title: "", rows: [] };
    const rows: TipRow[] = b.agents
      .filter((a) => a.counted > 0)
      .map((a) => ({ key: agentId(a.agent), color: vendorColor(agentId(a.agent)), label: agentLabel(page, agentId(a.agent)), value: fmtTok(a.counted, lang) }));
    return {
      title: bucketLabel(page.step, b.start_ms, lang).long,
      rows,
      total: rows.length > 1 ? ([t("usage.page.total"), fmtTok(b.counted, lang)] as [string, string]) : null,
      empty: t("usage.page.heat.noUse"),
    };
  };

  return (
    <section aria-label={t("usage.page.hero.label")} className="card min-w-0 p-5">
      <div className="grid grid-cols-1 gap-x-7 gap-y-5 @[760px]:grid-cols-[minmax(0,1fr)_200px]">
        <div className="min-w-0">
          <div className="flex flex-wrap items-start gap-x-4 gap-y-3">
            <div className="min-w-0 flex-1">
              <p className="truncate text-meta text-muted-foreground">{t(countKpi)}</p>
              <p className="numeral mt-0.5 text-hero leading-[1.05] text-foreground">{fmtTok(page.kpis.counted, lang)}</p>
              <p className="mt-1 truncate text-fine text-muted-foreground">{change}</p>
            </div>
            <Segmented<UsageCount>
              value={count}
              onChange={setCount}
              label={t("usage.page.controls.count")}
              size="sm"
              options={COUNTS.map((c) => ({ value: c.value, label: t(c.label), title: t(c.title) }))}
            />
          </div>
          <div className="mt-4 mb-2">
            <Segmented<Chart>
              value={chart}
              onChange={setChart}
              label={t("usage.page.hero.chart")}
              size="sm"
              variant="tabs"
              options={[
                { value: "buckets", label: t(PER[page.step]) },
                { value: "running", label: t("usage.page.running.title"), title: t("usage.page.running.sub") },
              ]}
            />
          </div>
          {chart === "buckets" ? (
            <StackedArea
              series={page.agents
                .filter((a) => shown.includes(agentId(a.agent)))
                .map((a) => {
                  const id = agentId(a.agent);
                  return { key: id, color: vendorColor(id), values: page.buckets.map((b) => b.agents.find((x) => agentId(x.agent) === id)?.counted ?? 0) };
                })}
              height={190}
              axisLabel={(v) => fmtTok(v, lang)}
              labels={page.buckets.map((b) => bucketLabel(page.step, b.start_ms, lang).short)}
              emptyText={t("usage.page.running.empty")}
              aria={t("usage.page.hero.aria")}
              tip={tip}
              current={current}
            />
          ) : (
            <UsageRunning page={page} />
          )}
          {page.agents.length > 0 && (
            <div className="mt-3 flex flex-wrap items-center gap-1.5" role="group" aria-label={t("usage.page.controls.agents")}>
              {page.agents.map((c) => (
                <AgentChip key={agentId(c.agent)} card={c} onToggle={() => onToggle(agentId(c.agent))} />
              ))}
            </div>
          )}
        </div>
        <div className="min-w-0">
          <UsageStats page={page} />
        </div>
      </div>
    </section>
  );
}
