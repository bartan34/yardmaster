import { useRef } from "react";
import { useT, t } from "../i18n";
import { Dialog } from "./Dialog";
import { Icon } from "./icons";
import { ExtraBody } from "./WriteExtras";
import { Button, Notice, Spinner } from "./ui";
import type { WritePreview, WriteResult, WriteResultRow, WriteStepRow } from "../types";

/**
 * Where a config change is: asking Rust for a dry run, showing it, applying exactly that
 * plan, or showing what happened. `note` is the one line of reassurance under a preview.
 * `at` says which step a failure stopped: the dry run (nothing was written) or the apply.
 */
export type WriteFlow =
  | { phase: "idle" }
  | { phase: "planning"; label?: string }
  | { phase: "preview"; preview: WritePreview; note: string }
  | { phase: "applying"; preview: WritePreview; note: string }
  | { phase: "done"; title: string; result: WriteResult; next?: FollowUp }
  | { phase: "failed"; message: string; at?: "plan" | "apply" };

/** What to offer once a change is done, such as sharing a skill that was just installed. */
export interface FollowUp {
  label: string;
  title: string;
  run: () => void;
}

/* --- the three steps ------------------------------------------------------------------- */

/** Where the change is, for the step header; `compose` is the editor before a dry run. */
export type StepsState =
  | "compose"
  | "planning"
  | "preview"
  | "refused"
  | "applying"
  | "done"
  | "partial"
  | "unchanged"
  | "failed-plan"
  | "failed-apply";

type Mark = "todo" | "now" | "busy" | "done" | "fail" | "idle";

const MARKS: Record<StepsState, [Mark, Mark, Mark]> = {
  compose: ["now", "todo", "todo"],
  planning: ["busy", "todo", "todo"],
  preview: ["done", "now", "todo"],
  /** The dry run found nothing it may change (a live chat): nothing to apply. */
  refused: ["done", "idle", "idle"],
  applying: ["done", "busy", "todo"],
  done: ["done", "done", "done"],
  partial: ["done", "done", "fail"],
  unchanged: ["done", "done", "idle"],
  "failed-plan": ["fail", "todo", "todo"],
  "failed-apply": ["done", "fail", "todo"],
};

const STEP_BOX: Record<Mark, string> = {
  todo: "bg-muted/60",
  idle: "bg-muted",
  now: "bg-primary/9 shadow-[inset_0_0_0_1px_color-mix(in_oklab,var(--primary)_34%,transparent)]",
  busy: "bg-primary/9 shadow-[inset_0_0_0_1px_color-mix(in_oklab,var(--primary)_34%,transparent)]",
  done: "bg-muted",
  fail: "bg-destructive/9 shadow-[inset_0_0_0_1px_color-mix(in_oklab,var(--destructive)_40%,transparent)]",
};

const STEP_DOT: Record<Mark, string> = {
  todo: "bg-accent text-muted-foreground",
  idle: "bg-accent text-muted-foreground",
  now: "bg-primary text-primary-foreground",
  busy: "text-primary-ink",
  done: "bg-success/24 text-success-ink",
  fail: "bg-destructive text-destructive-foreground",
};

const STEP_NAME: Record<Mark, string> = {
  todo: "text-muted-foreground",
  idle: "text-soft-foreground",
  now: "text-foreground",
  busy: "text-foreground",
  done: "text-soft-foreground",
  fail: "text-destructive-ink",
};

/**
 * Dry run → Apply → Verify, on top of every write sheet. Each step carries a number, a
 * check, a cross, or a spinner, and its state is also said in words to screen readers, so
 * colour is never the only signal. Verify is done only when Rust read every change back.
 */
