import {
  cloneElement,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactElement,
  type ReactNode,
  type RefObject,
} from "react";

/*
  Floating surfaces (Studio glass): Popover (anchored panel), Menu and MenuButton (a list
  of actions), Tooltip. All are fixed to the window, so a scrolling or clipping parent
  never cuts them off, and all close on Escape, a click outside, and the window losing
  focus. ContextMenu (a menu at the pointer) shares the item list.
*/

/** One action in a menu. */
export interface MenuEntry {
  id: string;
  label: string;
  /** A shorter label where the context already says the verb (`Cursor` for "Open in Cursor"). */
  short?: string;
  icon?: ReactNode;
  shortcut?: string;
  danger?: boolean;
  disabled?: boolean;
  /** A choice menu: a check before the label on the current one (`menuitemradio`). */
  checked?: boolean;
  onSelect: () => void;
}

/** A small muted heading inside a menu. */
export interface MenuHeading {
  heading: string;
}

export type MenuItem = MenuEntry | MenuHeading | "separator";

export type Placement = "bottom-start" | "bottom-end" | "top-start" | "top-end";

const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [href], [tabindex]:not([tabindex="-1"])';

/** Escape, a press outside `ref`, and the window losing focus call `onClose`. */
export function useDismiss(ref: RefObject<HTMLElement | null>, onClose: () => void, enabled = true, ignore?: RefObject<HTMLElement | null>) {
  useEffect(() => {
    if (!enabled) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      e.preventDefault();
      onClose();
    };
    const onDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (ref.current?.contains(target) || ignore?.current?.contains(target)) return;
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("blur", onClose);
    };
  }, [ref, ignore, onClose, enabled]);
}

/**
 * Keeps Tab and Shift-Tab inside `ref` while `active`, focuses the first focusable (or
 * `initial`) when it turns on, and gives focus back to what had it when it turns off.
 */
