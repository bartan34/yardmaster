import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Dialog } from "../components/Dialog";
import { EmptyState } from "../components/EmptyState";
import type { MenuItem } from "../components/Floating";
import { Icon } from "../components/icons";
import { DayStrip } from "../components/usage/DayStrip";
import { PillMenu, type PillOption } from "../components/usage/PillMenu";
import { SplitButton } from "../components/usage/SplitButton";
import { Badge, Button, IconButton, Kbd, Notice, Segmented, SkeletonRows, TabBar, TextInput, VendorDot, vendorColor } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import { useT } from "../i18n";
import { fmtTok } from "../lib/format";
import { copyText, exportSession, searchSessions } from "../lib/ipc";
import { keys } from "../lib/keys";
import { agentId, type SearchPayload, type SearchRow, type SessionRow, type SnippetLine } from "../types";
import { ActivityPanel, type ActivityKind } from "./HistoryActivity";
import { Footnotes } from "./ReclaimAgents";
import { ViewHeader } from "./ViewHeader";

type Show = "sessions" | ActivityKind;
type When = "any" | "today" | "7" | "30" | "90";
type Group = "day" | "project";
/** Content search starts at this many characters, after the user pauses typing. */
const SEARCH_MIN = 3;
const SEARCH_DELAY_MS = 300;
const DAY_MS = 86_400_000;

/** Fields the filter looks at; all of them are labels or raw facts from Rust. */
function haystack(r: SessionRow): string {
  const d = r.display;
  return [d.title, d.prompt ?? "", d.project, d.folder ?? "", d.agent, d.models, r.session.id, r.session.git_branch ?? ""]
    .join("\n")
    .toLowerCase();
}

/** Every token billed in some form, as Rust's `TokenTotals::total` adds them. */
function totalTokens(r: SessionRow): number {
  const k = r.session.tokens;
  return k.input + k.cache_read + k.cache_write + k.output;
}

function startOfDay(ms: number): number {
  const d = new Date(ms);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
}

