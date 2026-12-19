import { useT } from "../i18n";
import type { ConfigBudget, ConfigBudgetComponent, ConfigBudgetGroup } from "../types";
import { AgentMarks, Chevron, Empty, useOpenSet } from "./ConfigParts";

/** Rule files first, then the skills index: series-1, series-2. */
const SERIES: Record<ConfigBudgetComponent["key"], string> = {
  rules: "bg-chart-1",
  skills: "bg-chart-2",
};

/** One project's agent group as a stacked bar, scaled against the largest group shown. */
function StackedBar({ group, max }: { group: ConfigBudgetGroup; max: number }) {
  const width = max > 0 ? Math.max((group.total_tokens / max) * 100, 1) : 0;
  const split = group.components.map((c) => `${c.label} ${c.value}`).join(", ");
  return (
    <div className="h-1.5 overflow-hidden rounded-full bg-track" title={`${group.total_label}${split ? ` (${split})` : ""}`}>
      <div className="flex h-full gap-[2px]" style={{ width: `${width}%` }}>
        {group.components.map((c) => (
          <div key={c.key} className={`h-full ${SERIES[c.key]}`} style={{ flexGrow: c.tokens, flexBasis: 0, minWidth: 2 }} />
        ))}
      </div>
    </div>
  );
}

function Swatch({ kind }: { kind: ConfigBudgetComponent["key"] }) {
  return <span aria-hidden className={`h-2 w-2 shrink-0 rounded-[2px] ${SERIES[kind]}`} />;
}

/**
 * What every session starts with, per project: one collapsible row per group of agents
 * that start with the same things, a bar split into rule files and the skills index,
 * and on expand what adds up to each part, largest first. Sizes and words are Rust's.
 */
export function Budget({ rows }: { rows: ConfigBudget[] }) {
  const { t } = useT();
  const [open, toggle] = useOpenSet();
  if (rows.length === 0) return <Empty title={t("config.budget.emptyTitle")} hint={t("config.budget.emptyHint")} />;
  const groups = rows.flatMap((b) => b.groups);
  const max = Math.max(0, ...groups.map((g) => g.total_tokens));
  const legend = new Map<ConfigBudgetComponent["key"], string>();
  for (const g of groups) for (const c of g.components) if (!legend.has(c.key)) legend.set(c.key, c.label);
  return (
    <div className="pt-2">
      <p className="px-2.5 pb-1 text-meta text-soft-foreground [text-wrap:pretty]">{t("config.budget.note")}</p>
      {legend.size > 1 && (
        <div className="flex items-center gap-3 px-2.5 pb-1 text-fine text-soft-foreground">
          {[...legend].map(([key, label]) => (
            <span key={key} className="inline-flex items-center gap-1.5">
              <Swatch kind={key} />
              {label}
            </span>
          ))}
        </div>
      )}
      {rows.map((b) => (
        <section key={b.key} className="pt-2">
          <h3 className="truncate px-2.5 pb-0.5 font-mono text-meta font-semibold text-foreground" title={b.project}>
            {b.project}
          </h3>
          <ul className="flex flex-col gap-px">
            {b.groups.map((g) => {
              const id = `${b.key}:${g.agents.join("+")}`;
              const expanded = open.has(id);
              return (
                <li key={id} className="rounded-md px-2.5 py-1.5 hover:bg-muted">
                  <button
                    type="button"
                    aria-expanded={expanded}
                    title={expanded ? t("config.budget.hide") : t("config.budget.show")}
                    onClick={() => toggle(id)}
                    className="flex w-full flex-col gap-1 text-left"
                  >
                    <span className="flex w-full min-w-0 items-center gap-2 text-meta">
                      <Chevron open={expanded} />
                      <AgentMarks ids={g.agent_ids} labels={g.agents} className="text-soft-foreground" />
                      <span className="ml-auto shrink-0 font-mono text-foreground tnum">{g.total_label}</span>
                    </span>
                    <span className="flex w-full items-center gap-2 pl-5">
                      <span className="min-w-0 flex-1">
                        <StackedBar group={g} max={max} />
                      </span>
                      {g.mcp_note && <span className="shrink-0 text-fine text-muted-foreground">{g.mcp_note}</span>}
                    </span>
                  </button>
                  {expanded && <GroupDetail group={g} />}
                </li>
              );
            })}
          </ul>
        </section>
      ))}
    </div>
  );
}

function GroupDetail({ group }: { group: ConfigBudgetGroup }) {
  const { t } = useT();
  return (
    <div className="rise flex flex-col gap-2 pt-1.5 pb-0.5 pl-5 text-meta">
      {group.components.map((c) => (
        <div key={c.key} className="flex flex-col gap-0.5">
          <div className="flex items-center gap-1.5">
            <Swatch kind={c.key} />
            <span className="font-semibold text-foreground">{c.label}</span>
            <span className="text-muted-foreground">{c.note}</span>
            <span className="ml-auto font-mono text-foreground tnum">{c.value}</span>
          </div>
          <ul className="flex flex-col gap-px pl-3.5">
            {c.items.map((item) => (
              <li key={`${item.label}${item.detail}`} className="flex min-w-0 items-baseline gap-2" title={item.path ?? undefined}>
                <span className={`min-w-0 truncate text-soft-foreground ${item.path ? "font-mono" : ""}`}>{item.label}</span>
                {item.detail && <span className="shrink-0 text-muted-foreground">{item.detail}</span>}
                <span className="ml-auto shrink-0 font-mono text-muted-foreground tnum">{item.value}</span>
              </li>
            ))}
            {c.more && <li className="text-muted-foreground">{c.more}</li>}
          </ul>
        </div>
      ))}
      {group.servers.length > 0 && (
        <div className="flex min-w-0 items-baseline gap-1.5">
          <span className="shrink-0 text-muted-foreground">{t("config.budget.mcpNotSized")}</span>
          <span className="min-w-0 truncate font-mono text-soft-foreground" title={group.servers.join("\n")}>
            {group.servers.join(", ")}
          </span>
        </div>
      )}
    </div>
  );
}
