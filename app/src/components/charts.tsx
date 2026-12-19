import { useId, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";

/*
  Small hand-made SVG chart primitives for the Usage page (docs/design.md § Data):
  a bar strip (sparkline), a thin limit meter with a pace tick, a tooltip that flips at
  the plot's edges, the maths behind the running-total curves, and, for the Prices
  page, stacked columns with comparison ticks and smoothed curves with an optional
  band between two of them. No chart library.

  Studio marks: bars and column tops round by 2.5 px, older buckets at 45 %, meters
  with round ends (4 px in cards, 6 px for a featured limit, 2 px in dense rows),
  curves 2 px with an optional gradient wash, tooltips on glass.
*/

/** Radius of a bar's or column's top corners. */
const BAR_R = 2.5;

/** A bar from (x, y) `w` wide and `h` tall with only its top corners rounded by `r`. */
function topRounded(x: number, y: number, w: number, h: number, r: number): string {
  const rr = Math.min(r, w / 2, h);
  const f = (v: number) => v.toFixed(2);
  if (rr <= 0.2) return `M${f(x)},${f(y)}H${f(x + w)}V${f(y + h)}H${f(x)}Z`;
  return `M${f(x)},${f(y + h)}V${f(y + rr)}Q${f(x)},${f(y)} ${f(x + rr)},${f(y)}H${f(x + w - rr)}Q${f(x + w)},${f(y)} ${f(x + w)},${f(y + rr)}V${f(y + h)}Z`;
}

/** Width of `ref`'s element, kept current with a ResizeObserver; 0 until measured. */
export function useWidth<T extends HTMLElement>(ref: RefObject<T | null>): number {
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    setWidth(el.clientWidth);
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, [ref]);
  return width;
}

export interface Point {
  x: number;
  y: number;
}

/**
 * An SVG path through `pts` by monotone cubic interpolation (Fritsch–Carlson), so a
 * smoothed curve never overshoots below zero or above a peak. Adapted from T3 Code's
 * UsageProviderChart.tsx (github.com/pingdotgg/t3code, MIT License, Copyright (c) 2026
 * T3 Tools Inc.).
 */
export function monotonePath(pts: readonly Point[]): string {
  const n = pts.length;
  const first = pts[0];
  if (!first) return "";
  if (n === 1) return `M${first.x},${first.y}`;
  const at = (i: number): Point => pts[i] ?? first;
  const slope: number[] = [];
  for (let i = 0; i < n - 1; i++) {
    const dx = at(i + 1).x - at(i).x;
    slope.push(dx === 0 ? 0 : (at(i + 1).y - at(i).y) / dx);
  }
  const s = (i: number) => slope[i] ?? 0;
  const m: number[] = new Array<number>(n).fill(0);
  m[0] = s(0);
  m[n - 1] = s(n - 2);
  for (let i = 1; i < n - 1; i++) m[i] = s(i - 1) * s(i) <= 0 ? 0 : (s(i - 1) + s(i)) / 2;
  for (let i = 0; i < n - 1; i++) {
    if (s(i) === 0) {
      m[i] = 0;
      m[i + 1] = 0;
      continue;
    }
    const a = (m[i] ?? 0) / s(i);
    const b = (m[i + 1] ?? 0) / s(i);
    const mag = a * a + b * b;
    if (mag > 9) {
      const k = 3 / Math.sqrt(mag);
      m[i] = k * a * s(i);
      m[i + 1] = k * b * s(i);
    }
  }
  let d = `M${first.x.toFixed(2)},${first.y.toFixed(2)}`;
  for (let i = 0; i < n - 1; i++) {
    const p = at(i);
    const q = at(i + 1);
    const dx = q.x - p.x;
    d += ` C${(p.x + dx / 3).toFixed(2)},${(p.y + ((m[i] ?? 0) * dx) / 3).toFixed(2)} ${(q.x - dx / 3).toFixed(2)},${(q.y - ((m[i + 1] ?? 0) * dx) / 3).toFixed(2)} ${q.x.toFixed(2)},${q.y.toFixed(2)}`;
  }
  return d;
}

