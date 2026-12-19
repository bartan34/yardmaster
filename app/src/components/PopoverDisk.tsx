import { t, useT } from "../i18n";
import type { SpacePayload } from "../types";
import { classFill } from "../views/ReclaimClean";
import { afterQuickClean, LOW_FREE_SHARE } from "./diskMath";

/** One-line summary for a collapsed section: "71.2 GB free · 12 GB safe to clean", or the measured total when there is no disk, or "—". */
export function diskSummary(space: SpacePayload | null): string {
  if (!space) return "—";
  if (space.disk) return t("now.popoverDisk.summary", { free: space.disk.free_label, safe: space.safe_label });
  return space.total_label;
}

/** The popover Now tab's Disk section body: one stacked bar of the home volume (used, safe to clean, free) with a legend. Every figure and label comes from Rust. */
export function PopoverDisk({ space }: { space: SpacePayload | null }) {
  const { t, rich } = useT();
  if (!space) return <span className="text-meta text-muted-foreground">{t("now.popoverDisk.measuring")}</span>;
  const disk = space.disk;
  const measuring = space.scanning && ` · ${t("now.popoverDisk.measuringNote")}`;

  if (!disk) {
    return (
      <div className="flex flex-col gap-0.5 text-meta text-muted-foreground">
        <span className="tnum">
          {rich("now.popoverDisk.measured", { total: space.total_label }, { v: (s) => <span className="font-mono text-soft-foreground">{s}</span> })}
        </span>
        <span className="tnum">
          {rich("now.popoverDisk.safe", { safe: space.safe_label }, { v: (s) => <span className="font-mono text-soft-foreground">{s}</span> })}
          {measuring}
        </span>
      </div>
    );
  }

  const total = Math.max(1, disk.total);
  const used = Math.max(0, disk.total - disk.available);
  const safe = Math.min(Math.max(0, space.safe), used);
  const other = Math.max(0, used - safe);
  const pct = (bytes: number) => (bytes > 0 ? Math.max(2, Math.min(100, (bytes / total) * 100)) : 0);
  const usedPct = Math.round((used / total) * 100);
  const after = afterQuickClean(space);

  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-baseline justify-between gap-2">
        <span className="flex items-baseline gap-1.5">
          <span className={`numeral tnum text-view leading-none ${disk.low ? "text-primary-ink" : "text-foreground"}`}>{disk.free}</span>
          <span className="text-meta text-soft-foreground">{t("now.popoverDisk.free")}</span>
        </span>
        <span className="tnum text-fine text-muted-foreground">{t("now.popoverDisk.of", { total: disk.total_label })}</span>
      </div>
      <span
        className="relative flex h-2.5 overflow-hidden rounded-full bg-track"
        role="img"
        aria-label={t("now.popoverDisk.aria", { used: usedPct, safe: space.safe_label, free: disk.free })}
      >
        <span className={`block h-full ${disk.low ? "bg-primary" : "bg-muted-foreground"}`} style={{ width: `${pct(other)}%` }} />
        <span className={`block h-full ${classFill("safe")}`} style={{ width: `${pct(safe)}%` }} />
        <span
          aria-hidden
          title={t("now.popoverDisk.markerTitle")}
          className="absolute inset-y-0 w-[1.5px] bg-soft-foreground"
          style={{ left: `${(1 - LOW_FREE_SHARE) * 100}%` }}
        />
      </span>
      <div className="flex flex-wrap items-center gap-x-3 text-fine text-muted-foreground">
        <span className="tnum flex items-center gap-1">
          <span aria-hidden className={`h-1.5 w-1.5 rounded-full ${classFill("safe")}`} />
          {t("now.popoverDisk.safePlain", { safe: space.safe_label })}
          {measuring}
        </span>
        {disk.low && <span className="text-primary-ink">{t("now.popoverDisk.low")}</span>}
      </div>
      {after && <span className="tnum text-fine leading-snug text-soft-foreground">{after}</span>}
      {space.trash_note && <span className="text-fine leading-snug text-muted-foreground">{space.trash_note}</span>}
    </div>
  );
}
