import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";

/** One block of a `Treemap`. */
export interface TreemapItem {
  id: string;
  /** Area weight; items with a weight of 0 or less are left out. */
  weight: number;
  /** CSS colour (a token, `var(--group-…)`): the block is a tint of it with a solid top edge. */
  fill: string;
  name: string;
  size: string;
  /** Hover text. */
  title: string;
}

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface Placed extends Rect {
  item: TreemapItem;
}

/** Worst aspect ratio of a row of areas laid along a side of length `side`. */
function worst(row: number[], side: number): number {
  const sum = row.reduce((a, b) => a + b, 0);
  if (sum <= 0 || side <= 0) return Infinity;
  const max = Math.max(...row);
  const min = Math.min(...row);
  const s2 = side * side;
  return Math.max((s2 * max) / (sum * sum), (sum * sum) / (s2 * min));
}

/** Squarified treemap (Bruls, Huizing, van Wijk): items sorted by weight, rows kept near square. */
export function squarify(items: TreemapItem[], width: number, height: number): Placed[] {
  const sorted = items.filter((i) => i.weight > 0).sort((a, b) => b.weight - a.weight);
  const total = sorted.reduce((n, i) => n + i.weight, 0);
  if (sorted.length === 0 || total <= 0 || width <= 0 || height <= 0) return [];
  const scale = (width * height) / total;
  const areas = sorted.map((i) => i.weight * scale);
  const out: Placed[] = [];
  let rect: Rect = { x: 0, y: 0, w: width, h: height };
  let start = 0;
  while (start < sorted.length) {
    const side = Math.min(rect.w, rect.h);
    let end = start + 1;
    while (end < sorted.length && worst(areas.slice(start, end + 1), side) <= worst(areas.slice(start, end), side)) end += 1;
    const row = areas.slice(start, end);
    const sum = row.reduce((a, b) => a + b, 0);
    const horizontal = rect.w >= rect.h; // lay the row along the short side
    const thickness = side > 0 ? sum / side : 0;
    let offset = 0;
    row.forEach((area, k) => {
      const item = sorted[start + k];
      if (!item) return;
      const len = sum > 0 ? (area / sum) * side : 0;
      out.push(
        horizontal
          ? { item, x: rect.x, y: rect.y + offset, w: thickness, h: len }
          : { item, x: rect.x + offset, y: rect.y, w: len, h: thickness },
      );
      offset += len;
    });
    rect = horizontal
      ? { x: rect.x + thickness, y: rect.y, w: rect.w - thickness, h: rect.h }
      : { x: rect.x, y: rect.y + thickness, w: rect.w, h: rect.h - thickness };
    start = end;
  }
  return out;
}

const MIN_LABEL_W = 64;
const MIN_LABEL_H = 28;

/**
 * A fixed-height treemap. Geometry is computed here from the weights; every name, size,
 * and hover text comes in on the items. Each block is a button.
 */
export function Treemap({
  items,
  onOpen,
  height = 180,
  label,
}: {
  items: TreemapItem[];
  onOpen: (id: string) => void;
  height?: number;
  /** Spoken name of the map. */
  label: string;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);

  useLayoutEffect(() => {
    if (box.current) setWidth(box.current.clientWidth);
  }, []);
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const placed = useMemo(() => squarify(items, width, height), [items, width, height]);

  return (
    <div ref={box} className="relative w-full overflow-hidden rounded-md" style={{ height }} role="group" aria-label={label}>
      {placed.map(({ item, x, y, w, h }) => (
        <button
          key={item.id}
          type="button"
          title={item.title}
          aria-label={item.title}
          onClick={() => onOpen(item.id)}
          className="group absolute p-px outline-none"
          style={{ left: x, top: y, width: w, height: h, "--tile-color": item.fill } as CSSProperties}
        >
          {/* Text stays in ink; the colour is the tint and the 2px top edge. */}
          <span className="treemap-tile flex size-full flex-col justify-end overflow-hidden rounded-[3px] px-1.5 py-1 text-left text-foreground group-focus-visible:ring-2 group-focus-visible:ring-foreground">
            {w >= MIN_LABEL_W && h >= MIN_LABEL_H && (
              <>
                <span className="w-full truncate text-fine font-medium">{item.name}</span>
                <span className="tnum w-full truncate font-mono text-fine text-soft-foreground">{item.size}</span>
              </>
            )}
          </span>
        </button>
      ))}
    </div>
  );
}
