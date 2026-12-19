import { useEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { Popover } from "../components/Floating";
import { Icon } from "../components/icons";
import { Button, Card, Notice, SkeletonRows, TextInput } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import { useT } from "../i18n";
import { auditSession } from "../lib/ipc";
import type { ActionRow, AuditPayload, SessionRow } from "../types";
import { sessionId } from "./HygieneSecrets";
import { TrashStage, useTrashMove } from "./HygieneTrash";

/** Rows shown in the session picker. */
const PICKER_ROWS = 50;

type AuditState =
  | { status: "idle" }
  | { status: "loading"; key: string }
  | { status: "done"; key: string; payload: AuditPayload }
  | { status: "error"; key: string; message: string };

/**
 * One session's audit in a card: the picker, a timeline strip of its actions (risky ones
 * taller and marked "!"), the counts, what is worth a look, every action, and the
 * commands, files, and URLs beside them. "Move to Trash…" stages inline (dry run first).
 */
export function Audit({
  sessions,
  target,
  onClearTarget,
  onMoved,
}: {
  sessions: SessionsState;
  target: { key: string; index: number } | null;
  onClearTarget: () => void;
  onMoved: () => void;
}) {
  const { data, error } = sessions;
  const [picked, setPicked] = useState<string | null>(target?.key ?? null);
  const [audit, setAudit] = useState<AuditState>({ status: "idle" });
  const [picking, setPicking] = useState(false);
  const pickerRef = useRef<HTMLButtonElement>(null);
  const reviewedKey = useRef<string | null>(null);
  const trash = useTrashMove(onMoved);
  const { t } = useT();

  useEffect(() => {
    if (target) setPicked(target.key);
  }, [target]);

  useEffect(() => {
    if (!picked) return;
    let cancelled = false;
    setAudit({ status: "loading", key: picked });
    auditSession(picked)
      .then((payload) => {
        if (!cancelled) setAudit({ status: "done", key: picked, payload });
      })
      .catch((e: unknown) => {
        if (!cancelled) setAudit({ status: "error", key: picked, message: String(e) });
      });
    return () => {
      cancelled = true;
    };
  }, [picked]);

  const rows = useMemo(() => data?.rows ?? [], [data]);
  const current = rows.find((r) => r.key === picked) ?? null;
  const title = audit.status === "done" ? audit.payload.title : (current?.display.title ?? t("hygiene.audit.pickShort"));
  const id = sessionId(picked);

  const choose = (key: string) => {
    trash.close();
    setPicked(key);
    setPicking(false);
    onClearTarget();
  };

  // Once the chat is in the Trash its audit is gone: Done clears the card.
  const moveDone = trash.flow.phase === "done" && trash.flow.result.result !== "nothing";
  const closeStage = () => {
    trash.close();
    if (moveDone && reviewedKey.current === picked) {
      setPicked(null);
      setAudit({ status: "idle" });
      onClearTarget();
    }
  };

  return (
    <section aria-labelledby="hy-audit" className="flex flex-col gap-3">
      <div className="min-w-0">
        <h2 id="hy-audit" className="text-heading font-strong tracking-[-0.01em] text-foreground">
          {t("hygiene.audit.title")}
        </h2>
        <p className="truncate text-meta text-muted-foreground">{t("hygiene.audit.meta")}</p>
      </div>
      <Card padding="none" className="@container">
        <div className="flex flex-wrap items-center gap-2 px-4 pt-3.5 pb-3">
          <Button
            buttonRef={pickerRef}
            variant="secondary"
            size="sm"
            trailing={<Icon.Chevron open={picking} />}
            onClick={() => setPicking((p) => !p)}
            aria-label={t("hygiene.audit.pickerLabel", { title })}
            className="max-w-full min-w-0"
          >
            <span className="truncate">{title}</span>
          </Button>
          {current && <span className="min-w-0 truncate text-meta text-muted-foreground">{[current.display.agent, current.display.project].join(" · ")}</span>}
          <span className="flex-1" />
          <Button
            size="sm"
            icon={<Icon.Trash />}
            disabled={!id || trash.open || audit.status !== "done"}
            onClick={() => {
              if (!id) return;
              reviewedKey.current = picked;
              trash.review([id], title);
            }}
            title={t("hygiene.group.archiveTitle")}
          >
            {t("hygiene.audit.trash")}
          </Button>
        </div>
        <Picker anchor={pickerRef} open={picking} onClose={() => setPicking(false)} rows={rows} picked={picked} error={data ? null : error} onPick={choose} />
        <div className="flex flex-col gap-3 px-4 pb-4">
          <TrashStage move={{ ...trash, close: closeStage }} />
          {audit.status === "idle" && <p className="py-4 text-center text-meta text-muted-foreground">{t("hygiene.audit.pick")}</p>}
          {audit.status === "loading" && <SkeletonRows count={3} />}
          {audit.status === "error" && <Notice tone="destructive">{audit.message}</Notice>}
          {audit.status === "done" && !moveDone && (
            <AuditDetail audit={audit.payload} highlight={target?.key === picked ? target.index : undefined} />
          )}
        </div>
      </Card>
    </section>
  );
}

function Picker({
  anchor,
  open,
  onClose,
  rows,
  picked,
  error,
  onPick,
}: {
  anchor: RefObject<HTMLButtonElement | null>;
  open: boolean;
  onClose: () => void;
  rows: SessionRow[];
  picked: string | null;
  error: string | null;
  onPick: (key: string) => void;
}) {
  const { t } = useT();
  const [query, setQuery] = useState("");
  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    const match = (r: SessionRow) =>
      !q || [r.display.title, r.display.prompt ?? "", r.display.project, r.display.agent].join(" ").toLowerCase().includes(q);
    return rows.filter(match);
  }, [rows, query]);
  return (
    <Popover anchor={anchor} open={open} onClose={onClose} label={t("hygiene.audit.sessions")} placement="bottom-start" width={460} className="flex flex-col gap-1.5 p-2">
      <TextInput
        type="search"
        size="sm"
        value={query}
        onChange={setQuery}
        label={t("hygiene.audit.find")}
        placeholder={t("hygiene.audit.placeholder")}
        icon={<Icon.Search />}
        autoFocus
      />
      {error && <Notice tone="destructive">{error}</Notice>}
      <ul className="scroll flex max-h-72 flex-col gap-px overflow-y-auto" aria-label={t("hygiene.audit.sessions")}>
        {visible.slice(0, PICKER_ROWS).map((r) => {
          const active = r.key === picked;
          return (
            <li key={r.key}>
              <button
                type="button"
                aria-pressed={active}
                onClick={() => onPick(r.key)}
                className={`grid w-full grid-cols-[minmax(0,1fr)_auto] items-center gap-3 rounded-md px-2.5 py-1.5 text-left ${
                  active ? "bg-selected" : "hover:bg-muted"
                }`}
              >
                <span className="min-w-0">
                  <span className="block truncate text-ui text-foreground">{r.display.title}</span>
                  <span className="block truncate text-fine text-muted-foreground">
                    {r.display.agent} · {r.display.project}
                  </span>
                </span>
                <span className="flex items-center gap-1.5 text-fine text-muted-foreground">
                  {r.display.active ?? ""}
                  {active && (
                    <span className="inline-flex text-primary-ink [&_svg]:h-3 [&_svg]:w-3">
                      <Icon.Check />
                      <span className="sr-only">{t("hygiene.audit.chosen")}</span>
                    </span>
                  )}
                </span>
              </button>
            </li>
          );
        })}
        {visible.length === 0 && <li className="px-2.5 py-2 text-meta text-muted-foreground">{t("hygiene.audit.noMatch")}</li>}
      </ul>
      {visible.length > PICKER_ROWS && (
        <p className="px-2.5 text-fine text-muted-foreground">{t("hygiene.audit.showing", { shown: PICKER_ROWS, total: visible.length })}</p>
      )}
    </Popover>
  );
}

