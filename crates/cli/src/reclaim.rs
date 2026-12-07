//! `yardmaster prune` and `yardmaster archive`: the CLI side of Reclaim for agent data.
//! Every move happens in `yardmaster_agents::prune` (into the system Trash, through
//! `yardmaster_space::trash`), every delete in `Archive::purge` (batches archived before
//! the Trash); this module picks, prints, and asks for `--yes`.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context};
use clap::{Subcommand, ValueEnum};
use comfy_table::{Cell, CellAlignment, Table};
use yardmaster_agents::prune::{Archive, PruneItem};
use yardmaster_agents::VendorArchive;
use yardmaster_agents::{
    kinds_label, plan_prune, prune_safely, ItemKind, PrunePlan, PruneReport, Roots, Scope,
    Selection,
};
use yardmaster_space::Trash;

use super::config::tilde;
use super::{human_bytes, human_uptime, plural, truncate, ui, CliAgent};

/// Rows of a plan printed before folding the rest into "… and N more".
const SHOWN: usize = 20;

/// What `prune --what` looks at.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum What {
    /// Session transcripts and their per-session files
    Sessions,
    /// Debug logs, shell snapshots, MCP logs, and temporary files agents leave behind
    Caches,
    /// Git worktrees agents created
    Worktrees,
    /// All of the above
    All,
}

/// The groups `--what` names.
pub(crate) fn scope(what: &[What]) -> Scope {
    let mut scope = Scope::default();
    for w in what {
        match w {
            What::Sessions => scope.sessions = true,
            What::Caches => scope.caches = true,
            What::Worktrees => scope.worktrees = true,
            What::All => scope = Scope::ALL,
        }
    }
    scope
}

#[derive(Subcommand)]
pub(crate) enum ArchiveAction {
    /// List archived batches (default)
    List,
    /// Move a batch's items back where they came from (never overwrites)
    Restore {
        /// Batch id, as shown by `yardmaster archive`
        batch: String,
    },
    /// Delete archived batches for good to free the space
    Empty {
        /// Only these batches (default: all of them)
        batches: Vec<String>,
        /// Only batches archived longer ago than this (e.g. 30d, 2w)
        #[arg(long, value_parser = parse_age)]
        older_than: Option<u64>,
        /// Actually delete; without this flag only a dry run is printed
        #[arg(long)]
        yes: bool,
    },
}

/// Parse `30d`, `2w`, `12h`, `90m`; a bare number is days. Returns milliseconds.
pub(crate) fn parse_age(text: &str) -> Result<u64, String> {
    let text = text.trim();
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let n: u64 = number
        .parse()
        .map_err(|_| format!("'{text}' is not an age like 30d, 2w, 12h"))?;
    let unit_ms: u64 = match unit {
        "" | "d" => 86_400_000,
        "w" => 7 * 86_400_000,
        "h" => 3_600_000,
        "m" => 60_000,
        _ => return Err(format!("unknown unit '{unit}' (use m, h, d, or w)")),
    };
    n.checked_mul(unit_ms)
        .ok_or_else(|| format!("'{text}' is too large"))
}

pub(crate) fn prune(
    json: bool,
    scope: Scope,
    older_than: Option<u64>,
    agent: Option<CliAgent>,
    project: Option<PathBuf>,
    sessions: &[String],
    yes: bool,
) -> anyhow::Result<()> {
    if older_than.is_none() && sessions.is_empty() {
        bail!("say what to prune: --older-than 30d, or --session <id> (see `yardmaster sessions`)");
    }
    if !sessions.is_empty() && !scope.sessions {
        bail!("--session names sessions; add `--what sessions`");
    }
    let scan = yardmaster_agents::scan_all();
    let ids = resolve_ids(&scan.sessions, sessions)?;
    let project = project
        .map(|p| std::path::absolute(&p).with_context(|| format!("bad path {}", p.display())))
        .transpose()?;
    let selection = Selection {
        ids,
        older_than_ms: older_than,
        agent: agent.map(CliAgent::agent),
        project,
        scope,
    };
    let plan = plan_prune(&Roots::default_locations(), &scan.sessions, &selection);
    let trash = Trash::default_location().context("no home or data folder for the Trash")?;

    if !yes {
        if json {
            println!("{}", serde_json::to_string_pretty(&plan)?);
        } else {
            print_plan(&plan);
            if !plan.is_empty() {
                println!(
                    "Re-run with --yes to move them. Nothing is deleted: `yardmaster trash restore <batch>` puts them back."
                );
            }
        }
        return Ok(());
    }

    let report = prune_safely(&plan, &trash);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "plan": plan, "report": report }))?
        );
    } else {
        print_report(&report, &plan);
    }
    if !report.failed.is_empty() {
        std::process::exit(1);
    }
    Ok(())
}

