import { Fragment, useId, useRef, useState, type KeyboardEvent } from "react";
import { Check, Copy } from "@phosphor-icons/react";

/** Renders `backticks` in content strings as inline code. */
export function Rich({ text }: { text: string }) {
  const parts = text.split("`");
  return (
    <>
      {parts.map((p, i) => (i % 2 === 1 ? <code key={i}>{p}</code> : <Fragment key={i}>{p}</Fragment>))}
    </>
  );
}

/** A brand mark from simple-icons (CC0), drawn in the text colour. */
export function BrandMark({ path }: { path: string }) {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d={path} />
    </svg>
  );
}

/**
 * A capture of the app from public/shots (`<name>-dark.webp`). Width and height are
 * the capture's own pixels, so the browser keeps its place before it loads.
 */
export function Shot({
  name,
  alt,
  width = 1600,
  height = 1029,
  eager = false,
  hidden = false,
  className,
}: {
  name: string;
  alt: string;
  width?: number;
  height?: number;
  /** Above-the-fold captures (the hero) load at once instead of lazily. */
  eager?: boolean;
  /** One of several stacked captures that is not the one on show. */
  hidden?: boolean;
  className?: string;
}) {
  return (
    <img
      className={className}
      src={`/shots/${name}-dark.webp`}
      alt={alt}
      width={width}
      height={height}
      loading={eager ? "eager" : "lazy"}
      fetchPriority={eager ? "high" : undefined}
      decoding="async"
      aria-hidden={hidden || undefined}
    />
  );
}

/** The popover captures (400×780 CSS px at 2x). */
export const POPOVER = { width: 800, height: 1560 } as const;

/** Arrow-key movement across a set of tabs (roving tabindex). */
export function useTabKeys(count: number, onMove: (i: number) => void) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const onKey = (e: KeyboardEvent<HTMLButtonElement>, i: number) => {
    let j: number | null = null;
    if (e.key === "ArrowRight") j = (i + 1) % count;
    if (e.key === "ArrowLeft") j = (i - 1 + count) % count;
    if (e.key === "Home") j = 0;
    if (e.key === "End") j = count - 1;
    if (j === null) return;
    e.preventDefault();
    onMove(j);
    refs.current[j]?.focus();
  };
  return { refs, onKey };
}

async function writeClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // fall through to the textarea route
  }
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}

/** Copies `text` (always the full text, even when the line shows it cut off). */
export function CopyButton({ text, label = "Copy the command" }: { text: string; label?: string }) {
  const [done, setDone] = useState(false);
  const onClick = async () => {
    if (await writeClipboard(text)) {
      setDone(true);
      window.setTimeout(() => setDone(false), 1400);
    }
  };
  return (
    <>
      <button type="button" className="copy" onClick={onClick} aria-label={label}>
        {done ? <Check className="ico" aria-hidden="true" /> : <Copy className="ico" aria-hidden="true" />}
        <span aria-hidden="true">{done ? "Copied" : "Copy"}</span>
      </button>
      <span className="sr-only" aria-live="polite">
        {done ? "Copied to the clipboard" : ""}
      </span>
    </>
  );
}

/** A shell command in a box with Copy. A long command scrolls sideways inside the box. */
export function CommandBox({ command, copyLabel }: { command: string; copyLabel?: string }) {
  return (
    <div className="cmd">
      <span className="cmd-p" aria-hidden="true">
        $
      </span>
      <code>{command}</code>
      <CopyButton text={command} label={copyLabel} />
    </div>
  );
}

export interface SegOption {
  id: string;
  label: string;
  command: string;
  note?: string;
}

/** A row of tabs over one command box: pick a tab, copy its command. Arrow keys,
 * Home, and End move between the tabs. */
export function SegCommand({
  options,
  label,
  copyLabel,
}: {
  options: SegOption[];
  label: string;
  copyLabel?: string;
}) {
  const id = useId();
  const [active, setActive] = useState(0);
  const { refs, onKey } = useTabKeys(options.length, setActive);
  const opt = options[active];
  return (
    <div className="segbox">
      <div className="seg" role="tablist" aria-label={label}>
        {options.map((o, i) => {
          const on = i === active;
          return (
            <button
              key={o.id}
              ref={(el) => {
                refs.current[i] = el;
              }}
              type="button"
              role="tab"
              id={`${id}-t-${o.id}`}
              aria-controls={`${id}-panel`}
              aria-selected={on}
              tabIndex={on ? 0 : -1}
              onClick={() => setActive(i)}
              onKeyDown={(e) => onKey(e, i)}
            >
              {o.label}
            </button>
          );
        })}
      </div>
      <div role="tabpanel" id={`${id}-panel`} aria-labelledby={`${id}-t-${opt.id}`}>
        <CommandBox command={opt.command} copyLabel={copyLabel} />
        {opt.note && (
          <p className="fine">
            <Rich text={opt.note} />
          </p>
        )}
      </div>
    </div>
  );
}
