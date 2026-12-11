//! The page's state, measured: the privacy list, Yardmaster's record, and what
//! Spotlight holds from every listed folder. Read-only; changes go through
//! [`super::apply`].

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use yardmaster_core::SpotlightSettings;

use super::candidates::{candidates, project_outputs};
use super::exclusions;
use super::record;
use super::{
    norm, probe, Api, Candidate, Change, Group, Potential, Row, Runner, SpotlightReport, Status,
};
use crate::{Env, Os};

fn text(path: &Path) -> String {
    norm(&path.to_string_lossy()).to_owned()
}

/// Whether the settings choose `path` to be kept out (the main switch aside).
fn is_chosen(settings: &SpotlightSettings, path: &Path) -> bool {
    let p = text(path);
    settings.chosen.iter().any(|c| norm(c) == p)
}

/// The one rule for `chosen` and `pending`, shared by [`report`] and [`restate`]. These
/// rules must match what [`super::apply`] checks: an exclusion needs the feature on and
/// the folder chosen, an undo needs one of Yardmaster's entries that is no longer
/// wanted.
fn chosen_and_pending(
    settings: &SpotlightSettings,
    path: &Path,
    status: Status,
    api_ready: bool,
) -> (bool, Option<Change>) {
    let chosen = is_chosen(settings, path);
    if !api_ready {
        return (chosen, None);
    }
    let desired = settings.enabled && chosen;
    let held = matches!(
        status,
        Status::ExcludedByYardmaster | Status::ExcludedByUser
    );
    let pending = if desired && !held {
        Some(Change::Exclude)
    } else if !desired && status == Status::ExcludedByYardmaster {
        Some(Change::Include)
    } else {
        None
    };
    (chosen, pending)
}

fn status_of(
    path: &Path,
    count: Option<u64>,
    list: Option<&[String]>,
    recorded: &record::Applied,
) -> Status {
    if let Some(list) = list {
        if recorded.has(path) && exclusions::contains(list, path) {
            return Status::ExcludedByYardmaster;
        }
        if exclusions::covering(list, path).is_some() {
            return Status::ExcludedByUser;
        }
    }
    match count {
        Some(0) => Status::NotIndexed,
        Some(_) => Status::Indexed,
        None => Status::Unknown,
    }
}

/// Each candidate's indexed count, in order. A folder on the privacy list (itself or a
/// folder above it) is not counted and reads 0: its status does not depend on the count,
/// Spotlight holds nothing from it once it has purged, and `mdfind` stalls while that
/// purge runs, which made refreshes slow.
fn counts_off_list(
    runner: &dyn Runner,
    cands: &[Candidate],
    list: Option<&[String]>,
) -> Vec<Option<u64>> {
    let covered: Vec<bool> = cands
        .iter()
        .map(|c| list.is_some_and(|l| exclusions::covering(l, &c.path).is_some()))
        .collect();
    let paths: Vec<PathBuf> = cands
        .iter()
        .zip(&covered)
        .filter(|(_, on_list)| !**on_list)
        .map(|(c, _)| c.path.clone())
        .collect();
    let mut measured = probe::counts(runner, &paths).into_iter();
    covered
        .iter()
        .map(|on_list| {
            if *on_list {
                Some(0)
            } else {
                measured.next().flatten()
            }
        })
        .collect()
}

