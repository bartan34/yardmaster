import { useEffect, useRef, useState } from "react";
import { t as tr, useT } from "../i18n";
import {
  spotlightAddFolder,
  spotlightApply,
  spotlightApplyOff,
  spotlightPlan,
  spotlightPlanOff,
  spotlightPreviewFolder,
} from "../lib/ipc";
import type {
  SpotlightApplyReport,
  SpotlightChange,
  SpotlightFolderPreview,
  SpotlightPlan,
  SpotlightReport,
  SpotlightStep,
} from "../types";
import { Icon } from "./icons";
import { fmtCount, forbiddenText, stepErrorText } from "./SpotlightParts";
import { SpotlightSheet } from "./SpotlightSheet";
import { Button } from "./ui";

/** Plan -> working -> result, shared by Review (apply) and Turn off. */
type Phase =
  | { kind: "loading" }
  | { kind: "ready"; plan: SpotlightPlan }
  | { kind: "working"; plan: SpotlightPlan }
  | { kind: "done"; plan: SpotlightPlan; report: SpotlightApplyReport }
  | { kind: "failed"; message: string };

function changeWord(change: SpotlightChange): string {
  return change === "exclude" ? tr("spotlight.apply.exclude") : tr("spotlight.apply.include");
}

/** One line per step: the change and the label, then what the step did or will do. */
function StepList({ steps, report, showBefore }: { steps: SpotlightStep[]; report?: SpotlightApplyReport; showBefore: boolean }) {
  const { t } = useT();
  return (
    <ul className="flex flex-col gap-px">
      {steps.map((step) => {
        const result = report?.results.find((r) => r.path === step.path);
        return (
          <li key={step.path} className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3 rounded-row px-1.5 py-1" title={step.path}>
            <div className="flex min-w-0 items-center gap-2">
              <span aria-hidden className={`shrink-0 ${result ? (result.ok ? "text-live" : "text-danger") : "text-ink-3"}`}>
                {result ? result.ok ? <Icon.Check /> : <Icon.Close /> : step.change === "exclude" ? <Icon.Eye off /> : <Icon.Refresh />}
              </span>
              <div className="min-w-0">
                <div className="truncate text-ui text-ink">{step.label}</div>
                <div className={`truncate text-fine ${result && !result.ok ? "text-danger" : "text-ink-3"}`}>
                  {result?.error ? stepErrorText(result.error) : changeWord(step.change)}
                </div>
              </div>
            </div>
            <span className="tnum text-right font-mono text-fine text-ink-2">
              {result
                ? result.ok && result.indexed_after !== null
                  ? t("spotlight.apply.after", { count: fmtCount(result.indexed_after) })
                  : null
                : showBefore && step.indexed_before !== null
                  ? t("spotlight.apply.before", { count: fmtCount(step.indexed_before) })
                  : null}
            </span>
          </li>
        );
      })}
    </ul>
  );
}

/**
 * Both plan sheets: read the plan (a dry run), list it, run it on the one button, then
 * show what each step did with the count Spotlight reports afterwards.
 */