/** Whether a session's last activity falls inside the When filter. */
function inWindow(r: SessionRow, when: When, now: number): boolean {
  if (when === "any") return true;
  const ms = r.session.modified_ms;
  if (ms === null) return false;
  const from = when === "today" ? startOfDay(now) : startOfDay(now) - (Number(when) - 1) * DAY_MS;
  return ms >= from;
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

interface DayGroup {
  key: string;
  title: string;
  /** The date beside a relative title (`19 Dec` beside `Today`). */
  date: string | null;
  rows: SessionRow[];
  /** Sessions per hour of last activity; null for project groups and undated ones. */
  hours: number[] | null;
  /** The hour holding now, for today's strip. */
  current?: number | undefined;
}

/**
 * History (Studio timeline): every agent session on this machine, newest first, in day
 * groups (or per project) along a time rail. Search runs over titles, folders, and, in
 * Rust, what was said; Agent, Project, and When narrow the list client-side (the whole
 * scan is loaded). A card opens in place with its facts, Copy, and the export; saving
 * without masking asks first. Prompts, Commands, and Files are their own tabs.
 */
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
  const { t, lang } = useT();
  const { data, loading, error, refresh } = sessions;
  const [query, setQuery] = useState("");
  const [agents, setAgents] = useState<string[]>([]);
  const [project, setProject] = useState<string[]>([]);
  const [when, setWhen] = useState<When>("any");
  const [group, setGroup] = useState<Group>("day");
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
  const now = data?.scanned_at_ms ?? 0;
  const indexed = useMemo(() => rows.map((r) => ({ row: r, text: haystack(r) })), [rows]);
  const content = useContentSearch(query, data?.scanned_at_ms);
  const hits = content.status === "done" && content.query === query.trim() ? content.hits : null;
  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return indexed
      .filter(
        ({ row, text }) =>
          (agents.length === 0 || agents.includes(row.display.agent)) &&
          (project.length === 0 || project.includes(row.display.project)) &&
          inWindow(row, when, now) &&
          (!q || text.includes(q) || hits?.has(row.key)),
      )
      .map(({ row }) => row);
  }, [indexed, query, agents, project, when, now, hits]);

  // Menu options with the counts the loaded scan gives (sessions per agent, per project).
  const agentOptions = useMemo<PillOption[]>(() => {
    const seen = new Map<string, { n: number; id: string }>();
    for (const r of rows) {
      const e = seen.get(r.display.agent);
      seen.set(r.display.agent, { n: (e?.n ?? 0) + 1, id: agentId(r.session.agent) });
    }
    return [...seen.entries()]
      .sort((a, b) => a[0].localeCompare(b[0]))
      .map(([label, { n, id }]) => ({ value: label, label, dot: vendorColor(id), count: n.toLocaleString(lang) }));
  }, [rows, lang]);
  const projectOptions = useMemo<PillOption[]>(() => {
    const seen = new Map<string, { n: number; folder: string | null }>();
    for (const r of rows) {
      const e = seen.get(r.display.project);
      seen.set(r.display.project, { n: (e?.n ?? 0) + 1, folder: e?.folder ?? r.display.folder });
    }
    return [...seen.entries()]
      .sort((a, b) => b[1].n - a[1].n || a[0].localeCompare(b[0]))
      .map(([label, { n, folder }]) => ({ value: label, label, detail: folder ?? undefined, count: n.toLocaleString(lang) }));
  }, [rows, lang]);
  const whenOptions: PillOption[] = [
    { value: "today", label: t("history.when.today") },
    { value: "7", label: t("history.when.days", { count: 7 }) },
    { value: "30", label: t("history.when.days", { count: 30 }) },
    { value: "90", label: t("history.when.days", { count: 90 }) },
  ];

  const groups = useMemo(() => (group === "day" ? byDay(visible, now, lang, t) : byProject(visible)), [group, visible, now, lang, t]);

  const counted =
    visible.length === rows.length
      ? t("history.count.all", { count: rows.length })
      : t("history.count.filtered", { count: visible.length, total: rows.length });
  const firstScanFailed = !data && error !== null;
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
    setAgents([]);
    setProject([]);
    setWhen("any");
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

  const filtered = agents.length > 0 || project.length > 0 || when !== "any";

  return (
    <div className="flex h-full flex-col">
      <ViewHeader
        title={t("history.title")}
        subtitle={
          flash ? (
            <span role="status" className="rise text-primary-ink">
              {flash}
            </span>
          ) : show === "sessions" || firstScanFailed ? (
            subtitle
          ) : (
            (activitySummary ?? t("history.reading"))
          )
        }
      >
        <IconButton label={t("history.scanAgain")} onClick={refresh} busy={loading} size="md">
          <Icon.Refresh />
        </IconButton>
      </ViewHeader>

      <div className="px-[var(--view-pad)]">
        <TabBar<Show>
          label={t("history.show.label")}
          value={show}
          onChange={changeShow}
          tabs={[
            { value: "sessions", label: t("history.show.sessions"), title: t("history.show.sessionsTitle"), count: data ? rows.length : undefined },
            { value: "prompts", label: t("history.show.prompts"), title: t("history.show.promptsTitle") },
            { value: "commands", label: t("history.show.commands"), title: t("history.show.commandsTitle") },
            { value: "files", label: t("history.show.files"), title: t("history.show.filesTitle") },
          ]}
        />
        {error !== null && (
          <Notice
            tone="destructive"
            className="mt-3 [overflow-wrap:anywhere]"
            action={
              <Button size="sm" variant="secondary" onClick={refresh}>
                {t("common.retry")}
              </Button>
            }
          >
            {error}
          </Notice>
        )}
      </div>

      {show !== "sessions" ? (
        <ActivityPanel
          kind={show}
          active={active}
          scannedAt={data?.scanned_at_ms}
          firstScanFailed={firstScanFailed}
          onOpenSession={openSession}
          onSummary={setActivitySummary}
        />
      ) : (
        <>
          <div className="flex flex-col gap-2.5 px-[var(--view-pad)] pt-3 pb-2">
            <TextInput
              type="search"
              value={query}
              onChange={setQuery}
              label={t("history.search.label")}
              placeholder={t("history.search.placeholder")}
              icon={<Icon.Search />}
              trailing={<Kbd>{keys("⌘F")}</Kbd>}
              inputRef={input}
            />
            <div className="flex flex-wrap items-center gap-1.5">
              <PillMenu
                label={t("history.agent")}
                summary={agents.length === 1 ? (agents[0] ?? null) : t("history.filter.agents", { count: agents.length })}
                options={agentOptions}
                selected={agents}
                onChange={setAgents}
                multiple
                allLabel={t("history.activity.allAgents")}
              />
              <PillMenu
                label={t("history.activity.project")}
                summary={project[0] ?? null}
                options={projectOptions}
                selected={project}
                onChange={setProject}
                allLabel={t("history.activity.allProjects")}
                width={280}
              />
              <PillMenu
                label={t("history.when.label")}
                summary={whenOptions.find((o) => o.value === when)?.label ?? null}
                options={whenOptions}
                selected={when === "any" ? [] : [when]}
                onChange={(v) => setWhen((v[0] as When | undefined) ?? "any")}
                allLabel={t("history.when.any")}
                width={200}
              />
              {filtered && (
                <Button
                  size="xs"
                  onClick={() => {
                    setAgents([]);
                    setProject([]);
                    setWhen("any");
                  }}
                >
                  {t("history.filter.clear")}
                </Button>
              )}
              <span className="flex-1" />
              <Segmented<Group>
                label={t("history.group.label")}
                size="sm"
                value={group}
                onChange={setGroup}
                options={[
                  { value: "day", label: t("history.group.day") },
                  { value: "project", label: t("history.group.project") },
                ]}
              />
            </div>
          </div>

          <main className="scroll @container flex-1 overflow-y-auto px-[var(--view-pad)] pt-1 pb-4">
            {hits && content.status === "done" && (
              <Notice
                tone="primary"
                icon={<Icon.Search />}
                className="mb-3"
                action={
                  <Button size="xs" onClick={() => setQuery("")}>
                    {t("history.search.clear")}
                  </Button>
                }
              >
                {t("history.search.banner", { count: hits.size, query: content.query })}
              </Notice>
            )}
            {!data ? (
              loading && <SkeletonRows count={6} />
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
                {groups.map((g) => (
                  <GroupBlock key={g.key} group={g}>
                    {g.rows.map((r) => (
                      <SessionItem
                        key={r.key}
                        row={r}
                        byProject={group === "project"}
                        hit={hits?.get(r.key) ?? null}
                        open={open === r.key}
                        onToggle={() => setOpen((k) => (k === r.key ? null : r.key))}
                        onCopy={copy}
                        onFlash={setFlash}
                      />
                    ))}
                  </GroupBlock>
                ))}
                <Footnotes durationMs={data.duration_ms} notes={data.notes} />
              </>
            )}
          </main>
        </>
      )}
    </div>
  );
}

