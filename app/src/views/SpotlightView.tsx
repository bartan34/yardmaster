import { useRef, useState } from "react";
import { Icon } from "../components/icons";
import { fmtCount, stepErrorText } from "../components/SpotlightParts";
import { SpotlightNow, SpotlightSince } from "../components/SpotlightImpact";
import { AddFolderSheet, ApplySheet, TurnOffSheet } from "../components/SpotlightSheets";
import { SpotlightTable } from "../components/SpotlightTable";
import { Button, IconButton, SkeletonRows, SwitchButton } from "../components/ui";
import { useSpotlight } from "../hooks/useSpotlight";
import { language, useT } from "../i18n";
import {
  openSpotlightSettings,
  spotlightApply,
  spotlightApplyOff,
  spotlightChoose,
  spotlightChooseMany,
  spotlightDiscard,
  spotlightEnable,
  spotlightRemoveFolder,
} from "../lib/ipc";
import type { SpotlightPotential, SpotlightReport } from "../types";
import { ViewHeader } from "./ViewHeader";

type Sheet = "off" | "apply" | "add" | null;

const day = (ms: number) => new Intl.DateTimeFormat(language(), { day: "numeric", month: "short" }).format(ms);
const clock = (ms: number) => new Intl.DateTimeFormat(language(), { hour: "2-digit", minute: "2-digit" }).format(ms);

/**
 * Spotlight (macOS): what the index holds from build output, dependencies, and caches,
 * and a switch per folder to keep it out. Every number and status comes from Rust; the
 * page chooses (`spotlightChoose`), then Review runs the plan the backend computes.
 */
