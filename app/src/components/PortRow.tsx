import { useEffect, useRef, useState } from "react";
import { t, useT } from "../i18n";
import { canStop, rowActions } from "../lib/actions";
import { setLabel, stopPort, togglePin } from "../lib/ipc";
import type { AppSettings, KillReport, Opener, PortRow, RefuseReason } from "../types";
import type { MenuEntry } from "./ContextMenu";
import { Icon, RuntimeTile } from "./icons";
import { Badge, Button, Hairline, SectionLabel } from "./ui";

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
}

const categoryDot: Record<PortRow["entry"]["classification"]["category"], string> = {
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
    <li data-row={`${key.pid}:${key.port}:${key.protocol}`} className="group/row">
      {header && <SectionLabel>{header}</SectionLabel>}
      <div
        className={`relative rounded-md transition-colors duration-150 ${
          expanded ? "bg-accent" : selected ? "bg-primary/8" : "hover:bg-muted"
        }`}
        onContextMenu={(ev) => {
          ev.preventDefault();
          onSelect();
          onContextMenu(ev.clientX, ev.clientY);
        }}
      >
        {(selected || expanded) && (
          <span className="absolute top-2 bottom-2 left-0 w-0.5 rounded-full bg-primary" aria-hidden />
        )}
        <div onMouseEnter={onSelect} className="flex w-full items-center gap-2.5 px-2.5 py-[7px]">
          <button
            type="button"
            onClick={onToggle}
            aria-expanded={expanded}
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
        {expanded && <Detail row={row} openers={openers} settings={settings} onFlash={onFlash} />}
      </div>
    </li>
  );
}

type StopState =
  | { phase: "idle" }
  | { phase: "confirm" }
  | { phase: "working"; force: boolean }
  | { phase: "done"; report: KillReport }
  | { phase: "failed"; message: string };

