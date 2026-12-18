import { t } from "../i18n";
import type { AppSettings } from "../types";

/** The sections of the popover's Now tab. A new one is one more line here and one more case in `NowPopover`. */
export type PopoverSectionId = "agents" | "usage" | "disk";

export interface PopoverSectionDef {
  id: PopoverSectionId;
  title: string;
}

/** Every section in default order. */
export const POPOVER_SECTIONS: readonly PopoverSectionDef[] = [
  // `title` is a getter so it follows the language each time a component renders it.
  {
    id: "agents",
    get title() {
      return t("settings.popoverSection.agents");
    },
  },
  {
    id: "usage",
    get title() {
      return t("settings.popoverSection.usage");
    },
  },
  {
    id: "disk",
    get title() {
      return t("settings.popoverSection.disk");
    },
  },
];

export interface ArrangedSection {
  def: PopoverSectionDef;
  hidden: boolean;
  collapsed: boolean;
}

type Layout = Pick<AppSettings, "popover_sections" | "popover_sections_hidden" | "popover_sections_collapsed">;

/** Ids saved before "Limits" and "Tokens today" became one "Usage & limits" (popover sections and Now tiles alike). */
const LEGACY_USAGE = ["limits", "tokens"];

/**
 * A saved order with the two old ids as one `usage`, where Limits was (else where Tokens
 * was), unless `usage` is already saved.
 */
export function migrateOrder(ids: readonly string[]): string[] {
  const has = (id: string) => ids.includes(id);
  const at = has("usage") ? null : has("limits") ? "limits" : has("tokens") ? "tokens" : null;
  return ids.flatMap((id) => (id === at ? ["usage"] : LEGACY_USAGE.includes(id) ? [] : [id]));
}

/** Whether a hidden or folded list marks `id`: `usage` counts as marked when both old ids are. */
export function marks(list: readonly string[], id: string): boolean {
  return list.includes(id) || (id === "usage" && LEGACY_USAGE.every((x) => list.includes(x)));
}

/**
 * Every section in the user's order: the saved ids that exist (once each), then the rest
 * in default order. Unknown ids are ignored.
 */
export function arrangeSections(settings: Layout): ArrangedSection[] {
  const known = new Map(POPOVER_SECTIONS.map((s) => [s.id as string, s]));
  const ids: string[] = [];
  for (const id of migrateOrder(settings.popover_sections)) if (known.has(id) && !ids.includes(id)) ids.push(id);
  for (const s of POPOVER_SECTIONS) if (!ids.includes(s.id)) ids.push(s.id);
  return ids.flatMap((id) => {
    const def = known.get(id);
    return def
      ? [
          {
            def,
            hidden: marks(settings.popover_sections_hidden, id),
            collapsed: marks(settings.popover_sections_collapsed, id),
          },
        ]
      : [];
  });
}

/**
 * `list` without `id` when `on`, with it (once, at the end) when not. Changing `usage`
 * also drops the two old ids it replaced, so they cannot keep it hidden or folded.
 */
export function toggled(list: string[], id: string, on: boolean): string[] {
  const rest = list.filter((x) => x !== id && !(id === "usage" && LEGACY_USAGE.includes(x)));
  return on ? rest : [...rest, id];
}