export function SpotlightView() {
  const { t } = useT();
  const state = useSpotlight();
  const { report, measuring, error, accept, impact } = state;
  const [sheet, setSheet] = useState<Sheet>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [enabling, setEnabling] = useState(false);
  /** The background apply or turn-off and how many changes it runs (null: none); also guards a second one. */
  const [applying, setApplying] = useState<{ kind: "apply" | "off"; count: number } | null>(null);
  const applyingRef = useRef(false);

  const act = (work: Promise<SpotlightReport>) => {
    setActionError(null);
    work.then(accept).catch((e: unknown) => setActionError(String(e)));
  };

  if (!report) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        <ViewHeader title={t("spotlight.title")} subtitle={error ? undefined : t("spotlight.subtitle.measuring")} />
        <main className="px-5">
          {error ? (
            <div className="flex items-center gap-2">
              <p className="text-meta text-destructive-ink">{t("spotlight.error.load", { message: error })}</p>
              <Button onClick={state.refresh}>{t("common.retry")}</Button>
            </div>
          ) : (
            <SkeletonRows count={6} />
          )}
        </main>
      </div>
    );
  }

  const ready = report.api.state === "ready";
  const enabled = report.enabled;
  const interactive = enabled && ready;
  const waiting = report.rows.filter((r) => r.pending !== null);
  const toOut = waiting.filter((r) => r.pending === "exclude").length;
  const toBack = waiting.length - toOut;
  const kept = report.rows.filter((r) => r.status === "excluded_by_yardmaster" || r.status === "excluded_by_user").length;
  const checked = clock(report.checked_at_ms);
  let subtitle: string;
  if (measuring) subtitle = t("spotlight.subtitle.measuring");
  else if (!enabled) subtitle = t("spotlight.subtitle.off");
  else if (impact?.enabled_at_ms) subtitle = t("spotlight.subtitle.on", { date: day(impact.enabled_at_ms), kept, time: checked });
  else subtitle = t("spotlight.subtitle.onNoDate", { kept, time: checked });

  /**
   * Show the page as off at once (Yardmaster's entries back in the index), then remove
   * them in the background; the backend's report replaces the guess when it is done.
   */
  const turnOff = (count: number) => {
    if (applyingRef.current) return;
    applyingRef.current = true;
    setActionError(null);
    if (count > 0) setApplying({ kind: "off", count });
    accept({
      ...report,
      enabled: false,
      rows: report.rows.map((r) =>
        r.status === "excluded_by_yardmaster" ? { ...r, status: "indexed", pending: null } : { ...r, pending: null },
      ),
    });
    const finish = () => {
      applyingRef.current = false;
      setApplying(null);
      state.reload();
    };
    spotlightApplyOff()
      .then((result) => {
        const failed = result.results.filter((r) => !r.ok);
        const first = failed[0];
        if (first) {
          const reason = first.error ? stepErrorText(first.error) : first.path;
          setActionError(t("spotlight.error.applyFailed", { count: failed.length, reason }));
        }
        finish();
      })
      .catch((e: unknown) => {
        setActionError(String(e));
        finish();
      });
  };

  /** Show the result of the pending changes at once, then run them in the background. */
  const applyNow = (paths: string[]) => {
    if (applyingRef.current || paths.length === 0) return;
    applyingRef.current = true;
    setApplying({ kind: "apply", count: paths.length });
    setActionError(null);
    const chosen = new Set(paths);
    accept({
      ...report,
      rows: report.rows.map((r) => {
        if (r.pending === null || !chosen.has(r.candidate.path)) return r;
        return r.pending === "exclude"
          ? { ...r, status: "excluded_by_yardmaster", indexed: 0, pending: null }
          : { ...r, status: "indexed", pending: null };
      }),
    });
    const finish = () => {
      applyingRef.current = false;
      setApplying(null);
      state.reload();
    };
    spotlightApply(paths)
      .then((result) => {
        const failed = result.results.filter((r) => !r.ok);
        const first = failed[0];
        if (first) {
          const reason = first.error ? stepErrorText(first.error) : first.path;
          setActionError(t("spotlight.error.applyFailed", { count: failed.length, reason }));
        }
        finish();
      })
      .catch((e: unknown) => {
        setActionError(String(e));
        finish();
      });
  };

  const turnOn = () => {
    setEnabling(true);
    setActionError(null);
    spotlightEnable()
      .then((next) => {
        accept(next);
        // Turn on pre-chooses the recommended folders: review them before anything changes.
        if (next.rows.some((r) => r.pending === "exclude")) setSheet("apply");
      })
      .catch((e: unknown) => setActionError(String(e)))
      .finally(() => setEnabling(false));
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      <ViewHeader title={t("spotlight.title")} subtitle={subtitle}>
        <IconButton label={measuring ? t("spotlight.subtitle.measuring") : t("spotlight.refresh")} busy={measuring} onClick={state.refresh}>
          <span className={measuring ? "spin" : "inline-flex"}>
            <Icon.Refresh />
          </span>
        </IconButton>
        {enabled && (
          <>
            <span className="ml-1 text-ui text-soft-foreground">{t("spotlight.switch")}</span>
            <SwitchButton label={t("spotlight.switch")} title={t("spotlight.turnOff")} checked disabled={applying !== null} onChange={() => setSheet("off")} />
          </>
        )}
      </ViewHeader>

      <main className="scroll flex min-h-0 flex-1 flex-col overflow-y-auto px-5 pb-5">
        {error && <p className="pb-2 text-meta text-destructive-ink">{t("spotlight.error.load", { message: error })}</p>}
        {actionError && <p className="pb-2 text-meta text-destructive-ink">{t("spotlight.error.action", { message: actionError })}</p>}

        {report.api.state === "unsupported" && <p className="pb-2 text-meta text-muted-foreground">{t("spotlight.unsupported")}</p>}
        {report.api.state === "unavailable" && (
          <div className="mb-2 flex items-center gap-3 rounded-md bg-muted px-3 py-2" title={report.api.detail}>
            <p className="mr-auto text-meta text-soft-foreground [text-wrap:pretty]">{t("spotlight.unavailable")}</p>
            <Button icon={<Icon.External />} onClick={() => void openSpotlightSettings().catch(() => undefined)}>
              {t("spotlight.openSettings")}
            </Button>
          </div>
        )}

        {enabled ? (
          <SpotlightSince impact={impact} onImpact={state.setImpact} />
        ) : (
          <>
            <SpotlightNow impact={impact} potential={report.potential} />
            {ready && <TurnOnCta potential={report.potential} busy={enabling} disabled={applying !== null} onTurnOn={turnOn} />}
          </>
        )}

        <SpotlightTable
          rows={report.rows}
          others={report.others}
          interactive={interactive}
          onChoose={(path, on) => act(spotlightChoose(path, on))}
          onChooseMany={(paths, on) => act(spotlightChooseMany(paths, on))}
          onRemove={(path) => act(spotlightRemoveFolder(path))}
          onAdd={() => setSheet("add")}
        />

        {report.lost.length > 0 && (
          <p className="px-0.5 pt-3 text-fine text-muted-foreground [text-wrap:pretty]">{t("spotlight.lost", { paths: report.lost.join(", ") })}</p>
        )}
      </main>

      {applying !== null && sheet === null && (
        <div className="rise flex shrink-0 items-center gap-2 border-t border-border bg-muted py-2 pr-3.5 pl-5" aria-live="polite">
          <span className="spin inline-flex text-primary-ink">
            <Icon.Refresh />
          </span>
          <span className="text-meta text-soft-foreground">
            {applying.kind === "off"
              ? t("spotlight.turningOff", { count: applying.count })
              : t("spotlight.applying", { count: applying.count })}
          </span>
        </div>
      )}
      {applying === null && waiting.length > 0 && interactive && sheet === null && (
        <div className="rise flex shrink-0 items-center gap-2 border-t border-border bg-muted py-2 pr-3.5 pl-5">
          <span className="tnum font-mono text-meta font-semibold text-foreground">{waiting.length}</span>
          <span className="text-meta text-foreground">{t("spotlight.pending.changes", { count: waiting.length })}</span>
          <span className="min-w-0 truncate text-meta text-muted-foreground">
            ·{" "}
            {[toOut > 0 ? t("spotlight.pending.out", { count: toOut }) : "", toBack > 0 ? t("spotlight.pending.back", { count: toBack }) : ""]
              .filter(Boolean)
              .join(", ")}
          </span>
          <span className="grow" />
          <Button onClick={() => act(spotlightDiscard())}>{t("spotlight.pending.discard")}</Button>
          <Button variant="accent" onClick={() => setSheet("apply")}>
            {t("spotlight.pending.review")}
          </Button>
        </div>
      )}

      {sheet === "off" && <TurnOffSheet onClose={() => setSheet(null)} onTurnOff={turnOff} />}
      {sheet === "apply" && <ApplySheet onClose={() => setSheet(null)} onApply={applyNow} />}
      {sheet === "add" && <AddFolderSheet onClose={() => setSheet(null)} onAdded={accept} />}
    </div>
  );
}

