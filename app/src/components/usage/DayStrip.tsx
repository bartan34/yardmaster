/*
  Day strip: 24 cells for one day's hours, each filled by how much happened in it (a
  count), on the track colour when nothing did. Ticks under 0, 6, 12, 18 hours in the
  `full` size. The figure is spoken as one sentence (`label`); the cells are decoration.
  Generic enough for `charts.tsx` (History day headers, Now's today strip).
*/

export function DayStrip({
  counts,
  label,
  color = "var(--chart-1)",
  width = 168,
  height = 10,
  current,
}: {
  /** 24 values, hour 0 first. */
  counts: readonly number[];
  /** What the strip says, for screen readers and the tooltip. */
  label: string;
  color?: string;
  width?: number;
  height?: number;
  /** The hour holding now, outlined (today only). */
  current?: number | undefined;
}) {
  const peak = Math.max(1, ...counts);
  const gap = 1.5;
  const cell = (width - gap * 23) / 24;
  return (
    <svg width={width} height={height} viewBox={`0 0 ${width} ${height}`} role="img" aria-label={label} className="block shrink-0">
      <title>{label}</title>
      {Array.from({ length: 24 }, (_, h) => {
        const v = counts[h] ?? 0;
        const x = h * (cell + gap);
        const strength = v > 0 ? 0.35 + 0.65 * (v / peak) : 0;
        return (
          <g key={h}>
            <rect x={x} y={0} width={cell} height={height} rx={1.5} style={{ fill: "var(--track)" }} />
            {v > 0 && <rect x={x} y={0} width={cell} height={height} rx={1.5} style={{ fill: color, opacity: strength }} />}
            {current === h && (
              <rect x={x + 0.5} y={0.5} width={cell - 1} height={height - 1} rx={1.5} fill="none" strokeWidth={1} style={{ stroke: "var(--foreground)" }} />
            )}
          </g>
        );
      })}
    </svg>
  );
}
