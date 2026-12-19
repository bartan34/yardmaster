import { useCallback, useEffect, useRef, useState } from "react";
import { Dialog, DialogWarning } from "../components/Dialog";
import { Icon } from "../components/icons";
import { Button, Notice, Spinner } from "../components/ui";
import { useT } from "../i18n";
import { previewClean, runClean } from "../lib/ipc";
import type { CleanPreview, CleanSelection, InUseConfirm, ReclaimResult, RefusedRow, SpaceClass, SpacePick } from "../types";

/*
  The one way dev data leaves its folder in the UI: a dry run (`previewClean`) of
  `selection`, shown item by item with what stays and why, then a single button that
  moves exactly that plan to the Trash (`runClean` with its `plan_id`). Rust checks every
  item again before it moves (owner running, a process inside, a write in the last 10
  minutes, the path still the one the catalog resolves) and refuses a plan that is out of
  date.

  "In use" (its app is running, a process works inside it, a write in the last 10
  minutes) is the one refusal the user may overrule, item by item (Rust marks those rows
  with `confirm`): "Move anyway…" asks once with every reason ("Keep it" focused), then
  the dry run runs again with the item confirmed, and the Move button is the second yes.
  Auto clean and the CLI never offer it.

  Two frames share that flow: `CleanDialog` (the main window, a Studio dialog) and
  `CleanSheet` (inline, for the popover's Disk tab, `compact`).
*/

type CleanState =
  | { phase: "loading" }
  | { phase: "ready"; preview: CleanPreview }
  | { phase: "moving"; preview: CleanPreview }
  | { phase: "failed"; message: string; moved: boolean };

function useCleanPlan(selection: CleanSelection, onDone: (result: ReclaimResult) => void) {
  const [state, setState] = useState<CleanState>({ phase: "loading" });
  // Items the user chose to move although they are in use.
  const [confirmed, setConfirmed] = useState<SpacePick[]>([]);
  // The first yes for an item in use: the warning, waiting for "Move anyway".
  const [asking, setAsking] = useState<{ label: string; target: string; confirm: InUseConfirm } | null>(null);
  // "Review again" after a refused move: the same dry run, run once more.
  const [round, setRound] = useState(0);
  // The selection object is rebuilt on every parent render; key the dry run on its content.
  const key = JSON.stringify(selection);
  const confirmedKey = JSON.stringify(confirmed);
  const mounted = useRef(true);
  const done = useRef(onDone);
  done.current = onDone;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    setConfirmed([]);
    setAsking(null);
  }, [key]);

  useEffect(() => {
    let cancelled = false;
    setState({ phase: "loading" });
    previewClean(JSON.parse(key) as CleanSelection, JSON.parse(confirmedKey) as SpacePick[])
      .then((preview) => {
        if (!cancelled) setState({ phase: "ready", preview });
      })
      .catch((e: unknown) => {
        if (!cancelled) setState({ phase: "failed", message: String(e), moved: false });
      });
    return () => {
      cancelled = true;
    };
  }, [key, confirmedKey, round]);

  const ask = useCallback((row: RefusedRow) => {
    if (row.confirm) setAsking({ label: row.label, target: row.target_name, confirm: row.confirm });
  }, []);

  const confirmInUse = useCallback((confirm: InUseConfirm) => {
    setAsking(null);
    setConfirmed((picks) =>
      picks.some((p) => p.target === confirm.target && p.path === confirm.path)
        ? picks
        : [...picks, { target: confirm.target, path: confirm.path }],
    );
  }, []);

  const move = useCallback((preview: CleanPreview) => {
    setState({ phase: "moving", preview });
    runClean(preview.plan_id)
      .then((r) => {
        if (mounted.current) done.current(r);
      })
      .catch((e: unknown) => {
        if (mounted.current) setState({ phase: "failed", message: String(e), moved: true });
      });
  }, []);

  const again = useCallback(() => setRound((n) => n + 1), []);

  return { state, confirmed, asking, ask, keep: () => setAsking(null), confirmInUse, move, again };
}

/**
 * The clean preview in the main window: a Studio dialog that lists what goes to the
 * Trash and what stays (and why), with the in-use step as its own alert dialog.
 */
