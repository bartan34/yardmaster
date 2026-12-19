import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Icon } from "../components/icons";
import { Button, SectionLabel, Segmented, SkeletonRows } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import { auditSession, hygieneScanStatus, listRisks, onHygieneScan, previewPrune, runPrune, scanSecrets } from "../lib/ipc";
import {
  KNOWN_AGENTS,
  type ActionRow,
  type AuditPayload,
  type PrunePreview,
  type ReclaimResult,
  type RiskFacet,
  type RiskKind,
  type RiskRowView,
  type RisksPayload,
  type RisksRequest,
  type ScanStatus,
  type SecretGroupRow,
  type SecretsPayload,
  type SecretsRequest,
  type SessionRow,
} from "../types";
import { useT } from "../i18n";
import { ViewHeader } from "./ViewHeader";

type Section = "secrets" | "risks" | "audit";
type AgentChoice = "all" | NonNullable<SecretsRequest["agent"]>;

/** Rows shown in the audit session picker. */
const PICKER_ROWS = 50;

/**
 * What agents leaked and what they did. Transcripts are never edited; a chat that holds a
 * credential can be moved, whole, into the Reclaim archive (dry run first).
 * Every label is made in Rust (`hygiene_view.rs`).
 */
export function HygieneView({ sessions, onOpenHistory }: { sessions: SessionsState; onOpenHistory: (key: string) => void }) {
  const [section, setSection] = useState<Section>("secrets");
  const [agent, setAgent] = useState<AgentChoice>("all");
  const [target, setTarget] = useState<{ key: string; index: number } | null>(null);
  const { t } = useT();
  const sections: { value: Section; label: string; title: string }[] = [
    { value: "secrets", label: t("hygiene.section.secrets"), title: t("hygiene.section.secretsTitle") },
    { value: "risks", label: t("hygiene.section.risks"), title: t("hygiene.section.risksTitle") },
    { value: "audit", label: t("hygiene.section.audit"), title: t("hygiene.section.auditTitle") },
  ];
  const agents: { value: AgentChoice; label: string }[] = [
    { value: "all", label: t("hygiene.all") },
    ...KNOWN_AGENTS,
  ];

  return (
    <div className="flex h-full flex-col">
      <ViewHeader title={t("hygiene.title")} subtitle={t("hygiene.subtitle")} />
      <div className="flex flex-wrap items-center gap-2 px-5 pb-2">
        <Segmented label={t("hygiene.section.label")} value={section} options={sections} onChange={setSection} />
        {section === "secrets" && <Segmented label={t("hygiene.agent")} value={agent} options={agents} onChange={setAgent} />}
      </div>
      <main className="scroll flex-1 overflow-y-auto px-4 pb-4">
        <div className={section === "secrets" ? undefined : "hidden"}>
          <Secrets agent={agent} onOpenHistory={onOpenHistory} onRefreshSessions={sessions.refresh} />
        </div>
        {section === "risks" && (
          <Risks
            onOpen={(key, index) => {
              setTarget({ key, index });
              setSection("audit");
            }}
          />
        )}
        {section === "audit" && (
          <Audit sessions={sessions} target={target} onClearTarget={() => setTarget(null)} />
        )}
      </main>
    </div>
  );
}

/* --- secrets ------------------------------------------------------------------------- */

type ScanState =
  | { status: "idle" }
  | { status: "scanning" }
  | { status: "done"; agent: AgentChoice; payload: SecretsPayload }
  | { status: "error"; message: string };

