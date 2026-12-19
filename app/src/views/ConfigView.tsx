import { useEffect, useRef, useState, type RefObject } from "react";
import { ConfigSection } from "../components/ConfigBox";
import { AgentTile, Icon } from "../components/icons";
import { Button, Card, IconButton, Notice, Select, SkeletonRows, StatCard, TabBar, type TabOption } from "../components/ui";
import { RuleEditor, type EditorState } from "../components/RuleEditor";
import { StatusLineSetup } from "../components/StatusLineSetup";
import { WritePanel, type WriteFlow } from "../components/WritePreview";
import type { SessionsState } from "../hooks/useSessions";
import { t, useT } from "../i18n";
import {
  applyWrite,
  checkMcpServers,
  copyText,
  getAgentConfig,
  getConfigUsage,
  planDriftFix,
  planMcpConnect,
  planMcpCopy,
  planMcpDisconnect,
  planPermissionEdit,
  planRuleEdit,
  planRuleRestore,
  planSkillInstall,
  planSkillLinks,
  planSkillUpdate,
  planSkillUpdates,
  checkSkillUpdates,
  readRuleFile,
} from "../lib/ipc";
import {
  agentId,
  KNOWN_AGENTS,
  type AgentConfigPayload,
  type AgentConfigRequest,
  type ConfigFinding,
  type ConfigPermissionGroup,
  type ConfigPermissionSection,
  type ConfigUsage,
  type HealthRow,
  type Agent,
  type McpCopyRequest,
  type SkillLinkRequest,
  type SkillUpdateRow,
  type WritePreview,
  type PermissionEdit,
} from "../types";
import { Budget } from "./ConfigBudget";
import { Hooks } from "./ConfigHooks";
import { McpList } from "./ConfigMcp";
import { Chevron, Empty, RowActions, WarnMark, messageOf, useOpenSet } from "./ConfigParts";
import { PermissionEditor, editableKind } from "./ConfigPermissionEditor";
import { Rules } from "./ConfigRules";
import { Footnotes } from "./ReclaimAgents";
import { Skills } from "./ConfigSkills";
import { YardmasterMcp } from "./ConfigYardmasterMcp";
import { ViewHeader } from "./ViewHeader";

type Section = "overview" | "mcp" | "skills" | "rules" | "hooks" | "permissions" | "budget" | "connect";
type FindingSection = NonNullable<ConfigFinding["section"]>;
type AgentChoice = "all" | NonNullable<AgentConfigRequest["agent"]>;

/** Built while rendering so the labels follow the language. */
function sections(): { value: Section; label: string; title: string }[] {
  return [
    { value: "overview", label: t("config.section.overview"), title: t("config.section.overviewTitle") },
    { value: "mcp", label: t("config.section.mcp"), title: t("config.section.mcpTitle") },
    { value: "skills", label: t("config.section.skills"), title: t("config.section.skillsTitle") },
    { value: "rules", label: t("config.section.rules"), title: t("config.section.rulesTitle") },
    { value: "hooks", label: t("config.section.hooks"), title: t("config.section.hooksTitle") },
    { value: "permissions", label: t("config.section.permissions"), title: t("config.section.permissionsTitle") },
    { value: "budget", label: t("config.section.budget"), title: t("config.section.budgetTitle") },
    { value: "connect", label: t("config.section.connect"), title: t("config.section.connectTitle") },
  ];
}

function agentChoices(): { value: AgentChoice; label: string }[] {
  return [{ value: "all", label: t("config.agents.all") }, ...KNOWN_AGENTS];
}

/** How many of each section's findings are worth fixing; Rust decides the severity. */
function warnsBySection(findings: ConfigFinding[]): Partial<Record<FindingSection, number>> {
  const out: Partial<Record<FindingSection, number>> = {};
  for (const f of findings) {
    if (f.severity === "warn" && f.section) out[f.section] = (out[f.section] ?? 0) + 1;
  }
  return out;
}

/** The items each tab lists, as Rust sent them; undefined where a count says nothing. */
function sectionCount(config: AgentConfigPayload, s: Section): number | undefined {
  switch (s) {
    case "mcp":
      return config.mcp.length;
    case "skills":
      return config.skills.length;
    case "rules":
      return config.rules.length;
    case "hooks":
      return config.hooks.length;
    case "permissions":
      return config.permissions.length;
    default:
      return undefined;
  }
}

/** Below this width (the 800 px window) the tabs become one select; nothing scrolls sideways. */
const TABS_MIN_WIDTH = 720;

