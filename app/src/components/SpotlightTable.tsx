import { useState } from "react";
import { useT } from "../i18n";
import { openSpotlightSettings } from "../lib/ipc";
import type { SpotlightGroup, SpotlightRow } from "../types";
import { Icon } from "./icons";
import { baseName, fmtCount, GROUP_ORDER, SpotlightGroupIcon, StatusMark, tildePath } from "./SpotlightParts";
import { Button, IconButton, Segmented, SwitchButton } from "./ui";

const GRID = "grid grid-cols-[24px_minmax(0,1fr)_92px_92px_60px] items-center gap-x-2.5";

type Order = "group" | "changes";

const isKept = (r: SpotlightRow) => r.status === "excluded_by_yardmaster" || r.status === "excluded_by_user";
/** The rows with their own working switch (`Row` also draws a locked one for the user's own entries). */
const switchable = (interactive: boolean, r: SpotlightRow) =>
  interactive && r.status !== "excluded_by_user" && (r.status !== "not_indexed" || r.chosen || r.pending !== null);
/** Not indexed, not chosen, nothing pending: macOS already keeps it out (hidden folders and the like). */
const skippedByMac = (r: SpotlightRow) => r.status === "not_indexed" && !r.chosen && r.pending === null;
const sum = (rows: SpotlightRow[], pick: (r: SpotlightRow) => number | null) => rows.reduce((n, r) => n + (pick(r) ?? 0), 0);

/**
 * The folders as a ledger: one group at a time (folded until opened) or one list by
 * changes, each row with its status, Spotlight's count, the changes of the last day,
 * and its switch. The user's own System Settings entries close the list, read-only.
 */
export function SpotlightTable({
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
  /** On, and the privacy list is in reach: switches and Add folder. */
  interactive: boolean;
  onChoose: (path: string, on: boolean) => void;
  /** A group's switch: the same call as a row's, for several paths. */
  onChooseMany: (paths: string[], on: boolean) => void;
  onRemove: (path: string) => void;
  onAdd: () => void;
}) {
  const { t } = useT();
  const [order, setOrder] = useState<Order>("group");
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const toggle = (key: string) =>
    setOpen((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });

  const groups = GROUP_ORDER.map((group) => ({ group, rows: rows.filter((r) => r.candidate.group === group) })).filter(
    (g) => g.rows.length > 0,
  );
  const byChanges = [...rows].sort(
    (a, b) => (b.changes_24h ?? -1) - (a.changes_24h ?? -1) || (b.indexed ?? -1) - (a.indexed ?? -1),
  );
  const rowProps = { interactive, onChoose, onRemove };

  const nothingYet = interactive && !rows.some((r) => r.chosen || r.status === "excluded_by_yardmaster");

  return (
    <section aria-label={t("spotlight.folders.title")}>
      <div className="flex items-center justify-between gap-2 pt-4 pb-1.5 pl-0.5">
        <h3 className="text-meta font-semibold text-foreground">{t("spotlight.folders.title")}</h3>
        <span className="flex items-center gap-1.5">
          <Segmented
            size="sm"
            label={t("spotlight.folders.order")}
            value={order}
            onChange={setOrder}
            options={[
              { value: "group", label: t("spotlight.folders.byGroup") },
              { value: "changes", label: t("spotlight.folders.byChanges") },
            ]}
          />
          {interactive && (
            <Button size="sm" variant="secondary" icon={<Icon.Plus />} onClick={onAdd}>
              {t("spotlight.addFolder")}
            </Button>
          )}
        </span>
      </div>
      {nothingYet && <p className="pb-1.5 pl-0.5 text-meta text-muted-foreground [text-wrap:pretty]">{t("spotlight.folders.hint")}</p>}
      <div className={`${GRID} border-b border-border py-1 pr-2.5 pl-0.5 text-fine text-muted-foreground`}>
        <span />
        <span>{t("spotlight.col.folder")}</span>
        <span className="text-right">{t("spotlight.col.indexed")}</span>
        <span className="text-right" title={t("spotlight.col.changesTitle")}>
          {t("spotlight.col.changes")}
        </span>
        <span className="text-right">{interactive ? t("spotlight.col.keepOut") : ""}</span>
      </div>

      {order === "group" ? (
        groups.map((g) => (
          <GroupBlock
            key={g.group}
            group={g.group}
            rows={g.rows}
            enabled={interactive}
            onChooseMany={onChooseMany}
            open={open.has(g.group)}
            onToggle={() => toggle(g.group)}
          >
            {g.rows.map((row) => (
              <Row key={row.candidate.path} row={row} {...rowProps} />
            ))}
          </GroupBlock>
        ))
      ) : (
        <ul className="pt-1">
          {byChanges.map((row) => (
            <Row key={row.candidate.path} row={row} {...rowProps} />
          ))}
        </ul>
      )}

      {others.length > 0 && (
        <GroupBlock group={null} rows={[]} count={others.length} enabled={interactive} open={open.has("others")} onToggle={() => toggle("others")}>
          {others.map((path) => (
            <li key={path} className={`${GRID} rounded-sm py-1.5 pr-2.5 pl-0.5 transition-colors duration-150 ease-out-quick hover:bg-muted`}>
              <span />
              <span className="min-w-0">
                <span className="block truncate text-meta font-medium text-soft-foreground">{baseName(path)}</span>
                <span className="mt-0.5 flex min-w-0 items-center gap-1 text-fine text-muted-foreground">
                  <StatusMark status="excluded_by_user" pending={null} />
                  <span>·</span>
                  <span className="truncate" title={path}>
                    {tildePath(path)}
                  </span>
                </span>
              </span>
              <span className="tnum text-right font-mono text-meta text-muted-foreground">0</span>
              <span />
              <span className="flex items-center justify-end">
                <SettingsLink />
              </span>
            </li>
          ))}
        </GroupBlock>
      )}
    </section>
  );
}

