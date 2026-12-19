import { useEffect, useRef, useState } from "react";
import { t, useT } from "../i18n";
import { canStop, rowActions } from "../lib/actions";
import { setLabel, stopPort, togglePin } from "../lib/ipc";
import type { AppSettings, Opener, PortRow } from "../types";
import { Icon, RuntimeTile } from "./icons";
import { ActionGroups, entries, Fact, Facts, SafetyBox, type ActionGroup } from "./now/Facts";
import { SELECTED, SELECTED_RING } from "./now/select";
import { readKillReport, StopFlow, type StopResult } from "./now/StopFlow";
import { Badge, Hairline, SectionLabel } from "./ui";

interface Props {
  row: PortRow;
  /** Section header rendered above this row, if it starts a group. */
  header: string | null;
  selected: boolean;
  expanded: boolean;
  openers: Opener[];
  settings: AppSettings;
  onSelect: () => void;
  onToggle: () => void;
  onContextMenu: (x: number, y: number) => void;
  onFlash: (text: string) => void;
  /**
   * Now with the inspector on: a click selects (`onToggle` is not called), hovering does
   * not, and the detail never opens in place.
   */
  inspect?: boolean;
  /** `data-sel` for scrolling the selection into view. */
  id?: string;
}

export const categoryDot: Record<PortRow["entry"]["classification"]["category"], string> = {
  dev: "bg-success",
  database: "bg-chart-4",
  docker: "bg-info",
  editor: "bg-muted-foreground",
  system: "bg-muted-foreground/60",
  other: "bg-primary",
};

/** `2h 14m` style age from a Unix-seconds start time. */
export function formatUptime(startedAt: number | null, nowMs: number): string | null {
  if (!startedAt) return null;
  const s = Math.max(0, Math.floor(nowMs / 1000) - startedAt);
  if (s < 60) return t("ports.uptime.justNow");
  const m = Math.floor(s / 60);
  if (m < 60) return t("ports.uptime.m", { m });
  const h = Math.floor(m / 60);
  if (h < 24) return m % 60 ? t("ports.uptime.hm", { h, m: m % 60 }) : t("ports.uptime.h", { h });
  const d = Math.floor(h / 24);
  return h % 24 ? t("ports.uptime.dh", { d, h: h % 24 }) : t("ports.uptime.d", { d });
}

/** Badge text: `Claude Code` → `Claude`, `Gemini CLI` → `Gemini`; the meta line keeps the full name. */
export function shortAgent(label: string): string {
  return label.replace(/\s+(Code|CLI)$/i, "");
}

export function PortRowItem({
  row,
  header,
  selected,
  expanded,
  openers,
  settings,
  onSelect,
  onToggle,
  onContextMenu,
  onFlash,
  inspect = false,
  id,
}: Props) {
  const { t } = useT();
  const { display: d, entry: e, key } = row;
  const ghost = d.orphan !== null || d.user_hidden;
  const parts = [
    e.process_name !== d.title ? e.process_name : null,
    d.framework,
    d.branch ? `⎇ ${d.branch}` : null,
    d.worktree ? `wt ${d.worktree}` : null,
    formatUptime(e.started_at, Date.now()),
  ].filter(Boolean);
  const meta = (parts.length > 0 ? parts : [`pid ${key.pid}`]).join("  ·  ");

  return (
    <li data-row={`${key.pid}:${key.port}:${key.protocol}`} data-sel={id} className="group/row">
      {header && <SectionLabel>{header}</SectionLabel>}
      <div
        className={`relative rounded-md transition-[background-color,box-shadow] duration-150 ${
          expanded ? `bg-accent ${selected ? SELECTED_RING : ""}` : selected ? SELECTED : "hover:bg-muted"
        }`}
        onContextMenu={(ev) => {
          ev.preventDefault();
          onSelect();
          onContextMenu(ev.clientX, ev.clientY);
        }}
      >
        <div onMouseEnter={inspect ? undefined : onSelect} className="flex w-full items-center gap-2.5 px-2.5 py-[7px]">
          <button
            type="button"
            onClick={inspect ? onSelect : onToggle}
            aria-expanded={inspect ? undefined : expanded}
            aria-pressed={inspect ? selected : undefined}
            className="flex min-w-0 flex-1 items-center gap-2.5 text-left"
          >
            <RuntimeTile process={e.process_name} framework={d.framework} muted={ghost} />
            <span
              className={`tnum w-[50px] shrink-0 font-mono text-port font-strong tracking-[-0.02em] ${
                ghost ? "text-muted-foreground" : "text-foreground"
              }`}
            >
              {key.port}
            </span>
            <span className="min-w-0 flex-1">
              <span className="flex items-center gap-1.5">
                <span
                  className={`h-1.5 w-1.5 shrink-0 rounded-full ${categoryDot[e.classification.category]} ${
                    ghost ? "opacity-40" : ""
                  }`}
                  aria-hidden
                />
                <span
                  className={`min-w-[38%] truncate text-title font-medium tracking-[-0.01em] ${
                    ghost ? "text-soft-foreground" : "text-foreground"
                  }`}
                  title={d.title}
                >
                  {d.title}
                </span>
                {d.agent && (
                  <Badge
                    tone={d.agent_alive === false ? "outline" : "neutral"}
                    title={
                      d.agent_alive === false
                        ? t("ports.portRow.agentEnded", { agent: d.agent })
                        : t("ports.portRow.startedBy", { agent: d.agent })
                    }
                  >
                    {shortAgent(d.agent)}
                  </Badge>
                )}
                {e.scope === "network" && (
                  <Badge tone="primary" title={t("ports.portRow.lanTitle")}>
                    {t("ports.portRow.lan")}
                  </Badge>
                )}
              </span>
              <span className="mt-0.5 block truncate text-meta text-muted-foreground">
                {d.orphan ? (
                  <span className="inline-flex items-center gap-1 text-soft-foreground">
                    <Icon.Moon />
                    {d.orphan}
                    {parts.length > 0 ? `  ·  ${meta}` : ""}
                  </span>
                ) : (
                  meta
                )}
              </span>
            </span>
            <span className="tnum shrink-0 font-mono text-fine text-muted-foreground">{d.memory}</span>
          </button>
          <button
            type="button"
            title={d.pinned ? t("ports.portRow.unpin") : t("ports.portRow.pin")}
            aria-label={d.pinned ? t("ports.portRow.unpin") : t("ports.portRow.pin")}
            onClick={() => void togglePin(key).catch((err: unknown) => onFlash(String(err)))}
            className={`grid h-6 w-5 shrink-0 place-items-center transition-opacity duration-150 ${
              d.pinned
                ? "text-primary"
                : "text-muted-foreground opacity-0 group-hover/row:opacity-100 focus-visible:opacity-100 hover:text-primary"
            }`}
          >
            <Icon.Star filled={d.pinned} />
          </button>
        </div>
        {expanded && !inspect && <PortDetail row={row} openers={openers} settings={settings} onFlash={onFlash} />}
      </div>
    </li>
  );
}

