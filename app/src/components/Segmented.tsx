import { useCallback, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";

/*
  Option switches (docs/design.md § Option switches). One component, three shapes:

    segmented  filters and settings: a pill track on `muted` with a raised pill that
               slides to the chosen option; the chosen label is also set in the strong
               weight, so the state never rests on colour alone.
    tabs       a view's sections: text tabs with a 2.5 px primary rule that slides under
               the chosen one (the TabBar look, inline).
    menu       long lists (more than MENU_AFTER options): one compact button that names
               the group and the choice and opens the platform's own menu (a native
               select), so nine agents never become a wall of text.

  Keyboard (WAI-ARIA radio group / tabs): Tab reaches only the chosen option (roving
  tabindex), arrows move and choose (wrapping), Home and End jump to the ends.
*/

export interface SegmentOption<T extends string> {
  value: T;
  label: ReactNode;
  title?: string | undefined;
}

/** Above this many options, `overflow="auto"` turns the switch into a menu. */
export const MENU_AFTER = 7;

type Variant = "segmented" | "tabs";
type Overflow = "auto" | "menu" | "scroll";

/** Position of the sliding indicator, relative to the row that holds the options. */
interface Place {
  x: number;
  w: number;
  /** False for the first placement (and after the row was hidden): jump, do not slide. */
  slide: boolean;
}

/**
 * Measures the chosen item inside `row` and follows it: on a new choice, when the row or
 * an item resizes (fonts, the text-size setting, a kept view shown again, a trailing
 * control coming or going), and on first paint
 * before the browser draws, so the indicator never flashes at the wrong place.
 */
export function useSlidingIndicator(index: number) {
  const row = useRef<HTMLDivElement>(null);
  const items = useRef<(HTMLElement | null)[]>([]);
  const [place, setPlace] = useState<Place | null>(null);

  const measure = useCallback(() => {
    const el = index >= 0 ? items.current[index] : null;
    if (!el || el.offsetWidth === 0) {
      // Hidden (display: none in a kept view) or nothing chosen: forget the old spot so
      // the next real measurement jumps instead of sliding in from nowhere.
      setPlace(null);
      return;
    }
    setPlace((prev) => {
      const next = { x: el.offsetLeft, w: el.offsetWidth, slide: prev !== null };
      return prev && prev.x === next.x && prev.w === next.w ? prev : next;
    });
  }, [index]);

  useLayoutEffect(() => {
    measure();
  }, [measure]);

  useLayoutEffect(() => {
    const node = row.current;
    if (!node || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => measure());
    observer.observe(node);
    // The items too: a trailing control or a count badge can reflow them inside a row
    // that keeps its own size.
    for (const item of items.current) if (item) observer.observe(item);
    return () => observer.disconnect();
  });

  const ref = (i: number) => (el: HTMLElement | null) => {
    items.current[i] = el;
  };

  return { row, ref, place };
}

/** Arrow keys, Home, and End for a row of options; returns the index to move to. */
function keyTarget(key: string, from: number, count: number): number | null {
  switch (key) {
    case "ArrowRight":
    case "ArrowDown":
      return (from + 1) % count;
    case "ArrowLeft":
    case "ArrowUp":
      return (from - 1 + count) % count;
    case "Home":
      return 0;
    case "End":
      return count - 1;
    default:
      return null;
  }
}

/** Moves focus and choice together, as a radio group and auto-activated tabs do. */
function useRovingKeys<T extends string>(options: readonly SegmentOption<T>[], onChange: (next: T) => void) {
  const buttons = useRef<(HTMLButtonElement | null)[]>([]);
  const onKeyDown = (i: number) => (e: KeyboardEvent<HTMLButtonElement>) => {
    const to = keyTarget(e.key, i, options.length);
    if (to === null) return;
    e.preventDefault();
    // Views listen for arrows (row navigation); a switch that handled the key keeps it.
    e.stopPropagation();
    const next = options[to];
    if (!next) return;
    buttons.current[to]?.focus();
    buttons.current[to]?.scrollIntoView({ block: "nearest", inline: "nearest" });
    onChange(next.value);
  };
  return { buttons, onKeyDown };
}

function isText(label: ReactNode): label is string | number {
  return typeof label === "string" || typeof label === "number";
}

/**
 * The label twice in one grid cell: the visible one, and an invisible semibold copy
 * that sets the width, so choosing an option (which sets it in semibold) never makes
 * the row jump.
 */
function SteadyLabel({ children, strong }: { children: ReactNode; strong: boolean }) {
  return (
    <span className="grid">
      <span className={`col-start-1 row-start-1 inline-flex items-center justify-center gap-1 ${strong ? "font-strong" : "font-medium"}`}>
        {children}
      </span>
      <span aria-hidden className="invisible col-start-1 row-start-1 inline-flex items-center justify-center gap-1 font-strong">
        {children}
      </span>
    </span>
  );
}

/**
 * Mutually exclusive choice: a segmented control (filters, settings), text tabs
 * (`variant="tabs"`, a view's sections), or, with more than `MENU_AFTER` text options, a
 * compact menu button. The props of the original control are unchanged; everything new
 * is optional.
 */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
  variant = "segmented",
  size = "md",
  overflow = "auto",
}: {
  value: T;
  options: readonly SegmentOption<T>[];
  onChange: (next: T) => void;
  /** Spoken name of the group; also the muted prefix of the menu button. */
  label: string;
  /** `tabs` for switching a view's sections; `segmented` (default) for filters and settings. */
  variant?: Variant;
  /** `sm` for a switch inside a section label or a dense row. */
  size?: "sm" | "md";
  /**
   * `auto` (default): a menu above `MENU_AFTER` options when every label is text, else a
   * row. `menu` always collapses (text labels only), `scroll` never does: the row scrolls
   * sideways when it does not fit.
   */
  overflow?: Overflow;
}) {
  const allText = options.every((o) => isText(o.label));
  const asMenu = allText && (overflow === "menu" || (overflow === "auto" && options.length > MENU_AFTER));
  if (asMenu) return <MenuSwitch value={value} options={options} onChange={onChange} label={label} size={size} />;
  if (variant === "tabs") return <TabsSwitch value={value} options={options} onChange={onChange} label={label} size={size} />;
  return <TrackSwitch value={value} options={options} onChange={onChange} label={label} size={size} />;
}

