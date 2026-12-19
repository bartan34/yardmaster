import { useEffect, useState } from "react";
import { Icon } from "../components/icons";
import { Badge, SkeletonRows } from "../components/ui";
import { useT } from "../i18n";
import { spaceTarget } from "../lib/ipc";
import type { ItemRow, TargetDetail, TargetRow } from "../types";
import { ClassTag } from "./ReclaimClean";

/** Items shown when a target row opens; the rest are on its page. */
const PEEK = 6;

/**
 * One target as a row that opens in place: its largest items (each with every path
 * that moves with it), loaded from `spaceTarget` on first open. Only reads; cleaning
 * happens on the target's page or through a `CleanDialog`.
 */
export function TargetLine({
  t,
  version,
  onOpen,
}: {
  t: TargetRow;
  /** Changes when the scan changes, so an open row loads again. */
  version: number;
  onOpen: (id: string) => void;
}) {
  const { t: tx } = useT();
  const [open, setOpen] = useState(false);
  return (
    <li>
      <div className="flex min-h-10 w-full items-center rounded-md transition-colors duration-[var(--dur)] ease-out-quick hover:bg-accent">
        <button
          type="button"
          aria-expanded={open}
          aria-label={tx(open ? "reclaim.rows.hide" : "reclaim.rows.show", { name: t.name })}
          onClick={() => setOpen(!open)}
          className="grid h-10 w-7 shrink-0 place-items-center rounded-md text-muted-foreground hover:text-foreground"
        >
          <span className={`inline-flex scale-75 transition-transform duration-[var(--dur)] ease-out-quick ${open ? "" : "-rotate-90"}`}>
            <Icon.Chevron open />
          </span>
        </button>
        <button type="button" onClick={() => onOpen(t.id)} className="flex min-w-0 flex-1 items-center gap-3 py-1 pr-2 text-left">
          <span className="min-w-0 flex-1">
            <span className="flex items-baseline gap-2">
              <span className="truncate text-ui text-foreground" title={t.name}>
                {t.name}
              </span>
              {t.via && <ViaTag via={t.via} />}
            </span>
            <span className="block truncate text-fine text-muted-foreground" title={t.meta}>
              {t.meta}
            </span>
          </span>
          <span className="w-[150px] shrink-0 @max-[700px]/reclaim:w-auto">
            <ClassTag cls={t.class} label={t.class_label} />
          </span>
          <span className="tnum w-[72px] shrink-0 text-right font-mono text-meta text-foreground">{t.size}</span>
          <span aria-hidden className="inline-flex shrink-0 scale-90 text-muted-foreground">
            <Icon.ChevronRight />
          </span>
        </button>
      </div>
      {open && (
        <div className="mr-2 mb-1.5 ml-7">
          <Peek id={t.id} version={version} onOpen={onOpen} />
        </div>
      )}
    </li>
  );
}

/**
 * A target's largest items, read from `spaceTarget` (only reads), on a muted inset with
 * a link to the rest on its page. `limit` items at most.
 */
export function Peek({
  id,
  version,
  onOpen,
  limit = PEEK,
}: {
  id: string;
  version: number;
  onOpen: (id: string) => void;
  limit?: number;
}) {
  const { t } = useT();
  const [detail, setDetail] = useState<TargetDetail | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    spaceTarget(id)
      .then((d) => {
        if (!cancelled) {
          setDetail(d);
          setError(null);
        }
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [id, version]);

  if (error) return <p className="text-fine text-destructive-ink [text-wrap:pretty]">{error}</p>;
  if (!detail) {
    return (
      <div className="rounded-md bg-muted px-2 py-1">
        <SkeletonRows count={2} />
      </div>
    );
  }
  const rest = Math.max(0, detail.items.length - limit) + detail.more;
  if (detail.items.length === 0 && rest === 0) return null;
  return (
    <div className="flex flex-col rounded-md bg-muted px-1 py-1">
      <ul className="flex flex-col">
        {detail.items.slice(0, limit).map((item) => (
          <ItemLine key={item.path} item={item} />
        ))}
      </ul>
      {rest > 0 && (
        <button
          type="button"
          onClick={() => onOpen(id)}
          className="self-start rounded-xs px-1.5 pt-0.5 pb-0.5 text-fine text-primary-ink hover:underline"
        >
          {t("reclaim.rows.more", { count: rest })}
        </button>
      )}
    </div>
  );
}

/** One item with its paths when more than one moves together. */
function ItemLine({ item }: { item: ItemRow }) {
  return (
    <li className="py-0.5">
      <div className="flex items-baseline gap-2 px-1.5">
        <span className="min-w-0 flex-1 truncate text-fine text-soft-foreground" title={item.detail}>
          {item.label}
        </span>
        {item.note && (
          <span className="min-w-0 max-w-[45%] shrink truncate text-fine text-muted-foreground" title={item.note}>
            {item.note}
          </span>
        )}
        {item.keep && <span className="shrink-0 text-fine font-medium text-soft-foreground">{item.keep}</span>}
        <span className="shrink-0 text-fine text-muted-foreground">{item.age}</span>
        <span className="tnum w-14 shrink-0 text-right font-mono text-fine text-foreground">{item.size}</span>
      </div>
      {item.paths.length > 1 && <Paths paths={item.paths} />}
    </li>
  );
}

/** `via xcrun`: the owner's own command cleans this target, so Yardmaster hands it off. */
export function ViaTag({ via }: { via: string }) {
  const { t } = useT();
  return (
    <Badge tone="outline" mono title={t("reclaim.rows.viaTitle", { via })}>
      {t("reclaim.rows.via", { via })}
    </Badge>
  );
}

/** Every path of a multi-path item, indented under it. */
export function Paths({ paths }: { paths: string[] }) {
  return (
    <ul className="flex flex-col pl-4">
      {paths.map((p) => (
        <li key={p} className="truncate font-mono text-fine text-muted-foreground" title={p}>
          {p}
        </li>
      ))}
    </ul>
  );
}
