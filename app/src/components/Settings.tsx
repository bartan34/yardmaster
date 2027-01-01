import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { setPanelOpacityPreview } from "../hooks/useAppearance";
import { usePointerReorder } from "../hooks/usePointerReorder";
import { LOCALES, pickerLocales, resolveLanguage, t as tt, useT } from "../i18n";
import { keyCap } from "../lib/keys";
import { ViewHeader } from "../views/ViewHeader";
import { IS_WINDOWS } from "./RelayGuide";
import { StatusLineSetup } from "./StatusLineSetup";
import { UpdatesSettings } from "./Updates";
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
import {
  Button,
  Card,
  Checkbox,
  Field,
  IconButton,
  Kbd,
  Notice,
  SectionLabel,
  Segmented,
  Slider,
  Stepper,
  Swatches,
  Switch,
  TabBar,
  TextInput,
} from "./ui";

interface Props {
  payload: ConfigPayload;
  /** The popover's way back to the list; the main window switches tabs instead. */
  onClose?: () => void;
}

const TRANSLATING_URL = "https://github.com/bartan34/yardmaster/blob/main/docs/translating.md";

type Tab = "general" | "appearance" | "menubar" | "limits" | "notifications" | "keys";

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

/**
 * Settings (C · Studio, option 1): one page, pill tabs, a centred column of cards. Every
 * change saves at once through `patchSettings`; Rust owns what each setting does.
 */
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

  const tabs: { value: Tab; label: string }[] = [
    { value: "general", label: t("settings.tab.general") },
    { value: "appearance", label: t("settings.tab.appearance") },
    { value: "menubar", label: t("settings.tab.menubar") },
    { value: "limits", label: t("settings.tab.limits") },
    { value: "notifications", label: t("settings.tab.notifications") },
    { value: "keys", label: t("settings.tab.keys") },
  ];

  return (
    <main className="scroll rise flex min-h-0 flex-1 flex-col overflow-y-auto">
      {onClose ? (
        <div className="flex items-center justify-between gap-2 px-3 pt-1 pb-2">
          <h2 className="text-title font-strong tracking-[-0.01em] text-foreground">{t("settings.title")}</h2>
          <Button onClick={onClose}>{t("settings.done")}</Button>
        </div>
      ) : (
        <ViewHeader title={t("settings.title")} subtitle={t("settings.savedHint")} />
      )}

      <div className={`pb-4 ${onClose ? "px-3" : "px-[var(--view-pad)]"}`}>
        <div className="mx-auto flex w-full max-w-[680px] flex-col gap-3">
          {/* Six pills are wider than the popover: the row scrolls sideways there. */}
          <div className="seg-scroll -mx-1 flex overflow-x-auto px-1 py-0.5">
            <div className="mx-auto">
              <TabBar<Tab> variant="pills" label={t("settings.sectionLabel")} value={tab} tabs={tabs} onChange={setTab} />
            </div>
          </div>

          {problem && <Notice tone="destructive">{problem}</Notice>}

          <div role="tabpanel" aria-label={tabs.find((x) => x.value === tab)?.label} className="rise flex flex-col gap-3">
            {tab === "general" && <General settings={settings} save={save} />}
            {tab === "appearance" && <Appearance settings={settings} save={save} />}
            {tab === "menubar" && <MenuBar settings={settings} save={save} />}
            {tab === "limits" && <Limits settings={settings} save={save} />}
            {tab === "notifications" && <Notifications settings={settings} save={save} />}
            {tab === "keys" && <Keys payload={payload} settings={settings} save={save} />}
          </div>
        </div>
      </div>
    </main>
  );
}

type Save = (patch: Partial<AppSettings> | ((current: AppSettings) => Partial<AppSettings>)) => Promise<boolean>;
type TabProps = { settings: AppSettings; save: Save };

/* ------------------------------------------------------------------ frame */

/**
 * One group of settings: a card with a glyph, a title, and something on the right; an
 * optional line under the title; the rows; and an optional footnote under a hairline.
 */
function Group({
  title,
  icon,
  trailing,
  sub,
  foot,
  children,
}: {
  title: string;
  icon?: ReactNode;
  trailing?: ReactNode;
  sub?: ReactNode;
  foot?: ReactNode;
  children: ReactNode;
}) {
  return (
    <Card padding="none" aria-label={title}>
      <div className="flex min-h-11 items-center gap-2.5 px-4 pt-3">
        {icon && <span className="inline-flex shrink-0 text-muted-foreground [&>svg]:h-4 [&>svg]:w-4">{icon}</span>}
        <h3 className="min-w-0 flex-1 text-title font-strong tracking-[-0.01em] text-foreground">{title}</h3>
        {trailing && <div className="flex shrink-0 items-center gap-1.5">{trailing}</div>}
      </div>
      {sub && <p className="px-4 pt-1 text-meta leading-snug text-muted-foreground [text-wrap:pretty]">{sub}</p>}
      <div className="flex flex-col gap-1 px-4 pt-1.5 pb-3">{children}</div>
      {foot && (
        <div className="border-t border-border px-4 py-2.5 text-meta leading-snug text-muted-foreground [text-wrap:pretty]">{foot}</div>
      )}
    </Card>
  );
}

