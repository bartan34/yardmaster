import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { EmptyState } from "../components/EmptyState";
import { Icon } from "../components/icons";
import { Badge, Button, IconButton, Kbd, Segmented, SkeletonRows } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import { copyText, exportSession, searchSessions } from "../lib/ipc";
import { keys } from "../lib/keys";
import type { SearchPayload, SearchRow, SessionRow, SnippetLine } from "../types";
import { ActivityPanel, type ActivityKind } from "./HistoryActivity";
import { useT } from "../i18n";
import { Footnotes } from "./ReclaimAgents";
import { ViewHeader } from "./ViewHeader";

const ALL = "all";
type Show = "sessions" | ActivityKind;
/** Content search starts at this many characters, after the user pauses typing. */
const SEARCH_MIN = 3;
const SEARCH_DELAY_MS = 300;

/** Fields the filter looks at; all of them are labels or raw facts from Rust. */
function haystack(r: SessionRow): string {
  const d = r.display;
  return [d.title, d.prompt ?? "", d.project, d.folder ?? "", d.agent, d.models, r.session.id, r.session.git_branch ?? ""]
    .join("\n")
    .toLowerCase();
}

type SearchState =
  | { status: "idle" }
  | { status: "searching"; query: string }
  | { status: "done"; query: string; hits: Map<string, SearchRow>; summary: string }
  | { status: "error"; query: string; message: string };

