import { useRef, useState, type ReactNode } from "react";
import { useT } from "../i18n";
import type { Level, Pace } from "../types";
import { useSlidingIndicator } from "./Segmented";

export { MENU_AFTER, Segmented, type SegmentOption } from "./Segmented";

/* Primitives shared by every view. Keep them dumb: no port logic, no IPC. */

type ButtonVariant = "ghost" | "secondary" | "soft" | "destructive";

export function Button({
  children,
  onClick,
  variant = "ghost",
  icon,
  title,
  "aria-label": ariaLabel,
  disabled = false,
  autoFocus = false,
  size = "md",
}: {
  children: ReactNode;
  onClick: () => void;
  variant?: ButtonVariant;
  icon?: ReactNode;
  title?: string | undefined;
  "aria-label"?: string | undefined;
  disabled?: boolean;
  autoFocus?: boolean;
  size?: "sm" | "md";
}) {
  const tone: Record<ButtonVariant, string> = {
    ghost: "text-soft-foreground hover:bg-muted hover:text-foreground",
    secondary: "bg-muted text-foreground hover:bg-accent",
    destructive: "text-destructive-ink hover:bg-destructive/10",
    soft: "bg-primary/15 text-primary-ink hover:bg-primary/22",
  };
  return (
    <button
      type="button"
      title={title}
      aria-label={ariaLabel}
      disabled={disabled}
      autoFocus={autoFocus}
      onClick={onClick}
      className={`inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap rounded-sm font-medium transition-[background-color,color,transform] duration-150 ease-out-quick active:scale-[0.97] disabled:opacity-40 disabled:active:scale-100 ${
        size === "sm" ? "h-6 px-1.5 text-fine" : "h-7 px-2 text-ui"
      } ${tone[variant]}`}
    >
      {icon && <span className="-ml-0.5 shrink-0 opacity-80">{icon}</span>}
      {children}
    </button>
  );
}

export function IconButton({
  label,
  active = false,
  busy = false,
  disabled = false,
  onClick,
  children,
}: {
  label: string;
  active?: boolean;
  /** Work it started is running: the button rests (no clicks, no press) and says so. */
  busy?: boolean;
  /** Nothing to do (the end of a scrolling row): rests like `busy`, without saying it works. */
  disabled?: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  const rest = busy || disabled;
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      aria-pressed={active}
      aria-busy={busy || undefined}
      disabled={rest}
      onClick={onClick}
      className={`grid h-7 w-7 place-items-center rounded-sm transition-[background-color,color,transform] duration-150 ease-out-quick ${
        rest ? "cursor-default text-muted-foreground" : "hover:bg-muted active:scale-95"
      } ${rest ? (disabled ? "opacity-50" : "") : active ? "bg-primary/15 text-primary-ink" : "text-soft-foreground hover:text-foreground"}`}
    >
      {children}
    </button>
  );
}

type BadgeTone = "neutral" | "primary" | "outline" | "destructive";

export function Badge({
  children,
  tone = "neutral",
  title,
  mono = false,
}: {
  children: ReactNode;
  tone?: BadgeTone;
  title?: string;
  mono?: boolean;
}) {
  const tones: Record<BadgeTone, string> = {
    neutral: "bg-accent text-soft-foreground",
    primary: "bg-primary/18 text-primary-ink",
    outline: "bg-transparent text-muted-foreground shadow-[inset_0_0_0_1px_var(--border)]",
    destructive: "bg-destructive/12 text-destructive-ink",
  };
  return (
    <span
      title={title}
      className={`inline-flex h-[18px] shrink-0 items-center rounded-xs px-1.5 text-badge font-medium leading-none ${
        mono ? "font-mono tnum" : ""
      } ${tones[tone]}`}
    >
      {children}
    </span>
  );
}

