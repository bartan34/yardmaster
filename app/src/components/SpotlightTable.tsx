import { useT } from "../i18n";
import type { SpotlightGroup, SpotlightRow } from "../types";
import { Icon } from "./icons";
import { baseName, fmtCount, GROUP_ORDER, RowSwitch, SpotlightGroupIcon, StatusText } from "./SpotlightParts";
import { IconButton } from "./ui";

const COLS = "grid-cols-[minmax(0,1fr)_150px_84px_84px_72px]";

/** The folders, one group at a time in `SpotlightGroup` order, rows as received. */
export function SpotlightTable({
  rows,
  interactive,
  onChoose,
  onRemove,
}: {
  rows: SpotlightRow[];
  /** Off, or the privacy list is out of reach: the facts without switches. */
  interactive: boolean;
  onChoose: (path: string, on: boolean) => void;
  onRemove: (path: string) => void;
}) {
  const { t } = useT();
  const groups = GROUP_ORDER.map((group) => ({ group, rows: rows.filter((r) => r.candidate.group === group) })).filter(
    (g) => g.rows.length > 0,
  );
  return (
    <section aria-label={t("spotlight.col.folder")}>
      <div className={`grid ${COLS} items-center gap-3 px-2.5 pb-1 text-fine text-ink-3`}>
        <span>{t("spotlight.col.folder")}</span>
        <span>{t("spotlight.col.status")}</span>
        <span className="text-right">{t("spotlight.col.indexed")}</span>
        <span className="text-right" title={t("spotlight.col.changesTitle")}>
          {t("spotlight.col.changes")}
        </span>
        <span />
      </div>
      {groups.map((g) => (
        <GroupBlock key={g.group} group={g.group} rows={g.rows} interactive={interactive} onChoose={onChoose} onRemove={onRemove} />
      ))}
    </section>
  );
}

function GroupBlock({
  group,
  rows,
  interactive,
  onChoose,
  onRemove,
}: {
  group: SpotlightGroup;
  rows: SpotlightRow[];
  interactive: boolean;
  onChoose: (path: string, on: boolean) => void;
  onRemove: (path: string) => void;
}) {
  const { t } = useT();
  // Same rule as the page header: what the list holds now, not what is waiting.
  const kept = rows.filter((r) => r.status === "excluded_by_yardmaster" || r.status === "excluded_by_user").length;
  return (
    <div className="pt-2">
      <div className="flex items-center gap-1.5 px-2.5 pb-0.5 pt-1">
        <SpotlightGroupIcon group={group} />
        <h3 className="text-meta font-semibold text-ink">{t(`spotlight.group.${group}`)}</h3>
        {interactive && group !== "custom" && (
          <span className="text-fine text-ink-3">{t("spotlight.group.count", { kept, total: rows.length })}</span>
        )}
      </div>
      <ul className="flex flex-col">
        {rows.map((row) => (
          <Row key={row.candidate.path} row={row} group={group} interactive={interactive} onChoose={onChoose} onRemove={onRemove} />
        ))}
      </ul>
    </div>
  );
}

function Row({
  row,
  group,
  interactive,
  onChoose,
  onRemove,
}: {
  row: SpotlightRow;
  group: SpotlightGroup;
  interactive: boolean;
  onChoose: (path: string, on: boolean) => void;
  onRemove: (path: string) => void;
}) {
  const { t } = useT();
  const { candidate } = row;
  const byUser = row.status === "excluded_by_user";
  const name = baseName(candidate.path);
  const tip = candidate.writer ? `${candidate.path} · ${candidate.writer}` : candidate.path;
  return (
    <li
      title={tip}
      className={`grid ${COLS} items-center gap-3 rounded-row px-2.5 py-1.5 transition-colors duration-150 ease-out-quick hover:bg-wash`}
    >
      <span className="min-w-0 truncate text-ui text-ink">{candidate.label}</span>
      <StatusText status={row.status} pending={row.pending} />
      <span className="tnum text-right font-mono text-meta text-ink-2">{row.indexed === null ? "—" : fmtCount(row.indexed)}</span>
      <span className="tnum text-right font-mono text-meta text-ink-3">
        {row.changes_24h === null ? "—" : fmtCount(row.changes_24h)}
      </span>
      <span className="flex items-center justify-end gap-1.5">
        {group === "custom" && interactive && (
          <IconButton label={t("spotlight.row.remove", { name })} onClick={() => onRemove(candidate.path)}>
            <Icon.Close />
          </IconButton>
        )}
        {interactive && (
          <RowSwitch
            checked={byUser || row.chosen}
            disabled={byUser}
            label={t("spotlight.row.keepOut", { name: candidate.label })}
            title={byUser ? t("spotlight.row.byUser") : undefined}
            onChange={(on) => onChoose(candidate.path, on)}
          />
        )}
      </span>
    </li>
  );
}
