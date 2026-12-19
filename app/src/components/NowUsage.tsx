import { useRef, useState } from "react";
import { useT } from "../i18n";
import { bucketLabel, fmtTok } from "../lib/format";
import { refreshVendorLimits } from "../lib/ipc";
import { closestWindow, type ShownLimits } from "../lib/limits";
import type { AgentsPayload, AppSettings, NowAgent, NowUsage, UsageLimits } from "../types";
import { BarStrip, ChartTip, type TipRow } from "./charts";
import { GeminiConnect } from "./LimitsPanel";
import { LimitExtra, LimitLine, NoLimitLine, splitTitle, StaleNote } from "./LimitLine";
import { limitKey } from "./LimitsOrder";
import { popoverLimits } from "./PopoverLimits";
import { HERO } from "./UsageKpis";
import { vendorColor } from "./ui";

/** One agent in "Usage & limits": its limits (if Rust lists the tool) and today's tokens. */
export interface UsageRow {
  /** `limitKey`: `claude-code`, `gemini-cli`, … */
  key: string;
  name: string;
  plan: string | null;
  limits: ShownLimits | null;
  tokens: NowAgent | null;
  /** Live sessions of this agent. */
  running: number;
}

/**
 * The rows "Usage & limits" draws: the tools with limits in their arranged order (already
 * filtered for this surface), then agents that used tokens today without a limits row
 * (OpenCode, say), unless hidden here or everywhere.
 */
export function usageRows(
  limits: ShownLimits[],
  today: NowUsage | null,
  agents: AgentsPayload | null,
  hidden: readonly string[],
): UsageRow[] {
  const running = (key: string) => agents?.per_agent.find((a) => a.key === key)?.running ?? 0;
  const tokens = (key: string) => today?.agents.find((a) => a.key === key) ?? null;
  const rows: UsageRow[] = limits.map((l) => {
    const key = limitKey(l);
    const { name, plan } = splitTitle(l.title);
    return { key, name, plan, limits: l, tokens: tokens(key), running: running(key) };
  });
  for (const a of today?.agents ?? []) {
    if (rows.some((r) => r.key === a.key) || hidden.includes(a.key)) continue;
    rows.push({ key: a.key, name: a.label, plan: null, limits: null, tokens: a, running: running(a.key) });
  }
  return rows;
}

/**
 * Today's tokens by hour as a bar strip, the current hour at full strength; hovering a
 * bar shows its hour and the split by agent in a `ChartTip`.
 */
export function HourStrip({ today, height, axis }: { today: NowUsage; height: number; axis: "short" | "long" }) {
  const { t, lang } = useT();
  const plot = useRef<HTMLDivElement>(null);
  const [marked, setMarked] = useState<number | null>(null);
  const [at, setAt] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const hour = marked === null ? undefined : today.hours[marked];
  const later = marked !== null && today.current !== null && marked > today.current;
  const label = (key: string) => today.agents.find((a) => a.key === key)?.label ?? key;
  const rows: TipRow[] =
    hour?.agents.map((a) => {
      const key = typeof a.agent === "string" ? a.agent : a.agent.other;
      return { key, color: vendorColor(key), label: label(key), value: fmtTok(a.counted, lang) };
    }) ?? [];
  const n = today.hours.length;
  const ticks = [0, 6, 12, 18, 24].map((h) => {
    const two = String(h).padStart(2, "0");
    return axis === "short" ? two : `${two}:00`;
  });
  return (
    <div
      ref={plot}
      className="relative"
      onPointerMove={(e) => {
        const r = plot.current?.getBoundingClientRect();
        if (r) setAt({ x: e.clientX - r.left, y: e.clientY - r.top });
      }}
    >
      <BarStrip
        values={today.hours.map((h) => h.counted)}
        color="var(--chart-1)"
        height={height}
        current={today.current ?? n - 1}
        marked={marked}
        onMark={setMarked}
      />
      <div aria-hidden className="tnum mt-1 flex justify-between font-mono text-fine text-muted-foreground">
        {ticks.map((x) => (
          <span key={x}>{x}</span>
        ))}
      </div>
      {hour && (
        <ChartTip
          x={at.x}
          y={at.y}
          plot={plot}
          title={bucketLabel("hour", hour.start_ms, lang).long}
          rows={later ? [] : rows}
          total={later || rows.length < 2 ? null : [t("now.usage.total"), fmtTok(hour.counted, lang)]}
          empty={later ? t("now.usage.later") : t("now.usage.none")}
        />
      )}
    </div>
  );
}

