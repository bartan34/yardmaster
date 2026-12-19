import { useEffect, useState } from "react";
import { Icon } from "../components/icons";
import { Badge, SkeletonRows } from "../components/ui";
import { useT } from "../i18n";
import { spaceTarget } from "../lib/ipc";
import type { ItemRow, TargetDetail, TargetRow } from "../types";
import { classFill, ClassTag } from "./ReclaimClean";

/** Items shown when a target row opens; the rest are on its page. */
const PEEK = 6;

/**
 * One target as a row that opens in place: its largest items (each with every path
 * that moves with it), loaded from `spaceTarget` on first open. Only reads; cleaning
 * happens on the target's page or through a `CleanSheet`.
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
      <div className="group/row flex w-full items-center rounded-sm transition-colors duration-150 ease-out-quick hover:bg-muted">
        <button
          type="button"
          aria-expanded={open}
          aria-label={tx(open ? "reclaim.rows.hide" : "reclaim.rows.show", { name: t.name })}
          onClick={() => setOpen(!open)}
          className="grid h-7 w-6 shrink-0 place-items-center text-muted-foreground hover:text-foreground"
        >
          <Icon.Chevron open={open} />
        </button>
        <button
          type="button"
          onClick={() => onOpen(t.id)}
          className="flex min-w-0 flex-1 items-center gap-3 py-1.5 pr-2.5 text-left"
        >
          <span className="min-w-0 flex-1">
            <span className="flex items-baseline gap-2">
              <span className="truncate text-meta font-medium text-foreground" title={t.name}>
                {t.name}
              </span>
              <ClassTag cls={t.class} label={t.class_label} />
              {t.via && <ViaTag via={t.via} />}
            </span>
            <span className="block truncate text-fine text-muted-foreground" title={t.meta}>
              {t.meta}
            </span>
          </span>
          <span className="h-1.5 w-24 shrink-0 overflow-hidden rounded-full bg-muted" aria-hidden>
            <span className={`block h-full rounded-full ${classFill(t.class)}`} style={{ width: `${Math.max(t.share, 0.01) * 100}%` }} />
          </span>
          <span className="tnum w-16 shrink-0 text-right font-mono text-meta text-foreground">{t.size}</span>
        </button>
      </div>
      {open && <Peek id={t.id} version={version} onOpen={onOpen} />}
    </li>
  );
}

function Peek({ id, version, onOpen }: { id: string; version: number; onOpen: (id: string) => void }) {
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

  if (error) return <p className="pb-1.5 pl-8 text-fine text-destructive-ink [text-wrap:pretty]">{error}</p>;
  if (!detail) {
    return (
      <div className="pl-8">
        <SkeletonRows count={2} />
      </div>
    );
  }
  const rest = Math.max(0, detail.items.length - PEEK) + detail.more;
  return (
    <div className="pb-1.5 pl-8">
      <ul className="flex flex-col border-l border-border pl-2">
        {detail.items.slice(0, PEEK).map((item) => (
          <ItemLine key={item.path} item={item} />
        ))}
      </ul>
      {rest > 0 && (
        <button
          type="button"
          onClick={() => onOpen(id)}
          className="ml-2 rounded-sm pt-0.5 text-fine text-primary-ink hover:underline"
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
      <div className="flex items-baseline gap-2 px-1">
        <span className="min-w-0 flex-1 truncate text-fine text-soft-foreground" title={item.detail}>
          {item.label}
        </span>
        {item.note && (
          <span className="min-w-0 max-w-[45%] shrink truncate text-fine text-muted-foreground" title={item.note}>
            {item.note}
          </span>
        )}
        {item.keep && <span className="shrink-0 text-fine text-primary-ink">{item.keep}</span>}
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
    <ul className="flex flex-col pl-3">
      {paths.map((p) => (
        <li key={p} className="truncate font-mono text-fine text-muted-foreground" title={p}>
          {p}
        </li>
      ))}
    </ul>
  );
}
