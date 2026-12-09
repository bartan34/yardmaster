//! Cleaning dev data: the one path that moves catalog items to the Trash.
//!
//! Two steps, enforced by the types, the way agent-data prune works.
//! [`plan_clean`] is the dry run: it resolves the selected items from the catalog now
//! (never from a stored report), measures them, and refuses what must stay; the
//! [`CleanPlan`] it returns can be built nowhere else. [`clean_safely`] takes only such
//! a plan, resolves and checks every item again (a fresh process list, a fresh walk for
//! the newest write), and moves the ones that pass through [`crate::trash`], which
//! records them so they can be put back.
//!
//! An item is refused when:
//!
//! - its target is cleaned up elsewhere (its owner tracks it), or the catalog keeps it
//!   (the default Rust toolchain);
//! - the catalog does not list it now, or one of its paths is gone or is a link;
//! - a path lies on another volume than the home folder (the Trash is a rename);
//! - the process list could not be read;
//! - its owner is running, a process works inside it or runs a program from it (for
//!   project build output: a process works anywhere in that project), or anything in
//!   it was written in the last [`RECENT_WRITE_MS`](crate::busy::RECENT_WRITE_MS);
//! - part of it could not be read, so its newest write is not known.
//!
//! "In use" (its owner is running, a process works inside it, a recent write) is the one
//! kind of refusal the user may overrule, item by item, in the app only:
//! [`plan_clean_confirmed`] marks those refusals [`CleanRefused::confirmable`] with
//! every in-use reason it found ([`CleanRefused::in_use`]), and takes back the items the
//! user confirmed after seeing them. A confirmed item skips the in-use checks, here and
//! again just before the move; every other check still runs both times.
//! [`plan_clean`] and [`plan_clean_with_threads`] (the CLI, auto clean) never take a
//! confirmation, so nothing in use moves on its own.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::busy::Busy;
use crate::env::Env;
use crate::model::{Class, Group, ItemSpec, Measure, Target};
use crate::scan::resolve;
use crate::size::measure_all;
use crate::trash::Trash;

/// What to clean.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Selection {
    /// Every safe item that is not kept: Quick clean, and auto clean with `targets`.
    Safe {
        /// Only these target ids; every target when `None`.
        #[serde(default)]
        targets: Option<Vec<String>>,
    },
    /// Every item of one target that may move (safe and review).
    Target {
        /// The target id.
        id: String,
    },
    /// These items, each named by its target and its main (first) path.
    Items {
        /// The items.
        items: Vec<Pick>,
    },
}

/// One item picked by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    /// The target id.
    pub target: String,
    /// The item's main path, as the scan reported it.
    pub path: PathBuf,
}

/// Why an item stays where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CleanRefusal {
    /// Its owner tracks it; the target's handoff says where to clean it up.
    Elsewhere,
    /// The catalog never offers it.
    Kept {
        /// Why (`The default toolchain`).
        why: String,
    },
    /// The catalog does not list it (anymore).
    NotListed,
    /// The catalog now asks for a review first (the plan took it as safe).
    NowReview,
    /// A path is gone.
    Gone,
    /// A path is a symbolic link.
    Link {
        /// The link.
        path: PathBuf,
    },
    /// A folder above a path (below the home folder, or anywhere for a path outside
    /// it) is a symbolic link, so the path may lead somewhere the catalog never named.
    LinkedFolder {
        /// The linked folder.
        path: PathBuf,
    },
    /// A path lies on another volume than the home folder.
    OtherVolume {
        /// The path.
        path: PathBuf,
    },
    /// The program that owns it is running.
    OwnerRunning {
        /// Process id.
        pid: u32,
        /// Process name.
        name: String,
    },
    /// A process works inside it.
    InUse {
        /// Process id.
        pid: u32,
        /// Process name.
        name: String,
    },
    /// Something in it was written in the last ten minutes.
    RecentlyWritten {
        /// The newest modification, Unix ms.
        modified_ms: u64,
    },
    /// Folders inside it could not be read, so a recent write there would be missed.
    Unreadable {
        /// How many.
        folders: u64,
    },
    /// The process list could not be read, so nothing can be called unused.
    ProcessesUnknown,
}

impl CleanRefusal {
    /// Its owner is running, a process works inside it, or it was written recently:
    /// the refusals the user may overrule in the app ([`plan_clean_confirmed`]).
    #[must_use]
    pub fn is_in_use(&self) -> bool {
        matches!(
            self,
            Self::OwnerRunning { .. } | Self::InUse { .. } | Self::RecentlyWritten { .. }
        )
    }

    /// One short phrase for lists.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Elsewhere => "cleaned up by its owner",
            Self::Kept { .. } => "kept",
            Self::NotListed => "not in the catalog",
            Self::NowReview => "needs a review first now",
            Self::Gone => "already gone",
            Self::Link { .. } => "a link",
            Self::LinkedFolder { .. } => "inside a linked folder",
            Self::OtherVolume { .. } => "on another volume",
            Self::OwnerRunning { .. } => "its app is running",
            Self::InUse { .. } => "in use by a running process",
            Self::RecentlyWritten { .. } => "written in the last 10 minutes",
            Self::Unreadable { .. } => "partly unreadable",
            Self::ProcessesUnknown => "running programs could not be checked",
        }
    }
}

