import { useT } from "../i18n";
import { patchSettings } from "../lib/ipc";
import type { AppSettings } from "../types";
import { Icon } from "./icons";
import { LAYOUT_OFF } from "./now/NowView";
import { AnchoredMenu } from "./NowMenu";
import { toggled } from "./popoverSections";
import { Button, Switch } from "./ui";

/**
 * The Now header's Customize button: the summary's figures and limit rings, the
 * inspector (off: rows open in place), and the popover's Now tab.
 *
 * The layout switches are kept as ids in `now_tiles_hidden` for now, so no setting
 * changes shape; an id there turns that part off.
 */
export function NowCustomize({ settings }: { settings: AppSettings }) {
  const { t } = useT();
  const save = (patch: Partial<AppSettings> | ((cur: AppSettings) => Partial<AppSettings>)) =>
    void patchSettings(patch).catch(() => undefined);
  const on = (id: string) => !settings.now_tiles_hidden.includes(id);
  const set = (id: string, value: boolean) => save((cur) => ({ now_tiles_hidden: toggled(cur.now_tiles_hidden, id, value) }));
  const customised = settings.now_tiles.length > 0 || settings.now_tiles_hidden.length > 0;

  return (
    <AnchoredMenu label={t("settings.customizeNow")} icon={<Icon.Sliders />} width={320}>
      {() => (
        <div className="flex flex-col gap-1">
          <span className="px-1 text-fine text-muted-foreground">{t("now.customize.layout")}</span>
          <Switch
            label={t("now.customize.summary")}
            hint={t("now.customize.summaryHint")}
            checked={on(LAYOUT_OFF.summary)}
            onChange={(v) => set(LAYOUT_OFF.summary, v)}
          />
          <Switch
            label={t("now.customize.rings")}
            hint={t("now.customize.ringsHint")}
            checked={on(LAYOUT_OFF.rings)}
            onChange={(v) => set(LAYOUT_OFF.rings, v)}
          />
          <Switch
            label={t("now.customize.inspector")}
            hint={t("now.customize.inspectorHint")}
            checked={on(LAYOUT_OFF.inspector)}
            onChange={(v) => set(LAYOUT_OFF.inspector, v)}
          />
          <div className="mt-1 border-t border-border pt-1.5">
            <Switch
              label={t("settings.nowCustomize.pin")}
              hint={t("settings.nowCustomize.pinHint")}
              checked={settings.popover_now}
              onChange={(v) => save({ popover_now: v })}
            />
          </div>
          <div className="flex justify-end pt-1">
            <Button size="sm" variant="ghost" disabled={!customised} onClick={() => save({ now_tiles: [], now_tiles_hidden: [] })}>
              {t("settings.resetLayout")}
            </Button>
          </div>
        </div>
      )}
    </AnchoredMenu>
  );
}
