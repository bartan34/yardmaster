import { useEffect, useState } from "react";
import { useT } from "../i18n";
import { endAgentSession, focusSession, stopLeftovers } from "../lib/ipc";
import { agentId, type AgentRow, type AgentsPayload, type EndedRow, type LeftoverRow } from "../types";
import { AgentTile, Icon } from "./icons";
import { Fact, Facts } from "./now/Facts";
import { SELECTED, SELECTED_RING } from "./now/select";
import { readStopSummary, StopFlow, type StopResult } from "./now/StopFlow";
import { Badge, Button, SectionLabel } from "./ui";

function hit(fields: string[], query: string): boolean {
  if (!query) return true;
  const q = query.toLowerCase();
  return fields.some((s) => s.toLowerCase().includes(q));
}

/** Whether a live session matches the filter text. */
export function sessionMatches(row: AgentRow, query: string): boolean {
  const d = row.display;
  return hit([d.title, d.agent, d.project ?? "", d.folder ?? "", ...d.ports.map(String)], query);
}

/** Whether a finished session matches the filter text. */
export function endedMatches(row: EndedRow, query: string): boolean {
  return hit([row.title, row.agent_label, row.project ?? ""], query);
}

/** Whether a leftover matches the filter text. */
export function leftoverMatches(row: LeftoverRow, query: string): boolean {
  const d = row.display;
  return hit([d.command, d.agent, d.project ?? "", d.folder ?? "", ...d.ports.map(String)], query);
}

/** How many rows (sessions and leftovers) `AgentsSection` would show for `query`. */
export function agentsMatching(agents: AgentsPayload | null, query: string): number {
  return (
    (agents?.rows ?? []).filter((r) => sessionMatches(r, query)).length +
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
  const rows = (agents?.rows ?? []).filter((r) => sessionMatches(r, query));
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

/** Props of a session or leftover row. */
interface ItemProps<R> {
  row: R;
  /** Whether the detail shows in place under the row (Now with the inspector off, the popover). */
  open: boolean;
  onToggle: () => void;
  /** Now: the row the inspector (or the keyboard) is on: the selection wash and ring. */
  selected?: boolean;
  /** Now with the inspector on: a click selects and the detail never opens in place. */
  inspect?: boolean;
  /** `data-sel` for scrolling the selection into view. */
  id?: string;
}

/** The row's surface: open in place (accent), selected (wash and ring), or plain. */
function itemSurface(open: boolean, selected: boolean): string {
  if (open) return selected ? `bg-accent ${SELECTED_RING}` : "bg-accent";
  return selected ? SELECTED : "";
}

/** A live session: agent tile, title and state, agent · project · meta, and its ports. */
export function AgentItem({ row, open, onToggle, selected = false, inspect = false, id }: ItemProps<AgentRow>) {
  const d = row.display;
  const idle = d.status === "idle";
  const meta = [d.agent, d.project && d.project !== d.title ? d.project : null, d.meta]
    .filter(Boolean)
    .join(" · ");

  const shown = open && !inspect;
  return (
    <li data-sel={id} className={`rounded-md transition-[background-color,box-shadow] duration-150 ${itemSurface(shown, selected)}`}>
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={inspect ? undefined : open}
        aria-pressed={inspect ? selected : undefined}
        title={d.folder ?? undefined}
        className={`flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left transition-colors duration-150 ${selected ? "" : "hover:bg-muted"}`}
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
      {shown && (
        <div className="rise px-2.5 pt-0.5 pb-2.5 pl-[44px]">
          <SessionFacts row={row} />
          <div className="mt-2 border-t border-border pt-2">
            <SessionActions row={row} />
          </div>
        </div>
      )}
    </li>
  );
}

/**
 * A live session's facts: folder (and worktree), where it runs, its process and
 * children, detached processes, and the session id. `wide`: the inspector's layout.
 */
export function SessionFacts({ row, wide = false }: { row: AgentRow; wide?: boolean }) {
  const { t } = useT();
  const d = row.display;
  return (
    <Facts wide={wide}>
      <Fact term={t("now.agents.term.folder")} mono title={d.folder ?? undefined}>
        {d.folder ?? t("now.agents.notRecorded")}
      </Fact>
      {d.worktree && <Fact title={d.worktree_detail ?? undefined}>{[d.worktree, d.worktree_detail].filter(Boolean).join(" · ")}</Fact>}
      {d.host && <Fact term={t("now.agents.term.where")}>{d.host.replace(/^in /, "")}</Fact>}
      <Fact term={t("now.agents.term.process")} mono>
        pid {row.live.pid}
        {row.live.footprint.children.length > 0 ? ` · ${row.live.footprint.children.join(", ")}` : ""}
      </Fact>
      {row.live.detached.length > 0 && (
        <Fact term={t("now.agents.term.detached")} mono>
          {row.live.detached.map((x) => `${x.name} ${x.pid}`).join(", ")}
        </Fact>
      )}
      {row.live.session_id && (
        <Fact term={t("now.agents.term.session")} mono>
          {row.live.session_id}
        </Fact>
      )}
    </Facts>
  );
}

/**
 * Go to terminal and End session (graceful first, force only after a second click when
 * Rust says something ignored SIGTERM), or where to end a session Yardmaster cannot.
 * `stacked`: the inspector's footer, End session full width under Go to terminal.
 */
export function SessionActions({
  row,
  stacked = false,
  onDone,
}: {
  row: AgentRow;
  stacked?: boolean;
  onDone?: (result: StopResult) => void;
}) {
  const { t, rich } = useT();
  const d = row.display;
  const processes = row.live.footprint.pids.length;
  return (
    <div className={stacked ? "flex flex-col gap-2" : "flex flex-wrap items-center justify-end gap-1.5"}>
      {d.can_focus && <FocusButton rowKey={row.key} waiting={d.status === "waiting"} block={stacked} />}
      {d.can_end ? (
        <StopFlow
          label={t("now.agents.endSession")}
          block={stacked}
          confirm={rich("now.agents.confirmEnd", { title: d.title, agent: d.agent, count: processes }, { b: (s) => <span className="font-medium text-foreground">{s}</span> })}
          run={(force) => endAgentSession(row.key, force)}
          read={readStopSummary}
          {...(onDone ? { onDone } : {})}
        />
      ) : (
        <p className="text-meta text-muted-foreground">{t("now.agents.runsInDesktop")}</p>
      )}
    </div>
  );
}

type FocusState = { phase: "idle" } | { phase: "working" } | { phase: "done"; text: string } | { phase: "failed"; message: string };

/** "Go to terminal": the confirmation fades back to the button after a few seconds. */
function FocusButton({ rowKey, waiting, block = false }: { rowKey: string; waiting: boolean; block?: boolean }) {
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
      busy={state.phase === "working"}
      className={block ? "w-full" : ""}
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
          <LeftoversStopAll agents={agents} />
        </div>
      )}
    </section>
  );
}

