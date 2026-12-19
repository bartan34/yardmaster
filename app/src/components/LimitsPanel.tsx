import { useEffect, useState } from "react";
import { t, useT } from "../i18n";
import { copyText, patchSettings, refreshClaudeLimits, refreshVendorLimits } from "../lib/ipc";
import { agentId, type AppSettings, type ClaudeSetup, type GeminiSetup, type UsageLimits } from "../types";
import { AgentTile, Icon } from "./icons";
import { StatusLineSetup } from "./StatusLineSetup";
import {
  BarMenu,
  CardMenu,
  HiddenBars,
  HiddenDrawer,
  SortableCards,
  limitKey,
  useBarLayout,
  useLimitsLayout,
} from "./LimitsOrder";
import { Button, Card, Meter, SkeletonRows } from "./ui";

/** `just now`, `2m ago`, `3h ago`, `39d ago`, worded in the current language. */
function ago(atMs: number, nowMs: number): string {
  const s = Math.max(0, Math.round((nowMs - atMs) / 1000));
  if (s < 60) return t("usage.limits.ago.justNow");
  const m = Math.floor(s / 60);
  if (m < 60) return t("usage.limits.ago.minutes", { count: m });
  const h = Math.floor(m / 60);
  if (h < 48) return t("usage.limits.ago.hours", { count: h });
  return t("usage.limits.ago.days", { count: Math.floor(h / 24) });
}

/** The current time, refreshed every 30 s for the "Updated …" lines. */
function useNow(): number {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(t);
  }, []);
  return now;
}

/**
 * The popover's Limits tab: one card per tool, a thin meter per window in the
 * Claude manner ("5-hour limit · 13% · Resets 16:00"), and how old the reading is.
 * A tool without a reading says so and why; it never shows a made-up 0 %. Rows come
 * from Rust (`usage_view::live_limits`); this only renders them. Order and hiding live
 * behind an explicit Arrange mode, so the cards hold no drag surface the rest of the
 * time.
 */
export function LimitsPanel({ limits, settings }: { limits: UsageLimits[] | null; settings: AppSettings }) {
  const { t } = useT();
  const now = useNow();
  const layout = useLimitsLayout(limits, settings);
  const [arranging, setArranging] = useState(false);
  if (!limits) return <SkeletonRows count={3} />;
  const cards = layout.shown.map((l) => ({
    key: limitKey(l),
    node: <ToolLimits limits={l} now={now} arranging={arranging} />,
  }));
  return (
    <div className="flex flex-col gap-2 px-0.5 pt-0.5 pb-1">
      {arranging && (
        <div className="sticky top-0 z-10 flex items-center gap-2 rounded-md bg-selected py-1.5 pr-1.5 pl-2.5 backdrop-blur-sm">
          <span className="inline-flex min-w-0 flex-1 items-center gap-1.5 text-meta font-strong text-primary-ink">
            <Icon.Sliders />
            <span className="truncate">{t("now.popover.limits.arranging")}</span>
          </span>
          <Button size="xs" variant="primary" onClick={() => setArranging(false)}>
            {t("common.done")}
          </Button>
        </div>
      )}
      {arranging ? (
        <SortableCards className="flex flex-col gap-2" items={cards} reveal="always" onReorder={layout.reorder} onHide={layout.hide} />
      ) : (
        cards.map((c) => <div key={c.key}>{c.node}</div>)
      )}
      {arranging ? (
        <div className="px-2.5">
          <HiddenDrawer hidden={layout.hidden} onShow={layout.show} />
        </div>
      ) : (
        <div className="flex items-center justify-between gap-2 pl-2.5">
          <span className="tnum truncate text-fine text-muted-foreground">
            {layout.hidden.length > 0 && t("now.popover.limits.hiddenCount", { count: layout.hidden.length })}
          </span>
          <Button size="xs" icon={<Icon.Sliders />} title={t("now.popover.limits.arrangeHint")} onClick={() => setArranging(true)}>
            {t("now.popover.limits.arrange")}
          </Button>
        </div>
      )}
      {layout.error && <p className="px-2.5 text-fine text-destructive-ink">{layout.error}</p>}
    </div>
  );
}

