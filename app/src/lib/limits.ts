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