/** A heading for a few rows inside one card. */
function SubHead({ children }: { children: ReactNode }) {
  return <h4 className="pt-3 pb-0.5 text-meta font-strong text-soft-foreground">{children}</h4>;
}

/** A small note in the flow of a card. */
function Note({ children }: { children: ReactNode }) {
  return <p className="text-meta leading-snug text-muted-foreground [text-wrap:pretty]">{children}</p>;
}

/* ------------------------------------------------------------------ general */

function General({ settings, save }: TabProps) {
  const { t } = useT();
  const [autostart, setAutostartState] = useState<boolean | null>(null);
  const [autostartError, setAutostartError] = useState<string | null>(null);
  const [build, setBuild] = useState<AppVersion | null>(null);

  useEffect(() => {
    appVersion()
      .then(setBuild)
      .catch(() => setBuild(null));
  }, []);

  useEffect(() => {
    autostartEnabled()
      .then(setAutostartState)
      .catch((e: unknown) => setAutostartError(String(e)));
  }, []);

  const toggleAutostart = (next: boolean) => {
    setAutostartError(null);
    setAutostart(next)
      .then(() => setAutostartState(next))
      .catch((e: unknown) => setAutostartError(String(e)));
  };

  // The saved language may be one the picker no longer offers; keep showing it as chosen.
  const offered = pickerLocales();
  const language = settings.language;
  const languageOptions: { value: string; label: string }[] = [
    { value: "system", label: t("settings.language.system", { name: LOCALES.find((l) => l.code === resolveLanguage("system"))?.native ?? "English" }) },
    ...offered.map((l) => ({ value: l.code, label: l.native })),
  ];
  if (language !== "system" && !offered.some((l) => l.code === language)) {
    languageOptions.push({ value: language, label: LOCALES.find((l) => l.code === language)?.native ?? language });
  }
  const resolved = resolveLanguage(language);

  return (
    <>
      <Group title={t("settings.startup.title")} icon={<Icon.Bolt />}>
        <Switch
          label={t("settings.startup.login")}
          checked={autostart ?? false}
          disabled={autostart === null}
          onChange={toggleAutostart}
        />
        {autostartError && <Problem>{autostartError}</Problem>}
        <Field label={t("settings.language.label")} hint={resolved !== "en" ? t("settings.language.coreNote") : undefined}>
          <Segmented<string>
            label={t("settings.language.title")}
            value={language}
            onChange={(v) => void save({ language: v })}
            options={languageOptions}
            overflow="menu"
          />
        </Field>
        <p className="text-meta">
          <button
            type="button"
            onClick={() => void openInBrowser(TRANSLATING_URL).catch(() => undefined)}
            className="inline-flex items-center gap-1 rounded-sm text-primary-ink underline-offset-2 hover:underline"
          >
            <Icon.Globe />
            {t("settings.language.help")}
          </button>
        </p>
      </Group>

      <Group title={t("settings.list.title")} icon={<Icon.Layers />}>
        <Switch
          label={t("settings.list.showHidden")}
          checked={settings.show_hidden}
          onChange={(v) => void save({ show_hidden: v })}
        />
      </Group>

      <Group title={t("settings.whatIsThis.title")} icon={<Icon.Sparkle />} sub={t("settings.whatIsThis.askHint")}>
        <Field label={t("settings.whatIsThis.ask")} stack>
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
      </Group>

      <ReclaimSettings settings={settings} save={save} />

      <PricesSettings />

      <Group title={t("settings.updates.title")} icon={<Icon.Download />}>
        <UpdatesSettings settings={settings} save={save} />
      </Group>

      {build && (
        <p className="px-1 pt-1 text-center text-meta text-muted-foreground">
          {t("settings.buildLine", { version: build.version, build: build.build })}
        </p>
      )}
    </>
  );
}

/* ------------------------------------------------------------------ limits */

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
 * Settings → Limits: where each tool's plan limits come from, the one Keychain setting
 * they share, how limits are shown, and the Claude Code status line. Rust fetches
 * (`claude_limits`, `vendor_fetch`); this only picks. Pasted secrets go in and never
 * come back: the UI learns only whether one is saved.
 */
