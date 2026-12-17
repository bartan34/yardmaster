import { useCallback, useEffect, useState } from "react";
import { useT } from "../i18n";
import { getPriceView, onPricesChanged, priceStatus, refreshPrices, setPricesEnabled } from "../lib/ipc";
import { agentId, type PriceBucket, type PriceRow, type PriceStatus, type PriceView, type UsageRequest } from "../types";
import { SpotlightSheet } from "./SpotlightSheet";
import { Badge, Button, SectionLabel, SkeletonRows, VendorDot } from "./ui";

/** US dollars in the current language; amounts under a cent read "< $0.01". */
export function usd(amount: number, lang: string): string {
  const format = (n: number, digits: number) =>
    new Intl.NumberFormat(lang, { style: "currency", currency: "USD", minimumFractionDigits: digits, maximumFractionDigits: digits }).format(n);
  if (amount > 0 && amount < 0.01) return `< ${format(0.01, 2)}`;
  return format(amount, amount >= 1000 ? 0 : 2);
}

/** `2026-10-03` or `2026-10` as a short local date or month. */
function bucketLabel(date: string, lang: string): string {
  const [y, m, d] = date.split("-").map(Number);
  if (!y || !m) return date;
  const when = new Date(y, m - 1, d ?? 1);
  return new Intl.DateTimeFormat(lang, d ? { day: "numeric", month: "short" } : { month: "short", year: "numeric" }).format(when);
}

/** A download time as a short local date and time. */
export function fetchedLabel(ms: number, lang: string): string {
  return new Intl.DateTimeFormat(lang, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" }).format(ms);
}

/** Prices' status, kept current while mounted (downloads report through `prices://changed`). */
export function usePriceStatus(): [PriceStatus | null, (next: PriceStatus) => void, string | null] {
  const [status, setStatus] = useState<PriceStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    const load = () => {
      priceStatus()
        .then((s) => live && setStatus(s))
        .catch((e: unknown) => live && setError(String(e)));
    };
    load();
    const off = onPricesChanged(load);
    return () => {
      live = false;
      void off.then((un) => un());
    };
  }, []);
  return [status, setStatus, error];
}

/**
 * The Usage view's Prices sheet. While prices are off it asks first (what is
 * downloaded, from where, that nothing is sent, that amounts are list-price estimates);
 * while on it shows the estimate for the Usage period and agent. Every number comes
 * from Rust (`pricing_view.rs`); this only lays it out.
 */
