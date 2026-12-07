//! `yardmaster reclaim` and `yardmaster trash`: what development left on this disk, and
//! moving it to the system Trash. Everything is measured, checked, and moved by
//! `yardmaster_space` (`plan_clean`, then `clean_safely`); this module picks, prints, and
//! asks for `--yes`.

use std::path::Path;

use anyhow::{bail, Context};
use clap::Subcommand;
use comfy_table::{Cell, CellAlignment};
use yardmaster_space::{
    catalog, clean_safely, plan_clean, scan, Class, CleanPlan, CleanRefused, CleanReport, Env,
    Group, Item, ItemState, Pick, ScanOptions, Selection, SpaceReport, Target, TargetReport, Trash,
};

use super::{human_bytes, plural, ui};

/// Items printed per target with `--items` before folding the rest.
const SHOWN: usize = 20;

const DAY_MS: u64 = 86_400_000;

/// The snake_case name of a group, as `--group` and the JSON output spell it.
pub(crate) fn group_name(group: Group) -> &'static str {
    match group {
        Group::AgentData => "agent_data",
        Group::Xcode => "xcode",
        Group::Android => "android",
        Group::PackageCaches => "package_caches",
        Group::Toolchains => "toolchains",
        Group::TestBrowsers => "test_browsers",
        Group::Editors => "editors",
        Group::LocalAi => "local_ai",
        Group::Containers => "containers",
        Group::Projects => "projects",
        Group::Downloads => "downloads",
        Group::AppCaches => "app_caches",
    }
}

/// Parses `--group`; the error lists the valid names.
pub(crate) fn parse_group(text: &str) -> Result<Group, String> {
    let wanted = text.trim().to_ascii_lowercase().replace('-', "_");
    Group::ALL
        .into_iter()
        .find(|g| group_name(*g) == wanted)
        .ok_or_else(|| {
            let names: Vec<&str> = Group::ALL.into_iter().map(group_name).collect();
            format!("unknown group `{text}`; valid groups: {}", names.join(", "))
        })
}

/// `today`, `3 days ago`, `4 months ago`, `2 years ago`; empty when unknown.
pub(crate) fn age_text(newest_ms: Option<u64>, now_ms: u64) -> String {
    let Some(ms) = newest_ms else {
        return String::new();
    };
    let days = now_ms.saturating_sub(ms) / DAY_MS;
    let unit = |n: u64, one: &str| {
        if n == 1 {
            format!("1 {one} ago")
        } else {
            format!("{n} {one}s ago")
        }
    };
    match days {
        0 => "today".to_owned(),
        1..=59 => unit(days, "day"),
        60..=729 => unit(days / 30, "month"),
        _ => unit(days / 365, "year"),
    }
}

/// The Frees column: only when freeing differs from the size by more than 5 %.
pub(crate) fn frees_text(bytes: u64, frees: u64) -> String {
    if bytes.abs_diff(frees).saturating_mul(20) > bytes {
        human_bytes(frees)
    } else {
        String::new()
    }
}

/// The report's targets in print order: `Group::ALL` order, largest first inside a group.
pub(crate) fn ordered(report: &SpaceReport) -> Vec<&TargetReport> {
    let mut targets: Vec<&TargetReport> = report.targets.iter().collect();
    targets.sort_by_key(|t| {
        let group = Group::ALL
            .iter()
            .position(|g| *g == t.group)
            .unwrap_or(usize::MAX);
        (group, std::cmp::Reverse(t.total.bytes))
    });
    targets
}

fn right(text: &str) -> Cell {
    Cell::new(text).set_alignment(CellAlignment::Right)
}

fn item_rows(target: &TargetReport, now_ms: u64) -> Vec<Vec<Cell>> {
    let mut items: Vec<&Item> = target.items.iter().collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.measure.bytes));
    let mut rows: Vec<Vec<Cell>> = items
        .iter()
        .take(SHOWN)
        .map(|item| {
            let note = match (&item.keep, item.class == target.class) {
                (Some(reason), _) => reason.clone(),
                (None, false) => item.class.label().to_owned(),
                (None, true) => String::new(),
            };
            vec![
                Cell::new(""),
                Cell::new(format!("  {}", super::truncate(&item.label, 60))),
                Cell::new(note),
                Cell::new(""),
                right(&human_bytes(item.measure.bytes)),
                right(&frees_text(item.measure.bytes, item.measure.frees)),
                Cell::new(age_text(item.measure.newest_ms, now_ms)),
            ]
        })
        .collect();
    if items.len() > SHOWN {
        rows.push(vec![
            Cell::new(""),
            Cell::new(format!("  {}", ui::more(items.len() - SHOWN, "", ""))),
        ]);
    }
    rows
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn print_handoff(target: &TargetReport) {
    let Some(handoff) = &target.handoff else {
        return;
    };
    println!("{}: {}", target.name, handoff.how);
    if let Some(app) = handoff.app {
        println!("  in {app}");
    }
    if let Some(command) = handoff.command {
        println!("  run:  {command}");
    }
}