export function CleanDialog({
  selection,
  context,
  onClose,
  onDone,
}: {
  selection: CleanSelection;
  /** What the user asked to clean ("Quick clean", a target's name), under the title. */
  context: string;
  onClose: () => void;
  onDone: (result: ReclaimResult) => void;
}) {
  const { t } = useT();
  const plan = useCleanPlan(selection, onDone);
  const { state, asking } = plan;
  const moveButton = useRef<HTMLButtonElement>(null);

  if (asking && state.phase === "ready") {
    return <InUseDialog asking={asking} onKeep={plan.keep} onMove={() => plan.confirmInUse(asking.confirm)} />;
  }

  if (state.phase === "loading") {
    return (
      <Dialog title={context} description={t("reclaim.clean.dryRun")} size="lg" onClose={onClose}>
        <p className="flex items-center gap-2 text-ui text-soft-foreground" role="status">
          <Spinner />
          {t("reclaim.clean.checking")}
        </p>
      </Dialog>
    );
  }

  if (state.phase === "failed") {
    return (
      <Dialog
        title={context}
        size="md"
        onClose={onClose}
        footer={
          <>
            <Button variant={state.moved ? "ghost" : "secondary"} onClick={onClose}>
              {t("reclaim.clean.close")}
            </Button>
            {state.moved && (
              <Button variant="primary" onClick={plan.again} autoFocus>
                {t("reclaim.clean.reviewAgain")}
              </Button>
            )}
          </>
        }
      >
        <Notice tone="destructive" title={state.moved ? t("reclaim.clean.refusedTitle") : undefined}>
          {state.message}
        </Notice>
        {state.moved && <p className="text-meta text-muted-foreground [text-wrap:pretty]">{t("reclaim.clean.refusedNote")}</p>}
      </Dialog>
    );
  }

  const { preview } = state;
  const moving = state.phase === "moving";
  const stays = preview.refused.length + preview.refused_more;
  const title = preview.count > 0 ? t("reclaim.clean.title", { size: preview.size }) : t("reclaim.clean.titleNothing");
  const description =
    plan.confirmed.length > 0
      ? t("reclaim.clean.dryRunConfirmed", { context, count: plan.confirmed.length })
      : `${context} · ${t("reclaim.clean.dryRun")}`;
  return (
    <Dialog
      title={title}
      description={description}
      size="lg"
      onClose={onClose}
      locked={moving}
      {...(preview.count > 0 ? { initialFocus: moveButton } : {})}
      note={
        <span title={preview.trash_dir || undefined}>{preview.count === 0 ? t("reclaim.clean.nothingMoves") : preview.note}</span>
      }
      footer={
        <>
          <Button variant={preview.count > 0 ? "ghost" : "secondary"} onClick={onClose} disabled={moving}>
            {preview.count > 0 ? t("reclaim.clean.cancel") : t("reclaim.clean.close")}
          </Button>
          {preview.count > 0 && (
            <Button variant="primary" busy={moving} onClick={() => move()} buttonRef={moveButton}>
              {moving ? t("reclaim.clean.moving") : t("reclaim.clean.move", { size: preview.size })}
            </Button>
          )}
        </>
      }
    >
      {preview.items.length > 0 && (
        <section className="flex flex-col gap-1.5">
          <h3 className="flex items-center gap-1.5 text-meta font-medium text-soft-foreground">
            <Icon.Trash />
            {t("reclaim.clean.goes")}
            <span className="tnum ml-auto font-mono text-fine font-regular text-muted-foreground">
              {t("reclaim.clean.goesCount", { count: preview.count, size: preview.size })}
              {preview.frees ? ` · ${preview.frees}` : ""}
            </span>
          </h3>
          <ul aria-label={t("reclaim.clean.goes")} className="flex flex-col rounded-md bg-muted">
            {preview.items.map((item, i) => (
              <li
                key={`${item.target_name}\u0000${item.detail}`}
                className={`flex items-center gap-2.5 px-2.5 py-[7px] ${i > 0 ? "border-t border-border" : ""}`}
              >
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate text-ui font-medium text-foreground" title={item.label}>
                    {item.label}
                    <span className="font-regular text-muted-foreground"> · {item.target_name}</span>
                  </span>
                  <span className="truncate text-fine text-muted-foreground" title={item.detail}>
                    {item.detail}
                  </span>
                  {item.in_use.length > 0 && (
                    <span className="flex items-center gap-1 text-fine text-warning-ink">
                      <Icon.Check />
                      {t("reclaim.clean.confirmedInUse", { reasons: item.in_use.join(", ") })}
                    </span>
                  )}
                </span>
                <span className="tnum shrink-0 font-mono text-fine text-soft-foreground">{item.size}</span>
              </li>
            ))}
            {preview.more > 0 && (
              <li className="border-t border-border px-2.5 py-[7px] text-fine text-muted-foreground">
                {t("reclaim.clean.andMore", { count: preview.more })}
              </li>
            )}
          </ul>
        </section>
      )}
      {stays > 0 && (
        <details open className="group/stay flex flex-col gap-1.5">
          <summary className="flex cursor-default list-none items-center gap-1.5 text-meta font-medium text-soft-foreground select-none">
            <span className="inline-flex transition-transform duration-[var(--dur)] group-open/stay:rotate-90">
              <Icon.ChevronRight />
            </span>
            {t("reclaim.clean.stay", { count: stays })}
          </summary>
          <ul className="mt-1.5 flex flex-col rounded-md bg-muted">
            {preview.refused.map((r, i) => (
              <li
                key={`${i}\u0000${r.target_name}\u0000${r.label}\u0000${r.reason}`}
                className={`flex items-start gap-2.5 px-2.5 py-[7px] ${i > 0 ? "border-t border-border" : ""}`}
              >
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="truncate text-ui text-foreground">
                    {r.label}
                    <span className="text-muted-foreground"> · {r.target_name}</span>
                  </span>
                  <span className={`text-fine [text-wrap:pretty] ${r.confirm ? "text-warning-ink" : "text-muted-foreground"}`}>
                    {r.reason}
                  </span>
                  {r.confirm && !moving && (
                    <span className="mt-1">
                      <Button size="xs" variant="secondary" onClick={() => plan.ask(r)}>
                        {t("reclaim.clean.moveAnywayAsk")}
                      </Button>
                    </span>
                  )}
                </span>
                <span className="tnum shrink-0 pt-0.5 font-mono text-fine text-soft-foreground">{r.size}</span>
              </li>
            ))}
            {preview.refused_more > 0 && (
              <li className="border-t border-border px-2.5 py-[7px] text-fine text-muted-foreground">
                {t("reclaim.clean.andMore", { count: preview.refused_more })}
              </li>
            )}
          </ul>
          {preview.refused.some((r) => r.confirm !== null) && (
            <p className="mt-1.5 text-fine text-muted-foreground [text-wrap:pretty]">{t("reclaim.clean.onlyInUse")}</p>
          )}
        </details>
      )}
      {plan.confirmed.length > 0 && <p className="text-fine text-muted-foreground [text-wrap:pretty]">{t("reclaim.clean.checksAgain")}</p>}
    </Dialog>
  );

  function move() {
    if (state.phase === "ready") plan.move(state.preview);
  }
}

