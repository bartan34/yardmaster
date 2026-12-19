import { useEffect, useState, type ReactNode } from "react";
import { useT } from "../i18n";
import { onPricesChanged, priceStatus, setPricesEnabled } from "../lib/ipc";
import type { PriceStatus } from "../types";
import { SpotlightSheet } from "./SpotlightSheet";
import { Button } from "./ui";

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
        .then((s) => {
          if (!live) return;
          setStatus(s);
          setError(null);
        })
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
 * The consent sheet Usage's Prices button opens while prices are off: what is
 * downloaded and from where, that nothing about the user is sent, that amounts are
 * list-price estimates, and how often the list is updated. Turn on downloads at once
 * (`set_prices_enabled`); `onEnabled` then opens the Prices page.
 */
export function PricesConsent({ onClose, onEnabled }: { onClose: () => void; onEnabled: () => void }) {
  const { t } = useT();
  const [status, , statusError] = usePriceStatus();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const turnOn = () => {
    setBusy(true);
    setError(null);
    setPricesEnabled(true)
      .then((s) => {
        setBusy(false);
        if (s.enabled) onEnabled();
        else setError(s.error);
      })
      .catch((e: unknown) => {
        setBusy(false);
        setError(String(e));
      });
  };
  const problem = error ?? statusError;
  const rows: [string, ReactNode][] = [
    [
      t("usage.prices.askDownload"),
      <>
        {t("usage.prices.askWhat")}
        <span className="mt-[3px] block break-all font-mono text-fine text-muted-foreground">{status?.source ?? ""}</span>
      </>,
    ],
    [t("usage.prices.askSent"), t("usage.prices.askNothingSent")],
    [t("usage.prices.askAmounts"), t("usage.prices.askEstimate")],
    [t("usage.prices.askHowOften"), t("usage.prices.askWhen")],
  ];
  return (
    <SpotlightSheet
      title={t("usage.prices.askTitle")}
      subtitle={t("usage.prices.askSubtitle")}
      onClose={onClose}
      locked={busy}
      footer={
        <>
          <span className="mr-auto min-w-0 text-meta text-muted-foreground">
            {busy ? (
              <span className="shimmer">{t("usage.prices.downloading")}</span>
            ) : problem ? (
              <span className="text-destructive-ink [text-wrap:pretty]">{problem}</span>
            ) : (
              t("usage.prices.askOffByDefault")
            )}
          </span>
          <Button onClick={onClose} disabled={busy}>
            {t("usage.prices.cancel")}
          </Button>
          <Button variant="accent" onClick={turnOn} disabled={busy || !status} autoFocus>
            {t("usage.prices.turnOn")}
          </Button>
        </>
      }
    >
      <dl className="grid grid-cols-[88px_minmax(0,1fr)] pb-3">
        {rows.map(([term, body]) => (
          <div key={term} className="contents">
            <dt className="pt-[11px] pb-2.5 text-fine text-muted-foreground shadow-[inset_0_1px_0_var(--border)]">{term}</dt>
            <dd className="py-2.5 text-body leading-normal text-soft-foreground shadow-[inset_0_1px_0_var(--border)] [text-wrap:pretty]">{body}</dd>
          </div>
        ))}
      </dl>
    </SpotlightSheet>
  );
}
