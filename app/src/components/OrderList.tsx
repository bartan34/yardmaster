import { useRef } from "react";
import { usePointerReorder } from "../hooks/usePointerReorder";
import { useT } from "../i18n";
import { Switch } from "./ui";

const SVG = {
  width: 12,
  height: 12,
  viewBox: "0 0 16 16",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.6,
  strokeLinecap: "round",
  strokeLinejoin: "round",
  "aria-hidden": true,
} as const;

const BTN =
  "grid h-5 w-5 place-items-center rounded-sm text-muted-foreground transition-colors hover:bg-accent hover:text-foreground disabled:opacity-30 disabled:hover:bg-transparent";

/** One row of an `OrderList`. */
export interface OrderItem {
  id: string;
  title: string;
  shown: boolean;
}

/** Rows to reorder (drag handle, up, down) and show or hide (a switch). */
export function OrderList({
  items,
  onMove,
  onShow,
  label,
}: {
  items: OrderItem[];
  /** Move the row at `from` to `to` (both indexes into `items`). */
  onMove: (from: number, to: number) => void;
  onShow: (id: string, shown: boolean) => void;
  /** Spoken name of the list, e.g. "Tiles". */
  label: string;
}) {
  const { t: tr } = useT();
  const listRef = useRef<HTMLUListElement>(null);
  const ids = items.map((t) => t.id);

  const moveTo = (from: number, to: number) => {
    if (from === to || to < 0 || to >= ids.length) return;
    onMove(from, to);
  };

  const { drag, startHandle } = usePointerReorder({
    count: ids.length,
    targetAt: (x, y) => {
      const row = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-order-row]");
      // Only rows of this list count: another list's rows are ignored.
      return row && listRef.current?.contains(row) ? ids.indexOf(row.dataset.orderRow ?? "") : -1;
    },
    onCommit: moveTo,
  });

  return (
    <ul ref={listRef} aria-label={label} className="flex flex-col gap-px">
      {items.map((t, i) => (
        <li
          key={t.id}
          data-order-row={t.id}
          className={`flex items-center gap-0.5 rounded-sm px-1 ${
            drag && drag.over === i && drag.from !== i ? "bg-primary/15" : ""
          } ${drag?.from === i ? "opacity-50" : ""}`}
        >
          <button
            type="button"
            title={tr("shell.orderList.drag")}
            aria-label={tr("shell.orderList.dragItem", { title: t.title })}
            onPointerDown={startHandle(i)}
            className={`${BTN} touch-none ${drag?.from === i ? "cursor-grabbing" : "cursor-grab"}`}
          >
            <svg {...SVG}>
              <path d="M6 4h.01M10 4h.01M6 8h.01M10 8h.01M6 12h.01M10 12h.01" strokeWidth={2.4} />
            </svg>
          </button>
          <button
            type="button"
            title={tr("shell.orderList.moveUp")}
            aria-label={tr("shell.orderList.moveUpItem", { title: t.title })}
            disabled={i === 0}
            onClick={() => moveTo(i, i - 1)}
            className={BTN}
          >
            <svg {...SVG}>
              <path d="M4 10l4-4 4 4" />
            </svg>
          </button>
          <button
            type="button"
            title={tr("shell.orderList.moveDown")}
            aria-label={tr("shell.orderList.moveDownItem", { title: t.title })}
            disabled={i === ids.length - 1}
            onClick={() => moveTo(i, i + 1)}
            className={BTN}
          >
            <svg {...SVG}>
              <path d="M4 6l4 4 4-4" />
            </svg>
          </button>
          <div className="min-w-0 flex-1 pl-1">
            <Switch label={t.title} checked={t.shown} onChange={(on) => onShow(t.id, on)} />
          </div>
        </li>
      ))}
    </ul>
  );
}
