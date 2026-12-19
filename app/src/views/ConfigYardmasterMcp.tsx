import { useEffect, useRef, useState } from "react";
import { ConfigBox, ConfigSection } from "../components/ConfigBox";
import { Button, Switch, VendorDot } from "../components/ui";
import { useT } from "../i18n";
import { copyText, getMcpOverview, setMcpToolEnabled, testMcpServer } from "../lib/ipc";
import { agentId, type Agent, type HealthOutcome, type McpAgentRow, type McpOverview, type McpTestResult } from "../types";
import { Chevron, messageOf } from "./ConfigParts";

/** The dot of an agent's state; its words sit beside it in ink. */
const STATE_DOT: Record<McpAgentRow["state"], string> = {
  connected: "bg-success",
  broken: "bg-destructive",
  taken: "bg-primary",
  missing: "bg-muted-foreground/40",
};

const TEST_DOT: Record<HealthOutcome, string> = {
  ok: "bg-success",
  needs_sign_in: "bg-primary",
  failed: "bg-destructive",
  timed_out: "bg-destructive",
  not_checked: "bg-muted-foreground/50",
};

/**
 * Yardmaster's own MCP server in the agents: the command they will run, who has it,
 * connect and disconnect (each a preview first), a test start, and a switch per tool.
 * Every label is Rust's; the changes to agents go through the shared preview panel.
 */
