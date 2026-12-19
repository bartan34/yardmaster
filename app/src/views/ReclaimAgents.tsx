import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { EmptyState } from "../components/EmptyState";
import { AgentTile, Icon } from "../components/icons";
import { Button, IconButton, SectionLabel, Segmented, SkeletonRows } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import { useT } from "../i18n";
import {
  agentDataMap,
  emptyArchive,
  getArchive,
  onReclaimChanged,
  previewPrune,
  restoreArchive,
  runPrune,
  vendorArchives,
} from "../lib/ipc";
import {
  agentId,
  type AgentDataBar,
  type AgentDataCategory,
  type AgentDataMapPayload,
  type ArchivePayload,
  type BatchRow,
  type PrunePreview,
  type PruneRequest,
  type ReclaimResult,
  type SessionRow,
  type VendorArchiveGroup,
} from "../types";
import { ViewHeader } from "./ViewHeader";

/**
 * Disk used by agent session files, by agent and by project, plus the one way to free
 * it: a dry run (`previewPrune`) over sessions, leftover caches, or agent worktrees, then
 * moving exactly that plan to the Trash (`runPrune`). Only the Archive section
 * deletes for good. Every check (live sessions, recent writes, processes inside a
 * worktree, uncommitted work, which paths may move) happens in Rust, in
 * `yardmaster_agents::prune`.
 *
 * The filter bar (what, age, agent) and the picked agent or project drive one dry run that
 * is repeated whenever they change, so the totals in the footer always describe exactly
 * what "Reclaim" would move. The By agent and Largest projects bars are drawn from the
 * same filter.
 */
export function ReclaimAgents({ sessions }: { sessions: SessionsState }) {
  const { t } = useT();
  const { data, loading, error, refresh } = sessions;
  const storage = data?.storage;
  const [archive, setArchive] = useState<ArchivePayload | null>(null);
  const [archiveError, setArchiveError] = useState<string | null>(null);
  const [vendor, setVendor] = useState<VendorArchiveGroup[]>([]);

  const archiveSeq = useRef(0);
  const loadArchive = useCallback(() => {
    const mine = ++archiveSeq.current;
    getArchive()
      .then((a) => {
        if (archiveSeq.current !== mine) return;
        setArchive(a);
        setArchiveError(null);
      })
      .catch((err: unknown) => {
        if (archiveSeq.current === mine) setArchiveError(String(err));
      });
    // The backend may not offer this yet; an error is the same as "no groups".
    vendorArchives()
      .then((v) => {
        if (archiveSeq.current === mine) setVendor(v.groups);
      })
      .catch(() => {
        if (archiveSeq.current === mine) setVendor([]);
      });
  }, []);
  useEffect(loadArchive, [loadArchive]);

  const changed = () => {
    refresh();
    loadArchive();
  };
  // "Scan again" also measures the agents' folders again; after a clean-up the map
  // hears `reclaim://changed` itself.
  const [mapKey, setMapKey] = useState(0);
  const scanAgain = () => {
    changed();
    setMapKey((k) => k + 1);
  };
  const hasRows = (data?.rows.length ?? 0) > 0;

  return (
    <div className="flex h-full flex-col">
      <ViewHeader
        title={t("reclaim.agents.title")}
        subtitle={
          storage
            ? t("reclaim.agents.subtitle", { size: storage.total, count: storage.sessions })
            : t("reclaim.agents.subtitleEmpty")
        }
      >
        <IconButton label={t("reclaim.agents.scanAgain")} onClick={scanAgain}>
          <span className={loading ? "shimmer" : ""}>
            <Icon.Refresh />
          </span>
        </IconButton>
      </ViewHeader>

      {error && (
        <div className="px-4">
          <Notice>{error}</Notice>
        </div>
      )}
      {!data ? (
        <main className="flex-1 overflow-y-auto px-4 pb-4">
          <SkeletonRows count={5} />
        </main>
      ) : !hasRows ? (
        <main className="scroll flex-1 overflow-y-auto px-4 pb-4">
          <EmptyState
            title={t("reclaim.agents.noneTitle")}
            hint={t("reclaim.agents.noneHint")}
          />
          {archiveError && <Notice>{archiveError}</Notice>}
          {archive && <Archive archive={archive} vendor={vendor} onChanged={changed} />}
          <Footnotes durationMs={data.duration_ms} notes={[...data.notes, ...(archive?.notes ?? [])]} />
        </main>
      ) : (
        <CleanUp
          rows={data.rows}
          dataKey={`${data.rows.length}:${data.storage.total_bytes}`}
          onChanged={changed}
          above={<AgentDataMap reloadKey={mapKey} />}
          below={
            <>
              {archiveError && <Notice>{archiveError}</Notice>}
              {archive && <Archive archive={archive} vendor={vendor} onChanged={changed} />}
              <Footnotes durationMs={data.duration_ms} notes={[...data.notes, ...(archive?.notes ?? [])]} />
            </>
          }
        />
      )}
    </div>
  );
}

