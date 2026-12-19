import { type ReactNode, useEffect, useRef, useState } from "react";
import { setPanelOpacityPreview } from "../hooks/useAppearance";
import { usePointerReorder } from "../hooks/usePointerReorder";
import { LOCALES, pickerLocales, resolveLanguage, t as tt, useT } from "../i18n";
import { keyCap } from "../lib/keys";
import { IS_WINDOWS } from "./RelayGuide";
import { StatusLineSetup } from "./StatusLineSetup";
import { fetchedLabel, usePriceStatus } from "./PricesSheet";
import {
  appVersion,
  autostartEnabled,
  autoCleanInclude,
  autoCleanStatus,
  checkReclaimRoot,
  claudeLimitsStatus,
  copyText,
  limitsRelay,
  openInBrowser,
  menuBarPreview,
  patchSettings,
  refreshPrices,
  setAutostart,
  setPricesEnabled,
  setClaudeSessionKey,
  setCursorCookie,
  setGeminiCookie,
  vendorLimitsStatus,
} from "../lib/ipc";
import {
  PANEL_OPACITY,
  WINDOW_HEIGHT,
  WINDOW_WIDTH,
  type Accent,
  type AppSettings,
  type AppVersion,
  type AutoCleanStatus,
  type ClaudeFetchStatus,
  type CursorLimitsSource,
  type LimitsSource,
  type ConfigPayload,
  type MenuBarPreview,
  type MenuModule,
  type MenuSlot,
  type PriceStatus,
  type RelayStatus,
  type SlotStyle,
  type VendorFetchStatus,
} from "../types";
import { Icon, Mark } from "./icons";
import { Button, Field, IconButton, Kbd, Segmented, Slider, Stepper, Swatches, Switch } from "./ui";

interface Props {
  payload: ConfigPayload;
  /** The popover's way back to the list; the main window switches tabs instead. */
  onClose?: () => void;
}

const TRANSLATING_URL = "https://github.com/bartan34/yardmaster/blob/main/docs/translating.md";

type Tab = "general" | "appearance" | "menubar" | "keys";

/** The accent swatches; call while rendering so the names follow the language. */
function accentOptions(): { value: Accent; color: string; title: string }[] {
  return [
    { value: "amber", color: "oklch(72% 0.16 65)", title: tt("settings.accent.amber") },
    { value: "blue", color: "oklch(66% 0.16 250)", title: tt("settings.accent.blue") },
    { value: "green", color: "oklch(66% 0.15 150)", title: tt("settings.accent.green") },
    { value: "violet", color: "oklch(66% 0.16 300)", title: tt("settings.accent.violet") },
    { value: "rose", color: "oklch(66% 0.17 10)", title: tt("settings.accent.rose") },
    { value: "teal", color: "oklch(68% 0.13 195)", title: tt("settings.accent.teal") },
    { value: "graphite", color: "oklch(60% 0 0)", title: tt("settings.accent.graphite") },
  ];
}

export function Settings({ payload, onClose }: Props) {
  const { t } = useT();
  const settings = payload.config.app;
  const [tab, setTab] = useState<Tab>("general");
  const [problem, setProblem] = useState<string | null>(null);

  const save: Save = (patch) => {
    setProblem(null);
    return patchSettings(patch)
      .then(() => true)
      .catch((e: unknown) => {
        setProblem(String(e));
        return false;
      });
  };

  return (
    <main className="scroll rise flex-1 overflow-y-auto px-3 pb-3">
      <div className="flex items-center justify-between pt-1 pb-2">
        <h2 className="text-title font-semibold tracking-[-0.01em] text-foreground">{t("settings.title")}</h2>
        {onClose && <Button onClick={onClose}>{t("settings.done")}</Button>}
      </div>
      <div className="flex justify-center pb-1">
        <Segmented<Tab>
          label={t("settings.sectionLabel")}
          value={tab}
          onChange={setTab}
          options={[
            { value: "general", label: t("settings.tab.general") },
            { value: "appearance", label: t("settings.tab.appearance") },
            { value: "menubar", label: t("settings.tab.menubar") },
            { value: "keys", label: t("settings.tab.keys") },
          ]}
        />
      </div>

      {problem && <Problem>{problem}</Problem>}

      {tab === "general" && <General settings={settings} save={save} />}
      {tab === "appearance" && <Appearance settings={settings} save={save} />}
      {tab === "menubar" && <MenuBar settings={settings} save={save} />}
      {tab === "keys" && <Keys payload={payload} />}
    </main>
  );
}

type Save = (patch: Partial<AppSettings> | ((current: AppSettings) => Partial<AppSettings>)) => Promise<boolean>;

function General({ settings, save }: { settings: AppSettings; save: Save }) {
  const { t } = useT();
  const [shortcut, setShortcut] = useState(settings.shortcut ?? "");
  const [autostart, setAutostartState] = useState<boolean | null>(null);
  const [autostartError, setAutostartError] = useState<string | null>(null);
  const [build, setBuild] = useState<AppVersion | null>(null);

  useEffect(() => {
    appVersion()
      .then(setBuild)
      .catch(() => setBuild(null));
  }, []);

  useEffect(() => {
    setShortcut(settings.shortcut ?? "");
  }, [settings.shortcut]);

  useEffect(() => {
    autostartEnabled()
      .then(setAutostartState)
      .catch((e: unknown) => setAutostartError(String(e)));
  }, []);

  const applyShortcut = () => {
    const next = shortcut.trim() === "" ? null : shortcut.trim();
    if (next !== settings.shortcut) void save({ shortcut: next });
  };

  const toggleAutostart = (next: boolean) => {
    setAutostartError(null);
    setAutostart(next)
      .then(() => setAutostartState(next))
      .catch((e: unknown) => setAutostartError(String(e)));
  };

  return (
    <div className="rise">
      <Section title={t("settings.shortcut.title")}>
        <div className="flex items-center gap-2">
          <input
            type="text"
            value={shortcut}
            onChange={(e) => setShortcut(e.target.value)}
            onBlur={applyShortcut}
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.key === "Enter") (e.target as HTMLInputElement).blur();
            }}
            placeholder={t("settings.shortcut.disabled")}
            spellCheck={false}
            className="h-7 flex-1 rounded-sm bg-muted px-2 font-mono text-ui text-foreground outline-none transition-[background-color,box-shadow] duration-150 placeholder:text-muted-foreground focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
          />
          <span className="text-fine text-muted-foreground">{t("settings.shortcut.toggles")}</span>
        </div>
        <p className="text-fine leading-snug text-muted-foreground">
          {t("settings.shortcut.hint")}
        </p>
      </Section>

      <Section title={t("settings.notifications.title")}>
        <Switch
          label={t("settings.notifications.newPort")}
          hint={t("settings.notifications.newPortHint")}
          checked={settings.notify_new_ports}
          onChange={(v) => void save({ notify_new_ports: v })}
        />
        <Switch
          label={t("settings.notifications.orphan")}
          hint={t("settings.notifications.orphanHint")}
          checked={settings.notify_orphans}
          onChange={(v) => void save({ notify_orphans: v })}
        />
        <Switch
          label={t("settings.notifications.agent")}
          hint={t("settings.notifications.agentHint")}
          checked={settings.notify_agents}
          onChange={(v) => void save({ notify_agents: v })}
        />
        <Switch
          label={t("settings.notifications.quota")}
          hint={t("settings.notifications.quotaHint")}
          checked={settings.notify_quota}
          onChange={(v) => void save({ notify_quota: v })}
        />
      </Section>

      <Section title={t("settings.hygiene.title")}>
        <Field
          label={t("settings.hygiene.scan")}
          hint={t("settings.hygiene.scanHint")}
          stack
        >
          <Segmented
            label={t("settings.hygiene.scan")}
            value={settings.hygiene_scan}
            onChange={(v) => void save({ hygiene_scan: v })}
            options={[
              { value: "off", label: t("settings.off") },
              { value: "six_hours", label: t("settings.hygiene.sixHours") },
              { value: "daily", label: t("settings.hygiene.daily") },
              { value: "weekly", label: t("settings.hygiene.weekly") },
            ]}
          />
        </Field>
        <Switch
          label={t("settings.hygiene.notify")}
          hint={t("settings.hygiene.notifyHint")}
          checked={settings.notify_hygiene}
          disabled={settings.hygiene_scan === "off"}
          onChange={(v) => void save({ notify_hygiene: v })}
        />
      </Section>

      <ReclaimSettings settings={settings} save={save} />

      <LimitsSettings settings={settings} save={save} />

      <ClaudeLimits />

      <PricesSettings />

      <Section title={t("settings.list.title")}>
        <Switch
          label={t("settings.list.showHidden")}
          checked={settings.show_hidden}
          onChange={(v) => void save({ show_hidden: v })}
        />
      </Section>

      <Section title={t("settings.startup.title")}>
        <Switch
          label={t("settings.startup.login")}
          checked={autostart ?? false}
          disabled={autostart === null}
          onChange={toggleAutostart}
        />
        {autostartError && <Problem>{autostartError}</Problem>}
      </Section>

      <Section title={t("settings.whatIsThis.title")}>
        <Field label={t("settings.whatIsThis.ask")} hint={t("settings.whatIsThis.askHint")} stack>
          <Segmented
            label={t("settings.whatIsThis.assistant")}
            value={settings.assistant}
            onChange={(v) => void save({ assistant: v })}
            options={[
              { value: "claude", label: "Claude" },
              { value: "chatgpt", label: "ChatGPT" },
              { value: "perplexity", label: "Perplexity" },
            ]}
          />
        </Field>
        <Field label={t("settings.whatIsThis.searchWith")} stack>
          <Segmented
            label={t("settings.whatIsThis.searchEngine")}
            value={settings.search_engine}
            onChange={(v) => void save({ search_engine: v })}
            options={[
              { value: "duckduckgo", label: "DuckDuckGo" },
              { value: "google", label: "Google" },
              { value: "kagi", label: "Kagi" },
            ]}
          />
        </Field>
      </Section>

      {build && (
        <p className="border-t border-border py-3 text-meta text-muted-foreground">
          {t("settings.buildLine", { version: build.version, build: build.build })}
        </p>
      )}
    </div>
  );
}