fn print_text(report: &SpaceReport, items: bool, handoffs: bool) {
    let now = now_ms();
    if let Some(disk) = &report.disk {
        println!(
            "{} · {} free of {}",
            disk.name,
            human_bytes(disk.available),
            human_bytes(disk.total)
        );
    }
    let targets = ordered(report);
    if targets.is_empty() {
        println!("Nothing found.");
    } else {
        let mut table = ui::table();
        table.set_header(vec![
            "GROUP",
            "TARGET",
            "CLASS",
            "ITEMS",
            "SIZE",
            "FREES",
            "LAST CHANGE",
        ]);
        let mut last_group = None;
        for t in &targets {
            let group = if last_group == Some(t.group) {
                String::new()
            } else {
                t.group.label().to_owned()
            };
            last_group = Some(t.group);
            let elsewhere = t.class == Class::Elsewhere;
            table.add_row(vec![
                Cell::new(group),
                Cell::new(t.name),
                Cell::new(t.class.label()),
                right(&t.items.len().to_string()),
                right(&human_bytes(t.total.bytes)),
                right(&if elsewhere {
                    String::new()
                } else {
                    frees_text(t.total.bytes, t.total.frees)
                }),
                Cell::new(age_text(t.total.newest_ms, now)),
            ]);
            if items {
                for row in item_rows(t, now) {
                    table.add_row(row);
                }
            }
        }
        println!("{table}");
    }
    println!(
        "{} {} · {} {} · {} {} · measured in {:.1} s",
        Class::Safe.label(),
        human_bytes(report.bytes_of(Class::Safe)),
        Class::Review.label(),
        human_bytes(report.bytes_of(Class::Review)),
        Class::Elsewhere.label(),
        human_bytes(report.bytes_of(Class::Elsewhere)),
        f64::from(u32::try_from(report.took_ms / 100).unwrap_or(u32::MAX)) / 10.0
    );
    if items || handoffs {
        for t in targets.iter().filter(|t| t.class == Class::Elsewhere) {
            println!();
            print_handoff(t);
        }
    }
    println!();
    println!(
        "Nothing was moved. `yardmaster reclaim --clean` plans moving the safe items to the Trash."
    );
}

/// Ids the scan should cover: `--target` (checked against the catalog) and/or `--group`.
fn selection(
    catalog: &[Target],
    group: Option<Group>,
    target: Option<&str>,
) -> anyhow::Result<Option<Vec<String>>> {
    if let Some(id) = target {
        let Some(found) = catalog.iter().find(|t| t.id == id) else {
            let ids: Vec<&str> = catalog.iter().map(|t| t.id).collect();
            bail!("unknown target `{id}`; valid targets: {}", ids.join(", "));
        };
        if group.is_some_and(|g| g != found.group) {
            bail!(
                "target `{id}` is in group {}, not the one given by --group",
                group_name(found.group)
            );
        }
        return Ok(Some(vec![id.to_owned()]));
    }
    Ok(group.map(|g| {
        catalog
            .iter()
            .filter(|t| t.group == g)
            .map(|t| t.id.to_owned())
            .collect()
    }))
}

/// This machine, with the project folders and Downloads choice from the settings the
/// app keeps (the same targets the app lists).
fn cli_env() -> anyhow::Result<Env> {
    let config = yardmaster_core::Config::load().unwrap_or_default();
    yardmaster_agents::reclaim::reclaim_env(&config.app).context("cannot find the home folder")
}

pub(crate) fn reclaim(
    json: bool,
    group: Option<Group>,
    target: Option<&str>,
    items: bool,
    threads: usize,
) -> anyhow::Result<()> {
    let env = cli_env()?;
    let targets = catalog(&env);
    let only = selection(&targets, group, target)?;
    let report = scan(&targets, &env, &ScanOptions { only, threads });
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_text(&report, items, target.is_some());
    }
    Ok(())
}