function Notice({ children }: { children: React.ReactNode }) {
  return <p className="mx-1 mb-2 rounded-sm bg-destructive/10 px-2.5 py-1.5 text-meta text-destructive-ink">{children}</p>;
}

function Readout({ children }: { children: React.ReactNode }) {
  return <span className="tnum font-mono text-fine text-muted-foreground">{children}</span>;
}

/* --- what each agent keeps on disk ---------------------------------------------------- */

/**
 * Fills of the bar and its legend, one accent: Sessions and Checkpoints in the accent,
 * the rest in greys; Kept is hatched so it reads as locked without a colour.
 */
const CATEGORY_FILL: Record<AgentDataCategory["key"], string> = {
  sessions: "bg-primary",
  checkpoints: "bg-primary/50",
  logs: "bg-muted-foreground/55",
  caches: "bg-muted-foreground/35",
  other: "bg-muted-foreground/20",
  kept: "bg-accent",
};

const KEPT_HATCH = {
  backgroundImage: "repeating-linear-gradient(135deg, currentColor 0 1.5px, transparent 1.5px 4px)",
} as const;

function Swatch({ category }: { category: AgentDataCategory["key"] }) {
  return (
    <span
      aria-hidden
      className={`size-1.5 shrink-0 rounded-[1px] ${CATEGORY_FILL[category]} ${category === "kept" ? "text-muted-foreground" : ""}`}
      style={category === "kept" ? KEPT_HATCH : undefined}
    />
  );
}

function LockMark() {
  const { t } = useT();
  return (
    <svg
      width="10"
      height="10"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      role="img"
      aria-label={t("reclaim.agents.locked")}
    >
      <rect x="3" y="7" width="10" height="7" rx="1.5" />
      <path d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2" />
    </svg>
  );
}

/**
 * Per agent, one segmented bar of what its folder holds (Sessions, Checkpoints, Logs,
 * Caches, Other, and the locked Kept) with a legend row per category. Read-only: the
 * numbers and the "can go" sentences come from Rust (`agent_data_map`); the clean-up
 * controls below are the only way anything moves. The backend keeps the result; it is
 * measured again after `reclaim://changed` or when `reloadKey` changes.
 */
function AgentDataMap({ reloadKey }: { reloadKey: number }) {
  const { t } = useT();
  const [map, setMap] = useState<AgentDataMapPayload | null>(null);
  const [failed, setFailed] = useState(false);
  const seq = useRef(0);

  const load = useCallback((rescan: boolean) => {
    const mine = ++seq.current;
    agentDataMap(rescan)
      .then((m) => {
        if (seq.current !== mine) return;
        setMap(m);
        setFailed(false);
      })
      .catch(() => {
        if (seq.current === mine) setFailed(true);
      });
  }, []);

  useEffect(() => {
    load(reloadKey > 0);
  }, [load, reloadKey]);

  useEffect(() => {
    let gone = false;
    let off: (() => void) | undefined;
    void onReclaimChanged(() => load(true))
      .then((un) => {
        if (gone) un();
        else off = un;
      })
      .catch(() => undefined);
    return () => {
      gone = true;
      off?.();
    };
  }, [load]);

  if (failed && !map) return null;
  return (
    <section>
      <SectionLabel trailing={<Readout>{t("reclaim.agents.readOnly")}</Readout>}>{t("reclaim.agents.keeps")}</SectionLabel>
      {!map ? (
        <div className="px-2.5 pb-1" aria-hidden>
          <span className="shimmer block h-2.5 w-full rounded-full bg-accent" />
        </div>
      ) : map.vendors.length === 0 ? (
        <Quiet>{t("reclaim.agents.noFolders")}</Quiet>
      ) : (
        <ul className="flex flex-col gap-3 px-2.5 pb-1">
          {map.vendors.map((v) => (
            <VendorBar key={v.agent} vendor={v} />
          ))}
        </ul>
      )}
    </section>
  );
}

