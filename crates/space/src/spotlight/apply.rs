//! The only way the privacy list changes: [`plan`] (a dry run from a measured
//! [`SpotlightReport`]; a [`Plan`] cannot be built any other way), then [`apply`],
//! which checks every step again against the settings, the record, the folder, and the
//! live list, changes one entry at a time ([`exclusions::set`] reads the whole list
//! back), records it, and counts the folder again.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use yardmaster_core::SpotlightSettings;

use super::exclusions::{self, ListError};
use super::record::{self, Applied};
use super::{forbidden, norm, now_ms, Change, Runner, SpotlightReport, Status};

/// One change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    /// The folder.
    pub path: PathBuf,
    /// Its row's label.
    pub label: String,
    /// Exclude or include.
    pub change: Change,
    /// Items Spotlight held from it when measured.
    pub indexed_before: Option<u64>,
}

/// A dry run: the changes apply would make, built only by [`plan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Plan {
    /// The changes, exclusions first.
    pub steps: Vec<Step>,
}

/// What happened to one step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepResult {
    /// The folder.
    pub path: PathBuf,
    /// The change asked for.
    pub change: Change,
    /// Whether the list now holds what was asked.
    pub ok: bool,
    /// Items Spotlight holds from it afterwards: 0 for an excluded folder (Spotlight drops
    /// what it held once the folder is on the list; it is not counted again here, since
    /// `mdfind` stalls while Spotlight purges, and the next measurement shows the truth),
    /// unknown for an included one.
    pub indexed_after: Option<u64>,
    /// Why it was refused or failed.
    pub error: Option<StepError>,
}

/// Why a step did not happen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "detail")]
pub enum StepError {
    /// The settings no longer ask for it (turned off, or the folder unchosen).
    NotChosen,
    /// The folder may not be excluded (see [`super::Forbidden`]).
    Forbidden(super::Forbidden),
    /// The folder is already on the list through an entry the user made.
    UserEntry,
    /// Not one of Yardmaster's entries, so it is not removed.
    NotOurs,
    /// The list could not be read or did not change as asked.
    List(ListError),
    /// The change happened but could not be recorded.
    Record(String),
}

/// What apply did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApplyReport {
    /// One result per step, in plan order.
    pub results: Vec<StepResult>,
    /// Recorded entries dropped because they were no longer on the list.
    pub forgotten: Vec<PathBuf>,
}

impl ApplyReport {
    /// Every step succeeded.
    #[must_use]
    pub fn all_ok(&self) -> bool {
        self.results.iter().all(|r| r.ok)
    }
}

/// The changes the report's rows wait for: every row with a pending change, exclusions
/// first, each group in the report's order.
#[must_use]
pub fn plan(report: &SpotlightReport) -> Plan {
    let mut steps: Vec<Step> = report
        .rows
        .iter()
        .filter_map(|r| {
            Some(Step {
                path: r.candidate.path.clone(),
                label: r.candidate.label.clone(),
                change: r.pending?,
                indexed_before: r.indexed,
            })
        })
        .collect();
    steps.sort_by_key(|s| s.change != Change::Exclude);
    Plan { steps }
}

/// A plan that removes every entry Yardmaster recorded, for turning the feature off
/// (the settings must already say off).
#[must_use]
pub fn plan_undo_all(report: &SpotlightReport) -> Plan {
    let steps = report
        .rows
        .iter()
        .filter(|r| r.status == Status::ExcludedByYardmaster)
        .map(|r| Step {
            path: r.candidate.path.clone(),
            label: r.candidate.label.clone(),
            change: Change::Include,
            indexed_before: r.indexed,
        })
        .collect();
    Plan { steps }
}

/// A plan that removes every entry in Yardmaster's record, for turning the feature off
/// without measuring the page first (no `mdfind`). Labels and counts come from `report`
/// (the last measured page) when it has a row for the folder. [`apply`] checks each step
/// against the live list, so an entry already gone from it is only forgotten.
#[must_use]
pub fn plan_undo_recorded(applied: &Applied, report: Option<&SpotlightReport>) -> Plan {
    let steps = applied
        .entries
        .iter()
        .map(|e| {
            let row = report.and_then(|r| r.rows.iter().find(|r| r.candidate.path == e.path));
            Step {
                path: e.path.clone(),
                label: row.map_or_else(
                    || {
                        e.path
                            .file_name()
                            .map_or_else(|| e.path.to_string_lossy(), |n| n.to_string_lossy())
                            .into_owned()
                    },
                    |r| r.candidate.label.clone(),
                ),
                change: Change::Include,
                indexed_before: row.and_then(|r| r.indexed),
            }
        })
        .collect();
    Plan { steps }
}