/** Debounced full-text search of what was said, run in Rust over the last scan. */
function useContentSearch(query: string, scannedAt: number | undefined): SearchState {
  const [state, setState] = useState<SearchState>({ status: "idle" });
  useEffect(() => {
    const q = query.trim();
    if (q.length < SEARCH_MIN || scannedAt === undefined) {
      setState({ status: "idle" });
      return;
    }
    let live = true;
    const t = setTimeout(() => {
      setState({ status: "searching", query: q });
      searchSessions(q)
        .then((p: SearchPayload) => {
          if (live) setState({ status: "done", query: q, hits: new Map(p.hits.map((h) => [h.key, h])), summary: p.summary });
        })
        .catch((e: unknown) => {
          if (live) setState({ status: "error", query: q, message: String(e) });
        });
    }, SEARCH_DELAY_MS);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [query, scannedAt]);
  return state;
}

/** Every agent session on this machine, newest first, with a filter and detail rows. */
export function HistoryView({
  sessions,
  active = true,
  focusKey = null,
  onFocused,
}: {
  sessions: SessionsState;
  /** False while the view is kept but hidden: its keyboard shortcuts are off. */
  active?: boolean;
  /** Select and scroll to this session (`agent:id`) once the list is loaded. */
  focusKey?: string | null;
  onFocused?: () => void;
}) {
  const { t } = useT();
  const { data, loading, error, refresh } = sessions;
  const showOptions: { value: Show; label: string; title: string }[] = [
    { value: "sessions", label: t("history.show.sessions"), title: t("history.show.sessionsTitle") },
    { value: "prompts", label: t("history.show.prompts"), title: t("history.show.promptsTitle") },
    { value: "commands", label: t("history.show.commands"), title: t("history.show.commandsTitle") },
    { value: "files", label: t("history.show.files"), title: t("history.show.filesTitle") },
  ];
  const [query, setQuery] = useState("");
  const [agent, setAgent] = useState<string>(ALL);
  const [open, setOpen] = useState<string | null>(null);
  const [flash, setFlash] = useState<string | null>(null);
  const [show, setShow] = useState<Show>("sessions");
  const [activitySummary, setActivitySummary] = useState<string | null>(null);
  /** A session opened from Prompts, Commands, or Files; handled like `focusKey`. */
  const [innerFocus, setInnerFocus] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const target = focusKey ?? innerFocus;
  const openSession = useCallback((key: string) => {
    setShow("sessions");
    setInnerFocus(key);
  }, []);
  const changeShow = (next: Show) => {
    setActivitySummary(null);
    setShow(next);
  };

  const rows = useMemo(() => data?.rows ?? [], [data]);
  const agents = useMemo(() => [...new Set(rows.map((r) => r.display.agent))].sort(), [rows]);
  const indexed = useMemo(() => rows.map((r) => ({ row: r, text: haystack(r) })), [rows]);
  const content = useContentSearch(query, data?.scanned_at_ms);
  const hits = content.status === "done" && content.query === query.trim() ? content.hits : null;
  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return indexed
      .filter(({ row, text }) => (agent === ALL || row.display.agent === agent) && (!q || text.includes(q) || hits?.has(row.key)))
      .map(({ row }) => row);
  }, [indexed, query, agent, hits]);

  const counted =
    visible.length === rows.length
      ? t("history.count.all", { count: rows.length })
      : t("history.count.filtered", { count: visible.length, total: rows.length });
  const subtitle = !data
    ? t("history.subtitle.loading")
    : content.status === "searching"
      ? t("history.subtitle.searching", { counted })
      : content.status === "error"
        ? t("history.subtitle.error", { counted, message: content.message })
        : hits && content.status === "done"
          ? t("history.subtitle.summary", { counted, summary: content.summary })
          : t("history.subtitle.newest", { counted });

  useEffect(() => {
    if (!active || show !== "sessions") return;
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        input.current?.focus();
      } else if (e.key === "Escape") {
        if (open) setOpen(null);
        else if (query) setQuery("");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [active, show, open, query]);

  useEffect(() => {
    if (!target || !data) return;
    // Clear filters that could hide the row, open it, and scroll once it is rendered.
    setShow("sessions");
    setQuery("");
    setAgent(ALL);
    if (rows.some((r) => r.key === target)) {
      setOpen(target);
      requestAnimationFrame(() => {
        document.querySelector(`[data-session-key="${CSS.escape(target)}"]`)?.scrollIntoView({ block: "center" });
      });
    } else {
      setFlash(t("history.flash.gone"));
    }
    setInnerFocus(null);
    if (focusKey) onFocused?.();
  }, [target, focusKey, data, rows, onFocused, t]);

  useEffect(() => {
    if (!flash) return;
    const timer = setTimeout(() => setFlash(null), 2200);
    return () => clearTimeout(timer);
  }, [flash]);

  const copy = (text: string, message: string) => {
    void copyText(text)
      .then(() => setFlash(message))
      .catch((e: unknown) => setFlash(String(e)));
  };

  return (
    <div className="flex h-full flex-col">
      <ViewHeader
        title={t("history.title")}
        subtitle={
          flash ? (
            <span className="rise text-primary-ink">{flash}</span>
          ) : show === "sessions" ? (
            subtitle
          ) : (
            (activitySummary ?? t("history.reading"))
          )
        }
      >
        <Segmented<Show> label={t("history.show.label")} value={show} onChange={changeShow} options={showOptions} />
        {show === "sessions" && agents.length > 1 && (
          <Segmented<string>
            label={t("history.agent")}
            value={agent}
            onChange={setAgent}
            options={[{ value: ALL, label: t("history.all") }, ...agents.map((a) => ({ value: a, label: a }))]}
          />
        )}
        <IconButton label={t("history.scanAgain")} onClick={refresh}>
          <span className={loading ? "shimmer" : ""}>
            <Icon.Refresh />
          </span>
        </IconButton>
      </ViewHeader>

      {show !== "sessions" ? (
        <ActivityPanel
          kind={show}
          active={active}
          scannedAt={data?.scanned_at_ms}
          onOpenSession={openSession}
          onSummary={setActivitySummary}
        />
      ) : (
        <>
          <div className="px-5 pb-2">
            <label className="group relative block">
              <span className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-muted-foreground transition-colors group-focus-within:text-soft-foreground">
                <Icon.Search />
              </span>
              <input
                ref={input}
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder={t("history.search.placeholder")}
                spellCheck={false}
                autoCorrect="off"
                autoCapitalize="off"
                className="h-8 w-full rounded-sm bg-muted pr-9 pl-8 text-body text-foreground outline-none transition-[background-color,box-shadow] duration-150 placeholder:text-muted-foreground focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
              />
              <span className="pointer-events-none absolute top-1/2 right-2 -translate-y-1/2 opacity-70 transition-opacity group-focus-within:opacity-0">
                <Kbd>{keys("⌘F")}</Kbd>
              </span>
            </label>
          </div>

          {data && visible.length > 0 && (
            <div className="grid grid-cols-[minmax(0,1fr)_96px_112px_52px_64px_72px] gap-3 border-b border-border px-[26px] pb-1.5 text-fine text-muted-foreground">
              <span>{t("history.col.session")}</span>
              <span>{t("history.col.agent")}</span>
              <span>{t("history.col.active")}</span>
              <span className="text-right">{t("history.col.turns")}</span>
              <span className="text-right">{t("history.col.tokens")}</span>
              <span className="text-right">{t("history.col.size")}</span>
            </div>
          )}

          <main className="scroll flex-1 overflow-y-auto px-4 pt-1 pb-4">
            {error && <p className="mx-1 mb-2 rounded-sm bg-destructive/10 px-2.5 py-1.5 text-meta text-destructive-ink">{error}</p>}
            {!data ? (
              <SkeletonRows count={6} />
            ) : visible.length === 0 ? (
              <EmptyState
                title={rows.length === 0 ? t("history.empty.noneTitle") : t("history.empty.noMatchTitle")}
                hint={
                  rows.length === 0
                    ? t("history.empty.noneHint")
                    : query.trim().length < SEARCH_MIN
                      ? t("history.empty.tryHint")
                      : content.status === "searching"
                        ? t("history.empty.stillSearching")
                        : t("history.empty.nothingMatches")
                }
              />
            ) : (
              <>
                <ul className="flex flex-col gap-px">
                  {visible.map((r) => (
                    <SessionItem
                      key={r.key}
                      row={r}
                      hit={hits?.get(r.key) ?? null}
                      open={open === r.key}
                      onToggle={() => setOpen((k) => (k === r.key ? null : r.key))}
                      onCopy={copy}
                      onFlash={setFlash}
                    />
                  ))}
                </ul>
                <Footnotes durationMs={data.duration_ms} notes={data.notes} />
              </>
            )}
          </main>
        </>
      )}
    </div>
  );
}

