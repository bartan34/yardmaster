import type { ReactNode } from "react";
import { agentId, type AgentsPayload, type LiveStatus, type SpacePayload } from "../types";
import { useT } from "../i18n";
import { classFill } from "../views/ReclaimClean";
import { VendorDot } from "./ui";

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
      <span className="truncate text-meta text-muted-foreground">{label}</span>
      <span className="tnum truncate font-mono text-figure font-semibold tracking-[-0.02em] text-foreground">{value}</span>
      {detail && <span className="flex flex-col gap-0.5 text-meta text-muted-foreground">{detail}</span>}
      {graphic && <div className="mt-auto min-w-0 pt-2">{graphic}</div>}
    </>
  );
  const shape = "flex h-full min-w-0 flex-col gap-1 rounded-md bg-muted px-3 py-2.5 text-left";
  if (!onOpen) return <section className={shape}>{body}</section>;
  return (
    <button
      type="button"
      title={openTitle}
      onClick={onOpen}
      className={`${shape} transition-colors duration-150 ease-out-quick hover:bg-accent`}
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
  working: "var(--chart-2)",
  waiting: "var(--primary)",
  idle: "var(--muted-foreground)",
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
              <span className="text-primary-ink">{t("now.agentsTile.waiting", { n: waiting })}</span>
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
            <div className="flex flex-wrap gap-x-3 gap-y-0.5 text-fine text-muted-foreground">
              {counts
                .filter((c) => c.n > 0)
                .map((c) => (
                  <span key={c.state} className="inline-flex items-center gap-1.5">
                    <span aria-hidden className="h-1.5 w-1.5 rounded-full" style={{ background: STATE_COLOR[c.state] }} />
                    <span className="tnum font-mono text-soft-foreground">{c.n}</span> {t(STATE_KEY[c.state])}
                  </span>
                ))}
              {running === 0 && <span>{t("now.agentsTile.noSessions")}</span>}
            </div>
            {perTool.size > 0 && (
              <ul className="flex flex-col gap-0.5">
                {[...perTool.entries()].slice(0, 3).map(([id, tool]) => (
                  <li key={id} className="flex items-center gap-1.5 text-fine">
                    <VendorDot agent={id} />
                    <span className="min-w-0 flex-1 truncate text-muted-foreground">{tool.label}</span>
                    <span className="tnum shrink-0 font-mono text-soft-foreground">{tool.n}</span>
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
              {rich("now.diskTile.safe", { size: space.safe_label }, { v: (s) => <span className="font-mono text-soft-foreground">{s}</span> })}
              {space.scanning && ` · ${t("now.diskTile.measuring")}`}
            </span>
            {disk?.low && <span className="text-primary-ink">{t("now.diskTile.low")}</span>}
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
                    className={`block h-full rounded-full ${disk.low ? "bg-primary" : "bg-muted-foreground"}`}
                    style={{ width: `${Math.max(2, Math.min(100, disk.used_share * 100))}%` }}
                  />
                </span>
                <span className="tnum text-fine text-muted-foreground">{t("now.diskTile.usedShare", { pct: Math.round(disk.used_share * 100), total: disk.total_label })}</span>
              </div>
            )}
            {top.length > 0 && (
              <ul className="flex flex-col gap-1.5" aria-label={t("now.diskTile.biggest")}>
                {top.map((tg) => (
                  <li key={tg.id} className="flex flex-col gap-0.5">
                    <span className="flex items-baseline gap-2 text-fine">
                      <span className="min-w-0 flex-1 truncate text-muted-foreground" title={`${tg.name} · ${tg.class_label}`}>
                        {tg.name}
                      </span>
                      <span className="tnum shrink-0 font-mono text-soft-foreground">{tg.size}</span>
                    </span>
                    <span className="block h-1 rounded-[2px] bg-accent" aria-hidden>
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
