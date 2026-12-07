import { t, useT } from "../i18n";
import { patchSettings } from "../lib/ipc";
import type { AppSettings, LimitStyle, LimitWindows, UsageLimits, UsageMeter } from "../types";
import { Icon } from "./icons";
import { LimitGauge } from "./LimitGauge";
import { limitKey } from "./LimitsOrder";
import { AnchoredMenu } from "./NowMenu";
import { Meter, Segmented, Switch, VendorDot } from "./ui";

const styles = (): { value: LimitStyle; label: string }[] => [
  { value: "ring", label: t("usage.style.rings") },
  { value: "bar", label: t("usage.style.bars") },
  { value: "number", label: t("usage.style.numbers") },
];

const modes = (): { value: LimitWindows; label: string }[] => [
  { value: "closest", label: t("usage.popover.modeClosest") },
  { value: "all", label: t("usage.popover.modeAll") },
];

const windowId = (l: UsageLimits, key: string) => `${limitKey(l)}/${key}`;
const shortTitle = (l: UsageLimits) => l.title.split(" · ")[0] ?? l.title;

/**
 * The window a summary shows for a tool: the one nearest its limit (the highest fill; a
 * window that reset since its reading counts last), so one line per tool says the most.
 */
function tightest(l: UsageLimits): UsageMeter | undefined {
  const rank = (w: UsageMeter) => (w.reset_since ? -1 : w.fill);
  return l.windows.reduce<UsageMeter | undefined>((best, w) => (!best || rank(w) > rank(best) ? w : best), undefined);
}

/** Tools the popover's Now Limits section draws: drops tools hidden globally (`limits_hidden`) or here (`popover_limits_hidden`) and windows hidden here (`popover_windows_hidden`). Keeps tools whose windows are all hidden (with an empty `windows`). */
export function popoverLimits(limits: UsageLimits[] | null, settings: AppSettings): UsageLimits[] {
  return (limits ?? [])
    .filter((l) => !settings.limits_hidden.includes(limitKey(l)) && !settings.popover_limits_hidden.includes(limitKey(l)))
    .map((l) => ({ ...l, windows: l.windows.filter((w) => !settings.popover_windows_hidden.includes(windowId(l, w.key))) }));
}

/** One-line summary for a collapsed section, e.g. "Claude Code 43% · Codex 12%": per shown tool with a reading, the short title (title.split(" · ")[0]) and its closest window's `fill` as a percent. Empty string when nothing to show. */
export function limitsSummary(limits: UsageLimits[] | null, settings: AppSettings): string {
  return popoverLimits(limits, settings)
    .flatMap((l) => {
      const w = tightest(l);
      return w ? [`${shortTitle(l)} ${Math.round(w.fill)}%`] : [];
    })
    .join(" · ");
}

/** The section body (no title row; NowPopover draws the title row and puts the menu in it). */
export function PopoverLimits({ limits, settings }: { limits: UsageLimits[] | null; settings: AppSettings }) {
  useT();
  if (!limits) return <span className="text-meta text-ink-3">{t("usage.popover.reading")}</span>;
  const style = settings.popover_limit_style;
  const shown = popoverLimits(limits, settings);
  // A tool whose every window was hidden here has nothing to draw, but is not "no data".
  const read = shown.filter((l) => l.windows.length > 0);
  const unread = shown.filter((l) => limits.find((o) => limitKey(o) === limitKey(l))?.windows.length === 0);
  if (shown.length === 0) {
    return (
      <span className="text-meta text-ink-3">
        {limits.length === 0 ? t("usage.popover.noData") : t("usage.popover.allHidden")}
      </span>
    );
  }
  const adjust = (w: UsageMeter): UsageMeter => (settings.popover_pace ? w : { ...w, pace: null });

  return (
    <div className="flex min-w-0 flex-col gap-2">
      {read.length > 0 &&
        (settings.popover_limit_windows === "all" ? (
          <div className="flex flex-col gap-3">
            {read.map((l) => (
              <div key={limitKey(l)} className="flex min-w-0 flex-col gap-1.5">
                <span className="inline-flex items-center gap-1.5 text-meta text-ink-2">
                  <VendorDot agent={limitKey(l)} />
                  <span className="truncate">{l.title}</span>
                </span>
                <div className={style === "bar" ? "flex flex-col gap-2" : "flex flex-wrap gap-3"}>
                  {l.windows.map((w) => (
                    <LimitGauge key={w.key} tool={l.title} window={adjust(w)} style={style} />
                  ))}
                </div>
              </div>
            ))}
          </div>
        ) : style === "bar" ? (
          <div className="flex flex-col gap-2">
            {read.map((l) => {
              const w = tightest(l);
              if (!w) return null;
              const p = adjust(w);
              return (
                <Meter
                  key={limitKey(l)}
                  label={`${shortTitle(l)} · ${p.label}`}
                  value={p.used}
                  percent={p.fill}
                  note={p.reset}
                  level={p.level}
                  levelLabel={p.level_label}
                  dim={p.reset_since}
                  marker={p.pace?.marker}
                  pace={p.pace}
                />
              );
            })}
          </div>
        ) : (
          <div className="flex flex-wrap gap-x-4 gap-y-3">
            {read.map((l) => {
              const w = tightest(l);
              if (!w) return null;
              return (
                <div key={limitKey(l)} className="flex min-w-0 flex-col gap-1">
                  <span className="inline-flex items-center gap-1.5 text-fine text-ink-2">
                    <VendorDot agent={limitKey(l)} />
                    <span className="truncate">{shortTitle(l)}</span>
                  </span>
                  <LimitGauge tool={l.title} window={adjust(w)} style={style} />
                </div>
              );
            })}
          </div>
        ))}
      {unread.length > 0 && (
        <p className="truncate text-fine text-ink-3" title={unread.map((l) => l.missing ?? l.title).join("\n")}>
          {t("usage.popover.noLocalData", { tools: unread.map((l) => l.title).join(", ") })}
        </p>
      )}
    </div>
  );
}

