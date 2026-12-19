import { useEffect, useRef, useState, type ReactNode } from "react";
import { Popover } from "../components/Floating";
import { Icon } from "../components/icons";
import { Button, Card, Notice, Segmented, Skeleton, Switch, SwitchButton } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import { useT } from "../i18n";
import { getConfig, patchSettings } from "../lib/ipc";
import type { AppSettings, HygieneScan, ScanStatus, SecretsPayload } from "../types";
import { Audit } from "./HygieneAudit";
import { perDay, Risks, Sparkbars, useRiskWeek } from "./HygieneRisks";
import { Credentials, useSecretsScan } from "./HygieneSecrets";
import { useTrashMove } from "./HygieneTrash";
import { ViewHeader } from "./ViewHeader";

/**
 * What agents leaked and what they did, as one report: three tiles (credentials, risky
 * actions this week, the scheduled scan), a callout for credentials seen for the first
 * time, the credentials table, risky actions by kind and day, and one session's audit.
 * Transcripts are never edited; a chat that holds a credential can be moved, whole, to the
 * Trash (dry run first). Every label of a finding is made in Rust (`hygiene_view.rs`); the
 * values themselves never reach this view.
 */
export function HygieneView({
  sessions,
  onOpenHistory,
  settings,
}: {
  sessions: SessionsState;
  onOpenHistory: (key: string) => void;
  /** The app settings when the shell passes them; otherwise read here (`useSchedule`). */
  settings?: AppSettings;
}) {
  const { t } = useT();
  const scan = useSecretsScan();
  const week = useRiskWeek();
  const [riskRound, setRiskRound] = useState(0);
  const [newOnly, setNewOnly] = useState(false);
  const [target, setTarget] = useState<{ key: string; index: number } | null>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const auditRef = useRef<HTMLDivElement>(null);
  const schedule = useSchedule(settings, rootRef, scan.refreshStatus);

  const scanned = scan.payload !== null;
  const afterMove = () => {
    sessions.refresh();
    if (scanned) scan.scan();
    week.refresh();
    setRiskRound((r) => r + 1);
  };
  const credsTrash = useTrashMove(afterMove);
  const scanning = scan.state.status === "scanning";

  const scanAll = () => {
    credsTrash.close();
    scan.scan();
    week.refresh();
    setRiskRound((r) => r + 1);
  };

  const fresh = scan.payload?.groups.filter((g) => g.is_new) ?? [];

  return (
    <div ref={rootRef} className="flex h-full flex-col">
      <ViewHeader title={t("hygiene.title")} subtitle={t("hygiene.subtitle")}>
        <Button variant="secondary" size="sm" icon={<Icon.Refresh />} busy={scanning} onClick={scanAll} title={t("hygiene.scan.hint")}>
          {scanning ? t("hygiene.scan.scanning") : scanned ? t("hygiene.scan.again") : t("hygiene.scan.now")}
        </Button>
      </ViewHeader>
      <main className="scroll @container flex-1 overflow-y-auto px-[var(--view-pad)] pt-2 pb-6">
        <div className="flex flex-col gap-6">
          <div className="flex flex-col gap-3">
            <div className="grid grid-cols-2 gap-3 @3xl:grid-cols-3">
              <CredentialsTile payload={scan.payload} scanning={scanning} status={scan.status} />
              <RisksTile week={week} />
              <ScheduleTile schedule={schedule} status={scan.status} className="col-span-2 @3xl:col-span-1" />
            </div>
            {fresh.length > 0 && (
              <SinceCallout groups={fresh} last={scan.status?.last ?? null} newOnly={newOnly} onToggle={() => setNewOnly((v) => !v)} />
            )}
          </div>

          <Credentials scan={scan} trash={credsTrash} newOnly={newOnly && fresh.length > 0} onShowAll={() => setNewOnly(false)} onOpenHistory={onOpenHistory} />

          <Risks
            round={riskRound}
            onOpen={(key, index) => {
              setTarget({ key, index });
              auditRef.current?.scrollIntoView({ block: "start" });
            }}
          />

          <div ref={auditRef} className="scroll-mt-3">
            <Audit sessions={sessions} target={target} onClearTarget={() => setTarget(null)} onMoved={afterMove} />
          </div>
        </div>
      </main>
    </div>
  );
}

/* --- tiles ------------------------------------------------------------------------------ */

function Tile({ icon, label, trailing, children, className = "" }: { icon: ReactNode; label: string; trailing?: ReactNode; children: ReactNode; className?: string }) {
  return (
    <Card padding="none" className={`flex min-h-[112px] flex-col gap-1.5 px-4 py-3.5 ${className}`}>
      <div className="flex min-h-5 items-center gap-1.5 text-meta text-muted-foreground">
        <span aria-hidden className="inline-flex shrink-0 [&_svg]:h-3.5 [&_svg]:w-3.5">
          {icon}
        </span>
        <span className="min-w-0 flex-1 truncate">{label}</span>
        {trailing}
      </div>
      {children}
    </Card>
  );
}

