import { useState, type ReactNode } from "react";
import { t, useT } from "../../i18n";
import type { KillReport, RefuseReason, StopSummary } from "../../types";
import { Icon } from "../icons";
import { Button } from "../ui";

/**
 * What a stop came back with, in the words the user reads: `success` (stopped, forced,
 * already gone), `warning` (still running, refused), or `danger` (denied, failed).
 * `canForce` offers Force stop; only Rust decides it (a SIGTERM that did not take).
 */
export interface StopResult {
  tone: "success" | "warning" | "danger";
  message: string;
  canForce: boolean;
}

type Flow<R> =
  | { phase: "idle" }
  | { phase: "confirm" }
  | { phase: "working"; force: boolean }
  | { phase: "done"; result: StopResult; raw: R }
  | { phase: "failed"; message: string };

const TONE_INK: Record<StopResult["tone"], string> = {
  success: "text-success-ink",
  warning: "text-primary-ink",
  danger: "text-destructive-ink",
};

/**
 * Confirm → run → result, graceful first. Force is offered only when `read` says the
 * graceful attempt left something running, and runs only on that second, explicit
 * click. Refused and denied outcomes show their reason. Every stop of a port, an agent
 * session, or a leftover goes through this one flow, so the inspector, the rows that
 * open in place, and Stop all behave the same.
 *
 * `block` (the inspector's action footer): a full-width button, and the confirmation
 * stacks its sentence above the buttons. Otherwise the controls sit on one line.
 */
export function StopFlow<R>({
  label,
  confirm,
  run,
  read,
  icon = <Icon.Stop />,
  size = "md",
  block = false,
  onDone,
}: {
  label: string;
  /** The question asked before anything is sent: what stops and how. */
  confirm: ReactNode;
  run: (force: boolean) => Promise<R>;
  read: (raw: R) => StopResult;
  icon?: ReactNode;
  size?: "sm" | "md";
  block?: boolean;
  /** Told about every result (the window flashes a success in its footer). */
  onDone?: (result: StopResult) => void;
}) {
  const { t } = useT();
  const [flow, setFlow] = useState<Flow<R>>({ phase: "idle" });
  const go = (force: boolean) => {
    setFlow({ phase: "working", force });
    run(force)
      .then((raw) => {
        const result = read(raw);
        setFlow({ phase: "done", result, raw });
        onDone?.(result);
      })
      .catch((err: unknown) => setFlow({ phase: "failed", message: String(err) }));
  };
  const reset = () => setFlow({ phase: "idle" });

  if (flow.phase === "idle") {
    return (
      <div className={block ? "flex" : "flex justify-end"}>
        <Button
          variant="destructive"
          size={size}
          icon={icon}
          onClick={() => setFlow({ phase: "confirm" })}
          className={block ? "w-full" : ""}
        >
          {label}
        </Button>
      </div>
    );
  }

  const shell = block
    ? "rise flex flex-col gap-2 rounded-md bg-muted px-2.5 py-2 text-meta"
    : "rise flex basis-full flex-wrap items-center justify-end gap-1.5 rounded-sm bg-muted px-2 py-1.5 text-meta";
  const text = block ? "" : "mr-auto";
  const buttons = (children: ReactNode) => (block ? <div className="flex justify-end gap-1.5">{children}</div> : children);

  return (
    <div className={shell} role={flow.phase === "done" || flow.phase === "failed" ? "status" : undefined}>
      {flow.phase === "confirm" && (
        <>
          <span className={`${text} text-soft-foreground [text-wrap:pretty]`}>{confirm}</span>
          {buttons(
            <>
              <Button size={size} onClick={reset}>
                {t("now.agents.cancel")}
              </Button>
              <Button size={size} variant="destructive" icon={icon} onClick={() => go(false)} autoFocus>
                {label}
              </Button>
            </>,
          )}
        </>
      )}
      {flow.phase === "working" && (
        <span className="text-soft-foreground">{flow.force ? t("now.agents.forcing") : t("now.agents.stopping")}</span>
      )}
      {flow.phase === "done" &&
        (flow.result.tone === "success" ? (
          <span className={`inline-flex items-center gap-1 ${TONE_INK.success}`}>
            <Icon.Check />
            {flow.result.message}
          </span>
        ) : (
          <>
            <span className={`${text} ${TONE_INK[flow.result.tone]} [text-wrap:pretty]`}>{flow.result.message}</span>
            {buttons(
              <>
                <Button size={size} onClick={reset}>
                  {flow.result.canForce ? t("now.agents.leaveIt") : t("now.agents.ok")}
                </Button>
                {flow.result.canForce && (
                  <Button size={size} variant="destructive" icon={<Icon.Bolt />} onClick={() => go(true)}>
                    {t("now.agents.forceStop")}
                  </Button>
                )}
              </>,
            )}
          </>
        ))}
      {flow.phase === "failed" && (
        <>
          <span className={`${text} ${TONE_INK.danger}`}>{flow.message}</span>
          {buttons(
            <Button size={size} onClick={reset}>
              {t("now.agents.ok")}
            </Button>,
          )}
        </>
      )}
    </div>
  );
}

/** A session or leftover stop, as Rust summarised it (`StopSummary`). */
export function readStopSummary(s: StopSummary): StopResult {
  return {
    tone: s.result === "done" ? "success" : s.result === "denied" ? "danger" : "warning",
    message: s.message,
    canForce: s.can_force,
  };
}

/** A port stop, from the kill engine's report: force only after `still_running`. */
export function readKillReport(report: KillReport): StopResult {
  const o = report.outcome;
  const hint = report.supervisor_hint ? ` · ${report.supervisor_hint}` : "";
  switch (o.state) {
    case "terminated":
      return { tone: "success", message: t("ports.outcome.stopped", { ms: report.elapsed_ms }) + hint, canForce: false };
    case "forced":
      return { tone: "success", message: t("ports.outcome.forced", { ms: report.elapsed_ms }) + hint, canForce: false };
    case "already_gone":
      return { tone: "success", message: t("ports.outcome.alreadyGone", { ms: report.elapsed_ms }) + hint, canForce: false };
    case "still_running":
      return { tone: "warning", message: t("ports.outcome.stillRunning"), canForce: true };
    case "refused":
      return { tone: "warning", message: t("ports.outcome.refused", { reason: describeRefusal(o.reason) }), canForce: false };
    case "permission_denied":
      return { tone: "danger", message: t("ports.outcome.denied"), canForce: false };
  }
}

/** Why the kill engine refused, in words. */
export function describeRefusal(r: RefuseReason): string {
  switch (r.kind) {
    case "protected":
      return t("ports.refusal.protected", { matched: r.matched });
    case "own_process":
      return t("ports.refusal.ownProcess");
    case "system_pid":
      return t("ports.refusal.systemPid");
    case "other_user":
      return t("ports.refusal.otherUser");
    case "identity_mismatch":
      return t("ports.refusal.identityMismatch", { actual: r.actual });
  }
}
