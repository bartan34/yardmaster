import { useState } from "react";
import { useT } from "../i18n";
import { bucketLabel, fmtPct, fmtTok } from "../lib/format";
import { closestWindow } from "../lib/limits";
import { agentId, type UsageAgentCard, type UsageLimits, type UsagePage } from "../types";
import { BarStrip, ThinMeter } from "./charts";
import { LimitLine } from "./LimitLine";
import { Chip, vendorColor } from "./ui";

/** An agent chip under the hero chart: its legend entry, and the switch for its series. */
export function AgentChip({ card, onToggle }: { card: UsageAgentCard; onToggle: () => void }) {
  const { lang } = useT();
  return (
    <Chip on={!card.hidden} onClick={onToggle} dot={vendorColor(agentId(card.agent))} count={fmtTok(card.counted, lang)}>
      {card.label}
    </Chip>
  );
}

/**
 * One agent's card: its counted tokens and share, a bar strip per bucket (hover reads a
 * bucket), the main model and sessions, and the plan-limit window closest to its limit.
 * The whole card is a button that shows only this agent (`solo`, a primary ring and
 * halo), or all again; a hidden agent's card steps back.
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
      className={`card-flat lift flex min-w-0 flex-col gap-1 p-4 text-left ${solo ? "card-chosen" : ""} ${card.hidden ? "opacity-50" : ""}`}
    >
      <span className="flex min-w-0 items-center gap-2">
        <span aria-hidden className="h-2 w-2 shrink-0 rounded-full" style={{ background: vendorColor(id) }} />
        <span className="min-w-0 flex-1 truncate text-ui font-medium text-soft-foreground">{card.label}</span>
        {used && <span className="tnum shrink-0 font-mono text-fine text-muted-foreground">{card.share === null ? "—" : fmtPct(card.share, lang)}</span>}
      </span>
      <span className={`numeral mt-1 text-figure leading-[1.1] ${used ? "text-foreground" : "text-muted-foreground"}`}>{used ? fmtTok(card.counted, lang) : "—"}</span>
      <span className="mt-1.5 block">
        <BarStrip values={card.series} color={vendorColor(id)} height={28} marked={marked} onMark={setMarked} />
      </span>
      <span className="flex min-h-[1.45em] justify-between gap-1.5 whitespace-nowrap text-fine text-muted-foreground">
        {bucket && marked !== null ? (
          <>
            <span className="truncate">{bucketLabel(page.step, bucket.start_ms, lang).long}</span>
            <span className="tnum font-mono text-foreground">{fmtTok(card.series[marked] ?? 0, lang)}</span>
          </>
        ) : used ? (
          <span className="truncate" title={card.model ?? undefined}>
            {card.model && (
              <>
                {rich("usage.page.card.mostly", { model: card.model }, { m: (s) => <span className="text-soft-foreground">{s}</span> })}
                {" · "}
              </>
            )}
            {t("usage.page.card.sessions", { count: card.sessions })}
          </span>
        ) : (
          <span className="truncate">{t("usage.page.card.noUse")}</span>
        )}
      </span>
      <span aria-hidden className="mt-1 mb-1 h-px bg-border" />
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
        <span className="text-fine leading-[1.45] text-muted-foreground">{t("usage.page.limit.none")}</span>
        <ThinMeter fill={null} color="var(--track)" label={t("usage.page.limit.none")} />
        <span className="truncate text-fine text-muted-foreground">{why}</span>
      </span>
    );
  }
  return <LimitLine row={row} w={w} />;
}