type Translate = ReturnType<typeof useT>["t"];

/** Sessions in local days, newest first; sessions without a time go last. */
function byDay(rows: SessionRow[], now: number, lang: string, t: Translate): DayGroup[] {
  const today = startOfDay(now || Date.now());
  const map = new Map<number, SessionRow[]>();
  const undated: SessionRow[] = [];
  for (const r of rows) {
    const ms = r.session.modified_ms;
    if (ms === null) undated.push(r);
    else {
      const day = startOfDay(ms);
      map.set(day, [...(map.get(day) ?? []), r]);
    }
  }
  const sameYear = (ms: number) => new Date(ms).getFullYear() === new Date(today).getFullYear();
  const dateLabel = (ms: number) =>
    new Intl.DateTimeFormat(lang, sameYear(ms) ? { day: "numeric", month: "short" } : { day: "numeric", month: "short", year: "numeric" }).format(ms);
  const out: DayGroup[] = [...map.entries()]
    .sort((a, b) => b[0] - a[0])
    .map(([day, list]) => {
      const sorted = [...list].sort((a, b) => (b.session.modified_ms ?? 0) - (a.session.modified_ms ?? 0));
      const hours = new Array<number>(24).fill(0);
      for (const r of sorted) {
        const h = new Date(r.session.modified_ms ?? day).getHours();
        hours[h] = (hours[h] ?? 0) + 1;
      }
      const diff = Math.round((today - day) / DAY_MS);
      const title =
        diff === 0
          ? t("history.day.today")
          : diff === 1
            ? t("history.day.yesterday")
            : diff > 1 && diff < 7
              ? new Intl.DateTimeFormat(lang, { weekday: "long" }).format(day)
              : dateLabel(day);
      return {
        key: String(day),
        title,
        date: diff >= 0 && diff < 7 ? dateLabel(day) : null,
        rows: sorted,
        hours,
        current: diff === 0 ? new Date(now || Date.now()).getHours() : undefined,
      };
    });
  if (undated.length > 0) out.push({ key: "undated", title: t("history.day.undated"), date: null, rows: undated, hours: null });
  return out;
}

