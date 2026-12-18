import { useEffect, useState } from "react";
import { getNowUsage, getUsage, listSessions } from "../lib/ipc";
import type { NowUsage, UsagePayload, UsageRequest } from "../types";

const RESCAN_MS = 60_000;
const week = { days: 7 };
let cachedWeek: UsagePayload | null = null;
let cachedToday: NowUsage | null = null;
let scannedAt = 0;
let scanning: Promise<void> | null = null;
let queuedScan: Promise<void> | null = null;
const refreshers = new Set<() => void>();

/** Now and Tokens share the Rust session cache. Scan once even on a tab or filter change mid-read. */
function scan(force: boolean): Promise<void> {
  if (queuedScan) return queuedScan;
  if (scanning) {
    if (!force) return scanning;
    queuedScan = scanning.catch(() => undefined).then(() => {
      queuedScan = null;
      return startScan();
    });
    return queuedScan;
  }
  if (!force && scannedAt && Date.now() - scannedAt < RESCAN_MS) return Promise.resolve();
  return startScan();
}

function startScan(): Promise<void> {
  const started = Date.now();
  scanning = listSessions()
    .then(() => {
      scannedAt = started;
    })
    .finally(() => {
      scanning = null;
    });
  return scanning;
}

/** Warm the Now tab with a fresh scan while the popover starts. */
export function prefetchPopoverUsage(): void {
  if (scanning || scannedAt) return;
  void scan(false)
    .then(() => Promise.allSettled([getUsage(week), getNowUsage()]))
    .then(([usage, today]) => {
      // Each warms its own cache: one failing leaves the other.
      if (usage.status === "fulfilled") cachedWeek ??= usage.value;
      if (today.status === "fulfilled") cachedToday ??= today.value;
    })
    .catch(() => undefined);
}

/** The header, shortcut and command palette also refresh the active token report. */
export function refreshPopoverUsage(): void {
  for (const refresh of refreshers) refresh();
}

/** Keep the previous figures visible while the requested period or agent loads. */
export function usePopoverReport({ days, agent }: UsageRequest) {
  const key = `${days}/${agent ?? "all"}`;
  const weekly = days === week.days && !agent;
  const [loaded, setLoaded] = useState<{ key: string; usage: UsagePayload } | null>(
    weekly && cachedWeek ? { key, usage: cachedWeek } : null,
  );
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let sequence = 0;
    const load = (force = false) => {
      const current = ++sequence;
      void scan(force)
        .then(() => getUsage(agent ? { days, agent } : { days }))
        .then((usage) => {
          if (sequence !== current) return;
          if (weekly) cachedWeek = usage;
          setLoaded({ key, usage });
          setError(null);
        })
        .catch((e: unknown) => {
          if (sequence === current) setError(String(e));
        });
    };
    const refresh = () => load(true);
    const onFocus = () => load();
    refreshers.add(refresh);
    window.addEventListener("focus", onFocus);
    const timer = setInterval(() => {
      if (document.hasFocus()) load();
    }, RESCAN_MS);
    load();
    return () => {
      sequence++;
      refreshers.delete(refresh);
      window.removeEventListener("focus", onFocus);
      clearInterval(timer);
    };
  }, [days, agent, key, weekly]);
  return { usage: loaded?.usage ?? null, error, stale: loaded !== null && loaded.key !== key };
}

/**
 * Today's tokens by hour for the popover's "Usage & limits" over the shared scan: loads
 * at once, again on focus, every minute while focused, and on a refresh.
 */
export function useNowUsage(): NowUsage | null {
  const [today, setToday] = useState<NowUsage | null>(cachedToday);
  useEffect(() => {
    let sequence = 0;
    const load = (force = false) => {
      const current = ++sequence;
      void scan(force)
        .then(() => getNowUsage())
        .then((u) => {
          if (sequence !== current) return;
          cachedToday = u;
          setToday(u);
        })
        .catch(() => undefined);
    };
    const refresh = () => load(true);
    const onFocus = () => load();
    refreshers.add(refresh);
    window.addEventListener("focus", onFocus);
    const timer = setInterval(() => {
      if (document.hasFocus()) load();
    }, RESCAN_MS);
    load();
    return () => {
      sequence++;
      refreshers.delete(refresh);
      window.removeEventListener("focus", onFocus);
      clearInterval(timer);
    };
  }, []);
  return today;
}
