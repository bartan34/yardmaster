import { ConfigBox, ConfigSection } from "../components/ConfigBox";
import { Icon } from "../components/icons";
import { t, useT } from "../i18n";
import { Button, VendorDot } from "../components/ui";
import { agentId, type Agent, type ConfigMcp, type ConfigMcpUsage, type ConfigUsage, type HealthOutcome, type HealthRow, type McpCopyRequest } from "../types";
import { Chevron, Empty, RowActions, usageNote, UsageBar, useOpenSet } from "./ConfigParts";
import { YardmasterMcp } from "./ConfigYardmasterMcp";

export function checkNote(): string {
  return t("config.mcp.checkNote");
}

/** The health result's dot; its words sit beside it in ink. */
const HEALTH_DOT: Record<HealthOutcome, string> = {
  ok: "bg-success",
  needs_sign_in: "bg-primary",
  failed: "bg-destructive",
  timed_out: "bg-destructive",
  not_checked: "bg-muted-foreground/50",
};

/** On: a filled dot; partly: a ring; off: a faint dot. The words say the same. */
const STATE_DOT: Record<ConfigMcp["state"], string> = {
  on: "bg-success",
  partly: "border-[1.5px] border-success",
  off: "bg-muted-foreground/40",
};

/** The groups with an entry that is switched on: the only ones a check starts. */
const checkable = (m: ConfigMcp) => m.agents.some((a) => a.enabled);

function TransportIcon({ m }: { m: ConfigMcp }) {
  if (m.kind === "unknown") return null;
  return (
    <span className="inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center self-center text-muted-foreground [&_svg]:h-3.5 [&_svg]:w-3.5" title={m.kind_label} aria-label={m.kind_label}>
      {m.kind === "stdio" ? <Icon.Terminal /> : <Icon.Globe />}
    </span>
  );
}

/**
 * MCP servers grouped across agents: whether each is on, how often it was used, the
 * last check's result, and a copy to the agents that lack it. Every label is Rust's.
 */
