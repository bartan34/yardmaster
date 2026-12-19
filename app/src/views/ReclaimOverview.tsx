import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { GroupIcon, GroupTile } from "../components/groups";
import { Icon } from "../components/icons";
import { Button, IconButton, Segmented, TextInput } from "../components/ui";
import { useT } from "../i18n";
import type { DrillRow, GroupView, ReclaimResult, SpaceClass, SpacePayload, Suggestion, TargetRow } from "../types";
import { classFill, ClassMark, ClassTag, CleanDialog } from "./ReclaimClean";
import { ReclaimGrowth, ReclaimMap } from "./ReclaimGrowth";
import { ReclaimMakeRoom } from "./ReclaimMakeRoom";
import { TargetLine } from "./ReclaimRows";
import type { ReclaimPage } from "./ReclaimView";

type Order = "group" | "size";
type ClassFilter = "all" | SpaceClass;
type DrillKind = "free" | "safe" | "review";

/**
 * Reclaim's first page (Ledger): the disk, the four numbers that open into their parts,
 * making room, suggestions, the map, growth, and every place in one ledger. Cleaning
 * from here always opens the preview dialog first.
 */
export function ReclaimOverview({
  space,
  busy,
  onPage,
  onQuick,
  onDone,
}: {
  space: SpacePayload;
  busy: boolean;
  onPage: (page: ReclaimPage) => void;
  /** Opens Quick clean's preview (it lives with the view's header). */
  onQuick: () => void;
  /** A clean finished: the view shows the result and measures again. */
  onDone: (result: ReclaimResult) => void;
}) {
  const { t } = useT();
  const [order, setOrder] = useState<Order>("group");
  const [cls, setCls] = useState<ClassFilter>("all");
  const [query, setQuery] = useState("");
  const [clean, setClean] = useState<{ id: string; name: string } | null>(null);
  const [drill, setDrill] = useState<DrillKind | null>(null);

  const open = (id: string) => onPage({ kind: "target", id });
  const openGroup = (id: string) => onPage({ kind: "group", id });
  const toggleDrill = (k: DrillKind) => setDrill(drill === k ? null : k);

  const all = space.groups.flatMap((g) => g.targets);
  const nameOf = (id: string) => all.find((row) => row.id === id)?.name ?? id;
  const cleanOne = (id: string) => setClean({ id, name: nameOf(id) });
  const needle = query.trim().toLowerCase();
  const shows = (row: TargetRow) => (cls === "all" || row.class === cls) && (needle === "" || row.name.toLowerCase().includes(needle));
  const count = (c: ClassFilter) => all.filter((row) => c === "all" || row.class === c).length;
  const shownGroups = space.groups.map((g) => ({ ...g, targets: g.targets.filter(shows) })).filter((g) => g.targets.length > 0);
  const bySize = all.filter(shows).sort((a, b) => b.bytes - a.bytes);

  return (
    <>
      <Hero space={space} busy={busy} />

      <div className="grid grid-cols-4 gap-2.5 @max-[700px]/reclaim:grid-cols-2">
        <Tile
          head={<span className="text-meta text-muted-foreground">{t("reclaim.overview.freeNow")}</span>}
          value={space.disk?.free ?? "–"}
          detail={drill === "free" ? t("reclaim.overview.hideFills") : t("reclaim.overview.whatFills")}
          active={drill === "free"}
          onClick={() => toggleDrill("free")}
        />
        <Tile
          head={<ClassHead cls="safe" label={t("reclaim.overview.safeToClean")} />}
          value={space.safe_label}
          detail={t("reclaim.overview.safeDetail", { count: space.drill.safe.length })}
          active={drill === "safe"}
          onClick={() => toggleDrill("safe")}
        />
        <Tile
          head={<ClassHead cls="review" label={t("reclaim.overview.worthReviewing")} />}
          value={space.review_label}
          detail={t("reclaim.overview.reviewDetail", { count: space.drill.review.length })}
          active={drill === "review"}
          onClick={() => toggleDrill("review")}
        />
        <Tile
          head={
            <span className="flex items-center gap-1.5 text-meta text-muted-foreground">
              <Icon.Trash />
              {t("reclaim.overview.inTrash")}
            </span>
          }
          value={space.trash_label}
          detail={t("reclaim.overview.trashDetail")}
          active={false}
          expands={false}
          onClick={() => onPage({ kind: "trash" })}
        />
      </div>

      {drill && (
        <DrillPanel
          kind={drill}
          space={space}
          onOpen={open}
          onTrash={() => onPage({ kind: "trash" })}
          onClean={cleanOne}
          onCleanAll={onQuick}
          onClose={() => setDrill(null)}
        />
      )}

      <ReclaimMakeRoom onDone={onDone} />

      <Suggestions space={space} onOpen={open} onClean={cleanOne} />

      <ReclaimMap groups={space.groups} total={space.total_label} onOpen={open} onGroup={openGroup} />
      <ReclaimGrowth version={space.measured_at_ms} onOpen={open} />

      <section className="card flex flex-col px-2 pt-3 pb-2" aria-label={t("reclaim.overview.everything")}>
        <div className="flex flex-wrap items-center gap-2 px-2 pb-2">
          <h3 className="mr-1 text-title font-strong tracking-[-0.01em] text-foreground">{t("reclaim.overview.everything")}</h3>
          <Segmented
            size="sm"
            label={t("reclaim.overview.order")}
            value={order}
            options={[
              { value: "group", label: t("reclaim.overview.byGroup") },
              { value: "size", label: t("reclaim.overview.bySize") },
            ]}
            onChange={(v) => setOrder(v)}
          />
          <span className="flex-1" />
          <Segmented
            size="sm"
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
          <TextInput
            size="sm"
            type="search"
            label={t("reclaim.overview.filterLabel")}
            placeholder={t("reclaim.overview.filterPlaceholder")}
            value={query}
            onChange={setQuery}
            icon={<Icon.Search />}
            className="w-[170px] @max-[700px]/reclaim:flex-1"
          />
        </div>
        {shownGroups.length === 0 ? (
          <p className="px-2 py-3 text-meta text-muted-foreground">{t("reclaim.overview.noMatch")}</p>
        ) : order === "group" ? (
          shownGroups.map((g) => <GroupBlock key={g.id} g={g} version={space.measured_at_ms} onOpen={open} onGroup={openGroup} />)
        ) : (
          <ul className="flex flex-col">
            {bySize.map((row) => (
              <TargetLine key={row.id} t={row} version={space.measured_at_ms} onOpen={open} />
            ))}
          </ul>
        )}
      </section>

      {clean && (
        <CleanDialog
          selection={{ kind: "safe", targets: [clean.id] }}
          context={clean.name}
          onClose={() => setClean(null)}
          onDone={(r) => {
            setClean(null);
            onDone(r);
          }}
        />
      )}
    </>
  );
}