function Limits({ settings, save }: TabProps) {
  const { t, rich } = useT();
  const [claude, setClaude] = useState<ClaudeFetchStatus | null>(null);
  const [claudeError, setClaudeError] = useState<string | null>(null);
  const [vendor, setVendor] = useState<VendorFetchStatus | null>(null);
  const [vendorError, setVendorError] = useState<string | null>(null);

  const loadClaude = () => {
    claudeLimitsStatus()
      .then(setClaude)
      .catch((e: unknown) => setClaudeError(String(e)));
  };
  const loadVendor = () => {
    vendorLimitsStatus()
      .then(setVendor)
      .catch((e: unknown) => setVendorError(String(e)));
  };
  useEffect(loadClaude, []);
  useEffect(loadVendor, []);

  const saveThen = (patch: Partial<AppSettings>, reload: () => void) =>
    void save(patch).then((ok) => {
      if (ok) reload();
    });

  const source = settings.claude_limits_source;
  const cursor = settings.cursor_limits_source;
  // One Keychain setting for every sign-in Yardmaster may read there: Claude Code's, and
  // the key Cursor encrypts its sign-in with. Shown once, when either needs it.
  const keychain = claude?.keychain === true || (cursor === "app" && vendor?.cursor_keychain === true);

  return (
    <>
      <SectionLabel>{t("settings.limits.sources")}</SectionLabel>
      {claudeError && <Notice tone="destructive">{claudeError}</Notice>}
      {vendorError && <Notice tone="destructive">{vendorError}</Notice>}

      <Group
        title="Claude Code"
        icon={<Icon.LimitRing />}
        foot={
          claude && (
            <span className="inline-flex items-start gap-1.5">
              <span className="mt-px inline-flex shrink-0">
                <Icon.Terminal />
              </span>
              <span>
                {t("settings.limits.status", {
                  cli: claude.cli_found ? t("settings.limits.found") : t("settings.limits.notFound"),
                  signin: claude.credentials_file
                    ? t("settings.limits.signinFile")
                    : claude.keychain
                      ? t("settings.limits.signinKeychain")
                      : t("settings.limits.signinNone"),
                })}
                {!claude.credentials_file && !claude.keychain && (
                  <>
                    {". "}
                    {rich("settings.limits.signinFix", {}, { m: (s) => <Mono>{s}</Mono> })}
                  </>
                )}
              </span>
            </span>
          )
        }
      >
        <Field label={t("settings.limits.claudeSource")} hint={sourceHint(source)} stack>
          <Segmented
            label={t("settings.limits.claudeSourceLabel")}
            value={source}
            onChange={(v) => saveThen({ claude_limits_source: v }, loadClaude)}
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
        {(source === "web" || source === "auto") && (
          <PastedSecret
            label={t("settings.limits.sessionKey")}
            placeholder="sessionKey"
            saved={claude?.session_key_saved === true}
            store={setClaudeSessionKey}
            onSaved={loadClaude}
          >
            {t("settings.limits.sessionKeyHelp")}
          </PastedSecret>
        )}
        <ClaudeFolderField settings={settings} save={save} />
      </Group>

      {keychain && (
        <Group title={t("settings.keychain.title")} icon={<Icon.Shield />} foot={t("settings.keychain.shared")}>
          <Field label={t("settings.keychain.read")} hint={t("settings.keychain.hint")} stack>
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
        </Group>
      )}

      <Group title="Cursor" icon={<Icon.LimitRing />}>
        <Field label={t("settings.cursor.source")} hint={cursorHint(cursor)} stack>
          <Segmented
            label={t("settings.cursor.sourceLabel")}
            value={cursor}
            onChange={(v) => saveThen({ cursor_limits_source: v }, loadVendor)}
            options={[
              { value: "off", label: t("settings.off") },
              { value: "app", label: t("settings.cursor.app") },
              { value: "cookie", label: t("settings.cursor.cookie") },
            ]}
          />
        </Field>
        {cursor === "app" && vendor && !vendor.cursor_app_found && <Note>{t("settings.cursor.notFound")}</Note>}
        {cursor === "cookie" && (
          <PastedSecret
            label={t("settings.cursor.cookieLabel")}
            placeholder="WorkosCursorSessionToken"
            saved={vendor?.cursor_cookie_saved === true}
            store={setCursorCookie}
            onSaved={loadVendor}
          >
            {t("settings.cursor.cookieHelp")}
          </PastedSecret>
        )}
      </Group>

      <Group title="Gemini" icon={<Icon.LimitRing />}>
        <Switch
          label={t("settings.gemini.app")}
          hint={vendor && !vendor.gemini_app_found ? t("settings.gemini.appNotFound") : t("settings.gemini.appHint")}
          checked={settings.gemini_local_limits || settings.gemini_cli_limits}
          onChange={(v) => saveThen({ gemini_local_limits: v, gemini_cli_limits: v }, loadVendor)}
        />
        <Switch
          label="gemini.google.com"
          hint={t("settings.gemini.webHint")}
          checked={settings.gemini_web_limits}
          onChange={(v) => saveThen({ gemini_web_limits: v }, loadVendor)}
        />
        {settings.gemini_web_limits && (
          <PastedSecret
            label={t("settings.gemini.cookieLabel")}
            placeholder="SID=…; __Secure-1PSID=…"
            saved={vendor?.gemini_cookie_saved === true}
            store={setGeminiCookie}
            onSaved={loadVendor}
          >
            {t("settings.gemini.cookieHelp")}
          </PastedSecret>
        )}
      </Group>

      <Group title="Codex" icon={<Icon.LimitRing />} foot={t("settings.codex.windowsNote")}>
        <Switch
          label={t("settings.codex.resets")}
          hint={vendor && !vendor.codex_signed_in ? t("settings.codex.noSignin") : t("settings.codex.resetsHint")}
          checked={settings.codex_resets}
          onChange={(v) => saveThen({ codex_resets: v }, loadVendor)}
        />
      </Group>

      <SectionLabel>{t("settings.limits.display")}</SectionLabel>
      <Group title={t("settings.limits.display")} icon={<Icon.Sliders />}>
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
      </Group>

      <ClaudeStatusLine />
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
    <Group title={t("settings.prices.title")} icon={<Icon.Chart />}>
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
          <Button size="sm" variant="secondary" icon={<Icon.Refresh />} busy={working} onClick={() => run(refreshPrices)} disabled={working}>
            {t("settings.prices.update")}
          </Button>
        </Field>
      )}
      {problem && <Problem>{problem}</Problem>}
    </Group>
  );
}

