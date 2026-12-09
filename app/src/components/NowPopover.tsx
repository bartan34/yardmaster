import type { ReactNode } from "react";
import { patchSettings } from "../lib/ipc";
import { useT, type TKey } from "../i18n";
import { usePopoverUsage } from "../hooks/usePopoverUsage";
import { useSpace } from "../hooks/useSpace";
import type { AgentsPayload, AppSettings, UsageLimits } from "../types";
import { MiniTokenChart, TokenSplit, todayParts, todayValue } from "./NowStats";
import { diskSummary, PopoverDisk } from "./PopoverDisk";
import { limitsSummary, PopoverLimits, PopoverLimitsMenu } from "./PopoverLimits";
import { arrangeSections, toggled, type PopoverSectionId } from "./popoverSections";

export type NowTarget = "limits" | "sessions" | "tokens" | "disk";

const OPENS: Record<PopoverSectionId, { tab: NowTarget; title: TKey }> = {
  agents: { tab: "sessions", title: "now.popover.open.sessions" },
  limits: { tab: "limits", title: "now.popover.open.limits" },
  tokens: { tab: "tokens", title: "now.popover.open.tokens" },
  disk: { tab: "disk", title: "now.popover.open.disk" },
};

/**
 * One section of the popover's Now tab: a title row (fold chevron, the title that opens
 * the popover tab behind it, the summary while folded, the section's own menu while
 * open) and its body, which opens the same tab.
 */
function Section({
  title,
  openTitle,
  collapsed,
  summary,
  actions,
  onFold,
  onOpen,
  children,
}: {
  title: string;
  openTitle: string;
  collapsed: boolean;
  summary: string;
  actions?: ReactNode;
  onFold: () => void;
  onOpen: () => void;
  children: ReactNode;
}) {
  const { t } = useT();
  return (
    <section aria-label={title} className="flex flex-col">
      <div className="flex h-7 items-center gap-1 pr-1 pl-0.5">
        <button
          type="button"
          aria-expanded={!collapsed}
          aria-label={t(collapsed ? "now.popover.expandSection" : "now.popover.collapseSection", { title })}
          title={t(collapsed ? "now.popover.expand" : "now.popover.collapse")}
          onClick={onFold}
          className="grid h-5 w-5 shrink-0 place-items-center rounded-control text-ink-3 transition-colors hover:bg-wash-2 hover:text-ink"
        >
          <svg
            width={10}
            height={10}
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.8}
            strokeLinecap="round"
            strokeLinejoin="round"
            aria-hidden
            className={`transition-transform duration-150 ease-out-quick ${collapsed ? "-rotate-90" : ""}`}
          >
            <path d="M4 6l4 4 4-4" />
          </svg>
        </button>
        <button
          type="button"
          title={openTitle}
          onClick={onOpen}
          className="shrink-0 rounded-control text-meta text-ink-3 transition-colors hover:text-ink"
        >
          {title}
        </button>
        <span className="min-w-0 flex-1" />
        {collapsed ? (
          summary && (
            <button
              type="button"
              title={openTitle}
              onClick={onOpen}
              className="tnum min-w-0 truncate rounded-control text-fine text-ink-2 hover:text-ink"
            >
              {summary}
            </button>
          )
        ) : (
          actions
        )}
      </div>
      {!collapsed && (
        <button
          type="button"
          title={openTitle}
          onClick={onOpen}
          className="flex w-full min-w-0 flex-col gap-1.5 rounded-row px-2.5 pt-0.5 pb-2 text-left transition-colors duration-150 ease-out-quick hover:bg-wash"
        >
          {children}
        </button>
      )}
    </section>
  );
}

/**
 * The popover's Now tab: agents, plan limits, tokens today, and the disk, one section
 * each, in the order and with the sections the user chose (Customize), each foldable to
 * its title line. A section leads to the popover tab behind it. Every figure and label
 * comes from Rust.
 */
export function NowPopover({
  agents,
  limits,
  settings,
  onTab,
}: {
  agents: AgentsPayload | null;
  limits: UsageLimits[] | null;
  settings: AppSettings;
  onTab: (tab: NowTarget) => void;
}) {
  const { t } = useT();
  const usage = usePopoverUsage();
  const { data: space } = useSpace();
  const save = (patch: Partial<AppSettings> | ((cur: AppSettings) => Partial<AppSettings>)) =>
    void patchSettings(patch).catch(() => undefined);
  const sections = arrangeSections(settings);
  const shown = sections.filter((s) => !s.hidden);

  const running = agents?.rows.length ?? 0;
  const waiting = agents?.waiting ?? 0;
  const finished = agents?.ended.length ?? 0;

  const body = (id: PopoverSectionId): { summary: string; actions?: ReactNode; content: ReactNode } => {
    switch (id) {
      case "agents":
        return {
          summary: agents
            ? waiting > 0
              ? t("now.popover.agentsSummaryWaiting", { running, waiting })
              : t("now.popover.agentsSummary", { running })
            : "",
          content: (
            <span className="flex items-baseline gap-2">
              <span className="tnum font-mono text-figure font-semibold tracking-[-0.02em] text-ink">
                {agents ? running : "—"}
              </span>
              <span className="text-meta text-ink-3">{t("now.popover.running")}</span>
              {waiting > 0 && <span className="tnum text-meta text-accent-ink">{t("now.popover.waitingForYou", { n: waiting })}</span>}
              {finished > 0 && <span className="tnum text-meta text-ink-3">{t("now.popover.finished", { n: finished })}</span>}
            </span>
          ),
        };
      case "limits":
        return {
          summary: limitsSummary(limits, settings),
          actions: <PopoverLimitsMenu limits={limits} settings={settings} />,
          content: <PopoverLimits limits={limits} settings={settings} />,
        };
      case "tokens":
        return {
          summary: usage ? todayValue(usage) : "",
          content: usage ? (
            <>
              <span className="tnum font-mono text-figure font-semibold tracking-[-0.02em] text-ink">
                {todayValue(usage)}
              </span>
              <TokenSplit parts={todayParts(usage)} />
              {usage.bars.length > 1 && usage.chart_agents.length > 0 && (
                <div className="-mx-2.5">
                  <MiniTokenChart usage={usage} height={48} />
                </div>
              )}
            </>
          ) : (
            <span className="text-meta text-ink-3">{t("now.popover.reading")}</span>
          ),
        };
      case "disk":
        return { summary: diskSummary(space), content: <PopoverDisk space={space} /> };
    }
  };

  return (
    <div className="flex flex-col pb-1">
      {shown.length === 0 && (
        <p className="px-2.5 py-2 text-meta text-ink-3">{t("now.popover.allHidden")}</p>
      )}
      {shown.map(({ def, collapsed }) => {
        const b = body(def.id);
        const opens = OPENS[def.id];
        return (
          <Section
            key={def.id}
            title={def.title}
            openTitle={t(opens.title)}
            collapsed={collapsed}
            summary={b.summary}
            actions={b.actions}
            onFold={() =>
              save((cur) => ({ popover_sections_collapsed: toggled(cur.popover_sections_collapsed, def.id, collapsed) }))
            }
            onOpen={() => onTab(opens.tab)}
          >
            {b.content}
          </Section>
        );
      })}
    </div>
  );
}
