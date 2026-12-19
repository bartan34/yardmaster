import { useEffect, useRef, useState } from "react";
import { Icon } from "../components/icons";
import { Button } from "../components/ui";
import { useT } from "../i18n";
import { previewClean, runClean } from "../lib/ipc";
import type { CleanPreview, CleanSelection, InUseConfirm, ReclaimResult, SpaceClass, SpacePick } from "../types";

/**
 * The one way dev data leaves its folder in the UI: a dry run (`previewClean`) of
 * `selection`, shown item by item with what stays and why, then a single button that
 * moves exactly that plan to the Trash (`runClean` with its `plan_id`). Rust checks every
 * item again before it moves (owner running, a process inside, a write in the last 10
 * minutes, the path still the one the catalog resolves).
 *
 * "In use" (its app is running, a process works inside it, a write in the last 10
 * minutes) is the one refusal the user may overrule, item by item (Rust marks those rows
 * with `confirm`): "Move anyway…" asks once with every reason, then the dry run runs again
 * with the item confirmed, and the Move button is the second yes. Auto clean and the CLI
 * never offer it.
 *
 * Mounted where the user asked to clean (overview, a target page, the popover); it
 * unmounts through `onClose` (Cancel) or after `onDone` (with the result to show).
 */
export function CleanSheet({
  selection,
  compact = false,
  onClose,
  onDone,
}: {
  selection: CleanSelection;
  /** Popover: no item list, one line of totals. */
  compact?: boolean;
  onClose: () => void;
  onDone: (result: ReclaimResult) => void;
}) {
  const { t } = useT();
  const [state, setState] = useState<
    { phase: "loading" } | { phase: "ready"; preview: CleanPreview } | { phase: "moving"; preview: CleanPreview } | { phase: "failed"; message: string }
  >({ phase: "loading" });
  // Items the user chose to move although they are in use.
  const [confirmed, setConfirmed] = useState<SpacePick[]>([]);
  // The first yes for an item in use: the warning, waiting for "Move anyway".
  const [asking, setAsking] = useState<{ label: string; confirm: InUseConfirm } | null>(null);
  // The selection object is rebuilt on every parent render; key the dry run on its content.
  const key = JSON.stringify(selection);
  const confirmedKey = JSON.stringify(confirmed);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    setConfirmed([]);
    setAsking(null);
  }, [key]);

  useEffect(() => {
    let cancelled = false;
    setState({ phase: "loading" });
    previewClean(JSON.parse(key) as CleanSelection, JSON.parse(confirmedKey) as SpacePick[])
      .then((preview) => {
        if (!cancelled) setState({ phase: "ready", preview });
      })
      .catch((e: unknown) => {
        if (!cancelled) setState({ phase: "failed", message: String(e) });
      });
    return () => {
      cancelled = true;
    };
  }, [key, confirmedKey]);

  const confirmInUse = (confirm: InUseConfirm) => {
    setAsking(null);
    setConfirmed((picks) =>
      picks.some((p) => p.target === confirm.target && p.path === confirm.path)
        ? picks
        : [...picks, { target: confirm.target, path: confirm.path }],
    );
  };

  const move = (preview: CleanPreview) => {
    setState({ phase: "moving", preview });
    runClean(preview.plan_id)
      .then((r) => {
        if (mounted.current) onDone(r);
      })
      .catch((e: unknown) => {
        if (mounted.current) setState({ phase: "failed", message: String(e) });
      });
  };

  if (state.phase === "loading") {
    return <Sheet>
      <p className="px-0.5 text-muted-foreground">{t("reclaim.clean.checking")}</p>
    </Sheet>;
  }
  if (state.phase === "failed") {
    return (
      <Sheet>
        <div className="flex items-center gap-1.5">
          <p className="mr-auto px-0.5 text-destructive-ink [text-wrap:pretty]">{state.message}</p>
          <Button onClick={onClose}>{t("reclaim.clean.close")}</Button>
        </div>
      </Sheet>
    );
  }

  const { preview } = state;
  const moving = state.phase === "moving";
  return (
    <Sheet>
      {!compact && preview.items.length > 0 && (
        <ul className="scroll flex max-h-56 flex-col gap-px overflow-y-auto">
          {preview.items.map((item) => (
            <li
              key={`${item.target_name}\u0000${item.detail}`}
              className="grid grid-cols-[minmax(0,1fr)_64px] items-center gap-3 rounded-md px-1.5 py-1"
            >
              <div className="min-w-0">
                <div className="truncate text-ui text-foreground" title={item.label}>
                  {item.label}
                  <span className="text-muted-foreground"> · {item.target_name}</span>
                </div>
                <div className="truncate text-fine text-muted-foreground" title={item.detail}>
                  {item.detail}
                  {item.in_use.length > 0 && (
                    <span className="text-primary-ink"> · {t("reclaim.clean.inUse", { reasons: item.in_use.join(", ") })}</span>
                  )}
                </div>
              </div>
              <span className="tnum text-right font-mono text-fine text-soft-foreground">{item.size}</span>
            </li>
          ))}
          {preview.more > 0 && <li className="px-1.5 py-1 text-fine text-muted-foreground">{t("reclaim.clean.andMore", { count: preview.more })}</li>}
        </ul>
      )}
      {preview.refused.length > 0 && (
        <details
          open={preview.refused.some((r) => r.confirm !== null)}
          className={`px-0.5 text-fine text-muted-foreground ${compact ? "" : "mt-1.5"}`}
        >
          <summary className="cursor-default select-none">
            {t("reclaim.clean.stay", { count: preview.refused.length + preview.refused_more })}
          </summary>
          <ul className="mt-1 flex flex-col gap-0.5">
            {preview.refused.map((r, i) => (
              <li key={`${i}\u0000${r.target_name}\u0000${r.label}\u0000${r.reason}`} className="flex items-center gap-2">
                <span className="min-w-0 truncate">
                  {r.label} · {r.target_name}
                </span>
                <span className="ml-auto shrink-0 text-soft-foreground">{r.reason}</span>
                {r.confirm && !moving && (
                  <Button size="sm" onClick={() => r.confirm && setAsking({ label: r.label, confirm: r.confirm })}>
                    {t("reclaim.clean.moveAnywayAsk")}
                  </Button>
                )}
              </li>
            ))}
            {preview.refused_more > 0 && <li>{t("reclaim.clean.andMore", { count: preview.refused_more })}</li>}
          </ul>
        </details>
      )}
      {asking && !moving && (
        <div className="rise mt-1.5 flex flex-col gap-1.5 rounded-sm bg-accent px-2 py-1.5">
          <p className="text-ui text-foreground [text-wrap:pretty]">{t("reclaim.clean.askTitle", { label: asking.label })}</p>
          <ul className="flex flex-col text-fine text-foreground">
            {asking.confirm.reasons.map((reason) => (
              <li key={reason}>{reason}</li>
            ))}
          </ul>
          <p className="text-fine text-soft-foreground [text-wrap:pretty]">{t("reclaim.clean.askBody")}</p>
          <div className="flex justify-end gap-1.5">
            <Button size="sm" onClick={() => setAsking(null)} autoFocus>
              {t("reclaim.clean.keep")}
            </Button>
            <Button size="sm" variant="destructive" onClick={() => confirmInUse(asking.confirm)}>
              {t("reclaim.clean.moveAnyway")}
            </Button>
          </div>
        </div>
      )}
      {compact && (
        <p className="mt-1 px-0.5 text-fine text-muted-foreground [text-wrap:pretty]" title={preview.trash_dir || undefined}>
          {preview.count === 0 ? t("reclaim.clean.nothingMoves") : preview.note}
        </p>
      )}
      <div className="mt-2 flex items-center justify-end gap-1.5">
        {!compact && (
          <span className="mr-auto truncate px-0.5 text-fine text-muted-foreground" title={preview.trash_dir || undefined}>
            {preview.count === 0 ? t("reclaim.clean.nothingMoves") : preview.note}
          </span>
        )}
        {moving ? (
          <span className="text-soft-foreground">{t("reclaim.clean.moving")}</span>
        ) : (
          <>
            <Button onClick={onClose}>{t("reclaim.clean.cancel")}</Button>
            {preview.count > 0 && (
              <Button variant="soft" icon={<Icon.Disk />} onClick={() => move(preview)} autoFocus>
                {t("reclaim.clean.move", { size: preview.size })}
              </Button>
            )}
          </>
        )}
      </div>
    </Sheet>
  );
}

