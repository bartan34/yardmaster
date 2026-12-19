import { useEffect, useRef, useState, type ReactNode } from "react";
import { useT } from "../i18n";
import { Icon, Mark } from "./icons";
import { IconButton } from "./ui";

/*
  The main window's frame (Studio): the sidebar is the canvas (`sidebar`), and the page
  is an inset panel floating on it (`background`, radius `lg`, the medium shadow and a
  hairline). The sidebar is either pinned open (220 px) or a rail of icons (56 px) that
  widens over the page while the pointer or keyboard focus rests on it.
*/

/** Hover intent: how long the pointer rests on the rail before it opens, and lingers after. */
const PEEK_OPEN_MS = 120;
const PEEK_CLOSE_MS = 180;

/** The window: sidebar on the left, the inset page on the right. */
export function WindowShell({ sidebar, children }: { sidebar: ReactNode; children: ReactNode }) {
  return (
    <div className="flex h-full bg-sidebar text-foreground">
      {sidebar}
      <main className="my-2 mr-2 flex min-w-0 flex-1 flex-col overflow-hidden rounded-lg bg-background shadow-[var(--elev-md),0_0_0_1px_var(--card-border)]">
        {children}
      </main>
    </div>
  );
}

/**
 * The sidebar: brand row (mark, name, pin button), the nav items, and `footer` items at
 * the bottom (Settings). `pinned` comes from the settings; `onTogglePin` saves it.
 * `children` and `footer` are render functions given whether labels show, which each
 * `NavItem` takes as its `open` prop.
 */
export function Sidebar({
  name,
  label,
  pinned,
  onTogglePin,
  children,
  footer,
}: {
  name: string;
  /** Spoken name of the nav (`Sections`). */
  label: string;
  pinned: boolean;
  onTogglePin: () => void;
  /** The nav items; called with whether labels show. */
  children: (open: boolean) => ReactNode;
  footer?: (open: boolean) => ReactNode;
}) {
  const { t } = useT();
  const [peek, setPeek] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  const schedule = (on: boolean) => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setPeek(on), on ? PEEK_OPEN_MS : PEEK_CLOSE_MS);
  };
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const open = pinned || peek;
  const togglePin = () => {
    window.clearTimeout(timer.current);
    // Unpinning under the pointer leaves it open until the pointer moves away.
    setPeek(pinned);
    onTogglePin();
  };
  const width = open ? "w-[var(--sidebar-w)]" : "w-[var(--rail-w)]";

  return (
    // The aside holds the rail's place in the layout (the full width when pinned); the nav
    // inside it widens over the page while the pointer or keyboard focus is on it.
    <aside className={`relative shrink-0 transition-[width] duration-200 ease-out-quick ${pinned ? "w-[var(--sidebar-w)]" : "w-[var(--rail-w)]"}`}>
      <nav
        aria-label={label}
        onMouseEnter={() => schedule(true)}
        onMouseLeave={() => schedule(false)}
        onFocus={(e) => {
          if (e.target.matches(":focus-visible")) schedule(true);
        }}
        onBlur={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget)) schedule(false);
        }}
        className={`absolute inset-y-0 left-0 z-30 overflow-hidden bg-sidebar transition-[width,box-shadow,border-radius] duration-200 ease-out-quick ${width} ${
          open && !pinned ? "rounded-r-lg shadow-lg" : ""
        }`}
      >
        <div className="flex h-full w-[var(--sidebar-w)] flex-col gap-px px-2.5 pt-3 pb-2.5">
          <div className="mb-3 flex h-8 items-center gap-2 pr-0.5 pl-[9px]">
            <span className="shrink-0 text-foreground" aria-hidden>
              <Mark accent />
            </span>
            <span
              className={`flex-1 truncate font-display text-title font-strong tracking-[-0.01em] transition-opacity duration-200 ${
                open ? "opacity-100" : "opacity-0"
              }`}
            >
              {name}
            </span>
            {open && (
              <IconButton label={pinned ? t("shell.nav.pinOff") : t("shell.nav.pinOn")} active={pinned} onClick={togglePin}>
                <Icon.Sidebar />
              </IconButton>
            )}
          </div>
          {children(open)}
          <div className="flex-1" />
          {footer?.(open)}
        </div>
      </nav>
    </aside>
  );
}

/**
 * One page in the sidebar: icon, label, and a mono readout (count, size) on the right.
 * Active: the `selected` tint, the icon and readout in primary ink. On the rail only the
 * icon shows; `alert` then puts a dot on it, and the tooltip carries the readout.
 */
export function NavItem({
  label,
  hint,
  icon,
  open,
  detail,
  alert = false,
  active,
  onClick,
  children,
}: {
  label: string;
  /** The shortcut, shown in the tooltip: `⌘1`. */
  hint: string;
  icon: ReactNode;
  /** The sidebar shows labels and readouts; on the rail only the icon is visible. */
  open: boolean;
  /** Longer form of the readout for the tooltip. */
  detail?: string | undefined;
  /** Marks the icon with a dot while the rail hides the readout, and the readout in warning ink. */
  alert?: boolean;
  active: boolean;
  onClick: () => void;
  /** Mono readout on the right (count, size). */
  children?: ReactNode;
}) {
  const readout = children ?? null;
  const extra = detail ?? (typeof readout === "string" ? readout : null);
  return (
    <button
      type="button"
      title={`${label} (${hint})${extra ? ` · ${extra}` : ""}`}
      aria-label={label}
      aria-current={active ? "page" : undefined}
      onClick={onClick}
      className={`flex h-[34px] shrink-0 items-center gap-2.5 overflow-hidden rounded-md px-[9px] text-ui font-medium transition-[background-color,color,width] duration-200 ease-out-quick ${
        open ? "w-full" : "w-9"
      } ${active ? "bg-selected text-foreground" : "text-soft-foreground hover:bg-accent hover:text-foreground"}`}
    >
      <span className={`relative inline-flex shrink-0 ${active ? "text-primary-ink" : ""}`}>
        {icon}
        {alert && !open && <span className="absolute -top-0.5 -right-0.5 h-1.5 w-1.5 rounded-full bg-warning" aria-hidden />}
      </span>
      <span className={`flex min-w-0 flex-1 items-center gap-2 whitespace-nowrap transition-opacity duration-200 ${open ? "opacity-100" : "opacity-0"}`}>
        <span className="flex-1 truncate text-left">{label}</span>
        {readout !== null && (
          <span className={`tnum font-mono text-fine font-regular ${active ? "text-primary-ink" : alert ? "text-warning-ink" : "text-muted-foreground"}`}>
            {readout}
          </span>
        )}
      </span>
    </button>
  );
}