function AuditDetail({ audit, highlight }: { audit: AuditPayload; highlight?: number | undefined }) {
  const { t } = useT();
  const marked = useRef<HTMLLIElement>(null);
  useEffect(() => {
    marked.current?.scrollIntoView({ block: "center" });
  }, [audit, highlight]);
  const inRisky = audit.risky.some((a) => a.index === highlight);
  return (
    <div className="rise flex flex-col gap-3">
      <p className="truncate text-meta text-muted-foreground" title={audit.header}>
        {audit.header}
      </p>
      <Strip actions={audit.actions} />
      <dl className="flex flex-wrap gap-1.5">
        {audit.counts.map((s) => (
          <div key={s.label} className="flex items-baseline gap-1.5 rounded-md bg-muted px-2.5 py-1">
            <dt className="text-fine text-muted-foreground">{s.label}</dt>
            <dd className="tnum font-mono text-meta text-foreground">{s.value}</dd>
          </div>
        ))}
      </dl>
      <div className="grid grid-cols-1 items-start gap-4 @3xl:grid-cols-[minmax(0,1fr)_260px]">
        <div className="flex min-w-0 flex-col gap-1">
          {audit.risky.length > 0 && (
            <Group title={t("hygiene.audit.worth")} count={audit.risky.length}>
              {audit.risky.map((a) => (
                <ActionLine key={a.key} action={a} highlighted={a.index === highlight} innerRef={a.index === highlight ? marked : undefined} />
              ))}
            </Group>
          )}
          <Group title={t("hygiene.audit.allActions")} count={audit.actions.length} scroll>
            {audit.actions.map((a) => (
              <ActionLine
                key={a.key}
                action={a}
                highlighted={a.index === highlight}
                innerRef={a.index === highlight && !inRisky ? marked : undefined}
              />
            ))}
          </Group>
        </div>
        <div className="flex min-w-0 flex-col gap-1">
          <Side title={t("hygiene.audit.commands")} empty={t("hygiene.audit.noCommands")}>
            {audit.commands.map((c) => (
              <li key={c.text} className="flex items-baseline gap-2 py-0.5">
                <span className="tnum w-7 shrink-0 text-right font-mono text-fine text-muted-foreground">{c.count}×</span>
                <span className="min-w-0 break-all font-mono text-fine text-soft-foreground">{c.text}</span>
              </li>
            ))}
          </Side>
          <Paths title={t("hygiene.audit.filesWritten")} items={audit.files_written} />
          <Paths title={t("hygiene.audit.filesRead")} items={audit.files_read} />
          <Paths title={t("hygiene.audit.urls")} items={audit.urls} />
        </div>
      </div>
    </div>
  );
}

