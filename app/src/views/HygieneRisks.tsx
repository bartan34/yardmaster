import { useEffect, useState } from "react";
import { Button, Card, Notice, Segmented, Select, SkeletonRows } from "../components/ui";
import { useT } from "../i18n";
import { listRisks } from "../lib/ipc";
import type { RiskFacet, RiskKind, RiskRowView, RisksPayload, RisksRequest } from "../types";

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** Rows the list shows before "Show N more". */
const LIST_ROWS = 6;

/**
 * Which of the last `days` calendar days (0 the oldest, `days - 1` today) a row's `when`
 * falls on. Rust writes `when` as `Wed 3 Dec 10:42` (or the day alone) in local time; -1
 * when it is empty or outside the window.
 */
export function dayIndex(when: string, days: number, now: Date): number {
  const m = /^\S+ (\d{1,2}) ([A-Z][a-z]{2})\b/.exec(when);
  if (!m) return -1;
  const date = Number(m[1]);
  const month = MONTHS.indexOf(m[2] ?? "");
  if (month < 0) return -1;
  for (let back = 0; back < days; back += 1) {
    const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - back);
    if (d.getDate() === date && d.getMonth() === month) return days - 1 - back;
  }
  return -1;
}

/** The last `days` calendar days, oldest first. */
export function lastDays(days: number, now: Date): Date[] {
  return Array.from({ length: days }, (_, i) => new Date(now.getFullYear(), now.getMonth(), now.getDate() - (days - 1 - i)));
}

/**
 * Actions per day. A row that repeats (`count`) is counted on the day of its newest run,
 * the only time Rust sends.
 */
export function perDay(rows: RiskRowView[], days: number, now: Date): number[] {
  const out = Array.from({ length: days }, () => 0);
  for (const r of rows) {
    const i = dayIndex(r.when, days, now);
    if (i >= 0) out[i] = (out[i] ?? 0) + r.count;
  }
  return out;
}

/** Actions per risk label and day, in the order the labels first appear. */
function perKind(rows: RiskRowView[], days: number, now: Date): [string, number[]][] {
  const out = new Map<string, number[]>();
  for (const r of rows) {
    const i = dayIndex(r.when, days, now);
    if (i < 0) continue;
    for (const risk of r.risks) {
      const line = out.get(risk) ?? Array.from({ length: days }, () => 0);
      line[i] = (line[i] ?? 0) + r.count;
      out.set(risk, line);
    }
  }
  return [...out.entries()].sort((a, b) => sum(b[1]) - sum(a[1]));
}

function sum(values: number[]): number {
  return values.reduce((a, v) => a + v, 0);
}