/// Measures the page: the API's state, the privacy list, the record, every candidate's
/// indexed count and status, pending changes, the user's own entries, and the
/// potential. `changes_24h` gives a folder's measured changes, when known.
#[must_use]
pub fn report(
    runner: &dyn Runner,
    env: &Env,
    data_dir: &Path,
    settings: &SpotlightSettings,
    project_outputs: &[PathBuf],
    changes_24h: &dyn Fn(&Path) -> Option<u64>,
) -> SpotlightReport {
    let mut out = SpotlightReport {
        api: Api::Unsupported,
        enabled: settings.enabled,
        rows: Vec::new(),
        others: Vec::new(),
        lost: Vec::new(),
        potential: Potential::default(),
        checked_at_ms: super::now_ms(),
    };
    if env.os != Os::Mac {
        return out;
    }

    let mut list: Option<Vec<String>> = None;
    out.api = match exclusions::symbols(runner).and_then(|()| exclusions::list(runner)) {
        Ok(l) => {
            list = Some(l);
            Api::Ready
        }
        Err(e) => Api::Unavailable(e.to_string()),
    };
    let ready = list.is_some();

    let recorded = record::load(&record::file(data_dir)).unwrap_or_default();
    let mut cands: Vec<Candidate> = candidates(env, settings, project_outputs);
    let mut known: HashSet<String> = cands.iter().map(|c| text(&c.path)).collect();
    for e in &recorded.entries {
        if known.insert(text(&e.path)) {
            cands.push(Candidate {
                path: PathBuf::from(text(&e.path)),
                group: Group::Custom,
                label: e
                    .path
                    .file_name()
                    .map_or_else(|| text(&e.path), |n| n.to_string_lossy().into_owned()),
                writer: None,
            });
        }
    }

    let counts = counts_off_list(runner, &cands, list.as_deref());
    let mut rows: Vec<Row> = cands
        .into_iter()
        .zip(counts)
        .map(|(candidate, indexed)| {
            let status = status_of(&candidate.path, indexed, list.as_deref(), &recorded);
            let (chosen, pending) = chosen_and_pending(settings, &candidate.path, status, ready);
            let changes = changes_24h(&candidate.path);
            Row {
                candidate,
                status,
                indexed,
                chosen,
                pending,
                changes_24h: changes,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        a.candidate
            .group
            .cmp(&b.candidate.group)
            .then_with(|| b.indexed.cmp(&a.indexed))
            .then_with(|| a.candidate.path.cmp(&b.candidate.path))
    });

    if let Some(list) = &list {
        out.others = list
            .iter()
            .filter(|e| {
                let p = norm(e);
                !known.contains(p) && !recorded.entries.iter().any(|r| text(&r.path) == p)
            })
            .map(|e| PathBuf::from(norm(e)))
            .collect();
        out.lost = recorded
            .entries
            .iter()
            .filter(|e| !exclusions::contains(list, &e.path))
            .map(|e| e.path.clone())
            .collect();
    }

    // A folder inside another indexed row is already in that row's count.
    let indexed: Vec<&Path> = rows
        .iter()
        .filter(|r| r.status == Status::Indexed)
        .map(|r| r.candidate.path.as_path())
        .collect();
    for r in rows.iter().filter(|r| {
        r.status == Status::Indexed
            && !indexed
                .iter()
                .any(|p| *p != r.candidate.path && r.candidate.path.starts_with(p))
    }) {
        out.potential.folders += 1;
        out.potential.indexed += r.indexed.unwrap_or(0);
        out.potential.changes_24h += r.changes_24h.unwrap_or(0);
    }
    out.rows = rows;
    out
}

/// Recomputes every row's `chosen` and `pending` (and `enabled`) from `settings`,
/// keeping the measured statuses and counts. Pure; used after a toggle so the page
/// answers without counting again. Rows for folders that left the settings' custom list
/// stay until the next full [`report`].
pub fn restate(report: &mut SpotlightReport, settings: &SpotlightSettings) {
    report.enabled = settings.enabled;
    let ready = report.api == Api::Ready;
    for row in &mut report.rows {
        let (chosen, pending) =
            chosen_and_pending(settings, &row.candidate.path, row.status, ready);
        row.chosen = chosen;
        row.pending = pending;
    }
}

/// Brings `report` up to date with what an apply just did, without measuring: each
/// step that went through takes its new status and the count apply read back, `lost`
/// drops the entries apply forgot, and the choices are restated. The next measurement
/// replaces it; this only keeps the page from showing applied changes as waiting.
pub fn settle(
    report: &mut SpotlightReport,
    done: &super::apply::ApplyReport,
    settings: &SpotlightSettings,
) {
    for step in done.results.iter().filter(|s| s.ok) {
        let Some(row) = report
            .rows
            .iter_mut()
            .find(|r| r.candidate.path == step.path)
        else {
            continue;
        };
        row.indexed = step.indexed_after;
        row.status = match step.change {
            Change::Exclude => Status::ExcludedByYardmaster,
            Change::Include => match step.indexed_after {
                Some(n) if n > 0 => Status::Indexed,
                Some(_) => Status::NotIndexed,
                // Spotlight imports the folder again; the next measurement tells.
                None => Status::Unknown,
            },
        };
    }
    report.lost.retain(|p| !done.forgotten.contains(p));
    restate(report, settings);
}

/// [`report`] with this machine's programs: [`super::SystemRunner`], [`Env::current`],
/// [`super::candidates::project_outputs`], and the stored change counts
/// ([`super::impact::load_churn`]). `None` without a home folder.
#[must_use]
pub fn measure(data_dir: &Path, settings: &SpotlightSettings) -> Option<SpotlightReport> {
    let env = Env::current()?;
    let outputs = project_outputs(&env, data_dir);
    let churn = super::impact::load_churn(data_dir);
    let lookup = |p: &Path| churn.folders.get(&text(p)).copied();
    Some(report(
        &super::SystemRunner,
        &env,
        data_dir,
        settings,
        &outputs,
        &lookup,
    ))
}

/// What adding a folder by hand would mean, for the Add folder sheet.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FolderPreview {
    /// The folder, `~` expanded, trailing slash trimmed.
    pub path: PathBuf,
    /// Why it may not be added, if it may not.
    pub refused: Option<super::Forbidden>,
    /// Items Spotlight holds from it; `None` when refused or the count failed.
    pub indexed: Option<u64>,
    /// A privacy-list entry that already covers it (itself or a folder above it).
    pub covered_by: Option<PathBuf>,
    /// Already a row on the page.
    pub listed: bool,
}

