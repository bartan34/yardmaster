import type { ReactNode } from "react";
import { useT, t } from "../i18n";
import { Icon } from "./icons";
import { ExtraBody } from "./WriteExtras";
import { Button } from "./ui";
import type { WritePreview, WriteResult, WriteResultRow, WriteStepRow } from "../types";

/**
 * Where a config change is: asking Rust for a dry run, showing it, applying exactly that
 * plan, or showing what happened. `note` is the one line of reassurance under a preview.
 */
export type WriteFlow =
  | { phase: "idle" }
  | { phase: "planning"; label?: string }
  | { phase: "preview"; preview: WritePreview; note: string }
  | { phase: "applying"; preview: WritePreview; note: string }
  | { phase: "done"; title: string; result: WriteResult; next?: FollowUp }
  | { phase: "failed"; message: string };

/** What to offer once a change is done, such as sharing a skill that was just installed. */
export interface FollowUp {
  label: string;
  title: string;
  run: () => void;
}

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

/** The preview, confirm and result panel for a change to what agents load. Nothing here decides anything: Rust made every row. */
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
  switch (flow.phase) {
    case "idle":
      return null;
    case "planning": {
      const label = flow.label ?? t("config.write.planning");
      return (
        <Frame label={label}>
          <p className="shimmer px-0.5 text-soft-foreground" role="status">
            {label}
          </p>
        </Frame>
      );
    }
    case "preview":
    case "applying": {
      const { preview, note } = flow;
      const applying = flow.phase === "applying";
      const nothing = preview.writes === 0;
      return (
        <Frame label={preview.title}>
          <p className="px-0.5 text-ui font-medium text-foreground">{preview.title}</p>
          {preview.extra ? (
            <ExtraBody extra={preview.extra} step={preview.steps[0]} />
          ) : (
            <Rows
              rows={preview.steps.map((s) => ({
                key: s.key,
                agent: s.agent,
                item: s.item,
                word: stepWord(s.kind),
                tone: STEP_TONE[s.kind],
                detail: s.detail,
                literal: s.kind === "write",
              }))}
            />
          )}
          <div className="mt-2 flex items-center justify-end gap-1.5">
            <span className="mr-auto truncate px-0.5 text-fine text-muted-foreground" title={note}>
              {note}
            </span>
            {applying ? (
              <span className="shimmer text-soft-foreground" role="status">
                {t("config.write.applying")}
              </span>
            ) : (
              <>
                <Button onClick={onClose}>{t("config.write.cancel")}</Button>
                <Button
                  variant="soft"
                  icon={<Icon.Check />}
                  disabled={nothing}
                  onClick={() => onApply(preview, note)}
                  autoFocus={!nothing}
                >
                  {nothing
                    ? t("config.write.nothing")
                    : (preview.extra?.apply ?? t("config.write.apply", { count: preview.writes }))}
                </Button>
              </>
            )}
          </div>
        </Frame>
      );
    }
    case "done": {
      const { result, title } = flow;
      const tone = result.failed > 0 ? "text-destructive-ink" : result.done > 0 ? "text-success-ink" : "text-soft-foreground";
      return (
        <Frame label={title}>
          <p className={`inline-flex items-center gap-1 px-0.5 text-ui font-medium ${tone}`} role="status">
            {result.failed === 0 && result.done > 0 && <Icon.Check />}
            {t("config.write.result", { title, summary: result.summary })}
          </p>
          <Rows
            rows={result.rows.map((r) => ({
              key: r.key,
              agent: r.agent,
              item: r.item,
              word: outcomeWord(r.outcome),
              tone: OUTCOME_TONE[r.outcome],
              detail: r.detail,
              literal: r.outcome === "done",
            }))}
          />
          <div className="mt-2 flex items-center justify-end gap-1.5">
            {flow.next && result.failed === 0 && result.done > 0 && (
              <Button variant="secondary" title={flow.next.title} onClick={flow.next.run}>
                {flow.next.label}
              </Button>
            )}
            <Button onClick={onClose} autoFocus>
              {t("config.write.ok")}
            </Button>
          </div>
        </Frame>
      );
    }
    case "failed":
      return (
        <Frame label={t("config.write.failed")}>
          <div className="flex items-center gap-1.5">
            <span className="mr-auto px-0.5 text-destructive-ink [text-wrap:pretty]" role="alert">
              {flow.message}
            </span>
            <Button onClick={onClose} autoFocus>
              {t("config.write.ok")}
            </Button>
          </div>
        </Frame>
      );
  }
}

/** The wash card every flow panel (and the rule editor) sits in; scrolls when a preview is tall. */
export function Frame({ label, children }: { label: string; children: ReactNode }) {
  return (
    <section aria-label={label} className="rise scroll mx-4 mb-2 max-h-[70vh] overflow-y-auto rounded-sm bg-muted px-2 py-2 text-meta">
      {children}
    </section>
  );
}

interface RowView {
  key: string;
  agent: string;
  item: string;
  word: string;
  tone: string;
  detail: string;
  /** A command or path: shown in mono. Otherwise prose. */
  literal: boolean;
}

function Rows({ rows }: { rows: RowView[] }) {
  return (
    <ul className="scroll mt-1.5 flex max-h-[30vh] flex-col gap-px overflow-y-auto">
      {rows.map((r) => (
        <li key={r.key} className="grid grid-cols-[minmax(0,1fr)_auto] items-baseline gap-x-3 rounded-md px-1.5 py-1">
          <div className="min-w-0">
            <div className="truncate text-ui text-foreground">
              {r.agent}
              <span className="text-muted-foreground"> · {r.item}</span>
            </div>
            <div className={`truncate text-fine text-muted-foreground ${r.literal ? "font-mono" : ""}`} title={r.detail}>
              {r.detail}
            </div>
          </div>
          <span className={`text-right text-fine ${r.tone}`}>{r.word}</span>
        </li>
      ))}
    </ul>
  );
}