/** Sessions per project, the most recently active project first. */
function byProject(rows: SessionRow[]): DayGroup[] {
  const map = new Map<string, SessionRow[]>();
  for (const r of rows) map.set(r.display.project, [...(map.get(r.display.project) ?? []), r]);
  return [...map.entries()].map(([project, list]) => ({ key: `p:${project}`, title: project, date: null, rows: list, hours: null }));
}

/** A group's sticky head (title, date, sessions and tokens, the 24-hour strip) and its rows on the time rail. */
function GroupBlock({ group, children }: { group: DayGroup; children: ReactNode }) {
  const { t, lang } = useT();
  const tokens = group.rows.reduce((s, r) => s + totalTokens(r), 0);
  return (
    <section className="mb-3" aria-label={group.title}>
      <div className="sticky top-0 z-[2] -mx-1 flex flex-wrap items-center gap-x-3 gap-y-1 bg-background/92 px-1 pt-2 pb-2 backdrop-blur-sm">
        <h2 className="flex min-w-0 items-baseline gap-2">
          <span className="truncate text-title font-strong tracking-[-0.01em] text-foreground">{group.title}</span>
          {group.date && <span className="shrink-0 text-meta text-muted-foreground">{group.date}</span>}
        </h2>
        <span className="tnum text-fine text-muted-foreground">
          {t("history.day.summary", { count: group.rows.length, tokens: fmtTok(tokens, lang) })}
        </span>
        <span className="flex-1" />
        {group.hours && (
          <span className="hidden items-center gap-2 @[560px]:flex">
            <DayStrip counts={group.hours} current={group.current} label={t("history.day.strip")} />
          </span>
        )}
      </div>
      <ul className="flex flex-col">{children}</ul>
    </section>
  );
}