function PlanSheet({
  title,
  body,
  emptyText,
  confirmLabel,
  workingLabel,
  loadPlan,
  run,
  showBefore,
  runEmpty = false,
  doneNote,
  onClose,
  onDone,
}: {
  title: string;
  body: string;
  emptyText: string;
  confirmLabel: string;
  workingLabel: string;
  loadPlan: () => Promise<SpotlightPlan>;
  run: (plan: SpotlightPlan) => Promise<SpotlightApplyReport>;
  showBefore: boolean;
  /** Offer the confirm button even when the plan has no steps (turning off still turns off). */
  runEmpty?: boolean;
  doneNote: (report: SpotlightApplyReport) => string | null;
  onClose: () => void;
  onDone: () => void;
}) {
  const { t } = useT();
  const [phase, setPhase] = useState<Phase>({ kind: "loading" });
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    loadPlan()
      .then((plan) => mounted.current && setPhase({ kind: "ready", plan }))
      .catch((e: unknown) => mounted.current && setPhase({ kind: "failed", message: String(e) }));
    return () => {
      mounted.current = false;
    };
    // The plan is read once per opening.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const confirm = (plan: SpotlightPlan) => {
    setPhase({ kind: "working", plan });
    run(plan)
      .then((report) => mounted.current && setPhase({ kind: "done", plan, report }))
      .catch((e: unknown) => mounted.current && setPhase({ kind: "failed", message: String(e) }));
  };
  const close = () => {
    if (phase.kind === "done") onDone();
    onClose();
  };

  const working = phase.kind === "working";
  let content: React.ReactNode;
  let actions: React.ReactNode;
  if (phase.kind === "loading") {
    content = <p className="text-ink-3">{t("spotlight.apply.checking")}</p>;
    actions = <Button onClick={onClose}>{t("common.cancel")}</Button>;
  } else if (phase.kind === "failed") {
    content = <p className="text-danger [text-wrap:pretty]">{t("spotlight.error.action", { message: phase.message })}</p>;
    actions = <Button onClick={onClose}>{t("common.close")}</Button>;
  } else if (phase.kind === "done") {
    const note = doneNote(phase.report);
    content = (
      <>
        <StepList steps={phase.plan.steps} report={phase.report} showBefore={false} />
        {phase.report.forgotten.length > 0 && (
          <p className="text-fine text-ink-3">{t("spotlight.apply.forgotten", { count: phase.report.forgotten.length })}</p>
        )}
        {note && <p className="text-fine text-ink-3 [text-wrap:pretty]">{note}</p>}
      </>
    );
    actions = (
      <Button variant="accent" onClick={close} autoFocus>
        {t("common.done")}
      </Button>
    );
  } else {
    const { plan } = phase;
    content =
      plan.steps.length === 0 ? (
        <p className="text-ink-3">{emptyText}</p>
      ) : (
        <>
          <p className="[text-wrap:pretty]">{body}</p>
          <StepList steps={plan.steps} showBefore={showBefore} />
        </>
      );
    actions = working ? (
      <span className="text-ink-2">{workingLabel}</span>
    ) : (
      <>
        <Button onClick={onClose}>{t("common.cancel")}</Button>
        {(plan.steps.length > 0 || runEmpty) && (
          <Button variant="accent" onClick={() => confirm(plan)} autoFocus>
            {confirmLabel}
          </Button>
        )}
      </>
    );
  }
  return (
    <SpotlightSheet title={title} onClose={onClose} locked={working} actions={actions}>
      {content}
    </SpotlightSheet>
  );
}

/** Review pending changes, then apply exactly those paths. */
export function ApplySheet({ onClose, onDone }: { onClose: () => void; onDone: () => void }) {
  const { t } = useT();
  return (
    <PlanSheet
      title={t("spotlight.apply.title")}
      body={t("spotlight.apply.body")}
      emptyText={t("spotlight.apply.empty")}
      confirmLabel={t("spotlight.apply.confirm")}
      workingLabel={t("spotlight.apply.working")}
      loadPlan={spotlightPlan}
      run={(plan) =>
        spotlightApply(
          plan.steps.map((s) => s.path),
        )
      }
      showBefore
      doneNote={(report) => (report.results.some((r) => r.ok) ? t("spotlight.apply.note") : null)}
      onClose={onClose}
      onDone={onDone}
    />
  );
}

/** Turn off: lists only the entries Yardmaster added, then removes them. */
export function TurnOffSheet({ onClose, onDone }: { onClose: () => void; onDone: () => void }) {
  const { t } = useT();
  return (
    <PlanSheet
      title={t("spotlight.off.title")}
      body={t("spotlight.off.body")}
      emptyText={t("spotlight.off.empty")}
      confirmLabel={t("spotlight.off.confirm")}
      workingLabel={t("spotlight.off.working")}
      loadPlan={spotlightPlanOff}
      run={() => spotlightApplyOff()}
      showBefore={false}
      runEmpty
      doneNote={() => t("spotlight.off.done")}
      onClose={onClose}
      onDone={onDone}
    />
  );
}

