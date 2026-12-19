import { useEffect, useRef, useState, type ReactNode } from "react";
import { t as tr, useT } from "../i18n";
import {
  onWindowDragDrop,
  spotlightAddFolder,
  spotlightPickFolder,
  spotlightPlan,
  spotlightPlanOff,
  spotlightPreviewFolder,
} from "../lib/ipc";
import type { SpotlightApplyReport, SpotlightFolderPreview, SpotlightPlan, SpotlightReport, SpotlightStep } from "../types";
import { Icon } from "./icons";
import { baseName, fmtCount, forbiddenText, stepErrorText, tildePath } from "./SpotlightParts";
import { SpotlightSheet } from "./SpotlightSheet";
import { Button } from "./ui";

/** Plan -> working -> result, shared by Review (apply) and Turn off. */
type Phase =
  | { kind: "loading" }
  | { kind: "ready"; plan: SpotlightPlan }
  | { kind: "working"; plan: SpotlightPlan }
  | { kind: "done"; plan: SpotlightPlan; report: SpotlightApplyReport }
  | { kind: "failed"; message: string };

type StepState = "idle" | "now" | "ok";

/** One box of the stepper: a number (or a spinner, or a tick), a name, one line. */
function Step({ n, state, title, detail }: { n: number; state: StepState; title: string; detail: string }) {
  return (
    <div className={`rounded-md px-2.5 pt-2 pb-[9px] ${state === "now" ? "bg-primary/8" : "bg-muted"}`}>
      <b className="flex items-center gap-[5px] text-ui font-semibold text-foreground">
        {state === "ok" ? (
          <span className="inline-flex text-success-ink">
            <Icon.Check />
          </span>
        ) : state === "now" ? (
          <span className="spin inline-flex text-primary-ink">
            <Icon.Refresh />
          </span>
        ) : (
          <span className="w-4 text-center font-mono text-muted-foreground">{n}</span>
        )}
        {title}
      </b>
      <p className="mt-0.5 text-fine leading-[1.35] text-muted-foreground">{detail}</p>
    </div>
  );
}

/** Keep out, index again, check: what the apply does, in three boxes. */
function Stepper({ steps, phase }: { steps: SpotlightStep[]; phase: Phase["kind"] }) {
  const { t } = useT();
  const out = steps.filter((s) => s.change === "exclude").length;
  const back = steps.length - out;
  const state = (has: boolean): StepState => (phase === "done" ? "ok" : phase === "working" && has ? "now" : "idle");
  const count = (n: number) => (n > 0 ? t("spotlight.apply.step.count", { count: n }) : t("spotlight.apply.step.none"));
  return (
    <div className="mt-1 mb-3 grid grid-cols-3 gap-1.5">
      <Step n={1} state={state(out > 0)} title={t("spotlight.apply.step.out")} detail={count(out)} />
      <Step n={2} state={state(back > 0)} title={t("spotlight.apply.step.back")} detail={count(back)} />
      <Step n={3} state={phase === "done" ? "ok" : "idle"} title={t("spotlight.apply.step.check")} detail={t("spotlight.apply.step.checkDetail")} />
    </div>
  );
}

