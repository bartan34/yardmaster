//! `yardmaster skills add`: install a skill from GitHub into `~/.agents/skills`. The
//! fetching, reading, and writing happen in `yardmaster_agents::write::install`; this
//! module prints the dry run (what would be written, and the `SKILL.md` text) and asks
//! for `--yes`.
//!
//! Everything printed comes from a repository the user does not control, so control
//! characters are stripped from it before it reaches the terminal.

use std::fmt::Write as _;
use std::path::Path;

use yardmaster_agents::write::{
    apply_skill_install, apply_skill_update, check_skill_updates, parse_skill_source,
    plan_skill_install, plan_skill_update, DiffTag, OriginKind, PlanKind, SkillFile,
    SkillInstallPlan, SkillUpdatePlan, UpdateState,
};
use yardmaster_core::redact::strip_control;

use super::config::tilde;
use super::write::{
    grid, not_applied, plan_footer, plan_table, report_summary, report_table, roots, Verb,
};
use super::{human_bytes, plural, ui};

/// Lines of `SKILL.md` shown in the dry run.
const PREVIEW_LINES: usize = 40;
/// Commit characters shown.
const SHORT_COMMIT: usize = 12;

/// When `--yes` was passed and the plan has nothing to write, exit 1 only when the plan
/// refused — `PlanKind::Skip` (e.g. already up to date) is a successful no-op.
fn should_exit_nonzero_before_apply(yes: bool, kind: PlanKind) -> bool {
    yes && kind == PlanKind::Refuse
}

pub(crate) fn run(json: bool, spec: &str, yes: bool) -> anyhow::Result<()> {
    let roots = roots()?;
    // A spec that cannot be right is refused before anything is fetched.
    parse_skill_source(spec)?;
    if !json {
        eprintln!("Fetching {spec} from GitHub (git clone --depth 1)…");
    }
    let plan = plan_skill_install(&roots, spec)?;
    if !(yes && plan.writes()) {
        if json {
            println!("{}", serde_json::to_string_pretty(&plan)?);
        } else {
            let home = yardmaster_agents::paths::home();
            print!("{}", describe(&plan, home.as_deref()));
            println!(
                "{}",
                plan_table(std::slice::from_ref(&plan.step), Verb::Add)
            );
            println!("{}", plan_footer(usize::from(plan.writes())));
        }
        // Asked to install and the plan refuses: say so in the exit code too.
        if should_exit_nonzero_before_apply(yes, plan.step.kind) {
            std::process::exit(1);
        }
        return Ok(());
    }
    let data = yardmaster_core::config::data_dir();
    let report = apply_skill_install(&plan, data.as_deref());
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("{}", report_table(&report.results));
        println!("{}", report_summary(&report));
        if report.done() > 0 {
            println!(
                "Share it with your agents: yardmaster skills link {}",
                strip_control(&plan.name)
            );
        }
    }
    if not_applied(&report) {
        std::process::exit(1);
    }
    Ok(())
}

/// `yardmaster skills check`: which installed skills have a newer version at the
/// GitHub source Yardmaster or the `skills` CLI recorded.
pub(crate) fn check(json: bool, names: &[String]) -> anyhow::Result<()> {
    let roots = roots()?;
    let data = yardmaster_core::config::data_dir();
    if !json {
        eprintln!("Checking the GitHub sources (git clone --depth 1, folder listings only)…");
    }
    let rows = check_skill_updates(&roots, data.as_deref(), names);
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    if rows.is_empty() {
        println!(
            "No installed skill has a recorded GitHub source (skills added with \
             `yardmaster skills add` or `npx skills add` do)."
        );
        return Ok(());
    }
    let mut table = grid(["SKILL", "SOURCE", "STATE", "NOTE"]);
    for row in &rows {
        let state = match row.state {
            UpdateState::Current => "up to date",
            UpdateState::Available => "update available",
            UpdateState::Unknown => "unknown",
        };
        let mut note = row.detail.clone().unwrap_or_default();
        if row.modified {
            if !note.is_empty() {
                note.push_str("; ");
            }
            note.push_str("changed on disk since it was installed");
        }
        if row.recorded_by == OriginKind::SkillsCli {
            if !note.is_empty() {
                note.push_str("; ");
            }
            note.push_str("installed by the skills CLI");
        }
        table.add_row([
            strip_control(&row.name),
            strip_control(&row.source),
            state.to_owned(),
            strip_control(&note),
        ]);
    }
    println!("{table}");
    let available = rows
        .iter()
        .filter(|r| r.state == UpdateState::Available)
        .count();
    if available > 0 {
        println!(
            "{} available. See what changes with `yardmaster skills update <name>`.",
            plural(available, "update", "updates")
        );
    }
    Ok(())
}

