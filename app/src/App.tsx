import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { AgentsSection, agentsMatching, EndedSection, endedMatching } from "./components/AgentsSection";
import { ContextMenu } from "./components/ContextMenu";
import { DiskTab } from "./components/DiskTab";
import { EmptyState } from "./components/EmptyState";
import { CommandPalette } from "./components/CommandPalette";
import { Header } from "./components/Header";
import { LimitsPanel } from "./components/LimitsPanel";
import { NowPopover } from "./components/NowPopover";
import { PopoverCustomize } from "./components/PopoverCustomize";
import { Icon } from "./components/icons";
import { TokensPanel } from "./components/TokensPanel";
import { PortRowItem } from "./components/PortRow";
import { Settings } from "./components/Settings";
import { Button, SectionLabel, SkeletonRows, TabBar } from "./components/ui";
import { useAppearance, useLanguage } from "./hooks/useAppearance";
import { useConfig } from "./hooks/useConfig";
import { prefetchPopoverUsage, refreshPopoverUsage } from "./hooks/usePopoverUsage";
import { usePorts } from "./hooks/usePorts";
import { canStop, rowActions } from "./lib/actions";
import {
  copyText,
  hideWindow,
  listOpeners,
  openDashboard,
  openInBrowser,
  quitApp,
  rescan,
  setPinned,
  spaceOverview,
  stopAllDev,
  stopPort,
  toggleHidden,
  togglePin,
} from "./lib/ipc";
import { rowId, type ConfigPayload, type Opener, type PortRow } from "./types";
import { keys } from "./lib/keys";
import { useT } from "./i18n";
import type { CommandContext, PopoverTab } from "./lib/commands";

/** Placeholder brand name; one place to change before launch. */
export const APP_NAME = "Yardmaster";