function useNarrow(ref: RefObject<HTMLElement | null>, below: number): boolean {
  const [narrow, setNarrow] = useState(false);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const observer = new ResizeObserver(([entry]) => {
      if (entry) setNarrow(entry.contentRect.width < below);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [ref, below]);
  return narrow;
}

/**
 * What each agent loads from disk: MCP servers, skills, rule files, hooks, permissions.
 * Shown read-only; the only changes are copying an MCP server to other agents, connecting
 * Yardmaster's own server, linking or unlinking skills, installing or updating a skill
 * from GitHub, saving a rule file, fixing drift between two, restoring one from a backup,
 * and saving a permission, each a dry run first (`planMcpCopy`, `planSkillLinks`,
 * `planSkillInstall`, `planRuleEdit`, `planDriftFix`, `planRuleRestore`, …), then exactly
 * that plan (`applyWrite`), in the floating write sheet (`WritePanel`), one change per
 * sheet. A health check starts one server on request (`checkMcpServers`). Every label and
 * every check is made in Rust (`config_view.rs`, `health_view.rs`, `write_view.rs`,
 * `yardmaster_agents`). The view stays mounted across tab switches, so a running check,
 * an open editor, and their results survive them.
 *
 * `onWarnings` gets the warning count of every agent's config each time the "All agents"
 * view is read, for the nav badge; nothing reads the config before this view first opens.
 */
export function ConfigView({ sessions, onWarnings }: { sessions: SessionsState; onWarnings?: (count: number) => void }) {
  const { data, loading, error, refresh } = sessions;
  const { t } = useT();
  const MCP_NOTE = t("config.notes.mcp");
  const SKILL_NOTE = t("config.notes.skill");
  const INSTALL_NOTE = t("config.notes.install");
  const UPDATE_NOTE = t("config.notes.update");
  const UPDATE_ALL_NOTE = t("config.notes.updateAll");
  const RULE_NOTE = t("config.notes.rule");
  const PERMISSION_NOTE = t("config.notes.permission");
  const [section, setSection] = useState<Section>("overview");
  const [agent, setAgent] = useState<AgentChoice>("all");
  const [config, setConfig] = useState<AgentConfigPayload | null>(null);
  /** The agent choice `config` answers; while it differs from the control, a new one is loading. */
  const [shownFor, setShownFor] = useState<AgentChoice>("all");
  const [configError, setConfigError] = useState<string | null>(null);
  const [flow, setFlow] = useState<WriteFlow>({ phase: "idle" });
  /** Bumped after a change so the config is read from disk again. */
  const [reload, setReload] = useState(0);
  /** The rule file open in the editor; hidden while a preview of its change is shown. */
  const [editor, setEditor] = useState<EditorState | null>(null);
  /** The source typed in "Add a skill"; kept so a cancelled preview does not lose it. */
  const [skillSpec, setSkillSpec] = useState("");
  /** The latest health check of each MCP server group, by identity. */
  const [health, setHealth] = useState<Readonly<Record<string, HealthRow>>>({});
  /** Groups being checked right now (a check takes up to 10 s). */
  const [checking, setChecking] = useState<ReadonlySet<string>>(new Set());
  const [healthError, setHealthError] = useState<string | null>(null);
  /** Use counts from the transcripts; computed on request, as it reads the history. */
  const [usage, setUsage] = useState<ConfigUsage | null>(null);
  const [counting, setCounting] = useState(false);
  const [usageError, setUsageError] = useState<string | null>(null);
  /** The latest update check of each skill, by folder name; asked of GitHub on a click only. */
  const [updates, setUpdates] = useState<Readonly<Record<string, SkillUpdateRow>>>({});
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [updateError, setUpdateError] = useState<string | null>(null);
  /**
   * Where a finding led: the row to scroll to and flash once its section shows. `n` makes a
   * second click on the same finding act again. The MCP and Skills views are not given it
   * yet; they can read `focus.target` (a skill's file path) when they take a prop for it.
   */
  const [focus, setFocus] = useState<{ section: Section; target: string | null; n: number } | null>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const mainRef = useRef<HTMLElement>(null);
  const narrow = useNarrow(rootRef, TABS_MIN_WIDTH);
  const planSeq = useRef(0);
  const agentRef = useRef(agent);
  agentRef.current = agent;
  const busy = flow.phase === "planning" || flow.phase === "applying" || editor?.phase === "loading";

  const plan = (note: string, ask: () => Promise<WritePreview>, label?: string) => {
    const mine = ++planSeq.current;
    setFlow(label ? { phase: "planning", label } : { phase: "planning" });
    ask()
      .then((preview) => {
        if (planSeq.current === mine) setFlow({ phase: "preview", preview, note });
      })
      .catch((err: unknown) => {
        if (planSeq.current === mine) setFlow({ phase: "failed", message: messageOf(err), at: "plan" });
      });
  };
  const copyMcp = (request: McpCopyRequest) => plan(MCP_NOTE, () => planMcpCopy(request));
  const connectSelf = (to: Agent[]) => plan(MCP_NOTE, () => planMcpConnect(to));
  const disconnectSelf = (to: Agent[]) => plan(MCP_NOTE, () => planMcpDisconnect(to));
  const linkSkills = (request: SkillLinkRequest) => plan(SKILL_NOTE, () => planSkillLinks(request));
  const installSkill = (spec: string) =>
    plan(INSTALL_NOTE, () => planSkillInstall({ spec }), t("config.fetch.skill"));
  const updateSkill = (name: string) =>
    plan(UPDATE_NOTE, () => planSkillUpdate({ spec: name }), t("config.fetch.newVersion"));
  const updateAllSkills = (names: string[]) => {
    if (names.length === 0) return;
    if (names.length === 1 && names[0]) {
      updateSkill(names[0]);
      return;
    }
    plan(UPDATE_ALL_NOTE, () => planSkillUpdates({ names }), t("config.fetch.skills", { count: names.length }));
  };
  const fixDrift = (path: string) => plan(RULE_NOTE, () => planDriftFix({ path }));
  const editPermission = (edit: PermissionEdit) => plan(PERMISSION_NOTE, () => planPermissionEdit(edit));
  const restoreRule = (path: string, backup: string) => plan(RULE_NOTE, () => planRuleRestore({ path, backup }));
  const openEditor = (path: string, file: string) => {
    setEditor({ phase: "loading", file });
    readRuleFile({ path })
      .then((doc) => setEditor({ phase: "editing", doc, text: doc.text }))
      .catch((err: unknown) => {
        setEditor(null);
        setFlow({ phase: "failed", message: messageOf(err), at: "plan" });
      });
  };
  const previewEdit = () => {
    if (editor?.phase !== "editing") return;
    const { doc, text } = editor;
    plan(RULE_NOTE, () => planRuleEdit({ path: doc.path, text }));
  };
  const apply = (preview: WritePreview, note: string) => {
    planSeq.current += 1;
    setFlow({ phase: "applying", preview, note });
    applyWrite(preview.plan_id)
      .then((result) => {
        const worked = result.failed === 0 && result.done > 0;
        const { extra } = preview;
        if (worked && extra?.type === "rule_edit") setEditor(null);
        if (worked && extra?.type === "skill_update") {
          const { name } = extra;
          setUpdates((prev) => ({ ...prev, [name]: { name, state: "current", label: t("config.skills.upToDate"), note: null } }));
        }
        if (extra?.type === "skill_updates") {
          const updated = result.rows.filter((r) => r.outcome === "done" || r.outcome === "skipped").map((r) => r.item);
          if (updated.length > 0) {
            setUpdates((prev) => {
              const next = { ...prev };
              for (const name of updated) {
                next[name] = { name, state: "current", label: t("config.skills.upToDate"), note: null };
              }
              return next;
            });
          }
        }
        const next =
          extra?.type === "skill_install"
            ? {
                label: t("config.share.label"),
                title: t("config.share.title", { name: extra.name }),
                run: () => {
                  const cur = agentRef.current;
                  linkSkills({ names: [extra.name], agents: cur === "all" ? [] : [cur], unlink: false });
                },
              }
            : undefined;
        setFlow(next ? { phase: "done", title: preview.title, result, next } : { phase: "done", title: preview.title, result });
        setReload((n) => n + 1);
      })
      .catch((err: unknown) => setFlow({ phase: "failed", message: messageOf(err), at: "apply" }));
  };
  const close = () => {
    planSeq.current += 1;
    setFlow({ phase: "idle" });
  };
  /** Open the section a finding is about, at its row. */
  const goTo = (f: ConfigFinding) => {
    if (!f.section) return;
    setSection(f.section);
    setFocus((prev) => ({ section: f.section as Section, target: f.target, n: (prev?.n ?? 0) + 1 }));
  };
  /** Link requests follow the agent control: one agent when one is chosen. */
  const skillAgents: SkillLinkRequest["agents"] = agent === "all" ? [] : [agent];

  /** Start the given groups once each; results land on their rows and stay when the tab changes. */
  const check = (identities: string[]) => {
    const fresh = identities.filter((id) => !checking.has(id));
    if (fresh.length === 0) return;
    setHealthError(null);
    setChecking((prev) => new Set([...prev, ...fresh]));
    checkMcpServers({ identities: fresh })
      .then(({ rows }) =>
        setHealth((prev) => {
          const next = { ...prev };
          for (const r of rows) next[r.identity] = r;
          return next;
        }),
      )
      .catch((err: unknown) => setHealthError(messageOf(err)))
      .finally(() =>
        setChecking((prev) => {
          const next = new Set(prev);
          for (const id of fresh) next.delete(id);
          return next;
        }),
      );
  };

  /** Ask GitHub about every skill with a recorded source; one shallow fetch per repository. */
  const checkUpdates = () => {
    if (checkingUpdates) return;
    setCheckingUpdates(true);
    setUpdateError(null);
    checkSkillUpdates({ names: [] })
      .then((rows) => setUpdates(Object.fromEntries(rows.map((r) => [r.name, r]))))
      .catch((err: unknown) => setUpdateError(messageOf(err)))
      .finally(() => setCheckingUpdates(false));
  };

  const countUsage = () => {
    if (counting) return;
    setCounting(true);
    setUsageError(null);
    getConfigUsage()
      .then(setUsage)
      .catch((err: unknown) => setUsageError(messageOf(err)))
      .finally(() => setCounting(false));
  };

  useEffect(() => {
    if (!data) return;
    let cancelled = false;
    setConfigError(null);
    const request: AgentConfigRequest = agent === "all" ? {} : { agent };
    getAgentConfig(request)
      .then((c) => {
        if (cancelled) return;
        setConfig(c);
        setShownFor(agent);
        setConfigError(null);
        if (agent === "all") onWarnings?.(c.warnings);
      })
      .catch((err: unknown) => {
        if (!cancelled) setConfigError(String(err));
      });
    return () => {
      cancelled = true;
    };
  }, [data, agent, reload, onWarnings]);

  /* Scroll the finding's row into view and flash it, once its section has rendered. */
  const shown = config !== null && shownFor === agent;
  useEffect(() => {
    if (!focus?.target || focus.section !== section || !shown) return;
    const target = focus.target;
    const id = window.setTimeout(() => {
      const el = [...(mainRef.current?.querySelectorAll<HTMLElement>("[data-focus-key]") ?? [])].find((e) => e.dataset.focusKey === target);
      if (!el) return;
      el.scrollIntoView({ block: "center", behavior: "smooth" });
      el.setAttribute("data-flash", "");
      window.setTimeout(() => el.removeAttribute("data-flash"), 1600);
    }, 60);
    return () => window.clearTimeout(id);
  }, [focus, section, shown]);

  const warns = config ? warnsBySection(config.findings) : {};
  const tabs: TabOption<Section>[] = sections().map((s) => {
    const warn = s.value === "overview" ? (config?.warnings ?? 0) : (warns[s.value as FindingSection] ?? 0);
    return {
      value: s.value,
      label: warn > 0 ? t("config.tabs.attention", { label: s.label }) : s.label,
      count: config ? sectionCount(config, s.value) : undefined,
      title: warn > 0 ? `${s.title} · ${t("config.tabs.fix", { count: warn })}` : s.title,
    };
  });
  const current = tabs.find((x) => x.value === section);
  const problem = error ?? configError ?? healthError ?? usageError;

  return (
    <div ref={rootRef} className="flex h-full flex-col">
      <ViewHeader title={t("config.title")} subtitle={config?.summary ?? t("config.subtitle")}>
        <Select size="sm" label={t("config.agentLabel")} value={agent} options={agentChoices()} onChange={setAgent} />
        <IconButton label={t("config.scanAgain")} onClick={refresh}>
          <span className={loading ? "shimmer" : ""}>
            <Icon.Refresh />
          </span>
        </IconButton>
      </ViewHeader>

      <div className="px-[var(--view-pad)] pt-1">
        {narrow ? (
          <Select
            label={t("config.sectionLabel")}
            value={section}
            options={tabs.map((x) => ({ value: x.value, label: x.count === undefined ? x.label : t("config.tabs.withCount", { label: x.label, count: x.count }) }))}
            onChange={setSection}
            className="w-full"
          />
        ) : (
          <TabBar label={t("config.sectionLabel")} value={section} tabs={tabs} onChange={setSection} />
        )}
      </div>

      <WritePanel flow={flow} onApply={apply} onClose={close} />
      {editor && flow.phase === "idle" && (
        <RuleEditor
          editor={editor}
          busy={busy}
          onText={(text) => setEditor((e) => (e?.phase === "editing" ? { ...e, text } : e))}
          onPreview={previewEdit}
          onClose={() => setEditor(null)}
        />
      )}

      <main ref={mainRef} role="tabpanel" aria-label={current?.label} className="scroll flex-1 overflow-y-auto px-[var(--view-pad)] pt-3 pb-4">
        {problem && (
          <Notice
            tone="destructive"
            className="mb-3"
            action={
              (!data || !config) && (error ?? configError) ? (
                <Button
                  size="sm"
                  onClick={() => {
                    if (!data) refresh();
                    else setReload((n) => n + 1);
                  }}
                >
                  {t("common.retry")}
                </Button>
              ) : undefined
            }
          >
            {problem}
          </Notice>
        )}
        {!data || !config ? (
          error ?? configError ? null : <SkeletonRows count={5} />
        ) : (
          <div className={`transition-opacity duration-150 ${shownFor === agent ? "" : "opacity-60"}`}>
            {section === "overview" && <Overview config={config} onGo={goTo} onOpen={setSection} />}
            {section === "budget" && <Budget rows={config.budgets} />}
            {section === "mcp" && (
              <McpList
                rows={config.mcp}
                busy={busy}
                health={health}
                checking={checking}
                usage={usage}
                counting={counting}
                onCount={countUsage}
                onCheck={check}
                onCopy={copyMcp}
                onConnectTab={() => setSection("connect")}
              />
            )}
            {section === "skills" && (
              <Skills
                config={config}
                agents={skillAgents}
                busy={busy}
                usage={usage}
                counting={counting}
                onCount={countUsage}
                spec={skillSpec}
                onSpec={setSkillSpec}
                onInstall={installSkill}
                onLink={linkSkills}
                updates={updates}
                checkingUpdates={checkingUpdates}
                updateError={updateError}
                onCheckUpdates={checkUpdates}
                onUpdate={updateSkill}
                onUpdateAll={updateAllSkills}
              />
            )}
            {section === "rules" && (
              <Rules
                rules={config.rules}
                drift={config.drift}
                busy={busy || editor !== null}
                reload={reload}
                onEdit={openEditor}
                onFixDrift={fixDrift}
                onRestore={restoreRule}
              />
            )}
            {section === "hooks" && <Hooks rows={config.hooks} />}
            {section === "permissions" && (
              <Permissions
                groups={config.permissions}
                focusKey={focus?.section === "permissions" ? focus.target : null}
                busy={busy}
                onPreview={editPermission}
              />
            )}
            {section === "connect" && <Connect busy={busy} reload={reload} onConnect={connectSelf} onDisconnect={disconnectSelf} />}
            <Footnotes
              durationMs={data.duration_ms}
              lead={t("config.footnote")}
              notes={data.notes}
            />
          </div>
        )}
      </main>
    </div>
  );
}

/* --- connect --------------------------------------------------------------------------- */

/**
 * What points the agents at Yardmaster: its own MCP server (connect and disconnect through
 * each agent's own command, a test start, a switch per tool) and Claude Code's status line
 * relay (the plan limits). Both write only through the sheet, after a dry run.
 */
function Connect({
  busy,
  reload,
  onConnect,
  onDisconnect,
}: {
  busy: boolean;
  reload: number;
  onConnect: (to: Agent[]) => void;
  onDisconnect: (to: Agent[]) => void;
}) {
  const { t } = useT();
  return (
    <div className="flex flex-col gap-2 pb-3">
      <YardmasterMcp busy={busy} reload={reload} onConnect={onConnect} onDisconnect={onDisconnect} />
      <ConfigSection title={t("config.connect.statusTitle")} hint={t("config.connect.statusHint")}>
        <StatusLineSetup withCopy />
      </ConfigSection>
    </div>
  );
}

/* --- overview ------------------------------------------------------------------------ */

/**
 * Four readouts that open their tab, then one list of findings: "Worth fixing" first
 * (`warn`: a warning triangle), then "Worth knowing" (`info`: a hollow ring), each mark
 * with its word, so colour is never the only carrier. A finding that names a section
 * opens it, scrolled to the row.
 */
function Overview({ config, onGo, onOpen }: { config: AgentConfigPayload; onGo: (f: ConfigFinding) => void; onOpen: (s: Section) => void }) {
  const { t } = useT();
  const fix = config.findings.filter((f) => f.severity === "warn");
  const know = config.findings.filter((f) => f.severity !== "warn");
  const warns = warnsBySection(config.findings);
  const tile = (s: FindingSection, label: string, count: number) => {
    const n = warns[s] ?? 0;
    return (
      <StatCard
        key={s}
        label={label}
        value={String(count)}
        detail={
          n > 0 ? (
            <span className="inline-flex items-center gap-1.5 text-warning-ink">
              <WarnMark />
              {t("config.tabs.fix", { count: n })}
            </span>
          ) : (
            t("config.overview.tileClear")
          )
        }
        onOpen={() => onOpen(s)}
        openTitle={t("config.overview.openTab", { section: label })}
      />
    );
  };
  return (
    <div className="flex flex-col gap-4 pb-2">
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        {tile("mcp", t("config.section.mcp"), config.mcp.length)}
        {tile("skills", t("config.section.skills"), config.skills.length)}
        {tile("rules", t("config.overview.ruleFiles"), config.rules.length)}
        {tile("permissions", t("config.section.permissions"), config.permissions.length)}
      </div>
      {config.findings.length === 0 ? (
        <Empty title={t("config.overview.emptyTitle")} hint={t("config.overview.emptyHint")} />
      ) : (
        <Card padding="none" aria-label={t("config.overview.findings")}>
          <header className="flex flex-wrap items-baseline gap-x-3 gap-y-0.5 border-b border-border px-4 py-2.5">
            <h3 className="text-title font-strong text-foreground">{t("config.overview.fixCount", { count: fix.length })}</h3>
            <span className="text-meta text-muted-foreground">{t("config.overview.knowCount", { count: know.length })}</span>
            <span className="ml-auto min-w-0 truncate text-meta text-muted-foreground" title={t("config.overview.knowHint")}>
              {t("config.overview.fixHint")}
            </span>
          </header>
          <ul className="flex flex-col divide-y divide-border">
            {[...fix, ...know].map((f) => (
              <FindingItem key={f.key} finding={f} onGo={onGo} />
            ))}
          </ul>
        </Card>
      )}
    </div>
  );
}

/** The severity as a mark and a word: a warning triangle, or a hollow ring. */
function Severity({ warn }: { warn: boolean }) {
  const { t } = useT();
  return (
    <span className={`inline-flex shrink-0 items-center gap-1 text-fine font-medium ${warn ? "text-warning-ink" : "text-muted-foreground"}`}>
      {warn ? <WarnMark /> : <span className="h-2 w-2 shrink-0 rounded-full border border-muted-foreground" aria-hidden />}
      {warn ? t("config.overview.fixWord") : t("config.overview.knowWord")}
    </span>
  );
}

function FindingItem({ finding: f, onGo }: { finding: ConfigFinding; onGo: (f: ConfigFinding) => void }) {
  const { t } = useT();
  const [copied, setCopied] = useState(false);
  const copyLine = () => {
    if (!f.copy_line) return;
    void copyText(f.copy_line).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    });
  };
  const goLabel = sections().find((s) => s.value === f.section)?.label;
  const body = (
    <>
      <div className="flex min-w-0 flex-wrap items-baseline gap-x-2">
        <Severity warn={f.severity === "warn"} />
        <span className="text-title font-medium text-foreground [text-wrap:pretty]">{f.message}</span>
      </div>
      <div className="truncate text-meta text-muted-foreground" title={f.path}>
        {[f.agent, f.file, f.project].filter(Boolean).join(" · ")}
      </div>
      {f.copy_line && (
        <div className="truncate font-mono text-meta text-soft-foreground" title={t("config.finding.removeFrom", { file: f.file })}>
          {f.copy_line}
        </div>
      )}
    </>
  );
  return (
    <li className="group/row flex items-start gap-2.5 px-4 py-2.5 transition-colors duration-150 hover:bg-muted">
      {goLabel ? (
        <button
          type="button"
          onClick={() => onGo(f)}
          title={f.target ? t("config.finding.openAt", { section: goLabel }) : t("config.finding.open", { section: goLabel })}
          className="flex min-w-0 flex-1 flex-col gap-0.5 text-left outline-none focus-visible:underline"
        >
          {body}
        </button>
      ) : (
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">{body}</div>
      )}
      {f.copy_line && (
        <RowActions>
          <Button size="sm" title={t("config.finding.copyTitle", { file: f.file })} onClick={copyLine}>
            {copied ? t("config.finding.copied") : t("config.finding.copyLine")}
          </Button>
        </RowActions>
      )}
      {goLabel && (
        <span className="shrink-0 self-center">
          <Button
            size="sm"
            variant="secondary"
            trailing={<Icon.ChevronRight />}
            title={f.target ? t("config.finding.openAt", { section: goLabel }) : undefined}
            onClick={() => onGo(f)}
          >
            {t("config.finding.open", { section: goLabel })}
          </Button>
        </span>
      )}
    </li>
  );
}

