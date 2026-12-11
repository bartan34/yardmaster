import { useCallback, useEffect, useRef, useState } from "react";
import { onSpotlightChanged, spotlightCached, spotlightImpact, spotlightReport } from "../lib/ipc";
import type { SpotlightImpact, SpotlightReport } from "../types";

/** A measurement older than this is redone when the page opens or the window returns. */
const STALE_MS = 15 * 60_000;
/** How often the impact numbers are re-read while the window is visible. */
const IMPACT_MS = 60_000;

export interface SpotlightState {
  report: SpotlightReport | null;
  /** A full measurement is running (it takes seconds); the last report stays shown. */
  measuring: boolean;
  error: string | null;
  /** Measure again. */
  refresh: () => void;
  /** Show Rust's cached page (after an apply, or when a background measure finished). */
  reload: () => void;
  /** Take a report a command returned (choose, discard, add, remove, enable). */
  accept: (report: SpotlightReport) => void;
  impact: SpotlightImpact | null;
  setImpact: (impact: SpotlightImpact) => void;
}

/**
 * The Spotlight page's data: the cached report at once, then a real measurement, and
 * the cached page again whenever Rust says it changed (`spotlight://changed`). A stale answer (an
 * older request finishing after a newer one) is dropped.
 */
export function useSpotlight(): SpotlightState {
  const [report, setReport] = useState<SpotlightReport | null>(null);
  const [measuring, setMeasuring] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [impact, setImpact] = useState<SpotlightImpact | null>(null);
  const seq = useRef(0);
  const measuringRef = useRef(false);
  const checkedRef = useRef<number | null>(null);

  const refresh = useCallback(() => {
    const mine = ++seq.current;
    measuringRef.current = true;
    setMeasuring(true);
    spotlightReport()
      .then((r) => {
        if (seq.current !== mine) return;
        setReport(r);
        setError(null);
      })
      .catch((e: unknown) => {
        if (seq.current === mine) setError(String(e));
      })
      .finally(() => {
        if (seq.current === mine) {
          measuringRef.current = false;
          setMeasuring(false);
        }
      });
  }, []);

  /** Reads Rust's cached page (settled after an apply, or just measured): no waiting. */
  const reload = useCallback(() => {
    // Supersedes a running measurement only when the cache has a page to show: an
    // empty cache must not drop the measurement's result.
    const started = seq.current;
    spotlightCached()
      .then((r) => {
        if (seq.current !== started || !r) return;
        seq.current++;
        setReport(r);
        measuringRef.current = false;
        setMeasuring(false);
        setError(null);
      })
      .catch((e: unknown) => {
        if (seq.current === started) setError(String(e));
      });
  }, []);

  const accept = useCallback((next: SpotlightReport) => {
    // A command's own report is newer than any measurement still running.
    seq.current++;
    measuringRef.current = false;
    setMeasuring(false);
    setError(null);
    setReport(next);
  }, []);

  const checkedAt = report?.checked_at_ms;
  const enabled = report?.enabled;
  useEffect(() => {
    checkedRef.current = checkedAt ?? null;
  }, [checkedAt]);

  const stale = () => checkedRef.current === null || Date.now() - checkedRef.current > STALE_MS;

  // On mount: the cached page at once; a full measurement only without a cache or when it is stale.
  useEffect(() => {
    let gone = false;
    spotlightCached()
      .then((cached) => {
        if (gone) return;
        if (cached) {
          checkedRef.current = cached.checked_at_ms;
          setReport((prev) => prev ?? cached);
        }
        if (stale()) refresh();
      })
      .catch(() => {
        if (!gone) refresh();
      });
    return () => {
      gone = true;
    };
  }, [refresh]);

  // Back in view: the cached page, and a measurement when it has gone stale.
  useEffect(() => {
    const back = () => {
      if (document.visibilityState !== "visible") return;
      reload();
      if (stale() && !measuringRef.current) refresh();
    };
    window.addEventListener("focus", back);
    document.addEventListener("visibilitychange", back);
    return () => {
      window.removeEventListener("focus", back);
      document.removeEventListener("visibilitychange", back);
    };
  }, [reload, refresh]);

  useEffect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    void onSpotlightChanged(reload)
      .then((un) => {
        if (gone) un();
        else off = un;
      })
      .catch(() => undefined);
    return () => {
      gone = true;
      off?.();
    };
  }, [reload]);

  // Impact: on mount, when the report changes, every minute while visible, and on return.
  useEffect(() => {
    let gone = false;
    const load = () => {
      spotlightImpact()
        .then((i) => {
          if (!gone) setImpact(i);
        })
        .catch(() => undefined);
    };
    const visible = () => {
      if (document.visibilityState === "visible") load();
    };
    load();
    const timer = window.setInterval(visible, IMPACT_MS);
    window.addEventListener("focus", visible);
    document.addEventListener("visibilitychange", visible);
    return () => {
      gone = true;
      window.clearInterval(timer);
      window.removeEventListener("focus", visible);
      document.removeEventListener("visibilitychange", visible);
    };
  }, [checkedAt, enabled]);

  return { report, measuring, error, refresh, reload, accept, impact, setImpact };
}
