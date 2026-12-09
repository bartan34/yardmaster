import type { ReactNode } from "react";
import { agentId, type AgentsPayload, type LiveStatus, type SpacePayload, type UsagePart, type UsagePayload } from "../types";
import { useT } from "../i18n";
import { classFill } from "../views/ReclaimClean";
import { BarChart, VendorDot, vendorColor } from "./ui";

/**
 * A stat card of the Now row: label, one figure, detail lines, and a graphic pinned to
 * the bottom so cards of a row (which stretch to the tallest) end on the same line. With
 * `onOpen` the whole card is one button to the view behind the figure.
 */
export function NowCard({
  label,
  value,
  detail,
  graphic,
  onOpen,
  openTitle,
}: {
  label: string;
  value: string;
  detail?: ReactNode;
  graphic?: ReactNode;
  onOpen?: () => void;
  openTitle?: string;
}) {
  const body = (
    <>
      <span className="truncate text-meta text-ink-3">{label}</span>
      <span className="tnum truncate font-mono text-figure font-semibold tracking-[-0.02em] text-ink">{value}</span>
      {detail && <span className="flex flex-col gap-0.5 text-meta text-ink-3">{detail}</span>}
      {graphic && <div className="mt-auto min-w-0 pt-2">{graphic}</div>}
    </>
  );
  const shape = "flex h-full min-w-0 flex-col gap-1 rounded-row bg-wash px-3 py-2.5 text-left";
  if (!onOpen) return <section className={shape}>{body}</section>;
  return (
    <button
      type="button"
      title={openTitle}
      onClick={onOpen}
      className={`${shape} transition-colors duration-150 ease-out-quick hover:bg-wash-2`}
    >
      {body}
    </button>
  );
}

const STATE_KEY = {
  working: "now.agentsTile.state.working",
  waiting: "now.agentsTile.state.waiting",
  idle: "now.agentsTile.state.idle",
} as const;

const STATE_COLOR: Record<"working" | "waiting" | "idle", string> = {
  working: "var(--series-2)",
  waiting: "var(--accent)",
  idle: "var(--ink-3)",
};

function stateOf(s: LiveStatus): "working" | "waiting" | "idle" {
  return s === "working" || s === "waiting" ? s : "idle";
}

/** Agents running now: the figure, who waits, what finished, a state bar, and the count per tool. */
export function AgentsTile({ agents }: { agents: AgentsPayload | null }) {
  const { t } = useT();
  const rows = agents?.rows ?? [];
  const running = rows.length;
  const waiting = agents?.waiting ?? 0;
  const finished = agents?.ended.length ?? 0;
  const counts = (["working", "waiting", "idle"] as const).map((s) => ({
    state: s,
    n: rows.filter((r) => stateOf(r.display.status) === s).length,
  }));
  const perTool = new Map<string, { label: string; n: number }>();
  for (const r of rows) {
    const id = agentId(r.live.agent);
    const cur = perTool.get(id);
    perTool.set(id, { label: r.display.agent, n: (cur?.n ?? 0) + 1 });
  }
  return (
    <NowCard
      label={t("now.tile.agents")}
      value={agents ? String(running) : "—"}
      detail={
        agents && (
          <>
            {waiting > 0 ? (
              <span className="text-accent-ink">{t("now.agentsTile.waiting", { n: waiting })}</span>
            ) : (
              <span>{running > 0 ? t("now.agentsTile.noneWaiting") : t("now.agentsTile.nothingRunning")}</span>
            )}
            {finished > 0 && <span className="tnum">{t("now.agentsTile.finishedToday", { n: finished })}</span>}
            {agents.leftover_summary && (
              <span className="truncate" title={agents.leftover_summary}>
                {agents.leftover_summary}
              </span>
            )}
          </>
        )
      }
      graphic={
        agents && (
          <div className="flex flex-col gap-1.5">
            <div
              className="flex h-1.5 gap-[2px] overflow-hidden rounded-full bg-track"
              role="img"
              aria-label={counts.map((c) => t("now.agentsTile.stateAria", { n: c.n, state: t(STATE_KEY[c.state]) })).join(", ")}
            >
              {counts
                .filter((c) => c.n > 0)
                .map((c) => (
                  <div
                    key={c.state}
                    className="h-full"
                    style={{ flexGrow: c.n, flexBasis: 0, minWidth: 3, background: STATE_COLOR[c.state] }}
                  />
                ))}
            </div>
            <div className="flex flex-wrap gap-x-3 gap-y-0.5 text-fine text-ink-3">
              {counts
                .filter((c) => c.n > 0)
                .map((c) => (
                  <span key={c.state} className="inline-flex items-center gap-1.5">
                    <span aria-hidden className="h-1.5 w-1.5 rounded-full" style={{ background: STATE_COLOR[c.state] }} />
                    <span className="tnum font-mono text-ink-2">{c.n}</span> {t(STATE_KEY[c.state])}
                  </span>
                ))}
              {running === 0 && <span>{t("now.agentsTile.noSessions")}</span>}
            </div>
            {perTool.size > 0 && (
              <ul className="flex flex-col gap-0.5">
                {[...perTool.entries()].slice(0, 3).map(([id, tool]) => (
                  <li key={id} className="flex items-center gap-1.5 text-fine">
                    <VendorDot agent={id} />
                    <span className="min-w-0 flex-1 truncate text-ink-3">{tool.label}</span>
                    <span className="tnum shrink-0 font-mono text-ink-2">{tool.n}</span>
                  </li>
                ))}
              </ul>
            )}
          </div>
        )
      }
    />
  );
}

