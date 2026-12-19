import { useEffect, useRef, useState } from "react";
import { Icon } from "../components/icons";
import { Button } from "../components/ui";
import { Segmented } from "../components/Segmented";
import { t, useT } from "../i18n";
import { agentId, type Agent, type ConfigPermissionSection, type PermissionEdit } from "../types";

/**
 * In-app editing of one settings file's permissions. Nothing is written from here: each
 * Preview asks Rust for a dry run with a diff (`planPermissionEdit`), and saving is the
 * same preview and apply flow as every other change to what agents load. Rust decides
 * what may be written; the choices below only mirror it (the modes that turn every check
 * off are not offered).
 */

/** The file kinds the editor opens, by agent and file name. */
export function editableKind(agent: Agent, path: string): "claude" | "codex" | null {
  const name = path.split(/[\\/]/).pop() ?? "";
  const id = agentId(agent);
  if (id === "claude-code" && (name === "settings.json" || name === "settings.local.json")) return "claude";
  if (id === "codex" && name === "config.toml") return "codex";
  return null;
}

const LISTS = ["allow", "ask", "deny"] as const;
type ListKey = (typeof LISTS)[number];

function listHint(k: ListKey): string {
  return t(`config.perm.hint.${k}`);
}

/** Mode names stay as the agent spells them; only the hover text is translated. */
function claudeModes() {
  return [
    { value: "default", label: "default", title: t("config.perm.mode.default") },
    { value: "acceptEdits", label: "acceptEdits", title: t("config.perm.mode.acceptEdits") },
    { value: "plan", label: "plan", title: t("config.perm.mode.plan") },
  ] as const;
}

function codexApproval() {
  return [
    { value: "untrusted", label: "untrusted", title: t("config.perm.approval.untrusted") },
    { value: "on-request", label: "on-request", title: t("config.perm.approval.onRequest") },
    { value: "on-failure", label: "on-failure", title: t("config.perm.approval.onFailure") },
    { value: "never", label: "never", title: t("config.perm.approval.never") },
  ] as const;
}

function codexSandbox() {
  return [
    { value: "read-only", label: "read-only", title: t("config.perm.sandbox.readOnly") },
    { value: "workspace-write", label: "workspace-write", title: t("config.perm.sandbox.workspaceWrite") },
  ] as const;
}

function valuesOf(section: ConfigPermissionSection, setting: string): string[] {
  return section.rows.find((r) => r.setting === setting)?.values ?? [];
}

function linesOf(text: string): string[] {
  return text
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
}

function same(a: string[], b: string[]): boolean {
  return a.length === b.length && a.every((x, i) => x === b[i]);
}

export function PermissionEditor({
  agent,
  section,
  busy,
  onPreview,
  onClose,
}: {
  agent: Agent;
  section: ConfigPermissionSection;
  busy: boolean;
  onPreview: (edit: PermissionEdit) => void;
  onClose: () => void;
}) {
  const { t } = useT();
  const kind = editableKind(agent, section.path);
  const preview = (setting: string, values: string[]) => onPreview({ agent, path: section.path, setting, values });
  return (
    <div className="mx-3 mb-2 rounded-md bg-muted p-2.5">
      {kind === "claude" && <ClaudeEditor section={section} busy={busy} onPreview={preview} />}
      {kind === "codex" && <CodexEditor section={section} busy={busy} onPreview={preview} />}
      <div className="mt-2 flex items-center gap-1.5">
        <span className="mr-auto truncate text-fine text-muted-foreground">{t("config.perm.note")}</span>
        <Button size="sm" onClick={onClose}>
          {t("config.perm.done")}
        </Button>
      </div>
    </div>
  );
}

