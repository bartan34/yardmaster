import { useRef, useState, type PointerEvent } from "react";
import { useT } from "../i18n";
import { fmtPct, fmtTok, hourName, weekdayName } from "../lib/format";
import { agentId, type UsagePage } from "../types";
import { BarStrip, ChartTip } from "./charts";
import { vendorColor } from "./ui";

/** Ramp steps 0–4 as shares of `chart-1` over the surface; step -1 (none) is `muted`. */
const STEPS = [12, 28, 48, 72, 100] as const;
const rampColor = (step: number) =>
  step < 0 ? "var(--muted)" : `color-mix(in oklab, var(--chart-1) ${STEPS[Math.min(4, step)] ?? 100}%, var(--background))`;

/** An agent's card label (`Gemini`), or its id when it has no card. */
export function agentLabel(page: UsagePage, id: string): string {
  return page.agents.find((a) => agentId(a.agent) === id)?.label ?? id;
}

/** "Less ○○○○○ More" under the heatmap's head. */
export function HeatRamp() {
  const { t } = useT();
  return (
    <span className="inline-flex items-center gap-[3px] text-fine text-muted-foreground" aria-hidden>
      {t("usage.page.heat.less")}
      {STEPS.map((_, k) => (
        <i key={k} className="inline-block h-2.5 w-2.5 rounded-full" style={{ background: rampColor(k) }} />
      ))}
      {t("usage.page.heat.more")}
    </span>
  );
}

/**
 * Weekday × hour dot heatmap in local time, Monday first: one round dot per hour on a
 * square-root ramp of `chart-1` (Rust picks each dot's step), hour labels every three
 * hours. Hovering a dot lists that hour's agents.
 */
export function UsageHeat({ page }: { page: UsagePage }) {
  const { t, lang } = useT();
  const plot = useRef<HTMLDivElement>(null);
  const [tip, setTip] = useState<{ x: number; y: number; weekday: number; hour: number } | null>(null);
  const label = (id: string) => agentLabel(page, id);
  const move = (e: PointerEvent<HTMLDivElement>) => {
    const cell = (e.target as HTMLElement).closest<HTMLElement>("[data-cell]");
    const host = plot.current?.getBoundingClientRect();
    if (!cell || !host) {
      setTip(null);
      return;
    }
    const [w, h] = (cell.dataset.cell ?? "").split(":").map(Number);
    setTip({ x: e.clientX - host.left, y: e.clientY - host.top, weekday: w ?? 0, hour: h ?? 0 });
  };
  const cell = tip ? page.heat[tip.weekday]?.cells[tip.hour] : undefined;
  const rows = (cell?.agents ?? [])
    .filter((a) => a.counted > 0)
    .map((a) => ({ key: agentId(a.agent), color: vendorColor(agentId(a.agent)), label: label(agentId(a.agent)), value: fmtTok(a.counted, lang) }));
  return (
    <div ref={plot} className="relative" onPointerMove={move} onPointerLeave={() => setTip(null)}>
      <div className="grid gap-[3px] [grid-template-columns:34px_repeat(24,minmax(0,1fr))]">
        <span />
        {Array.from({ length: 24 }, (_, h) => (
          <span key={h} className="h-3.5 overflow-visible font-mono text-badge whitespace-nowrap text-muted-foreground">
            {h % 3 === 0 ? hourName(h, lang).slice(0, 2) : ""}
          </span>
        ))}
        {page.heat.map((row) => [
          <span key={`l${row.weekday}`} className="self-center truncate pr-1.5 font-mono text-badge text-muted-foreground">
            {weekdayName(row.weekday, lang)}
          </span>,
          ...row.cells.map((c) => (
            <span
              key={`${row.weekday}:${c.hour}`}
              data-cell={`${row.weekday}:${c.hour}`}
              aria-label={`${weekdayName(row.weekday, lang)} ${hourName(c.hour, lang)} ${fmtTok(c.counted, lang)}`}
              className="aspect-square rounded-full outline-offset-1 hover:outline-[1.5px] hover:outline-foreground"
              style={{ background: rampColor(c.step) }}
            />
          )),
        ])}
      </div>
      {tip && cell && (
        <ChartTip
          plot={plot}
          x={tip.x}
          y={tip.y}
          title={`${weekdayName(tip.weekday, lang)} ${hourName(tip.hour, lang)}–${hourName((tip.hour + 1) % 24, lang)}`}
          rows={rows.length > 0 ? rows : [{ key: "none", color: "var(--track)", label: t("usage.page.heat.noUse"), value: "0" }]}
          total={rows.length > 1 ? [t("usage.page.total"), fmtTok(cell.counted, lang)] : null}
        />
      )}
    </div>
  );
}

/** The top seven folders: name, a 90 px bar strip in the lead agent's colour, cache share, and tokens. */
export function UsageProjects({ page }: { page: UsagePage }) {
  const { t, lang } = useT();
  const rows = page.projects.slice(0, 7);
  if (rows.length === 0) return <p className="text-meta text-muted-foreground">{t("usage.page.projects.none")}</p>;
  return (
    <div className="flex flex-col">
      {rows.map((p) => (
        <div
          key={p.key}
          className="grid items-center gap-2.5 border-b border-border py-2 text-ui [grid-template-columns:minmax(0,1fr)_90px_52px_56px]"
          title={[p.detail, ...p.agents.filter((a) => a.counted > 0).map((a) => `${agentLabel(page, agentId(a.agent))} ${fmtTok(a.counted, lang)}`)]
            .filter(Boolean)
            .join(" · ")}
        >
          <span className={`truncate ${p.key ? "text-foreground" : "text-muted-foreground"}`}>{p.label}</span>
          <BarStrip values={p.series} color={vendorColor(agentId(p.lead))} height={20} width={90} />
          <span className="tnum text-right font-mono text-fine text-muted-foreground">{p.cache_hit === null ? "—" : fmtPct(p.cache_hit, lang)}</span>
          <span className="tnum text-right font-mono text-foreground">{fmtTok(p.counted, lang)}</span>
        </div>
      ))}
    </div>
  );
}
