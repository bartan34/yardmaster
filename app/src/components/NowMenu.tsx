import { useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { IconButton } from "./ui";

const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), [href], [tabindex]:not([tabindex="-1"])';

/**
 * An icon button that opens a small panel under it (fixed to the window, so a scrolling
 * or clipping parent never cuts it off). Escape and a click outside close it, Tab stays
 * inside it, and closing with Escape returns focus to the button.
 */
export function AnchoredMenu({
  label,
  icon,
  width = 296,
  children,
}: {
  /** Tooltip and spoken name of both the button and the panel. */
  label: string;
  icon: ReactNode;
  width?: number;
  children: (close: () => void) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number; width: number; maxHeight: number } | null>(null);
  const wrap = useRef<HTMLSpanElement>(null);
  const panel = useRef<HTMLDivElement>(null);

  const close = useCallback((refocus: boolean) => {
    setOpen(false);
    if (refocus) wrap.current?.querySelector("button")?.focus();
  }, []);

  useLayoutEffect(() => {
    if (!open) {
      setPos(null);
      return;
    }
    const b = wrap.current?.getBoundingClientRect();
    if (!b) return;
    const w = Math.min(width, window.innerWidth - 16);
    const top = b.bottom + 4;
    setPos({
      left: Math.max(8, Math.min(b.right - w, window.innerWidth - w - 8)),
      top,
      width: w,
      // Never past the window's bottom edge: the panel scrolls instead.
      maxHeight: Math.max(160, Math.min(560, window.innerHeight - top - 12)),
    });
  }, [open, width]);

  useEffect(() => {
    if (pos) panel.current?.querySelector<HTMLElement>(FOCUSABLE)?.focus();
    // Focus once per opening, not on every reposition.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pos !== null]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        e.preventDefault();
        close(true);
      }
    };
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node;
      if (!panel.current?.contains(t) && !wrap.current?.contains(t)) close(false);
    };
    const away = () => close(false);
    // The panel is fixed to the window: when the page under it scrolls, it would float
    // away from its button, so it closes (its own scrolling is fine).
    const onScroll = (e: Event) => {
      if (!(e.target instanceof Node) || !panel.current?.contains(e.target)) close(false);
    };
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("resize", away);
    window.addEventListener("blur", away);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("resize", away);
      window.removeEventListener("blur", away);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [open, close]);

  const trapTab = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "Tab") return;
    const items = Array.from(panel.current?.querySelectorAll<HTMLElement>(FOCUSABLE) ?? []);
    const first = items[0];
    const last = items[items.length - 1];
    if (!first || !last) return;
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  };

  return (
    <span ref={wrap} className="inline-flex">
      <IconButton label={label} active={open} onClick={() => setOpen((o) => !o)}>
        {icon}
      </IconButton>
      {open && (
        <div
          ref={panel}
          role="dialog"
          aria-label={label}
          onKeyDown={trapTab}
          className="glass rise scroll fixed z-50 overflow-y-auto rounded-[10px] p-2.5 text-left"
          style={
            pos
              ? { left: pos.left, top: pos.top, width: pos.width, maxHeight: pos.maxHeight }
              : { visibility: "hidden", width }
          }
        >
          {children(() => close(true))}
        </div>
      )}
    </span>
  );
}