/// One apply at a time in this process.
static LOCK: Mutex<()> = Mutex::new(());

/// Where and with what apply works.
pub struct Context<'a> {
    /// Runs `osascript` and `mdfind`.
    pub runner: &'a dyn Runner,
    /// The user's home folder.
    pub home: &'a Path,
    /// Yardmaster's data folder (the record lives under it).
    pub data_dir: &'a Path,
    /// The settings as they are now (read again by the caller just before).
    pub settings: &'a SpotlightSettings,
}

fn chosen(settings: &SpotlightSettings, path: &Path) -> bool {
    let p = path.to_string_lossy();
    settings.enabled && settings.chosen.iter().any(|c| norm(c) == norm(&p))
}

/// Carries out `plan`. Every step is checked again first:
/// - exclude: the settings still choose it (feature on), [`forbidden`] passes, it is
///   not already covered by an entry of the user's;
/// - include: it is one of Yardmaster's recorded entries and the settings no longer
///   choose it.
///
/// Each change reads the list back ([`exclusions::set`]) and is recorded at once, so
/// the record matches the list even when a later step fails. When at least one step
/// succeeded, an `Applied` mark goes to the impact log (`impact::mark_applied`).
///
/// # Errors
///
/// When the list cannot be read before the first step, or the record cannot be
/// loaded; nothing has changed then.
pub fn apply(plan: &Plan, cx: &Context<'_>) -> Result<ApplyReport, ListError> {
    let _guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let file = record::file(cx.data_dir);
    let mut applied: Applied =
        record::load(&file).map_err(|e| ListError::Run(format!("record: {e}")))?;
    let mut entries = exclusions::list(cx.runner)?;

    // Entries removed in System Settings: forget them.
    let forgotten: Vec<PathBuf> = applied
        .entries
        .iter()
        .filter(|e| !exclusions::contains(&entries, &e.path))
        .map(|e| e.path.clone())
        .collect();
    if !forgotten.is_empty() {
        for p in &forgotten {
            applied.remove(p);
        }
        record::save(&file, &applied).map_err(|e| ListError::Run(format!("record: {e}")))?;
    }

    let mut results = Vec::with_capacity(plan.steps.len());
    for step in &plan.steps {
        let result = match step.change {
            // Already gone from the list (removed in System Settings) and forgotten
            // above: there is nothing left to put back.
            Change::Include if forgotten.contains(&step.path) => StepResult {
                path: step.path.clone(),
                change: step.change,
                ok: true,
                indexed_after: None,
                error: None,
            },
            Change::Exclude => exclude(step, cx, &mut applied, &mut entries, &file),
            Change::Include => include(step, cx, &mut applied, &mut entries, &file),
        };
        results.push(result);
    }
    if results.iter().any(|r| r.ok) {
        // The impact box leaves Spotlight's settling time after this out; a log that
        // cannot be written only costs that precision, never the apply.
        // Entries already gone from the list were not put back: Spotlight has nothing
        // to read again for them.
        let included = results
            .iter()
            .filter(|r| r.ok && r.change == Change::Include && !forgotten.contains(&r.path))
            .count();
        let _ = super::impact::mark_applied(
            &super::impact::file(cx.data_dir),
            now_ms(),
            !applied.entries.is_empty(),
            u32::try_from(included).unwrap_or(u32::MAX),
        );
    }
    Ok(ApplyReport { results, forgotten })
}

fn fail(step: &Step, error: StepError) -> StepResult {
    StepResult {
        path: step.path.clone(),
        change: step.change,
        ok: false,
        indexed_after: None,
        error: Some(error),
    }
}

