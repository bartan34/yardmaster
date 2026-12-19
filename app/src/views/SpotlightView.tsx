import { useRef, useState } from "react";
import { Icon } from "../components/icons";
import { fmtCount, stepErrorText } from "../components/SpotlightParts";
import { SpotlightNow, SpotlightSince } from "../components/SpotlightImpact";
import { AddFolderSheet, ApplySheet, TurnOffSheet } from "../components/SpotlightSheets";
import { SpotlightTiles } from "../components/SpotlightTiles";
import { Button, Card, IconButton, Notice, SkeletonRows, SwitchButton } from "../components/ui";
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
        <main className="px-[var(--view-pad)]">
          {error ? (
            <Notice
              tone="destructive"
              action={
                <Button size="sm" variant="secondary" onClick={state.refresh}>
                  {t("common.retry")}
                </Button>
              }
            >
              {t("spotlight.error.load", { message: error })}
            </Notice>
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

  const pill = applying !== null && sheet === null ? "busy" : applying === null && waiting.length > 0 && interactive && sheet === null ? "waiting" : null;

  return (
    <div className="relative flex h-full min-h-0 flex-col">
      <ViewHeader title={t("spotlight.title")} subtitle={subtitle}>
        <IconButton size="md" label={measuring ? t("spotlight.subtitle.measuring") : t("spotlight.refresh")} busy={measuring} onClick={state.refresh}>
          <span className={measuring ? "spin" : "inline-flex"}>
            <Icon.Refresh />
          </span>
        </IconButton>
        {enabled && (
          <span className="ml-1 flex items-center gap-2 rounded-md bg-muted py-1 pr-1.5 pl-2.5">
            <span className="text-ui text-soft-foreground">{t("spotlight.switch")}</span>
            <SwitchButton label={t("spotlight.switch")} title={t("spotlight.turnOff")} checked disabled={applying !== null} onChange={() => setSheet("off")} />
          </span>
        )}
      </ViewHeader>

      <main className={`scroll flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-[var(--view-pad)] ${pill ? "pb-20" : "pb-6"}`}>
        {error && <Notice tone="destructive">{t("spotlight.error.load", { message: error })}</Notice>}
        {actionError && <Notice tone="destructive">{t("spotlight.error.action", { message: actionError })}</Notice>}

        {report.api.state === "unsupported" && <Notice tone="info">{t("spotlight.unsupported")}</Notice>}
        {report.api.state === "unavailable" && (
          <Notice
            tone="warning"
            action={
              <Button size="sm" variant="secondary" icon={<Icon.External />} onClick={() => void openSpotlightSettings().catch(() => undefined)}>
                {t("spotlight.openSettings")}
              </Button>
            }
          >
            <span title={report.api.detail}>{t("spotlight.unavailable")}</span>
          </Notice>
        )}

        {enabled ? (
          <SpotlightSince impact={impact} onImpact={state.setImpact} />
        ) : (
          <>
            <SpotlightNow impact={impact} potential={report.potential} />
            {ready && <TurnOnCta potential={report.potential} busy={enabling} disabled={applying !== null} onTurnOn={turnOn} />}
          </>
        )}

        <SpotlightTiles
          rows={report.rows}
          others={report.others}
          interactive={interactive}
          onChoose={(path, on) => act(spotlightChoose(path, on))}
          onChooseMany={(paths, on) => act(spotlightChooseMany(paths, on))}
          onRemove={(path) => act(spotlightRemoveFolder(path))}
          onAdd={() => setSheet("add")}
        />

        {report.lost.length > 0 && (
          <p className="px-0.5 text-fine text-muted-foreground [text-wrap:pretty]">{t("spotlight.lost", { paths: report.lost.join(", ") })}</p>
        )}
      </main>

      {pill && (
        <div className="pointer-events-none absolute inset-x-0 bottom-4 flex justify-center px-[var(--view-pad)]">
          {pill === "busy" && applying ? (
            <div role="status" className="glass rise pointer-events-auto flex items-center gap-2 rounded-lg py-2 pr-4 pl-3.5">
              <span aria-hidden className="spin inline-flex text-primary-ink">
                <Icon.Refresh />
              </span>
              <span className="text-ui text-foreground">
                {applying.kind === "off" ? t("spotlight.turningOff", { count: applying.count }) : t("spotlight.applying", { count: applying.count })}
              </span>
            </div>
          ) : (
            <div role="region" aria-label={t("spotlight.pending.label")} className="glass rise pointer-events-auto flex min-w-0 items-center gap-2 rounded-lg py-1.5 pr-1.5 pl-4">
              <span className="tnum font-mono text-ui font-strong text-foreground">{waiting.length}</span>
              <span className="text-ui text-foreground">{t("spotlight.pending.changes", { count: waiting.length })}</span>
              <span className="min-w-0 truncate text-ui text-muted-foreground">
                ·{" "}
                {[toOut > 0 ? t("spotlight.pending.out", { count: toOut }) : "", toBack > 0 ? t("spotlight.pending.back", { count: toBack }) : ""]
                  .filter(Boolean)
                  .join(", ")}
              </span>
              <span className="ml-2 flex shrink-0 items-center gap-1">
                <Button size="sm" variant="ghost" onClick={() => act(spotlightDiscard())}>
                  {t("spotlight.pending.discard")}
                </Button>
                <Button size="sm" variant="primary" onClick={() => setSheet("apply")}>
                  {t("spotlight.pending.review")}
                </Button>
              </span>
            </div>
          )}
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
    <Card className="flex flex-wrap items-center gap-x-6 gap-y-3">
      <div className="min-w-[220px] flex-1">
        <h2 className="font-display text-heading font-strong tracking-[-0.01em] text-foreground">{t("spotlight.cta.title")}</h2>
        <p className="mt-1 text-body text-soft-foreground [text-wrap:pretty]">{t("spotlight.cta.body")}</p>
      </div>
      {gain && (
        <dl className="flex shrink-0 items-end gap-5">
          <div className="flex flex-col-reverse">
            <dt className="mt-1 text-fine text-muted-foreground">{t("spotlight.cta.files")}</dt>
            <dd className="numeral tnum text-figure leading-none text-foreground">−{fmtCount(potential.indexed)}</dd>
          </div>
          {potential.changes_24h > 0 && (
            <div className="flex flex-col-reverse">
              <dt className="mt-1 text-fine text-muted-foreground">{t("spotlight.cta.changes")}</dt>
              <dd className="numeral tnum text-figure leading-none text-foreground">−{fmtCount(potential.changes_24h)}</dd>
            </div>
          )}
        </dl>
      )}
      <Button variant="primary" icon={<Icon.Bolt />} busy={busy} disabled={disabled} onClick={onTurnOn} className="shrink-0">
        {busy ? t("spotlight.cta.turningOn") : t("spotlight.cta.turnOn")}
      </Button>
    </Card>
  );
}