/** Step 1 of 2 for an item in use: every reason, "Keep it" first. */
function InUseDialog({
  asking,
  onKeep,
  onMove,
}: {
  asking: { label: string; target: string; confirm: InUseConfirm };
  onKeep: () => void;
  onMove: () => void;
}) {
  const { t } = useT();
  const keep = useRef<HTMLButtonElement>(null);
  return (
    <Dialog
      title={t("reclaim.clean.askTitle", { label: asking.label })}
      description={t("reclaim.clean.askStep", { target: asking.target })}
      tone="destructive"
      size="md"
      role="alertdialog"
      onClose={onKeep}
      initialFocus={keep}
      note={t("reclaim.clean.askNote")}
      footer={
        <>
          <Button variant="secondary" onClick={onKeep} buttonRef={keep}>
            {t("reclaim.clean.keep")}
          </Button>
          <Button variant="destructive-solid" onClick={onMove}>
            {t("reclaim.clean.moveAnyway")}
          </Button>
        </>
      }
    >
      <ul aria-label={t("reclaim.clean.askReasons")} className="flex flex-col gap-1.5">
        {asking.confirm.reasons.map((reason) => (
          <li key={reason}>
            <DialogWarning>{reason}</DialogWarning>
          </li>
        ))}
      </ul>
      <p className="text-ui text-soft-foreground [text-wrap:pretty]">{t("reclaim.clean.askBody")}</p>
    </Dialog>
  );
}

