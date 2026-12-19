import { useEffect, useRef, type ReactNode } from "react";
import { useWidth } from "../charts";
import { Icon } from "../icons";
import { IconButton } from "../ui";

/**
 * A list with a detail pane. From `narrowAt` up the detail is a column on the right
 * (`detailWidth`), always present; below it the list takes the full width and the
 * detail becomes a glass drawer over it, shown while `open`, closed by its × (and by
 * Escape, which the parent handles with the rest of its keys). Both halves fill the
 * height they are given and scroll on their own.
 *
 * `onNarrow` reports the form whenever it changes, so the parent's Escape can close the
 * drawer only when there is one.
 */
export function MasterDetail({
  master,
  detail,
  label,
  open,
  onClose,
  closeLabel,
  narrowAt = 780,
  detailWidth = 336,
  onNarrow,
}: {
  master: ReactNode;
  /** Usually an `InspectorPane`. */
  detail: ReactNode;
  /** Spoken name of the detail region. */
  label: string;
  /** Narrow only: whether the drawer shows. */
  open: boolean;
  onClose: () => void;
  closeLabel: string;
  narrowAt?: number;
  detailWidth?: number;
  /** Told the form whenever it changes (true: drawer). */
  onNarrow?: (narrow: boolean) => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const width = useWidth(box);
  // Wide until measured, so the first paint does not flash the drawer.
  const narrow = width > 0 && width < narrowAt;
  useEffect(() => onNarrow?.(narrow), [narrow, onNarrow]);
  return (
    <div
      ref={box}
      className="relative grid min-h-0 flex-1 gap-3"
      style={{ gridTemplateColumns: narrow ? "minmax(0, 1fr)" : `minmax(0, 1fr) ${detailWidth}px` }}
    >
      <div className="flex min-h-0 min-w-0 flex-col">{master}</div>
      {!narrow && (
        <aside aria-label={label} className="card flex min-h-0 min-w-0 flex-col overflow-hidden p-0">
          {detail}
        </aside>
      )}
      {narrow && open && (
        // A scrim over the list: the drawer reads on its own, and a click beside it closes it.
        <div aria-hidden className="fade-in absolute inset-0 z-10 rounded-lg bg-background/45" onClick={onClose} />
      )}
      {narrow && open && (
        <aside
          aria-label={label}
          className="glass pop-in absolute top-2.5 right-2.5 bottom-2.5 z-20 flex min-h-0 flex-col overflow-hidden rounded-xl"
          style={{ width: `min(${detailWidth + 16}px, calc(100% - 20px))` }}
        >
          <span className="absolute top-2.5 right-2.5 z-10">
            <IconButton label={closeLabel} onClick={onClose}>
              <Icon.Close />
            </IconButton>
          </span>
          <div className="flex min-h-0 flex-1 flex-col pt-8">{detail}</div>
        </aside>
      )}
    </div>
  );
}

/**
 * The detail pane's frame: a header, a body that scrolls, and an action footer that
 * stays at the bottom, so Stop or End session never falls below the fold.
 */
export function InspectorPane({ header, children, footer }: { header?: ReactNode; children?: ReactNode; footer?: ReactNode }) {
  return (
    <div className="fade-in flex min-h-0 flex-1 flex-col">
      <div className="scroll flex min-h-0 flex-1 flex-col gap-3.5 overflow-y-auto p-4">
        {header}
        {children}
      </div>
      {footer && <div className="shrink-0 border-t border-border bg-card px-4 py-3">{footer}</div>}
    </div>
  );
}

/** The pane's title block: a leading mark, the title line, badges, and one meta line; actions on the right. */
export function PaneHeader({
  lead,
  title,
  badges,
  meta,
  actions,
}: {
  lead?: ReactNode;
  title: ReactNode;
  badges?: ReactNode;
  meta?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="flex items-start gap-2.5">
      {lead && <span className="mt-0.5 shrink-0">{lead}</span>}
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-2.5 gap-y-0.5">{title}</div>
        {badges && <div className="flex flex-wrap items-center gap-1.5">{badges}</div>}
        {meta && <p className="text-meta text-muted-foreground [text-wrap:pretty]">{meta}</p>}
      </div>
      {actions && <div className="-mt-0.5 -mr-1.5 flex shrink-0 items-center gap-0.5">{actions}</div>}
    </div>
  );
}