/** Settings row: label and optional hint on the left, the control on the right. */
export function Field({
  label,
  hint,
  disabled = false,
  children,
  stack = false,
}: {
  label: string;
  hint?: string | undefined;
  disabled?: boolean;
  children: ReactNode;
  /** Put the control under the label instead of beside it (wide controls). */
  stack?: boolean;
}) {
  return (
    <div
      className={`flex gap-4 py-1 ${stack ? "flex-col gap-1.5" : "items-start justify-between"} ${
        disabled ? "opacity-50" : ""
      }`}
    >
      <div className="min-w-0">
        <div className="text-body leading-snug text-foreground">{label}</div>
        {hint && <div className="mt-0.5 text-fine leading-snug text-muted-foreground [text-wrap:pretty]">{hint}</div>}
      </div>
      <div className={stack ? "" : "mt-0.5 shrink-0"}>{children}</div>
    </div>
  );
}

/** macOS-proportioned switch: 26×16 track, 12px knob, 10px travel. */
export function Switch({
  label,
  hint,
  checked,
  disabled = false,
  onChange,
}: {
  label: string;
  hint?: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <Field label={label} hint={hint} disabled={disabled}>
      <SwitchButton label={label} checked={checked} disabled={disabled} onChange={onChange} />
    </Field>
  );
}