function Detail({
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
  const { t } = useT();
  const { display: d, entry: e, key } = row;
  const [stop, setStop] = useState<StopState>({ phase: "idle" });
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

  const runStop = async (force: boolean) => {
    setStop({ phase: "working", force });
    try {
      const report = await stopPort(key, force);
      setStop({ phase: "done", report });
    } catch (err) {
      setStop({ phase: "failed", message: String(err) });
    }
  };

  const menu = rowActions(row, openers, settings, onFlash).filter((a): a is MenuEntry => a !== "separator");
  const by = (id: string) => menu.find((a) => a.id === id);
  const primary = [by("open"), by("copy-url"), by("copy-lan"), by("copy-port")].filter(
    (a): a is MenuEntry => a !== undefined,
  );
  const folder = [by("reveal"), ...openers.map((o) => by(`open-${o.id}`))].filter(
    (a): a is MenuEntry => a !== undefined,
  );
  const explain = [by("explain-copy"), by("explain-ask"), by("explain-search")].filter(
    (a): a is MenuEntry => a !== undefined,
  );
  const short: Record<string, string> = {
    open: t("ports.detail.open"),
    "copy-url": t("ports.detail.url"),
    "copy-lan": t("ports.detail.lanUrl"),
    "copy-port": t("ports.detail.port"),
    reveal: revealLabel(),
    "explain-copy": t("ports.detail.copyPrompt"),
    "explain-search": t("ports.detail.search"),
  };
  const cmd = e.cmdline.join(" ");

  return (
    <div className="rise px-2.5 pt-1 pb-2.5">
      <Hairline />
      <dl className="grid grid-cols-[64px_1fr] gap-x-3 gap-y-[5px] py-2 text-meta">
        <Dt>{t("ports.detail.label")}</Dt>
        <dd>
          {editing ? (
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
              className="-mx-1 inline-flex items-center gap-1 rounded-xs px-1 text-left text-foreground hover:bg-muted"
              title={t("ports.detail.rename")}
            >
              {d.label ?? <span className="text-muted-foreground">{t("ports.detail.addLabel")}</span>}
              <span className="text-muted-foreground">
                <Icon.Tag />
              </span>
            </button>
          )}
        </dd>

        <Dt>{t("ports.detail.process")}</Dt>
        <Dd mono>
          {e.process_name} · pid {key.pid}
          {e.parent_pid !== null ? ` · ppid ${e.parent_pid}` : ""}
          {e.cpu_percent > 0.5 ? ` · ${t("ports.detail.cpu", { pct: e.cpu_percent.toFixed(0) })}` : ""}
        </Dd>
        {cmd && (
          <>
            <Dt>{t("ports.detail.command")}</Dt>
            <Dd mono title={cmd}>
              {cmd}
            </Dd>
          </>
        )}
        {e.cwd && (
          <>
            <Dt>{t("ports.detail.folder")}</Dt>
            <Dd mono title={e.cwd} strike={!e.cwd_exists}>
              {e.cwd}
            </Dd>
          </>
        )}
        <Dt>{t("ports.detail.boundTo")}</Dt>
        <Dd mono>
          {e.bind_addrs.join(", ")} · {key.protocol}
          {d.lan_url ? ` · ${d.lan_url.replace(/^https?:\/\//, "")}` : ""}
        </Dd>
        {e.agent && (
          <>
            <Dt>{t("ports.detail.agent")}</Dt>
            <Dd>
              {d.agent}
              {e.agent.session_id ? ` #${e.agent.session_id}` : ""}
              {e.agent.session_alive === false ? ` · ${t("ports.detail.sessionEnded")}` : ""}
              {e.agent.confidence === "editor_terminal" ? ` · ${t("ports.detail.editorTerminal")}` : ""}
            </Dd>
          </>
        )}
      </dl>

      <div className="flex flex-wrap items-center gap-1">
        {primary.map((a, i) => (
          <Button key={a.id} size="sm" icon={a.icon} onClick={a.onSelect} title={i === 0 ? a.label : `${a.label}${a.shortcut ? ` (${a.shortcut})` : ""}`}>
            {short[a.id] ?? a.label}
          </Button>
        ))}
      </div>
      {folder.length > 0 && (
        <div className="mt-1 flex flex-wrap items-center gap-1">
          <span className="pr-1 text-ui text-muted-foreground">{t("ports.detail.folder")}</span>
          {folder.map((a) => (
            <Button key={a.id} size="sm" icon={a.icon} onClick={a.onSelect} title={a.label}>
              {short[a.id] ?? a.short ?? a.label}
            </Button>
          ))}
        </div>
      )}
      <div className="mt-1 flex flex-wrap items-center gap-1">
        <span className="pr-1 text-ui text-muted-foreground">{t("ports.detail.explain")}</span>
        {explain.map((a) => (
          <Button key={a.id} size="sm" icon={a.icon} onClick={a.onSelect} title={a.label}>
            {short[a.id] ?? a.label}
          </Button>
        ))}
      </div>

      <div className="mt-2 flex items-center gap-3 border-t border-border pt-2">
        <p className="flex-1 text-meta leading-snug text-soft-foreground [text-wrap:pretty]">{d.safety}</p>
        {stop.phase === "idle" &&
          (canStop(row) ? (
            <Button variant="destructive" icon={<Icon.Stop />} onClick={() => setStop({ phase: "confirm" })}>
              {t("ports.detail.stop")}
            </Button>
          ) : (
            <span className="shrink-0 text-fine text-muted-foreground">{t("ports.detail.protected")}</span>
          ))}
      </div>

      {stop.phase !== "idle" && (
        <div className="rise mt-2 flex flex-wrap items-center justify-end gap-1.5 rounded-sm bg-muted px-2 py-1.5 text-meta">
          <StopControls state={stop} row={row} onCancel={() => setStop({ phase: "idle" })} onRun={runStop} />
        </div>
      )}
    </div>
  );
}

/** Platform name for the file manager. */
function revealLabel(): string {
  const ua = navigator.userAgent;
  if (/Mac/.test(ua)) return t("ports.detail.fileManager.mac");
  if (/Windows/.test(ua)) return t("ports.detail.fileManager.windows");
  return t("ports.detail.fileManager.other");
}

function Dt({ children }: { children: React.ReactNode }) {
  return <dt className="pt-px text-ui text-muted-foreground">{children}</dt>;
}

function Dd({
  children,
  mono = false,
  strike = false,
  title,
}: {
  children: React.ReactNode;
  mono?: boolean;
  strike?: boolean;
  title?: string;
}) {
  return (
    <dd
      title={title}
      className={`truncate text-soft-foreground ${mono ? "tnum font-mono text-fine" : ""} ${strike ? "line-through" : ""}`}
    >
      {children}
    </dd>
  );
}

function StopControls({
  state,
  row,
  onCancel,
  onRun,
}: {
  state: StopState;
  row: PortRow;
  onCancel: () => void;
  onRun: (force: boolean) => void;
}) {
  const { t, rich } = useT();
  switch (state.phase) {
    case "idle":
      return null;
    case "confirm":
      return (
        <>
          <span className="mr-auto text-soft-foreground">
            {rich(
              "ports.detail.confirmStop",
              { name: row.entry.process_name, port: row.key.port },
              {
                b: (s) => <span className="font-medium text-foreground">{s}</span>,
                p: (s) => <span className="tnum font-mono">{s}</span>,
              },
            )}
          </span>
          <Button onClick={onCancel}>{t("ports.detail.cancel")}</Button>
          <Button variant="destructive" icon={<Icon.Stop />} onClick={() => onRun(false)} autoFocus>
            {t("ports.detail.stop")}
          </Button>
        </>
      );
    case "working":
      return <span className="text-soft-foreground">{state.force ? t("ports.detail.forcing") : t("ports.detail.stopping")}</span>;
    case "done":
      return <Outcome report={state.report} onForce={() => onRun(true)} onDismiss={onCancel} />;
    case "failed":
      return (
        <>
          <span className="mr-auto text-destructive-ink">{state.message}</span>
          <Button onClick={onCancel}>{t("ports.detail.ok")}</Button>
        </>
      );
  }
}

function Outcome({
  report,
  onForce,
  onDismiss,
}: {
  report: KillReport;
  onForce: () => void;
  onDismiss: () => void;
}) {
  const { t } = useT();
  const o = report.outcome;
  switch (o.state) {
    case "terminated":
    case "forced":
    case "already_gone": {
      const verb =
        o.state === "forced"
          ? t("ports.outcome.forced", { ms: report.elapsed_ms })
          : o.state === "terminated"
            ? t("ports.outcome.stopped", { ms: report.elapsed_ms })
            : t("ports.outcome.alreadyGone", { ms: report.elapsed_ms });
      return (
        <span className="inline-flex items-center gap-1 text-success-ink">
          <Icon.Check />
          {verb}
          {report.supervisor_hint ? ` · ${report.supervisor_hint}` : ""}
        </span>
      );
    }
    case "still_running":
      return (
        <>
          <span className="mr-auto text-primary-ink">{t("ports.outcome.stillRunning")}</span>
          <Button onClick={onDismiss}>{t("ports.outcome.leaveIt")}</Button>
          <Button variant="destructive" icon={<Icon.Bolt />} onClick={onForce}>
            {t("ports.outcome.forceStop")}
          </Button>
        </>
      );
    case "refused":
      return (
        <>
          <span className="mr-auto text-primary-ink">{t("ports.outcome.refused", { reason: describeRefusal(o.reason) })}</span>
          <Button onClick={onDismiss}>{t("ports.detail.ok")}</Button>
        </>
      );
    case "permission_denied":
      return (
        <>
          <span className="mr-auto text-destructive-ink">{t("ports.outcome.denied")}</span>
          <Button onClick={onDismiss}>{t("ports.detail.ok")}</Button>
        </>
      );
  }
}

function describeRefusal(r: RefuseReason): string {
  switch (r.kind) {
    case "protected":
      return t("ports.refusal.protected", { matched: r.matched });
    case "own_process":
      return t("ports.refusal.ownProcess");
    case "system_pid":
      return t("ports.refusal.systemPid");
    case "other_user":
      return t("ports.refusal.otherUser");
    case "identity_mismatch":
      return t("ports.refusal.identityMismatch", { actual: r.actual });
  }
}
