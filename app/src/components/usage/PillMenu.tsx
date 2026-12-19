import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode, type RefObject } from "react";
import { Popover } from "../Floating";

/*
  Pill menu: a filter as a rounded pill ("Agent ▾", "Agent: Codex ▾") that opens a glass
  list of choices. `multiple` keeps the list open and checks several (menuitemcheckbox);
  otherwise one choice closes it (menuitemradio). An active filter fills the pill, so
  the state shows in its surface and its words, never in colour alone. Counts are shown
  only when the caller has them. Generic enough for `ui.tsx` (History, Reclaim, Config).
*/

export interface PillOption {
  value: string;
  label: string;
  /** A data token for a dot before the label: `var(--vendor-codex)`. */
  dot?: string | undefined;
  /** Shown at the row's end, only when the caller knows it. */
  count?: string | undefined;
  /** A second muted line (`~/code/shop`). */
  detail?: string | undefined;
}

const CHECK = (
  <svg width="11" height="11" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2 5.2 4.2 7.3 8 2.8" />
  </svg>
);

export function PillMenu({
  label,
  summary,
  options,
  selected,
  onChange,
  multiple = false,
  allLabel,
  width = 240,
}: {
  /** The filter's name: `Agent`. */
  label: string;
  /** What is chosen, after the name (`Codex`, `2 agents`); null when nothing narrows. */
  summary: string | null;
  options: readonly PillOption[];
  /** Chosen values; empty means every one (the "All" row). */
  selected: readonly string[];
  onChange: (next: string[]) => void;
  multiple?: boolean;
  /** The first row, which clears the filter: `All agents`. */
  allLabel: string;
  width?: number;
}) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const active = selected.length > 0;
  const close = () => {
    setOpen(false);
    button.current?.focus({ preventScroll: true });
  };
  const pick = (value: string | null) => {
    if (value === null) onChange([]);
    else if (!multiple) onChange([value]);
    else onChange(selected.includes(value) ? selected.filter((v) => v !== value) : [...selected, value]);
    if (!multiple) close();
  };
  const onKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    const all = [...(list.current?.querySelectorAll<HTMLElement>("[role^=menuitem]") ?? [])];
    const at = all.indexOf(document.activeElement as HTMLElement);
    const n = all.length;
    let to: number | null = null;
    if (e.key === "ArrowDown") to = (at + 1) % n;
    else if (e.key === "ArrowUp") to = (at - 1 + n) % n;
    else if (e.key === "Home") to = 0;
    else if (e.key === "End") to = n - 1;
    else if (e.key === "Tab") {
      e.preventDefault();
      close();
      return;
    }
    if (to === null || n === 0) return;
    e.preventDefault();
    all[to]?.focus();
  };
  const role = multiple ? "menuitemcheckbox" : "menuitemradio";
  const row = (key: string, on: boolean, onClick: () => void, body: ReactNode) => (
    <button
      key={key}
      type="button"
      role={role}
      aria-checked={on}
      tabIndex={-1}
      onClick={onClick}
      className="flex min-h-[30px] w-full shrink-0 items-center gap-2 rounded-sm px-2 py-1 text-left text-ui text-foreground outline-none transition-colors duration-100 hover:bg-selected focus:bg-selected"
    >
      <span aria-hidden className={`grid h-3.5 w-3.5 shrink-0 place-items-center text-primary-ink ${multiple ? "rounded-xs shadow-[inset_0_0_0_1px_var(--muted-foreground)]" : ""}`}>
        {on && CHECK}
      </span>
      {body}
    </button>
  );
  return (
    <>
      <button
        ref={button}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className={`inline-flex h-7 shrink-0 items-center gap-1.5 rounded-full px-[11px] text-meta whitespace-nowrap transition-[background-color,color,box-shadow] duration-200 ease-out-quick ${
          active || open ? "bg-selected text-foreground hover:bg-accent" : "text-soft-foreground shadow-[inset_0_0_0_1px_var(--border)] hover:bg-muted hover:text-foreground"
        }`}
      >
        <span className={active ? "text-muted-foreground" : ""}>{active ? `${label}:` : label}</span>
        {active && summary && <span className="max-w-[160px] truncate font-medium">{summary}</span>}
        <svg aria-hidden width="10" height="10" viewBox="0 0 10 10" className="text-muted-foreground" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
          <path d="M2.5 4 5 6.5 7.5 4" />
        </svg>
      </button>
      <Popover anchor={button} open={open} onClose={close} label={label} placement="bottom-start" width={width} trap={false} role="menu" className="rounded-lg">
        <FocusFirst list={list} />
        <div ref={list} className="flex max-h-[320px] flex-col p-[5px]" onKeyDown={onKeyDown}>
          {row("__all", !active, () => pick(null), <span className="min-w-0 flex-1 truncate">{allLabel}</span>)}
          <div role="separator" className="-mx-[5px] my-[5px] h-px shrink-0 bg-border" />
          {options.map((o) =>
            row(
              o.value,
              selected.includes(o.value),
              () => pick(o.value),
              <>
                {o.dot && <span aria-hidden className="h-2 w-2 shrink-0 rounded-full" style={{ background: o.dot }} />}
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate">{o.label}</span>
                  {o.detail && <span className="truncate text-fine text-muted-foreground">{o.detail}</span>}
                </span>
                {o.count && <span className="tnum shrink-0 font-mono text-fine text-muted-foreground">{o.count}</span>}
              </>,
            ),
          )}
        </div>
      </Popover>
    </>
  );
}

/** Mounts with the open list (Popover renders nothing while closed): focus the checked row, else the first. */
function FocusFirst({ list }: { list: RefObject<HTMLDivElement | null> }) {
  useEffect(() => {
    const id = requestAnimationFrame(() => {
      const el = list.current?.querySelector<HTMLElement>("[aria-checked=true]") ?? list.current?.querySelector<HTMLElement>("[role^=menuitem]");
      el?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(id);
  }, [list]);
  return null;
}