/* --- permissions ------------------------------------------------------------------ */

/** How many values of one rule list show before "Show all". */
const VALUES_SHOWN = 6;

/**
 * One collapsible box per agent: its mark and name, a one-line summary, a warning when a
 * finding concerns it, and inside one sub-section per file (global first, project and local
 * folded). Groups with a warning start open, and so does the one a finding led to.
 */
function Permissions({
  groups,
  focusKey,
  busy,
  onPreview,
}: {
  groups: ConfigPermissionGroup[];
  focusKey: string | null;
  busy: boolean;
  onPreview: (edit: PermissionEdit) => void;
}) {
  const { t } = useT();
  const [toggled, toggle] = useOpenSet();
  /** The file whose permissions are open in the editor, by section key. */
  const [editing, setEditing] = useState<string | null>(null);
  /* A group a finding led to opens, unless it already is (a risky one starts open). */
  useEffect(() => {
    const g = groups.find((x) => x.key === focusKey);
    if (g && !g.risky && !toggled.has(g.key)) toggle(g.key);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focusKey]);
  if (groups.length === 0) return <Empty title={t("config.permissions.emptyTitle")} hint={t("config.permissions.emptyHint")} />;
  return (
    <div className="flex flex-col gap-3 pt-2">
      {groups.map((g) => (
        <PermissionBox
          key={g.key}
          group={g}
          open={g.risky !== toggled.has(g.key)}
          onToggle={() => toggle(g.key)}
          editing={editing}
          onEdit={setEditing}
          busy={busy}
          onPreview={onPreview}
        />
      ))}
    </div>
  );
}

