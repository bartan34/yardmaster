import { useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";

/*
  Small hand-made SVG chart primitives for the Usage page (docs/design.md § Data):
  a bar strip (sparkline), a thin limit meter with a pace tick, a tooltip that flips at
  the plot's edges, and the maths behind the running-total curves. No chart library.
*/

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
 * Bar-strip sparkline: one thin bar per bucket on a hairline baseline, the current
 * bucket in full colour and the others at 50 %; while one is marked, it is full and the
 * rest drop to 25 %. Measures its own width; `onMark` reports the bucket under the
 * pointer (null on leave).
 */
export function BarStrip({
  values,
  color,
  height,
  width,
  current,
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
  current?: number;
  marked?: number | null;
  onMark?: (index: number | null) => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const measured = useWidth(box);
  const w = width ?? measured;
  const n = values.length;
  const peak = Math.max(1, ...values);
  const slot = w / Math.max(1, n);
  const bw = Math.max(0.8, slot - (slot > 5 ? 1.6 : slot > 2.5 ? 0.9 : 0.4));
  const now = current ?? n - 1;
  const opacity = (i: number) => (marked === null ? (i === now ? 1 : 0.5) : i === marked ? 1 : 0.25);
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
              <rect
                key={i}
                x={i * slot + (slot - bw) / 2}
                y={height - 1 - h}
                width={bw}
                height={h}
                style={{ fill: color, opacity: opacity(i), transition: "opacity 120ms" }}
              />
            );
          })}
          <line x1={0} x2={w} y1={height - 0.5} y2={height - 0.5} style={{ stroke: "var(--line)" }} />
        </svg>
      )}
    </div>
  );
}

/**
 * A limit as a 2 px line: the fill in the level's colour (clamped at 100 %, the words
 * carry anything past it) on the track, and a 1.5 px `ink-2` pace tick overhanging it
 * by 3 px. `fill` null draws an empty track (no reading).
 */
export function ThinMeter({
  fill,
  color,
  marker,
  label,
  valueText,
  markerTitle,
}: {
  fill: number | null;
  color: string;
  marker?: number | null | undefined;
  label: string;
  valueText?: string | undefined;
  markerTitle?: string | undefined;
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
      className={`relative h-[2px] rounded-[1px] bg-track ${fill === null ? "opacity-60" : ""}`}
    >
      {p > 0 && <div className="absolute inset-y-0 left-0 rounded-[1px]" style={{ width: `${Math.max(p, 1)}%`, background: color }} />}
      {marker !== null && marker !== undefined && (
        <span
          title={markerTitle}
          className="absolute -top-[3px] -bottom-[3px] w-[1.5px] -translate-x-1/2 bg-ink-2"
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
  plot,
}: {
  x: number;
  y: number;
  title: string;
  rows: readonly TipRow[];
  /** A total line under the rows: `[label, value]`. */
  total?: [string, string] | null | undefined;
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
      className="pointer-events-none absolute z-10 min-w-[168px] rounded-control bg-surface px-2.5 py-2 text-fine"
      style={{
        boxShadow: "var(--panel-shadow)",
        left: pos?.left ?? x,
        top: pos?.top ?? y,
        visibility: pos ? "visible" : "hidden",
      }}
    >
      <p className="mb-1 text-ink-3">{title}</p>
      {rows.map((r) => (
        <TipLine key={r.key} label={r.label} value={r.value} mark={<span aria-hidden className="h-2 w-2 shrink-0 rounded-full" style={{ background: r.color }} />} />
      ))}
      {total && (
        <div className="mt-1 border-t border-line pt-1">
          <TipLine label={total[0]} value={total[1]} quiet />
        </div>
      )}
    </div>
  );
}

function TipLine({ label, value, mark, quiet = false }: { label: string; value: string; mark?: ReactNode; quiet?: boolean }) {
  return (
    <div className="flex items-center gap-1.5 leading-[1.6]">
      {mark}
      <span className={quiet ? "text-ink-3" : "text-ink-2"}>{label}</span>
      <span className="tnum ml-auto pl-3.5 font-mono text-ink">{value}</span>
    </div>
  );
}
