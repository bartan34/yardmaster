import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { APP_NAME, isShown, PortsView } from "./App";
import { Icon, Mark } from "./components/icons";
import { IconButton } from "./components/ui";
import { Settings } from "./components/Settings";
import { useAppearance, useLanguage } from "./hooks/useAppearance";
import { useConfig } from "./hooks/useConfig";
import { usePorts } from "./hooks/usePorts";
import { useSessions } from "./hooks/useSessions";
import { useSpace } from "./hooks/useSpace";
import { NowCustomize } from "./components/NowCustomize";
import { NowBoard } from "./components/NowTiles";
import { getNowUsage, onDashboardTab, patchSettings, takeDashboardTab } from "./lib/ipc";
import type { DashboardTab, DashboardTabPayload, NowUsage, ReclaimFocus } from "./types";
import { ConfigView } from "./views/ConfigView";
import { HistoryView } from "./views/HistoryView";
import { HygieneView } from "./views/HygieneView";
import { SpotlightView } from "./views/SpotlightView";
import { ReclaimView } from "./views/ReclaimView";
import { UsageView } from "./views/UsageView";
import { IS_MAC, keys } from "./lib/keys";
import { useT } from "./i18n";

/** The window's pages: the shared tabs, plus Spotlight (macOS only). */
type Tab = DashboardTab | "spotlight";

/** ⌘1 … ⌘6 in this order, ⌘7 for Spotlight on macOS. */
const PILLARS: Tab[] = ["now", "reclaim", "history", "usage", "config", "hygiene", ...(IS_MAC ? (["spotlight"] as const) : [])];

/**
 * Views that stay mounted once opened, so a running apply, prune, or scan and its
 * result survive a switch to another tab. Now and Settings follow the live port
 * snapshot and keep no work of their own, so they mount only while shown.
 */
type KeptTab = "reclaim" | "history" | "usage" | "config" | "hygiene" | "spotlight";
const KEPT: ReadonlySet<Tab> = new Set<KeptTab>(["reclaim", "history", "usage", "config", "hygiene", "spotlight"]);

/** The sidebar's two widths: a rail of icons, and open with labels and readouts. */
const RAIL = "w-12";
const OPEN = "w-[188px]";
/** Hover intent: how long the pointer rests on the rail before it opens, and lingers after. */
const PEEK_OPEN_MS = 120;
const PEEK_CLOSE_MS = 180;

/**
 * The main window: a sidebar of pillars and the active view. Owns the single port
 * subscription and the single session scan for the window; views only render.
 */