interface SwitchProps<T extends string> {
  value: T;
  options: readonly SegmentOption<T>[];
  onChange: (next: T) => void;
  label: string;
  size: "sm" | "md";
}

/** Pill track, raised sliding pill, the chosen label in the strong weight. */
function TrackSwitch<T extends string>({ value, options, onChange, label, size }: SwitchProps<T>) {
  const index = options.findIndex((o) => o.value === value);
  const { row, ref, place } = useSlidingIndicator(index);
  const { buttons, onKeyDown } = useRovingKeys(options, onChange);
  return (
    <div className="seg-track inline-flex max-w-full rounded-full p-[3px]">
      <div
        ref={row}
        role="radiogroup"
        aria-label={label}
        className="seg-scroll relative flex min-w-0 overflow-x-auto rounded-full"
      >
        {place && (
          <span
            aria-hidden
            className={`seg-thumb pointer-events-none absolute inset-y-0 left-0 rounded-full ${place.slide ? "seg-slide" : ""}`}
            style={{ width: place.w, transform: `translateX(${place.x}px)` }}
          />
        )}
        {options.map((o, i) => {
          const active = i === index;
          return (
            <button
              key={o.value}
              ref={(el) => {
                buttons.current[i] = el;
                ref(i)(el);
              }}
              type="button"
              role="radio"
              aria-checked={active}
              // Roving tabindex; with nothing chosen the first option takes the stop.
              tabIndex={active || (index < 0 && i === 0) ? 0 : -1}
              title={o.title}
              onClick={() => onChange(o.value)}
              onKeyDown={onKeyDown(i)}
              className={`seg-item relative z-[1] inline-flex shrink-0 items-center justify-center whitespace-nowrap rounded-full transition-[color,background-color] duration-200 ease-out-quick ${
                size === "sm" ? "h-[22px] min-w-7 px-2.5 text-fine" : "h-[26px] min-w-8 px-3 text-ui"
              } ${active ? "text-foreground" : "text-muted-foreground hover:text-foreground"}`}
            >
              <SteadyLabel strong={active}>{o.label}</SteadyLabel>
            </button>
          );
        })}
      </div>
    </div>
  );
}