/** The bare switch (no label row), for table rows; `Switch` wraps it in a `Field`. */
export function SwitchButton({
  label,
  title,
  checked,
  disabled = false,
  onChange,
}: {
  label: string;
  title?: string | undefined;
  checked: boolean;
  disabled?: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      title={title}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative block h-4 w-[26px] shrink-0 rounded-full transition-colors duration-150 ease-out-quick disabled:opacity-40 ${
        checked ? "bg-primary" : "bg-muted-foreground/40"
      }`}
    >
      <span
        aria-hidden
        className={`absolute top-0.5 left-0.5 h-3 w-3 rounded-full bg-white shadow-[0_1px_2px_oklch(0%_0_0/0.35)] transition-transform duration-150 ease-out-quick ${
          checked ? "translate-x-[10px]" : "translate-x-0"
        }`}
      />
    </button>
  );
}

export interface TabOption<T extends string> {
  value: T;
  label: string;
  /** Shown after the label in muted figures; omitted when undefined. */
  count?: number | undefined;
  title?: string;
}

/**
 * Text tabs with a 2 px accent rule that slides under the active one (no pills). Arrow
 * keys, Home, and End move between tabs; the parent owns any shortcuts (⌘1…).
 */
export function TabBar<T extends string>({
  value,
  tabs,
  onChange,
  label,
  trailing,
}: {
  value: T;
  tabs: TabOption<T>[];
  onChange: (next: T) => void;
  label: string;
  /** Controls at the row's right end, outside the tab order (the popover Now tab's Customize). */
  trailing?: ReactNode;
}) {
  const index = tabs.findIndex((t) => t.value === value);
  const { row, ref, place } = useSlidingIndicator(index);
  const buttons = useRef<(HTMLButtonElement | null)[]>([]);
  const go = (to: number) => {
    const next = tabs[to];
    if (!next) return;
    buttons.current[to]?.focus();
    onChange(next.value);
  };
  return (
    <div ref={row} role="tablist" aria-label={label} className="relative flex items-stretch gap-4 border-b border-border">
      {tabs.map((t, i) => {
        const active = i === index;
        return (
          <button
            key={t.value}
            ref={(el) => {
              buttons.current[i] = el;
              ref(i)(el);
            }}
            type="button"
            role="tab"
            aria-selected={active}
            tabIndex={active || (index < 0 && i === 0) ? 0 : -1}
            title={t.title}
            onClick={() => onChange(t.value)}
            onKeyDown={(e) => {
              const n = tabs.length;
              const to =
                e.key === "ArrowRight" ? (i + 1) % n : e.key === "ArrowLeft" ? (i - 1 + n) % n : e.key === "Home" ? 0 : e.key === "End" ? n - 1 : null;
              if (to === null) return;
              e.preventDefault();
              e.stopPropagation();
              go(to);
            }}
            className={`relative -mb-px inline-flex h-7 items-center gap-1.5 text-meta font-medium outline-none transition-colors duration-150 ease-out-quick focus-visible:text-foreground ${
              active ? "text-foreground" : "text-muted-foreground hover:text-soft-foreground"
            }`}
          >
            {t.label}
            {t.count !== undefined && <span className="tnum font-mono text-fine text-muted-foreground">{t.count}</span>}
          </button>
        );
      })}
      {trailing && <div className="ml-auto flex shrink-0 items-center self-center">{trailing}</div>}
      {place && (
        <span
          aria-hidden
          className={`pointer-events-none absolute -bottom-px left-0 h-0.5 rounded-full bg-primary ${place.slide ? "seg-slide" : ""}`}
          style={{ width: place.w, transform: `translateX(${place.x}px)` }}
        />
      )}
    </div>
  );
}

/** Colour swatches; each option gives its own CSS colour. */
export function Swatches<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: { value: T; color: string; title: string }[];
  onChange: (next: T) => void;
  label: string;
}) {
  return (
    <div role="radiogroup" aria-label={label} className="flex items-center gap-1.5">
      {options.map((o) => {
        const active = o.value === value;
        return (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={active}
            aria-label={o.title}
            title={o.title}
            onClick={() => onChange(o.value)}
            className={`grid h-5 w-5 place-items-center rounded-full transition-transform duration-150 ease-out-quick hover:scale-110 ${
              active ? "shadow-[0_0_0_1.5px_var(--popover),0_0_0_3px_var(--foreground)]" : ""
            }`}
            style={{ background: o.color }}
          >
            {active && <span className="h-1.5 w-1.5 rounded-full bg-white/90" aria-hidden />}
          </button>
        );
      })}
    </div>
  );
}

/** Range slider with a mono readout. */
export function Slider({
  value,
  min,
  max,
  step = 1,
  onChange,
  onCommit,
  format = (v) => String(v),
  label,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (next: number) => void;
  /** Called when the pointer or key is released; use for persisting. */
  onCommit?: (next: number) => void;
  format?: (v: number) => string;
  label: string;
}) {
  const fill = `${((value - min) / (max - min)) * 100}%`;
  return (
    <span className="inline-flex items-center gap-2">
      <input
        type="range"
        className="slider w-[120px]"
        aria-label={label}
        min={min}
        max={max}
        step={step}
        value={value}
        style={{ "--slider-fill": fill } as React.CSSProperties}
        onChange={(e) => onChange(Number(e.target.value))}
        onPointerUp={(e) => onCommit?.(Number((e.target as HTMLInputElement).value))}
        onKeyUp={(e) => onCommit?.(Number((e.target as HTMLInputElement).value))}
      />
      <span className="tnum w-9 text-right font-mono text-fine text-soft-foreground">{format(value)}</span>
    </span>
  );
}

/** Number field with − / + buttons; commits on blur, Enter, and button press. */
export function Stepper({
  value,
  min,
  max,
  step = 10,
  unit,
  onChange,
  label,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  unit?: string;
  onChange: (next: number) => void;
  label: string;
}) {
  const { t } = useT();
  const clamp = (v: number) => Math.min(max, Math.max(min, Math.round(v)));
  const bump = (delta: number) => onChange(clamp(value + delta));
  const side =
    "grid h-6 w-6 place-items-center text-soft-foreground transition-colors hover:bg-accent hover:text-foreground disabled:opacity-35 disabled:hover:bg-transparent";
  return (
    <span className="inline-flex h-6 items-stretch overflow-hidden rounded-sm bg-muted">
      <button type="button" className={side} aria-label={t("shell.stepper.smaller", { label })} disabled={value <= min} onClick={() => bump(-step)}>
        −
      </button>
      <input
        type="number"
        className="stepper tnum w-[46px] bg-transparent text-center font-mono text-fine text-foreground outline-none"
        aria-label={label}
        min={min}
        max={max}
        step={step}
        defaultValue={value}
        key={value}
        onBlur={(e) => {
          const trimmed = e.target.value.trim();
          const raw = Number(trimmed);
          const next = clamp(trimmed === "" || Number.isNaN(raw) ? value : raw);
          if (next !== value) onChange(next);
          else e.target.value = String(value);
        }}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
        }}
      />
      {unit && <span className="self-center pr-1.5 text-badge text-muted-foreground">{unit}</span>}
      <button type="button" className={side} aria-label={t("shell.stepper.larger", { label })} disabled={value >= max} onClick={() => bump(step)}>
        +
      </button>
    </span>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="inline-flex h-[18px] min-w-[18px] items-center justify-center rounded-xs bg-muted px-1 font-mono text-badge text-soft-foreground shadow-[inset_0_-1px_0_var(--border)]">
      {children}
    </kbd>
  );
}

export function SectionLabel({ children, trailing }: { children: ReactNode; trailing?: ReactNode }) {
  return (
    <div className="flex items-baseline justify-between gap-2 px-2.5 pt-3 pb-1">
      <h3 className="min-w-0 text-meta font-semibold text-foreground">{children}</h3>
      {trailing}
    </div>
  );
}

export function Hairline() {
  return <div className="h-px bg-border" />;
}

export function SkeletonRows({ count = 4 }: { count?: number }) {
  return (
    <ul className="flex flex-col gap-1 pt-1" aria-hidden>
      {Array.from({ length: count }, (_, i) => (
        <li key={i} className="flex items-center gap-2.5 px-2.5 py-2">
          <span className="shimmer h-6 w-6 rounded-sm bg-accent" style={{ animationDelay: `${i * 80}ms` }} />
          <span className="shimmer h-3.5 w-10 rounded bg-accent" style={{ animationDelay: `${i * 80}ms` }} />
          <span className="flex min-w-0 flex-1 flex-col gap-1.5">
            <span className="shimmer h-3 w-[55%] rounded bg-accent" style={{ animationDelay: `${i * 80}ms` }} />
            <span className="shimmer h-2.5 w-[38%] rounded bg-muted" style={{ animationDelay: `${i * 80}ms` }} />
          </span>
          <span className="shimmer h-2.5 w-9 rounded bg-muted" style={{ animationDelay: `${i * 80}ms` }} />
        </li>
      ))}
    </ul>
  );
}

/* --- data primitives (docs/design.md § Data) --------------------------------------------- */

/** Mark colour per limit level; the level's words come from Rust (`level_label`). */
const LEVEL_COLOR: Record<Level, string> = {
  ok: "var(--level-ok)",
  near: "var(--level-warn)",
  over: "var(--level-over)",
};

/** The level's mark colour, for marks only (never text). */
export function levelColor(level: Level): string {
  return LEVEL_COLOR[level];
}

const VENDOR_COLOR: Record<string, string> = {
  "claude-code": "var(--vendor-claude)",
  codex: "var(--vendor-codex)",
  "gemini-cli": "var(--vendor-gemini)",
  "opencode": "var(--vendor-opencode)",
  cursor: "var(--vendor-cursor)",
  antigravity: "var(--vendor-antigravity)",
  pi: "var(--vendor-pi)",
  "qwen-code": "var(--vendor-qwen)",
  "kimi-code": "var(--vendor-kimi)",
};

/** The vendor's data colour, or a neutral for agents without one. Never for text. */
export function vendorColor(agent: string): string {
  return VENDOR_COLOR[agent] ?? "var(--muted-foreground)";
}

/** 8px dot in the vendor's colour; always placed beside the vendor's name. */
export function VendorDot({ agent }: { agent: string }) {
  return <span aria-hidden className="h-2 w-2 shrink-0 rounded-full" style={{ background: vendorColor(agent) }} />;
}

/** Small warning mark that goes with a level's words, so a level never rests on colour. */
export function LevelNote({ level, children }: { level: Level; children: ReactNode }) {
  return (
    <span className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap text-fine font-medium text-foreground">
      <svg width="11" height="11" viewBox="0 0 16 16" aria-hidden fill="none" stroke={LEVEL_COLOR[level]} strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
        <path d="M8 2.5 14 13H2L8 2.5ZM8 6.5v3M8 11.6v.1" />
      </svg>
      {children}
    </span>
  );
}

/**
 * The pace line under a limit: `8% in reserve · Lasts until reset`. A deficit takes the
 * warning ink (the words carry it, never the colour alone); otherwise a quiet ink-3.
 */
export function PaceLine({ pace, className = "" }: { pace: Pace; className?: string }) {
  return (
    <p className={`text-fine ${pace.deficit ? "text-level-warn" : "text-muted-foreground"} ${className}`}>
      {/* Each half stays whole, so a narrow gauge breaks between them, never inside one. */}
      <span className="whitespace-nowrap">{pace.label}</span>
      {" · "}
      <span className="whitespace-nowrap">{pace.detail}</span>
    </p>
  );
}

/**
 * Ring gauge: 52 px, 6 px stroke from 12 o'clock, the value in mono inside, a caption
 * and a detail line under it. The arc takes the level's colour; `levelLabel` adds the
 * words. `overlay` draws the arc in the track colour (a window that reset since).
 */
export function Ring({
  percent,
  value,
  valueText,
  caption,
  detail,
  level = "ok",
  levelLabel = null,
  dim = false,
  label,
  marker,
  pace,
}: {
  percent: number;
  /** `13%`; drawn inside the ring. */
  value: string;
  /** Spoken instead of `value` when set: `87% left`. */
  valueText?: string | undefined;
  caption: string;
  detail?: string | undefined;
  level?: Level;
  levelLabel?: string | null;
  dim?: boolean;
  /** Spoken name: `Claude Code 5-hour limit`. */
  label: string;
  /** 0–100: a short radial tick where an even spread would be now (the pace marker). */
  marker?: number | undefined;
  /** The pace line under the caption. */
  pace?: Pace | null | undefined;
}) {
  const size = 52;
  const stroke = 6;
  const r = (size - stroke) / 2;
  const length = 2 * Math.PI * r;
  const p = Math.min(100, Math.max(0, percent));
  // A sliver stays visible above zero; round caps would otherwise swallow it.
  const arc = p === 0 ? 0 : Math.max(p, 3) / 100;
  return (
    <figure className="m-0 flex min-w-[76px] flex-col items-center gap-1 text-center">
      <span
        role="meter"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(p)}
        aria-valuetext={[valueText ?? value, levelLabel, pace?.label].filter(Boolean).join(", ")}
        className="relative grid place-items-center"
        style={{ width: size, height: size }}
      >
        <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} className="absolute inset-0 -rotate-90" aria-hidden>
          <circle cx={size / 2} cy={size / 2} r={r} fill="none" stroke="var(--track)" strokeWidth={stroke} />
          {arc > 0 && (
            <circle
              cx={size / 2}
              cy={size / 2}
              r={r}
              fill="none"
              stroke={dim ? "var(--muted-foreground)" : LEVEL_COLOR[level]}
              strokeOpacity={dim ? 0.4 : 1}
              strokeWidth={stroke}
              strokeLinecap="round"
              strokeDasharray={`${arc * length} ${length}`}
              className="transition-[stroke-dasharray] duration-300 ease-out-quick"
            />
          )}
          {marker !== undefined && <RingTick percent={marker} size={size} stroke={stroke} r={r} />}
        </svg>
        <span className={`tnum relative font-mono text-meta font-semibold ${dim ? "text-muted-foreground" : "text-foreground"}`}>{value}</span>
      </span>
      <figcaption className="flex flex-col items-center gap-0.5">
        <span className="text-meta text-soft-foreground">{caption}</span>
        {levelLabel ? <LevelNote level={level}>{levelLabel}</LevelNote> : detail && <span className="text-fine text-muted-foreground">{detail}</span>}
        {pace && <PaceLine pace={pace} className="max-w-[9.5rem] text-balance" />}
      </figcaption>
    </figure>
  );
}

/** The ring's pace tick: a short radial line across the stroke, drawn in the rotated (12 o'clock) frame. */
function RingTick({ percent, size, stroke, r }: { percent: number; size: number; stroke: number; r: number }) {
  const a = (Math.min(100, Math.max(0, percent)) / 100) * 2 * Math.PI;
  const c = size / 2;
  const [inner, outer] = [r - stroke / 2 - 1.5, r + stroke / 2 + 1.5];
  return (
    <line
      x1={c + inner * Math.cos(a)}
      y1={c + inner * Math.sin(a)}
      x2={c + outer * Math.cos(a)}
      y2={c + outer * Math.sin(a)}
      stroke="var(--soft-foreground)"
      strokeWidth={1.5}
      strokeLinecap="round"
    />
  );
}

/**
 * Thin meter in the Claude manner: label on the left, value and note (reset time) on
 * the right of one line, a 4 px bar, then the level's words when there are any. The track is a light step of the fill's own colour
 * so the level reads across the whole bar.
 */
export function Meter({
  label,
  value,
  percent,
  note,
  level = "ok",
  levelLabel = null,
  dim = false,
  actions,
  marker,
  pace,
}: {
  label: string;
  /** `13% used`. */
  value: string;
  percent: number;
  /** `Resets 16:00`. */
  note?: string | undefined;
  level?: Level;
  levelLabel?: string | null;
  dim?: boolean;
  /** Controls at the right end of the label row (they are visible only on hover or focus). */
  actions?: ReactNode;
  /** 0–100: a thin vertical tick where an even spread would be now (the pace marker). */
  marker?: number | undefined;
  /** The pace line under the bar. */
  pace?: Pace | null | undefined;
}) {
  const color = dim ? "var(--muted-foreground)" : LEVEL_COLOR[level];
  const p = Math.min(100, Math.max(0, percent));
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <div className="flex items-baseline gap-2">
        <span className="min-w-0 flex-1 truncate text-meta text-soft-foreground">{label}</span>
        <span className={`tnum shrink-0 font-mono text-meta ${dim ? "text-muted-foreground" : "text-foreground"}`}>{value}</span>
        {note && <span className="max-w-[55%] shrink truncate text-fine text-muted-foreground">· {note}</span>}
        {actions}
      </div>
      <div
        role="meter"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(p)}
        aria-valuetext={[value, levelLabel, pace?.label, note].filter(Boolean).join(", ")}
        className="relative h-1 rounded-[2px]"
        style={{ background: dim ? "var(--track)" : `color-mix(in oklch, ${color} 22%, transparent)` }}
      >
        {p > 0 && <div className="h-full rounded-[2px]" style={{ width: `${Math.max(p, 1.5)}%`, background: color }} />}
        {marker !== undefined && (
          <span
            aria-hidden
            className="absolute -top-0.5 -bottom-0.5 w-[1.5px] -translate-x-1/2 rounded-full bg-soft-foreground"
            style={{ left: `${Math.min(100, Math.max(0, marker))}%` }}
          />
        )}
      </div>
      {levelLabel && <LevelNote level={level}>{levelLabel}</LevelNote>}
      {pace && <PaceLine pace={pace} />}
    </div>
  );
}

/** One series of a `BarChart`, in fixed order (bottom of the stack first). */
export interface ChartSeries {
  key: string;
  label: string;
  /** A data token: `var(--chart-1)`, `var(--vendor-claude)`. */
  color: string;
}

/** One bucket of a `BarChart`. */
export interface ChartBar {
  key: string;
  /** Under the bar: `Tue`. */
  label: string;
  /** Used instead of `label` when the chart is dense: `27 Oct`. */
  sub?: string;
  /** The readout while hovered: `Tue 27 Oct · 12.4M tokens`. */
  title: string;
  /** One value per series, same order as `series`; any unit, scaled to the largest bar. */
  values: number[];
  /** The values as text, same order; while the bar is hovered the legend shows them. */
  valueLabels?: string[];
  /** `12.4M`, printed on the cap of the current and the tallest bar only. */
  value?: string;
  current?: boolean;
}

/** Labels under every bar up to this many; beyond it only every fifth, ending today. */
const LABEL_ALL = 12;

/**
 * Thin stacked columns in the iStat manner: 8 px bars with air around them, a 2 px gap
 * between series, a 1.5 px rounded cap, the current bucket in full colour and the
 * others at 55 %. No gridlines; values only on the current and the tallest bar; the
 * hovered bar's numbers in a readout above. A legend appears for two series or more.
 */
export function BarChart({
  bars,
  series,
  label,
  height = 112,
  legend = true,
  slots = 0,
  lead,
}: {
  bars: ChartBar[];
  series: ChartSeries[];
  /** Spoken name of the chart. */
  label: string;
  height?: number;
  /** Off where a split under the chart already names the series (a narrow card); the hover readout stays. */
  legend?: boolean;
  /**
   * Columns the full span has. With fewer bars than this the bars keep that spacing,
   * sit on the right (ending today), and `lead` fills the blank on the left: days
   * before a history began are not drawn as empty bars.
   */
  slots?: number;
  /** Words in the blank before the first bar (`History starts on 4 Dec`). */
  lead?: ReactNode;
}) {
  const [hover, setHover] = useState<string | null>(null);
  const totals = bars.map((b) => b.values.reduce((a, v) => a + Math.max(0, v), 0));
  const max = Math.max(0, ...totals);
  // Density follows the column width, which the full span sets.
  const dense = Math.max(bars.length, slots) > LABEL_ALL;
  const current = bars.findIndex((b) => b.current);
  // Dense bars are too narrow for two value labels side by side: the current bar's wins.
  const peak = max > 0 ? totals.indexOf(max) : -1;
  const tallest = dense && current >= 0 && Math.abs(peak - current) < 4 ? -1 : peak;
  const shown = bars.find((b) => b.key === hover);
  const blank = Math.max(0, slots - bars.length);
  return (
    <div className="px-2.5 pt-1">
      <div className="flex h-5 items-center gap-3">
        {legend &&
          series.length > 1 &&
          series.map((s, si) => (
            <span key={s.key} className="inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap text-fine text-soft-foreground">
              <span aria-hidden className="h-2 w-2 rounded-[2px]" style={{ background: s.color }} />
              {s.label}
              {shown?.valueLabels?.[si] !== undefined && <span className="tnum font-mono text-foreground">{shown.valueLabels[si]}</span>}
            </span>
          ))}
        <span className="tnum ml-auto truncate text-fine text-soft-foreground" aria-live="polite">
          {shown?.title ?? ""}
        </span>
      </div>
      <div className="flex items-end" style={{ height }} role="list" aria-label={label} onMouseLeave={() => setHover(null)}>
        {blank > 0 && (
          <div className="flex h-full min-w-0 items-end justify-end pr-2 pb-1" style={{ flex: `${blank} 1 0%` }}>
            {lead && <span className="text-right text-fine text-muted-foreground [text-wrap:pretty]">{lead}</span>}
          </div>
        )}
        {bars.map((b, i) => {
          const total = totals[i] ?? 0;
          const h = max > 0 ? (total / max) * (height - 16) : 0;
          const showValue = b.value && total > 0 && (b.current || i === tallest);
          return (
            <div
              key={b.key}
              role="listitem"
              aria-label={b.title}
              onMouseEnter={() => setHover(b.key)}
              className={`flex h-full min-w-0 flex-1 flex-col items-center justify-end rounded-t-[4px] transition-colors duration-100 ${
                hover === b.key ? "bg-muted" : ""
              }`}
            >
              {showValue && <span className="tnum mb-1 whitespace-nowrap font-mono text-fine text-soft-foreground">{b.value}</span>}
              <div
                className="flex w-2 flex-col-reverse gap-[2px]"
                style={{ height: total > 0 ? Math.max(h, 2) : 0, opacity: b.current || hover === b.key ? 1 : 0.55 }}
              >
                {series.map((s, si) => {
                  const v = Math.max(0, b.values[si] ?? 0);
                  if (v === 0) return null;
                  const top = b.values.slice(si + 1).every((x) => !(x > 0));
                  return (
                    <div
                      key={s.key}
                      className={top ? "rounded-t-[1.5px]" : ""}
                      style={{ flexGrow: v, flexBasis: 0, minHeight: 1, background: s.color }}
                    />
                  );
                })}
              </div>
            </div>
          );
        })}
      </div>
      <div className="flex border-t border-border pt-1">
        {blank > 0 && <span aria-hidden className="h-4 min-w-0" style={{ flex: `${blank} 1 0%` }} />}
        {bars.map((b, i) => {
          const visible = !dense || (bars.length - 1 - i) % 5 === 0;
          // Dense labels sit under every fifth bar and may spill into the empty
          // neighbours, so they are not truncated to one narrow column.
          return (
            <span key={b.key} className="relative h-4 min-w-0 flex-1">
              {visible && (
                <span
                  className={`absolute left-1/2 -translate-x-1/2 whitespace-nowrap text-fine ${b.current ? "font-medium text-soft-foreground" : "text-muted-foreground"}`}
                >
                  {dense ? (b.sub ?? b.label) : b.label}
                </span>
              )}
            </span>
          );
        })}
      </div>
    </div>
  );
}

/**
 * Summary card: a sentence-case label, one figure, a detail line, and an optional
 * graphic (rings, a meter) under them. One row of these per view, never nested.
 * With `onOpen` the whole card is a button that leads to the view behind the figure.
 */
export function StatCard({
  label,
  value,
  detail,
  children,
  onOpen,
  openTitle,
  active = false,
  className = "",
}: {
  label: string;
  value?: string | undefined;
  detail?: ReactNode;
  children?: ReactNode;
  onOpen?: () => void;
  /** Tooltip of the button: `Open Usage (⌘4)`. */
  openTitle?: string;
  /** The card whose drill-down is open: accent tint instead of wash. */
  active?: boolean;
  /** Grid placement only (`col-span-2`). */
  className?: string;
}) {
  const body = (
    <>
      <span className="truncate text-meta text-muted-foreground">{label}</span>
      {value && <span className="tnum truncate font-mono text-figure font-semibold tracking-[-0.02em] text-foreground">{value}</span>}
      {detail && <span className="text-meta text-muted-foreground">{detail}</span>}
      {children && <div className="mt-1 min-w-0">{children}</div>}
    </>
  );
  const shape = `flex min-w-0 flex-col gap-1 rounded-md ${active ? "bg-primary/10" : "bg-muted"} px-3 py-2.5 text-left ${className}`;
  if (!onOpen) return <section className={shape}>{body}</section>;
  return (
    <button
      type="button"
      title={openTitle}
      onClick={onOpen}
      className={`${shape} transition-colors duration-150 ease-out-quick ${active ? "hover:bg-primary/15" : "hover:bg-accent"}`}
    >
      {body}
    </button>
  );
}
