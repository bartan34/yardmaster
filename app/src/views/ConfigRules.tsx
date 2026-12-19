import { useEffect, useState } from "react";
import { Button, SectionLabel } from "../components/ui";
import { useT } from "../i18n";
import { listRuleBackups } from "../lib/ipc";
import type { ConfigDrift, ConfigRule, ConfigRuleDrift, RuleBackupsPayload } from "../types";
import { AgentMarks, Empty, Row, RowActions, messageOf, useOpenSet } from "./ConfigParts";

/** A dot before the drift words: the accent when the two files differ, quiet otherwise. */
function DriftMark({ drift }: { drift: ConfigRuleDrift }) {
  const differs = drift.state === "different";
  return (
    <span className="inline-flex min-w-0 shrink items-center gap-1.5 text-meta">
      <span aria-hidden className={`h-1.5 w-1.5 shrink-0 rounded-full ${differs ? "bg-primary" : "bg-muted-foreground/50"}`} />
      <span className={`truncate ${differs ? "text-soft-foreground" : "text-muted-foreground"}`}>{drift.label}</span>
    </span>
  );
}

/**
 * Rule files: who loads each, where, how many tokens, and how it relates to its drift
 * partner. Editable files can be edited, have drift fixed, or be restored from a backup
 * Yardmaster took; each is a rule edit with a diff first (`plan_rule_edit`).
 */
export function Rules({
  rules,
  drift,
  busy,
  reload,
  onEdit,
  onFixDrift,
  onRestore,
}: {
  rules: ConfigRule[];
  drift: ConfigDrift[];
  busy: boolean;
  /** Bumped after a change; open backup lists read again. */
  reload: number;
  onEdit: (path: string, file: string) => void;
  onFixDrift: (path: string) => void;
  onRestore: (path: string, backup: string) => void;
}) {
  const { t } = useT();
  const [open, toggle] = useOpenSet();
  if (rules.length === 0) return <Empty title={t("config.rules.emptyTitle")} hint={t("config.rules.emptyHint")} />;
  const fix = (path: string) => drift.find((d) => d.fixable && d.path === path);
  return (
    <>
      <SectionLabel>{t("config.rules.title")}</SectionLabel>
      <ul className="flex flex-col gap-px">
        {rules.map((r) => {
          const fixable = fix(r.path);
          const showBackups = open.has(r.key);
          return (
            <Row key={r.key} focusKey={r.key}>
              <div className="flex min-w-0 items-baseline gap-2">
                <span className="min-w-0 shrink truncate font-mono text-title text-foreground" title={r.path}>
                  {r.file}
                </span>
                {r.drift && <DriftMark drift={r.drift} />}
                {(r.editable || fixable) && (
                  <RowActions>
                    {fixable && (
                      <Button
                        size="sm"
                        disabled={busy}
                        title={
                          fixable.state === "different"
                            ? t("config.rules.fixDifferent", { left: fixable.left, right: fixable.right })
                            : t("config.rules.fixSame", { left: fixable.left, right: fixable.right })
                        }
                        onClick={() => onFixDrift(r.path)}
                      >
                        {t("config.rules.fixDrift")}
                      </Button>
                    )}
                    {r.editable && (
                      <Button size="sm" title={t("config.rules.backupsTitle")} onClick={() => toggle(r.key)}>
                        {showBackups ? t("config.rules.hideBackups") : t("config.rules.backups")}
                      </Button>
                    )}
                    {r.editable && (
                      <Button size="sm" disabled={busy} title={t("config.rules.editTitle", { file: r.file })} onClick={() => onEdit(r.path, r.file)}>
                        {t("config.rules.edit")}
                      </Button>
                    )}
                  </RowActions>
                )}
              </div>
              <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-0.5 text-meta text-muted-foreground">
                <AgentMarks ids={r.reader_ids} labels={r.readers} className="text-soft-foreground" />
                <span className="truncate">{r.scope_label}</span>
                <span className="tnum" title={t("config.rules.estimate", { adds: r.adds })}>
                  {r.tokens_label}
                </span>
                <span className="tnum">
                  {[t("config.rules.lines", { count: r.lines }), r.size, r.modified, r.link_to ? t("config.rules.linkTo", { target: r.link_to }) : ""].filter(Boolean).join(" · ")}
                </span>
              </div>
              {showBackups && <Backups path={r.path} busy={busy} reload={reload} onRestore={(name) => onRestore(r.path, name)} />}
            </Row>
          );
        })}
      </ul>
    </>
  );
}

/** The backups of one rule file, newest first, each with how restoring it would change the file. */
function Backups({ path, busy, reload, onRestore }: { path: string; busy: boolean; reload: number; onRestore: (name: string) => void }) {
  const { t } = useT();
  const [list, setList] = useState<RuleBackupsPayload | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    setError(null);
    listRuleBackups({ path })
      .then((payload) => {
        if (!cancelled) setList(payload);
      })
      .catch((err: unknown) => {
        if (!cancelled) setError(messageOf(err));
      });
    return () => {
      cancelled = true;
    };
  }, [path, reload]);
  if (error) return <p className="pl-3 text-meta text-destructive-ink">{error}</p>;
  if (!list)
    return (
      <p className="shimmer pl-3 text-meta text-muted-foreground" role="status">
        {t("config.rules.reading")}
      </p>
    );
  return (
    <div className="rise flex flex-col gap-0.5 pt-1 pb-0.5 pl-3 text-meta">
      <p className="text-muted-foreground [text-wrap:pretty]" title={list.folder}>
        {list.note}
      </p>
      {list.rows.length > 0 && (
        <ul className="flex flex-col gap-px">
          {list.rows.map((b) => (
            <li key={b.name} className="flex min-w-0 items-center gap-2 rounded-sm px-1.5 py-0.5 hover:bg-accent" title={b.name}>
              <span className="shrink-0 tnum text-soft-foreground">{b.taken}</span>
              <span className="shrink-0 font-mono text-muted-foreground tnum">{b.size}</span>
              <span className="min-w-0 truncate text-muted-foreground">{b.change}</span>
              <span className="ml-auto shrink-0">
                <Button
                  size="sm"
                  disabled={busy || b.same}
                  title={b.same ? t("config.rules.sameTitle") : t("config.rules.restoreTitle")}
                  onClick={() => onRestore(b.name)}
                >
                  {t("config.rules.restore")}
                </Button>
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
