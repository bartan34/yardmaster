import { useEffect, useRef, useState } from "react";
import { Icon } from "../components/icons";
import { Button, Card, Notice, Select, SkeletonRows } from "../components/ui";
import { useT } from "../i18n";
import { hygieneScanStatus, onHygieneScan, scanSecrets } from "../lib/ipc";
import { KNOWN_AGENTS, type ScanStatus, type SecretGroupRow, type SecretsPayload, type SecretsRequest } from "../types";
import { TrashStage, type TrashMove } from "./HygieneTrash";

export type AgentChoice = "all" | NonNullable<SecretsRequest["agent"]>;

export type ScanState =
  | { status: "idle" }
  | { status: "scanning"; last: { agent: AgentChoice; payload: SecretsPayload } | null }
  | { status: "done"; agent: AgentChoice; payload: SecretsPayload }
  | { status: "error"; message: string };

export interface SecretsScan {
  state: ScanState;
  /** The stored scan record (schedule, last scheduled scan), live through `onHygieneScan`. */
  status: ScanStatus | null;
  /** A scheduled scan finished after the one shown. */
  finished: boolean;
  agent: AgentChoice;
  setAgent: (agent: AgentChoice) => void;
  scan: () => void;
  /** The newest result, also while scanning again. */
  payload: SecretsPayload | null;
  refreshStatus: () => void;
}