fn exclude(
    step: &Step,
    cx: &Context<'_>,
    applied: &mut Applied,
    entries: &mut Vec<String>,
    file: &Path,
) -> StepResult {
    if !chosen(cx.settings, &step.path) {
        return fail(step, StepError::NotChosen);
    }
    if let Some(f) = forbidden(&step.path, cx.home) {
        return fail(step, StepError::Forbidden(f));
    }
    if exclusions::covering(entries, &step.path).is_some() {
        return if applied.has(&step.path) {
            StepResult {
                path: step.path.clone(),
                change: step.change,
                ok: true,
                indexed_after: Some(0),
                error: None,
            }
        } else {
            fail(step, StepError::UserEntry)
        };
    }
    let outcome = match exclusions::set(cx.runner, &step.path, true) {
        Ok(o) => o,
        Err(e) => {
            // The add may have happened although its check failed (the list could not
            // be read back, or other entries moved): when the list now holds the
            // folder, record it, so turning off can still take it out again.
            if let Ok(now) = exclusions::list(cx.runner) {
                let p = step.path.to_string_lossy();
                if let Some(stored) = now.iter().find(|x| norm(x) == norm(&p)).cloned() {
                    applied.add(&step.path, stored, now_ms());
                    *entries = now;
                    if let Err(r) = record::save(file, applied) {
                        return fail(step, StepError::Record(r.to_string()));
                    }
                }
            }
            return fail(step, StepError::List(e));
        }
    };
    *entries = outcome.after;
    applied.add(
        &step.path,
        outcome
            .stored
            .unwrap_or_else(|| step.path.to_string_lossy().into_owned()),
        now_ms(),
    );
    if let Err(e) = record::save(file, applied) {
        return fail(step, StepError::Record(e.to_string()));
    }
    StepResult {
        path: step.path.clone(),
        change: step.change,
        ok: true,
        indexed_after: Some(0),
        error: None,
    }
}

