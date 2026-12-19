import { useRef, useState, type ReactNode } from "react";
import { useT } from "../i18n";
import { patchSettings } from "../lib/ipc";
import type { AppSettings } from "../types";
import { Popover } from "./Floating";
import { Icon } from "./icons";
import { OrderList } from "./OrderList";
import { arrangeSections, toggled } from "./popoverSections";
import { Button, IconButton } from "./ui";

/**
 * An icon button that opens a small glass panel under it (F's `Popover`: Escape, a click
 * outside, or the window losing focus close it; Tab stays inside and focus returns to the
 * button). The popover's Customize and limits menus use it.
 */
export function PanelButton({
  label,
  icon,
  width,
  children,
}: {
  /** Tooltip and spoken name of the button and the panel. */
  label: string;
  icon: ReactNode;
  width: number;
  children: (close: () => void) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLButtonElement>(null);
  const close = () => setOpen(false);
  return (
    <>
      <IconButton label={label} active={open} onClick={() => setOpen((o) => !o)} buttonRef={anchor}>
        {icon}
      </IconButton>
      <Popover anchor={anchor} open={open} onClose={close} label={label} width={width} className="p-2.5 text-left">
        {children(close)}
      </Popover>
    </>
  );
}

/** The popover Now tab's Customize panel: which sections show, in what order, Expand all, and Reset. */
export function PopoverCustomize({ settings }: { settings: AppSettings }) {
  const { t } = useT();
  const save = (patch: Partial<AppSettings> | ((cur: AppSettings) => Partial<AppSettings>)) =>
    void patchSettings(patch).catch(() => undefined);
  const sections = arrangeSections(settings);
  const hidden = sections.filter((s) => s.hidden).length;
  const ids: string[] = sections.map((s) => s.def.id);
  const noneCollapsed = settings.popover_sections_collapsed.length === 0;
  const pristine =
    settings.popover_sections.length === 0 && settings.popover_sections_hidden.length === 0 && noneCollapsed;
  const label = hidden > 0 ? t("settings.popoverCustomize.labelHidden", { count: hidden }) : t("settings.customizeNow");

  const moveTo = (from: number, to: number) => {
    const next = [...ids];
    const [moved] = next.splice(from, 1);
    if (moved === undefined) return;
    next.splice(to, 0, moved);
    save({ popover_sections: next });
  };

  return (
    <PanelButton label={label} icon={<Icon.Sliders />} width={264}>
      {() => (
        <div className="flex flex-col gap-1.5">
          <span className="px-1 font-display text-ui font-strong text-foreground">{t("settings.customizeNow")}</span>
          <span className="px-1 text-fine text-muted-foreground">{t("settings.popoverCustomize.sections")}</span>
          <OrderList
            label={t("settings.popoverCustomize.sections")}
            items={sections.map((s) => ({ id: s.def.id, title: s.def.title, shown: !s.hidden }))}
            onMove={moveTo}
            onShow={(id, on) =>
              save((cur) => ({ popover_sections_hidden: toggled(cur.popover_sections_hidden, id, on) }))
            }
          />
          <div className="-mx-2.5 mt-0.5 flex justify-between border-t border-border px-1.5 pt-1.5">
            <Button
              size="xs"
              disabled={noneCollapsed}
              onClick={() => save({ popover_sections_collapsed: [] })}
            >
              {t("settings.popoverCustomize.expandAll")}
            </Button>
            <Button
              size="xs"
              disabled={pristine}
              onClick={() =>
                save({ popover_sections: [], popover_sections_hidden: [], popover_sections_collapsed: [] })
              }
            >
              {t("settings.resetLayout")}
            </Button>
          </div>
        </div>
      )}
    </PanelButton>
  );
}