/// One item the plan will move, as it was when planned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CleanItem {
    /// The user confirmed it although it was in use; the move skips the in-use checks
    /// for it (and only those).
    pub confirmed: bool,
    /// What made it in use when planned (empty unless `confirmed`).
    pub in_use: Vec<CleanRefusal>,
    /// Target id.
    pub target: String,
    /// Target name.
    pub target_name: String,
    /// The item's name.
    pub label: String,
    /// Its class.
    pub class: Class,
    /// Its paths, main one first.
    pub paths: Vec<PathBuf>,
    /// Its sizes when planned.
    pub measure: Measure,
}

/// An item left in place, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CleanRefused {
    /// Target id.
    pub target: String,
    /// Target name.
    pub target_name: String,
    /// The item's name.
    pub label: String,
    /// Its paths.
    pub paths: Vec<PathBuf>,
    /// Bytes it holds.
    pub bytes: u64,
    /// Why it stays.
    pub reason: CleanRefusal,
    /// The user may still move it by confirming it ([`plan_clean_confirmed`]): only an
    /// item that is in use and passes every other check, in a plan from the app.
    pub confirmable: bool,
    /// Every in-use reason found (the first is `reason`); empty for other refusals.
    pub in_use: Vec<CleanRefusal>,
}

/// The dry run. Built only by [`plan_clean`]; executed only by [`clean_safely`].
#[derive(Debug, Clone, Serialize)]
pub struct CleanPlan {
    items: Vec<CleanItem>,
    refused: Vec<CleanRefused>,
    bytes: u64,
    frees: u64,
    planned_at_ms: u64,
    /// Walker threads for the measuring walks (0: as many as the machine has, up to 8).
    #[serde(skip)]
    threads: usize,
    #[serde(skip)]
    targets: Vec<Target>,
    #[serde(skip)]
    env: Option<Env>,
}

impl CleanPlan {
    /// Items that will move.
    #[must_use]
    pub fn items(&self) -> &[CleanItem] {
        &self.items
    }

    /// Items the selection picked that stay.
    #[must_use]
    pub fn refused(&self) -> &[CleanRefused] {
        &self.refused
    }

    /// Bytes the items hold.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Bytes emptying the Trash would free afterwards (hard links elsewhere excluded).
    #[must_use]
    pub fn frees(&self) -> u64 {
        self.frees
    }

    /// When it was planned, Unix ms.
    #[must_use]
    pub fn planned_at_ms(&self) -> u64 {
        self.planned_at_ms
    }

    /// Nothing to move.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// One item moved to the Trash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cleaned {
    /// Target id.
    pub target: String,
    /// The item's name.
    pub label: String,
    /// Its paths as the plan listed them, the main one first (so a cached scan can drop
    /// exactly this item).
    pub paths: Vec<PathBuf>,
    /// Bytes moved.
    pub bytes: u64,
}

/// One item that could not move; whatever of it moved came back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CleanFailure {
    /// Target id.
    pub target: String,
    /// The item's name.
    pub label: String,
    /// What went wrong.
    pub error: String,
}

/// What [`clean_safely`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CleanReport {
    /// The Trash batch, when anything moved.
    pub batch: Option<String>,
    /// Items now in the Trash.
    pub moved: Vec<Cleaned>,
    /// Items refused when checked again just before moving.
    pub refused: Vec<CleanRefused>,
    /// Items that could not move.
    pub failed: Vec<CleanFailure>,
    /// Bytes moved.
    pub bytes: u64,
}

/// The dry run: resolve the items `selection` picks from `targets` (the catalog for
/// `env`) as they are now, measure them, and refuse what must stay. Reads the file
/// system and the process list; changes nothing.
#[must_use]
pub fn plan_clean(targets: &[Target], env: &Env, selection: &Selection) -> CleanPlan {
    plan_clean_with_threads(targets, env, selection, 0)
}

/// [`plan_clean`] measuring with at most `threads` walker threads (0: the default), for
/// background runs that should stay light. [`clean_safely`] walks with the same number.
#[must_use]
pub fn plan_clean_with_threads(
    targets: &[Target],
    env: &Env,
    selection: &Selection,
    threads: usize,
) -> CleanPlan {
    let busy = Busy::scan();
    let mut plan = plan_with(targets, env, selection, None, &busy, threads);
    plan.threads = threads;
    plan
}

/// [`plan_clean`] for the app, where the user may overrule "in use": refusals for an
/// owner that is running, a process inside, or a recent write are marked
/// [`CleanRefused::confirmable`], and `confirmed` are the items (target and main path)
/// the user then confirmed. Those skip the in-use checks, here and again in
/// [`clean_safely`]; every other check stays.
#[must_use]
pub fn plan_clean_confirmed(
    targets: &[Target],
    env: &Env,
    selection: &Selection,
    confirmed: &[Pick],
) -> CleanPlan {
    let busy = Busy::scan();
    plan_with(targets, env, selection, Some(confirmed), &busy, 0)
}

/// Moves every item of `plan` to `trash`, after resolving and checking each one again
/// with a fresh process list and a fresh walk. An item moves completely or not at all.
#[must_use]
pub fn clean_safely(plan: &CleanPlan, trash: &Trash) -> CleanReport {
    execute_with(plan, trash, None)
}

#[cfg(all(test, unix))]
fn execute(plan: &CleanPlan, trash: &Trash, busy: &Busy) -> CleanReport {
    execute_with(plan, trash, Some(busy))
}

/// One candidate before checks.
struct Candidate<'a> {
    target: &'a Target,
    spec: ItemSpec,
}

