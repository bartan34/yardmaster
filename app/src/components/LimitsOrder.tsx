import { createContext, useCallback, useContext, useMemo, useRef, useState, type ReactNode } from "react";
import { usePointerReorder } from "../hooks/usePointerReorder";
import { useT } from "../i18n";
import { patchSettings } from "../lib/ipc";
import { agentId, type AppSettings, type UsageLimits } from "../types";

/** The stable id the settings use for a tool: the agent id string the limits rows carry. */
export function limitKey(l: UsageLimits): string {
  return agentId(l.agent);
}

/**
 * The user's arrangement of the limits cards, shared by the popover and the window:
 * which tools show (in the order Rust already applied) and which are hidden. Changes go
 * through the one settings update; Rust re-sends the limits in the new order.
 */
export function useLimitsLayout(limits: UsageLimits[] | null, settings: AppSettings) {
  const [error, setError] = useState<string | null>(null);
  const hiddenKeys = settings.limits_hidden;
  const { shown, hidden } = useMemo(() => {
    const all = limits ?? [];
    return {
      shown: all.filter((l) => !hiddenKeys.includes(limitKey(l))),
      hidden: all.filter((l) => hiddenKeys.includes(limitKey(l))),
    };
  }, [limits, hiddenKeys]);

  const save = useCallback((patch: (cur: AppSettings) => Partial<AppSettings>) => {
    setError(null);
    patchSettings(patch).catch((e: unknown) => setError(String(e)));
  }, []);

  /** Move the shown card at `from` to `to`; hidden tools keep their slots. */
  const reorder = useCallback(
    (from: number, to: number) => {
      if (from === to || from < 0 || to < 0 || from >= shown.length || to >= shown.length) return;
      const next = shown.map(limitKey);
      const [moved] = next.splice(from, 1);
      if (moved === undefined) return;
      next.splice(to, 0, moved);
      let i = 0;
      const order = (limits ?? []).map((l) =>
        hiddenKeys.includes(limitKey(l)) ? limitKey(l) : (next[i++] ?? limitKey(l)),
      );
      save(() => ({ limits_order: order }));
    },
    [shown, limits, hiddenKeys, save],
  );
  const hide = useCallback(
    (key: string) => {
      const order = (limits ?? []).map(limitKey);
      save((cur) => ({ limits_order: order, limits_hidden: [...cur.limits_hidden.filter((k) => k !== key), key] }));
    },
    [limits, save],
  );
  const show = useCallback(
    (key: string) => {
      const order = (limits ?? []).map(limitKey);
      save((cur) => ({ limits_order: order, limits_hidden: cur.limits_hidden.filter((k) => k !== key) }));
    },
    [limits, save],
  );
  return { shown, hidden, reorder, hide, show, error };
}

/**
 * The user's arrangement of one card's bars: the order of the shown ones (Rust already
 * applied it) and the hidden ones. Window ids are `<agent id>/<window key>`; a change
 * writes this card's whole order and leaves every other card's entries alone.
 */
