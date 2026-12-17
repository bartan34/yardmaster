import { useEffect, useState } from "react";
import { Icon } from "../components/icons";
import { PricesSheet } from "../components/PricesSheet";
import { TokensReport, usageRequest, type AgentChoice, type Period } from "../components/TokensReport";
import { UsageLimits } from "../components/UsageLimits";
import { Button, IconButton, SkeletonRows } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import { useT } from "../i18n";
import { getUsage, rescan } from "../lib/ipc";
import type { AppSettings, UsageLimits as Limits, UsagePayload } from "../types";
import { ViewHeader } from "./ViewHeader";
import { Footnotes } from "./ReclaimAgents";

/**
 * Usage: each tool's plan limits (Limits, which do not depend on the period) and the
 * tokens agents used per day, agent, project, model, and session (Tokens, with its own
 * period and agent controls). Computed in Rust (`usage_view.rs`) from the sessions of
 * the window's one scan, so a rescan refreshes it. Prices are opt-in estimates in their
 * own sheet (`PricesSheet`, off until the user turns them on there or in Settings).
 */
export function UsageView({
  sessions,
  settings,
  limits,
}: {
  sessions: SessionsState;
  settings: AppSettings;
  /** Live limits from `ports.limits` (`limits://snapshot`); falls back to `usage.limits`. */
  limits: Limits[] | null;
}) {
  const { t } = useT();
  const { data, loading, error, refresh } = sessions;
  const [period, setPeriod] = useState<Period>("7");
  const [agent, setAgent] = useState<AgentChoice>("all");
  const [usage, setUsage] = useState<UsagePayload | null>(null);
  /** The request `usage` answers; while it differs from the controls, a new one is loading. */
  const [shownFor, setShownFor] = useState("");
  const wanted = `${period}:${agent}`;
  const [usageError, setUsageError] = useState<string | null>(null);
  const [retryTick, setRetryTick] = useState(0);
  const [pricesOpen, setPricesOpen] = useState(false);
  // Rust orders the limits cards and bars and words them (used or left, reset style,
  // pace); when any of those settings change, ask again so a move or hide shows at once.
  const arrangement = [
    settings.limits_order.join(","),
    settings.limits_hidden.join(","),
    settings.limits_windows_order.join(","),
    settings.limits_windows_hidden.join(","),
    settings.limits_show,
    settings.reset_style,
    String(settings.show_pace),
  ].join("|");

  useEffect(() => {
    if (!data) return;
    let cancelled = false;
    setUsageError(null);
    getUsage(usageRequest(period, agent))
      .then((u) => {
        if (cancelled) return;
        setUsage(u);
        setShownFor(`${period}:${agent}`);
        setUsageError(null);
      })
      .catch((err: unknown) => {
        if (!cancelled) setUsageError(String(err));
      });
    return () => {
      cancelled = true;
    };
  }, [data, period, agent, arrangement, retryTick]);

  const loadError = error ?? usageError;
  const scanAgain = () => {
    // Live limits come from the poller, independently of the session scan.
    void rescan().catch((err: unknown) => setUsageError(String(err)));
    refresh();
  };
  const retry = () => {
    if (!data) refresh();
    else setRetryTick((n) => n + 1);
  };

  return (
    <div className="flex h-full flex-col">
      <ViewHeader title={t("usage.view.title")} subtitle={t("usage.view.subtitle")}>
        <Button size="sm" title={t("usage.prices.buttonTitle")} onClick={() => setPricesOpen(true)}>
          {t("usage.prices.button")}
        </Button>
        <IconButton label={t("usage.view.scanAgain")} onClick={scanAgain}>
          <span className={loading ? "shimmer" : ""}>
            <Icon.Refresh />
          </span>
        </IconButton>
      </ViewHeader>

      <main className="scroll flex-1 overflow-y-auto px-4 pb-4">
        {loadError && (
          <div className="mx-1 mb-2 flex items-center gap-2 rounded-control bg-danger/10 px-2.5 py-1.5 text-meta text-danger">
            <span className="mr-auto [text-wrap:pretty]">{loadError}</span>
            {(!data || !usage) && (
              <Button size="sm" onClick={retry}>
                {t("common.retry")}
              </Button>
            )}
          </div>
        )}
        {!data || !usage ? (
          loadError ? null : <SkeletonRows count={5} />
        ) : (
          <>
            <UsageLimits limits={limits ?? usage.limits} settings={settings} />
            <TokensReport
              usage={usage}
              period={period}
              onPeriod={setPeriod}
              agent={agent}
              onAgent={setAgent}
              stale={shownFor !== wanted}
            />
            <Footnotes
              durationMs={data.duration_ms}
              lead={t("usage.view.footnote")}
              notes={data.notes}
            />
          </>
        )}
      </main>
      {pricesOpen && <PricesSheet request={usageRequest(period, agent)} onClose={() => setPricesOpen(false)} />}
    </div>
  );
}
