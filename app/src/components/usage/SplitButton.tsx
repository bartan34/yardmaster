import { useCallback, useRef, useState, type ReactNode } from "react";
import { Menu, type MenuItem } from "../Floating";
import { Spinner } from "../ui";

/*
  Split button: the safe default action on the left, a caret on the right that opens a
  menu of the other ways to do it (Save as Markdown | Save unmasked…, Copy resume
  command). One shape with a hairline between the halves; while `busy` the main half
  shows a spinner and both halves rest. Generic enough for `ui.tsx`.
*/

export function SplitButton({
  children,
  icon,
  onClick,
  items,
  menuLabel,
  busy = false,
  disabled = false,
}: {
  children: ReactNode;
  icon?: ReactNode;
  onClick: () => void;
  items: readonly MenuItem[];
  /** Spoken name of the caret and its menu: `More ways to save`. */
  menuLabel: string;
  busy?: boolean;
  disabled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const caret = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => setOpen(false), []);
  const rest = busy || disabled;
  const half =
    "inline-flex h-7 items-center gap-1.5 bg-secondary text-ui font-medium text-foreground transition-[background-color] duration-200 ease-out-quick hover:bg-accent disabled:pointer-events-none";
  return (
    <span className={`inline-flex shrink-0 items-stretch rounded-md shadow-[0_0_0_1px_var(--border)] ${disabled ? "opacity-50" : ""}`}>
      <button type="button" onClick={onClick} disabled={rest} aria-busy={busy || undefined} className={`${half} rounded-l-md px-2.5`}>
        {busy ? <Spinner /> : icon}
        {children}
      </button>
      <span aria-hidden className="w-px self-stretch bg-border" />
      <button
        ref={caret}
        type="button"
        title={menuLabel}
        aria-label={menuLabel}
        aria-haspopup="menu"
        aria-expanded={open}
        disabled={rest}
        onClick={() => setOpen((o) => !o)}
        className={`${half} rounded-r-md px-1.5 ${open ? "bg-accent" : ""}`}
      >
        <svg aria-hidden width="10" height="10" viewBox="0 0 10 10" className="text-muted-foreground" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
          <path d="M2.5 4 5 6.5 7.5 4" />
        </svg>
      </button>
      <Menu anchor={caret} open={open} onClose={close} items={items} label={menuLabel} placement="bottom-start" width={248} />
    </span>
  );
}