export function WriteSteps({
  state,
  steps: names,
  label,
}: {
  state: StepsState;
  /** The three steps' names and hints when they are not a config write (`Move`, `to the Trash`). */
  steps?: readonly { name: string; hint: string }[];
  label?: string;
}) {
  const { t } = useT();
  const marks = MARKS[state];
  const steps = names ?? [
    { name: t("config.steps.dryRun"), hint: t("config.steps.dryRunHint") },
    { name: t("config.steps.apply"), hint: t("config.steps.applyHint") },
    { name: t("config.steps.verify"), hint: t("config.steps.verifyHint") },
  ];
  return (
    <ol aria-label={label ?? t("config.steps.label")} className="grid grid-cols-3 gap-1.5">
      {steps.map((s, i) => {
        const mark = marks[i] ?? "todo";
        return (
          <li
            key={s.name}
            aria-current={mark === "now" || mark === "busy" ? "step" : undefined}
            className={`flex min-w-0 flex-col gap-0.5 rounded-md px-2.5 py-2 transition-colors duration-[var(--dur)] ease-out-quick ${STEP_BOX[mark]}`}
          >
            <span className={`flex min-w-0 items-center gap-1.5 text-ui font-medium ${STEP_NAME[mark]}`}>
              <span
                aria-hidden
                className={`tnum inline-grid h-[18px] w-[18px] shrink-0 place-items-center rounded-full font-mono text-badge [&_svg]:h-2.5 [&_svg]:w-2.5 ${STEP_DOT[mark]}`}
              >
                {mark === "busy" ? <Spinner /> : mark === "done" ? <Icon.Check /> : mark === "fail" ? <Icon.Close /> : i + 1}
              </span>
              <span className="truncate">{s.name}</span>
              <span className="sr-only">{t(`config.steps.mark.${mark}`)}</span>
            </span>
            <span className="truncate text-fine text-muted-foreground" title={s.hint}>
              {s.hint}
            </span>
          </li>
        );
      })}
    </ol>
  );
}

/* --- the sheet ------------------------------------------------------------------------- */

function stepWord(kind: WriteStepRow["kind"]): string {
  return t(`config.write.step.${kind}`);
}

const STEP_TONE: Record<WriteStepRow["kind"], string> = {
  write: "text-soft-foreground",
  refuse: "text-primary-ink",
  skip: "text-muted-foreground",
};

function outcomeWord(outcome: WriteResultRow["outcome"]): string {
  return t(`config.write.outcome.${outcome}`);
}

const OUTCOME_TONE: Record<WriteResultRow["outcome"], string> = {
  done: "text-success-ink",
  failed: "text-destructive-ink",
  refused: "text-primary-ink",
  skipped: "text-muted-foreground",
};

/** Where a result leaves the steps: all verified, some failed, or nothing to change. */
function resultState(result: WriteResult): "done" | "partial" | "unchanged" {
  if (result.failed > 0) return "partial";
  return result.done > 0 ? "done" : "unchanged";
}

/**
 * The floating sheet for a change to what agents load: the dry run Rust made, Apply for
 * exactly that plan, and what happened, each read back. One change per sheet. Nothing here
 * decides anything: Rust made every row. While the plan applies the sheet is locked.
 */
