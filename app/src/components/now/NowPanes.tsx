import { useT } from "../../i18n";
import { canStop, rowActions } from "../../lib/actions";
import { togglePin } from "../../lib/ipc";
import { agentId, type AgentRow, type AgentsPayload, type AppSettings, type LeftoverRow, type NowUsage, type Opener, type PortRow, type SpacePayload, type UsageLimits } from "../../types";
import { classFill } from "../../views/ReclaimClean";
import { MenuButton } from "../Floating";
import { AgentTile, Icon, RuntimeTile } from "../icons";
import { LeftoverFacts, LeftoverStop, SessionActions, SessionFacts, Status } from "../AgentsSection";
import { limitKey } from "../LimitsOrder";
import { nowLimits } from "../NowLimits";
import { AgentUsage, UsageDetail, usageRows } from "../NowUsage";
import { categoryDot, formatUptime, PortActions, PortFacts, PortStop, shortAgent } from "../PortRow";
import { Badge, Button, IconButton, VendorDot, vendorColor } from "../ui";
import { Fact, Facts } from "./Facts";
import { InspectorPane, PaneHeader } from "./MasterDetail";
import { kindCounts, SplitBar, STATE_COLOR, STATE_KEY, stateCounts } from "./NowSummary";
import type { StopResult } from "./StopFlow";

const FIGURE = "numeral text-figure text-foreground";

/** Three dots for "More actions" (no icon in the set fits). */
function Dots() {
  return (
    <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden>
      <circle cx="3.5" cy="8" r="1.3" />
      <circle cx="8" cy="8" r="1.3" />
      <circle cx="12.5" cy="8" r="1.3" />
    </svg>
  );
}

/** Ports a session or leftover holds, as one mono fact. */
function PortsFact({ ports }: { ports: readonly number[] }) {
  const { t } = useT();
  if (ports.length === 0) return null;
  return (
    <Facts wide>
      <Fact term={t("now.inspect.ports")} mono>
        {ports.map((p) => `:${p}`).join(" ")}
      </Fact>
    </Facts>
  );
}

/** Nothing selected (or the selected row went away): what the pane is for. */
export function EmptyPane() {
  const { t } = useT();
  return (
    <div className="fade-in flex flex-1 flex-col items-center justify-center gap-1.5 px-6 text-center">
      <span className="text-title font-medium text-soft-foreground">{t("now.inspect.emptyTitle")}</span>
      <p className="max-w-[260px] text-meta text-muted-foreground [text-wrap:pretty]">{t("now.inspect.emptyHint")}</p>
    </div>
  );
}

/** A live session: its facts, the ports it holds, and Go to terminal / End session in the footer. */
export function SessionPane({ row, onDone }: { row: AgentRow; onDone: (r: StopResult) => void }) {
  const d = row.display;
  return (
    <InspectorPane
      header={
        <PaneHeader
          lead={<AgentTile agent={agentId(row.live.agent)} label={d.agent} muted={d.status === "idle"} />}
          title={<span className="text-title font-strong text-foreground [overflow-wrap:anywhere]">{d.title}</span>}
          badges={<Status row={row} />}
          meta={[d.agent, d.project && d.project !== d.title ? d.project : null, d.meta].filter(Boolean).join(" · ")}
        />
      }
      footer={<SessionActions row={row} stacked onDone={onDone} />}
    >
      <SessionFacts row={row} wide />
      <PortsFact ports={d.ports} />
    </InspectorPane>
  );
}

/** What an ended session left running: why, where, its process tree, and Stop in the footer. */
export function LeftoverPane({ row, onDone }: { row: LeftoverRow; onDone: (r: StopResult) => void }) {
  const d = row.display;
  return (
    <InspectorPane
      header={
        <PaneHeader
          lead={<AgentTile agent={agentId(row.leftover.agent)} label={d.agent} muted />}
          title={<span className="font-mono text-ui font-medium text-foreground [overflow-wrap:anywhere]">{d.command}</span>}
          badges={<span className="text-fine text-muted-foreground">{d.state}</span>}
          meta={[d.agent, d.project, d.meta].filter(Boolean).join(" · ")}
        />
      }
      footer={d.stoppable ? <LeftoverStop row={row} stacked onDone={onDone} /> : undefined}
    >
      <LeftoverFacts row={row} wide />
      <PortsFact ports={d.ports} />
    </InspectorPane>
  );
}

