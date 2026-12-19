import type { ReactNode } from "react";
import { useT } from "../i18n";
import { openSpotlightSettings } from "../lib/ipc";
import type { SpotlightGroup, SpotlightRow } from "../types";
import { Icon } from "./icons";
import { baseName, fmtCount, GROUP_ORDER, SpotlightGroupIcon, StatusMark, tildePath } from "./SpotlightParts";
import { Button, Card, Checkbox, IconButton, SwitchButton } from "./ui";

const isKept = (r: SpotlightRow) => r.status === "excluded_by_yardmaster" || r.status === "excluded_by_user";
/** The rows the user can choose (the user's own entries and folders macOS skips are shown, not chosen). */
const switchable = (r: SpotlightRow) => r.status !== "excluded_by_user" && (r.status !== "not_indexed" || r.chosen || r.pending !== null);
/** Not indexed, not chosen, nothing pending: macOS already keeps it out (hidden folders and the like). */
const skippedByMac = (r: SpotlightRow) => r.status === "not_indexed" && !r.chosen && r.pending === null;
const sum = (rows: SpotlightRow[], pick: (r: SpotlightRow) => number | null) => rows.reduce((n, r) => n + (pick(r) ?? 0), 0);

/** One tile: a group, or every group macOS already skips, folded into one quiet tile. */
interface Tile {
  key: string;
  groups: SpotlightGroup[];
  rows: SpotlightRow[];
  /** Every folder in it is skipped by macOS: nothing to gain, no group switch. */
  quiet: boolean;
}

function tilesOf(rows: SpotlightRow[]): Tile[] {
  const tiles: Tile[] = [];
  const quiet: Tile = { key: "quiet", groups: [], rows: [], quiet: true };
  for (const group of GROUP_ORDER) {
    if (group === "custom") continue;
    const mine = rows.filter((r) => r.candidate.group === group);
    if (mine.length === 0) continue;
    if (mine.every(skippedByMac)) {
      quiet.groups.push(group);
      quiet.rows.push(...mine);
    } else tiles.push({ key: group, groups: [group], rows: mine, quiet: false });
  }
  if (quiet.groups.length > 0) tiles.push(quiet);
  return tiles;
}

/**
 * The folders as group tiles: each group a card with its switch, its folders (each with
 * its own box and status word), and what it holds in Spotlight. Groups macOS already
 * skips share one quiet tile; the user's own System Settings entries close the grid,
 * read-only. Every control is a button, so the grid is reached with Tab.
 */
