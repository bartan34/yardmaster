import { useCallback, useEffect, useRef, useState } from "react";
import { scanSessions } from "./usePopoverUsage";
import type { SessionsPayload } from "../types";

interface State {
  data: SessionsPayload | null;
  loading: boolean;
  error: string | null;
}

/**
 * Agent sessions as scanned by the Rust side (read-only). Scans once on mount and on
 * `refresh`; the scan reads every transcript, so it is not polled.
 */
export function useSessions() {
  const [state, setState] = useState<State>({ data: null, loading: true, error: null });
  const seq = useRef(0);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const load = useCallback((force: boolean) => {
    const mine = ++seq.current;
    setState((s) => ({ ...s, loading: true, error: null }));
    scanSessions(force)
      .then((data) => {
        if (mounted.current && seq.current === mine) setState({ data, loading: false, error: null });
      })
      .catch((e: unknown) => {
        if (mounted.current && seq.current === mine) setState((s) => ({ ...s, loading: false, error: String(e) }));
      });
  }, []);

  useEffect(() => {
    load(false);
  }, [load]);
  const refresh = useCallback(() => load(true), [load]);

  return { ...state, refresh };
}

export type SessionsState = ReturnType<typeof useSessions>;
