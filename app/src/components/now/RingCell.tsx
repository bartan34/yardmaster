import type { ReactNode } from "react";
import type { Level } from "../../types";
import { LevelNote, levelColor } from "../ui";
import { SELECTED } from "./select";

/**
 * A small limit ring (40 px) with its value inside: the arc in the level's mark colour,
 * a muted arc when the window already reset, an empty track and a dash without a reading.
 */
export function MiniRing({
  percent,
  level = "ok",
  dim = false,
  value,
  size = 40,
  stroke = 5,
}: {
  /** 0–100, or null without a reading. */
  percent: number | null;
  level?: Level;
  dim?: boolean;
  /** Inside the ring: `43%`, `–`. */
  value: string;
  size?: number;
  stroke?: number;
}) {
  const r = (size - stroke) / 2;
  const length = 2 * Math.PI * r;
  const p = percent === null ? 0 : Math.min(100, Math.max(0, percent));
  // A sliver stays visible above zero; round caps would otherwise swallow it.
  const arc = p === 0 ? 0 : Math.max(p, 3) / 100;
  return (
    <span className="relative grid shrink-0 place-items-center" style={{ width: size, height: size }} aria-hidden>
      <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} className="absolute inset-0 -rotate-90">
        <circle cx={size / 2} cy={size / 2} r={r} fill="none" stroke="var(--track)" strokeWidth={stroke} />
        {arc > 0 && (
          <circle
            cx={size / 2}
            cy={size / 2}
            r={r}
            fill="none"
            stroke={dim ? "var(--muted-foreground)" : levelColor(level)}
            strokeOpacity={dim ? 0.4 : 1}
            strokeWidth={stroke}
            strokeLinecap="round"
            strokeDasharray={`${arc * length} ${length}`}
            className="transition-[stroke-dasharray] duration-300 ease-out-quick"
          />
        )}
      </svg>
      <span className={`tnum relative font-mono text-fine font-strong ${dim || percent === null ? "text-muted-foreground" : "text-foreground"}`}>
        {value}
      </span>
    </span>
  );
}

/**
 * One agent's closest limit as a ring with its words beside it: the agent (dot and
 * name), the window and its reset, and the level's words when near or over, so the level
 * never rests on colour. The cell is a button; `label` is its spoken name and should
 * carry the whole reading.
 */
export function RingCell({
  name,
  dot,
  percent,
  value,
  line,
  level = "ok",
  levelLabel = null,
  note,
  dim = false,
  label,
  selected = false,
  onSelect,
}: {
  name: string;
  /** The vendor's data colour for the dot before the name. */
  dot: string;
  percent: number | null;
  value: string;
  /** `Weekly · resets Mon 09:00`. */
  line: ReactNode;
  level?: Level;
  levelLabel?: string | null;
  /** Shown under `line` when there are no level words (a pace or "used"). */
  note?: ReactNode;
  dim?: boolean;
  label: string;
  selected?: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      aria-pressed={selected}
      title={label}
      onClick={onSelect}
      className={`flex min-w-[168px] flex-1 basis-0 items-center gap-2.5 rounded-md px-2 py-1.5 text-left transition-[background-color,box-shadow] duration-[var(--dur)] ease-out-quick ${
        selected ? SELECTED : "hover:bg-accent"
      }`}
    >
      <MiniRing percent={percent} level={level} dim={dim} value={value} />
      <span className="flex min-w-0 flex-col gap-px">
        <span className="flex min-w-0 items-center gap-1.5 text-meta font-medium whitespace-nowrap text-foreground">
          <span aria-hidden className="h-2 w-2 shrink-0 rounded-full" style={{ background: dot }} />
          <span className="truncate">{name}</span>
        </span>
        <span className="truncate text-fine text-muted-foreground">{line}</span>
        {levelLabel ? <LevelNote level={level}>{levelLabel}</LevelNote> : note && <span className="truncate text-fine text-muted-foreground">{note}</span>}
      </span>
    </button>
  );
}
