import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { GroupIcon } from "../components/groups";
import { Icon } from "../components/icons";
import { Button, IconButton, SectionLabel, Segmented, StatCard } from "../components/ui";
import { useT } from "../i18n";
import type { DrillRow, GroupView, ReclaimResult, SpaceClass, SpacePayload, Suggestion, TargetRow } from "../types";
import { classFill, CleanSheet, ResultNote } from "./ReclaimClean";
import { ReclaimMakeRoom } from "./ReclaimMakeRoom";
import { TargetLine } from "./ReclaimRows";
import type { ReclaimPage } from "./ReclaimView";
import { ReclaimGrowth, ReclaimMap } from "./ReclaimGrowth";
import { ViewHeader } from "./ViewHeader";

type Order = "group" | "size";
type ClassFilter = "all" | SpaceClass;
type DrillKind = "free" | "safe" | "review";
/** Where a clean preview is open: Quick clean, or one target's safe items from a suggestion or a drill row. */
type Sheet = { kind: "quick" } | { kind: "one"; id: string; from: "suggest" | "drill" } | null;

/** Reclaim's first page: the disk, what can go, suggestions, growth, the map, and every target. */
export function ReclaimOverview({
  space,
  busy,
  reload,
  onPage,
}: {
  space: SpacePayload;
  busy: boolean;
  reload: (rescan: boolean) => void;
  onPage: (page: ReclaimPage) => void;
}) {
  const { t } = useT();
  const [order, setOrder] = useState<Order>("group");
  const [cls, setCls] = useState<ClassFilter>("all");
  const [query, setQuery] = useState("");
  const [sheet, setSheet] = useState<Sheet>(null);
  const [drill, setDrill] = useState<DrillKind | null>(null);
  const [result, setResult] = useState<ReclaimResult | null>(null);

  const done = (r: ReclaimResult) => {
    setSheet(null);
    setResult(r);
    reload(false);
  };
  const open = (id: string) => onPage({ kind: "target", id });
  const openGroup = (id: string) => onPage({ kind: "group", id });
  const cleanOne = (id: string, from: "suggest" | "drill") =>
    setSheet(sheet?.kind === "one" && sheet.id === id && sheet.from === from ? null : { kind: "one", id, from });
  const sheetFor = (from: "suggest" | "drill") =>
    sheet?.kind === "one" && sheet.from === from ? (
      <CleanSheet selection={{ kind: "safe", targets: [sheet.id] }} onClose={() => setSheet(null)} onDone={done} />
    ) : null;
  const toggleDrill = (k: DrillKind) => setDrill(drill === k ? null : k);

  const all = space.groups.flatMap((g) => g.targets);
  const needle = query.trim().toLowerCase();
  const shows = (row: TargetRow) => (cls === "all" || row.class === cls) && (needle === "" || row.name.toLowerCase().includes(needle));
  const count = (c: ClassFilter) => all.filter((row) => c === "all" || row.class === c).length;
  const shownGroups = space.groups
    .map((g) => ({ ...g, targets: g.targets.filter(shows) }))
    .filter((g) => g.targets.length > 0);
  const bySize = all.filter(shows).sort((a, b) => b.bytes - a.bytes);

  return (
    <div className="flex h-full min-h-0 flex-col">
      <ViewHeader title={t("reclaim.overview.title")} subtitle={busy ? t("reclaim.overview.measuring") : space.measured}>
        <IconButton label={busy ? t("reclaim.overview.measuring") : t("reclaim.overview.measureAgain")} busy={busy} onClick={() => reload(true)}>
          <span className={busy ? "spin" : "inline-flex"}>
            <Icon.Refresh />
          </span>
        </IconButton>
        {space.quick_clean && (
          <Button variant="soft" onClick={() => setSheet(sheet?.kind === "quick" ? null : { kind: "quick" })}>
            {space.quick_clean}
          </Button>
        )}
      </ViewHeader>
      <main className="scroll flex-1 overflow-y-auto px-5 pb-5">
        {sheet?.kind === "quick" && (
          <div className="pb-3">
            <CleanSheet selection={{ kind: "safe", targets: null }} onClose={() => setSheet(null)} onDone={done} />
          </div>
        )}
        {result && (
          <div className="pb-3">
            <ResultNote result={result} onDismiss={() => setResult(null)} />
          </div>
        )}

        <DiskBar space={space} />
        <p className={`pt-2 text-body text-soft-foreground [text-wrap:pretty] ${space.trash_note ? "" : "pb-3"}`}>{space.summary}</p>
        {space.trash_note && <p className="pt-0.5 text-meta text-muted-foreground [text-wrap:pretty]">{space.trash_note}</p>}
        <p className="tnum pt-0.5 pb-3 text-meta text-muted-foreground">{space.freed.line}</p>

        <div className="grid grid-cols-4 gap-2">
          <StatCard
            label={t("reclaim.overview.freeNow")}
            value={space.disk?.free ?? "–"}
            detail={drill === "free" ? t("reclaim.overview.hideFills") : t("reclaim.overview.whatFills")}
            onOpen={() => toggleDrill("free")}
            active={drill === "free"}
          />
          <StatCard
            label={t("reclaim.overview.safeToClean")}
            value={space.safe_label}
            detail={t("reclaim.group.places", { count: space.drill.safe.length })}
            onOpen={() => toggleDrill("safe")}
            active={drill === "safe"}
          />
          <StatCard
            label={t("reclaim.overview.worthReviewing")}
            value={space.review_label}
            detail={t("reclaim.group.places", { count: space.drill.review.length })}
            onOpen={() => toggleDrill("review")}
            active={drill === "review"}
          />
          <StatCard
            label={t("reclaim.overview.inTrash")}
            value={space.trash_label}
            detail={
              <button
                type="button"
                onClick={() => onPage({ kind: "trash" })}
                className="rounded-sm text-primary-ink hover:underline"
              >
                {t("reclaim.overview.show")}
              </button>
            }
          />
        </div>

        {drill && (
          <DrillPanel
            kind={drill}
            space={space}
            sheet={sheetFor("drill")}
            sheetId={sheet?.kind === "one" && sheet.from === "drill" ? sheet.id : null}
            onOpen={open}
            onTrash={() => onPage({ kind: "trash" })}
            onClean={(id) => cleanOne(id, "drill")}
            onCleanAll={() => setSheet({ kind: "quick" })}
            onClose={() => setDrill(null)}
          />
        )}

        <ReclaimMakeRoom onDone={done} />

        <Suggestions space={space} onOpen={open} onClean={(id) => cleanOne(id, "suggest")} active={sheet?.kind === "one" && sheet.from === "suggest" ? sheet.id : null}>
          {sheetFor("suggest")}
        </Suggestions>

        <ReclaimGrowth version={space.measured_at_ms} onOpen={open} />
        <ReclaimMap groups={space.groups} onOpen={open} onGroup={openGroup} />

        <SectionLabel
          trailing={
            <Segmented
              label={t("reclaim.overview.order")}
              value={order}
              options={[
                { value: "group", label: t("reclaim.overview.byGroup") },
                { value: "size", label: t("reclaim.overview.bySize") },
              ]}
              onChange={(v) => setOrder(v)}
            />
          }
        >
          {t("reclaim.overview.everything")}
        </SectionLabel>
        <div className="flex items-center gap-2 pb-1">
          <Segmented
            label={t("reclaim.overview.filterShow")}
            value={cls}
            options={[
              { value: "all", label: t("reclaim.overview.filterAll", { count: count("all") }) },
              { value: "safe", label: t("reclaim.overview.filterSafe", { count: count("safe") }) },
              { value: "review", label: t("reclaim.overview.filterReview", { count: count("review") }) },
              { value: "elsewhere", label: t("reclaim.overview.filterElsewhere", { count: count("elsewhere") }) },
            ]}
            onChange={(v) => setCls(v)}
          />
          <input
            type="search"
            aria-label={t("reclaim.overview.filterLabel")}
            placeholder={t("reclaim.overview.filterPlaceholder")}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            className="h-7 min-w-0 flex-1 rounded-sm bg-muted px-2 text-meta text-foreground outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-primary/60"
          />
        </div>
        {shownGroups.length === 0 ? (
          <p className="py-2 text-meta text-muted-foreground">{t("reclaim.overview.noMatch")}</p>
        ) : order === "group" ? (
          shownGroups.map((g) => <GroupBlock key={g.id} g={g} version={space.measured_at_ms} onOpen={open} onGroup={openGroup} />)
        ) : (
          <ul className="flex flex-col">
            {bySize.map((row) => (
              <TargetLine key={row.id} t={row} version={space.measured_at_ms} onOpen={open} />
            ))}
          </ul>
        )}
      </main>
    </div>
  );
}