export function SpotlightTiles({
  rows,
  others,
  interactive,
  onChoose,
  onChooseMany,
  onRemove,
  onAdd,
}: {
  rows: SpotlightRow[];
  others: string[];
  /** On, and the privacy list is in reach: boxes, switches, and Add folder. */
  interactive: boolean;
  onChoose: (path: string, on: boolean) => void;
  /** A group's switch: the same call as a folder's, for several paths. */
  onChooseMany: (paths: string[], on: boolean) => void;
  onRemove: (path: string) => void;
  onAdd: () => void;
}) {
  const { t } = useT();
  const custom = rows.filter((r) => r.candidate.group === "custom");
  const nothingYet = interactive && !rows.some((r) => r.chosen || r.status === "excluded_by_yardmaster");
  const folder = { interactive, onChoose, onRemove };

  return (
    <section aria-labelledby="spotlight-folders" className="pt-5">
      <div className="flex flex-col gap-0.5 pb-2.5">
        <h2 id="spotlight-folders" className="font-display text-heading font-strong tracking-[-0.01em] text-foreground">
          {t("spotlight.folders.title")}
        </h2>
        <p className="text-meta text-muted-foreground [text-wrap:pretty]">{nothingYet ? t("spotlight.folders.hint") : t("spotlight.folders.sub")}</p>
      </div>

      <ul className="grid grid-cols-[repeat(auto-fill,minmax(236px,1fr))] gap-3">
        {tilesOf(rows).map((tile) => (
          <GroupTile key={tile.key} tile={tile} interactive={interactive} onChooseMany={onChooseMany}>
            {tile.rows.map((row) => (
              <Folder key={row.candidate.path} row={row} {...folder} />
            ))}
          </GroupTile>
        ))}

        {(interactive || custom.length > 0) && (
          <GroupTile tile={{ key: "custom", groups: ["custom"], rows: custom, quiet: false }} interactive={interactive} onChooseMany={onChooseMany}>
            {custom.length === 0 && <li className="px-2 py-1 text-meta text-muted-foreground [text-wrap:pretty]">{t("spotlight.tile.customEmpty")}</li>}
            {custom.map((row) => (
              <Folder key={row.candidate.path} row={row} {...folder} />
            ))}
            {interactive && (
              <li className="px-2 pt-1.5 pb-0.5">
                <Button size="sm" variant="secondary" icon={<Icon.Plus />} onClick={onAdd}>
                  {t("spotlight.addFolder")}
                </Button>
              </li>
            )}
          </GroupTile>
        )}

        {others.length > 0 && (
          <TileFrame
            glyph={
              <span aria-hidden className="inline-flex text-muted-foreground">
                <Icon.Gear />
              </span>
            }
            name={t("spotlight.group.others")}
            meta={t("spotlight.group.othersCount", { count: others.length })}
            foot={
              <Button size="xs" variant="ghost" icon={<Icon.External />} onClick={() => void openSpotlightSettings().catch(() => undefined)}>
                {t("spotlight.openSettings")}
              </Button>
            }
          >
            {others.map((path) => (
              <li key={path} className="flex items-center gap-2.5 rounded-sm px-2 py-1.5" title={t("spotlight.row.byUser")}>
                <Checkbox checked disabled label={t("spotlight.row.byUser")} onChange={() => undefined} />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-ui font-medium text-soft-foreground">{baseName(path)}</span>
                  <span className="flex min-w-0 items-center gap-1 text-fine text-muted-foreground">
                    <StatusMark status="excluded_by_user" pending={null} />
                    <span aria-hidden>·</span>
                    <span className="truncate" title={path}>
                      {tildePath(path)}
                    </span>
                  </span>
                </span>
              </li>
            ))}
          </TileFrame>
        )}
      </ul>
    </section>
  );
}

/** A tile's frame: glyph, name, one muted line, an action on the right, the folders, a footer. */
function TileFrame({
  glyph,
  name,
  meta,
  action,
  foot,
  chosen = false,
  children,
}: {
  glyph: ReactNode;
  name: string;
  meta: ReactNode;
  action?: ReactNode;
  foot?: ReactNode;
  chosen?: boolean;
  children: ReactNode;
}) {
  return (
    <Card as="li" padding="none" chosen={chosen} aria-label={name} className="flex flex-col">
      <div className="flex items-start gap-2.5 px-3.5 pt-3 pb-2">
        <span className="grid h-7 w-7 shrink-0 place-items-center rounded-md bg-muted">{glyph}</span>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-title font-strong text-foreground">{name}</span>
          <span className="block text-fine text-muted-foreground [text-wrap:pretty]">{meta}</span>
        </span>
        {action && <span className="mt-1 shrink-0">{action}</span>}
      </div>
      <ul className="flex flex-col gap-px px-1.5 pb-2">{children}</ul>
      {foot && <div className="mt-auto flex items-center gap-1.5 border-t border-border px-3.5 py-2 text-fine text-muted-foreground">{foot}</div>}
    </Card>
  );
}