function SessionItem({
  row,
  hit,
  open,
  onToggle,
  onCopy,
  onFlash,
}: {
  row: SessionRow;
  hit: SearchRow | null;
  open: boolean;
  onToggle: () => void;
  onCopy: (text: string, message: string) => void;
  onFlash: (message: string) => void;
}) {
  const { t } = useT();
  const d = row.display;
  const s = row.session;
  const [exporting, setExporting] = useState(false);
  const save = (redact: boolean) => {
    setExporting(true);
    void exportSession(row.key, redact)
      .then((r) => onFlash(r.message))
      .catch((e: unknown) => onFlash(String(e)))
      .finally(() => setExporting(false));
  };
  const meta = [d.project, s.git_branch ? `⎇ ${s.git_branch}` : null, d.models || null].filter(Boolean).join(" · ");

  return (
    <li data-session-key={row.key} className={`rounded-md ${open ? "bg-muted" : ""}`}>
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={open}
        className="grid w-full grid-cols-[minmax(0,1fr)_96px_112px_52px_64px_72px] items-center gap-3 rounded-md px-2.5 py-1.5 text-left transition-colors duration-150 hover:bg-muted"
      >
        <span className="min-w-0">
          <span className="flex items-center gap-1.5">
            <span
              className={`truncate text-title font-medium ${d.untitled ? "text-muted-foreground" : d.from_prompt ? "text-soft-foreground" : "text-foreground"}`}
              title={d.title}
            >
              {d.title}
            </span>
            {d.tags.map((tag) => (
              <Badge key={tag} tone="neutral">
                {tag}
              </Badge>
            ))}
          </span>
          <span className="block truncate text-meta text-muted-foreground" title={meta}>
            {meta}
            {hit ? ` · ${hit.matches}` : ""}
          </span>
          {hit?.snippets.map((sn, i) => <Snippet key={i} snippet={sn} />)}
        </span>
        <span className="truncate text-meta text-soft-foreground">{d.agent}</span>
        <span className="truncate text-meta text-muted-foreground">{d.active ?? ""}</span>
        <span className="tnum text-right font-mono text-meta text-soft-foreground">{s.turns}</span>
        <span className="tnum text-right font-mono text-meta text-soft-foreground">{d.tokens}</span>
        <span className="tnum text-right font-mono text-meta text-soft-foreground">{d.size}</span>
      </button>

      {open && (
        <div className="rise grid grid-cols-[96px_minmax(0,1fr)] gap-x-3 gap-y-1 px-2.5 pt-1 pb-3 text-meta">
          {d.prompt && (
            <>
              <Term>{t("history.row.asked")}</Term>
              <span className="line-clamp-3 text-soft-foreground">{d.prompt}</span>
            </>
          )}
          <Term>{t("history.row.id")}</Term>
          <span className="flex min-w-0 items-center gap-2">
            <span className="tnum truncate font-mono text-soft-foreground">{s.id}</span>
            <Button size="sm" icon={<Icon.Copy />} onClick={() => onCopy(s.id, t("history.copied.sessionId"))}>
              {t("history.copy")}
            </Button>
          </span>
          {d.resume && (
            <>
              <Term>{t("history.row.resume")}</Term>
              <span className="flex min-w-0 items-center gap-2">
                <span className="truncate font-mono text-soft-foreground">{d.resume}</span>
                <Button size="sm" icon={<Icon.Copy />} onClick={() => onCopy(d.resume ?? "", t("history.copied.resume"))}>
                  {t("history.copy")}
                </Button>
              </span>
            </>
          )}
          <Term>{t("history.row.folder")}</Term>
          <span className="truncate font-mono text-soft-foreground" title={s.cwd ?? undefined}>
            {d.folder ?? t("history.row.notRecorded")}
          </span>
          {s.agent_version && (
            <>
              <Term>{t("history.row.version")}</Term>
              <span className="text-soft-foreground">
                {d.agent} {s.agent_version}
              </span>
            </>
          )}
          {s.last_activity_at && (
            <>
              <Term>{t("history.row.activity")}</Term>
              <span className="tnum font-mono text-soft-foreground">
                {s.started_at ? `${s.started_at} → ` : ""}
                {s.last_activity_at}
              </span>
            </>
          )}
          <Term>{t("history.row.onDisk")}</Term>
          <span className="text-soft-foreground">
            {s.store
              ? t("history.disk.inStore", { size: d.size, store: s.store.split(/[\\/]/).pop() ?? s.store })
              : t("history.disk.inPaths", { size: d.size, count: s.paths.length })}
            {s.skipped_lines > 0 ? ` · ${t("history.disk.unreadable", { count: s.skipped_lines })}` : ""}
          </span>
          {!s.subagent && (
            <>
              <Term>{t("history.row.export")}</Term>
              <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                <Button size="sm" variant="secondary" icon={<Icon.Download />} disabled={exporting} onClick={() => save(true)}>
                  {exporting ? t("history.export.saving") : t("history.export.markdown")}
                </Button>
                <span className="text-muted-foreground">{t("history.export.note")}</span>
                <Button size="sm" disabled={exporting} onClick={() => save(false)} title={t("history.export.unmaskedTitle")}>
                  {t("history.export.unmasked")}
                </Button>
              </span>
            </>
          )}
        </div>
      )}
    </li>
  );
}

/** `You: …before **match** after…` under a row that matched by content. */
function Snippet({ snippet }: { snippet: SnippetLine }) {
  return (
    <span className="block truncate text-meta text-soft-foreground">
      <span className="text-muted-foreground">{snippet.who}: </span>
      {snippet.before}
      <mark className="rounded-xs bg-primary/25 px-px text-foreground">{snippet.matched}</mark>
      {snippet.after}
    </span>
  );
}

function Term({ children }: { children: React.ReactNode }) {
  return <span className="pt-px text-ui text-muted-foreground">{children}</span>;
}