/** The Claude Code folder, for a custom `CLAUDE_CONFIG_DIR` a Dock or Finder launch cannot see. */
function ClaudeFolderField({ settings, save }: TabProps) {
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
      <div className="flex flex-col gap-1.5">
        <TextInput
          value={value}
          onChange={setValue}
          onBlur={commit}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "Enter") e.currentTarget.blur();
          }}
          label={t("settings.folder.title")}
          placeholder="~/.claude"
          size="sm"
          mono
          className="w-full"
        />
        <Note>{rich("settings.folder.help", {}, { m: (s) => <Mono>{s}</Mono> })}</Note>
      </div>
    </Field>
  );
}

/**
 * A pasted session secret: held in the field only until Save, then sent to Rust and
 * cleared. The stored value never comes back; the UI knows only whether one is saved.
 */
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
    <div className="flex flex-col gap-2 py-1.5">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-body leading-snug text-foreground">{label}</span>
        <span className={`inline-flex shrink-0 items-center gap-1 text-meta ${saved ? "text-soft-foreground" : "text-muted-foreground"}`}>
          {saved && <Icon.Check />}
          {saved ? t("settings.secret.saved") : t("settings.secret.notSet")}
        </span>
      </div>
      <div className="flex items-center gap-2">
        {/* A password field (TextInput has no password type): the value shows as bullets only. */}
        <label className="field inline-flex h-7 min-w-0 flex-1 items-center rounded-sm pr-1.5 pl-2.5">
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
            className="h-full min-w-0 flex-1 bg-transparent font-mono text-fine text-foreground outline-none placeholder:text-muted-foreground"
          />
        </label>
        <Button size="sm" variant="secondary" busy={busy} disabled={busy || value.trim() === ""} onClick={() => submit(value.trim())}>
          {t("settings.save")}
        </Button>
        {saved && (
          <Button size="sm" icon={<Icon.Trash />} disabled={busy} onClick={() => submit(null)}>
            {t("settings.remove")}
          </Button>
        )}
      </div>
      <Note>{children}</Note>
      {error && <Problem>{error}</Problem>}
    </div>
  );
}

/**
 * Claude Code hands its plan limits only to the statusLine command: the user adds one
 * line to their own statusLine script, or lets "Set up" add it (`StatusLineSetup`).
 */
function ClaudeStatusLine() {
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
    <Group
      title={t("settings.statusLine.title")}
      icon={<Icon.Terminal />}
      sub={rich("settings.statusLine.intro", {}, { m: (s) => <Mono>{s}</Mono> })}
      trailing={
        relay && (
          <span className={`inline-flex items-center gap-1 text-meta ${relay.connected ? "text-soft-foreground" : "text-muted-foreground"}`}>
            {relay.connected && <Icon.Check />}
            {relay.last}
          </span>
        )
      }
    >
      {relay && (
        <div className="flex flex-col gap-2 py-1.5">
          <Snippet text={relay.script_line} copied={copied === "line"} onCopy={() => copy("line", relay.script_line)} />
          <Note>{rich("settings.statusLine.noLine", {}, { m: (s) => <Mono>{s}</Mono> })}</Note>
          <Snippet text={relay.command} copied={copied === "command"} onCopy={() => copy("command", relay.command)} />
        </div>
      )}
      <StatusLineSetup withCopy={false} />
      {error && <Problem>{error}</Problem>}
    </Group>
  );
}

