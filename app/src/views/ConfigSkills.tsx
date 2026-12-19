import { useEffect, useRef, useState, type ReactNode } from "react";
import { ConfigBox, ConfigSection } from "../components/ConfigBox";
import { AgentTile, Icon } from "../components/icons";
import { Button, SectionLabel } from "../components/ui";
import { useT } from "../i18n";
import { getConfig, getSkillDetail, patchSettings, searchSkillRepos, skillSources } from "../lib/ipc";
import {
  agentId,
  type Agent,
  type AgentConfigPayload,
  type ConfigSkill,
  type ConfigSkillColumn,
  type ConfigSkillProblem,
  type ConfigUsage,
  type ConfigUsageRow,
  type SkillCellState,
  type SkillDetail,
  type SkillLinkRequest,
  type SkillRepo,
  type SkillSourceView,
  type SkillUpdateRow,
} from "../types";
import { Chevron, Empty, RowActions, usageNote, UsageBar, messageOf } from "./ConfigParts";

/** Wait this long after the last keystroke before asking GitHub. */
const SEARCH_DELAY_MS = 450;
const SEARCH_MIN_CHARS = 2;
/** `owner/repo`, `owner/repo/path`, optionally `@ref`: already a source, nothing to search for. */
const SOURCE_SHAPE = /^[\w.-]+\/[\w.-]+(\/[^\s@]*)?(@\S+)?$/;

/* --- updates ------------------------------------------------------------------------ */

/** The "Check for updates" line: how many skills have a known source, what the check found, and an "Update all" button when updates exist. */
function UpdateBar({
  sources,
  updates,
  checking,
  error,
  busy,
  onCheck,
  onUpdateAll,
}: {
  sources: SkillSourceView[];
  updates: Readonly<Record<string, SkillUpdateRow>>;
  checking: boolean;
  error: string | null;
  busy: boolean;
  onCheck: () => void;
  onUpdateAll: (names: string[]) => void;
}) {
  const { t } = useT();
  if (sources.length === 0) return null;
  const rows = Object.values(updates);
  const sourceNames = new Set(sources.map((s) => s.name));
  const available = rows
    .filter((r) => r.state === "available" && sourceNames.has(r.name))
    .map((r) => r.name)
    .sort((a, b) => a.localeCompare(b));
  const count = (state: SkillUpdateRow["state"]) => rows.filter((r) => r.state === state).length;
  const found = [
    available.length > 0 && t("config.updates.available", { count: available.length }),
    count("current") > 0 && t("config.updates.current", { count: count("current") }),
    count("unknown") > 0 && t("config.updates.unknown", { count: count("unknown") }),
  ].filter(Boolean);
  return (
    <>
      <Button size="sm" disabled={checking || busy} title={t("config.updates.note")} onClick={onCheck}>
        {checking ? t("config.updates.checking") : rows.length > 0 ? t("config.updates.checkAgain") : t("config.updates.check")}
      </Button>
      <span className={`text-fine ${error ? "text-destructive-ink" : available.length > 0 && !checking ? "text-primary-ink" : "text-muted-foreground"}`}>
        {error ??
          (checking
            ? t("config.updates.asking")
            : found.length > 0
              ? found.join(" · ")
              : t("config.updates.sources", { count: sources.length }))}
      </span>
      {available.length > 0 && !checking && (
        <span className="ml-auto shrink-0">
          <Button
            variant="soft"
            icon={<Icon.Download />}
            disabled={busy}
            title={
              available.length === 1
                ? t("config.updates.previewOne", { name: available[0] ?? "" })
                : t("config.updates.previewAll", { count: available.length })
            }
            onClick={() => onUpdateAll(available)}
          >
            {available.length === 1 ? t("config.updates.updateOne") : t("config.updates.updateAll", { count: available.length })}
          </Button>
        </span>
      )}
    </>
  );
}