function Big({ value, small }: { value: string; small?: string }) {
  return (
    <p className="flex min-w-0 items-baseline gap-1.5">
      <span className="numeral tnum text-figure text-foreground">{value}</span>
      {small && <span className="truncate text-meta text-muted-foreground">{small}</span>}
    </p>
  );
}

function TileSkeleton() {
  return (
    <div aria-hidden className="flex flex-col gap-2 pt-1">
      <Skeleton className="h-6 w-20" />
      <Skeleton className="h-2.5 w-3/4" />
    </div>
  );
}

function CredentialsTile({ payload, scanning, status }: { payload: SecretsPayload | null; scanning: boolean; status: ScanStatus | null }) {
  const { t } = useT();
  if (!payload) {
    return (
      <Tile icon={<Icon.Shield />} label={t("hygiene.tile.creds")}>
        {scanning ? (
          <TileSkeleton />
        ) : (
          <>
            <Big value="—" small={t("hygiene.tile.notScanned")} />
            <p className="text-meta text-muted-foreground [text-wrap:pretty]">{status?.last ?? t("hygiene.tile.scanHint")}</p>
          </>
        )}
      </Tile>
    );
  }
  const places = payload.groups.reduce((a, g) => a + g.places, 0);
  const fresh = payload.groups.filter((g) => g.is_new).length;
  return (
    <Tile icon={<Icon.Shield />} label={t("hygiene.tile.creds")}>
      <Big value={String(payload.groups.length)} small={payload.groups.length ? t("hygiene.tile.inPlaces", { count: places }) : t("hygiene.tile.found")} />
      <p className="flex min-w-0 flex-wrap items-baseline gap-x-1.5 text-meta text-muted-foreground">
        {fresh > 0 && <span className="font-strong text-primary-ink">{t("hygiene.group.new")}</span>}
        <span>
          {[fresh > 0 ? t("hygiene.tile.newCount", { count: fresh }) : null, payload.groups.length ? t("hygiene.tile.high", { count: payload.high }) : payload.detail]
            .filter(Boolean)
            .join(" · ")}
        </span>
      </p>
    </Tile>
  );
}

function RisksTile({ week }: { week: ReturnType<typeof useRiskWeek> }) {
  const { t } = useT();
  const { payload, error } = week;
  if (!payload) {
    return (
      <Tile icon={<RiskGlyph />} label={t("hygiene.tile.risks")}>
        {error ? <p className="text-meta text-destructive-ink [text-wrap:pretty]">{error}</p> : <TileSkeleton />}
      </Tile>
    );
  }
  const days = perDay(payload.rows, 7, new Date());
  const total = payload.rows.reduce((a, r) => a + r.count, 0);
  const sessions = new Set(payload.rows.map((r) => r.session_key)).size;
  const today = days[days.length - 1] ?? 0;
  return (
    <Tile icon={<RiskGlyph />} label={t("hygiene.tile.risks")}>
      <div className="flex items-end gap-3">
        <div className="min-w-0 flex-1">
          <Big value={`${total}${payload.more > 0 ? "+" : ""}`} small={total ? t("hygiene.tile.inSessions", { count: sessions }) : t("hygiene.tile.thisWeek")} />
        </div>
        <Sparkbars values={days} label={t("hygiene.tile.spark", { counts: days.join(", ") })} />
      </div>
      <p className="truncate text-meta text-muted-foreground">{total ? t("hygiene.tile.today", { count: today }) : payload.detail}</p>
    </Tile>
  );
}

function RiskGlyph() {
  return (
    <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
      <path d="M8 2.5 14 13H2L8 2.5ZM8 6.5v3M8 11.3v.1" />
    </svg>
  );
}

/* --- the scheduled scan ------------------------------------------------------------------- */

type ScheduleFields = Pick<AppSettings, "hygiene_scan" | "notify_hygiene">;

interface Schedule {
  value: ScheduleFields | null;
  problem: string | null;
  save: (patch: Partial<ScheduleFields>) => void;
}

/**
 * The scheduled scan's two settings, the same `hygiene_scan` and `notify_hygiene` that
 * Settings → Hygiene writes (`patchSettings`). Passed in when the shell has them; otherwise
 * read here, and read again whenever the view comes into sight, so a change made in
 * Settings shows.
 */
function useSchedule(settings: AppSettings | undefined, root: React.RefObject<HTMLElement | null>, onSaved: () => void): Schedule {
  const [local, setLocal] = useState<ScheduleFields | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const mounted = useRef(true);

  const read = () => {
    getConfig()
      .then((c) => {
        if (mounted.current) setLocal({ hygiene_scan: c.config.app.hygiene_scan, notify_hygiene: c.config.app.notify_hygiene });
      })
      .catch(() => undefined);
  };

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    if (settings) return;
    const el = root.current;
    if (!el) return;
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) read();
    });
    observer.observe(el);
    return () => observer.disconnect();
    // `read` only sets state; the observer lives as long as the view.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [settings, root]);

  const value = settings ? { hygiene_scan: settings.hygiene_scan, notify_hygiene: settings.notify_hygiene } : local;

  const save = (patch: Partial<ScheduleFields>) => {
    setProblem(null);
    setLocal((cur) => (cur ? { ...cur, ...patch } : cur));
    patchSettings(patch)
      .then(() => {
        if (!mounted.current) return;
        onSaved();
        if (!settings) read();
      })
      .catch((e: unknown) => {
        if (!mounted.current) return;
        setProblem(String(e));
        if (!settings) read();
      });
  };

  return { value, problem, save };
}