/** 1-2-5 ticks from 0 over `peak`: `{ max: 50, ticks: [0, 10, 20, 30, 40, 50] }`. */
export function niceScale(peak: number, count = 4): { max: number; ticks: number[] } {
  if (peak <= 0) return { max: 1, ticks: [0] };
  const raw = peak / count;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const n = raw / mag;
  const step = (n > 5 ? 10 : n > 2 ? 5 : n > 1 ? 2 : 1) * mag;
  const max = Math.ceil(peak / step) * step;
  const ticks: number[] = [];
  for (let v = 0; v <= max + step * 1e-6; v += step) ticks.push(v);
  return { max, ticks };
}

/**
 * Bar-strip sparkline: one thin bar per bucket on a hairline baseline, tops rounded, the
 * current bucket in full colour and the others at 45 %; while one is marked, it is full and the
 * rest drop to 25 %. Measures its own width; `onMark` reports the bucket under the
 * pointer (null on leave).
 */
export function BarStrip({
  values,
  color,
  height,
  width,
  current,
  peak: shared,
  marked = null,
  onMark,
}: {
  values: readonly number[];
  /** A data token: `var(--vendor-claude)`. */
  color: string;
  height: number;
  /** Fixed width; omitted, the strip fills its parent. */
  width?: number;
  /** The bucket holding now; defaults to the last. */
  current?: number | undefined;
  /** The tallest value the scale fits, shared by strips set side by side; defaults to this strip's own. */
  peak?: number | undefined;
  marked?: number | null;
  onMark?: (index: number | null) => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const measured = useWidth(box);
  const w = width ?? measured;
  const n = values.length;
  const peak = Math.max(1, shared ?? 0, ...values);
  const slot = w / Math.max(1, n);
  const bw = Math.max(0.8, slot - (slot > 5 ? 2 : slot > 2.5 ? 0.9 : 0.4));
  const now = current ?? n - 1;
  const opacity = (i: number) => (marked === null ? (i === now ? 1 : 0.45) : i === marked ? 1 : 0.25);
  const pick = (clientX: number) => {
    const r = box.current?.getBoundingClientRect();
    if (!r || r.width === 0 || n === 0) return;
    onMark?.(Math.max(0, Math.min(n - 1, Math.floor(((clientX - r.left) / r.width) * n))));
  };
  return (
    <div
      ref={box}
      className="relative"
      style={{ height, width: width ?? "100%" }}
      onPointerMove={onMark ? (e) => pick(e.clientX) : undefined}
      onPointerLeave={onMark ? () => onMark(null) : undefined}
    >
      {w > 0 && (
        <svg width={w} height={height} viewBox={`0 0 ${w} ${height}`} aria-hidden className="block overflow-visible">
          {values.map((v, i) => {
            const h = v > 0 ? Math.max(1.5, (v / peak) * (height - 2)) : 0;
            return (
              <path
                key={i}
                d={topRounded(i * slot + (slot - bw) / 2, height - 1 - h, bw, h, BAR_R)}
                style={{ fill: color, opacity: opacity(i), transition: "opacity 120ms" }}
              />
            );
          })}
          <line x1={0} x2={w} y1={height - 0.5} y2={height - 0.5} style={{ stroke: "var(--border)" }} />
        </svg>
      )}
    </div>
  );
}

/** Meter thickness: 2 px in dense rows, 4 px in cards (default), 6 px for a featured limit. */
export type MeterThickness = 2 | 4 | 6;
const METER_H: Record<MeterThickness, string> = { 2: "h-[2px]", 4: "h-1", 6: "h-1.5" };

/**
 * A limit as a line with round ends: the fill in the level's colour (clamped at 100 %, the
 * words carry anything past it) on the track, and a 2 px `soft-foreground` pace tick
 * overhanging it by 3 px. `fill` null draws an empty track (no reading).
 */
export function ThinMeter({
  fill,
  color,
  marker,
  label,
  valueText,
  markerTitle,
  thickness = 4,
}: {
  fill: number | null;
  color: string;
  marker?: number | null | undefined;
  label: string;
  valueText?: string | undefined;
  markerTitle?: string | undefined;
  thickness?: MeterThickness;
}) {
  const p = fill === null ? 0 : Math.min(100, Math.max(0, fill));
  return (
    <div
      role={fill === null ? undefined : "meter"}
      aria-label={label}
      aria-valuemin={fill === null ? undefined : 0}
      aria-valuemax={fill === null ? undefined : 100}
      aria-valuenow={fill === null ? undefined : Math.round(p)}
      aria-valuetext={valueText}
      className={`relative ${METER_H[thickness]} rounded-full bg-track ${fill === null ? "opacity-60" : ""}`}
    >
      {p > 0 && <div className="absolute inset-y-0 left-0 rounded-full" style={{ width: `${Math.max(p, 1.5)}%`, background: color }} />}
      {marker !== null && marker !== undefined && (
        <span
          title={markerTitle}
          className="absolute -top-[3px] -bottom-[3px] w-[2px] -translate-x-1/2 rounded-full bg-soft-foreground"
          style={{ left: `${Math.min(100, Math.max(0, marker))}%` }}
        />
      )}
    </div>
  );
}

export interface TipRow {
  key: string;
  /** A data token for the dot. */
  color: string;
  label: string;
  value: string;
  /** A square mark instead of a dot (token kinds, which are not series of their own). */
  square?: boolean;
}

/**
 * A chart tooltip inside a `relative` plot: beside the pointer at (`x`, `y`) in the
 * plot's coordinates, flipped to the other side at the plot's right or bottom edge
 * (T3 Code's rule, github.com/pingdotgg/t3code, MIT License). Never takes the pointer.
 */
export function ChartTip({
  x,
  y,
  title,
  rows,
  total,
  notes,
  empty,
  plot,
}: {
  x: number;
  y: number;
  title: string;
  rows: readonly TipRow[];
  /** A total line under the rows: `[label, value]`. */
  total?: [string, string] | null | undefined;
  /** Quiet lines under the total, without a mark: `[label, value]`. */
  notes?: readonly (readonly [string, string])[] | undefined;
  /** Said instead of the rows when there are none. */
  empty?: string | undefined;
  plot: RefObject<HTMLElement | null>;
}) {
  const tip = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  useLayoutEffect(() => {
    const el = tip.current;
    const host = plot.current;
    if (!el || !host) return;
    const gap = 14;
    const w = el.offsetWidth;
    const h = el.offsetHeight;
    const pw = host.clientWidth;
    const ph = host.clientHeight;
    let left = x + gap + w <= pw ? x + gap : x - gap - w;
    let top = y + gap + h <= ph ? y + gap : y - gap - h;
    left = Math.min(Math.max(0, left), Math.max(0, pw - w));
    top = Math.min(Math.max(-8, top), Math.max(0, ph - h));
    setPos((prev) => (prev && prev.left === left && prev.top === top ? prev : { left, top }));
  }, [x, y, title, rows, plot]);
  return (
    <div
      ref={tip}
      role="tooltip"
      className="glass-sm pointer-events-none absolute z-10 min-w-[168px] rounded-md px-3 py-2 text-fine"
      style={{
        left: pos?.left ?? x,
        top: pos?.top ?? y,
        visibility: pos ? "visible" : "hidden",
      }}
    >
      <p className="mb-1 text-muted-foreground">{title}</p>
      {rows.length === 0 && empty && <p className="text-muted-foreground">{empty}</p>}
      {rows.map((r) => (
        <TipLine
          key={r.key}
          label={r.label}
          value={r.value}
          mark={<span aria-hidden className={`h-2 w-2 shrink-0 ${r.square ? "rounded-[2px]" : "rounded-full"}`} style={{ background: r.color }} />}
        />
      ))}
      {total && (
        <div className="mt-1 border-t border-border pt-1">
          <TipLine label={total[0]} value={total[1]} quiet />
        </div>
      )}
      {notes && notes.length > 0 && (
        <div className={total ? "" : "mt-1 border-t border-border pt-1"}>
          {notes.map(([label, value]) => (
            <TipLine key={label} label={label} value={value} quiet />
          ))}
        </div>
      )}
    </div>
  );
}

/** One coloured part of a stacked column. */
export interface StackPart {
  key: string;
  color: string;
  value: number;
}

/** What a chart's tooltip shows for one bucket. */
export interface TipContent {
  title: string;
  rows: readonly TipRow[];
  total?: [string, string] | null;
  notes?: readonly (readonly [string, string])[];
  empty?: string;
}

/** Room for the value axis on the left of the column and curve charts. */
const AXIS_LEFT = 46;
const PLOT_TOP = 6;

function AxisTicks({ ticks, y, width, label }: { ticks: readonly number[]; y: (v: number) => number; width: number; label: (v: number) => string }) {
  return (
    <>
      {ticks.map((t) => (
        <g key={t}>
          <line
            x1={AXIS_LEFT}
            x2={width}
            y1={y(t) + 0.5}
            y2={y(t) + 0.5}
            style={{ stroke: "var(--border)", strokeDasharray: t === 0 ? undefined : "2 3" }}
          />
          <text x={AXIS_LEFT - 8} y={y(t) + 3.5} textAnchor="end" className="fill-muted-foreground font-mono text-badge">
            {label(t)}
          </text>
        </g>
      ))}
    </>
  );
}

function XLabels({ labels, top }: { labels: readonly string[]; top: number }) {
  const n = labels.length;
  return (
    <div className="flex justify-between font-mono text-badge text-muted-foreground" style={{ paddingLeft: AXIS_LEFT, marginTop: top }}>
      <span>{labels[0] ?? ""}</span>
      <span>{n > 2 ? (labels[Math.floor((n - 1) / 2)] ?? "") : ""}</span>
      <span>{n > 1 ? (labels[n - 1] ?? "") : ""}</span>
    </div>
  );
}

/**
 * Stacked columns on a value axis: one column per bucket, its parts bottom-up, the
 * current bucket at full strength and the rest a step back; hovering one dims the
 * others and opens the tooltip `tip` describes. `ticks` draws a short 1.5 px ink line
 * per bucket (a comparison value); `marks` puts a hollow dot under a column (for
 * example, tokens without a price in it).
 */
export function StackedColumns({
  stacks,
  ticks = null,
  marks = null,
  current,
  height,
  axisLabel,
  labels,
  emptyText,
  aria,
  tip,
}: {
  stacks: readonly (readonly StackPart[])[];
  ticks?: readonly (number | null)[] | null;
  marks?: readonly boolean[] | null;
  current: number;
  height: number;
  axisLabel: (v: number) => string;
  /** Short label per bucket; the first, middle, and last are drawn under the plot. */
  labels: readonly string[];
  emptyText: string;
  aria: string;
  tip: (index: number) => TipContent;
}) {
  const plot = useRef<HTMLDivElement>(null);
  const width = useWidth(plot);
  const [hover, setHover] = useState<{ i: number; x: number; y: number } | null>(null);
  const n = stacks.length;
  const W = Math.max(280, width);
  const sums = stacks.map((parts) => parts.reduce((s, p) => s + Math.max(0, p.value), 0));
  const peak = Math.max(0, ...sums);
  const scale = niceScale(Math.max(peak, ...(ticks ?? []).map((v) => v ?? 0)), 3);
  const slot = (W - AXIS_LEFT) / Math.max(1, n);
  const bw = Math.max(1, slot - (slot > 8 ? 3 : slot > 4 ? 1.5 : 0.6));
  const y = (v: number) => PLOT_TOP + (height - PLOT_TOP) - (v / scale.max) * (height - PLOT_TOP);
  const rest = (i: number) => (hover ? (i === hover.i ? 1 : 0.3) : i === current ? 1 : 0.85);
  const move = (clientX: number, clientY: number) => {
    const r = plot.current?.getBoundingClientRect();
    if (!r || n === 0) return;
    const i = Math.max(0, Math.min(n - 1, Math.floor(((clientX - r.left - AXIS_LEFT) / (W - AXIS_LEFT)) * n)));
    setHover({ i, x: clientX - r.left, y: clientY - r.top });
  };
  const content = hover ? tip(hover.i) : null;
  const anyMark = marks?.some(Boolean) ?? false;
  return (
    <div ref={plot} className="relative" onPointerMove={(e) => move(e.clientX, e.clientY)} onPointerLeave={() => setHover(null)}>
      {width > 0 && (
        <svg width={W} height={height} viewBox={`0 0 ${W} ${height}`} role="img" aria-label={aria} className="block overflow-visible">
          <AxisTicks ticks={scale.ticks} y={y} width={W} label={(v) => axisLabel(v)} />
          {peak === 0 && (
            <text x={AXIS_LEFT + (W - AXIS_LEFT) / 2} y={height / 2} textAnchor="middle" className="fill-muted-foreground text-meta">
              {emptyText}
            </text>
          )}
          {stacks.map((parts, i) => {
            const x0 = AXIS_LEFT + i * slot + (slot - bw) / 2;
            let base = 0;
            return (
              <g key={i} style={{ opacity: rest(i), transition: "opacity 120ms" }}>
                {parts.map((p) => {
                  if (p.value <= 0) return null;
                  const y1 = y(base + p.value);
                  const y0 = y(base);
                  base += p.value;
                  const top = base >= (sums[i] ?? 0) - 1e-9;
                  const h = Math.max(0.8, y0 - y1 - (top ? 0 : 1));
                  return <path key={p.key} d={topRounded(x0, y1, bw, h, top ? BAR_R : 0)} style={{ fill: p.color }} />;
                })}
                {marks?.[i] && <circle cx={x0 + bw / 2} cy={height + 5} r={1.6} strokeWidth={1} style={{ fill: "none", stroke: "var(--muted-foreground)" }} />}
              </g>
            );
          })}
          {ticks?.map((v, i) => {
            if (v === null || v <= 0) return null;
            const x0 = AXIS_LEFT + i * slot + (slot - bw) / 2;
            return (
              <line
                key={i}
                x1={x0}
                x2={x0 + bw}
                y1={y(v) + 0.5}
                y2={y(v) + 0.5}
                strokeWidth={1.5}
                pointerEvents="none"
                style={{ stroke: "var(--foreground)", opacity: 0.55 }}
              />
            );
          })}
        </svg>
      )}
      <XLabels labels={labels} top={anyMark ? 10 : 6} />
      {hover && content && (
        <ChartTip
          plot={plot}
          x={hover.x}
          y={hover.y}
          title={content.title}
          rows={content.rows}
          total={content.total}
          notes={content.notes}
          empty={content.empty}
        />
      )}
    </div>
  );
}

/** One curve of `Curves`. */
export interface CurveSeries {
  key: string;
  label: string;
  values: readonly number[];
  color: string;
  /** Stroke width; 2 when omitted. */
  width?: number;
  /** An SVG dash pattern: "4 4". */
  dash?: string;
  /** A wash of the colour under the curve, 22 % at the top fading to nothing. */
  area?: boolean;
}

/**
 * Smoothed curves (monotone) on a value axis, the first series ending in a dot; `band`
 * fills between the first two in that colour at 22 %. A crosshair snaps to a bucket
 * and the tooltip lists every curve there, plus the lines `notes` adds.
 */
export function Curves({
  series,
  band = null,
  height,
  axisLabel,
  valueLabel,
  labels,
  titles,
  emptyText,
  aria,
  notes,
}: {
  series: readonly CurveSeries[];
  band?: string | null;
  height: number;
  axisLabel: (v: number) => string;
  valueLabel: (v: number) => string;
  labels: readonly string[];
  /** Tooltip title per bucket. */
  titles: readonly string[];
  emptyText: string;
  aria: string;
  notes?: (index: number) => readonly (readonly [string, string])[];
}) {
  const plot = useRef<HTMLDivElement>(null);
  const width = useWidth(plot);
  const [hover, setHover] = useState<{ i: number; x: number; y: number } | null>(null);
  const n = labels.length;
  const W = Math.max(260, width);
  const peak = Math.max(0, ...series.flatMap((s) => s.values));
  const scale = niceScale(peak, 3);
  const x = (i: number) => AXIS_LEFT + (n < 2 ? 0 : (i * (W - AXIS_LEFT - 2)) / (n - 1));
  const y = (v: number) => PLOT_TOP + (height - PLOT_TOP) - (v / scale.max) * (height - PLOT_TOP);
  const paths = series.map((s) => monotonePath(s.values.map((v, i) => ({ x: x(i), y: y(v) }))));
  const move = (clientX: number, clientY: number) => {
    const r = plot.current?.getBoundingClientRect();
    if (!r || n === 0) return;
    const lx = Math.min(W, Math.max(AXIS_LEFT, clientX - r.left));
    const i = Math.min(n - 1, Math.max(0, Math.round(((lx - AXIS_LEFT) / (W - AXIS_LEFT - 2)) * (n - 1))));
    setHover({ i, x: clientX - r.left, y: clientY - r.top });
  };
  const first = series[0];
  const second = series[1];
  const lower =
    band && second && peak > 0
      ? [...second.values]
          .map((v, i) => ({ x: x(i), y: y(v) }))
          .reverse()
          .map((p) => `${p.x.toFixed(2)},${p.y.toFixed(2)}`)
          .join(" L")
      : null;
  const at = hover?.i ?? 0;
  const uid = useId().replace(/:/g, "");
  return (
    <div ref={plot} className="relative" onPointerMove={(e) => move(e.clientX, e.clientY)} onPointerLeave={() => setHover(null)}>
      {width > 0 && (
        <svg width={W} height={height} viewBox={`0 0 ${W} ${height}`} role="img" aria-label={aria} className="block overflow-visible">
          <AxisTicks ticks={scale.ticks} y={y} width={W} label={(v) => axisLabel(v)} />
          {peak === 0 && (
            <text x={AXIS_LEFT + (W - AXIS_LEFT) / 2} y={height / 2} textAnchor="middle" className="fill-muted-foreground text-meta">
              {emptyText}
            </text>
          )}
          <defs>
            {series.map((s, j) =>
              s.area ? (
                <linearGradient key={s.key} id={`${uid}-${j}`} x1="0" x2="0" y1="0" y2="1">
                  <stop offset="0" style={{ stopColor: s.color, stopOpacity: 0.22 }} />
                  <stop offset="1" style={{ stopColor: s.color, stopOpacity: 0 }} />
                </linearGradient>
              ) : null,
            )}
          </defs>
          {lower && paths[0] && <path d={`${paths[0]} L${lower} Z`} style={{ fill: band ?? undefined, fillOpacity: 0.22, stroke: "none" }} />}
          {series.map((s, j) => (
            <g key={s.key}>
              {s.area && peak > 0 && (
                <path d={`${paths[j] ?? ""} L${x(n - 1)},${height} L${x(0)},${height} Z`} style={{ fill: `url(#${uid}-${j})` }} />
              )}
              <path
                d={paths[j] ?? ""}
                fill="none"
                strokeWidth={s.width ?? 2}
                strokeLinejoin="round"
                strokeLinecap="round"
                style={{ stroke: s.color, strokeDasharray: s.dash }}
              />
            </g>
          ))}
          {first && peak > 0 && n > 0 && <circle cx={x(n - 1)} cy={y(first.values[n - 1] ?? 0)} r={3} style={{ fill: first.color }} />}
          {hover && (
            <g>
              <line x1={x(at)} x2={x(at)} y1={PLOT_TOP} y2={height} strokeWidth={1} style={{ stroke: "var(--muted-foreground)", strokeDasharray: "2 2" }} />
              {series.map((s) => (
                <circle key={s.key} cx={x(at)} cy={y(s.values[at] ?? 0)} r={3.2} strokeWidth={1.5} style={{ fill: s.color, stroke: "var(--card)" }} />
              ))}
            </g>
          )}
        </svg>
      )}
      <XLabels labels={labels} top={6} />
      {hover && (
        <ChartTip
          plot={plot}
          x={hover.x}
          y={hover.y}
          title={titles[at] ?? ""}
          rows={series.map((s) => ({ key: s.key, color: s.color, label: s.label, value: valueLabel(s.values[at] ?? 0) }))}
          notes={notes?.(at)}
        />
      )}
    </div>
  );
}

function TipLine({ label, value, mark, quiet = false }: { label: string; value: string; mark?: ReactNode; quiet?: boolean }) {
  return (
    <div className="flex items-center gap-1.5 leading-[1.6]">
      {mark}
      <span className={quiet ? "text-muted-foreground" : "text-soft-foreground"}>{label}</span>
      <span className="tnum ml-auto pl-3.5 font-mono text-foreground">{value}</span>
    </div>
  );
}