function VendorBar({ vendor }: { vendor: AgentDataBar }) {
  return (
    <li>
      <div className="flex items-center gap-2">
        <AgentTile agent={vendor.agent} label={vendor.label} />
        <span className="min-w-0 truncate text-title font-medium text-foreground">{vendor.label}</span>
        <span className="min-w-0 truncate font-mono text-fine text-muted-foreground" title={vendor.dir}>
          {vendor.dir}
        </span>
        <span className="flex-1" />
        <span className="tnum font-mono text-meta text-soft-foreground">{vendor.size}</span>
      </div>
      <div
        className="mt-1.5 flex h-2.5 gap-px overflow-hidden rounded-full bg-muted"
        role="img"
        aria-label={`${vendor.label}: ${vendor.categories.map((c) => `${c.label} ${c.size}`).join(", ")}`}
      >
        {vendor.categories.map((c) =>
          c.bytes > 0 ? (
            <span
              key={c.key}
              className={`h-full ${CATEGORY_FILL[c.key]} ${c.kept ? "text-muted-foreground" : ""}`}
              style={{
                width: `${(c.bytes / Math.max(1, vendor.bytes)) * 100}%`,
                minWidth: 2,
                ...(c.kept ? KEPT_HATCH : {}),
              }}
            />
          ) : null,
        )}
      </div>
      <ul className="flex flex-col pt-1.5">
        {vendor.categories.map((c) => (
          <li key={c.key} className="flex items-center gap-1.5 py-px text-fine text-muted-foreground" title={c.detail ?? undefined}>
            <Swatch category={c.key} />
            <span className={`w-28 shrink-0 ${c.kept ? "" : "text-soft-foreground"}`}>{c.label}</span>
            <span className="tnum w-16 shrink-0 text-right font-mono text-soft-foreground">{c.size}</span>
            {c.kept && <LockMark />}
            {c.detail && <span className="min-w-0 truncate">{c.detail}</span>}
          </li>
        ))}
      </ul>
    </li>
  );
}

/* --- clean up ------------------------------------------------------------------------ */

type What = NonNullable<PruneRequest["what"]>;
type Age = "7" | "30" | "90" | "180" | "365";
type CleanAgent = NonNullable<PruneRequest["agent"]>;
type AgentChoice = "all" | CleanAgent;

/** The agents Yardmaster can clean up, in the order the filter lists them. */
const CLEANABLE: CleanAgent[] = ["claude-code", "codex", "gemini-cli", "cursor", "pi", "qwen-code"];

function cleanable(agent: SessionRow["session"]["agent"]): CleanAgent | null {
  return typeof agent === "string" && (CLEANABLE as string[]).includes(agent) ? (agent as CleanAgent) : null;
}

