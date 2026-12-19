import type { ReactNode } from "react";

/* Layout pieces for the Config tabs (MCP, Skills): a titled section and a bordered box. */

/** A section of a Config tab: a title (count muted beside it), a one-line hint, actions right, then the content. */
export function ConfigSection({
  title,
  count,
  hint,
  trailing,
  children,
}: {
  title: string;
  count?: number | string | undefined;
  /** One short line; anything longer belongs in a `title` tooltip. */
  hint?: string | undefined;
  trailing?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="flex flex-col gap-2 pt-5 first:pt-0" aria-label={title}>
      <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
        <h3 className="flex items-baseline gap-1.5 text-title font-medium text-foreground">
          {title}
          {count !== undefined && <span className="tnum text-meta font-normal text-muted-foreground">{count}</span>}
        </h3>
        {hint && (
          <span className="min-w-0 truncate text-fine text-muted-foreground" title={hint}>
            {hint}
          </span>
        )}
        {trailing && <span className="ml-auto flex flex-wrap items-center gap-x-2 gap-y-1">{trailing}</span>}
      </div>
      {children}
    </section>
  );
}

/** A bordered box on the page surface; `as="li"` for list items. */
export function ConfigBox({
  children,
  as: Tag = "div",
  className = "",
}: {
  children: ReactNode;
  as?: "div" | "li";
  className?: string;
}) {
  return (
    <Tag
      className={`group/row flex min-w-0 flex-col gap-1 rounded-md bg-muted px-3 py-2 transition-colors duration-150 hover:bg-accent ${className}`}
    >
      {children}
    </Tag>
  );
}