export function McpList({
  rows,
  busy,
  health,
  checking,
  usage,
  counting,
  onCount,
  onCheck,
  onCopy,
  reload,
  onConnectSelf,
  onDisconnectSelf,
}: {
  rows: ConfigMcp[];
  busy: boolean;
  health: Readonly<Record<string, HealthRow>>;
  checking: ReadonlySet<string>;
  usage: ConfigUsage | null;
  counting: boolean;
  onCount: () => void;
  onCheck: (identities: string[]) => void;
  onCopy: (request: McpCopyRequest) => void;
  /** Bumped after a change, so Yardmaster's own panel reads the agents again. */
  reload: number;
  onConnectSelf: (to: Agent[]) => void;
  onDisconnectSelf: (to: Agent[]) => void;
}) {
  const { t } = useT();
  const [open, toggle] = useOpenSet();
  const own = <YardmasterMcp busy={busy} reload={reload} onConnect={onConnectSelf} onDisconnect={onDisconnectSelf} />;
  if (rows.length === 0)
    return (
      <div>
        {own}
        <ConfigSection title={t("config.mcp.others")}>
          <Empty title={t("config.mcp.emptyTitle")} hint={t("config.mcp.emptyHint")} />
        </ConfigSection>
      </div>
    );
  const pending = rows.filter((m) => checkable(m) && !checking.has(m.identity)).map((m) => m.identity);
  const running = rows.some((m) => checking.has(m.identity));
  const use = (m: ConfigMcp): ConfigMcpUsage | undefined => usage?.mcp_groups.find((u) => u.identity === m.identity);
  return (
    <div className="pb-3">
      {own}
      <ConfigSection
        title={t("config.mcp.others")}
        count={rows.length}
        trailing={
          <>
            <Button size="sm" disabled={pending.length === 0} title={t("config.mcp.checkAllTitle", { note: checkNote() })} onClick={() => onCheck(pending)}>
              {running && pending.length === 0 ? t("config.mcp.checking") : t("config.mcp.checkAll")}
            </Button>
          </>
        }
      >
        <div className="flex min-w-0 items-center gap-2 [&>span]:min-w-0 [&>span]:truncate" title={usageNote()}>
          <UsageBar usage={usage} counting={counting} onCount={onCount} />
        </div>
        <ul className="flex flex-col gap-2">
          {rows.map((m) => {
            const result = health[m.identity];
            const isChecking = checking.has(m.identity);
            const expanded = open.has(m.identity);
            const used = use(m);
            return (
              <ConfigBox key={m.key} as="li">
                <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
                  <button
                    type="button"
                    aria-expanded={expanded}
                    title={expanded ? t("config.mcp.hideEntries") : t("config.mcp.showEntries")}
                    onClick={() => toggle(m.identity)}
                    className="flex min-w-0 items-center gap-2 text-left"
                  >
                    <Chevron open={expanded} />
                    <span className="text-title font-medium text-foreground">{m.name}</span>
                  </button>
                  <span className="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-0.5 text-meta text-soft-foreground">
                    {m.agents.map((a) => (
                      <span key={`${a.agent}${a.file}`} className="inline-flex items-center gap-1.5 whitespace-nowrap" title={a.detail}>
                        <VendorDot agent={agentId(a.agent_id)} />
                        <span className={a.enabled ? "" : "text-muted-foreground line-through decoration-muted-foreground/60"}>{a.agent}</span>
                      </span>
                    ))}
                    {m.missing.length > 0 && <span className="text-muted-foreground">{t("config.mcp.notIn", { agents: m.missing.join(", ") })}</span>}
                  </span>
                  {(checkable(m) || m.copy_label) && (
                    <RowActions>
                      {checkable(m) && (
                        <Button size="sm" disabled={isChecking} title={t("config.mcp.checkOneTitle", { name: m.name, note: checkNote() })} onClick={() => onCheck([m.identity])}>
                          {t("config.mcp.check")}
                        </Button>
                      )}
                      {m.copy_label && (
                        <Button
                          size="sm"
                          disabled={busy}
                          title={m.copy_note ?? undefined}
                          onClick={() => onCopy({ name: m.name, from: m.copy_from, to: m.missing_ids })}
                        >
                          {m.copy_label}
                        </Button>
                      )}
                    </RowActions>
                  )}
                </div>
                <div className="flex min-w-0 items-center gap-1.5 pl-5 text-meta text-muted-foreground">
                  <TransportIcon m={m} />
                  <span className="min-w-0 truncate font-mono" title={m.how}>
                    {m.how}
                  </span>
                </div>
                <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-0.5 pl-5 text-meta">
                  <span className="inline-flex items-center gap-1.5 text-soft-foreground">
                    <span className={`h-2 w-2 shrink-0 rounded-full ${STATE_DOT[m.state]}`} aria-hidden />
                    {m.state_label}
                  </span>
                  {used && (
                    <span className="tnum text-muted-foreground">
                      {used.label}
                      {used.last_used ? ` · ${used.last_used}` : ""}
                    </span>
                  )}
                  {isChecking ? (
                    <span className="shimmer text-soft-foreground" role="status">
                      {t("config.mcp.checkingUpTo")}
                    </span>
                  ) : (
                    result && (
                      <span className="inline-flex min-w-0 items-center gap-1.5 text-soft-foreground" title={result.summary}>
                        <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${HEALTH_DOT[result.outcome]}`} aria-hidden />
                        <span className="min-w-0 truncate">{result.summary}</span>
                      </span>
                    )
                  )}
                </div>
                {expanded && (
                  <div className="rise mt-1 flex flex-col gap-0.5 border-t border-border pt-1.5 pl-5 text-meta text-muted-foreground">
                    {m.agents.map((a) => (
                      <div key={`${a.agent}${a.file}`} className="flex min-w-0 items-center gap-1.5">
                        <VendorDot agent={agentId(a.agent_id)} />
                        <span className="shrink-0 text-soft-foreground">{a.agent}</span>
                        <span className="min-w-0 truncate" title={a.path}>
                          {a.detail}
                        </span>
                      </div>
                    ))}
                    {result ? <HealthDetails row={result} /> : checkable(m) && <div>{t("config.mcp.notChecked", { note: checkNote() })}</div>}
                  </div>
                )}
              </ConfigBox>
            );
          })}
        </ul>
      </ConfigSection>
    </div>
  );
}

/** What a check found beyond its summary line: the entry it used, the tools, the server's own words. */
function HealthDetails({ row }: { row: HealthRow }) {
  const { t, rich } = useT();
  return (
    <div className="flex flex-col gap-0.5 pt-1">
      <div>
        {rich("config.mcp.checkedEntry", { agent: row.agent, file: row.file }, { file: (s) => <span className="font-mono text-soft-foreground">{s}</span> })}
        {row.transport ? ` · ${row.transport}` : ""}
        {row.protocol ? ` · ${t("config.mcp.protocol", { protocol: row.protocol })}` : ""}
        {` · ${row.elapsed}`}
      </div>
      {row.detail && <div className="text-soft-foreground [text-wrap:pretty]">{row.detail}</div>}
      {row.tools.length > 0 ? (
        <ul className="scroll flex max-h-24 flex-wrap gap-x-2.5 gap-y-0.5 overflow-y-auto font-mono text-fine text-soft-foreground" aria-label={t("config.mcp.tools")}>
          {row.tools.map((tool) => (
            <li key={tool}>{tool}</li>
          ))}
          {row.more_tools && <li className="font-sans text-muted-foreground">{t("config.mcp.andMore")}</li>}
        </ul>
      ) : (
        row.outcome === "ok" && <div>{t("config.mcp.noTools")}</div>
      )}
    </div>
  );
}