fn include(
    step: &Step,
    cx: &Context<'_>,
    applied: &mut Applied,
    entries: &mut Vec<String>,
    file: &Path,
) -> StepResult {
    if chosen(cx.settings, &step.path) {
        return fail(step, StepError::NotChosen);
    }
    if !applied.has(&step.path) {
        return fail(step, StepError::NotOurs);
    }
    if exclusions::contains(entries, &step.path) {
        match exclusions::set(cx.runner, &step.path, false) {
            Ok(o) => *entries = o.after,
            Err(e) => return fail(step, StepError::List(e)),
        }
    }
    applied.remove(&step.path);
    if let Err(e) = record::save(file, applied) {
        return fail(step, StepError::Record(e.to_string()));
    }
    StepResult {
        path: step.path.clone(),
        change: step.change,
        ok: true,
        indexed_after: None,
        error: None,
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::spotlight::run::fake::{ok, Fake};
    use crate::spotlight::{Api, Candidate, Group, Row};
    use std::sync::{Arc, Mutex as StdMutex};

    /// A fake Spotlight: a privacy list in memory behind the script's protocol, and
    /// `mdfind` answering 0 for listed folders and 7 otherwise.
    fn spotlight(list: Vec<String>) -> (Fake, Arc<StdMutex<Vec<String>>>) {
        let state = Arc::new(StdMutex::new(list));
        let s = state.clone();
        let fake = Fake::new(move |c| {
            let mut l = s.lock().unwrap();
            if c.program.ends_with("mdfind") {
                let p = &c.args[2];
                return ok(if exclusions::contains(&l, Path::new(p)) {
                    "0"
                } else {
                    "7"
                });
            }
            match c.args[3].as_str() {
                "list" => ok(std::iter::once("OK list".to_string())
                    .chain(l.iter().map(|e| format!("PATH\t{e}")))
                    .collect::<Vec<_>>()
                    .join("\n")),
                cmd @ ("add" | "remove") => {
                    let before = l.clone();
                    let p = c.args[4].clone();
                    if cmd == "add" {
                        l.push(format!("{p}/"));
                    } else {
                        l.retain(|e| norm(e) != p);
                    }
                    let mut out = vec!["OK set rc=0".to_string()];
                    out.extend(before.iter().map(|e| format!("BEFORE\t{e}")));
                    out.extend(l.iter().map(|e| format!("AFTER\t{e}")));
                    ok(out.join("\n"))
                }
                _ => ok("ERR command"),
            }
        });
        (fake, state)
    }

    fn row(path: &Path, status: Status, pending: Option<Change>) -> Row {
        Row {
            candidate: Candidate {
                path: path.to_path_buf(),
                group: Group::BuildOutput,
                label: "t".into(),
                writer: None,
            },
            status,
            indexed: Some(7),
            chosen: pending == Some(Change::Exclude),
            pending,
            changes_24h: None,
        }
    }

    fn report(rows: Vec<Row>) -> SpotlightReport {
        SpotlightReport {
            api: Api::Ready,
            enabled: true,
            rows,
            others: Vec::new(),
            lost: Vec::new(),
            potential: crate::spotlight::Potential::default(),
            checked_at_ms: 0,
        }
    }

    fn settings(on: bool, chosen: &[&Path]) -> SpotlightSettings {
        SpotlightSettings {
            enabled: on,
            chosen: chosen
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            ..SpotlightSettings::default()
        }
    }

    #[test]
    fn exclude_then_undo_round_trip() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let target = home.join("p/target");
        std::fs::create_dir_all(&target).unwrap();
        let data = t.path().join("data");
        let (fake, list) = spotlight(vec!["/Users/someone/theirs".into()]);

        let s = settings(true, &[&target]);
        let p = plan(&report(vec![row(
            &target,
            Status::Indexed,
            Some(Change::Exclude),
        )]));
        assert_eq!(p.steps.len(), 1);
        let cx = Context {
            runner: &fake,
            home: &home,
            data_dir: &data,
            settings: &s,
        };
        let r = apply(&p, &cx).unwrap();
        assert!(r.all_ok(), "{r:?}");
        assert_eq!(r.results[0].indexed_after, Some(0));
        assert_eq!(list.lock().unwrap().len(), 2);
        assert!(record::load(&record::file(&data)).unwrap().has(&target));

        // Turned off: the undo plan removes only our entry.
        let off = settings(false, &[&target]);
        let undo = plan_undo_all(&report(vec![row(
            &target,
            Status::ExcludedByYardmaster,
            None,
        )]));
        let cx = Context {
            settings: &off,
            ..cx
        };
        let r = apply(&undo, &cx).unwrap();
        assert!(r.all_ok(), "{r:?}");
        assert_eq!(
            *list.lock().unwrap(),
            vec!["/Users/someone/theirs".to_string()]
        );
        assert!(!record::load(&record::file(&data)).unwrap().has(&target));
    }

    #[test]
    fn undo_from_the_record_covers_every_entry() {
        let mut applied = Applied::default();
        let known = PathBuf::from("/Users/someone/p/target");
        let unknown = PathBuf::from("/Users/someone/gone/build");
        applied.add(&known, "/Users/someone/p/target/".into(), 1);
        applied.add(&unknown, "/Users/someone/gone/build/".into(), 2);
        let mut r = row(&known, Status::ExcludedByYardmaster, None);
        r.indexed = Some(7);
        let label = r.candidate.label.clone();
        let page = report(vec![r]);

        let plan = plan_undo_recorded(&applied, Some(&page));
        assert_eq!(plan.steps.len(), 2);
        assert!(plan.steps.iter().all(|s| s.change == Change::Include));
        assert_eq!(plan.steps[0].label, label);
        assert_eq!(plan.steps[0].indexed_before, Some(7));
        assert_eq!(plan.steps[1].label, "build");
        assert_eq!(plan.steps[1].indexed_before, None);

        assert!(plan_undo_recorded(&Applied::default(), Some(&page))
            .steps
            .is_empty());
    }

    #[test]
    fn steps_are_checked_again() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let target = home.join("p/target");
        let user = home.join("q");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(user.join("build")).unwrap();
        std::fs::create_dir_all(home.join("Desktop")).unwrap();
        let data = t.path().join("data");
        let (fake, list) = spotlight(vec![format!("{}/", user.display())]);
        let desk = home.join("Desktop");
        let inner = user.join("build");
        let s = settings(true, &[&desk, &inner]);
        let cx = Context {
            runner: &fake,
            home: &home,
            data_dir: &data,
            settings: &s,
        };
        let p = plan(&report(vec![
            row(&target, Status::Indexed, Some(Change::Exclude)),
            row(&desk, Status::Indexed, Some(Change::Exclude)),
            row(&inner, Status::Indexed, Some(Change::Exclude)),
            row(&user, Status::ExcludedByUser, Some(Change::Include)),
        ]));
        let r = apply(&p, &cx).unwrap();
        let errs: Vec<_> = r.results.iter().map(|x| x.error.clone()).collect();
        assert_eq!(
            errs,
            vec![
                Some(StepError::NotChosen),
                Some(StepError::Forbidden(crate::spotlight::Forbidden::TopFolder)),
                Some(StepError::UserEntry),
                Some(StepError::NotOurs),
            ]
        );
        assert_eq!(list.lock().unwrap().len(), 1, "the user's entry stays");
    }

    #[test]
    fn unreadable_list_changes_nothing() {
        let t = tempfile::tempdir().unwrap();
        let fake = Fake::new(|_| ok("ERR list"));
        let s = settings(true, &[]);
        let cx = Context {
            runner: &fake,
            home: t.path(),
            data_dir: t.path(),
            settings: &s,
        };
        let p = plan(&report(vec![]));
        assert_eq!(apply(&p, &cx), Err(ListError::Unreadable));
    }

    #[test]
    fn entries_removed_elsewhere_are_forgotten() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        let mut a = Applied::default();
        a.add(Path::new("/Users/a/gone"), "/Users/a/gone/".into(), 1);
        record::save(&record::file(&data), &a).unwrap();
        let (fake, _) = spotlight(vec![]);
        let s = settings(true, &[]);
        let cx = Context {
            runner: &fake,
            home: t.path(),
            data_dir: &data,
            settings: &s,
        };
        let r = apply(&plan(&report(vec![])), &cx).unwrap();
        assert_eq!(r.forgotten, vec![PathBuf::from("/Users/a/gone")]);
        assert!(record::load(&record::file(&data))
            .unwrap()
            .entries
            .is_empty());
    }
    #[test]
    fn undo_of_an_entry_removed_elsewhere_is_done() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        let mut a = Applied::default();
        a.add(Path::new("/Users/a/gone"), "/Users/a/gone/".into(), 1);
        record::save(&record::file(&data), &a).unwrap();
        let (fake, _) = spotlight(vec![]);
        let s = settings(false, &[]);
        let cx = Context {
            runner: &fake,
            home: t.path(),
            data_dir: &data,
            settings: &s,
        };
        let r = apply(&plan_undo_recorded(&a, None), &cx).unwrap();
        assert!(r.all_ok(), "{r:?}");
        assert_eq!(r.forgotten, vec![PathBuf::from("/Users/a/gone")]);
        // Nothing was put back, so the mark does not make Spotlight settle.
        let marks = crate::spotlight::impact::load(&crate::spotlight::impact::file(&data));
        assert!(matches!(
            marks.last(),
            Some(crate::spotlight::impact::Line::Applied {
                kept: false,
                included: Some(0),
                ..
            })
        ));
    }

    #[test]
    fn an_add_whose_check_failed_is_still_recorded() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let target = home.join("p/target");
        std::fs::create_dir_all(&target).unwrap();
        let data = t.path().join("data");
        let state = Arc::new(StdMutex::new(Vec::<String>::new()));
        let s2 = state.clone();
        // The add lands, but the list cannot be read right after it.
        let fake = Fake::new(move |c| {
            let mut l = s2.lock().unwrap();
            match c.args[3].as_str() {
                "list" => ok(std::iter::once("OK list".to_string())
                    .chain(l.iter().map(|e| format!("PATH\t{e}")))
                    .collect::<Vec<_>>()
                    .join("\n")),
                "add" => {
                    l.push(format!("{}/", c.args[4]));
                    ok("ERR list after rc=0")
                }
                _ => ok("ERR command"),
            }
        });
        let s = settings(true, &[&target]);
        let p = plan(&report(vec![row(
            &target,
            Status::Indexed,
            Some(Change::Exclude),
        )]));
        let cx = Context {
            runner: &fake,
            home: &home,
            data_dir: &data,
            settings: &s,
        };
        let r = apply(&p, &cx).unwrap();
        assert!(!r.all_ok());
        assert_eq!(state.lock().unwrap().len(), 1);
        // On the list, so it is ours: turning off will take it out.
        assert!(record::load(&record::file(&data)).unwrap().has(&target));
    }
}
