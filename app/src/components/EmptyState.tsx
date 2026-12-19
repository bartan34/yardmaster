import { Mark } from "./icons";

export function EmptyState({ title, hint }: { title: string; hint: string }) {
  return (
    <div className="rise flex h-full flex-col items-center justify-center gap-2 px-8 text-center">
      <span className="mb-1 grid h-10 w-10 place-items-center rounded-full bg-muted text-muted-foreground" aria-hidden>
        <Mark size={24} />
      </span>
      <p className="text-title font-medium text-foreground">{title}</p>
      <p className="text-meta leading-snug text-muted-foreground [text-wrap:balance]">{hint}</p>
    </div>
  );
}