/**
 * The off state's call to action: the estimated gain is the button itself, in large
 * figures, so the reason to turn it on is the first thing read. Turning on changes
 * nothing on the Mac; folders are chosen one by one afterwards.
 */
function TurnOnCta({
  potential,
  busy,
  disabled,
  onTurnOn,
}: {
  potential: SpotlightPotential;
  busy: boolean;
  /** A turn-off still running in the background. */
  disabled: boolean;
  onTurnOn: () => void;
}) {
  const { t } = useT();
  const gain = potential.folders > 0 && potential.indexed > 0;
  return (
    <div className="mt-2.5 flex items-center gap-4 rounded-md bg-muted py-3 pr-3 pl-3.5">
      <div className="min-w-0 grow">
        <h2 className="text-title font-semibold text-foreground">{t("spotlight.cta.title")}</h2>
        <p className="mt-[3px] text-body leading-[1.45] text-soft-foreground [text-wrap:pretty]">{t("spotlight.cta.body")}</p>
      </div>
      <button
        type="button"
        onClick={onTurnOn}
        disabled={busy || disabled}
        className="flex shrink-0 items-center gap-3.5 rounded-md bg-primary/15 py-2 pr-2 pl-3.5 text-left text-primary-ink transition-[background-color,transform] duration-150 ease-out-quick hover:bg-primary/22 active:scale-[0.98] disabled:opacity-60"
      >
        {gain && (
          <>
            <span className="flex flex-col">
              <span className="tnum font-mono text-figure leading-none font-semibold tracking-[-0.02em]">−{fmtCount(potential.indexed)}</span>
              <span className="mt-1 text-fine">{t("spotlight.cta.files")}</span>
            </span>
            {potential.changes_24h > 0 && (
              <span className="flex flex-col">
                <span className="tnum font-mono text-figure leading-none font-semibold tracking-[-0.02em]">
                  −{fmtCount(potential.changes_24h)}
                </span>
                <span className="mt-1 text-fine">{t("spotlight.cta.changes")}</span>
              </span>
            )}
          </>
        )}
        <span className="flex h-9 items-center gap-1.5 rounded-sm bg-primary/20 px-3 text-ui font-semibold">
          <Icon.Bolt />
          {busy ? t("spotlight.cta.turningOn") : t("spotlight.cta.turnOn")}
        </span>
      </button>
    </div>
  );
}
