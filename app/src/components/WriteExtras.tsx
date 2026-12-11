import { useState } from "react";
import { t, useT } from "../i18n";
import { Icon } from "./icons";
import type {
  DiffRowView,
  PreviewExtra,
  RuleEditView,
  SkillChangeView,
  SkillInstallView,
  SkillUpdateItemView,
  SkillUpdateView,
  SkillUpdatesView,
  WriteStepRow,
} from "../types";

/*
 * The parts of a write preview that a list of steps cannot show: what a skill from GitHub
 * contains, what a skill update changes, and a rule file's line diff. Every word and number here was made in Rust
 * (`write_view.rs`); this file only lays them out.
 */

/** The body of a preview whose plan has its own contents; `step` is the plan's one step. */
export function ExtraBody({ extra, step }: { extra: PreviewExtra; step: WriteStepRow | undefined }) {
  switch (extra.type) {
    case "skill_install":
      return <SkillInstallBody view={extra} step={step} />;
    case "skill_update":
      return <SkillUpdateBody view={extra} step={step} />;
    case "skill_updates":
      return <SkillUpdatesBody view={extra} />;
    case "rule_edit":
      return <RuleEditBody view={extra} step={step} />;
  }
}

/** The sentence under the title when the plan will not write: why, in the warning tone. */
function StepStatus({ step }: { step: WriteStepRow | undefined }) {
  const { t } = useT();
  if (!step || step.kind === "write") return null;
  return (
    <p className={`px-0.5 pt-1 text-meta [text-wrap:pretty] ${step.kind === "refuse" ? "text-accent-ink" : "text-ink-3"}`} role="status">
      {step.kind === "refuse" ? t("config.extra.refused", { detail: step.detail }) : step.detail}
    </p>
  );
}

/* --- skill install ---------------------------------------------------------------------- */

function SkillInstallBody({ view, step }: { view: SkillInstallView; step: WriteStepRow | undefined }) {
  const { t, rich } = useT();
  return (
    <div className="flex flex-col gap-1.5 pt-1">
      <div className="px-0.5">
        <div className="truncate font-mono text-meta text-ink-2" title={`${view.source} @ ${view.commit}`}>
          {view.source} <span className="text-ink-3">@ {view.commit}</span>
        </div>
        {view.description && <div className="text-meta text-ink-2 [text-wrap:pretty]">{view.description}</div>}
        <div className="text-meta text-ink-3">
          {rich("config.extra.installsTo", { target: view.target }, { target: (s) => <span className="font-mono text-ink-2">{s}</span> })} · {view.size}
        </div>
      </div>
      {view.problems.length > 0 && (
        <ul className="px-0.5 text-meta text-accent-ink">
          {view.problems.map((p) => (
            <li key={p} className="[text-wrap:pretty]">
              {t("config.extra.warning", { problem: p })}
            </li>
          ))}
        </ul>
      )}
      {view.others.length > 0 && (
        <p className="px-0.5 text-meta text-ink-3 [text-wrap:pretty]">
          {rich("config.extra.others", { skills: view.others.join(", ") }, { skills: (s) => <span className="font-mono">{s}</span> })}
        </p>
      )}
      <ul className="scroll flex max-h-[16vh] flex-col gap-px overflow-y-auto" aria-label={t("config.extra.files")}>
        {view.files.map((f) => (
          <li key={f.path} className="flex items-baseline gap-2 rounded-row px-1.5 py-0.5 text-fine">
            <span className="min-w-0 flex-1 truncate font-mono text-ink-2" title={f.path}>
              {f.path}
            </span>
            {f.executable && <span className="shrink-0 text-ink-3">{t("config.extra.executable")}</span>}
            <span className="tnum w-16 shrink-0 text-right font-mono text-ink-3">{f.size}</span>
          </li>
        ))}
      </ul>
      <div>
        <div className="px-0.5 pb-0.5 text-fine text-ink-3">
          {view.skill_md_truncated ? t("config.extra.skillMdStart") : "SKILL.md"}
        </div>
        <pre
          tabIndex={0}
          aria-label="SKILL.md"
          className="scroll max-h-[26vh] overflow-auto rounded-row bg-field p-2 font-mono text-fine whitespace-pre-wrap break-words text-ink-2"
        >
          {view.skill_md}
        </pre>
      </div>
      <StepStatus step={step} />
    </div>
  );
}

/* --- skill update ----------------------------------------------------------------------- */

const CHANGE_LOOK: Record<SkillUpdateView["files"][number]["change"], { sign: string; tone: string }> = {
  added: { sign: "+", tone: "text-live" },
  changed: { sign: "~", tone: "text-ink-2" },
  removed: { sign: "−", tone: "text-danger" },
};