export function useFocusTrap(ref: RefObject<HTMLElement | null>, active: boolean, initial?: RefObject<HTMLElement | null>) {
  useEffect(() => {
    if (!active) return;
    const opener = document.activeElement;
    const node = ref.current;
    const first = initial?.current ?? node?.querySelector<HTMLElement>(FOCUSABLE) ?? node;
    first?.focus({ preventScroll: true });
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Tab" || !ref.current) return;
      const all = [...ref.current.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => el.offsetParent !== null || el === document.activeElement);
      if (all.length === 0) {
        e.preventDefault();
        return;
      }
      const head = all[0];
      const tail = all[all.length - 1];
      const now = document.activeElement;
      if (e.shiftKey && (now === head || !ref.current.contains(now))) {
        e.preventDefault();
        tail?.focus();
      } else if (!e.shiftKey && (now === tail || !ref.current.contains(now))) {
        e.preventDefault();
        head?.focus();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      if (opener instanceof HTMLElement && document.contains(opener)) opener.focus({ preventScroll: true });
    };
    // Once per opening: `initial` is read when the trap starts.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, ref]);
}

interface Position {
  left: number;
  top: number;
  maxHeight: number;
}

/**
 * Places `panel` beside `anchor` (fixed coordinates), flipping above or below and
 * clamping to the window with an 8 px margin. Re-measures on resize.
 */
function useAnchoredPosition(
  anchor: RefObject<HTMLElement | null>,
  panel: RefObject<HTMLElement | null>,
  placement: Placement,
  open: boolean,
  offset: number,
): Position | null {
  const [pos, setPos] = useState<Position | null>(null);
  const place = useCallback(() => {
    const a = anchor.current?.getBoundingClientRect();
    const p = panel.current;
    if (!a || !p) return;
    const w = p.offsetWidth;
    const h = p.scrollHeight;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const wantTop = placement.startsWith("top");
    const below = vh - a.bottom - offset - 8;
    const above = a.top - offset - 8;
    const up = wantTop ? above >= Math.min(h, 160) || above > below : below < Math.min(h, 160) && above > below;
    const room = up ? above : below;
    const height = Math.min(h, room);
    const top = up ? a.top - offset - height : a.bottom + offset;
    const left = placement.endsWith("end") ? a.right - w : a.left;
    const next = { left: Math.round(Math.max(8, Math.min(left, vw - w - 8))), top: Math.round(Math.max(8, top)), maxHeight: Math.max(120, room) };
    setPos((prev) => (prev && prev.left === next.left && prev.top === next.top && prev.maxHeight === next.maxHeight ? prev : next));
  }, [anchor, panel, placement, offset]);

  useLayoutEffect(() => {
    if (!open) {
      setPos(null);
      return;
    }
    place();
    window.addEventListener("resize", place);
    return () => window.removeEventListener("resize", place);
  }, [open, place]);
  return pos;
}

/**
 * A glass panel anchored to an element (a button). The caller owns `open`; Escape, a
 * click outside (the anchor excepted), and the window losing focus call `onClose`.
 * `trap` keeps Tab inside and returns focus to the opener on close (panels with
 * controls); menus use `Menu`, which moves focus with the arrow keys instead.
 */
export function Popover({
  anchor,
  open,
  onClose,
  label,
  placement = "bottom-end",
  width,
  offset = 6,
  trap = true,
  role = "dialog",
  children,
  className = "",
}: {
  anchor: RefObject<HTMLElement | null>;
  open: boolean;
  onClose: () => void;
  /** Spoken name of the panel. */
  label: string;
  placement?: Placement;
  /** Fixed width in px; omitted, the content sets it. */
  width?: number;
  offset?: number;
  trap?: boolean;
  role?: "dialog" | "menu" | "listbox";
  children: ReactNode;
  /** Padding and layout only. */
  className?: string;
}) {
  const panel = useRef<HTMLDivElement>(null);
  const pos = useAnchoredPosition(anchor, panel, placement, open, offset);
  useDismiss(panel, onClose, open, anchor);
  useFocusTrap(panel, open && trap && pos !== null);
  if (!open) return null;
  return (
    <div
      ref={panel}
      role={role}
      aria-label={label}
      aria-modal={role === "dialog" ? false : undefined}
      className={`glass pop-in scroll fixed z-50 overflow-y-auto rounded-xl ${className}`}
      style={{
        left: pos?.left ?? -9999,
        top: pos?.top ?? -9999,
        maxHeight: pos?.maxHeight,
        width: width === undefined ? undefined : Math.min(width, window.innerWidth - 16),
        visibility: pos ? "visible" : "hidden",
      }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {children}
    </div>
  );
}

function isEntry(item: MenuItem): item is MenuEntry {
  return typeof item === "object" && "id" in item;
}

/**
 * The rows of a menu: actions (icon, label, shortcut), separators, and headings. ↑/↓
 * move (wrapping), Home and End jump, Enter and Space run, Tab closes. Focus starts on
 * the first enabled action. Used by `Menu` and `ContextMenu`.
 */
export function MenuList({ items, onClose }: { items: readonly MenuItem[]; onClose: () => void }) {
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    list.current?.querySelector<HTMLElement>("[role^=menuitem]:not([disabled])")?.focus({ preventScroll: true });
  }, []);
  const onKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    const all = [...(list.current?.querySelectorAll<HTMLElement>("[role^=menuitem]:not([disabled])") ?? [])];
    const at = all.indexOf(document.activeElement as HTMLElement);
    const n = all.length;
    let to: number | null = null;
    if (e.key === "ArrowDown") to = (at + 1) % n;
    else if (e.key === "ArrowUp") to = (at - 1 + n) % n;
    else if (e.key === "Home") to = 0;
    else if (e.key === "End") to = n - 1;
    else if (e.key === "Tab") {
      e.preventDefault();
      onClose();
      return;
    }
    if (to === null || n === 0) return;
    e.preventDefault();
    e.stopPropagation();
    all[to]?.focus();
  };
  return (
    <div ref={list} className="flex flex-col p-[5px]" onKeyDown={onKeyDown}>
      {items.map((item, i) => {
        if (item === "separator") return <div key={`sep-${i}`} role="separator" className="-mx-[5px] my-[5px] h-px bg-border" />;
        if (!isEntry(item)) {
          return (
            <div key={`head-${i}`} role="presentation" className="px-2 pt-1.5 pb-1 text-fine text-muted-foreground">
              {item.heading}
            </div>
          );
        }
        const choice = item.checked !== undefined;
        return (
          <button
            key={item.id}
            type="button"
            role={choice ? "menuitemradio" : "menuitem"}
            aria-checked={choice ? item.checked : undefined}
            disabled={item.disabled}
            tabIndex={-1}
            onClick={() => {
              onClose();
              item.onSelect();
            }}
            className={`flex h-[30px] w-full shrink-0 items-center gap-2 rounded-sm px-2 text-left text-ui outline-none transition-colors duration-100 disabled:opacity-40 ${
              item.danger
                ? "text-destructive-ink hover:bg-destructive/12 focus-visible:bg-destructive/12 focus:bg-destructive/12"
                : "text-foreground hover:bg-selected focus:bg-selected"
            }`}
          >
            {choice && (
              <span aria-hidden className="grid w-3.5 shrink-0 place-items-center text-primary-ink">
                {item.checked && (
                  <svg width="11" height="11" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
                    <path d="M2 5.2 4.2 7.3 8 2.8" />
                  </svg>
                )}
              </span>
            )}
            {item.icon && <span className={`inline-flex shrink-0 ${item.danger ? "" : "text-muted-foreground"}`}>{item.icon}</span>}
            <span className="min-w-0 flex-1 truncate">{item.label}</span>
            {item.shortcut && <span className="shrink-0 font-mono text-fine text-muted-foreground">{item.shortcut}</span>}
          </button>
        );
      })}
    </div>
  );
}