/** Turn on: one sentence, then the page starts listing; nothing is applied. */
export function TurnOnSheet({ onClose, onConfirm }: { onClose: () => void; onConfirm: () => Promise<void> }) {
  const { t } = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const go = () => {
    setBusy(true);
    onConfirm()
      .then(onClose)
      .catch((e: unknown) => {
        setError(String(e));
        setBusy(false);
      });
  };
  return (
    <SpotlightSheet
      title={t("spotlight.on.title")}
      onClose={onClose}
      locked={busy}
      actions={
        <>
          <Button onClick={onClose} disabled={busy}>
            {t("common.cancel")}
          </Button>
          <Button variant="accent" onClick={go} disabled={busy} autoFocus>
            {t("spotlight.on.confirm")}
          </Button>
        </>
      }
    >
      <p className="[text-wrap:pretty]">{t("spotlight.on.body")}</p>
      {error && <p className="text-danger">{t("spotlight.error.action", { message: error })}</p>}
    </SpotlightSheet>
  );
}

/** What the live preview says about the typed path, in words, and whether it can be added. */
function previewLine(p: SpotlightFolderPreview): { text: string; ok: boolean } {
  if (p.refused) return { text: forbiddenText(p.refused), ok: false };
  if (p.covered_by) return { text: tr("spotlight.add.covered", { path: p.covered_by }), ok: false };
  if (p.listed) return { text: tr("spotlight.add.listed"), ok: false };
  return { text: p.indexed === null ? tr("spotlight.add.uncounted") : tr("spotlight.add.indexed", { count: p.indexed, items: fmtCount(p.indexed) }), ok: true };
}

/** Add a folder by path: the preview runs 300 ms after the last keystroke. */
export function AddFolderSheet({ onClose, onAdded }: { onClose: () => void; onAdded: (report: SpotlightReport) => void }) {
  const { t } = useT();
  const [input, setInput] = useState("");
  const [preview, setPreview] = useState<SpotlightFolderPreview | null>(null);
  const [checking, setChecking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const seq = useRef(0);

  useEffect(() => {
    const text = input.trim();
    const mine = ++seq.current;
    setPreview(null);
    setError(null);
    if (text === "") {
      setChecking(false);
      return;
    }
    setChecking(true);
    const timer = window.setTimeout(() => {
      spotlightPreviewFolder(text)
        .then((p) => {
          if (seq.current === mine) setPreview(p);
        })
        .catch((e: unknown) => {
          if (seq.current === mine) setError(String(e));
        })
        .finally(() => {
          if (seq.current === mine) setChecking(false);
        });
    }, 300);
    return () => window.clearTimeout(timer);
  }, [input]);

  const line = preview ? previewLine(preview) : null;
  const canAdd = !busy && !checking && line?.ok === true;
  const add = () => {
    if (!canAdd) return;
    setBusy(true);
    spotlightAddFolder(input.trim())
      .then((result) => {
        if (result.refused) {
          setError(forbiddenText(result.refused));
          setBusy(false);
          return;
        }
        onAdded(result.report);
        onClose();
      })
      .catch((e: unknown) => {
        setError(t("spotlight.error.action", { message: String(e) }));
        setBusy(false);
      });
  };

  return (
    <SpotlightSheet
      title={t("spotlight.add.title")}
      onClose={onClose}
      locked={busy}
      actions={
        <>
          <Button onClick={onClose} disabled={busy}>
            {t("common.cancel")}
          </Button>
          <Button variant="accent" icon={<Icon.Folder />} onClick={add} disabled={!canAdd}>
            {t("spotlight.add.confirm")}
          </Button>
        </>
      }
    >
      <p className="[text-wrap:pretty]">{t("spotlight.add.body")}</p>
      <label className="flex flex-col gap-1">
        <span className="text-fine text-ink-3">{t("spotlight.add.label")}</span>
        <input
          autoFocus
          value={input}
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          placeholder={t("spotlight.add.placeholder")}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              add();
            }
          }}
          className="h-7 rounded-control bg-field px-2 font-mono text-body text-ink outline-none placeholder:text-ink-3 focus-visible:outline-2 focus-visible:outline-accent"
        />
      </label>
      <p className={`min-h-4 text-fine ${line && !line.ok ? "text-danger" : "text-ink-3"}`} aria-live="polite">
        {error ?? (checking ? t("spotlight.add.checking") : (line?.text ?? ""))}
      </p>
    </SpotlightSheet>
  );
}
