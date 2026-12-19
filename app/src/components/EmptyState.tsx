import type { ReactNode } from "react";
import { Mark } from "./icons";

/**
 * Centered placeholder for an empty list or a view with nothing to show (Studio):
 * a soft round badge with the brand mark (or `icon`), a title, a short balanced hint,
 * and an optional action under it (a `Button`, usually `variant="secondary"`).
 */
export function EmptyState({ title, hint, icon, action }: { title: string; hint: string; icon?: ReactNode; action?: ReactNode }) {
  return (
    <div className="rise flex h-full flex-col items-center justify-center gap-1.5 px-8 py-10 text-center">
      <span
        className="mb-2 grid h-11 w-11 place-items-center rounded-full bg-muted text-muted-foreground shadow-[inset_0_0_0_1px_var(--border)]"
        aria-hidden
      >
        {icon ?? <Mark size={22} />}
      </span>
      <p className="text-title font-strong text-foreground">{title}</p>
      <p className="max-w-[280px] text-meta leading-snug text-muted-foreground [text-wrap:balance]">{hint}</p>
      {action && <div className="mt-3">{action}</div>}
    </div>
  );
}