/** Today's tokens split by agent: a 6 px strip in vendor colours and the first three named. */
export function ShareBar({ today }: { today: NowUsage }) {
  const { t, lang } = useT();
  if (today.today === 0) return <span className="text-fine text-muted-foreground">{t("now.usage.none")}</span>;
  return (
    <div className="flex flex-col gap-1.5">
      <div
        role="img"
        aria-label={`${t("now.usage.split")}: ${today.agents.map((a) => `${a.label} ${fmtTok(a.counted, lang)}`).join(", ")}`}
        className="flex h-1.5 gap-[2px] overflow-hidden rounded-full"
      >
        {today.agents.map((a) => (
          <div key={a.key} className="h-full" style={{ flexGrow: a.counted, flexBasis: 0, minWidth: 2, background: vendorColor(a.key) }} />
        ))}
      </div>
      <ul className="flex flex-wrap gap-x-3 gap-y-0.5">
        {today.agents.slice(0, 3).map((a) => (
          <li key={a.key} className="flex items-center gap-1.5 text-fine">
            <span aria-hidden className="h-1.5 w-1.5 shrink-0 rounded-full" style={{ background: vendorColor(a.key) }} />
            <span className="text-muted-foreground">{a.label}</span>
            <span className="tnum font-mono text-soft-foreground">{fmtTok(a.counted, lang)}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

function Chevron({ open }: { open: boolean }) {
  return (
    <svg
      width={10}
      height={10}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className={`shrink-0 text-muted-foreground transition-transform duration-150 ease-out-quick ${open ? "rotate-90" : ""}`}
    >
      <path d="M6 4l4 4-4 4" />
    </svg>
  );
}

/** Why a row has no meter: every window hidden on this surface, else no reading (`NoLimitLine`). */
function NoReading({ row, compact = false }: { row: ShownLimits | null; compact?: boolean }) {
  const { t } = useT();
  if (row && row.windows.length === 0 && row.hiddenWindows > 0) {
    return <span className="truncate text-fine text-muted-foreground">{t("now.usage.windowsHidden", { count: row.hiddenWindows })}</span>;
  }
  return <NoLimitLine row={row ?? undefined} compact={compact} />;
}

/** Whether Gemini's CLI still needs connecting while older windows show (the guide goes in the opened row). */
const connectLater = (l: UsageLimits) => l.gemini_setup !== null && l.windows.length > 0;

/**
 * One agent as a popover row: name and plan, today's tokens on the right, and under it
 * the window closest to its limit, warnings included; the head opens the row to every
 * window with as-of, source, and free resets.
 */
function StackRow({ row, open, onToggle, pace }: { row: UsageRow; open: boolean; onToggle: () => void; pace: boolean }) {
  const { t, lang } = useT();
  const l = row.limits;
  const closest = l ? closestWindow(l) : undefined;
  const can = l !== null && (l.windows.length > 1 || l.resets !== null || l.detail !== null || connectLater(l));
  const tokens = row.tokens?.counted ?? 0;
  const head = (
    <>
      <span aria-hidden className="h-2 w-2 shrink-0 rounded-full" style={{ background: vendorColor(row.key) }} />
      <span className="truncate text-ui font-medium text-foreground">{row.name}</span>
      {row.plan && <span className="truncate text-fine text-muted-foreground">{row.plan}</span>}
      <span className="min-w-2 flex-1" />
      <span className={`tnum shrink-0 font-mono text-ui ${tokens > 0 ? "text-soft-foreground" : "text-muted-foreground"}`} title={t("now.usage.tokensToday")}>
        {fmtTok(tokens, lang)}
      </span>
      {can ? <Chevron open={open} /> : <span aria-hidden className="w-2.5 shrink-0" />}
    </>
  );
  return (
    <div className="flex flex-col gap-1.5 border-b border-border py-2 last:border-b-0 last:pb-0.5">
      {can && l ? (
        <button
          type="button"
          aria-expanded={open}
          title={open ? t("now.usage.closestOnly") : t("now.usage.showAll", { count: l.windows.length })}
          onClick={onToggle}
          className="-mx-1 flex min-w-0 items-center gap-1.5 rounded-sm px-1 text-left hover:bg-muted"
        >
          {head}
        </button>
      ) : (
        <div className="flex min-w-0 items-center gap-1.5">{head}</div>
      )}
      {!l || !closest ? (
        <NoReading row={l} compact />
      ) : (
        <div className="flex flex-col gap-2.5">
          {(open ? l.windows : [closest]).map((w) => (
            <LimitLine key={w.key} row={l} w={w} compact pace={pace} />
          ))}
          {open && <LimitExtra row={l} />}
          {open && l.gemini_setup && connectLater(l) && (
            <GeminiConnect setup={l.gemini_setup} onCheck={() => void refreshVendorLimits(row.key).catch(() => undefined)} />
          )}
        </div>
      )}
      {l && <StaleNote row={l} />}
    </div>
  );
}

/**
 * The popover's "Usage & limits" body: today's total with yesterday beside it and an
 * hourly strip (a click opens Tokens), then one row per agent.
 */
export function PopoverUsage({
  today,
  limits,
  agents,
  settings,
  onOpenTokens,
}: {
  today: NowUsage | null;
  limits: UsageLimits[] | null;
  agents: AgentsPayload | null;
  settings: AppSettings;
  onOpenTokens: () => void;
}) {
  const { t, lang } = useT();
  const allOpen = settings.popover_limit_windows === "all";
  const [opened, setOpened] = useState<Record<string, boolean>>({});
  const hidden = [...settings.limits_hidden, ...settings.popover_limits_hidden];
  const rows = usageRows(popoverLimits(limits, settings), today, agents, hidden);
  return (
    <div className="flex min-w-0 flex-col gap-1 px-2.5 pt-0.5 pb-1.5">
      <button
        type="button"
        title={t("now.popover.open.tokens")}
        onClick={onOpenTokens}
        className="-mx-1.5 flex flex-col gap-1.5 rounded-md px-1.5 py-1 text-left transition-colors duration-150 ease-out-quick hover:bg-muted"
      >
        <span className="flex w-full items-baseline gap-2">
          <span className="tnum font-mono text-figure font-semibold tracking-[-0.02em] text-foreground">{today ? fmtTok(today.today, lang) : "—"}</span>
          <span className="text-meta text-muted-foreground">{t("now.usage.tokensToday")}</span>
          <span className="flex-1" />
          {today?.yesterday !== null && today?.yesterday !== undefined && (
            <span className="text-fine text-muted-foreground">
              {t("now.usage.yesterday")} <span className="tnum font-mono text-soft-foreground">{fmtTok(today.yesterday, lang)}</span>
            </span>
          )}
        </span>
        {today && (
          <span className="block w-full">
            <HourStrip today={today} height={20} axis="short" />
          </span>
        )}
      </button>
      {limits === null && rows.length === 0 ? (
        <span className="text-meta text-muted-foreground">{t("now.popover.reading")}</span>
      ) : rows.length === 0 ? (
        <span className="text-meta text-muted-foreground">{t("now.usage.noRows")}</span>
      ) : (
        <div className="flex flex-col">
          {rows.map((r) => (
            <StackRow
              key={r.key}
              row={r}
              open={opened[r.key] ?? allOpen}
              onToggle={() => setOpened((o) => ({ ...o, [r.key]: !(o[r.key] ?? allOpen) }))}
              pace={settings.popover_pace}
            />
          ))}
        </div>
      )}
    </div>
  );
}

/**
 * One agent in the inspector's Today pane (and alone in its limit pane): name, plan or live sessions, today's tokens,
 * its hourly strip on the shared scale, then every window it shows here with as-of,
 * source, free resets, and the Gemini CLI guide when it applies.
 */
export function AgentUsage({ row, peak, today, pace }: { row: UsageRow; peak: number; today: NowUsage | null; pace: boolean }) {
  const { t, lang } = useT();
  const l = row.limits;
  const tokens = row.tokens?.counted ?? 0;
  const series = row.tokens?.series ?? today?.hours.map(() => 0) ?? [];
  const color = vendorColor(row.key);
  return (
    <div className="flex min-w-0 flex-col gap-1.5 border-t border-border pt-3">
      <span className="flex min-w-0 items-center gap-[7px]">
        <span aria-hidden className="h-2 w-2 shrink-0 rounded-full" style={{ background: color }} />
        <span className="truncate text-ui font-medium text-foreground" title={l?.title ?? row.name}>
          {row.name}
        </span>
        {row.running > 0 ? (
          <span className="tnum shrink-0 text-fine text-muted-foreground">{t("now.usage.running", { count: row.running })}</span>
        ) : (
          row.plan && <span className="truncate text-fine text-muted-foreground">{row.plan}</span>
        )}
        <span className="min-w-1 flex-1" />
        <span className={`tnum shrink-0 font-mono text-fine ${tokens > 0 ? "text-soft-foreground" : "text-muted-foreground"}`} title={t("now.usage.tokensToday")}>
          {fmtTok(tokens, lang)}
        </span>
      </span>
      {series.length > 0 && <BarStrip values={series} color={color} height={20} peak={peak} current={today?.current ?? undefined} />}
      {!l || l.windows.length === 0 ? (
        <NoReading row={l} compact />
      ) : (
        <div className="flex flex-col gap-2.5 pt-0.5">
          {l.windows.map((w) => (
            <LimitLine key={w.key} row={l} w={w} compact pace={pace} />
          ))}
          <LimitExtra row={l} />
          {l.gemini_setup && connectLater(l) && (
            <GeminiConnect setup={l.gemini_setup} onCheck={() => void refreshVendorLimits(row.key).catch(() => undefined)} />
          )}
        </div>
      )}
      {l && <StaleNote row={l} />}
    </div>
  );
}

/**
 * Today in detail for the Now inspector: the total with yesterday, the hourly strip
 * (hover reads an hour), the split by agent, then each agent's day and every window
 * shown on Now. `rows` come from `usageRows` over `nowLimits`, like the summary's rings.
 */
export function UsageDetail({ today, rows, limits, pace }: { today: NowUsage | null; rows: UsageRow[]; limits: UsageLimits[] | null; pace: boolean }) {
  const { t, lang } = useT();
  const peak = Math.max(1, ...(today?.agents.flatMap((a) => a.series) ?? [0]));
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <div className="flex min-w-0 flex-col gap-0.5">
        <span className={`${HERO} leading-[1.05] ${today && today.today > 0 ? "text-foreground" : "text-muted-foreground"}`}>{today ? fmtTok(today.today, lang) : "—"}</span>
        <span className="text-fine text-muted-foreground">
          {t("now.usage.tokensToday")}
          {today?.yesterday !== null && today?.yesterday !== undefined && (
            <>
              {" · "}
              {t("now.usage.yesterday")} <span className="tnum font-mono text-soft-foreground">{fmtTok(today.yesterday, lang)}</span>
            </>
          )}
        </span>
      </div>
      {today && <HourStrip today={today} height={40} axis="long" />}
      {today && <ShareBar today={today} />}
      {limits === null && rows.length === 0 ? (
        <span className="text-meta text-muted-foreground">{t("now.limits.reading")}</span>
      ) : rows.length === 0 ? (
        <span className="text-meta text-muted-foreground">{t("now.usage.noRows")}</span>
      ) : (
        <div className="flex flex-col gap-3">
          {rows.map((r) => (
            <AgentUsage key={r.key} row={r} peak={peak} today={today} pace={pace} />
          ))}
        </div>
      )}
    </div>
  );
}