function SettingsLink() {
  const { t } = useT();
  return (
    <IconButton label={t("spotlight.row.openSettings")} onClick={() => void openSpotlightSettings().catch(() => undefined)}>
      <Icon.External />
    </IconButton>
  );
}

/** A group: chevron, glyph, name, a short count, and the sums; its rows when open. */
function GroupBlock({
  group,
  rows,
  count,
  enabled,
  onChooseMany,
  open,
  onToggle,
  children,
}: {
  /** Null: the user's own System Settings entries. */
  group: SpotlightGroup | null;
  rows: SpotlightRow[];
  count?: number;
  enabled: boolean;
  onChooseMany?: (paths: string[], on: boolean) => void;
  open: boolean;
  onToggle: () => void;
  children: React.ReactNode;
}) {
  const { t } = useT();
  const name = group ? t(`spotlight.group.${group}`) : t("spotlight.group.others");
  const skippedRows = rows.filter(skippedByMac).length;
  const skipped = rows.length > 0 && skippedRows === rows.length;
  let meta: string;
  if (!group) meta = t("spotlight.group.othersCount", { count: count ?? 0 });
  else if (skipped) meta = t("spotlight.group.skipped");
  else if (enabled && rows.some(isKept))
    meta =
      skippedRows > 0
        ? t("spotlight.group.countSkipped", { kept: rows.filter(isKept).length, total: rows.length, skipped: skippedRows })
        : t("spotlight.group.count", { kept: rows.filter(isKept).length, total: rows.length });
  else meta = t("spotlight.group.indexed", { count: rows.filter((r) => r.status === "indexed").length });
  const own = group && onChooseMany ? rows.filter((r) => switchable(enabled, r)) : [];
  const allChosen = own.length > 0 && own.every((r) => r.chosen);
  const waiting = rows.filter((r) => r.pending !== null).length;
  const indexed = sum(rows, (r) => r.indexed);
  const changes = sum(rows, (r) => r.changes_24h);
  // A group whose rows were counted shows 0, as its rows do; blank only when nothing was walked.
  const counted = rows.some((r) => r.changes_24h !== null);
  // Changes in folders macOS skips anyway are not kept out by Yardmaster; the tip says how many.
  const changesSkipped = sum(rows.filter(skippedByMac), (r) => r.changes_24h);
  return (
    <section>
      <div className={`${GRID} pt-2.5 pr-2.5 pb-0.5 pl-0.5`}>
        <button
          type="button"
          aria-expanded={open}
          aria-label={open ? t("spotlight.group.collapse", { name }) : t("spotlight.group.expand", { name })}
          onClick={onToggle}
          className="grid h-6 w-6 place-items-center rounded-sm text-muted-foreground transition-colors duration-150 ease-out-quick hover:bg-muted hover:text-foreground"
        >
          <Icon.Chevron open={open} />
        </button>
        <button type="button" onClick={onToggle} className="flex min-w-0 items-center gap-1.5 text-left text-meta font-medium text-soft-foreground">
          {group ? (
            <SpotlightGroupIcon group={group} />
          ) : (
            <span aria-hidden className="shrink-0 text-muted-foreground">
              <Icon.Gear />
            </span>
          )}
          <span className="truncate">{name}</span>
          <span className="shrink-0 text-fine font-normal text-muted-foreground">· {meta}</span>
          {waiting > 0 && <span className="shrink-0 text-fine font-normal text-primary-ink">· {t("spotlight.group.waiting", { count: waiting })}</span>}
        </button>
        <span className="tnum text-right font-mono text-fine text-muted-foreground">{indexed > 0 ? fmtCount(indexed) : ""}</span>
        <span
          className="tnum text-right font-mono text-fine text-muted-foreground"
          title={changesSkipped > 0 ? t("spotlight.group.changesSkipped", { skipped: fmtCount(changesSkipped) }) : undefined}
        >
          {counted ? fmtCount(changes) : ""}
        </span>
        <span className="flex items-center justify-end">
          {group && onChooseMany && enabled && (
            <SwitchButton
              checked={allChosen || (own.length === 0 && skipped)}
              disabled={own.length === 0}
              label={t("spotlight.group.keepOut", { group: name })}
              title={own.length === 0 && skipped ? t("spotlight.row.skippedByMac") : t("spotlight.group.keepOut", { group: name })}
              onChange={(on) => onChooseMany(own.map((r) => r.candidate.path), on)}
            />
          )}
        </span>
      </div>
      {open && <ul className="rise">{children}</ul>}
    </section>
  );
}