/** A skill's update state beside its name; "Update…" opens the dry run. */
function UpdateMark({
  name,
  row,
  busy,
  onUpdate,
}: {
  name: string;
  row: SkillUpdateRow | undefined;
  busy: boolean;
  onUpdate: (name: string) => void;
}) {
  const { t } = useT();
  if (!row) return null;
  if (row.state === "available")
    return (
      <span className="flex shrink-0 items-center gap-1.5">
        <span className="text-fine font-medium text-primary-ink" title={row.note ?? undefined}>
          {row.label}
        </span>
        <Button size="sm" variant="secondary" disabled={busy} title={t("config.updates.previewOne", { name })} onClick={() => onUpdate(name)}>
          {t("config.updates.update")}
        </Button>
      </span>
    );
  return (
    <span className="shrink-0 text-fine text-muted-foreground" title={row.note ?? undefined}>
      {row.label}
    </span>
  );
}

/* --- cell states --------------------------------------------------------------------- */

const STATE_STYLE: Record<SkillCellState, string> = {
  link: "text-muted-foreground",
  shared: "text-muted-foreground",
  copy: "text-soft-foreground",
  stale: "text-primary-ink font-medium",
  own: "text-soft-foreground",
  none: "text-muted-foreground",
  unsupported: "text-muted-foreground",
};

const STATE_PATHS: Record<SkillCellState, ReactNode> = {
  link: <path d="M6.5 9.5l3-3M5.2 8 3.9 9.3a2 2 0 0 0 2.8 2.8L8 10.8M10.8 8l1.3-1.3a2 2 0 0 0-2.8-2.8L8 5.2" />,
  shared: (
    <>
      <circle cx="8" cy="8" r="5.5" />
      <path d="M5.6 8.2 7.3 9.9 10.5 6.2" />
    </>
  ),
  copy: (
    <>
      <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
      <path d="M10.5 3.5v-.5a1 1 0 0 0-1-1h-6a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h.5" />
    </>
  ),
  stale: (
    <>
      <path d="M8 2.5 14 13H2L8 2.5Z" />
      <path d="M8 6.8v3M8 11.6v.1" />
    </>
  ),
  own: (
    <>
      <circle cx="8" cy="8" r="5.5" />
      <circle cx="8" cy="8" r="1.6" />
    </>
  ),
  none: <path d="M3.5 8h9" strokeDasharray="2 2" />,
  unsupported: (
    <>
      <circle cx="8" cy="8" r="5.5" />
      <path d="M4.2 11.8 11.8 4.2" />
    </>
  ),
};

function StateIcon({ state }: { state: SkillCellState }) {
  return (
    <svg
      viewBox="0 0 16 16"
      width="12"
      height="12"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      {STATE_PATHS[state]}
    </svg>
  );
}

/** Icon and word; the sentence is the tooltip. */
function StateMark({ state, label, detail }: { state: SkillCellState; label: string; detail: string }) {
  return (
    <span className={`inline-flex items-center justify-end gap-1 text-meta ${STATE_STYLE[state]}`} title={detail}>
      <StateIcon state={state} />
      <span className="truncate">{label}</span>
    </span>
  );
}

/* --- add a skill --------------------------------------------------------------------- */