function ClaudeEditor({
  section,
  busy,
  onPreview,
}: {
  section: ConfigPermissionSection;
  busy: boolean;
  onPreview: (setting: string, values: string[]) => void;
}) {
  const { t, rich } = useT();
  const CLAUDE_MODES = claudeModes();
  const [list, setList] = useState<ListKey>("allow");
  const saved = (k: ListKey) => valuesOf(section, `permissions.${k}`);
  const [drafts, setDrafts] = useState<Record<ListKey, string>>(() => ({
    allow: saved("allow").join("\n"),
    ask: saved("ask").join("\n"),
    deny: saved("deny").join("\n"),
  }));
  const savedMode = valuesOf(section, "permissions.defaultMode")[0] ?? "";
  const offered = CLAUDE_MODES.some((m) => m.value === savedMode);
  const [mode, setMode] = useState<string>(offered ? savedMode : "");

  // Sync only settings that actually changed on disk and whose drafts are clean or now match
  // the saved value, so saving one field never wipes unsaved edits in the other tabs.
  const prevSaved = useRef<{ lists: Record<ListKey, string[]>; mode: string }>({
    lists: { allow: saved("allow"), ask: saved("ask"), deny: saved("deny") },
    mode: savedMode,
  });
  useEffect(() => {
    const nextLists: Record<ListKey, string[]> = {
      allow: valuesOf(section, "permissions.allow"),
      ask: valuesOf(section, "permissions.ask"),
      deny: valuesOf(section, "permissions.deny"),
    };
    const prevLists = prevSaved.current.lists;
    setDrafts((cur) => {
      let updated: Record<ListKey, string> | null = null;
      for (const k of LISTS) {
        if (same(nextLists[k], prevLists[k])) continue;
        const lines = linesOf(cur[k]);
        if (same(lines, prevLists[k]) || same(lines, nextLists[k])) {
          updated ??= { ...cur };
          updated[k] = nextLists[k].join("\n");
        }
      }
      return updated ?? cur;
    });
    const prevMode = prevSaved.current.mode;
    if (savedMode !== prevMode) {
      setMode((cur) => (cur === prevMode || cur === savedMode ? (offered ? savedMode : "") : cur));
    }
    prevSaved.current = { lists: nextLists, mode: savedMode };
  }, [section, savedMode, offered]);

  const changed = (k: ListKey) => !same(linesOf(drafts[k]), saved(k));
  const count = (k: ListKey) => linesOf(drafts[k]).length;
  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex flex-wrap items-center gap-2">
        <span className="w-24 shrink-0 font-mono text-meta font-semibold text-foreground">defaultMode</span>
        <Segmented size="sm" label={t("config.perm.defaultMode")} value={mode} options={CLAUDE_MODES} onChange={setMode} overflow="scroll" />
        {mode !== "" && mode !== savedMode && (
          <Button size="sm" variant="accent" icon={<Icon.Check />} disabled={busy} onClick={() => onPreview("permissions.defaultMode", [mode])}>
            {t("config.perm.preview")}
          </Button>
        )}
      </div>
      {!offered && savedMode !== "" && (
        <p className="text-fine text-muted-foreground">
          {rich("config.perm.unsetMode", { value: savedMode }, { value: (s) => <span className="font-mono">{s}</span> })}
        </p>
      )}
      <div className="flex flex-col gap-1">
        <div className="flex items-center gap-2">
          <Segmented
            size="sm"
            label={t("config.perm.ruleList")}
            value={list}
            onChange={setList}
            overflow="scroll"
            options={LISTS.map((k) => ({ value: k, label: `${k} ${count(k)}${changed(k) ? " •" : ""}`, title: listHint(k) }))}
          />
          <span className="truncate text-fine text-muted-foreground">{t("config.perm.listLine", { hint: listHint(list) })}</span>
        </div>
        <textarea
          aria-label={`permissions.${list}`}
          value={drafts[list]}
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          placeholder={t("config.perm.placeholder")}
          onChange={(e) => {
            const text = e.target.value;
            setDrafts((d) => ({ ...d, [list]: text }));
          }}
          rows={Math.min(14, Math.max(5, count(list) + 1))}
          className="scroll w-full resize-y rounded-md bg-muted p-2 font-mono text-fine leading-relaxed whitespace-pre text-foreground outline-none transition-[background-color,box-shadow] duration-150 placeholder:text-muted-foreground/70 focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
        />
        <div className="flex items-center justify-end gap-1.5">
          {changed(list) && (
            <Button size="sm" onClick={() => setDrafts((d) => ({ ...d, [list]: saved(list).join("\n") }))}>
              {t("config.perm.reset")}
            </Button>
          )}
          <Button
            size="sm"
            variant="accent"
            icon={<Icon.Check />}
            disabled={busy || !changed(list)}
            onClick={() => onPreview(`permissions.${list}`, linesOf(drafts[list]))}
          >
            {t("config.perm.previewList", { list })}
          </Button>
        </div>
      </div>
    </div>
  );
}

function CodexEditor({
  section,
  busy,
  onPreview,
}: {
  section: ConfigPermissionSection;
  busy: boolean;
  onPreview: (setting: string, values: string[]) => void;
}) {
  return (
    <div className="flex flex-col gap-2">
      <Choice setting="approval_policy" options={codexApproval()} section={section} busy={busy} onPreview={onPreview} />
      <Choice setting="sandbox_mode" options={codexSandbox()} section={section} busy={busy} onPreview={onPreview} />
    </div>
  );
}

function Choice({
  setting,
  options,
  section,
  busy,
  onPreview,
}: {
  setting: string;
  options: readonly { value: string; label: string; title: string }[];
  section: ConfigPermissionSection;
  busy: boolean;
  onPreview: (setting: string, values: string[]) => void;
}) {
  const { t, rich } = useT();
  const saved = valuesOf(section, setting)[0] ?? "";
  const offered = options.some((o) => o.value === saved);
  const [value, setValue] = useState<string>(offered ? saved : "");
  const prevSaved = useRef(saved);
  useEffect(() => {
    if (saved !== prevSaved.current) {
      const prev = prevSaved.current;
      setValue((cur) => (cur === prev || cur === saved ? (offered ? saved : "") : cur));
      prevSaved.current = saved;
    }
  }, [saved, offered]);
  return (
    <div className="flex flex-col gap-0.5">
      <div className="flex flex-wrap items-center gap-2">
        <span className="w-32 shrink-0 font-mono text-meta font-semibold text-foreground">{setting}</span>
        <Segmented size="sm" label={setting} value={value} options={options} onChange={setValue} overflow="scroll" />
        {value !== "" && value !== saved && (
          <Button size="sm" variant="accent" icon={<Icon.Check />} disabled={busy} onClick={() => onPreview(setting, [value])}>
            {t("config.perm.preview")}
          </Button>
        )}
      </div>
      {!offered && saved !== "" && (
        <p className="text-fine text-muted-foreground">
          {rich("config.perm.unsetValue", { value: saved }, { value: (s) => <span className="font-mono">{s}</span> })}
        </p>
      )}
    </div>
  );
}
