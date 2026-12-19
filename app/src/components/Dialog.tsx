import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useT } from "../i18n";
import { useFocusTrap } from "./Floating";
import { Button } from "./ui";

/*
  Dialogs (Studio): a floating rounded card 26 px under the window's top edge over a
  dimmed, slightly blurred page. One shape for every confirm / deny sheet in the app.

    Dialog         the frame: title (and icon), a muted line, a scrolling body, a footer
                   with a note on the left and the buttons on the right.
    ConfirmDialog  the confirm sheet built on it: what will change (ChangeList), a
                   warning line, Cancel and the confirm button; `tone="destructive"`
                   for removals, `twoStep` asks for a second click.

  Focus moves into the dialog and stays there (Tab wraps), Escape and a click on the
  backdrop close it unless `locked` (while work runs), and focus returns to what had it.
  Reduced motion turns the rise off (styles.css).
*/

export type DialogSize = "sm" | "md" | "lg";

const WIDTH: Record<DialogSize, string> = {
  sm: "w-[min(380px,calc(100vw-32px))]",
  md: "w-[min(440px,calc(100vw-32px))]",
  lg: "w-[min(600px,calc(100vw-32px))]",
};

export function Dialog({
  title,
  description,
  icon,
  tone = "default",
  size = "md",
  onClose,
  locked = false,
  note,
  footer,
  initialFocus,
  role = "dialog",
  children,
}: {
  title: string;
  /** One muted line (or two) under the title. */
  description?: ReactNode;
  /** Before the title, in the tone's ink (`destructive` uses the red one). */
  icon?: ReactNode;
  tone?: "default" | "destructive";
  /** `sm` 380, `md` 440 (default), `lg` 600 px; never wider than the window. */
  size?: DialogSize;
  onClose: () => void;
  /** While work runs: Escape and the backdrop do nothing. */
  locked?: boolean;
  /** Left of the buttons, quiet (what happens next, a count). */
  note?: ReactNode;
  /** The buttons, right-aligned; the primary one last. */
  footer?: ReactNode;
  /** The element focused on open; the first focusable one when omitted. */
  initialFocus?: React.RefObject<HTMLElement | null>;
  /** `alertdialog` for confirmations that interrupt. */
  role?: "dialog" | "alertdialog";
  children?: ReactNode;
}) {
  const titleId = useId();
  const descId = useId();
  const card = useRef<HTMLDivElement>(null);
  useFocusTrap(card, true, initialFocus);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // The dialog owns Escape: the popover would hide, a view would clear its filter.
      e.stopPropagation();
      e.preventDefault();
      if (!locked) onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [locked, onClose]);

  return (
    <div
      className="fixed inset-0 z-50 flex justify-center"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !locked) onClose();
      }}
    >
      <div aria-hidden className="fade-in pointer-events-none absolute inset-0 bg-overlay backdrop-blur-xs" />
      <div
        ref={card}
        role={role}
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={description ? descId : undefined}
        aria-busy={locked || undefined}
        className={`glass sheet-rise relative mt-[26px] flex max-h-[calc(100vh-52px)] flex-col self-start rounded-xl ${WIDTH[size]}`}
      >
        <div className="flex flex-col gap-1 px-5 pt-[18px] pb-1.5">
          <h2 id={titleId} className="flex items-center gap-2 font-display text-heading font-strong tracking-[-0.01em] text-foreground">
            {icon && <span className={`inline-flex shrink-0 ${tone === "destructive" ? "text-destructive-ink" : "text-primary-ink"}`}>{icon}</span>}
            {title}
          </h2>
          {description && (
            <p id={descId} className="text-meta text-muted-foreground [text-wrap:pretty]">
              {description}
            </p>
          )}
        </div>
        {children && <div className="scroll flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-5 pt-2.5 pb-3.5">{children}</div>}
        {(footer || note) && (
          <div className="flex items-center gap-2 pt-1.5 pr-4 pb-4 pl-5">
            {note && <div className="min-w-0 flex-1 text-fine text-muted-foreground [text-wrap:pretty]">{note}</div>}
            <div className="ml-auto flex shrink-0 items-center gap-2">{footer}</div>
          </div>
        )}
      </div>
    </div>
  );
}

/** One line of a `ChangeList`. */
export interface Change {
  key: string;
  name: ReactNode;
  /** A path or a short detail, muted and truncated. */
  detail?: ReactNode;
  /** A size or a count, mono, on the right. */
  figure?: ReactNode;
  /** A leading mark (a tile, a vendor dot). */
  icon?: ReactNode;
}