function PermissionBox({
  group: g,
  open,
  onToggle,
  editing,
  onEdit,
  busy,
  onPreview,
}: {
  group: ConfigPermissionGroup;
  open: boolean;
  onToggle: () => void;
  editing: string | null;
  onEdit: (key: string | null) => void;
  busy: boolean;
  onPreview: (edit: PermissionEdit) => void;
}) {
  const { t } = useT();
  const [flipped, flip] = useOpenSet();
  return (
    <section
      data-focus-key={g.key}
      className="rounded-xl bg-muted transition-colors duration-300 data-[flash]:bg-primary/15"
      aria-label={g.agent}
    >
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={open}
        className="flex w-full min-w-0 items-center gap-2.5 px-3 py-2 text-left outline-none hover:bg-muted focus-visible:bg-muted"
      >
        <Chevron open={open} />
        <AgentTile agent={agentId(g.agent_id)} label={g.agent} />
        <span className="shrink-0 text-title font-semibold text-foreground">{g.agent}</span>
        <span className="min-w-0 truncate font-mono text-meta text-soft-foreground" title={g.summary}>
          {g.summary}
        </span>
        {g.risky && (
          <span className="ml-auto inline-flex shrink-0 items-center gap-1.5 text-meta text-primary-ink">
            <WarnMark />
            {t("config.permissions.warnings", { count: g.warnings.length })}
          </span>
        )}
      </button>
      {g.risky && (
        <ul className="flex flex-col gap-0.5 px-3 pb-2 pl-[52px]">
          {g.warnings.map((w) => (
            <li key={w} className="text-meta text-soft-foreground [text-wrap:pretty]">
              {w}
            </li>
          ))}
        </ul>
      )}
      {open && (
        <div className="flex flex-col divide-y divide-border border-t border-border">
          {g.sections.map((s) => (
            <PermissionPart
              key={s.key}
              agent={g.agent_id}
              section={s}
              open={(s.scope !== "local") !== flipped.has(s.key) || editing === s.key}
              onToggle={() => flip(s.key)}
              editing={editing === s.key}
              onEdit={(on) => onEdit(on ? s.key : null)}
              busy={busy}
              onPreview={onPreview}
            />
          ))}
          {g.trust.length > 0 && <TrustPart group={g} />}
        </div>
      )}
    </section>
  );
}

