import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { isShown } from "../../App";
import { useT } from "../../i18n";
import { refreshPopoverUsage } from "../../hooks/usePopoverUsage";
import type { usePorts } from "../../hooks/usePorts";
import { canStop, rowActions } from "../../lib/actions";
import { copyText, listOpeners, openInBrowser, rescan, stopAllDev, stopPort, toggleHidden, togglePin } from "../../lib/ipc";
import { keys } from "../../lib/keys";
import { rowId, type ConfigPayload, type NowUsage, type Opener, type PortRow, type SpacePayload } from "../../types";
import { ViewHeader } from "../../views/ViewHeader";
import { AgentItem, EndedSection, endedMatches, LeftoverItem, leftoverMatches, LeftoversStopAll, sessionMatches } from "../AgentsSection";
import { ContextMenu } from "../ContextMenu";
import { EmptyState } from "../EmptyState";
import { Icon } from "../icons";
import { NowCustomize } from "../NowCustomize";
import { PortRowItem } from "../PortRow";
import { Segmented } from "../Segmented";
import { Button, IconButton, Kbd, Notice, SectionLabel, SkeletonRows } from "../ui";
import { MasterDetail } from "./MasterDetail";
import { AgentsPane, DiskPane, EmptyPane, LeftoverPane, LimitPane, PortPane, PortsPane, SessionPane, TodayPane } from "./NowPanes";
import { NowSummary, type SummaryId } from "./NowSummary";
import type { StopResult } from "./StopFlow";

/** `kill 3000`, `open 5173`, `copy 8080`, `pin 3000`, `hide 5000` typed into the filter. */
const COMMAND = /^(kill|stop|open|copy|pin|hide)\s+(\d{1,5})$/i;

type Filter = "all" | "agents" | "ports" | "left";

/** Ids of the list's rows: `s:<session key>`, `l:<leftover key>`, `p:<rowId>`. */
const sid = (key: string) => `s:${key}`;
const lid = (key: string) => `l:${key}`;
const pid = (row: PortRow) => `p:${rowId(row.key)}`;

/** Ids in `now_tiles_hidden` that turn a part of the layout off (until AppSettings has fields for them). */
export const LAYOUT_OFF = { summary: "summary", rings: "rings", inspector: "inspector" } as const;

function portMatches(row: PortRow, query: string): boolean {
  if (!query) return true;
  const q = query.toLowerCase();
  const d = row.display;
  return [
    String(row.key.port),
    d.title,
    d.label ?? "",
    d.project ?? "",
    d.framework ?? "",
    d.branch ?? "",
    d.agent ?? "",
    row.entry.process_name,
    String(row.key.pid),
  ].some((s) => s.toLowerCase().includes(q));
}

function refreshView() {
  void rescan();
  refreshPopoverUsage();
}

/** Whether a key press lands on a control that handles Enter itself. */
function ownsEnter(target: EventTarget | null): boolean {
  const el = target as HTMLElement | null;
  if (!el) return false;
  if (el.tagName === "INPUT") return (el as HTMLInputElement).type !== "search";
  return ["BUTTON", "A", "TEXTAREA", "SELECT"].includes(el.tagName);
}

interface Menu {
  x: number;
  y: number;
  row: PortRow;
}

/**
 * The main window's Now: a summary card (four figures and each agent's closest limit),
 * one list of agent sessions, what they left behind, and listening ports (filtered All /
 * Agents / Ports / Left behind), and an inspector on the right with the selected item's
 * facts and actions, its Stop or End session in a footer that never scrolls away. Below
 * ~780 px the inspector is a drawer over the list. With the inspector off (Customize),
 * rows open in place as before.
 *
 * Every fact comes from the Rust snapshots; selection is by row key, so it survives
 * refreshes, and clears (no jump) when its row goes away.
 */
