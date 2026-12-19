import type { ReactNode } from "react";
import { SELECTED } from "./select";

/**
 * A row of key figures inside one card: four across, two by two when the card is narrow
 * (a container query, so a sidebar or a small window both count).
 */
export function KpiStrip({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div role="group" aria-label={label} className="@container">
      <div className="grid grid-cols-2 gap-1 p-1.5 @min-[640px]:grid-cols-4">{children}</div>
    </div>
  );
}

/**
 * One figure: a label, the figure with a short aside on its baseline, a graphic, and a
 * detail line. The whole cell is a button that selects what the figure is about; the
 * selected one takes the selection wash and a full hairline ring.
 */
export function Kpi({
  label,
  figure,
  aside,
  graphic,
  detail,
  selected,
  onSelect,
  title,
}: {
  label: ReactNode;
  figure: ReactNode;
  aside?: ReactNode;
  graphic?: ReactNode;
  detail?: ReactNode;
  selected: boolean;
  onSelect: () => void;
  title?: string | undefined;
}) {
  return (
    <button
      type="button"
      title={title}
      aria-pressed={selected}
      onClick={onSelect}
      className={`flex min-w-0 flex-col gap-1 rounded-md px-3 py-2.5 text-left transition-[background-color,box-shadow] duration-[var(--dur)] ease-out-quick ${
        selected ? SELECTED : "hover:bg-accent"
      }`}
    >
      <span className="truncate text-meta text-muted-foreground">{label}</span>
      <span className="flex min-w-0 items-baseline gap-2">
        <span className="numeral shrink-0 text-figure text-foreground">{figure}</span>
        {aside && <span className="min-w-0 truncate text-meta text-muted-foreground">{aside}</span>}
      </span>
      {graphic && <span className="mt-0.5 block min-w-0">{graphic}</span>}
      {detail && <span className="min-w-0 truncate text-fine text-muted-foreground">{detail}</span>}
    </button>
  );
}