function Row({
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
  const muted = byUser || (row.status === "not_indexed" && !row.chosen);
  const kept = isKept(row);
  const skipped = skippedByMac(row);
  const showSwitch = interactive && (row.status !== "not_indexed" || row.chosen || row.pending !== null || skipped);
  return (
    <li
      className={`${GRID} rounded-sm py-1.5 pr-2.5 pl-0.5 transition-colors duration-150 ease-out-quick ${
        row.pending ? "bg-primary/7" : "hover:bg-muted"
      }`}
    >
      <span />
      <span className="min-w-0">
        <span className={`block truncate text-meta font-medium ${muted ? "text-soft-foreground" : "text-foreground"}`} title={candidate.label}>
          {candidate.label}
        </span>
        <span className="mt-0.5 flex min-w-0 items-center gap-1 text-fine text-muted-foreground">
          <StatusMark status={row.status} pending={row.pending} />
          {tildePath(candidate.path) !== candidate.label && (
            <>
              <span>·</span>
              <span className="truncate" title={candidate.path}>
                {tildePath(candidate.path)}
              </span>
            </>
          )}
        </span>
      </span>
      <span className={`tnum text-right font-mono text-meta ${kept || !row.indexed ? "text-muted-foreground" : "text-foreground"}`}>
        {kept ? "0" : row.indexed === null ? "—" : fmtCount(row.indexed)}
      </span>
      <span className="flex min-w-0 flex-col items-end gap-px">
        <span className={`tnum font-mono text-meta ${(row.changes_24h ?? 0) > 1000 ? "text-foreground" : "text-soft-foreground"}`}>
          {row.changes_24h === null ? "—" : fmtCount(row.changes_24h)}
        </span>
        {candidate.writer && (
          <span className="max-w-full truncate text-fine text-muted-foreground" title={candidate.writer}>
            {candidate.writer}
          </span>
        )}
      </span>
      <span className="flex items-center justify-end gap-0.5">
        {candidate.group === "custom" && interactive && (
          <IconButton label={t("spotlight.row.remove", { name: candidate.label })} onClick={() => onRemove(candidate.path)}>
            <Icon.Close />
          </IconButton>
        )}
        {byUser && interactive && <SettingsLink />}
        {showSwitch && (
          <SwitchButton
            checked={byUser || row.chosen || skipped}
            disabled={byUser || skipped}
            label={t("spotlight.row.keepOut", { name: candidate.label })}
            title={
              byUser
                ? t("spotlight.row.byUser")
                : skipped
                  ? t("spotlight.row.skippedByMac")
                  : t("spotlight.row.keepOut", { name: candidate.label })
            }
            onChange={(on) => onChoose(candidate.path, on)}
          />
        )}
      </span>
    </li>
  );
}
