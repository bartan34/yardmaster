import { useState, type ReactNode } from "react";
import { EmptyState } from "../components/EmptyState";
import { Icon } from "../components/icons";
import { Button, VendorDot } from "../components/ui";
import { t, useT } from "../i18n";
import { agentId, type Agent, type ConfigUsage } from "../types";

/* Pieces the Config sections share (`ConfigView`, `ConfigMcp`, `ConfigBudget`, `ConfigRules`, `ConfigHooks`). */

export function usageNote(): string {
  return t("config.usage.note");
}

export function messageOf(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function Empty({ title, hint, action }: { title: string; hint: string; action?: ReactNode }) {
  return (
    <div className={action ? "h-60" : "h-48"}>
      <EmptyState title={title} hint={hint} action={action} />
    </div>
  );
}

/**
 * `focusKey` is the id a finding's `target` names; `ConfigView` scrolls the row into view
 * and flashes it (`data-flash`) when a finding leads here.
 */
export function Row({ children, focusKey }: { children: ReactNode; focusKey?: string }) {
  return (
    <li
      data-focus-key={focusKey}
      className="group/row flex flex-col gap-0.5 rounded-md px-2.5 py-1.5 transition-colors duration-300 hover:bg-muted data-[flash]:bg-primary/15"
    >
      {children}
    </li>
  );
}

/** `user`, or `local · ~/code/app`. */
export function where(scope: string, project: string | null): string {
  return project ? `${scope} · ${project}` : scope;
}

/**
 * Row actions show on hover or keyboard focus and take no height from the row. They
 * take no width either until then, so the name keeps the room; the buttons stay in the
 * tab order, and focusing one opens them. `self-center` keeps the clipped box out of
 * baseline alignment, which would otherwise align its bottom edge and push the line down.
 */
export function RowActions({ children }: { children: ReactNode }) {
  return (
    <span className="-my-1 ml-auto flex max-w-0 shrink-0 items-center self-center gap-0.5 overflow-hidden opacity-0 transition-opacity duration-150 group-hover/row:max-w-none group-hover/row:overflow-visible group-hover/row:opacity-100 group-focus-within/row:max-w-none group-focus-within/row:overflow-visible group-focus-within/row:opacity-100">
      {children}
    </span>
  );
}

/** The button and the line that say how the counts were made. */
export function UsageBar({
  usage,
  counting,
  onCount,
}: {
  usage: ConfigUsage | null;
  counting: boolean;
  onCount: () => void;
}) {
  const { t } = useT();
  return (
    <>
      <Button size="sm" disabled={counting} title={usageNote()} onClick={onCount}>
        {counting ? t("config.usage.counting") : usage ? t("config.usage.countAgain") : t("config.usage.count")}
      </Button>
      <span className="text-fine text-muted-foreground">
        {counting
          ? t("config.usage.reading")
          : usage
            ? t("config.usage.last", { days: usage.days, note: usage.note })
            : usageNote()}
      </span>
    </>
  );
}

/** A set of open keys, for rows that expand. */
export function useOpenSet(): [ReadonlySet<string>, (key: string) => void] {
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const toggle = (key: string) =>
    setOpen((prev) => {
      const next = new Set(prev);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  return [open, toggle];
}

/** Each agent's dot beside its name: `● Claude Code  ● Codex`. Dots never stand alone. */
export function AgentMarks({ ids, labels, className = "" }: { ids: Agent[]; labels: string[]; className?: string }) {
  return (
    <span className={`flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-0.5 ${className}`}>
      {labels.map((label, i) => (
        <span key={`${label}${i}`} className="inline-flex min-w-0 items-center gap-1.5 whitespace-nowrap">
          <VendorDot agent={agentId(ids[i])} />
          {label}
        </span>
      ))}
    </span>
  );
}

/** The chevron of a row that expands; the row's own button carries the label. */
export function Chevron({ open }: { open: boolean }) {
  return (
    <span className="inline-flex h-3 w-3 shrink-0 items-center justify-center self-center text-muted-foreground [&_svg]:h-3 [&_svg]:w-3">
      <Icon.Chevron open={open} />
    </span>
  );
}

/** Small warning mark beside words that say what is wrong; never colour alone. */
export function WarnMark() {
  return (
    <svg width="11" height="11" viewBox="0 0 16 16" aria-hidden fill="none" stroke="var(--level-warn)" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" className="shrink-0 self-center">
      <path d="M8 2.5 14 13H2L8 2.5ZM8 6.5v3M8 11.6v.1" />
    </svg>
  );
}