function SkillUpdateFiles({ files }: { files: SkillChangeView[] }) {
  const { t } = useT();
  return (
    <ul className="scroll flex max-h-[16vh] flex-col gap-px overflow-y-auto" aria-label={t("config.extra.filesChange")}>
      {files.map((f) => (
        <li key={f.path} className="flex items-baseline gap-2 rounded-row px-1.5 py-0.5 text-fine">
          <span className={`w-3 shrink-0 text-center font-mono ${CHANGE_LOOK[f.change].tone}`} aria-hidden>
            {CHANGE_LOOK[f.change].sign}
          </span>
          <span className="min-w-0 flex-1 truncate font-mono text-ink-2" title={f.path}>
            {f.path}
          </span>
          <span className="shrink-0 text-ink-3">{t(`config.extra.change.${f.change}`)}</span>
          <span className="tnum w-16 shrink-0 text-right font-mono text-ink-3">{f.size}</span>
        </li>
      ))}
    </ul>
  );
}

function SkillUpdateBody({ view, step }: { view: SkillUpdateView; step: WriteStepRow | undefined }) {
  const { rich } = useT();
  return (
    <div className="flex flex-col gap-1.5 pt-1">
      <div className="px-0.5">
        <div className="text-ui text-ink">{view.headline}</div>
        <div className="truncate font-mono text-meta text-ink-2" title={view.source}>
          {view.source} <span className="text-ink-3">{view.commits}</span>
        </div>
        <div className="text-meta text-ink-3">{view.recorded_by}</div>
      </div>
      {view.warning && (
        <p className="px-0.5 text-meta text-accent-ink [text-wrap:pretty]" role="status">
          {view.warning}
        </p>
      )}
      {view.problems.length > 0 && (
        <ul className="px-0.5 text-meta text-accent-ink">
          {view.problems.map((p) => (
            <li key={p} className="[text-wrap:pretty]">
              {t("config.extra.warning", { problem: p })}
            </li>
          ))}
        </ul>
      )}
      {view.files.length > 0 && <SkillUpdateFiles files={view.files} />}
      {view.diff.length > 0 && (
        <div>
          <div className="px-0.5 pb-0.5 text-fine text-ink-3">SKILL.md</div>
          <Diff rows={view.diff} />
        </div>
      )}
      <p className="px-0.5 text-fine text-ink-3 [text-wrap:pretty]">
        {rich("config.extra.updateBackup", { backup: view.backup }, { backup: (s) => <span className="font-mono">{s}</span> })}
      </p>
      <StepStatus step={step} />
    </div>
  );
}

function itemWord(kind: SkillUpdateItemView["kind"]): string {
  return t(`config.write.step.${kind}`);
}

const ITEM_TONE: Record<SkillUpdateItemView["kind"], string> = {
  write: "text-ink-2",
  refuse: "text-accent-ink",
  skip: "text-ink-3",
};

function SkillUpdatesBody({ view }: { view: SkillUpdatesView }) {
  const { t, rich } = useT();
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const toggle = (key: string) =>
    setOpen((prev) => {
      const next = new Set(prev);
      if (!next.delete(key)) next.add(key);
      return next;
    });

  return (
    <div className="flex flex-col gap-1.5 pt-1">
      <ul className="flex flex-col gap-1" aria-label={t("config.extra.skillsToUpdate")}>
        {view.items.map((item) => {
          const v = item.view;
          const canExpand = v.files.length > 0 || v.diff.length > 0 || v.problems.length > 0;
          const expanded = canExpand && open.has(item.key);
          const header = (
            <>
              <span className="mt-1 inline-flex h-3 w-3 shrink-0 items-center justify-center text-ink-3 [&_svg]:h-3 [&_svg]:w-3">
                {canExpand && <Icon.Chevron open={expanded} />}
              </span>
              <div className="min-w-0 flex-1">
                <div className="flex min-w-0 flex-wrap items-baseline gap-x-2">
                  <span className="font-mono text-ui font-medium text-ink">{v.name}</span>
                  {v.source && (
                    <span className="min-w-0 truncate font-mono text-fine text-ink-3" title={`${v.source} ${v.commits}`.trim()}>
                      {v.source}
                      {v.commits ? ` ${v.commits}` : ""}
                    </span>
                  )}
                </div>
                <div
                  className={`text-fine [text-wrap:pretty] ${
                    item.kind === "refuse" ? "text-accent-ink" : item.kind === "write" ? "text-ink-2" : "text-ink-3"
                  }`}
                >
                  {item.kind === "write" ? v.headline : item.detail}
                </div>
                {v.warning && (
                  <div className="text-fine text-accent-ink [text-wrap:pretty]" role="status">
                    {v.warning}
                  </div>
                )}
                {!expanded && v.problems.length > 0 && (
                  <div className="text-fine text-accent-ink [text-wrap:pretty]">
                    {t("config.extra.warning", { problem: v.problems[0] ?? "" })}
                    {v.problems.length > 1 ? ` · ${t("config.extra.andMore", { count: v.problems.length - 1 })}` : ""}
                  </div>
                )}
              </div>
              <span className={`shrink-0 pt-0.5 text-right text-fine ${ITEM_TONE[item.kind]}`}>{itemWord(item.kind)}</span>
            </>
          );
          return (
            <li key={item.key} className="rounded-row bg-wash">
              {canExpand ? (
                <button
                  type="button"
                  aria-expanded={expanded}
                  onClick={() => toggle(item.key)}
                  className="flex w-full items-start gap-2 rounded-row px-2 py-1.5 text-left outline-none hover:bg-wash-2 focus-visible:bg-wash-2"
                >
                  {header}
                </button>
              ) : (
                <div className="flex items-start gap-2 px-2 py-1.5">{header}</div>
              )}
              {expanded && (
                <div className="flex flex-col gap-1.5 border-t border-line px-2 py-1.5">
                  {v.recorded_by && <div className="px-0.5 text-fine text-ink-3">{v.recorded_by}</div>}
                  {v.problems.length > 0 && (
                    <ul className="px-0.5 text-fine text-accent-ink">
                      {v.problems.map((p) => (
                        <li key={p} className="[text-wrap:pretty]">
                          {t("config.extra.warning", { problem: p })}
                        </li>
                      ))}
                    </ul>
                  )}
                  {v.files.length > 0 && <SkillUpdateFiles files={v.files} />}
                  {v.diff.length > 0 && (
                    <div>
                      <div className="px-0.5 pb-0.5 text-fine text-ink-3">SKILL.md</div>
                      <Diff rows={v.diff} />
                    </div>
                  )}
                </div>
              )}
            </li>
          );
        })}
      </ul>
      <p className="px-0.5 text-fine text-ink-3 [text-wrap:pretty]">
        {rich("config.extra.updatesBackup", { backup: view.backup }, { backup: (s) => <span className="font-mono">{s}</span> })}
      </p>
    </div>
  );
}

