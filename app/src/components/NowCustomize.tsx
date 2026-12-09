import { useT } from "../i18n";
import { patchSettings } from "../lib/ipc";
import type { AppSettings } from "../types";
import { Icon } from "./icons";
import { AnchoredMenu } from "./NowMenu";
import { arrangeTiles } from "./NowTiles";
import { OrderList } from "./OrderList";
import { Button, Switch } from "./ui";

/** The header's Customize button: which tiles show, in what order, and the popover's Now tab. */
export function NowCustomize({ settings }: { settings: AppSettings }) {
  const { t } = useT();
  const save = (patch: Partial<AppSettings> | ((cur: AppSettings) => Partial<AppSettings>)) =>
    void patchSettings(patch).catch(() => undefined);
  const tiles = arrangeTiles(settings);
  const ids = tiles.map((x) => x.def.id);
  const customised = settings.now_tiles.length > 0 || settings.now_tiles_hidden.length > 0;

  const tileTitle = (id: string, fallback: string): string => {
    switch (id) {
      case "agents":
        return t("settings.nowCustomize.tile.agents");
      case "tokens":
        return t("settings.nowCustomize.tile.tokens");
      case "disk":
        return t("settings.nowCustomize.tile.disk");
      case "limits":
        return t("settings.nowCustomize.tile.limits");
      case "sessions":
        return t("settings.nowCustomize.tile.sessions");
      case "ports":
        return t("settings.nowCustomize.tile.ports");
      default:
        return fallback;
    }
  };

  const moveTo = (from: number, to: number) => {
    const next = [...ids];
    const [moved] = next.splice(from, 1);
    if (moved === undefined) return;
    next.splice(to, 0, moved);
    save({ now_tiles: next });
  };

  return (
    <AnchoredMenu label={t("settings.customizeNow")} icon={<Icon.Sliders />} width={320}>
      {() => (
        <div className="flex flex-col gap-1">
          <span className="px-1 text-fine text-ink-3">{t("settings.nowCustomize.tiles")}</span>
          <OrderList
            label={t("settings.nowCustomize.tiles")}
            items={tiles.map((x) => ({ id: x.def.id, title: tileTitle(x.def.id, x.def.title), shown: !x.hidden }))}
            onMove={moveTo}
            onShow={(id, on) =>
              save((cur) => ({
                now_tiles_hidden: on
                  ? cur.now_tiles_hidden.filter((x) => x !== id)
                  : [...cur.now_tiles_hidden.filter((x) => x !== id), id],
              }))
            }
          />
          <div className="mt-1 border-t border-line pt-1.5">
            <Switch
              label={t("settings.nowCustomize.pin")}
              hint={t("settings.nowCustomize.pinHint")}
              checked={settings.popover_now}
              onChange={(v) => save({ popover_now: v })}
            />
          </div>
          <div className="flex justify-end pt-1">
            <Button
              size="sm"
              variant="ghost"
              disabled={!customised}
              onClick={() => save({ now_tiles: [], now_tiles_hidden: [] })}
            >
              {t("settings.resetLayout")}
            </Button>
          </div>
        </div>
      )}
    </AnchoredMenu>
  );
}