/** A group's tile: its switch over every folder it may choose, its count line, and the sums. */
function GroupTile({
  tile,
  interactive,
  onChooseMany,
  children,
}: {
  tile: Tile;
  interactive: boolean;
  onChooseMany: (paths: string[], on: boolean) => void;
  children: ReactNode;
}) {
  const { t } = useT();
  const { rows, quiet } = tile;
  const name = tile.groups.map((g) => t(`spotlight.group.${g}`)).join(" · ");
  const first = tile.groups[0] ?? "custom";
  const skippedRows = rows.filter(skippedByMac).length;
  const kept = rows.filter(isKept).length;
  let meta: string;
  if (quiet) meta = t("spotlight.group.skipped");
  else if (rows.length === 0) meta = t("spotlight.tile.empty");
  else if (interactive && rows.some(isKept))
    meta =
      skippedRows > 0
        ? t("spotlight.group.countSkipped", { kept, total: rows.length, skipped: skippedRows })
        : t("spotlight.group.count", { kept, total: rows.length });
  else meta = t("spotlight.group.indexed", { count: rows.filter((r) => r.status === "indexed").length });
  const waiting = rows.filter((r) => r.pending !== null).length;

  const own = interactive && !quiet ? rows.filter(switchable) : [];
  const allChosen = own.length > 0 && own.every((r) => r.chosen);

  const indexed = sum(rows, (r) => r.indexed);
  const counted = rows.some((r) => r.changes_24h !== null);
  const changes = sum(rows, (r) => r.changes_24h);
  const changesSkipped = sum(rows.filter(skippedByMac), (r) => r.changes_24h);
  let foot: ReactNode = null;
  if (quiet) foot = t("spotlight.tile.skipped");
  else if (rows.length > 0)
    foot = (
      <span className="tnum" title={changesSkipped > 0 ? t("spotlight.group.changesSkipped", { skipped: fmtCount(changesSkipped) }) : undefined}>
        {counted
          ? t("spotlight.tile.foot", { files: fmtCount(indexed), changes: fmtCount(changes) })
          : t("spotlight.tile.footFiles", { files: fmtCount(indexed) })}
      </span>
    );

  return (
    <TileFrame
      glyph={<SpotlightGroupIcon group={first} />}
      name={name}
      chosen={allChosen}
      meta={
        <>
          {meta}
          {waiting > 0 && <span className="text-primary-ink"> · {t("spotlight.group.waiting", { count: waiting })}</span>}
        </>
      }
      action={
        own.length > 0 ? (
          <SwitchButton
            checked={allChosen}
            label={t("spotlight.group.keepOut", { group: name })}
            title={t("spotlight.group.keepOut", { group: name })}
            onChange={(on) => onChooseMany(own.map((r) => r.candidate.path), on)}
          />
        ) : undefined
      }
      foot={foot}
    >
      {children}
    </TileFrame>
  );
}

/**
 * One folder in a tile: its box (chosen, or locked for the user's own entry and a folder
 * macOS skips), name, status word and path, and Spotlight's count. A waiting change
 * tints the row and its status word says what will happen.
 */
function Folder({
  row,
  interactive,
  onChoose,
  onRemove,
}: {
  row: SpotlightRow;
  interactive: boolean;
  onChoose: (path: string, on: boolean) => void;
  onRemove: (path: string) => void;
}) {
  const { t } = useT();
  const { candidate } = row;
  const byUser = row.status === "excluded_by_user";
  const skipped = skippedByMac(row);
  const kept = isKept(row);
  const muted = byUser || (row.status === "not_indexed" && !row.chosen);
  const path = tildePath(candidate.path);
  const hint = byUser ? t("spotlight.row.byUser") : skipped ? t("spotlight.row.skippedByMac") : undefined;
  const tip = [candidate.path, candidate.writer, hint].filter(Boolean).join("\n");
  return (
    <li
      title={tip}
      className={`flex items-center gap-2.5 rounded-sm px-2 py-1.5 transition-colors duration-[var(--dur)] ease-out-quick ${
        row.pending ? "bg-primary/9 shadow-[inset_0_0_0_1px_color-mix(in_oklab,var(--primary)_22%,transparent)]" : "hover:bg-muted"
      }`}
    >
      {interactive && (
        <Checkbox
          checked={byUser || row.chosen || skipped}
          disabled={byUser || skipped}
          label={t("spotlight.row.keepOut", { name: candidate.label })}
          onChange={(on) => onChoose(candidate.path, on)}
        />
      )}
      <span className="min-w-0 flex-1">
        <span className={`block truncate text-ui font-medium ${muted ? "text-soft-foreground" : "text-foreground"}`}>{candidate.label}</span>
        <span className="flex min-w-0 items-center gap-1 text-fine text-muted-foreground">
          <StatusMark status={row.status} pending={row.pending} />
          {path !== candidate.label && (
            <>
              <span aria-hidden>·</span>
              <span className="truncate">{path}</span>
            </>
          )}
        </span>
      </span>
      <span className={`tnum shrink-0 font-mono text-fine ${kept || !row.indexed ? "text-muted-foreground" : "text-soft-foreground"}`}>
        {kept ? "0" : row.indexed === null ? "—" : fmtCount(row.indexed)}
      </span>
      {candidate.group === "custom" && interactive && (
        <IconButton size="xs" label={t("spotlight.row.remove", { name: candidate.label })} onClick={() => onRemove(candidate.path)}>
          <Icon.Close />
        </IconButton>
      )}
    </li>
  );
}