export function NowView({
  ports,
  config,
  usage,
  space,
  onOpen,
}: {
  ports: ReturnType<typeof usePorts>;
  config: ConfigPayload;
  usage: NowUsage | null;
  space: SpacePayload | null;
  onOpen: (tab: "usage" | "reclaim") => void;
}) {
  const { t, rich } = useT();
  const { rows, takenAtMs, error, ready, agents, limits } = ports;
  const settings = config.config.app;
  const off = settings.now_tiles_hidden;
  const figuresOn = !off.includes(LAYOUT_OFF.summary);
  const ringsOn = !off.includes(LAYOUT_OFF.rings);
  const inspector = !off.includes(LAYOUT_OFF.inspector);

  const [query, setQuery] = useState("");
  const [showAllOverride, setShowAllOverride] = useState<boolean | null>(null);
  const [filter, setFilter] = useState<Filter>("all");
  const [selected, setSelected] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [narrow, setNarrow] = useState(false);
  const [drawer, setDrawer] = useState(false);
  const [flash, setFlash] = useState<string | null>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  const [openers, setOpeners] = useState<Opener[]>([]);
  const [stopAll, setStopAll] = useState<"idle" | "confirm" | "working">("idle");
  const listRef = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);

  const showAll = showAllOverride ?? settings.show_hidden;
  const command = useMemo(() => query.match(COMMAND), [query]);

  const visiblePorts = useMemo(() => {
    if (command?.[2]) {
      const port = Number(command[2]);
      return rows.filter((r) => r.key.port === port);
    }
    return rows.filter((r) => (showAll || isShown(r)) && portMatches(r, query));
  }, [rows, showAll, query, command]);
  const shownPorts = useMemo(() => rows.filter(isShown), [rows]);
  const hiddenCount = rows.length - shownPorts.length;
  const stoppable = shownPorts.filter(canStop);
  const sessions = useMemo(() => (agents?.rows ?? []).filter((r) => sessionMatches(r, query)), [agents, query]);
  const leftovers = useMemo(() => (agents?.leftovers ?? []).filter((r) => leftoverMatches(r, query)), [agents, query]);
  const ended = (agents?.ended ?? []).filter((r) => endedMatches(r, query)).length;

  const showSessions = filter === "all" || filter === "agents";
  const showLeft = filter === "all" || filter === "left";
  const showPorts = filter === "all" || filter === "ports";

  /** Selectable rows in the order they are drawn: what ↑ and ↓ walk. */
  const order = useMemo(
    () => [
      ...(showSessions ? sessions.map((r) => sid(r.key)) : []),
      ...(showLeft ? leftovers.map((r) => lid(r.key)) : []),
      ...(showPorts ? visiblePorts.map(pid) : []),
    ],
    [showSessions, showLeft, showPorts, sessions, leftovers, visiblePorts],
  );

  const session = selected?.startsWith("s:") ? sessions.find((r) => sid(r.key) === selected) : undefined;
  const leftover = selected?.startsWith("l:") ? leftovers.find((r) => lid(r.key) === selected) : undefined;
  const port = selected?.startsWith("p:") ? visiblePorts.find((r) => pid(r) === selected) : undefined;

  useEffect(() => {
    listOpeners()
      .then(setOpeners)
      .catch(() => setOpeners([]));
  }, []);

  // A selected row that is no longer listed (stopped, ended, filtered out) leaves the
  // inspector empty; nothing else gets selected in its place.
  useEffect(() => {
    if (selected && /^[slp]:/.test(selected) && !order.includes(selected)) setSelected(null);
    if (expanded && !order.includes(expanded)) setExpanded(null);
  }, [order, selected, expanded]);

  useEffect(() => {
    if (!selected) setDrawer(false);
    else listRef.current?.querySelector(`[data-sel="${CSS.escape(selected)}"]`)?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  useEffect(() => {
    if (!flash) return;
    const timer = setTimeout(() => setFlash(null), 2200);
    return () => clearTimeout(timer);
  }, [flash]);

  /** A click on a list row or a summary cell. */
  const choose = useCallback(
    (id: string) => {
      setSelected(id);
      if (inspector) setDrawer(true);
      else if (!id.startsWith("k:") && !id.startsWith("r:")) setExpanded((x) => (x === id ? null : id));
    },
    [inspector],
  );

  /** A summary cell: the inspector shows it; without one, the cell goes where its figure lives. */
  const chooseSummary = (id: SummaryId) => {
    if (inspector) {
      choose(id);
      return;
    }
    if (id === "k:agents") setFilter("agents");
    else if (id === "k:ports") setFilter("ports");
    else if (id === "k:disk") onOpen("reclaim");
    else onOpen("usage");
  };

  const onDone = useCallback((r: StopResult) => {
    if (r.tone === "success") setFlash(r.message);
  }, []);

  const move = useCallback(
    (delta: number) => {
      if (order.length === 0) return;
      const idx = selected ? order.indexOf(selected) : -1;
      const next = idx === -1 ? (delta > 0 ? 0 : order.length - 1) : (idx + delta + order.length) % order.length;
      const id = order[next];
      if (id) setSelected(id);
    },
    [order, selected],
  );

  const runCommand = useCallback(
    (verb: string, portNumber: number) => {
      const target = rows.find((r) => r.key.port === portNumber);
      if (!target) {
        setFlash(t("shell.flash.nothingOn", { port: portNumber }));
        return;
      }
      const v = verb.toLowerCase();
      if (v === "kill" || v === "stop") {
        if (!canStop(target)) {
          setFlash(t("shell.flash.protected", { name: target.entry.process_name }));
        } else {
          stopPort(target.key, false)
            .then((r) =>
              setFlash(t("shell.flash.outcome", { name: target.entry.process_name, state: t(`shell.state.${r.outcome.state}`) })),
            )
            .catch((e: unknown) => setFlash(String(e)));
        }
      } else if (v === "open" && target.display.url) {
        void openInBrowser(target.display.url).catch((e: unknown) => setFlash(String(e)));
      } else if (v === "copy") {
        void copyText(String(portNumber))
          .then(() => setFlash(t("shell.flash.copied", { value: portNumber })))
          .catch((e: unknown) => setFlash(String(e)));
      } else if (v === "pin") {
        void togglePin(target.key).catch((e: unknown) => setFlash(String(e)));
      } else if (v === "hide") {
        void toggleHidden(target.key).catch((e: unknown) => setFlash(String(e)));
      }
      setQuery("");
    },
    [rows, t],
  );

  const runStopAll = useCallback(() => {
    setStopAll("working");
    stopAllDev(false)
      .then((reports) => {
        const ok = reports.filter((r) => ["terminated", "forced", "already_gone"].includes(r.outcome.state)).length;
        setFlash(t("shell.flash.stoppedOf", { ok, total: reports.length }));
      })
      .catch((e: unknown) => setFlash(String(e)))
      .finally(() => setStopAll("idle"));
  }, [t]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (menu || e.defaultPrevented) return; // menus and option switches own their keys
      const mod = e.metaKey || e.ctrlKey;
      const inField = (e.target as HTMLElement | null)?.tagName === "INPUT";

      if (e.key === "Escape") {
        e.preventDefault();
        if (stopAll === "confirm") setStopAll("idle");
        else if (inspector && narrow && drawer) setDrawer(false);
        else if (expanded) setExpanded(null);
        else if (query) setQuery("");
        else if (selected) setSelected(null);
        return;
      }
      if (mod && e.key.toLowerCase() === "r") {
        e.preventDefault();
        refreshView();
        return;
      }
      if (mod && e.key.toLowerCase() === "f") {
        e.preventDefault();
        search.current?.focus();
        return;
      }
      if (mod && e.shiftKey && e.key.toLowerCase() === "k" && stoppable.length > 0) {
        e.preventDefault();
        setStopAll("confirm");
        return;
      }
      if (e.key === "Enter" && command?.[1] && command[2]) {
        e.preventDefault();
        runCommand(command[1], Number(command[2]));
        return;
      }
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        if (inField && !(e.target as HTMLInputElement).type.includes("search")) return;
        e.preventDefault();
        move(e.key === "ArrowDown" ? 1 : -1);
      } else if (e.key === "Enter" && selected && /^[slp]:/.test(selected) && !ownsEnter(e.target) && !(inField && query && !command)) {
        e.preventDefault();
        if (inspector) setDrawer(true);
        else setExpanded((x) => (x === selected ? null : selected));
      } else if (mod && e.key.toLowerCase() === "o" && port?.display.url) {
        e.preventDefault();
        void openInBrowser(port.display.url).catch((err: unknown) => setFlash(String(err)));
      } else if (mod && e.shiftKey && e.key.toLowerCase() === "c" && port) {
        e.preventDefault();
        void copyText(String(port.key.port))
          .then(() => setFlash(t("shell.flash.copied", { value: port.key.port })))
          .catch((err: unknown) => setFlash(String(err)));
      } else if (mod && e.key.toLowerCase() === "p" && port) {
        e.preventDefault();
        void togglePin(port.key).catch((err: unknown) => setFlash(String(err)));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [menu, stopAll, inspector, narrow, drawer, expanded, query, selected, stoppable.length, command, runCommand, move, port, t]);

  const live = agents?.rows.length ?? 0;
  const waiting = agents?.waiting ?? 0;
  const subtitle = !ready
    ? t("now.view.reading")
    : live === 0 && shownPorts.length === 0
      ? t("now.view.nothing")
      : [
          waiting > 0 ? t("now.agents.waiting", { n: waiting }) : null,
          t("now.view.agents", { count: live }),
          t("shell.footer.listening", { count: shownPorts.length }),
        ]
          .filter(Boolean)
          .join(" · ");

  const count = (n: number) => <span className="tnum ml-1 font-mono text-fine text-muted-foreground">{n}</span>;
  const pinnedCount = visiblePorts.filter((r) => r.display.pinned).length;
  const nothing = ready && agents !== null && sessions.length === 0 && leftovers.length === 0 && visiblePorts.length === 0 && ended === 0;

  const list = (
    <section className="card flex min-h-0 flex-1 flex-col overflow-hidden p-0" aria-label={t("now.view.list.label")}>
      <div className="flex shrink-0 items-center gap-2 px-2.5 pt-2.5 pb-1">
        <Segmented<Filter>
          size="sm"
          label={t("now.view.filter.label")}
          value={filter}
          onChange={setFilter}
          options={[
            { value: "all", label: <>{t("now.view.filter.all")}{count(sessions.length + leftovers.length + visiblePorts.length)}</> },
            { value: "agents", label: <>{t("now.view.filter.agents")}{count(sessions.length)}</> },
            { value: "ports", label: <>{t("now.view.filter.ports")}{count(visiblePorts.length)}</> },
            { value: "left", label: <>{t("now.view.filter.left")}{count(leftovers.length)}</> },
          ]}
        />
      </div>
      <div ref={listRef} className="scroll min-h-0 flex-1 overflow-y-auto px-1.5 pb-2">
        {nothing && filter === "all" && !query ? (
          <EmptyState title={t("now.view.empty.title")} hint={t("now.view.empty.hint")} />
        ) : (
          <>
            {showSessions &&
              (!agents ? (
                <SkeletonRows count={2} />
              ) : sessions.length > 0 ? (
                <section aria-label={t("now.tile.sessions")}>
                  <SectionLabel
                    trailing={waiting > 0 ? <span className="tnum text-fine text-primary-ink">{t("now.agents.waiting", { n: waiting })}</span> : undefined}
                  >
                    {t("now.agents.heading")}
                  </SectionLabel>
                  <ul className="flex flex-col gap-px">
                    {sessions.map((r) => {
                      const id = sid(r.key);
                      return (
                        <AgentItem
                          key={r.key}
                          id={id}
                          row={r}
                          inspect={inspector}
                          selected={selected === id}
                          open={expanded === id}
                          onToggle={() => choose(id)}
                        />
                      );
                    })}
                  </ul>
                </section>
              ) : filter === "agents" && ended === 0 ? (
                <p className="px-2.5 pt-3 text-meta text-muted-foreground">{query ? t("now.view.list.noMatch") : t("now.view.list.noAgents")}</p>
              ) : null)}
            {showLeft && agents && leftovers.length > 0 && (
              <section aria-label={t("now.agents.leftoverAria")}>
                <SectionLabel trailing={<span className="tnum text-fine text-muted-foreground">{agents.leftover_summary}</span>}>
                  {t("now.agents.leftoverHeading")}
                </SectionLabel>
                <ul className="flex flex-col gap-px">
                  {leftovers.map((r) => {
                    const id = lid(r.key);
                    return (
                      <LeftoverItem
                        key={r.key}
                        id={id}
                        row={r}
                        inspect={inspector}
                        selected={selected === id}
                        open={expanded === id}
                        onToggle={() => choose(id)}
                      />
                    );
                  })}
                </ul>
                {agents.sweepable > 1 && (
                  <div className="flex justify-end px-1 pt-1">
                    <LeftoversStopAll agents={agents} onDone={onDone} />
                  </div>
                )}
              </section>
            )}
            {filter === "left" && leftovers.length === 0 && (
              <p className="px-2.5 pt-3 text-meta text-muted-foreground">{query ? t("now.view.list.noMatch") : t("now.view.list.noLeft")}</p>
            )}
            {showPorts && (
              <section aria-label={t("now.view.list.ports")}>
                <SectionLabel
                  trailing={pinnedCount > 0 ? <span className="tnum text-fine text-muted-foreground">{t("now.view.list.pinned", { n: pinnedCount })}</span> : undefined}
                >
                  {t("now.view.list.ports")}
                </SectionLabel>
                {!ready ? (
                  <SkeletonRows />
                ) : visiblePorts.length === 0 ? (
                  <p className="px-2.5 pt-1 pb-2 text-meta text-muted-foreground [text-wrap:pretty]">
                    {query
                      ? t("now.view.list.noMatch")
                      : hiddenCount > 0 && !showAll
                        ? t("shell.ports.nothingListening", { hint: t("shell.ports.hintHidden", { count: hiddenCount }) })
                        : t("now.view.list.noPorts")}
                  </p>
                ) : (
                  <ul className="flex flex-col gap-px">
                    {visiblePorts.map((row) => {
                      const id = pid(row);
                      return (
                        <PortRowItem
                          key={id}
                          id={id}
                          row={row}
                          header={null}
                          inspect={inspector}
                          selected={selected === id}
                          expanded={expanded === id}
                          openers={openers}
                          settings={settings}
                          onSelect={() => (inspector ? choose(id) : setSelected(id))}
                          onToggle={() => choose(id)}
                          onContextMenu={(x, y) => setMenu({ x, y, row })}
                          onFlash={setFlash}
                        />
                      );
                    })}
                  </ul>
                )}
              </section>
            )}
            {showSessions && <EndedSection agents={agents} query={query} />}
          </>
        )}
      </div>
    </section>
  );

  const pane = (() => {
    if (session) return <SessionPane key={selected} row={session} onDone={onDone} />;
    if (leftover) return <LeftoverPane key={selected} row={leftover} onDone={onDone} />;
    if (port) return <PortPane key={selected} row={port} openers={openers} settings={settings} onFlash={setFlash} onDone={onDone} />;
    if (selected === "k:agents") return <AgentsPane agents={agents} />;
    if (selected === "k:ports") return <PortsPane shown={shownPorts} hidden={hiddenCount} />;
    if (selected === "k:today") return <TodayPane usage={usage} limits={limits} agents={agents} settings={settings} onOpenUsage={() => onOpen("usage")} />;
    if (selected === "k:disk") return <DiskPane space={space} onOpenReclaim={() => onOpen("reclaim")} />;
    if (selected?.startsWith("r:"))
      return (
        <LimitPane
          key={selected}
          id={selected.slice(2)}
          usage={usage}
          limits={limits}
          agents={agents}
          settings={settings}
          onOpenUsage={() => onOpen("usage")}
        />
      );
    return <EmptyPane />;
  })();

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <ViewHeader title={t("shell.nav.now")} subtitle={subtitle}>
        <label className="group relative block w-[220px]">
          <span className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-muted-foreground transition-colors group-focus-within:text-soft-foreground">
            <Icon.Search />
          </span>
          <input
            ref={search}
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("shell.header.placeholder")}
            aria-label={t("shell.header.placeholder")}
            autoFocus
            spellCheck={false}
            autoCorrect="off"
            autoCapitalize="off"
            className="h-8 w-full rounded-sm bg-muted pr-9 pl-8 text-body text-foreground outline-none transition-[background-color,box-shadow] duration-150 placeholder:text-muted-foreground focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
          />
          <span className="pointer-events-none absolute top-1/2 right-2 -translate-y-1/2 opacity-70 transition-opacity group-focus-within:opacity-0">
            <Kbd>{keys("⌘F")}</Kbd>
          </span>
        </label>
        <IconButton
          label={showAll ? t("shell.header.hideSystem") : t("shell.header.showHidden", { count: hiddenCount })}
          active={showAll}
          onClick={() => setShowAllOverride(!showAll)}
        >
          <Icon.Eye off={!showAll} />
        </IconButton>
        <NowCustomize settings={settings} />
        <IconButton label={t("shell.header.rescan")} onClick={refreshView}>
          <Icon.Refresh />
        </IconButton>
      </ViewHeader>

      {(error || config.error || command) && (
        <div className="flex flex-col gap-1.5 px-[var(--view-pad)] pb-2">
          {error && <Notice tone="destructive" className="rise">{error}</Notice>}
          {config.error && <Notice tone="warning" className="rise">{t("shell.notice.configNotSaved", { error: config.error })}</Notice>}
          {command && (
            <Notice tone="primary" className="rise" icon={<span className="tnum font-mono">↩</span>}>
              {rich("shell.notice.command", { verb: command[1]?.toLowerCase() ?? "", port: <span className="tnum font-mono">{command[2]}</span> })}
            </Notice>
          )}
        </div>
      )}

      <main className="scroll flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-[var(--view-pad)] pt-1 pb-3">
        {(figuresOn || ringsOn) && (
          <NowSummary
            agents={agents}
            ports={shownPorts}
            usage={usage}
            space={space}
            limits={limits}
            settings={settings}
            selected={inspector ? selected : null}
            onSelect={chooseSummary}
            onOpenUsage={() => onOpen("usage")}
            figures={figuresOn}
            rings={ringsOn}
          />
        )}
        <div className="flex min-h-[320px] flex-1 flex-col">
          {inspector ? (
            <MasterDetail
              master={list}
              detail={pane}
              label={t("now.inspect.label")}
              open={drawer}
              onClose={() => setDrawer(false)}
              closeLabel={t("now.inspect.close")}
              onNarrow={setNarrow}
            />
          ) : (
            list
          )}
        </div>
      </main>

      <footer className="flex h-10 shrink-0 items-center gap-2 bg-muted/55 px-[var(--view-pad)] text-fine text-muted-foreground">
        {stopAll === "idle" ? (
          <>
            <span className="tnum">
              {t("shell.footer.listening", { count: rows.length })}
              {hiddenCount > 0 && !showAll ? ` · ${t("shell.footer.hidden", { count: hiddenCount })}` : ""}
            </span>
            <span aria-hidden>·</span>
            {flash ? (
              <span className="rise min-w-0 truncate text-primary-ink" role="status">
                {flash}
              </span>
            ) : (
              <UpdatedAgo at={takenAtMs} />
            )}
            <div className="flex-1" />
            {stoppable.length > 1 && (
              <Button size="sm" variant="ghost" title={keys(t("shell.footer.stopAllTitle"))} onClick={() => setStopAll("confirm")}>
                {t("shell.footer.stopAll")}
              </Button>
            )}
          </>
        ) : (
          <div className="rise flex w-full items-center gap-2">
            <span className="flex-1 truncate text-soft-foreground" title={t("shell.footer.protectedNote")}>
              {stopAll === "working" ? t("shell.footer.stopping") : t("shell.footer.stopConfirm", { count: stoppable.length })}
            </span>
            {stopAll === "confirm" && (
              <>
                <Button size="sm" onClick={() => setStopAll("idle")}>
                  {t("common.cancel")}
                </Button>
                <Button size="sm" variant="destructive-solid" icon={<Icon.Stop />} onClick={runStopAll} autoFocus>
                  {t("shell.footer.stopAll")}
                </Button>
              </>
            )}
          </div>
        )}
      </footer>

      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          onClose={() => setMenu(null)}
          items={[
            ...rowActions(menu.row, openers, settings, setFlash),
            "separator",
            {
              id: "stop",
              label: canStop(menu.row) ? t("shell.menu.stop") : t("shell.menu.protected"),
              icon: <Icon.Stop />,
              danger: true,
              disabled: !canStop(menu.row),
              onSelect: () => {
                const id = pid(menu.row);
                setSelected(id);
                if (inspector) setDrawer(true);
                else setExpanded(id);
              },
            },
          ]}
        />
      )}
    </div>
  );
}

function UpdatedAgo({ at }: { at: number }) {
  const { t } = useT();
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  if (!at) return <span />;
  const s = Math.max(0, Math.round((now - at) / 1000));
  return (
    <span className="tnum inline-flex items-center gap-1">
      <span className="h-1.5 w-1.5 rounded-full bg-success/80" aria-hidden />
      {s < 2 ? t("common.live") : t("common.ago.seconds", { count: s })}
    </span>
  );
}