/** Minutes since midnight of `HH:MM`, or null. */
function minutes(time: string): number | null {
  const m = /^(\d{1,2}):(\d{2})$/.exec(time);
  return m ? Number(m[1]) * 60 + Number(m[2]) : null;
}

type StripKind = "risky" | "write" | "read";

function stripKind(a: ActionRow): StripKind {
  if (a.risks.length > 0) return "risky";
  return a.kind === "write" || a.kind === "edit" ? "write" : "read";
}

const STRIP_MARK: Record<StripKind, string> = {
  risky: "h-full w-[3px] bg-warning",
  write: "h-3/5 w-[2px] bg-chart-2",
  read: "h-2/5 w-[2px] bg-kind-3",
};

/**
 * Every timed action along the session, by clock time (a session that runs past midnight
 * keeps going right). Risky marks are full height with a "!" above; the legend names all
 * three, and the label lists the risky times.
 */
function Strip({ actions }: { actions: ActionRow[] }) {
  const { t } = useT();
  const marks: { key: string; at: number; kind: StripKind; time: string }[] = [];
  let day = 0;
  let prev = -1;
  for (const a of actions) {
    const m = minutes(a.time);
    if (m === null) continue;
    if (m + day < prev) day += 24 * 60;
    prev = m + day;
    marks.push({ key: a.key, at: prev, kind: stripKind(a), time: a.time });
  }
  const first = marks[0];
  const last = marks[marks.length - 1];
  if (!first || !last || marks.length < 2) return null;
  const span = Math.max(1, last.at - first.at);
  const x = (at: number) => (last.at === first.at ? 50 : ((at - first.at) / span) * 100);
  const risky = marks.filter((m) => m.kind === "risky").map((m) => m.time);
  const label = risky.length
    ? t("hygiene.audit.stripRisky", { count: risky.length, times: risky.join(", "), from: first.time, to: last.time })
    : t("hygiene.audit.strip", { count: marks.length, from: first.time, to: last.time });
  const mid = marks[Math.floor(marks.length / 2)];
  return (
    <div className="flex flex-col gap-1.5">
      <div role="img" aria-label={label} className="relative h-10 rounded-md bg-muted/60 px-2 shadow-[inset_0_0_0_1px_var(--border)]">
        <div className="absolute inset-x-2 top-3 bottom-1.5">
          {marks.map((m) => (
            <span key={m.key} className="absolute bottom-0 flex -translate-x-1/2 flex-col items-center" style={{ left: `${x(m.at)}%`, height: "100%" }}>
              {m.kind === "risky" && (
                <span aria-hidden className="absolute -top-3 font-mono text-badge font-strong leading-none text-warning-ink">
                  !
                </span>
              )}
              <span aria-hidden className={`mt-auto rounded-[1px] ${STRIP_MARK[m.kind]}`} />
            </span>
          ))}
        </div>
      </div>
      <div className="flex items-center justify-between gap-3 text-fine text-muted-foreground">
        <span className="tnum font-mono">{first.time}</span>
        {mid && mid !== first && mid !== last && <span className="tnum font-mono">{mid.time}</span>}
        <span className="tnum font-mono">{last.time}</span>
      </div>
      <div className="flex flex-wrap gap-x-4 gap-y-1 text-fine text-muted-foreground">
        <Legend mark="h-2 w-[2px] bg-kind-3">{t("hygiene.audit.legendRead")}</Legend>
        <Legend mark="h-2.5 w-[2px] bg-chart-2">{t("hygiene.audit.legendWrite")}</Legend>
        <Legend mark="h-3 w-[3px] bg-warning">{t("hygiene.audit.legendRisky")}</Legend>
      </div>
    </div>
  );
}

