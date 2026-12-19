import { useEffect, useRef } from "react";
import { useT } from "../i18n";
import { Dialog } from "./Dialog";
import { Icon } from "./icons";
import { WriteSteps } from "./WritePreview";
import { Button } from "./ui";
import type { RuleDocument } from "../types";

/**
 * A rule file being edited, in the write sheet. Plain text in a textarea: nothing is
 * written from here. "Preview changes" asks Rust for a line diff (`planRuleEdit`); saving
 * is the same dry run and apply flow as every other change to what agents load. With
 * unsaved text, Escape and the backdrop do nothing: only Cancel throws the edit away.
 */
export type EditorState =
  | { phase: "loading"; file: string }
  | { phase: "editing"; doc: RuleDocument; text: string };

const keep = () => {};

export function RuleEditor({
  editor,
  busy,
  onText,
  onPreview,
  onClose,
}: {
  editor: EditorState;
  busy: boolean;
  onText: (text: string) => void;
  onPreview: () => void;
  onClose: () => void;
}) {
  const { t } = useT();
  const area = useRef<HTMLTextAreaElement>(null);
  const loaded = editor.phase === "editing";
  // The dialog reads initialFocus only on first mount (the loading sheet), so focus once loaded.
  useEffect(() => {
    if (loaded) area.current?.focus();
  }, [loaded]);
  if (editor.phase === "loading") {
    const label = t("config.ruleEditor.opening", { file: editor.file });
    return (
      <Dialog title={label} size="lg" onClose={onClose} footer={<Button onClick={onClose}>{t("config.ruleEditor.cancel")}</Button>}>
        <WriteSteps state="compose" />
        <p className="shimmer text-meta text-soft-foreground" role="status">
          {label}
        </p>
      </Dialog>
    );
  }
  const { doc, text } = editor;
  const changed = text !== doc.text;
  return (
    <Dialog
      title={t("config.ruleEditor.edit", { kind: doc.kind })}
      description={
        <span className="block truncate" title={doc.path}>
          <span className="font-mono text-soft-foreground">{doc.file}</span> · {doc.readers}
        </span>
      }
      size="lg"
      onClose={changed ? keep : onClose}
      initialFocus={area}
      note={t("config.ruleEditor.note")}
      footer={
        <>
          <Button onClick={onClose}>{t("config.ruleEditor.cancel")}</Button>
          <Button variant="primary" icon={<Icon.Check />} disabled={!changed || busy} onClick={onPreview}>
            {t("config.ruleEditor.preview")}
          </Button>
        </>
      }
    >
      <WriteSteps state="compose" />
      <textarea
        aria-label={t("config.ruleEditor.textOf", { file: doc.file })}
        value={text}
        spellCheck={false}
        autoCapitalize="off"
        autoCorrect="off"
        ref={area}
        onChange={(e) => onText(e.target.value)}
        className="scroll h-[44vh] min-h-40 w-full resize-y rounded-md bg-muted p-2.5 font-mono text-fine leading-relaxed whitespace-pre text-foreground outline-none transition-[background-color,box-shadow] duration-150 focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
      />
    </Dialog>
  );
}
