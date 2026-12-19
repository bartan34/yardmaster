import { useCallback, useEffect, useState } from "react";
import { EmptyState } from "../components/EmptyState";
import { Icon } from "../components/icons";
import { Button, IconButton, Notice, Skeleton, SkeletonRows } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import type { SpaceState } from "../hooks/useSpace";
import { useT } from "../i18n";
import type { ReclaimFocus, ReclaimResult } from "../types";
import { ReclaimAgents } from "./ReclaimAgents";
import { CleanDialog, ResultNote } from "./ReclaimClean";
import { ReclaimGroup } from "./ReclaimGroup";
import { ReclaimList } from "./ReclaimList";
import { ReclaimOverview } from "./ReclaimOverview";
import { ReclaimTarget } from "./ReclaimTarget";
import { ReclaimTrash } from "./ReclaimTrash";
import { ViewHeader } from "./ViewHeader";

// Other views import Footnotes from here; it lives with the agent data page.

export type ReclaimPage =
  | { kind: "overview" }
  | { kind: "agents" }
  | { kind: "trash" }
  | { kind: "group"; id: string; clean?: boolean }
  | { kind: "target"; id: string };

/**
 * Reclaim (Ledger): the place list on the left, the chosen page on the right, under one
 * header with Measure again and Quick clean. Receives the window's shared `space` state
 * from `Dashboard`, keeps it while pages change, and hands `reload` to the pages; every
 * size and sentence comes from Rust. Under 700 px of width the list folds into a Places
 * button.
 */
