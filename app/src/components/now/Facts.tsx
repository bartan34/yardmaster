import type { ReactNode } from "react";
import type { MenuEntry, MenuItem } from "../ContextMenu";
import { Icon } from "../icons";
import { Button } from "../ui";

/**
 * A detail's facts: terms on the left, values on the right, one fact per line. `wide`
 * gives the terms more room (the inspector); values truncate with their full text in a
 * tooltip.
 */
export function Facts({ children, wide = false }: { children: ReactNode; wide?: boolean }) {
  return (
    <dl className={`grid ${wide ? "grid-cols-[76px_minmax(0,1fr)]" : "grid-cols-[64px_minmax(0,1fr)]"} gap-x-3 gap-y-[5px] text-meta`}>
      {children}
    </dl>
  );
}

/**
 * One fact. `mono` for paths, pids, and commands; `strike` for a value that is no longer
 * true (a folder that is gone); `wrap` lets a long value break instead of truncating.
 * Without `term` the value continues the previous fact on its own line.
 */
export function Fact({
  term,
  children,
  mono = false,
  strike = false,
  wrap = false,
  title,
}: {
  term?: ReactNode;
  children: ReactNode;
  mono?: boolean;
  strike?: boolean;
  wrap?: boolean;
  title?: string | undefined;
}) {
  return (
    <>
      {term !== undefined && <dt className="pt-px text-ui text-muted-foreground">{term}</dt>}
      <dd
        title={title}
        className={`min-w-0 text-soft-foreground ${term === undefined ? "col-start-2" : ""} ${wrap ? "break-all" : "truncate"} ${
          mono ? "tnum font-mono text-fine" : ""
        } ${strike ? "line-through" : ""}`}
      >
        {children}
      </dd>
    </>
  );
}

/** A named row of actions. `short` gives a button a shorter label than the menu's. */
export interface ActionGroup {
  id: string;
  label?: string | undefined;
  items: MenuEntry[];
}

/**
 * Actions grouped by what they work on (link, folder, explain), as buttons. The items
 * come from the one action list (`lib/actions.tsx`) the context menu also shows, so the
 * two never drift. `stacked` puts each group's name above its buttons (a narrow pane).
 */
export function ActionGroups({
  groups,
  short = {},
  stacked = false,
}: {
  groups: ActionGroup[];
  short?: Record<string, string>;
  stacked?: boolean;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      {groups
        .filter((g) => g.items.length > 0)
        .map((g) => (
          <div key={g.id} className={stacked ? "flex flex-col gap-1" : "flex flex-wrap items-center gap-1"}>
            {g.label && <span className={`text-ui text-muted-foreground ${stacked ? "" : "pr-1"}`}>{g.label}</span>}
            <div className={`flex flex-wrap items-center gap-1 ${stacked ? "-ml-1" : ""}`}>
              {g.items.map((a) => (
                <Button
                  key={a.id}
                  size="sm"
                  icon={a.icon}
                  onClick={a.onSelect}
                  disabled={a.disabled ?? false}
                  title={a.shortcut ? `${a.label} (${a.shortcut})` : a.label}
                >
                  {short[a.id] ?? a.short ?? a.label}
                </Button>
              ))}
            </div>
          </div>
        ))}
    </div>
  );
}

/**
 * The safety sentence (what Stop would do, or why it may not) beside the control that
 * acts on it. `stacked` (the inspector footer): sentence above, control full width.
 */
export function SafetyBox({
  children,
  action,
  stacked = false,
  protectedNote = false,
}: {
  /** The sentence, from Rust (`RowDisplay.safety`). */
  children: ReactNode;
  /** Stop, or the "protected" note. */
  action: ReactNode;
  stacked?: boolean;
  /** A protected row: a shield mark before the sentence. */
  protectedNote?: boolean;
}) {
  if (stacked) {
    return (
      <div className="flex flex-col gap-2">
        <p className="flex items-start gap-1.5 text-meta leading-snug text-soft-foreground [text-wrap:pretty]">
          {protectedNote && (
            <span className="mt-px shrink-0 text-muted-foreground">
              <Icon.Shield />
            </span>
          )}
          <span>{children}</span>
        </p>
        {action}
      </div>
    );
  }
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
      <p className="min-w-[55%] flex-1 text-meta leading-snug text-soft-foreground [text-wrap:pretty]">{children}</p>
      {action}
    </div>
  );
}

/** The entries of an action list, without separators and headings. */
export function entries(items: readonly MenuItem[]): MenuEntry[] {
  return items.filter((a): a is MenuEntry => typeof a !== "string" && "id" in a);
}