fn plan_with(
    targets: &[Target],
    env: &Env,
    selection: &Selection,
    confirm: Option<&[Pick]>,
    busy: &Busy,
    threads: usize,
) -> CleanPlan {
    let candidates = crate::projects::session(threads, || candidates(targets, env, selection));
    plan_from(candidates, targets, env, confirm, busy, threads)
}

/// The items `selection` picks, resolved from the catalog now, only for the targets
/// it names.
fn candidates<'a>(targets: &'a [Target], env: &Env, selection: &Selection) -> Vec<Candidate<'a>> {
    let mut candidates: Vec<Candidate<'_>> = Vec::new();
    for target in targets {
        let wanted_target = match selection {
            Selection::Safe { targets: only } => {
                target.class == Class::Safe
                    && only
                        .as_ref()
                        .is_none_or(|ids| ids.iter().any(|id| id == target.id))
            }
            Selection::Target { id } => id == target.id,
            Selection::Items { items } => items.iter().any(|p| p.target == target.id),
        };
        if !wanted_target {
            continue;
        }
        let (_, specs) = resolve(target, env);
        for spec in specs {
            let picked = match selection {
                // Quick clean never offers what the catalog keeps, nor an item stricter
                // than its safe target.
                Selection::Safe { .. } => {
                    spec.keep.is_none() && spec.class_in(target) == Class::Safe
                }
                Selection::Target { .. } => true,
                Selection::Items { items } => items
                    .iter()
                    .any(|p| p.target == target.id && spec.paths.first() == Some(&p.path)),
            };
            if picked {
                candidates.push(Candidate { target, spec });
            }
        }
    }
    candidates
}

/// Measures the candidates in one walk and vets each one. `confirm` is `None` when the
/// plan may not overrule "in use" at all, else the items the user confirmed.
fn plan_from(
    candidates: Vec<Candidate<'_>>,
    targets: &[Target],
    env: &Env,
    confirm: Option<&[Pick]>,
    busy: &Busy,
    threads: usize,
) -> CleanPlan {
    let paths: Vec<Vec<PathBuf>> = candidates.iter().map(|c| c.spec.paths.clone()).collect();
    let measures = measure_all(&paths, threads);
    let home = Home::of(&env.home);

    let mut plan = CleanPlan {
        items: Vec::new(),
        refused: Vec::new(),
        bytes: 0,
        frees: 0,
        planned_at_ms: busy.now_ms(),
        threads,
        targets: targets.to_vec(),
        env: Some(env.clone()),
    };
    for (c, measure) in candidates.into_iter().zip(measures) {
        let confirmed = confirm.is_some_and(|picks| {
            picks
                .iter()
                .any(|p| p.target == c.target.id && c.spec.paths.first() == Some(&p.path))
        });
        let refuse = |reason: CleanRefusal, in_use: Vec<CleanRefusal>| CleanRefused {
            confirmable: confirm.is_some() && !in_use.is_empty(),
            target: c.target.id.to_owned(),
            target_name: c.target.name.to_owned(),
            label: c.spec.label.clone(),
            paths: c.spec.paths.clone(),
            bytes: measure.bytes,
            reason,
            in_use,
        };
        if let Err(reason) = vet(c.target, &c.spec, &measure, busy, &home) {
            plan.refused.push(refuse(reason, Vec::new()));
            continue;
        }
        let found = in_use(c.target, &c.spec, &measure, busy);
        if let Some(first) = found.first().filter(|_| !confirmed) {
            plan.refused.push(refuse(first.clone(), found));
            continue;
        }
        plan.bytes += measure.bytes;
        plan.frees += measure.frees;
        plan.items.push(CleanItem {
            confirmed: confirmed && !found.is_empty(),
            in_use: found,
            target: c.target.id.to_owned(),
            target_name: c.target.name.to_owned(),
            class: c.spec.class_in(c.target),
            label: c.spec.label,
            paths: c.spec.paths,
            measure,
        });
    }
    plan
}

fn re_resolve_ready<'a>(
    plan: &'a CleanPlan,
    env: &Env,
    refused: &mut Vec<CleanRefused>,
) -> Vec<(&'a CleanItem, &'a Target, ItemSpec)> {
    // Resolve again: each item must still be one the catalog lists, with the same paths.
    // Each target of the plan is resolved once, now (a project target walks its whole
    // root), never the targets the plan does not touch.
    let mut resolved: HashMap<&str, Vec<ItemSpec>> = HashMap::new();
    crate::projects::session(plan.threads, || {
        for item in &plan.items {
            if resolved.contains_key(item.target.as_str()) {
                continue;
            }
            if let Some(target) = plan.targets.iter().find(|t| t.id == item.target) {
                resolved.insert(target.id, resolve(target, env).1);
            }
        }
    });
    let mut ready: Vec<(&CleanItem, &Target, ItemSpec)> = Vec::new();
    for item in &plan.items {
        let refuse = |reason: CleanRefusal| CleanRefused {
            target: item.target.clone(),
            target_name: item.target_name.clone(),
            label: item.label.clone(),
            paths: item.paths.clone(),
            bytes: item.measure.bytes,
            reason,
            confirmable: false,
            in_use: Vec::new(),
        };
        let Some(target) = plan.targets.iter().find(|t| t.id == item.target) else {
            refused.push(refuse(CleanRefusal::NotListed));
            continue;
        };
        let listed = resolved
            .get(target.id)
            .and_then(|specs| specs.iter().find(|s| s.paths == item.paths));
        match listed {
            // An item planned as safe (Quick clean, auto clean) that now needs a review
            // stays.
            Some(spec) if spec.class_in(target) > item.class => {
                refused.push(refuse(CleanRefusal::NowReview));
            }
            Some(spec) => ready.push((item, target, spec.clone())),
            None => refused.push(refuse(CleanRefusal::NotListed)),
        }
    }
    ready
}

