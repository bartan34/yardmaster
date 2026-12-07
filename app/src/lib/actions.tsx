import { t } from "../i18n";
import { Icon, OpenerIcon } from "../components/icons";
import type { MenuItem } from "../components/ContextMenu";
import { keys } from "./keys";
import {
  copyText,
  explainOpen,
  explainPrompt,
  openIn,
  openInBrowser,
  revealCwd,
  toggleHidden,
  togglePin,
} from "./ipc";
import { ASSISTANT_NAMES, SEARCH_ENGINE_NAMES, type AppSettings, type Opener, type PortRow } from "../types";

/**
 * Every non-destructive action a row offers, in display order. Shared by the detail
 * panel and the context menu so the two never drift apart. Stop is handled separately
 * because it has a confirmation flow.
 */
export function rowActions(
  row: PortRow,
  openers: Opener[],
  settings: AppSettings,
  onFlash: (text: string) => void,
): MenuItem[] {
  const { display: d, entry: e, key } = row;
  const items: MenuItem[] = [];

  if (d.url) {
    const url = d.url;
    items.push({
      id: "open",
      label: t("shell.actions.openBrowser"),
      icon: <Icon.External />,
      shortcut: keys("⌘O"),
      onSelect: () => void openInBrowser(url).catch((err: unknown) => onFlash(String(err))),
    });
    items.push({
      id: "copy-url",
      label: t("shell.actions.copyUrl"),
      icon: <Icon.Copy />,
      onSelect: () =>
        void copyText(url)
          .then(() => onFlash(t("shell.actions.copiedUrl")))
          .catch((err: unknown) => onFlash(String(err))),
    });
  }
  if (d.lan_url) {
    const lan = d.lan_url;
    items.push({
      id: "copy-lan",
      label: t("shell.actions.copyLan"),
      icon: <Icon.Globe />,
      onSelect: () =>
        void copyText(lan)
          .then(() => onFlash(t("shell.flash.copied", { value: lan })))
          .catch((err: unknown) => onFlash(String(err))),
    });
  }
  items.push({
    id: "copy-port",
    label: t("shell.actions.copyPort"),
    icon: <Icon.Copy />,
    shortcut: keys("⌘⇧C"),
    onSelect: () =>
      void copyText(String(key.port))
        .then(() => onFlash(t("shell.flash.copied", { value: key.port })))
        .catch((err: unknown) => onFlash(String(err))),
  });

  const hasFolder = Boolean(e.cwd) && e.cwd_exists;
  if (hasFolder) {
    items.push("separator");
    items.push({
      id: "reveal",
      label: t("shell.actions.reveal"),
      icon: <Icon.Folder />,
      onSelect: () => void revealCwd(key).catch((err: unknown) => onFlash(String(err))),
    });
    for (const o of openers) {
      items.push({
        id: `open-${o.id}`,
        label: t("shell.actions.openIn", { name: o.name }),
        short: o.name,
        icon: <OpenerIcon {...o} />,
        onSelect: () => void openIn(key, o.id).catch((err: unknown) => onFlash(String(err))),
      });
    }
  }

  // "What is this?": a prompt for the clipboard, the configured assistant, or a search.
  items.push("separator");
  items.push({
    id: "explain-copy",
    label: t("shell.actions.copyPrompt"),
    icon: <Icon.Sparkle />,
    onSelect: () =>
      void explainPrompt(key)
        .then((text) => copyText(text))
        .then(() => onFlash(t("shell.actions.promptCopied")))
        .catch((err: unknown) => onFlash(String(err))),
  });
  items.push({
    id: "explain-ask",
    label: t("shell.actions.ask", { name: ASSISTANT_NAMES[settings.assistant] }),
    icon: <Icon.Chat />,
    onSelect: () => void explainOpen(key, "assistant").catch((err: unknown) => onFlash(String(err))),
  });
  items.push({
    id: "explain-search",
    label: t("shell.actions.search", { name: SEARCH_ENGINE_NAMES[settings.search_engine] }),
    icon: <Icon.Search />,
    onSelect: () => void explainOpen(key, "search").catch((err: unknown) => onFlash(String(err))),
  });

  items.push("separator");
  items.push({
    id: "pin",
    label: d.pinned ? t("shell.actions.unpin") : t("shell.actions.pin"),
    icon: <Icon.Star filled={d.pinned} />,
    shortcut: keys("⌘P"),
    onSelect: () => void togglePin(key).catch((err: unknown) => onFlash(String(err))),
  });
  items.push({
    id: "hide",
    label: d.user_hidden ? t("shell.actions.unhide") : t("shell.actions.hide"),
    icon: <Icon.Eye off={!d.user_hidden} />,
    onSelect: () => void toggleHidden(key).catch((err: unknown) => onFlash(String(err))),
  });

  return items;
}

/** Whether Stop may be offered at all (protected rows show a note instead). */
export function canStop(row: PortRow): boolean {
  return !row.entry.classification.protected_by_default && row.entry.same_user;
}
