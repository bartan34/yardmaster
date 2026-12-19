import { useEffect, useRef, useState } from "react";
import { Icon } from "../components/icons";
import { Button, Notice } from "../components/ui";
import { WriteSteps, type StepsState } from "../components/WritePreview";
import { useT } from "../i18n";
import { previewPrune, runPrune } from "../lib/ipc";
import type { PrunePreview, ReclaimResult } from "../types";

/**
 * Moving chats that hold a credential to the Trash, staged inline: the dry run
 * (`previewPrune`), exactly that plan (`runPrune`, which moves, then reads the result
 * back), and what happened. Live chats are refused by the prune path itself.
 */
export type TrashFlow =
  | { phase: "idle" }
  | { phase: "planning"; title: string }
  | { phase: "preview"; title: string; preview: PrunePreview }
  | { phase: "moving"; title: string; preview: PrunePreview }
  | { phase: "done"; title: string; result: ReclaimResult }
  | { phase: "failed"; title: string; at: "plan" | "apply"; message: string };

export interface TrashMove {
  flow: TrashFlow;
  /** Dry run for these chat ids; nothing moves until `move`. */
  review: (ids: string[], title: string) => void;
  move: () => void;
  close: () => void;
  /** A stage is open (the buttons that start another one wait). */
  open: boolean;
}

/** One inline stage. `onMoved` runs after a move that reached Rust (refresh lists, scan again). */
export function useTrashMove(onMoved: () => void): TrashMove {
  const [flow, setFlow] = useState<TrashFlow>({ phase: "idle" });
  const seq = useRef(0);
  const mounted = useRef(true);
  const moved = useRef(onMoved);
  moved.current = onMoved;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      seq.current += 1;
    };
  }, []);

  const review = (ids: string[], title: string) => {
    const mine = ++seq.current;
    setFlow({ phase: "planning", title });
    previewPrune({ what: "sessions", ids })
      .then((preview) => {
        if (mounted.current && seq.current === mine) setFlow({ phase: "preview", title, preview });
      })
      .catch((e: unknown) => {
        if (mounted.current && seq.current === mine) setFlow({ phase: "failed", title, at: "plan", message: String(e) });
      });
  };

  const move = () => {
    if (flow.phase !== "preview") return;
    const { title, preview } = flow;
    const mine = ++seq.current;
    setFlow({ phase: "moving", title, preview });
    runPrune(preview.plan_id)
      .then((result) => {
        // The move already happened in Rust: always tell the owner, only skip local state.
        if (mounted.current && seq.current === mine) setFlow({ phase: "done", title, result });
        moved.current();
      })
      .catch((e: unknown) => {
        if (mounted.current && seq.current === mine) setFlow({ phase: "failed", title, at: "apply", message: String(e) });
      });
  };

  const close = () => {
    // A move under way finishes in Rust; only its result would be dropped.
    if (flow.phase === "moving") return;
    seq.current += 1;
    setFlow({ phase: "idle" });
  };

  return { flow, review, move, close, open: flow.phase !== "idle" && flow.phase !== "done" && flow.phase !== "failed" };
}

function stepsState(flow: TrashFlow): StepsState {
  switch (flow.phase) {
    case "idle":
    case "planning":
      return "planning";
    case "preview":
      return flow.preview.count === 0 ? "refused" : "preview";
    case "moving":
      return "applying";
    case "done":
      return flow.result.result === "done" ? "done" : flow.result.result === "partial" ? "partial" : "unchanged";
    case "failed":
      return flow.at === "plan" ? "failed-plan" : "failed-apply";
  }
}

/**
 * The stage itself, inside the card that started it: a wash with a full hairline ring (no
 * side stripe), the three steps, the plan or the result, and the buttons.
 */