/// `reclaim --clean`: the dry run over the safe items of the selection (or, with
/// `--target`, every item of that target that may move, or the `--item`s named), then
/// with `yes` the move to the Trash.
pub(crate) fn clean(
    json: bool,
    group: Option<Group>,
    target: Option<&str>,
    items: &[String],
    yes: bool,
) -> anyhow::Result<()> {
    let env = cli_env()?;
    let targets = catalog(&env);
    let only = selection(&targets, group, target)?;
    let picked = match target {
        Some(id) if !items.is_empty() => Selection::Items {
            items: picks(&targets, &env, id, items)?,
        },
        Some(id) => Selection::Target { id: id.to_owned() },
        None if !items.is_empty() => bail!("--item names items of one target; add --target"),
        None => Selection::Safe { targets: only },
    };
    let plan = plan_clean(&targets, &env, &picked);
    if !yes {
        if json {
            println!("{}", serde_json::to_string_pretty(&plan)?);
        } else {
            print_clean_plan(&plan);
        }
        return Ok(());
    }
    let trash = Trash::default_location().context("no home or data folder for the Trash")?;
    let report = clean_safely(&plan, &trash);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "plan": plan, "report": report }))?
        );
    } else {
        print_clean_report(&report, &plan);
    }
    if !report.failed.is_empty() {
        std::process::exit(1);
    }
    Ok(())
}

/// The items `names` mean in target `id`: each matches an item's name or its main path.
fn picks(targets: &[Target], env: &Env, id: &str, names: &[String]) -> anyhow::Result<Vec<Pick>> {
    let report = scan(
        targets,
        env,
        &ScanOptions {
            only: Some(vec![id.to_owned()]),
            threads: 0,
        },
    );
    let items: Vec<&Item> = report.targets.iter().flat_map(|t| &t.items).collect();
    pick_from_items(id, &items, names)
}

fn pick_from_items(id: &str, items: &[&Item], names: &[String]) -> anyhow::Result<Vec<Pick>> {
    let mut out = Vec::new();
    for name in names {
        let found: Vec<&&Item> = items
            .iter()
            .filter(|i| i.label == *name || i.paths.first().is_some_and(|p| p == Path::new(name)))
            .collect();
        match found.as_slice() {
            [one] => {
                let path =
                    one.paths.first().cloned().ok_or_else(|| {
                        anyhow::anyhow!("item `{name}` in {id} has no path to move")
                    })?;
                out.push(Pick {
                    target: id.to_owned(),
                    path,
                });
            }
            [] => bail!(
                "no item `{name}` in {id}; `yardmaster reclaim --target {id} --items` lists them"
            ),
            _ => bail!("several items of {id} are named `{name}`; give its path instead"),
        }
    }
    Ok(out)
}

fn print_clean_plan(plan: &CleanPlan) {
    if plan.is_empty() && plan.refused().is_empty() {
        println!("Nothing to move.");
        return;
    }
    if !plan.is_empty() {
        println!(
            "Would move {} ({}) to the Trash:",
            plural(plan.items().len(), "item", "items"),
            human_bytes(plan.bytes())
        );
        let mut items: Vec<_> = plan.items().iter().collect();
        items.sort_by_key(|i| std::cmp::Reverse(i.measure.bytes));
        let mut table = ui::table();
        table.set_header(vec!["TARGET", "ITEM", "CLASS", "SIZE"]);
        for i in items.iter().take(SHOWN) {
            table.add_row(vec![
                Cell::new(&i.target_name),
                Cell::new(super::truncate(&i.label, 60)),
                Cell::new(i.class.label()),
                right(&human_bytes(i.measure.bytes)),
            ]);
        }
        println!("{table}");
        if items.len() > SHOWN {
            println!("{}", ui::more(items.len() - SHOWN, "", ""));
        }
    }
    print_clean_refused(plan.refused());
    if !plan.is_empty() {
        println!(
            "Re-run with --yes to move them. Nothing is deleted: `yardmaster trash restore <batch>` puts them back."
        );
    }
}

