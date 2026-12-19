import { useMemo, useState } from "react";
import { useT, type TKey } from "../i18n";
import { bucketLabel, fmtPct, fmtTok } from "../lib/format";
import { agentId, type AgentCount, type TokenKind, type TokenTotals, type UsagePage } from "../types";
import { Segmented } from "./Segmented";
import { agentLabel } from "./UsageHeat";
import { vendorColor } from "./ui";

type Tab = "model" | "time" | "project";
type SortKey = "name" | "sessions" | TokenKind | "cache_hit" | "counted";

interface Row {
  key: string;
  label: string;
  detail: string | null;
  /** Orders the name column: the label, or the bucket start for the time tab. */
  order: string | number;
  agents: AgentCount[];
  sessions: number;
  tokens: TokenTotals;
  cache_hit: number | null;
  counted: number;
}

const KIND_COLUMNS: readonly { key: TokenKind; label: TKey }[] = [
  { key: "input", label: "usage.page.table.input" },
  { key: "cache_read", label: "usage.page.table.cacheRead" },
  { key: "cache_write", label: "usage.page.table.cacheWrite" },
  { key: "output", label: "usage.page.table.output" },
];

const TIME_TAB: Record<UsagePage["step"], TKey> = {
  hour: "usage.page.table.tabHour",
  day: "usage.page.table.tabDay",
  month: "usage.page.table.tabMonth",
};

function value(row: Row, key: SortKey): string | number {
  switch (key) {
    case "name":
      return row.order;
    case "sessions":
      return row.sessions;
    case "cache_hit":
      return row.cache_hit ?? -1;
    case "counted":
      return row.counted;
    default:
      return row.tokens[key];
  }
}

/** Each agent's share of the row as a 70 × 5 px underline in vendor colours. */
function Split({ page, agents }: { page: UsagePage; agents: readonly AgentCount[] }) {
  const { lang } = useT();
  const used = agents.filter((a) => a.counted > 0);
  const total = used.reduce((s, a) => s + a.counted, 0);
  if (total === 0) return <span className="text-muted-foreground">—</span>;
  return (
    <span
      className="flex h-[5px] w-[70px] gap-px overflow-hidden"
      title={used.map((a) => `${agentLabel(page, agentId(a.agent))} ${fmtTok(a.counted, lang)}`).join(" · ")}
    >
      {used.map((a) => (
        <span key={agentId(a.agent)} className="h-full rounded-[1px]" style={{ width: `${(a.counted / total) * 100}%`, background: vendorColor(agentId(a.agent)) }} />
      ))}
    </span>
  );
}

/**
 * The breakdown table: one row per model, time bucket, or project, sortable on every
 * number. Token kinds the Count preset leaves out read "—" so the columns still line up.
 */