export function TrashStage({ move, className = "" }: { move: TrashMove; className?: string }) {
  const { t } = useT();
  const { flow } = move;
  if (flow.phase === "idle") return null;
  const steps = [
    { name: t("hygiene.trash.step.dryRun"), hint: t("hygiene.trash.step.dryRunHint") },
    { name: t("hygiene.trash.step.move"), hint: t("hygiene.trash.step.moveHint") },
    { name: t("hygiene.trash.step.verify"), hint: t("hygiene.trash.step.verifyHint") },
  ];
  const plan = flow.phase === "preview" || flow.phase === "moving" ? flow.preview : null;
  const empty = plan !== null && plan.count === 0;
  return (
    <section
      aria-label={t("hygiene.trash.title", { title: flow.title })}
      className={`rise flex flex-col gap-3 rounded-lg bg-muted/60 p-3.5 shadow-[inset_0_0_0_1px_var(--border)] ${className}`}
    >
      <div className="flex min-w-0 items-center gap-2 text-foreground">
        <span aria-hidden className="inline-flex shrink-0 text-muted-foreground">
          <Icon.Trash />
        </span>
        <h4 className="min-w-0 truncate text-ui font-strong" title={flow.title}>
          {t("hygiene.trash.title", { title: flow.title })}
        </h4>
      </div>
      <WriteSteps state={stepsState(flow)} steps={steps} label={t("hygiene.trash.step.label")} />

      <div aria-live="polite" className="flex flex-col gap-2 text-meta">
        {flow.phase === "planning" && <p className="text-muted-foreground">{t("hygiene.trash.planning")}</p>}
        {plan && (
          <>
            <p className="text-foreground [text-wrap:pretty]">{plan.summary}</p>
            {plan.refused && (
              <p className="flex items-start gap-1.5 text-soft-foreground [text-wrap:pretty]">
                <span aria-hidden className="mt-px inline-flex shrink-0 text-primary-ink [&_svg]:h-3.5 [&_svg]:w-3.5">
                  <Icon.Stop />
                </span>
                <span>
                  <span className="font-medium text-foreground">{t("hygiene.trash.refusedWord")} </span>
                  {plan.refused}
                </span>
              </p>
            )}
            {!empty && (
              <ul className="scroll flex max-h-40 flex-col gap-px overflow-y-auto">
                {plan.items.map((item) => (
                  <li key={item.key} className="grid grid-cols-[minmax(0,1fr)_64px] items-center gap-3 rounded-md px-1.5 py-1">
                    <div className="min-w-0">
                      <div className="truncate text-ui text-foreground" title={item.title}>
                        {item.title}
                      </div>
                      <div className="truncate text-fine text-muted-foreground">{item.detail}</div>
                    </div>
                    <span className="tnum text-right font-mono text-fine text-soft-foreground">{item.size}</span>
                  </li>
                ))}
                {plan.more > 0 && <li className="px-1.5 py-1 text-fine text-muted-foreground">{t("hygiene.archive.more", { count: plan.more })}</li>}
              </ul>
            )}
            {!empty && <p className="text-fine text-muted-foreground [text-wrap:pretty]">{t("hygiene.archive.note")}</p>}
          </>
        )}
        {flow.phase === "done" && (
          <p className="flex items-start gap-1.5 text-foreground [text-wrap:pretty]">
            {flow.result.result !== "nothing" && (
              <span aria-hidden className="mt-px inline-flex shrink-0 text-success-ink [&_svg]:h-3.5 [&_svg]:w-3.5">
                <Icon.Check />
              </span>
            )}
            <span>
              {flow.result.message}
              {flow.result.result !== "nothing" && ` ${t("hygiene.archive.stillHeld")}`}
            </span>
          </p>
        )}
        {flow.phase === "failed" && (
          <Notice tone="destructive" title={flow.at === "plan" ? t("hygiene.trash.planFailed") : t("hygiene.trash.moveFailed")}>
            {flow.message}
          </Notice>
        )}
      </div>

      <div className="flex flex-wrap items-center justify-end gap-1.5">
        {plan && !empty && <span className="mr-auto text-fine text-muted-foreground">{t("hygiene.trash.restore")}</span>}
        {flow.phase === "planning" && (
          <Button size="sm" onClick={move.close}>
            {t("hygiene.cancel")}
          </Button>
        )}
        {plan && empty && (
          <Button size="sm" variant="secondary" onClick={move.close} autoFocus>
            {t("hygiene.close")}
          </Button>
        )}
        {plan && !empty && (
          <>
            <Button size="sm" onClick={move.close} disabled={flow.phase === "moving"}>
              {t("hygiene.cancel")}
            </Button>
            <Button size="sm" variant="primary" busy={flow.phase === "moving"} onClick={move.move} autoFocus>
              {t("hygiene.archive.move", { size: plan.size })}
            </Button>
          </>
        )}
        {flow.phase === "done" && (
          <Button size="sm" variant="primary" onClick={move.close} autoFocus>
            {t("hygiene.done")}
          </Button>
        )}
        {flow.phase === "failed" && (
          <Button size="sm" variant="secondary" onClick={move.close} autoFocus>
            {t("hygiene.close")}
          </Button>
        )}
      </div>
    </section>
  );
}