export function PricesSheet({ request, onClose }: { request: UsageRequest; onClose: () => void }) {
  const { t, lang } = useT();
  const [status, setStatus, statusError] = usePriceStatus();
  const [view, setView] = useState<PriceView | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fetched = status?.fetched_ms ?? null;
  const enabled = status?.enabled ?? false;
  const { days, agent } = request;

  useEffect(() => {
    if (!enabled) return;
    let live = true;
    getPriceView({ days, ...(agent ? { agent } : {}) })
      .then((v) => live && setView(v))
      .catch((e: unknown) => live && setError(String(e)));
    return () => {
      live = false;
    };
  }, [enabled, fetched, days, agent]);

  const run = useCallback(
    (work: () => Promise<PriceStatus>) => {
      setBusy(true);
      setError(null);
      work()
        .then(setStatus)
        .catch((e: unknown) => setError(String(e)))
        .finally(() => setBusy(false));
    },
    [setStatus],
  );

  const problem = error ?? statusError ?? status?.error ?? null;
  const working = busy || (status?.refreshing ?? false);

  if (status && !status.enabled) {
    return (
      <SpotlightSheet
        title={t("usage.prices.askTitle")}
        subtitle={t("usage.prices.askSubtitle")}
        onClose={onClose}
        locked={working}
        footer={
          <>
            <span className="mr-auto text-meta text-ink-3">{working ? t("usage.prices.downloading") : ""}</span>
            <Button onClick={onClose} disabled={working}>
              {t("usage.prices.cancel")}
            </Button>
            <Button variant="accent" onClick={() => run(() => setPricesEnabled(true))} disabled={working}>
              {t("usage.prices.turnOn")}
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-2 pb-3 text-body text-ink-2 [text-wrap:pretty]">
          <p>{t("usage.prices.askWhat")}</p>
          <p className="break-all font-mono text-meta text-ink-3">{status.source}</p>
          <p>{t("usage.prices.askNothingSent")}</p>
          <p>{t("usage.prices.askEstimate")}</p>
          <p>{t("usage.prices.askWhen")}</p>
          {problem && <p className="text-meta text-danger">{problem}</p>}
        </div>
      </SpotlightSheet>
    );
  }

  const shown = view?.enabled ? view : null;
  return (
    <SpotlightSheet
      title={t("usage.prices.title")}
      subtitle={t("usage.prices.subtitle")}
      onClose={onClose}
      footer={
        <>
          <span className="mr-auto min-w-0 truncate text-meta text-ink-3" title={status?.source}>
            {status?.fetched_ms
              ? t("usage.prices.ratesLine", { when: fetchedLabel(status.fetched_ms, lang), count: status.entries })
              : t("usage.prices.noRates")}
          </span>
          <Button onClick={() => run(refreshPrices)} disabled={working || !status}>
            {working ? t("usage.prices.downloading") : t("usage.prices.update")}
          </Button>
          <Button variant="tint" onClick={onClose}>
            {t("usage.prices.close")}
          </Button>
        </>
      }
    >
      {problem && <p className="pb-2 text-meta text-danger [text-wrap:pretty]">{problem}</p>}
      {!status || (!shown && !problem) ? (
        <SkeletonRows count={4} />
      ) : !shown || !shown.has_rates ? (
        <p className="pb-3 text-body text-ink-3">{working ? t("usage.prices.downloading") : t("usage.prices.noRates")}</p>
      ) : (
        <PriceBody view={shown} />
      )}
    </SpotlightSheet>
  );
}

function PriceBody({ view }: { view: PriceView }) {
  const { t, lang } = useT();
  const money = (n: number) => usd(n, lang);
  const range =
    view.from && view.from !== view.to
      ? t("usage.prices.range", { from: bucketLabel(view.from, lang), to: bucketLabel(view.to, lang) })
      : bucketLabel(view.to, lang);
  if (view.priced_tokens === 0 && view.unpriced_tokens === 0) {
    return <p className="pb-3 text-body text-ink-3">{t("usage.prices.empty")}</p>;
  }
  const split = [
    { key: "input", label: t("usage.prices.input"), value: view.split.input_usd },
    { key: "output", label: t("usage.prices.output"), value: view.split.output_usd },
    { key: "read", label: t("usage.prices.cacheRead"), value: view.split.cache_read_usd },
    { key: "write", label: t("usage.prices.cacheWrite"), value: view.split.cache_write_usd },
  ];
  return (
    <div className="pb-3">
      <section className="flex flex-wrap items-end gap-x-5 gap-y-2 pt-1 pb-1">
        <div className="min-w-0">
          <div className="tnum font-mono text-port font-semibold tracking-[-0.02em] text-ink">≈ {money(view.total_usd)}</div>
          <div className="text-meta text-ink-3">
            {t("usage.prices.totalNote", { tokens: view.priced_tokens_label, range })}
          </div>
          {view.unpriced_tokens > 0 && (
            <div className="text-meta text-ink-3">{t("usage.prices.unpricedNote", { tokens: view.unpriced_tokens_label })}</div>
          )}
        </div>
        <dl className="flex flex-wrap gap-x-5 gap-y-1 pb-0.5">
          <div title={t("usage.prices.savingsTitle")}>
            <dt className="text-fine text-ink-3">{t("usage.prices.savings")}</dt>
            <dd className="tnum font-mono text-meta text-ink-2">{money(view.cache_savings_usd)}</dd>
          </div>
          {split.map((s) => (
            <div key={s.key}>
              <dt className="text-fine text-ink-3">{s.label}</dt>
              <dd className="tnum font-mono text-meta text-ink-2">{money(s.value)}</dd>
            </div>
          ))}
        </dl>
      </section>

      {view.buckets.length > 1 && (
        <>
          <SectionLabel>{view.monthly ? t("usage.prices.byMonth") : t("usage.prices.byDay")}</SectionLabel>
          <Buckets buckets={view.buckets} />
        </>
      )}
      {view.agents.length > 1 && (
        <>
          <SectionLabel>{t("usage.prices.byAgent")}</SectionLabel>
          <Rows rows={view.agents} />
        </>
      )}
      <SectionLabel>{t("usage.prices.byModel")}</SectionLabel>
      <Rows rows={view.models} />
      <p className="px-2.5 pt-2 text-fine text-ink-3 [text-wrap:pretty]">{t("usage.prices.footnote")}</p>
    </div>
  );
}

function Buckets({ buckets }: { buckets: PriceBucket[] }) {
  const { lang } = useT();
  return (
    <ul className="flex flex-col">
      {buckets.map((b) => (
        <li key={b.date} className="grid grid-cols-[64px_minmax(0,1fr)_80px] items-center gap-3 rounded-row px-2.5 py-[3px] hover:bg-wash">
          <span className={`text-meta ${b.current ? "font-semibold text-ink" : "text-ink-3"}`}>{bucketLabel(b.date, lang)}</span>
          <div className="h-1.5 overflow-hidden rounded-full bg-track">
            <div className="h-full bg-series-1" style={{ width: `${b.cost_usd > 0 ? Math.max(b.percent, 1) : 0}%` }} />
          </div>
          <span className="tnum text-right font-mono text-meta text-ink-2">{b.cost_usd > 0 ? usd(b.cost_usd, lang) : "—"}</span>
        </li>
      ))}
    </ul>
  );
}

function Rows({ rows }: { rows: PriceRow[] }) {
  const { t, lang } = useT();
  return (
    <ul className="flex flex-col gap-px">
      {rows.map((r) => {
        const rates = r.rates
          ? t("usage.prices.ratesTitle", {
              key: r.rate_key ?? "",
              input: usd(r.rates.input, lang),
              output: usd(r.rates.output, lang),
              read: usd(r.rates.cache_read, lang),
              write: usd(r.rates.cache_write, lang),
            })
          : undefined;
        const name = r.label || t("usage.prices.notRecorded");
        return (
          <li
            key={r.key}
            className="grid grid-cols-[minmax(0,1fr)_88px_56px_88px] items-center gap-3 rounded-row px-2.5 py-1.5 hover:bg-wash"
          >
            <div className="flex min-w-0 items-center gap-2">
              {r.agent !== null ? (
                <VendorDot agent={agentId(r.agent)} />
              ) : (
                <span className="flex shrink-0 gap-0.5">
                  {r.agents.map((a) => (
                    <VendorDot key={agentId(a)} agent={agentId(a)} />
                  ))}
                </span>
              )}
              <div className="min-w-0">
                <div className="truncate text-title font-title text-ink" title={rates ?? name}>
                  {name}
                </div>
                {r.unpriced_tokens > 0 && r.cost_usd !== null && (
                  <div className="truncate text-meta text-ink-3">{t("usage.prices.rowUnpriced", { tokens: r.unpriced_tokens_label })}</div>
                )}
              </div>
            </div>
            <div className="h-1.5 overflow-hidden rounded-full bg-track" title={t("usage.prices.shareTitle", { percent: r.share })}>
              <div className="h-full bg-series-1" style={{ width: `${r.cost_usd ? Math.max(r.share, 1) : 0}%` }} />
            </div>
            <span className="tnum text-right font-mono text-meta text-ink-3" title={t("usage.prices.tokensTitle")}>
              {r.tokens_label}
            </span>
            <span className="flex justify-end">
              {r.cost_usd === null ? (
                <Badge tone="ghost" title={t("usage.prices.unpricedTitle")}>
                  {t("usage.prices.unpriced")}
                </Badge>
              ) : (
                <span className="tnum font-mono text-meta text-ink-2">≈ {usd(r.cost_usd, lang)}</span>
              )}
            </span>
          </li>
        );
      })}
    </ul>
  );
}