/** The disk: free space as the hero figure, the sentence from Rust, the bar with words under every colour. */
function Hero({ space, busy }: { space: SpacePayload; busy: boolean }) {
  const { t } = useT();
  const d = space.disk;
  return (
    <section className="card flex flex-col gap-3 px-[18px] pt-[18px] pb-4" aria-label={t("reclaim.overview.disk")} aria-busy={busy || undefined}>
      <div className="flex flex-wrap items-end gap-x-5 gap-y-2">
        {d && (
          <div className="min-w-0">
            <p className="truncate text-meta text-muted-foreground" title={d.name}>
              {d.name}
            </p>
            <p className="flex items-baseline gap-1.5">
              <span className={`numeral text-hero leading-none ${d.low ? "text-warning-ink" : "text-foreground"}`}>{d.free}</span>
              <span className="text-meta font-medium text-muted-foreground">{t("reclaim.overview.freeOf", { total: d.total_label })}</span>
            </p>
          </div>
        )}
        <p className="min-w-[240px] flex-1 text-ui text-soft-foreground [text-wrap:pretty]">
          {d?.low && <span className="mr-1.5 font-medium text-warning-ink">{t("reclaim.overview.low")}</span>}
          {space.summary}
        </p>
      </div>
      <DiskBar space={space} />
      {(space.trash_note || space.freed.line) && (
        <div className="flex flex-wrap gap-x-5 gap-y-1 text-meta text-muted-foreground">
          {space.trash_note && (
            <span className="inline-flex items-center gap-1.5 [text-wrap:pretty]">
              <Icon.Trash />
              {space.trash_note}
            </span>
          )}
          {space.freed.line && (
            <span className="tnum inline-flex items-center gap-1.5">
              <Icon.Check />
              {space.freed.line}
            </span>
          )}
        </div>
      )}
    </section>
  );
}