export function useBarLayout(limits: UsageLimits) {
  const [error, setError] = useState<string | null>(null);
  const agent = limitKey(limits);
  const prefix = `${agent}/`;
  const shown = limits.windows;
  const hidden = limits.hidden_windows;

  const save = useCallback((patch: (cur: AppSettings) => Partial<AppSettings>) => {
    setError(null);
    patchSettings(patch).catch((e: unknown) => setError(String(e)));
  }, []);

  /** Move the shown bar at `from` to `to`; hidden bars keep their slots. */
  const reorder = useCallback(
    (from: number, to: number) => {
      if (from === to || from < 0 || to < 0 || from >= shown.length || to >= shown.length) return;
      const next = shown.map((m) => m.key);
      const [moved] = next.splice(from, 1);
      if (moved === undefined) return;
      next.splice(to, 0, moved);
      const visible = new Set(shown.map((m) => m.key));
      const known = new Set([...visible, ...hidden.map((h) => h.key)]);
      save((cur) => {
        // This card's current order: the saved entries still in use, then the rest.
        const current: string[] = [];
        for (const id of cur.limits_windows_order) {
          const key = id.startsWith(prefix) ? id.slice(prefix.length) : null;
          if (key !== null && known.has(key) && !current.includes(key)) current.push(key);
        }
        for (const key of [...visible, ...hidden.map((h) => h.key)]) if (!current.includes(key)) current.push(key);
        let i = 0;
        const mine = current.map((key) => (visible.has(key) ? (next[i++] ?? key) : key));
        const others = cur.limits_windows_order.filter((id) => !id.startsWith(prefix));
        return { limits_windows_order: [...others, ...mine.map((key) => prefix + key)] };
      });
    },
    [shown, hidden, prefix, save],
  );
  const hide = useCallback(
    (key: string) => {
      const id = prefix + key;
      save((cur) => ({ limits_windows_hidden: [...cur.limits_windows_hidden.filter((k) => k !== id), id] }));
    },
    [prefix, save],
  );
  const show = useCallback(
    (key: string) =>
      save((cur) => ({ limits_windows_hidden: cur.limits_windows_hidden.filter((k) => k !== prefix + key) })),
    [prefix, save],
  );
  return { shown, hidden, reorder, hide, show, error };
}

/** `vertical`: a list (move up / down). `grid`: cards that read left to right, then down (move earlier / later). */
export type SortAxis = "vertical" | "grid";

interface CardControls {
  axis: SortAxis;
  /** The controls show all the time (an explicit Arrange mode), not only on hover or focus. */
  always: boolean;
  index: number;
  count: number;
  dragging: boolean;
  onHandleDown: (e: React.PointerEvent<HTMLElement>) => void;
  move: (delta: -1 | 1) => void;
  hide: () => void;
}
const CardContext = createContext<CardControls | null>(null);
const BarContext = createContext<CardControls | null>(null);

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
  "grid h-5 w-5 place-items-center rounded-sm text-muted-foreground transition-colors hover:bg-muted hover:text-foreground disabled:opacity-30 disabled:hover:bg-transparent";

/** Drag handle, move up / down, and hide; the two menus below only differ in wording and reveal. */
function Controls({
  c,
  what,
  title,
  hideTitle,
  className,
}: {
  c: CardControls;
  what: "card" | "bar";
  title: string;
  hideTitle: string;
  className: string;
}) {
  const { t } = useT();
  const grid = c.axis === "grid";
  return (
    <span role="group" aria-label={what === "card" ? t("settings.order.groupCard", { title }) : t("settings.order.groupBar", { title })} className={className}>
      <button
        type="button"
        title={t("settings.order.drag")}
        aria-label={t("settings.order.dragTitle", { title })}
        onPointerDown={c.onHandleDown}
        className={`${BTN} touch-none ${c.dragging ? "cursor-grabbing" : "cursor-grab"}`}
      >
        <svg {...SVG}>
          <path d="M6 4h.01M10 4h.01M6 8h.01M10 8h.01M6 12h.01M10 12h.01" strokeWidth={2.4} />
        </svg>
      </button>
      <button
        type="button"
        title={grid ? t("settings.order.earlier") : t("settings.order.up")}
        aria-label={grid ? t("settings.order.earlierTitle", { title }) : t("settings.order.upTitle", { title })}
        disabled={c.index === 0}
        onClick={() => c.move(-1)}
        className={BTN}
      >
        <svg {...SVG}>
          <path d={grid ? "M10 4 6 8l4 4" : "M4 10l4-4 4 4"} />
        </svg>
      </button>
      <button
        type="button"
        title={grid ? t("settings.order.later") : t("settings.order.down")}
        aria-label={grid ? t("settings.order.laterTitle", { title }) : t("settings.order.downTitle", { title })}
        disabled={c.index === c.count - 1}
        onClick={() => c.move(1)}
        className={BTN}
      >
        <svg {...SVG}>
          <path d={grid ? "M6 4l4 4-4 4" : "M4 6l4 4 4-4"} />
        </svg>
      </button>
      <button type="button" title={hideTitle} aria-label={t("settings.order.hideTitle", { title })} onClick={c.hide} className={BTN}>
        <svg {...SVG}>
          <path d="M4 4l8 8M12 4l-8 8" />
        </svg>
      </button>
    </span>
  );
}