/** A menu of actions anchored to an element; the caller owns `open`. */
export function Menu({
  anchor,
  open,
  onClose,
  items,
  label,
  placement = "bottom-end",
  width = 236,
}: {
  anchor: RefObject<HTMLElement | null>;
  open: boolean;
  onClose: () => void;
  items: readonly MenuItem[];
  label: string;
  placement?: Placement;
  width?: number;
}) {
  const close = useCallback(() => {
    onClose();
    anchor.current?.focus({ preventScroll: true });
  }, [onClose, anchor]);
  return (
    <Popover anchor={anchor} open={open} onClose={close} label={label} placement={placement} width={width} trap={false} role="menu" className="rounded-lg">
      <MenuList items={items} onClose={close} />
    </Popover>
  );
}

/**
 * A button that opens a `Menu` under it. Give `icon` alone for an icon button (then
 * `label` is its tooltip), or `children` for a text button with a chevron.
 */
export function MenuButton({
  label,
  icon,
  children,
  items,
  placement = "bottom-end",
  width,
}: {
  label: string;
  icon?: ReactNode;
  children?: ReactNode;
  items: readonly MenuItem[];
  placement?: Placement;
  width?: number;
}) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => setOpen(false), []);
  return (
    <>
      <button
        ref={button}
        type="button"
        title={label}
        aria-label={children ? undefined : label}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className={`inline-flex shrink-0 items-center justify-center gap-1.5 transition-[background-color,color] duration-200 ease-out-quick hover:bg-accent hover:text-foreground ${
          children ? "h-8 rounded-md px-3 text-ui font-medium text-soft-foreground" : "h-7 w-7 rounded-sm text-muted-foreground"
        } ${open ? "bg-accent text-foreground" : ""}`}
      >
        {icon}
        {children}
        {children && (
          <svg aria-hidden width="10" height="10" viewBox="0 0 10 10" className="text-muted-foreground" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
            <path d="M2.5 4 5 6.5 7.5 4" />
          </svg>
        )}
      </button>
      <Menu anchor={button} open={open} onClose={close} items={items} label={label} placement={placement} {...(width === undefined ? {} : { width })} />
    </>
  );
}

/**
 * A short glass label beside an element after a pause (500 ms on hover, at once on
 * keyboard focus), with an optional shortcut. For a name a control already has
 * (`title`) prefer the native one; use this for rich hints and the sidebar rail.
 * `children` must be one element that takes a ref-less `aria-describedby`.
 */
export function Tooltip({
  content,
  shortcut,
  side = "bottom",
  children,
}: {
  content: ReactNode;
  shortcut?: string | undefined;
  side?: "top" | "bottom" | "right";
  children: ReactElement<{ "aria-describedby"?: string | undefined }>;
}) {
  const id = useId();
  const wrap = useRef<HTMLSpanElement>(null);
  const tip = useRef<HTMLDivElement>(null);
  const timer = useRef<number | undefined>(undefined);
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);

  const show = (delay: number) => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setOpen(true), delay);
  };
  const hide = () => {
    window.clearTimeout(timer.current);
    setOpen(false);
  };
  useEffect(() => () => window.clearTimeout(timer.current), []);

  useLayoutEffect(() => {
    if (!open) {
      setPos(null);
      return;
    }
    const a = wrap.current?.getBoundingClientRect();
    const t = tip.current;
    if (!a || !t) return;
    const w = t.offsetWidth;
    const h = t.offsetHeight;
    const gap = 6;
    let left = side === "right" ? a.right + gap : a.left + a.width / 2 - w / 2;
    let top = side === "right" ? a.top + a.height / 2 - h / 2 : side === "top" ? a.top - gap - h : a.bottom + gap;
    if (side === "bottom" && top + h > window.innerHeight - 8) top = a.top - gap - h;
    if (side === "top" && top < 8) top = a.bottom + gap;
    left = Math.max(8, Math.min(left, window.innerWidth - w - 8));
    top = Math.max(8, Math.min(top, window.innerHeight - h - 8));
    setPos({ left: Math.round(left), top: Math.round(top) });
  }, [open, side]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open]);

  return (
    <span
      ref={wrap}
      className="inline-flex"
      onPointerEnter={() => show(500)}
      onPointerLeave={hide}
      onFocus={(e) => {
        if ((e.target as HTMLElement).matches(":focus-visible")) show(0);
      }}
      onBlur={hide}
      onPointerDown={hide}
    >
      {cloneElement(children, { "aria-describedby": open ? id : undefined })}
      {open && (
        <div
          ref={tip}
          id={id}
          role="tooltip"
          className="glass-sm fade-in pointer-events-none fixed z-[60] flex items-center gap-2 rounded-sm px-2 py-[5px] text-meta font-medium whitespace-nowrap text-foreground"
          style={{ left: pos?.left ?? -9999, top: pos?.top ?? -9999, visibility: pos ? "visible" : "hidden" }}
        >
          {content}
          {shortcut && <span className="font-mono text-fine font-regular text-muted-foreground">{shortcut}</span>}
        </div>
      )}
    </span>
  );
}