/**
 * A port: number and title, who started it, its facts and actions (the row actions the
 * context menu shows), and the safety sentence with Stop in the footer.
 */
export function PortPane({
  row,
  openers,
  settings,
  onFlash,
  onDone,
}: {
  row: PortRow;
  openers: Opener[];
  settings: AppSettings;
  onFlash: (text: string) => void;
  onDone: (r: StopResult) => void;
}) {
  const { t } = useT();
  const { display: d, entry: e, key } = row;
  const up = formatUptime(e.started_at, Date.now());
  return (
    <InspectorPane
      header={
        <PaneHeader
          lead={<RuntimeTile process={e.process_name} framework={d.framework} muted={d.orphan !== null || d.user_hidden} />}
          title={
            <>
              <span className="tnum font-mono text-port font-strong tracking-[-0.02em] text-foreground">:{key.port}</span>
              <span className="min-w-0 text-title font-medium text-foreground [overflow-wrap:anywhere]">{d.title}</span>
            </>
          }
          badges={
            (d.agent || e.scope === "network" || !canStop(row)) && (
              <>
                {d.agent && (
                  <Badge
                    tone={d.agent_alive === false ? "outline" : "neutral"}
                    title={d.agent_alive === false ? t("ports.portRow.agentEnded", { agent: d.agent }) : t("ports.portRow.startedBy", { agent: d.agent })}
                  >
                    {shortAgent(d.agent)}
                  </Badge>
                )}
                {e.scope === "network" && (
                  <Badge tone="primary" title={t("ports.portRow.lanTitle")}>
                    {t("ports.portRow.lan")}
                  </Badge>
                )}
                {!canStop(row) && <Badge tone="outline">{t("now.inspect.protected")}</Badge>}
              </>
            )
          }
          meta={[d.orphan, d.framework, d.branch ? `⎇ ${d.branch}` : null, d.memory, up ? t("now.inspect.up", { time: up }) : null]
            .filter(Boolean)
            .join(" · ")}
          actions={
            <>
              <IconButton
                label={d.pinned ? t("ports.portRow.unpin") : t("ports.portRow.pin")}
                active={d.pinned}
                onClick={() => void togglePin(key).catch((err: unknown) => onFlash(String(err)))}
              >
                <Icon.Star filled={d.pinned} />
              </IconButton>
              <MenuButton label={t("now.inspect.more")} icon={<Dots />} items={rowActions(row, openers, settings, onFlash)} />
            </>
          }
        />
      }
      footer={<PortStop row={row} stacked onDone={onDone} />}
    >
      <PortFacts row={row} onFlash={onFlash} wide />
      <PortActions row={row} openers={openers} settings={settings} onFlash={onFlash} stacked />
    </InspectorPane>
  );
}

