import { useState } from "react";
import { ClassTag } from "../views/ReclaimClean";
import { useT } from "../i18n";
import { openReclaimTarget, revealTrash } from "../lib/ipc";
import type { GrowthPayload, StartHere, TrashBatchRow } from "../types";
import { fastestGrowing, stripBars } from "./diskMath";
import { Button } from "./ui";

/** What the last clean did: the sentence Rust gave, and the Trash batch it made when it could be found (Undo puts that batch back). */
export interface CleanDone {
  text: string;
  batch: TrashBatchRow | null;
  /** The clean ended in an error or moved nothing: no check mark, no Undo. */
  plain: boolean;
}

/** `4.2 GB moved to the Trash · Undo`, until dismissed. */
export function CleanDoneLine({
  done,
  busy,
  onUndo,
  onDismiss,
}: {
  done: CleanDone;
  busy: boolean;
  onUndo: () => void;
  onDismiss: () => void;
}) {
  const { t } = useT();
  return (
    <div className="rise flex items-center gap-1 rounded-sm bg-muted py-0.5 pr-0.5 pl-2 text-meta">
      <span className={`mr-auto min-w-0 [text-wrap:pretty] ${done.plain ? "text-soft-foreground" : "text-success-ink"}`}>{done.text}</span>
      {done.batch?.restorable && !done.plain && (
        <Button size="sm" onClick={onUndo} disabled={busy} title={t("now.diskParts.undoTitle")}>
          {t("now.diskParts.undo")}
        </Button>
      )}
      <Button size="sm" onClick={onDismiss}>
        {t("now.diskParts.dismiss")}
      </Button>
    </div>
  );
}

/** The last 7 days of dev data as thin bars, and the one or two targets that grew most. Nothing without history. */
export function GrowthStrip({ growth }: { growth: GrowthPayload | null }) {
  const { t } = useT();
  if (!growth) return null;
  const bars = stripBars(growth.bars);
  if (bars.length === 0) return null;
  const rows = fastestGrowing(growth.fastest);
  return (
    <section aria-label={t("now.diskParts.whatGrew")} className="flex flex-col gap-1 px-1.5">
      {/* No span label here: the bars cover 7 days, the deltas the payload's span, which the summary line names. */}
      <h3 className="text-meta font-semibold text-foreground">{t("now.diskParts.whatGrew")}</h3>
      <div className="flex items-stretch gap-3">
        <div
          role="img"
          aria-label={growth.summary ?? t("now.diskParts.growthAria")}
          className="flex h-7 w-24 shrink-0 items-end gap-[3px]"
        >
          {bars.map((b) => (
            <span
              key={b.key}
              title={b.title}
              className={`block min-w-0 flex-1 rounded-[1px] ${b.height === null ? "bg-track" : b.current ? "bg-primary" : "bg-muted-foreground/60"}`}
              style={{ height: `${b.height ?? 18}%` }}
            />
          ))}
        </div>
        {rows.length > 0 && (
          <ul className="flex min-w-0 flex-1 flex-col justify-center gap-0.5">
            {rows.map((r) => (
              <li key={r.id} className="flex items-baseline gap-2 text-meta">
                <span className="min-w-0 flex-1 truncate text-soft-foreground" title={r.name}>
                  {r.name}
                </span>
                <span className="tnum shrink-0 font-mono text-foreground">{r.delta}</span>
              </li>
            ))}
          </ul>
        )}
      </div>
      {rows.length > 0 && growth.summary && <p className="text-fine text-muted-foreground">{growth.summary}</p>}
    </section>
  );
}

/** `18.0 GB in the Trash · frees when emptied`, with a button that shows the Trash in the file manager. Yardmaster never empties it. */
export function TrashLine({ label }: { label: string }) {
  const { t, rich } = useT();
  const [error, setError] = useState<string | null>(null);
  return (
    <div className="flex flex-col gap-0.5 px-1.5">
      <div className="flex items-center gap-2">
        <span className="min-w-0 flex-1 text-meta text-soft-foreground">
          {rich("now.diskParts.trashLine", { label }, { v: (s) => <span className="tnum font-mono text-foreground">{s}</span> })}
        </span>
        <Button
          size="sm"
          title={t("now.diskParts.showTrashTitle")}
          onClick={() => {
            setError(null);
            revealTrash().catch((e: unknown) => setError(String(e)));
          }}
        >
          {t("now.diskParts.showTrash")}
        </Button>
      </div>
      {error && <span className="text-fine text-muted-foreground">{error}</span>}
    </div>
  );
}

/** The biggest safe win in one card: what it is, how big, why it is safe, and two ways on. Moving goes through the preview sheet. */
export function StartHereCard({ start, onMove }: { start: StartHere; onMove: () => void }) {
  const { t } = useT();
  const target = start.target;
  return (
    <section aria-label={t("now.diskParts.startHere")} className="mx-1.5 flex flex-col gap-1 rounded-md bg-muted px-2 py-1.5">
      <div className="flex items-baseline gap-2">
        <span className="shrink-0 text-fine text-muted-foreground">{t("now.diskParts.startHere")}</span>
        <span className="min-w-0 flex-1 truncate text-ui font-medium text-foreground" title={target.name}>
          {target.name}
        </span>
        <ClassTag cls={target.class} label={target.class_label} />
        <span className="tnum shrink-0 font-mono text-meta text-foreground">{target.size}</span>
      </div>
      {start.why && <p className="text-fine leading-snug text-muted-foreground [text-wrap:pretty]">{start.why}</p>}
      <div className="flex items-center gap-1">
        <Button size="sm" onClick={() => void openReclaimTarget(target.id)} title={t("now.diskParts.showTitle")}>
          {t("now.diskParts.show")}
        </Button>
        <Button size="sm" variant="accent" onClick={onMove} title={t("now.diskParts.moveTitle")}>
          {t("now.diskParts.move")}
        </Button>
      </div>
    </section>
  );
}