function scheduleWord(scan: HygieneScan): "off" | "sixHours" | "daily" | "weekly" {
  return scan === "six_hours" ? "sixHours" : scan;
}

function ScheduleTile({ schedule, status, className }: { schedule: Schedule; status: ScanStatus | null; className: string }) {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLButtonElement>(null);
  const { value } = schedule;
  const on = value !== null && value.hygiene_scan !== "off";
  return (
    <Tile
      icon={<Icon.Clock />}
      label={t("hygiene.tile.schedule")}
      className={className}
      trailing={
        <SwitchButton
          label={t("hygiene.tile.schedule")}
          checked={on}
          disabled={value === null}
          onChange={(next) => schedule.save({ hygiene_scan: next ? "daily" : "off" })}
        />
      }
    >
      {value === null ? (
        <TileSkeleton />
      ) : (
        <>
          <div className="flex items-baseline gap-2">
            <Big value={t(`hygiene.schedule.${scheduleWord(value.hygiene_scan)}`)} />
            <Button size="xs" buttonRef={anchor} onClick={() => setOpen((o) => !o)} trailing={<Icon.Chevron open={open} />}>
              {t("hygiene.schedule.change")}
            </Button>
          </div>
          <p className="text-meta text-muted-foreground [text-wrap:pretty]">
            {[status?.schedule ?? null, on && value.notify_hygiene ? t("hygiene.tile.notifies") : null].filter(Boolean).join(" · ")}
          </p>
          {schedule.problem && <p className="text-meta text-destructive-ink">{schedule.problem}</p>}
        </>
      )}
      <Popover anchor={anchor} open={open && value !== null} onClose={() => setOpen(false)} label={t("hygiene.tile.schedule")} placement="bottom-start" width={380} className="p-4">
        {value && <SchedulePanel schedule={schedule} value={value} status={status} />}
      </Popover>
    </Tile>
  );
}

function SchedulePanel({ schedule, value, status }: { schedule: Schedule; value: ScheduleFields; status: ScanStatus | null }) {
  const { t } = useT();
  const options: { value: HygieneScan; label: string }[] = [
    { value: "off", label: t("hygiene.schedule.off") },
    { value: "six_hours", label: t("hygiene.schedule.sixHours") },
    { value: "daily", label: t("hygiene.schedule.daily") },
    { value: "weekly", label: t("hygiene.schedule.weekly") },
  ];
  return (
    <div className="flex flex-col gap-3">
      <h3 className="text-title font-strong text-foreground">{t("hygiene.tile.schedule")}</h3>
      <Segmented label={t("hygiene.tile.schedule")} value={value.hygiene_scan} options={options} onChange={(v) => schedule.save({ hygiene_scan: v })} overflow="scroll" />
      <p className="text-meta text-muted-foreground [text-wrap:pretty]">
        {t("hygiene.schedule.hint")}
        {status?.schedule && ` ${status.schedule}.`}
      </p>
      <Switch
        label={t("hygiene.schedule.notify")}
        hint={t("hygiene.schedule.notifyHint")}
        checked={value.notify_hygiene}
        disabled={value.hygiene_scan === "off"}
        onChange={(v) => schedule.save({ notify_hygiene: v })}
      />
      {schedule.problem && <Notice tone="destructive">{schedule.problem}</Notice>}
      <p className="border-t border-border pt-2.5 text-fine text-muted-foreground">{t("hygiene.schedule.same")}</p>
    </div>
  );
}

/* --- since the last scan ------------------------------------------------------------------- */

function SinceCallout({
  groups,
  last,
  newOnly,
  onToggle,
}: {
  groups: SecretsPayload["groups"];
  last: string | null;
  newOnly: boolean;
  onToggle: () => void;
}) {
  const { t, lang } = useT();
  const list = new Intl.ListFormat(lang, { type: "conjunction" }).format(groups.map((g) => t("hygiene.since.item", { label: g.label, count: g.places })));
  return (
    <Notice
      tone="info"
      title={t("hygiene.since.title", { count: groups.length })}
      action={
        <Button size="sm" variant="secondary" onClick={onToggle}>
          {newOnly ? t("hygiene.since.showAll") : t("hygiene.since.showNew")}
        </Button>
      }
    >
      {t("hygiene.since.body", { list })}
      {last && <span className="mt-0.5 block text-fine text-muted-foreground">{last}</span>}
    </Notice>
  );
}