/** "Agents running" selected: the count, the states, each tool, and what finished or was left behind. */
export function AgentsPane({ agents }: { agents: AgentsPayload | null }) {
  const { t } = useT();
  const rows = agents?.rows ?? [];
  const counts = stateCounts(agents);
  const perTool = new Map<string, { label: string; n: number }>();
  for (const r of rows) {
    const id = agentId(r.live.agent);
    perTool.set(id, { label: r.display.agent, n: (perTool.get(id)?.n ?? 0) + 1 });
  }
  const finished = agents?.ended.length ?? 0;
  return (
    <InspectorPane header={<PaneHeader title={<span className="text-title font-strong text-foreground">{t("now.tile.agents")}</span>} />}>
      <div className="flex flex-col gap-2">
        <span className="flex items-baseline gap-2">
          <span className={FIGURE}>{agents ? rows.length : "—"}</span>
          {(agents?.waiting ?? 0) > 0 && <span className="text-meta text-primary-ink">{t("now.agentsTile.waiting", { n: agents?.waiting ?? 0 })}</span>}
        </span>
        <SplitBar
          label={counts.map((c) => t("now.agentsTile.stateAria", { n: c.n, state: t(STATE_KEY[c.state]) })).join(", ")}
          parts={counts.map((c) => ({ key: c.state, n: c.n, color: STATE_COLOR[c.state] }))}
        />
        <div className="flex flex-wrap gap-x-3 gap-y-0.5 text-fine text-muted-foreground">
          {counts
            .filter((c) => c.n > 0)
            .map((c) => (
              <span key={c.state} className="inline-flex items-center gap-1.5">
                <span aria-hidden className="h-1.5 w-1.5 rounded-full" style={{ background: STATE_COLOR[c.state] }} />
                <span className="tnum font-mono text-soft-foreground">{c.n}</span> {t(STATE_KEY[c.state])}
              </span>
            ))}
          {rows.length === 0 && <span>{t("now.agentsTile.noSessions")}</span>}
        </div>
      </div>
      {perTool.size > 0 && (
        <ul className="flex flex-col gap-1 border-t border-border pt-3">
          {[...perTool.entries()].map(([id, tool]) => (
            <li key={id} className="flex items-center gap-2 text-meta">
              <VendorDot agent={id} />
              <span className="min-w-0 flex-1 truncate text-soft-foreground">{tool.label}</span>
              <span className="tnum shrink-0 font-mono text-foreground">{tool.n}</span>
            </li>
          ))}
        </ul>
      )}
      {(finished > 0 || agents?.leftover_summary) && (
        <div className="flex flex-col gap-0.5 border-t border-border pt-3 text-meta text-muted-foreground">
          {finished > 0 && <span className="tnum">{t("now.agentsTile.finishedToday", { n: finished })}</span>}
          {agents?.leftover_summary && <span>{agents.leftover_summary}</span>}
        </div>
      )}
      <p className="text-fine text-muted-foreground [text-wrap:pretty]">{t("now.inspect.agentsHint")}</p>
    </InspectorPane>
  );
}