/// Checks a folder the user typed or dropped: expands a leading `~`, runs
/// [`super::forbidden`], counts what Spotlight holds from it, and looks it up on the
/// privacy list.
#[must_use]
pub fn preview_folder(
    runner: &dyn Runner,
    env: &Env,
    input: &str,
    report: &SpotlightReport,
) -> FolderPreview {
    let path = super::choices::expand(input, &env.home);
    let refused = super::forbidden(&path, &env.home);
    let listed = report
        .rows
        .iter()
        .any(|r| text(&r.candidate.path) == text(&path));
    let (indexed, covered_by) = if refused.is_none() {
        // A folder already on the list holds nothing in the index: no `mdfind`, which
        // can be slow while Spotlight is still purging it.
        let covered_by = exclusions::list(runner)
            .ok()
            .and_then(|l| exclusions::covering(&l, &path));
        let indexed = if covered_by.is_some() {
            Some(0)
        } else {
            probe::count(runner, &path)
        };
        (indexed, covered_by)
    } else {
        (None, None)
    };
    FolderPreview {
        path,
        refused,
        indexed,
        covered_by,
        listed,
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::spotlight::run::fake::{ok, Fake};
    use crate::spotlight::Forbidden;
    use std::collections::HashMap;
    use std::fs;
    use std::sync::{Arc, Mutex};

    /// A fake Spotlight: the privacy list in memory behind the script's protocol and
    /// `mdfind` answering from `counts` by exact folder (default 5; covered folders 0).
    fn spotlight(list: Vec<String>, counts: HashMap<String, String>) -> Fake {
        let state = Arc::new(Mutex::new(list));
        Fake::new(move |c| {
            let l = state.lock().unwrap();
            if c.program.ends_with("mdfind") {
                let p = &c.args[2];
                if let Some(v) = counts.get(p) {
                    return ok(v.clone());
                }
                return ok(if exclusions::covering(&l, Path::new(p)).is_some() {
                    "0"
                } else {
                    "5"
                });
            }
            match c.args[3].as_str() {
                "symbols" => ok("OK symbols"),
                "list" => ok(std::iter::once("OK list".to_string())
                    .chain(l.iter().map(|e| format!("PATH\t{e}")))
                    .collect::<Vec<_>>()
                    .join("\n")),
                _ => ok("ERR command"),
            }
        })
    }

    struct World {
        _t: tempfile::TempDir,
        home: PathBuf,
        data: PathBuf,
        env: Env,
    }

    fn world(os: Os, dirs: &[&str]) -> World {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        for d in dirs {
            fs::create_dir_all(home.join(d)).unwrap();
        }
        fs::create_dir_all(&home).unwrap();
        let env = Env::new(&home, os, &[]);
        World {
            data: t.path().join("data"),
            home,
            env,
            _t: t,
        }
    }

    fn record_entries(w: &World, paths: &[PathBuf]) {
        let mut a = record::Applied::default();
        for p in paths {
            a.add(p, format!("{}/", p.display()), 1);
        }
        record::save(&record::file(&w.data), &a).unwrap();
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

    fn none(_: &Path) -> Option<u64> {
        None
    }

    fn row<'a>(r: &'a SpotlightReport, p: &Path) -> &'a Row {
        r.rows.iter().find(|x| x.candidate.path == p).unwrap()
    }

    #[test]
    fn five_statuses_pending_and_others() {
        let w = world(
            Os::Mac,
            &[
                "Library/Application Support/Cursor",
                "Library/Application Support/Code",
                "Library/Application Support/Zed",
                "Library/Application Support/Claude",
                ".claude",
            ],
        );
        let app = w.home.join("Library/Application Support");
        let (cursor, code, zed, claude, dot) = (
            app.join("Cursor"),
            app.join("Code"),
            app.join("Zed"),
            app.join("Claude"),
            w.home.join(".claude"),
        );
        record_entries(&w, std::slice::from_ref(&cursor));
        let list = vec![
            format!("{}/", cursor.display()),
            format!("{}/", code.display()),
            "/Users/other/theirs/".into(),
        ];
        let counts = HashMap::from([
            (zed.to_string_lossy().into_owned(), "garbage".to_string()),
            (dot.to_string_lossy().into_owned(), "0".to_string()),
        ]);
        let fake = spotlight(list, counts);
        let s = settings(true, &[&claude, &code]);
        let r = report(&fake, &w.env, &w.data, &s, &[], &none);
        assert_eq!(r.api, Api::Ready);
        assert_eq!(row(&r, &cursor).status, Status::ExcludedByYardmaster);
        assert_eq!(row(&r, &cursor).pending, Some(Change::Include));
        assert_eq!(row(&r, &code).status, Status::ExcludedByUser);
        assert_eq!(
            row(&r, &code).pending,
            None,
            "the user's entry is left alone"
        );
        assert!(row(&r, &code).chosen);
        assert_eq!(row(&r, &zed).status, Status::Unknown);
        assert_eq!(row(&r, &zed).indexed, None);
        assert_eq!(row(&r, &claude).status, Status::Indexed);
        assert_eq!(row(&r, &claude).pending, Some(Change::Exclude));
        assert_eq!(row(&r, &dot).status, Status::NotIndexed);
        assert_eq!(row(&r, &dot).pending, None);
        assert_eq!(r.others, vec![PathBuf::from("/Users/other/theirs")]);
        assert!(r.lost.is_empty());
        assert_eq!(r.potential.folders, 1);
        assert_eq!(r.potential.indexed, 5);
        // Folders on the list are not counted (mdfind stalls while Spotlight purges).
        assert_eq!(row(&r, &cursor).indexed, Some(0));
        assert_eq!(row(&r, &code).indexed, Some(0));
        let counted: Vec<String> = fake
            .calls()
            .into_iter()
            .filter(|c| c.program.ends_with("mdfind"))
            .map(|c| c.args[2].clone())
            .collect();
        assert!(!counted.contains(&cursor.to_string_lossy().into_owned()));
        assert!(!counted.contains(&code.to_string_lossy().into_owned()));
        assert!(counted.contains(&claude.to_string_lossy().into_owned()));
    }

    #[test]
    fn restate_follows_the_toggles() {
        let w = world(Os::Mac, &["Library/Application Support/Cursor", ".claude"]);
        let cursor = w.home.join("Library/Application Support/Cursor");
        let claude = w.home.join(".claude");
        record_entries(&w, std::slice::from_ref(&cursor));
        let fake = spotlight(vec![format!("{}/", cursor.display())], HashMap::new());
        let mut r = report(
            &fake,
            &w.env,
            &w.data,
            &settings(false, &[&claude]),
            &[],
            &none,
        );
        assert!(!r.enabled);
        assert!(row(&r, &claude).chosen);
        assert_eq!(row(&r, &claude).pending, None, "off: nothing to exclude");
        assert_eq!(
            row(&r, &cursor).pending,
            Some(Change::Include),
            "off: ours goes"
        );

        restate(&mut r, &settings(true, &[&claude, &cursor]));
        assert!(r.enabled);
        assert_eq!(row(&r, &claude).pending, Some(Change::Exclude));
        assert_eq!(row(&r, &cursor).pending, None, "chosen and already ours");
        assert_eq!(row(&r, &cursor).status, Status::ExcludedByYardmaster);

        restate(&mut r, &settings(true, &[&claude]));
        assert!(!row(&r, &cursor).chosen);
        assert_eq!(row(&r, &cursor).pending, Some(Change::Include));
        assert_eq!(row(&r, &claude).indexed, Some(5), "counts are kept");
    }

    #[test]
    fn recorded_non_candidates_get_a_row_and_lost_entries_show() {
        let w = world(Os::Mac, &["odd/place", "odd/gone"]);
        let place = w.home.join("odd/place");
        let gone = w.home.join("odd/gone");
        record_entries(&w, &[place.clone(), gone.clone()]);
        let fake = spotlight(vec![format!("{}/", place.display())], HashMap::new());
        let r = report(&fake, &w.env, &w.data, &settings(true, &[]), &[], &none);
        let p = row(&r, &place);
        assert_eq!(p.candidate.group, Group::Custom);
        assert_eq!(p.candidate.label, "place");
        assert_eq!(p.status, Status::ExcludedByYardmaster);
        assert_eq!(p.pending, Some(Change::Include));
        assert_eq!(row(&r, &gone).status, Status::Indexed);
        assert_eq!(r.lost, vec![gone]);
        assert!(r.others.is_empty());
    }

    #[test]
    fn custom_rows_forbidden_filtered_and_sorted() {
        let w = world(
            Os::Mac,
            &["p/target", "q/target", "Desktop", "x/a", "x/b", ".claude"],
        );
        let h = &w.home;
        let mut s = settings(true, &[]);
        s.extra_paths = vec![
            h.join("x/a").to_string_lossy().into_owned(),
            h.join("x/b").to_string_lossy().into_owned(),
            h.join("Desktop").to_string_lossy().into_owned(),
        ];
        let counts = HashMap::from([
            (
                h.join("p/target").to_string_lossy().into_owned(),
                "10".into(),
            ),
            (
                h.join("q/target").to_string_lossy().into_owned(),
                "30".into(),
            ),
            (h.join("x/a").to_string_lossy().into_owned(), "x".into()),
            (h.join("x/b").to_string_lossy().into_owned(), "1".into()),
        ]);
        let fake = spotlight(vec![], counts);
        let outs = vec![h.join("p/target"), h.join("q/target")];
        let changes = |p: &Path| (p == h.join("q/target")).then_some(40);
        let r = report(&fake, &w.env, &w.data, &s, &outs, &changes);
        let order: Vec<PathBuf> = r.rows.iter().map(|x| x.candidate.path.clone()).collect();
        assert_eq!(
            order,
            vec![
                h.join("q/target"),
                h.join("p/target"),
                h.join(".claude"),
                h.join("x/b"),
                h.join("x/a"),
            ],
            "group, then indexed descending (unknown last)"
        );
        assert!(r.rows.iter().all(|x| x.candidate.path != h.join("Desktop")));
        assert_eq!(row(&r, &h.join("q/target")).changes_24h, Some(40));
        assert_eq!(r.potential.folders, 4);
        assert_eq!(r.potential.indexed, 30 + 10 + 5 + 1);
        assert_eq!(r.potential.changes_24h, 40);
    }

    #[test]
    fn nested_rows_count_once_in_the_potential() {
        let w = world(Os::Mac, &["x/a", "x/a/inner"]);
        let h = &w.home;
        let mut s = settings(false, &[]);
        s.extra_paths = vec![
            h.join("x/a").to_string_lossy().into_owned(),
            h.join("x/a/inner").to_string_lossy().into_owned(),
        ];
        let counts = HashMap::from([
            (h.join("x/a").to_string_lossy().into_owned(), "10".into()),
            (
                h.join("x/a/inner").to_string_lossy().into_owned(),
                "4".into(),
            ),
        ]);
        let fake = spotlight(vec![], counts);
        let r = report(&fake, &w.env, &w.data, &s, &[], &|_: &Path| None);
        assert_eq!(r.rows.len(), 2);
        assert_eq!(r.potential.folders, 1);
        assert_eq!(r.potential.indexed, 10);
    }

    #[test]
    fn settle_marks_applied_steps_without_measuring() {
        use crate::spotlight::apply::{ApplyReport, StepResult};
        let w = world(Os::Mac, &["x/a", "x/b"]);
        let h = &w.home;
        let ya = h.join("x/a");
        let yb = h.join("x/b");
        let mut s = settings(true, &[]);
        s.extra_paths = vec![
            ya.to_string_lossy().into_owned(),
            yb.to_string_lossy().into_owned(),
        ];
        s.chosen = s.extra_paths.clone();
        let counts = HashMap::from([
            (ya.to_string_lossy().into_owned(), "10".into()),
            (yb.to_string_lossy().into_owned(), "4".into()),
        ]);
        let fake = spotlight(vec![], counts);
        let mut r = report(&fake, &w.env, &w.data, &s, &[], &|_: &Path| None);
        assert_eq!(row(&r, &ya).pending, Some(Change::Exclude));
        r.lost = vec![h.join("gone")];
        let done = ApplyReport {
            results: vec![
                StepResult {
                    path: ya.clone(),
                    change: Change::Exclude,
                    ok: true,
                    indexed_after: Some(0),
                    error: None,
                },
                StepResult {
                    path: yb.clone(),
                    change: Change::Exclude,
                    ok: false,
                    indexed_after: None,
                    error: None,
                },
            ],
            forgotten: vec![h.join("gone")],
        };
        settle(&mut r, &done, &s);
        assert_eq!(row(&r, &ya).status, Status::ExcludedByYardmaster);
        assert_eq!(row(&r, &ya).indexed, Some(0));
        assert_eq!(row(&r, &ya).pending, None);
        assert_eq!(row(&r, &yb).status, Status::Indexed, "a failed step stays");
        assert_eq!(row(&r, &yb).pending, Some(Change::Exclude));
        assert!(r.lost.is_empty());
    }

    #[test]
    fn unavailable_still_lists_counts() {
        let w = world(Os::Mac, &[".claude", "Library/Application Support/Cursor"]);
        let record_path = w.home.join(".claude");
        record_entries(&w, std::slice::from_ref(&record_path));
        let fake = Fake::new(|c| {
            if c.program.ends_with("mdfind") {
                return ok("3");
            }
            ok("ERR symbols list=false set=false")
        });
        let s = settings(true, &[&record_path]);
        let r = report(&fake, &w.env, &w.data, &s, &[], &none);
        match &r.api {
            Api::Unavailable(d) => assert!(!d.is_empty()),
            other => panic!("{other:?}"),
        }
        assert_eq!(r.rows.len(), 2);
        assert!(r.rows.iter().all(|x| x.status == Status::Indexed));
        assert!(r.rows.iter().all(|x| x.pending.is_none()));
        assert!(row(&r, &record_path).chosen);
        assert!(r.others.is_empty() && r.lost.is_empty());

        let fake = Fake::new(|c| {
            if c.program.ends_with("mdfind") {
                return ok("3");
            }
            if c.args[3] == "symbols" {
                ok("OK symbols")
            } else {
                ok("ERR list")
            }
        });
        let r = report(&fake, &w.env, &w.data, &s, &[], &none);
        assert!(matches!(r.api, Api::Unavailable(_)));
        assert_eq!(r.rows.len(), 2);
    }

    #[test]
    fn other_systems_are_unsupported() {
        let w = world(Os::Linux, &[".claude"]);
        let fake = Fake::new(|_| panic!("nothing runs"));
        let r = report(&fake, &w.env, &w.data, &settings(true, &[]), &[], &none);
        assert_eq!(r.api, Api::Unsupported);
        assert!(r.rows.is_empty());
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn preview_refused_covered_and_listed() {
        let w = world(Os::Mac, &["Desktop", "work/app", "work/app/sub", "free"]);
        let h = &w.home;
        let fake = spotlight(
            vec![format!("{}/", h.join("work").display())],
            HashMap::new(),
        );
        let rep = report(&fake, &w.env, &w.data, &settings(true, &[]), &[], &none);

        let p = preview_folder(&fake, &w.env, "~/Desktop", &rep);
        assert_eq!(p.refused, Some(Forbidden::TopFolder));
        assert_eq!((p.indexed, p.covered_by.clone()), (None, None));

        let calls = fake.calls().len();
        let p = preview_folder(
            &fake,
            &w.env,
            &format!("{}/", h.join("work/app/sub").display()),
            &rep,
        );
        assert_eq!(p.refused, None);
        assert_eq!(p.path, h.join("work/app/sub"));
        assert_eq!(p.covered_by, Some(h.join("work")));
        assert_eq!(p.indexed, Some(0));
        assert!(!p.listed);
        assert!(fake.calls().len() > calls);

        let p = preview_folder(&fake, &w.env, &h.join("free").to_string_lossy(), &rep);
        assert_eq!((p.refused, p.covered_by, p.indexed), (None, None, Some(5)));

        let mut rep = rep;
        rep.rows.push(Row {
            candidate: Candidate {
                path: h.join("free"),
                group: Group::Custom,
                label: "free".into(),
                writer: None,
            },
            status: Status::Indexed,
            indexed: Some(5),
            chosen: false,
            pending: None,
            changes_24h: None,
        });
        assert!(preview_folder(&fake, &w.env, "~/free", &rep).listed);
        assert_eq!(
            preview_folder(&fake, &w.env, "~/missing", &rep).refused,
            Some(Forbidden::NotAFolder)
        );
    }
}