function Snippet({ text, copied, onCopy }: { text: string; copied: boolean; onCopy: () => void }) {
  const { t } = useT();
  return (
    <div className="flex items-start gap-2 rounded-md bg-muted px-2.5 py-2 shadow-[inset_0_0_0_1px_var(--border)]">
      <code className="min-w-0 flex-1 font-mono text-fine leading-snug break-all text-soft-foreground select-text">{text}</code>
      <Button size="xs" variant="secondary" icon={copied ? <Icon.Check /> : <Icon.Copy />} onClick={onCopy}>
        {copied ? t("settings.relay.copied") : t("settings.copy")}
      </Button>
    </div>
  );
}

/* ------------------------------------------------------------------ appearance */

function Appearance({ settings, save }: TabProps) {
  const { t } = useT();
  const [opacity, setOpacity] = useState(settings.panel_opacity);
  useEffect(() => setOpacity(settings.panel_opacity), [settings.panel_opacity]);
  useEffect(() => () => setPanelOpacityPreview(null), []);

  const previewOpacity = (v: number) => {
    setOpacity(v);
    setPanelOpacityPreview(v);
  };

  const sized = settings.window_width !== WINDOW_WIDTH.default || settings.window_height !== WINDOW_HEIGHT.default;

  return (
    <>
      <Group title={t("settings.theme.title")} icon={<Icon.Sun />}>
        <Field label={t("settings.theme.scheme")} stack>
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
        <Field label={t("settings.accent.title")} hint={t("settings.accent.hint")} stack>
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
      </Group>

      <Group title={t("settings.text.title")} icon={<Icon.Tag />}>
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
              { value: "light", label: <span style={{ fontWeight: 450 }}>{t("settings.text.light")}</span> },
              { value: "regular", label: <span style={{ fontWeight: 550 }}>{t("settings.text.regular")}</span> },
              { value: "bold", label: <span style={{ fontWeight: 750 }}>{t("settings.text.bold")}</span> },
            ]}
          />
        </Field>
        <Switch
          label={t("settings.agents.colour")}
          hint={t("settings.agents.colourHint")}
          checked={settings.colored_agent_icons}
          onChange={(v) => void save({ colored_agent_icons: v })}
        />
      </Group>

      <Group
        title={t("settings.window.title")}
        icon={<Icon.Window />}
        trailing={
          sized && (
            <Button size="sm" onClick={() => void save({ window_width: WINDOW_WIDTH.default, window_height: WINDOW_HEIGHT.default })}>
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
        <Note>
          {t("settings.window.hint", {
            wmin: WINDOW_WIDTH.min,
            wmax: WINDOW_WIDTH.max,
            hmin: WINDOW_HEIGHT.min,
            hmax: WINDOW_HEIGHT.max,
          })}
        </Note>
        <Switch
          label={t("settings.mainWindow.sidebar")}
          hint={t("settings.mainWindow.sidebarHint")}
          checked={settings.sidebar_pinned}
          onChange={(v) => void save({ sidebar_pinned: v })}
        />
      </Group>
    </>
  );
}

/* ------------------------------------------------------------------ menu bar */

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