/** "Listening" selected: shown and hidden, and the ports by kind (dot and word). */
export function PortsPane({ shown, hidden }: { shown: readonly PortRow[]; hidden: number }) {
  const { t } = useT();
  const kinds = kindCounts(shown);
  return (
    <InspectorPane header={<PaneHeader title={<span className="text-title font-strong text-foreground">{t("now.tile.ports")}</span>} />}>
      <div className="flex flex-col gap-2">
        <span className="flex items-baseline gap-2">
          <span className={FIGURE}>{shown.length}</span>
          <span className="text-meta text-muted-foreground">{t("now.inspect.portsSummary", { shown: shown.length, hidden })}</span>
        </span>
        <SplitBar
          label={kinds.map((k) => `${k.n} ${k.label}`).join(", ")}
          parts={kinds.map((k) => ({ key: k.category, n: k.n, className: categoryDot[k.category] }))}
        />
      </div>
      {kinds.length > 0 && (
        <div className="flex flex-col gap-1 border-t border-border pt-3">
          <span className="text-fine text-muted-foreground">{t("now.inspect.byKind")}</span>
          <ul className="flex flex-col gap-1">
            {kinds.map((k) => (
              <li key={k.category} className="flex items-center gap-2 text-meta">
                <span aria-hidden className={`h-2 w-2 shrink-0 rounded-full ${categoryDot[k.category]}`} />
                <span className="min-w-0 flex-1 truncate text-soft-foreground">{k.label}</span>
                <span className="tnum shrink-0 font-mono text-foreground">{k.n}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
      <p className="text-fine text-muted-foreground [text-wrap:pretty]">{t("now.inspect.portsHint")}</p>
    </InspectorPane>
  );
}

/** "Tokens today" selected: the day in detail and every limit shown on Now. */
export function TodayPane({
  usage,
  limits,
  agents,
  settings,
  onOpenUsage,
}: {
  usage: NowUsage | null;
  limits: UsageLimits[] | null;
  agents: AgentsPayload | null;
  settings: AppSettings;
  onOpenUsage: () => void;
}) {
  const { t } = useT();
  const rows = usageRows(nowLimits(limits, settings), usage, agents, [...settings.limits_hidden, ...settings.now_limits_hidden]);
  return (
    <InspectorPane
      header={<PaneHeader title={<span className="text-title font-strong text-foreground">{t("now.kpi.tokens")}</span>} />}
      footer={
        <Button className="w-full" icon={<Icon.Chart />} onClick={onOpenUsage}>
          {t("now.inspect.openUsage")}
        </Button>
      }
    >
      <UsageDetail today={usage} rows={rows} limits={limits} pace={settings.show_pace} />
    </InspectorPane>
  );
}

/** One agent's limit ring selected: that agent's day and every window shown on Now. */
export function LimitPane({
  id,
  usage,
  limits,
  agents,
  settings,
  onOpenUsage,
}: {
  /** The `limitKey` after `r:`. */
  id: string;
  usage: NowUsage | null;
  limits: UsageLimits[] | null;
  agents: AgentsPayload | null;
  settings: AppSettings;
  onOpenUsage: () => void;
}) {
  const { t } = useT();
  const shown = nowLimits(limits, settings).filter((l) => limitKey(l) === id);
  const row = usageRows(shown, usage, agents, []).find((r) => r.key === id);
  const peak = Math.max(1, ...(usage?.agents.flatMap((a) => a.series) ?? [0]));
  if (!row) return <EmptyPane />;
  return (
    <InspectorPane
      header={
        <PaneHeader
          lead={<span aria-hidden className="mt-1 block h-2.5 w-2.5 rounded-full" style={{ background: vendorColor(id) }} />}
          title={<span className="text-title font-strong text-foreground">{row.name}</span>}
          meta={row.plan ?? undefined}
        />
      }
      footer={
        <Button className="w-full" icon={<Icon.Chart />} onClick={onOpenUsage}>
          {t("now.inspect.openUsage")}
        </Button>
      }
    >
      <AgentUsage row={row} peak={peak} today={usage} pace={settings.show_pace} />
    </InspectorPane>
  );
}

/** "Disk" selected: free space, what is safe to clean, and the biggest targets, from Reclaim. */
export function DiskPane({ space, onOpenReclaim }: { space: SpacePayload | null; onOpenReclaim: () => void }) {
  const { t, rich } = useT();
  const disk = space?.disk ?? null;
  const top = space
    ? space.groups
        .flatMap((g) => g.targets)
        .sort((a, b) => b.bytes - a.bytes)
        .slice(0, 5)
    : [];
  const largest = top[0]?.bytes ?? 0;
  const usedPct = disk ? Math.round(disk.used_share * 100) : 0;
  return (
    <InspectorPane
      header={
        <PaneHeader
          title={<span className="text-title font-strong text-foreground">{disk ? t("now.diskTile.free", { name: disk.name }) : t("now.tile.disk")}</span>}
        />
      }
      footer={
        <Button className="w-full" icon={<Icon.Disk />} onClick={onOpenReclaim}>
          {t("now.diskTile.open")}
        </Button>
      }
    >
      <div className="flex flex-col gap-2">
        <span className={FIGURE}>{disk ? disk.free : (space?.total_label ?? "—")}</span>
        {disk && (
          <>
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
            <span className="tnum text-fine text-muted-foreground">
              {t("now.diskTile.usedShare", { pct: usedPct, total: disk.total_label })}
              {disk.low ? ` · ${t("now.diskTile.low")}` : ""}
            </span>
          </>
        )}
        {space && (
          <span className="tnum text-meta text-muted-foreground">
            {rich("now.diskTile.safe", { size: space.safe_label }, { v: (s) => <span className="font-mono text-soft-foreground">{s}</span> })}
            {space.scanning && ` · ${t("now.diskTile.measuring")}`}
          </span>
        )}
      </div>
      {top.length > 0 && (
        <div className="flex flex-col gap-1.5 border-t border-border pt-3">
          <span className="text-fine text-muted-foreground">{t("now.diskTile.biggest")}</span>
          <ul className="flex flex-col gap-2">
            {top.map((tg) => (
              <li key={tg.id} className="flex flex-col gap-0.5">
                <span className="flex items-baseline gap-2 text-meta">
                  <span className="min-w-0 flex-1 truncate text-soft-foreground" title={`${tg.name} · ${tg.class_label}`}>
                    {tg.name}
                  </span>
                  <span className="tnum shrink-0 font-mono text-foreground">{tg.size}</span>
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
        </div>
      )}
    </InspectorPane>
  );
}