/** The week behind the risky-actions tile, read once; `refresh` reads it again. */
export function useRiskWeek(): { payload: RisksPayload | null; error: string | null; refresh: () => void } {
  const [payload, setPayload] = useState<RisksPayload | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [round, setRound] = useState(0);
  useEffect(() => {
    let cancelled = false;
    listRisks({ days: 7 })
      .then((p) => {
        if (cancelled) return;
        setPayload(p);
        setError(null);
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [round]);
  return { payload, error, refresh: () => setRound((r) => r + 1) };
}

/** Seven bars, today on the right, the numbers said in the label. */
export function Sparkbars({ values, label }: { values: number[]; label: string }) {
  const max = Math.max(1, ...values);
  return (
    <span role="img" aria-label={label} className="flex h-9 w-[84px] shrink-0 items-end gap-[3px]">
      {values.map((v, i) => (
        <span
          key={i}
          className={`min-w-0 flex-1 rounded-[2px] ${v === 0 ? "bg-kind-4" : i === values.length - 1 ? "bg-chart-1" : "bg-chart-1/55"}`}
          style={{ height: v === 0 ? 2 : `${Math.max(12, (v / max) * 100)}%` }}
        />
      ))}
    </span>
  );
}

const ALL_CHOICE = "";

type RisksState =
  | { status: "loading"; payload: RisksPayload | null }
  | { status: "done"; payload: RisksPayload }
  | { status: "error"; message: string; payload: RisksPayload | null };

/**
 * Risky actions: the window and filters, a risk × day grid with the count in every cell,
 * and the feed beside it. A row opens that action in the session audit below.
 */
export function Risks({ onOpen, round }: { onOpen: (key: string, index: number) => void; round: number }) {
  const [days, setDays] = useState<"1" | "7" | "30">("7");
  const [risk, setRisk] = useState(ALL_CHOICE);
  const [agent, setAgent] = useState(ALL_CHOICE);
  const [project, setProject] = useState(ALL_CHOICE);
  const [state, setState] = useState<RisksState>({ status: "loading", payload: null });
  const [all, setAll] = useState(false);
  const { t } = useT();

  useEffect(() => {
    let cancelled = false;
    const request: RisksRequest = { days: Number(days) as 1 | 7 | 30 };
    if (risk) request.risk = risk as RiskKind;
    if (agent) request.agent = agent as NonNullable<RisksRequest["agent"]>;
    if (project) request.project = project;
    setState((s) => ({ status: "loading", payload: s.payload }));
    setAll(false);
    listRisks(request)
      .then((payload) => {
        if (!cancelled) setState({ status: "done", payload });
      })
      .catch((e: unknown) => {
        if (!cancelled) setState((s) => ({ status: "error", message: String(e), payload: s.payload }));
      });
    return () => {
      cancelled = true;
    };
  }, [days, risk, agent, project, round]);

  const { payload } = state;
  const windows: { value: "1" | "7" | "30"; label: string }[] = [
    { value: "1", label: t("hygiene.risks.days", { count: 1 }) },
    { value: "7", label: t("hygiene.risks.days", { count: 7 }) },
    { value: "30", label: t("hygiene.risks.days", { count: 30 }) },
  ];
  const rows = payload?.rows ?? [];
  const shown = all ? rows : rows.slice(0, LIST_ROWS);

  return (
    <section aria-labelledby="hy-risks" className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <div className="min-w-0 flex-1">
          <h2 id="hy-risks" className="text-heading font-strong tracking-[-0.01em] text-foreground">
            {t("hygiene.risks.title")}
          </h2>
          <p className="tnum truncate text-meta text-muted-foreground">
            {payload ? `${payload.summary} · ${payload.detail}` : t("hygiene.risks.reading")}
          </p>
        </div>
        <Segmented label={t("hygiene.risks.window")} value={days} onChange={setDays} options={windows} size="sm" />
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        <FacetSelect label={t("hygiene.risks.risk")} value={risk} onChange={setRisk} all={t("hygiene.risks.allRisks")} facets={payload?.risks} />
        <FacetSelect label={t("hygiene.agent")} value={agent} onChange={setAgent} all={t("hygiene.risks.allAgents")} facets={payload?.agents} />
        <FacetSelect label={t("hygiene.risks.project")} value={project} onChange={setProject} all={t("hygiene.risks.allProjects")} facets={payload?.projects} />
      </div>
      {state.status === "error" && <Notice tone="destructive">{state.message}</Notice>}
      {!payload ? (
        state.status === "error" ? null : <SkeletonRows count={5} />
      ) : rows.length === 0 ? (
        <Card padding="sm">
          <p className="px-1.5 py-3 text-center text-meta text-muted-foreground">{t("hygiene.risks.none")}</p>
        </Card>
      ) : (
        <div
          className={`grid grid-cols-1 items-start gap-3 transition-opacity duration-[var(--dur)] @4xl:grid-cols-[minmax(0,1.1fr)_minmax(0,1fr)] ${
            state.status === "loading" ? "opacity-60" : ""
          }`}
        >
          <Card padding="md">
            <RiskGrid rows={rows} days={payload.days} more={payload.more} />
          </Card>
          <Card padding="none">
            <ul className="flex flex-col gap-px p-1.5">
              {shown.map((r) => (
                <RiskItem key={r.key} row={r} onOpen={onOpen} />
              ))}
            </ul>
            {(rows.length > LIST_ROWS || payload.more > 0) && (
              <div className="flex flex-wrap items-center justify-center gap-2 px-3 pb-2.5">
                {rows.length > LIST_ROWS && (
                  <Button size="sm" onClick={() => setAll((a) => !a)}>
                    {all ? t("hygiene.risks.fewer") : t("hygiene.risks.showMore", { count: rows.length - LIST_ROWS })}
                  </Button>
                )}
                {payload.more > 0 && <span className="text-fine text-muted-foreground">{t("hygiene.risks.more", { count: payload.more })}</span>}
              </div>
            )}
          </Card>
        </div>
      )}
      {payload && payload.notes.length > 0 && (
        <div className="text-fine text-muted-foreground">
          {payload.notes.map((n) => (
            <p key={n} className="mt-0.5">
              {n}
            </p>
          ))}
        </div>
      )}
    </section>
  );
}

const LEVEL = ["", "bg-chart-1/18", "bg-chart-1/34", "bg-chart-1/50"];

/** Risk × day, the count written in each cell (empty is none), so colour is never the only signal. */
function RiskGrid({ rows, days, more }: { rows: RiskRowView[]; days: number; more: number }) {
  const { t, lang } = useT();
  const now = new Date();
  const dates = lastDays(days, now);
  const lines = perKind(rows, days, now);
  const weekday = new Intl.DateTimeFormat(lang, { weekday: "short" });
  const full = new Intl.DateTimeFormat(lang, { weekday: "short", day: "numeric", month: "short" });
  const head = (d: Date, i: number) =>
    days === 1 ? t("hygiene.risks.today") : days <= 7 ? weekday.format(d) : i % 5 === (days - 1) % 5 ? String(d.getDate()) : "";
  const cols = `minmax(96px,1.3fr) repeat(${days}, minmax(${days > 7 ? 18 : 28}px, 1fr))`;
  return (
    <div className="flex flex-col gap-2.5">
      <div className="scroll overflow-x-auto">
        <div role="table" aria-label={t("hygiene.risks.gridLabel")} className="flex min-w-fit flex-col gap-[3px]">
          <div role="row" className="grid gap-[3px]" style={{ gridTemplateColumns: cols }}>
            <span role="columnheader" className="sr-only">
              {t("hygiene.risks.risk")}
            </span>
            {dates.map((d, i) => (
              <span
                key={d.toISOString()}
                role="columnheader"
                aria-label={full.format(d)}
                className={`tnum truncate pb-0.5 text-center text-fine ${i === days - 1 ? "font-strong text-foreground" : "text-muted-foreground"}`}
              >
                {head(d, i)}
              </span>
            ))}
          </div>
          {lines.map(([label, values]) => (
            <div key={label} role="row" className="grid gap-[3px]" style={{ gridTemplateColumns: cols }}>
              <span role="rowheader" className="truncate self-center pr-2 text-meta text-soft-foreground" title={label}>
                {label}
              </span>
              {values.map((v, i) => {
                const date = dates[i];
                const words = t("hygiene.risks.cell", { count: v, day: date ? full.format(date) : "" });
                return (
                  <span
                    key={i}
                    role="cell"
                    title={words}
                    aria-label={words}
                    className={`tnum grid h-6 place-items-center rounded-[4px] font-mono text-fine ${
                      v === 0 ? "bg-muted/60 text-transparent" : `${LEVEL[Math.min(3, v)] ?? ""} font-strong text-foreground`
                    }`}
                  >
                    {v === 0 ? "" : v}
                  </span>
                );
              })}
            </div>
          ))}
        </div>
      </div>
      <p className="text-fine text-muted-foreground [text-wrap:pretty]">
        {t("hygiene.risks.legend")}
        {more > 0 && ` ${t("hygiene.risks.gridNewest", { count: rows.length })}`}
      </p>
    </div>
  );
}

/** A facet as F's select; keeps a chosen value listed when the counts no longer name it. */
function FacetSelect({
  label,
  value,
  onChange,
  all,
  facets,
}: {
  label: string;
  value: string;
  onChange: (next: string) => void;
  all: string;
  facets: RiskFacet[] | undefined;
}) {
  const list = facets ?? [];
  const listed = value === ALL_CHOICE || list.some((f) => f.value === value);
  const options = [
    { value: ALL_CHOICE, label: all },
    ...(listed ? [] : [{ value, label: value }]),
    ...list.map((f) => ({ value: f.value, label: `${f.label} (${f.count})` })),
  ];
  return <Select<string> label={label} value={value} options={options} onChange={onChange} size="sm" className="max-w-[220px]" />;
}

function RiskItem({ row, onOpen }: { row: RiskRowView; onOpen: (key: string, index: number) => void }) {
  const { t } = useT();
  return (
    <li>
      <button
        type="button"
        onClick={() => onOpen(row.session_key, row.index)}
        title={`${row.session_label}\n${t("hygiene.risks.openAudit")}`}
        className="flex w-full flex-col gap-0.5 rounded-md px-2.5 py-1.5 text-left transition-colors duration-[var(--dur)] hover:bg-muted"
      >
        <span className="flex items-center gap-1.5 text-fine text-warning-ink">
          <span aria-hidden className="font-mono font-strong">
            !
          </span>
          {row.risks.join(" · ")}
        </span>
        <span className="flex items-baseline gap-2">
          {row.count > 1 && <span className="tnum shrink-0 font-mono text-meta text-muted-foreground">{row.count}×</span>}
          <span className="min-w-0 break-all font-mono text-meta text-foreground">{row.detail}</span>
        </span>
        <span className="flex min-w-0 items-baseline gap-1.5 text-fine text-muted-foreground">
          <span className="truncate" title={row.folder ?? undefined}>
            {row.project} · {row.agent}
          </span>
          <span className="shrink-0">
            · {row.kind} · {row.tool}
          </span>
          <span className="tnum ml-auto shrink-0" title={row.when}>
            {row.age}
          </span>
        </span>
      </button>
    </li>
  );
}