/** What a dialog will change: name, a muted path, a mono figure; on `muted`, radius `md`. */
export function ChangeList({ items, label }: { items: readonly Change[]; label?: string | undefined }) {
  return (
    <ul aria-label={label} className="flex flex-col rounded-md bg-muted">
      {items.map((c, i) => (
        <li key={c.key} className={`flex items-center gap-2.5 px-2.5 py-[7px] ${i > 0 ? "border-t border-border" : ""}`}>
          {c.icon && <span className="inline-flex shrink-0">{c.icon}</span>}
          <span className="flex min-w-0 flex-1 flex-col">
            <span className="truncate text-ui font-medium text-foreground">{c.name}</span>
            {c.detail && <span className="truncate text-fine text-muted-foreground">{c.detail}</span>}
          </span>
          {c.figure !== undefined && <span className="tnum shrink-0 font-mono text-fine text-soft-foreground">{c.figure}</span>}
        </li>
      ))}
    </ul>
  );
}

/** A warning line in a dialog: a triangle and the words in warning ink. */
export function DialogWarning({ children }: { children: ReactNode }) {
  return (
    <p className="flex items-start gap-[7px] text-meta text-warning-ink [text-wrap:pretty]">
      <svg aria-hidden width="13" height="13" viewBox="0 0 16 16" className="mt-px shrink-0" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
        <path d="M8 2.5 14 13H2L8 2.5ZM8 6.5v3M8 11.3v.1" />
      </svg>
      <span>{children}</span>
    </p>
  );
}

/**
 * The confirm sheet: title, a line under it, what will change, a warning, Cancel and the
 * confirm button. `tone="destructive"` draws the confirm in solid red and focuses Cancel
 * first; `twoStep` turns the first click into "Click again to confirm" (the button keeps
 * its place, the warning stays). While `busy` the dialog is locked and the confirm
 * button says so.
 */
export function ConfirmDialog({
  title,
  description,
  icon,
  changes,
  changesLabel,
  warning,
  note,
  confirmLabel,
  confirmAgainLabel,
  cancelLabel,
  tone = "default",
  twoStep = false,
  busy = false,
  disabled = false,
  size = "md",
  onConfirm,
  onCancel,
  children,
}: {
  title: string;
  description?: ReactNode;
  icon?: ReactNode;
  changes?: readonly Change[] | undefined;
  /** Spoken name of the change list. */
  changesLabel?: string | undefined;
  warning?: ReactNode;
  note?: ReactNode;
  confirmLabel: string;
  /** The second step's label; `Click again to confirm` when omitted. */
  confirmAgainLabel?: string | undefined;
  cancelLabel?: string | undefined;
  tone?: "default" | "destructive";
  twoStep?: boolean;
  busy?: boolean;
  /** Nothing to confirm (an empty selection). */
  disabled?: boolean;
  size?: DialogSize;
  onConfirm: () => void;
  onCancel: () => void;
  /** More body under the change list (reasons, a checkbox). */
  children?: ReactNode;
}) {
  const { t } = useT();
  const [armed, setArmed] = useState(false);
  const cancel = useRef<HTMLButtonElement>(null);
  const confirm = useRef<HTMLButtonElement>(null);
  const destructive = tone === "destructive";
  const second = twoStep && armed;
  return (
    <Dialog
      title={title}
      description={description}
      icon={icon}
      tone={tone}
      size={size}
      onClose={onCancel}
      locked={busy}
      note={note}
      role="alertdialog"
      initialFocus={destructive ? cancel : confirm}
      footer={
        <>
          <Button variant="ghost" onClick={onCancel} disabled={busy} buttonRef={cancel}>
            {cancelLabel ?? t("common.cancel")}
          </Button>
          <Button
            variant={destructive ? "destructive-solid" : "primary"}
            busy={busy}
            disabled={disabled}
            buttonRef={confirm}
            onClick={() => {
              if (twoStep && !armed) {
                setArmed(true);
                return;
              }
              onConfirm();
            }}
          >
            {busy ? t("shell.dialog.working") : second ? (confirmAgainLabel ?? t("shell.dialog.confirmAgain")) : confirmLabel}
          </Button>
        </>
      }
    >
      {changes && changes.length > 0 && <ChangeList items={changes} label={changesLabel} />}
      {children}
      {warning && <DialogWarning>{warning}</DialogWarning>}
      {second && (
        <p role="status" className="sr-only">
          {confirmAgainLabel ?? t("shell.dialog.confirmAgain")}
        </p>
      )}
    </Dialog>
  );
}
