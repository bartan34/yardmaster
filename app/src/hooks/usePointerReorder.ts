import { useEffect, useRef, useState } from "react";

/** Presses a nested reorderable list already claimed, so an outer one leaves them alone. */
const claimed = new WeakSet<Event>();
/** Elements that keep their own press: dragging a card surface never starts on them. */
const INTERACTIVE = "button, a, input, select, textarea, label, [role=button], [role=tab], [role=menu], [contenteditable]";
/** Pointer travel in px before a surface press becomes a drag. */
const DRAG_THRESHOLD = 4;

export interface DragState {
  from: number;
  over: number;
}

export interface PointerReorderOptions {
  /** Number of items currently in the list. */
  count: number;
  /** Target item index for pointer coordinates `(x, y)`, or `-1` when outside. */
  targetAt: (x: number, y: number) => number;
  /** Called on pointer release when the item moved to a different index. */
  onCommit: (from: number, to: number) => void;
}

/**
 * Shared pointer-drag reordering (HTML5 drag-and-drop is intercepted by Tauri WebViews).
 * Listens on `window` so releases outside the list work, cancels on Escape or pointercancel,
 * and cleans up listeners + `document.body.style.userSelect` if the component unmounts mid-drag.
 */
export function usePointerReorder(options: PointerReorderOptions) {
  const [drag, setDrag] = useState<DragState | null>(null);
  const dragRef = useRef<DragState | null>(null);
  const optionsRef = useRef(options);
  optionsRef.current = options;
  const cleanupRef = useRef<(() => void) | null>(null);

  useEffect(() => () => cleanupRef.current?.(), []);

  const track = (from: number, el: HTMLElement, pointerId: number, x0: number, y0: number, threshold: number) => {
    cleanupRef.current?.();
    let started = false;
    let finished = false;
    const prevUserSelect = document.body.style.userSelect;

    const set = (v: DragState | null) => {
      dragRef.current = v;
      setDrag(v);
    };

    const begin = () => {
      started = true;
      if (el.isConnected) {
        try {
          el.setPointerCapture(pointerId);
        } catch {
          // Capture may be refused if the pointer already ended; window listeners still run.
        }
      }
      window.getSelection()?.removeAllRanges();
      document.body.style.userSelect = "none";
      set({ from, over: from });
    };

    const finish = (commit: boolean, unmounting: boolean) => {
      if (finished) return;
      finished = true;
      cleanupRef.current = null;
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", key);
      if (!started) return;
      document.body.style.userSelect = prevUserSelect;
      const d = dragRef.current;
      dragRef.current = null;
      if (!unmounting) {
        setDrag(null);
        const { count, onCommit } = optionsRef.current;
        if (commit && d && d.over !== d.from && d.over >= 0 && d.over < count) {
          onCommit(d.from, d.over);
        }
      }
    };

    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return;
      if (!started) {
        if (Math.hypot(ev.clientX - x0, ev.clientY - y0) < threshold) return;
        begin();
      }
      const over = optionsRef.current.targetAt(ev.clientX, ev.clientY);
      if (over >= 0 && over < optionsRef.current.count && dragRef.current && dragRef.current.over !== over) {
        set({ from, over });
      }
    };
    const up = (ev: PointerEvent) => {
      if (ev.pointerId === pointerId) finish(true, false);
    };
    const cancel = (ev: PointerEvent) => {
      if (ev.pointerId === pointerId) finish(false, false);
    };
    const key = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") finish(false, false);
    };

    cleanupRef.current = () => finish(false, true);
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", key);
    if (threshold === 0) begin();
  };

  /** Start a drag immediately from a dedicated handle button. */
  const startHandle = (from: number) => (e: React.PointerEvent<HTMLElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    claimed.add(e.nativeEvent);
    track(from, e.currentTarget, e.pointerId, e.clientX, e.clientY, 0);
  };

  /** Start a drag after a short move on a non-interactive card surface (ignored for touch). */
  const startSurface = (from: number) => (e: React.PointerEvent<HTMLElement>) => {
    if (e.button !== 0 || e.pointerType === "touch" || claimed.has(e.nativeEvent)) return;
    if (e.target instanceof Element && e.target.closest(INTERACTIVE)) return;
    claimed.add(e.nativeEvent);
    track(from, e.currentTarget, e.pointerId, e.clientX, e.clientY, DRAG_THRESHOLD);
  };

  return { drag, startHandle, startSurface };
}