/** A tool's name with its tile, the head of every limits card. */
function ToolName({ limits, quiet = false }: { limits: UsageLimits; quiet?: boolean }) {
  return (
    <span className={`inline-flex min-w-0 items-center gap-2 ${quiet ? "text-meta text-soft-foreground" : "text-title font-strong text-foreground"}`}>
      <AgentTile agent={agentId(limits.agent)} label={limits.title} muted={quiet} />
      <span className="truncate">{limits.title}</span>
    </span>
  );
}

/** One line for a tool unused for a while; a click opens its meters. */
function ToolLimits({ limits, now, arranging }: { limits: UsageLimits; now: number; arranging: boolean }) {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  if (limits.side && !limits.side.enabled && limits.windows.length === 0) {
    return <SideOff limits={limits} arranging={arranging} />;
  }
  if (limits.collapsed && !open) {
    return (
      <Card flat padding="none" chosen={arranging} className="flex items-center gap-1 pr-1.5">
        <button
          type="button"
          onClick={() => setOpen(true)}
          aria-expanded={false}
          aria-label={t("usage.limits.collapsedLabel", { title: limits.title })}
          className="flex min-w-0 flex-1 items-center justify-between gap-2 rounded-lg py-1.5 pr-1 pl-2 text-left transition-colors duration-[var(--dur)] ease-out-quick hover:bg-accent"
        >
          <ToolName limits={limits} quiet />
          <span className="tnum text-fine text-muted-foreground">
            {limits.last_used_ms !== null
              ? t("usage.limits.lastUsed", { ago: ago(limits.last_used_ms, now) })
              : t("usage.limits.notUsedLately")}
          </span>
        </button>
        {arranging && <CardMenu title={limits.title} />}
      </Card>
    );
  }
  return <ToolLimitsOpen limits={limits} now={now} arranging={arranging} />;
}

/**
 * Cursor or Gemini before Settings turn their fetch on: one quiet line. Cursor's usage
 * lives on cursor.com and Gemini's on the Gemini app, so nothing is asked until the user
 * clicks Turn on (Cursor: the app source; Gemini: the Gemini app source) or picks a
 * source in Settings → Limits.
 */
function SideOff({ limits, arranging }: { limits: UsageLimits; arranging: boolean }) {
  const { t } = useT();
  const agent = agentId(limits.agent);
  const [problem, setProblem] = useState<string | null>(null);
  const turnOn = () => {
    setProblem(null);
    patchSettings(
      agent === "gemini-cli"
        ? { gemini_local_limits: true, gemini_cli_limits: true }
        : { cursor_limits_source: "app" },
    ).catch((e: unknown) => setProblem(String(e)));
  };
  return (
    <Card flat padding="sm" chosen={arranging} className="flex flex-col gap-1.5">
      <div className="flex items-center justify-between gap-2">
        <ToolName limits={limits} quiet />
        <span className="inline-flex items-center gap-1">
          {arranging && <CardMenu title={limits.title} />}
          <Button
            size="xs"
            variant="soft"
            onClick={turnOn}
            title={
              agent === "gemini-cli"
                ? t("usage.limits.turnOnGeminiHint")
                : t("usage.limits.turnOnCursorHint")
            }
          >
            {t("usage.limits.turnOn")}
          </Button>
        </span>
      </div>
      {limits.missing && <p className="text-fine leading-snug text-muted-foreground [text-wrap:pretty]">{limits.missing}</p>}
      {problem && <p className="text-fine leading-snug text-destructive-ink">{problem}</p>}
    </Card>
  );
}

