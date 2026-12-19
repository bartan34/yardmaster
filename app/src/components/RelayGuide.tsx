import { useEffect, useState, type ReactNode } from "react";
import { t, useT } from "../i18n";
import { copyText } from "../lib/ipc";
import type { RelayStatus } from "../types";
import { Icon } from "./icons";
import { Button, Segmented } from "./ui";

/*
 * A step-by-step guide for adding Yardmaster's relay to Claude Code by hand, for those
 * who would rather copy than let "Set up" edit the status line for them.
 */

type Path = "new" | "script";

/** True in a macOS WebView (the user agent names it, like `IS_WINDOWS`). */
export const IS_MAC = typeof navigator !== "undefined" && /mac/i.test(navigator.userAgent);
/** True in a Windows WebView (no platform command exists; the user agent names it). */
export const IS_WINDOWS = typeof navigator !== "undefined" && /windows/i.test(navigator.userAgent);

/** Windows runs the statusLine command through Git Bash. Call while rendering. */
export function gitBashNote(): string {
  return t("settings.relay.gitBashNote");
}

/** Small "?" button that opens and closes the guide. */
export function HelpButton({ open, onClick, label }: { open: boolean; onClick: () => void; label: string }) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      aria-expanded={open}
      onClick={onClick}
      className={`grid h-7 w-7 place-items-center rounded-sm text-ui font-medium transition-[background-color,color,transform] duration-150 ease-out-quick hover:bg-muted active:scale-95 ${
        open ? "bg-primary/15 text-primary-ink" : "text-soft-foreground hover:text-foreground"
      }`}
    >
      ?
    </button>
  );
}

type LineKind = "context" | "add" | "dim";

interface MockLine {
  kind: LineKind;
  text: string;
}

const LINE_LOOK: Record<LineKind, { bg: string; sign: string; ink: string }> = {
  context: { bg: "", sign: " ", ink: "text-foreground" },
  dim: { bg: "", sign: " ", ink: "text-muted-foreground" },
  add: { bg: "bg-success/10", sign: "+", ink: "text-foreground" },
};

/** A file with its name on top; added lines sit on `success` with a "+" gutter, like the rule-edit diff. */
function FileMock({ name, lines }: { name: string; lines: MockLine[] }) {
  return (
    <div className="overflow-hidden rounded-md bg-muted">
      <div className="border-b border-border px-2 py-1 font-mono text-fine text-muted-foreground break-all">{name}</div>
      <div className="py-1 font-mono text-fine">
        {lines.map((l, i) => {
          const look = LINE_LOOK[l.kind];
          return (
            <div key={i} className={`flex items-baseline ${look.bg}`}>
              <span
                aria-label={l.kind === "add" ? t("settings.relay.addedLine") : undefined}
                className={`w-4 shrink-0 select-none text-center ${l.kind === "add" ? "text-success-ink" : "text-muted-foreground"}`}
              >
                {look.sign}
              </span>
              <span className={`min-w-0 whitespace-pre-wrap break-all pr-2 ${look.ink}`}>{l.text}</span>
            </div>
          );
        })}
      </div>
    </div>
  );
}

/** One numbered step; the thin line under the badge joins it to the next step. */
function Step({ n, last = false, children }: { n: number; last?: boolean; children: ReactNode }) {
  return (
    <li className="flex gap-2.5">
      <div className="flex w-[18px] shrink-0 flex-col items-center">
        <span className="tnum grid h-[18px] w-[18px] place-items-center rounded-full bg-muted text-fine font-medium text-soft-foreground">{n}</span>
        {!last && <span aria-hidden className="mt-1 w-px flex-1 bg-border" />}
      </div>
      <div className={`flex min-w-0 flex-1 flex-col gap-1.5 ${last ? "" : "pb-3"}`}>{children}</div>
    </li>
  );
}

function StepText({ children }: { children: ReactNode }) {
  return <p className="pt-px text-meta leading-snug text-soft-foreground [text-wrap:pretty]">{children}</p>;
}

function Mono({ children }: { children: ReactNode }) {
  return <span className="font-mono text-foreground">{children}</span>;
}