function SessionItem({
  row,
  byProject,
  hit,
  open,
  onToggle,
  onCopy,
  onFlash,
}: {
  row: SessionRow;
  byProject: boolean;
  hit: SearchRow | null;
  open: boolean;
  onToggle: () => void;
  onCopy: (text: string, message: string) => void;
  onFlash: (message: string) => void;
}) {
  const { t, lang } = useT();
  const d = row.display;
  const s = row.session;
  const [exporting, setExporting] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const save = (redact: boolean) => {
    setConfirm(false);
    setExporting(true);
    void exportSession(row.key, redact)
      .then((r) => onFlash(r.message))
      .catch((e: unknown) => onFlash(String(e)))
      .finally(() => setExporting(false));
  };
  const ms = s.modified_ms;
  const time =
    ms === null
      ? "—"
      : new Intl.DateTimeFormat(lang, byProject ? { day: "numeric", month: "short" } : { hour: "2-digit", minute: "2-digit" }).format(ms);
  const color = vendorColor(agentId(s.agent));
  const exportItems: MenuItem[] = [
    { id: "md", label: t("history.export.markdown"), icon: <Icon.Download />, onSelect: () => save(true) },
    { id: "raw", label: t("history.export.unmaskedMenu"), danger: true, onSelect: () => setConfirm(true) },
    ...(d.resume
      ? (["separator", { id: "resume", label: t("history.export.copyResume"), icon: <Icon.Copy />, onSelect: () => onCopy(d.resume ?? "", t("history.copied.resume")) }] as MenuItem[])
      : []),
  ];

  return (
    <li data-session-key={row.key} className="grid grid-cols-[44px_14px_minmax(0,1fr)] gap-x-2">
      <span className="tnum pt-[13px] text-right font-mono text-fine text-muted-foreground" title={s.last_activity_at ?? undefined}>
        {time}
      </span>
      <span aria-hidden className="relative">
        <span className="absolute top-0 bottom-0 left-1/2 w-px -translate-x-1/2 bg-border" />
        <span className="absolute top-[16px] left-1/2 h-2 w-2 -translate-x-1/2 rounded-full shadow-[0_0_0_3px_var(--background)]" style={{ background: color }} />
      </span>
      <div className={`card-flat mb-2 min-w-0 ${open ? "card-chosen" : ""}`}>
        <button
          type="button"
          onClick={onToggle}
          aria-expanded={open}
          className="flex w-full min-w-0 items-start gap-3 rounded-lg px-3 py-2.5 text-left transition-colors duration-150 hover:bg-muted/60"
        >
          <span className="min-w-0 flex-1">
            <span className="flex min-w-0 items-center gap-1.5">
              <span
                className={`truncate text-title font-medium ${d.untitled ? "text-muted-foreground" : d.from_prompt ? "text-soft-foreground" : "text-foreground"}`}
                title={d.title}
              >
                {d.from_prompt ? `“${d.title}”` : d.title}
              </span>
              {d.tags.map((tag) => (
                <Badge key={tag} tone="neutral">
                  {tag}
                </Badge>
              ))}
            </span>
            <span className="mt-0.5 flex min-w-0 items-center gap-1.5 text-meta text-muted-foreground">
              <VendorDot agent={agentId(s.agent)} />
              <span className="shrink-0 text-soft-foreground">{d.agent}</span>
              <span className="truncate">
                {byProject ? "" : ` · ${d.project}`}
                {s.git_branch ? ` · ⎇ ${s.git_branch}` : ""}
                {d.models ? ` · ${d.models}` : ""}
                {hit ? ` · ${hit.matches}` : ""}
              </span>
            </span>
            {hit?.snippets.map((sn, i) => <Snippet key={i} snippet={sn} />)}
          </span>
          <span className="tnum hidden shrink-0 pt-0.5 font-mono text-fine text-muted-foreground @[640px]:inline">{t("history.row.turns", { count: s.turns })}</span>
          <span className="tnum shrink-0 pt-0.5 font-mono text-fine text-soft-foreground" title={t("history.col.tokens")}>
            {d.tokens}
          </span>
          <span className="tnum hidden w-[60px] shrink-0 pt-0.5 text-right font-mono text-fine text-muted-foreground @[520px]:inline" title={t("history.col.size")}>
            {d.size}
          </span>
          <span aria-hidden className={`shrink-0 pt-0.5 text-muted-foreground transition-transform duration-150 ${open ? "rotate-90" : ""}`}>
            <Icon.ChevronRight />
          </span>
        </button>

        {open && (
          <div className="rise mx-3 mb-3 grid grid-cols-[88px_minmax(0,1fr)] gap-x-3 gap-y-1.5 rounded-md bg-muted px-3 py-2.5 text-meta">
            {d.prompt && (
              <>
                <Term>{t("history.row.asked")}</Term>
                <span className="line-clamp-3 text-soft-foreground">{d.prompt}</span>
              </>
            )}
            <Term>{t("history.row.id")}</Term>
            <span className="flex min-w-0 items-center gap-2">
              <span className="tnum truncate font-mono text-soft-foreground">{s.id}</span>
              <Button size="xs" icon={<Icon.Copy />} onClick={() => onCopy(s.id, t("history.copied.sessionId"))}>
                {t("history.copy")}
              </Button>
            </span>
            {d.resume && (
              <>
                <Term>{t("history.row.resume")}</Term>
                <span className="flex min-w-0 items-center gap-2">
                  <code className="truncate rounded-xs bg-background px-1.5 py-px font-mono text-soft-foreground">{d.resume}</code>
                  <Button size="xs" icon={<Icon.Copy />} onClick={() => onCopy(d.resume ?? "", t("history.copied.resume"))}>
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
                  <SplitButton icon={<Icon.Download />} onClick={() => save(true)} items={exportItems} menuLabel={t("history.export.more")} busy={exporting}>
                    {exporting ? t("history.export.saving") : t("history.export.markdown")}
                  </SplitButton>
                  <span className="text-muted-foreground">{t("history.export.note")}</span>
                </span>
              </>
            )}
          </div>
        )}
      </div>
      {confirm && <UnmaskedDialog row={row} onMasked={() => save(true)} onUnmasked={() => save(false)} onCancel={() => setConfirm(false)} />}
    </li>
  );
}