function ToolLimitsOpen({ limits, now, arranging }: { limits: UsageLimits; now: number; arranging: boolean }) {
  const { t } = useT();
  const bars = useBarLayout(limits);
  const agent = agentId(limits.agent);
  const noReading = limits.at_ms === null && limits.windows.length === 0;
  const fetch = limits.fetch;
  const side = limits.side;
  const [error, setError] = useState<string | null>(null);
  const refresh = () => {
    setError(null);
    refreshClaudeLimits().catch((e: unknown) => setError(String(e)));
  };
  const refreshSide = () => {
    setError(null);
    refreshVendorLimits(agent).catch((e: unknown) => setError(String(e)));
  };
  // "Read sign-in" only while there is nothing to show: once any source has read the
  // limits, a click is an ordinary refresh.
  const askClick = fetch?.needs_click === true && limits.windows.length === 0;
  // Waiting on the Keychain is not an error: opening Yardmaster or a click reads it.
  const keychainWait =
    fetch?.needs_click === true
      ? t("usage.limits.keychainClaude")
      : side?.needs_click === true
        ? agent === "cursor"
          ? t("usage.limits.keychainCursor")
          : t("usage.limits.keychainTool", { title: limits.title })
        : null;
  const fetchError = fetch?.error ?? side?.error ?? error;
  const via =
    limits.source !== null && limits.at_ms !== null
      ? t("usage.limits.via", { source: limits.source, ago: ago(limits.at_ms, now) })
      : null;
  const meter = (w: UsageLimits["windows"][number]) => (
    <Meter
      label={t("usage.gauge.windowLimit", { label: w.label })}
      value={w.used}
      percent={w.fill}
      note={w.reset}
      level={w.level}
      levelLabel={w.level_label}
      dim={w.reset_since}
      marker={w.pace?.marker}
      pace={w.pace}
      actions={arranging ? <BarMenu title={w.label} /> : undefined}
    />
  );
  return (
    <Card
      flat
      padding="none"
      chosen={arranging}
      aria-label={t("usage.limits.toolLimits", { title: limits.title })}
      className="flex flex-col gap-2.5 px-3 pt-2.5 pb-3"
    >
      <div className="flex min-h-6 items-center justify-between gap-2">
        <ToolName limits={limits} />
        <span className="inline-flex shrink-0 items-center gap-1">
          {arranging ? (
            <CardMenu title={limits.title} />
          ) : fetch ? (
            <Button size="xs" onClick={refresh} busy={fetch.refreshing} icon={<Icon.Refresh />}>
              {fetch.refreshing
                ? t("usage.limits.refreshing")
                : askClick
                  ? t("usage.limits.readSignIn")
                  : t("usage.limits.refresh")}
            </Button>
          ) : side?.enabled ? (
            <Button size="xs" onClick={refreshSide} busy={side.refreshing} icon={<Icon.Refresh />}>
              {side.refreshing ? t("usage.limits.refreshing") : t("usage.limits.refresh")}
            </Button>
          ) : limits.at_ms !== null ? (
            <span className="tnum text-fine text-muted-foreground" title={limits.as_of}>
              {t("usage.limits.updated", { ago: ago(limits.at_ms, now) })}
            </span>
          ) : (
            <span className="text-fine text-muted-foreground">{t("usage.limits.noLocalData")}</span>
          )}
        </span>
      </div>
      <div className="flex flex-col gap-2.5">
        {via && (
          <p className="tnum -mt-1.5 text-fine text-muted-foreground" title={limits.as_of}>
            {via}
          </p>
        )}
        {keychainWait && (
          <p className="text-meta leading-snug text-muted-foreground [text-wrap:pretty]">
            {keychainWait}
          </p>
        )}
        {limits.detail && <p className="text-meta leading-snug text-muted-foreground [text-wrap:pretty]">{limits.detail}</p>}
        {fetchError && <p className="text-meta leading-snug text-destructive-ink [text-wrap:pretty]">{fetchError}</p>}
        {fetch?.setup && !fetchError && <ClaudeSignIn setup={fetch.setup} onCheck={refresh} />}
        {limits.missing && limits.missing !== fetchError && (
          <p className="text-meta leading-snug text-muted-foreground [text-wrap:pretty]">{limits.missing}</p>
        )}
        {noReading && agent === "claude-code" && (!fetch || fetch.source === "off") && <StatusLineSetup withCopy />}
        {arranging ? (
          <SortableCards
            level="bar"
            reveal="always"
            className="flex flex-col gap-2.5"
            items={limits.windows.map((w) => ({ key: w.key, node: meter(w) }))}
            onReorder={bars.reorder}
            onHide={bars.hide}
          />
        ) : (
          limits.windows.map((w) => <div key={w.key}>{meter(w)}</div>)
        )}
        <HiddenBars hidden={bars.hidden} onShow={bars.show} />
        {bars.error && <p className="text-fine text-destructive-ink">{bars.error}</p>}
        {limits.resets && <p className="tnum text-fine text-muted-foreground">{limits.resets}</p>}
        {limits.stale && <p className="text-fine text-muted-foreground">{limits.stale}</p>}
        {limits.gemini_setup && <GeminiConnect setup={limits.gemini_setup} onCheck={refreshSide} />}
      </div>
    </Card>
  );
}

