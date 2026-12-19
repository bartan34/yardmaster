import { useState } from "react";
import { GroupIcon } from "../components/groups";
import { Icon } from "../components/icons";
import { Button } from "../components/ui";
import { useT } from "../i18n";
import type { ReclaimResult, SpacePayload } from "../types";
import { CleanSheet, ResultNote } from "./ReclaimClean";
import { TargetLine } from "./ReclaimRows";

/**
 * One group: its size, what of it is safe, and its targets as rows that open in
 * place. "Clean this group" is the overview's Quick clean limited to the group's safe
 * targets (`safe_targets` from Rust): the same dry run first, nothing moves without it.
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
  const [sheet, setSheet] = useState(clean);
  const [result, setResult] = useState<ReclaimResult | null>(null);
  const g = space.groups.find((x) => x.id === id);

  const back = (
    <Button size="sm" icon={<span className="inline-flex rotate-180"><Icon.Chevron open={false} /></span>} onClick={onBack}>
      {t("reclaim.group.all")}
    </Button>
  );
  if (!g) {
    return (
      <div className="flex flex-col items-start gap-2 px-5 py-3">
        {back}
        <p className="text-meta text-muted-foreground">{t("reclaim.group.gone")}</p>
      </div>
    );
  }
  const safeCount = g.safe_targets.length;
  return (
    <div className="flex flex-col gap-3 px-5 py-3">
      <div className="flex flex-col gap-1.5">
        <div>{back}</div>
        <div className="flex items-center gap-2">
          <GroupIcon id={g.id} />
          <h2 className="min-w-0 truncate text-title font-semibold text-foreground" title={g.label}>
            {g.label}
          </h2>
          <span className="tnum ml-auto shrink-0 font-mono text-ui text-foreground">{g.size}</span>
        </div>
        <p className="text-meta text-muted-foreground">
          {t("reclaim.group.places", { count: g.targets.length })}
          {g.safe > 0
            ? ` · ${t("reclaim.group.safeIn", { size: g.safe_label, count: safeCount })}`
            : ` · ${t("reclaim.group.nothingSafe")}`}
        </p>
      </div>

      {result && <ResultNote result={result} onDismiss={() => setResult(null)} />}

      {g.safe > 0 &&
        (sheet ? (
          <CleanSheet
            selection={{ kind: "safe", targets: g.safe_targets }}
            onClose={() => setSheet(false)}
            onDone={(r) => {
              setSheet(false);
              setResult(r);
              onChanged();
            }}
          />
        ) : (
          <div>
            <Button variant="secondary" onClick={() => setSheet(true)}>
              {t("reclaim.group.clean", { size: g.safe_label })}
            </Button>
          </div>
        ))}

      <ul className="-mx-2.5 flex flex-col">
        {g.targets.map((row) => (
          <TargetLine key={row.id} t={row} version={space.measured_at_ms} onOpen={onOpen} />
        ))}
      </ul>
    </div>
  );
}
