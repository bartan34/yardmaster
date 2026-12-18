import type { UsageLimits, UsageMeter } from "../types";

/**
 * The tool's window closest to its limit, as Rust ranks them (`Limits.closest`: most
 * used first, a window that already reset last); the first of those still shown, since
 * the user may have hidden some. Undefined without a reading.
 */
export function closestWindow(l: UsageLimits): UsageMeter | undefined {
  for (const key of l.closest) {
    const w = l.windows.find((m) => m.key === key);
    if (w) return w;
  }
  return l.windows[0];
}

/** A tool's limits as one surface shows them: its windows minus the ones hidden there. */
export type ShownLimits = UsageLimits & {
  /** Windows the surface hides; with none left, the row says so instead of "no limit read". */
  hiddenWindows: number;
};

/** `l` with the windows `hidden(key)` names left out, counting them. */
export function withoutWindows(l: UsageLimits, hidden: (key: string) => boolean): ShownLimits {
  const windows = l.windows.filter((w) => !hidden(w.key));
  return { ...l, windows, hiddenWindows: l.windows.length - windows.length };
}
