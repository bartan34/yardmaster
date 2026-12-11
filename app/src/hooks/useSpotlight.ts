import { useCallback, useEffect, useRef, useState } from "react";
import { onSpotlightChanged, spotlightCached, spotlightImpact, spotlightReport } from "../lib/ipc";
import type { SpotlightImpact, SpotlightReport } from "../types";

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

  const refresh = useCallback(() => {
    const mine = ++seq.current;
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
        if (seq.current === mine) setMeasuring(false);
      });
  }, []);

  /** Reads Rust's cached page (settled after an apply, or just measured): no waiting. */
  const reload = useCallback(() => {
    const mine = ++seq.current;
    spotlightCached()
      .then((r) => {
        if (seq.current !== mine || !r) return;
        setReport(r);
        setMeasuring(false);
        setError(null);
      })
      .catch((e: unknown) => {
        if (seq.current === mine) setError(String(e));
      });
  }, []);

  const accept = useCallback((next: SpotlightReport) => {
    // A command's own report is newer than any measurement still running.
    seq.current++;
    setMeasuring(false);
    setError(null);
    setReport(next);
  }, []);

  useEffect(() => {
    let gone = false;
    spotlightCached()
      .then((cached) => {
        if (!gone && cached) setReport((prev) => prev ?? cached);
      })
      .catch(() => undefined);
    refresh();
    return () => {
      gone = true;
    };
  }, [refresh]);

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

  const checkedAt = report?.checked_at_ms;
  const enabled = report?.enabled;
  useEffect(() => {
    let gone = false;
    spotlightImpact()
      .then((i) => {
        if (!gone) setImpact(i);
      })
      .catch(() => undefined);
    return () => {
      gone = true;
    };
  }, [checkedAt, enabled]);

  return { report, measuring, error, refresh, reload, accept, impact, setImpact };
}
