import { useLayoutEffect, useRef, useState } from "react";
import { MenuList, useDismiss, type MenuItem } from "./Floating";

export type { MenuEntry, MenuHeading, MenuItem } from "./Floating";

/**
 * Small glass menu at a point (the pointer of a right click), clamped to the window.
 * Arrow keys move between actions, Escape, a click outside, and the window losing focus
 * close it. The rows are `MenuList`, shared with `Menu`.
 */
export function ContextMenu({
  x,
  y,
  items,
  onClose,
}: {
  x: number;
  y: number;
  items: MenuItem[];
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ x, y });

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    const maxX = window.innerWidth - r.width - 8;
    const maxY = window.innerHeight - r.height - 8;
    setPos({ x: Math.max(8, Math.min(x, maxX)), y: Math.max(8, Math.min(y, maxY)) });
  }, [x, y]);

  useDismiss(ref, onClose);

  return (
    <div
      ref={ref}
      role="menu"
      className="glass pop-in fixed z-50 min-w-[200px] rounded-lg"
      style={{ left: pos.x, top: pos.y }}
      onContextMenu={(e) => e.preventDefault()}
    >
      <MenuList items={items} onClose={onClose} />
    </div>
  );
}
