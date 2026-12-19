import { useRef, type ReactNode } from "react";
import { useT } from "../i18n";
import { keys } from "../lib/keys";
import { Icon, Mark } from "./icons";
import { IconButton, Kbd } from "./ui";

interface Props {
  /** Brand name in the popover, view title in the main window. */
  name: string;
  /** Show the brand mark before the name. */
  brand: boolean;
  /** Badge after the name; omitted when the tabs carry the counts. */
  count?: number | undefined;
  /** Under the brand row (popover tabs). */
  tabs?: ReactNode | undefined;
  /** The filter field; hidden on views with nothing to filter. */
  search?: boolean;
  placeholder?: string | undefined;
  query: string;
  onQuery: (q: string) => void;
  showAll: boolean;
  hiddenCount: number;
  /** The eye: only where ports are listed. */
  onToggleShowAll?: (() => void) | undefined;
  pinned: boolean;
  /** Popover only; the main window does not close on blur. */
  onTogglePin?: (() => void) | undefined;
  onRescan: () => void;
  /** Popover only: open the main window. */
  onOpenWindow?: (() => void) | undefined;
  settingsOpen: boolean;
  /** Popover only; the main window has a Settings tab. */
  onToggleSettings?: (() => void) | undefined;
  /** Popover only: open the command palette. */
  onOpenPalette?: (() => void) | undefined;
  /** Extra buttons before the rescan one (the Now tab's Customize menu). */
  actions?: ReactNode;
}

export function Header(p: Props) {
  const { t } = useT();
  const input = useRef<HTMLInputElement>(null);

  return (
    <header className="flex flex-col gap-2 px-3 pt-3.5 pb-2">
      <div className="flex items-center gap-2">
        <span className="flex items-center gap-1.5">
          {p.brand && (
            <span className="text-foreground" aria-hidden>
              <Mark accent />
            </span>
          )}
          <span className="text-title font-semibold tracking-[-0.01em] text-foreground">{p.name}</span>
        </span>
        {p.count !== undefined && (
          <span
            className="tnum rounded-xs bg-muted px-1.5 py-px font-mono text-fine font-medium text-soft-foreground"
            title={t("shell.header.listening", { count: p.count })}
          >
            {p.count}
          </span>
        )}
        <div className="flex-1" />
        {p.actions}
        {p.onOpenPalette && (
          <IconButton label={t("shell.header.commands")} onClick={p.onOpenPalette}>
            <Icon.Search />
          </IconButton>
        )}
        {p.onToggleShowAll && (
          <IconButton
            label={p.showAll ? t("shell.header.hideSystem") : t("shell.header.showHidden", { count: p.hiddenCount })}
            active={p.showAll}
            onClick={p.onToggleShowAll}
          >
            <Icon.Eye off={!p.showAll} />
          </IconButton>
        )}
        <IconButton label={t("shell.header.rescan")} onClick={p.onRescan}>
          <Icon.Refresh />
        </IconButton>
        {p.onTogglePin && (
          <IconButton label={p.pinned ? t("shell.header.closeOnBlur") : t("shell.header.keepOpen")} active={p.pinned} onClick={p.onTogglePin}>
            <Icon.Pin />
          </IconButton>
        )}
        {p.onOpenWindow && (
          <IconButton label={t("shell.header.openWindow")} onClick={p.onOpenWindow}>
            <Icon.Window />
          </IconButton>
        )}
        {p.onToggleSettings && (
          <IconButton label={t("shell.header.settings")} active={p.settingsOpen} onClick={p.onToggleSettings}>
            <Icon.Gear />
          </IconButton>
        )}
      </div>

      {p.tabs}

      {p.search !== false && (
        <label className="group relative block">
          <span className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-muted-foreground transition-colors group-focus-within:text-soft-foreground">
            <Icon.Search />
          </span>
          <input
            ref={input}
            type="search"
            value={p.query}
            onChange={(e) => p.onQuery(e.target.value)}
            placeholder={p.placeholder ?? t("shell.header.placeholder")}
            autoFocus
            spellCheck={false}
            autoCorrect="off"
            autoCapitalize="off"
            className="h-8 w-full rounded-sm bg-muted pr-9 pl-8 text-body text-foreground outline-none transition-[background-color,box-shadow] duration-150 placeholder:text-muted-foreground focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
          />
          <span className="pointer-events-none absolute top-1/2 right-2 -translate-y-1/2 opacity-70 transition-opacity group-focus-within:opacity-0">
            <Kbd>{keys("⌘F")}</Kbd>
          </span>
        </label>
      )}
    </header>
  );
}