/** The hint under a limits source; call while rendering. */
function sourceHint(source: LimitsSource): string {
  switch (source) {
    case "auto":
      return IS_WINDOWS ? tt("settings.limits.hint.autoWin") : tt("settings.limits.hint.auto");
    case "oauth":
      return tt("settings.limits.hint.oauth");
    case "cli":
      return tt("settings.limits.hint.cli");
    case "web":
      return tt("settings.limits.hint.web");
    case "off":
      return tt("settings.limits.hint.off");
  }
}

/** Where Claude Code's limits come from and how the limits are shown. Rust fetches; this only picks. */
function LimitsSettings({ settings, save }: { settings: AppSettings; save: Save }) {
  const { t, rich } = useT();
  const [status, setStatus] = useState<ClaudeFetchStatus | null>(null);
  const [statusError, setStatusError] = useState<string | null>(null);

  const load = () => {
    claudeLimitsStatus()
      .then(setStatus)
      .catch((e: unknown) => setStatusError(String(e)));
  };
  useEffect(load, []);

  const source = settings.claude_limits_source;
  return (
    <Section title={t("settings.limits.title")}>
      <Field label={t("settings.limits.claudeSource")} hint={sourceHint(source)} stack>
        <Segmented
          label={t("settings.limits.claudeSourceLabel")}
          value={source}
          onChange={(v) => void save({ claude_limits_source: v }).then((ok) => { if (ok) load(); })}
          options={[
            { value: "auto", label: t("settings.limits.auto"), title: t("settings.limits.recommended") },
            { value: "oauth", label: "OAuth" },
            // The CLI source needs `script` (macOS, Linux); Windows has none.
            ...(IS_WINDOWS ? [] : [{ value: "cli" as const, label: "CLI" }]),
            { value: "web", label: t("settings.limits.web") },
            { value: "off", label: t("settings.limits.statusLineOnly") },
          ]}
        />
      </Field>
      <ClaudeFolderField settings={settings} save={save} />
      {status?.keychain && <KeychainField settings={settings} save={save} />}
      <Field label={t("settings.limits.refresh")} stack>
        <Segmented
          label={t("settings.limits.refreshLabel")}
          value={settings.limits_refresh}
          onChange={(v) => void save({ limits_refresh: v })}
          options={[
            { value: "manual", label: t("settings.limits.manual") },
            { value: "one_minute", label: t("settings.limits.min", { count: 1 }) },
            { value: "two_minutes", label: t("settings.limits.min", { count: 2 }) },
            { value: "five_minutes", label: t("settings.limits.min", { count: 5 }) },
            { value: "fifteen_minutes", label: t("settings.limits.min", { count: 15 }) },
            { value: "thirty_minutes", label: t("settings.limits.min", { count: 30 }) },
          ]}
        />
      </Field>
      <Field label={t("settings.limits.show")}>
        <Segmented
          label={t("settings.limits.showLabel")}
          value={settings.limits_show}
          onChange={(v) => void save({ limits_show: v })}
          options={[
            { value: "used", label: t("settings.limits.used") },
            { value: "left", label: t("settings.limits.left") },
          ]}
        />
      </Field>
      <Field label={t("settings.limits.resetTime")}>
        <Segmented
          label={t("settings.limits.resetStyle")}
          value={settings.reset_style}
          onChange={(v) => void save({ reset_style: v })}
          options={[
            { value: "countdown", label: t("settings.limits.countdown") },
            { value: "clock", label: t("settings.limits.clock") },
          ]}
        />
      </Field>
      <Switch
        label={t("settings.limits.pace")}
        hint={t("settings.limits.paceHint")}
        checked={settings.show_pace}
        onChange={(v) => void save({ show_pace: v })}
      />
      {(source === "web" || source === "auto") && (
        <PastedSecret
          label={t("settings.limits.sessionKey")}
          placeholder="sessionKey"
          saved={status?.session_key_saved === true}
          store={setClaudeSessionKey}
          onSaved={load}
        >
          {t("settings.limits.sessionKeyHelp")}
        </PastedSecret>
      )}
      {status && (
        <p className="text-fine leading-snug text-muted-foreground">
          {t("settings.limits.status", {
            cli: status.cli_found ? t("settings.limits.found") : t("settings.limits.notFound"),
            signin: status.credentials_file
              ? t("settings.limits.signinFile")
              : status.keychain
                ? t("settings.limits.signinKeychain")
                : t("settings.limits.signinNone"),
          })}
          {!status.credentials_file && !status.keychain && (
            <>
              {". "}
              {rich("settings.limits.signinFix", {}, { m: (s) => <span className="font-mono">{s}</span> })}
            </>
          )}
        </p>
      )}
      {statusError && <Problem>{statusError}</Problem>}
      <OtherVendorLimits settings={settings} save={save} keychainShown={status?.keychain === true} />
    </Section>
  );
}

/**
 * One Keychain setting for every sign-in Yardmaster may read there: Claude Code's, and
 * the key Cursor encrypts its sign-in with. Shown once, by whichever source needs it.
 */
function KeychainField({ settings, save }: { settings: AppSettings; save: Save }) {
  const { t } = useT();
  return (
    <Field
      label={t("settings.keychain.title")}
      hint={t("settings.keychain.hint")}
      stack
    >
      <Segmented
        label={t("settings.keychain.title")}
        value={settings.keychain_access}
        onChange={(v) => void save({ keychain_access: v })}
        options={[
          { value: "never", label: t("settings.keychain.never") },
          { value: "on_click", label: t("settings.keychain.onOpen") },
          { value: "always", label: t("settings.keychain.always") },
        ]}
      />
    </Field>
  );
}

