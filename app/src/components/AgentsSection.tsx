import { useEffect, useState } from "react";
import { useT } from "../i18n";
import { endAgentSession, focusSession, stopLeftovers } from "../lib/ipc";
import { agentId, type AgentRow, type AgentsPayload, type EndedRow, type LeftoverRow, type StopSummary } from "../types";
import { AgentTile, Icon } from "./icons";
import { Badge, Button, SectionLabel } from "./ui";

function hit(fields: string[], query: string): boolean {
  if (!query) return true;
  const q = query.toLowerCase();
  return fields.some((s) => s.toLowerCase().includes(q));
}

function matches(row: AgentRow, query: string): boolean {
  const d = row.display;
  return hit([d.title, d.agent, d.project ?? "", d.folder ?? "", ...d.ports.map(String)], query);
}

function endedMatches(row: EndedRow, query: string): boolean {
  return hit([row.title, row.agent_label, row.project ?? ""], query);
}

function leftoverMatches(row: LeftoverRow, query: string): boolean {
  const d = row.display;
  return hit([d.command, d.agent, d.project ?? "", d.folder ?? "", ...d.ports.map(String)], query);
}

/** How many rows (sessions and leftovers) `AgentsSection` would show for `query`. */
export function agentsMatching(agents: AgentsPayload | null, query: string): number {
  return (
    (agents?.rows ?? []).filter((r) => matches(r, query)).length +
    (agents?.leftovers ?? []).filter((r) => leftoverMatches(r, query)).length
  );
}

/**
 * Live agent sessions above the port list: what each one is doing and what it holds,
 * then what ended sessions left running. Rows and labels come from Rust
 * (`agents_view.rs`); this only filters and renders.
 */
export function AgentsSection({ agents, query }: { agents: AgentsPayload | null; query: string }) {
  const { t } = useT();
  const [open, setOpen] = useState<string | null>(null);
  const rows = (agents?.rows ?? []).filter((r) => matches(r, query));
  const leftovers = (agents?.leftovers ?? []).filter((r) => leftoverMatches(r, query));
  if (rows.length === 0 && leftovers.length === 0) return null;
  const waiting = agents?.waiting ?? 0;
  const toggle = (key: string) => setOpen((k) => (k === key ? null : key));

  return (
    <>
      {rows.length > 0 && (
        <section aria-label={t("now.tile.sessions")}>
          <SectionLabel
            trailing={
              waiting > 0 ? <span className="tnum text-fine text-primary-ink">{t("now.agents.waiting", { n: waiting })}</span> : undefined
            }
          >
            {t("now.agents.heading")}
          </SectionLabel>
          <ul className="flex flex-col gap-px">
            {rows.map((r) => (
              <AgentItem key={r.key} row={r} open={open === r.key} onToggle={() => toggle(r.key)} />
            ))}
          </ul>
        </section>
      )}
      {leftovers.length > 0 && agents && (
        <LeftoversSection agents={agents} rows={leftovers} open={open} onToggle={toggle} />
      )}
    </>
  );
}

/**
 * Sessions that ended today while Yardmaster was watching, newest first (Rust keeps the
 * list in `agents_view::merge_ended`). Nothing to act on; it answers "what just finished".
 */
