//! Update a skill in `~/.agents/skills` from the GitHub source it was installed from.
//!
//! A skill can be updated only when its source is known: Yardmaster records it in its
//! own data folder (`skill-sources.json`) when it installs a skill, and the `skills`
//! CLI (`npx skills add`) keeps `~/.agents/.skill-lock.json`, which Yardmaster reads
//! and never writes. Both keep the skill folder's git tree hash, so comparing hashes
//! tells three things apart without reading a byte twice: the folder on disk is what
//! was installed, the source has moved on, or the folder was changed by hand.
//!
//! [`check_skill_updates`] runs only when asked (a click or a command). It fetches
//! each repository once with `git clone --depth 1 --filter=blob:none --no-checkout`,
//! which brings commits and folder listings but no file contents, and compares the
//! folder's tree hash with the recorded one.
//!
//! [`plan_skill_update`] is the dry run: it fetches the new version the way an install
//! does, reads the installed folder, and lists files added, removed, and changed, with
//! a line diff of `SKILL.md`. [`apply_skill_update`] re-reads the installed folder
//! (any change since the dry run refuses), writes the new files into a partial folder,
//! moves the old folder into `<data>/skill-backups/` (a move, never a delete), renames
//! the new one into place, reads every file back, and records the new source state.
//! Nothing from the skill is run.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use super::cli::{find, Invocation};
use super::install::{
    choose, fetch, fetch_as, git_env, parse_skill_source, read_folder, shared, skill_folders,
    slash, verify, write_all, Content, Depth, Scratch, SkillFile, SkillSource, GITHUB,
};
use super::rules::diff_lines;
use super::{DiffLine, Outcome, PlanKind, Planned, WriteReport};
use crate::config::skills::{check_text, name_and_description, valid_name};
use crate::config::ConfigRoots;
use crate::error::{Error, Result};

/// Yardmaster's record of installed skills, inside its data folder.
const RECORD: &str = "skill-sources.json";
/// Old versions of updated skills, inside its data folder.
const BACKUPS: &str = "skill-backups";
/// The `skills` CLI's record, relative to the home folder.
const SKILLS_CLI_LOCK: &str = ".agents/.skill-lock.json";
/// Characters of the new `SKILL.md` kept for the preview.
const MAX_PREVIEW: usize = 64 * 1024;

/// Who recorded a skill's source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginKind {
    /// Yardmaster installed or updated it.
    Yardmaster,
    /// The `skills` CLI (`npx skills add`) installed it.
    SkillsCli,
}

/// Where an installed skill came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillOrigin {
    /// The folder name in `~/.agents/skills`.
    pub name: String,
    /// The source in short form, with the exact folder: `owner/repo/folder@ref`.
    pub source: String,
    /// The commit it was installed from, when recorded.
    pub commit: Option<String>,
    /// The git tree hash of the folder as installed.
    pub tree: String,
    /// Who recorded it.
    pub recorded_by: OriginKind,
    /// The folder on disk no longer hashes to `tree` (edited by hand, or not
    /// readable); `None` when it is not there.
    pub modified: Option<bool>,
}

/// What an update check found for one skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateState {
    /// The source still has what was installed.
    Current,
    /// The source has a different version of the folder.
    Available,
    /// The check could not tell; `detail` says why.
    Unknown,
}

/// One row of [`check_skill_updates`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillUpdateCheck {
    /// The folder name in `~/.agents/skills`.
    pub name: String,
    /// The source in short form.
    pub source: String,
    /// Who recorded the source.
    pub recorded_by: OriginKind,
    /// Current, available, or unknown.
    pub state: UpdateState,
    /// The commit the source is at now, when it was read.
    pub commit: Option<String>,
    /// The folder on disk was changed since it was installed.
    pub modified: bool,
    /// Why the state is unknown.
    pub detail: Option<String>,
}

/// The dry run of updating one skill. Built only by [`plan_skill_update`]; applied only
/// by [`apply_skill_update`].
#[derive(Debug, Clone, Serialize)]
pub struct SkillUpdatePlan {
    /// The folder name in `~/.agents/skills`.
    pub name: String,
    /// The source in short form.
    pub source: String,
    /// Who recorded the source.
    pub recorded_by: OriginKind,
    /// The commit installed, when recorded.
    pub from_commit: Option<String>,
    /// The commit that was read.
    pub commit: String,
    /// The folder on disk differs from what was installed: those edits move to the
    /// backup with the old version.
    pub modified: bool,
    /// Files only in the new version.
    pub added: Vec<SkillFile>,
    /// Files only in the installed folder.
    pub removed: Vec<String>,
    /// Files in both, with different bytes or a different executable bit.
    pub changed: Vec<SkillFile>,
    /// Files left exactly as they are.
    pub unchanged: usize,
    /// Line diff of `SKILL.md` (empty when it did not change).
    pub skill_md_diff: Vec<DiffLine>,
    /// The new `SKILL.md`, cut at 64 KiB.
    pub skill_md: String,
    /// What the Agent Skills checks find in the new `SKILL.md`.
    pub problems: Vec<String>,
    /// `~/.agents/skills/<name>`.
    pub target: PathBuf,
    /// The one step: write, nothing to do, or refused with the reason.
    pub step: Planned,
    #[serde(skip)]
    before: Vec<Content>,
    #[serde(skip)]
    after: Vec<Content>,
    #[serde(skip)]
    tree_after: String,
    #[serde(skip)]
    origin: Option<SkillSource>,
}

impl SkillUpdatePlan {
    /// The step replaces the skill when applied.
    #[must_use]
    pub fn writes(&self) -> bool {
        self.step.kind == PlanKind::Write
    }
}

/// The dry run of updating several installed skills from their recorded sources.
/// Built only by [`plan_skill_updates`]; applied only by [`apply_skill_updates`].
#[derive(Debug, Clone, Serialize)]
pub struct SkillUpdatesPlan {
    plans: Vec<SkillUpdatePlan>,
}

impl SkillUpdatesPlan {
    /// One plan per requested skill, sorted by folder name.
    #[must_use]
    pub fn plans(&self) -> &[SkillUpdatePlan] {
        &self.plans
    }

    /// How many skills would be replaced when applied.
    #[must_use]
    pub fn writes(&self) -> usize {
        self.plans.iter().filter(|p| p.writes()).count()
    }
}

// ---------------------------------------------------------------------------------
// Tree hashes