export function YardmasterMcp({
  busy,
  reload,
  onConnect,
  onDisconnect,
}: {
  busy: boolean;
  /** Bumped after a change to the agents' files, so the states are read again. */
  reload: number;
  onConnect: (to: Agent[]) => void;
  onDisconnect: (to: Agent[]) => void;
}) {
  const { t } = useT();
  const [overview, setOverview] = useState<McpOverview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const [test, setTest] = useState<McpTestResult | null>(null);
  const [copied, setCopied] = useState<string | null>(null);
  const [toolsOpen, setToolsOpen] = useState(false);
  const [pendingTools, setPendingTools] = useState<ReadonlySet<string>>(() => new Set());
  const toggleSeq = useRef(0);
  const toggleQueue = useRef<Promise<void>>(Promise.resolve());
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    getMcpOverview()
      .then((o) => {
        if (!cancelled) {
          setOverview(o);
          setError(null);
        }
      })
      .catch((err: unknown) => {
        if (!cancelled) setError(messageOf(err));
      });
    return () => {
      cancelled = true;
    };
  }, [reload]);

  const runTest = () => {
    if (testing) return;
    setTesting(true);
    setError(null);
    testMcpServer()
      .then(setTest)
      .catch((err: unknown) => setError(messageOf(err)))
      .finally(() => setTesting(false));
  };

  const toggle = (tool: string, enabled: boolean) => {
    if (pendingTools.has(tool)) return;
    const mine = ++toggleSeq.current;
    setError(null);
    setPendingTools((prev) => new Set(prev).add(tool));
    toggleQueue.current = toggleQueue.current
      .then(() => setMcpToolEnabled(tool, enabled))
      .then((tools) => {
        if (mounted.current && toggleSeq.current === mine) {
          setOverview((o) => (o ? { ...o, tools } : o));
        }
      })
      .catch((err: unknown) => {
        if (mounted.current) setError(messageOf(err));
      })
      .finally(() => {
        if (!mounted.current) return;
        setPendingTools((prev) => {
          const next = new Set(prev);
          next.delete(tool);
          return next;
        });
      });
  };

  const copy = (key: string, text: string) => {
    copyText(text)
      .then(() => {
        setCopied(key);
        setTimeout(() => setCopied((c) => (c === key ? null : c)), 1500);
      })
      .catch((err: unknown) => setError(messageOf(err)));
  };

  const intro = t("config.self.intro");
  const selfNote = t("config.self.note");

  if (!overview) {
    return (
      <ConfigSection title="Yardmaster" hint={t("config.self.hintShort")}>
        <ConfigBox>
          {error ? <p className="text-meta text-destructive-ink">{error}</p> : <p className="shimmer text-meta text-muted-foreground">{t("config.self.reading")}</p>}
        </ConfigBox>
      </ConfigSection>
    );
  }

  const blocked = overview.problem !== null;
  const connectable = overview.agents.filter((a) => a.can_add && a.state !== "connected" && a.state !== "taken");
  const off = overview.tools.filter((tool) => !tool.enabled).length;
  const on = overview.tools.length - off;

  return (
    <ConfigSection
      title="Yardmaster"
      hint={t("config.self.hint")}
      trailing={
        <>
          <Button
            size="sm"
            variant="secondary"
            disabled={busy || blocked || connectable.length === 0}
            title={blocked ? t("config.self.fixFirst") : connectable.length === 0 ? t("config.self.allHave") : t("config.self.previewAddAll", { agents: connectable.map((a) => a.agent).join(", ") })}
            onClick={() => onConnect([])}
          >
            {t("config.self.connectAll")}
          </Button>
          <Button size="sm" disabled={testing} title={t("config.self.testTitle")} onClick={runTest}>
            {testing ? t("config.self.testing") : t("config.self.test")}
          </Button>
        </>
      }
    >
      <ConfigBox className="gap-2" >
        <div className="flex min-w-0 items-baseline gap-2 text-meta" title={intro}>
          <span className="shrink-0 text-muted-foreground">{t("config.self.agentsRun")}</span>
          <span className="min-w-0 truncate font-mono text-soft-foreground" title={overview.command}>
            {overview.command}
          </span>
        </div>
        {overview.problem && <p className="rounded-sm bg-primary/10 px-2.5 py-1.5 text-meta text-primary-ink [text-wrap:pretty]">{overview.problem}</p>}
        {(testing || test) && (
          <div className="flex min-w-0 flex-col gap-0.5">
            {testing ? (
              <span className="shimmer text-meta text-soft-foreground" role="status">
                {t("config.self.starting")}
              </span>
            ) : (
              test && (
                <span className="inline-flex min-w-0 items-center gap-1.5 text-meta text-soft-foreground" title={test.detail || test.summary}>
                  <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${TEST_DOT[test.outcome]}`} aria-hidden />
                  <span className="min-w-0 truncate">{test.summary}</span>
                </span>
              )
            )}
            {test && !testing && test.detail && <p className="text-fine text-muted-foreground [text-wrap:pretty]">{test.detail}</p>}
          </div>
        )}
        {error && <p className="rounded-sm bg-destructive/10 px-2.5 py-1.5 text-meta text-destructive-ink">{error}</p>}

        <ul className="flex flex-col border-t border-border">
          {overview.agents.map((a) => (
            <li key={agentId(a.agent_id)} className="group/agent flex min-w-0 flex-col gap-0.5 border-b border-border py-1.5 last:border-b-0">
              <div className="flex min-w-0 items-center gap-2">
                <VendorDot agent={agentId(a.agent_id)} />
                <span className="shrink-0 text-title font-medium text-foreground">{a.agent}</span>
                <span className="inline-flex min-w-0 items-center gap-1.5 text-meta text-soft-foreground">
                  <span className={`h-2 w-2 shrink-0 rounded-full ${STATE_DOT[a.state]}`} aria-hidden />
                  <span className="truncate" title={a.command ? `${a.label}\n${a.command}` : a.label}>
                    {a.label}
                  </span>
                </span>
                <span className="ml-auto flex shrink-0 items-center gap-0.5">
                  {a.can_remove && a.state === "connected" && (
                    <Button size="sm" disabled={busy} title={t("config.self.previewRemove", { agent: a.agent, note: selfNote })} onClick={() => onDisconnect([a.agent_id])}>
                      {t("config.self.disconnect")}
                    </Button>
                  )}
                  {a.can_remove && a.state === "broken" && (
                    <Button size="sm" disabled={busy} title={t("config.self.removeBroken")} onClick={() => onDisconnect([a.agent_id])}>
                      {t("config.self.disconnect")}
                    </Button>
                  )}
                  {a.can_add && (a.state === "missing" || a.state === "broken") && (
                    <Button size="sm" variant="secondary" disabled={busy || blocked || a.state === "broken"} title={blocked ? t("config.self.fixFirst") : t("config.self.previewAdd", { agent: a.agent, note: selfNote })} onClick={() => onConnect([a.agent_id])}>
                      {t("config.self.connect")}
                    </Button>
                  )}
                </span>
              </div>
              {a.file && <div className="truncate pl-4 font-mono text-meta text-muted-foreground" title={a.command ?? a.file}>{a.file}</div>}
              {!a.can_remove && (a.state === "connected" || a.state === "broken") && (
                <p className="pl-4 text-meta text-muted-foreground">{t("config.self.noRemove", { where: a.manual ?? t("config.self.itsSettings") })}</p>
              )}
              {!a.can_add && a.state !== "connected" && (
                <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 pl-4 text-meta text-muted-foreground">
                  <span>{t("config.self.noAdd", { where: a.manual ?? t("config.self.itsSettings") })}</span>
                  <Button size="sm" title={t("config.self.copyJsonTitle")} onClick={() => copy(a.agent, overview.snippet)}>
                    {copied === a.agent ? t("config.self.copied") : t("config.self.copyJson")}
                  </Button>
                </div>
              )}
            </li>
          ))}
        </ul>

        <div className="border-t border-border pt-1.5">
          <button
            type="button"
            aria-expanded={toolsOpen}
            title={t("config.self.toolsTitle")}
            onClick={() => setToolsOpen((o) => !o)}
            className="flex items-center gap-1.5 rounded-sm text-left text-ui font-medium text-soft-foreground hover:text-foreground"
          >
            <Chevron open={toolsOpen} />
            <span>
              {off > 0 ? t("config.self.toolsOnOff", { on, off }) : t("config.self.toolsOn", { on })}
            </span>
          </button>
          {toolsOpen && (
            <div className="rise flex flex-col pt-1">
              {overview.tools.map((tool) => (
                <Switch
                  key={tool.name}
                  label={tool.name}
                  hint={tool.destructive ? t("config.self.canStop", { summary: tool.summary }) : tool.summary}
                  checked={tool.enabled}
                  disabled={pendingTools.has(tool.name)}
                  onChange={(next) => toggle(tool.name, next)}
                />
              ))}
            </div>
          )}
        </div>
      </ConfigBox>
    </ConfigSection>
  );
}