/** The gear menu for the section's title row. */
export function PopoverLimitsMenu({ limits, settings }: { limits: UsageLimits[] | null; settings: AppSettings }) {
  useT();
  // Tools hidden everywhere stay out of this list: Usage is where they come back.
  const tools = (limits ?? []).filter((l) => !settings.limits_hidden.includes(limitKey(l)));
  const save = (patch: Partial<AppSettings> | ((cur: AppSettings) => Partial<AppSettings>)) =>
    void patchSettings(patch).catch(() => undefined);
  const toggle = (list: string[], id: string, on: boolean) => (on ? list.filter((x) => x !== id) : [...list.filter((x) => x !== id), id]);
  const paceHint = settings.show_pace ? t("usage.popover.paceHint") : t("usage.popover.paceHintOff");

  return (
    <AnchoredMenu label={t("usage.popover.menuLabel")} icon={<Icon.Gear />} width={288}>
      {() => (
        <div className="flex flex-col gap-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-meta text-ink-2">{t("usage.popover.show")}</span>
            <Segmented
              size="sm"
              label={t("usage.popover.windowsShown")}
              value={settings.popover_limit_windows}
              options={modes()}
              onChange={(v) => save({ popover_limit_windows: v })}
            />
          </div>
          <div className="flex items-center justify-between gap-2">
            <span className="text-meta text-ink-2">{t("usage.popover.style")}</span>
            <Segmented
              size="sm"
              label={t("usage.style.label")}
              value={settings.popover_limit_style}
              options={styles()}
              onChange={(v) => save({ popover_limit_style: v })}
            />
          </div>
          <Switch label={t("usage.popover.pace")} hint={paceHint} checked={settings.popover_pace} onChange={(v) => save({ popover_pace: v })} />
          <div className="flex flex-col gap-1.5 border-t border-line pt-2">
            <span className="text-fine text-ink-3">{t("usage.popover.showHere")}</span>
            {tools.length === 0 && <span className="text-meta text-ink-3">{t("usage.popover.noTools")}</span>}
            {tools.map((l) => {
              const key = limitKey(l);
              const on = !settings.popover_limits_hidden.includes(key);
              return (
                <div key={key} className="flex flex-col gap-0.5">
                  <label className="flex h-6 cursor-pointer items-center gap-2 rounded-control px-1 text-ui text-ink hover:bg-wash">
                    <input
                      type="checkbox"
                      checked={on}
                      onChange={(e) => {
                        const checked = e.target.checked;
                        save((cur) => ({ popover_limits_hidden: toggle(cur.popover_limits_hidden, key, checked) }));
                      }}
                      className="h-3.5 w-3.5 accent-[var(--accent)]"
                    />
                    <VendorDot agent={key} />
                    <span className="min-w-0 flex-1 truncate">{l.title}</span>
                  </label>
                  {on &&
                    l.windows.map((w) => {
                      const id = windowId(l, w.key);
                      return (
                        <label
                          key={w.key}
                          className="ml-6 flex h-6 cursor-pointer items-center gap-2 rounded-control px-1 text-meta text-ink-2 hover:bg-wash"
                        >
                          <input
                            type="checkbox"
                            checked={!settings.popover_windows_hidden.includes(id)}
                            onChange={(e) => {
                              const checked = e.target.checked;
                              save((cur) => ({ popover_windows_hidden: toggle(cur.popover_windows_hidden, id, checked) }));
                            }}
                            className="h-3.5 w-3.5 accent-[var(--accent)]"
                          />
                          <span className="min-w-0 flex-1 truncate">{w.label}</span>
                        </label>
                      );
                    })}
                </div>
              );
            })}
          </div>
        </div>
      )}
    </AnchoredMenu>
  );
}
