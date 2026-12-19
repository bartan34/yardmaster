import { useEffect, useMemo, useState } from "react";
import { BarChart, SectionLabel, Segmented, type ChartBar, type ChartSeries } from "../components/ui";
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
    <section>
      <SectionLabel
        trailing={
          <Segmented label={t("reclaim.growth.span")} value={span} options={spans} onChange={(v) => setSpan(v)} />
        }
      >
        {t("reclaim.growth.title")}
      </SectionLabel>
      {error ? (
        <p className="px-2.5 text-meta text-muted-foreground">{error}</p>
      ) : !growth ? (
        <div className="mx-2.5 h-[132px] rounded-md bg-muted" aria-hidden />
      ) : (
        <>
          <BarChart bars={bars} series={series} label={t("reclaim.growth.chart")} slots={growth.slots} lead={growth.starts} />
          {growth.summary ? (
            <p className="px-2.5 pt-2 text-meta text-soft-foreground [text-wrap:pretty]">{growth.summary}</p>
          ) : null}
          {growth.note ? <p className="px-2.5 pt-1 text-fine text-muted-foreground [text-wrap:pretty]">{growth.note}</p> : null}
          {growth.fastest.length > 0 && (
            <div className="pt-2">
              <h4 className="px-2.5 pb-0.5 text-fine font-medium text-muted-foreground">{t("reclaim.growth.fastest")}</h4>
              <ul className="flex flex-col">
                {growth.fastest.map((r) => (
                  <FastRow key={r.id} row={r} onOpen={onOpen} />
                ))}
              </ul>
            </div>
          )}
        </>
      )}
    </section>
  );
}

function FastRow({ row, onOpen }: { row: GrowthRow; onOpen: (id: string) => void }) {
  const { t } = useT();
  const body = (
    <>
      <span className="flex min-w-0 flex-1 items-baseline gap-2">
        <span className="truncate text-meta font-medium text-foreground" title={row.name}>
          {row.name}
        </span>
        <ClassTag cls={row.class} label={row.class_label} />
      </span>
      <span className={`tnum shrink-0 font-mono text-meta ${row.grew ? "text-foreground" : "text-success-ink"}`}>{row.delta}</span>
      <span className="tnum w-20 shrink-0 text-right font-mono text-fine text-muted-foreground">{t("reclaim.growth.now", { size: row.size })}</span>
    </>
  );
  return (
    <li>
      {row.on_disk ? (
        <button
          type="button"
          onClick={() => onOpen(row.id)}
          className="flex w-full items-baseline gap-3 rounded-sm px-2.5 py-1.5 text-left transition-colors duration-150 ease-out-quick hover:bg-muted"
        >
          {body}
        </button>
      ) : (
        <div className="flex w-full items-baseline gap-3 px-2.5 py-1.5">{body}</div>
      )}
    </li>
  );
}

/** Map: every target as a block sized by bytes and tinted by its group; the legend opens a group. */
export function ReclaimMap({
  groups,
  onOpen,
  onGroup,
}: {
  groups: GroupView[];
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
    <section>
      <SectionLabel>{t("reclaim.growth.map")}</SectionLabel>
      <div className="px-2.5">
        <Treemap items={items} onOpen={onOpen} label={t("reclaim.growth.mapLabel")} />
        <ul className="flex flex-wrap gap-x-3 gap-y-0.5 pt-1.5">
          {groups.map((g) => (
            <li key={g.id}>
              <button
                type="button"
                onClick={() => onGroup(g.id)}
                className="flex items-center gap-1.5 rounded-sm text-fine text-muted-foreground transition-colors duration-150 ease-out-quick hover:text-foreground"
              >
                <GroupSwatch id={g.id} />
                {g.label}
                <span className="tnum font-mono text-soft-foreground">{g.size}</span>
              </button>
            </li>
          ))}
        </ul>
      </div>
    </section>
  );
}
