import { useEffect, useRef, useState } from "react";
import { ClassTag, CleanSheet } from "../views/ReclaimClean";
import { useT } from "../i18n";
import { useSpace } from "../hooks/useSpace";
import { openDashboard, popoverDiskNote, restoreTrash, spaceGrowth, trashList } from "../lib/ipc";
import type { CleanSelection, GrowthPayload, ReclaimResult, TargetRow } from "../types";
import { CleanDoneLine, GrowthStrip, StartHereCard, TrashLine, type CleanDone } from "./DiskParts";
import { afterQuickClean, batchSize, LOW_FREE_SHARE } from "./diskMath";
import { EmptyState } from "./EmptyState";
import { Icon } from "./icons";
import { Button, Card, Meter, Skeleton, SkeletonRows } from "./ui";

const TOP = 3;

/** The quick clean of every safe target, or the one target "Start here" names. */
const QUICK: CleanSelection = { kind: "safe", targets: null };

/**
 * The popover's Disk tab: free space on the volume (with the 15 % line macOS wants and
 * what a Quick clean would leave), what is in the Trash, a quick clean through the
 * dry-run sheet with its result and Undo, the biggest safe win, what grew this week, and
 * the biggest targets. Numbers and words come from Rust (`space_overview`,
 * `space_growth`, `trash_list`); the first measure can take several seconds.
 */
