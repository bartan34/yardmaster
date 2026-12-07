import { useT } from "../i18n";
import { patchSettings } from "../lib/ipc";
import type { AppSettings, LimitStyle, UsageLimits } from "../types";
import { Icon } from "./icons";
import { LimitGauge } from "./LimitGauge";
import { limitKey } from "./LimitsOrder";
import { AnchoredMenu } from "./NowMenu";
import { Segmented, VendorDot } from "./ui";

const windowId = (l: UsageLimits, key: string) => `${limitKey(l)}/${key}`;

/**
 * The tools the Now Limits tile draws: Rust already sent them in the shared order and
 * left out the globally hidden ones; this drops the ones hidden on Now only, and the
 * windows hidden on Now only.
 */
export function nowLimits(limits: UsageLimits[] | null, settings: AppSettings): UsageLimits[] {
  return (limits ?? [])
    .filter((l) => !settings.limits_hidden.includes(limitKey(l)) && !settings.now_limits_hidden.includes(limitKey(l)))
    .map((l) => ({ ...l, windows: l.windows.filter((w) => !settings.now_windows_hidden.includes(windowId(l, w.key))) }));
}

/**
 * Full-width Limits tile: one column per tool with its windows drawn in the chosen
 * style. A tool without a reading shares one `ink-3` line, never 0 %. The gear changes
 * the style and what shows here (Now only).
 */
export function LimitsTile({
  limits,
  settings,
  onOpenUsage,
}: {
  limits: UsageLimits[] | null;
  settings: AppSettings;
  onOpenUsage: () => void;
}) {
  const { t } = useT();
  const style = settings.now_limit_style;
  const shown = nowLimits(limits, settings);
  // A tool whose every window was hidden here has nothing to draw, but is not "no data".
  const read = shown.filter((l) => l.windows.length > 0);
  const unread = shown.filter((l) => (limits ?? []).find((o) => limitKey(o) === limitKey(l))?.windows.length === 0);
  return (
    <section aria-label={t("now.tile.limits")} className="flex flex-col gap-2 rounded-row bg-wash px-3 py-2.5">
      <div className="flex items-center gap-2">
        <button
          type="button"
          title={t("now.limits.openUsage")}
          onClick={onOpenUsage}
          className="rounded-control text-meta text-ink-3 transition-colors hover:text-ink"
        >
          {t("now.tile.limits")}
        </button>
        <div className="flex-1" />
        <LimitsMenu limits={limits} settings={settings} onOpenUsage={onOpenUsage} />
      </div>
      {!limits ? (
        <span className="text-meta text-ink-3">{t("now.limits.reading")}</span>
      ) : read.length === 0 && unread.length === 0 ? (
        <span className="text-meta text-ink-3">
          {limits.length === 0 ? t("now.limits.noData") : t("now.limits.allHidden")}
        </span>
      ) : (
        <>
          {read.length > 0 && (
            <div
              className={
                style === "bar"
                  ? "grid grid-cols-[repeat(auto-fit,minmax(260px,1fr))] gap-x-6 gap-y-3"
                  : "flex flex-wrap items-start gap-x-8 gap-y-3"
              }
            >
              {read.map((l) => (
                <div key={limitKey(l)} className="flex min-w-0 flex-col gap-2">
                  <span className="inline-flex items-center gap-1.5 text-meta text-ink-2">
                    <VendorDot agent={limitKey(l)} />
                    <span className="truncate">{l.title}</span>
                  </span>
                  <div className={style === "bar" ? "flex flex-col gap-2.5" : "flex flex-wrap gap-3"}>
                    {l.windows.map((w) => (
                      <LimitGauge key={w.key} tool={l.title} window={w} style={style} />
                    ))}
                  </div>
                </div>
              ))}
            </div>
          )}
          {unread.length > 0 && (
            <p className="truncate text-fine text-ink-3" title={unread.map((l) => l.missing ?? l.title).join("\n")}>
              {t("now.limits.noLocalData", { tools: unread.map((l) => l.title).join(", ") })}
            </p>
          )}
        </>
      )}
    </section>
  );
}

/** The tile's gear: style, then which tools and windows show on Now. */
function LimitsMenu({
  limits,
  settings,
  onOpenUsage,
}: {
  limits: UsageLimits[] | null;
  settings: AppSettings;
  onOpenUsage: () => void;
}) {
  const { t } = useT();
  const styles: { value: LimitStyle; label: string }[] = [
    { value: "ring", label: t("now.limits.style.ring") },
    { value: "bar", label: t("now.limits.style.bar") },
    { value: "number", label: t("now.limits.style.number") },
  ];
  // Tools hidden everywhere stay out of this list: Usage is where they come back.
  const tools = (limits ?? []).filter((l) => !settings.limits_hidden.includes(limitKey(l)));
  const save = (patch: Partial<AppSettings> | ((cur: AppSettings) => Partial<AppSettings>)) =>
    void patchSettings(patch).catch(() => undefined);
  const toggle = (list: string[], id: string, on: boolean) => (on ? list.filter((x) => x !== id) : [...list.filter((x) => x !== id), id]);

  return (
    <AnchoredMenu label={t("now.limits.menu.label")} icon={<Icon.Gear />}>
      {(close) => (
        <div className="flex flex-col gap-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-meta text-ink-2">{t("now.limits.menu.style")}</span>
            <Segmented
              size="sm"
              label={t("now.limits.menu.styleLabel")}
              value={settings.now_limit_style}
              options={styles}
              onChange={(v) => save({ now_limit_style: v })}
            />
          </div>
          <div className="flex flex-col gap-1.5 border-t border-line pt-2">
            <span className="text-fine text-ink-3">{t("now.limits.menu.show")}</span>
            {tools.length === 0 && <span className="text-meta text-ink-3">{t("now.limits.menu.noTools")}</span>}
            {tools.map((l) => {
              const key = limitKey(l);
              const on = !settings.now_limits_hidden.includes(key);
              return (
                <div key={key} className="flex flex-col gap-0.5">
                  <label className="flex h-6 cursor-pointer items-center gap-2 rounded-control px-1 text-ui text-ink hover:bg-wash">
                    <input
                      type="checkbox"
                      checked={on}
                      onChange={(e) => {
                        const checked = e.target.checked;
                        save((cur) => ({ now_limits_hidden: toggle(cur.now_limits_hidden, key, checked) }));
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
                            checked={!settings.now_windows_hidden.includes(id)}
                            onChange={(e) => {
                              const checked = e.target.checked;
                              save((cur) => ({ now_windows_hidden: toggle(cur.now_windows_hidden, id, checked) }));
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
          <button
            type="button"
            onClick={() => {
              close();
              onOpenUsage();
            }}
            className="self-start rounded-control text-fine text-ink-3 underline-offset-2 hover:text-ink hover:underline"
          >
            {t("now.limits.menu.order")}
          </button>
        </div>
      )}
    </AnchoredMenu>
  );
}
