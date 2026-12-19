import { useT } from "../../i18n";
import { fmtTok } from "../../lib/format";
import { closestWindow } from "../../lib/limits";
import type { AgentsPayload, AppSettings, LiveStatus, NowUsage, PortRow, SpacePayload, UsageLimits } from "../../types";
import { BarStrip } from "../charts";
import { limitKey } from "../LimitsOrder";
import { LimitsMenu, nowLimits } from "../NowLimits";
import { usageRows } from "../NowUsage";
import { categoryDot, kindLabel } from "../PortRow";
import { vendorColor } from "../ui";
import { Kpi, KpiStrip } from "./KpiStrip";
import { RingCell } from "./RingCell";

/** What the summary's cells select: `k:agents`, `k:ports`, `k:today`, `k:disk`, or a ring `r:<limitKey>`. */
export type SummaryId = `k:${"agents" | "ports" | "today" | "disk"}` | `r:${string}`;

export const STATE_KEY = {
  working: "now.agentsTile.state.working",
  waiting: "now.agentsTile.state.waiting",
  idle: "now.agentsTile.state.idle",
} as const;

export const STATE_COLOR: Record<"working" | "waiting" | "idle", string> = {
  working: "var(--chart-2)",
  waiting: "var(--primary)",
  idle: "var(--muted-foreground)",
};

export function stateOf(s: LiveStatus): "working" | "waiting" | "idle" {
  return s === "working" || s === "waiting" ? s : "idle";
}

/** Live sessions per state, in the order the bar draws them. */
export function stateCounts(agents: AgentsPayload | null) {
  const rows = agents?.rows ?? [];
  return (["working", "waiting", "idle"] as const).map((state) => ({
    state,
    n: rows.filter((r) => stateOf(r.display.status) === state).length,
  }));
}

/** Shown ports per kind (dev server, database, …), most first. */
export function kindCounts(rows: readonly PortRow[]) {
  const by = new Map<PortRow["entry"]["classification"]["category"], { row: PortRow; n: number }>();
  for (const r of rows) {
    const c = r.entry.classification.category;
    const cur = by.get(c);
    by.set(c, { row: cur?.row ?? r, n: (cur?.n ?? 0) + 1 });
  }
  return [...by.entries()].map(([category, v]) => ({ category, label: kindLabel(v.row), n: v.n })).sort((a, b) => b.n - a.n);
}

/** A thin bar split into parts; `label` speaks every part, so colour is never alone. */
export function SplitBar({ parts, label }: { parts: { key: string; n: number; color?: string; className?: string }[]; label: string }) {
  const shown = parts.filter((p) => p.n > 0);
  return (
    <span role="img" aria-label={label} className="flex h-1.5 gap-[2px] overflow-hidden rounded-full bg-track">
      {shown.map((p) => (
        <span
          key={p.key}
          className={`block h-full ${p.className ?? ""}`}
          style={{ flexGrow: p.n, flexBasis: 0, minWidth: 3, ...(p.color ? { background: p.color } : {}) }}
        />
      ))}
    </span>
  );
}

/**
 * Now's summary card: four figures (agents running, ports listening, tokens today, free
 * disk) and, under them, each agent's closest limit as a ring. Every cell selects what it
 * is about for the inspector; the gear picks which limits show on Now.
 */