function matches(row: PortRow, query: string): boolean {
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

/** Shown by default: not a system/editor port and not hidden by the user. */
export function isShown(row: PortRow): boolean {
  return !row.entry.classification.hidden_by_default && !row.display.user_hidden;
}

/** `kill 3000`, `open 5173`, `copy 8080`, `pin 3000`, `hide 5000` typed into the filter. */
const COMMAND = /^(kill|stop|open|copy|pin|hide)\s+(\d{1,5})$/i;

/** The popover's tabs, in ⌘1 to ⌘5 order (⌘6 with the Now tab in front). */
const POPOVER_TABS: PopoverTab[] = ["limits", "sessions", "ports", "tokens", "disk"];
/** Tabs with no list to filter: the search field is hidden there. */
const NO_SEARCH: PopoverTab[] = ["now", "limits", "tokens", "disk"];

interface Menu {
  x: number;
  y: number;
  row: PortRow;
}

/** The tray popover: owns the port subscription and the appearance for its window. */
export function App() {
  const ports = usePorts();
  const config = useConfig(ports.config);
  useAppearance(config.config.app);
  useLanguage(config.config.app.language);
  return <PortsView ports={ports} config={config} mode="popover" />;
}

function refreshView() {
  void rescan();
  refreshPopoverUsage();
}

interface PortsViewProps {
  ports: ReturnType<typeof usePorts>;
  config: ConfigPayload;
  /**
   * `popover`: translucent panel with arrow, pin, settings, quit; Escape hides it.
   * `window`: the main window's Now tab; chrome, settings, and quit belong to the window.
   */
  mode: "popover" | "window";
  /** Window mode: open the window's Settings tab (gear button, ⌘,). */
  onOpenSettings?: () => void;
  /**
   * Window mode: the Now board. Gets the sessions and ports lists, built here (filter,
   * selection, and row actions live in this view), and lays them out with its tiles.
   */
  layout?: (lists: { sessions: ReactNode; ports: ReactNode }) => ReactNode;
  /** Window mode: buttons at the left of the header's own (the Now Customize menu). */
  headerActions?: ReactNode;
}

/** Port list, filter, detail, and footer. Shared by the popover and the main window. */
export function PortsView({ ports, config, mode, onOpenSettings, layout, headerActions }: PortsViewProps) {
  const { t, rich } = useT();
  const { rows, takenAtMs, error, ready, anchor, navigate, clearNavigate, agents, limits } = ports;
  const settings = config.config.app;
  const popover = mode === "popover";
  const [query, setQuery] = useState("");
  const [showAllOverride, setShowAllOverride] = useState<boolean | null>(null);
  const [pinned, setPinnedState] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [view, setView] = useState<"list" | "settings">("list");
  // Popover only; kept while the app runs, not saved. With the Now tab pinned it opens first.
  const [chosen, setTab] = useState<PopoverTab>(settings.popover_now ? "now" : "limits");
  const nowTab = popover && settings.popover_now;
  const tab: PopoverTab = chosen === "now" && !nowTab ? "limits" : chosen;
  const popoverTabs = nowTab ? (["now", ...POPOVER_TABS] as PopoverTab[]) : POPOVER_TABS;
  // The setting arrives after the first render and may be switched on later: the first
  // time it is on, the popover shows Now.
  const nowSeeded = useRef(settings.popover_now);
  useEffect(() => {
    if (popover && settings.popover_now && !nowSeeded.current) {
      nowSeeded.current = true;
      setTab("now");
    }
  }, [popover, settings.popover_now]);
  // Tokens today is read before the Now tab is first shown, so it opens with a figure.
  useEffect(() => {
    if (nowTab) prefetchPopoverUsage();
  }, [nowTab]);
  const onPorts = !popover || tab === "ports";
  const [flash, setFlash] = useState<string | null>(null);
  const [palette, setPalette] = useState(false);
  const [menu, setMenu] = useState<Menu | null>(null);
  const [openers, setOpeners] = useState<Opener[]>([]);
  const [stopAll, setStopAll] = useState<"idle" | "confirm" | "working">("idle");
  const listRef = useRef<HTMLUListElement>(null);

  const showAll = showAllOverride ?? settings.show_hidden;
  const command = useMemo(() => query.match(COMMAND), [query]);

  const visible = useMemo(() => {
    if (command?.[2]) {
      const port = Number(command[2]);
      return rows.filter((r) => r.key.port === port);
    }
    return rows.filter((r) => (showAll || isShown(r)) && matches(r, query));
  }, [rows, showAll, query, command]);
  const hiddenCount = rows.length - rows.filter(isShown).length;
  const pinnedCount = visible.filter((r) => r.display.pinned).length;
  const sessionsShown = agentsMatching(agents, query) + endedMatching(agents, query);
  const live = agents?.rows.length ?? 0;
  const waiting = agents?.waiting ?? 0;
  const stoppable = rows.filter((r) => isShown(r) && canStop(r));

  useEffect(() => {
    listOpeners()
      .then(setOpeners)
      .catch(() => setOpeners([]));
  }, []);

  // Tray "Settings…" targets the popover; the main window has its own Settings tab.
  useEffect(() => {
    if (navigate && popover) {
      setView(navigate.view);
      clearNavigate();
    }
  }, [navigate, clearNavigate, popover]);

  const toggleSettings = useCallback(() => {
    if (onOpenSettings) onOpenSettings();
    else setView((v) => (v === "settings" ? "list" : "settings"));
  }, [onOpenSettings]);

  useEffect(() => {
    if (selected && !visible.some((r) => rowId(r.key) === selected)) {
      setSelected(visible[0] ? rowId(visible[0].key) : null);
    }
  }, [visible, selected]);

  useEffect(() => {
    if (!selected) return;
    listRef.current?.querySelector(`[data-row="${selected}"]`)?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  useEffect(() => {
    if (!flash) return;
    const timer = setTimeout(() => setFlash(null), 2200);
    return () => clearTimeout(timer);
  }, [flash]);

  const togglePinWindow = useCallback(() => {
    const next = !pinned;
    setPinnedState(next);
    void setPinned(next);
  }, [pinned]);

  const move = useCallback(
    (delta: number) => {
      if (visible.length === 0) return;
      const idx = visible.findIndex((r) => rowId(r.key) === selected);
      const next = idx === -1 ? (delta > 0 ? 0 : visible.length - 1) : (idx + delta + visible.length) % visible.length;
      const row = visible[next];
      if (row) setSelected(rowId(row.key));
    },
    [visible, selected],
  );

  const runCommand = useCallback(
    (verb: string, port: number) => {
      const target = rows.find((r) => r.key.port === port);
      if (!target) {
        setFlash(t("shell.flash.nothingOn", { port }));
        return;
      }
      const v = verb.toLowerCase();
      if (v === "kill" || v === "stop") {
        if (!canStop(target)) {
          setFlash(t("shell.flash.protected", { name: target.entry.process_name }));
        } else {
          stopPort(target.key, false)
            .then((r) =>
              setFlash(
                t("shell.flash.outcome", {
                  name: target.entry.process_name,
                  state: t(`shell.state.${r.outcome.state}`),
                }),
              ),
            )
            .catch((e: unknown) => setFlash(String(e)));
        }
      } else if (v === "open" && target.display.url) {
        void openInBrowser(target.display.url).catch((e: unknown) => setFlash(String(e)));
      } else if (v === "copy") {
        void copyText(String(port))
          .then(() => setFlash(t("shell.flash.copied", { value: port })))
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

  // The palette only navigates and reads; stopping a process stays with the row actions.
  const paletteContext = useMemo<CommandContext>(
    () => ({
      goTab: (next) => {
        setTab(next);
        setView("list");
        setQuery("");
      },
      openWindow: (next) => void openDashboard(next),
      refresh: refreshView,
      measureDisk: () => {
        void spaceOverview(true).catch(() => undefined);
        void openDashboard("reclaim");
      },
      findPort: (port) => {
        setView("list");
        setTab("ports");
        setQuery(String(port));
      },
      openSettings: () => setView("settings"),
    }),
    [],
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
      if (menu || palette) return; // the menu and the palette own their keys while open
      const mod = e.metaKey || e.ctrlKey;
      const current = visible.find((r) => rowId(r.key) === selected);
      const inField = (e.target as HTMLElement | null)?.tagName === "INPUT";

      if (e.key === "Escape") {
        e.preventDefault();
        if (stopAll === "confirm") setStopAll("idle");
        else if (view === "settings") setView("list");
        else if (expanded) setExpanded(null);
        else if (query) setQuery("");
        else if (popover) void hideWindow();
        return;
      }
      if (mod && e.key === ",") {
        e.preventDefault();
        toggleSettings();
        return;
      }
      if (popover && mod && !e.shiftKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPalette(true);
        return;
      }
      if (mod && e.key.toLowerCase() === "r") {
        e.preventDefault();
        refreshView();
        return;
      }
      if (mod && e.key.toLowerCase() === "f") {
        e.preventDefault();
        if (popover && NO_SEARCH.includes(tab)) setTab("ports");
        requestAnimationFrame(() =>
          (document.querySelector('input[type="search"]') as HTMLInputElement | null)?.focus(),
        );
        return;
      }
      const tabIndex = popover && mod && !e.shiftKey ? ["1", "2", "3", "4", "5", "6"].indexOf(e.key) : -1;
      const nextTab = popoverTabs[tabIndex];
      if (nextTab) {
        e.preventDefault();
        setTab(nextTab);
        setView("list");
        return;
      }
      if (view !== "list" || !onPorts) return;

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
        e.preventDefault();
        move(e.key === "ArrowDown" ? 1 : -1);
      } else if (e.key === "Enter" && current && !(inField && query && !command)) {
        e.preventDefault();
        const id = rowId(current.key);
        setExpanded((x) => (x === id ? null : id));
      } else if (mod && e.key.toLowerCase() === "o" && current?.display.url) {
        e.preventDefault();
        void openInBrowser(current.display.url).catch((err: unknown) => setFlash(String(err)));
      } else if (mod && e.shiftKey && e.key.toLowerCase() === "c" && current) {
        e.preventDefault();
        void copyText(String(current.key.port))
          .then(() => setFlash(t("shell.flash.copied", { value: current.key.port })))
          .catch((err: unknown) => setFlash(String(err)));
      } else if (mod && e.key.toLowerCase() === "p" && current) {
        e.preventDefault();
        void togglePin(current.key).catch((err: unknown) => setFlash(String(err)));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [query, selected, expanded, view, visible, move, command, runCommand, menu, palette, stopAll, stoppable.length, popover, toggleSettings, tab, onPorts, popoverTabs, t]);

  let pinnedHeaderShown = false;
  let restHeaderShown = false;
  const arrowX = popover ? anchor.arrow_x : null;
  const emptyHint = query
    ? t("shell.ports.hintQuery")
    : hiddenCount > 0
      ? t("shell.ports.hintHidden", { count: hiddenCount })
      : t("shell.ports.hintNone");

  const portsList = !ready ? (
    <SkeletonRows />
  ) : visible.length === 0 && !popover ? (
    // The window's ports column sits beside the sessions: a quiet line, not a hero.
    <>
      <SectionLabel>{t("shell.ports.listening")}</SectionLabel>
      <p className="px-2.5 pt-1 text-meta text-muted-foreground [text-wrap:pretty]">
        {query ? t("shell.ports.noMatch") : t("shell.ports.nothingListening", { hint: emptyHint })}
      </p>
    </>
  ) : visible.length === 0 ? (
    <EmptyState title={query ? t("shell.ports.noMatchesTitle") : t("shell.ports.emptyTitle")} hint={emptyHint} />
  ) : (
    <ul ref={listRef} className="flex flex-col gap-px pt-0.5">
      {visible.map((row) => {
        const id = rowId(row.key);
        let header: string | null = null;
        if (pinnedCount > 0 && row.display.pinned && !pinnedHeaderShown) {
          pinnedHeaderShown = true;
          header = t("shell.ports.pinned");
        } else if ((pinnedCount > 0 || !popover) && !row.display.pinned && !restHeaderShown) {
          restHeaderShown = true;
          header = t("shell.ports.listening");
        }
        return (
          <PortRowItem
            key={id}
            row={row}
            header={header}
            selected={selected === id}
            expanded={expanded === id}
            openers={openers}
            settings={settings}
            onSelect={() => setSelected(id)}
            onToggle={() => {
              setSelected(id);
              setExpanded((x) => (x === id ? null : id));
            }}
            onContextMenu={(x, y) => setMenu({ x, y, row })}
            onFlash={setFlash}
          />
        );
      })}
    </ul>
  );

  const sessionsList = !agents ? (
    <SkeletonRows count={2} />
  ) : sessionsShown === 0 ? (
    <>
      <SectionLabel>{t("shell.sessions.label")}</SectionLabel>
      <p className="px-2.5 pt-1 pb-3 text-meta text-muted-foreground">
        {query ? t("shell.sessions.noMatch") : t("shell.sessions.none")}
      </p>
    </>
  ) : (
    <>
      <AgentsSection agents={agents} query={query} />
      <EndedSection agents={agents} query={query} />
    </>
  );

  return (
    <div className={`relative h-full ${popover ? "pt-2" : ""}`}>
      {arrowX !== null && (
        <span className="glass-arrow" style={{ "--arrow-x": `${arrowX}px` } as React.CSSProperties} aria-hidden />
      )}
      <div className={`flex h-full flex-col overflow-hidden text-foreground ${popover ? "glass rounded-xl" : ""}`}>
        <Header
          name={popover ? APP_NAME : t("shell.nav.now")}
          brand={popover}
          count={popover ? undefined : visible.length}
          tabs={
            popover && view === "list" ? (
              <TabBar
                label={t("shell.tabs.show")}
                value={tab}
                onChange={setTab}
                trailing={tab === "now" ? <PopoverCustomize settings={settings} /> : undefined}
                tabs={(() => {
                  const n = nowTab ? 1 : 0;
                  const tabs: { value: PopoverTab; label: string; count?: number; title: string }[] = [
                    { value: "limits", label: t("shell.tabs.limits"), title: keys(t("shell.tabs.limitsTitle", { n: n + 1 })) },
                    {
                      value: "sessions",
                      label: t("shell.tabs.sessions"),
                      count: live,
                      title: keys(t("shell.tabs.sessionsTitle", { n: n + 2 })),
                    },
                    {
                      value: "ports",
                      label: t("shell.tabs.ports"),
                      count: rows.filter((r) => showAll || isShown(r)).length,
                      title: keys(t("shell.tabs.portsTitle", { n: n + 3 })),
                    },
                    { value: "tokens", label: t("shell.tabs.tokens"), title: keys(t("shell.tabs.tokensTitle", { n: n + 4 })) },
                    { value: "disk", label: t("shell.tabs.disk"), title: keys(t("shell.tabs.diskTitle", { n: n + 5 })) },
                  ];
                  return nowTab
                    ? [{ value: "now" as const, label: t("shell.tabs.now"), title: keys(t("shell.tabs.nowTitle")) }, ...tabs]
                    : tabs;
                })()}
              />
            ) : undefined
          }
          search={!popover || !NO_SEARCH.includes(tab) || view === "settings"}
          placeholder={popover && tab === "sessions" ? t("shell.header.placeholderSessions") : undefined}
          query={query}
          onQuery={(q) => {
            setQuery(q);
            setView("list");
            if (popover && COMMAND.test(q)) setTab("ports");
          }}
          showAll={showAll}
          hiddenCount={hiddenCount}
          onToggleShowAll={onPorts ? () => setShowAllOverride(!showAll) : undefined}
          pinned={pinned}
          onTogglePin={popover ? togglePinWindow : undefined}
          onRescan={refreshView}
          onOpenPalette={popover ? () => setPalette(true) : undefined}
          onOpenWindow={popover ? () => void openDashboard() : undefined}
          settingsOpen={view === "settings"}
          onToggleSettings={popover ? toggleSettings : undefined}
          actions={popover ? undefined : headerActions}
        />

        {view === "settings" ? (
          <Settings payload={config} onClose={() => setView("list")} />
        ) : (
          <>
            {error && <Notice tone="destructive">{error}</Notice>}
            {config.error && <Notice tone="warning">{t("shell.notice.configNotSaved", { error: config.error })}</Notice>}
            {command && onPorts && (
              <Notice tone="primary">
                <span className="tnum font-mono">↩</span>{" "}
                {rich(
                  "shell.notice.command",
                  { verb: command[1]?.toLowerCase() ?? "", port: <span className="tnum font-mono">{command[2]}</span> },
                )}
              </Notice>
            )}

            {popover ? (
              <main className="scroll flex-1 overflow-y-auto px-1.5 pb-1.5">
                {!onPorts ? (
                  tab === "now" ? (
                    <NowPopover
                      agents={agents}
                      limits={limits}
                      settings={settings}
                      onTab={(next) => setTab(next)}
                    />
                  ) : tab === "limits" ? (
                    <LimitsPanel limits={limits} settings={settings} />
                  ) : tab === "tokens" ? (
                    <TokensPanel />
                  ) : tab === "disk" ? (
                    <DiskTab />
                  ) : !agents ? (
                    <SkeletonRows />
                  ) : sessionsShown === 0 ? (
                    <EmptyState
                      title={query ? t("shell.ports.noMatchesTitle") : t("shell.sessions.emptyTitle")}
                      hint={query ? t("shell.sessions.hintQuery") : t("shell.sessions.hintNone")}
                    />
                  ) : (
                    <>
                      <AgentsSection agents={agents} query={query} />
                      <EndedSection agents={agents} query={query} />
                    </>
                  )
                ) : (
                  portsList
                )}
              </main>
            ) : (
              // Window: the Now board lays the lists out beside or under its tiles. The page
              // scrolls as one; from `lg` the list columns fill what is left of a tall window
              // (never less than their minimum) and scroll on their own.
              <main className="scroll flex-1 overflow-y-auto px-3 pb-1.5 lg:flex lg:flex-col">
                {layout?.({ sessions: sessionsList, ports: portsList })}
              </main>
            )}

            <footer className="flex h-8 items-center gap-2 border-t border-border px-3 text-fine text-muted-foreground">
              {!onPorts ? (
                <>
                  <span className="tnum">
                    {t("shell.footer.running", { count: live })}
                    {waiting > 0 ? ` · ${t("shell.footer.waiting", { count: waiting })}` : ""}
                    {(agents?.ended.length ?? 0) > 0
                      ? ` · ${t("shell.footer.finished", { count: agents?.ended.length ?? 0 })}`
                      : ""}
                  </span>
                  {flash && (
                    <>
                      <span aria-hidden>·</span>
                      <span className="rise text-primary-ink">{flash}</span>
                    </>
                  )}
                  <div className="flex-1" />
                  {tab === "limits" && (
                    <Button variant="ghost" title={keys(t("shell.footer.refreshTitle"))} onClick={refreshView}>
                      {t("common.refresh")}
                    </Button>
                  )}
                  <Button onClick={() => void quitApp()} title={keys(t("shell.footer.quitTitle"))}>
                    {t("common.quit")}
                  </Button>
                </>
              ) : stopAll === "idle" ? (
                <>
                  <span className="tnum">
                    {t("shell.footer.listening", { count: rows.length })}
                    {hiddenCount > 0 && !showAll ? ` · ${t("shell.footer.hidden", { count: hiddenCount })}` : ""}
                  </span>
                  <span aria-hidden>·</span>
                  {flash ? <span className="rise text-primary-ink">{flash}</span> : <UpdatedAgo at={takenAtMs} />}
                  <div className="flex-1" />
                  {stoppable.length > 1 && (
                    <Button variant="ghost" title={keys(t("shell.footer.stopAllTitle"))} onClick={() => setStopAll("confirm")}>
                      {t("shell.footer.stopAll")}
                    </Button>
                  )}
                  {popover && (
                    <Button onClick={() => void quitApp()} title={keys(t("shell.footer.quitTitle"))}>
                      {t("common.quit")}
                    </Button>
                  )}
                </>
              ) : (
                <div className="rise flex w-full items-center gap-2">
                  <span
                    className="flex-1 truncate text-soft-foreground"
                    title={t("shell.footer.protectedNote")}
                  >
                    {stopAll === "working"
                      ? t("shell.footer.stopping")
                      : t("shell.footer.stopConfirm", { count: stoppable.length })}
                  </span>
                  {stopAll === "confirm" && (
                    <>
                      <Button onClick={() => setStopAll("idle")}>{t("common.cancel")}</Button>
                      <Button variant="destructive" icon={<Icon.Stop />} onClick={runStopAll} autoFocus>
                        {t("shell.footer.stopAll")}
                      </Button>
                    </>
                  )}
                </div>
              )}
            </footer>
          </>
        )}
      </div>

      {popover && palette && <CommandPalette context={paletteContext} onClose={() => setPalette(false)} />}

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
                setSelected(rowId(menu.row.key));
                setExpanded(rowId(menu.row.key));
              },
            },
          ]}
        />
      )}
    </div>
  );
}

function Notice({ tone, children }: { tone: "destructive" | "warning" | "primary"; children: React.ReactNode }) {
  const tones = {
    destructive: "bg-destructive/10 text-destructive-ink",
    warning: "bg-primary/12 text-primary-ink",
    primary: "bg-primary/10 text-primary-ink",
  };
  return <div className={`rise mx-3 mb-1 rounded-sm px-2.5 py-1.5 text-meta ${tones[tone]}`}>{children}</div>;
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
