import { useEffect, useRef, useState, type ReactNode } from "react";
import { useT } from "../i18n";
import { onPricesChanged, priceStatus, setPricesEnabled } from "../lib/ipc";
import type { PriceStatus } from "../types";
import { Dialog } from "./Dialog";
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
 * The consent dialog Usage's Prices button opens while prices are off: what is
 * downloaded and from where, that nothing about the user is sent, that amounts are
 * list-price estimates, and how often the list is updated. Turn on downloads at once
 * (`set_prices_enabled`); `onEnabled` then opens the Prices page.
 */
export function PricesConsent({ onClose, onEnabled }: { onClose: () => void; onEnabled: () => void }) {
  const { t } = useT();
  const [status, , statusError] = usePriceStatus();
  const [busy, setBusy] = useState(false);
  const turnOnRef = useRef<HTMLButtonElement>(null);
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
    <Dialog
      title={t("usage.prices.askTitle")}
      description={t("usage.prices.askSubtitle")}
      size="lg"
      onClose={onClose}
      locked={busy}
      initialFocus={turnOnRef}
      note={
        busy ? (
          <span className="shimmer">{t("usage.prices.downloading")}</span>
        ) : problem ? (
          <span className="text-destructive-ink">{problem}</span>
        ) : (
          t("usage.prices.askOffByDefault")
        )
      }
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            {t("usage.prices.cancel")}
          </Button>
          <Button variant="primary" onClick={turnOn} busy={busy} disabled={!status} buttonRef={turnOnRef}>
            {t("usage.prices.turnOn")}
          </Button>
        </>
      }
    >
      <dl className="grid grid-cols-[96px_minmax(0,1fr)] gap-x-3">
        {rows.map(([term, body], i) => (
          <div key={term} className={`col-span-2 grid grid-cols-subgrid py-2.5 ${i === 0 ? "" : "border-t border-border"}`}>
            <dt className="pt-px text-fine text-muted-foreground">{term}</dt>
            <dd className="text-body leading-normal text-soft-foreground [text-wrap:pretty]">{body}</dd>
          </div>
        ))}
      </dl>
    </Dialog>
  );
}
