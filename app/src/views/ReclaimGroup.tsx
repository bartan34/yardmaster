import { useState } from "react";
import { classBytes, sizeText } from "../components/diskMath";
import { GroupTile } from "../components/groups";
import { Icon } from "../components/icons";
import { Button, IconButton } from "../components/ui";
import { useT } from "../i18n";
import type { ReclaimResult, SpaceClass, SpacePayload, TargetRow } from "../types";
import { classFill, ClassTag, CleanDialog, ResultNote } from "./ReclaimClean";
import { Crumbs, PageHead } from "./ReclaimHead";
import { Peek, ViaTag } from "./ReclaimRows";

const CLASSES: SpaceClass[] = ["safe", "review", "elsewhere"];

/**
 * One group: its size, how it splits by class, and each target as a card with its
 * largest items. "Clean … safe" is Quick clean limited to the group's safe targets
 * (`safe_targets` from Rust): the same dry run first, nothing moves without it.
 */
export function ReclaimGroup({
  space,
  id,
  clean,
  onBack,
  onOpen,
  onChanged,
}: {
  space: SpacePayload;
  id: string;
  /** Open with the clean preview already showing (the list's hover button). */
  clean: boolean;
  onBack: () => void;
  onOpen: (target: string) => void;
  onChanged: () => void;
}) {
  const { t } = useT();
  const g = space.groups.find((x) => x.id === id);
  const [sheet, setSheet] = useState(clean && (g?.safe ?? 0) > 0);
  const [result, setResult] = useState<ReclaimResult | null>(null);

  const crumbs = <Crumbs parts={[{ label: t("reclaim.group.all"), onClick: onBack }, { label: g?.label ?? id }]} />;
  if (!g) {
    return (
      <>
        {crumbs}
        <p className="text-meta text-muted-foreground">{t("reclaim.group.gone")}</p>
      </>
    );
  }
  const split = classBytes(g.targets);
  const labels: Record<SpaceClass, string> = {
    safe: t("reclaim.growth.safe"),
    review: t("reclaim.growth.review"),
    elsewhere: t("reclaim.growth.elsewhere"),
  };
  const shown = CLASSES.filter((c) => split[c] > 0);
  const sub = [
    t("reclaim.group.places", { count: g.targets.length }),
    g.safe > 0 ? t("reclaim.group.safeIn", { size: g.safe_label, count: g.safe_targets.length }) : t("reclaim.group.nothingSafe"),
  ].join(" · ");
  return (
    <>
      {crumbs}
      <PageHead
        tile={<GroupTile id={g.id} size="lg" />}
        title={g.label}
        sub={
          <>
            <span className="tnum font-mono text-soft-foreground">{g.size}</span> · {sub}
          </>
        }
      >
        {g.safe > 0 && (
          <Button variant="primary" size="sm" onClick={() => setSheet(true)}>
            {t("reclaim.group.clean", { size: g.safe_label })}
          </Button>
        )}
      </PageHead>

      {shown.length > 0 && (
        <div className="flex flex-col gap-2">
          <div
            className="flex h-2 gap-0.5 overflow-hidden rounded-full"
            role="img"
            aria-label={shown.map((c) => `${labels[c]} ${sizeText(split[c])}`).join(", ")}
          >
            {shown.map((c) => (
              <span key={c} className={`h-full ${classFill(c)}`} style={{ flex: `${split[c]} 1 0` }} />
            ))}
          </div>
          <ul className="flex flex-wrap gap-x-5 gap-y-1">
            {shown.map((c) => (
              <li key={c} className="flex items-center gap-1.5">
                <ClassTag cls={c} label={labels[c]} />
                <span className="tnum font-mono text-fine text-soft-foreground">{sizeText(split[c])}</span>
              </li>
            ))}
          </ul>
        </div>
      )}

      {result && <ResultNote result={result} onDismiss={() => setResult(null)} />}

      <ul className="flex flex-col gap-2.5">
        {g.targets.map((row) => (
          <TargetCard key={row.id} row={row} version={space.measured_at_ms} onOpen={onOpen} />
        ))}
      </ul>

      {sheet && (
        <CleanDialog
          selection={{ kind: "safe", targets: g.safe_targets }}
          context={g.label}
          onClose={() => setSheet(false)}
          onDone={(r) => {
            setSheet(false);
            setResult(r);
            onChanged();
          }}
        />
      )}
    </>
  );
}

/** A target as a card: name, class, size, what it is, and its three largest items. */
function TargetCard({ row, version, onOpen }: { row: TargetRow; version: number; onOpen: (id: string) => void }) {
  const { t } = useT();
  return (
    <li className="card flex flex-col gap-2 px-3.5 py-3" aria-label={row.name}>
      <div className="flex items-center gap-2.5">
        <button
          type="button"
          onClick={() => onOpen(row.id)}
          className="min-w-0 truncate rounded-xs text-left text-title font-medium text-foreground hover:underline"
          title={row.name}
        >
          {row.name}
        </button>
        <ClassTag cls={row.class} label={row.class_label} />
        {row.via && <ViaTag via={row.via} />}
        <span className="flex-1" />
        <span className="numeral tnum shrink-0 text-title text-foreground">{row.size}</span>
        <IconButton label={t("reclaim.group.open", { name: row.name })} onClick={() => onOpen(row.id)}>
          <Icon.ChevronRight />
        </IconButton>
      </div>
      {row.meta && (
        <p className="truncate text-meta text-muted-foreground" title={row.meta}>
          {row.meta}
        </p>
      )}
      {row.bytes > 0 && <Peek id={row.id} version={version} onOpen={onOpen} limit={3} />}
    </li>
  );
}
