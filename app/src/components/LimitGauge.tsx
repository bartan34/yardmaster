import type { ReactNode } from "react";
import { useT } from "../i18n";
import { LevelNote, Meter, PaceLine, Ring } from "./ui";
import type { LimitStyle, UsageMeter } from "../types";

/**
 * One limit window drawn the way the settings ask (`LimitStyle`): a ring or a bar with a
 * pace tick, or the percentage as a figure. The pace line ("8% in reserve · Lasts until
 * reset") shows under it whenever Rust sent one (Settings → Limits → pace). Shared by
 * the Usage cards and the Now Limits tile.
 *
 * `actions` sit at the right end of the label row in `bar` style (a `BarMenu`); in
 * `ring` and `number` they float over the top-right corner and show on hover or focus.
 */
export function LimitGauge({
  tool,
  window: w,
  style,
  actions,
}: {
  /** The tool's title, for the spoken name: `Claude Code`. */
  tool: string;
  window: UsageMeter;
  style: LimitStyle;
  /** Hover controls for this window. */
  actions?: ReactNode;
}) {
  const { t } = useT();
  const label = t("usage.gauge.toolLimit", { tool, label: w.label });
  const marker = w.pace?.marker;
  if (style === "bar") {
    return (
      <Meter
        label={t("usage.gauge.windowLimit", { label: w.label })}
        value={w.used}
        percent={w.fill}
        note={w.reset}
        level={w.level}
        levelLabel={w.level_label}
        dim={w.reset_since}
        marker={marker}
        pace={w.pace}
        actions={actions}
      />
    );
  }
  return (
    <div className="group/gauge relative">
      {style === "ring" ? (
        <Ring
          label={label}
          percent={w.fill}
          value={`${w.fill}%`}
          valueText={w.used}
          caption={`${w.label} · ${showsWord(w)}`}
          detail={w.reset}
          level={w.level}
          levelLabel={w.level_label}
          dim={w.reset_since}
          marker={marker}
          pace={w.pace}
        />
      ) : (
        <NumberGauge label={label} w={w} />
      )}
      {actions && <span className="absolute -top-1 -right-1">{actions}</span>}
    </div>
  );
}

/** The `number` style: the percentage as a mono figure, the label and reset under it, no graphic. */
function NumberGauge({ label, w }: { label: string; w: UsageMeter }) {
  const value = `${w.fill}%`;
  return (
    <figure className="m-0 flex min-w-[76px] flex-col items-center gap-0.5 text-center">
      <span
        role="meter"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(Math.min(100, Math.max(0, w.fill)))}
        aria-valuetext={[w.used, w.level_label, w.pace?.label].filter(Boolean).join(", ")}
        className={`tnum font-mono text-port font-semibold ${w.reset_since ? "text-muted-foreground" : "text-foreground"}`}
      >
        {value}
      </span>
      <figcaption className="flex flex-col items-center gap-0.5">
        <span className="text-meta text-soft-foreground">
          {w.label} · {showsWord(w)}
        </span>
        {w.level_label ? (
          <LevelNote level={w.level}>{w.level_label}</LevelNote>
        ) : (
          <span className="text-fine text-muted-foreground">{w.reset}</span>
        )}
        {w.pace && <PaceLine pace={w.pace} className="max-w-[9.5rem] text-balance" />}
      </figcaption>
    </figure>
  );
}

/**
 * "used" or "left", from Rust's own wording (`43% used`, `57% left`), for the styles
 * whose figure has no room for it.
 */
function showsWord(w: UsageMeter): string {
  const space = w.used.indexOf(" ");
  return space < 0 ? w.used : w.used.slice(space + 1);
}
