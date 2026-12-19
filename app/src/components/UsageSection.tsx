import type { ReactNode } from "react";

/** A Usage section: a hairline above its head, a title, a muted line, and a trailing control. */
export function Section({ title, sub, trailing, children }: { title: string; sub?: ReactNode; trailing?: ReactNode; children: ReactNode }) {
  return (
    <section className="mt-[46px] min-w-0">
      <div className="mb-3.5 flex flex-wrap items-baseline gap-x-3 gap-y-1 pt-[11px] shadow-[inset_0_1px_0_var(--border)]">
        <h2 className="text-ui font-semibold text-foreground">{title}</h2>
        {sub && <span className="text-fine text-muted-foreground">{sub}</span>}
        {trailing && <span className="ml-auto flex flex-wrap items-center gap-x-2 gap-y-1">{trailing}</span>}
      </div>
      {children}
    </section>
  );
}