function PermissionPart({
  agent,
  section: s,
  open,
  onToggle,
  editing,
  onEdit,
  busy,
  onPreview,
}: {
  agent: Agent;
  section: ConfigPermissionSection;
  open: boolean;
  onToggle: () => void;
  editing: boolean;
  onEdit: (on: boolean) => void;
  busy: boolean;
  onPreview: (edit: PermissionEdit) => void;
}) {
  const { t } = useT();
  const [all, toggleAll] = useOpenSet();
  const canEdit = editableKind(agent, s.path) !== null;
  return (
    <div>
      <div className="flex min-w-0 items-center">
        <button
          type="button"
          onClick={onToggle}
          aria-expanded={open}
          className="flex w-full min-w-0 items-baseline gap-2 px-3 py-1.5 text-left outline-none hover:bg-muted focus-visible:bg-muted"
        >
          <Chevron open={open} />
          <span className="shrink-0 text-title font-medium text-foreground">{s.label}</span>
          <span className="min-w-0 truncate text-meta text-muted-foreground" title={s.path}>
            {s.file}
          </span>
          <span className="tnum ml-auto shrink-0 text-meta text-muted-foreground">{s.count}</span>
        </button>
        {canEdit && !editing && (
          <span className="mr-2 shrink-0">
            <Button size="sm" disabled={busy} onClick={() => onEdit(true)} title={t("config.permissions.editTitle", { file: s.file })}>
              {t("config.permissions.edit")}
            </Button>
          </span>
        )}
      </div>
      {editing && <PermissionEditor agent={agent} section={s} busy={busy} onPreview={onPreview} onClose={() => onEdit(false)} />}
      {open && !editing && (
        <ul className="flex flex-col gap-1.5 px-3 pb-2 pl-[34px]">
          {s.rows.map((p) => {
            const more = p.values.length - VALUES_SHOWN;
            const shown = more > 0 && !all.has(p.key) ? p.values.slice(0, VALUES_SHOWN) : p.values;
            return (
              <li key={p.key} className="flex min-w-0 flex-col gap-0.5">
                <div className="flex items-baseline gap-2">
                  <span className="font-mono text-meta font-semibold text-foreground">{p.setting}</span>
                  {p.values.length > 1 && <span className="tnum text-meta text-muted-foreground">{p.values.length}</span>}
                </div>
                <ul className="flex flex-col">
                  {shown.map((v, i) => (
                    <li key={`${v}${i}`} className="truncate font-mono text-meta text-soft-foreground" title={v}>
                      {v}
                    </li>
                  ))}
                </ul>
                {more > 0 && (
                  <button type="button" onClick={() => toggleAll(p.key)} className="self-start text-meta text-muted-foreground underline-offset-2 hover:text-foreground hover:underline">
                    {all.has(p.key) ? t("config.permissions.showFewer") : t("config.permissions.showAll", { count: p.values.length })}
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

/** The per-project folder-trust records, folded into one line. */
function TrustPart({ group: g }: { group: ConfigPermissionGroup }) {
  const { t } = useT();
  const [open, toggle] = useOpenSet();
  const isOpen = open.has(g.key);
  return (
    <div>
      <button
        type="button"
        onClick={() => toggle(g.key)}
        aria-expanded={isOpen}
        className="flex w-full min-w-0 items-baseline gap-2 px-3 py-1.5 text-left outline-none hover:bg-muted focus-visible:bg-muted"
      >
        <Chevron open={isOpen} />
        <span className="shrink-0 text-title font-medium text-foreground">{t("config.permissions.trust")}</span>
        <span className="min-w-0 truncate text-meta text-muted-foreground">{g.trust_summary}</span>
      </button>
      {isOpen && (
        <ul className="flex flex-col px-3 pb-2 pl-[34px]">
          {g.trust.map((p) => (
            <li key={p.key} className="flex min-w-0 items-baseline gap-2 text-meta">
              <span className="min-w-0 truncate font-mono text-soft-foreground" title={p.path}>
                {p.project ?? p.file}
              </span>
              <span className="ml-auto shrink-0 text-muted-foreground">{p.values.join(", ")}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