/** "Add a skill": a GitHub source (typed, or picked from a search) and a Preview; nothing from it runs. */
function AddSkill({
  spec,
  busy,
  onSpec,
  onInstall,
}: {
  spec: string;
  busy: boolean;
  onSpec: (spec: string) => void;
  onInstall: (spec: string) => void;
}) {
  const { t } = useT();
  const ready = spec.trim() !== "" && !busy;
  const [repos, setRepos] = useState<SkillRepo[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  /** Each request gets a number; an answer that is not the latest is dropped. */
  const latest = useRef(0);

  useEffect(() => {
    const query = spec.trim();
    const seq = ++latest.current;
    if (query.length < SEARCH_MIN_CHARS || SOURCE_SHAPE.test(query)) {
      setRepos(null);
      setSearching(false);
      setSearchError(null);
      return;
    }
    setSearching(true);
    const timer = window.setTimeout(() => {
      searchSkillRepos(query)
        .then((found) => {
          if (seq !== latest.current) return;
          setRepos(found);
          setSearchError(null);
          setSearching(false);
        })
        .catch((err: unknown) => {
          if (seq !== latest.current) return;
          setRepos(null);
          setSearchError(messageOf(err));
          setSearching(false);
        });
    }, SEARCH_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [spec]);

  /** The result list is an overlay: open while typing or focused, closed by Escape, a pick, or a click outside. */
  const [listOpen, setListOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const wrap = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!listOpen) return;
    const away = (e: MouseEvent) => {
      if (wrap.current && !wrap.current.contains(e.target as Node)) setListOpen(false);
    };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [listOpen]);

  useEffect(() => setActive(-1), [repos]);

  const hasList = searching || searchError !== null || repos !== null;
  const show = listOpen && hasList;
  const found = repos ?? [];
  const listboxShown = show && !searching && found.length > 0;
  const pick = (name: string) => {
    onSpec(name);
    setListOpen(false);
  };

  return (
    <ConfigSection title={t("config.add.title")} hint={t("config.add.hint")}>
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <div ref={wrap} className="relative w-80 max-w-full">
          <input
            type="text"
            role="combobox"
            aria-expanded={show}
            aria-controls={listboxShown ? "skill-search-results" : undefined}
            aria-activedescendant={listboxShown && active >= 0 ? `skill-search-option-${active}` : undefined}
            aria-autocomplete="list"
            aria-label={t("config.add.sourceLabel")}
            placeholder={t("config.add.placeholder")}
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            value={spec}
            onFocus={() => setListOpen(true)}
            onChange={(e) => {
              setListOpen(true);
              onSpec(e.target.value);
            }}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown" && show && found.length > 0) {
                e.preventDefault();
                setActive((i) => (i + 1) % found.length);
              } else if (e.key === "ArrowUp" && show && found.length > 0) {
                e.preventDefault();
                setActive((i) => (i <= 0 ? found.length - 1 : i - 1));
              } else if (e.key === "Escape" && show) {
                e.preventDefault();
                e.stopPropagation();
                setListOpen(false);
              } else if (e.key === "Enter") {
                const chosen = show ? found[active] : undefined;
                if (chosen) {
                  e.preventDefault();
                  pick(chosen.name);
                } else if (ready) onInstall(spec.trim());
              }
            }}
            className="h-7 w-full rounded-sm bg-muted px-2 font-mono text-ui text-foreground outline-none transition-[background-color,box-shadow] duration-150 placeholder:text-muted-foreground focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
          />
          {show && (
            <div className="rise absolute top-full left-0 z-30 mt-1 w-[min(34rem,calc(100vw-3rem))] overflow-hidden rounded-md bg-background shadow-lg">
              <div className="scroll max-h-64 overflow-y-auto p-1">
                {searching && <div className="px-2 py-1 text-fine text-muted-foreground">{t("config.add.searching")}</div>}
                {searchError && <div className="px-2 py-1 text-fine text-destructive-ink">{searchError}</div>}
                {!searching && repos && repos.length === 0 && (
                  <div className="px-2 py-1 text-fine text-muted-foreground">{t("config.add.noMatch")}</div>
                )}
                {!searching && found.length > 0 && (
                  <ul id="skill-search-results" role="listbox" aria-label={t("config.add.repos")} className="flex flex-col gap-px">
                    {found.map((r, i) => (
                      <li key={r.name} id={`skill-search-option-${i}`} role="option" aria-selected={i === active}>
                        <button
                          type="button"
                          tabIndex={-1}
                          title={t("config.add.use", { name: r.name })}
                          onMouseEnter={() => setActive(i)}
                          onClick={() => pick(r.name)}
                          className={`flex w-full items-baseline gap-2 rounded-md px-2 py-1 text-left ${i === active ? "bg-accent" : "hover:bg-muted"}`}
                        >
                          <span className="shrink-0 font-mono text-ui text-foreground">{r.name}</span>
                          <span className="min-w-0 flex-1 truncate text-meta text-muted-foreground" title={r.description ?? undefined}>
                            {r.description ?? t("config.add.noDescription")}
                          </span>
                          <span className="shrink-0 text-fine text-muted-foreground">
                            {t("config.add.stars", { stars: r.stars_label })}{r.updated ? ` · ${r.updated}` : ""}
                          </span>
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
              <div className="border-t border-border px-3 py-1 text-fine text-muted-foreground">{t("config.add.results")}</div>
            </div>
          )}
        </div>
        <Button variant="secondary" disabled={!ready} title={t("config.add.previewTitle")} onClick={() => onInstall(spec.trim())}>
          {t("config.add.preview")}
        </Button>
      </div>
    </ConfigSection>
  );
}

/* --- the matrix ---------------------------------------------------------------------- */

export function Skills({
  config,
  agents,
  busy,
  usage,
  counting,
  onCount,
  spec,
  onSpec,
  onInstall,
  onLink,
  updates,
  checkingUpdates,
  updateError,
  onCheckUpdates,
  onUpdate,
  onUpdateAll,
}: {
  config: AgentConfigPayload;
  agents: SkillLinkRequest["agents"];
  busy: boolean;
  usage: ConfigUsage | null;
  counting: boolean;
  onCount: () => void;
  spec: string;
  onSpec: (spec: string) => void;
  onInstall: (spec: string) => void;
  onLink: (request: SkillLinkRequest) => void;
  updates: Readonly<Record<string, SkillUpdateRow>>;
  checkingUpdates: boolean;
  updateError: string | null;
  onCheckUpdates: () => void;
  onUpdate: (name: string) => void;
  onUpdateAll: (names: string[]) => void;
}) {
  const { t } = useT();
  /** Skills with a recorded GitHub source; read from disk again whenever the config is. */
  const [sources, setSources] = useState<SkillSourceView[]>([]);
  const [hidden, setHidden] = useState<Agent[]>([]);
  const [hideError, setHideError] = useState<string | null>(null);
  const [open, setOpen] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    getConfig()
      .then((c) => {
        if (alive) setHidden(c.config.app.skills_hidden_agents);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    let alive = true;
    skillSources()
      .then((found) => {
        if (alive) setSources(found);
      })
      .catch(() => {
        if (alive) setSources([]);
      });
    return () => {
      alive = false;
    };
  }, [config]);

  const toggleColumn = (agent: Agent) => {
    const key = agentId(agent);
    setHideError(null);
    setHidden((prev) => (prev.some((h) => agentId(h) === key) ? prev.filter((h) => agentId(h) !== key) : [...prev, agent]));
    void patchSettings((cur) => {
      const list = cur.skills_hidden_agents;
      const next = list.some((h) => agentId(h) === key) ? list.filter((h) => agentId(h) !== key) : [...list, agent];
      return { skills_hidden_agents: next };
    }).catch((err: unknown) => {
      setHideError(messageOf(err));
      getConfig()
        .then((fresh) => setHidden(fresh.config.app.skills_hidden_agents))
        .catch(() =>
          setHidden((prev) => (prev.some((h) => agentId(h) === key) ? prev.filter((h) => agentId(h) !== key) : [...prev, agent])),
        );
    });
  };

  const add = <AddSkill spec={spec} busy={busy} onSpec={onSpec} onInstall={onInstall} />;

  if (open !== null) {
    return (
      <SkillDetailPanel
        name={open}
        usage={usage}
        onBack={() => setOpen(null)}
      />
    );
  }

  if (config.skills.length === 0)
    return (
      <>
        {add}
        <Empty title={t("config.skills.emptyTitle")} hint={t("config.skills.emptyHint")} />
      </>
    );

  const isHidden = (c: ConfigSkillColumn) => hidden.some((h) => agentId(h) === agentId(c.agent_id));
  const columns = config.skill_columns.filter((c) => !isHidden(c));
  const grid = { gridTemplateColumns: `minmax(0,1fr) repeat(${columns.length}, 84px)` };
  const sourceOf = (name: string): SkillSourceView | undefined => sources.find((x) => x.name === name);
  const used = (name: string): ConfigUsageRow | undefined => usage?.skills.find((u) => u.name === name);
  const cellOf = (s: ConfigSkill, c: ConfigSkillColumn) => s.cells.find((x) => agentId(x.agent_id) === agentId(c.agent_id));
  const missingIn = (s: ConfigSkill, c: ConfigSkillColumn) => s.canonical && cellOf(s, c)?.state === "none";
  const linkable = (s: ConfigSkill) => s.canonical && s.cells.some((c) => c.state === "none");
  const filtered = (c: ConfigSkillColumn) => agents.length === 0 || agents.some((a) => agentId(a) === agentId(c.agent_id));
  // The agents the "link missing" button targets: shown, linkable by Yardmaster, and not filtered out.
  const syncTargets = columns.filter((c) => c.can_link && filtered(c));
  const missing = config.skills.reduce((n, s) => n + syncTargets.filter((c) => missingIn(s, c)).length, 0);

  return (
    <div className="pb-3">
      {add}
      <ConfigSection title={t("config.section.skills")} count={config.skills.length}>
        <ConfigBox className="gap-2.5">
          <div className="flex min-w-0 items-center gap-2 [&>span]:min-w-0 [&>span]:truncate" title={usageNote()}>
            <UsageBar usage={usage} counting={counting} onCount={onCount} />
          </div>
          {sources.length > 0 && (
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-t border-border pt-2">
              <UpdateBar
                sources={sources}
                updates={updates}
                checking={checkingUpdates}
                error={updateError}
                busy={busy}
                onCheck={onCheckUpdates}
                onUpdateAll={onUpdateAll}
              />
            </div>
          )}
          <div className="flex flex-wrap items-center gap-x-1.5 gap-y-1 border-t border-border pt-2">
            <span className="pr-1 text-fine text-muted-foreground">{t("config.skills.columns")}</span>
            {config.skill_columns.map((c) => {
              const off = isHidden(c);
              return (
                <Button
                  key={agentId(c.agent_id)}
                  size="sm"
                  variant={off ? "ghost" : "secondary"}
                  icon={
                    <span className={`inline-flex [&_.agent-tile]:h-4 [&_.agent-tile]:w-4 [&_.agent-tile]:bg-transparent [&_svg]:h-3 [&_svg]:w-3 ${off ? "opacity-60" : ""}`}>
                      <AgentTile agent={agentId(c.agent_id)} label={c.agent} muted={off} />
                    </span>
                  }
                  title={off ? t("config.skills.showColumn", { agent: c.agent }) : t("config.skills.hideColumn", { agent: c.agent })}
                  onClick={() => toggleColumn(c.agent_id)}
                >
                  <span className={off ? "line-through decoration-muted-foreground/60" : ""}>{c.agent}</span>
                </Button>
              );
            })}
            {hideError && <span className="text-fine text-destructive-ink">{hideError}</span>}
          </div>
        </ConfigBox>
        <div className="rounded-md bg-muted">
          <div className="grid items-end gap-3 border-b border-border px-3 py-1.5" style={grid}>
            <span className="flex items-center gap-2">
              <span className="text-ui font-semibold text-soft-foreground">{t("config.skills.skill")}</span>
              {missing > 0 && (
                <Button
                  size="sm"
                  disabled={busy}
                  title={t("config.skills.linkAllTitle")}
                  onClick={() =>
                    onLink({ names: [], agents: syncTargets.map((c) => c.agent_id), unlink: false })
                  }
                >
                  {t("config.skills.linkAll")}
                </Button>
              )}
            </span>
            {columns.map((c) => (
              <span key={agentId(c.agent_id)} className="truncate text-right text-fine text-muted-foreground" title={c.reads_shared ? t("config.skills.readsShared", { agent: c.agent }) : c.agent}>
                {c.agent}
              </span>
            ))}
          </div>
          <ul className="flex flex-col">
            {config.skills.map((s) => (
              <li key={s.key} className="group/row grid items-center gap-3 border-b border-border px-3 py-2 last:border-b-0 hover:bg-muted/60" style={grid}>
            <div className="min-w-0">
              <div className="flex items-baseline gap-2">
                <button
                  type="button"
                  title={sourceOf(s.name) ? `${t("config.skills.open", { name: s.name })}\n${sourceOf(s.name)?.source} · ${sourceOf(s.name)?.recorded_by}` : t("config.skills.open", { name: s.name })}
                  onClick={() => setOpen(s.name)}
                  className="min-w-0 truncate text-left text-title font-medium text-foreground hover:underline"
                >
                  {s.name}
                </button>
                {s.canonical && <UpdateMark name={s.name} row={updates[s.name]} busy={busy} onUpdate={onUpdate} />}
                {(linkable(s) || s.cells.some((c) => c.state === "link")) && (
                  <RowActions>
                    {linkable(s) && (
                      <Button
                        size="sm"
                        disabled={busy}
                        title={t("config.share.title", { name: s.name })}
                        onClick={() => onLink({ names: [s.name], agents, unlink: false })}
                      >
                        {t("config.skills.link")}
                      </Button>
                    )}
                    {s.cells.some((c) => c.state === "link") && (
                      <Button
                        size="sm"
                        disabled={busy}
                        title={t("config.skills.unlinkTitle", { name: s.name })}
                        onClick={() => onLink({ names: [s.name], agents, unlink: true })}
                      >
                        {t("config.skills.unlink")}
                      </Button>
                    )}
                  </RowActions>
                )}
              </div>
              {s.description && (
                <div className="truncate text-meta text-muted-foreground" title={s.description}>
                  {s.description}
                </div>
              )}
              {used(s.name) && <div className="truncate text-meta text-muted-foreground">{used(s.name)?.label}</div>}
              {s.projects.length > 0 && (
                <div className="truncate text-meta text-muted-foreground" title={s.projects.join("\n")}>
                  {s.projects.join(" · ")}
                </div>
              )}
              <SkillProblems problems={s.problems} />
            </div>
            {columns.map((c) => {
              const cell = cellOf(s, c);
              return cell ? (
                <StateMark key={agentId(c.agent_id)} state={cell.state} label={cell.label} detail={cell.detail} />
              ) : (
                <span key={agentId(c.agent_id)} />
              );
            })}
              </li>
            ))}
          </ul>
        </div>
      </ConfigSection>
      <Legend legend={config.skill_legend} />
    </div>
  );
}

function Legend({ legend }: { legend: AgentConfigPayload["skill_legend"] }) {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  return (
    <div className="px-2.5 pt-3">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className="flex items-center gap-1.5 rounded-sm text-fine font-medium text-soft-foreground hover:text-foreground"
      >
        <Chevron open={open} />
        {t("config.skills.legend")}
      </button>
      {open && (
        <div className="rise mt-1.5 flex flex-col gap-0.5 rounded-md bg-muted px-3 py-2">
          {legend.map((l) => (
            <div key={l.state} className="grid grid-cols-[84px_minmax(0,1fr)] items-baseline gap-3 text-fine text-muted-foreground">
              <StateMark state={l.state} label={l.label} detail={l.detail} />
              <span>{l.detail}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/** The first thing wrong with a SKILL.md and how many other kinds there are; every file in the tooltip. */
function SkillProblems({ problems }: { problems: ConfigSkillProblem[] }) {
  const { t } = useT();
  if (problems.length === 0) return null;
  const details = [...new Set(problems.map((p) => p.detail))];
  const breaksSpec = problems.some((p) => p.code !== "long_body");
  const more = details.length > 1 ? ` · ${t("config.extra.andMore", { count: details.length - 1 })}` : "";
  return (
    <div
      className={`truncate text-meta ${breaksSpec ? "text-primary-ink" : "text-muted-foreground"}`}
      title={problems.map((p) => `${p.detail} (${p.file})`).join("\n")}
    >
      {details[0]}
      {more}
    </div>
  );
}

/* --- detail -------------------------------------------------------------------------- */

function SkillDetailPanel({ name, usage, onBack }: { name: string; usage: ConfigUsage | null; onBack: () => void }) {
  const { t } = useT();
  const [detail, setDetail] = useState<SkillDetail | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    setDetail(null);
    setError(null);
    getSkillDetail({ name })
      .then((d) => {
        if (alive) setDetail(d);
      })
      .catch((err: unknown) => {
        if (alive) setError(messageOf(err));
      });
    return () => {
      alive = false;
    };
  }, [name]);

  const count = usage?.skills.find((u) => u.name === name);
  return (
    <div>
      <div className="flex items-center gap-2 px-2.5 pt-2">
        <Button size="sm" onClick={onBack} title={t("config.detail.backTitle")}>
          {t("config.detail.back")}
        </Button>
        <span className="min-w-0 truncate text-title font-medium text-foreground">{name}</span>
      </div>
      {error && <p className="px-2.5 pt-3 text-meta text-destructive-ink">{error}</p>}
      {!detail && !error && <p className="px-2.5 pt-3 text-meta text-muted-foreground">{t("config.detail.reading")}</p>}
      {detail && (
        <>
          {detail.description && <p className="px-2.5 pt-2 text-ui text-soft-foreground">{detail.description}</p>}
          <p className="px-2.5 pt-1 text-meta text-muted-foreground">
            {t("config.detail.tokens", { folder: detail.folder, tokens: detail.tokens, index: detail.index_tokens })}
            {count ? ` · ${count.label}` : ""}
          </p>

          <SectionLabel>{t("config.detail.loadedBy")}</SectionLabel>
          {detail.loaded_by.length === 0 ? (
            <p className="px-2.5 text-meta text-muted-foreground">{t("config.detail.noneLoad")}</p>
          ) : (
            <ul className="flex flex-col gap-px">
              {detail.loaded_by.map((l) => (
                <li key={`${agentId(l.agent_id)}:${l.path}`} className="grid grid-cols-[110px_84px_minmax(0,1fr)] items-baseline gap-3 px-2.5 py-0.5">
                  <span className="truncate text-ui text-foreground">{l.agent}</span>
                  <StateMark state={l.state} label={l.label} detail={l.detail} />
                  <span className="truncate text-meta text-muted-foreground" title={l.path}>
                    {l.scope === "user" ? l.detail : `${l.scope} · ${l.path}`}
                  </span>
                </li>
              ))}
            </ul>
          )}

          {detail.problems.length > 0 && (
            <>
              <SectionLabel>{t("config.detail.problems")}</SectionLabel>
              <ul className="flex flex-col gap-px px-2.5">
                {detail.problems.map((p) => (
                  <li key={`${p.code}:${p.path}`} className="text-meta text-primary-ink" title={p.file}>
                    {p.detail}
                  </li>
                ))}
              </ul>
            </>
          )}

          {detail.front_matter.length > 0 && (
            <>
              <SectionLabel>{t("config.detail.frontMatter")}</SectionLabel>
              <dl className="grid grid-cols-[110px_minmax(0,1fr)] gap-x-3 gap-y-0.5 px-2.5 text-meta">
                {detail.front_matter.map((f) => (
                  <div key={f.key} className="contents">
                    <dt className="truncate font-mono text-muted-foreground">{f.key}</dt>
                    <dd className="break-words text-soft-foreground">{f.value}</dd>
                  </div>
                ))}
              </dl>
            </>
          )}

          <SectionLabel>{t("config.detail.files", { total: detail.total })}</SectionLabel>
          <ul className="flex flex-col gap-px px-2.5">
            {detail.files.map((f) => (
              <li key={f.path} className="flex items-baseline justify-between gap-3 text-meta">
                <span className="min-w-0 truncate font-mono text-soft-foreground" title={f.path}>
                  {f.path}
                </span>
                <span className="shrink-0 text-muted-foreground">{f.size}</span>
              </li>
            ))}
          </ul>

          <SectionLabel>SKILL.md</SectionLabel>
          <div className="flex flex-col gap-1.5 px-2.5 pb-3">
            <Markdown source={detail.markdown} />
            {detail.truncated && <p className="text-fine text-muted-foreground">{t("config.detail.truncated")}</p>}
          </div>
        </>
      )}
    </div>
  );
}

/* --- markdown, as text only ---------------------------------------------------------- */

/** `code`, **bold**, *italic*, and [text](url) as the text alone; every piece becomes a React text node. */
function inline(text: string, keyBase: string): ReactNode[] {
  const out: ReactNode[] = [];
  const pattern = /`([^`]+)`|\*\*([^*]+)\*\*|\*([^*\s][^*]*)\*|\[([^\]]+)\]\([^)\s]*\)/g;
  let last = 0;
  let n = 0;
  for (let m = pattern.exec(text); m; m = pattern.exec(text)) {
    if (m.index > last) out.push(text.slice(last, m.index));
    const key = `${keyBase}-${n++}`;
    if (m[1] !== undefined)
      out.push(
        <code key={key} className="rounded-sm bg-muted px-1 font-mono text-meta">
          {m[1]}
        </code>,
      );
    else if (m[2] !== undefined)
      out.push(
        <strong key={key} className="font-semibold text-foreground">
          {m[2]}
        </strong>,
      );
    else if (m[3] !== undefined) out.push(<em key={key}>{m[3]}</em>);
    else if (m[4] !== undefined) out.push(m[4]);
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

type Block =
  | { kind: "heading"; level: number; text: string }
  | { kind: "code"; text: string }
  | { kind: "list"; ordered: boolean; items: string[] }
  | { kind: "quote"; text: string }
  | { kind: "rule" }
  | { kind: "para"; text: string };

function parseBlocks(source: string): Block[] {
  const lines = source.replace(/\r\n?/g, "\n").split("\n");
  const blocks: Block[] = [];
  let i = 0;
  const startsBlock = (l: string) => /^(#{1,6}\s|```|>\s?|\s*[-*+]\s|\s*\d+[.)]\s|(-{3,}|\*{3,}|_{3,})\s*$)/.test(l);
  while (i < lines.length) {
    const line = lines[i] ?? "";
    if (line.trim() === "") {
      i++;
      continue;
    }
    if (line.startsWith("```")) {
      const body: string[] = [];
      i++;
      while (i < lines.length && !(lines[i] ?? "").startsWith("```")) body.push(lines[i++] ?? "");
      i++;
      blocks.push({ kind: "code", text: body.join("\n") });
      continue;
    }
    const heading = /^(#{1,6})\s+(.*)$/.exec(line);
    if (heading) {
      blocks.push({ kind: "heading", level: (heading[1] ?? "#").length, text: heading[2] ?? "" });
      i++;
      continue;
    }
    if (/^(-{3,}|\*{3,}|_{3,})\s*$/.test(line)) {
      blocks.push({ kind: "rule" });
      i++;
      continue;
    }
    if (/^>\s?/.test(line)) {
      const body: string[] = [];
      while (i < lines.length && /^>\s?/.test(lines[i] ?? "")) body.push((lines[i++] ?? "").replace(/^>\s?/, ""));
      blocks.push({ kind: "quote", text: body.join(" ") });
      continue;
    }
    const bullet = /^\s*[-*+]\s+/;
    const numbered = /^\s*\d+[.)]\s+/;
    if (bullet.test(line) || numbered.test(line)) {
      const ordered = numbered.test(line);
      const marker = ordered ? numbered : bullet;
      const items: string[] = [];
      while (i < lines.length && marker.test(lines[i] ?? "")) items.push((lines[i++] ?? "").replace(marker, ""));
      blocks.push({ kind: "list", ordered, items });
      continue;
    }
    const para: string[] = [];
    while (i < lines.length && (lines[i] ?? "").trim() !== "" && (para.length === 0 || !startsBlock(lines[i] ?? ""))) {
      para.push((lines[i++] ?? "").trim());
    }
    blocks.push({ kind: "para", text: para.join(" ") });
  }
  return blocks;
}

/** A small Markdown reader: React builds every element, so nothing in the file can inject markup or load anything. */
function Markdown({ source }: { source: string }) {
  const { t } = useT();
  const blocks = parseBlocks(source);
  if (blocks.length === 0) return <p className="text-meta text-muted-foreground">{t("config.detail.noText")}</p>;
  return (
    <>
      {blocks.map((b, i) => {
        const key = `b${i}`;
        switch (b.kind) {
          case "heading":
            return (
              <h4 key={key} className={`pt-1 text-ui font-semibold text-foreground ${b.level <= 2 ? "text-title" : ""}`}>
                {inline(b.text, key)}
              </h4>
            );
          case "code":
            return (
              <pre key={key} className="overflow-x-auto whitespace-pre rounded-md bg-muted p-2 font-mono text-meta text-soft-foreground">
                {b.text}
              </pre>
            );
          case "list": {
            const items = b.items.map((item, j) => <li key={`${key}-${j}`}>{inline(item, `${key}-${j}`)}</li>);
            return b.ordered ? (
              <ol key={key} className="list-decimal pl-5 text-meta text-soft-foreground">
                {items}
              </ol>
            ) : (
              <ul key={key} className="list-disc pl-5 text-meta text-soft-foreground">
                {items}
              </ul>
            );
          }
          case "quote":
            return (
              <blockquote key={key} className="rounded-md bg-muted px-2.5 py-1.5 text-meta text-muted-foreground italic">
                {inline(b.text, key)}
              </blockquote>
            );
          case "rule":
            return <hr key={key} className="border-accent" />;
          default:
            return (
              <p key={key} className="text-meta text-soft-foreground">
                {inline(b.text, key)}
              </p>
            );
        }
      })}
    </>
  );
}