/** One group in Everything: a header that folds its targets, and the targets as rows that open. */
function GroupBlock({
  g,
  version,
  onOpen,
  onGroup,
}: {
  g: GroupView;
  version: number;
  onOpen: (id: string) => void;
  onGroup: (id: string) => void;
}) {
  const { t } = useT();
  const [open, setOpen] = useState(true);
  return (
    <section className="pb-1">
      <div className="flex items-center gap-1.5 pt-2 pb-0.5">
        <button
          type="button"
          aria-expanded={open}
          aria-label={t(open ? "reclaim.list.fold" : "reclaim.list.unfold", { name: g.label })}
          onClick={() => setOpen(!open)}
          className="grid h-6 w-6 shrink-0 place-items-center rounded-sm text-muted-foreground hover:bg-muted hover:text-foreground"
        >
          <span className={`inline-flex transition-transform duration-150 ease-out-quick ${open ? "" : "-rotate-90"}`}>
            <Icon.Chevron open />
          </span>
        </button>
        <GroupIcon id={g.id} />
        <button type="button" onClick={() => onGroup(g.id)} className="min-w-0 truncate rounded-sm text-meta font-medium text-soft-foreground hover:text-foreground hover:underline">
          {g.label}
        </button>
        <span className="flex-1" />
        {!open && <span className="text-fine text-muted-foreground">{t("reclaim.group.places", { count: g.targets.length })}</span>}
        <span className="tnum pr-2.5 font-mono text-fine text-muted-foreground">{g.size}</span>
      </div>
      {open && (
        <ul className="flex flex-col">
          {g.targets.map((row) => (
            <TargetLine key={row.id} t={row} version={version} onOpen={onOpen} />
          ))}
        </ul>
      )}
    </section>
  );
}