export function Dashboard() {
  const ports = usePorts();
  const config = useConfig(ports.config);
  useAppearance(config.config.app);
  useLanguage(config.config.app.language);
  const { t } = useT();
  const sessions = useSessions();
  const [tab, setTab] = useState<Tab>("now");
  /** Session key (`agent:id`) History should select when it opens; cleared once done. */
  const [historyFocus, setHistoryFocus] = useState<string | null>(null);
  /** The Reclaim page a notification's click asked for; a new object per request. */
  const [reclaimFocus, setReclaimFocus] = useState<ReclaimFocus | null>(null);
  /**
   * Warnings among the agents' config findings, for the nav badge. Reported by
   * ConfigView once it has opened: reading every project's rule and settings files can
   * raise a macOS folder-access prompt, so opening the window must not do it.
   */
  const [configWarnings, setConfigWarnings] = useState(0);
  /** The last week's tokens over the window's one scan, for the Now tiles (today is its current bar). */
  const [usage, setUsage] = useState<NowUsage | null>(null);
  /** Kept views opened so far; the shown one counts from its first render. */
  const [opened, setOpened] = useState<ReadonlySet<Tab>>(() => new Set());
  const mounted = (k: KeptTab) => k === tab || opened.has(k);

  useEffect(() => {
    if (KEPT.has(tab)) setOpened((prev) => (prev.has(tab) ? prev : new Set(prev).add(tab)));
  }, [tab]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    const route = (request: DashboardTabPayload) => {
      setTab(request.tab);
      if (request.focus) setReclaimFocus({ ...request.focus });
    };
    // Not guarded by `cancelled`: the pending tab can be taken only once, and in
    // StrictMode the first (discarded) effect run is the one that receives it.
    void takeDashboardTab()
      .then((request) => {
        if (request) route(request);
      })
      .catch(() => undefined);
    void onDashboardTab(route)
      .then((un) => {
        if (cancelled) un();
        else unlisten = un;
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey)) return;
      const index = Number(e.key) - 1;
      const pillar = PILLARS[index];
      if (pillar) {
        e.preventDefault();
        setTab(pillar);
      } else if (e.key === "," && tab !== "now") {
        // On Now, PortsView handles ⌘, itself and calls back into this window.
        e.preventDefault();
        setTab("settings");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [tab]);

  // The hour strip and "today" move with the clock even when no session changes.
  const [hourTick, setHourTick] = useState(0);
  useEffect(() => {
    const now = new Date();
    const next = new Date(now.getFullYear(), now.getMonth(), now.getDate(), now.getHours() + 1, 0, 1).getTime();
    const timer = setTimeout(() => setHourTick((n) => n + 1), Math.max(1000, next - now.getTime()));
    return () => clearTimeout(timer);
  }, [hourTick]);

  useEffect(() => {
    if (!sessions.data) return;
    let cancelled = false;
    getNowUsage()
      .then((u) => {
        if (!cancelled) setUsage(u);
      })
      .catch(() => {
        if (!cancelled) setUsage(null);
      });
    return () => {
      cancelled = true;
    };
  }, [sessions.data, hourTick]);

  const openSettings = useCallback(() => setTab("settings"), []);
  const shownPorts = ports.rows.filter(isShown).length;
  const storage = sessions.data?.storage;
  // Reclaim's overview is owned once for the window and shared with NowBoard and ReclaimView.
  const space = useSpace();
  const reclaimSize = space.data && space.data.safe > 0 ? space.data.safe_label : null;
  const reclaimTitle = space.data
    ? t("shell.nav.reclaimDetail", { safe: space.data.safe_label, total: space.data.total_label })
    : undefined;

  const settings = config.config.app;
  const pinned = settings.sidebar_pinned;
  const [peek, setPeek] = useState(false);
  const peekTimer = useRef<number | undefined>(undefined);
  const schedulePeek = (on: boolean) => {
    window.clearTimeout(peekTimer.current);
    peekTimer.current = window.setTimeout(() => setPeek(on), on ? PEEK_OPEN_MS : PEEK_CLOSE_MS);
  };
  useEffect(() => () => window.clearTimeout(peekTimer.current), []);
  const open = pinned || peek;
  const togglePin = () => {
    window.clearTimeout(peekTimer.current);
    // Unpinning under the pointer leaves it open until the pointer moves away.
    setPeek(pinned);
    void patchSettings({ sidebar_pinned: !pinned }).catch(() => undefined);
  };

  return (
    <div className="flex h-full bg-background text-foreground">
      {/* The aside holds the rail's place in the layout (the full width when pinned); the
          nav inside it widens over the view while the pointer or keyboard focus is on it. */}
      <aside className={`relative shrink-0 transition-[width] duration-150 ease-out-quick ${pinned ? OPEN : RAIL}`}>
        <nav
          aria-label={t("shell.nav.label")}
          onMouseEnter={() => schedulePeek(true)}
          onMouseLeave={() => schedulePeek(false)}
          onFocus={(e) => {
            if (e.target.matches(":focus-visible")) schedulePeek(true);
          }}
          onBlur={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget)) schedulePeek(false);
          }}
          className={`absolute inset-y-0 left-0 z-30 overflow-hidden border-r border-border bg-background transition-[width,box-shadow] duration-150 ease-out-quick ${
            open ? OPEN : RAIL
          } ${open && !pinned ? "shadow-lg" : ""}`}
        >
          <div className="flex h-full w-[188px] flex-col gap-0.5 bg-muted px-2 pt-3 pb-2">
            <div className="mb-2 flex h-7 items-center gap-1.5 pr-0.5 pl-1.5">
              <span className="shrink-0 text-foreground" aria-hidden>
                <Mark accent />
              </span>
              <span
                className={`flex-1 truncate text-title font-semibold tracking-[-0.01em] transition-opacity duration-150 ${
                  open ? "opacity-100" : "opacity-0"
                }`}
              >
                {APP_NAME}
              </span>
              {open && (
                <IconButton label={pinned ? t("shell.nav.pinOff") : t("shell.nav.pinOn")} active={pinned} onClick={togglePin}>
                  <Icon.Sidebar />
                </IconButton>
              )}
            </div>
            <NavItem label={t("shell.nav.now")} hint={keys("⌘1")} icon={<Icon.Bolt />} open={open} active={tab === "now"} onClick={() => setTab("now")}>
              {ports.ready ? String(shownPorts) : null}
            </NavItem>
            <NavItem
              label={t("shell.nav.reclaim")}
              hint={keys("⌘2")}
              icon={<Icon.Disk />}
              open={open}
              detail={reclaimTitle}
              active={tab === "reclaim"}
              onClick={() => setTab("reclaim")}
            >
              {reclaimSize}
            </NavItem>
            <NavItem
              label={t("shell.nav.history")}
              hint={keys("⌘3")}
              icon={<Icon.Clock />}
              open={open}
              active={tab === "history"}
              onClick={() => setTab("history")}
            >
              {storage ? String(storage.sessions) : null}
            </NavItem>
            <NavItem
              label={t("shell.nav.usage")}
              hint={keys("⌘4")}
              icon={<Icon.Chart />}
              open={open}
              active={tab === "usage"}
              onClick={() => setTab("usage")}
            />
            <NavItem
              label={t("shell.nav.config")}
              hint={keys("⌘5")}
              icon={<Icon.Sliders />}
              open={open}
              alert={configWarnings > 0}
              active={tab === "config"}
              onClick={() => setTab("config")}
            >
              {configWarnings > 0 ? String(configWarnings) : null}
            </NavItem>
            <NavItem
              label={t("shell.nav.hygiene")}
              hint={keys("⌘6")}
              icon={<Icon.Shield />}
              open={open}
              active={tab === "hygiene"}
              onClick={() => setTab("hygiene")}
            />
            {IS_MAC && (
              <NavItem
                label={t("shell.nav.spotlight")}
                hint={keys("⌘7")}
                icon={<Icon.Search />}
                open={open}
                active={tab === "spotlight"}
                onClick={() => setTab("spotlight")}
              />
            )}
            <div className="flex-1" />
            <NavItem
              label={t("shell.nav.settings")}
              hint={keys("⌘,")}
              icon={<Icon.Gear />}
              open={open}
              active={tab === "settings"}
              onClick={() => setTab("settings")}
            />
          </div>
        </nav>
      </aside>

      <section className="flex min-w-0 flex-1 flex-col">
        {tab === "now" && (
          <PortsView
            ports={ports}
            config={config}
            mode="window"
            onOpenSettings={openSettings}
            headerActions={<NowCustomize settings={config.config.app} />}
            layout={(lists) => (
              <NowBoard
                settings={config.config.app}
                agents={ports.agents}
                limits={ports.limits}
                usage={usage}
                space={space.data}
                onOpen={setTab}
                lists={lists}
              />
            )}
          />
        )}
        {mounted("reclaim") && (
          <Kept shown={tab === "reclaim"}>
            <ReclaimView sessions={sessions} space={space} focus={reclaimFocus} />
          </Kept>
        )}
        {mounted("history") && (
          <Kept shown={tab === "history"}>
            <HistoryView
              sessions={sessions}
              active={tab === "history"}
              focusKey={historyFocus}
              onFocused={() => setHistoryFocus(null)}
            />
          </Kept>
        )}
        {mounted("usage") && (
          <Kept shown={tab === "usage"}>
            <UsageView sessions={sessions} settings={config.config.app} limits={ports.limits} />
          </Kept>
        )}
        {mounted("config") && (
          <Kept shown={tab === "config"}>
            <ConfigView sessions={sessions} onWarnings={setConfigWarnings} />
          </Kept>
        )}
        {mounted("hygiene") && (
          <Kept shown={tab === "hygiene"}>
            <HygieneView
              sessions={sessions}
              onOpenHistory={(key) => {
                setHistoryFocus(key);
                setTab("history");
              }}
            />
          </Kept>
        )}
        {IS_MAC && mounted("spotlight") && (
          <Kept shown={tab === "spotlight"}>
            <SpotlightView />
          </Kept>
        )}
        {tab === "settings" && (
          <div className="mx-auto flex h-full w-full max-w-[560px] flex-col pt-3">
            <Settings payload={config} />
          </div>
        )}
      </section>
    </div>
  );
}