function Legend({ mark, children }: { mark: string; children: ReactNode }) {
  return (
    <span className="inline-flex items-center gap-1.5">
      <span aria-hidden className={`rounded-[1px] ${mark}`} />
      {children}
    </span>
  );
}

function Group({ title, count, scroll = false, children }: { title: string; count: number; scroll?: boolean; children: ReactNode }) {
  return (
    <div className="flex flex-col">
      <div className="flex items-baseline justify-between gap-2 px-2.5 pt-2 pb-1">
        <h3 className="text-meta font-strong text-foreground">{title}</h3>
        <span className="tnum font-mono text-fine text-muted-foreground">{count}</span>
      </div>
      <ul className={`flex flex-col gap-px ${scroll ? "scroll max-h-96 overflow-y-auto" : ""}`}>{children}</ul>
    </div>
  );
}

function Side({ title, empty, children }: { title: string; empty: string; children: ReactNode[] }) {
  return (
    <div className="flex flex-col">
      <h3 className="pt-2 pb-1 text-meta font-strong text-foreground">{title}</h3>
      {children.length === 0 ? (
        <p className="text-fine text-muted-foreground">{empty}</p>
      ) : (
        <ul className="scroll flex max-h-48 flex-col overflow-y-auto">{children}</ul>
      )}
    </div>
  );
}

function Paths({ title, items }: { title: string; items: string[] }) {
  const { t } = useT();
  return (
    <Side title={title} empty={t("hygiene.audit.none")}>
      {items.map((p) => (
        <li key={p} className="break-all py-0.5 font-mono text-fine text-soft-foreground">
          {p}
        </li>
      ))}
    </Side>
  );
}

function ActionLine({
  action,
  highlighted = false,
  innerRef,
}: {
  action: ActionRow;
  highlighted?: boolean;
  innerRef?: RefObject<HTMLLIElement | null> | undefined;
}) {
  const { t } = useT();
  const risky = action.risks.length > 0;
  return (
    <li
      ref={innerRef}
      aria-current={highlighted || undefined}
      className={`grid grid-cols-[40px_64px_minmax(0,1fr)] items-baseline gap-3 rounded-md px-2.5 py-1 ${
        highlighted ? "bg-selected shadow-[inset_0_0_0_1px_color-mix(in_oklab,var(--primary)_34%,transparent)]" : "hover:bg-muted"
      }`}
    >
      <span className="tnum font-mono text-fine text-muted-foreground">{action.time}</span>
      <span className="truncate text-meta text-muted-foreground" title={action.tool}>
        {action.kind}
      </span>
      <span className="min-w-0 break-all font-mono text-meta text-soft-foreground">
        {action.detail ?? action.tool}
        {risky && (
          <span className="ml-2 font-sans text-fine text-warning-ink">
            <span aria-hidden className="font-mono font-strong">
              !{" "}
            </span>
            <span className="sr-only">{t("hygiene.audit.riskyWord")} </span>
            {action.risks.join(" · ")}
          </span>
        )}
      </span>
    </li>
  );
}
