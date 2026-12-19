import { useEffect, useMemo, useRef, useState } from "react";
import { useT } from "../i18n";
import { commandsFor, recentCommands, rememberCommand, type Command, type CommandContext } from "../lib/commands";
import { Icon } from "./icons";
import { Kbd } from "./ui";

/**
 * The popover's command palette: a text box over a list of Yardmaster actions. ↑/↓ move,
 * Enter runs, Escape closes, a click runs. It covers the panel (inside its rounded
 * corners) so it always fits the popover width; closing returns focus to whatever had it.
 */
export function CommandPalette({ context, onClose }: { context: CommandContext; onClose: () => void }) {
  const { t, lang } = useT();
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const opener = useRef<Element | null>(document.activeElement);
  const recent = useMemo(() => recentCommands(), []);
  const items = useMemo(() => commandsFor(query, recent), [query, recent, lang]);
  const active = Math.min(index, Math.max(0, items.length - 1));

  useEffect(() => {
    input.current?.focus();
    const back = opener.current;
    return () => {
      if (back instanceof HTMLElement && document.contains(back)) back.focus();
    };
  }, []);

  useEffect(() => {
    list.current?.querySelector(`[data-index="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const run = (c: Command | undefined) => {
    if (!c) return;
    if (!c.id.startsWith("find-port-")) rememberCommand(c.id);
    onClose();
    c.run(context);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    // The popover's own shortcuts (Escape hides the window) must not see these keys.
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      e.stopPropagation();
      const n = items.length;
      if (n > 0) setIndex((active + (e.key === "ArrowDown" ? 1 : -1) + n) % n);
    } else if (e.key === "Enter") {
      e.preventDefault();
      e.stopPropagation();
      run(items[active]);
    }
  };

  return (
    <div
      className="pop-in absolute inset-0 z-30 flex flex-col overflow-hidden rounded-xl bg-background pt-2 text-foreground"
      role="dialog"
      aria-label={t("shell.palette.label")}
    >
      <div className="px-3 pt-3.5 pb-2">
        <div className="field relative rounded-md">
          <span className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-muted-foreground">
            <Icon.Search />
          </span>
          <input
            ref={input}
            type="text"
            role="combobox"
            aria-expanded
            aria-controls="palette-list"
            aria-activedescendant={items[active] ? `palette-${items[active].id}` : undefined}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setIndex(0);
            }}
            onKeyDown={onKeyDown}
            placeholder={t("shell.palette.placeholder")}
            spellCheck={false}
            autoCorrect="off"
            autoCapitalize="off"
            className="h-9 w-full bg-transparent pr-12 pl-8 text-body text-foreground outline-none placeholder:text-muted-foreground"
          />
          <span className="pointer-events-none absolute top-1/2 right-2 -translate-y-1/2">
            <Kbd>esc</Kbd>
          </span>
        </div>
      </div>
      <ul ref={list} id="palette-list" role="listbox" className="scroll flex-1 overflow-y-auto px-2 pb-2">
        {items.length === 0 && <li className="px-2.5 py-3 text-meta text-muted-foreground">{t("shell.palette.none")}</li>}
        {items.map((c, i) => (
          <li
            key={c.id}
            id={`palette-${c.id}`}
            role="option"
            aria-selected={i === active}
            data-index={i}
            onMouseDown={(e) => e.preventDefault()}
            onMouseMove={() => i !== active && setIndex(i)}
            onClick={() => run(c)}
            className={`flex h-[34px] cursor-default items-center gap-2 rounded-md px-2.5 transition-colors duration-150 ease-out-quick ${
              i === active ? "bg-selected" : ""
            }`}
          >
            <span className={`min-w-0 flex-1 truncate text-body ${i === active ? "font-medium text-foreground" : "text-soft-foreground"}`}>{c.title}</span>
            <span className="shrink-0 text-fine text-muted-foreground">{c.hint}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}
