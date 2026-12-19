import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "../components/icons";
import { Dialog, DialogWarning } from "../components/Dialog";
import { GroupTile } from "../components/groups";
import { Button, Checkbox, Notice, SkeletonRows, Spinner } from "../components/ui";
import { useReclaimEvents } from "../hooks/useSpace";
import { useT } from "../i18n";
import { copyText, previewOwnerCommand, runOwnerCommand, spaceSizeLabel, spaceTarget } from "../lib/ipc";
import type { ItemRow, OwnerPreview, OwnerResult, ReclaimResult, SpacePayload, TargetDetail } from "../types";
import { ClassTag, CleanDialog, ResultNote } from "./ReclaimClean";
import { Crumbs, PageHead } from "./ReclaimHead";
import { Paths, ViaTag } from "./ReclaimRows";

/**
 * One Reclaim target opened up: what it is, what happens when it goes, its items
 * (pick some, move them to the Trash through the dry-run sheet), or, for targets owned
 * by another tool, where to clean them; three of those owner commands Yardmaster can run
 * after showing what they remove. All words and sizes come from Rust.
 */
export function ReclaimTarget({
  id,
  space,
  onBack,
  onGroup,
  onChanged,
}: {
  id: string;
  /** For the breadcrumb (the target's group). */
  space: SpacePayload;
  onBack: () => void;
  onGroup: (id: string) => void;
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

  // The breadcrumb comes from the overview payload; the page itself from `spaceTarget`.
  const group = space.groups.find((g) => g.targets.some((row) => row.id === id));
  const name = detail?.row.name ?? group?.targets.find((row) => row.id === id)?.name ?? id;
  const crumbs = (
    <Crumbs
      parts={[
        { label: t("reclaim.group.all"), onClick: onBack },
        ...(group ? [{ label: group.label, onClick: () => onGroup(group.id) }] : []),
        { label: name },
      ]}
    />
  );

  if (error && !detail) {
    return (
      <>
        {crumbs}
        <Notice
          tone="destructive"
          action={
            <Button size="sm" variant="secondary" onClick={() => void load()}>
              {t("reclaim.view.retry")}
            </Button>
          }
        >
          {error}
        </Notice>
      </>
    );
  }
  if (!detail) {
    return (
      <>
        {crumbs}
        <div className="card p-4">
          <SkeletonRows count={5} />
        </div>
      </>
    );
  }

  const { row, handoff } = detail;
  const movable = detail.items.filter((i) => i.movable);
  const safeMovable = movable.filter((i) => i.class === "safe");
  const selectable = movable.length > 0;
  const allPicked = movable.length > 0 && movable.every((i) => picked.has(i.path));

  return (
    <>
      {crumbs}
      <PageHead
        tile={<GroupTile id={row.group} size="lg" />}
        title={row.name}
        sub={
          <>
            <span className="tnum font-mono text-soft-foreground">{row.size}</span>
            {row.meta ? ` · ${row.meta}` : ""}
          </>
        }
      >
        <ClassTag cls={row.class} label={row.class_label} />
        {row.via && <ViaTag via={row.via} />}
      </PageHead>

      <dl className="card grid grid-cols-2 gap-x-5 gap-y-3 p-4 text-ui text-soft-foreground [text-wrap:pretty] @max-[700px]/reclaim:grid-cols-1">
        <div>
          <dt className="pb-0.5 text-meta text-muted-foreground">{t("reclaim.target.whatItIs")}</dt>
          <dd>{detail.about}</dd>
        </div>
        <div>
          <dt className="pb-0.5 text-meta text-muted-foreground">{t("reclaim.target.whenItGoes")}</dt>
          <dd>{detail.after}</dd>
        </div>
        {detail.roots.length > 0 && (
          <div className="col-span-full">
            <dt className="pb-0.5 text-meta text-muted-foreground">{t("reclaim.target.where")}</dt>
            <dd className="font-mono text-meta break-all text-soft-foreground">{detail.roots.join(", ")}</dd>
          </div>
        )}
      </dl>

      {error && <Notice tone="destructive">{error}</Notice>}

      {detail.busy && (
        <Notice tone="warning" icon={<Icon.Clock />}>
          {detail.busy}
        </Notice>
      )}

      {handoff && (
        <section className="card flex flex-col gap-2.5 p-4" aria-label={t("reclaim.growth.elsewhere")}>
          <div className="flex items-center gap-2.5">
            <ClassTag cls="elsewhere" label={t("reclaim.growth.elsewhere")} />
            {handoff.app && <span className="text-meta text-muted-foreground">{t("reclaim.target.managedBy", { app: handoff.app })}</span>}
          </div>
          <p className="text-ui text-soft-foreground [text-wrap:pretty]">{handoff.how}</p>
          {handoff.command && (
            <div className="flex min-w-0 items-center gap-2 rounded-md bg-muted py-1.5 pr-1.5 pl-3">
              <span aria-hidden className="shrink-0 font-mono text-meta text-muted-foreground">
                $
              </span>
              <code className="min-w-0 flex-1 truncate font-mono text-meta text-foreground" title={handoff.command}>
                {handoff.command}
              </code>
              <Button
                size="xs"
                variant="ghost"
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
                  size="xs"
                  variant="secondary"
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
          {ownerResult && <OwnerNote result={ownerResult} onDismiss={() => setOwnerResult(null)} />}
        </section>
      )}

      {result && <ResultNote result={result} onDismiss={() => setResult(null)} />}

      {detail.items.length > 0 && (
        <section className="card flex flex-col px-2 pt-3 pb-2" aria-label={t("reclaim.target.items")}>
          <div className="flex flex-wrap items-center gap-1.5 px-2 pb-1.5">
            <h3 className="mr-1 text-title font-strong tracking-[-0.01em] text-foreground">{t("reclaim.target.items")}</h3>
            {movable.length > 0 && (
              <span className="tnum font-mono text-fine text-muted-foreground">{t("reclaim.target.selected", { count: chosen.length })}</span>
            )}
            <span className="flex-1" />
            {movable.length > 0 && (
              <>
                {/* A review target has no safe items: the user picks each, or all of them on purpose. */}
                {safeMovable.length > 0 ? (
                  <Button size="xs" variant="ghost" disabled={cleaning} onClick={() => setPicked(new Set(safeMovable.map((i) => i.path)))}>
                    {t("reclaim.target.selectAllSafe")}
                  </Button>
                ) : (
                  <Button size="xs" variant="ghost" disabled={cleaning || allPicked} onClick={() => setPicked(new Set(movable.map((i) => i.path)))}>
                    {t("reclaim.target.selectAll")}
                  </Button>
                )}
                <Button size="xs" variant="ghost" disabled={cleaning || picked.size === 0} onClick={() => setPicked(new Set())}>
                  {t("reclaim.target.selectNone")}
                </Button>
              </>
            )}
          </div>
          <ul className="flex flex-col">
            {detail.items.map((item) => {
              const on = picked.has(item.path);
              return (
                <li key={item.path}>
                  <div
                    onClick={(e) => {
                      // The row ticks its box; its own buttons (the box, Show paths) do their own thing.
                      if (!item.movable || cleaning || (e.target as HTMLElement).closest("button")) return;
                      toggle(item.path);
                    }}
                    className={`flex items-center gap-2.5 rounded-md px-2 py-1.5 transition-colors duration-[var(--dur)] ease-out-quick ${
                      item.movable ? "cursor-pointer hover:bg-accent" : ""
                    } ${on ? "bg-selected hover:bg-selected" : ""}`}
                  >
                    {selectable && (
                      <span className="flex w-4 shrink-0 items-center">
                        {item.movable ? (
                          <Checkbox checked={on} disabled={cleaning} label={item.label} onChange={() => toggle(item.path)} />
                        ) : (
                          <span className="inline-flex text-muted-foreground" title={item.keep ?? undefined}>
                            <LockGlyph />
                          </span>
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
                        {item.paths.length > 1 && (
                          <button
                            type="button"
                            aria-expanded={shown.has(item.path)}
                            onClick={() => togglePaths(item.path)}
                            className="shrink-0 rounded-xs text-fine text-primary-ink hover:underline"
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
                      {item.keep && <span className="truncate text-fine font-medium text-soft-foreground">{item.keep}</span>}
                    </span>
                    {item.movable && item.class !== row.class && <ClassTag cls={item.class} label={item.class_label} />}
                    <span className="shrink-0 text-right text-fine text-muted-foreground">
                      {item.age}
                      {item.frees && <span className="block">{item.frees}</span>}
                    </span>
                    <span className="tnum w-16 shrink-0 text-right font-mono text-meta text-foreground">{item.size}</span>
                  </div>
                </li>
              );
            })}
          </ul>
          {detail.more > 0 && <p className="px-2 pt-1 text-fine text-muted-foreground">{t("reclaim.target.moreHidden", { count: detail.more })}</p>}
        </section>
      )}

      {movable.length > 0 && (
        <div className="glass sticky bottom-0 z-10 flex items-center gap-3 rounded-lg py-2.5 pr-2.5 pl-4">
          <p className="min-w-0 flex-1 truncate text-meta text-muted-foreground">
            <span className="tnum font-medium text-foreground">
              {chosen.length > 0 && chosenSize
                ? t("reclaim.target.pickedSize", { count: chosen.length, size: chosenSize })
                : t("reclaim.room.picked", { count: chosen.length })}
            </span>
            {` · ${t("reclaim.room.confirmNote")}`}
          </p>
          <Button variant="primary" size="sm" disabled={chosen.length === 0} onClick={() => setCleaning(true)}>
            {chosen.length === 0 || !chosenSize ? t("reclaim.room.moveNone") : t("reclaim.room.move", { size: chosenSize })}
          </Button>
        </div>
      )}

      {cleaning && (
        <CleanDialog
          selection={{ kind: "items", items: chosen.map((p) => ({ target: p.target, path: p.path })) }}
          context={t("reclaim.target.pickedContext", { name: row.name, count: chosen.length })}
          onClose={() => setCleaning(false)}
          onDone={(r) => {
            setCleaning(false);
            setResult(r);
            setPicked(new Set());
            void load();
            onChanged();
          }}
        />
      )}

      {running && handoff && (
        <OwnerDialog
          target={id}
          app={handoff.app}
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
    </>
  );
}

/** Kept: an item that cannot be ticked (its reason sits under its name). */
function LockGlyph() {
  return (
    <svg aria-hidden width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
      <rect x="3.5" y="7" width="9" height="6.5" rx="1.5" />
      <path d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2" />
    </svg>
  );
}

/**
 * The dry run of an owner's command: the exact command line, what it removes (or the
 * store it prunes), and that none of it goes to the Trash. Run sends the plan id back
 * (with the ticked ids when the command `picks`, runtimes); Rust checks it again
 * before anything runs. Cancel has the focus: nothing here can be put back.
 */
function OwnerDialog({
  target,
  app,
  onClose,
  onDone,
}: {
  target: string;
  app: string | null;
  onClose: () => void;
  onDone: (result: OwnerResult) => void;
}) {
  const { t } = useT();
  const cancel = useRef<HTMLButtonElement>(null);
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

  const title = app ? t("reclaim.owner.titleApp", { app }) : t("reclaim.owner.title");

  if (state.phase === "loading") {
    return (
      <Dialog
        title={title}
        icon={<Icon.Terminal />}
        size="lg"
        onClose={onClose}
        initialFocus={cancel}
        footer={
          <Button buttonRef={cancel} variant="ghost" onClick={onClose}>
            {t("reclaim.clean.cancel")}
          </Button>
        }
      >
        <p className="flex items-center gap-2 text-ui text-muted-foreground">
          <Spinner />
          {t("reclaim.target.asking")}
        </p>
      </Dialog>
    );
  }
  if (state.phase === "failed") {
    return (
      <Dialog
        title={title}
        icon={<Icon.Terminal />}
        size="lg"
        onClose={onClose}
        initialFocus={cancel}
        footer={
          <Button buttonRef={cancel} variant="secondary" onClick={onClose}>
            {t("reclaim.clean.close")}
          </Button>
        }
      >
        <Notice tone="destructive">{state.message}</Notice>
      </Dialog>
    );
  }

  const { preview } = state;
  const busy = state.phase === "running";
  const pickReady = ticked.size > 0 && tickedSize !== "";
  const runLabel = preview.picks
    ? pickReady
      ? t("reclaim.target.deleteTicked", { count: ticked.size, size: tickedSize })
      : t("reclaim.target.tickToDelete")
    : preview.items.length > 0
      ? t("reclaim.target.delete", { size: preview.total })
      : t("reclaim.target.runShort");

  return (
    <Dialog
      title={title}
      description={t("reclaim.owner.description")}
      icon={<Icon.Terminal />}
      tone="destructive"
      role="alertdialog"
      size="lg"
      locked={busy}
      onClose={onClose}
      initialFocus={cancel}
      note={preview.note}
      footer={
        <>
          <Button buttonRef={cancel} variant="ghost" disabled={busy} onClick={onClose}>
            {t("reclaim.clean.cancel")}
          </Button>
          {preview.ready && (
            <Button
              variant="destructive-solid"
              icon={<Icon.Terminal />}
              busy={busy}
              disabled={preview.picks && !pickReady}
              onClick={() => run(preview)}
            >
              {busy ? t("reclaim.target.running") : runLabel}
            </Button>
          )}
        </>
      }
    >
      <div className="flex flex-col gap-3">
        <div className="flex min-w-0 items-center gap-2 rounded-md bg-muted px-3 py-2">
          <span aria-hidden className="shrink-0 font-mono text-meta text-muted-foreground">
            $
          </span>
          <code className="min-w-0 flex-1 font-mono text-meta break-all text-foreground">{preview.command}</code>
        </div>
        {preview.items.length > 0 && (
          <div className="flex flex-col gap-1">
            <p className="text-meta text-muted-foreground">
              {preview.picks ? t("reclaim.owner.pick") : t("reclaim.owner.removes", { count: preview.items.length })}
            </p>
            <ul className="scroll flex max-h-60 flex-col gap-px overflow-y-auto rounded-md bg-muted p-1">
              {preview.items.map((item) => {
                const on = ticked.has(item.id);
                const canPick = preview.picks && !item.blocked;
                return (
                  <li key={`${item.id}\u0000${item.path ?? ""}`}>
                    <div
                      onClick={(e) => {
                        if (!canPick || busy || (e.target as HTMLElement).closest("button")) return;
                        toggle(item.id);
                      }}
                      className={`flex items-center gap-3 rounded-sm px-2 py-1.5 ${canPick ? "cursor-pointer hover:bg-accent" : ""} ${
                        on ? "bg-selected hover:bg-selected" : ""
                      }`}
                    >
                      {preview.picks && (
                        <span className="flex w-4 shrink-0 items-center">
                          {canPick ? (
                            <Checkbox checked={on} disabled={busy} label={item.label} onChange={() => toggle(item.id)} />
                          ) : (
                            <span className="inline-flex text-muted-foreground">
                              <LockGlyph />
                            </span>
                          )}
                        </span>
                      )}
                      <span className="flex min-w-0 flex-1 flex-col">
                        <span className="truncate text-ui text-foreground" title={item.label}>
                          {item.label}
                        </span>
                        {item.blocked && (
                          <span className="truncate text-fine font-medium text-warning-ink" title={item.blocked}>
                            {item.blocked}
                          </span>
                        )}
                        {!item.blocked && item.note && (
                          <span className="truncate text-fine text-muted-foreground" title={item.note}>
                            {item.note}
                          </span>
                        )}
                        {item.path && (
                          <span className="truncate font-mono text-fine text-muted-foreground" title={item.path}>
                            {item.path}
                          </span>
                        )}
                      </span>
                      <span className="tnum w-16 shrink-0 text-right font-mono text-meta text-soft-foreground">{item.size}</span>
                    </div>
                  </li>
                );
              })}
            </ul>
          </div>
        )}
        {preview.store && (
          <p className="flex items-baseline gap-2 text-meta">
            <span className="min-w-0 truncate text-soft-foreground" title={preview.store}>
              {t("reclaim.target.store", { store: preview.store })}
            </span>
            <span className="tnum ml-auto shrink-0 font-mono text-fine text-soft-foreground">{t("reclaim.growth.now", { size: preview.total })}</span>
          </p>
        )}
        <DialogWarning>{t("reclaim.owner.notTrash")}</DialogWarning>
      </div>
    </Dialog>
  );
}

/** A finished owner command, with the end of its output when it printed any. */
function OwnerNote({ result, onDismiss }: { result: OwnerResult; onDismiss: () => void }) {
  const { t } = useT();
  const tone =
    result.result === "done" ? "primary" : result.result === "partial" ? "warning" : result.result === "failed" ? "destructive" : "info";
  return (
    <Notice
      tone={tone}
      {...(result.result === "done" ? { icon: <Icon.Check /> } : {})}
      action={
        <Button size="xs" variant="ghost" onClick={onDismiss}>
          {t("reclaim.clean.dismiss")}
        </Button>
      }
    >
      <span className="[text-wrap:pretty]">{result.message}</span>
      {result.output && (
        <details className="mt-1 text-fine text-muted-foreground">
          <summary className="cursor-default select-none">{t("reclaim.target.output")}</summary>
          <pre className="mt-1 font-mono break-all whitespace-pre-wrap">{result.output}</pre>
        </details>
      )}
    </Notice>
  );
}