/**
 * Gemini's quota while the Gemini app is closed: a neutral note (nothing is broken) and
 * a short "Connect CLI" guide, so Yardmaster can read the quota through the agy CLI that
 * ships with the app. The facts (reason, command) come from Rust.
 */
export function GeminiConnect({ setup, onCheck }: { setup: GeminiSetup; onCheck: () => void }) {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 1800);
    return () => clearTimeout(t);
  }, [copied]);
  const command = setup.command;
  const copy = () => {
    if (command === null) return;
    copyText(command)
      .then(() => setCopied(true))
      .catch(() => setCopied(false));
  };
  return (
    <div className="flex flex-col gap-1.5">
      <p className="text-meta leading-snug text-muted-foreground [text-wrap:pretty]">
        {t("usage.gemini.note")}
      </p>
      <div>
        <Button size="sm" onClick={() => setOpen((o) => !o)}>
          {t("usage.gemini.connectCli")}
        </Button>
      </div>
      {open && (
        <ol className="flex flex-col gap-1.5 rounded-sm bg-muted px-2.5 py-2 text-meta leading-snug text-soft-foreground">
          {setup.reason === "signed_out" && command !== null ? (
            <>
              <li className="flex flex-col gap-1">
                <span>{t("usage.gemini.step1Terminal")}</span>
                <span className="flex items-center justify-between gap-2">
                  <span className="min-w-0 break-all font-mono text-fine text-foreground">{command}</span>
                  <Button size="sm" variant="secondary" onClick={copy} title={t("usage.gemini.copyCommand")}>
                    {copied ? t("usage.gemini.copied") : t("usage.gemini.copy")}
                  </Button>
                </span>
              </li>
              <li>{t("usage.gemini.step2SignIn")}</li>
              <li className="flex items-center gap-2">
                <span>{t("usage.gemini.step3")}</span>
                <Button size="sm" variant="secondary" onClick={onCheck}>
                  {t("usage.gemini.checkAgain")}
                </Button>
              </li>
            </>
          ) : (
            <>
              <li>
                {t("usage.gemini.step1Install")}
              </li>
              <li className="flex items-center gap-2">
                <span>{t("usage.gemini.step2")}</span>
                <Button size="sm" variant="secondary" onClick={onCheck}>
                  {t("usage.gemini.checkAgain")}
                </Button>
              </li>
            </>
          )}
        </ol>
      )}
    </div>
  );
}

/**
 * Calm sign-in guide for Claude Code when OAuth tokens were cleared (signed out) or no
 * sign-in was found, shown in place of a red error wall.
 */
export function ClaudeSignIn({ setup, onCheck }: { setup: ClaudeSetup; onCheck: () => void }) {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 1800);
    return () => clearTimeout(t);
  }, [copied]);
  const command = "claude auth login";
  const copy = () => {
    copyText(command)
      .then(() => setCopied(true))
      .catch(() => setCopied(false));
  };
  return (
    <div className="flex flex-col gap-1.5">
      <p className="text-meta leading-snug text-muted-foreground [text-wrap:pretty]">
        {setup === "signed_out"
          ? t("usage.claude.signedOutNote")
          : t("usage.claude.noSignInNote")}
      </p>
      <div>
        <Button size="sm" onClick={() => setOpen((o) => !o)}>
          {t("usage.claude.signIn")}
        </Button>
      </div>
      {open && (
        <ol className="flex flex-col gap-1.5 rounded-sm bg-muted px-2.5 py-2 text-meta leading-snug text-soft-foreground">
          <li className="flex flex-col gap-1">
            <span>{t("usage.claude.step1Terminal")}</span>
            <span className="flex items-center justify-between gap-2">
              <span className="min-w-0 break-all font-mono text-fine text-foreground">{command}</span>
              <Button size="sm" variant="secondary" onClick={copy} title={t("usage.claude.copyCommand")}>
                {copied ? t("usage.claude.copied") : t("usage.claude.copy")}
              </Button>
            </span>
          </li>
          <li>{t("usage.claude.step2SignIn")}</li>
          <li className="flex items-center gap-2">
            <span>{t("usage.claude.step3")}</span>
            <Button size="sm" variant="secondary" onClick={onCheck}>
              {t("usage.claude.checkAgain")}
            </Button>
          </li>
        </ol>
      )}
    </div>
  );
}