export function RelayGuide({ relay, onClose }: { relay: RelayStatus; onClose: () => void }) {
  const { t, rich } = useT();
  const mono = { m: (s: ReactNode) => <Mono>{s}</Mono> };
  const [path, setPath] = useState<Path>("new");
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 1800);
    return () => clearTimeout(t);
  }, [copied]);

  const choose = (next: Path) => {
    setPath(next);
    setCopied(false);
  };

  const copy = (text: string) => {
    copyText(text)
      .then(() => setCopied(true))
      .catch(() => setCopied(false));
  };

  const copyButton = (text: string, label: string) => (
    <div>
      <Button variant="secondary" size="sm" icon={copied ? <Icon.Check /> : <Icon.Copy />} onClick={() => copy(text)}>
        {copied ? t("settings.relay.copied") : label}
      </Button>
    </div>
  );

  const commandLines: MockLine[] = [
    { kind: "context", text: "{" },
    { kind: "dim", text: '  "model": "…",' },
    { kind: "add", text: '  "statusLine": {' },
    { kind: "add", text: '    "type": "command",' },
    { kind: "add", text: `    "command": ${JSON.stringify(relay.command)}` },
    { kind: "add", text: "  }" },
    { kind: "context", text: "}" },
  ];

  const scriptLines: MockLine[] = [
    { kind: "context", text: "#!/bin/sh" },
    { kind: "context", text: "input=$(cat)" },
    { kind: "add", text: relay.script_line },
    { kind: "dim", text: t("settings.relay.scriptPlaceholder") },
  ];

  return (
    <section aria-label={t("settings.relay.sectionLabel")} className="flex flex-col gap-2.5 rounded-sm bg-muted px-2.5 py-2">
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-ui font-medium text-foreground">{t("settings.relay.title")}</h3>
        <button
          type="button"
          title={t("settings.relay.close")}
          aria-label={t("settings.relay.close")}
          onClick={onClose}
          className="grid h-6 w-6 place-items-center rounded-sm text-soft-foreground transition-[background-color,color] duration-150 ease-out-quick hover:bg-accent hover:text-foreground"
        >
          <Icon.Close />
        </button>
      </div>

      <p className="text-meta leading-snug text-muted-foreground [text-wrap:pretty]">
        {t("settings.relay.intro")}
      </p>

      {IS_WINDOWS && <p className="text-meta leading-snug text-muted-foreground [text-wrap:pretty]">{gitBashNote()}</p>}

      <Segmented<Path>
        value={path}
        onChange={choose}
        label={t("settings.relay.statusLine")}
        options={[
          { value: "new", label: t("settings.relay.pathNew") },
          { value: "script", label: t("settings.relay.pathScript") },
        ]}
      />

      {path === "new" ? (
        <ol className="flex flex-col">
          <Step n={1}>
            <StepText>
              {rich("settings.relay.new.step1", {}, mono)}
            </StepText>
          </Step>
          <Step n={2}>
            <StepText>
              {rich("settings.relay.new.step2", {}, mono)}
            </StepText>
            <FileMock name="~/.claude/settings.json" lines={commandLines} />
            {copyButton(relay.command, t("settings.relay.copyCommand"))}
          </Step>
          <Step n={3} last>
            <StepText>{t("settings.relay.step3")}</StepText>
            <p className="text-fine text-muted-foreground">{t("settings.relay.plansNote")}</p>
          </Step>
        </ol>
      ) : (
        <ol className="flex flex-col">
          <Step n={1}>
            <StepText>
              {rich("settings.relay.script.step1", {}, mono)}
            </StepText>
          </Step>
          <Step n={2}>
            <StepText>
              {rich("settings.relay.script.step2", {}, mono)}
            </StepText>
            <FileMock name="statusline.sh" lines={scriptLines} />
            {copyButton(relay.script_line, t("settings.relay.copyLine"))}
          </Step>
          <Step n={3} last>
            <StepText>{t("settings.relay.step3")}</StepText>
            <p className="text-fine text-muted-foreground">{t("settings.relay.plansNote")}</p>
          </Step>
        </ol>
      )}
    </section>
  );
}