/// `yardmaster skills update <name>`: the dry run of replacing an installed skill with
/// the version at its source, applied with `--yes`.
pub(crate) fn update(json: bool, name: &str, yes: bool) -> anyhow::Result<()> {
    let roots = roots()?;
    let data = yardmaster_core::config::data_dir();
    if !json {
        eprintln!("Fetching the source of {name} (git clone --depth 1)…");
    }
    let plan = plan_skill_update(&roots, data.as_deref(), name)?;
    if !(yes && plan.writes()) {
        if json {
            println!("{}", serde_json::to_string_pretty(&plan)?);
        } else {
            print!("{}", describe_update(&plan));
            println!(
                "{}",
                plan_table(std::slice::from_ref(&plan.step), Verb::Edit)
            );
            println!("{}", plan_footer(usize::from(plan.writes())));
        }
        if should_exit_nonzero_before_apply(yes, plan.step.kind) {
            std::process::exit(1);
        }
        return Ok(());
    }
    let Some(data) = data else {
        anyhow::bail!("no data folder known for the backup");
    };
    let report = apply_skill_update(&plan, &data);
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("{}", report_table(&report.results));
        println!("{}", report_summary(&report));
    }
    if not_applied(&report) {
        std::process::exit(1);
    }
    Ok(())
}

fn describe_update(plan: &SkillUpdatePlan) -> String {
    let mut out = String::new();
    let short = |c: &str| c.chars().take(SHORT_COMMIT).collect::<String>();
    let from = plan
        .from_commit
        .as_deref()
        .map_or_else(|| "the installed version".to_owned(), short);
    let _ = writeln!(
        out,
        "Skill {} from {}: {} → {}",
        strip_control(&plan.name),
        strip_control(&plan.source),
        strip_control(&from),
        strip_control(&short(&plan.commit))
    );
    if plan.modified {
        out.push_str(
            "  Changed on disk since it was installed: those edits move to the backup too.\n",
        );
    }
    let mut files = grid(["PATH", "CHANGE", "SIZE"]);
    let mut any = false;
    for (list, word) in [(&plan.added, "added"), (&plan.changed, "changed")] {
        for f in list {
            any = true;
            files.add_row([
                strip_control(&f.path),
                word.to_owned(),
                human_bytes(f.bytes),
            ]);
        }
    }
    for path in &plan.removed {
        any = true;
        files.add_row([strip_control(path), "removed".to_owned(), String::new()]);
    }
    if any {
        let _ = writeln!(out, "\n{files}");
        let _ = writeln!(out, "{} unchanged", plural(plan.unchanged, "file", "files"));
    }
    if !plan.skill_md_diff.is_empty() {
        out.push_str("\nSKILL.md:\n");
        for line in plan.skill_md_diff.iter().take(PREVIEW_LINES * 2) {
            let mark = match line.tag {
                DiffTag::Add => '+',
                DiffTag::Remove => '-',
                DiffTag::Context => ' ',
                DiffTag::Gap => '…',
            };
            let _ = writeln!(out, "  {mark} {}", strip_control(&line.text));
        }
    }
    if !plan.problems.is_empty() {
        out.push_str("\nProblems:\n");
        for problem in &plan.problems {
            let _ = writeln!(out, "  - {}", strip_control(problem));
        }
    }
    out.push('\n');
    out
}

/// Everything above the step table: where the skill is from, what it is, its files,
/// the problems and sibling skills, and the start of `SKILL.md`.
fn describe(plan: &SkillInstallPlan, home: Option<&Path>) -> String {
    let mut out = String::new();
    let commit: String = plan.commit.chars().take(SHORT_COMMIT).collect();
    let _ = writeln!(
        out,
        "Skill {} from {} @ {}",
        strip_control(&plan.name),
        strip_control(&plan.source),
        strip_control(&commit)
    );
    let folder = if plan.folder.is_empty() {
        "(repository root)"
    } else {
        &plan.folder
    };
    let _ = writeln!(out, "  folder  {}", strip_control(folder));
    if let Some(about) = plan.description.as_deref().filter(|d| !d.is_empty()) {
        let _ = writeln!(out, "  about   {}", strip_control(about));
    }
    if !plan.target.as_os_str().is_empty() {
        let _ = writeln!(out, "  target  {}", tilde(&plan.target, home));
    }
    if !plan.files.is_empty() {
        out.push('\n');
        let _ = writeln!(out, "{}", files_table(&plan.files));
        let _ = writeln!(
            out,
            "{}, {}",
            plural(plan.files.len(), "file", "files"),
            human_bytes(plan.total_bytes)
        );
    }
    if !plan.problems.is_empty() {
        out.push_str("\nProblems:\n");
        for problem in &plan.problems {
            let _ = writeln!(out, "  - {}", strip_control(problem));
        }
    }
    if !plan.others.is_empty() {
        let _ = writeln!(out, "\nOther skills in this repository (pick one with `yardmaster skills add {}/<folder>`):",
            repo_of(&plan.source)
        );
        for other in &plan.others {
            let _ = writeln!(out, "  {}", strip_control(other));
        }
    }
    if !plan.skill_md.is_empty() {
        out.push_str("\nSKILL.md:\n");
        out.push_str(&preview(&plan.skill_md, plan.skill_md_truncated));
    }
    out.push('\n');
    out
}