export function DiskTab() {
  const { t, rich } = useT();
  const { data, error, reload } = useSpace();
  const [sheet, setSheet] = useState<CleanSelection | null>(null);
  const [done, setDone] = useState<CleanDone | null>(null);
  const [undoing, setUndoing] = useState(false);
  const [growth, setGrowth] = useState<GrowthPayload | null>(null);
  const [autoNote, setAutoNote] = useState<string | null>(null);
  // Trash batches that existed before the clean: the new one is the first not in it.
  const before = useRef<Set<string> | null>(null);
  const cleanSeq = useRef(0);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const measured = data?.measured_at_ms ?? 0;

  useEffect(() => {
    let gone = false;
    spaceGrowth("30d")
      .then((g) => {
        if (!gone) setGrowth(g);
      })
      .catch(() => undefined);
    return () => {
      gone = true;
    };
  }, [measured]);

  useEffect(() => {
    let gone = false;
    popoverDiskNote()
      .then((n) => {
        if (!gone) setAutoNote(n);
      })
      .catch(() => undefined);
    return () => {
      gone = true;
    };
  }, [measured]);

  if (error && !data) return <EmptyState title={t("now.diskTab.unavailable")} hint={error} />;
  if (!data) {
    return (
      <div className="flex flex-col gap-2 px-0.5 pt-0.5 pb-1">
        <Card flat padding="none" className="flex flex-col gap-2.5 p-3">
          <p className="text-meta text-muted-foreground">{t("now.diskTab.measuring")}</p>
          <Skeleton className="h-2.5 w-full rounded-full" />
        </Card>
        <SkeletonRows count={3} />
      </div>
    );
  }

  const top: TargetRow[] = data.groups
    .flatMap((g) => g.targets)
    .sort((a, b) => b.bytes - a.bytes)
    .slice(0, TOP);
  const open = () => void openDashboard("reclaim");
  const after = afterQuickClean(data);
  const start = data.start_here;

  const begin = (selection: CleanSelection) => {
    const mine = ++cleanSeq.current;
    setDone(null);
    before.current = null;
    trashList()
      .then((list) => {
        if (!mounted.current || cleanSeq.current !== mine) return;
        before.current = new Set(list.batches.map((b) => b.id));
        setSheet(selection);
      })
      .catch(() => {
        if (!mounted.current || cleanSeq.current !== mine) return;
        before.current = null;
        setSheet(selection);
      });
  };

  const finished = (r: ReclaimResult) => {
    const mine = ++cleanSeq.current;
    const prior = before.current;
    setSheet(null);
    setDone({ text: r.message, batch: null, plain: r.result === "nothing" });
    void reload(true);
    if (r.result === "nothing" || !prior) return;
    trashList()
      .then((list) => {
        if (!mounted.current || cleanSeq.current !== mine) return;
        const batch = list.batches.find((b) => !prior.has(b.id) && b.restorable) ?? null;
        if (batch) {
          setDone({ text: t("now.diskTab.movedToTrash", { size: batchSize(batch.title) }), batch, plain: false });
        }
      })
      .catch(() => undefined);
  };

  const undo = () => {
    const batch = done?.batch;
    if (!batch) return;
    cleanSeq.current += 1;
    setUndoing(true);
    restoreTrash(batch.id, null)
      .then((r) => {
        if (mounted.current) setDone({ text: r.message, batch: null, plain: true });
      })
      .catch((e: unknown) => {
        if (mounted.current) setDone({ text: String(e), batch: null, plain: true });
      })
      .finally(() => {
        if (mounted.current) setUndoing(false);
        void reload(true);
      });
  };

  return (
    <div className="flex flex-col gap-2 px-0.5 pt-0.5 pb-1">
      {data.disk && (
        <Card flat padding="none" className="flex flex-col gap-2 p-3">
          <Meter
            label={t("now.diskTab.free", { name: data.disk.name })}
            value={data.disk.free}
            percent={data.disk.used_share * 100}
            note={t("now.diskTab.of", { total: data.disk.total_label })}
            level={data.disk.low ? "near" : "ok"}
            levelLabel={data.disk.low ? t("now.diskTab.low") : null}
            marker={(1 - LOW_FREE_SHARE) * 100}
          />
          <p className="text-fine leading-snug text-muted-foreground [text-wrap:pretty]">{t("now.diskTab.tick")}</p>
        </Card>
      )}

      <Card flat padding="none" className="flex flex-col gap-2.5 p-3">
        <div className="flex items-center gap-3">
          <span className="min-w-0 flex-1 text-meta text-soft-foreground">
            {rich(
              "now.diskTab.safe",
              { size: data.safe_label },
              { v: (s) => <span className="numeral tnum ml-0.5 text-heading leading-none text-foreground">{s}</span> },
            )}
            {data.scanning && <span className="text-muted-foreground"> · {t("now.diskTab.measuringNote")}</span>}
            {after && <span className="tnum mt-1 block text-fine leading-snug text-muted-foreground">{after}</span>}
          </span>
          {data.quick_clean && !sheet && (
            <Button variant="primary" size="sm" icon={<Icon.Trash />} onClick={() => begin(QUICK)} title={data.quick_clean}>
              {t("now.diskTab.quickClean")}
            </Button>
          )}
        </div>
        {sheet && <CleanSheet compact selection={sheet} onClose={() => setSheet(null)} onDone={finished} />}
        {done && (
          <CleanDoneLine
            done={done}
            busy={undoing}
            onUndo={undo}
            onDismiss={() => {
              cleanSeq.current += 1;
              setDone(null);
            }}
          />
        )}
        {!done && autoNote && <p className="text-fine text-muted-foreground">{autoNote}</p>}
      </Card>

      {start && !sheet && (
        <StartHereCard start={start} onMove={() => begin({ kind: "target", id: start.target.id })} />
      )}

      <GrowthStrip growth={growth} />

      {top.length > 0 && (
        <section aria-label={t("now.diskTab.biggest")} className="flex flex-col gap-1 px-1.5 pt-1">
          <h3 className="text-fine font-medium text-muted-foreground">{t("now.diskTab.biggest")}</h3>
          <ul className="flex flex-col divide-y divide-border">
            {top.map((row) => (
              <li key={row.id}>
                <button
                  type="button"
                  onClick={open}
                  title={row.meta}
                  className="-mx-1.5 flex w-[calc(100%+0.75rem)] items-center gap-2 rounded-sm px-1.5 py-1.5 text-left transition-colors duration-[var(--dur)] hover:bg-accent focus-visible:bg-accent"
                >
                  <span className="min-w-0 flex-1 truncate text-ui text-foreground">{row.name}</span>
                  <ClassTag cls={row.class} label={row.class_label} />
                  <span className="tnum w-16 shrink-0 text-right font-mono text-meta text-foreground">{row.size}</span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}

      {data.trash > 0 && <TrashLine label={data.trash_label} />}

      <div className="flex justify-end">
        <Button size="xs" icon={<Icon.External />} onClick={open}>
          {t("now.diskTab.openReclaim")}
        </Button>
      </div>
    </div>
  );
}
