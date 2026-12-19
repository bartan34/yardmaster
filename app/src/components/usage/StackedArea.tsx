import { useId, useRef, useState } from "react";
import { ChartTip, monotonePath, niceScale, useWidth, type Point, type TipContent } from "../charts";

/*
  Stacked area: one band per series, bottom-up, smoothed with the same monotone curve as
  `Curves`. Each band is the series' colour washed at 30 % with a 1.5 px line on its top
  edge, so two neighbours never read as one. A crosshair snaps to a bucket and the
  tooltip `tip` describes it. Generic enough for `charts.tsx` (Usage hero, Now).
*/

export interface AreaSeries {
  key: string;
  /** A data token: `var(--vendor-claude)`. */
  color: string;
  values: readonly number[];
}

const AXIS_LEFT = 46;
const PLOT_TOP = 6;

export function StackedArea({
  series,
  height,
  axisLabel,
  labels,
  emptyText,
  aria,
  tip,
  current,
}: {
  /** Bottom band first. */
  series: readonly AreaSeries[];
  height: number;
  axisLabel: (v: number) => string;
  /** Short label per bucket; the first, middle, and last are drawn under the plot. */
  labels: readonly string[];
  emptyText: string;
  aria: string;
  tip: (index: number) => TipContent;
  /** The bucket holding now: a small dot on the top edge. */
  current?: number | undefined;
}) {
  const plot = useRef<HTMLDivElement>(null);
  const width = useWidth(plot);
  const gid = useId();
  const [hover, setHover] = useState<{ i: number; x: number; y: number } | null>(null);
  const n = labels.length;
  const W = Math.max(260, width);
  const tops: number[][] = [];
  let acc = new Array<number>(n).fill(0);
  for (const s of series) {
    acc = acc.map((a, i) => a + Math.max(0, s.values[i] ?? 0));
    tops.push(acc);
  }
  const total = tops[tops.length - 1] ?? new Array<number>(n).fill(0);
  const peak = Math.max(0, ...total);
  const scale = niceScale(peak, 3);
  const x = (i: number) => AXIS_LEFT + (n < 2 ? (W - AXIS_LEFT) / 2 : (i * (W - AXIS_LEFT - 2)) / (n - 1));
  const y = (v: number) => PLOT_TOP + (height - PLOT_TOP) - (v / scale.max) * (height - PLOT_TOP);
  const line = (vals: readonly number[]): Point[] => vals.map((v, i) => ({ x: x(i), y: y(v) }));
  const move = (clientX: number, clientY: number) => {
    const r = plot.current?.getBoundingClientRect();
    if (!r || n === 0) return;
    const lx = Math.min(W, Math.max(AXIS_LEFT, clientX - r.left));
    const i = n < 2 ? 0 : Math.min(n - 1, Math.max(0, Math.round(((lx - AXIS_LEFT) / (W - AXIS_LEFT - 2)) * (n - 1))));
    setHover({ i, x: clientX - r.left, y: clientY - r.top });
  };
  const content = hover ? tip(hover.i) : null;
  const now = current ?? n - 1;
  return (
    <div ref={plot} className="relative" onPointerMove={(e) => move(e.clientX, e.clientY)} onPointerLeave={() => setHover(null)}>
      {width > 0 && (
        <svg width={W} height={height} viewBox={`0 0 ${W} ${height}`} role="img" aria-label={aria} className="block overflow-visible">
          {scale.ticks.map((t) => (
            <g key={t}>
              <line x1={AXIS_LEFT} x2={W} y1={y(t) + 0.5} y2={y(t) + 0.5} style={{ stroke: "var(--border)", strokeDasharray: t === 0 ? undefined : "2 3" }} />
              <text x={AXIS_LEFT - 8} y={y(t) + 3.5} textAnchor="end" className="fill-muted-foreground font-mono text-badge">
                {axisLabel(t)}
              </text>
            </g>
          ))}
          {peak === 0 ? (
            <text x={AXIS_LEFT + (W - AXIS_LEFT) / 2} y={height / 2} textAnchor="middle" className="fill-muted-foreground text-meta">
              {emptyText}
            </text>
          ) : (
            series.map((s, k) => {
              const top = tops[k] ?? [];
              const below = k === 0 ? new Array<number>(n).fill(0) : (tops[k - 1] ?? []);
              const upper = line(top);
              const lower = line(below).reverse();
              const upperPath = monotonePath(upper);
              // The band: the top curve, then straight back along the band below (reversed).
              const lowerPath = monotonePath(lower).replace(/^M/, "L");
              const id = `${gid}-${k}`;
              return (
                <g key={s.key}>
                  <defs>
                    <linearGradient id={id} x1="0" x2="0" y1="0" y2="1">
                      <stop offset="0%" stopColor={s.color} stopOpacity={0.42} />
                      <stop offset="100%" stopColor={s.color} stopOpacity={0.22} />
                    </linearGradient>
                  </defs>
                  <path d={`${upperPath}${lowerPath}Z`} style={{ fill: `url(#${id})` }} />
                  <path d={upperPath} fill="none" strokeWidth={1.5} strokeLinejoin="round" style={{ stroke: s.color }} />
                </g>
              );
            })
          )}
          {peak > 0 && n > 0 && <circle cx={x(now)} cy={y(total[now] ?? 0)} r={2.6} style={{ fill: "var(--foreground)" }} />}
          {hover && peak > 0 && (
            <line x1={x(hover.i) + 0.5} x2={x(hover.i) + 0.5} y1={PLOT_TOP} y2={height} pointerEvents="none" style={{ stroke: "var(--soft-foreground)", strokeDasharray: "2 3" }} />
          )}
        </svg>
      )}
      <div className="mt-1.5 flex justify-between font-mono text-badge text-muted-foreground" style={{ paddingLeft: AXIS_LEFT }}>
        <span>{labels[0] ?? ""}</span>
        <span>{n > 2 ? (labels[Math.floor((n - 1) / 2)] ?? "") : ""}</span>
        <span>{n > 1 ? (labels[n - 1] ?? "") : ""}</span>
      </div>
      {hover && content && (
        <ChartTip plot={plot} x={hover.x} y={hover.y} title={content.title} rows={content.rows} total={content.total} notes={content.notes} empty={content.empty} />
      )}
    </div>
  );
}