/// `owner/repo` of a source written `owner/repo[/path][@ref]`.
fn repo_of(source: &str) -> String {
    source
        .split('@')
        .next()
        .unwrap_or(source)
        .splitn(3, '/')
        .take(2)
        .collect::<Vec<_>>()
        .join("/")
}

fn files_table(files: &[SkillFile]) -> comfy_table::Table {
    let mut table = grid(["PATH", "SIZE", "EXEC"]);
    for file in files {
        table.add_row([
            strip_control(&file.path),
            human_bytes(file.bytes),
            if file.executable { "yes" } else { "" }.to_owned(),
        ]);
    }
    table
}

/// The first lines of `SKILL.md`, indented, with a note when there are more.
fn preview(text: &str, cut: bool) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    for line in lines.iter().take(PREVIEW_LINES) {
        out.push_str("  ");
        out.push_str(&strip_control(line));
        out.push('\n');
    }
    let hidden = lines.len().saturating_sub(PREVIEW_LINES);
    if hidden > 0 {
        let _ = writeln!(
            out,
            "  {}",
            ui::more(
                hidden,
                if hidden == 1 { "line" } else { "lines" },
                "full text with --json"
            )
        );
    } else if cut {
        out.push_str("  … cut here, full text with --json\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repo_comes_from_any_source_form() {
        for spec in ["a/b", "a/b/skills/x", "a/b@main", "a/b/skills/x@v1"] {
            let source = parse_skill_source(spec).expect("parses");
            assert_eq!(repo_of(&source.display()), "a/b", "{spec}");
        }
    }

    #[test]
    fn the_preview_cuts_at_forty_lines_and_says_how_many_are_left() {
        let short = "a\nb\n";
        assert_eq!(preview(short, false), "  a\n  b\n");
        let long = (0..45).fold(String::new(), |mut acc, i| {
            let _ = writeln!(acc, "line {i}");
            acc
        });
        let out = preview(&long, false);
        assert!(out.contains("line 39") && !out.contains("line 40"), "{out}");
        assert!(
            out.ends_with("  … and 5 more lines (full text with --json)\n"),
            "{out}"
        );
        assert!(preview("x\n", true).contains("cut here"));
    }

    #[test]
    fn the_preview_strips_terminal_escapes() {
        let out = preview("\u{1b}[31mred\u{1b}[0m\n", false);
        assert!(!out.contains('\u{1b}'), "{out:?}");
    }

    #[test]
    fn the_file_table_marks_executables() {
        let files = vec![
            SkillFile {
                path: "SKILL.md".to_owned(),
                bytes: 120,
                executable: false,
            },
            SkillFile {
                path: "run.sh".to_owned(),
                bytes: 2048,
                executable: true,
            },
        ];
        let mut table = files_table(&files);
        table.force_no_tty();
        let out = table.to_string();
        let script = out.lines().find(|l| l.contains("run.sh")).expect("row");
        assert!(
            script.contains("2.0 KB") && script.contains("yes"),
            "{script}"
        );
        let md = out.lines().find(|l| l.contains("SKILL.md")).expect("row");
        assert!(!md.contains("yes"), "{md}");
        assert!(out.contains("PATH") && out.contains("SIZE") && out.contains("EXEC"));
    }

    #[test]
    fn skip_with_yes_exits_zero_and_refuse_exits_nonzero() {
        assert!(!should_exit_nonzero_before_apply(true, PlanKind::Skip));
        assert!(should_exit_nonzero_before_apply(true, PlanKind::Refuse));
        assert!(!should_exit_nonzero_before_apply(false, PlanKind::Refuse));
    }
}
