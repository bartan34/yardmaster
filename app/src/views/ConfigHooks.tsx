import { VendorDot } from "../components/ui";
import { useT } from "../i18n";
import { agentId, type ConfigHook } from "../types";
import { Empty, Row, WarnMark } from "./ConfigParts";

/**
 * Hooks: who runs what, when, and where, with quiet flags Rust read from the event and
 * the command (network, writes outside the project, every tool call, a missing script).
 */
export function Hooks({ rows }: { rows: ConfigHook[] }) {
  const { t } = useT();
  if (rows.length === 0) return <Empty title={t("config.hooks.emptyTitle")} hint={t("config.hooks.emptyHint")} />;
  return (
    <div className="pt-2">
      <p className="px-2.5 pb-1 text-meta text-muted-foreground [text-wrap:pretty]">{t("config.hooks.note")}</p>
      <ul className="flex flex-col gap-px">
        {rows.map((h) => (
          <Row key={h.key} focusKey={h.key}>
            <div className="flex min-w-0 items-baseline gap-2">
              <span className="min-w-0 truncate text-title font-medium text-foreground" title={`${h.event}${h.matcher ? ` · ${h.matcher}` : ""}`}>
                {h.when}
              </span>
              {h.matcher && (
                <span className="shrink-0 font-mono text-meta text-soft-foreground" title={t("config.hooks.matcher")}>
                  {h.matcher}
                </span>
              )}
              <span className="ml-auto inline-flex shrink-0 items-center gap-1.5 self-center text-meta text-soft-foreground">
                <VendorDot agent={agentId(h.agent_id)} />
                {h.agent}
              </span>
            </div>
            {h.command ? (
              <div className="truncate font-mono text-meta text-soft-foreground" title={`${h.command}\n${h.file}`}>
                {h.command}
              </div>
            ) : (
              <div className="text-meta text-muted-foreground">{t("config.hooks.noCommand", { kind: h.kind })}</div>
            )}
            <div className="flex min-w-0 flex-wrap items-baseline gap-x-2 text-meta text-muted-foreground">
              <span className="truncate" title={h.path}>
                {h.scope_label}
              </span>
              <span className="font-mono">{h.event}</span>
              {h.timeout && <span className="tnum">{t("config.hooks.timeout", { timeout: h.timeout })}</span>}
            </div>
            {h.flags.length > 0 && (
              <ul className="flex flex-col gap-px pt-0.5" aria-label={t("config.hooks.flags")}>
                {h.flags.map((f) => (
                  <li key={f.kind} className="flex min-w-0 items-center gap-1.5 text-meta" title={f.label}>
                    <WarnMark />
                    <span className="min-w-0 truncate text-soft-foreground">{f.reason}</span>
                  </li>
                ))}
              </ul>
            )}
          </Row>
        ))}
      </ul>
    </div>
  );
}
