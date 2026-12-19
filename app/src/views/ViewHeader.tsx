import type { ReactNode } from "react";

/** Title row for a main-window view: title, one line of context, actions on the right. */
export function ViewHeader({ title, subtitle, children }: { title: string; subtitle?: ReactNode; children?: ReactNode }) {
  return (
    <header className="flex items-start gap-3 px-5 pt-4 pb-3">
      <div className="min-w-0 flex-1">
        <h1 className="text-port font-semibold tracking-[-0.02em] text-foreground">{title}</h1>
        {subtitle && <p className="mt-0.5 text-meta text-muted-foreground">{subtitle}</p>}
      </div>
      <div className="flex shrink-0 items-center gap-1.5">{children}</div>
    </header>
  );
}