/**
 * Drag handle, move up / down, and hide for the card it sits in. Shows on hover or
 * keyboard focus; renders nothing outside a [`SortableCards`].
 */
export function CardMenu({ title }: { title: string }) {
  const { t } = useT();
  const c = useContext(CardContext);
  if (!c) return null;
  return (
    <Controls
      c={c}
      what="card"
      title={title}
      hideTitle={t("settings.order.hideTool")}
      className={`inline-flex items-center transition-opacity duration-150 ${
        c.always ? "" : "opacity-0 group-hover/card:opacity-100 group-focus-within/card:opacity-100"
      }`}
    />
  );
}

/**
 * The same for one limit bar, at the right end of its label row. It floats over the
 * reset note on hover or focus instead of taking room, so the row never shifts. Renders
 * nothing outside a `SortableCards level="bar"`.
 */
export function BarMenu({ title }: { title: string }) {
  const { t } = useT();
  const c = useContext(BarContext);
  if (!c) return null;
  return (
    <span className="relative -my-1 h-0 w-0 shrink-0 self-center">
      <Controls
        c={c}
        what="bar"
        title={title}
        hideTitle={t("settings.order.hideBar")}
        className={`absolute top-1/2 right-0 inline-flex -translate-y-1/2 items-center rounded-sm bg-card transition-opacity duration-150 ${
          c.always ? "" : "opacity-0 group-hover/bar:opacity-100 group-focus-within/bar:opacity-100"
        }`}
      />
    </span>
  );
}

/**
 * A lone × that hides one limit window, for the ring and number styles where there is no
 * bar row to hold a `BarMenu`. Shows on hover or focus of its `LimitGauge`.
 */
export function HideWindowButton({ title, onHide }: { title: string; onHide: () => void }) {
  const { t } = useT();
  return (
    <button
      type="button"
      title={t("settings.order.hideBar")}
      aria-label={t("settings.order.hideTitle", { title })}
      onClick={onHide}
      className={`${BTN} bg-card opacity-0 transition-opacity duration-150 group-hover/gauge:opacity-100 group-focus-within/gauge:opacity-100`}
    >
      <svg {...SVG}>
        <path d="M4 4l8 8M12 4l-8 8" />
      </svg>
    </button>
  );
}

/**
 * A list of cards the user can reorder by dragging the card or its handle (pointer events, not HTML
 * drag and drop: the Tauri window intercepts that) or with each card's Move up / down.
 * While dragging, the card under the pointer shows a bar where the dragged one will land.
 */