function MenuBar({ settings, save }: TabProps) {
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
    <>
      <Group
        title={t("settings.menubar.preview")}
        icon={<Icon.Monitor />}
        trailing={
          preview && (
            <span className="numeral text-meta text-muted-foreground">{t("settings.menubar.width", { width: Math.round(preview.width / 2) })}</span>
          )
        }
      >
        <div className="py-1.5">
          <MenuBarStrip preview={preview} />
        </div>
        <Note>
          {cut > 0 ? t("settings.menubar.cut", { count: cut }) : t("settings.menubar.fits")} {t("settings.menubar.platforms")}
        </Note>
      </Group>

      <Group title={t("settings.menubar.presets")} icon={<Icon.Sliders />}>
        <div className="flex flex-wrap gap-1.5 py-1.5">
          {presets().map((p) => {
            const on = sameSlots(p.slots, slots);
            return (
              <Button key={p.name} variant={on ? "soft" : "secondary"} icon={on ? <Icon.Check /> : undefined} title={p.title} onClick={() => setSlots(p.slots)}>
                {p.name}
              </Button>
            );
          })}
        </div>
      </Group>

      <Group
        title={t("settings.menubar.inBar")}
        icon={<Icon.Layers />}
        trailing={<span className="hidden text-meta text-muted-foreground sm:inline">{t("settings.menubar.dragHint")}</span>}
      >
        <SlotList slots={slots} shown={shown} onChange={setSlots} />
      </Group>

      {panel.length > 0 && (
        <Group title={t("settings.menubar.panelOnly")} icon={<Icon.Sidebar />}>
          <ul className="-mx-2 flex flex-col gap-px">
            {panel.map((m) => (
              <li key={m} className="flex items-center gap-2 rounded-md px-2 py-1.5 transition-colors duration-[var(--dur)] hover:bg-muted">
                <ModuleName module={m} />
                <Button size="sm" icon={<Icon.Plus />} onClick={() => setSlots([...slots, slot(m, m === "mark" ? "text" : "stacked")])}>
                  {t("settings.add")}
                </Button>
              </li>
            ))}
          </ul>
        </Group>
      )}

      <Group title={t("settings.mark.title")} icon={<Mark size={16} />}>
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
      </Group>

      <Group title={t("settings.popover.title")} icon={<Icon.Window />}>
        <Switch
          label={t("settings.popover.nowFirst")}
          hint={t("settings.popover.nowFirstHint")}
          checked={settings.popover_now}
          onChange={(v) => void save({ popover_now: v })}
        />
      </Group>
    </>
  );
}

function ModuleName({ module }: { module: MenuModule }) {
  useT();
  const m = moduleInfo(module);
  return (
    <div className="min-w-0 flex-1">
      <div className="text-body text-foreground">{m.name}</div>
      <div className="text-meta leading-snug text-muted-foreground [text-wrap:pretty]">{m.hint}</div>
    </div>
  );
}

/**
 * The slots in the menu bar, in order. The grip reorders by pointer drag (not HTML5
 * drag and drop, which the WebView's file-drop handling swallows on Windows) or with the
 * arrow keys; rows past `shown` did not fit and are dimmed and say so.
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
    <ol className="-mx-2 flex flex-col gap-px">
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
            className={`grid grid-cols-[20px_minmax(0,1fr)_auto] items-start gap-x-2 gap-y-1.5 rounded-md px-1 py-1.5 transition-colors duration-[var(--dur)] ${
              dragging === s.module ? "bg-accent shadow-[0_0_0_1px_var(--border)]" : "hover:bg-muted"
            } ${fits ? "" : "opacity-55"}`}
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
              <div className="text-body text-foreground">{m.name}</div>
              <div className="text-meta leading-snug text-muted-foreground [text-wrap:pretty]">
                {fits ? m.hint : t("settings.slots.noFit")}
              </div>
            </div>
            <IconButton label={t("settings.slots.toPanel", { name: m.name })} onClick={() => void onChange(slots.filter((x) => x.module !== s.module))}>
              <Icon.Close />
            </IconButton>
            {m.styles.length > 1 && (
              <div className="col-start-2 col-end-4">
                <Segmented<SlotStyle>
                  size="sm"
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
    <div className="flex h-9 items-center justify-end gap-3 overflow-hidden rounded-md bg-bar px-3 text-foreground shadow-[inset_0_0_0_1px_var(--border)]">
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

/* ------------------------------------------------------------------ notifications */

/** Settings → Notifications: the app's notices, Reclaim's three, and the scheduled secret scan. */
function Notifications({ settings, save }: TabProps) {
  const { t } = useT();
  return (
    <>
      <Group title={t("settings.notifications.title")} icon={<Icon.Chat />}>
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
      </Group>

      <ReclaimNotices settings={settings} save={save} />

      <Group title={t("settings.hygiene.title")} icon={<Icon.Shield />}>
        <Field label={t("settings.hygiene.scan")} hint={t("settings.hygiene.scanHint")} stack>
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
      </Group>
    </>
  );
}

/** Reclaim's notices: low space, worth cleaning, fast growth. All off by default. */
function ReclaimNotices({ settings, save }: TabProps) {
  const { t } = useT();
  return (
    <Group title={t("settings.notices.title")} icon={<Icon.Disk />} foot={IS_WINDOWS ? t("settings.notices.footerWin") : t("settings.notices.footer")}>
      <Switch
        label={t("settings.notices.low")}
        hint={t("settings.notices.lowHint", { size: settings.low_space_gb })}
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
    </Group>
  );
}

/* ------------------------------------------------------------------ keys */

