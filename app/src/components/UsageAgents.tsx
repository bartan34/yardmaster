import { useState } from "react";
import { useT } from "../i18n";
import { bucketLabel, fmtPct, fmtTok } from "../lib/format";
import { closestWindow } from "../lib/limits";
import { agentId, type UsageAgentCard, type UsageLimits, type UsagePage } from "../types";
import { BarStrip, ThinMeter } from "./charts";
import { LimitLine } from "./LimitLine";
import { HERO } from "./UsageKpis";
import { vendorColor } from "./ui";

/** An agent chip in the controls row: switches the agent's series on or off. */
export function AgentChip({ card, onToggle }: { card: UsageAgentCard; onToggle: () => void }) {
  const { lang } = useT();
  const on = !card.hidden;
  const color = vendorColor(agentId(card.agent));
  return (
    <button
      type="button"
      aria-pressed={on}
      onClick={onToggle}
      className={`inline-flex items-center gap-1.5 rounded-sm px-[7px] py-[3px] text-fine text-soft-foreground transition-opacity hover:bg-muted ${on ? "" : "opacity-40"}`}
    >
      <span
        aria-hidden
        className="h-2 w-2 shrink-0 rounded-full"
        style={on ? { background: color } : { boxShadow: "inset 0 0 0 1.5px var(--muted-foreground)" }}
      />
      {card.label}
      <span className="tnum font-mono text-muted-foreground">{fmtTok(card.counted, lang)}</span>
    </button>
  );
}

/**
 * One agent's card: its counted tokens, main model, a bar strip per bucket (hover reads
 * a bucket), sessions and share, and the plan-limit window closest to its limit. The
 * whole card is a button that shows only this agent (`solo`), or all again.
 */
export function AgentCard({
  card,
  page,
  limits,
  solo,
  onSolo,
}: {
  card: UsageAgentCard;
  page: UsagePage;
  limits: UsageLimits[];
  solo: boolean;
  onSolo: () => void;
}) {
  const { t, rich, lang } = useT();
  const [marked, setMarked] = useState<number | null>(null);
  const id = agentId(card.agent);
  const used = card.counted > 0;
  const bucket = marked === null ? undefined : page.buckets[marked];
  const row = limits.find((l) => agentId(l.agent) === id);
  return (
    <button
      type="button"
      aria-pressed={solo}
      aria-label={used ? t("usage.page.card.aria", { agent: card.label, tokens: fmtTok(card.counted, lang) }) : t("usage.page.card.ariaNone", { agent: card.label })}
      onClick={onSolo}
      className={`group relative -mx-2.5 flex min-w-0 flex-col gap-1 rounded-[8px] px-2.5 pt-3 pb-2.5 text-left transition-[background,opacity] duration-150 active:scale-[0.99] ${
        solo ? "bg-[color-mix(in_oklab,var(--primary)_10%,transparent)]" : "hover:bg-muted"
      } ${card.hidden ? "opacity-45" : ""}`}
    >
      {!solo && <span aria-hidden className="absolute top-0 right-2.5 left-2.5 h-px bg-border" />}
      <span className="flex min-w-0 items-center gap-[7px]">
        <span aria-hidden className="h-2 w-2 shrink-0 rounded-full" style={{ background: vendorColor(id) }} />
        <span className="truncate text-ui font-medium text-soft-foreground">{card.label}</span>
      </span>
      <span className={`${HERO} mt-1.5 leading-[1.05] ${used ? "text-foreground" : "text-muted-foreground"}`}>{used ? fmtTok(card.counted, lang) : "—"}</span>
      <span className="truncate text-fine text-muted-foreground" title={card.model ?? undefined}>
        {card.model ? rich("usage.page.card.mostly", { model: card.model }, { m: (s) => <span className="text-soft-foreground">{s}</span> }) : " "}
      </span>
      <span className="mt-2 block">
        <BarStrip values={card.series} color={vendorColor(id)} height={30} marked={marked} onMark={setMarked} />
      </span>
      <span className="flex min-h-[1.45em] justify-between gap-1.5 whitespace-nowrap text-fine text-muted-foreground">
        {bucket && marked !== null ? (
          <>
            <span className="truncate">{bucketLabel(page.step, bucket.start_ms, lang).long}</span>
            <span className="tnum font-mono text-foreground">{fmtTok(card.series[marked] ?? 0, lang)}</span>
          </>
        ) : used ? (
          <>
            <span className="truncate">{t("usage.page.card.sessions", { count: card.sessions })}</span>
            <span className="tnum font-mono text-soft-foreground">{card.share === null ? "—" : fmtPct(card.share, lang)}</span>
          </>
        ) : (
          <span className="truncate">{t("usage.page.card.noUse")}</span>
        )}
      </span>
      <span aria-hidden className="h-1.5" />
      <LimitBlock row={row} />
    </button>
  );
}

/**
 * The card's limit: the window closest to its limit as a `LimitLine`. Without a reading:
 * "No plan limit read" over an empty track (no button here: the card is one).
 */
function LimitBlock({ row }: { row: UsageLimits | undefined }) {
  const { t } = useT();
  const w = row ? closestWindow(row) : undefined;
  if (!row || !w) {
    const why = row?.missing ?? t("usage.page.limit.noneDetail");
    return (
      <span className="flex flex-col gap-[5px]" title={why}>
        <span className="min-h-[2.9em] text-fine leading-[1.45] text-muted-foreground">{t("usage.page.limit.none")}</span>
        <ThinMeter fill={null} color="var(--track)" label={t("usage.page.limit.none")} />
        <span className="truncate text-fine text-muted-foreground">{why}</span>
      </span>
    );
  }
  return <LimitLine row={row} w={w} />;
}