/// Full session ids for the given prefixes (at least 4 characters, unambiguous).
pub(crate) fn resolve_ids(
    sessions: &[yardmaster_agents::Session],
    wanted: &[String],
) -> anyhow::Result<Vec<String>> {
    let mut ids = Vec::new();
    for w in wanted {
        if w.len() < 4 {
            bail!("session id '{w}' is too short; give at least 4 characters");
        }
        let matches: Vec<&str> = sessions
            .iter()
            .map(|s| s.id.as_str())
            .filter(|id| id.starts_with(w.as_str()))
            .collect();
        match matches.as_slice() {
            [one] => ids.push((*one).to_owned()),
            [] => bail!("no stored session matches '{w}' (see `yardmaster sessions`)"),
            _ => bail!(
                "'{w}' matches {} sessions; give more of the id",
                matches.len()
            ),
        }
    }
    Ok(ids)
}

fn print_plan(plan: &PrunePlan) {
    if plan.is_empty() && plan.refused().is_empty() {
        println!("Nothing matches.");
        return;
    }
    if !plan.is_empty() {
        println!(
            "Would move {} ({}) to the Trash:",
            kinds_label(plan.items().iter().map(|i| i.kind)),
            human_bytes(plan.bytes()),
        );
        let kinds = plan.items().iter().any(|i| i.kind != ItemKind::Session);
        let mut header = vec!["AGENT", "PROJECT", "TITLE", "ACTIVE", "SIZE"];
        if kinds {
            header.insert(0, "KIND");
        }
        let mut table = ui::table();
        table.set_header(header);
        let mut items: Vec<&PruneItem> = plan.items().iter().collect();
        items.sort_by_key(|i| std::cmp::Reverse(i.bytes));
        for item in items.into_iter().take(SHOWN) {
            let mut row = item_row(item);
            if kinds {
                row.insert(0, Cell::new(item.kind.label()));
            }
            table.add_row(row);
        }
        println!("{table}");
        if plan.items().len() > SHOWN {
            println!("{}", ui::more(plan.items().len() - SHOWN, "", ""));
        }
    }
    print_refused(plan.refused());
}

fn item_row(item: &PruneItem) -> Vec<Cell> {
    let project = item
        .cwd
        .as_deref()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let active = item
        .modified_ms
        .map(|ms| format!("{} ago", human_uptime(ms / 1000)))
        .unwrap_or_default();
    vec![
        Cell::new(item.agent.label()),
        Cell::new(project),
        Cell::new(truncate(
            item.title.as_deref().unwrap_or(&item.session_id),
            48,
        )),
        Cell::new(active),
        Cell::new(human_bytes(item.bytes)),
    ]
}

fn print_refused(refused: &[yardmaster_agents::prune::Refused]) {
    if refused.is_empty() {
        return;
    }
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for r in refused {
        let label = r.reason.label();
        match counts.iter_mut().find(|(l, _)| *l == label) {
            Some((_, n)) => *n += 1,
            None => counts.push((label, 1)),
        }
    }
    let parts: Vec<String> = counts.iter().map(|(l, n)| format!("{n} {l}")).collect();
    println!("Left in place: {}.", parts.join(" · "));
}

fn print_report(report: &PruneReport, plan: &PrunePlan) {
    match &report.batch {
        Some(batch) => {
            println!(
                "Moved {} ({}) to the Trash, batch {batch}.",
                kinds_label(report.moved.iter().map(|a| a.kind)),
                human_bytes(report.bytes)
            );
            println!(
                "Undo: yardmaster trash restore {batch}   The space is freed when the Trash is emptied."
            );
        }
        None if plan.is_empty() => println!("Nothing to move."),
        None => println!("Nothing was moved."),
    }
    print_refused(&report.refused);
    for f in &report.failed {
        eprintln!(
            "failed: {} {} {}: {}",
            f.agent.label(),
            f.kind.label(),
            f.session_id,
            f.error
        );
    }
}

pub(crate) fn archive(json: bool, action: Option<ArchiveAction>) -> anyhow::Result<()> {
    let archive = Archive::default_location().context("no data directory for the archive")?;
    match action.unwrap_or(ArchiveAction::List) {
        ArchiveAction::List => list(json, &archive),
        ArchiveAction::Restore { batch } => {
            let report = archive.restore(&batch)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Restored {} ({}).",
                    plural(report.restored.len(), "item", "items"),
                    human_bytes(report.bytes)
                );
                for (id, reason) in &report.skipped {
                    println!("Kept in the archive: {id} ({reason})");
                }
            }
            if !report.skipped.is_empty() {
                std::process::exit(1);
            }
            Ok(())
        }
        ArchiveAction::Empty {
            batches,
            older_than,
            yes,
        } => empty(json, &archive, &batches, older_than, yes),
    }
}

/// The chats the agents archived themselves (Codex, OpenCode), read-only: Yardmaster
/// only counts them and never moves or deletes them.
fn vendor_archives() -> Vec<VendorArchive> {
    let roots = Roots::default_locations();
    let opencode = yardmaster_agents::paths::opencode_root();
    yardmaster_agents::vendor_archives(&roots, opencode.as_deref())
}

fn vendor_json(archives: &[VendorArchive]) -> Vec<serde_json::Value> {
    archives
        .iter()
        .map(|a| {
            serde_json::json!({
                "agent": a.agent,
                "sessions": a.sessions,
                "bytes": a.bytes,
                "dir": a.dir,
                "newest_ms": a.newest_ms,
            })
        })
        .collect()
}