/** The hint under the Cursor source; call while rendering. */
function cursorHint(source: CursorLimitsSource): string {
  switch (source) {
    case "off":
      return tt("settings.cursor.hint.off");
    case "app":
      return tt("settings.cursor.hint.app");
    case "cookie":
      return tt("settings.cursor.hint.cookie");
  }
}

/**
 * Cursor's plan usage, Gemini's quota (the Gemini app, gemini.google.com) and Codex's
 * free limit resets: all live only on the vendor's side, so all are off until picked here. Rust fetches (`vendor_fetch`); this only picks.
 */
function OtherVendorLimits({
  settings,
  save,
  keychainShown,
}: {
  settings: AppSettings;
  save: Save;
  /** The Claude Code fields already show the Keychain setting. */
  keychainShown: boolean;
}) {
  const { t } = useT();
  const [status, setStatus] = useState<VendorFetchStatus | null>(null);
  const [statusError, setStatusError] = useState<string | null>(null);
  const load = () => {
    vendorLimitsStatus()
      .then(setStatus)
      .catch((e: unknown) => setStatusError(String(e)));
  };
  useEffect(load, []);

  const cursor = settings.cursor_limits_source;
  return (
    <>
      <Field label={t("settings.cursor.source")} hint={cursorHint(cursor)} stack>
        <Segmented
          label={t("settings.cursor.sourceLabel")}
          value={cursor}
          onChange={(v) => void save({ cursor_limits_source: v }).then((ok) => { if (ok) load(); })}
          options={[
            { value: "off", label: t("settings.off") },
            { value: "app", label: t("settings.cursor.app") },
            { value: "cookie", label: t("settings.cursor.cookie") },
          ]}
        />
      </Field>
      {cursor === "app" && status && !status.cursor_app_found && (
        <p className="text-fine leading-snug text-muted-foreground">{t("settings.cursor.notFound")}</p>
      )}
      {cursor === "app" && status?.cursor_keychain && !keychainShown && <KeychainField settings={settings} save={save} />}
      {cursor === "cookie" && (
        <PastedSecret
          label={t("settings.cursor.cookieLabel")}
          placeholder="WorkosCursorSessionToken"
          saved={status?.cursor_cookie_saved === true}
          store={setCursorCookie}
          onSaved={load}
        >
          {t("settings.cursor.cookieHelp")}
        </PastedSecret>
      )}
      <Switch
        label={t("settings.gemini.app")}
        hint={
          status && !status.gemini_app_found
            ? t("settings.gemini.appNotFound")
            : t("settings.gemini.appHint")
        }
        checked={settings.gemini_local_limits || settings.gemini_cli_limits}
        onChange={(v) => void save({ gemini_local_limits: v, gemini_cli_limits: v }).then((ok) => { if (ok) load(); })}
      />
      <Switch
        label="gemini.google.com"
        hint={t("settings.gemini.webHint")}
        checked={settings.gemini_web_limits}
        onChange={(v) => void save({ gemini_web_limits: v }).then((ok) => { if (ok) load(); })}
      />
      {settings.gemini_web_limits && (
        <PastedSecret
          label={t("settings.gemini.cookieLabel")}
          placeholder="SID=…; __Secure-1PSID=…"
          saved={status?.gemini_cookie_saved === true}
          store={setGeminiCookie}
          onSaved={load}
        >
          {t("settings.gemini.cookieHelp")}
        </PastedSecret>
      )}
      <Switch
        label={t("settings.codex.resets")}
        hint={
          status && !status.codex_signed_in
            ? t("settings.codex.noSignin")
            : t("settings.codex.resetsHint")
        }
        checked={settings.codex_resets}
        onChange={(v) => void save({ codex_resets: v }).then((ok) => { if (ok) load(); })}
      />
      {statusError && <Problem>{statusError}</Problem>}
    </>
  );
}

/**
 * Settings → Prices: the opt-in API-price estimates in Usage. The switch goes through
 * its own command (turning on downloads the rate table at once), not `save`.
 */
function PricesSettings() {
  const { t, lang } = useT();
  const [status, setStatus, statusError] = usePriceStatus();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = (work: () => Promise<PriceStatus>) => {
    setBusy(true);
    setError(null);
    work()
      .then(setStatus)
      .catch((e: unknown) => setError(String(e)))
      .finally(() => setBusy(false));
  };
  const working = busy || (status?.refreshing ?? false);
  const problem = error ?? statusError ?? status?.error ?? null;
  return (
    <Section title={t("settings.prices.title")}>
      <Switch
        label={t("settings.prices.switch")}
        hint={t("settings.prices.hint")}
        checked={status?.enabled ?? false}
        disabled={!status || working}
        onChange={(v) => run(() => setPricesEnabled(v))}
      />
      {status?.enabled && (
        <Field
          label={
            working
              ? t("settings.prices.downloading")
              : status.fetched_ms
                ? t("settings.prices.updated", { when: fetchedLabel(status.fetched_ms, lang), count: status.entries })
                : t("settings.prices.none")
          }
        >
          <Button size="sm" onClick={() => run(refreshPrices)} disabled={working}>
            {t("settings.prices.update")}
          </Button>
        </Field>
      )}
      {problem && <Problem>{problem}</Problem>}
    </Section>
  );
}

/** The Claude Code folder, for a custom `CLAUDE_CONFIG_DIR` a Dock or Finder launch cannot see. */
function ClaudeFolderField({ settings, save }: { settings: AppSettings; save: Save }) {
  const { t, rich } = useT();
  const saved = settings.claude_config_dir ?? "";
  const [value, setValue] = useState(saved);
  useEffect(() => setValue(saved), [saved]);
  const commit = () => {
    const next = value.trim();
    if (next !== saved) void save({ claude_config_dir: next === "" ? null : next });
  };
  return (
    <Field label={t("settings.folder.title")} hint={t("settings.folder.hint")} stack>
      <input
        value={value}
        onChange={(e) => setValue(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Enter") e.currentTarget.blur();
        }}
        placeholder="~/.claude"
        autoComplete="off"
        spellCheck={false}
        aria-label={t("settings.folder.title")}
        className="h-7 min-w-0 rounded-sm bg-muted px-2 font-mono text-ui text-foreground outline-none transition-[background-color,box-shadow] duration-150 placeholder:text-muted-foreground focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
      />
      <p className="text-fine leading-snug text-muted-foreground">
        {rich("settings.folder.help", {}, { m: (s) => <span className="font-mono">{s}</span> })}
      </p>
    </Field>
  );
}

/** A pasted session secret: held in the field only until Save, never shown again. */
function PastedSecret({
  label,
  placeholder,
  saved,
  store,
  onSaved,
  children,
}: {
  label: string;
  placeholder: string;
  saved: boolean;
  store: (value: string | null) => Promise<void>;
  onSaved: () => void;
  children: ReactNode;
}) {
  const { t } = useT();
  const [value, setValue] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = (next: string | null) => {
    setError(null);
    setBusy(true);
    store(next)
      .then(() => {
        setValue("");
        onSaved();
      })
      .catch((e: unknown) => setError(String(e)))
      .finally(() => setBusy(false));
  };

  return (
    <Field label={label} hint={saved ? t("settings.secret.saved") : t("settings.secret.notSet")} stack>
      <div className="flex items-center gap-2">
        <input
          type="password"
          value={value}
          onChange={(e) => setValue(e.target.value)}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "Enter" && !busy && value.trim() !== "") submit(value.trim());
          }}
          placeholder={placeholder}
          autoComplete="off"
          spellCheck={false}
          aria-label={label}
          className="h-7 min-w-0 flex-1 rounded-sm bg-muted px-2 font-mono text-ui text-foreground outline-none transition-[background-color,box-shadow] duration-150 placeholder:text-muted-foreground focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
        />
        <Button variant="secondary" disabled={busy || value.trim() === ""} onClick={() => submit(value.trim())}>
          {t("settings.save")}
        </Button>
        {saved && (
          <Button disabled={busy} onClick={() => submit(null)}>
            {t("settings.remove")}
          </Button>
        )}
      </div>
      <p className="text-fine leading-snug text-muted-foreground">{children}</p>
      {error && <Problem>{error}</Problem>}
    </Field>
  );
}

