import { t as tr, useT } from "../i18n";
import { patchSettings } from "../lib/ipc";
import { closestWindow, withoutWindows, type ShownLimits } from "../lib/limits";
import type { AppSettings, LimitWindows, UsageLimits, UsageMeter } from "../types";
import { Icon } from "./icons";
import { limitKey } from "./LimitsOrder";
import { PanelButton } from "./PopoverCustomize";
import { Checkbox, Segmented, Switch, VendorDot } from "./ui";

const modes = (): { value: LimitWindows; label: string }[] => [
  { value: "closest", label: tr("usage.popover.modeClosest") },
  { value: "all", label: tr("usage.popover.modeAll") },
];

const windowId = (l: UsageLimits, key: string) => `${limitKey(l)}/${key}`;
const shortTitle = (l: UsageLimits) => l.title.split(" · ")[0] ?? l.title;

/**
 * The window a summary shows for a tool: the one nearest its limit, as Rust ranks them
 * (`closest`; a window that reset since its reading counts last), so one line per tool
 * says the most. Shared with the Usage page's agent cards.
 */
const tightest = (l: UsageLimits): UsageMeter | undefined => closestWindow(l);

/** Tools the popover's "Usage & limits" section draws: drops tools hidden globally (`limits_hidden`) or here (`popover_limits_hidden`) and windows hidden here (`popover_windows_hidden`). Keeps tools whose windows are all hidden (with an empty `windows`). */
export function popoverLimits(limits: UsageLimits[] | null, settings: AppSettings): ShownLimits[] {
  return (limits ?? [])
    .filter((l) => !settings.limits_hidden.includes(limitKey(l)) && !settings.popover_limits_hidden.includes(limitKey(l)))
    .map((l) => withoutWindows(l, (key) => settings.popover_windows_hidden.includes(windowId(l, key))));
}

/** One-line summary for a collapsed section, e.g. "Claude Code 43% · Codex 12%": per shown tool with a reading, the short title (title.split(" · ")[0]) and its closest window's `percent` (past 100 when over). Empty string when nothing to show. */
export function limitsSummary(limits: UsageLimits[] | null, settings: AppSettings): string {
  return popoverLimits(limits, settings)
    .flatMap((l) => {
      const w = tightest(l);
      return w ? [`${shortTitle(l)} ${Math.round(w.percent)}%`] : [];
    })
    .join(" · ");
}

/** The gear menu for the "Usage & limits" title row: whether rows open on every window, the pace, and which tools and windows show. */
export function PopoverLimitsMenu({ limits, settings }: { limits: UsageLimits[] | null; settings: AppSettings }) {
  const { t } = useT();
  // Tools hidden everywhere stay out of this list: Usage is where they come back.
  const tools = (limits ?? []).filter((l) => !settings.limits_hidden.includes(limitKey(l)));
  const save = (patch: Partial<AppSettings> | ((cur: AppSettings) => Partial<AppSettings>)) =>
    void patchSettings(patch).catch(() => undefined);
  const toggle = (list: string[], id: string, on: boolean) => (on ? list.filter((x) => x !== id) : [...list.filter((x) => x !== id), id]);
  const paceHint = settings.show_pace ? t("usage.popover.paceHint") : t("usage.popover.paceHintOff");

  return (
    <PanelButton label={t("usage.popover.menuLabel")} icon={<Icon.Gear />} width={296}>
      {() => (
        <div className="flex flex-col gap-2.5">
          <span className="px-0.5 font-display text-ui font-strong text-foreground">{t("usage.popover.menuLabel")}</span>
          <div className="flex items-center justify-between gap-2 px-0.5">
            <span className="text-meta text-soft-foreground">{t("usage.popover.show")}</span>
            <Segmented
              size="sm"
              label={t("usage.popover.windowsShown")}
              value={settings.popover_limit_windows}
              options={modes()}
              onChange={(v) => save({ popover_limit_windows: v })}
            />
          </div>
          <Switch label={t("usage.popover.pace")} hint={paceHint} checked={settings.popover_pace} onChange={(v) => save({ popover_pace: v })} />
          <div className="-mx-2.5 flex flex-col gap-1 border-t border-border px-3 pt-2">
            <span className="text-fine text-muted-foreground">{t("usage.popover.showHere")}</span>
            {tools.length === 0 && <span className="text-meta text-muted-foreground">{t("usage.popover.noTools")}</span>}
            {tools.map((l) => {
              const key = limitKey(l);
              const on = !settings.popover_limits_hidden.includes(key);
              return (
                <div key={key} className="flex flex-col gap-0.5">
                  <Checkbox
                    label={l.title}
                    checked={on}
                    onChange={(checked) => save((cur) => ({ popover_limits_hidden: toggle(cur.popover_limits_hidden, key, checked) }))}
                  >
                    <span className="flex min-w-0 items-center gap-2 text-ui">
                      <VendorDot agent={key} />
                      <span className="truncate">{l.title}</span>
                    </span>
                  </Checkbox>
                  {on &&
                    l.windows.map((w) => {
                      const id = windowId(l, w.key);
                      return (
                        <span key={w.key} className="ml-6 flex">
                          <Checkbox
                            label={w.label}
                            checked={!settings.popover_windows_hidden.includes(id)}
                            onChange={(checked) => save((cur) => ({ popover_windows_hidden: toggle(cur.popover_windows_hidden, id, checked) }))}
                          >
                            <span className="truncate text-meta text-soft-foreground">{w.label}</span>
                          </Checkbox>
                        </span>
                      );
                    })}
                </div>
              );
            })}
          </div>
        </div>
      )}
    </PanelButton>
  );
}