export function SortableCards({
  items,
  onReorder,
  onHide,
  className,
  level = "card",
  axis = "vertical",
  reveal = "hover",
}: {
  items: { key: string; node: ReactNode }[];
  onReorder: (from: number, to: number) => void;
  onHide: (key: string) => void;
  className?: string;
  /** `bar` for a list nested in a card: its own context and hover group, so the card's menu keeps working. */
  level?: "card" | "bar";
  /** `grid` for cards laid out in rows and columns: Move earlier / later, and a vertical drop bar at the card's side. */
  axis?: SortAxis;
  /** `always` keeps every card's controls visible (the popover's Arrange mode); `hover` reveals them on hover or focus. */
  reveal?: "hover" | "always";
}) {
  const Context = level === "bar" ? BarContext : CardContext;
  const group = level === "bar" ? "group/bar" : "group/card";
  const refs = useRef<(HTMLDivElement | null)[]>([]);

  /** The card the pointer is over, else the one whose centre is nearest. */
  const nearest = (x: number, y: number): number => {
    let best = 0;
    let bestScore = Infinity;
    refs.current.forEach((el, i) => {
      if (!el || i >= items.length) return;
      const r = el.getBoundingClientRect();
      const inside = x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
      const score = inside ? -1 : Math.hypot(x - (r.left + r.width / 2), y - (r.top + r.height / 2));
      if (score < bestScore) {
        bestScore = score;
        best = i;
      }
    });
    return best;
  };

  const { drag, startHandle, startSurface } = usePointerReorder({
    count: items.length,
    targetAt: nearest,
    onCommit: onReorder,
  });

  return (
    <div className={className}>
      {items.map((item, i) => {
        const controls: CardControls = {
          axis,
          always: reveal === "always",
          index: i,
          count: items.length,
          dragging: drag?.from === i,
          onHandleDown: startHandle(i),
          move: (d) => onReorder(i, i + d),
          hide: () => onHide(item.key),
        };
        const target = drag !== null && drag.over === i && drag.from !== i;
        return (
          <div
            key={item.key}
            ref={(el) => {
              refs.current[i] = el;
            }}
            onPointerDown={startSurface(i)}
            className={`${group} relative min-w-0 ${drag?.from === i ? "opacity-50" : ""} ${drag ? "cursor-grabbing" : ""}`}
          >
            {target && drag && (
              <span
                aria-hidden
                className={
                  axis === "grid"
                    ? `pointer-events-none absolute inset-y-0 z-10 w-0.5 rounded bg-primary ${drag.over < drag.from ? "-left-1" : "-right-1"}`
                    : `pointer-events-none absolute inset-x-0 z-10 h-0.5 rounded bg-primary ${drag.over < drag.from ? "-top-0.5" : "-bottom-0.5"}`
                }
              />
            )}
            <Context.Provider value={controls}>{item.node}</Context.Provider>
          </div>
        );
      })}
    </div>
  );
}

/**
 * "Hidden: Cursor, Gemini CLI": one quiet line; a click on a name shows that tool again.
 * It adds vertical room only; the panel that holds it owns the side inset (the Usage card's
 * own padding, the popover's `px-2.5`), so the text lines up with its neighbours.
 */
export function HiddenDrawer({ hidden, onShow }: { hidden: UsageLimits[]; onShow: (key: string) => void }) {
  const { t } = useT();
  if (hidden.length === 0) return null;
  return (
    <p className="py-1.5 text-fine text-muted-foreground">
      {t("settings.order.hidden")}{" "}
      {hidden.map((l, i) => (
        <span key={limitKey(l)}>
          {i > 0 && ", "}
          <button
            type="button"
            title={t("settings.order.show", { title: l.title })}
            onClick={() => onShow(limitKey(l))}
            className="rounded-sm text-soft-foreground underline-offset-2 hover:text-foreground hover:underline"
          >
            {l.title}
          </button>
        </span>
      ))}
    </p>
  );
}

/** "Hidden: Weekly · Fable": one quiet line inside a card; a click on a name shows that bar again. */
export function HiddenBars({
  hidden,
  onShow,
}: {
  hidden: { key: string; label: string }[];
  onShow: (key: string) => void;
}) {
  const { t } = useT();
  if (hidden.length === 0) return null;
  return (
    <p className="text-fine text-muted-foreground">
      {t("settings.order.hidden")}{" "}
      {hidden.map((h, i) => (
        <span key={h.key}>
          {i > 0 && ", "}
          <button
            type="button"
            title={t("settings.order.show", { title: h.label })}
            onClick={() => onShow(h.key)}
            className="rounded-sm text-soft-foreground underline-offset-2 hover:text-foreground hover:underline"
          >
            {h.label}
          </button>
        </span>
      ))}
    </p>
  );
}