/**
 * Claude Code hands its plan limits only to the statusLine command: the user adds one
 * line to their own statusLine script, or lets "Set up" add it (`StatusLineSetup`).
 */
function ClaudeLimits() {
  const { t, rich } = useT();
  const [relay, setRelay] = useState<RelayStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<"line" | "command" | null>(null);

  useEffect(() => {
    limitsRelay()
      .then(setRelay)
      .catch((e: unknown) => setError(String(e)));
  }, []);

  const copy = (which: "line" | "command", text: string) => {
    copyText(text)
      .then(() => setCopied(which))
      .catch((e: unknown) => setError(String(e)));
  };

  return (
    <Section
      title={t("settings.statusLine.title")}
      trailing={
        relay && (
          <span className={`text-fine ${relay.connected ? "text-soft-foreground" : "text-muted-foreground"}`}>{relay.last}</span>
        )
      }
    >
      <p className="text-fine leading-snug text-muted-foreground">
        {rich("settings.statusLine.intro", {}, { m: (s) => <Mono>{s}</Mono> })}
      </p>
      {relay && (
        <>
          <Snippet text={relay.script_line} copied={copied === "line"} onCopy={() => copy("line", relay.script_line)} />
          <p className="text-fine leading-snug text-muted-foreground">
            {rich("settings.statusLine.noLine", {}, { m: (s) => <Mono>{s}</Mono> })}
          </p>
          <Snippet text={relay.command} copied={copied === "command"} onCopy={() => copy("command", relay.command)} />
        </>
      )}
      <StatusLineSetup withCopy={false} />
      {error && <Problem>{error}</Problem>}
    </Section>
  );
}

function Snippet({ text, copied, onCopy }: { text: string; copied: boolean; onCopy: () => void }) {
  const { t } = useT();
  return (
    <div className="flex items-start gap-2 rounded-sm bg-muted px-2 py-1.5">
      <code className="min-w-0 flex-1 font-mono text-fine leading-snug break-all text-soft-foreground select-text">{text}</code>
      <Button onClick={onCopy}>{copied ? t("settings.relay.copied") : t("settings.copy")}</Button>
    </div>
  );
}

function Appearance({ settings, save }: { settings: AppSettings; save: Save }) {
  const { t } = useT();
  const [opacity, setOpacity] = useState(settings.panel_opacity);
  useEffect(() => setOpacity(settings.panel_opacity), [settings.panel_opacity]);
  useEffect(() => () => setPanelOpacityPreview(null), []);

  const previewOpacity = (v: number) => {
    setOpacity(v);
    setPanelOpacityPreview(v);
  };

  // The saved language may be one the picker no longer offers; keep showing it as chosen.
  const offered = pickerLocales();
  const saved = settings.language;
  const languageOptions: { value: string; label: string }[] = [
    { value: "system", label: t("settings.language.system", { name: LOCALES.find((l) => l.code === resolveLanguage("system"))?.native ?? "English" }) },
    ...offered.map((l) => ({ value: l.code, label: l.native })),
  ];
  if (saved !== "system" && !offered.some((l) => l.code === saved)) {
    languageOptions.push({ value: saved, label: LOCALES.find((l) => l.code === saved)?.native ?? saved });
  }
  const resolved = resolveLanguage(saved);

  return (
    <div className="rise">
      <Section title={t("settings.language.title")}>
        <Field label={t("settings.language.label")}>
          <Segmented<string>
            label={t("settings.language.title")}
            value={saved}
            onChange={(v) => void save({ language: v })}
            options={languageOptions}
            overflow="menu"
          />
        </Field>
        <p className="text-fine leading-snug text-muted-foreground">
          <button
            type="button"
            onClick={() => void openInBrowser(TRANSLATING_URL).catch(() => undefined)}
            className="rounded-sm text-primary-ink underline-offset-2 hover:underline"
          >
            {t("settings.language.help")}
          </button>
        </p>
        {resolved !== "en" && <p className="text-fine leading-snug text-muted-foreground">{t("settings.language.coreNote")}</p>}
      </Section>

      <Section title={t("settings.theme.title")}>
        <Field label={t("settings.theme.scheme")}>
          <Segmented
            label={t("settings.theme.label")}
            value={settings.theme}
            onChange={(v) => void save({ theme: v })}
            options={[
              { value: "system", label: <Labelled icon={<Icon.Monitor />}>{t("settings.theme.system")}</Labelled> },
              { value: "light", label: <Labelled icon={<Icon.Sun />}>{t("settings.theme.light")}</Labelled> },
              { value: "dark", label: <Labelled icon={<Icon.Moon />}>{t("settings.theme.dark")}</Labelled> },
            ]}
          />
        </Field>
        <Field label={t("settings.accent.title")} hint={t("settings.accent.hint")}>
          <Swatches label={t("settings.accent.label")} value={settings.accent} options={accentOptions()} onChange={(v) => void save({ accent: v })} />
        </Field>
        <Field label={t("settings.opacity.title")} hint={t("settings.opacity.hint")}>
          <Slider
            label={t("settings.opacity.label")}
            min={PANEL_OPACITY.min}
            max={PANEL_OPACITY.max}
            value={opacity}
            onChange={previewOpacity}
            onCommit={(v) => {
              if (v !== settings.panel_opacity) {
                void save({ panel_opacity: v }).finally(() => setPanelOpacityPreview(null));
              } else {
                setPanelOpacityPreview(null);
              }
            }}
            format={(v) => `${v}%`}
          />
        </Field>
      </Section>

      <Section title={t("settings.text.title")}>
        <Field label={t("settings.text.size")}>
          <Segmented
            label={t("settings.text.sizeLabel")}
            value={settings.text_size}
            onChange={(v) => void save({ text_size: v })}
            options={[
              { value: "small", label: t("settings.text.small") },
              { value: "medium", label: t("settings.text.default") },
              { value: "large", label: t("settings.text.large") },
            ]}
          />
        </Field>
        <Field label={t("settings.text.weight")} hint={t("settings.text.weightHint")}>
          <Segmented
            label={t("settings.text.weightLabel")}
            value={settings.text_weight}
            onChange={(v) => void save({ text_weight: v })}
            options={[
              { value: "light", label: <span className="font-normal">{t("settings.text.light")}</span> },
              { value: "regular", label: <span className="font-medium">{t("settings.text.regular")}</span> },
              { value: "bold", label: <span className="font-semibold">{t("settings.text.bold")}</span> },
            ]}
          />
        </Field>
      </Section>

      <Section title={t("settings.agents.title")}>
        <Switch
          label={t("settings.agents.colour")}
          hint={t("settings.agents.colourHint")}
          checked={settings.colored_agent_icons}
          onChange={(v) => void save({ colored_agent_icons: v })}
        />
      </Section>

      <Section
        title={t("settings.window.title")}
        trailing={
          (settings.window_width !== WINDOW_WIDTH.default || settings.window_height !== WINDOW_HEIGHT.default) && (
            <Button
              size="sm"
              onClick={() => void save({ window_width: WINDOW_WIDTH.default, window_height: WINDOW_HEIGHT.default })}
            >
              {t("settings.window.reset")}
            </Button>
          )
        }
      >
        <Field label={t("settings.window.width")}>
          <Stepper
            label={t("settings.window.widthLabel")}
            min={WINDOW_WIDTH.min}
            max={WINDOW_WIDTH.max}
            step={20}
            unit="px"
            value={settings.window_width}
            onChange={(v) => void save({ window_width: v })}
          />
        </Field>
        <Field label={t("settings.window.height")}>
          <Stepper
            label={t("settings.window.heightLabel")}
            min={WINDOW_HEIGHT.min}
            max={WINDOW_HEIGHT.max}
            step={20}
            unit="px"
            value={settings.window_height}
            onChange={(v) => void save({ window_height: v })}
          />
        </Field>
        <p className="text-fine leading-snug text-muted-foreground">
          {t("settings.window.hint", {
            wmin: WINDOW_WIDTH.min,
            wmax: WINDOW_WIDTH.max,
            hmin: WINDOW_HEIGHT.min,
            hmax: WINDOW_HEIGHT.max,
          })}
        </p>
      </Section>

      <Section title={t("settings.mainWindow.title")}>
        <Switch
          label={t("settings.mainWindow.sidebar")}
          hint={t("settings.mainWindow.sidebarHint")}
          checked={settings.sidebar_pinned}
          onChange={(v) => void save({ sidebar_pinned: v })}
        />
      </Section>
    </div>
  );
}

