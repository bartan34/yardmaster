import { Fragment, type ReactNode } from "react";
import { t, useT } from "../i18n";
import type { AgentsPayload, AppSettings, DashboardTab, SpacePayload, UsageLimits, UsagePayload } from "../types";
import { LimitsTile } from "./NowLimits";
import { AgentsTile, DiskTile, TokensTile } from "./NowStats";

/**
 * `stat`: consecutive ones share a row of equal cards; `wide`: a full-width row;
 * `list`: consecutive ones share a row of columns that scroll on their own.
 */
export type TileKind = "stat" | "wide" | "list";

export interface NowTileDef {
  id: string;
  title: string;
  kind: TileKind;
}

/** Every Now tile in default order. A new tile is one more line here and one more case in `NowBoard`. */
export const NOW_TILES: readonly NowTileDef[] = [
  {
    id: "agents",
    get title() {
      return t("now.tile.agents");
    },
    kind: "stat",
  },
  {
    id: "tokens",
    get title() {
      return t("now.tile.tokens");
    },
    kind: "stat",
  },
  {
    id: "disk",
    get title() {
      return t("now.tile.disk");
    },
    kind: "stat",
  },
  {
    id: "limits",
    get title() {
      return t("now.tile.limits");
    },
    kind: "wide",
  },
  {
    id: "sessions",
    get title() {
      return t("now.tile.sessions");
    },
    kind: "list",
  },
  {
    id: "ports",
    get title() {
      return t("now.tile.ports");
    },
    kind: "list",
  },
];

export interface ArrangedTile {
  def: NowTileDef;
  hidden: boolean;
}

/**
 * Every tile in the user's order: the saved ids that exist (once each), then the rest in
 * default order. Unknown ids are ignored.
 */
export function arrangeTiles(settings: Pick<AppSettings, "now_tiles" | "now_tiles_hidden">): ArrangedTile[] {
  const known = new Map(NOW_TILES.map((t) => [t.id, t]));
  const ids: string[] = [];
  for (const id of settings.now_tiles) if (known.has(id) && !ids.includes(id)) ids.push(id);
  for (const t of NOW_TILES) if (!ids.includes(t.id)) ids.push(t.id);
  return ids.flatMap((id) => {
    const def = known.get(id);
    return def ? [{ def, hidden: settings.now_tiles_hidden.includes(id) }] : [];
  });
}

/** Consecutive tiles of one kind, in order. */
export function groupRows(tiles: NowTileDef[]): { kind: TileKind; tiles: NowTileDef[] }[] {
  const rows: { kind: TileKind; tiles: NowTileDef[] }[] = [];
  for (const t of tiles) {
    const last = rows[rows.length - 1];
    if (last && last.kind === t.kind) last.tiles.push(t);
    else rows.push({ kind: t.kind, tiles: [t] });
  }
  return rows;
}

/**
 * The main window's Now dashboard: the shown tiles in the user's order, grouped into rows
 * by kind. The two lists arrive already built by `PortsView` (filter, selection, and
 * actions live there). Below `lg` everything stacks in one scroll.
 */
export function NowBoard({
  settings,
  agents,
  limits,
  usage,
  space,
  onOpen,
  lists,
}: {
  settings: AppSettings;
  agents: AgentsPayload | null;
  limits: UsageLimits[] | null;
  /** `getUsage({ days: 7 })` over the window's scan; null until it arrives. */
  usage: UsagePayload | null;
  /** Shared Reclaim overview from `Dashboard`; null until measured. */
  space: SpacePayload | null;
  onOpen: (tab: DashboardTab) => void;
  lists: { sessions: ReactNode; ports: ReactNode };
}) {
  const { t } = useT();
  const shown = arrangeTiles(settings)
    .filter((t) => !t.hidden)
    .map((t) => t.def);
  if (shown.length === 0) {
    return (
      <p className="px-2.5 pt-3 text-meta text-ink-3">
        {t("now.board.allHidden")}
      </p>
    );
  }
  const tile = (id: string): ReactNode => {
    switch (id) {
      case "agents":
        return <AgentsTile agents={agents} />;
      case "tokens":
        return <TokensTile usage={usage} onOpen={() => onOpen("usage")} />;
      case "disk":
        return <DiskTile space={space} onOpen={() => onOpen("reclaim")} />;
      case "limits":
        return <LimitsTile limits={limits} settings={settings} onOpenUsage={() => onOpen("usage")} />;
      default:
        return null;
    }
  };
  return (
    <>
      {groupRows(shown).map((row, i) => {
        if (row.kind === "list") {
          return (
            <div
              key={`${i}:${row.tiles.map((t) => t.id).join()}`}
              className={`lg:grid lg:h-0 lg:min-h-[22rem] lg:flex-1 lg:gap-4 ${row.tiles.length > 1 ? "lg:grid-cols-2" : "lg:grid-cols-1"}`}
            >
              {row.tiles.map((tl) => (
                <div
                  key={tl.id}
                  className="scroll lg:min-h-0 lg:overflow-y-auto"
                  aria-label={tl.title}
                  role="region"
                >
                  {tl.id === "sessions" ? lists.sessions : lists.ports}
                </div>
              ))}
            </div>
          );
        }
        if (row.kind === "stat") {
          return (
            <div
              key={`${i}:${row.tiles.map((t) => t.id).join()}`}
              className="grid gap-2 pt-0.5 pb-2 lg:shrink-0"
              style={{ gridTemplateColumns: `repeat(${row.tiles.length}, minmax(0, 1fr))` }}
            >
              {row.tiles.map((t) => (
                <Fragment key={t.id}>{tile(t.id)}</Fragment>
              ))}
            </div>
          );
        }
        return (
          <div key={`${i}:${row.tiles.map((t) => t.id).join()}`} className="flex flex-col gap-2 pt-0.5 pb-2 lg:shrink-0">
            {row.tiles.map((t) => (
              <div key={t.id}>{tile(t.id)}</div>
            ))}
          </div>
        );
      })}
    </>
  );
}