/// The git tree hash of a folder holding `content`: the same value `git rev-parse
/// HEAD:<folder>` prints for a commit with exactly these files, and the value the
/// `skills` CLI records as `skillFolderHash`.
pub(super) fn tree_hash(content: &[Content]) -> String {
    let files: Vec<(Vec<String>, [u8; 20], bool)> = content
        .iter()
        .map(|c| {
            let parts = c
                .rel
                .components()
                .map(|p| p.as_os_str().to_string_lossy().into_owned())
                .collect();
            (parts, object_id("blob", &c.bytes), c.executable)
        })
        .collect();
    let refs: Vec<Entry<'_>> = files
        .iter()
        .map(|(p, id, x)| (p.as_slice(), *id, *x))
        .collect();
    hex(&tree_id(&refs))
}

/// A file below a folder: its remaining path parts, blob id, and executable bit.
type Entry<'a> = (&'a [String], [u8; 20], bool);

fn tree_id(files: &[Entry<'_>]) -> [u8; 20] {
    let mut dirs: BTreeMap<&str, Vec<Entry<'_>>> = BTreeMap::new();
    // (sort key, entry bytes); git sorts a folder as if its name ended with '/'.
    let mut entries: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for (path, id, executable) in files {
        match path {
            [name] => {
                let mode = if *executable { "100755" } else { "100644" };
                let mut entry = format!("{mode} {name}\0").into_bytes();
                entry.extend_from_slice(id);
                entries.push((name.as_bytes().to_vec(), entry));
            }
            [dir, rest @ ..] => dirs.entry(dir).or_default().push((rest, *id, *executable)),
            [] => {}
        }
    }
    for (dir, children) in dirs {
        let mut entry = format!("40000 {dir}\0").into_bytes();
        entry.extend_from_slice(&tree_id(&children));
        let mut key = dir.as_bytes().to_vec();
        key.push(b'/');
        entries.push((key, entry));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let body: Vec<u8> = entries.into_iter().flat_map(|(_, e)| e).collect();
    object_id("tree", &body)
}

fn object_id(kind: &str, body: &[u8]) -> [u8; 20] {
    let mut sha = Sha1::new();
    sha.update(format!("{kind} {}\0", body.len()).as_bytes());
    sha.update(body);
    sha.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn is_hash(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

// ---------------------------------------------------------------------------------
// Records

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    version: u32,
    #[serde(default)]
    skills: BTreeMap<String, RecordEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecordEntry {
    source: String,
    commit: String,
    tree: String,
    installed_ms: u64,
    updated_ms: u64,
}

#[derive(Debug, Deserialize)]
struct SkillsCliLock {
    #[serde(default)]
    skills: BTreeMap<String, SkillsCliEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkillsCliEntry {
    source: String,
    source_type: String,
    #[serde(default)]
    skill_path: Option<String>,
    #[serde(default)]
    skill_folder_hash: Option<String>,
}

fn read_record(data: &Path) -> Record {
    fs::read(data.join(RECORD))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// The `skills` CLI's entries that name a GitHub folder Yardmaster can fetch, as
/// `(name, source, tree)`.
fn skills_cli_entries(home: &Path) -> Vec<(String, String, String)> {
    let Some(lock) = fs::read(home.join(SKILLS_CLI_LOCK))
        .ok()
        .and_then(|b| serde_json::from_slice::<SkillsCliLock>(&b).ok())
    else {
        return Vec::new();
    };
    lock.skills
        .into_iter()
        .filter_map(|(name, e)| {
            if e.source_type != "github" {
                return None;
            }
            let tree = e.skill_folder_hash.filter(|h| is_hash(h))?;
            let folder = e
                .skill_path
                .as_deref()
                .and_then(|p| p.strip_suffix("SKILL.md"))
                .map(|p| p.trim_end_matches('/').to_owned())?;
            let spec = if folder.is_empty() {
                e.source.clone()
            } else {
                format!("{}/{folder}", e.source)
            };
            // Only what parses back to the same GitHub folder is kept, so nothing odd
            // reaches git.
            let source = parse_skill_source(&spec).ok()?;
            let same = source.git_ref.is_none()
                && source.path.as_deref() == (!folder.is_empty()).then_some(folder.as_str());
            same.then(|| (name, source.display(), tree))
        })
        .collect()
}

/// Record that `name` was installed (or updated) from `source` at `commit`, with the
/// folder's tree hash. Written to `<data>/skill-sources.json` through a temporary file
/// and a rename.
pub(super) fn record_origin(
    data: &Path,
    name: &str,
    source: &str,
    commit: &str,
    tree: &str,
) -> std::result::Result<(), String> {
    fs::create_dir_all(data).map_err(|e| format!("{}: {e}", data.display()))?;
    let mut record = read_record(data);
    record.version = 1;
    let now = now_ms();
    let installed_ms = record
        .skills
        .get(name)
        .filter(|e| e.source == source)
        .map_or(now, |e| e.installed_ms);
    record.skills.insert(
        name.to_owned(),
        RecordEntry {
            source: source.to_owned(),
            commit: commit.to_owned(),
            tree: tree.to_owned(),
            installed_ms,
            updated_ms: now,
        },
    );
    let text = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
    let path = data.join(RECORD);
    let partial = crate::fsutil::unique_temp_path(data, RECORD);
    let written = fs::File::create(&partial)
        .and_then(|mut f| f.write_all(&text).and_then(|()| f.sync_all()))
        .and_then(|()| fs::rename(&partial, &path));
    if let Err(e) = written {
        let _ = fs::remove_file(&partial);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(())
}

/// Every installed skill whose GitHub source is known, by folder name. When both
/// Yardmaster and the `skills` CLI have a record, the one matching the folder on disk
/// wins, else Yardmaster's (it is written on every update).
#[must_use]
pub fn skill_origins(roots: &ConfigRoots, data: Option<&Path>) -> BTreeMap<String, SkillOrigin> {
    let Some(dir) = roots.skills.as_deref() else {
        return BTreeMap::new();
    };
    let mut candidates: BTreeMap<String, Vec<SkillOrigin>> = BTreeMap::new();
    if let Some(data) = data {
        for (name, e) in read_record(data).skills {
            if parse_skill_source(&e.source).is_ok() && is_hash(&e.tree) {
                candidates
                    .entry(name.clone())
                    .or_default()
                    .push(SkillOrigin {
                        name,
                        source: e.source,
                        commit: is_hash(&e.commit).then_some(e.commit),
                        tree: e.tree,
                        recorded_by: OriginKind::Yardmaster,
                        modified: None,
                    });
            }
        }
    }
    for (name, source, tree) in skills_cli_entries(&roots.home) {
        candidates
            .entry(name.clone())
            .or_default()
            .push(SkillOrigin {
                name,
                source,
                commit: None,
                tree,
                recorded_by: OriginKind::SkillsCli,
                modified: None,
            });
    }
    let mut out = BTreeMap::new();
    for (name, list) in candidates {
        if !valid_name(&name) {
            continue;
        }
        let on_disk = match disk_tree(&dir.join(&name)) {
            Disk::Missing => continue,
            Disk::Unreadable => None,
            Disk::Tree(tree) => Some(tree),
        };
        let pick = list
            .iter()
            .find(|o| Some(&o.tree) == on_disk.as_ref())
            .or_else(|| list.first())
            .cloned();
        if let Some(mut origin) = pick {
            origin.modified = Some(on_disk.as_ref() != Some(&origin.tree));
            out.insert(name, origin);
        }
    }
    out
}

/// An installed skill folder, as far as its tree hash goes.
enum Disk {
    /// Nothing there, or not a plain folder.
    Missing,
    /// There, but not readable as plain files (a link inside, too large).
    Unreadable,
    Tree(String),
}

fn disk_tree(path: &Path) -> Disk {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        return Disk::Missing;
    }
    read_folder(path).map_or(Disk::Unreadable, |c| Disk::Tree(tree_hash(&c)))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

// ---------------------------------------------------------------------------------
// Check

/// Check whether the sources of `names` (every skill with a known source when empty)
/// have a different version. Fetches each repository once, without file contents.
/// A network call: run only when the user asks.
#[must_use]
pub fn check_skill_updates(
    roots: &ConfigRoots,
    data: Option<&Path>,
    names: &[String],
) -> Vec<SkillUpdateCheck> {
    let origins = skill_origins(roots, data);
    let Some(git) = find("git", &roots.home) else {
        return origins
            .into_values()
            .filter(|o| names.is_empty() || names.contains(&o.name))
            .map(|o| unknown(&o, "git is not installed (it fetches the source)"))
            .collect();
    };
    check_with(&origins, names, &git, GITHUB)
}

fn unknown(o: &SkillOrigin, why: &str) -> SkillUpdateCheck {
    SkillUpdateCheck {
        name: o.name.clone(),
        source: o.source.clone(),
        recorded_by: o.recorded_by,
        state: UpdateState::Unknown,
        commit: None,
        modified: o.modified.unwrap_or(false),
        detail: Some(why.to_owned()),
    }
}

fn check_with(
    origins: &BTreeMap<String, SkillOrigin>,
    names: &[String],
    git: &Path,
    base: &str,
) -> Vec<SkillUpdateCheck> {
    // One fetch per repository and branch.
    // (owner, repo, branch) → the skills read from it.
    type Repo = (String, String, Option<String>);
    let mut groups: BTreeMap<Repo, Vec<(&SkillOrigin, SkillSource)>> = BTreeMap::new();
    let mut out = Vec::new();
    for o in origins.values() {
        if !names.is_empty() && !names.contains(&o.name) {
            continue;
        }
        match parse_skill_source(&o.source) {
            Ok(s) => groups
                .entry((s.owner.clone(), s.repo.clone(), s.git_ref.clone()))
                .or_default()
                .push((o, s)),
            Err(e) => out.push(unknown(o, &e.to_string())),
        }
    }
    for members in groups.into_values() {
        let Some((_, first)) = members.first() else {
            continue;
        };
        let fetched = Scratch::new().and_then(|scratch| {
            let checkout = scratch.0.join("repo");
            let commit = fetch_as(first, git, base, &scratch.0, &checkout, Depth::TreesOnly)?;
            Ok((scratch, checkout, commit))
        });
        let (scratch, checkout, commit) = match fetched {
            Ok(f) => f,
            Err(e) => {
                let why = e.to_string();
                out.extend(members.iter().map(|(o, _)| unknown(o, &why)));
                continue;
            }
        };
        for (o, source) in &members {
            let row = match folder_tree(git, &checkout, source.path.as_deref()) {
                Ok(tree) => SkillUpdateCheck {
                    name: o.name.clone(),
                    source: o.source.clone(),
                    recorded_by: o.recorded_by,
                    state: if tree == o.tree {
                        UpdateState::Current
                    } else {
                        UpdateState::Available
                    },
                    commit: Some(commit.clone()),
                    modified: o.modified.unwrap_or(false),
                    detail: None,
                },
                Err(why) => unknown(o, &why),
            };
            out.push(row);
        }
        drop(scratch);
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The tree hash of `folder` (the root when `None`) at `HEAD` of a checkout.
fn folder_tree(
    git: &Path,
    checkout: &Path,
    folder: Option<&str>,
) -> std::result::Result<String, String> {
    let spec = match folder {
        Some(f) => format!("HEAD:{f}"),
        None => "HEAD^{tree}".to_owned(),
    };
    let rev = Invocation {
        program: git.to_path_buf(),
        args: vec![
            "rev-parse".into(),
            "--verify".into(),
            "--quiet".into(),
            spec,
        ],
        env: git_env(),
        cwd: checkout.to_path_buf(),
    };
    match rev.run() {
        Ok(out) if is_hash(out.trim()) => Ok(out.trim().to_owned()),
        _ => Err(format!(
            "{} is no longer in the repository",
            folder.unwrap_or("the skill folder")
        )),
    }
}

// ---------------------------------------------------------------------------------
// Plan and apply

/// Plan updating the installed skill `name` from its recorded source: fetch the new
/// version, read the installed folder, and say what would change. Writes nothing
/// outside a temporary folder that is removed before returning.
///
/// # Errors
///
/// [`Error::SkillSource`] when no source is recorded for `name`, `git` is missing, or
/// the fetch fails.
pub fn plan_skill_update(
    roots: &ConfigRoots,
    data: Option<&Path>,
    name: &str,
) -> Result<SkillUpdatePlan> {
    let git = find("git", &roots.home)
        .ok_or_else(|| Error::SkillSource("git is not installed (it fetches the skill)".into()))?;
    plan_update_from(roots, data, name, &git, GITHUB)
}

fn plan_update_from(
    roots: &ConfigRoots,
    data: Option<&Path>,
    name: &str,
    git: &Path,
    base: &str,
) -> Result<SkillUpdatePlan> {
    let origin = skill_origins(roots, data).remove(name).ok_or_else(|| {
        Error::SkillSource(format!(
            "no recorded source for {name:?}; Yardmaster updates only skills it or the \
             skills CLI installed from GitHub"
        ))
    })?;
    let source = parse_skill_source(&origin.source)?;
    let target = roots
        .skills
        .as_deref()
        .map(|d| d.join(name))
        .ok_or_else(|| Error::SkillSource("no home folder".into()))?;

    let scratch = Scratch::new()?;
    let checkout = scratch.0.join("repo");
    let commit = fetch(&source, git, base, &scratch.0, &checkout)?;
    let found = skill_folders(&checkout);
    let chosen = choose(&source, &checkout, &found);
    let read = chosen
        .as_ref()
        .map_err(ToString::to_string)
        .and_then(|folder| read_folder(&checkout.join(folder)));
    drop(scratch);

    Ok(build_update_plan(&origin, source, target, commit, read))
}

/// Plan updating `names` (every skill with a known source when empty) from their
/// recorded GitHub sources. Fetches each repository once; a repository that cannot be
/// fetched refuses only the skills from it so the rest can still update.
///
/// # Errors
///
/// [`Error::SkillSource`] when `git` is missing or no home folder is known.
pub fn plan_skill_updates(
    roots: &ConfigRoots,
    data: Option<&Path>,
    names: &[String],
) -> Result<SkillUpdatesPlan> {
    let git = find("git", &roots.home)
        .ok_or_else(|| Error::SkillSource("git is not installed (it fetches the skill)".into()))?;
    plan_updates_from(roots, data, names, &git, GITHUB)
}

fn plan_updates_from(
    roots: &ConfigRoots,
    data: Option<&Path>,
    names: &[String],
    git: &Path,
    base: &str,
) -> Result<SkillUpdatesPlan> {
    // One fetch per repository and branch.
    type Repo = (String, String, Option<String>);
    let skills_dir = roots
        .skills
        .as_deref()
        .ok_or_else(|| Error::SkillSource("no home folder".into()))?;
    let origins = skill_origins(roots, data);
    let requested: Vec<String> = if names.is_empty() {
        origins.keys().cloned().collect()
    } else {
        names
            .iter()
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    };

    let mut groups: BTreeMap<Repo, Vec<(&SkillOrigin, SkillSource)>> = BTreeMap::new();
    let mut plans = Vec::with_capacity(requested.len());
    for name in &requested {
        let Some(origin) = origins.get(name) else {
            plans.push(refused_plan(
                name,
                None,
                skills_dir.join(name),
                format!(
                    "no recorded source for {name:?}; Yardmaster updates only skills it or the \
                     skills CLI installed from GitHub"
                ),
            ));
            continue;
        };
        match parse_skill_source(&origin.source) {
            Ok(source) => groups
                .entry((
                    source.owner.clone(),
                    source.repo.clone(),
                    source.git_ref.clone(),
                ))
                .or_default()
                .push((origin, source)),
            Err(e) => plans.push(refused_plan(
                name,
                Some(origin),
                skills_dir.join(name),
                e.to_string(),
            )),
        }
    }

    for members in groups.into_values() {
        let Some((_, first)) = members.first() else {
            continue;
        };
        let fetched = Scratch::new().and_then(|scratch| {
            let checkout = scratch.0.join("repo");
            let commit = fetch(first, git, base, &scratch.0, &checkout)?;
            Ok((scratch, checkout, commit))
        });
        let (scratch, checkout, commit) = match fetched {
            Ok(f) => f,
            Err(e) => {
                let why = e.to_string();
                plans.extend(members.iter().map(|(origin, _)| {
                    refused_plan(
                        &origin.name,
                        Some(origin),
                        skills_dir.join(&origin.name),
                        &why,
                    )
                }));
                continue;
            }
        };
        let found = skill_folders(&checkout);
        for (origin, source) in &members {
            let chosen = choose(source, &checkout, &found);
            let read = chosen
                .as_ref()
                .map_err(ToString::to_string)
                .and_then(|folder| read_folder(&checkout.join(folder)));
            plans.push(build_update_plan(
                origin,
                source.clone(),
                skills_dir.join(&origin.name),
                commit.clone(),
                read,
            ));
        }
        drop(scratch);
    }

    plans.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(SkillUpdatesPlan { plans })
}

fn refused_plan(
    name: &str,
    origin: Option<&SkillOrigin>,
    target: PathBuf,
    detail: impl Into<String>,
) -> SkillUpdatePlan {
    SkillUpdatePlan {
        name: name.to_owned(),
        source: origin.map_or_else(String::new, |o| o.source.clone()),
        recorded_by: origin.map_or(OriginKind::Yardmaster, |o| o.recorded_by),
        from_commit: origin.and_then(|o| o.commit.clone()),
        commit: String::new(),
        modified: origin.is_some_and(|o| o.modified.unwrap_or(false)),
        added: Vec::new(),
        removed: Vec::new(),
        changed: Vec::new(),
        unchanged: 0,
        skill_md_diff: Vec::new(),
        skill_md: String::new(),
        problems: Vec::new(),
        target,
        step: Planned::new(&shared(), name, PlanKind::Refuse, detail),
        before: Vec::new(),
        after: Vec::new(),
        tree_after: String::new(),
        origin: None,
    }
}

#[allow(clippy::too_many_lines)] // one skill diff, read top to bottom
fn build_update_plan(
    origin: &SkillOrigin,
    source: SkillSource,
    target: PathBuf,
    commit: String,
    read: std::result::Result<Vec<Content>, String>,
) -> SkillUpdatePlan {
    let name = origin.name.as_str();
    let mut plan = SkillUpdatePlan {
        name: origin.name.clone(),
        source: origin.source.clone(),
        recorded_by: origin.recorded_by,
        from_commit: origin.commit.clone(),
        commit,
        modified: origin.modified.unwrap_or(false),
        added: Vec::new(),
        removed: Vec::new(),
        changed: Vec::new(),
        unchanged: 0,
        skill_md_diff: Vec::new(),
        skill_md: String::new(),
        problems: Vec::new(),
        target,
        step: Planned::new(&shared(), name, PlanKind::Refuse, ""),
        before: Vec::new(),
        after: Vec::new(),
        tree_after: String::new(),
        origin: Some(source),
    };
    let after = match read {
        Ok(after) => after,
        Err(why) => {
            plan.step.detail = why;
            return plan;
        }
    };
    if !fs::symlink_metadata(&plan.target).is_ok_and(|m| m.is_dir()) {
        plan.step.detail = format!("{} is not a plain folder", plan.target.display());
        return plan;
    }
    let before = match read_folder(&plan.target) {
        Ok(before) => before,
        Err(why) => {
            plan.step.detail = format!("the installed skill cannot be read as plain files: {why}");
            return plan;
        }
    };

    let old: BTreeMap<&Path, &Content> = before.iter().map(|c| (c.rel.as_path(), c)).collect();
    let new: BTreeMap<&Path, &Content> = after.iter().map(|c| (c.rel.as_path(), c)).collect();
    let file = |c: &Content| SkillFile {
        path: slash(&c.rel),
        bytes: c.bytes.len() as u64,
        executable: c.executable,
    };
    for (rel, c) in &new {
        match old.get(rel) {
            None => plan.added.push(file(c)),
            Some(o) if o.bytes != c.bytes || o.executable != c.executable => {
                plan.changed.push(file(c));
            }
            Some(_) => plan.unchanged += 1,
        }
    }
    plan.removed = old
        .keys()
        .filter(|rel| !new.contains_key(*rel))
        .map(|rel| slash(rel))
        .collect();

    let md = |content: &[Content]| {
        content
            .iter()
            .find(|c| c.rel == Path::new("SKILL.md"))
            .and_then(|c| std::str::from_utf8(&c.bytes).ok().map(str::to_owned))
    };
    let Some(new_md) = md(&after) else {
        plan.step.detail = "the new SKILL.md is missing or not UTF-8 text".into();
        return plan;
    };
    let old_md = md(&before).unwrap_or_default();
    if old_md != new_md {
        plan.skill_md_diff = diff_lines(&old_md, &new_md).0;
    }
    plan.skill_md = new_md.chars().take(MAX_PREVIEW).collect();
    plan.problems = check_text(name, &new_md)
        .into_iter()
        .map(|(_, message)| message)
        .collect();
    plan.tree_after = tree_hash(&after);
    plan.before = before;
    plan.after = after;

    if let Some(new_name) = name_and_description(&new_md).0 {
        if new_name != name {
            plan.step.detail =
                format!("the new version is named {new_name:?}; install it as a new skill instead");
            return plan;
        }
    }
    if plan.added.is_empty() && plan.removed.is_empty() && plan.changed.is_empty() {
        plan.step.kind = PlanKind::Skip;
        plan.step.detail = "already the same as the source".into();
        return plan;
    }
    plan.step.kind = PlanKind::Write;
    plan.step.detail = format!(
        "{} added, {} changed, {} removed; the installed version moves to Yardmaster's \
         skill backups",
        plan.added.len(),
        plan.changed.len(),
        plan.removed.len()
    );
    plan
}

/// Update the planned skill: re-read the installed folder (it must be what the dry run
/// read), write the new files into a partial folder next to it, move the installed
/// folder to `<data>/skill-backups/<time>-<name>`, rename the new one into place, read
/// it back, and record the new source state in `<data>/skill-sources.json`.
#[must_use]
pub fn apply_skill_update(plan: &SkillUpdatePlan, data: &Path) -> WriteReport {
    let step = &plan.step;
    let row = if step.kind == PlanKind::Write {
        let row = update(plan, data);
        if row.outcome == Outcome::Done {
            if let Some(origin) = &plan.origin {
                if let Err(why) = record_origin(
                    data,
                    &plan.name,
                    &origin.display(),
                    &plan.commit,
                    &plan.tree_after,
                ) {
                    let mut row = row;
                    let _ = write!(
                        row.detail,
                        "; the new source state was not recorded ({why})"
                    );
                    return WriteReport { results: vec![row] };
                }
            }
        }
        row
    } else {
        step.carried()
    };
    WriteReport { results: vec![row] }
}

/// Update every planned skill: each is re-checked against its dry run, moved to
/// `<data>/skill-backups/<time>-<name>`, replaced, verified, and recorded in
/// `<data>/skill-sources.json` independently, so one refusal or failure leaves the
/// others untouched.
#[must_use]
pub fn apply_skill_updates(plan: &SkillUpdatesPlan, data: &Path) -> WriteReport {
    let mut results = Vec::with_capacity(plan.plans.len());
    for item in &plan.plans {
        results.extend(apply_skill_update(item, data).results);
    }
    WriteReport { results }
}

fn update(plan: &SkillUpdatePlan, data: &Path) -> super::Applied {
    let step = &plan.step;
    let target = &plan.target;
    let Some(dir) = target.parent() else {
        return step.applied(Outcome::Refused, "no target folder");
    };
    let still = |what: &str| match read_folder(target) {
        Ok(now) if now == plan.before => None,
        _ => Some(step.applied(
            Outcome::Refused,
            format!("{} changed {what}; left as it is", target.display()),
        )),
    };
    if !fs::symlink_metadata(target).is_ok_and(|m| m.is_dir()) {
        return step.applied(
            Outcome::Refused,
            format!("{} is no longer a plain folder", target.display()),
        );
    }
    if let Some(refused) = still("after the dry run") {
        return refused;
    }
    let backups = data.join(BACKUPS);
    if let Err(e) = fs::create_dir_all(&backups) {
        return step.applied(
            Outcome::Failed,
            format!("cannot create {}: {e}; nothing changed", backups.display()),
        );
    }
    let backup = backups.join(format!("{}-{}", now_ms(), plan.name));
    if fs::symlink_metadata(&backup).is_ok() {
        return step.applied(
            Outcome::Refused,
            format!("{} exists; try again", backup.display()),
        );
    }
    let partial =
        crate::fsutil::unique_temp_path(dir, &format!("{}.yardmaster-partial", plan.name));
    if let Err(e) = fs::create_dir(&partial) {
        return step.applied(
            Outcome::Failed,
            format!("cannot create {}: {e}; nothing changed", partial.display()),
        );
    }
    if let Err(why) = write_all(&partial, &plan.after) {
        let _ = fs::remove_dir_all(&partial);
        return step.applied(Outcome::Failed, format!("{why}; nothing changed"));
    }
    // Checked again right before the move: an edit made meanwhile stays.
    if let Some(refused) = still("while updating") {
        let _ = fs::remove_dir_all(&partial);
        return refused;
    }
    if let Err(e) = move_skill_dir(target, &backup) {
        let _ = fs::remove_dir_all(&partial);
        return step.applied(
            Outcome::Failed,
            format!(
                "cannot move the installed version to {}: {e}; nothing changed",
                backup.display()
            ),
        );
    }
    if let Err(e) = fs::rename(&partial, target) {
        let restored = move_skill_dir(&backup, target).is_ok();
        let _ = fs::remove_dir_all(&partial);
        return step.applied(
            Outcome::Failed,
            if restored {
                format!("cannot move the new version into place: {e}; nothing changed")
            } else {
                format!(
                    "cannot move the new version into place: {e}; the installed version is at {}",
                    backup.display()
                )
            },
        );
    }
    verify_or_rollback(plan, dir, &backup)
}

fn verify_or_rollback(plan: &SkillUpdatePlan, dir: &Path, backup: &Path) -> super::Applied {
    let step = &plan.step;
    let target = &plan.target;
    match verify(target, &plan.after) {
        Ok(()) => step.applied(
            Outcome::Done,
            format!(
                "updated {} to {} at {}; the old version is at {}",
                plan.name,
                plan.source,
                &plan.commit[..plan.commit.len().min(12)],
                backup.display()
            ),
        ),
        Err(why) => {
            // Kept next to the backup, not in the skills folder, where an agent would load
            // it as one more skill. Same volume: the backup got there by a rename.
            let failed_copy = backup.parent().unwrap_or(dir).join(format!(
                "{}-{}.unverified",
                now_ms(),
                plan.name
            ));
            let rolled_back = fs::rename(target, &failed_copy).is_ok()
                && move_skill_dir(backup, target).is_ok()
                && verify(target, &plan.before).is_ok();
            if rolled_back {
                // The unverified copy stays: someone else may have edited it, and nothing
                // a user or a tool made is ever hard-deleted here.
                step.applied(
                    Outcome::Failed,
                    format!(
                        "written to {} but not verified: {why}; restored the previous version, \
                         the unverified copy is at {}",
                        target.display(),
                        failed_copy.display()
                    ),
                )
            } else {
                if !target.exists() && failed_copy.exists() {
                    let _ = fs::rename(&failed_copy, target);
                }
                step.applied(
                    Outcome::Failed,
                    format!(
                        "written to {} but not verified: {why}; the old version is at {}",
                        target.display(),
                        backup.display()
                    ),
                )
            }
        }
    }
}

/// Move a plain skill folder to `dst` with a rename, and only a rename.
///
/// A cross-device move is refused rather than emulated: the destination would have to be
/// rebuilt from the `expected` snapshot, which skips `.git` and empty folders and keeps
/// only the exec bit, and `src` would then have to be deleted — a user's folder hard
/// deleted, which violates the deletion invariant. The caller reports the error and
/// leaves both folders where they are.
fn move_skill_dir(src: &Path, dst: &Path) -> std::result::Result<(), String> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => Err(format!(
            "cannot move {} to {}: they are on different volumes. Move the folder yourself \
             (`mv`), or install the skill in a folder on the same volume",
            src.display(),
            dst.display()
        )),
        Err(e) => Err(e.to_string()),
    }
}

/// Yardmaster's folder of old skill versions: `<data dir>/skill-backups`.
#[must_use]
pub fn skill_backup_dir() -> Option<PathBuf> {
    yardmaster_core::config::data_dir().map(|d| d.join(BACKUPS))
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::super::install::{apply_skill_install, plan_from};
    use super::*;
    use std::process::Command;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "yardmaster-write-update-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn git() -> PathBuf {
        find("git", Path::new("/nonexistent")).expect("git for tests")
    }

    fn run_git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new(git())
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn skill_md(name: &str, extra: &str) -> String {
        format!(
            "---\nname: {name}\ndescription: Does {name} things. Use when asked.\n---\n# {name}\n{extra}"
        )
    }

    fn write_files(dir: &Path, files: &[(&str, &str)]) {
        for (path, text) in files {
            let file = dir.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
        }
    }

    /// A work tree `<base>/work` and its bare copy `<base>/acme/kit.git`.
    fn repo(base: &Path, files: &[(&str, &str)]) -> PathBuf {
        let work = base.join("work");
        fs::create_dir_all(&work).unwrap();
        write_files(&work, files);
        run_git(&work, &["init", "--quiet", "--initial-branch=main"]);
        run_git(&work, &["add", "-A"]);
        run_git(&work, &["commit", "--quiet", "-m", "one"]);
        let remote = base.join("acme/kit.git");
        fs::create_dir_all(remote.parent().unwrap()).unwrap();
        run_git(
            base,
            &[
                "clone",
                "--quiet",
                "--bare",
                work.to_str().unwrap(),
                remote.to_str().unwrap(),
            ],
        );
        work
    }

    fn push(base: &Path, work: &Path) {
        run_git(work, &["add", "-A"]);
        run_git(work, &["commit", "--quiet", "-m", "next"]);
        let remote = base.join("acme/kit.git");
        run_git(work, &["push", "--quiet", remote.to_str().unwrap(), "main"]);
    }

    fn base_url(base: &Path) -> String {
        format!("file://{}", base.display())
    }

    #[test]
    fn tree_hashes_match_git() {
        use std::os::unix::fs::PermissionsExt;
        let base = temp("hash");
        let work = repo(
            &base,
            &[
                ("SKILL.md", "x\n"),
                ("a.md", "a\n"),
                ("a/x.md", "ax\n"),
                ("a0", "zero\n"),
                ("a-b.md", "ab\n"),
                ("scripts/deep/run.sh", "echo hi\n"),
                ("empty.txt", ""),
            ],
        );
        let script = work.join("scripts/deep/run.sh");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        run_git(&work, &["add", "-A"]);
        run_git(&work, &["commit", "--quiet", "-m", "exec"]);

        let content = read_folder(&work).unwrap();
        assert_eq!(
            tree_hash(&content),
            run_git(&work, &["rev-parse", "HEAD^{tree}"])
        );
        let scripts = read_folder(&work.join("scripts")).unwrap();
        assert_eq!(
            tree_hash(&scripts),
            run_git(&work, &["rev-parse", "HEAD:scripts"])
        );
    }

    #[test]
    fn installs_records_checks_and_updates_with_a_backup() {
        let base = temp("update");
        let work = repo(
            &base,
            &[
                ("README.md", "kit\n"),
                ("skills/tidy/SKILL.md", &skill_md("tidy", "")),
                ("skills/tidy/old.md", "old\n"),
                ("skills/tidy/same.md", "same\n"),
                ("skills/other/SKILL.md", &skill_md("other", "")),
            ],
        );
        let home = base.join("home");
        let data = base.join("data");
        let roots = ConfigRoots::under(&home);
        let url = base_url(&base);

        let source = parse_skill_source("acme/kit/tidy").unwrap();
        let install = plan_from(&roots, &source, &git(), &url).unwrap();
        assert_eq!(apply_skill_install(&install, Some(&data)).done(), 1);
        let origins = skill_origins(&roots, Some(&data));
        let origin = &origins["tidy"];
        // The exact folder is recorded, not the name it was asked for by.
        assert_eq!(origin.source, "acme/kit/skills/tidy");
        assert_eq!(origin.recorded_by, OriginKind::Yardmaster);
        assert_eq!(origin.modified, Some(false));
        assert_eq!(origin.commit.as_deref(), Some(install.commit.as_str()));

        let check = check_with(&origins, &[], &git(), &url);
        assert_eq!(check.len(), 1);
        assert_eq!(check[0].state, UpdateState::Current, "{check:?}");

        // A change elsewhere in the repository is not an update of this skill.
        write_files(&work, &[("README.md", "kit 2\n")]);
        push(&base, &work);
        let check = check_with(&origins, &[], &git(), &url);
        assert_eq!(check[0].state, UpdateState::Current, "{check:?}");
        let plan = plan_update_from(&roots, Some(&data), "tidy", &git(), &url).unwrap();
        assert_eq!(plan.step.kind, PlanKind::Skip, "{:?}", plan.step);

        fs::remove_file(work.join("skills/tidy/old.md")).unwrap();
        write_files(
            &work,
            &[
                ("skills/tidy/SKILL.md", &skill_md("tidy", "New line.\n")),
                ("skills/tidy/new.md", "new\n"),
            ],
        );
        push(&base, &work);
        let check = check_with(&origins, &["tidy".to_owned()], &git(), &url);
        assert_eq!(check[0].state, UpdateState::Available, "{check:?}");
        assert!(!check[0].modified);

        let plan = plan_update_from(&roots, Some(&data), "tidy", &git(), &url).unwrap();
        assert!(plan.writes(), "{:?}", plan.step);
        assert!(!plan.modified);
        let paths = |files: &[SkillFile]| files.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
        assert_eq!(paths(&plan.added), ["new.md"]);
        assert_eq!(paths(&plan.changed), ["SKILL.md"]);
        assert_eq!(plan.removed, ["old.md"]);
        assert_eq!(plan.unchanged, 1);
        assert!(plan
            .skill_md_diff
            .iter()
            .any(|l| l.tag == super::super::DiffTag::Add && l.text == "New line."));
        // Nothing was written by the dry run.
        let target = home.join(".agents/skills/tidy");
        assert!(target.join("old.md").exists());

        let report = apply_skill_update(&plan, &data);
        assert_eq!(report.done(), 1, "{report:?}");
        assert_eq!(
            fs::read_to_string(target.join("SKILL.md")).unwrap(),
            skill_md("tidy", "New line.\n")
        );
        assert!(target.join("new.md").exists() && !target.join("old.md").exists());
        let backups: Vec<PathBuf> = fs::read_dir(data.join(BACKUPS))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            fs::read_to_string(backups[0].join("old.md")).unwrap(),
            "old\n"
        );
        // No partial folder is left next to the skill.
        let names: Vec<_> = fs::read_dir(home.join(".agents/skills"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, ["tidy"]);

        // The record moved on: checking again finds nothing to do.
        let origins = skill_origins(&roots, Some(&data));
        assert_eq!(origins["tidy"].modified, Some(false));
        let check = check_with(&origins, &[], &git(), &url);
        assert_eq!(check[0].state, UpdateState::Current, "{check:?}");
        // Applying the same plan again is refused: the folder is not what it read.
        let again = apply_skill_update(&plan, &data);
        assert_eq!(again.results[0].outcome, Outcome::Refused);
    }

    #[test]
    fn local_edits_are_flagged_and_edits_after_the_dry_run_refuse() {
        let base = temp("edits");
        let work = repo(&base, &[("SKILL.md", &skill_md("tidy", ""))]);
        let home = base.join("home");
        let data = base.join("data");
        let roots = ConfigRoots::under(&home);
        let url = base_url(&base);
        let install = plan_from(
            &roots,
            &parse_skill_source("acme/kit").unwrap(),
            &git(),
            &url,
        )
        .unwrap();
        assert_eq!(apply_skill_install(&install, Some(&data)).done(), 1);
        assert_eq!(
            skill_origins(&roots, Some(&data))["tidy"].source,
            "acme/kit"
        );

        let target = home.join(".agents/skills/tidy");
        fs::write(target.join("notes.md"), "mine\n").unwrap();
        let origins = skill_origins(&roots, Some(&data));
        assert_eq!(origins["tidy"].modified, Some(true));
        // The source did not move: the check says current and flags the edit.
        let check = check_with(&origins, &[], &git(), &url);
        assert_eq!(check[0].state, UpdateState::Current);
        assert!(check[0].modified);

        write_files(&work, &[("SKILL.md", &skill_md("tidy", "v2\n"))]);
        push(&base, &work);
        let plan = plan_update_from(&roots, Some(&data), "tidy", &git(), &url).unwrap();
        assert!(plan.writes());
        assert!(plan.modified);
        assert_eq!(plan.removed, ["notes.md"]);

        fs::write(target.join("notes.md"), "mine, edited\n").unwrap();
        let report = apply_skill_update(&plan, &data);
        assert_eq!(report.results[0].outcome, Outcome::Refused, "{report:?}");
        assert_eq!(
            fs::read_to_string(target.join("notes.md")).unwrap(),
            "mine, edited\n"
        );
        assert!(!data.join(BACKUPS).exists());
    }

    #[test]
    fn reads_the_skills_cli_lock_and_knows_nothing_else() {
        let base = temp("lock");
        repo(
            &base,
            &[
                ("skills/pdf/SKILL.md", &skill_md("pdf", "")),
                ("skills/doc/SKILL.md", &skill_md("doc", "")),
            ],
        );
        let home = base.join("home");
        let roots = ConfigRoots::under(&home);
        let url = base_url(&base);
        // Installed by hand from the same repository: same files, no record.
        let installed = home.join(".agents/skills/pdf");
        write_files(&installed, &[("SKILL.md", &skill_md("pdf", ""))]);
        let hand = home.join(".agents/skills/hand");
        write_files(&hand, &[("SKILL.md", &skill_md("hand", ""))]);
        let tree = tree_hash(&read_folder(&installed).unwrap());
        let lock = serde_json::json!({
            "version": 3,
            "skills": {
                "pdf": {
                    "source": "acme/kit", "sourceType": "github",
                    "sourceUrl": "https://github.com/acme/kit.git",
                    "skillPath": "skills/pdf/SKILL.md", "skillFolderHash": tree,
                },
                "evil": {
                    "source": "acme/kit/../x", "sourceType": "github",
                    "skillPath": "SKILL.md", "skillFolderHash": tree,
                },
                "local": {
                    "source": "/tmp/x", "sourceType": "local",
                    "skillPath": "SKILL.md", "skillFolderHash": tree,
                },
            },
        });
        fs::write(
            home.join(".agents/.skill-lock.json"),
            serde_json::to_vec(&lock).unwrap(),
        )
        .unwrap();

        let origins = skill_origins(&roots, None);
        assert_eq!(origins.keys().collect::<Vec<_>>(), ["pdf"]);
        assert_eq!(origins["pdf"].source, "acme/kit/skills/pdf");
        assert_eq!(origins["pdf"].recorded_by, OriginKind::SkillsCli);
        assert_eq!(origins["pdf"].modified, Some(false));
        let check = check_with(&origins, &[], &git(), &url);
        assert_eq!(check[0].state, UpdateState::Current, "{check:?}");

        let err = plan_update_from(&roots, None, "hand", &git(), &url).unwrap_err();
        assert!(err.to_string().contains("no recorded source"), "{err}");
        // The lock is read, never written.
        assert_eq!(
            fs::read(home.join(".agents/.skill-lock.json")).unwrap(),
            serde_json::to_vec(&lock).unwrap()
        );
    }

    #[test]
    fn a_folder_gone_from_the_source_is_unknown() {
        let base = temp("gone");
        let work = repo(&base, &[("skills/pdf/SKILL.md", &skill_md("pdf", ""))]);
        let home = base.join("home");
        let data = base.join("data");
        let roots = ConfigRoots::under(&home);
        let url = base_url(&base);
        let install = plan_from(
            &roots,
            &parse_skill_source("acme/kit/pdf").unwrap(),
            &git(),
            &url,
        )
        .unwrap();
        assert_eq!(apply_skill_install(&install, Some(&data)).done(), 1);
        fs::rename(work.join("skills/pdf"), work.join("skills/pdf2")).unwrap();
        push(&base, &work);
        let check = check_with(&skill_origins(&roots, Some(&data)), &[], &git(), &url);
        assert_eq!(check[0].state, UpdateState::Unknown, "{check:?}");
        assert!(check[0].detail.as_deref().unwrap().contains("skills/pdf"));
        let plan = plan_update_from(&roots, Some(&data), "pdf", &git(), &url).unwrap();
        assert_eq!(plan.step.kind, PlanKind::Refuse);
    }

    #[test]
    fn batch_updates_skills_from_one_repo_and_keeps_refusals_separate() {
        let base = temp("batch");
        let work = repo(
            &base,
            &[
                ("skills/alpha/SKILL.md", &skill_md("alpha", "")),
                ("skills/beta/SKILL.md", &skill_md("beta", "")),
                ("skills/gamma/SKILL.md", &skill_md("gamma", "")),
            ],
        );
        let home = base.join("home");
        let data = base.join("data");
        let roots = ConfigRoots::under(&home);
        let url = base_url(&base);

        for name in ["alpha", "beta", "gamma"] {
            let src = parse_skill_source(&format!("acme/kit/{name}")).unwrap();
            let install = plan_from(&roots, &src, &git(), &url).unwrap();
            assert_eq!(apply_skill_install(&install, Some(&data)).done(), 1);
        }

        // Update alpha and beta; leave gamma untouched.
        write_files(
            &work,
            &[
                ("skills/alpha/SKILL.md", &skill_md("alpha", "v2\n")),
                ("skills/beta/SKILL.md", &skill_md("beta", "v2\n")),
            ],
        );
        push(&base, &work);

        // Request alpha (twice to test deduplication), beta, gamma (skip), and unknown (refuse).
        let names: Vec<String> = ["beta", "alpha", "alpha", "gamma", "unknown"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let batch = plan_updates_from(&roots, Some(&data), &names, &git(), &url).unwrap();
        assert_eq!(batch.writes(), 2);
        let kinds: Vec<(&str, PlanKind)> = batch
            .plans()
            .iter()
            .map(|p| (p.name.as_str(), p.step.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("alpha", PlanKind::Write),
                ("beta", PlanKind::Write),
                ("gamma", PlanKind::Skip),
                ("unknown", PlanKind::Refuse),
            ]
        );

        // Edit beta after the dry run: alpha must still update while beta is refused.
        let beta_dir = home.join(".agents/skills/beta");
        fs::write(beta_dir.join("local.md"), "mine\n").unwrap();

        let report = apply_skill_updates(&batch, &data);
        assert_eq!(report.done(), 1, "{report:?}");
        assert_eq!(report.failed(), 0, "{report:?}");
        let outcomes: Vec<(&str, Outcome)> = report
            .results
            .iter()
            .map(|r| (r.item.as_str(), r.outcome))
            .collect();
        assert_eq!(
            outcomes,
            [
                ("alpha", Outcome::Done),
                ("beta", Outcome::Refused),
                ("gamma", Outcome::Skipped),
                ("unknown", Outcome::Refused),
            ]
        );
        assert_eq!(
            fs::read_to_string(home.join(".agents/skills/alpha/SKILL.md")).unwrap(),
            skill_md("alpha", "v2\n")
        );
        assert_eq!(
            fs::read_to_string(beta_dir.join("local.md")).unwrap(),
            "mine\n"
        );
        // After alpha updated, planning with empty names checks all recorded skills and finds only beta.
        let all = plan_updates_from(&roots, Some(&data), &[], &git(), &url).unwrap();
        assert_eq!(all.writes(), 1);
        assert_eq!(
            all.plans()
                .iter()
                .find(|p| p.writes())
                .map(|p| p.name.as_str()),
            Some("beta")
        );
    }

    #[test]
    fn batch_refuses_only_the_repo_that_cannot_be_fetched() {
        let base = temp("batch-partial");
        let work = repo(&base, &[("skills/alpha/SKILL.md", &skill_md("alpha", ""))]);
        let home = base.join("home");
        let data = base.join("data");
        let roots = ConfigRoots::under(&home);
        let url = base_url(&base);

        let install = plan_from(
            &roots,
            &parse_skill_source("acme/kit/alpha").unwrap(),
            &git(),
            &url,
        )
        .unwrap();
        assert_eq!(apply_skill_install(&install, Some(&data)).done(), 1);

        // Record a second skill pointing at a repository that does not exist.
        let broken_dir = home.join(".agents/skills/broken");
        write_files(&broken_dir, &[("SKILL.md", &skill_md("broken", ""))]);
        let broken_tree = tree_hash(&read_folder(&broken_dir).unwrap());
        record_origin(
            &data,
            "broken",
            "acme/missing/broken",
            "0000000000000000000000000000000000000000",
            &broken_tree,
        )
        .unwrap();

        write_files(
            &work,
            &[("skills/alpha/SKILL.md", &skill_md("alpha", "v2\n"))],
        );
        push(&base, &work);

        let batch = plan_updates_from(&roots, Some(&data), &[], &git(), &url).unwrap();
        assert_eq!(batch.writes(), 1);
        let kinds: Vec<(&str, PlanKind)> = batch
            .plans()
            .iter()
            .map(|p| (p.name.as_str(), p.step.kind))
            .collect();
        assert_eq!(
            kinds,
            [("alpha", PlanKind::Write), ("broken", PlanKind::Refuse)]
        );
    }
}