/** What each module is and which styles it takes; call while rendering so the words follow the language. */
function moduleInfo(module: MenuModule): { name: string; hint: string; styles: SlotStyle[] } {
  switch (module) {
    case "mark":
      return { name: tt("settings.module.mark.name"), hint: tt("settings.module.mark.hint"), styles: [] };
    case "agents":
      return { name: tt("settings.module.agents.name"), hint: tt("settings.module.agents.hint"), styles: ["text", "stacked"] };
    case "claude_limit":
      return {
        name: tt("settings.module.claude_limit.name"),
        hint: tt("settings.module.claude_limit.hint"),
        styles: ["text", "stacked", "bars", "ring"],
      };
    case "codex_limit":
      return {
        name: tt("settings.module.codex_limit.name"),
        hint: tt("settings.module.codex_limit.hint"),
        styles: ["text", "stacked", "bars", "ring"],
      };
    case "tokens":
      return { name: tt("settings.module.tokens.name"), hint: tt("settings.module.tokens.hint"), styles: ["text", "stacked"] };
    case "ports":
      return { name: tt("settings.module.ports.name"), hint: tt("settings.module.ports.hint"), styles: ["text", "stacked"] };
    case "dev_ports":
      return { name: tt("settings.module.dev_ports.name"), hint: tt("settings.module.dev_ports.hint"), styles: ["text", "stacked"] };
    case "disk":
      return { name: tt("settings.module.disk.name"), hint: tt("settings.module.disk.hint"), styles: ["text", "stacked"] };
  }
}
/** The order "Only in the panel" lists the modules. */
const MODULE_ORDER: MenuModule[] = ["mark", "agents", "claude_limit", "codex_limit", "tokens", "ports", "dev_ports", "disk"];
const styleName = (s: SlotStyle): string => tt(`settings.style.${s}`);
const styleTitle = (s: SlotStyle): string => tt(`settings.styleTitle.${s}`);

const slot = (module: MenuModule, style: SlotStyle = "stacked"): MenuSlot => ({ module, style });
/** The menu bar presets; call while rendering. */
function presets(): { name: string; title: string; slots: MenuSlot[] }[] {
  return [
    { name: tt("settings.preset.minimal"), title: tt("settings.preset.minimalTitle"), slots: [slot("mark", "text")] },
    {
      name: tt("settings.preset.agents"),
      title: tt("settings.preset.agentsTitle"),
      slots: [slot("mark", "text"), slot("agents"), slot("dev_ports")],
    },
    {
      name: tt("settings.preset.limits"),
      title: tt("settings.preset.limitsTitle"),
      slots: [slot("mark", "text"), slot("claude_limit", "bars"), slot("codex_limit", "bars")],
    },
    {
      name: tt("settings.preset.everything"),
      title: tt("settings.preset.everythingTitle"),
      slots: [slot("mark", "text"), slot("agents"), slot("claude_limit", "bars"), slot("codex_limit", "bars"), slot("tokens")],
    },
  ];
}

/** The slots the tray draws; mirrors `AppSettings::menu_bar` in `yardmaster-core`. */
function menuSlots(settings: AppSettings): MenuSlot[] {
  const list =
    settings.menu_bar ??
    [slot("mark", "text")].concat(
      settings.tray_count === "all" ? [slot("ports", "text")] : settings.tray_count === "dev" ? [slot("dev_ports", "text")] : [],
    );
  const seen = new Set<MenuModule>();
  const out = list.filter((s) => {
    const fresh = !seen.has(s.module);
    seen.add(s.module);
    return fresh;
  });
  return out.length > 0 ? out : [slot("mark", "text")];
}

const sameSlots = (a: MenuSlot[], b: MenuSlot[]) =>
  a.length === b.length && a.every((s, i) => s.module === b[i]?.module && s.style === b[i]?.style);