/** One change: name and path, the count before → after, a tick when done. */
function ChangeRows({ steps, report }: { steps: SpotlightStep[]; report?: SpotlightApplyReport | undefined }) {
  const { t } = useT();
  return (
    <ul>
      {steps.map((step) => {
        const result = report?.results.find((r) => r.path === step.path);
        const out = step.change === "exclude";
        const after = result?.indexed_after ?? null;
        let figure: string;
        if (out) figure = `${step.indexed_before === null ? "—" : fmtCount(step.indexed_before)} → ${after === null ? "0" : fmtCount(after)}`;
        else figure = after === null ? "0 → …" : `0 → ${fmtCount(after)}`;
        return (
          <li key={step.path} className="grid grid-cols-[minmax(0,1fr)_120px_16px] items-center gap-2.5 border-b border-border py-[5px] text-meta">
            <span className="min-w-0">
              <span className="block truncate text-foreground">
                {step.label}
                {!out && <span className="text-muted-foreground"> · {t("spotlight.apply.indexAgain")}</span>}
              </span>
              <span className={`block truncate text-fine ${result?.error ? "text-destructive-ink" : "text-muted-foreground"}`} title={step.path}>
                {result?.error ? stepErrorText(result.error) : tildePath(step.path)}
              </span>
            </span>
            <span className="tnum text-right font-mono text-fine text-soft-foreground">{figure}</span>
            <span className={`inline-flex ${result?.ok ? "text-success-ink" : "text-destructive-ink"}`}>
              {result ? result.ok ? <Icon.Check /> : <Icon.Close /> : null}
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
  subtitle,
  emptyText,
  confirmLabel,
  confirmTone,
  workingLabel,
  loadPlan,
  run,
  onConfirmPlan,
  runEmpty = false,
  onConfirmEmpty,
  doneLine,
  onClose,
  onDone,
}: {
  title: (plan: SpotlightPlan | null) => string;
  subtitle: string;
  emptyText: string;
  confirmLabel: (plan: SpotlightPlan) => string;
  confirmTone: "soft" | "secondary";
  workingLabel: string;
  loadPlan: () => Promise<SpotlightPlan>;
  run: (plan: SpotlightPlan) => Promise<SpotlightApplyReport>;
  /** When set, the confirm hands the plan over and closes at once; the caller runs it in the background. */
  onConfirmPlan?: (plan: SpotlightPlan) => void;
  /** Offer the confirm button even when the plan has no steps (turning off still turns off). */
  runEmpty?: boolean;
  /** With no steps the confirm hands over here and closes at once; the caller runs it in the background. */
  onConfirmEmpty?: () => void;
  doneLine: (report: SpotlightApplyReport) => string;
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
    if (plan.steps.length === 0 && onConfirmEmpty) {
      onConfirmEmpty();
      onClose();
      return;
    }
    if (onConfirmPlan) {
      onConfirmPlan(plan);
      onClose();
      return;
    }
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
  const plan = phase.kind === "ready" || phase.kind === "working" || phase.kind === "done" ? phase.plan : null;
  const report = phase.kind === "done" ? phase.report : undefined;
  const cancel = (
    <Button onClick={onClose} disabled={working}>
      {t("common.cancel")}
    </Button>
  );
  const go = (p: SpotlightPlan) => (
    <Button variant={confirmTone} onClick={() => confirm(p)} disabled={working} autoFocus>
      {working ? workingLabel : confirmLabel(p)}
    </Button>
  );

  let body: ReactNode = null;
  let footer: ReactNode = null;
  if (phase.kind === "loading") {
    body = <p className="py-2 text-meta text-muted-foreground">{t("spotlight.apply.checking")}</p>;
    footer = (
      <>
        <span className="grow" />
        {cancel}
      </>
    );
  } else if (phase.kind === "failed") {
    body = <p className="py-2 text-meta text-destructive-ink [text-wrap:pretty]">{t("spotlight.error.action", { message: phase.message })}</p>;
    footer = (
      <>
        <span className="grow" />
        <Button onClick={onClose}>{t("common.close")}</Button>
      </>
    );
  } else if (plan && report) {
    body = (
      <>
        {plan.steps.length > 0 && <Stepper steps={plan.steps} phase="done" />}
        <ChangeRows steps={plan.steps} report={report} />
        {report.forgotten.length > 0 && (
          <p className="pt-2.5 text-fine text-muted-foreground">{t("spotlight.apply.forgotten", { count: report.forgotten.length })}</p>
        )}
        <p className="pt-2.5 pb-1 text-fine text-muted-foreground [text-wrap:pretty]">{t("spotlight.apply.catchUp")}</p>
      </>
    );
    footer = (
      <>
        <span className="inline-flex text-success-ink">
          <Icon.Check />
        </span>
        <span className="grow text-meta text-foreground">{doneLine(report)}</span>
        <Button variant="soft" onClick={close} autoFocus>
          {t("common.done")}
        </Button>
      </>
    );
  } else if (plan && plan.steps.length === 0) {
    body = <p className="py-2 text-meta text-muted-foreground [text-wrap:pretty]">{emptyText}</p>;
    footer = (
      <>
        <span className="grow" />
        {cancel}
        {runEmpty && go(plan)}
      </>
    );
  } else if (plan) {
    body = (
      <>
        <Stepper steps={plan.steps} phase={phase.kind} />
        <ChangeRows steps={plan.steps} />
        <div className="pb-1" />
      </>
    );
    footer = (
      <>
        <span className="grow text-fine text-muted-foreground">{t("spotlight.apply.noPassword")}</span>
        {cancel}
        {go(plan)}
      </>
    );
  }
  return (
    <SpotlightSheet title={title(plan)} subtitle={report ? undefined : subtitle} onClose={close} locked={working} footer={footer}>
      {body}
    </SpotlightSheet>
  );
}

const okCount = (report: SpotlightApplyReport) => report.results.filter((r) => r.ok).length;

/**
 * Review pending changes, then hand exactly those paths to the page, which applies them
 * in the background (the sheet closes at once).
 */
export function ApplySheet({ onClose, onApply }: { onClose: () => void; onApply: (paths: string[]) => void }) {
  const { t } = useT();
  return (
    <PlanSheet
      title={(plan) => (plan ? t("spotlight.apply.title", { count: plan.steps.length }) : t("spotlight.apply.titlePlain"))}
      subtitle={t("spotlight.apply.sub")}
      emptyText={t("spotlight.apply.empty")}
      confirmLabel={(plan) => t("spotlight.apply.title", { count: plan.steps.length })}
      confirmTone="soft"
      workingLabel={t("spotlight.apply.working")}
      loadPlan={spotlightPlan}
      run={() => Promise.reject(new Error("applied in the background"))}
      onConfirmPlan={(plan) => onApply(plan.steps.map((s) => s.path))}
      doneLine={(report) => t("spotlight.apply.done", { ok: okCount(report), total: report.results.length })}
      onClose={onClose}
      onDone={() => undefined}
    />
  );
}

/**
 * Turn off: lists only the entries Yardmaster added, then hands their count to the page,
 * which turns off in the background (the sheet closes at once).
 */
export function TurnOffSheet({ onClose, onTurnOff }: { onClose: () => void; onTurnOff: (count: number) => void }) {
  const { t } = useT();
  return (
    <PlanSheet
      title={(plan) => (plan && plan.steps.length > 0 ? t("spotlight.off.title", { count: plan.steps.length }) : t("spotlight.off.titlePlain"))}
      subtitle={t("spotlight.off.sub")}
      emptyText={t("spotlight.off.empty")}
      confirmLabel={() => t("spotlight.off.confirm")}
      confirmTone="secondary"
      workingLabel={t("spotlight.off.working")}
      loadPlan={spotlightPlanOff}
      run={() => Promise.reject(new Error("turned off in the background"))}
      runEmpty
      onConfirmEmpty={() => onTurnOff(0)}
      onConfirmPlan={(plan) => onTurnOff(plan.steps.length)}
      doneLine={() => t("spotlight.off.done")}
      onClose={onClose}
      onDone={() => undefined}
    />
  );
}

/** Whether the preview can be added, and the line that says so. */
function previewVerdict(p: SpotlightFolderPreview): { ok: boolean; text: string } {
  if (p.refused) return { ok: false, text: forbiddenText(p.refused) };
  if (p.covered_by) return { ok: false, text: tr("spotlight.add.covered", { path: p.covered_by }) };
  if (p.listed) return { ok: false, text: tr("spotlight.add.listed") };
  return {
    ok: true,
    text: p.indexed === null ? tr("spotlight.add.uncounted") : tr("spotlight.add.indexed", { count: p.indexed, items: fmtCount(p.indexed) }),
  };
}

/**
 * Add a folder: drop it on the window, choose it in Finder, or type it. The preview runs
 * 300 ms after the last change; a refusal says why, and nothing is added until the button.
 */
export function AddFolderSheet({ onClose, onAdded }: { onClose: () => void; onAdded: (report: SpotlightReport) => void }) {
  const { t } = useT();
  const [input, setInput] = useState("");
  const [preview, setPreview] = useState<SpotlightFolderPreview | null>(null);
  const [checking, setChecking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [over, setOver] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const seq = useRef(0);

  useEffect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    void onWindowDragDrop((e) => {
      setOver(e.kind === "over");
      const first = e.paths[0];
      if (e.kind === "drop" && first) setInput(first);
    })
      .then((un) => {
        if (gone) un();
        else off = un;
      })
      .catch(() => undefined);
    return () => {
      gone = true;
      off?.();
    };
  }, []);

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

  const choose = () => {
    spotlightPickFolder(t("spotlight.add.pickTitle"))
      .then((path) => {
        if (path) setInput(path);
      })
      .catch((e: unknown) => setError(String(e)));
  };

  const verdict = preview ? previewVerdict(preview) : null;
  const canAdd = !busy && !checking && verdict?.ok === true;
  const name = preview ? baseName(preview.path) : "";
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
      subtitle={t("spotlight.add.sub")}
      onClose={onClose}
      locked={busy}
      footer={
        <>
          <span className="grow" />
          <Button onClick={onClose} disabled={busy}>
            {t("common.cancel")}
          </Button>
          <Button variant="soft" onClick={add} disabled={!canAdd}>
            {canAdd && name ? t("spotlight.add.confirm", { name }) : t("spotlight.add.confirmPlain")}
          </Button>
        </>
      }
    >
      <div
        className={`flex items-center gap-3.5 rounded-md p-[18px] transition-colors duration-150 ease-out-quick ${
          over ? "bg-primary/18" : "bg-primary/7"
        }`}
      >
        <span className="grid h-10 w-10 shrink-0 place-items-center rounded-md bg-muted text-soft-foreground">
          <Icon.Folder />
        </span>
        <span className="min-w-0 grow">
          <span className="block text-title font-semibold text-foreground">{t("spotlight.add.drop")}</span>
        </span>
        <Button variant="secondary" onClick={choose} disabled={busy}>
          {t("spotlight.add.choose")}
        </Button>
      </div>

      <input
        value={input}
        spellCheck={false}
        autoCapitalize="off"
        autoCorrect="off"
        aria-label={t("spotlight.add.label")}
        placeholder={t("spotlight.add.placeholder")}
        onChange={(e) => setInput(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            add();
          }
        }}
        className="mt-2.5 h-7 w-full rounded-sm bg-muted px-2 font-mono text-meta text-foreground outline-none placeholder:font-sans placeholder:text-muted-foreground focus-visible:outline-2 focus-visible:outline-primary"
      />

      <div aria-live="polite">
        {error ? (
          <Refusal title={null} text={error} />
        ) : checking ? (
          <p className="px-0.5 pt-2.5 text-meta text-muted-foreground">{t("spotlight.add.checking")}</p>
        ) : verdict && preview ? (
          verdict.ok ? (
            <div className="rise mt-2.5 flex items-center gap-2.5 rounded-md bg-muted px-3 py-2.5 text-meta">
              <span className="inline-flex text-success-ink">
                <Icon.Check />
              </span>
              <span className="min-w-0 grow">
                <span className="block truncate font-medium text-foreground">{name}</span>
                <span className="block truncate text-fine text-muted-foreground">{preview.path}</span>
              </span>
              <span className="tnum shrink-0 font-mono text-fine text-soft-foreground">{verdict.text}</span>
            </div>
          ) : (
            <Refusal title={t("spotlight.add.refused", { path: preview.path })} text={verdict.text} />
          )
        ) : null}
      </div>

      <p className="pt-2.5 pb-1 text-fine text-muted-foreground [text-wrap:pretty]">{t("spotlight.add.never")}</p>
    </SpotlightSheet>
  );
}

/** A refused folder: a stop sign, the folder in bold, and why. */
function Refusal({ title, text }: { title: string | null; text: string }) {
  return (
    <div className="rise mt-2.5 flex items-start gap-2.5 rounded-md bg-destructive/8 px-3 py-2.5 text-meta leading-[1.45] text-foreground">
      <span className="mt-px inline-flex text-destructive-ink">
        <Icon.Stop />
      </span>
      <span className="min-w-0 grow [text-wrap:pretty]">
        {title && <b className="font-medium">{title} </b>}
        {text}
      </span>
    </div>
  );
}