export function NowSummary({
  agents,
  ports,
  usage,
  space,
  limits,
  settings,
  selected,
  onSelect,
  onOpenUsage,
  figures,
  rings,
}: {
  agents: AgentsPayload | null;
  /** The ports shown by default (system and hidden ones left out). */
  ports: readonly PortRow[];
  usage: NowUsage | null;
  space: SpacePayload | null;
  limits: UsageLimits[] | null;
  settings: AppSettings;
  selected: string | null;
  onSelect: (id: SummaryId) => void;
  onOpenUsage: () => void;
  /** Show the four figures. */
  figures: boolean;
  /** Show the limit rings. */
  rings: boolean;
}) {
  const { t, rich, lang } = useT();
  const running = agents?.rows.length ?? 0;
  const waiting = agents?.waiting ?? 0;
  const counts = stateCounts(agents);
  const kinds = kindCounts(ports);
  const lan = ports.filter((r) => r.entry.scope === "network").length;
  const disk = space?.disk ?? null;
  const usedPct = disk ? Math.round(disk.used_share * 100) : 0;
  const ringRows = usageRows(nowLimits(limits, settings), usage, agents, [...settings.limits_hidden, ...settings.now_limits_hidden]).filter(
    (r) => r.limits !== null,
  );

  return (
    <section className="card shrink-0 p-0" aria-label={t("now.kpi.label")}>
      {figures && (
        <KpiStrip label={t("now.kpi.label")}>
          <Kpi
            label={t("now.tile.agents")}
            figure={agents ? String(running) : "—"}
            aside={
              waiting > 0 ? (
                <span className="text-primary-ink">{t("now.agentsTile.waiting", { n: waiting })}</span>
              ) : agents ? (
                running > 0 ? t("now.agentsTile.noneWaiting") : t("now.agentsTile.nothingRunning")
              ) : undefined
            }
            graphic={
              agents && (
                <SplitBar
                  label={counts.map((c) => t("now.agentsTile.stateAria", { n: c.n, state: t(STATE_KEY[c.state]) })).join(", ")}
                  parts={counts.map((c) => ({ key: c.state, n: c.n, color: STATE_COLOR[c.state] }))}
                />
              )
            }
            detail={
              agents &&
              [
                ...counts.filter((c) => c.n > 0).map((c) => `${c.n} ${t(STATE_KEY[c.state])}`),
                agents.leftovers.length > 0 ? t("now.kpi.leftBehind", { n: agents.leftovers.length }) : null,
              ]
                .filter(Boolean)
                .join(" · ")
            }
            selected={selected === "k:agents"}
            onSelect={() => onSelect("k:agents")}
          />
          <Kpi
            label={t("now.kpi.listening")}
            figure={String(ports.length)}
            aside={lan > 0 ? t("now.kpi.lan", { n: lan }) : undefined}
            graphic={
              <SplitBar
                label={kinds.map((k) => `${k.n} ${k.label}`).join(", ")}
                parts={kinds.map((k) => ({ key: k.category, n: k.n, className: categoryDot[k.category] }))}
              />
            }
            detail={kinds.map((k) => `${k.n} ${k.label}`).join(" · ")}
            selected={selected === "k:ports"}
            onSelect={() => onSelect("k:ports")}
          />
          <Kpi
            label={t("now.kpi.tokens")}
            figure={usage ? fmtTok(usage.today, lang) : "—"}
            aside={
              usage?.yesterday !== null && usage?.yesterday !== undefined
                ? t("now.kpi.yesterday", { v: fmtTok(usage.yesterday, lang) })
                : undefined
            }
            graphic={
              usage && (
                <BarStrip
                  values={usage.hours.map((h) => h.counted)}
                  color="var(--chart-1)"
                  height={18}
                  current={usage.current ?? usage.hours.length - 1}
                />
              )
            }
            detail={usage && usage.agents.length > 0 ? usage.agents.slice(0, 2).map((a) => `${a.label} ${fmtTok(a.counted, lang)}`).join(" · ") : undefined}
            selected={selected === "k:today"}
            onSelect={() => onSelect("k:today")}
          />
          <Kpi
            label={disk ? t("now.diskTile.free", { name: disk.name }) : t("now.tile.disk")}
            figure={disk ? disk.free : (space?.total_label ?? "—")}
            aside={
              space &&
              rich("now.diskTile.safe", { size: space.safe_label }, { v: (s) => <span className="font-mono text-soft-foreground">{s}</span> })
            }
            graphic={
              disk && (
                <span
                  className="block h-1.5 overflow-hidden rounded-full bg-track"
                  role="img"
                  aria-label={t("now.diskTile.usedShare", { pct: usedPct, total: disk.total_label })}
                >
                  <span
                    className={`block h-full rounded-full ${disk.low ? "bg-primary" : "bg-muted-foreground"}`}
                    style={{ width: `${Math.max(2, Math.min(100, disk.used_share * 100))}%` }}
                  />
                </span>
              )
            }
            detail={
              disk?.low ? (
                <span className="text-primary-ink">{t("now.diskTile.low")}</span>
              ) : space?.scanning ? (
                t("now.diskTile.measuring")
              ) : disk ? (
                t("now.diskTile.usedShare", { pct: usedPct, total: disk.total_label })
              ) : undefined
            }
            selected={selected === "k:disk"}
            onSelect={() => onSelect("k:disk")}
          />
        </KpiStrip>
      )}
      {rings && (
        <div
          role="group"
          aria-label={t("now.rings.label")}
          className={`flex items-center gap-1 p-1.5 ${figures ? "border-t border-border" : ""}`}
        >
          <div className="flex min-w-0 flex-1 flex-wrap gap-1">
            {limits === null && ringRows.length === 0 ? (
              <span className="px-2 py-2 text-meta text-muted-foreground">{t("now.limits.reading")}</span>
            ) : ringRows.length === 0 ? (
              <span className="px-2 py-2 text-meta text-muted-foreground">{t("now.usage.noRows")}</span>
            ) : (
              ringRows.map((r) => {
                const l = r.limits;
                const w = l ? closestWindow(l) : undefined;
                const id: SummaryId = `r:${l ? limitKey(l) : r.key}`;
                const line = w ? [w.short, w.reset].filter(Boolean).join(" · ") : t("now.rings.noReading");
                return (
                  <RingCell
                    key={r.key}
                    name={r.name}
                    dot={vendorColor(r.key)}
                    percent={w ? w.fill : null}
                    value={w ? `${Math.round(w.fill)}%` : "–"}
                    line={line}
                    level={w?.level ?? "ok"}
                    levelLabel={w?.level_label ?? null}
                    note={w?.used}
                    dim={w?.reset_since ?? false}
                    label={
                      w
                        ? `${t("now.rings.aria", { agent: r.name, window: w.short, used: w.used })} · ${w.reset}${w.level_label ? ` · ${w.level_label}` : ""}`
                        : `${r.name}: ${t("now.rings.noReading")}`
                    }
                    selected={selected === id}
                    onSelect={() => onSelect(id)}
                  />
                );
              })
            )}
          </div>
          <span className="shrink-0 self-start">
            <LimitsMenu limits={limits} settings={settings} onOpenUsage={onOpenUsage} />
          </span>
        </div>
      )}
    </section>
  );
}