function MenuBar({ settings, save }: { settings: AppSettings; save: Save }) {
  const { t } = useT();
  const slots = menuSlots(settings);
  const panel = MODULE_ORDER.filter((m) => !slots.some((s) => s.module === m));
  const [preview, setPreview] = useState<MenuBarPreview | null>(null);
  const setSlots = (next: MenuSlot[]) => save({ menu_bar: next });
  const previewKey = `${JSON.stringify(slots)}:${settings.tray_icon}`;

  useEffect(() => {
    let cancelled = false;
    const load = () => {
      menuBarPreview(slots)
        .then((p) => {
          if (!cancelled) setPreview(p);
        })
        .catch(() => {
          if (!cancelled) setPreview(null);
        });
    };
    load();
    // The numbers move while Settings is open; the drawing follows them.
    const timer = window.setInterval(load, 5000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
    // `slots` is rebuilt every render; the key says when it really changed.
  }, [previewKey]);

  const shown = preview?.shown ?? slots.length;
  const cut = slots.length - shown;

  return (
    <div className="rise">
      <Section
        title={t("settings.menubar.preview")}
        trailing={
          preview && (
            <span className="tnum text-fine text-muted-foreground">{t("settings.menubar.width", { width: Math.round(preview.width / 2) })}</span>
          )
        }
      >
        <MenuBarStrip preview={preview} />
        <p className="text-fine leading-snug text-muted-foreground">
          {cut > 0
            ? t("settings.menubar.cut", { count: cut })
            : t("settings.menubar.fits")}{" "}
          {t("settings.menubar.platforms")}
        </p>
      </Section>
      <Section title={t("settings.menubar.presets")}>
        <div className="flex flex-wrap gap-1.5">
          {presets().map((p) => (
            <Button key={p.name} variant={sameSlots(p.slots, slots) ? "secondary" : "ghost"} title={p.title} onClick={() => setSlots(p.slots)}>
              {p.name}
            </Button>
          ))}
        </div>
      </Section>
      <Section title={t("settings.menubar.inBar")}>
        <SlotList slots={slots} shown={shown} onChange={setSlots} />
      </Section>
      {panel.length > 0 && (
        <Section title={t("settings.menubar.panelOnly")}>
          <ul className="flex flex-col gap-px">
            {panel.map((m) => (
              <li key={m} className="flex items-center gap-2 rounded-md px-2 py-1.5 hover:bg-muted">
                <ModuleName module={m} />
                <Button size="sm" onClick={() => setSlots([...slots, slot(m, m === "mark" ? "text" : "stacked")])}>
                  {t("settings.add")}
                </Button>
              </li>
            ))}
          </ul>
        </Section>
      )}
      <Section title={t("settings.mark.title")}>
        <Field label={t("settings.mark.shape")}>
          <Segmented
            label={t("settings.mark.shapeLabel")}
            value={settings.tray_icon}
            onChange={(v) => void save({ tray_icon: v })}
            options={[
              { value: "mark", label: <Labelled icon={<Mark size={16} />}>{t("settings.mark.mark")}</Labelled> },
              { value: "dot", label: <Labelled icon={<DotGlyph />}>{t("settings.mark.dot")}</Labelled> },
            ]}
          />
        </Field>
        <Switch
          label={t("settings.mark.pulse")}
          hint={t("settings.mark.pulseHint")}
          checked={settings.tray_pulse}
          onChange={(v) => void save({ tray_pulse: v })}
        />
        <Switch
          label={t("settings.mark.attention")}
          hint={t("settings.mark.attentionHint")}
          checked={settings.tray_attention}
          onChange={(v) => void save({ tray_attention: v })}
        />
      </Section>
      <Section title={t("settings.popover.title")}>
        <Switch
          label={t("settings.popover.nowFirst")}
          hint={t("settings.popover.nowFirstHint")}
          checked={settings.popover_now}
          onChange={(v) => void save({ popover_now: v })}
        />
      </Section>
    </div>
  );
}

function ModuleName({ module }: { module: MenuModule }) {
  useT();
  const m = moduleInfo(module);
  return (
    <div className="min-w-0 flex-1">
      <div className="text-ui text-foreground">{m.name}</div>
      <div className="text-fine leading-snug text-muted-foreground [text-wrap:pretty]">{m.hint}</div>
    </div>
  );
}

/**
 * The slots in the menu bar, in order. The grip reorders by pointer drag (not HTML5
 * drag and drop, which the WebView's file-drop handling swallows on Windows) or with the
 * arrow keys; rows past `shown` did not fit and are dimmed.
 */
function SlotList({ slots, shown, onChange }: { slots: MenuSlot[]; shown: number; onChange: (next: MenuSlot[]) => Promise<boolean> }) {
  const { t } = useT();
  const [draft, setDraft] = useState<MenuSlot[] | null>(null);
  const rows = useRef(new Map<MenuModule, HTMLLIElement>());
  const base = draft ?? slots;

  // A saved order comes back through the config event; drop the draft once it has.
  useEffect(() => {
    setDraft((d) => (d && sameSlots(d, slots) ? null : d));
  }, [slots]);

  const commit = (next: MenuSlot[]) => {
    setDraft(next);
    void onChange(next).then((ok) => {
      if (!ok) setDraft(null);
    });
  };

  const move = (module: MenuModule, by: number) => {
    const from = base.findIndex((s) => s.module === module);
    const to = from + by;
    if (from < 0 || to < 0 || to >= base.length) return;
    const next = [...base];
    const [item] = next.splice(from, 1);
    if (item) {
      next.splice(to, 0, item);
      commit(next);
    }
  };

  const { drag, startHandle } = usePointerReorder({
    count: base.length,
    targetAt: (_x, y) => {
      const moving = drag ? base[drag.from] : undefined;
      const others = moving ? base.filter((s) => s.module !== moving.module) : base;
      let at = 0;
      for (const s of others) {
        const box = rows.current.get(s.module)?.getBoundingClientRect();
        if (box && y > box.top + box.height / 2) at += 1;
      }
      return Math.min(at, base.length - 1);
    },
    onCommit: (from, to) => {
      const next = [...base];
      const [item] = next.splice(from, 1);
      if (item) {
        next.splice(to, 0, item);
        if (!sameSlots(next, slots)) commit(next);
      }
    },
  });

  const dragging = drag ? (base[drag.from]?.module ?? null) : null;
  const list = (() => {
    if (!drag || drag.from === drag.over) return base;
    const next = [...base];
    const [item] = next.splice(drag.from, 1);
    if (item) next.splice(drag.over, 0, item);
    return next;
  })();

  return (
    <ol className="flex flex-col gap-px">
      {list.map((s, i) => {
        const m = moduleInfo(s.module);
        const fits = i < shown;
        const baseIndex = base.findIndex((x) => x.module === s.module);
        return (
          <li
            key={s.module}
            ref={(el) => {
              if (el) rows.current.set(s.module, el);
              else rows.current.delete(s.module);
            }}
            className={`grid grid-cols-[20px_minmax(0,1fr)_auto] items-start gap-x-2 gap-y-1.5 rounded-md px-1 py-1.5 ${dragging === s.module ? "bg-accent" : "hover:bg-muted"} ${fits ? "" : "opacity-55"}`}
          >
            <button
              type="button"
              aria-label={t("settings.slots.move", { name: m.name })}
              title={t("settings.order.drag")}
              className="grid h-6 w-5 shrink-0 cursor-grab touch-none place-items-center rounded-sm text-muted-foreground hover:text-soft-foreground focus-visible:shadow-[0_0_0_2px_var(--primary)] focus-visible:outline-none active:cursor-grabbing"
              onPointerDown={startHandle(baseIndex)}
              onKeyDown={(e) => {
                if (e.key === "ArrowUp" || e.key === "ArrowDown") {
                  e.preventDefault();
                  e.stopPropagation();
                  move(s.module, e.key === "ArrowUp" ? -1 : 1);
                }
              }}
            >
              <GripGlyph />
            </button>
            <div className="min-w-0 pt-0.5">
              <div className="text-ui text-foreground">{m.name}</div>
              <div className="text-fine leading-snug text-muted-foreground [text-wrap:pretty]">
                {fits ? m.hint : t("settings.slots.noFit")}
              </div>
            </div>
            <IconButton label={t("settings.slots.toPanel", { name: m.name })} onClick={() => void onChange(slots.filter((x) => x.module !== s.module))}>
              <Icon.Close />
            </IconButton>
            {m.styles.length > 1 && (
              <div className="col-start-2 col-end-4">
                <Segmented<SlotStyle>
                  label={t("settings.slots.style", { name: m.name })}
                  value={m.styles.includes(s.style) ? s.style : "stacked"}
                  onChange={(style) => void onChange(slots.map((x) => (x.module === s.module ? { ...x, style } : x)))}
                  options={m.styles.map((v) => ({ value: v, label: styleName(v), title: styleTitle(v) }))}
                />
              </div>
            )}
          </li>
        );
      })}
    </ol>
  );
}

/**
 * A slice of menu bar with the item exactly as Rust draws it (`menu_bar_preview`):
 * the alpha mask painted in the panel's ink colour, at half its pixel size as macOS
 * shows a 2× template image.
 */
function MenuBarStrip({ preview }: { preview: MenuBarPreview | null }) {
  const { t } = useT();
  const canvas = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const el = canvas.current;
    const ctx = el?.getContext("2d");
    if (!el || !ctx || !preview) return;
    el.width = preview.width;
    el.height = preview.height;
    const alpha = atob(preview.alpha);
    const image = ctx.createImageData(preview.width, preview.height);
    for (let i = 0; i < alpha.length; i += 1) image.data[i * 4 + 3] = alpha.charCodeAt(i);
    ctx.putImageData(image, 0, 0);
    // Tint the mask with the ink colour, whatever form the CSS gives it in.
    ctx.globalCompositeOperation = "source-in";
    ctx.fillStyle = getComputedStyle(el).color;
    ctx.fillRect(0, 0, el.width, el.height);
    ctx.globalCompositeOperation = "source-over";
  }, [preview]);

  return (
    <div className="flex h-9 items-center justify-end gap-3 overflow-hidden rounded-sm bg-bar px-3 text-foreground">
      <span className="text-fine whitespace-nowrap text-soft-foreground">{t("settings.menubar.sampleClock")}</span>
      <span className="inline-flex items-center rounded-[5px] bg-bar-2 px-1.5 py-[3px]">
        {preview ? (
          <canvas
            ref={canvas}
            role="img"
            aria-label={preview.text || t("settings.menubar.markLabel")}
            style={{ width: preview.width / 2, height: preview.height / 2 }}
          />
        ) : (
          <span className="h-[18px] w-[18px]" />
        )}
      </span>
      <span className="h-2.5 w-4 shrink-0 rounded-[2px] bg-foreground/60" aria-hidden />
      <span className="h-2.5 w-2.5 shrink-0 rounded-full bg-foreground/60" aria-hidden />
    </div>
  );
}

