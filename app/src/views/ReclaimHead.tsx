import { Fragment, type ReactNode } from "react";
import { Icon } from "../components/icons";
import { useT } from "../i18n";

/** One step of a breadcrumb: a button while it leads somewhere, the current page as text. */
export interface Crumb {
  label: string;
  onClick?: (() => void) | undefined;
}

/**
 * Where a Reclaim page sits: All › group › target. Earlier steps are buttons back; the
 * last one is the page itself (`aria-current`).
 */
export function Crumbs({ parts }: { parts: readonly Crumb[] }) {
  const { t } = useT();
  return (
    <nav aria-label={t("reclaim.head.crumbs")}>
      <ol className="flex min-w-0 flex-wrap items-center gap-1 text-meta text-muted-foreground">
        {parts.map((p, i) => {
          const last = i === parts.length - 1;
          return (
            <Fragment key={`${i}\u0000${p.label}`}>
              {i > 0 && (
                <li aria-hidden className="inline-flex scale-75 text-muted-foreground">
                  <Icon.ChevronRight />
                </li>
              )}
              <li className="min-w-0">
                {p.onClick && !last ? (
                  <button
                    type="button"
                    onClick={p.onClick}
                    className="truncate rounded-xs text-muted-foreground transition-colors duration-[var(--dur)] ease-out-quick hover:text-foreground hover:underline"
                  >
                    {p.label}
                  </button>
                ) : (
                  <span aria-current={last ? "page" : undefined} className="truncate">
                    {p.label}
                  </span>
                )}
              </li>
            </Fragment>
          );
        })}
      </ol>
    </nav>
  );
}

/** A Reclaim page's head: a tile, the page's name in the display face, one muted line, actions. */
export function PageHead({
  tile,
  title,
  sub,
  children,
}: {
  tile?: ReactNode;
  title: string;
  sub?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="flex items-center gap-3 pt-0.5">
      {tile}
      <div className="min-w-0 flex-1">
        <h2 className="truncate font-display text-heading font-strong tracking-[-0.015em] text-foreground" title={title}>
          {title}
        </h2>
        {sub && <p className="text-meta text-muted-foreground [text-wrap:pretty]">{sub}</p>}
      </div>
      {children && <div className="flex shrink-0 flex-wrap items-center justify-end gap-1.5">{children}</div>}
    </div>
  );
}
