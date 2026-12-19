import { useRef, useState } from "react";
import { useT } from "../i18n";
import { bucketLabel, fmtTok } from "../lib/format";
import { agentId, type UsagePage } from "../types";
import { ChartTip, monotonePath, niceScale, useWidth } from "./charts";
import { vendorColor } from "./ui";

const HEIGHT = 190;
/** Room for the value axis on the left. */
const LEFT = 46;
const TOP = 8;

/**
 * Running total per agent: one monotone curve per shown agent with use (1.5 px, its
 * vendor colour, no fill), 1-2-5 ticks on the left, first, middle, and last bucket
 * under it, and a crosshair that snaps to a bucket and lists every curve there.
 */
export function UsageRunning({ page }: { page: UsagePage }) {
  const { t, lang } = useT();
  const plot = useRef<HTMLDivElement>(null);
  const width = useWidth(plot);
  const [hover, setHover] = useState<{ i: number; x: number; y: number } | null>(null);
  const n = page.buckets.length;
  const series = page.running;
  const peak = Math.max(0, ...series.flatMap((s) => s.values));
  const scale = niceScale(peak, 4);
  const W = Math.max(280, width);
  const x = (i: number) => LEFT + (n < 2 ? 0 : (i * (W - LEFT - 2)) / (n - 1));
  const y = (v: number) => TOP + (HEIGHT - TOP) - (v / scale.max) * (HEIGHT - TOP);
  const sum = (values: readonly number[]) => values[values.length - 1] ?? 0;
  const labels = page.buckets.map((b) => bucketLabel(page.step, b.start_ms, lang));
  const move = (clientX: number, clientY: number) => {
    const r = plot.current?.getBoundingClientRect();
    if (!r || n === 0 || series.length === 0) return;
    const lx = Math.min(W, Math.max(LEFT, clientX - r.left));
    const i = Math.min(n - 1, Math.max(0, Math.round(((lx - LEFT) / (W - LEFT - 2)) * (n - 1))));
    setHover({ i, x: clientX - r.left, y: clientY - r.top });
  };
  const at = hover?.i ?? 0;
  return (
    <div ref={plot} className="relative" onPointerMove={(e) => move(e.clientX, e.clientY)} onPointerLeave={() => setHover(null)}>
      {width > 0 && (
        <svg width={W} height={HEIGHT} viewBox={`0 0 ${W} ${HEIGHT}`} role="img" aria-label={t("usage.page.running.aria")} className="block overflow-visible">
          {scale.ticks.map((tick) => (
            <text key={tick} x={LEFT - 8} y={y(tick) + 3.5} textAnchor="end" className="fill-muted-foreground font-mono text-badge">
              {tick === 0 ? "0" : fmtTok(tick, lang)}
            </text>
          ))}
          <line x1={LEFT} x2={W} y1={HEIGHT - 0.5} y2={HEIGHT - 0.5} style={{ stroke: "var(--border)" }} />
          {(series.length === 0 || peak === 0) && (
            <text x={LEFT + (W - LEFT) / 2} y={HEIGHT / 2} textAnchor="middle" className="fill-muted-foreground text-meta">
              {t("usage.page.running.empty")}
            </text>
          )}
          {[...series]
            .sort((a, b) => sum(b.values) - sum(a.values))
            .map((s) => (
              <path
                key={agentId(s.agent)}
                d={monotonePath(s.values.map((v, i) => ({ x: x(i), y: y(v) })))}
                fill="none"
                strokeWidth={1.5}
                strokeLinejoin="round"
                strokeLinecap="round"
                style={{ stroke: vendorColor(agentId(s.agent)) }}
              />
            ))}
          {hover && (
            <g>
              <line x1={x(at)} x2={x(at)} y1={TOP} y2={HEIGHT} strokeWidth={1} style={{ stroke: "var(--muted-foreground)" }} />
              {series.map((s) => (
                <circle
                  key={agentId(s.agent)}
                  cx={x(at)}
                  cy={y(s.values[at] ?? 0)}
                  r={3.5}
                  strokeWidth={2}
                  style={{ fill: "var(--background)", stroke: vendorColor(agentId(s.agent)) }}
                />
              ))}
            </g>
          )}
        </svg>
      )}
      <div className="mt-1.5 flex justify-between font-mono text-badge text-muted-foreground" style={{ paddingLeft: LEFT }}>
        <span>{labels[0]?.short ?? ""}</span>
        <span>{labels[Math.floor((n - 1) / 2)]?.short ?? ""}</span>
        <span>{labels[n - 1]?.short ?? ""}</span>
      </div>
      {hover && series.length > 0 && (
        <ChartTip
          plot={plot}
          x={hover.x}
          y={hover.y}
          title={t("usage.page.running.upTo", { when: labels[at]?.long ?? "" })}
          rows={series.map((s) => ({
            key: agentId(s.agent),
            color: vendorColor(agentId(s.agent)),
            label: s.label,
            value: fmtTok(s.values[at] ?? 0, lang),
          }))}
          total={series.length > 1 ? [t("usage.page.total"), fmtTok(series.reduce((a, s) => a + (s.values[at] ?? 0), 0), lang)] : null}
        />
      )}
    </div>
  );
}