/** What an ended session left running: agent tile, command and state, agent · project · meta, ports. */
export function LeftoverItem({ row, open, onToggle, selected = false, inspect = false, id }: ItemProps<LeftoverRow>) {
  const d = row.display;
  const meta = [d.agent, d.project, d.meta].filter(Boolean).join(" · ");
  const shown = open && !inspect;
  return (
    <li data-sel={id} className={`rounded-md transition-[background-color,box-shadow] duration-150 ${itemSurface(shown, selected)}`}>
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={inspect ? undefined : open}
        aria-pressed={inspect ? selected : undefined}
        title={d.folder ?? undefined}
        className={`flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left transition-colors duration-150 ${selected ? "" : "hover:bg-muted"}`}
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
      {shown && (
        <div className="rise px-2.5 pt-0.5 pb-2.5 pl-[44px]">
          <LeftoverFacts row={row} />
          {row.display.stoppable && (
            <div className="mt-2 border-t border-border pt-2">
              <LeftoverStop row={row} />
            </div>
          )}
        </div>
      )}
    </li>
  );
}

/** A leftover's explanation, folder, and process tree. */
export function LeftoverFacts({ row, wide = false }: { row: LeftoverRow; wide?: boolean }) {
  const { t } = useT();
  const d = row.display;
  return (
    <div className="flex flex-col gap-1.5">
      <p className="text-meta leading-snug text-soft-foreground [text-wrap:pretty]">{d.explain}</p>
      <Facts wide={wide}>
        <Fact term={t("now.agents.term.folder")} mono title={d.folder ?? undefined}>
          {d.folder ?? t("now.agents.notRecorded")}
        </Fact>
        <Fact term={t("now.agents.term.process")} mono>
          {row.leftover.footprint.pids.length > 1
            ? t("now.agents.pidBelow", { pid: row.leftover.process.pid, n: row.leftover.footprint.pids.length - 1 })
            : `pid ${row.leftover.process.pid}`}
        </Fact>
      </Facts>
    </div>
  );
}

/** Stop for one leftover (and its children), graceful first. Only for `stoppable` rows. */
export function LeftoverStop({
  row,
  stacked = false,
  onDone,
}: {
  row: LeftoverRow;
  stacked?: boolean;
  onDone?: (result: StopResult) => void;
}) {
  const { t, rich } = useT();
  return (
    <StopFlow
      label={t("now.agents.stop")}
      block={stacked}
      confirm={rich(
        row.leftover.footprint.pids.length > 1 ? "now.agents.confirmStopLeftoverTree" : "now.agents.confirmStopLeftover",
        { name: row.leftover.process.name },
        { m: (s) => <span className="font-mono text-foreground">{s}</span> },
      )}
      run={(force) => stopLeftovers([row.key], force)}
      read={readStopSummary}
      {...(onDone ? { onDone } : {})}
    />
  );
}

/** Stop every leftover whose session ended (Rust picks them; unclear and protected ones stay). */
export function LeftoversStopAll({ agents, onDone }: { agents: AgentsPayload; onDone?: (result: StopResult) => void }) {
  const { t } = useT();
  return (
    <StopFlow
      label={t("now.agents.stopAll", { n: agents.sweepable })}
      size="sm"
      confirm={t("now.agents.confirmStopAll", { n: agents.sweepable })}
      run={(force) => stopLeftovers(null, force)}
      read={readStopSummary}
      {...(onDone ? { onDone } : {})}
    />
  );
}

/** A live session's state: waiting (a badge), working (a pulsing dot), or idle since when. */
export function Status({ row }: { row: AgentRow }) {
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