export function EndedSection({ agents, query }: { agents: AgentsPayload | null; query: string }) {
  const { t } = useT();
  const rows = (agents?.ended ?? []).filter((r) => endedMatches(r, query));
  if (rows.length === 0) return null;
  return (
    <section aria-label={t("now.agents.finishedAria")}>
      <SectionLabel>{t("now.agents.finishedHeading")}</SectionLabel>
      <ul className="flex flex-col gap-px">
        {rows.map((r) => (
          <li key={r.key} className="flex items-center gap-2.5 rounded-md px-2.5 py-1.5">
            <AgentTile agent={agentId(r.agent)} label={r.agent_label} muted />
            <span className="min-w-0 flex-1">
              <span className="block truncate text-title font-medium text-soft-foreground">{r.title}</span>
              <span className="block truncate text-meta text-muted-foreground">
                {[r.agent_label, r.project && r.project !== r.title ? r.project : null].filter(Boolean).join(" · ")}
              </span>
            </span>
            <span className="tnum shrink-0 text-fine text-muted-foreground">{r.ended}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** How many ended sessions `EndedSection` would show for `query`. */
export function endedMatching(agents: AgentsPayload | null, query: string): number {
  return (agents?.ended ?? []).filter((r) => endedMatches(r, query)).length;
}

function AgentItem({ row, open, onToggle }: { row: AgentRow; open: boolean; onToggle: () => void }) {
  const { t, rich } = useT();
  const d = row.display;
  const idle = d.status === "idle";
  const meta = [d.agent, d.project && d.project !== d.title ? d.project : null, d.meta]
    .filter(Boolean)
    .join(" · ");
  const processes = row.live.footprint.pids.length;

  return (
    <li className={`rounded-md ${open ? "bg-muted" : ""}`}>
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={open}
        title={d.folder ?? undefined}
        className="flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left transition-colors duration-150 hover:bg-muted"
      >
        <AgentTile agent={agentId(row.live.agent)} label={d.agent} muted={idle} />
        <span className="min-w-0 flex-1">
          <span className="flex items-center gap-1.5">
            <span className={`truncate text-title font-medium ${idle ? "text-soft-foreground opacity-60" : "text-foreground"}`}>
              {d.title}
            </span>
            <Status row={row} />
          </span>
          <span className="block truncate text-meta text-muted-foreground">{meta}</span>
        </span>
        {d.ports.length > 0 && (
          <span className="tnum shrink-0 font-mono text-meta text-soft-foreground">
            {d.ports.map((p) => `:${p}`).join(" ")}
          </span>
        )}
      </button>
      {open && (
        <div className="rise px-2.5 pt-0.5 pb-2.5 pl-[44px]">
          <dl className="grid grid-cols-[72px_minmax(0,1fr)] gap-x-3 gap-y-1 text-meta">
            <Term>{t("now.agents.term.folder")}</Term>
            <dd className="truncate font-mono text-soft-foreground">{d.folder ?? t("now.agents.notRecorded")}</dd>
            {d.worktree && (
              <dd className="col-start-2 truncate text-muted-foreground" title={d.worktree_detail ?? undefined}>
                {[d.worktree, d.worktree_detail].filter(Boolean).join(" · ")}
              </dd>
            )}
            {d.host && (
              <>
                <Term>{t("now.agents.term.where")}</Term>
                <dd className="text-soft-foreground">{d.host.replace(/^in /, "")}</dd>
              </>
            )}
            <Term>{t("now.agents.term.process")}</Term>
            <dd className="tnum font-mono text-soft-foreground">
              pid {row.live.pid}
              {row.live.footprint.children.length > 0 ? ` · ${row.live.footprint.children.join(", ")}` : ""}
            </dd>
            {row.live.detached.length > 0 && (
              <>
                <Term>{t("now.agents.term.detached")}</Term>
                <dd className="tnum truncate font-mono text-soft-foreground">
                  {row.live.detached.map((t) => `${t.name} ${t.pid}`).join(", ")}
                </dd>
              </>
            )}
            {row.live.session_id && (
              <>
                <Term>{t("now.agents.term.session")}</Term>
                <dd className="tnum truncate font-mono text-soft-foreground">{row.live.session_id}</dd>
              </>
            )}
          </dl>
          <div className="mt-2 flex flex-wrap items-center justify-end gap-1.5 border-t border-border pt-2">
            {d.can_focus && <FocusButton rowKey={row.key} waiting={d.status === "waiting"} />}
            {d.can_end ? (
              <StopFlow
                label={t("now.agents.endSession")}
                confirm={rich("now.agents.confirmEnd", { title: d.title, agent: d.agent, count: processes }, { b: (s) => <span className="font-medium text-foreground">{s}</span> })}
                run={(force) => endAgentSession(row.key, force)}
              />
            ) : (
              <p className="text-meta text-muted-foreground">{t("now.agents.runsInDesktop")}</p>
            )}
          </div>
        </div>
      )}
    </li>
  );
}

type FocusState = { phase: "idle" } | { phase: "working" } | { phase: "done"; text: string } | { phase: "failed"; message: string };

/** "Go to terminal": the confirmation fades back to the button after a few seconds. */
function FocusButton({ rowKey, waiting }: { rowKey: string; waiting: boolean }) {
  const { t } = useT();
  const [state, setState] = useState<FocusState>({ phase: "idle" });
  useEffect(() => {
    if (state.phase !== "done") return;
    const t = setTimeout(() => setState({ phase: "idle" }), 3000);
    return () => clearTimeout(t);
  }, [state]);
  const go = () => {
    setState({ phase: "working" });
    focusSession(rowKey)
      .then((f) => setState({ phase: "done", text: t("now.agents.focus.done", { what: f.what }) }))
      .catch((err: unknown) => setState({ phase: "failed", message: String(err) }));
  };
  if (state.phase === "done") {
    return (
      <span className="rise inline-flex items-center gap-1 text-meta text-success-ink" role="status">
        <Icon.Check />
        {state.text}
      </span>
    );
  }
  if (state.phase === "failed") {
    return (
      <span className="rise inline-flex items-center gap-1.5 text-meta text-destructive-ink" role="alert">
        {state.message}
        <Button onClick={() => setState({ phase: "idle" })}>{t("now.agents.ok")}</Button>
      </span>
    );
  }
  return (
    <Button
      variant={waiting ? "soft" : "secondary"}
      icon={<Icon.Terminal />}
      onClick={go}
      disabled={state.phase === "working"}
    >
      {t("now.agents.focus.button")}
    </Button>
  );
}

function LeftoversSection({
  agents,
  rows,
  open,
  onToggle,
}: {
  agents: AgentsPayload;
  rows: LeftoverRow[];
  open: string | null;
  onToggle: (key: string) => void;
}) {
  const { t } = useT();
  return (
    <section aria-label={t("now.agents.leftoverAria")}>
      <SectionLabel trailing={<span className="tnum text-fine text-muted-foreground">{agents.leftover_summary}</span>}>
        {t("now.agents.leftoverHeading")}
      </SectionLabel>
      <ul className="flex flex-col gap-px">
        {rows.map((r) => (
          <LeftoverItem key={r.key} row={r} open={open === r.key} onToggle={() => onToggle(r.key)} />
        ))}
      </ul>
      {agents.sweepable > 1 && (
        <div className="flex justify-end px-1 pt-1">
          <StopFlow
            label={t("now.agents.stopAll", { n: agents.sweepable })}
            compact
            confirm={t("now.agents.confirmStopAll", { n: agents.sweepable })}
            run={(force) => stopLeftovers(null, force)}
          />
        </div>
      )}
    </section>
  );
}

function LeftoverItem({ row, open, onToggle }: { row: LeftoverRow; open: boolean; onToggle: () => void }) {
  const { t, rich } = useT();
  const d = row.display;
  const meta = [d.agent, d.project, d.meta].filter(Boolean).join(" · ");
  return (
    <li className={`rounded-md ${open ? "bg-muted" : ""}`}>
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={open}
        title={d.folder ?? undefined}
        className="flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left transition-colors duration-150 hover:bg-muted"
      >
        <AgentTile agent={agentId(row.leftover.agent)} label={d.agent} muted />
        <span className="min-w-0 flex-1">
          <span className="flex items-center gap-1.5">
            <span className="truncate font-mono text-meta text-soft-foreground" title={d.command}>
              {d.command}
            </span>
            <span className="shrink-0 text-fine text-muted-foreground">{d.state}</span>
          </span>
          <span className="block truncate text-meta text-muted-foreground">{meta}</span>
        </span>
        {d.ports.length > 0 && (
          <span className="tnum shrink-0 font-mono text-meta text-soft-foreground">
            {d.ports.map((p) => `:${p}`).join(" ")}
          </span>
        )}
      </button>
      {open && (
        <div className="rise px-2.5 pt-0.5 pb-2.5 pl-[44px]">
          <p className="text-meta leading-snug text-soft-foreground [text-wrap:pretty]">{d.explain}</p>
          <dl className="mt-1.5 grid grid-cols-[72px_minmax(0,1fr)] gap-x-3 gap-y-1 text-meta">
            <Term>{t("now.agents.term.folder")}</Term>
            <dd className="truncate font-mono text-soft-foreground">{d.folder ?? t("now.agents.notRecorded")}</dd>
            <Term>{t("now.agents.term.process")}</Term>
            <dd className="tnum font-mono text-soft-foreground">
              {row.leftover.footprint.pids.length > 1
                ? t("now.agents.pidBelow", { pid: row.leftover.process.pid, n: row.leftover.footprint.pids.length - 1 })
                : `pid ${row.leftover.process.pid}`}
            </dd>
          </dl>
          {d.stoppable && (
            <div className="mt-2 border-t border-border pt-2">
              <StopFlow
                label={t("now.agents.stop")}
                confirm={rich(
                  row.leftover.footprint.pids.length > 1
                    ? "now.agents.confirmStopLeftoverTree"
                    : "now.agents.confirmStopLeftover",
                  { name: row.leftover.process.name },
                  { m: (s) => <span className="font-mono text-foreground">{s}</span> },
                )}
                run={(force) => stopLeftovers([row.key], force)}
              />
            </div>
          )}
        </div>
      )}
    </li>
  );
}

type Flow =
  | { phase: "idle" }
  | { phase: "confirm" }
  | { phase: "working"; force: boolean }
  | { phase: "done"; summary: StopSummary }
  | { phase: "failed"; message: string };

/**
 * Confirm → run → result, graceful first; a force retry is offered only when Rust says
 * something ignored SIGTERM. Shared by End session, Stop, and Stop all.
 */
function StopFlow({
  label,
  confirm,
  run,
  compact = false,
}: {
  label: string;
  confirm: React.ReactNode;
  run: (force: boolean) => Promise<StopSummary>;
  compact?: boolean;
}) {
  const { t } = useT();
  const [flow, setFlow] = useState<Flow>({ phase: "idle" });
  const go = (force: boolean) => {
    setFlow({ phase: "working", force });
    run(force)
      .then((summary) => setFlow({ phase: "done", summary }))
      .catch((err: unknown) => setFlow({ phase: "failed", message: String(err) }));
  };
  const reset = () => setFlow({ phase: "idle" });

  if (flow.phase === "idle") {
    return (
      <div className={compact ? "" : "flex justify-end"}>
        <Button variant="destructive" size={compact ? "sm" : "md"} icon={<Icon.Stop />} onClick={() => setFlow({ phase: "confirm" })}>
          {label}
        </Button>
      </div>
    );
  }
  return (
    <div className="rise flex flex-wrap items-center justify-end gap-1.5 rounded-sm bg-muted px-2 py-1.5 text-meta">
      {flow.phase === "confirm" && (
        <>
          <span className="mr-auto text-soft-foreground [text-wrap:pretty]">{confirm}</span>
          <Button onClick={reset}>{t("now.agents.cancel")}</Button>
          <Button variant="destructive" icon={<Icon.Stop />} onClick={() => go(false)} autoFocus>
            {label}
          </Button>
        </>
      )}
      {flow.phase === "working" && (
        <span className="text-soft-foreground">{flow.force ? t("now.agents.forcing") : t("now.agents.stopping")}</span>
      )}
      {flow.phase === "done" &&
        (flow.summary.result === "done" ? (
          <span className="inline-flex items-center gap-1 text-success-ink">
            <Icon.Check />
            {flow.summary.message}
          </span>
        ) : (
          <>
            <span className={`mr-auto ${flow.summary.result === "denied" ? "text-destructive-ink" : "text-primary-ink"}`}>
              {flow.summary.message}
            </span>
            <Button onClick={reset}>{flow.summary.can_force ? t("now.agents.leaveIt") : t("now.agents.ok")}</Button>
            {flow.summary.can_force && (
              <Button variant="destructive" icon={<Icon.Bolt />} onClick={() => go(true)}>
                {t("now.agents.forceStop")}
              </Button>
            )}
          </>
        ))}
      {flow.phase === "failed" && (
        <>
          <span className="mr-auto text-destructive-ink">{flow.message}</span>
          <Button onClick={reset}>{t("now.agents.ok")}</Button>
        </>
      )}
    </div>
  );
}

function Status({ row }: { row: AgentRow }) {
  const d = row.display;
  const title = d.since ? `${d.status_label} ${d.since}` : d.status_label;
  switch (d.status) {
    case "waiting":
      return (
        <span title={title}>
          <Badge tone="primary">{d.status_label}</Badge>
        </span>
      );
    case "working":
      return (
        <span className="inline-flex items-center gap-1 text-fine text-soft-foreground" title={title}>
          <span className="working-pulse h-1.5 w-1.5 rounded-full bg-primary" aria-hidden />
          {d.status_label}
        </span>
      );
    case "idle":
      return (
        <span className="truncate text-fine text-muted-foreground" title={title}>
          {d.status_label}
          {d.since ? ` ${d.since}` : ""}
        </span>
      );
    case "unknown":
      return null;
  }
}

function Term({ children }: { children: React.ReactNode }) {
  return <dt className="pt-px text-ui text-muted-foreground">{children}</dt>;
}
