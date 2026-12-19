import { useCallback, useEffect, useRef, useState } from "react";
import { EmptyState } from "../components/EmptyState";
import { Icon } from "../components/icons";
import { Button, Notice, SkeletonRows } from "../components/ui";
import { useT } from "../i18n";
import { onReclaimChanged, restoreTrash, trashList } from "../lib/ipc";
import type { ReclaimResult, SpacePayload, TrashPayload } from "../types";
import { ResultNote } from "./ReclaimClean";
import { Crumbs, PageHead } from "./ReclaimHead";

/** What Yardmaster moved to the system Trash, with a way to put it back. Emptying is left to the user. */
export function ReclaimTrash({
  reload,
  onBack,
}: {
  space: SpacePayload;
  reload: (rescan: boolean) => void;
  onBack: () => void;
}) {
  const { t } = useT();
  const [data, setData] = useState<TrashPayload | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<ReclaimResult | null>(null);
  const [working, setWorking] = useState(false);

  const seq = useRef(0);

  const load = useCallback(() => {
    const mine = ++seq.current;
    trashList()
      .then((p) => {
        if (seq.current !== mine) return;
        setData(p);
        setError(null);
      })
      .catch((err: unknown) => {
        if (seq.current === mine) setError(String(err));
      });
  }, []);

  useEffect(load, [load]);

  // A clean, restore, auto clean, or settings change elsewhere moves the Trash.
  useEffect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    void onReclaimChanged(load)
      .then((un) => {
        if (gone) un();
        else off = un;
      })
      .catch(() => undefined);
    return () => {
      gone = true;
      off?.();
    };
  }, [load]);

  const restore = (batch: string, item: number | null) => {
    setWorking(true);
    restoreTrash(batch, item)
      .then((r) => {
        setResult(r);
        load();
        reload(false);
      })
      .catch((err: unknown) => setError(String(err)))
      .finally(() => setWorking(false));
  };

  return (
    <>
      <Crumbs parts={[{ label: t("reclaim.group.all"), onClick: onBack }, { label: t("reclaim.trash.title") }]} />
      <PageHead
        tile={
          <span className="grid size-9 place-items-center rounded-md bg-muted text-soft-foreground">
            <Icon.Trash />
          </span>
        }
        title={t("reclaim.trash.title")}
        sub={data ? t("reclaim.trash.subtitle", { size: data.total_label, bin: data.bin }) : t("reclaim.trash.subtitleEmpty")}
      />
      {result && <ResultNote result={result} onDismiss={() => setResult(null)} />}
      {error && <Notice tone="destructive">{error}</Notice>}
      {!data ? (
        error ? null : (
          <div className="card p-4">
            <SkeletonRows count={4} />
          </div>
        )
      ) : data.batches.length === 0 ? (
        <div className="card h-64">
          <EmptyState icon={<Icon.Trash />} title={t("reclaim.trash.clearTitle")} hint={t("reclaim.trash.clearHint")} />
        </div>
      ) : (
        <ul className="flex flex-col gap-3">
          {data.batches.map((b) => (
            <li key={b.id} className="card flex flex-col px-2 pt-2.5 pb-2">
              <div className="flex items-center gap-2 px-2 pb-1.5">
                <div className="min-w-0 flex-1">
                  <p className="truncate text-title font-strong text-foreground" title={b.title}>
                    {b.title}
                  </p>
                  <p className="text-fine text-muted-foreground">{b.when}</p>
                </div>
                {b.restorable && (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={working}
                    aria-label={t("reclaim.trash.putBackBatch", { title: b.title, when: b.when })}
                    onClick={() => restore(b.id, null)}
                  >
                    {t("reclaim.trash.putBack")}
                  </Button>
                )}
              </div>
              <ul className="flex flex-col">
                {b.items.map((it) => (
                  <li
                    key={it.index}
                    className="flex items-center gap-2.5 rounded-md px-2 py-1.5 transition-colors duration-[var(--dur)] ease-out-quick hover:bg-accent"
                  >
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-ui text-foreground" title={it.label}>
                        {it.label}
                      </p>
                      <p className="truncate text-fine text-muted-foreground" title={it.what}>
                        {it.what}
                      </p>
                    </div>
                    <span className="tnum shrink-0 font-mono text-meta text-soft-foreground">{it.size}</span>
                    <span
                      className="w-36 shrink-0 truncate text-right text-fine text-muted-foreground @max-[700px]/reclaim:hidden"
                      title={it.state_label}
                    >
                      {it.state_label}
                    </span>
                    <span className="flex w-20 shrink-0 justify-end">
                      {it.restorable && (
                        <Button
                          size="xs"
                          variant="ghost"
                          disabled={working}
                          aria-label={t("reclaim.trash.putBackItem", { label: it.label })}
                          onClick={() => restore(b.id, it.index)}
                        >
                          {t("reclaim.trash.putBack")}
                        </Button>
                      )}
                    </span>
                  </li>
                ))}
              </ul>
            </li>
          ))}
        </ul>
      )}
      {data && data.notes.length > 0 && (
        <Notice tone="info">
          <ul className="flex flex-col gap-0.5">
            {data.notes.map((n, i) => (
              <li key={i} className="[text-wrap:pretty]">
                {n}
              </li>
            ))}
          </ul>
        </Notice>
      )}
    </>
  );
}