export function ReclaimView({
  sessions,
  space: spaceState,
  focus = null,
}: {
  sessions: SessionsState;
  space: SpaceState;
  focus?: ReclaimFocus | null;
}) {
  const { t } = useT();
  const { data: space, error, busy: loading, reload: reloadSpace } = spaceState;
  const [page, setPage] = useState<ReclaimPage>({ kind: "overview" });
  const [places, setPlaces] = useState(false);
  const [quick, setQuick] = useState(false);
  const [result, setResult] = useState<ReclaimResult | null>(null);

  // A notification's click asks for a page: a target's (checked in Rust), or the overview.
  useEffect(() => {
    if (focus) setPage(focus.target ? { kind: "target", id: focus.target } : { kind: "overview" });
  }, [focus]);

  const reload = useCallback(
    (rescan: boolean) => {
      void reloadSpace(rescan);
    },
    [reloadSpace],
  );

  // The narrow list closes on Escape.
  useEffect(() => {
    if (!places) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setPlaces(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [places]);

  const go = (next: ReclaimPage) => {
    setPlaces(false);
    setPage(next);
  };
  const busy = loading || (space?.scanning ?? false);
  const first = space !== null && space.measured_at_ms === 0 && !space.scanning;
  const subtitle = busy ? t("reclaim.overview.measuring") : space ? (first ? t("reclaim.view.notMeasured") : space.measured) : undefined;
  const back = () => setPage({ kind: "overview" });

  return (
    <div className="@container/reclaim flex h-full min-h-0 flex-col">
      <ViewHeader title={t("reclaim.overview.title")} subtitle={subtitle}>
        <span className="hidden @max-[700px]/reclaim:inline-flex">
          <Button size="sm" variant="secondary" icon={<Icon.Sidebar />} onClick={() => setPlaces(!places)}>
            {t("reclaim.view.places")}
          </Button>
        </span>
        {first ? (
          <Button size="sm" variant="primary" onClick={() => reload(true)}>
            {t("reclaim.view.measureNow")}
          </Button>
        ) : (
          <>
            <IconButton label={busy ? t("reclaim.overview.measuring") : t("reclaim.overview.measureAgain")} busy={busy} onClick={() => reload(true)}>
              <Icon.Refresh />
            </IconButton>
            {space?.quick_clean && (
              <Button size="sm" variant="primary" onClick={() => setQuick(true)}>
                {space.quick_clean}
              </Button>
            )}
          </>
        )}
      </ViewHeader>

      <div className="relative flex min-h-0 flex-1 gap-3 pr-1 pl-3">
        <ReclaimList
          space={space}
          sessions={sessions}
          page={page}
          onPage={go}
          className="w-[248px] shrink-0 pb-4 @max-[700px]/reclaim:hidden"
        />
        {places && (
          <>
            <div aria-hidden className="fade-in absolute inset-0 z-20 hidden @max-[700px]/reclaim:block" onMouseDown={() => setPlaces(false)} />
            <div className="glass sheet-drop absolute top-0 bottom-3 left-3 z-30 hidden w-[264px] rounded-lg @max-[700px]/reclaim:flex">
              <ReclaimList space={space} sessions={sessions} page={page} onPage={go} className="w-full" />
            </div>
          </>
        )}

        <main className="scroll flex min-w-0 flex-1 flex-col gap-4 overflow-y-auto pt-0.5 pr-[calc(var(--view-pad)-4px)] pb-6 pl-1 *:shrink-0">
          {error && (
            <Notice
              tone="destructive"
              title={t("reclaim.view.failedTitle")}
              action={
                <Button size="sm" variant="secondary" onClick={() => reload(false)}>
                  {t("reclaim.view.retry")}
                </Button>
              }
            >
              {error}
            </Notice>
          )}
          {result && <ResultNote result={result} onDismiss={() => setResult(null)} />}
          {!space ? (
            error ? (
              <EmptyState title={t("reclaim.view.noSizesTitle")} hint={t("reclaim.view.noSizesHint")} icon={<Icon.Disk />} />
            ) : (
              <Measuring />
            )
          ) : first ? (
            <EmptyState
              title={t("reclaim.view.firstTitle")}
              hint={t("reclaim.view.firstHint")}
              icon={<Icon.Disk />}
              action={
                <Button variant="primary" onClick={() => reload(true)}>
                  {t("reclaim.view.measureNow")}
                </Button>
              }
            />
          ) : (
            <>
              {page.kind === "overview" && (
                <ReclaimOverview
                  space={space}
                  busy={busy}
                  onPage={go}
                  onQuick={() => setQuick(true)}
                  onDone={(r) => {
                    setResult(r);
                    reload(false);
                  }}
                />
              )}
              {page.kind === "agents" && <ReclaimAgents sessions={sessions} onBack={back} />}
              {page.kind === "trash" && <ReclaimTrash space={space} reload={reload} onBack={back} />}
              {page.kind === "group" && (
                <ReclaimGroup
                  key={`${page.id}:${page.clean ? "clean" : ""}`}
                  space={space}
                  id={page.id}
                  clean={page.clean ?? false}
                  onBack={back}
                  onOpen={(id) => go({ kind: "target", id })}
                  onChanged={() => reload(false)}
                />
              )}
              {page.kind === "target" && (
                <ReclaimTarget
                  key={page.id}
                  id={page.id}
                  space={space}
                  onBack={back}
                  onGroup={(id) => go({ kind: "group", id })}
                  onChanged={() => reload(false)}
                />
              )}
            </>
          )}
        </main>
      </div>

      {quick && (
        <CleanDialog
          selection={{ kind: "safe", targets: null }}
          context={t("reclaim.clean.quick")}
          onClose={() => setQuick(false)}
          onDone={(r) => {
            setQuick(false);
            setResult(r);
            reload(false);
          }}
        />
      )}
    </div>
  );
}

/** Before the first sizes arrive: the shape of the overview, quiet. */
function Measuring() {
  const { t } = useT();
  return (
    <>
      <section className="card flex flex-col gap-3 p-4" aria-busy="true">
        <p className="text-ui text-soft-foreground" role="status">
          {t("reclaim.view.measuring")}
        </p>
        <Skeleton className="h-2.5 w-full" round />
        <p className="text-meta text-muted-foreground">{t("reclaim.view.measuringNote")}</p>
      </section>
      <div className="grid grid-cols-4 gap-2.5 @max-[700px]/reclaim:grid-cols-2">
        {[0, 1, 2, 3].map((i) => (
          <div key={i} className="card flex flex-col gap-2 px-4 py-3.5">
            <Skeleton className="h-2.5 w-1/2" />
            <Skeleton className="h-5 w-2/3" />
            <Skeleton className="h-2.5 w-4/5" />
          </div>
        ))}
      </div>
      <div className="card p-4">
        <SkeletonRows count={4} />
      </div>
    </>
  );
}