export function UsageBreakdown({ page }: { page: UsagePage }) {
  const { t, lang } = useT();
  const [tab, setTab] = useState<Tab>("model");
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: "counted", desc: true });

  const rows = useMemo<Row[]>(() => {
    if (tab === "time") {
      return page.buckets
        .filter((b) => b.counted > 0 || b.sessions > 0)
        .map((b) => ({
          key: String(b.start_ms),
          label: bucketLabel(page.step, b.start_ms, lang).long,
          detail: null,
          order: b.start_ms,
          agents: b.agents,
          sessions: b.sessions,
          tokens: b.tokens,
          cache_hit: b.cache_hit,
          counted: b.counted,
        }));
    }
    return (tab === "model" ? page.models : page.projects).map((g) => ({
      key: g.key,
      label: g.label,
      detail: g.detail,
      order: g.label.toLocaleLowerCase(lang),
      agents: g.agents,
      sessions: g.sessions,
      tokens: g.tokens,
      cache_hit: g.cache_hit,
      counted: g.counted,
    }));
  }, [page, tab, lang]);

  const sorted = useMemo(() => {
    const out = [...rows];
    out.sort((a, b) => {
      const x = value(a, sort.key);
      const y = value(b, sort.key);
      const c = typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y), lang);
      return sort.desc ? -c : c;
    });
    return out;
  }, [rows, sort, lang]);

  const pick = (key: SortKey) =>
    setSort((s) => (s.key === key ? { key, desc: !s.desc } : { key, desc: key !== "name" || tab === "time" }));
  const counts = (kind: TokenKind) => page.kinds.includes(kind);

  const head = (key: SortKey, label: string, align: "left" | "right" = "right") => (
    <th
      key={key}
      scope="col"
      aria-sort={sort.key === key ? (sort.desc ? "descending" : "ascending") : "none"}
      className={`whitespace-nowrap px-2 pb-1.5 font-normal ${align === "right" ? "text-right" : "text-left"} first:pl-0 last:pr-0`}
    >
      <button
        type="button"
        onClick={() => pick(key)}
        className={`inline-flex items-center gap-1 rounded-sm text-meta outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-primary ${sort.key === key ? "text-foreground" : "text-muted-foreground"}`}
      >
        {label}
        <span aria-hidden className={sort.key === key ? "" : "invisible"}>
          {sort.desc ? "↓" : "↑"}
        </span>
      </button>
    </th>
  );
  const num = (v: string, quiet = false) => (
    <td className={`tnum whitespace-nowrap px-2 py-2 text-right font-mono last:pr-0 ${quiet ? "text-muted-foreground" : "text-soft-foreground"}`}>{v}</td>
  );

  return (
    <div>
      <div className="mb-3">
        <Segmented<Tab>
          value={tab}
          onChange={setTab}
          label={t("usage.page.table.tabs")}
          variant="tabs"
          size="sm"
          options={[
            { value: "model", label: t("usage.page.table.tabModel") },
            { value: "time", label: t(TIME_TAB[page.step]) },
            { value: "project", label: t("usage.page.table.tabProject") },
          ]}
        />
      </div>
      <div className="overflow-x-auto">
        <table className="w-full min-w-[720px] border-collapse text-ui">
          <thead className="shadow-[inset_0_-1px_0_var(--border)]">
            <tr>
              {head("name", t(tab === "model" ? "usage.page.table.model" : tab === "time" ? "usage.page.table.when" : "usage.page.table.project"), "left")}
              <th scope="col" className="px-2 pb-1.5 text-left text-meta font-normal text-muted-foreground">
                {t("usage.page.table.agents")}
              </th>
              {head("sessions", t("usage.page.table.sessions"))}
              {KIND_COLUMNS.map((c) => head(c.key, t(c.label)))}
              {head("cache_hit", t("usage.page.table.cacheHit"))}
              {head("counted", t("usage.page.table.tokens"))}
            </tr>
          </thead>
          <tbody>
            {sorted.length === 0 && (
              <tr>
                <td colSpan={9} className="py-4 text-meta text-muted-foreground">
                  {t("usage.page.table.empty")}
                </td>
              </tr>
            )}
            {sorted.map((r) => (
              <tr key={r.key} className="border-b border-border">
                <td className="max-w-[260px] py-2 pr-2" title={r.detail ?? undefined}>
                  <span className={`block truncate ${r.key ? "text-foreground" : "text-muted-foreground"}`}>{r.label}</span>
                </td>
                <td className="px-2 py-2">
                  <Split page={page} agents={r.agents} />
                </td>
                {num(r.sessions.toLocaleString(lang))}
                {KIND_COLUMNS.map((c) => (
                  <td key={c.key} className="tnum whitespace-nowrap px-2 py-2 text-right font-mono text-soft-foreground">
                    {counts(c.key) ? fmtTok(r.tokens[c.key], lang) : <span className="text-muted-foreground">—</span>}
                  </td>
                ))}
                {num(r.cache_hit === null ? "—" : fmtPct(r.cache_hit, lang), true)}
                <td className="tnum whitespace-nowrap py-2 pl-2 text-right font-mono text-foreground">{fmtTok(r.counted, lang)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p className="mt-2 text-fine text-muted-foreground">{t("usage.page.table.foot")}</p>
    </div>
  );
}