/* --- rule edit and drift fix ------------------------------------------------------------ */

function RuleEditBody({ view, step }: { view: RuleEditView; step: WriteStepRow | undefined }) {
  const { rich } = useT();
  return (
    <div className="flex flex-col gap-1.5 pt-1">
      <div className="px-0.5">
        <div className="text-ui text-ink">{view.headline}</div>
        <div className="truncate text-meta text-ink-3" title={view.file}>
          <span className="font-mono text-ink-2">{view.file}</span>
          {view.project ? ` · ${view.project}` : ""} · {view.readers}
        </div>
      </div>
      {view.warning && (
        <p className="px-0.5 text-meta text-accent-ink [text-wrap:pretty]" role="status">
          {view.warning}
        </p>
      )}
      {view.diff.length > 0 && <Diff rows={view.diff} />}
      <p className="px-0.5 text-fine text-ink-3 [text-wrap:pretty]">
        {rich("config.extra.ruleBackup", { backup: view.backup }, { backup: (s) => <span className="font-mono">{s}</span> })}
      </p>
      <StepStatus step={step} />
    </div>
  );
}

const DIFF_ROW: Record<Exclude<DiffRowView["tag"], "gap">, { bg: string; sign: string }> = {
  context: { bg: "", sign: " " },
  add: { bg: "bg-live/10", sign: "+" },
  remove: { bg: "bg-danger/10", sign: "−" },
};

/** A line diff: old and new line numbers in a gutter, added lines on `live`, removed on `danger`. */
function Diff({ rows }: { rows: DiffRowView[] }) {
  const { t } = useT();
  return (
    <div
      tabIndex={0}
      role="table"
      aria-label={t("config.extra.changes")}
      className="scroll max-h-[40vh] overflow-auto rounded-row bg-field py-1 font-mono text-fine"
    >
      {rows.map((r, i) => {
        if (r.tag === "gap") {
          return (
            <div key={i} role="row" className="px-2 py-px text-center text-ink-3" aria-label={t("config.extra.gap")}>
              …
            </div>
          );
        }
        const look = DIFF_ROW[r.tag];
        return (
          <div key={i} role="row" className={`flex min-w-max items-baseline ${look.bg}`}>
            <span role="cell" className="tnum w-9 shrink-0 select-none pr-1 text-right text-ink-3">
              {r.old ?? ""}
            </span>
            <span role="cell" className="tnum w-9 shrink-0 select-none pr-1 text-right text-ink-3">
              {r.new ?? ""}
            </span>
            <span role="cell" aria-label={t(`config.extra.tag.${r.tag}`)} className={`w-4 shrink-0 select-none text-center ${r.tag === "context" ? "text-ink-3" : "text-ink"}`}>
              {look.sign}
            </span>
            <span role="cell" className="whitespace-pre pr-3 text-ink">
              {r.text === "" ? " " : r.text}
            </span>
          </div>
        );
      })}
    </div>
  );
}
