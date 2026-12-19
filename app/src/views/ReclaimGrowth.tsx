import { useEffect, useMemo, useState } from "react";
import { BarChart, Card, CardHeader, Segmented, Skeleton, type ChartBar, type ChartSeries } from "../components/ui";
import { GroupSwatch, groupColor } from "../components/groups";
import { Treemap, type TreemapItem } from "../components/Treemap";
import { useT } from "../i18n";
import { spaceGrowth } from "../lib/ipc";
import type { GroupView, GrowthPayload, GrowthRow, GrowthSpan } from "../types";
import { ClassTag } from "./ReclaimClean";

const SPAN_VALUES: GrowthSpan[] = ["30d", "90d", "1y"];

/**
 * Growth: dev data over time, stacked by class, with what grew fastest. `version`
 * changes when the overview reloads, so the chart follows a new scan or a clean.
 */
export function ReclaimGrowth({ version, onOpen }: { version: number; onOpen: (id: string) => void }) {
  const { t } = useT();
  const series: ChartSeries[] = [
    { key: "safe", label: t("reclaim.growth.safe"), color: "var(--success)" },
    { key: "review", label: t("reclaim.growth.review"), color: "var(--primary)" },
    { key: "elsewhere", label: t("reclaim.growth.elsewhere"), color: "var(--level-ok)" },
  ];
  const spans: { value: GrowthSpan; label: string }[] = SPAN_VALUES.map((value) => ({
    value,
    label: t(value === "30d" ? "reclaim.growth.span30d" : value === "90d" ? "reclaim.growth.span90d" : "reclaim.growth.span1y"),
  }));
  const [span, setSpan] = useState<GrowthSpan>("30d");
  const [growth, setGrowth] = useState<GrowthPayload | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    spaceGrowth(span)
      .then((g) => {
        if (cancelled) return;
        setGrowth(g);
        setError(null);
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [span, version]);

  const bars = useMemo<ChartBar[]>(
    () =>
      (growth?.bars ?? []).map((b) => ({
        key: b.key,
        label: b.label,
        sub: b.sub,
        title: b.title,
        values: [b.safe, b.review, b.elsewhere],
        valueLabels: b.value_labels,
        ...(b.value ? { value: b.value } : {}),
        current: b.current,
      })),
    [growth],
  );

  return (
    <Card aria-label={t("reclaim.growth.title")}>
      <CardHeader
        title={t("reclaim.growth.title")}
        subtitle={growth?.summary || undefined}
        actions={<Segmented label={t("reclaim.growth.span")} value={span} options={spans} onChange={(v) => setSpan(v)} />}
      />
      {error ? (
        <p className="text-meta text-muted-foreground">{error}</p>
      ) : !growth ? (
        <Skeleton className="h-[132px] w-full" />
      ) : (
        <div className="grid grid-cols-[minmax(0,1.5fr)_minmax(0,1fr)] items-start gap-5 @max-[700px]/reclaim:grid-cols-1">
          <div className="min-w-0">
            <BarChart bars={bars} series={series} label={t("reclaim.growth.chart")} slots={growth.slots} lead={growth.starts} />
            {growth.note ? <p className="pt-2 text-fine text-muted-foreground [text-wrap:pretty]">{growth.note}</p> : null}
          </div>
          {growth.fastest.length > 0 && (
            <div className="min-w-0">
              <h4 className="pb-1 text-meta font-medium text-muted-foreground">{t("reclaim.growth.fastest")}</h4>
              <ul className="-mx-2 flex flex-col">
                {growth.fastest.map((r) => (
                  <FastRow key={r.id} row={r} onOpen={onOpen} />
                ))}
              </ul>
            </div>
          )}
        </div>
      )}
    </Card>
  );
}

function FastRow({ row, onOpen }: { row: GrowthRow; onOpen: (id: string) => void }) {
  const { t } = useT();
  const body = (
    <>
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-ui text-foreground" title={row.name}>
          {row.name}
        </span>
        <span className="flex items-center gap-2">
          <ClassTag cls={row.class} label={row.class_label} />
          <span className="tnum truncate font-mono text-fine text-muted-foreground">{t("reclaim.growth.now", { size: row.size })}</span>
        </span>
      </span>
      <span className={`tnum shrink-0 font-mono text-meta ${row.grew ? "text-foreground" : "text-success-ink"}`}>{row.delta}</span>
    </>
  );
  return (
    <li>
      {row.on_disk ? (
        <button
          type="button"
          onClick={() => onOpen(row.id)}
          className="flex w-full items-center gap-3 rounded-md px-2 py-1.5 text-left transition-colors duration-[var(--dur)] ease-out-quick hover:bg-accent"
        >
          {body}
        </button>
      ) : (
        <div className="flex w-full items-center gap-3 px-2 py-1.5">{body}</div>
      )}
    </li>
  );
}

/** Map: every target as a block sized by bytes and tinted by its group; the legend opens a group. */
export function ReclaimMap({
  groups,
  total,
  onOpen,
  onGroup,
}: {
  groups: GroupView[];
  /** All measured dev data, as a label. */
  total: string;
  onOpen: (id: string) => void;
  onGroup: (id: string) => void;
}) {
  const { t } = useT();
  const items = useMemo<TreemapItem[]>(
    () =>
      groups.flatMap((g) =>
        g.targets
          .filter((row) => row.bytes > 0)
          .map((row) => ({
            id: row.id,
            weight: row.bytes,
            fill: groupColor(g.id),
            name: row.name,
            size: row.size,
            title: `${row.name} · ${row.size} · ${g.label} · ${row.class_label}`,
          })),
      ),
    [groups],
  );
  if (items.length === 0) return null;
  return (
    <Card aria-label={t("reclaim.growth.map")}>
      <CardHeader title={t("reclaim.growth.map")} subtitle={t("reclaim.growth.mapSub", { size: total })} />
      <Treemap items={items} onOpen={onOpen} height={232} label={t("reclaim.growth.mapLabel")} />
      <ul className="flex flex-wrap gap-x-4 gap-y-1 pt-3">
        {groups.map((g) => (
          <li key={g.id}>
            <button
              type="button"
              onClick={() => onGroup(g.id)}
              className="flex items-center gap-1.5 rounded-xs text-meta text-muted-foreground transition-colors duration-[var(--dur)] ease-out-quick hover:text-foreground"
            >
              <GroupSwatch id={g.id} />
              {g.label}
              <span className="tnum font-mono text-fine text-soft-foreground">{g.size}</span>
            </button>
          </li>
        ))}
      </ul>
    </Card>
  );
}
