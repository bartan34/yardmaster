import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { useT } from "../i18n";

/*
  Toasts (Studio): a glass card at the bottom of the window for the outcome of an action
  that happened out of view (moved to the Trash, copied, a background clean). Errors that
  need a decision belong in a `Notice` or a `Dialog`, not here.

    const toasts = useToasts();
    toasts.show({ tone: "success", title: t("…"), detail: "2.4 GB" });
    …
    <ToastStack toasts={toasts} />
*/

export type ToastTone = "success" | "destructive" | "info";

export interface ToastInput {
  tone?: ToastTone;
  title: string;
  detail?: ReactNode;
  /** A button on the right (Undo, Show). */
  action?: { label: string; onClick: () => void } | undefined;
  /** Milliseconds; 5000 by default, 0 keeps it until dismissed. */
  duration?: number;
}

interface ToastItem extends ToastInput {
  id: number;
}

export interface Toasts {
  items: readonly ToastItem[];
  show: (toast: ToastInput) => number;
  dismiss: (id: number) => void;
}

/** A small queue of toasts; the newest three are shown. */
export function useToasts(): Toasts {
  const [items, setItems] = useState<ToastItem[]>([]);
  const next = useRef(1);
  const dismiss = useCallback((id: number) => setItems((all) => all.filter((x) => x.id !== id)), []);
  const show = useCallback((toast: ToastInput) => {
    const id = next.current++;
    setItems((all) => [...all.slice(-2), { ...toast, id }]);
    return id;
  }, []);
  return { items, show, dismiss };
}

/** Where toasts appear: bottom right of the window, above everything but dialogs. */
export function ToastStack({ toasts }: { toasts: Toasts }) {
  return (
    <div aria-live="polite" className="pointer-events-none fixed right-4 bottom-4 z-40 flex w-[min(340px,calc(100vw-32px))] flex-col gap-2.5">
      {toasts.items.map((x) => (
        <Toast key={x.id} toast={x} onDismiss={() => toasts.dismiss(x.id)} />
      ))}
    </div>
  );
}

const ICON_TONE: Record<ToastTone, string> = {
  success: "bg-success/16 text-success-ink",
  destructive: "bg-destructive/16 text-destructive-ink",
  info: "bg-primary/16 text-primary-ink",
};

/** One toast: a round tone icon, the title and a muted detail, an action, a dismiss button. */
export function Toast({ toast, onDismiss }: { toast: ToastInput; onDismiss: () => void }) {
  const { t } = useT();
  const tone = toast.tone ?? "success";
  const duration = toast.duration ?? 5000;
  const [paused, setPaused] = useState(false);
  const done = useRef(onDismiss);
  done.current = onDismiss;
  useEffect(() => {
    if (duration === 0 || paused) return;
    const id = window.setTimeout(() => done.current(), duration);
    return () => window.clearTimeout(id);
  }, [duration, paused]);
  return (
    <div
      role={tone === "destructive" ? "alert" : "status"}
      onPointerEnter={() => setPaused(true)}
      onPointerLeave={() => setPaused(false)}
      className="glass toast-in pointer-events-auto flex items-center gap-2.5 rounded-lg py-2.5 pr-2.5 pl-3"
    >
      <span aria-hidden className={`grid h-[22px] w-[22px] shrink-0 place-items-center rounded-full ${ICON_TONE[tone]}`}>
        <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
          {tone === "success" ? <path d="M3.5 8.4 6.6 11.4 12.5 4.8" /> : tone === "destructive" ? <path d="M8 4v5M8 11.8v.1" /> : <path d="M8 7.2v4.3M8 4.6v.1" />}
        </svg>
      </span>
      <div className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-ui font-medium text-foreground">{toast.title}</span>
        {toast.detail && <span className="truncate text-meta text-muted-foreground">{toast.detail}</span>}
      </div>
      {toast.action && (
        <button
          type="button"
          onClick={() => {
            toast.action?.onClick();
            onDismiss();
          }}
          className="h-7 shrink-0 rounded-sm px-2.5 text-ui font-medium text-primary-ink transition-colors duration-200 hover:bg-primary/14"
        >
          {toast.action.label}
        </button>
      )}
      <button
        type="button"
        aria-label={t("shell.toast.dismiss")}
        title={t("shell.toast.dismiss")}
        onClick={onDismiss}
        className="grid h-6 w-6 shrink-0 place-items-center rounded-sm text-muted-foreground transition-colors duration-200 hover:bg-accent hover:text-foreground"
      >
        <svg aria-hidden width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
          <path d="M2.5 2.5 7.5 7.5M7.5 2.5 2.5 7.5" />
        </svg>
      </button>
    </div>
  );
}
