import { useT } from "../i18n";
import { Icon } from "./icons";
import { Frame } from "./WritePreview";
import { Button } from "./ui";
import type { RuleDocument } from "../types";

/**
 * A rule file being edited. Plain text in a textarea: nothing is written from here.
 * "Preview changes" asks Rust for a line diff (`planRuleEdit`); saving is the same
 * preview and apply flow as every other change to what agents load.
 */
export type EditorState =
  | { phase: "loading"; file: string }
  | { phase: "editing"; doc: RuleDocument; text: string };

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
  if (editor.phase === "loading") {
    return (
      <Frame label={t("config.ruleEditor.opening", { file: editor.file })}>
        <p className="shimmer px-0.5 text-soft-foreground" role="status">
          {t("config.ruleEditor.opening", { file: editor.file })}
        </p>
      </Frame>
    );
  }
  const { doc, text } = editor;
  const changed = text !== doc.text;
  return (
    <Frame label={t("config.ruleEditor.editLabel", { file: doc.file })}>
      <p className="px-0.5 text-ui font-medium text-foreground">{t("config.ruleEditor.edit", { kind: doc.kind })}</p>
      <p className="truncate px-0.5 text-meta text-muted-foreground" title={doc.path}>
        <span className="font-mono text-soft-foreground">{doc.file}</span> · {doc.readers}
      </p>
      <textarea
        aria-label={t("config.ruleEditor.textOf", { file: doc.file })}
        value={text}
        spellCheck={false}
        autoCapitalize="off"
        autoCorrect="off"
        autoFocus
        onChange={(e) => onText(e.target.value)}
        className="scroll mt-1.5 h-[36vh] w-full resize-y rounded-md bg-muted p-2 font-mono text-fine leading-relaxed whitespace-pre text-foreground outline-none transition-[background-color,box-shadow] duration-150 focus:bg-accent focus:shadow-[0_0_0_1px_color-mix(in_oklch,var(--primary)_45%,transparent)]"
      />
      <div className="mt-2 flex items-center justify-end gap-1.5">
        <span className="mr-auto truncate px-0.5 text-fine text-muted-foreground">{t("config.ruleEditor.note")}</span>
        <Button onClick={onClose}>{t("config.ruleEditor.cancel")}</Button>
        <Button variant="accent" icon={<Icon.Check />} disabled={!changed || busy} onClick={onPreview}>
          {t("config.ruleEditor.preview")}
        </Button>
      </div>
    </Frame>
  );
}