fn print_clean_refused(refused: &[CleanRefused]) {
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

fn print_clean_report(report: &CleanReport, plan: &CleanPlan) {
    match &report.batch {
        Some(batch) => {
            println!(
                "Moved {} ({}) to the Trash, batch {batch}.",
                plural(report.moved.len(), "item", "items"),
                human_bytes(report.bytes)
            );
            println!(
                "Undo: yardmaster trash restore {batch}   The space is freed when the Trash is emptied."
            );
        }
        None if plan.is_empty() => println!("Nothing to move."),
        None => println!("Nothing was moved."),
    }
    print_clean_refused(&report.refused);
    for f in &report.failed {
        eprintln!("failed: {} {}: {}", f.target, f.label, f.error);
    }
}

/// `yardmaster trash`.
#[derive(Subcommand)]
pub(crate) enum TrashAction {
    /// List what Yardmaster moved to the Trash, newest first (default)
    List,
    /// Put a batch, or one item of it, back where it came from (never overwrites)
    Restore {
        /// Batch id, as `yardmaster trash` shows it
        batch: String,
        /// Only this item of the batch (its number in the list)
        #[arg(long)]
        item: Option<u32>,
    },
}

pub(crate) fn trash(json: bool, action: Option<TrashAction>) -> anyhow::Result<()> {
    let trash = Trash::default_location().context("no home or data folder for the Trash")?;
    match action.unwrap_or(TrashAction::List) {
        TrashAction::List => {
            let (batches, notes) = trash.batches();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "batches": batches, "notes": notes })
                    )?
                );
                return Ok(());
            }
            if batches.is_empty() {
                println!("Yardmaster has moved nothing to the Trash.");
            }
            let now = now_ms();
            for b in &batches {
                println!(
                    "Batch {} · {} · {} still in the Trash",
                    b.id,
                    age_text(Some(b.at_ms), now),
                    human_bytes(b.bytes_in_trash)
                );
                let mut table = ui::table();
                table.set_header(vec!["#", "WHAT", "ITEM", "SIZE", "NOW"]);
                for i in &b.items {
                    table.add_row(vec![
                        right(&i.item.to_string()),
                        Cell::new(&i.what),
                        Cell::new(super::truncate(&i.label, 60)),
                        right(&human_bytes(i.bytes)),
                        Cell::new(state_text(i.state, now)),
                    ]);
                }
                println!("{table}");
            }
            for note in &notes {
                eprintln!("note: {note}");
            }
            Ok(())
        }
        TrashAction::Restore { batch, item } => {
            let report = trash.restore(&batch, item)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                let bytes: u64 = report.restored.iter().map(|(_, b)| b).sum();
                println!(
                    "Put back {} ({}).",
                    plural(report.restored.len(), "item", "items"),
                    human_bytes(bytes)
                );
                for (label, why) in &report.skipped {
                    println!("Skipped {label}: {why}");
                }
                for (label, why) in &report.failed {
                    eprintln!("Left in the Trash: {label}: {why}");
                }
            }
            if !report.failed.is_empty() {
                std::process::exit(1);
            }
            Ok(())
        }
    }
}

fn state_text(state: ItemState, now_ms: u64) -> String {
    match state {
        ItemState::InTrash => "in the Trash".to_owned(),
        ItemState::Restored { at_ms } => format!("put back {}", age_text(Some(at_ms), now_ms)),
        ItemState::Gone => "emptied".to_owned(),
        ItemState::Unknown => "unknown".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_space::Measure;

    fn target(id: &'static str, group: Group, bytes: u64) -> TargetReport {
        TargetReport {
            id,
            group,
            name: id,
            about: "",
            after: "",
            class: Class::Safe,
            handoff: None,
            roots: vec![],
            items: vec![],
            total: Measure {
                bytes,
                ..Measure::default()
            },
        }
    }

    #[test]
    fn ages_read_plainly() {
        let now = 1_000 * DAY_MS;
        assert_eq!(age_text(None, now), "");
        assert_eq!(age_text(Some(now - 1000), now), "today");
        assert_eq!(age_text(Some(now - DAY_MS), now), "1 day ago");
        assert_eq!(age_text(Some(now - 3 * DAY_MS), now), "3 days ago");
        assert_eq!(age_text(Some(now - 90 * DAY_MS), now), "3 months ago");
        assert_eq!(age_text(Some(now - 800 * DAY_MS), now), "2 years ago");
        assert_eq!(age_text(Some(now + DAY_MS), now), "today");
    }

    #[test]
    fn frees_shows_only_beyond_five_percent() {
        assert_eq!(frees_text(1000, 1000), "");
        assert_eq!(frees_text(1000, 960), "");
        assert_eq!(frees_text(1000, 940), human_bytes(940));
        assert_eq!(frees_text(0, 0), "");
    }

    #[test]
    fn groups_parse_and_errors_list_names() {
        for g in Group::ALL {
            assert_eq!(parse_group(group_name(g)), Ok(g));
        }
        assert_eq!(parse_group("Local-AI"), Ok(Group::LocalAi));
        let err = parse_group("nope").unwrap_err();
        assert!(err.contains("agent_data") && err.contains("app_caches"));
    }

    #[test]
    fn rows_follow_group_order_then_size() {
        let report = SpaceReport {
            measured_at_ms: 0,
            took_ms: 0,
            disk: None,
            targets: vec![
                target("a", Group::AppCaches, 9),
                target("b", Group::Xcode, 1),
                target("c", Group::Xcode, 5),
                target("d", Group::AgentData, 2),
            ],
        };
        let ids: Vec<&str> = ordered(&report).iter().map(|t| t.id).collect();
        assert_eq!(ids, ["d", "c", "b", "a"]);
    }

    #[test]
    fn pick_from_items_errors_cleanly_when_an_item_has_no_paths() {
        let empty = Item {
            paths: Vec::new(),
            label: "ghost".into(),
            class: Class::Safe,
            keep: None,
            note: None,
            measure: Measure::default(),
        };
        let err = pick_from_items("npm-cache", &[&empty], &["ghost".into()]).unwrap_err();
        assert!(err.to_string().contains("has no path"), "{err}");
    }
}