function DiskBar({ space }: { space: SpacePayload }) {
  const { t } = useT();
  const d = space.disk;
  if (!d) return null;
  const pct = (bytes: number) => `${Math.max(0, Math.min(1, bytes / d.total)) * 100}%`;
  const used = d.total - d.available;
  const rest = Math.max(0, used - space.safe - space.review - space.elsewhere);
  const legend: { label: string; value?: string; mark: ReactNode }[] = [
    { label: t("reclaim.overview.everythingElse"), mark: <span aria-hidden className="size-2 rounded-[1.5px] bg-muted-foreground/45" /> },
    { label: t("reclaim.growth.elsewhere"), value: space.elsewhere_label, mark: <ClassMark cls="elsewhere" /> },
    { label: t("reclaim.growth.review"), value: space.review_label, mark: <ClassMark cls="review" /> },
    { label: t("reclaim.overview.safeToRemove"), value: space.safe_label, mark: <ClassMark cls="safe" /> },
    { label: t("reclaim.overview.free"), value: d.free, mark: <span aria-hidden className="size-2 rounded-[1.5px] shadow-[inset_0_0_0_1px_var(--muted-foreground)] opacity-60" /> },
  ];
  return (
    <div>
      <div
        className="flex h-3 gap-px overflow-hidden rounded-full bg-muted"
        role="img"
        aria-label={t("reclaim.overview.diskLabel", { free: d.free_label, total: d.total_label })}
      >
        <span className="h-full bg-muted-foreground/45" style={{ width: pct(rest) }} />
        <span className={`h-full ${classFill("elsewhere")}`} style={{ width: pct(space.elsewhere) }} />
        <span className={`h-full ${classFill("review")}`} style={{ width: pct(space.review) }} />
        <span className={`h-full ${classFill("safe")}`} style={{ width: pct(space.safe) }} />
      </div>
      <ul className="flex flex-wrap gap-x-4 gap-y-1 pt-2">
        {legend.map((l) => (
          <li key={l.label} className="flex items-center gap-1.5 text-fine text-muted-foreground">
            {l.mark}
            {l.label}
            {l.value && <span className="tnum font-mono text-soft-foreground">{l.value}</span>}
          </li>
        ))}
      </ul>
    </div>
  );
}

/** A class's shape beside its word, as a tile's head. */
function ClassHead({ cls, label }: { cls: SpaceClass; label: string }) {
  return (
    <span className="flex items-center gap-1.5 text-meta text-muted-foreground">
      <ClassMark cls={cls} />
      {label}
    </span>
  );
}

/** One of the four numbers: a card that opens its parts below the row (or a page). */
function Tile({
  head,
  value,
  detail,
  active,
  expands = true,
  onClick,
}: {
  head: ReactNode;
  value: string;
  detail: string;
  active: boolean;
  /** Opens a panel under the row (`aria-expanded`); false when it opens a page. */
  expands?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      aria-expanded={expands ? active : undefined}
      onClick={onClick}
      className={`lift card flex min-w-0 flex-col gap-1 px-4 py-3.5 text-left ${active ? "card-chosen" : ""}`}
    >
      {head}
      <span className="numeral truncate text-figure text-foreground">{value}</span>
      <span className="truncate text-meta text-muted-foreground">{detail}</span>
    </button>
  );
}