function Keys({ payload, settings, save }: TabProps & { payload: ConfigPayload }) {
  const { t, rich } = useT();
  const shortcutHintId = useId();
  const [shortcut, setShortcut] = useState(settings.shortcut ?? "");

  useEffect(() => {
    setShortcut(settings.shortcut ?? "");
  }, [settings.shortcut]);

  const applyShortcut = () => {
    const next = shortcut.trim() === "" ? null : shortcut.trim();
    if (next !== settings.shortcut) void save({ shortcut: next });
  };

  return (
    <>
      <Group title={t("settings.shortcut.title")} icon={<Icon.Bolt />}>
        <Field
          label={t("settings.shortcut.title")}
          hint={t("settings.shortcut.hint")}
          hintId={shortcutHintId}
          stack
        >
          <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1.5">
            <TextInput
              value={shortcut}
              onChange={setShortcut}
              onBlur={applyShortcut}
              onKeyDown={(e) => {
                e.stopPropagation();
                if (e.key === "Enter") e.currentTarget.blur();
              }}
              label={t("settings.shortcut.title")}
              describedBy={shortcutHintId}
              placeholder={t("settings.shortcut.disabled")}
              size="sm"
              mono
              className="w-[220px] max-w-full"
            />
            <span className="text-meta text-muted-foreground">{t("settings.shortcut.toggles")}</span>
          </div>
        </Field>
      </Group>

      <Group title={t("settings.keys.title")} icon={<Icon.Code />}>
        <dl className="grid grid-cols-[auto_1fr] items-center gap-x-3 gap-y-2 py-1.5 text-meta text-soft-foreground">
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
        <Note>{rich("settings.keys.commands", {}, { m: (s) => <Mono>{s}</Mono> })}</Note>
      </Group>

      <Group title={t("settings.configFile.title")} icon={<Icon.Folder />} foot={t("settings.configFile.help")}>
        <p className="py-1.5 font-mono text-fine leading-snug break-all text-soft-foreground select-text">
          {payload.path ?? t("settings.configFile.unknown")}
        </p>
        {payload.unread && <Problem>{payload.unread.error}</Problem>}
        {payload.error && <Problem>{payload.error}</Problem>}
      </Group>
    </>
  );
}

/* ------------------------------------------------------------------ reclaim */