/** Text tabs with a sliding 2.5 px primary rule; for the sections of one view. */
function TabsSwitch<T extends string>({ value, options, onChange, label, size }: SwitchProps<T>) {
  const index = options.findIndex((o) => o.value === value);
  const { row, ref, place } = useSlidingIndicator(index);
  const { buttons, onKeyDown } = useRovingKeys(options, onChange);
  return (
    <div
      ref={row}
      role="tablist"
      aria-label={label}
      className="seg-scroll relative flex max-w-full min-w-0 items-stretch gap-[18px] overflow-x-auto shadow-[inset_0_-1px_0_var(--border)]"
    >
      {options.map((o, i) => {
        const active = i === index;
        return (
          <button
            key={o.value}
            ref={(el) => {
              buttons.current[i] = el;
              ref(i)(el);
            }}
            type="button"
            role="tab"
            aria-selected={active}
            tabIndex={active || (index < 0 && i === 0) ? 0 : -1}
            title={o.title}
            onClick={() => onChange(o.value)}
            onKeyDown={onKeyDown(i)}
            className={`seg-item inline-flex shrink-0 items-center whitespace-nowrap transition-colors duration-200 ease-out-quick ${
              size === "sm" ? "h-7 text-fine" : "h-8 text-ui"
            } ${active ? "text-foreground" : "text-muted-foreground hover:text-foreground"}`}
          >
            <SteadyLabel strong={active}>{o.label}</SteadyLabel>
          </button>
        );
      })}
      {place && (
        <span
          aria-hidden
          className={`seg-rule pointer-events-none absolute bottom-0 left-0 h-[2.5px] rounded-full bg-primary ${place.slide ? "seg-slide" : ""}`}
          style={{ width: place.w, transform: `translateX(${place.x}px)` }}
        />
      )}
    </div>
  );
}

/**
 * A long list as one button: the group's name muted, the choice in ink, a chevron. The
 * native select on top handles the menu, the keyboard (arrows, type to find), and the
 * screen reader, and draws the platform's own menu with a check on the current choice.
 */
function MenuSwitch<T extends string>({ value, options, onChange, label, size }: SwitchProps<T>) {
  const current = options.find((o) => o.value === value);
  const text = current && isText(current.label) ? String(current.label) : String(value);
  return (
    <span
      title={current?.title}
      className={`seg-menu relative inline-flex max-w-full items-center gap-1.5 rounded-full pr-2.5 pl-3 transition-colors duration-200 ease-out-quick ${
        size === "sm" ? "h-7 text-fine" : "h-8 text-ui"
      }`}
    >
      <span aria-hidden className="shrink-0 text-muted-foreground">
        {label}
      </span>
      <span aria-hidden className="min-w-0 truncate font-strong text-foreground">
        {text}
      </span>
      <svg aria-hidden width="10" height="10" viewBox="0 0 10 10" className="shrink-0 text-muted-foreground" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
        <path d="M2.5 4 5 6.5 7.5 4" />
      </svg>
      <select
        aria-label={label}
        value={value}
        onChange={(e) => {
          const next = options.find((o) => o.value === e.target.value);
          if (next) onChange(next.value);
        }}
        onKeyDown={(e) => e.stopPropagation()}
        className="absolute inset-0 h-full w-full cursor-default appearance-none rounded-full opacity-0"
      >
        {options.map((o) => (
          <option key={o.value} value={o.value} title={o.title}>
            {isText(o.label) ? String(o.label) : o.value}
          </option>
        ))}
      </select>
    </span>
  );
}