/// A table of what each agent archived itself, with a line saying who owns it.
fn vendor_table(archives: &[VendorArchive], now_ms: u64, home: Option<&Path>) -> Table {
    let mut table = ui::table();
    table.set_header(["AGENT", "CHATS", "SIZE", "NEWEST", "WHERE"]);
    for column in 1..=3 {
        if let Some(c) = table.column_mut(column) {
            c.set_cell_alignment(CellAlignment::Right);
        }
    }
    for a in archives {
        table.add_row([
            a.agent.label(),
            a.sessions.to_string(),
            human_bytes(a.bytes),
            a.newest_ms.map_or_else(String::new, |ms| {
                format!("{} ago", human_uptime(ms.min(now_ms) / 1000))
            }),
            tilde(&a.dir, home),
        ]);
    }
    table
}

fn list(json: bool, archive: &Archive) -> anyhow::Result<()> {
    let (batches, notes) = archive.batches();
    let vendor = vendor_archives();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "batches": batches,
                "vendor_archives": vendor_json(&vendor),
            }))?
        );
    } else if batches.is_empty() {
        println!("The archive is empty ({}).", archive.root().display());
    } else {
        let mut table = ui::table();
        table.set_header(["BATCH", "ARCHIVED", "HOLDS", "SIZE"]);
        for b in &batches {
            table.add_row([
                Cell::new(&b.id),
                Cell::new(format!("{} ago", human_uptime(b.created_at_ms / 1000))),
                Cell::new(kinds_label(b.sessions.iter().map(|s| s.kind))),
                Cell::new(human_bytes(b.bytes)),
            ]);
        }
        println!("{table}");
        let total = batches.iter().fold(0u64, |a, b| a.saturating_add(b.bytes));
        println!("{} in {}.", human_bytes(total), archive.root().display());
    }
    if !json && !vendor.is_empty() {
        let home = yardmaster_agents::paths::home();
        println!("\nArchived by the agents themselves (Yardmaster only counts these):");
        println!(
            "{}",
            vendor_table(&vendor, super::usage::now_ms(), home.as_deref())
        );
    }
    for note in notes {
        eprintln!("note: {note}");
    }
    Ok(())
}

fn empty(
    json: bool,
    archive: &Archive,
    wanted: &[String],
    older_than: Option<u64>,
    yes: bool,
) -> anyhow::Result<()> {
    let (batches, _) = archive.batches();
    for w in wanted {
        if !batches.iter().any(|b| &b.id == w) {
            bail!("no archived batch '{w}' (see `yardmaster archive`)");
        }
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let chosen: Vec<&yardmaster_agents::Batch> = batches
        .iter()
        .filter(|b| wanted.is_empty() || wanted.contains(&b.id))
        .filter(|b| older_than.is_none_or(|age| now_ms.saturating_sub(b.created_at_ms) > age))
        .collect();
    let bytes = chosen.iter().fold(0u64, |a, b| a.saturating_add(b.bytes));
    if !yes {
        if json {
            println!("{}", serde_json::to_string_pretty(&chosen)?);
        } else if chosen.is_empty() {
            println!("Nothing to delete.");
        } else {
            println!(
                "Would delete {} ({}) for good. Re-run with --yes to do it.",
                plural(chosen.len(), "archived batch", "archived batches"),
                human_bytes(bytes)
            );
        }
        return Ok(());
    }
    let mut freed = 0u64;
    let mut errors = Vec::new();
    for b in &chosen {
        match archive.purge(&b.id) {
            Ok(n) => freed = freed.saturating_add(n),
            Err(err) => errors.push(err.to_string()),
        }
    }
    if json {
        println!(
            "{}",
            serde_json::json!({ "deleted": chosen.len() - errors.len(), "bytes": freed, "errors": errors })
        );
    } else {
        println!(
            "Deleted {}, freed {}.",
            plural(chosen.len() - errors.len(), "batch", "batches"),
            human_bytes(freed)
        );
        for e in &errors {
            eprintln!("error: {e}");
        }
    }
    if !errors.is_empty() {
        std::process::exit(1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{parse_age, scope, What};
    use yardmaster_agents::Scope;

    #[test]
    fn what_names_groups() {
        assert_eq!(scope(&[What::Sessions]), Scope::SESSIONS);
        assert_eq!(scope(&[What::Caches, What::All]), Scope::ALL);
        let s = scope(&[What::Caches, What::Worktrees]);
        assert!(!s.sessions && s.caches && s.worktrees);
    }

    #[test]
    fn ages_parse_with_units() {
        assert_eq!(parse_age("30d"), Ok(30 * 86_400_000));
        assert_eq!(parse_age("30"), Ok(30 * 86_400_000));
        assert_eq!(parse_age("2w"), Ok(14 * 86_400_000));
        assert_eq!(parse_age("12h"), Ok(12 * 3_600_000));
        assert_eq!(parse_age("90m"), Ok(90 * 60_000));
        assert!(parse_age("d").is_err());
        assert!(parse_age("3y").is_err());
        assert!(parse_age("-1d").is_err());
    }
}
