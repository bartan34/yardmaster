import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "../components/icons";
import { Button, SectionLabel, SkeletonRows } from "../components/ui";
import { useReclaimEvents } from "../hooks/useSpace";
import { useT } from "../i18n";
import { copyText, previewOwnerCommand, runOwnerCommand, spaceSizeLabel, spaceTarget } from "../lib/ipc";
import type { ItemRow, OwnerPreview, OwnerResult, ReclaimResult, TargetDetail } from "../types";
import { CleanSheet, ClassTag, ResultNote } from "./ReclaimClean";
import { Paths, ViaTag } from "./ReclaimRows";

/**
 * One Reclaim target opened up: what it is, what happens when it goes, its items
 * (pick some, move them to the Trash through the dry-run sheet), or, for targets owned
 * by another tool, where to clean them; three of those owner commands Yardmaster can run
 * after showing what they remove. All words and sizes come from Rust.
 */
export function ReclaimTarget({
  id,
  onBack,
  onChanged,
}: {
  id: string;
  onBack: () => void;
  onChanged: () => void;
}) {
  const { t } = useT();
  const [detail, setDetail] = useState<TargetDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [cleaning, setCleaning] = useState(false);
  const [result, setResult] = useState<ReclaimResult | null>(null);
  const [copied, setCopied] = useState(false);
  const [running, setRunning] = useState(false);
  const [ownerResult, setOwnerResult] = useState<OwnerResult | null>(null);
  const [shown, setShown] = useState<ReadonlySet<string>>(new Set());

  // Only the newest request may set state, so a slow older answer never overwrites a newer one.
  const seq = useRef(0);

  const load = useCallback(() => {
    const mine = ++seq.current;
    setError(null);
    return spaceTarget(id)
      .then((d) => {
        if (seq.current === mine) setDetail(d);
      })
      .catch((e: unknown) => {
        if (seq.current === mine) setError(String(e));
      });
  }, [id]);

  useEffect(() => {
    setDetail(null);
    setPicked(new Set());
    setCleaning(false);
    setResult(null);
    setRunning(false);
    setOwnerResult(null);
    setError(null);
    void load();
    return () => {
      seq.current += 1;
    };
  }, [id, load]);

  // A clean drops its items at once; the targeted scan behind it, or any other scan,
  // brings the measured sizes. The page keeps showing what it has meanwhile.
  const again = useCallback(() => void load(), [load]);
  useReclaimEvents(again);

  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(timer);
  }, [copied]);

  const chosen: ItemRow[] = useMemo(
    () => (detail ? detail.items.filter((i) => i.movable && picked.has(i.path)) : []),
    [detail, picked],
  );

  // The size of the picked items is worded in Rust, like every other size on the page.
  const chosenBytes = useMemo(() => chosen.reduce((n, i) => n + i.bytes, 0), [chosen]);
  const [chosenSize, setChosenSize] = useState("");
  useEffect(() => {
    let cancelled = false;
    if (chosenBytes === 0) {
      setChosenSize("");
      return;
    }
    spaceSizeLabel(chosenBytes)
      .then((label) => {
        if (!cancelled) setChosenSize(label);
      })
      .catch(() => {
        if (!cancelled) setChosenSize("");
      });
    return () => {
      cancelled = true;
    };
  }, [chosenBytes]);

  const togglePaths = (path: string) =>
    setShown((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });

  const toggle = (path: string) =>
    setPicked((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });

  const back = (
    <Button size="sm" icon={<span className="inline-flex rotate-180"><Icon.Chevron open={false} /></span>} onClick={onBack}>
      {t("reclaim.group.all")}
    </Button>
  );

  if (error && !detail) {
    return (
      <div className="flex flex-col items-start gap-2 px-3 py-2">
        {back}
        <p className="text-meta text-destructive-ink [text-wrap:pretty]">{error}</p>
        <Button size="sm" onClick={() => void load()}>
          {t("reclaim.view.retry")}
        </Button>
      </div>
    );
  }
  if (!detail) {
    return (
      <div className="px-3 py-2">
        {back}
        <SkeletonRows count={5} />
      </div>
    );
  }

  const { row, handoff } = detail;
  const movable = detail.items.filter((i) => i.movable);
  const safeMovable = movable.filter((i) => i.class === "safe");
  const selectable = movable.length > 0;

  return (
    <div className="flex flex-col gap-3 px-3 py-2">
      <div className="flex flex-col gap-1.5">
        <div>{back}</div>
        <div className="flex items-baseline gap-2">
          <h2 className="min-w-0 truncate text-title font-semibold text-foreground" title={row.name}>
            {row.name}
          </h2>
          <ClassTag cls={row.class} label={row.class_label} />
          {row.via && <ViaTag via={row.via} />}
          <span className="tnum ml-auto shrink-0 font-mono text-ui text-foreground">{row.size}</span>
        </div>
        <p className="text-meta text-muted-foreground [text-wrap:pretty]">{row.meta}</p>
      </div>

      <div className="flex flex-col gap-2 text-meta text-soft-foreground [text-wrap:pretty]">
        <p>{detail.about}</p>
        <p className="rounded-sm bg-muted px-2 py-1.5">
          <span className="font-medium text-foreground">{t("reclaim.overview.whenItGoes")} </span>
          {detail.after}
        </p>
      </div>

      {error && <p className="text-meta text-destructive-ink [text-wrap:pretty]">{error}</p>}

      {detail.busy && (
        <p className="flex items-start gap-1.5 text-meta text-primary-ink [text-wrap:pretty]">
          <span className="mt-px shrink-0">
            <Icon.Clock />
          </span>
          {detail.busy}
        </p>
      )}

      {handoff && (
        <div className="flex flex-col gap-1.5">
          <p className="text-meta text-soft-foreground [text-wrap:pretty]">{handoff.how}</p>
          {handoff.command && (
            <div className="flex items-center gap-2 rounded-sm bg-muted px-2 py-1">
              <code className="min-w-0 flex-1 truncate font-mono text-meta text-foreground" title={handoff.command}>
                {handoff.command}
              </code>
              <Button
                size="sm"
                icon={copied ? <Icon.Check /> : <Icon.Copy />}
                onClick={() => {
                  const command = handoff.command;
                  if (command) {
                    void copyText(command)
                      .then(() => setCopied(true))
                      .catch((e: unknown) => setError(String(e)));
                  }
                }}
              >
                {copied ? t("reclaim.target.copied") : t("reclaim.target.copy")}
              </Button>
              {handoff.runnable && (
                <Button
                  size="sm"
                  icon={<Icon.Terminal />}
                  disabled={running}
                  onClick={() => {
                    setOwnerResult(null);
                    setRunning(true);
                  }}
                >
                  {t("reclaim.target.run")}
                </Button>
              )}
            </div>
          )}
          {handoff.app && <p className="text-fine text-muted-foreground">{t("reclaim.target.managedBy", { app: handoff.app })}</p>}
          {running && (
            <OwnerSheet
              target={id}
              onClose={() => setRunning(false)}
              onDone={(r) => {
                setRunning(false);
                setOwnerResult(r);
                if (r.result !== "refused") {
                  void load();
                  onChanged();
                }
              }}
            />
          )}
          {ownerResult && <OwnerNote result={ownerResult} onDismiss={() => setOwnerResult(null)} />}
        </div>
      )}

      {result && (
        <ResultNote result={result} onDismiss={() => setResult(null)} />
      )}

      {detail.items.length > 0 && (
        <section>
          <div className="-mx-2.5">
            <SectionLabel
              trailing={
                movable.length > 0 ? (
                  <span className="tnum font-mono text-fine text-muted-foreground">{t("reclaim.target.selected", { count: chosen.length })}</span>
                ) : undefined
              }
            >
              {t("reclaim.target.items")}
            </SectionLabel>
          </div>
          {movable.length > 0 && (
            <div className="flex items-center gap-1 pb-1">
              {/* A review target has no safe items: the user picks each, or all of them on purpose. */}
              {safeMovable.length > 0 ? (
                <Button size="sm" disabled={cleaning} onClick={() => setPicked(new Set(safeMovable.map((i) => i.path)))}>
                  {t("reclaim.target.selectAllSafe")}
                </Button>
              ) : (
                <Button size="sm" disabled={cleaning} onClick={() => setPicked(new Set(movable.map((i) => i.path)))}>
                  {t("reclaim.target.selectAll")}
                </Button>
              )}
              <Button size="sm" disabled={cleaning || picked.size === 0} onClick={() => setPicked(new Set())}>
                {t("reclaim.target.selectNone")}
              </Button>
            </div>
          )}
          <ul className="flex flex-col">
            {detail.items.map((item) => (
              <li key={item.path}>
                <label
                  className={`flex items-center gap-2 rounded-sm px-1 py-1 focus-within:bg-muted hover:bg-muted ${
                    item.movable ? "cursor-pointer" : ""
                  }`}
                >
                  {selectable && (
                    <span className="flex w-4 shrink-0 items-center">
                      {item.movable && (
                        <input
                          type="checkbox"
                          className="size-3.5 accent-[var(--primary)]"
                          checked={picked.has(item.path)}
                          disabled={cleaning}
                          onChange={() => toggle(item.path)}
                        />
                      )}
                    </span>
                  )}
                  <span className="flex min-w-0 flex-1 flex-col">
                    <span className="truncate text-ui text-foreground" title={item.label}>
                      {item.label}
                    </span>
                    <span className="flex min-w-0 items-baseline gap-1.5">
                      <span className="truncate text-fine text-muted-foreground" title={item.detail}>
                        {item.detail}
                      </span>
                      {/* A button inside the label does not tick the box. */}
                      {item.paths.length > 1 && (
                        <button
                          type="button"
                          aria-expanded={shown.has(item.path)}
                          onClick={() => togglePaths(item.path)}
                          className="shrink-0 rounded-sm text-fine text-primary-ink hover:underline"
                        >
                          {shown.has(item.path) ? t("reclaim.target.hidePaths") : t("reclaim.target.showPaths")}
                        </button>
                      )}
                    </span>
                    {shown.has(item.path) && <Paths paths={item.paths} />}
                    {item.note && (
                      <span className="truncate text-fine text-muted-foreground" title={item.note}>
                        {item.note}
                      </span>
                    )}
                    {item.keep && <span className="truncate text-fine text-primary-ink">{item.keep}</span>}
                  </span>
                  <span className="shrink-0 text-right text-fine text-muted-foreground">
                    {item.age}
                    {item.frees && <span className="block">{item.frees}</span>}
                  </span>
                  <span className="tnum w-16 shrink-0 text-right font-mono text-meta text-foreground">{item.size}</span>
                </label>
              </li>
            ))}
          </ul>
          {detail.more > 0 && (
            <p className="px-1 pt-1 text-fine text-muted-foreground">{t("reclaim.target.moreHidden", { count: detail.more })}</p>
          )}
        </section>
      )}

      {detail.roots.length > 0 && (
        <p className="text-fine text-muted-foreground [text-wrap:pretty]">
          {t("reclaim.target.roots", { roots: detail.roots.join(", ") })}
        </p>
      )}

      {movable.length > 0 && (
        <div className="sticky bottom-0 -mx-3 border-t border-border bg-background px-3 py-2">
          {cleaning ? (
            <CleanSheet
              selection={{
                kind: "items",
                items: chosen.map((p) => ({ target: p.target, path: p.path })),
              }}
              onClose={() => setCleaning(false)}
              onDone={(r) => {
                setCleaning(false);
                setResult(r);
                setPicked(new Set());
                void load();
                onChanged();
              }}
            />
          ) : (
            <div className="flex items-center gap-3">
              <p className="min-w-0 flex-1 truncate text-fine text-muted-foreground">
                <span className="tnum text-soft-foreground">
                  {t("reclaim.room.picked", { count: chosen.length })}
                </span>
                {` · ${t("reclaim.room.confirmNote")}`}
              </p>
              <Button variant="accent" disabled={chosen.length === 0} onClick={() => setCleaning(true)}>
                {chosen.length === 0 || !chosenSize ? t("reclaim.room.moveNone") : t("reclaim.room.move", { size: chosenSize })}
              </Button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/**
 * The dry run of an owner's command: the exact command line, what it removes (or the
 * store it prunes), and that none of it goes to the Trash. Run sends the plan id back
 * (with the ticked ids when the command `picks`, runtimes); Rust checks it again
 * before anything runs.
 */
function OwnerSheet({
  target,
  onClose,
  onDone,
}: {
  target: string;
  onClose: () => void;
  onDone: (result: OwnerResult) => void;
}) {
  const { t } = useT();
  const [state, setState] = useState<
    | { phase: "loading" }
    | { phase: "ready"; preview: OwnerPreview }
    | { phase: "running"; preview: OwnerPreview }
    | { phase: "failed"; message: string }
  >({ phase: "loading" });
  // Runtimes start unticked: each is several GB to download again.
  const [ticked, setTicked] = useState<Set<string>>(() => new Set());
  // The label and the total it was made for: a label for an older tick set is never shown.
  const [sized, setSized] = useState<{ bytes: number; label: string }>({ bytes: 0, label: "" });
  const ready = state.phase === "ready" || state.phase === "running" ? state.preview : null;
  const tickedBytes = useMemo(
    () => (ready ? ready.items.filter((i) => ticked.has(i.id)).reduce((n, i) => n + i.bytes, 0) : 0),
    [ready, ticked],
  );
  useEffect(() => {
    let cancelled = false;
    if (tickedBytes === 0) {
      setSized({ bytes: 0, label: "" });
      return;
    }
    spaceSizeLabel(tickedBytes)
      .then((label) => {
        if (!cancelled) setSized({ bytes: tickedBytes, label });
      })
      .catch(() => {
        if (!cancelled) setSized({ bytes: tickedBytes, label: "" });
      });
    return () => {
      cancelled = true;
    };
  }, [tickedBytes]);
  const tickedSize = sized.bytes === tickedBytes ? sized.label : "";
  const toggle = (id: string) =>
    setTicked((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  useEffect(() => {
    let cancelled = false;
    setState({ phase: "loading" });
    setTicked(new Set());
    previewOwnerCommand(target)
      .then((preview) => {
        if (!cancelled) setState({ phase: "ready", preview });
      })
      .catch((e: unknown) => {
        if (!cancelled) setState({ phase: "failed", message: String(e) });
      });
    return () => {
      cancelled = true;
    };
  }, [target]);

  const run = (preview: OwnerPreview) => {
    setState({ phase: "running", preview });
    runOwnerCommand(preview.plan_id, preview.picks ? [...ticked] : undefined)
      .then(onDone)
      .catch((e: unknown) => onDone({ result: "refused", message: String(e), output: "" }));
  };

  if (state.phase === "loading") {
    return (
      <div className="rise rounded-sm bg-muted px-2 py-2 text-meta">
        <p className="px-0.5 text-muted-foreground">{t("reclaim.target.asking")}</p>
      </div>
    );
  }
  if (state.phase === "failed") {
    return (
      <div className="rise flex items-center gap-1.5 rounded-sm bg-muted px-2 py-2 text-meta">
        <p className="mr-auto px-0.5 text-destructive-ink [text-wrap:pretty]">{state.message}</p>
        <Button onClick={onClose}>{t("reclaim.clean.close")}</Button>
      </div>
    );
  }

  const { preview } = state;
  const busy = state.phase === "running";
  return (
    <div className="rise flex flex-col gap-1.5 rounded-sm bg-muted px-2 py-2 text-meta">
      <code className="break-all px-0.5 font-mono text-fine text-soft-foreground">{preview.command}</code>
      {preview.items.length > 0 && (
        <ul className="scroll flex max-h-48 flex-col gap-px overflow-y-auto">
          {preview.items.map((item) => (
            <li key={`${item.id}\u0000${item.path ?? ""}`}>
              <label
                className={`grid items-center gap-3 rounded-md px-1.5 py-1 ${
                  preview.picks ? "grid-cols-[16px_minmax(0,1fr)_64px]" : "grid-cols-[minmax(0,1fr)_64px]"
                } ${preview.picks && !item.blocked ? "cursor-pointer hover:bg-accent" : ""}`}
              >
                {preview.picks && (
                  <span className="flex w-4 items-center">
                    {!item.blocked && (
                      <input
                        type="checkbox"
                        className="size-3.5 accent-[var(--primary)]"
                        checked={ticked.has(item.id)}
                        disabled={busy}
                        onChange={() => toggle(item.id)}
                      />
                    )}
                  </span>
                )}
                <div className="min-w-0">
                  <div className="truncate text-ui text-foreground" title={item.label}>
                    {item.label}
                  </div>
                  {(item.blocked ?? item.note) && (
                    <div
                      className={`truncate text-fine ${item.blocked ? "text-primary-ink" : "text-muted-foreground"}`}
                      title={item.blocked ?? item.note ?? undefined}
                    >
                      {item.blocked ?? item.note}
                    </div>
                  )}
                  {item.path && (
                    <div className="truncate text-fine text-muted-foreground" title={item.path}>
                      {item.path}
                    </div>
                  )}
                </div>
                <span className="tnum text-right font-mono text-fine text-soft-foreground">{item.size}</span>
              </label>
            </li>
          ))}
        </ul>
      )}
      {preview.store && (
        <p className="flex items-baseline gap-2 px-0.5">
          <span className="min-w-0 truncate text-soft-foreground" title={preview.store}>
            {t("reclaim.target.store", { store: preview.store })}
          </span>
          <span className="tnum ml-auto shrink-0 font-mono text-fine text-soft-foreground">{t("reclaim.growth.now", { size: preview.total })}</span>
        </p>
      )}
      <p className="px-0.5 text-fine text-muted-foreground [text-wrap:pretty]">{preview.note}</p>
      <div className="flex items-center justify-end gap-1.5">
        {busy ? (
          <span className="text-soft-foreground">{t("reclaim.target.running")}</span>
        ) : (
          <>
            <Button onClick={onClose}>{t("reclaim.clean.cancel")}</Button>
            {preview.ready && preview.picks && (
              <Button
                variant="accent"
                icon={<Icon.Terminal />}
                onClick={() => run(preview)}
                disabled={ticked.size === 0 || !tickedSize}
              >
                {ticked.size === 0 || !tickedSize
                  ? t("reclaim.target.tickToDelete")
                  : t("reclaim.target.deleteTicked", { count: ticked.size, size: tickedSize })}
              </Button>
            )}
            {preview.ready && !preview.picks && (
              <Button variant="accent" icon={<Icon.Terminal />} onClick={() => run(preview)} autoFocus>
                {preview.items.length > 0 ? t("reclaim.target.delete", { size: preview.total }) : t("reclaim.target.runShort")}
              </Button>
            )}
          </>
        )}
      </div>
    </div>
  );
}

/** A finished owner command, with the end of its output when it printed any. */
function OwnerNote({ result, onDismiss }: { result: OwnerResult; onDismiss: () => void }) {
  const { t } = useT();
  const tone =
    result.result === "done"
      ? "text-success-ink"
      : result.result === "partial"
        ? "text-primary-ink"
        : result.result === "failed"
          ? "text-destructive-ink"
          : "text-soft-foreground";
  return (
    <div className="rise flex flex-col gap-1 rounded-sm bg-muted px-2 py-1.5 text-meta">
      <div className="flex items-center gap-1.5">
        <span className={`mr-auto inline-flex items-center gap-1 [text-wrap:pretty] ${tone}`}>
          {result.result === "done" && <Icon.Check />}
          {result.message}
        </span>
        <Button size="sm" onClick={onDismiss}>
          {t("reclaim.clean.dismiss")}
        </Button>
      </div>
      {result.output && (
        <details className="px-0.5 text-fine text-muted-foreground">
          <summary className="cursor-default select-none">{t("reclaim.target.output")}</summary>
          <pre className="mt-1 whitespace-pre-wrap break-all font-mono">{result.output}</pre>
        </details>
      )}
    </div>
  );
}