/**
 * What stands behind one overview number, from `space.drill`. Safe rows clean through
 * the preview dialog (that target's safe items); review rows open the target's page,
 * where the user picks items; the Trash row opens the Trash.
 */
function DrillPanel({
  kind,
  space,
  onOpen,
  onTrash,
  onClean,
  onCleanAll,
  onClose,
}: {
  kind: DrillKind;
  space: SpacePayload;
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
    <section className="rise card -mt-1.5 flex flex-col gap-2 px-3.5 pt-3 pb-2.5" aria-label={title[kind]}>
      <div className="flex items-center gap-2.5">
        {kind === "free" ? (
          <h3 className="text-meta font-medium text-foreground">{title[kind]}</h3>
        ) : (
          <h3 className="text-meta font-medium text-foreground">
            <ClassHead cls={kind} label={title[kind]} />
          </h3>
        )}
        <span className="min-w-0 flex-1 truncate text-meta text-muted-foreground" title={note[kind]}>
          {note[kind]}
        </span>
        {kind === "safe" && space.quick_clean && (
          <Button size="sm" variant="primary" onClick={onCleanAll}>
            {space.quick_clean}
          </Button>
        )}
        <IconButton label={t("reclaim.overview.close")} onClick={onClose}>
          <Icon.Close />
        </IconButton>
      </div>
      {rows.length === 0 ? (
        <p className="py-1 text-meta text-muted-foreground">{t("reclaim.overview.nothingNow")}</p>
      ) : (
        <ul className="-mx-1.5 flex flex-col">
          {rows.map((r) => (
            <li key={r.target ?? r.label}>
              <DrillLine r={r} kind={kind} onOpen={onOpen} onTrash={onTrash} onClean={onClean} />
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
        <span className="block truncate text-ui text-foreground" title={r.label}>
          {r.label}
        </span>
        <span className="block truncate text-fine text-muted-foreground" title={r.meta}>
          {r.meta}
        </span>
      </span>
      <span className="h-1.5 w-[clamp(60px,18%,140px)] shrink-0 overflow-hidden rounded-full bg-muted" aria-hidden>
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
          className="flex min-w-0 flex-1 items-center gap-3 rounded-md px-1.5 py-1.5 text-left transition-colors duration-[var(--dur)] ease-out-quick hover:bg-accent"
        >
          {body}
        </button>
      ) : (
        <div className="flex min-w-0 flex-1 items-center gap-3 px-1.5 py-1.5">{body}</div>
      )}
      {r.cleanable && target !== null && (
        <Button size="xs" variant="soft" onClick={() => onClean(target)}>
          {t("reclaim.overview.clean")}
        </Button>
      )}
      {kind === "review" && target !== null && (
        <Button size="xs" variant="secondary" onClick={() => onOpen(target)}>
          {t("reclaim.room.review")}
        </Button>
      )}
    </div>
  );
}

/** One group in Everything: a header that folds its targets and opens its page, and the targets as rows. */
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
      <div className="flex items-center gap-2 pt-2.5 pr-2 pb-1">
        <button
          type="button"
          aria-expanded={open}
          aria-label={t(open ? "reclaim.list.fold" : "reclaim.list.unfold", { name: g.label })}
          onClick={() => setOpen(!open)}
          className="grid size-7 shrink-0 place-items-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
        >
          <span className={`inline-flex scale-75 transition-transform duration-[var(--dur)] ease-out-quick ${open ? "" : "-rotate-90"}`}>
            <Icon.Chevron open />
          </span>
        </button>
        <GroupIcon id={g.id} />
        <button
          type="button"
          onClick={() => onGroup(g.id)}
          className="min-w-0 truncate rounded-xs text-meta font-medium text-soft-foreground hover:text-foreground hover:underline"
        >
          {g.label}
        </button>
        <span className="flex-1" />
        {!open && <span className="text-fine text-muted-foreground">{t("reclaim.group.places", { count: g.targets.length })}</span>}
        <span className="tnum font-mono text-fine text-muted-foreground">{g.size}</span>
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

const SUGGEST_CARD_W = 248;

/**
 * Suggestions, ranked in Rust: a row of cards that scrolls sideways (arrows, trackpad,
 * or keyboard focus). A safe one opens the preview of that target's safe items; a review
 * or owner one opens the target's page, where the user picks or previews.
 */
function Suggestions({ space, onOpen, onClean }: { space: SpacePayload; onOpen: (id: string) => void; onClean: (id: string) => void }) {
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
  const step = (dir: 1 | -1) => row.current?.scrollBy({ left: dir * (SUGGEST_CARD_W + 10), behavior: "smooth" });
  return (
    <section className="flex flex-col gap-2" aria-label={t("reclaim.overview.suggestions")}>
      <div className="flex items-center gap-2 px-0.5">
        <h3 className="text-title font-strong tracking-[-0.01em] text-foreground">{t("reclaim.overview.suggestions")}</h3>
        <span className="min-w-0 flex-1 truncate text-meta text-muted-foreground">{t("reclaim.overview.suggestionsHint")}</span>
        {list.length > 1 && (
          <span className="flex items-center gap-0.5">
            <IconButton label={t("reclaim.overview.prevSuggestions")} disabled={edge.start} onClick={() => step(-1)}>
              <Icon.ChevronLeft />
            </IconButton>
            <IconButton label={t("reclaim.overview.nextSuggestions")} disabled={edge.end} onClick={() => step(1)}>
              <Icon.ChevronRight />
            </IconButton>
          </span>
        )}
      </div>
      <ul ref={row} onScroll={measure} className="scroll -mx-1 flex snap-x snap-mandatory gap-2.5 overflow-x-auto px-1 pt-0.5 pb-2">
        {list.map((s) => (
          <li key={s.target.id} className="snap-start" style={{ flex: `0 0 ${SUGGEST_CARD_W}px` }}>
            <SuggestionCard s={s} onOpen={onOpen} onClean={onClean} />
          </li>
        ))}
      </ul>
    </section>
  );
}

function SuggestionCard({ s, onOpen, onClean }: { s: Suggestion; onOpen: (id: string) => void; onClean: (id: string) => void }) {
  const { t: tx } = useT();
  const t = s.target;
  return (
    <article className="card-flat flex h-full min-h-[148px] flex-col gap-1.5 px-3.5 py-3">
      <div className="flex items-center gap-2">
        <GroupTile id={t.group} size="sm" />
        <span className="min-w-0 flex-1 truncate text-ui font-medium text-foreground" title={t.name}>
          {t.name}
        </span>
      </div>
      <div className="flex items-center gap-2">
        <span className="tnum min-w-0 truncate font-mono text-title text-foreground" title={s.headline}>
          {s.headline}
        </span>
        <span className="flex-1" />
        <ClassTag cls={t.class} label={t.class_label} />
      </div>
      <div className="flex flex-1 flex-col gap-0.5 text-meta text-muted-foreground [text-wrap:pretty]">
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
            <Button size="xs" variant="soft" onClick={() => onClean(t.id)}>
              {tx("reclaim.overview.moveToTrash")}
            </Button>
            <Button size="xs" variant="ghost" onClick={() => onOpen(t.id)}>
              {tx("reclaim.overview.show")}
            </Button>
          </>
        ) : (
          <Button size="xs" variant="secondary" onClick={() => onOpen(t.id)}>
            {s.action === "review" ? tx("reclaim.overview.reviewItems") : tx("reclaim.overview.showCommand")}
          </Button>
        )}
      </div>
    </article>
  );
}