fn execute_with(plan: &CleanPlan, trash: &Trash, fixed_busy: Option<&Busy>) -> CleanReport {
    let mut report = CleanReport::default();
    let Some(env) = plan.env.as_ref() else {
        return report;
    };
    let home = Home::of(&env.home);
    let ready = re_resolve_ready(plan, env, &mut report.refused);

    // A fresh walk per path: the newest write for the re-check, the size for the
    // journal.
    let per_path: Vec<Vec<PathBuf>> = ready
        .iter()
        .flat_map(|(_, _, spec)| spec.paths.iter().map(|p| vec![p.clone()]))
        .collect();
    let mut sizes = measure_all(&per_path, plan.threads).into_iter();

    // Scan running processes *after* re-measurement so a process started during a slow
    // walk is still seen before any item moves.
    let scanned;
    let busy = if let Some(b) = fixed_busy {
        b
    } else {
        scanned = Busy::scan();
        &scanned
    };

    let mut batch = trash.batch();
    for (item, target, spec) in ready {
        let path_measures: Vec<Measure> = spec
            .paths
            .iter()
            .map(|_| sizes.next().unwrap_or_default())
            .collect();
        let mut measure = Measure::default();
        for m in &path_measures {
            measure.add(m);
        }
        if let Some(reason) = recheck(item, target, &spec, &measure, busy, &home) {
            report.refused.push(CleanRefused {
                target: item.target.clone(),
                target_name: item.target_name.clone(),
                label: item.label.clone(),
                paths: item.paths.clone(),
                bytes: measure.bytes,
                reason,
                confirmable: false,
                in_use: Vec::new(),
            });
            continue;
        }
        let paths: Vec<(PathBuf, u64)> = spec
            .paths
            .iter()
            .cloned()
            .zip(path_measures.iter().map(|m| m.bytes))
            .collect();
        match batch.move_item(target.id, &spec.label, &paths) {
            Ok(()) => {
                report.bytes += measure.bytes;
                report.moved.push(Cleaned {
                    target: target.id.to_owned(),
                    label: spec.label,
                    paths: spec.paths,
                    bytes: measure.bytes,
                });
            }
            Err(error) => report.failed.push(CleanFailure {
                target: target.id.to_owned(),
                label: spec.label,
                error,
            }),
        }
    }
    if !batch.is_empty() {
        report.batch = Some(batch.id().to_owned());
    }
    report
}

/// The move's last check of one item: why it must stay now, if anything. A confirmed
/// item skips only the in-use checks; nothing else is overruled.
fn recheck(
    item: &CleanItem,
    target: &Target,
    spec: &ItemSpec,
    measure: &Measure,
    busy: &Busy,
    home: &Home,
) -> Option<CleanRefusal> {
    if let Err(reason) = vet(target, spec, measure, busy, home) {
        return Some(reason);
    }
    if item.confirmed {
        return None;
    }
    in_use(target, spec, measure, busy).into_iter().next()
}

/// The checks shared by the dry run and the move that nobody may overrule. Whether the
/// item is in use is [`in_use`].
fn vet(
    target: &Target,
    spec: &ItemSpec,
    measure: &Measure,
    busy: &Busy,
    home: &Home,
) -> Result<(), CleanRefusal> {
    if spec.class_in(target) == Class::Elsewhere {
        return Err(CleanRefusal::Elsewhere);
    }
    if let Some(why) = &spec.keep {
        return Err(CleanRefusal::Kept { why: why.clone() });
    }
    for path in &spec.paths {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return Err(CleanRefusal::Gone);
        };
        if meta.file_type().is_symlink() {
            return Err(CleanRefusal::Link { path: path.clone() });
        }
        if let Some(folder) = linked_ancestor(path, &home.path) {
            return Err(CleanRefusal::LinkedFolder { path: folder });
        }
        if home.dev.is_some() && device(path) != home.dev {
            return Err(CleanRefusal::OtherVolume { path: path.clone() });
        }
    }
    if !busy.known() {
        return Err(CleanRefusal::ProcessesUnknown);
    }
    if measure.unreadable > 0 {
        return Err(CleanRefusal::Unreadable {
            folders: measure.unreadable,
        });
    }
    Ok(())
}

/// Why the item is in use right now, every reason in a fixed order (owner, a process
/// inside, a recent write); empty when it is not. Shared by the dry run and the move.
fn in_use(target: &Target, spec: &ItemSpec, measure: &Measure, busy: &Busy) -> Vec<CleanRefusal> {
    let mut found = Vec::new();
    let item_owner = spec.owner.as_deref().and_then(|o| busy.owner(&[o]));
    if let Some(p) = busy.owner(target.owners).or(item_owner) {
        found.push(CleanRefusal::OwnerRunning {
            pid: p.pid,
            name: p.name.clone(),
        });
    }
    // Build output is in use while anything works in its project (a dev server runs
    // from the project folder, not from node_modules).
    let mut watched = spec.paths.clone();
    if target.group == Group::Projects {
        watched.extend(
            spec.paths
                .iter()
                .filter_map(|p| p.parent().map(PathBuf::from)),
        );
    }
    if let Some(p) = busy.working_inside(&watched) {
        found.push(CleanRefusal::InUse {
            pid: p.pid,
            name: p.name.clone(),
        });
    }
    if busy.recent(measure.newest_ms) {
        found.push(CleanRefusal::RecentlyWritten {
            modified_ms: measure.newest_ms.unwrap_or_default(),
        });
    }
    found
}