const SUGGEST_CARD_W = 272;

/**
 * Suggestions, ranked in Rust: a row of cards that scrolls sideways (arrows, trackpad,
 * or keyboard focus). A safe one opens the clean preview of that target's safe items; a
 * review or owner one opens the target's page, where the user picks or previews.
 */
function Suggestions({
  space,
  active,
  onOpen,
  onClean,
  children,
}: {
  space: SpacePayload;
  active: string | null;
  onOpen: (id: string) => void;
  onClean: (id: string) => void;
  children: ReactNode;
}) {
  const { t } = useT();
  const row = useRef<HTMLUListElement>(null);
  const [edge, setEdge] = useState({ start: true, end: true });
  const list = space.suggestions;

  const measure = useCallback(() => {
    const el = row.current;
    if (!el) return;
    setEdge({ start: el.scrollLeft <= 1, end: el.scrollLeft + el.clientWidth >= el.scrollWidth - 1 });
  }, []);
  useEffect(() => {
    measure();
    const el = row.current;
    if (!el) return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [measure, list.length]);

  if (list.length === 0) return null;
  const step = (dir: 1 | -1) => row.current?.scrollBy({ left: dir * (SUGGEST_CARD_W + 8), behavior: "smooth" });
  return (
    <section className="pt-1">
      <SectionLabel
        trailing={
          list.length > 1 ? (
            <span className="flex items-center gap-0.5">
              <IconButton label={t("reclaim.overview.prevSuggestions")} disabled={edge.start} onClick={() => step(-1)}>
                <Icon.ChevronLeft />
              </IconButton>
              <IconButton label={t("reclaim.overview.nextSuggestions")} disabled={edge.end} onClick={() => step(1)}>
                <Icon.ChevronRight />
              </IconButton>
            </span>
          ) : undefined
        }
      >
        {t("reclaim.overview.suggestions")}
      </SectionLabel>
      <ul
        ref={row}
        onScroll={measure}
        aria-label={t("reclaim.overview.suggestions")}
        className="scroll -mx-0.5 flex snap-x snap-mandatory gap-2 overflow-x-auto px-0.5 pb-1"
      >
        {list.map((s) => (
          <li key={s.target.id} className="snap-start" style={{ flex: `0 0 ${SUGGEST_CARD_W}px` }}>
            <SuggestionCard s={s} active={active === s.target.id} onOpen={onOpen} onClean={onClean} />
          </li>
        ))}
      </ul>
      {children && <div className="pt-1">{children}</div>}
    </section>
  );
}

function SuggestionCard({
  s,
  active,
  onOpen,
  onClean,
}: {
  s: Suggestion;
  active: boolean;
  onOpen: (id: string) => void;
  onClean: (id: string) => void;
}) {
  const { t: tx } = useT();
  const t = s.target;
  return (
    <div className={`flex h-full flex-col gap-1 rounded-md px-3 py-2.5 ${active ? "bg-primary/10" : "bg-muted"}`}>
      <div className="flex items-center gap-1.5">
        <GroupIcon id={t.group} />
        <span className="min-w-0 flex-1 truncate text-meta font-medium text-foreground" title={t.name}>
          {t.name}
        </span>
      </div>
      <span className="tnum truncate font-mono text-meta text-foreground" title={s.headline}>
        {s.headline}
      </span>
      <div className="flex flex-1 flex-col gap-0.5 text-fine text-muted-foreground [text-wrap:pretty]">
        {s.action !== "clean" && (
          <p className="line-clamp-2" title={s.why}>
            {s.why}
          </p>
        )}
        {s.after && (
          <p className="line-clamp-2" title={s.after}>
            <span className="text-soft-foreground">{tx("reclaim.overview.whenItGoes")} </span>
            {s.after}
          </p>
        )}
      </div>
      <div className="flex items-center gap-1.5 pt-0.5">
        {s.action === "clean" ? (
          <>
            <Button size="sm" variant="secondary" onClick={() => onClean(t.id)}>
              {tx("reclaim.overview.moveToTrash")}
            </Button>
            <Button size="sm" onClick={() => onOpen(t.id)}>
              {tx("reclaim.overview.show")}
            </Button>
          </>
        ) : (
          <Button size="sm" onClick={() => onOpen(t.id)}>
            {s.action === "review" ? tx("reclaim.overview.reviewItems") : tx("reclaim.overview.showCommand")}
          </Button>
        )}
      </div>
    </div>
  );
}

/**
 * What stands behind one overview number, from `space.drill`. Safe rows clean through
 * the usual preview (that target's safe items); review rows open the target's page,
 * where the user picks items; the Trash row opens the Trash.
 */
function DrillPanel({
  kind,
  space,
  sheet,
  sheetId,
  onOpen,
  onTrash,
  onClean,
  onCleanAll,
  onClose,
}: {
  kind: DrillKind;
  space: SpacePayload;
  sheet: ReactNode;
  sheetId: string | null;
  onOpen: (id: string) => void;
  onTrash: () => void;
  onClean: (id: string) => void;
  onCleanAll: () => void;
  onClose: () => void;
}) {
  const { t } = useT();
  const rows = space.drill[kind];
  const title: Record<DrillKind, string> = {
    free: t("reclaim.overview.whatFills"),
    safe: t("reclaim.overview.safeToClean"),
    review: t("reclaim.overview.worthReviewing"),
  };
  const note: Record<DrillKind, string> = {
    free: t("reclaim.overview.noteFree"),
    safe: t("reclaim.overview.noteSafe"),
    review: t("reclaim.overview.noteReview"),
  };
  return (
    <section className="rise mt-2 rounded-md bg-muted px-3 py-2.5" aria-label={title[kind]}>
      <div className="flex items-center gap-2 pb-1">
        <h3 className="text-meta font-medium text-foreground">{title[kind]}</h3>
        <span className="flex-1" />
        {kind === "safe" && space.quick_clean && (
          <Button size="sm" variant="secondary" onClick={onCleanAll}>
            {space.quick_clean}
          </Button>
        )}
        <IconButton label={t("reclaim.overview.close")} onClick={onClose}>
          <Icon.Close />
        </IconButton>
      </div>
      <p className="pb-1.5 text-fine text-muted-foreground [text-wrap:pretty]">{note[kind]}</p>
      {rows.length === 0 ? (
        <p className="py-1 text-meta text-muted-foreground">{t("reclaim.overview.nothingNow")}</p>
      ) : (
        <ul className="-mx-1 flex flex-col">
          {rows.map((r) => (
            <li key={r.target ?? r.label}>
              <DrillLine r={r} kind={kind} onOpen={onOpen} onTrash={onTrash} onClean={onClean} />
              {r.target !== null && sheetId === r.target && <div className="px-1 pb-1.5">{sheet}</div>}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function DrillLine({
  r,
  kind,
  onOpen,
  onTrash,
  onClean,
}: {
  r: DrillRow;
  kind: DrillKind;
  onOpen: (id: string) => void;
  onTrash: () => void;
  onClean: (id: string) => void;
}) {
  const { t } = useT();
  const target = r.target;
  const go = target !== null ? () => onOpen(target) : r.trash ? onTrash : null;
  const fill = kind === "free" ? "bg-muted-foreground/50" : classFill(kind);
  const body = (
    <>
      <span className="min-w-0 flex-1">
        <span className="block truncate text-meta font-medium text-foreground" title={r.label}>
          {r.label}
        </span>
        <span className="block truncate text-fine text-muted-foreground" title={r.meta}>
          {r.meta}
        </span>
      </span>
      <span className="h-1.5 w-24 shrink-0 overflow-hidden rounded-full bg-muted" aria-hidden>
        <span className={`block h-full rounded-full ${fill}`} style={{ width: `${Math.max(r.share, 0.01) * 100}%` }} />
      </span>
      <span className="tnum w-16 shrink-0 text-right font-mono text-meta text-foreground">{r.size}</span>
    </>
  );
  return (
    <div className="flex items-center gap-1.5">
      {go ? (
        <button
          type="button"
          onClick={go}
          className="flex min-w-0 flex-1 items-center gap-3 rounded-sm px-1.5 py-1.5 text-left transition-colors duration-150 ease-out-quick hover:bg-muted"
        >
          {body}
        </button>
      ) : (
        <div className="flex min-w-0 flex-1 items-center gap-3 px-1.5 py-1.5">{body}</div>
      )}
      {r.cleanable && target !== null && (
        <Button size="sm" onClick={() => onClean(target)}>
          {t("reclaim.overview.clean")}
        </Button>
      )}
      {kind === "review" && target !== null && (
        <Button size="sm" onClick={() => onOpen(target)}>
          {t("reclaim.room.review")}
        </Button>
      )}
    </div>
  );
}

function DiskBar({ space }: { space: SpacePayload }) {
  const { t } = useT();
  const d = space.disk;
  if (!d) return null;
  const pct = (bytes: number) => `${Math.max(0, Math.min(1, bytes / d.total)) * 100}%`;
  const used = d.total - d.available;
  const rest = Math.max(0, used - space.safe - space.review - space.elsewhere);
  const legend: { label: string; value?: string; swatch: string }[] = [
    { label: t("reclaim.overview.everythingElse"), swatch: "bg-muted-foreground/40" },
    { label: t("reclaim.growth.elsewhere"), value: space.elsewhere_label, swatch: classFill("elsewhere") },
    { label: t("reclaim.growth.review"), value: space.review_label, swatch: classFill("review") },
    { label: t("reclaim.overview.safeToRemove"), value: space.safe_label, swatch: classFill("safe") },
    { label: t("reclaim.overview.free"), value: d.free, swatch: "bg-accent" },
  ];
  return (
    <section className="pt-1">
      <div className="flex items-baseline gap-2">
        <span className="min-w-0 truncate text-meta text-muted-foreground" title={d.name}>
          {d.name}
        </span>
        <span className="flex-1" />
        <span className={`tnum font-mono text-figure font-semibold tracking-[-0.02em] ${d.low ? "text-level-warn" : "text-foreground"}`}>
          {d.free_label}
        </span>
        <span className="tnum font-mono text-meta text-muted-foreground">{d.total_label}</span>
      </div>
      <div className="mt-1.5 flex h-2.5 overflow-hidden rounded-full bg-muted" role="img" aria-label={t("reclaim.overview.diskLabel", { free: d.free_label, total: d.total_label })}>
        <span className="h-full bg-muted-foreground/40" style={{ width: pct(rest) }} />
        <span className={`h-full ${classFill("elsewhere")}`} style={{ width: pct(space.elsewhere) }} />
        <span className={`h-full ${classFill("review")}`} style={{ width: pct(space.review) }} />
        <span className={`h-full ${classFill("safe")}`} style={{ width: pct(space.safe) }} />
      </div>
      <ul className="flex flex-wrap gap-x-4 gap-y-0.5 pt-1.5">
        {legend.map((l) => (
          <li key={l.label} className="flex items-center gap-1.5 text-fine text-muted-foreground">
            <span aria-hidden className={`size-1.5 rounded-[1px] ${l.swatch}`} />
            {l.label}
            {l.value && <span className="tnum font-mono text-soft-foreground">{l.value}</span>}
          </li>
        ))}
      </ul>
    </section>
  );
}