/**
 * Asked before a session is saved without masking: what that keeps, where it lands, and
 * the safer choice. Cancel holds the focus; "Save masked instead" runs the default export.
 */
function UnmaskedDialog({ row, onMasked, onUnmasked, onCancel }: { row: SessionRow; onMasked: () => void; onUnmasked: () => void; onCancel: () => void }) {
  const { t } = useT();
  const cancel = useRef<HTMLButtonElement>(null);
  const d = row.display;
  return (
    <Dialog
      title={t("history.unmasked.title")}
      description={[d.title, d.agent, d.size].join(" · ")}
      icon={<Icon.Shield />}
      tone="destructive"
      role="alertdialog"
      onClose={onCancel}
      initialFocus={cancel}
      note={
        <Button variant="ghost" icon={<Icon.Shield />} onClick={onMasked}>
          {t("history.unmasked.masked")}
        </Button>
      }
      footer={
        <>
          <Button variant="ghost" onClick={onCancel} buttonRef={cancel}>
            {t("common.cancel")}
          </Button>
          <Button variant="destructive-solid" onClick={onUnmasked}>
            {t("history.unmasked.confirm")}
          </Button>
        </>
      }
    >
      <p className="text-body text-soft-foreground [text-wrap:pretty]">{t("history.unmasked.body")}</p>
      <p className="text-meta text-muted-foreground [text-wrap:pretty]">{t("history.unmasked.safer")}</p>
    </Dialog>
  );
}

/** `You: …before **match** after…` under a card that matched by content. */
function Snippet({ snippet }: { snippet: SnippetLine }) {
  return (
    <span className="mt-0.5 block truncate text-meta text-soft-foreground">
      <span className="text-muted-foreground">{snippet.who}: </span>
      {snippet.before}
      <mark className="rounded-xs bg-primary/25 px-px text-foreground">{snippet.matched}</mark>
      {snippet.after}
    </span>
  );
}

function Term({ children }: { children: ReactNode }) {
  return <span className="pt-px text-ui text-muted-foreground">{children}</span>;
}
