import { useCallback, useRef, useState } from "react";
import { Badge, Button, SectionLabel } from "../components/ui";
import { useT } from "../i18n";
import { spaceMakeRoom } from "../lib/ipc";
import type { MakeRoom, MakeRoomPick, ReclaimResult } from "../types";
import { classFill, CleanSheet } from "./ReclaimClean";

const GIB = 1024 ** 3;

const pickKey = (p: { target: string; path: string }) => `${p.target}\u0000${p.path}`;

/**
 * "Make room": the user says how much free space they need; Rust picks the safest
 * items that get there (safe ones largest first, then review ones oldest first, never
 * kept or clean-up-elsewhere items) and reports free now, free after, and whether it
 * fits. Every number and sentence on this card comes from the `MakeRoom` payload. A
 * tick removes a pick from the totals (Rust plans again with it left out); the button
 * opens the usual clean preview for exactly the ticked picks, and nothing moves before
 * its confirmation.
 */
export function ReclaimMakeRoom({ onDone }: { onDone: (result: ReclaimResult) => void }) {
  const { t } = useT();
  const [goalText, setGoalText] = useState("");
  const [room, setRoom] = useState<MakeRoom | null>(null);
  const [unticked, setUnticked] = useState<ReadonlySet<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [cleaning, setCleaning] = useState(false);
  // Only the newest answer may set state.
  const seq = useRef(0);

  const plan = useCallback((goal: number, skip: ReadonlySet<string>) => {
    const mine = ++seq.current;
    setBusy(true);
    setError(null);
    const list = [...skip].map((k) => {
      const [target = "", path = ""] = k.split("\u0000");
      return { target, path };
    });
    spaceMakeRoom(goal, list)
      .then((r) => {
        if (seq.current === mine) setRoom(r);
      })
      .catch((e: unknown) => {
        if (seq.current === mine) {
          setRoom(null);
          setError(String(e));
        }
      })
      .finally(() => {
        if (seq.current === mine) setBusy(false);
      });
  }, []);

  const goalBytes = (): number => {
    const gb = Number.parseFloat(goalText.replace(",", "."));
    return Number.isFinite(gb) && gb > 0 ? Math.round(gb * GIB) : 0;
  };

  const submit = () => {
    const goal = goalBytes();
    setCleaning(false);
    setUnticked(new Set());
    if (goal === 0) {
      seq.current += 1;
      setRoom(null);
      setBusy(false);
      setError(t("reclaim.room.typeGoal"));
      return;
    }
    plan(goal, new Set());
  };

  const toggle = (p: MakeRoomPick) => {
    if (!room) return;
    const next = new Set(unticked);
    const k = pickKey(p);
    if (next.has(k)) next.delete(k);
    else next.add(k);
    setUnticked(next);
    setCleaning(false);
    plan(room.goal, next);
  };

  const ticked: MakeRoomPick[] = room ? room.targets.flatMap((row) => row.picks).filter((p) => p.ticked) : [];

  return (
    <section className="pt-1" aria-label={t("reclaim.room.title")}>
      <SectionLabel>{t("reclaim.room.title")}</SectionLabel>
      <form
        className="flex items-center gap-2 pb-2"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <label className="flex items-center gap-1.5 text-meta text-soft-foreground" htmlFor="make-room-goal">
          {t("reclaim.room.need")}
        </label>
        <input
          id="make-room-goal"
          inputMode="decimal"
          autoComplete="off"
          placeholder="100"
          value={goalText}
          onChange={(e) => setGoalText(e.target.value)}
          className="tnum h-7 w-20 rounded-sm bg-muted px-2 text-right font-mono text-meta text-foreground outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-primary/60"
        />
        <span className="text-meta text-soft-foreground">{t("reclaim.room.gbFree")}</span>
        <Button variant="secondary" disabled={busy} onClick={submit}>
          {busy && room === null ? t("reclaim.room.planning") : t("reclaim.room.plan")}
        </Button>
      </form>

      {error && <p className="pb-1 text-meta text-destructive-ink [text-wrap:pretty]">{error}</p>}

      {room && (
        <div className="rise flex flex-col gap-2 rounded-md bg-muted px-3 py-2.5">
          <RoomBar room={room} />
          <div className="flex items-baseline gap-2">
            <span className={`text-meta font-medium ${room.fits ? "text-success-ink" : "text-level-warn"}`}>{room.verdict}</span>
            <span className="tnum font-mono text-fine text-muted-foreground">
              {t("reclaim.room.figures", { now: room.free_now_label, after: room.free_after_label, goal: room.goal_label })}
            </span>
          </div>
          <p className="text-meta text-soft-foreground [text-wrap:pretty]">{room.summary}</p>

          {room.targets.length > 0 && (
            <ul className="flex flex-col gap-1.5">
              {room.targets.map((row) => (
                <li key={row.id}>
                  <div className="flex items-baseline gap-2 px-1">
                    <span className="min-w-0 flex-1 truncate text-meta font-medium text-foreground" title={row.name}>
                      {row.name}
                    </span>
                    <span className="tnum shrink-0 font-mono text-fine text-muted-foreground">{row.size}</span>
                  </div>
                  <ul className="flex flex-col">
                    {row.picks.map((p) => (
                      <li key={pickKey(p)}>
                        <label className="flex cursor-pointer items-center gap-2 rounded-sm px-1 py-1 focus-within:bg-muted hover:bg-muted">
                          <input
                            type="checkbox"
                            className="size-3.5 shrink-0 accent-[var(--primary)]"
                            checked={p.ticked}
                            disabled={cleaning}
                            onChange={() => toggle(p)}
                          />
                          <span className="flex min-w-0 flex-1 flex-col">
                            <span className="flex min-w-0 items-baseline gap-1.5">
                              <span className="truncate text-ui text-foreground" title={p.label}>
                                {p.label}
                              </span>
                              {p.review && (
                                <Badge tone="outline" title={t("reclaim.room.reviewTitle")}>
                                  {t("reclaim.room.review")}
                                </Badge>
                              )}
                            </span>
                            {p.note && (
                              <span className="truncate text-fine text-muted-foreground" title={p.note}>
                                {p.note}
                              </span>
                            )}
                          </span>
                          <span className="shrink-0 text-fine text-muted-foreground">{p.age}</span>
                          <span className="tnum w-16 shrink-0 text-right font-mono text-meta text-foreground">{p.size}</span>
                        </label>
                      </li>
                    ))}
                  </ul>
                </li>
              ))}
            </ul>
          )}

          <p className="text-fine text-muted-foreground [text-wrap:pretty]">{room.note}</p>

          {room.targets.length > 0 &&
            (cleaning ? (
              <CleanSheet
                selection={{ kind: "items", items: ticked.map((p) => ({ target: p.target, path: p.path })) }}
                onClose={() => setCleaning(false)}
                onDone={(r) => {
                  setCleaning(false);
                  setRoom(null);
                  setUnticked(new Set());
                  onDone(r);
                }}
              />
            ) : (
              <div className="flex items-center gap-3">
                <p className="min-w-0 flex-1 truncate text-fine text-muted-foreground">
                  <span className="tnum text-soft-foreground">
                    {t("reclaim.room.picked", { count: room.count })}
                  </span>
                  {room.review_count > 0 && ` · ${t("reclaim.room.toReview", { count: room.review_count })}`}
                  {` · ${t("reclaim.room.confirmNote")}`}
                </p>
                <Button variant="soft" disabled={busy || ticked.length === 0} onClick={() => setCleaning(true)}>
                  {ticked.length === 0 ? t("reclaim.room.moveNone") : t("reclaim.room.move", { size: room.picked_label })}
                </Button>
              </div>
            ))}
        </div>
      )}
    </section>
  );
}

/** Free now, what the picks add, and the goal as a marker; the shares are Rust's. */
function RoomBar({ room }: { room: MakeRoom }) {
  const { t } = useT();
  const pct = (share: number) => `${Math.max(0, Math.min(1, share)) * 100}%`;
  return (
    <div className="relative">
      <div
        className="flex h-2.5 overflow-hidden rounded-full bg-muted"
        role="img"
        aria-label={t("reclaim.room.barLabel", { now: room.free_now_label, after: room.free_after_label, goal: room.goal_label })}
      >
        <span className="h-full bg-muted-foreground/40" style={{ width: pct(room.free_now_share) }} />
        <span className={`h-full ${classFill("safe")}`} style={{ width: pct(room.picked_share) }} />
      </div>
      <span
        aria-hidden
        className="absolute -top-0.5 h-3.5 w-px bg-foreground"
        style={{ left: pct(room.goal_share) }}
        title={t("reclaim.room.goal", { goal: room.goal_label })}
      />
    </div>
  );
}