/** Settings → Reclaim: background measuring, auto clean and its safe targets, where to look, and what never to touch. */
function ReclaimSettings({ settings, save }: TabProps) {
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
    <Group title={t("settings.reclaim.title")} icon={<Icon.Disk />}>
      <Field label={t("settings.reclaim.measure")} hint={t("settings.reclaim.measureHint")} stack>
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
      </Field>
      <Field label={t("settings.reclaim.auto")} hint={t("settings.reclaim.autoHint")} stack>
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

      {(status?.last || status?.next || status?.preview) && (
        <div className="flex flex-col gap-1 rounded-md bg-muted/60 px-3 py-2.5 text-meta text-muted-foreground shadow-[inset_0_0_0_1px_var(--border)]">
          {status.last && (
            <p className="inline-flex items-center gap-1.5">
              <Icon.Clock />
              {status.last}
            </p>
          )}
          {status.next && <p className="pl-[22px]">{status.next}</p>}
          {status.preview && (
            <>
              <p className="flex flex-wrap items-center gap-x-2 gap-y-1 pl-[22px]">
                <span>{status.preview.summary}</span>
                <Button size="xs" variant="ghost" icon={<Icon.Eye />} onClick={() => setShowPreview((v) => !v)}>
                  {showPreview ? t("settings.reclaim.hidePreview") : t("settings.reclaim.showPreview")}
                </Button>
              </p>
              {showPreview && (
                <ul className="flex flex-col pt-1 pl-[22px]">
                  {status.preview.targets.map((x) => (
                    <li key={x.id} className="flex items-center gap-2 py-0.5 text-foreground">
                      <span className="min-w-0 flex-1 truncate" title={x.name}>
                        {x.name}
                      </span>
                      <span className="numeral shrink-0 font-mono text-fine text-muted-foreground">{x.size}</span>
                    </li>
                  ))}
                </ul>
              )}
            </>
          )}
        </div>
      )}

      {!off &&
        status?.skipped.map((s) => (
          <p key={s.id} className="flex items-center gap-2 text-meta text-muted-foreground">
            <span className="min-w-0 flex-1">{t("settings.reclaim.skipped", { name: s.name })}</span>
            <Button
              size="xs"
              variant="ghost"
              onClick={() => {
                setIncludeError(null);
                void autoCleanInclude(s.id)
                  .then(refresh)
                  .catch((e: unknown) => setIncludeError(String(e)));
              }}
            >
              {t("settings.reclaim.includeAgain")}
            </Button>
          </p>
        ))}
      {includeError && <Problem>{includeError}</Problem>}

      {groups.length > 0 && (
        <div className={`flex flex-col gap-2 pt-1 transition-opacity duration-[var(--dur)] ${off ? "opacity-45" : ""}`}>
          {groups.map((g) => (
            <div key={g.group}>
              <h4 className="pb-1 text-meta font-medium text-muted-foreground">{g.group}</h4>
              <ul className="flex flex-col gap-0.5">
                {g.targets.map((x) => (
                  <li key={x.id} className="flex items-center gap-2 py-0.5">
                    <span className="min-w-0 flex-1">
                      <Checkbox
                        label={x.name}
                        checked={settings.auto_clean_targets.includes(x.id)}
                        disabled={off}
                        onChange={(v) => void toggleTarget(x.id, v)}
                      >
                        <span className="block truncate" title={x.name}>
                          {x.name}
                        </span>
                      </Checkbox>
                    </span>
                    <span className="numeral shrink-0 font-mono text-fine text-muted-foreground">{x.size ?? t("settings.reclaim.notFound")}</span>
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </div>
      )}

      <SubHead>{t("settings.reclaim.build")}</SubHead>
      <Switch
        label={t("settings.reclaim.agentFolders")}
        hint={t("settings.reclaim.agentFoldersHint")}
        checked={settings.reclaim_agent_folders}
        onChange={(v) => void save({ reclaim_agent_folders: v })}
      />
      <Field label={t("settings.reclaim.alsoLook")} hint={t("settings.reclaim.buildHint")} stack>
        <FolderList
          paths={settings.reclaim_roots}
          onChange={(paths) => save({ reclaim_roots: paths })}
          placeholder="~/code"
          ariaLabel={t("settings.reclaim.folderLabel")}
        />
      </Field>
      <Switch
        label={t("settings.reclaim.downloads")}
        hint={t("settings.reclaim.downloadsHint")}
        checked={settings.reclaim_downloads}
        onChange={(v) => void save({ reclaim_downloads: v })}
      />

      <SubHead>{t("settings.reclaim.never")}</SubHead>
      <Field label={t("settings.reclaim.neverLabel")} hint={t("settings.reclaim.neverHelp")} stack>
        <FolderList
          paths={settings.reclaim_exclude}
          onChange={(paths) => save({ reclaim_exclude: paths })}
          placeholder="~/code/keep-this"
          ariaLabel={t("settings.reclaim.neverLabel")}
        />
      </Field>
    </Group>
  );
}

/** A list of folders typed as paths: each is checked and normalised by the backend before it is added. */
function FolderList({
  paths,
  onChange,
  placeholder,
  ariaLabel,
}: {
  paths: string[];
  onChange: (paths: string[]) => Promise<boolean>;
  placeholder: string;
  ariaLabel: string;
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
            <li key={p} className="flex items-center gap-2 rounded-sm bg-muted/60 py-1 pr-1 pl-2.5">
              <Icon.Folder />
              <span className="min-w-0 flex-1 truncate font-mono text-fine text-foreground" title={p}>
                {p}
              </span>
              <Button size="xs" variant="ghost" onClick={() => void onChange(paths.filter((x) => x !== p))}>
                {t("settings.remove")}
              </Button>
            </li>
          ))}
        </ul>
      )}
      <div className="flex items-center gap-2">
        <TextInput
          value={text}
          onChange={(v) => {
            setText(v);
            setError(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") add();
          }}
          label={ariaLabel}
          placeholder={placeholder}
          size="sm"
          mono
          invalid={error !== null}
          className="flex-1"
        />
        <Button size="sm" variant="secondary" icon={<Icon.Plus />} busy={busy} disabled={text.trim() === "" || busy} onClick={add}>
          {t("settings.add")}
        </Button>
      </div>
      {error && <Problem>{error}</Problem>}
    </div>
  );
}

/* ------------------------------------------------------------------ bits */

function Labelled({ icon, children }: { icon: ReactNode; children: ReactNode }) {
  return (
    <span className="inline-flex items-center gap-1">
      <span className="opacity-75 [&>svg]:h-3.5 [&>svg]:w-3.5">{icon}</span>
      {children}
    </span>
  );
}

function Mono({ children }: { children: ReactNode }) {
  return <span className="font-mono text-soft-foreground">{children}</span>;
}

/** An error in the flow of a card: a glyph and the words, said aloud. */
function Problem({ children }: { children: ReactNode }) {
  return (
    <p role="alert" className="flex items-start gap-1.5 text-meta leading-snug text-destructive-ink">
      <span className="mt-px inline-flex shrink-0">
        <Icon.Stop />
      </span>
      <span className="min-w-0 [overflow-wrap:anywhere]">{children}</span>
    </p>
  );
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