/** The credential scan: only on a click (it reads every transcript); the schedule runs in Rust. */
export function useSecretsScan(): SecretsScan {
  const [state, setState] = useState<ScanState>({ status: "idle" });
  const [status, setStatus] = useState<ScanStatus | null>(null);
  const [finished, setFinished] = useState(false);
  const [agent, setAgent] = useState<AgentChoice>("all");
  const scanSeq = useRef(0);
  const mounted = useRef(true);
  const agentRef = useRef(agent);
  agentRef.current = agent;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      scanSeq.current += 1;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    hygieneScanStatus()
      .then((s) => {
        if (!cancelled) setStatus((cur) => cur ?? s);
      })
      .catch(() => undefined);
    void onHygieneScan((s) => {
      if (cancelled) return;
      setStatus(s);
      if (!s.running) setFinished(true);
    })
      .then((un) => {
        if (cancelled) un();
        else unlisten = un;
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const scan = () => {
    const mine = ++scanSeq.current;
    const targetAgent = agentRef.current;
    setState((s) => ({
      status: "scanning",
      last: s.status === "done" ? { agent: s.agent, payload: s.payload } : s.status === "scanning" ? s.last : null,
    }));
    const request: SecretsRequest = targetAgent === "all" ? {} : { agent: targetAgent };
    scanSecrets(request)
      .then((payload) => {
        if (!mounted.current || scanSeq.current !== mine) return;
        setStatus(payload.status);
        setFinished(false);
        setState({ status: "done", agent: targetAgent, payload });
      })
      .catch((e: unknown) => {
        if (!mounted.current || scanSeq.current !== mine) return;
        setState({ status: "error", message: String(e) });
      });
  };

  const refreshStatus = () => {
    hygieneScanStatus()
      .then((s) => {
        if (mounted.current) setStatus(s);
      })
      .catch(() => undefined);
  };

  const payload = state.status === "done" ? state.payload : state.status === "scanning" ? (state.last?.payload ?? null) : null;
  return { state, status, finished, agent, setAgent, scan, payload, refreshStatus };
}

/**
 * A finding's chat: `SecretHitRow.session_key` is `agent:id`; the id after the first colon is
 * what `PruneRequest.ids` takes. Hits without a key (config files) are not chats.
 */
export function sessionId(key: string | null): string | null {
  if (!key) return null;
  const i = key.indexOf(":");
  return i >= 0 && i < key.length - 1 ? key.slice(i + 1) : null;
}

/**
 * Distinct chat ids across every group (`session_keys` covers hits beyond the listed
 * ones), and how many listed hits are not in a chat.
 */
export function chatIds(groups: SecretGroupRow[]): { ids: string[]; skipped: number } {
  const ids = new Set<string>();
  let skipped = 0;
  for (const g of groups) {
    for (const key of g.session_keys) {
      const id = sessionId(key);
      if (id) ids.add(id);
    }
    for (const h of g.hits) if (!h.session_key) skipped += 1;
  }
  return { ids: [...ids], skipped };
}

/**
 * The fingerprint Rust puts at the front of a group's key (`<fingerprint>:<kind>`): a hash
 * of the value, never the value. Shown only when it reads as one.
 */
function fingerprint(group: SecretGroupRow): string | null {
  const suffix = `:${group.kind}`;
  if (!group.key.endsWith(suffix)) return null;
  const fp = group.key.slice(0, -suffix.length);
  return /^[0-9a-f]{6,64}$/i.test(fp) ? fp : null;
}

/**
 * Credentials as a table: kind, key name, confidence, places, sessions, fingerprint. A row
 * opens to its places, each with the masked line only. New and open rows sit on a wash with
 * a full hairline ring; "New" is also said in words.
 */
export function Credentials({
  scan,
  trash,
  newOnly,
  onShowAll,
  onOpenHistory,
}: {
  scan: SecretsScan;
  trash: TrashMove;
  newOnly: boolean;
  onShowAll: () => void;
  onOpenHistory: (key: string) => void;
}) {
  const { t } = useT();
  const { state, status, finished, payload } = scan;
  const shownAgent = state.status === "done" ? state.agent : state.status === "scanning" ? (state.last?.agent ?? scan.agent) : scan.agent;
  const stale = payload !== null && shownAgent !== scan.agent;
  const groups = payload ? (newOnly ? payload.groups.filter((g) => g.is_new) : payload.groups) : [];
  const chats = payload ? chatIds(payload.groups) : { ids: [], skipped: 0 };
  const agents: { value: AgentChoice; label: string }[] = [{ value: "all", label: t("hygiene.allAgents") }, ...KNOWN_AGENTS];
  const scanning = state.status === "scanning";

  return (
    <section aria-labelledby="hy-creds" className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <div className="min-w-0 flex-1">
          <h2 id="hy-creds" className="text-heading font-strong tracking-[-0.01em] text-foreground">
            {t("hygiene.creds.title")}
          </h2>
          <p className="tnum truncate text-meta text-muted-foreground">
            {payload ? t("hygiene.creds.meta", { detail: payload.detail }) : t("hygiene.creds.metaIdle")}
          </p>
        </div>
        <Select<AgentChoice> label={t("hygiene.agent")} value={scan.agent} options={agents} onChange={scan.setAgent} size="sm" />
        {stale && (
          <Button size="sm" variant="secondary" disabled={scanning} onClick={scan.scan} title={t("hygiene.scan.againAgentTitle")}>
            {t("hygiene.scan.againAgent")}
          </Button>
        )}
        {chats.ids.length > 0 && (
          <Button
            size="sm"
            icon={<Icon.Trash />}
            disabled={trash.open || scanning}
            onClick={() => trash.review(chats.ids, t("hygiene.trash.allChats", { count: chats.ids.length }))}
            title={t("hygiene.archive.allTitle")}
          >
            {t("hygiene.archive.all", { count: chats.ids.length })}
          </Button>
        )}
      </div>

      {finished && status && !status.running && payload && status.last !== payload.status.last && (
        <p className="text-fine text-soft-foreground">{t("hygiene.scan.finished")}</p>
      )}
      <TrashStage move={trash} />
      {chats.skipped > 0 && chats.ids.length > 0 && <p className="text-fine text-muted-foreground">{t("hygiene.archive.skipped", { count: chats.skipped })}</p>}

      {state.status === "error" && <Notice tone="destructive">{state.message}</Notice>}
      {!payload ? (
        scanning ? (
          <Card padding="sm">
            <SkeletonRows count={4} />
          </Card>
        ) : (
          <ScanPrompt status={status} onScan={scan.scan} />
        )
      ) : groups.length === 0 ? (
        <Card padding="sm">
          <p className="px-1.5 py-3 text-center text-meta text-muted-foreground">{newOnly ? t("hygiene.creds.noneNew") : t("hygiene.empty.none")}</p>
          {newOnly && (
            <div className="flex justify-center pb-2">
              <Button size="sm" onClick={onShowAll}>
                {t("hygiene.since.showAll")}
              </Button>
            </div>
          )}
        </Card>
      ) : (
        <Card padding="none" className={`@container transition-opacity duration-[var(--dur)] ${scanning || stale ? "opacity-60" : ""}`}>
          <CredTable groups={groups} busy={trash.open || scanning} onOpenHistory={onOpenHistory} onTrash={(id, title) => trash.review([id], title)} />
        </Card>
      )}

      {payload && (
        <div className="text-fine text-muted-foreground">
          <p>{t("hygiene.masked")}</p>
          {payload.notes.map((n) => (
            <p key={n} className="mt-0.5">
              {n}
            </p>
          ))}
        </div>
      )}
    </section>
  );
}

function ScanPrompt({ status, onScan }: { status: ScanStatus | null; onScan: () => void }) {
  const { t } = useT();
  return (
    <Card padding="md">
      <div className="flex flex-col items-center gap-2 px-4 py-4 text-center">
        <span className="grid h-10 w-10 place-items-center rounded-full bg-muted text-muted-foreground" aria-hidden>
          <Icon.Shield />
        </span>
        <p className="text-title font-medium text-foreground">{t("hygiene.scan.title")}</p>
        <p className="text-meta leading-snug text-muted-foreground [text-wrap:balance]">{t("hygiene.scan.hint")}</p>
        {status && (
          <div className="text-fine text-muted-foreground">
            {status.running && <p>{t("hygiene.scan.running")}</p>}
            {status.last && <p>{status.last}</p>}
          </div>
        )}
        <Button variant="secondary" size="sm" icon={<Icon.Refresh />} onClick={onScan}>
          {t("hygiene.scan.now")}
        </Button>
      </div>
    </Card>
  );
}

/** Credential | Key | Confidence | Places | Sessions | Fingerprint; the last two leave on narrow cards. */
const COLS = "grid grid-cols-[minmax(0,1.6fr)_minmax(0,1fr)_92px_56px] @xl:grid-cols-[minmax(0,1.6fr)_minmax(0,1fr)_92px_56px_64px_104px] items-center gap-3";

function CredTable({
  groups,
  busy,
  onOpenHistory,
  onTrash,
}: {
  groups: SecretGroupRow[];
  busy: boolean;
  onOpenHistory: (key: string) => void;
  onTrash: (id: string, title: string) => void;
}) {
  const { t } = useT();
  const [open, setOpen] = useState<string | null>(null);
  return (
    <div className="flex flex-col p-1.5">
      <div aria-hidden className={`${COLS} px-2.5 pt-1.5 pb-2 text-fine text-muted-foreground`}>
        <span>{t("hygiene.col.credential")}</span>
        <span>{t("hygiene.col.key")}</span>
        <span>{t("hygiene.col.confidence")}</span>
        <span className="text-right">{t("hygiene.col.places")}</span>
        <span className="hidden text-right @xl:block">{t("hygiene.col.sessions")}</span>
        <span className="hidden @xl:block">{t("hygiene.col.fingerprint")}</span>
      </div>
      <ul aria-label={t("hygiene.creds.title")} className="flex flex-col gap-1">
        {groups.map((g) => (
          <CredRow
            key={g.key}
            group={g}
            open={open === g.key}
            onToggle={() => setOpen((o) => (o === g.key ? null : g.key))}
            busy={busy}
            onOpenHistory={onOpenHistory}
            onTrash={onTrash}
          />
        ))}
      </ul>
    </div>
  );
}

function CredRow({
  group,
  open,
  onToggle,
  busy,
  onOpenHistory,
  onTrash,
}: {
  group: SecretGroupRow;
  open: boolean;
  onToggle: () => void;
  busy: boolean;
  onOpenHistory: (key: string) => void;
  onTrash: (id: string, title: string) => void;
}) {
  const { t } = useT();
  const fp = fingerprint(group);
  const hitsId = `hy-hits-${group.key}`;
  // State as a wash and a full ring, never a side stripe.
  const surface = group.is_new
    ? "bg-primary/7 shadow-[inset_0_0_0_1px_color-mix(in_oklab,var(--primary)_26%,transparent)]"
    : open
      ? "bg-muted/70 shadow-[inset_0_0_0_1px_var(--border)]"
      : "hover:bg-muted/60";
  return (
    <li className={`rounded-md transition-colors duration-[var(--dur)] ${surface}`}>
      <div className={`${COLS} px-2.5 py-2`}>
        <span className="min-w-0">
          <button
            type="button"
            aria-expanded={open}
            aria-controls={open ? hitsId : undefined}
            onClick={onToggle}
            className="flex w-full min-w-0 items-center gap-1.5 text-left"
          >
            <span aria-hidden className="inline-flex shrink-0 text-muted-foreground [&_svg]:h-3.5 [&_svg]:w-3.5">
              <Icon.Chevron open={open} />
            </span>
            <span className="min-w-0">
              <span className="flex min-w-0 items-baseline gap-2">
                <span className="truncate text-ui font-strong text-foreground">{group.label}</span>
                {group.is_new && (
                  <span className="shrink-0 text-fine font-strong text-primary-ink" title={t("hygiene.group.newTitle")}>
                    {t("hygiene.group.new")}
                  </span>
                )}
              </span>
              {group.kind !== group.label && <span className="block truncate text-fine text-muted-foreground">{group.kind}</span>}
            </span>
          </button>
        </span>
        <span className="min-w-0 truncate font-mono text-meta text-soft-foreground" title={group.key_name ?? undefined}>
          <span className="sr-only">{t("hygiene.col.key")}: </span>
          {group.key_name ?? "—"}
        </span>
        <span>
          <span className="sr-only">{t("hygiene.col.confidence")}: </span>
          <Confidence level={group.confidence} />
        </span>
        <span className="tnum text-right font-mono text-meta text-foreground">
          <span className="sr-only">{t("hygiene.col.places")}: </span>
          {group.places}
        </span>
        <span className="tnum hidden text-right font-mono text-meta text-foreground @xl:block">
          <span className="sr-only">{t("hygiene.col.sessions")}: </span>
          {group.sessions}
        </span>
        <span className="hidden truncate font-mono text-fine text-muted-foreground @xl:block" title={fp ? t("hygiene.col.fingerprintTitle") : undefined}>
          <span className="sr-only">{t("hygiene.col.fingerprint")}: </span>
          {fp ?? "—"}
        </span>
      </div>
      {open && (
        <ul id={hitsId} aria-label={t("hygiene.creds.places", { label: group.label })} className="flex flex-col gap-1 px-2.5 pb-2.5 pl-8">
          <li className="tnum pb-0.5 text-fine text-muted-foreground">
            {t("hygiene.group.places", { count: group.places })} · {t("hygiene.group.sessions", { count: group.sessions })} ·{" "}
            {t("hygiene.group.files", { count: group.files })}
            {fp && <span className="@xl:hidden"> · {fp}</span>}
          </li>
          {group.hits.map((h) => {
            const id = sessionId(h.session_key);
            return (
              <li key={h.key} className="flex flex-col gap-1 rounded-md bg-background/60 px-2.5 py-2 shadow-[inset_0_0_0_1px_var(--border)]">
                <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-meta">
                  <span className="text-soft-foreground">{h.where}</span>
                  <span className="min-w-0 flex-1 truncate font-mono text-muted-foreground" title={h.path}>
                    {h.file}:{h.line}
                  </span>
                  {h.session_key && (
                    <span className="flex shrink-0 gap-1">
                      {id && (
                        <Button
                          size="xs"
                          icon={<Icon.Trash />}
                          disabled={busy}
                          onClick={() => onTrash(id, h.session_label ?? h.file)}
                          title={t("hygiene.group.archiveTitle")}
                        >
                          {t("hygiene.group.archive")}
                        </Button>
                      )}
                      <Button size="xs" onClick={() => onOpenHistory(h.session_key ?? "")} title={h.session_label ?? t("hygiene.group.openListTitle")}>
                        {t("hygiene.group.openHistory")}
                      </Button>
                    </span>
                  )}
                </div>
                {h.session_label && <div className="truncate text-fine text-muted-foreground">{h.session_label}</div>}
                <div className="break-all font-mono text-meta text-soft-foreground">{h.preview}</div>
              </li>
            );
          })}
          {group.more > 0 && <li className="text-fine text-muted-foreground">{t("hygiene.group.more", { count: group.more })}</li>}
        </ul>
      )}
    </li>
  );
}

/** Three bars and the word: high fills three, medium two. */
function Confidence({ level }: { level: SecretGroupRow["confidence"] }) {
  const { t } = useT();
  const filled = level === "high" ? 3 : 2;
  return (
    <span className="inline-flex items-center gap-1.5">
      <span aria-hidden className="flex items-end gap-[2px]">
        {[0, 1, 2].map((i) => (
          <span key={i} className={`w-[3px] rounded-[1px] ${i < filled ? "bg-chart-1" : "bg-kind-4"}`} style={{ height: 6 + i * 3 }} />
        ))}
      </span>
      <span className={`text-meta ${level === "high" ? "font-medium text-foreground" : "text-muted-foreground"}`}>{t(`hygiene.conf.${level}`)}</span>
    </span>
  );
}
