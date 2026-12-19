import { useCallback, useEffect, useState } from "react";
import { Button, SkeletonRows } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import type { SpaceState } from "../hooks/useSpace";
import { useT } from "../i18n";
import type { ReclaimFocus } from "../types";
import { ReclaimAgents } from "./ReclaimAgents";
import { ReclaimGroup } from "./ReclaimGroup";
import { ReclaimList } from "./ReclaimList";
import { ReclaimOverview } from "./ReclaimOverview";
import { ReclaimTarget } from "./ReclaimTarget";
import { ReclaimTrash } from "./ReclaimTrash";

// Other views import Footnotes from here; it lives with the agent data page.

export type ReclaimPage =
  | { kind: "overview" }
  | { kind: "agents" }
  | { kind: "trash" }
  | { kind: "group"; id: string; clean?: boolean }
  | { kind: "target"; id: string };

/**
 * Reclaim: a list of what takes disk space on the left, the chosen page on the right.
 * Receives the window's shared `space` state from `Dashboard`, keeps it while pages
 * change, and hands `reload` to the pages; every size and sentence comes from Rust.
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
  const { data: space, error, busy, reload: reloadSpace } = spaceState;
  const [page, setPage] = useState<ReclaimPage>({ kind: "overview" });

  // A notification's click asks for a page: a target's (checked in Rust), or the overview.
  useEffect(() => {
    if (focus) setPage(focus.target ? { kind: "target", id: focus.target } : { kind: "overview" });
  }, [focus]);

  const reload = useCallback((rescan: boolean) => {
    void reloadSpace(rescan);
  }, [reloadSpace]);

  if (!space) {
    return (
      <div className="flex h-full min-h-0">
        <div className="w-[248px] shrink-0 border-r border-border px-2 pt-3">
          <SkeletonRows count={8} />
        </div>
        <div className="min-w-0 flex-1 px-5 pt-4">
          {error ? (
            <div className="flex items-center gap-2">
              <p className="text-meta text-destructive-ink">{error}</p>
              <Button onClick={() => reload(false)}>{t("reclaim.view.retry")}</Button>
            </div>
          ) : (
            <>
              <p className="text-meta text-muted-foreground">{t("reclaim.view.measuring")}</p>
              <SkeletonRows count={6} />
            </>
          )}
        </div>
      </div>
    );
  }

  const back = () => setPage({ kind: "overview" });
  return (
    <div className="flex h-full min-h-0">
      <ReclaimList space={space} sessions={sessions} page={page} onPage={setPage} />
      <div className="flex min-w-0 flex-1 flex-col">
        {error && (
          <div className="flex items-center gap-2 px-5 pt-3">
            <p className="text-meta text-destructive-ink">{error}</p>
            <Button onClick={() => reload(false)}>{t("reclaim.view.retry")}</Button>
          </div>
        )}
        {page.kind === "overview" && (
          <ReclaimOverview space={space} busy={busy || space.scanning} reload={reload} onPage={setPage} />
        )}
        {page.kind === "agents" && <ReclaimAgents sessions={sessions} />}
        {page.kind === "trash" && <ReclaimTrash space={space} reload={reload} />}
        {page.kind === "group" && (
          <main className="scroll min-h-0 flex-1 overflow-y-auto">
            <ReclaimGroup
              key={`${page.id}:${page.clean ? "clean" : ""}`}
              space={space}
              id={page.id}
              clean={page.clean ?? false}
              onBack={back}
              onOpen={(id) => setPage({ kind: "target", id })}
              onChanged={() => reload(false)}
            />
          </main>
        )}
        {page.kind === "target" && (
          <main className="scroll min-h-0 flex-1 overflow-y-auto">
            <ReclaimTarget key={page.id} id={page.id} onBack={back} onChanged={() => reload(false)} />
          </main>
        )}
      </div>
    </div>
  );
}