/**
 * The same flow inline, for the popover's Disk tab (`compact`: one line of totals, no
 * item list). The main window uses `CleanDialog`.
 */
export function CleanSheet({
  selection,
  compact = false,
  onClose,
  onDone,
}: {
  selection: CleanSelection;
  /** Popover: no item list, one line of totals. */
  compact?: boolean;
  onClose: () => void;
  onDone: (result: ReclaimResult) => void;
}) {
  const { t } = useT();
  const plan = useCleanPlan(selection, onDone);
  const { state, asking } = plan;

  if (state.phase === "loading") {
    return (
      <Sheet>
        <p className="px-0.5 text-muted-foreground">{t("reclaim.clean.checking")}</p>
      </Sheet>
    );
  }
  if (state.phase === "failed") {
    return (
      <Sheet>
        <div className="flex items-center gap-1.5">
          <p className="mr-auto px-0.5 text-destructive-ink [text-wrap:pretty]">{state.message}</p>
          <Button onClick={onClose}>{t("reclaim.clean.close")}</Button>
        </div>
      </Sheet>
    );
  }

  const { preview } = state;
  const moving = state.phase === "moving";
  return (
    <Sheet>
      {!compact && preview.items.length > 0 && (
        <ul className="scroll flex max-h-56 flex-col gap-px overflow-y-auto">
          {preview.items.map((item) => (
            <li
              key={`${item.target_name}\u0000${item.detail}`}
              className="grid grid-cols-[minmax(0,1fr)_64px] items-center gap-3 rounded-md px-1.5 py-1"
            >
              <div className="min-w-0">
                <div className="truncate text-ui text-foreground" title={item.label}>
                  {item.label}
                  <span className="text-muted-foreground"> · {item.target_name}</span>
                </div>
                <div className="truncate text-fine text-muted-foreground" title={item.detail}>
                  {item.detail}
                  {item.in_use.length > 0 && (
                    <span className="text-warning-ink"> · {t("reclaim.clean.inUse", { reasons: item.in_use.join(", ") })}</span>
                  )}
                </div>
              </div>
              <span className="tnum text-right font-mono text-fine text-soft-foreground">{item.size}</span>
            </li>
          ))}
          {preview.more > 0 && <li className="px-1.5 py-1 text-fine text-muted-foreground">{t("reclaim.clean.andMore", { count: preview.more })}</li>}
        </ul>
      )}
      {preview.refused.length > 0 && (
        <details
          open={preview.refused.some((r) => r.confirm !== null)}
          className={`px-0.5 text-fine text-muted-foreground ${compact ? "" : "mt-1.5"}`}
        >
          <summary className="cursor-default select-none">
            {t("reclaim.clean.stay", { count: preview.refused.length + preview.refused_more })}
          </summary>
          <ul className="mt-1 flex flex-col gap-0.5">
            {preview.refused.map((r, i) => (
              <li key={`${i}\u0000${r.target_name}\u0000${r.label}\u0000${r.reason}`} className="flex items-center gap-2">
                <span className="min-w-0 truncate">
                  {r.label} · {r.target_name}
                </span>
                <span className="ml-auto shrink-0 text-soft-foreground">{r.reason}</span>
                {r.confirm && !moving && (
                  <Button size="sm" onClick={() => plan.ask(r)}>
                    {t("reclaim.clean.moveAnywayAsk")}
                  </Button>
                )}
              </li>
            ))}
            {preview.refused_more > 0 && <li>{t("reclaim.clean.andMore", { count: preview.refused_more })}</li>}
          </ul>
        </details>
      )}
      {asking && !moving && (
        <div role="alertdialog" aria-label={t("reclaim.clean.askTitle", { label: asking.label })} className="rise mt-1.5 flex flex-col gap-1.5 rounded-sm bg-accent px-2 py-1.5">
          <p className="text-ui text-foreground [text-wrap:pretty]">{t("reclaim.clean.askTitle", { label: asking.label })}</p>
          <ul className="flex flex-col text-fine text-foreground">
            {asking.confirm.reasons.map((reason) => (
              <li key={reason}>{reason}</li>
            ))}
          </ul>
          <p className="text-fine text-soft-foreground [text-wrap:pretty]">{t("reclaim.clean.askBody")}</p>
          <div className="flex justify-end gap-1.5">
            <Button size="sm" onClick={plan.keep} autoFocus>
              {t("reclaim.clean.keep")}
            </Button>
            <Button size="sm" variant="destructive" onClick={() => plan.confirmInUse(asking.confirm)}>
              {t("reclaim.clean.moveAnyway")}
            </Button>
          </div>
        </div>
      )}
      {compact && (
        <p className="mt-1 px-0.5 text-fine text-muted-foreground [text-wrap:pretty]" title={preview.trash_dir || undefined}>
          {preview.count === 0 ? t("reclaim.clean.nothingMoves") : preview.note}
        </p>
      )}
      <div className="mt-2 flex items-center justify-end gap-1.5">
        {!compact && (
          <span className="mr-auto truncate px-0.5 text-fine text-muted-foreground" title={preview.trash_dir || undefined}>
            {preview.count === 0 ? t("reclaim.clean.nothingMoves") : preview.note}
          </span>
        )}
        {moving ? (
          <span className="text-soft-foreground">{t("reclaim.clean.moving")}</span>
        ) : (
          <>
            <Button onClick={onClose}>{t("reclaim.clean.cancel")}</Button>
            {preview.count > 0 && (
              <Button variant="soft" icon={<Icon.Disk />} onClick={() => plan.move(preview)} autoFocus>
                {t("reclaim.clean.move", { size: preview.size })}
              </Button>
            )}
          </>
        )}
      </div>
    </Sheet>
  );
}

