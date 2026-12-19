import { useEffect, useId, type ReactNode } from "react";

/**
 * A modal sheet that drops from the top edge of the window over a dimmed page: a title
 * and one line under it, a scrolling body, and a footer (a note on the left, buttons on
 * the right). Escape and a click outside close it unless `locked` (while work runs).
 * No border: the shadow alone sets it off.
 */
export function SpotlightSheet({
  title,
  subtitle,
  onClose,
  locked = false,
  footer,
  children,
}: {
  title: string;
  subtitle?: ReactNode;
  onClose: () => void;
  locked?: boolean;
  footer: ReactNode;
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
      className="fixed inset-0 z-40 flex justify-center bg-overlay"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !locked) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="sheet-drop flex max-h-[min(600px,calc(100vh-24px))] w-[min(600px,calc(100vw-32px))] flex-col self-start rounded-b-xl bg-background shadow-lg"
      >
        <div className="px-[18px] pt-4 pb-2.5">
          <h2 id={titleId} className="text-port font-semibold tracking-[-0.015em] text-foreground">
            {title}
          </h2>
          {subtitle && <p className="mt-[3px] text-meta text-muted-foreground [text-wrap:pretty]">{subtitle}</p>}
        </div>
        <div className="scroll min-h-0 flex-1 overflow-y-auto px-[18px] pb-1">{children}</div>
        <div className="flex items-center gap-1.5 border-t border-border px-[18px] pt-3 pb-3.5">{footer}</div>
      </div>
    </div>
  );
}