/** Platform name for the file manager. */
export function revealLabel(): string {
  const ua = navigator.userAgent;
  if (/Mac/.test(ua)) return t("ports.detail.fileManager.mac");
  if (/Windows/.test(ua)) return t("ports.detail.fileManager.windows");
  return t("ports.detail.fileManager.other");
}

/**
 * The row's label: its text and a button that edits it in place (Enter saves, Escape
 * puts it back). An empty label clears it.
 */
export function PortLabel({ row, onFlash }: { row: PortRow; onFlash: (text: string) => void }) {
  const { t } = useT();
  const { display: d, entry: e, key } = row;
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(d.label ?? "");
  const labelInput = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (editing) labelInput.current?.select();
  }, [editing]);

  const commitLabel = () => {
    setEditing(false);
    const next = draft.trim();
    if (next === (d.label ?? "")) return;
    void setLabel(key, next === "" ? null : next).catch((err: unknown) => onFlash(String(err)));
  };

  return editing ? (
    <input
      ref={labelInput}
      type="text"
      value={draft}
      onChange={(ev) => setDraft(ev.target.value)}
      onBlur={commitLabel}
      onKeyDown={(ev) => {
        ev.stopPropagation();
        if (ev.key === "Enter") commitLabel();
        if (ev.key === "Escape") {
          setDraft(d.label ?? "");
          setEditing(false);
        }
      }}
      placeholder={d.project ?? e.process_name}
      spellCheck={false}
      className="h-6 w-full rounded-xs bg-muted px-1.5 text-meta text-foreground outline-none focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
    />
  ) : (
    <button
      type="button"
      onClick={() => {
        setDraft(d.label ?? "");
        setEditing(true);
      }}
      className="-mx-1 inline-flex max-w-full items-center gap-1 rounded-xs px-1 text-left text-foreground hover:bg-muted"
      title={t("ports.detail.rename")}
    >
      <span className="truncate">{d.label ?? <span className="text-muted-foreground">{t("ports.detail.addLabel")}</span>}</span>
      <span className="text-muted-foreground">
        <Icon.Tag />
      </span>
    </button>
  );
}

/** What kind of port this is, in words (the category dot's meaning, so colour is never alone). */
export function kindLabel(row: PortRow): string {
  return t(`now.kind.${row.entry.classification.category}`);
}

/**
 * A port's facts: label, kind, process, command, folder (struck through when gone),
 * where it is bound, and the agent that started it. `wide`: the inspector's layout.
 */
