import { useEffect, useId, type ReactNode } from "react";

/**
 * A modal sheet over the page: a dimmed backdrop, a centred panel with a title, Escape
 * and a click outside close it (unless `locked`, while work runs). Content goes in
 * `children`; the buttons in `actions`.
 */
export function SpotlightSheet({
  title,
  onClose,
  locked = false,
  actions,
  children,
}: {
  title: string;
  onClose: () => void;
  locked?: boolean;
  actions: ReactNode;
  children: ReactNode;
}) {
  const titleId = useId();
  useEffect(() => {
    if (locked) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [locked, onClose]);

  return (
    <div
      className="fixed inset-0 z-40 grid place-items-center bg-ink/20 px-5"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !locked) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="rise flex max-h-[80vh] w-full max-w-[520px] flex-col rounded-panel border border-line bg-surface shadow-(--panel-shadow)"
      >
        <h2 id={titleId} className="px-4 pt-3.5 pb-1 text-title font-semibold text-ink">
          {title}
        </h2>
        <div className="scroll flex min-h-0 flex-col gap-2 overflow-y-auto px-4 pb-3 text-meta text-ink-2">{children}</div>
        <div className="flex items-center justify-end gap-1.5 border-t border-line px-3 py-2">{actions}</div>
      </div>
    </div>
  );
}
