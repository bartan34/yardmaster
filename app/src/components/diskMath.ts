import { t } from "../i18n";
import type { GrowthBar, GrowthRow, SpacePayload } from "../types";

/** macOS wants this share of the volume free to install updates; the disk bar marks it. */
export const LOW_FREE_SHARE = 0.15;

/** Bars in the "What grew" strip: the last week of the growth chart. */
export const STRIP_DAYS = 7;

/** Bytes as Rust's `size_label` writes them (1024 steps, one decimal): `258.0 GB`. Display arithmetic only. */
export function sizeText(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${bytes} B` : `${value.toFixed(1)} ${units[unit]}`;
}

/**
 * `After Quick clean and an empty Trash: 258.0 GB free (26%)`: what the volume would have
 * once the safe items and what Yardmaster already put in the Trash are gone for good.
 * Moving to the Trash alone frees nothing, hence the words. `null` without a disk or
 * anything safe to clean. The sum uses payload numbers only.
 */
export function afterQuickClean(space: SpacePayload): string | null {
  const disk = space.disk;
  if (!disk || space.safe <= 0 || !space.quick_clean || disk.total <= 0) return null;
  const free = Math.min(disk.total, disk.available + space.safe + space.trash);
  return t("now.diskMath.after", { size: sizeText(free), pct: Math.round((free / disk.total) * 100) });
}

/** The size inside a Trash batch title (`12 items · 3.4 GB`), or the whole title when it has no separator. */
export function batchSize(title: string): string {
  return title.split(" · ").pop() ?? title;
}

export interface StripBar {
  key: string;
  title: string;
  /** 18–100, or `null` when that day was not measured. */
  height: number | null;
  current: boolean;
}

/**
 * The last `STRIP_DAYS` bars of the growth chart, scaled between the smallest and the
 * largest measured total so a few GB of change is visible. Empty when fewer than two of
 * them were measured (no history to show).
 */
export function stripBars(bars: GrowthBar[]): StripBar[] {
  const last = bars.slice(-STRIP_DAYS);
  const totals = last.map((b) => (b.value === "" ? null : b.safe + b.review + b.elsewhere));
  const measured = totals.filter((t): t is number => t !== null);
  if (measured.length < 2) return [];
  const lo = Math.min(...measured);
  const hi = Math.max(...measured);
  return last.map((b, i) => {
    const total = totals[i] ?? null;
    return {
      key: b.key,
      title: b.title,
      height: total === null ? null : hi === lo ? 60 : 18 + ((total - lo) / (hi - lo)) * 82,
      current: b.current,
    };
  });
}

/** The two fastest-growing targets (shrinking ones are left out). */
export function fastestGrowing(rows: GrowthRow[]): GrowthRow[] {
  return rows.filter((r) => r.grew).slice(0, 2);
}

/** Bytes per class over some targets (a group's split bar). Display arithmetic on payload numbers only. */
export function classBytes(targets: readonly { class: "safe" | "review" | "elsewhere"; bytes: number }[]): Record<"safe" | "review" | "elsewhere", number> {
  const out = { safe: 0, review: 0, elsewhere: 0 };
  for (const row of targets) out[row.class] += row.bytes;
  return out;
}
