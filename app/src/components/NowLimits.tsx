import { useT } from "../i18n";
import { patchSettings } from "../lib/ipc";
import { withoutWindows, type ShownLimits } from "../lib/limits";
import type { AppSettings, UsageLimits } from "../types";
import { Icon } from "./icons";
import { limitKey } from "./LimitsOrder";
import { AnchoredMenu } from "./NowMenu";
import { VendorDot } from "./ui";

const windowId = (l: UsageLimits, key: string) => `${limitKey(l)}/${key}`;

/**
 * The tools Now's "Usage & limits" tile draws: Rust already sent them in the shared
 * order and left out the globally hidden ones; this drops the ones hidden on Now only,
 * and the windows hidden on Now only.
 */
export function nowLimits(limits: UsageLimits[] | null, settings: AppSettings): ShownLimits[] {
  return (limits ?? [])
    .filter((l) => !settings.limits_hidden.includes(limitKey(l)) && !settings.now_limits_hidden.includes(limitKey(l)))
    .map((l) => withoutWindows(l, (key) => settings.now_windows_hidden.includes(windowId(l, key))));
}

/** The "Usage & limits" tile's gear: which tools and windows show on Now, and a way to Usage to order them. */
export function LimitsMenu({
  limits,
  settings,
  onOpenUsage,
}: {
  limits: UsageLimits[] | null;
  settings: AppSettings;
  onOpenUsage: () => void;
}) {
  const { t } = useT();
  // Tools hidden everywhere stay out of this list: Usage is where they come back.
  const tools = (limits ?? []).filter((l) => !settings.limits_hidden.includes(limitKey(l)));
  const save = (patch: Partial<AppSettings> | ((cur: AppSettings) => Partial<AppSettings>)) =>
    void patchSettings(patch).catch(() => undefined);
  const toggle = (list: string[], id: string, on: boolean) => (on ? list.filter((x) => x !== id) : [...list.filter((x) => x !== id), id]);

  return (
    <AnchoredMenu label={t("now.limits.menu.label")} icon={<Icon.Gear />}>
      {(close) => (
        <div className="flex flex-col gap-2.5">
          <div className="flex flex-col gap-1.5">
            <span className="text-fine text-muted-foreground">{t("now.limits.menu.show")}</span>
            {tools.length === 0 && <span className="text-meta text-muted-foreground">{t("now.limits.menu.noTools")}</span>}
            {tools.map((l) => {
              const key = limitKey(l);
              const on = !settings.now_limits_hidden.includes(key);
              return (
                <div key={key} className="flex flex-col gap-0.5">
                  <label className="flex h-6 cursor-pointer items-center gap-2 rounded-sm px-1 text-ui text-foreground hover:bg-muted">
                    <input
                      type="checkbox"
                      checked={on}
                      onChange={(e) => {
                        const checked = e.target.checked;
                        save((cur) => ({ now_limits_hidden: toggle(cur.now_limits_hidden, key, checked) }));
                      }}
                      className="h-3.5 w-3.5 accent-[var(--primary)]"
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
                          className="ml-6 flex h-6 cursor-pointer items-center gap-2 rounded-sm px-1 text-meta text-soft-foreground hover:bg-muted"
                        >
                          <input
                            type="checkbox"
                            checked={!settings.now_windows_hidden.includes(id)}
                            onChange={(e) => {
                              const checked = e.target.checked;
                              save((cur) => ({ now_windows_hidden: toggle(cur.now_windows_hidden, id, checked) }));
                            }}
                            className="h-3.5 w-3.5 accent-[var(--primary)]"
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
            className="self-start rounded-sm text-fine text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
          >
            {t("now.limits.menu.order")}
          </button>
        </div>
      )}
    </AnchoredMenu>
  );
}