/** A kept view: laid out while shown, `display: none` otherwise (state and DOM stay). */
function Kept({ shown, children }: { shown: boolean; children: ReactNode }) {
  return <div className={shown ? "h-full min-h-0" : "hidden"}>{children}</div>;
}

function NavItem({
  label,
  hint,
  icon,
  open,
  detail,
  alert = false,
  active,
  onClick,
  children,
}: {
  label: string;
  hint: string;
  icon: ReactNode;
  /** The sidebar shows labels and readouts; on the rail only the icon is visible. */
  open: boolean;
  /** Longer form of the readout for the tooltip. */
  detail?: string | undefined;
  /** Marks the icon with a dot while the rail hides the readout. */
  alert?: boolean;
  active: boolean;
  onClick: () => void;
  /** Mono readout on the right (count, size). */
  children?: ReactNode;
}) {
  const readout = children ?? null;
  const extra = detail ?? (typeof readout === "string" ? readout : null);
  return (
    <button
      type="button"
      title={`${label} (${hint})${extra ? ` · ${extra}` : ""}`}
      aria-label={label}
      aria-current={active ? "page" : undefined}
      onClick={onClick}
      className={`flex h-8 shrink-0 items-center gap-2 overflow-hidden rounded-sm px-2 text-ui font-medium transition-[background-color,color,width] duration-150 ease-out-quick ${
        open ? "w-full" : "w-8"
      } ${active ? "bg-primary/15 text-primary-ink" : "text-soft-foreground hover:bg-accent hover:text-foreground"}`}
    >
      <span className="relative shrink-0 opacity-90">
        {icon}
        {alert && !open && <span className="absolute -top-0.5 -right-0.5 h-1.5 w-1.5 rounded-full bg-primary" aria-hidden />}
      </span>
      <span
        className={`flex min-w-0 flex-1 items-center gap-2 whitespace-nowrap transition-opacity duration-150 ${
          open ? "opacity-100" : "opacity-0"
        }`}
      >
        <span className="flex-1 truncate text-left">{label}</span>
        {readout !== null && (
          <span className={`tnum font-mono text-fine ${active ? "text-primary-ink" : "text-muted-foreground"}`}>{readout}</span>
        )}
      </span>
    </button>
  );
}
