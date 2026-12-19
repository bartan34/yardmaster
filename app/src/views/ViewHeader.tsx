import type { ReactNode } from "react";

/**
 * Title row for a main-window view (Studio): display title with one line of context
 * beside it on the baseline, actions on the right. At least `--view-header-h` tall,
 * padded with `--view-pad` so every view lines up with the sidebar's brand row.
 */
export function ViewHeader({ title, subtitle, children }: { title: string; subtitle?: ReactNode; children?: ReactNode }) {
  return (
    <header className="flex min-h-[var(--view-header-h)] shrink-0 items-center gap-3 px-[var(--view-pad)] pt-3 pb-2">
      <div className="flex min-w-0 flex-1 items-baseline gap-2.5">
        <h1 className="shrink-0 font-display text-view font-strong tracking-[-0.02em] text-foreground">{title}</h1>
        {subtitle && <p className="min-w-0 truncate text-meta text-muted-foreground">{subtitle}</p>}
      </div>
      <div className="flex shrink-0 items-center gap-1.5">{children}</div>
    </header>
  );
}