export function PortFacts({ row, onFlash, wide = false }: { row: PortRow; onFlash: (text: string) => void; wide?: boolean }) {
  const { t } = useT();
  const { display: d, entry: e, key } = row;
  const cmd = e.cmdline.join(" ");
  return (
    <Facts wide={wide}>
      <Fact term={t("ports.detail.label")}>
        <PortLabel row={row} onFlash={onFlash} />
      </Fact>
      {wide && (
        <Fact term={t("now.inspect.kind")}>
          <span className="inline-flex items-center gap-1.5">
            <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${categoryDot[e.classification.category]}`} aria-hidden />
            {kindLabel(row)}
          </span>
        </Fact>
      )}
      <Fact term={t("ports.detail.process")} mono>
        {e.process_name} · pid {key.pid}
        {e.parent_pid !== null ? ` · ppid ${e.parent_pid}` : ""}
        {e.cpu_percent > 0.5 ? ` · ${t("ports.detail.cpu", { pct: e.cpu_percent.toFixed(0) })}` : ""}
      </Fact>
      {cmd && (
        <Fact term={t("ports.detail.command")} mono wrap={wide} title={cmd}>
          {cmd}
        </Fact>
      )}
      {e.cwd && (
        <Fact term={t("ports.detail.folder")} mono strike={!e.cwd_exists} title={e.cwd}>
          {e.cwd}
        </Fact>
      )}
      <Fact term={t("ports.detail.boundTo")} mono>
        {e.bind_addrs.join(", ")} · {key.protocol}
        {d.lan_url ? ` · ${d.lan_url.replace(/^https?:\/\//, "")}` : ""}
      </Fact>
      {e.agent && (
        <Fact term={t("ports.detail.agent")}>
          {d.agent}
          {e.agent.session_id ? ` #${e.agent.session_id}` : ""}
          {e.agent.session_alive === false ? ` · ${t("ports.detail.sessionEnded")}` : ""}
          {e.agent.confidence === "editor_terminal" ? ` · ${t("ports.detail.editorTerminal")}` : ""}
        </Fact>
      )}
    </Facts>
  );
}

/**
 * The row's actions as groups (link, folder, explain), straight from `rowActions`, the
 * list the context menu shows. Pin and hide stay in the row and the menu.
 */
export function PortActions({
  row,
  openers,
  settings,
  onFlash,
  stacked = false,
}: {
  row: PortRow;
  openers: Opener[];
  settings: AppSettings;
  onFlash: (text: string) => void;
  stacked?: boolean;
}) {
  const { t } = useT();
  const menu = entries(rowActions(row, openers, settings, onFlash));
  const pick = (ids: string[]) => ids.flatMap((id) => menu.filter((a) => a.id === id));
  const link = pick(["open", "copy-url", "copy-lan", "copy-port"]);
  const groups: ActionGroup[] = [
    { id: "link", label: stacked ? (row.display.url ? t("now.inspect.group.open") : t("now.inspect.group.copy")) : undefined, items: link },
    { id: "folder", label: t("ports.detail.folder"), items: pick(["reveal", ...openers.map((o) => `open-${o.id}`)]) },
    { id: "explain", label: t("ports.detail.explain"), items: pick(["explain-copy", "explain-ask", "explain-search"]) },
  ];
  const short: Record<string, string> = {
    open: t("ports.detail.open"),
    "copy-url": t("ports.detail.url"),
    "copy-lan": t("ports.detail.lanUrl"),
    "copy-port": t("ports.detail.port"),
    reveal: revealLabel(),
    "explain-copy": t("ports.detail.copyPrompt"),
    "explain-search": t("ports.detail.search"),
  };
  return <ActionGroups groups={groups} short={short} stacked={stacked} />;
}

/**
 * The safety sentence and Stop: graceful first, Force stop only after SIGTERM did not
 * take and only on that second click; a protected row shows why instead of a button.
 * `stacked`: the inspector's footer.
 */
export function PortStop({
  row,
  stacked = false,
  onDone,
}: {
  row: PortRow;
  stacked?: boolean;
  onDone?: (result: StopResult) => void;
}) {
  const { t, rich } = useT();
  const stoppable = canStop(row);
  return (
    <SafetyBox
      stacked={stacked}
      protectedNote={!stoppable}
      action={
        stoppable ? (
          <StopFlow
            label={t("ports.detail.stop")}
            block={stacked}
            confirm={rich(
              "ports.detail.confirmStop",
              { name: row.entry.process_name, port: row.key.port },
              {
                b: (s) => <span className="font-medium text-foreground">{s}</span>,
                p: (s) => <span className="tnum font-mono">{s}</span>,
              },
            )}
            run={(force) => stopPort(row.key, force)}
            read={readKillReport}
            {...(onDone ? { onDone } : {})}
          />
        ) : (
          <span className="shrink-0 text-fine text-muted-foreground">{t("ports.detail.protected")}</span>
        )
      }
    >
      {row.display.safety}
    </SafetyBox>
  );
}

/** The detail that opens in place under a row (the popover, and Now with the inspector off). */
export function PortDetail({
  row,
  openers,
  settings,
  onFlash,
}: {
  row: PortRow;
  openers: Opener[];
  settings: AppSettings;
  onFlash: (t: string) => void;
}) {
  return (
    <div className="rise px-2.5 pt-1 pb-2.5">
      <Hairline />
      <div className="py-2">
        <PortFacts row={row} onFlash={onFlash} />
      </div>
      <PortActions row={row} openers={openers} settings={settings} onFlash={onFlash} />
      <div className="mt-2 border-t border-border pt-2">
        <PortStop row={row} />
      </div>
    </div>
  );
}
