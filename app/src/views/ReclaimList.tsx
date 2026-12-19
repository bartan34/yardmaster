import { useState, type ReactNode } from "react";
import { GroupIcon } from "../components/groups";
import { Icon } from "../components/icons";
import { Button, Spinner } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import { useT } from "../i18n";
import type { GroupView, SpacePayload } from "../types";
import { ClassMark } from "./ReclaimClean";
import type { ReclaimPage } from "./ReclaimView";

/**
 * The place list beside every Reclaim page: All, each group (its glyph in the group
 * colour, foldable, with a Clean button on hover when part of it is safe), each target
 * with its class mark, then agent data and the Trash. Which groups are folded lives
 * here, in memory, for as long as the view is open.
 */
export function ReclaimList({
  space,
  sessions,
  page,
  onPage,
  className = "",
}: {
  /** Null before the first measurement: the list shows its rows without sizes. */
  space: SpacePayload | null;
  sessions: SessionsState;
  page: ReclaimPage;
  onPage: (page: ReclaimPage) => void;
  /** Layout only (width, visibility). */
  className?: string;
}) {
  const { t } = useT();
  const agentSize = sessions.data?.storage.total;
  const [folded, setFolded] = useState<ReadonlySet<string>>(new Set());
  const fold = (id: string) =>
    setFolded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  const scanning = space?.scanning ?? false;
  return (
    <nav aria-label={t("reclaim.list.nav")} className={`scroll flex min-h-0 flex-col gap-px overflow-y-auto p-1.5 ${className}`}>
      <Entry
        selected={page.kind === "overview"}
        icon={<Icon.Disk />}
        label={t("reclaim.list.all")}
        size={space ? space.total_label : "–"}
        strong
        onClick={() => onPage({ kind: "overview" })}
      />
      {space?.groups.map((g) => {
        const open = !folded.has(g.id);
        return (
          <section key={g.id} className="flex flex-col gap-px pt-1">
            <GroupHeader
              g={g}
              open={open}
              busy={scanning}
              selected={page.kind === "group" && page.id === g.id}
              onFold={() => fold(g.id)}
              onOpen={() => onPage({ kind: "group", id: g.id })}
              onClean={() => onPage({ kind: "group", id: g.id, clean: true })}
            />
            {open && (
              <ul className="flex flex-col gap-px">
                {g.targets.map((row) => (
                  <li key={row.id}>
                    <Entry
                      selected={page.kind === "target" && page.id === row.id}
                      icon={<ClassMark cls={row.class} />}
                      iconTitle={row.class_label}
                      label={row.name}
                      size={row.size}
                      indent
                      onClick={() => onPage({ kind: "target", id: row.id })}
                    />
                  </li>
                ))}
              </ul>
            )}
          </section>
        );
      })}
      <p className="px-2 pt-3 pb-1 font-mono text-fine tracking-[0.06em] text-muted-foreground uppercase">{t("reclaim.list.other")}</p>
      <Entry
        selected={page.kind === "agents"}
        icon={<GroupIcon id="agent_data" />}
        label={t("reclaim.list.agentData")}
        size={agentSize}
        onClick={() => onPage({ kind: "agents" })}
      />
      <Entry
        selected={page.kind === "trash"}
        icon={<Icon.Trash />}
        label={t("reclaim.list.trash")}
        size={space && space.trash > 0 ? space.trash_label : undefined}
        onClick={() => onPage({ kind: "trash" })}
      />
    </nav>
  );
}

/**
 * A group's header: fold chevron, glyph, name (opens the group page), and its size,
 * which gives way to a Clean button on hover or keyboard focus when part of the group
 * is safe. Clean only opens the group page with its preview; nothing moves from here.
 */
function GroupHeader({
  g,
  open,
  busy,
  selected,
  onFold,
  onOpen,
  onClean,
}: {
  g: GroupView;
  open: boolean;
  busy: boolean;
  selected: boolean;
  onFold: () => void;
  onOpen: () => void;
  onClean: () => void;
}) {
  const { t } = useT();
  const cleanable = g.safe > 0 && !busy;
  return (
    <div
      className={`group/hd flex h-[30px] items-center rounded-md transition-colors duration-[var(--dur)] ease-out-quick ${
        selected ? "bg-selected" : "hover:bg-accent"
      }`}
    >
      <button
        type="button"
        aria-expanded={open}
        aria-label={t(open ? "reclaim.list.fold" : "reclaim.list.unfold", { name: g.label })}
        onClick={onFold}
        className="grid h-full w-6 shrink-0 place-items-center rounded-md text-muted-foreground hover:text-foreground"
      >
        <span className={`inline-flex scale-75 transition-transform duration-[var(--dur)] ease-out-quick ${open ? "" : "-rotate-90"}`}>
          <Icon.Chevron open />
        </span>
      </button>
      <button
        type="button"
        title={g.label}
        aria-current={selected ? "page" : undefined}
        onClick={onOpen}
        className="flex h-full min-w-0 flex-1 items-center gap-2 text-left text-ui font-medium text-foreground"
      >
        <GroupIcon id={g.id} />
        <span className="min-w-0 flex-1 truncate">{g.label}</span>
      </button>
      <span
        className={`tnum shrink-0 whitespace-nowrap pr-2 pl-1 font-mono text-fine text-muted-foreground ${
          cleanable ? "group-focus-within/hd:hidden group-hover/hd:hidden" : ""
        }`}
      >
        {busy && g.bytes === 0 ? <Spinner /> : g.size}
      </span>
      {cleanable && (
        <span className="mr-1 hidden shrink-0 group-focus-within/hd:inline-flex group-hover/hd:inline-flex">
          <Button size="xs" variant="soft" title={t("reclaim.list.cleanTitle", { name: g.label, size: g.safe_label })} onClick={onClean}>
            {t("reclaim.list.clean", { size: g.safe_label })}
          </Button>
        </span>
      )}
    </div>
  );
}

function Entry({
  label,
  size,
  icon,
  iconTitle,
  indent = false,
  strong = false,
  selected,
  onClick,
}: {
  label: string;
  size?: string | undefined;
  icon?: ReactNode;
  /** The words for a shape-only mark (a target's class), read and shown on hover. */
  iconTitle?: string;
  indent?: boolean;
  strong?: boolean;
  selected: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      title={iconTitle ? `${label} · ${iconTitle}` : label}
      aria-current={selected ? "page" : undefined}
      onClick={onClick}
      className={`flex w-full items-center gap-2 rounded-md pr-2 text-left transition-colors duration-[var(--dur)] ease-out-quick ${
        indent ? "h-7 pl-[30px] text-meta" : "h-[30px] pl-2 text-ui"
      } ${strong ? "font-medium" : ""} ${
        selected ? "bg-selected text-foreground" : `${strong ? "text-foreground" : "text-soft-foreground"} hover:bg-accent hover:text-foreground`
      }`}
    >
      {icon && <span className={`inline-flex w-4 shrink-0 justify-center ${selected ? "text-primary-ink" : "text-muted-foreground"}`}>{icon}</span>}
      <span className="min-w-0 flex-1 truncate">
        {label}
        {iconTitle && <span className="sr-only"> · {iconTitle}</span>}
      </span>
      {size && <span className="tnum shrink-0 font-mono text-fine text-muted-foreground">{size}</span>}
    </button>
  );
}