function GripGlyph() {
  return (
    <svg width="10" height="14" viewBox="0 0 10 14" fill="currentColor" aria-hidden>
      {[2, 7, 12].map((y) => (
        <g key={y}>
          <circle cx="3" cy={y} r="1.2" />
          <circle cx="7" cy={y} r="1.2" />
        </g>
      ))}
    </svg>
  );
}

function DotGlyph() {
  return (
    <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor" aria-hidden>
      <circle cx="8" cy="8" r="3.5" />
    </svg>
  );
}

function Keys({ payload }: { payload: ConfigPayload }) {
  const { t, rich } = useT();
  return (
    <div className="rise">
      <Section title={t("settings.keys.title")}>
        <dl className="grid grid-cols-[auto_1fr] items-center gap-x-3 gap-y-1.5 text-meta text-soft-foreground">
          <Key keys={["↑", "↓"]} v={t("settings.keys.select")} />
          <Key keys={["↩"]} v={t("settings.keys.expand")} />
          <Key keys={["⌘", "O"]} v={t("settings.keys.open")} />
          <Key keys={["⌘", "⇧", "C"]} v={t("settings.keys.copy")} />
          <Key keys={["⌘", "P"]} v={t("settings.keys.pin")} />
          <Key keys={["⌘", "⇧", "K"]} v={t("settings.keys.stopAll")} />
          <Key keys={["⌘", "F"]} v={t("settings.keys.focus")} />
          <Key keys={["⌘", "R"]} v={t("settings.keys.rescan")} />
          <Key keys={["⌘", ","]} v={t("settings.keys.settings")} />
          <Key keys={["esc"]} v={t("settings.keys.esc")} />
        </dl>
        <p className="text-fine leading-snug text-muted-foreground">
          {rich("settings.keys.commands", {}, { m: (s) => <Mono>{s}</Mono> })}
        </p>
      </Section>

      <Section title={t("settings.configFile.title")}>
        <p className="font-mono text-fine leading-snug break-all text-muted-foreground">
          {payload.path ?? t("settings.configFile.unknown")}
        </p>
        <p className="text-fine leading-snug text-muted-foreground">
          {t("settings.configFile.help")}
        </p>
        {payload.error && <Problem>{payload.error}</Problem>}
      </Section>
    </div>
  );
}