function Sheet({ children }: { children: React.ReactNode }) {
  return <div className="rise rounded-md bg-muted px-2 py-2 text-meta">{children}</div>;
}

/** The result of a clean or restore, until dismissed: a glyph and a word, never colour alone. */
export function ResultNote({ result, onDismiss }: { result: ReclaimResult; onDismiss: () => void }) {
  const { t } = useT();
  const tone = result.result === "done" ? "primary" : result.result === "partial" ? "warning" : "info";
  return (
    <Notice
      tone={tone}
      icon={result.result === "done" ? <Icon.Check /> : undefined}
      action={
        <Button size="sm" variant="ghost" onClick={onDismiss}>
          {t("reclaim.clean.dismiss")}
        </Button>
      }
      className="rise"
    >
      <span className="flex min-w-0 flex-col">
        <span className="text-foreground">{result.message}</span>
        {result.accounting && <span className="tnum text-fine text-muted-foreground">{result.accounting}</span>}
      </span>
    </Notice>
  );
}

/*
  Class marks: a class is never colour alone. Safe is a square, review a circle, and
  "clean up elsewhere" a 135° hatch (styles.css, "Reclaim: class patterns"), always
  beside the class's word.
*/
const CLASS_MARK: Record<SpaceClass, string> = {
  safe: "rounded-[1.5px] bg-success",
  review: "rounded-full bg-primary",
  elsewhere: "rounded-[1.5px] class-hatch",
};

const CLASS_FILL: Record<SpaceClass, string> = {
  safe: "bg-success",
  review: "bg-primary",
  elsewhere: "class-hatch-wide",
};

/** A class's shape on its own (square, circle, hatch), 8 px; pair it with the word. */
export function ClassMark({ cls }: { cls: SpaceClass }) {
  return <span aria-hidden className={`inline-block size-2 shrink-0 ${CLASS_MARK[cls]}`} />;
}

/** A class in words beside its shape (no pills). */
export function ClassTag({ cls, label }: { cls: SpaceClass; label: string }) {
  return (
    <span className="inline-flex shrink-0 items-center gap-1.5 text-fine text-muted-foreground">
      <ClassMark cls={cls} />
      {label}
    </span>
  );
}

/** Fill class for a bar, a map block, or a split segment of `cls` (elsewhere is hatched). */
export function classFill(cls: SpaceClass): string {
  return CLASS_FILL[cls];
}
