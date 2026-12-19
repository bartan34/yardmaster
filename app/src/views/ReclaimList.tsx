import { useState, type ReactNode } from "react";
import { GroupIcon } from "../components/groups";
import { Icon } from "../components/icons";
import { SectionLabel } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import { useT } from "../i18n";
import type { GroupView, SpacePayload } from "../types";
import type { ReclaimPage } from "./ReclaimView";

/**
 * Left column of Reclaim: All, each group (its icon in the group colour, collapsible,
 * with a Clean button on hover when part of it is safe), agent data, and the Trash.
 * Which groups are folded lives here, in memory, for as long as the view is open.
 */
export function ReclaimList({
  space,
  sessions,
  page,
  onPage,
}: {
  space: SpacePayload;
  sessions: SessionsState;
  page: ReclaimPage;
  onPage: (page: ReclaimPage) => void;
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
  return (
    <nav aria-label={t("reclaim.list.nav")} className="scroll flex h-full w-[248px] shrink-0 flex-col overflow-y-auto border-r border-border px-2 pt-3 pb-3">
      <Entry
        selected={page.kind === "overview"}
        icon={<Icon.Disk />}
        label={t("reclaim.list.all")}
        size={space.total_label}
        onClick={() => onPage({ kind: "overview" })}
      />
      {space.groups.map((g) => {
        const open = !folded.has(g.id);
        return (
          <section key={g.id} className="pt-2">
            <GroupHeader
              g={g}
              open={open}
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
      <SectionLabel>{t("reclaim.list.other")}</SectionLabel>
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
        size={space.trash > 0 ? space.trash_label : undefined}
        onClick={() => onPage({ kind: "trash" })}
      />
    </nav>
  );
}

/**
 * A group's header: fold chevron, icon, name (opens the group page), and its size,
 * which gives way to a Clean button on hover or keyboard focus when part of the group
 * is safe. Clean only opens the group page with its preview; nothing moves from here.
 */
function GroupHeader({
  g,
  open,
  selected,
  onFold,
  onOpen,
  onClean,
}: {
  g: GroupView;
  open: boolean;
  selected: boolean;
  onFold: () => void;
  onOpen: () => void;
  onClean: () => void;
}) {
  const { t } = useT();
  const cleanable = g.safe > 0;
  return (
    <div
      className={`group/hd flex items-center rounded-sm transition-colors duration-150 ease-out-quick ${
        selected ? "bg-primary/15" : "hover:bg-muted"
      }`}
    >
      <button
        type="button"
        aria-expanded={open}
        aria-label={t(open ? "reclaim.list.fold" : "reclaim.list.unfold", { name: g.label })}
        onClick={onFold}
        className="grid h-7 w-5 shrink-0 place-items-center text-muted-foreground hover:text-foreground"
      >
        <span className={`inline-flex transition-transform duration-150 ease-out-quick ${open ? "" : "-rotate-90"}`}>
          <Icon.Chevron open />
        </span>
      </button>
      <button
        type="button"
        title={g.label}
        aria-current={selected ? "page" : undefined}
        onClick={onOpen}
        className={`flex min-w-0 flex-1 items-center gap-1.5 py-1 text-left text-meta font-medium ${
          selected ? "text-primary-ink" : "text-soft-foreground hover:text-foreground"
        }`}
      >
        <GroupIcon id={g.id} />
        <span className="min-w-0 flex-1 truncate">{g.label}</span>
      </button>
      <span
        className={`tnum shrink-0 whitespace-nowrap pr-2 pl-1 font-mono text-fine text-muted-foreground ${
          cleanable ? "group-focus-within/hd:hidden group-hover/hd:hidden" : ""
        }`}
      >
        {g.size}
      </span>
      {cleanable && (
        <button
          type="button"
          title={t("reclaim.list.cleanTitle", { name: g.label, size: g.safe_label })}
          onClick={onClean}
          className="mr-1 hidden shrink-0 rounded-sm bg-primary/15 px-1.5 py-0.5 text-fine font-medium text-primary-ink transition-colors duration-150 ease-out-quick group-focus-within/hd:inline-flex group-hover/hd:inline-flex hover:bg-primary/25"
        >
          {t("reclaim.list.clean", { size: g.safe_label })}
        </button>
      )}
    </div>
  );
}

function Entry({
  label,
  size,
  icon,
  indent = false,
  selected,
  onClick,
}: {
  label: string;
  size?: string | undefined;
  icon?: ReactNode;
  indent?: boolean;
  selected: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      title={label}
      aria-current={selected ? "page" : undefined}
      onClick={onClick}
      className={`flex w-full items-center gap-1.5 rounded-sm py-1.5 pr-2 text-left text-meta transition-colors duration-150 ease-out-quick ${
        indent ? "pl-[30px]" : "pl-5"
      } ${selected ? "bg-primary/15 font-medium text-primary-ink" : "text-soft-foreground hover:bg-muted hover:text-foreground"}`}
    >
      {icon && <span className="inline-flex w-4 shrink-0 justify-center text-muted-foreground">{icon}</span>}
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {size && <span className="tnum shrink-0 font-mono text-fine text-muted-foreground">{size}</span>}
    </button>
  );
}