/** Settings → Reclaim: auto clean mode, low-space threshold, the safe targets it may move, and the notices. */
function ReclaimSettings({ settings, save }: { settings: AppSettings; save: Save }) {
  const { t } = useT();
  const [status, setStatus] = useState<AutoCleanStatus | null>(null);
  const [includeError, setIncludeError] = useState<string | null>(null);
  const [showPreview, setShowPreview] = useState(false);

  const off = settings.auto_clean === "off";

  const refresh = () => {
    autoCleanStatus()
      .then(setStatus)
      .catch(() => setStatus(null));
  };
  useEffect(refresh, []);

  const saveThen = (patch: Partial<AppSettings> | ((current: AppSettings) => Partial<AppSettings>)) =>
    save(patch).then((ok) => {
      if (ok) refresh();
    });

  const setMode = (mode: AppSettings["auto_clean"]) => {
    if (settings.auto_clean === "off" && mode !== "off" && settings.auto_clean_targets.length === 0 && status) {
      const ids = status.targets.filter((x) => x.size !== null).map((x) => x.id);
      return saveThen({ auto_clean: mode, auto_clean_targets: ids });
    }
    return saveThen({ auto_clean: mode });
  };

  const toggleTarget = (id: string, on: boolean) =>
    saveThen((cur) => {
      const rest = cur.auto_clean_targets.filter((x) => x !== id);
      return { auto_clean_targets: on ? [...rest, id] : rest };
    });

  const groups = (status?.targets ?? []).reduce<{ group: string; targets: AutoCleanStatus["targets"] }[]>((acc, x) => {
    const last = acc[acc.length - 1];
    const hit = acc.find((g) => g.group === x.group) ?? last;
    if (hit && hit.group === x.group) hit.targets.push(x);
    else acc.push({ group: x.group, targets: [x] });
    return acc;
  }, []);

  return (
    <Section title={t("settings.reclaim.title")}>
      <Field label={t("settings.reclaim.measure")} stack>
        <Segmented
          label={t("settings.reclaim.measure")}
          value={settings.reclaim_scan}
          onChange={(v) => void save({ reclaim_scan: v })}
          options={[
            { value: "off", label: t("settings.off") },
            { value: "launch", label: t("settings.reclaim.atLaunch") },
            { value: "daily", label: t("settings.hygiene.daily") },
            { value: "every_6_hours", label: t("settings.hygiene.sixHours") },
          ]}
        />
        <p className="pt-1 text-fine leading-snug text-muted-foreground">
          {t("settings.reclaim.measureHint")}
        </p>
      </Field>
      <Field label={t("settings.reclaim.auto")} stack>
        <Segmented
          label={t("settings.reclaim.auto")}
          value={settings.auto_clean}
          onChange={(v) => void setMode(v)}
          options={[
            { value: "off", label: t("settings.off") },
            { value: "daily", label: t("settings.hygiene.daily") },
            { value: "weekly", label: t("settings.hygiene.weekly") },
            { value: "monthly", label: t("settings.reclaim.monthly") },
            { value: "low_space", label: t("settings.reclaim.lowSpace") },
          ]}
        />
        <p className="pt-1 text-fine leading-snug text-muted-foreground">
          {t("settings.reclaim.autoHint")}
        </p>
      </Field>
      <Field label={t("settings.reclaim.low")} hint={t("settings.reclaim.lowHint")}>
        <Stepper
          label={t("settings.reclaim.lowLabel")}
          value={settings.low_space_gb}
          min={1}
          max={1000}
          step={5}
          unit="GB"
          onChange={(v) => void saveThen({ low_space_gb: v })}
        />
      </Field>
      {status?.last && <p className="px-0.5 text-fine text-muted-foreground">{status.last}</p>}
      {status?.next && <p className="px-0.5 text-fine text-muted-foreground">{status.next}</p>}
      {status?.preview && (
        <div className="px-0.5">
          <p className="text-fine text-muted-foreground">
            {status.preview.summary} ·{" "}
            <button
              type="button"
              className="text-primary-ink hover:underline"
              aria-expanded={showPreview}
              onClick={() => setShowPreview((v) => !v)}
            >
              {showPreview ? t("settings.reclaim.hidePreview") : t("settings.reclaim.showPreview")}
            </button>
          </p>
          {showPreview && (
            <ul className="flex flex-col pt-1">
              {status.preview.targets.map((x) => (
                <li key={x.id} className="flex items-center gap-2 py-0.5 text-meta text-foreground">
                  <span className="min-w-0 flex-1 truncate" title={x.name}>
                    {x.name}
                  </span>
                  <span className="tnum shrink-0 font-mono text-fine text-muted-foreground">{x.size}</span>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
      {settings.auto_clean !== "off" && status?.skipped.map((s) => (
        <p key={s.id} className="flex items-center gap-2 px-0.5 text-fine text-muted-foreground">
          <span className="min-w-0 flex-1">{t("settings.reclaim.skipped", { name: s.name })}</span>
          <button
            type="button"
            className="shrink-0 text-primary-ink hover:underline"
            onClick={() => {
              setIncludeError(null);
              void autoCleanInclude(s.id)
                .then(refresh)
                .catch((e: unknown) => setIncludeError(String(e)));
            }}
          >
            {t("settings.reclaim.includeAgain")}
          </button>
        </p>
      ))}
      {includeError && <Problem>{includeError}</Problem>}
      {groups.length > 0 && (
        <div className={`flex flex-col gap-2 pt-1 transition-opacity duration-150 ${off ? "opacity-45" : ""}`}>
          {groups.map((g) => (
            <div key={g.group}>
              <h4 className="px-0.5 pb-0.5 text-fine font-medium text-muted-foreground">{g.group}</h4>
              <ul className="flex flex-col">
                {g.targets.map((x) => (
                  <li key={x.id}>
                    <label className="flex items-center gap-2 rounded-sm px-0.5 py-1 text-meta text-foreground">
                      <input
                        type="checkbox"
                        className="size-3.5 shrink-0 accent-[var(--primary)]"
                        checked={settings.auto_clean_targets.includes(x.id)}
                        disabled={off}
                        onChange={(e) => void toggleTarget(x.id, e.target.checked)}
                      />
                      <span className="min-w-0 flex-1 truncate" title={x.name}>
                        {x.name}
                      </span>
                      <span className="tnum shrink-0 font-mono text-fine text-muted-foreground">{x.size ?? t("settings.reclaim.notFound")}</span>
                    </label>
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </div>
      )}
      <ReclaimNotices settings={settings} save={save} />
      <div className="pt-1">
        <h4 className="px-0.5 pb-0.5 text-fine font-medium text-muted-foreground">{t("settings.reclaim.build")}</h4>
        <div className="flex flex-col gap-1.5">
          <Switch
            label={t("settings.reclaim.agentFolders")}
            hint={t("settings.reclaim.agentFoldersHint")}
            checked={settings.reclaim_agent_folders}
            onChange={(v) => void save({ reclaim_agent_folders: v })}
          />
          <p className="px-0.5 text-fine text-muted-foreground">{t("settings.reclaim.alsoLook")}</p>
          <FolderList
            paths={settings.reclaim_roots}
            onChange={(paths) => save({ reclaim_roots: paths })}
            placeholder="~/code"
            ariaLabel={t("settings.reclaim.folderLabel")}
            help={t("settings.reclaim.buildHint")}
          />
          <Switch
            label={t("settings.reclaim.downloads")}
            hint={t("settings.reclaim.downloadsHint")}
            checked={settings.reclaim_downloads}
            onChange={(v) => void save({ reclaim_downloads: v })}
          />
        </div>
      </div>
      <div className="pt-1">
        <h4 className="px-0.5 pb-0.5 text-fine font-medium text-muted-foreground">{t("settings.reclaim.never")}</h4>
        <FolderList
          paths={settings.reclaim_exclude}
          onChange={(paths) => save({ reclaim_exclude: paths })}
          placeholder="~/code/keep-this"
          ariaLabel={t("settings.reclaim.neverLabel")}
          help={t("settings.reclaim.neverHelp")}
        />
      </div>
    </Section>
  );
}

/** A list of folders typed as paths: each is checked and normalised by the backend before it is added. */
function FolderList({
  paths,
  onChange,
  placeholder,
  ariaLabel,
  help,
}: {
  paths: string[];
  onChange: (paths: string[]) => Promise<boolean>;
  placeholder: string;
  ariaLabel: string;
  help: string;
}) {
  const { t } = useT();
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const add = () => {
    if (text.trim() === "" || busy) return;
    setBusy(true);
    checkReclaimRoot(text)
      .then(async (path) => {
        setError(null);
        if (paths.includes(path)) {
          setText("");
          return;
        }
        const ok = await onChange([...paths, path]);
        if (ok) setText("");
      })
      .catch((e: unknown) => setError(typeof e === "string" ? e : e instanceof Error ? e.message : t("settings.reclaim.checkFailed")))
      .finally(() => setBusy(false));
  };

  return (
    <div className="flex flex-col gap-1.5">
      {paths.length > 0 && (
        <ul className="flex flex-col gap-0.5">
          {paths.map((p) => (
            <li key={p} className="flex items-center gap-2 px-0.5">
              <span className="min-w-0 flex-1 truncate font-mono text-meta text-foreground" title={p}>
                {p}
              </span>
              <Button size="sm" onClick={() => void onChange(paths.filter((x) => x !== p))}>
                {t("settings.remove")}
              </Button>
            </li>
          ))}
        </ul>
      )}
      <div className="flex items-center gap-2 px-0.5">
        <input
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setError(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") add();
          }}
          placeholder={placeholder}
          aria-label={ariaLabel}
          spellCheck={false}
          className="h-7 min-w-0 flex-1 rounded-sm bg-muted px-2 font-mono text-ui text-foreground outline-none transition-[background-color,box-shadow] duration-150 placeholder:text-muted-foreground focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
        />
        <Button size="sm" disabled={text.trim() === "" || busy} onClick={add}>
          {t("settings.add")}
        </Button>
      </div>
      {error && <p className="px-0.5 text-fine text-destructive-ink">{error}</p>}
      <p className="px-0.5 text-fine text-muted-foreground">{help}</p>
    </div>
  );
}

/** Settings → Reclaim → Notifications: low space, worth cleaning, fast growth. All off by default. */
function ReclaimNotices({ settings, save }: { settings: AppSettings; save: Save }) {
  const { t } = useT();
  return (
    <div className="pt-1">
      <h4 className="px-0.5 pb-0.5 text-fine font-medium text-muted-foreground">{t("settings.notifications.title")}</h4>
      <div className="flex flex-col gap-1.5">
        <Switch
          label={t("settings.notices.low")}
          hint={t("settings.notices.lowHint")}
          checked={settings.notify_low_space}
          onChange={(v) => void save({ notify_low_space: v })}
        />
        <Switch
          label={t("settings.notices.worth")}
          hint={t("settings.notices.worthHint")}
          checked={settings.notify_reclaim_worth}
          onChange={(v) => void save({ notify_reclaim_worth: v })}
        />
        <Field label={t("settings.notices.worthAbove")} disabled={!settings.notify_reclaim_worth}>
          <Stepper
            label={t("settings.notices.worthLabel")}
            value={settings.reclaim_worth_gb}
            min={1}
            max={1000}
            step={5}
            unit="GB"
            onChange={(v) => void save({ reclaim_worth_gb: v })}
          />
        </Field>
        <Switch
          label={t("settings.notices.growth")}
          hint={t("settings.notices.growthHint")}
          checked={settings.notify_reclaim_growth}
          onChange={(v) => void save({ notify_reclaim_growth: v })}
        />
        <Field label={t("settings.notices.growthAbove")} disabled={!settings.notify_reclaim_growth}>
          <Stepper
            label={t("settings.notices.growthLabel")}
            value={settings.reclaim_growth_gb}
            min={1}
            max={1000}
            step={1}
            unit="GB"
            onChange={(v) => void save({ reclaim_growth_gb: v })}
          />
        </Field>
        <p className="px-0.5 text-fine leading-snug text-muted-foreground">
          {IS_WINDOWS ? t("settings.notices.footerWin") : t("settings.notices.footer")}
        </p>
      </div>
    </div>
  );
}

function Section({ title, trailing, children }: { title: string; trailing?: React.ReactNode; children: React.ReactNode }) {
  return (
    <section className="border-t border-border py-3 first:border-t-0">
      <div className="mb-1.5 flex items-center justify-between">
        <h3 className="text-ui font-semibold text-soft-foreground">{title}</h3>
        {trailing}
      </div>
      <div className="flex flex-col gap-1.5">{children}</div>
    </section>
  );
}

function Labelled({ icon, children }: { icon: React.ReactNode; children: React.ReactNode }) {
  return (
    <span className="inline-flex items-center gap-1">
      <span className="opacity-75 [&>svg]:h-3.5 [&>svg]:w-3.5">{icon}</span>
      {children}
    </span>
  );
}

function Mono({ children }: { children: React.ReactNode }) {
  return <span className="font-mono text-soft-foreground">{children}</span>;
}

function Problem({ children }: { children: React.ReactNode }) {
  return <p className="text-fine leading-snug text-destructive-ink">{children}</p>;
}

function Key({ keys: list, v }: { keys: string[]; v: string }) {
  return (
    <>
      <dt className="flex gap-1">
        {list.map((k) => (
          <Kbd key={k}>{keyCap(k)}</Kbd>
        ))}
      </dt>
      <dd>{v}</dd>
    </>
  );
}