/** Today's tokens per agent: a thin bar in vendor colours and the largest three by name. */
export function TokenSplit({ parts }: { parts: UsagePart[] }) {
  const { t } = useT();
  const total = parts.reduce((a, p) => a + p.tokens, 0);
  if (total === 0) return <span className="text-fine text-ink-3">{t("now.tokenSplit.none")}</span>;
  const named = [...parts].sort((a, b) => b.tokens - a.tokens).slice(0, 3);
  return (
    <div className="flex flex-col gap-1.5">
      <div
        className="flex h-1.5 gap-[2px] overflow-hidden rounded-full"
        role="img"
        aria-label={parts.map((p) => `${p.label} ${p.value}`).join(", ")}
      >
        {parts
          .filter((p) => p.tokens > 0)
          .map((p) => (
            <div
              key={p.key}
              className="h-full"
              style={{ flexGrow: p.tokens, flexBasis: 0, minWidth: 2, background: vendorColor(agentId(p.agent)) }}
            />
          ))}
      </div>
      <ul className="flex flex-wrap gap-x-3 gap-y-0.5">
        {named.map((p) => (
          <li key={p.key} className="flex items-center gap-1.5 text-fine">
            <VendorDot agent={agentId(p.agent)} />
            <span className="text-ink-3" title={p.label}>
              {p.label}
            </span>
            <span className="tnum font-mono text-ink-2">{p.value}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/**
 * The week's bars stacked by agent, as Rust sent them. No legend: `TokenSplit` beside it
 * names the agents in the same colours, and a narrow card has no room for both.
 */
export function MiniTokenChart({ usage, height = 56 }: { usage: UsagePayload; height?: number }) {
  const { t } = useT();
  return (
    <BarChart
      height={height}
      legend={false}
      label={t("now.miniChart.label", { title: usage.chart_title.toLowerCase() })}
      series={usage.chart_agents.map((p) => ({
        key: p.key,
        label: p.label,
        color: vendorColor(agentId(p.agent)),
      }))}
      bars={usage.bars.map((b) => ({
        key: `${b.label}${b.sub}`,
        label: b.label,
        sub: b.sub,
        title: b.title,
        values: usage.chart_agents.map((l) => b.agents.find((p) => p.key === l.key)?.tokens ?? 0),
        valueLabels: usage.chart_agents.map((l) => b.agents.find((p) => p.key === l.key)?.value ?? "—"),
        ...(b.current ? { current: true } : {}),
      }))}
    />
  );
}

/** Today's figure: the current bar of the week, as Rust formatted it. */
export function todayValue(usage: UsagePayload | null): string {
  if (!usage) return "—";
  const bar = usage.bars.find((b) => b.current);
  return bar ? bar.value || "0" : "—";
}

/** Today's per-agent parts. */
export function todayParts(usage: UsagePayload | null): UsagePart[] {
  return usage?.bars.find((b) => b.current)?.agents ?? [];
}

export function TokensTile({ usage, onOpen }: { usage: UsagePayload | null; onOpen: () => void }) {
  const { t } = useT();
  return (
    <NowCard
      label={t("now.tile.tokens")}
      value={todayValue(usage)}
      detail={
        usage && (
          <span className="truncate" title={usage.untracked.join("\n") || undefined}>
            {t("now.tokensTile.total", { total: usage.total })}
          </span>
        )
      }
      onOpen={onOpen}
      openTitle={t("now.tokensTile.open")}
      graphic={
        usage && (
          <div className="flex flex-col gap-1.5">
            {usage.bars.length > 1 && usage.chart_agents.length > 0 && (
              <div className="-mx-2.5 -mt-1">
                <MiniTokenChart usage={usage} />
              </div>
            )}
            <TokenSplit parts={todayParts(usage)} />
          </div>
        )
      }
    />
  );
}

/**
 * Disk, from Reclaim: free space on the home volume with its used share, what is safe to
 * clean, and the three biggest targets as bars in their class colour (the Reclaim rows'
 * style). Every number and label comes from Rust (`space_overview`).
 */
export function DiskTile({ space, onOpen }: { space: SpacePayload | null; onOpen: () => void }) {
  const { t, rich } = useT();
  const disk = space?.disk ?? null;
  const top = space
    ? space.groups
        .flatMap((g) => g.targets)
        .sort((a, b) => b.bytes - a.bytes)
        .slice(0, 3)
    : [];
  const largest = top[0]?.bytes ?? 0;
  return (
    <NowCard
      label={disk ? t("now.diskTile.free", { name: disk.name }) : t("now.tile.disk")}
      value={disk ? disk.free : (space?.total_label ?? "—")}
      detail={
        space && (
          <>
            <span className="tnum">
              {rich("now.diskTile.safe", { size: space.safe_label }, { v: (s) => <span className="font-mono text-ink-2">{s}</span> })}
              {space.scanning && ` · ${t("now.diskTile.measuring")}`}
            </span>
            {disk?.low && <span className="text-accent-ink">{t("now.diskTile.low")}</span>}
          </>
        )
      }
      onOpen={onOpen}
      openTitle={t("now.diskTile.open")}
      graphic={
        space && (
          <div className="flex flex-col gap-2">
            {disk && (
              <div className="flex flex-col gap-1">
                <span
                  className="block h-1.5 overflow-hidden rounded-full bg-track"
                  role="img"
                  aria-label={t("now.diskTile.usedShare", { pct: Math.round(disk.used_share * 100), total: disk.total_label })}
                >
                  <span
                    className={`block h-full rounded-full ${disk.low ? "bg-accent" : "bg-ink-3"}`}
                    style={{ width: `${Math.max(2, Math.min(100, disk.used_share * 100))}%` }}
                  />
                </span>
                <span className="tnum text-fine text-ink-3">{t("now.diskTile.usedShare", { pct: Math.round(disk.used_share * 100), total: disk.total_label })}</span>
              </div>
            )}
            {top.length > 0 && (
              <ul className="flex flex-col gap-1.5" aria-label={t("now.diskTile.biggest")}>
                {top.map((tg) => (
                  <li key={tg.id} className="flex flex-col gap-0.5">
                    <span className="flex items-baseline gap-2 text-fine">
                      <span className="min-w-0 flex-1 truncate text-ink-3" title={`${tg.name} · ${tg.class_label}`}>
                        {tg.name}
                      </span>
                      <span className="tnum shrink-0 font-mono text-ink-2">{tg.size}</span>
                    </span>
                    <span className="block h-1 rounded-[2px] bg-wash-2" aria-hidden>
                      <span
                        className={`block h-full rounded-[2px] ${classFill(tg.class)}`}
                        style={{ width: `${largest > 0 ? Math.max(2, (tg.bytes / largest) * 100) : 0}%` }}
                      />
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </div>
        )
      }
    />
  );
}
