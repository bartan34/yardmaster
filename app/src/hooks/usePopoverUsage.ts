import { useEffect, useState } from "react";
import { getNowUsage, getUsage, listSessions } from "../lib/ipc";
import type { NowUsage, SessionsPayload, UsagePayload, UsageRequest } from "../types";

const RESCAN_MS = 60_000;
const week = { days: 7 };
let cachedWeek: UsagePayload | null = null;
let cachedToday: NowUsage | null = null;
let scannedAt = 0;
let scanning: Promise<SessionsPayload> | null = null;
let queuedScan: Promise<SessionsPayload> | null = null;
const refreshers = new Set<() => void>();

function untilRescan() {
  const age = Date.now() - scannedAt;
  return scannedAt && age >= 0 && age < RESCAN_MS ? RESCAN_MS - age : 0;
}

/** Usage can reuse a recent scan. A request for the session list always needs the rows. */
function scan(force: boolean) {
  if (!force && !scanning && !queuedScan && untilRescan()) return Promise.resolve();
  return scanSessions(force);
}

/** Join the scan in flight, or queue one fresh scan for an explicit refresh. */
export function scanSessions(force: boolean): Promise<SessionsPayload> {
  if (queuedScan) return queuedScan;
  if (scanning) {
    if (!force) return scanning;
    queuedScan = scanning.catch(() => undefined).then(() => {
      queuedScan = null;
      return startScan();
    });
    return queuedScan;
  }
  return startScan();
}

function startScan(): Promise<SessionsPayload> {
  scanning = listSessions()
    .then((data) => {
      // A long scan is still fresh when it returns.
      scannedAt = Date.now();
      return data;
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

function watchUsage(onFocus: () => void, refresh: () => void) {
  refreshers.add(refresh);
  window.addEventListener("focus", onFocus);
  // A manual scan can move the deadline past this tick. Wait the remaining
  // seconds, not another full minute.
  const tick = () => {
    const wait = untilRescan();
    if (!wait && !scanning && document.hasFocus()) onFocus();
    timer = window.setTimeout(tick, wait || RESCAN_MS);
  };
  let timer = window.setTimeout(tick, untilRescan() || RESCAN_MS);
  return () => {
    refreshers.delete(refresh);
    window.removeEventListener("focus", onFocus);
    clearTimeout(timer);
  };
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
    const stop = watchUsage(() => load(), () => load(true));
    load();
    return () => {
      sequence++;
      stop();
    };
  }, [days, agent, key, weekly]);
  return { usage: loaded?.usage ?? null, error, stale: loaded !== null && loaded.key !== key };
}

/**
 * Both windows refresh on focus, every minute while focused and on request. The
 * dashboard supplies its own initial scan and clock ticks. Usage-only rescans
 * leave the rows backing History and Reclaim previews untouched.
 */
export function useNowUsage(sessions?: SessionsPayload | null, hourTick?: number): NowUsage | null {
  const [today, setToday] = useState<NowUsage | null>(cachedToday);
  useEffect(() => {
    let sequence = 0;
    const load = (ready: Promise<unknown>) => {
      const current = ++sequence;
      void ready
        .then(() => (sequence === current ? getNowUsage() : null))
        .then((u) => {
          if (!u || sequence !== current) return;
          cachedToday = u;
          setToday(u);
        })
        .catch(() => undefined);
    };
    const onFocus = () => load(scan(false));
    const stop = watchUsage(onFocus, () => load(scan(true)));
    if (sessions === undefined || (sessions && !untilRescan() && document.hasFocus())) onFocus();
    else if (sessions) load(queuedScan ?? scanning ?? Promise.resolve());
    return () => {
      sequence++;
      stop();
    };
  }, [sessions, hourTick]);
  return today;
}