function Sheet({ children }: { children: React.ReactNode }) {
  return <div className="rise rounded-sm bg-muted px-2 py-2 text-meta">{children}</div>;
}

/** The result of a clean or restore, until dismissed. */
export function ResultNote({ result, onDismiss }: { result: ReclaimResult; onDismiss: () => void }) {
  const { t } = useT();
  const tone =
    result.result === "done" ? "text-success-ink" : result.result === "partial" ? "text-primary-ink" : "text-soft-foreground";
  return (
    <div className="rise flex items-center gap-1.5 rounded-sm bg-muted px-2 py-1.5 text-meta">
      <span className="mr-auto flex min-w-0 flex-col [text-wrap:pretty]">
        <span className={`inline-flex items-center gap-1 ${tone}`}>
          {result.result === "done" && <Icon.Check />}
          {result.message}
        </span>
        {result.accounting && <span className="tnum text-fine text-muted-foreground">{result.accounting}</span>}
      </span>
      <Button size="sm" onClick={onDismiss}>
        {t("reclaim.clean.dismiss")}
      </Button>
    </div>
  );
}

const CLASS_DOT: Record<SpaceClass, string> = {
  safe: "bg-success",
  review: "bg-primary",
  elsewhere: "bg-level-ok",
};

/** A class in words with its colour on a 6 px square only (no pills). */
export function ClassTag({ cls, label }: { cls: SpaceClass; label: string }) {
  return (
    <span className="inline-flex shrink-0 items-center gap-1 text-fine text-muted-foreground">
      <span aria-hidden className={`size-1.5 rounded-[1px] ${CLASS_DOT[cls]}`} />
      {label}
    </span>
  );
}

/** Colour class for a 6 px bar or a map block of `cls`. */
export function classFill(cls: SpaceClass): string {
  return CLASS_DOT[cls];
}
