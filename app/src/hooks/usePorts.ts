import { useCallback, useEffect, useMemo, useReducer, useState } from "react";
import { getAgents, getLimits, getSnapshot, subscribe } from "../lib/ipc";
import {
  rowId,
  type AgentsPayload,
  type AnchorPayload,
  type ConfigPayload,
  type NavigatePayload,
  type Diff,
  type PortRow,
  type SnapshotPayload,
  type UsageLimits,
} from "../types";

interface State {
  rows: ReadonlyMap<string, PortRow>;
  takenAtMs: number;
  error: string | null;
  ready: boolean;
}

type Action =
  | { type: "snapshot"; payload: SnapshotPayload }
  | { type: "changed"; diff: Diff }
  | { type: "error"; message: string };

const initial: State = { rows: new Map(), takenAtMs: 0, error: null, ready: false };

export function reduce(state: State, action: Action): State {
  switch (action.type) {
    case "snapshot": {
      const rows = new Map(action.payload.rows.map((r) => [rowId(r.key), r]));
      return { rows, takenAtMs: action.payload.taken_at_ms, error: null, ready: true };
    }
    case "changed": {
      const rows = new Map(state.rows);
      for (const key of action.diff.removed) rows.delete(rowId(key));
      for (const row of action.diff.added) rows.set(rowId(row.key), row);
      for (const row of action.diff.updated) rows.set(rowId(row.key), row);
      return { ...state, rows, takenAtMs: Date.now(), error: null, ready: true };
    }
    case "error":
      return { ...state, error: action.message };
  }
}

function byPort(a: PortRow, b: PortRow): number {
  return (
    Number(b.display.pinned) - Number(a.display.pinned) ||
    a.key.port - b.key.port ||
    a.key.protocol.localeCompare(b.key.protocol) ||
    a.key.pid - b.key.pid
  );
}

/** Rows as pushed by the Rust poller; the hook never computes port facts itself. */
export function usePorts() {
  const [state, dispatch] = useReducer(reduce, initial);
  const [config, setConfig] = useState<ConfigPayload | null>(null);
  const [anchor, setAnchor] = useState<AnchorPayload>({ arrow_x: null });
  const [navigate, setNavigate] = useState<NavigatePayload | null>(null);
  const [agents, setAgents] = useState<AgentsPayload | null>(null);
  const [limits, setLimits] = useState<UsageLimits[] | null>(null);

  useEffect(() => {
    let cancelled = false;
    let unsubscribe: (() => void) | undefined;

    (async () => {
      // Register listeners before asking for the snapshot so no diff is lost in between.
      try {
        const un = await subscribe({
          onSnapshot: (payload) => {
            if (!cancelled) dispatch({ type: "snapshot", payload });
          },
          onChanged: (diff) => {
            if (!cancelled) dispatch({ type: "changed", diff });
          },
          onError: (e) => {
            if (!cancelled) dispatch({ type: "error", message: e.message });
          },
          onConfig: (c) => {
            if (!cancelled) setConfig(c);
          },
          onAnchor: (a) => {
            if (!cancelled) setAnchor(a);
          },
          onNavigate: (n) => {
            if (!cancelled) setNavigate(n);
          },
          onAgents: (a) => {
            if (!cancelled) setAgents(a);
          },
          onLimits: (l) => {
            if (!cancelled) setLimits(l);
          },
        });
        if (cancelled) {
          un();
          return;
        }
        unsubscribe = un;
      } catch (e) {
        if (!cancelled) dispatch({ type: "error", message: String(e) });
        return;
      }
      try {
        const snapshot = await getSnapshot();
        if (!cancelled) dispatch({ type: "snapshot", payload: snapshot });
      } catch (e) {
        if (!cancelled) dispatch({ type: "error", message: String(e) });
      }
      // An event may already have delivered a newer payload; only fill a gap.
      getAgents()
        .then((a) => {
          if (!cancelled) setAgents((current) => current ?? a);
        })
        .catch(() => undefined);
      getLimits()
        .then((l) => {
          if (!cancelled) setLimits((current) => current ?? l);
        })
        .catch(() => undefined);
    })();

    return () => {
      cancelled = true;
      unsubscribe?.();
    };
  }, []);

  const clearNavigate = useCallback(() => setNavigate(null), []);
  const rows = useMemo(() => [...state.rows.values()].sort(byPort), [state.rows]);
  return {
    rows,
    takenAtMs: state.takenAtMs,
    error: state.error,
    ready: state.ready,
    config,
    agents,
    limits,
    anchor,
    navigate,
    clearNavigate,
  };
}
