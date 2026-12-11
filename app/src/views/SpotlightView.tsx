import { useState } from "react";
import { Icon } from "../components/icons";
import { fmtCount } from "../components/SpotlightParts";
import { SpotlightImpactBox } from "../components/SpotlightImpact";
import { AddFolderSheet, ApplySheet, TurnOffSheet, TurnOnSheet } from "../components/SpotlightSheets";
import { SpotlightTable } from "../components/SpotlightTable";
import { Button, IconButton, SkeletonRows } from "../components/ui";
import { useSpotlight } from "../hooks/useSpotlight";
import { useT } from "../i18n";
import { openSpotlightSettings, spotlightChoose, spotlightDiscard, spotlightEnable, spotlightRemoveFolder } from "../lib/ipc";
import type { SpotlightReport } from "../types";
import { ViewHeader } from "./ViewHeader";

type Sheet = "on" | "off" | "apply" | "add" | null;

/**
 * Spotlight (macOS): what the index holds from build output, dependencies, and caches,
 * and a switch per folder to keep it out. Every number and status comes from Rust; the
 * page chooses (`spotlightChoose`), then Review runs the plan the backend computes.
 */
export function SpotlightView() {
  const { t } = useT();
  const state = useSpotlight();
  const { report, measuring, error, accept } = state;
  const [sheet, setSheet] = useState<Sheet>(null);
  const [actionError, setActionError] = useState<string | null>(null);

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
              <p className="text-meta text-danger">{t("spotlight.error.load", { message: error })}</p>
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
  const pending = report.rows.filter((r) => r.pending !== null).length;
  const kept = report.rows.filter((r) => r.status === "excluded_by_yardmaster" || r.status === "excluded_by_user").length;
  const potential = report.potential;
  const subtitle = measuring
    ? t("spotlight.subtitle.measuring")
    : enabled
      ? t("spotlight.subtitle.on", { kept, total: report.rows.length })
      : t("spotlight.subtitle.off");

  return (
    <div className="flex h-full min-h-0 flex-col">
      <ViewHeader title={t("spotlight.title")} subtitle={subtitle}>
        <IconButton label={measuring ? t("spotlight.subtitle.measuring") : t("spotlight.refresh")} busy={measuring} onClick={state.refresh}>
          <span className={measuring ? "spin" : "inline-flex"}>
            <Icon.Refresh />
          </span>
        </IconButton>
        {interactive && (
          <Button icon={<Icon.Folder />} onClick={() => setSheet("add")}>
            {t("spotlight.addFolder")}
          </Button>
        )}
        {enabled && <Button onClick={() => setSheet("off")}>{t("spotlight.turnOff")}</Button>}
      </ViewHeader>

      <main className="scroll flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-5 pb-4">
        {error && <p className="text-meta text-danger">{t("spotlight.error.load", { message: error })}</p>}
        {actionError && <p className="text-meta text-danger">{t("spotlight.error.action", { message: actionError })}</p>}

        {report.api.state === "unsupported" && <p className="text-meta text-ink-3">{t("spotlight.unsupported")}</p>}
        {report.api.state === "unavailable" && (
          <div className="flex items-center gap-3 rounded-row bg-wash px-3 py-2" title={report.api.detail}>
            <p className="mr-auto text-meta text-ink-2 [text-wrap:pretty]">{t("spotlight.unavailable")}</p>
            <Button icon={<Icon.External />} onClick={() => void openSpotlightSettings().catch(() => undefined)}>
              {t("spotlight.openSettings")}
            </Button>
          </div>
        )}

        {!enabled && ready && (
          <button
            type="button"
            onClick={() => setSheet("on")}
            className="flex h-11 w-full shrink-0 items-center justify-center gap-2 rounded-row bg-accent/15 px-4 text-title font-semibold text-accent-ink transition-[background-color,transform] duration-150 ease-out-quick hover:bg-accent/22 active:scale-[0.99]"
          >
            <Icon.Bolt />
            <span className="truncate">
              {potential.folders > 0 && potential.indexed > 0
                ? t("spotlight.turnOn.gain", { count: potential.folders, items: fmtCount(potential.indexed) })
                : t("spotlight.turnOn.plain")}
            </span>
          </button>
        )}

        <SpotlightImpactBox impact={state.impact} onImpact={state.setImpact} />

        <SpotlightTable
          rows={report.rows}
          interactive={interactive}
          onChoose={(path, on) => act(spotlightChoose(path, on))}
          onRemove={(path) => act(spotlightRemoveFolder(path))}
        />

        {report.others.length > 0 && (
          <section className="flex flex-col gap-0.5 px-2.5 pt-1">
            <h3 className="text-meta font-semibold text-ink">{t("spotlight.others.title")}</h3>
            <p className="text-fine text-ink-3">{t("spotlight.others.hint")}</p>
            <ul className="flex flex-col pt-0.5">
              {report.others.map((path) => (
                <li key={path} className="truncate font-mono text-fine text-ink-2" title={path}>
                  {path}
                </li>
              ))}
            </ul>
          </section>
        )}
        {report.lost.length > 0 && (
          <p className="px-2.5 text-fine text-ink-3 [text-wrap:pretty]">{t("spotlight.lost", { paths: report.lost.join(", ") })}</p>
        )}
      </main>

      {pending > 0 && interactive && (
        <div className="rise flex items-center gap-2 border-t border-line bg-surface px-5 py-2">
          <span className="mr-auto text-ui font-medium text-ink">{t("spotlight.pending.count", { count: pending })}</span>
          <Button onClick={() => act(spotlightDiscard())}>{t("spotlight.pending.discard")}</Button>
          <Button variant="accent" onClick={() => setSheet("apply")}>
            {t("spotlight.pending.review")}
          </Button>
        </div>
      )}

      {sheet === "on" && <TurnOnSheet onClose={() => setSheet(null)} onConfirm={() => spotlightEnable().then(accept)} />}
      {sheet === "off" && <TurnOffSheet onClose={() => setSheet(null)} onDone={state.reload} />}
      {sheet === "apply" && <ApplySheet onClose={() => setSheet(null)} onDone={state.reload} />}
      {sheet === "add" && <AddFolderSheet onClose={() => setSheet(null)} onAdded={accept} />}
    </div>
  );
}