export function WritePanel({
  flow,
  onApply,
  onClose,
}: {
  flow: WriteFlow;
  onApply: (preview: WritePreview, note: string) => void;
  onClose: () => void;
}) {
  const { t } = useT();
  const primary = useRef<HTMLButtonElement>(null);
  switch (flow.phase) {
    case "idle":
      return null;
    case "planning": {
      const label = flow.label ?? t("config.write.planning");
      return (
        <Dialog
          title={label}
          description={t("config.sheet.planning")}
          size="lg"
          onClose={onClose}
          footer={<Button onClick={onClose}>{t("config.write.cancel")}</Button>}
        >
          <WriteSteps state="planning" />
          <p className="shimmer text-meta text-soft-foreground" role="status">
            {label}
          </p>
        </Dialog>
      );
    }
    case "preview":
    case "applying": {
      const { preview, note } = flow;
      const applying = flow.phase === "applying";
      const nothing = preview.writes === 0;
      return (
        <Dialog
          title={preview.title}
          description={applying ? t("config.sheet.applying") : nothing ? t("config.sheet.nothing") : t("config.sheet.preview")}
          size="lg"
          onClose={onClose}
          locked={applying}
          note={note}
          {...(nothing ? {} : { initialFocus: primary })}
          footer={
            <>
              <Button onClick={onClose} disabled={applying}>
                {t("config.write.cancel")}
              </Button>
              <Button
                variant="primary"
                buttonRef={primary}
                icon={<Icon.Check />}
                disabled={nothing}
                busy={applying}
                onClick={() => onApply(preview, note)}
              >
                {applying
                  ? t("config.write.applying")
                  : nothing
                    ? t("config.write.nothing")
                    : (preview.extra?.apply ?? t("config.write.apply", { count: preview.writes }))}
              </Button>
            </>
          }
        >
          <WriteSteps state={applying ? "applying" : "preview"} />
          {preview.extra ? (
            <ExtraBody extra={preview.extra} step={preview.steps[0]} />
          ) : (
            <Rows
              label={t("config.sheet.planRows")}
              rows={preview.steps.map((s) => ({
                key: s.key,
                agent: s.agent,
                item: s.item,
                word: stepWord(s.kind),
                tone: STEP_TONE[s.kind],
                glyph: s.kind === "refuse" ? "refuse" : null,
                detail: s.detail,
                literal: s.kind === "write",
              }))}
            />
          )}
        </Dialog>
      );
    }
    case "done": {
      const { result, title } = flow;
      const state = resultState(result);
      const worked = state === "done";
      return (
        <Dialog
          title={title}
          description={t(`config.sheet.result.${state}`)}
          size="lg"
          onClose={onClose}
          initialFocus={primary}
          footer={
            <>
              {flow.next && worked && (
                <Button variant="secondary" title={flow.next.title} onClick={flow.next.run}>
                  {flow.next.label}
                </Button>
              )}
              <Button variant="primary" buttonRef={primary} onClick={onClose}>
                {t("config.write.ok")}
              </Button>
            </>
          }
        >
          <WriteSteps state={state} />
          <p
            className={`flex items-center gap-1.5 text-ui font-medium [text-wrap:pretty] ${
              result.failed > 0 ? "text-destructive-ink" : worked ? "text-success-ink" : "text-soft-foreground"
            }`}
            role="status"
          >
            {worked && <Icon.Check />}
            {result.summary}
          </p>
          <Rows
            label={t("config.sheet.resultRows")}
            rows={result.rows.map((r) => ({
              key: r.key,
              agent: r.agent,
              item: r.item,
              word: outcomeWord(r.outcome),
              tone: OUTCOME_TONE[r.outcome],
              glyph: r.outcome === "done" ? "done" : r.outcome === "failed" ? "failed" : r.outcome === "refused" ? "refuse" : null,
              detail: r.detail,
              literal: r.outcome === "done",
            }))}
          />
        </Dialog>
      );
    }
    case "failed": {
      const atPlan = flow.at !== "apply";
      return (
        <Dialog
          title={atPlan ? t("config.write.failed") : t("config.sheet.applyFailed")}
          description={atPlan ? t("config.sheet.failedPlan") : t("config.sheet.failedApply")}
          tone="destructive"
          size="lg"
          role="alertdialog"
          onClose={onClose}
          initialFocus={primary}
          footer={
            <Button variant="primary" buttonRef={primary} onClick={onClose}>
              {t("config.write.ok")}
            </Button>
          }
        >
          <WriteSteps state={atPlan ? "failed-plan" : "failed-apply"} />
          <Notice tone="destructive">{flow.message}</Notice>
        </Dialog>
      );
    }
  }
}

interface RowView {
  key: string;
  agent: string;
  item: string;
  word: string;
  tone: string;
  /** A mark beside the word, so the outcome is never told by colour alone. */
  glyph: "done" | "failed" | "refuse" | null;
  detail: string;
  /** A command or path: shown in mono. Otherwise prose. */
  literal: boolean;
}

function Glyph({ kind }: { kind: NonNullable<RowView["glyph"]> }) {
  if (kind === "done") return <Icon.Check />;
  if (kind === "failed") return <Icon.Close />;
  return (
    <svg aria-hidden width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round">
      <circle cx="8" cy="8" r="6" />
      <path d="M4 12 12 4" />
    </svg>
  );
}

/** Plan or result rows: who and what on the left, Rust's detail under them, the word on the right. */
function Rows({ rows, label }: { rows: RowView[]; label: string }) {
  return (
    <ul aria-label={label} className="flex flex-col rounded-md bg-muted">
      {rows.map((r, i) => (
        <li key={r.key} className={`grid grid-cols-[minmax(0,1fr)_auto] items-baseline gap-x-3 gap-y-0.5 px-2.5 py-2 ${i > 0 ? "border-t border-border" : ""}`}>
          <div className="min-w-0 truncate text-ui font-medium text-foreground">
            {r.agent}
            <span className="font-regular text-muted-foreground"> · {r.item}</span>
          </div>
          <span className={`inline-flex items-center gap-1 justify-self-end text-fine font-medium [&_svg]:h-3 [&_svg]:w-3 ${r.tone}`}>
            {r.glyph && <Glyph kind={r.glyph} />}
            {r.word}
          </span>
          <Detail literal={r.literal}>{r.detail}</Detail>
        </li>
      ))}
    </ul>
  );
}

function Detail({ literal, children }: { literal: boolean; children: string }) {
  return (
    <div
      className={`col-span-2 min-w-0 text-fine ${literal ? "truncate font-mono text-soft-foreground" : "text-muted-foreground [text-wrap:pretty]"}`}
      title={literal ? children : undefined}
    >
      {children}
    </div>
  );
}
