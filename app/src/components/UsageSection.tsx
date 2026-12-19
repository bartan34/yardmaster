import type { ReactNode } from "react";

/**
 * A Usage panel (Studio): a flat card with a title, a muted line beside it, and a
 * trailing control. The page lays panels out with gaps; a panel sets no margin.
 */
export function Section({
  title,
  sub,
  trailing,
  children,
  className = "",
}: {
  title: string;
  sub?: ReactNode;
  trailing?: ReactNode;
  children: ReactNode;
  /** Layout only (grid placement). */
  className?: string;
}) {
  return (
    <section className={`card-flat min-w-0 p-4 ${className}`}>
      <div className="mb-3.5 flex flex-wrap items-baseline gap-x-3 gap-y-1">
        <h2 className="text-title font-strong tracking-[-0.01em] text-foreground">{title}</h2>
        {sub && <span className="text-fine text-muted-foreground">{sub}</span>}
        {trailing && <span className="ml-auto flex flex-wrap items-center gap-x-2 gap-y-1">{trailing}</span>}
      </div>
      {children}
    </section>
  );
}