/// The home folder and the device it lives on, read once per plan or move.
struct Home {
    path: PathBuf,
    dev: Option<u64>,
}

impl Home {
    fn of(path: &std::path::Path) -> Self {
        Self {
            path: path.to_path_buf(),
            dev: device_following(path),
        }
    }
}

/// The first folder above `path` that is a symbolic link (or cannot be read), walking
/// up to the home folder (not checked: a home reached through a link is the user's
/// setup) or, for a path outside home, to the filesystem root. A link anywhere in
/// between could send the move somewhere the catalog never named.
fn linked_ancestor(path: &std::path::Path, home: &std::path::Path) -> Option<PathBuf> {
    let under_home = path.starts_with(home);
    for folder in path.ancestors().skip(1) {
        if folder.as_os_str().is_empty() || (under_home && folder == home) {
            break;
        }
        if folder.parent().is_none() {
            break; // the filesystem root (or a Windows drive root)
        }
        match std::fs::symlink_metadata(folder) {
            Ok(meta) if !meta.file_type().is_symlink() => {}
            _ => return Some(folder.to_path_buf()),
        }
    }
    None
}

/// The device a path (following symlinks) lives on (Unix); `None` elsewhere or when
/// unreadable. Used for `$HOME`, which may itself be a symlink onto another volume.
fn device_following(path: &std::path::Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok().map(|m| m.dev())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// The device a path lives on (Unix); `None` elsewhere or when unreadable.
fn device(path: &std::path::Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(path).ok().map(|m| m.dev())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::busy::Proc;
    use crate::env::Os;
    use crate::model::{any_child, file_name, Group, Handoff, Unit};
    use crate::trash::ItemState;
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    fn target(id: &'static str, class: Class, unit: Unit, path: PathBuf) -> Target {
        Target {
            id,
            group: Group::PackageCaches,
            name: id,
            about: "",
            after: "",
            class,
            unit,
            paths: vec![path],
            owners: &["Toolapp"],
            handoff: (class == Class::Elsewhere).then_some(Handoff {
                command: None,
                app: None,
                how: "elsewhere",
            }),
        }
    }

    fn children() -> Unit {
        Unit::Children {
            only: any_child,
            label: file_name,
        }
    }

    fn file(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Dates `path` and everything under it an hour back, so nothing reads as recently
    /// written.
    fn age(path: &Path) {
        if path.is_dir() {
            for entry in fs::read_dir(path).unwrap().flatten() {
                age(&entry.path());
            }
        }
        let hour_ago = SystemTime::now() - Duration::from_secs(3600);
        fs::File::open(path)
            .unwrap()
            .set_modified(hour_ago)
            .unwrap();
    }

    fn plan_test(targets: &[Target], env: &Env, selection: &Selection, busy: &Busy) -> CleanPlan {
        plan_with(targets, env, selection, None, busy, 0)
    }

    fn quiet() -> Busy {
        Busy::from_processes(Vec::new(), crate::scan::now_ms())
    }

    struct World {
        _tmp: tempfile::TempDir,
        env: Env,
        trash: Trash,
        targets: Vec<Target>,
    }

    fn world() -> World {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let env = Env::new(&home, Os::Mac, &[]);
        file(&home.join(".npm/_cacache/a"), "aaaa");
        file(&home.join("versions/1.0/bin"), "1");
        file(&home.join("versions/2.0/bin"), "22");
        file(&home.join("sims/A/data"), "sim");
        age(&home);
        let targets = vec![
            target("npm", Class::Safe, Unit::Whole, home.join(".npm/_cacache")),
            target("versions", Class::Review, children(), home.join("versions")),
            target("sims", Class::Elsewhere, children(), home.join("sims")),
        ];
        let trash = Trash::new(&env, tmp.path().join("state"));
        World {
            _tmp: tmp,
            env,
            trash,
            targets,
        }
    }

    #[test]
    fn quick_clean_takes_safe_items_only() {
        let w = world();
        let plan = plan_test(
            &w.targets,
            &w.env,
            &Selection::Safe { targets: None },
            &quiet(),
        );
        let ids: Vec<&str> = plan.items().iter().map(|i| i.target.as_str()).collect();
        assert_eq!(ids, ["npm"]);
        let found = plan.refused();
        assert!(found.is_empty(), "{found:?}");
        assert!(plan.bytes() > 0);

        let report = execute(&plan, &w.trash, &quiet());
        assert_eq!(report.moved.len(), 1);
        assert!(report.batch.is_some());
        assert!(!w.env.home.join(".npm/_cacache").exists());
        assert!(w.env.home.join(".Trash/_cacache/a").is_file());
        // Review and elsewhere stay.
        assert!(w.env.home.join("versions/1.0").is_dir());
        assert!(w.env.home.join("sims/A").is_dir());

        let (batches, _) = w.trash.batches();
        assert_eq!(batches[0].items[0].what, "npm");
        assert_eq!(batches[0].items[0].state, ItemState::InTrash);
    }

    #[test]
    fn picked_items_and_elsewhere_refusal() {
        let w = world();
        let home = &w.env.home;
        let selection = Selection::Items {
            items: vec![
                Pick {
                    target: "versions".into(),
                    path: home.join("versions/1.0"),
                },
                Pick {
                    target: "sims".into(),
                    path: home.join("sims/A"),
                },
                // Not an item of that target: never resolved, never moved.
                Pick {
                    target: "versions".into(),
                    path: home.join(".npm/_cacache"),
                },
            ],
        };
        let plan = plan_test(&w.targets, &w.env, &selection, &quiet());
        assert_eq!(plan.items().len(), 1);
        assert_eq!(plan.items()[0].label, "1.0");
        assert_eq!(plan.refused().len(), 1);
        assert_eq!(plan.refused()[0].reason, CleanRefusal::Elsewhere);

        let report = execute(&plan, &w.trash, &quiet());
        assert_eq!(report.moved.len(), 1);
        assert!(!home.join("versions/1.0").exists());
        assert!(home.join("versions/2.0").is_dir());
        assert!(home.join(".npm/_cacache").is_dir());
    }

    #[test]
    fn running_owner_cwd_and_recent_writes_refuse() {
        let w = world();
        let home = w.env.home.clone();
        let all = Selection::Target {
            id: "versions".into(),
        };

        let owner = Busy::from_processes(
            vec![Proc {
                script: None,
                pid: 9,
                name: "toolapp".into(),
                exe: None,
                cwd: None,
            }],
            crate::scan::now_ms(),
        );
        let plan = plan_test(&w.targets, &w.env, &all, &owner);
        let found = plan.items();
        assert!(found.is_empty(), "{found:?}");
        assert!(matches!(
            plan.refused()[0].reason,
            CleanRefusal::OwnerRunning { pid: 9, .. }
        ));

        let inside = Busy::from_processes(
            vec![Proc {
                script: None,
                pid: 7,
                name: "zsh".into(),
                exe: None,
                cwd: Some(home.join("versions/2.0/bin")),
            }],
            crate::scan::now_ms(),
        );
        let plan = plan_test(&w.targets, &w.env, &all, &inside);
        assert_eq!(plan.items().len(), 1);
        assert!(matches!(
            plan.refused()[0].reason,
            CleanRefusal::InUse { pid: 7, .. }
        ));

        fs::write(home.join("versions/1.0/new"), "x").unwrap();
        let plan = plan_test(&w.targets, &w.env, &all, &quiet());
        assert!(plan
            .refused()
            .iter()
            .any(|r| matches!(r.reason, CleanRefusal::RecentlyWritten { .. })));
    }

    #[test]
    fn an_item_in_use_moves_only_when_confirmed_in_the_app() {
        let w = world();
        let home = w.env.home.clone();
        fs::write(home.join("versions/1.0/new"), "x").unwrap();
        fs::write(home.join(".npm/_cacache/new"), "x").unwrap();
        let version = Pick {
            target: "versions".into(),
            path: home.join("versions/1.0"),
        };
        let npm = Pick {
            target: "npm".into(),
            path: home.join(".npm/_cacache"),
        };
        let by_hand = Selection::Items {
            items: vec![version.clone()],
        };
        let inside = Busy::from_processes(
            vec![Proc {
                script: None,
                pid: 7,
                name: "cargo".into(),
                exe: None,
                cwd: Some(home.join("versions/1.0")),
            }],
            crate::scan::now_ms(),
        );

        // Refused with every in-use reason, and the user may confirm it.
        let plan = plan_with(&w.targets, &w.env, &by_hand, Some(&[]), &inside, 0);
        assert!(plan.items().is_empty());
        let r = &plan.refused()[0];
        assert!(matches!(r.reason, CleanRefusal::InUse { pid: 7, .. }));
        assert!(r.confirmable);
        assert_eq!(r.in_use.len(), 2, "{:?}", r.in_use);
        assert!(matches!(r.in_use[1], CleanRefusal::RecentlyWritten { .. }));

        // A confirmation for another item changes nothing.
        let other = std::slice::from_ref(&npm);
        let plan = plan_with(&w.targets, &w.env, &by_hand, Some(other), &inside, 0);
        assert!(plan.items().is_empty());

        // Confirmed: planned with what it overrules, and moved although still in use.
        let confirmed = std::slice::from_ref(&version);
        let plan = plan_with(&w.targets, &w.env, &by_hand, Some(confirmed), &inside, 0);
        assert_eq!(plan.items().len(), 1);
        assert!(plan.items()[0].confirmed);
        assert_eq!(plan.items()[0].in_use.len(), 2);
        fs::write(home.join("versions/1.0/newer"), "x").unwrap();
        let report = execute(&plan, &w.trash, &inside);
        assert_eq!(report.moved.len(), 1, "{:?}", report.refused);
        assert!(!home.join("versions/1.0").exists());

        // The CLI and auto clean (no confirmation possible) never mark it confirmable.
        let safe = Selection::Safe { targets: None };
        let plan = plan_with(&w.targets, &w.env, &safe, None, &quiet(), 0);
        assert!(plan.items().is_empty());
        assert!(matches!(
            plan.refused()[0].reason,
            CleanRefusal::RecentlyWritten { .. }
        ));
        assert!(!plan.refused()[0].confirmable);
        assert!(home.join(".npm/_cacache/new").is_file());

        // Quick clean in the app may take one, item by item.
        let plan = plan_with(&w.targets, &w.env, &safe, Some(&[]), &quiet(), 0);
        assert!(plan.refused()[0].confirmable);
        let plan = plan_with(&w.targets, &w.env, &safe, Some(&[npm]), &quiet(), 0);
        assert_eq!(plan.items().len(), 1);
        assert!(plan.items()[0].confirmed);
    }

    #[test]
    fn a_running_owner_is_confirmable_too() {
        let w = world();
        let home = w.env.home.clone();
        let version = Pick {
            target: "versions".into(),
            path: home.join("versions/1.0"),
        };
        let by_hand = Selection::Target {
            id: "versions".into(),
        };
        let owner = Busy::from_processes(
            vec![Proc {
                script: None,
                pid: 9,
                name: "Toolapp".into(),
                exe: None,
                cwd: None,
            }],
            crate::scan::now_ms(),
        );
        let plan = plan_with(&w.targets, &w.env, &by_hand, Some(&[]), &owner, 0);
        assert!(plan.items().is_empty());
        assert!(plan.refused().iter().all(|r| r.confirmable));
        assert!(matches!(
            plan.refused()[0].reason,
            CleanRefusal::OwnerRunning { pid: 9, .. }
        ));
        let confirmed = std::slice::from_ref(&version);
        let plan = plan_with(&w.targets, &w.env, &by_hand, Some(confirmed), &owner, 0);
        assert_eq!(plan.items().len(), 1);
        assert_eq!(plan.refused().len(), 1, "2.0 was not confirmed");
    }

    #[test]
    fn a_confirmation_overrules_nothing_but_in_use() {
        let w = world();
        let home = w.env.home.clone();
        fs::write(home.join("versions/1.0/new"), "x").unwrap();
        let picks = [
            Pick {
                target: "versions".into(),
                path: home.join("versions/1.0"),
            },
            Pick {
                target: "versions".into(),
                path: home.join("versions/2.0"),
            },
        ];
        let by_hand = Selection::Target {
            id: "versions".into(),
        };

        // An unread process list is no "in use": nothing to confirm.
        let unknown = Busy::unknown(crate::scan::now_ms());
        let plan = plan_with(&w.targets, &w.env, &by_hand, Some(&picks), &unknown, 0);
        assert!(plan.items().is_empty());
        assert!(plan.refused().iter().all(|r| !r.confirmable));
        assert!(plan
            .refused()
            .iter()
            .all(|r| r.reason == CleanRefusal::ProcessesUnknown));

        // Confirmed and planned, then one turns into a link: the move still refuses it.
        let plan = plan_with(&w.targets, &w.env, &by_hand, Some(&picks), &quiet(), 0);
        assert_eq!(plan.items().len(), 2);
        fs::remove_dir_all(home.join("versions/2.0")).unwrap();
        std::os::unix::fs::symlink(home.join(".npm"), home.join("versions/2.0")).unwrap();
        let report = execute(&plan, &w.trash, &quiet());
        assert_eq!(report.moved.len(), 1, "{:?}", report.refused);
        assert_eq!(report.refused.len(), 1);
        assert!(!report.refused[0].reason.is_in_use());
        assert!(home.join(".npm/_cacache/a").is_file());
    }

    #[test]
    fn execute_checks_again() {
        let w = world();
        let home = w.env.home.clone();
        let plan = plan_test(
            &w.targets,
            &w.env,
            &Selection::Target {
                id: "versions".into(),
            },
            &quiet(),
        );
        assert_eq!(plan.items().len(), 2);
        // After the dry run: one item is written to, the other replaced by a link.
        fs::write(home.join("versions/1.0/fresh"), "x").unwrap();
        fs::remove_dir_all(home.join("versions/2.0")).unwrap();
        std::os::unix::fs::symlink(home.join(".npm"), home.join("versions/2.0")).unwrap();

        let report = execute(&plan, &w.trash, &quiet());
        assert!(report.moved.is_empty(), "{:?}", report.moved);
        assert_eq!(report.refused.len(), 2);
        assert!(home.join("versions/1.0/fresh").is_file());
        assert!(home.join(".npm/_cacache/a").is_file());
        assert!(report.batch.is_none());
        let found = w.trash.batches().0;
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn an_unread_process_list_refuses_everything() {
        let w = world();
        let plan = plan_test(
            &w.targets,
            &w.env,
            &Selection::Safe { targets: None },
            &Busy::unknown(crate::scan::now_ms()),
        );
        let found = plan.items();
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(plan.refused()[0].reason, CleanRefusal::ProcessesUnknown);
        let report = execute(&plan, &w.trash, &Busy::unknown(crate::scan::now_ms()));
        assert!(report.moved.is_empty(), "{:?}", report.moved);
        assert!(w.env.home.join(".npm/_cacache/a").is_file());
    }

    #[test]
    fn build_output_stays_while_anything_works_in_its_project() {
        let mut w = world();
        let home = w.env.home.clone();
        file(&home.join("code/site/node_modules/x/index.js"), "x");
        age(&home.join("code"));
        let mut t = target(
            "project-output-idle",
            Class::Safe,
            children(),
            home.join("code/site"),
        );
        t.group = Group::Projects;
        t.owners = &[];
        w.targets = vec![t];
        let pick = Selection::Items {
            items: vec![Pick {
                target: "project-output-idle".into(),
                path: home.join("code/site/node_modules"),
            }],
        };
        // A dev server runs from the project folder, not from node_modules.
        let server = Busy::from_processes(
            vec![Proc {
                script: None,
                pid: 42,
                name: "node".into(),
                exe: Some(PathBuf::from("/usr/local/bin/node")),
                cwd: Some(home.join("code/site")),
            }],
            crate::scan::now_ms(),
        );
        let plan = plan_test(&w.targets, &w.env, &pick, &server);
        let found = plan.items();
        assert!(found.is_empty(), "{found:?}");
        assert!(matches!(
            plan.refused()[0].reason,
            CleanRefusal::InUse { pid: 42, .. }
        ));
        // A cache target is not held by a process in its parent folder.
        w.targets[0].group = Group::PackageCaches;
        let plan = plan_test(&w.targets, &w.env, &pick, &server);
        assert_eq!(plan.items().len(), 1);
    }

    #[test]
    fn an_item_behind_a_linked_folder_stays() {
        let mut w = world();
        let home = w.env.home.clone();
        let elsewhere = home.parent().unwrap().join("elsewhere");
        file(&elsewhere.join("cache/a"), "aaaa");
        age(&elsewhere);
        std::os::unix::fs::symlink(&elsewhere, home.join("linked")).unwrap();
        w.targets = vec![target(
            "linked",
            Class::Safe,
            Unit::Whole,
            home.join("linked/cache"),
        )];
        let plan = plan_test(
            &w.targets,
            &w.env,
            &Selection::Safe { targets: None },
            &quiet(),
        );
        assert!(plan.items().is_empty(), "{:?}", plan.items());
        assert_eq!(
            plan.refused()[0].reason,
            CleanRefusal::LinkedFolder {
                path: home.join("linked")
            }
        );
        assert!(elsewhere.join("cache/a").is_file());
    }

    #[test]
    fn linked_ancestor_stops_at_home() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        fs::create_dir_all(real.join("a/b")).unwrap();
        let home = tmp.path().join("home");
        std::os::unix::fs::symlink(&real, &home).unwrap();
        // A home reached through a link is the user's setup.
        assert_eq!(linked_ancestor(&home.join("a/b"), &home), None);
        // A link below home is not.
        std::os::unix::fs::symlink(real.join("a"), real.join("l")).unwrap();
        assert_eq!(
            linked_ancestor(&home.join("l/b"), &home),
            Some(home.join("l"))
        );
        // A missing folder counts as unsafe too.
        assert_eq!(
            linked_ancestor(&home.join("gone/b"), &home),
            Some(home.join("gone"))
        );
    }

    #[test]
    fn a_program_running_from_an_item_holds_it() {
        let w = world();
        let home = w.env.home.clone();
        let busy = Busy::from_processes(
            vec![Proc {
                script: None,
                pid: 8,
                name: "tool".into(),
                exe: Some(home.join("versions/1.0/bin")),
                cwd: Some(PathBuf::from("/")),
            }],
            crate::scan::now_ms(),
        );
        let plan = plan_test(
            &w.targets,
            &w.env,
            &Selection::Target {
                id: "versions".into(),
            },
            &busy,
        );
        assert_eq!(plan.items().len(), 1);
        assert_eq!(plan.items()[0].label, "2.0");
    }

    #[test]
    fn a_partly_unreadable_item_stays() {
        use std::os::unix::fs::PermissionsExt;
        let w = world();
        let locked = w.env.home.join(".npm/_cacache/locked");
        fs::create_dir_all(&locked).unwrap();
        file(&locked.join("f"), "x");
        age(&w.env.home.join(".npm"));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_dir(&locked).is_ok(); // root can read anyway
        let plan = plan_test(
            &w.targets,
            &w.env,
            &Selection::Safe { targets: None },
            &quiet(),
        );
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if readable {
            return;
        }
        let found = plan.items();
        assert!(found.is_empty(), "{found:?}");
        assert!(matches!(
            plan.refused()[0].reason,
            CleanRefusal::Unreadable { folders: 1 }
        ));
    }

    #[test]
    fn kept_items_never_move() {
        fn keep_first(root: &Path, _env: &Env) -> Vec<ItemSpec> {
            let mut a = ItemSpec::one(root.join("1.0"), "1.0");
            a.keep = Some("The default".into());
            vec![a, ItemSpec::one(root.join("2.0"), "2.0")]
        }
        let mut w = world();
        w.targets[1].unit = Unit::Custom(keep_first);
        let quick = plan_test(
            &w.targets,
            &w.env,
            &Selection::Target {
                id: "versions".into(),
            },
            &quiet(),
        );
        assert_eq!(quick.items().len(), 1);
        assert_eq!(quick.items()[0].label, "2.0");
        assert!(matches!(
            quick.refused()[0].reason,
            CleanRefusal::Kept { .. }
        ));
    }

    #[test]
    fn an_item_whose_own_app_runs_stays() {
        fn owned(root: &Path, _env: &Env) -> Vec<ItemSpec> {
            ["1.0", "2.0"]
                .iter()
                .map(|v| {
                    let mut spec = ItemSpec::one(root.join(v), *v);
                    spec.owner = Some(format!("App{v}"));
                    spec
                })
                .collect()
        }
        let mut w = world();
        w.targets[1].unit = Unit::Custom(owned);
        w.targets[1].owners = &[];
        let one_runs = Busy::from_processes(
            vec![Proc {
                script: None,
                pid: 4,
                name: "app1.0".into(),
                exe: None,
                cwd: None,
            }],
            crate::scan::now_ms(),
        );
        let all = Selection::Target {
            id: "versions".into(),
        };
        let plan = plan_test(&w.targets, &w.env, &all, &one_runs);
        assert_eq!(plan.items().len(), 1);
        assert_eq!(plan.items()[0].label, "2.0");
        assert!(matches!(
            plan.refused()[0].reason,
            CleanRefusal::OwnerRunning { pid: 4, .. }
        ));
        assert_eq!(
            plan_test(&w.targets, &w.env, &all, &quiet()).items().len(),
            2
        );
    }
}