function Secrets({
  agent,
  onOpenHistory,
  onRefreshSessions,
}: {
  agent: AgentChoice;
  onOpenHistory: (key: string) => void;
  onRefreshSessions: () => void;
}) {
  const [state, setState] = useState<ScanState>({ status: "idle" });
  const [preview, setPreview] = useState<PrunePreview | null>(null);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<ReclaimResult | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [status, setStatus] = useState<ScanStatus | null>(null);
  const [finished, setFinished] = useState(false);
  const scanSeq = useRef(0);
  const mounted = useRef(true);
  const { t } = useT();

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      scanSeq.current += 1;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    hygieneScanStatus()
      .then((s) => {
        if (!cancelled) setStatus((cur) => cur ?? s);
      })
      .catch(() => undefined);
    void onHygieneScan((s) => {
      if (cancelled) return;
      setStatus(s);
      if (!s.running) setFinished(true);
    })
      .then((un) => {
        if (cancelled) un();
        else unlisten = un;
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  /** Dry run for these chats; nothing moves until the user confirms. */
  const review = (ids: string[]) => {
    setBusy(true);
    setResult(null);
    setFailure(null);
    previewPrune({ what: "sessions", ids })
      .then((p) => {
        if (mounted.current) setPreview(p);
      })
      .catch((e: unknown) => {
        if (mounted.current) setFailure(String(e));
      })
      .finally(() => {
        if (mounted.current) setBusy(false);
      });
  };

  const move = (plan: PrunePreview) => {
    setBusy(true);
    runPrune(plan.plan_id)
      .then((r) => {
        if (!mounted.current) return;
        setResult(r);
        setPreview(null);
        onRefreshSessions();
        scan(true);
      })
      .catch((e: unknown) => {
        if (mounted.current) setFailure(String(e));
      })
      .finally(() => {
        if (mounted.current) setBusy(false);
      });
  };

  const scan = (keepResult = false) => {
    const mine = ++scanSeq.current;
    const targetAgent = agent;
    if (!keepResult) {
      setResult(null);
      setPreview(null);
      setFailure(null);
    }
    setState({ status: "scanning" });
    const request: SecretsRequest = targetAgent === "all" ? {} : { agent: targetAgent };
    scanSecrets(request)
      .then((payload) => {
        if (!mounted.current || scanSeq.current !== mine) return;
        setStatus(payload.status);
        setFinished(false);
        setState({ status: "done", agent: targetAgent, payload });
      })
      .catch((e: unknown) => {
        if (!mounted.current || scanSeq.current !== mine) return;
        setState({ status: "error", message: String(e) });
      });
  };

  if (state.status === "scanning") return <SkeletonRows count={4} />;

  if (state.status !== "done") {
    return (
      <div className="rise flex h-64 flex-col items-center justify-center gap-2 px-8 text-center">
        <span className="mb-1 grid h-10 w-10 place-items-center rounded-full bg-muted text-muted-foreground" aria-hidden>
          <Icon.Shield />
        </span>
        <p className="text-title font-medium text-foreground">{t("hygiene.scan.title")}</p>
        <p className="text-meta leading-snug text-muted-foreground [text-wrap:balance]">
          {t("hygiene.scan.hint")}
        </p>
        {status && (
          <div className="text-fine text-muted-foreground">
            {status.running && <p>{t("hygiene.scan.running")}</p>}
            {status.last && <p>{status.last}</p>}
            <p>{status.schedule}</p>
          </div>
        )}
        {state.status === "error" && (
          <p className="rounded-sm bg-destructive/10 px-2.5 py-1.5 text-meta text-destructive-ink">{state.message}</p>
        )}
        <div className="mt-1">
          <Button variant="accent" onClick={() => scan()}>
            {t("hygiene.scan.now")}
          </Button>
        </div>
      </div>
    );
  }

  const { payload } = state;
  const chats = chatIds(payload);
  const stale = state.agent !== agent;
  return (
    <div className={`transition-opacity duration-150 ${stale ? "opacity-60" : ""}`}>
      <div className="flex items-end gap-3 px-2.5 pt-2 pb-1">
        <div className="min-w-0 flex-1">
          <div className="text-title font-medium text-foreground">{payload.summary}</div>
          <div className="tnum text-meta text-muted-foreground">{payload.detail}</div>
          {status?.last && <div className="text-fine text-muted-foreground">{status.last}</div>}
        </div>
        {chats.ids.length > 0 && (
          <Button
            size="sm"
            disabled={busy || preview !== null}
            onClick={() => review(chats.ids)}
            title={t("hygiene.archive.allTitle")}
          >
            {t("hygiene.archive.all", { count: chats.ids.length })}
          </Button>
        )}
        <Button size="sm" disabled={busy} onClick={() => scan()} title={stale ? t("hygiene.scan.againAgentTitle") : t("hygiene.scan.again")}>
          {stale ? t("hygiene.scan.againAgent") : t("hygiene.scan.again")}
        </Button>
      </div>
      {finished && status && !status.running && status.last !== payload.status.last && (
        <p className="px-2.5 text-fine text-soft-foreground">{t("hygiene.scan.finished")}</p>
      )}
      {chats.skipped > 0 && chats.ids.length > 0 && (
        <p className="px-2.5 text-fine text-muted-foreground">
          {t("hygiene.archive.skipped", { count: chats.skipped })}
        </p>
      )}
      {preview && <ArchiveReview preview={preview} busy={busy} onCancel={() => setPreview(null)} onMove={move} />}
      {result && (
        <p className="rise mx-1 mt-1 rounded-sm bg-muted px-2 py-1.5 text-meta text-foreground [text-wrap:pretty]">
          {result.message}
          {result.result !== "nothing" && ` ${t("hygiene.archive.stillHeld")}`}
        </p>
      )}
      {failure && <p className="mx-1 mt-1 rounded-sm bg-destructive/10 px-2.5 py-1.5 text-meta text-destructive-ink">{failure}</p>}
      {payload.groups.length === 0 ? (
        <p className="px-2.5 pt-4 text-meta text-muted-foreground">{t("hygiene.empty.none")}</p>
      ) : (
        <ul className="flex flex-col gap-px pt-1">
          {payload.groups.map((g) => (
            <GroupRow key={g.key} group={g} onOpenHistory={onOpenHistory} busy={busy || preview !== null} onArchive={(id) => review([id])} />
          ))}
        </ul>
      )}
      <div className="px-2.5 pt-4 text-fine text-muted-foreground">
        <p>{t("hygiene.masked")}</p>
        {payload.notes.map((n) => (
          <p key={n} className="mt-0.5">
            {n}
          </p>
        ))}
      </div>
    </div>
  );
}

/**
 * A finding's chat: `SecretHitRow.session_key` is `agent:id`; the id after the first colon is
 * what `PruneRequest.ids` takes. Hits without a key (config files) are not chats.
 */
function sessionId(key: string | null): string | null {
  if (!key) return null;
  const i = key.indexOf(":");
  return i >= 0 && i < key.length - 1 ? key.slice(i + 1) : null;
}

/**
 * Distinct chat ids across every group (`session_keys` covers hits beyond the listed
 * ones), and how many listed hits are not in a chat.
 */
function chatIds(payload: SecretsPayload): { ids: string[]; skipped: number } {
  const ids = new Set<string>();
  let skipped = 0;
  for (const g of payload.groups) {
    for (const key of g.session_keys) {
      const id = sessionId(key);
      if (id) ids.add(id);
    }
    for (const h of g.hits) if (!h.session_key) skipped += 1;
  }
  return { ids: [...ids], skipped };
}

function ArchiveReview({
  preview,
  busy,
  onCancel,
  onMove,
}: {
  preview: PrunePreview;
  busy: boolean;
  onCancel: () => void;
  onMove: (preview: PrunePreview) => void;
}) {
  const { t } = useT();
  const empty = preview.count === 0;
  return (
    <div className="rise mx-1 mt-1 rounded-sm bg-muted px-2 py-2 text-meta">
      <p className="px-0.5 text-foreground [text-wrap:pretty]">{preview.summary}</p>
      {preview.refused && <p className="mt-0.5 px-0.5 text-muted-foreground [text-wrap:pretty]">{preview.refused}</p>}
      {!empty && (
        <ul className="scroll mt-2 flex max-h-40 flex-col gap-px overflow-y-auto">
          {preview.items.map((item) => (
            <li key={item.key} className="grid grid-cols-[minmax(0,1fr)_64px] items-center gap-3 rounded-md px-1.5 py-1">
              <div className="min-w-0">
                <div className="truncate text-ui text-foreground" title={item.title}>
                  {item.title}
                </div>
                <div className="truncate text-fine text-muted-foreground">{item.detail}</div>
              </div>
              <span className="tnum text-right font-mono text-fine text-soft-foreground">{item.size}</span>
            </li>
          ))}
          {preview.more > 0 && <li className="px-1.5 py-1 text-fine text-muted-foreground">{t("hygiene.archive.more", { count: preview.more })}</li>}
        </ul>
      )}
      {!empty && (
        <p className="mt-2 px-0.5 text-fine text-muted-foreground [text-wrap:pretty]">
          {t("hygiene.archive.note")}
        </p>
      )}
      <div className="mt-2 flex items-center justify-end gap-1.5">
        {busy ? (
          <span className="text-soft-foreground">{t("hygiene.archive.working")}</span>
        ) : (
          <>
            <Button onClick={onCancel}>{empty ? t("hygiene.ok") : t("hygiene.cancel")}</Button>
            {!empty && (
              <Button variant="accent" onClick={() => onMove(preview)} autoFocus>
                {t("hygiene.archive.move", { size: preview.size })}
              </Button>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function GroupRow({
  group,
  onOpenHistory,
  busy,
  onArchive,
}: {
  group: SecretGroupRow;
  onOpenHistory: (key: string) => void;
  busy: boolean;
  onArchive: (id: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const { t } = useT();
  return (
    <li className="rounded-md hover:bg-muted">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className="flex w-full items-center gap-3 px-2.5 py-1.5 text-left"
      >
        <div className="min-w-0 flex-1">
          <div className="text-fine text-muted-foreground">{group.kind}</div>
          <div className="flex items-baseline gap-2">
            <span className="truncate text-title font-medium text-foreground">{group.label}</span>
            {group.key_name && group.key_name !== group.label && (
              <span className="truncate font-mono text-meta text-muted-foreground">{group.key_name}</span>
            )}
            {group.is_new && (
              <span
                className="text-fine font-medium text-primary-ink"
                title={t("hygiene.group.newTitle")}
              >
                {t("hygiene.group.new")}
              </span>
            )}
            <span className={`text-fine font-medium ${group.confidence === "high" ? "text-primary-ink" : "text-muted-foreground"}`}>
              {group.confidence}
            </span>
          </div>
        </div>
        <span className="tnum shrink-0 font-mono text-meta text-muted-foreground">
          {t("hygiene.group.places", { count: group.places })} · {t("hygiene.group.sessions", { count: group.sessions })} ·{" "}
          {t("hygiene.group.files", { count: group.files })}
        </span>
      </button>
      {open && (
        <ul className="flex flex-col gap-1.5 px-2.5 pb-2">
          {group.hits.map((h) => (
            <li key={h.key} className="flex flex-col gap-0.5 border-l border-border pl-2.5">
              <div className="flex items-baseline gap-2 text-meta">
                <span className="text-soft-foreground">{h.where}</span>
                <span className="min-w-0 truncate font-mono text-muted-foreground" title={h.path}>
                  {h.file}:{h.line}
                </span>
                {h.session_key && (
                  <span className="ml-auto flex shrink-0 gap-1.5">
                    {sessionId(h.session_key) && (
                      <Button
                        size="sm"
                        disabled={busy}
                        onClick={() => onArchive(sessionId(h.session_key) ?? "")}
                        title={t("hygiene.group.archiveTitle")}
                      >
                        {t("hygiene.group.archive")}
                      </Button>
                    )}
                    <Button size="sm" onClick={() => onOpenHistory(h.session_key ?? "")} title={h.session_label ?? t("hygiene.group.openListTitle")}>
                      {t("hygiene.group.openHistory")}
                    </Button>
                  </span>
                )}
              </div>
              {h.session_label && <div className="truncate text-fine text-muted-foreground">{h.session_label}</div>}
              <div className="break-all font-mono text-meta text-soft-foreground">{h.preview}</div>
            </li>
          ))}
          {group.more > 0 && <li className="pl-2.5 text-fine text-muted-foreground">{t("hygiene.group.more", { count: group.more })}</li>}
        </ul>
      )}
    </li>
  );
}

/* --- risks --------------------------------------------------------------------------- */

const ALL_CHOICE = "";

type RisksState =
  | { status: "loading"; payload: RisksPayload | null }
  | { status: "done"; payload: RisksPayload }
  | { status: "error"; message: string; payload: RisksPayload | null };

function Risks({ onOpen }: { onOpen: (key: string, index: number) => void }) {
  const [days, setDays] = useState<"1" | "7" | "30">("7");
  const [risk, setRisk] = useState(ALL_CHOICE);
  const [agent, setAgent] = useState(ALL_CHOICE);
  const [project, setProject] = useState(ALL_CHOICE);
  const [state, setState] = useState<RisksState>({ status: "loading", payload: null });
  const { t } = useT();
  const riskDays: { value: string; label: string }[] = [
    { value: "1", label: t("hygiene.risks.days", { count: 1 }) },
    { value: "7", label: t("hygiene.risks.days", { count: 7 }) },
    { value: "30", label: t("hygiene.risks.days", { count: 30 }) },
  ];

  useEffect(() => {
    let cancelled = false;
    const request: RisksRequest = { days: Number(days) as 1 | 7 | 30 };
    if (risk) request.risk = risk as RiskKind;
    if (agent) request.agent = agent as NonNullable<RisksRequest["agent"]>;
    if (project) request.project = project;
    setState((s) => ({ status: "loading", payload: s.payload }));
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
  }, [days, risk, agent, project]);

  const { payload } = state;
  const riskOptions = [
    { value: ALL_CHOICE, label: t("hygiene.all") },
    ...(payload?.risks ?? []).map((f) => ({ value: f.value, label: `${f.label} ${f.count}` })),
  ];
  const listed = (value: string, facets: RiskFacet[] | undefined) =>
    value === ALL_CHOICE || (facets ?? []).some((f) => f.value === value);
  if (risk !== ALL_CHOICE && !listed(risk, payload?.risks)) riskOptions.push({ value: risk, label: risk });

  return (
    <div>
      <div className="flex flex-wrap items-center gap-1.5 px-1 pt-1 pb-2">
        <Segmented<string> label={t("hygiene.risks.window")} value={days} onChange={(v) => setDays(v as "1" | "7" | "30")} options={riskDays} />
        <Segmented<string> label={t("hygiene.risks.risk")} value={risk} onChange={setRisk} options={riskOptions} />
        <FacetPicker label={t("hygiene.agent")} value={agent} onChange={setAgent} all={t("hygiene.risks.allAgents")} facets={payload?.agents} />
        <FacetPicker label={t("hygiene.risks.project")} value={project} onChange={setProject} all={t("hygiene.risks.allProjects")} facets={payload?.projects} />
      </div>
      {state.status === "error" && (
        <p className="mx-1 mb-2 rounded-sm bg-destructive/10 px-2.5 py-1.5 text-meta text-destructive-ink">{state.message}</p>
      )}
      {!payload ? (
        state.status === "error" ? null : <SkeletonRows count={5} />
      ) : (
        <div className={`transition-opacity duration-150 ${state.status === "loading" ? "opacity-60" : ""}`}>
          <div className="px-2.5 pb-1">
            <div className="text-title font-medium text-foreground">{payload.summary}</div>
            <div className="tnum text-meta text-muted-foreground">{payload.detail}</div>
          </div>
          {payload.rows.length === 0 ? (
            <p className="px-2.5 pt-3 text-meta text-muted-foreground">{t("hygiene.risks.none")}</p>
          ) : (
            <ul className="flex flex-col gap-px pt-1">
              {payload.rows.map((r) => (
                <RiskItem key={r.key} row={r} onOpen={onOpen} />
              ))}
            </ul>
          )}
          {payload.more > 0 && (
            <p className="px-2.5 pt-2 text-fine text-muted-foreground">{t("hygiene.risks.more", { count: payload.more })}</p>
          )}
          <div className="px-2.5 pt-4 text-fine text-muted-foreground">
            {payload.notes.map((n) => (
              <p key={n} className="mt-0.5">
                {n}
              </p>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

/** Native select in the field style (same look as History's `Picker`); keeps a chosen value listed. */
function FacetPicker({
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
  return (
    <select
      aria-label={label}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      className="h-7 max-w-[180px] truncate rounded-sm bg-muted px-2 text-ui text-foreground outline-none transition-[background-color,box-shadow] duration-150 hover:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
    >
      <option value={ALL_CHOICE}>{all}</option>
      {!listed && <option value={value}>{value}</option>}
      {list.map((f) => (
        <option key={f.value} value={f.value} title={f.detail ?? undefined}>
          {f.label} ({f.count})
        </option>
      ))}
    </select>
  );
}

function RiskItem({ row, onOpen }: { row: RiskRowView; onOpen: (key: string, index: number) => void }) {
  const { t } = useT();
  return (
    <li>
      <button
        type="button"
        onClick={() => onOpen(row.session_key, row.index)}
        title={`${row.session_label}\n${t("hygiene.risks.openAudit")}`}
        className="flex w-full flex-col gap-0.5 rounded-md px-2.5 py-1.5 text-left transition-colors duration-150 hover:bg-muted"
      >
        <span className="text-fine text-primary-ink">{row.risks.join(" · ")}</span>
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

/* --- audit --------------------------------------------------------------------------- */

type AuditState =
  | { status: "idle" }
  | { status: "loading"; key: string }
  | { status: "done"; key: string; payload: AuditPayload }
  | { status: "error"; key: string; message: string };

function Audit({
  sessions,
  target,
  onClearTarget,
}: {
  sessions: SessionsState;
  target: { key: string; index: number } | null;
  onClearTarget: () => void;
}) {
  const { data, error } = sessions;
  const [query, setQuery] = useState("");
  const [picked, setPicked] = useState<string | null>(target?.key ?? null);
  const [audit, setAudit] = useState<AuditState>({ status: "idle" });
  const { t } = useT();

  const rows = useMemo(() => data?.rows ?? [], [data]);
  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    const match = (r: SessionRow) =>
      !q || [r.display.title, r.display.prompt ?? "", r.display.project, r.display.agent].join(" ").toLowerCase().includes(q);
    return rows.filter(match);
  }, [rows, query]);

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

  if (!data) return error ? <p className="mx-1 rounded-sm bg-destructive/10 px-2.5 py-1.5 text-meta text-destructive-ink">{error}</p> : <SkeletonRows count={5} />;

  return (
    <>
      <div className="pb-1">
        <label className="block">
          <span className="sr-only">{t("hygiene.audit.find")}</span>
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("hygiene.audit.placeholder")}
            spellCheck={false}
            autoCorrect="off"
            autoCapitalize="off"
            className="h-8 w-full rounded-sm bg-muted px-2.5 text-body text-foreground outline-none transition-[background-color,box-shadow] duration-150 placeholder:text-muted-foreground focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
          />
        </label>
      </div>
      <ul className="flex max-h-56 flex-col gap-px overflow-y-auto" aria-label={t("hygiene.audit.sessions")}>
        {visible.slice(0, PICKER_ROWS).map((r) => {
          const active = r.key === picked;
          return (
            <li key={r.key}>
              <button
                type="button"
                aria-pressed={active}
                onClick={() => {
                  setPicked(r.key);
                  onClearTarget();
                }}
                className={`grid w-full grid-cols-[88px_minmax(0,1fr)_120px_80px] items-center gap-3 rounded-md px-2.5 py-1 text-left ${
                  active ? "bg-primary/15" : "hover:bg-muted"
                }`}
              >
                <span className="truncate text-meta text-muted-foreground">{r.display.agent}</span>
                <span className="truncate text-ui text-foreground">{r.display.title}</span>
                <span className="truncate text-meta text-muted-foreground">{r.display.project}</span>
                <span className="truncate text-right text-meta text-muted-foreground">{r.display.active ?? ""}</span>
              </button>
            </li>
          );
        })}
        {visible.length === 0 && <li className="px-2.5 py-2 text-meta text-muted-foreground">{t("hygiene.audit.noMatch")}</li>}
      </ul>
      {visible.length > PICKER_ROWS && (
        <p className="px-2.5 pt-1 text-fine text-muted-foreground">{t("hygiene.audit.showing", { shown: PICKER_ROWS, total: visible.length })}</p>
      )}

      {audit.status === "loading" && <SkeletonRows count={3} />}
      {audit.status === "error" && (
        <p className="mx-1 mt-3 rounded-sm bg-destructive/10 px-2.5 py-1.5 text-meta text-destructive-ink">{audit.message}</p>
      )}
      {audit.status === "done" && <AuditDetail audit={audit.payload} highlight={target?.key === picked ? target.index : undefined} />}
      {audit.status === "idle" && <p className="px-2.5 pt-4 text-meta text-muted-foreground">{t("hygiene.audit.pick")}</p>}
    </>
  );
}

function AuditDetail({ audit, highlight }: { audit: AuditPayload; highlight?: number | undefined }) {
  const { t } = useT();
  const marked = useRef<HTMLLIElement>(null);
  useEffect(() => {
    marked.current?.scrollIntoView({ block: "center" });
    // Once per loaded audit; the highlight is fixed while this detail is shown.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [audit]);
  return (
    <div className="rise">
      <section className="px-2.5 pt-3 pb-1">
        <div className="truncate text-title font-medium text-foreground" title={audit.title}>
          {audit.title}
        </div>
        <div className="text-meta text-muted-foreground">{audit.header}</div>
        <dl className="flex flex-wrap gap-x-5 gap-y-1 pt-2">
          {audit.counts.map((s) => (
            <div key={s.label}>
              <dt className="text-fine text-muted-foreground">{s.label}</dt>
              <dd className="tnum font-mono text-meta text-soft-foreground">{s.value}</dd>
            </div>
          ))}
        </dl>
      </section>

      {audit.risky.length > 0 && (
        <>
          <SectionLabel>{t("hygiene.audit.worth")}</SectionLabel>
          <ul className="flex flex-col gap-px">
            {audit.risky.map((a) => (
              <ActionLine
                key={a.key}
                action={a}
                showRisks
                highlighted={a.index === highlight}
                innerRef={a.index === highlight ? marked : undefined}
              />
            ))}
          </ul>
        </>
      )}

      <List title={t("hygiene.audit.commands")} empty={t("hygiene.audit.noCommands")}>
        {audit.commands.map((c) => (
          <li key={c.text} className="flex items-baseline gap-3 rounded-md px-2.5 py-1 hover:bg-muted">
            <span className="tnum w-8 shrink-0 text-right font-mono text-meta text-muted-foreground">{c.count}×</span>
            <span className="min-w-0 break-all font-mono text-meta text-soft-foreground">{c.text}</span>
          </li>
        ))}
      </List>
      <Paths title={t("hygiene.audit.filesWritten")} items={audit.files_written} />
      <Paths title={t("hygiene.audit.filesRead")} items={audit.files_read} />
      <Paths title={t("hygiene.audit.urls")} items={audit.urls} />

      <details className="group pt-3">
        <summary className="flex cursor-pointer list-none items-baseline justify-between px-2.5 pb-1">
          <span className="text-ui font-semibold text-soft-foreground">{t("hygiene.audit.allActions")}</span>
          <span className="tnum font-mono text-fine text-muted-foreground">{audit.actions.length}</span>
        </summary>
        <ul className="flex flex-col gap-px">
          {audit.actions.map((a) => (
            <ActionLine key={a.key} action={a} />
          ))}
        </ul>
      </details>
    </div>
  );
}

function List({ title, empty, children }: { title: string; empty: string; children: ReactNode[] }) {
  return (
    <>
      <SectionLabel>{title}</SectionLabel>
      {children.length === 0 ? <p className="px-2.5 text-meta text-muted-foreground">{empty}</p> : <ul className="flex flex-col gap-px">{children}</ul>}
    </>
  );
}

function Paths({ title, items }: { title: string; items: string[] }) {
  const { t } = useT();
  return (
    <List title={title} empty={t("hygiene.audit.none")}>
      {items.map((p) => (
        <li key={p} className="break-all rounded-md px-2.5 py-1 font-mono text-meta text-soft-foreground hover:bg-muted">
          {p}
        </li>
      ))}
    </List>
  );
}

function ActionLine({
  action,
  showRisks = false,
  highlighted = false,
  innerRef,
}: {
  action: ActionRow;
  showRisks?: boolean;
  highlighted?: boolean;
  innerRef?: React.RefObject<HTMLLIElement | null> | undefined;
}) {
  return (
    <li
      ref={innerRef}
      className={`grid grid-cols-[40px_64px_minmax(0,1fr)] items-baseline gap-3 rounded-md px-2.5 py-1 ${
        highlighted ? "bg-primary/15" : "hover:bg-muted"
      }`}
    >
      <span className="tnum font-mono text-fine text-muted-foreground">{action.time}</span>
      <span className="truncate text-meta text-muted-foreground" title={action.tool}>
        {action.kind}
      </span>
      <span className="min-w-0 break-all font-mono text-meta text-soft-foreground">
        {action.detail ?? action.tool}
        {(showRisks || action.risks.length > 0) && action.risks.length > 0 && (
          <span className="ml-2 font-sans text-fine text-primary-ink">{action.risks.join(" · ")}</span>
        )}
      </span>
    </li>
  );
}