/** Same format as `size_label` in `sessions.rs`. */
function sizeLabel(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${bytes} B` : `${value.toFixed(1)} ${units[unit]}`;
}

interface Group {
  key: string;
  label: string;
  detail: string | null;
  bytes: number;
  sessions: number;
  /** The agent id for an agent row; `null` when it cannot be cleaned up. */
  agent: CleanAgent | null;
  /** The serde id of the agent, for the tile. */
  tile: string;
  ids: string[];
}

function groupRows(rows: SessionRow[], keyOf: (r: SessionRow) => string, labelOf: (r: SessionRow) => string, detailOf: (r: SessionRow) => string | null): Group[] {
  const groups = new Map<string, Group>();
  for (const r of rows) {
    const key = keyOf(r);
    const g = groups.get(key) ?? {
      key,
      label: labelOf(r),
      detail: detailOf(r),
      bytes: 0,
      sessions: 0,
      agent: cleanable(r.session.agent),
      tile: agentId(r.session.agent),
      ids: [],
    };
    g.bytes += r.session.bytes;
    g.sessions += 1;
    g.ids.push(r.session.id);
    groups.set(key, g);
  }
  return [...groups.values()].sort((a, b) => b.bytes - a.bytes);
}

type CleanFlow =
  | { phase: "idle" }
  | { phase: "confirming" }
  | { phase: "moving" }
  | { phase: "done"; result: ReclaimResult }
  | { phase: "failed"; message: string };

type DryRun = { state: "loading" } | { state: "ready"; preview: PrunePreview } | { state: "failed"; message: string };

const PROJECTS_SHOWN = 8;

function CleanUp({
  rows,
  dataKey,
  onChanged,
  above,
  below,
}: {
  rows: SessionRow[];
  /** Changes whenever the scan changed what is on disk. */
  dataKey: string;
  onChanged: () => void;
  /** Shown at the top of the page, before the clean-up controls. */
  above: React.ReactNode;
  below: React.ReactNode;
}) {
  const { t, lang } = useT();
  const whats: { value: What; label: string; title: string }[] = [
    { value: "sessions", label: t("reclaim.agents.whatSessions"), title: t("reclaim.agents.whatSessionsTitle") },
    { value: "caches", label: t("reclaim.agents.whatLeftovers"), title: t("reclaim.agents.whatLeftoversTitle") },
    { value: "worktrees", label: t("reclaim.agents.whatWorktrees"), title: t("reclaim.agents.whatWorktreesTitle") },
    { value: "all", label: t("reclaim.agents.whatAll"), title: t("reclaim.agents.whatAllTitle") },
  ];
  const ages: { value: Age; label: string; title: string }[] = [
    { value: "7", label: t("reclaim.agents.age7"), title: t("reclaim.agents.age7Title") },
    { value: "30", label: t("reclaim.agents.age30"), title: t("reclaim.agents.age30Title") },
    { value: "90", label: t("reclaim.agents.age90"), title: t("reclaim.agents.age90Title") },
    { value: "180", label: t("reclaim.agents.age180"), title: t("reclaim.agents.age180Title") },
    { value: "365", label: t("reclaim.agents.age365"), title: t("reclaim.agents.age365Title") },
  ];
  const [what, setWhat] = useState<What>("sessions");
  const [age, setAge] = useState<Age>("30");
  const [agentPick, setAgentPick] = useState<AgentChoice>("all");
  const [project, setProject] = useState<string | null>(null);
  const [flow, setFlow] = useState<CleanFlow>({ phase: "idle" });

  // Only agents that are in the data and can be cleaned up are offered.
  const agentOptions = useMemo(() => {
    const seen = new Map<CleanAgent, string>();
    for (const r of rows) {
      const a = cleanable(r.session.agent);
      if (a && !seen.has(a)) seen.set(a, r.display.agent);
    }
    return [
      { value: "all" as AgentChoice, label: t("reclaim.agents.allAgents") },
      ...CLEANABLE.filter((a) => seen.has(a)).map((a) => ({ value: a as AgentChoice, label: seen.get(a) ?? a })),
    ];
  }, [rows, lang]);
  const agent: AgentChoice = agentOptions.some((o) => o.value === agentPick) ? agentPick : "all";
  const agentLabel = agentOptions.find((o) => o.value === agent)?.label ?? "";

  const includesSessions = what === "sessions" || what === "all";

  // The bars below the filter, drawn from the same criteria as the dry run.
  const { byAgent, byProject } = useMemo(() => {
    const cutoff = Date.now() - Number(age) * 86_400_000;
    const old = rows.filter((r) => r.session.modified_ms !== null && r.session.modified_ms < cutoff);
    const byAgent = groupRows(old, (r) => agentId(r.session.agent), (r) => r.display.agent, () => null);
    const scoped = old.filter((r) => {
      const a = cleanable(r.session.agent);
      return a !== null && (agent === "all" || a === agent);
    });
    const byProject = groupRows(scoped, (r) => r.session.cwd ?? "", (r) => r.display.project, (r) => r.display.folder);
    return { byAgent, byProject };
  }, [rows, age, agent]);

  // A project that dropped out of the filter is no longer picked.
  const pickedProject = project === null ? null : (byProject.find((g) => g.key === project) ?? null);

  const request = useMemo<PruneRequest>(() => {
    const base: PruneRequest = { older_than_days: Number(age), what, ...(agent === "all" ? {} : { agent }) };
    return pickedProject ? { ...base, what: "sessions", ids: pickedProject.ids } : base;
  }, [age, what, agent, pickedProject]);

  const dry = useDryRun(request, dataKey);
  // Changing the criteria makes a shown plan stale; drop the confirmation rather than run it.
  const requestKey = JSON.stringify(request);
  useEffect(() => {
    setFlow((f) => (f.phase === "confirming" || f.phase === "failed" ? { phase: "idle" } : f));
  }, [requestKey, dataKey]);

  const reset = () => setFlow({ phase: "idle" });
  const move = (preview: PrunePreview) => {
    setFlow({ phase: "moving" });
    runPrune(preview.plan_id)
      .then((result) => {
        setFlow({ phase: "done", result });
        onChanged();
      })
      .catch((err: unknown) => setFlow({ phase: "failed", message: String(err) }));
  };

  const pickAgent = (a: AgentChoice) => {
    setAgentPick(a);
    setProject(null);
  };
  const scopeLabel = pickedProject ? pickedProject.label : agent === "all" ? null : agentLabel;
  const preview = dry.state === "ready" ? dry.preview : null;
  const busy = flow.phase === "moving";

  return (
    <>
      <main className="scroll flex-1 overflow-y-auto px-4 pb-4">
        {above}
        <SectionLabel>{t("reclaim.agents.cleanUp")}</SectionLabel>
        <div className="grid grid-cols-[88px_minmax(0,1fr)] items-center gap-x-3 gap-y-1.5 px-2.5 pb-1">
          <span className="text-meta text-muted-foreground">{t("reclaim.agents.cleanUp")}</span>
          <div>
            <Segmented label={t("reclaim.agents.what")} value={what} options={whats} onChange={(v) => setWhat(v)} />
          </div>
          <span className="text-meta text-muted-foreground">{t("reclaim.agents.notUsedFor")}</span>
          <div>
            <Segmented label={t("reclaim.agents.notUsedFor")} value={age} options={ages} onChange={(v) => setAge(v)} />
          </div>
          <span className="text-meta text-muted-foreground">{t("reclaim.agents.agent")}</span>
          <div>
            <Segmented label={t("reclaim.agents.agent")} value={agent} options={agentOptions} onChange={pickAgent} />
          </div>
        </div>

        {includesSessions ? (
          <>
            <SectionLabel trailing={<Readout>{Number(age) >= 365 ? t("reclaim.agents.olderYear") : t("reclaim.agents.olderDays", { count: Number(age) })}</Readout>}>{t("reclaim.agents.byAgent")}</SectionLabel>
            {byAgent.length === 0 ? (
              <Quiet>{t("reclaim.agents.noOld")}</Quiet>
            ) : (
              <GroupList
                groups={byAgent}
                selected={agent === "all" ? null : agent}
                isSelected={(g) => g.agent !== null && g.agent === agent}
                onPick={(g) => pickAgent(g.agent === agent ? "all" : (g.agent ?? "all"))}
                locked={t("reclaim.agents.lockedAgent")}
                withTile
              />
            )}
            <SectionLabel>{t("reclaim.agents.largest")}</SectionLabel>
            {byProject.length === 0 ? (
              <Quiet>{t("reclaim.agents.noProjects")}</Quiet>
            ) : (
              <GroupList
                groups={byProject.slice(0, PROJECTS_SHOWN)}
                selected={pickedProject?.key ?? null}
                isSelected={(g) => g.key === pickedProject?.key}
                onPick={(g) => setProject(g.key === pickedProject?.key ? null : g.key)}
                more={byProject.length - PROJECTS_SHOWN}
              />
            )}
            {what === "all" && (
              <Quiet>{t("reclaim.agents.footerCounted")}</Quiet>
            )}
          </>
        ) : (
          <>
            <SectionLabel trailing={preview ? <Readout>{preview.size}</Readout> : undefined}>
              {what === "caches" ? t("reclaim.agents.leftoversMove") : t("reclaim.agents.worktreesMove")}
            </SectionLabel>
            {dry.state === "loading" && !preview ? (
              <SkeletonRows count={3} />
            ) : preview && preview.count > 0 ? (
              <ItemList preview={preview} />
            ) : (
              <Quiet>{t("reclaim.agents.nothingMatches")}</Quiet>
            )}
          </>
        )}

        {below}
      </main>

      <footer className="shrink-0 border-t border-border bg-background px-4 py-2">
        {flow.phase === "confirming" && preview && (
          <Confirmation
            preview={preview}
            showItems={includesSessions}
            moving={false}
            onCancel={reset}
            onMove={() => move(preview)}
          />
        )}
        {flow.phase === "moving" && <p className="px-0.5 pb-1.5 text-meta text-soft-foreground">{t("reclaim.clean.moving")}</p>}
        {flow.phase === "done" && <ResultLine result={flow.result} onDismiss={reset} />}
        {flow.phase === "failed" && (
          <div className="rise mb-1.5 flex items-center gap-1.5 rounded-sm bg-muted px-2 py-1.5 text-meta">
            <span className="mr-auto text-destructive-ink">{flow.message}</span>
            <Button onClick={reset}>{t("reclaim.agents.ok")}</Button>
          </div>
        )}
        <div className="flex items-center gap-3">
          <div className="min-w-0 flex-1">
            <p className="tnum truncate text-ui text-foreground" title={preview?.summary}>
              {dry.state === "loading" ? (
                <span className="text-muted-foreground">{t("reclaim.agents.checking")}</span>
              ) : dry.state === "failed" ? (
                <span className="text-destructive-ink">{dry.message}</span>
              ) : (
                (preview?.summary ?? "")
              )}
            </p>
            {preview?.refused && (
              <p className="truncate text-fine text-muted-foreground" title={preview.refused}>
                {preview.refused}
              </p>
            )}
          </div>
          <Button
            variant="soft"
            icon={<Icon.Disk />}
            onClick={() => setFlow({ phase: "confirming" })}
            disabled={busy || flow.phase === "confirming" || !preview || preview.count === 0}
            title={t("reclaim.agents.reclaimTitle")}
          >
            {scopeLabel === null ? t("reclaim.agents.reclaimAll") : t("reclaim.agents.reclaimScope", { scope: scopeLabel })}
          </Button>
        </div>
      </footer>
    </>
  );
}

/**
 * The dry run for `request`, repeated when it (or the scan) changes. Runs one at a time and
 * in order, so the plan the backend keeps is always the newest one the view asked for.
 */
function useDryRun(request: PruneRequest, dataKey: string): DryRun {
  const [dry, setDry] = useState<DryRun>({ state: "loading" });
  const chain = useRef<Promise<void>>(Promise.resolve());
  const requestKey = JSON.stringify(request);
  useEffect(() => {
    let cancelled = false;
    setDry((d) => (d.state === "loading" ? d : { state: "loading" }));
    const timer = setTimeout(() => {
      chain.current = chain.current.then(async () => {
        if (cancelled) return;
        try {
          const preview = await previewPrune(request);
          if (!cancelled) setDry({ state: "ready", preview });
        } catch (err: unknown) {
          if (!cancelled) setDry({ state: "failed", message: String(err) });
        }
      });
    }, 250);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
    // `request` is captured by value through `requestKey`.
  }, [requestKey, dataKey]);
  return dry;
}

function Quiet({ children }: { children: React.ReactNode }) {
  return <p className="px-2.5 py-1.5 text-meta text-muted-foreground [text-wrap:pretty]">{children}</p>;
}

function GroupList({
  groups,
  isSelected,
  onPick,
  locked,
  withTile = false,
  more = 0,
}: {
  groups: Group[];
  selected: string | null;
  isSelected: (g: Group) => boolean;
  onPick: (g: Group) => void;
  /** Tooltip for rows that cannot be picked (an agent Yardmaster cannot clean up). */
  locked?: string;
  withTile?: boolean;
  more?: number;
}) {
  const { t } = useT();
  const max = Math.max(1, ...groups.map((g) => g.bytes));
  return (
    <ul className="flex flex-col gap-px">
      {groups.map((g) => {
        const disabled = withTile && g.agent === null;
        const on = isSelected(g);
        return (
          <li key={g.key}>
            <button
              type="button"
              disabled={disabled}
              aria-pressed={on}
              title={disabled ? locked : on ? t("reclaim.agents.clickClear") : t("reclaim.agents.onlyThis")}
              onClick={() => onPick(g)}
              className={`grid w-full grid-cols-[minmax(0,1fr)_120px_76px_64px] items-center gap-3 rounded-md px-2.5 py-1.5 text-left transition-colors duration-150 ${
                on ? "bg-primary/12" : disabled ? "opacity-60" : "hover:bg-muted"
              }`}
            >
              <div className="flex min-w-0 items-center gap-2">
                {withTile && <AgentTile agent={g.tile} label={g.label} muted={disabled} />}
                <div className="min-w-0">
                  <div className="truncate text-title font-medium text-foreground" title={g.label}>
                    {g.label}
                  </div>
                  {g.detail && (
                    <div className="truncate text-meta text-muted-foreground" title={g.detail}>
                      {g.detail}
                    </div>
                  )}
                </div>
              </div>
              <div className="h-1.5 overflow-hidden rounded-full bg-accent">
                <div className="h-full rounded-full bg-primary/70" style={{ width: `${Math.max((g.bytes / max) * 100, 1)}%` }} />
              </div>
              <span className="tnum text-right font-mono text-meta text-soft-foreground">{sizeLabel(g.bytes)}</span>
              <span className="tnum text-right text-meta text-muted-foreground">
                {t("reclaim.agents.sessions", { count: g.sessions })}
              </span>
            </button>
          </li>
        );
      })}
      {more > 0 && <li className="px-2.5 py-1 text-fine text-muted-foreground">{t("reclaim.clean.andMore", { count: more })}</li>}
    </ul>
  );
}

function ItemList({ preview }: { preview: PrunePreview }) {
  const { t } = useT();
  return (
    <ul className="scroll flex max-h-56 flex-col gap-px overflow-y-auto">
      {preview.items.map((item) => (
        <li key={item.key} className="grid grid-cols-[minmax(0,1fr)_auto_64px] items-center gap-3 rounded-md px-1.5 py-1">
          <div className="min-w-0">
            <div className={`truncate text-ui ${item.title ? "text-foreground" : "text-muted-foreground"}`} title={item.title}>
              {item.title}
            </div>
            <div className="truncate text-fine text-muted-foreground" title={item.detail}>
              {item.detail}
            </div>
          </div>
          <span className="tnum text-right text-fine text-muted-foreground">{item.active ?? ""}</span>
          <span className="tnum text-right font-mono text-fine text-soft-foreground">{item.size}</span>
        </li>
      ))}
      {preview.more > 0 && <li className="px-1.5 py-1 text-fine text-muted-foreground">{t("reclaim.clean.andMore", { count: preview.more })}</li>}
    </ul>
  );
}

/** The second step: what will move (and what stays), then the one button that moves it. */
function Confirmation({
  preview,
  showItems,
  moving,
  onCancel,
  onMove,
}: {
  preview: PrunePreview;
  showItems: boolean;
  moving: boolean;
  onCancel: () => void;
  onMove: () => void;
}) {
  const { t } = useT();
  return (
    <div className="rise mb-1.5 rounded-sm bg-muted px-2 py-2 text-meta">
      {showItems && <ItemList preview={preview} />}
      <div className={`flex items-center justify-end gap-1.5 ${showItems ? "mt-2" : ""}`}>
        <span className="mr-auto truncate px-0.5 text-fine text-muted-foreground" title={preview.trash_dir || undefined}>
          {t("reclaim.agents.trashNote")}
        </span>
        {moving ? (
          <span className="text-soft-foreground">{t("reclaim.clean.moving")}</span>
        ) : (
          <>
            <Button onClick={onCancel}>{t("reclaim.clean.cancel")}</Button>
            <Button variant="soft" icon={<Icon.Disk />} onClick={onMove} autoFocus>
              {t("reclaim.clean.move", { size: preview.size })}
            </Button>
          </>
        )}
      </div>
    </div>
  );
}

function ResultLine({ result, onDismiss }: { result: ReclaimResult; onDismiss: () => void }) {
  const { t } = useT();
  return (
    <div className="rise mx-1 mb-1.5 flex items-center gap-1.5 rounded-sm bg-muted px-2 py-1.5 text-meta">
      {result.result === "done" ? (
        <span className="mr-auto inline-flex items-center gap-1 text-success-ink [text-wrap:pretty]">
          <Icon.Check />
          {result.message}
        </span>
      ) : (
        <span className={`mr-auto [text-wrap:pretty] ${result.result === "partial" ? "text-primary-ink" : "text-soft-foreground"}`}>
          {result.message}
        </span>
      )}
      <Button onClick={onDismiss}>{t("reclaim.agents.ok")}</Button>
    </div>
  );
}

/* --- archive ------------------------------------------------------------------------- */

/** What is pending on the archive: one row's restore or delete, or emptying all of it. */
type ArchiveFlow =
  | { phase: "idle" }
  | { phase: "confirm"; target: string | null }
  | { phase: "working"; target: string | null; verb: string }
  | { phase: "done"; result: ReclaimResult }
  | { phase: "failed"; message: string };

function Archive({
  archive,
  vendor,
  onChanged,
}: {
  archive: ArchivePayload;
  vendor: VendorArchiveGroup[];
  onChanged: () => void;
}) {
  const { t } = useT();
  const [flow, setFlow] = useState<ArchiveFlow>({ phase: "idle" });
  const reset = () => setFlow({ phase: "idle" });
  const run = (target: string | null, verb: string, action: () => Promise<ReclaimResult>) => {
    setFlow({ phase: "working", target, verb });
    action()
      .then((result) => {
        setFlow({ phase: "done", result });
        onChanged();
      })
      .catch((err: unknown) => setFlow({ phase: "failed", message: String(err) }));
  };
  const restore = (row: BatchRow) => run(row.id, t("reclaim.agents.restoring"), () => restoreArchive(row.id));
  const purge = (target: string | null) => run(target, t("reclaim.agents.deleting"), () => emptyArchive(target === null ? null : [target]));

  const count = archive.batches.length;
  const confirmAll = flow.phase === "confirm" && flow.target === null;

  return (
    <section>
      <SectionLabel
        trailing={
          count > 0 ? (
            <span className="inline-flex items-center gap-2">
              <Readout>{archive.total}</Readout>
              {flow.phase !== "confirm" && flow.phase !== "working" && (
                <Button variant="destructive" size="sm" onClick={() => setFlow({ phase: "confirm", target: null })}>
                  {t("reclaim.agents.emptyArchive")}
                </Button>
              )}
            </span>
          ) : undefined
        }
      >
        {t("reclaim.agents.archive")}
      </SectionLabel>

      {count === 0 ? (
        <p className="px-2.5 py-1.5 text-meta text-muted-foreground [text-wrap:pretty]">
          {vendor.length > 0 ? t("reclaim.agents.archiveEmptyVendor") : t("reclaim.agents.archiveEmpty")}
        </p>
      ) : (
        <ul className="flex flex-col gap-px">
          {archive.batches.map((b) => {
            const confirming = flow.phase === "confirm" && flow.target === b.id;
            const working = flow.phase === "working" && flow.target === b.id;
            return (
              <li key={b.id} className="rounded-md px-2.5 py-1.5 hover:bg-muted">
                <div className="grid grid-cols-[minmax(0,1fr)_76px_auto] items-center gap-3">
                  <div className="min-w-0">
                    <div className="truncate text-title font-medium text-foreground">{b.title}</div>
                    <div className="truncate text-meta text-muted-foreground" title={b.detail}>
                      {b.detail}
                    </div>
                  </div>
                  <span className="tnum text-right font-mono text-meta text-soft-foreground">{b.size}</span>
                  <span className="flex items-center gap-0.5">
                    {working ? (
                      <span className="text-meta text-soft-foreground">{flow.verb}</span>
                    ) : (
                      <>
                        <Button size="sm" onClick={() => restore(b)} disabled={flow.phase === "working" || confirming}>
                          {t("reclaim.agents.restore")}
                        </Button>
                        <Button
                          variant="destructive"
                          size="sm"
                          onClick={() => setFlow({ phase: "confirm", target: b.id })}
                          disabled={flow.phase === "working" || confirming}
                        >
                          {t("reclaim.agents.delete")}
                        </Button>
                      </>
                    )}
                  </span>
                </div>
                {confirming && (
                  <Confirm
                    message={t("reclaim.agents.confirmBatch", { title: b.title, size: b.size })}
                    action={t("reclaim.agents.delete")}
                    onCancel={reset}
                    onConfirm={() => purge(b.id)}
                  />
                )}
              </li>
            );
          })}
        </ul>
      )}

      {confirmAll && (
        <Confirm
          message={t("reclaim.agents.confirmAll", { size: archive.total })}
          action={t("reclaim.target.delete", { size: archive.total })}
          onCancel={reset}
          onConfirm={() => purge(null)}
        />
      )}
      {flow.phase === "working" && flow.target === null && (
        <p className="mx-1 mt-1 rounded-sm bg-muted px-2 py-1.5 text-meta text-soft-foreground">{flow.verb}</p>
      )}
      {flow.phase === "done" && <ResultLine result={flow.result} onDismiss={reset} />}
      {flow.phase === "failed" && (
        <div className="rise mx-1 flex items-center gap-1.5 rounded-sm bg-muted px-2 py-1.5 text-meta">
          <span className="mr-auto text-destructive-ink">{flow.message}</span>
          <Button onClick={reset}>{t("reclaim.agents.ok")}</Button>
        </div>
      )}
      <p className="truncate px-2.5 pt-1 text-fine text-muted-foreground" title={archive.dir}>
        {t("reclaim.agents.keptIn", { dir: archive.dir })}
      </p>

      {vendor.length > 0 && (
        <>
          <SectionLabel>{t("reclaim.agents.vendorArchived")}</SectionLabel>
          <ul className="flex flex-col gap-px">
            {vendor.map((g) => (
              <li key={g.agent} className="grid grid-cols-[minmax(0,1fr)_76px_64px] items-center gap-3 rounded-md px-2.5 py-1.5">
                <div className="flex min-w-0 items-center gap-2">
                  <AgentTile agent={g.agent} label={g.label} muted />
                  <div className="min-w-0">
                    <div className="truncate text-title font-medium text-foreground">{g.label}</div>
                    <div className="truncate text-meta text-muted-foreground" title={`${g.detail} · ${g.dir}`}>
                      {g.detail} · {g.dir}
                    </div>
                  </div>
                </div>
                <span className="tnum text-right font-mono text-meta text-soft-foreground">{g.size}</span>
                <span className="tnum text-right text-meta text-muted-foreground">
                  {t("reclaim.agents.sessions", { count: g.sessions })}
                </span>
              </li>
            ))}
          </ul>
          <p className="px-2.5 pt-1 text-fine text-muted-foreground">{t("reclaim.agents.vendorNote")}</p>
        </>
      )}
    </section>
  );
}

function Confirm({
  message,
  action,
  onCancel,
  onConfirm,
}: {
  message: string;
  action: string;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const { t } = useT();
  return (
    <div className="rise mt-1 flex flex-wrap items-center justify-end gap-1.5 rounded-sm bg-muted px-2 py-1.5 text-meta">
      <span className="mr-auto text-soft-foreground [text-wrap:pretty]">{message}</span>
      <Button onClick={onCancel} autoFocus>
        {t("reclaim.clean.cancel")}
      </Button>
      <Button variant="destructive" onClick={onConfirm}>
        {action}
      </Button>
    </div>
  );
}

export function Footnotes({
  durationMs,
  notes,
  lead,
}: {
  durationMs: number;
  notes: string[];
  /** The sentence after the scan time. */
  lead?: string;
}) {
  const { t } = useT();
  return (
    <div className="px-2.5 pt-4 text-fine text-muted-foreground">
      <p className="tnum">
        {t("reclaim.agents.scanned", { secs: (durationMs / 1000).toFixed(1), lead: lead ?? t("reclaim.agents.footLead") })}
      </p>
      {notes.map((n) => (
        <p key={n} className="mt-0.5">
          {n}
        </p>
      ))}
    </div>
  );
}
