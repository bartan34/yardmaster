import { useCallback, useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { applyWrite, copyText, limitsRelay, planStatusline } from "../lib/ipc";
import type { RelayStatus, WritePreview } from "../types";
import { gitBashNote, HelpButton, IS_WINDOWS, RelayGuide } from "./RelayGuide";
import { Button } from "./ui";
import { WritePanel, type WriteFlow } from "./WritePreview";

/**
 * Claude Code hands its plan limits only to its status line. Two ways to connect it:
 * copy the line and paste it yourself (first), or "Set up", which previews the change
 * to `~/.claude/settings.json` and applies exactly that through Rust's write path
 * (`plan_statusline` → `apply_write`: backup, atomic write, read-back), with an undo.
 * The "?" opens a step-by-step guide to the copy path. Used by the Limits tab (with the
 * copy buttons) and Settings (which shows the lines itself).
 */
export function StatusLineSetup({ withCopy }: { withCopy: boolean }) {
  const { t, rich } = useT();
  const [relay, setRelay] = useState<RelayStatus | null>(null);
  const [copied, setCopied] = useState<"line" | "command" | null>(null);
  const [flow, setFlow] = useState<WriteFlow>({ phase: "idle" });
  const [guide, setGuide] = useState(false);
  const planSeq = useRef(0);

  const refresh = useCallback(() => {
    limitsRelay()
      .then(setRelay)
      .catch(() => setRelay(null));
  }, []);

  useEffect(() => {
    refresh();
  }, [refresh]);

  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(null), 1800);
    return () => clearTimeout(timer);
  }, [copied]);

  if (!relay) return null;

  const copy = (which: "line" | "command", text: string) => {
    copyText(text)
      .then(() => setCopied(which))
      .catch(() => setCopied(null));
  };
  const plan = (undo: boolean) => {
    setGuide(false);
    const mine = ++planSeq.current;
    setFlow({ phase: "planning", label: undo ? t("settings.statusline.checkingUndo") : t("settings.statusline.checking") });
    planStatusline(undo)
      .then((preview) => {
        if (planSeq.current === mine) setFlow({ phase: "preview", preview, note: t("settings.statusline.note") });
      })
      .catch((e: unknown) => {
        if (planSeq.current === mine) setFlow({ phase: "failed", message: String(e), at: "plan" });
      });
  };
  const apply = (preview: WritePreview, note: string) => {
    planSeq.current += 1;
    setFlow({ phase: "applying", preview, note });
    applyWrite(preview.plan_id)
      .then((result) => {
        setFlow({ phase: "done", title: preview.title, result });
        refresh();
      })
      .catch((e: unknown) => setFlow({ phase: "failed", message: String(e), at: "apply" }));
  };
  const busy = flow.phase !== "idle" && flow.phase !== "done" && flow.phase !== "failed";

  return (
    <div className="flex flex-col gap-2">
      {relay.installed ? (
        <div className="flex flex-col gap-2 rounded-sm bg-muted px-2.5 py-2">
          <p className="text-meta leading-snug text-soft-foreground [text-wrap:pretty]">
            {relay.connected
              ? t("settings.statusline.connected")
              : t("settings.statusline.setUp")}
          </p>
          <div className="flex items-center gap-1.5">
            <Button onClick={() => plan(true)} disabled={busy} title={t("settings.statusline.undoHint")}>
              {t("settings.statusline.undo")}
            </Button>
          </div>
        </div>
      ) : (
        <div className="flex flex-col gap-2 rounded-sm bg-muted px-2.5 py-2">
          <p className="text-meta leading-snug text-soft-foreground [text-wrap:pretty]">
            {withCopy ? (
              rich("settings.statusline.pasteHint", {}, { m: (s) => <span className="font-mono">{s}</span> })
            ) : (
              t("settings.statusline.orLet")
            )}
          </p>
          {IS_WINDOWS && <p className="text-fine leading-snug text-muted-foreground">{gitBashNote()}</p>}
          <div className="flex flex-wrap items-center gap-1.5">
            {withCopy && (
              <>
                <Button variant="soft" onClick={() => copy("line", relay.script_line)} title={t("settings.statusline.copyLineHint")}>
                  {copied === "line" ? t("settings.relay.copied") : t("settings.relay.copyLine")}
                </Button>
                <Button variant="secondary" onClick={() => copy("command", relay.command)} title={t("settings.statusline.copyCommandHint")}>
                  {copied === "command" ? t("settings.relay.copied") : t("settings.relay.copyCommand")}
                </Button>
              </>
            )}
            <Button
              variant={withCopy ? "secondary" : "soft"}
              onClick={() => plan(false)}
              disabled={busy}
              title={t("settings.statusline.setUpHint")}
            >
              {t("settings.statusline.setUpButton")}
            </Button>
            <span className="ml-auto">
              <HelpButton open={guide} onClick={() => setGuide((g) => !g)} label={t("settings.statusline.howTo")} />
            </span>
          </div>
        </div>
      )}
      {guide && !relay.installed && <RelayGuide relay={relay} onClose={() => setGuide(false)} />}
      <WritePanel
        flow={flow}
        onApply={apply}
        onClose={() => {
          planSeq.current += 1;
          setFlow({ phase: "idle" });
        }}
      />
    </div>
  );
}
