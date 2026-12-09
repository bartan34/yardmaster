//! Install a skill from GitHub into `~/.agents/skills`.
//!
//! The source is a GitHub repository named the way `npx skills` names it:
//! `owner/repo`, `owner/repo/path/to/skill`, either with `@ref` (a branch or tag), or a
//! `https://github.com/owner/repo[/tree/ref/path]` address. Nothing else is fetched:
//! no other host, no other protocol.
//!
//! The dry run ([`plan_skill_install`]) clones the repository once (`git clone
//! --depth 1`, over HTTPS, with the user's and the system's git configuration switched
//! off, so no hook, credential helper, or filter runs), finds the one folder with a
//! `SKILL.md`, reads that folder into memory, and deletes the clone. The plan shows the
//! commit, the `SKILL.md` text, every file with its size, and the problems the Agent
//! Skills checks find. Applying it ([`apply_skill_install`]) writes exactly those bytes
//! to `~/.agents/skills/<name>` through a partial folder that is renamed into place,
//! then reads every file back. It never replaces anything: when `<name>` exists (a
//! folder, a file, or a link) the step is refused. Nothing from the skill is run,
//! neither while planning nor while installing; sharing it with the agents is the
//! separate `skills link` step.

use std::fmt::Write as _;
use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use yardmaster_core::Agent;

use super::cli::{find, Invocation};
use super::{Applied, Outcome, PlanKind, Planned, WriteReport};
use crate::config::skills::{check_text, name_and_description, valid_name};
use crate::config::ConfigRoots;
use crate::error::{Error, Result};

/// The only host skills are fetched from.
pub(super) const GITHUB: &str = "https://github.com";
/// Most files one skill may have.
const MAX_FILES: usize = 500;
/// Most bytes one file may have.
const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
/// Most bytes one skill may have.
const MAX_TOTAL_BYTES: u64 = 10 * 1024 * 1024;
/// Characters of `SKILL.md` kept for the preview.
const MAX_PREVIEW: usize = 64 * 1024;
/// How deep below the repository root `SKILL.md` files are looked for.
const MAX_DEPTH: usize = 6;
/// Skill folders named in an error that lists the choices.
const MAX_LISTED: usize = 30;

/// A parsed skill source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillSource {
    /// GitHub owner (user or organisation).
    pub owner: String,
    /// Repository name, without `.git`.
    pub repo: String,
    /// The folder inside the repository, or a skill's name (`None`: find it).
    pub path: Option<String>,
    /// Branch or tag (`None`: the default branch).
    pub git_ref: Option<String>,
}

impl SkillSource {
    /// The source written the short way: `owner/repo/path@ref`.
    #[must_use]
    pub fn display(&self) -> String {
        let mut s = format!("{}/{}", self.owner, self.repo);
        if let Some(path) = &self.path {
            s.push('/');
            s.push_str(path);
        }
        if let Some(r) = &self.git_ref {
            s.push('@');
            s.push_str(r);
        }
        s
    }

    pub(super) fn url(&self, base: &str) -> String {
        format!("{base}/{}/{}.git", self.owner, self.repo)
    }
}

/// One file of the skill, as it will be written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillFile {
    /// Path inside the skill folder, with `/` separators.
    pub path: String,
    /// Size in bytes.
    pub bytes: u64,
    /// Marked executable in the repository (written so; never run by Yardmaster).
    pub executable: bool,
}

/// The dry run of installing one skill. Built only by [`plan_skill_install`]; applied
/// only by [`apply_skill_install`].
#[derive(Debug, Clone, Serialize)]
pub struct SkillInstallPlan {
    /// The source as given back in short form.
    pub source: String,
    /// The commit that was read.
    pub commit: String,
    /// The skill's folder inside the repository (`""` for the root).
    pub folder: String,
    /// The installed folder name: the `SKILL.md` name, else the folder name.
    pub name: String,
    /// The `SKILL.md` description.
    pub description: Option<String>,
    /// `SKILL.md`, cut at 64 KiB.
    pub skill_md: String,
    /// `skill_md` was cut.
    pub skill_md_truncated: bool,
    /// Every file, sorted by path.
    pub files: Vec<SkillFile>,
    /// Sum of the file sizes.
    pub total_bytes: u64,
    /// What the Agent Skills checks found in `SKILL.md`.
    pub problems: Vec<String>,
    /// Other skill folders in the repository (install one with `owner/repo/<folder>`).
    pub others: Vec<String>,
    /// `~/.agents/skills/<name>`.
    pub target: PathBuf,
    /// The one step: write, or refused with the reason.
    pub step: Planned,
    #[serde(skip)]
    content: Vec<Content>,
    /// The source with the folder that was found, recorded for updates.
    #[serde(skip)]
    origin: Option<SkillSource>,
}

/// One file's bytes, held between the dry run and the install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Content {
    /// Relative path, checked to be plain components.
    pub(super) rel: PathBuf,
    pub(super) bytes: Vec<u8>,
    pub(super) executable: bool,
}

impl SkillInstallPlan {
    /// The step installs the skill when applied.
    #[must_use]
    pub fn writes(&self) -> bool {
        self.step.kind == PlanKind::Write
    }
}

/// The row label for steps: the shared skills folder, not one agent.
pub(super) fn shared() -> Agent {
    Agent::Other("~/.agents/skills".to_owned())
}

/// Parse a skill source: `owner/repo`, `owner/repo/path`, `…@ref`, or a GitHub URL.
///
/// # Errors
///
/// [`Error::SkillSource`] for anything that is not a GitHub repository written one of
/// these ways, or that has a part outside the allowed characters.
pub fn parse_skill_source(spec: &str) -> Result<SkillSource> {
    let bad = |why: &str| Error::SkillSource(format!("{spec:?}: {why}"));
    let spec_t = spec.trim();
    if spec_t.is_empty() {
        return Err(bad("empty"));
    }
    let lower = spec_t.to_ascii_lowercase();
    let (rest, from_url) = if let Some(r) = lower
        .strip_prefix("https://github.com/")
        .or_else(|| lower.strip_prefix("github.com/"))
    {
        (&spec_t[spec_t.len() - r.len()..], true)
    } else if lower.contains("://") || lower.starts_with("git@") {
        return Err(bad("only GitHub repositories over https are supported"));
    } else {
        (spec_t, false)
    };
    let rest = rest.trim_end_matches('/');
    let (body, mut git_ref) = match rest.rsplit_once('@') {
        Some((body, r)) if body.contains('/') => (body, Some(r.to_owned())),
        Some(_) => return Err(bad("write it as owner/repo@ref")),
        None => (rest, None),
    };
    let mut parts = body.split('/');
    let owner = parts.next().unwrap_or_default().to_owned();
    let repo_raw = parts.next().unwrap_or_default();
    let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw).to_owned();
    let mut segments: Vec<&str> = parts.collect();
    if from_url && segments.first() == Some(&"tree") {
        if segments.len() < 2 {
            return Err(bad("a /tree/ address needs a branch or tag"));
        }
        if git_ref.is_some() {
            return Err(bad("give the branch or tag once"));
        }
        git_ref = Some(segments[1].to_owned());
        segments.drain(..2);
    }
    if !valid_owner(&owner) {
        return Err(bad("the owner is not a GitHub user or organisation name"));
    }
    if !valid_repo(&repo) {
        return Err(bad("the repository name is not valid"));
    }
    if let Some(seg) = segments.iter().find(|s| !valid_segment(s)) {
        return Err(bad(&format!("{seg:?} is not a valid folder name")));
    }
    if let Some(r) = &git_ref {
        if !valid_ref(r) {
            return Err(bad("the branch or tag name is not valid"));
        }
    }
    Ok(SkillSource {
        owner,
        repo,
        path: (!segments.is_empty()).then(|| segments.join("/")),
        git_ref,
    })
}

fn valid_owner(s: &str) -> bool {
    (1..=39).contains(&s.len())
        && !s.starts_with('-')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn valid_repo(s: &str) -> bool {
    (1..=100).contains(&s.len())
        && s != "."
        && s != ".."
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

fn valid_segment(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.starts_with('-')
        && s.len() <= 255
        && !s
            .chars()
            .any(|c| c.is_control() || "\\:*?\"<>|".contains(c))
}

/// A branch or tag name: no option look-alike, no `..`, characters git allows and a
/// shell never needs quoting for.
fn valid_ref(s: &str) -> bool {
    (1..=200).contains(&s.len())
        && !s.starts_with(['-', '/', '.'])
        && !s.ends_with(['/', '.'])
        && !s.to_ascii_lowercase().ends_with(".lock")
        && !s.contains("..")
        && !s.contains("//")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./+".contains(c))
}

/// Plan installing the skill `spec` into `~/.agents/skills`: fetch it, read it, and
/// say what would be written. Writes nothing outside a temporary folder that is removed
/// before returning.
///
/// # Errors
///
/// [`Error::SkillSource`] when the source cannot be parsed, `git` is missing, the
/// clone fails, or the repository does not narrow down to exactly one skill.
pub fn plan_skill_install(roots: &ConfigRoots, spec: &str) -> Result<SkillInstallPlan> {
    let source = parse_skill_source(spec)?;
    let git = find("git", &roots.home)
        .ok_or_else(|| Error::SkillSource("git is not installed (it fetches the skill)".into()))?;
    plan_from(roots, &source, &git, GITHUB)
}

pub(super) fn plan_from(
    roots: &ConfigRoots,
    source: &SkillSource,
    git: &Path,
    base: &str,
) -> Result<SkillInstallPlan> {
    let scratch = Scratch::new()?;
    let checkout = scratch.0.join("repo");
    let commit = fetch(source, git, base, &scratch.0, &checkout)?;
    let found = skill_folders(&checkout);
    let folder = choose(source, &checkout, &found)?;
    let others: Vec<String> = found
        .iter()
        .filter(|f| **f != folder)
        .take(MAX_LISTED)
        .map(|f| slash(f))
        .collect();
    let read = read_folder(&checkout.join(&folder));
    drop(scratch);

    let folder_name = folder
        .file_name()
        .map_or_else(|| source.repo.clone(), |n| n.to_string_lossy().into_owned());
    let mut plan = SkillInstallPlan {
        source: source.display(),
        commit,
        folder: slash(&folder),
        name: folder_name.clone(),
        description: None,
        skill_md: String::new(),
        skill_md_truncated: false,
        files: Vec::new(),
        total_bytes: 0,
        problems: Vec::new(),
        others,
        target: PathBuf::new(),
        step: Planned::new(&shared(), &folder_name, PlanKind::Refuse, ""),
        content: Vec::new(),
        origin: None,
    };
    let content = match read {
        Ok(content) => content,
        Err(why) => {
            plan.step.detail = why;
            return Ok(plan);
        }
    };
    plan.files = content
        .iter()
        .map(|c| SkillFile {
            path: slash(&c.rel),
            bytes: c.bytes.len() as u64,
            executable: c.executable,
        })
        .collect();
    plan.total_bytes = plan.files.iter().map(|f| f.bytes).sum();
    let Some(md) = content.iter().find(|c| c.rel == Path::new("SKILL.md")) else {
        plan.step.detail = "SKILL.md is not a plain file".into();
        return Ok(plan);
    };
    let Ok(text) = std::str::from_utf8(&md.bytes) else {
        plan.step.detail = "SKILL.md is not UTF-8 text".into();
        return Ok(plan);
    };
    let (fm_name, description) = name_and_description(text);
    plan.description = description;
    plan.skill_md_truncated = text.chars().count() > MAX_PREVIEW;
    plan.skill_md = text.chars().take(MAX_PREVIEW).collect();
    plan.name = match fm_name {
        Some(n) if valid_name(&n) => n,
        _ => folder_name,
    };
    plan.step.item.clone_from(&plan.name);
    plan.problems = check_text(&plan.name, text)
        .into_iter()
        .map(|(_, message)| message)
        .collect();
    plan.content = content;
    plan.origin = Some(exact(source, &folder));

    if !valid_name(&plan.name) {
        plan.step.detail = format!(
            "{:?} is not a valid skill name (lowercase letters, digits, hyphens)",
            plan.name
        );
        return Ok(plan);
    }
    let Some(dir) = roots.skills.clone() else {
        plan.step.detail = "no home folder to install into".into();
        return Ok(plan);
    };
    plan.target = dir.join(&plan.name);
    if fs::symlink_metadata(&plan.target).is_ok() {
        plan.step.detail = format!(
            "{} already exists; Yardmaster never replaces a skill (remove or rename it first)",
            plan.target.display()
        );
        return Ok(plan);
    }
    plan.step.kind = PlanKind::Write;
    plan.step.detail = format!(
        "write {} file(s), {} bytes, to {}",
        plan.files.len(),
        plan.total_bytes,
        plan.target.display()
    );
    Ok(plan)
}

/// `source` naming the folder that was found, so an update reads the same one.
fn exact(source: &SkillSource, folder: &Path) -> SkillSource {
    SkillSource {
        path: (!folder.as_os_str().is_empty()).then(|| slash(folder)),
        ..source.clone()
    }
}

/// A temporary folder, removed with everything in it when dropped.
pub(super) struct Scratch(pub(super) PathBuf);

impl Scratch {
    pub(super) fn new() -> Result<Self> {
        // The clock is only microsecond-precise on macOS: a counter keeps two scratch
        // folders made in the same instant apart.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "yardmaster-skill-{}-{nanos}-{seq}",
            std::process::id()
        ));
        fs::create_dir(&dir)
            .map_err(|e| Error::SkillSource(format!("cannot create a temporary folder: {e}")))?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Clone `source` into `checkout` and return its commit. Only the protocol of `base`
/// is allowed, and git runs without the user's or the system's configuration, without
/// a terminal prompt, and without hooks.
pub(super) fn fetch(
    source: &SkillSource,
    git: &Path,
    base: &str,
    scratch: &Path,
    checkout: &Path,
) -> Result<String> {
    fetch_as(source, git, base, scratch, checkout, Depth::Files)
}

/// What a clone brings: the files, or only commits and folder listings (enough for
/// the tree hash an update check compares).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Depth {
    Files,
    TreesOnly,
}

/// The environment every git run gets: no user or system configuration, no prompt,
/// no hook template, nothing pointing at another repository.
pub(super) fn git_env() -> Vec<(String, Option<PathBuf>)> {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    vec![
        ("GIT_CONFIG_NOSYSTEM".to_owned(), Some(PathBuf::from("1"))),
        ("GIT_CONFIG_GLOBAL".to_owned(), Some(PathBuf::from(null))),
        ("GIT_CONFIG_PARAMETERS".to_owned(), None),
        ("GIT_CONFIG_COUNT".to_owned(), None),
        ("GIT_SSH_COMMAND".to_owned(), None),
        ("GIT_PROXY_COMMAND".to_owned(), None),
        ("GIT_TERMINAL_PROMPT".to_owned(), Some(PathBuf::from("0"))),
        ("GIT_LFS_SKIP_SMUDGE".to_owned(), Some(PathBuf::from("1"))),
        ("GIT_ASKPASS".to_owned(), None),
        ("SSH_ASKPASS".to_owned(), None),
        ("GIT_DIR".to_owned(), None),
        ("GIT_WORK_TREE".to_owned(), None),
        ("GIT_TEMPLATE_DIR".to_owned(), None),
    ]
}

pub(super) fn fetch_as(
    source: &SkillSource,
    git: &Path,
    base: &str,
    scratch: &Path,
    checkout: &Path,
    depth: Depth,
) -> Result<String> {
    let scheme = base.split("://").next().unwrap_or("https");
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let env = git_env();
    let mut args: Vec<String> = [
        "-c",
        "protocol.allow=never",
        "-c",
        &format!("protocol.{scheme}.allow=always"),
        "-c",
        &format!("core.hooksPath={null}"),
        "-c",
        "core.fsmonitor=false",
        "clone",
        "--quiet",
        "--depth",
        "1",
        "--no-tags",
        "--single-branch",
        "--no-recurse-submodules",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    if cfg!(windows) {
        // `GIT_CONFIG_NOSYSTEM` also drops Git for Windows' own system config, which is
        // where its TLS backend and CA bundle are set. Name the backend here instead
        // (the Windows certificate store), so HTTPS clones work while the user's and
        // the system's configuration, hooks and credential helpers stay off.
        if let Some(at) = args.iter().position(|a| a == "clone") {
            args.splice(
                at..at,
                ["-c".to_owned(), "http.sslBackend=schannel".to_owned()],
            );
        }
    }
    if depth == Depth::TreesOnly {
        args.push("--filter=blob:none".into());
        args.push("--no-checkout".into());
    }
    if let Some(r) = &source.git_ref {
        args.push("--branch".into());
        args.push(r.clone());
    }
    args.push("--".into());
    args.push(source.url(base));
    args.push(checkout.to_string_lossy().into_owned());
    let clone = Invocation {
        program: git.to_path_buf(),
        args,
        env: env.clone(),
        cwd: scratch.to_path_buf(),
    };
    clone
        .run()
        .map_err(|e| Error::SkillSource(format!("cannot fetch {}: {e}", source.display())))?;
    let rev = Invocation {
        program: git.to_path_buf(),
        args: vec!["rev-parse".into(), "HEAD".into()],
        env,
        cwd: checkout.to_path_buf(),
    };
    let commit = rev
        .run()
        .map_err(|e| Error::SkillSource(format!("cannot read the commit: {e}")))?;
    let commit = commit.trim().to_owned();
    if commit.len() < 40 || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::SkillSource("cannot read the commit".into()));
    }
    Ok(commit)
}

/// Folders (relative to the checkout, `""` for the root) that hold a plain `SKILL.md`,
/// sorted. `.git` and links are not entered.
pub(super) fn skill_folders(checkout: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(PathBuf::new(), 0usize)];
    while let Some((rel, depth)) = stack.pop() {
        let dir = checkout.join(&rel);
        if fs::symlink_metadata(dir.join("SKILL.md")).is_ok_and(|m| m.is_file()) {
            out.push(rel.clone());
        }
        if depth >= MAX_DEPTH {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name == ".git" || name == "node_modules" {
                continue;
            }
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push((rel.join(name), depth + 1));
            }
        }
    }
    out.sort();
    out
}

/// The one skill folder `source` means.
pub(super) fn choose(source: &SkillSource, checkout: &Path, found: &[PathBuf]) -> Result<PathBuf> {
    let listing = |folders: &[&PathBuf]| {
        let mut names: Vec<String> = folders.iter().take(MAX_LISTED).map(|f| slash(f)).collect();
        if folders.len() > MAX_LISTED {
            names.push(format!("… {} more", folders.len() - MAX_LISTED));
        }
        names.join(", ")
    };
    let all: Vec<&PathBuf> = found.iter().collect();
    let Some(path) = &source.path else {
        return match found {
            [] => Err(Error::SkillSource(format!(
                "{} has no SKILL.md",
                source.display()
            ))),
            [one] => Ok(one.clone()),
            _ if found.first().is_some_and(|f| f.as_os_str().is_empty()) => Ok(PathBuf::new()),
            _ => Err(Error::SkillSource(format!(
                "{} has {} skills; name one as {}/{}/<folder>: {}",
                source.display(),
                found.len(),
                source.owner,
                source.repo,
                listing(&all)
            ))),
        };
    };
    let exact = PathBuf::from(path);
    if found.contains(&exact) {
        return Ok(exact);
    }
    let matches: Vec<&PathBuf> = found
        .iter()
        .filter(|f| {
            f.file_name().is_some_and(|n| n == path.as_str())
                || fs::read_to_string(checkout.join(f).join("SKILL.md"))
                    .ok()
                    .and_then(|t| name_and_description(&t).0)
                    .is_some_and(|n| n == *path)
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok((*one).clone()),
        [] if found.is_empty() => Err(Error::SkillSource(format!(
            "{} has no SKILL.md",
            source.display()
        ))),
        [] => Err(Error::SkillSource(format!(
            "no skill {path:?} in {}/{}; it has: {}",
            source.owner,
            source.repo,
            listing(&all)
        ))),
        _ => Err(Error::SkillSource(format!(
            "{path:?} matches {} skills; name the folder: {}",
            matches.len(),
            listing(&matches)
        ))),
    }
}

/// Every file under `dir`, read into memory. `Err` says why the skill cannot be
/// installed: a link, a special file, or more than the limits allow.
pub(super) fn read_folder(dir: &Path) -> std::result::Result<Vec<Content>, String> {
    let mut out = Vec::new();
    let mut total = 0u64;
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let entries = fs::read_dir(dir.join(&rel)).map_err(|e| format!("cannot read: {e}"))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("cannot read: {e}"))?;
            let name = entry.file_name();
            if rel.as_os_str().is_empty() && name == ".git" {
                continue;
            }
            let child = rel.join(&name);
            let meta = fs::symlink_metadata(entry.path())
                .map_err(|e| format!("cannot read {}: {e}", slash(&child)))?;
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "{} is a symbolic link; Yardmaster installs plain files only",
                    slash(&child)
                ));
            }
            if meta.is_dir() {
                stack.push(child);
                continue;
            }
            if !meta.is_file() {
                return Err(format!("{} is not a plain file", slash(&child)));
            }
            if meta.len() > MAX_FILE_BYTES {
                return Err(format!(
                    "{} is larger than {} MB",
                    slash(&child),
                    MAX_FILE_BYTES / 1024 / 1024
                ));
            }
            total += meta.len();
            if total > MAX_TOTAL_BYTES {
                return Err(format!(
                    "the skill is larger than {} MB",
                    MAX_TOTAL_BYTES / 1024 / 1024
                ));
            }
            if out.len() >= MAX_FILES {
                return Err(format!("the skill has more than {MAX_FILES} files"));
            }
            let bytes = fs::read(entry.path())
                .map_err(|e| format!("cannot read {}: {e}", slash(&child)))?;
            out.push(Content {
                rel: child,
                bytes,
                executable: executable(&meta),
            });
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

#[cfg(unix)]
fn executable(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_meta: &fs::Metadata) -> bool {
    false
}

/// A relative path with `/` separators.
pub(super) fn slash(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Install the planned skill: re-check that nothing is at the target, write the files
/// into a partial folder next to it, rename that into place, and read every file back.
/// A refused plan is reported as refused and writes nothing.
///
/// `data` is Yardmaster's data folder: an installed skill's source, commit, and tree
/// hash are recorded there (`skill-sources.json`) so it can be updated later. `None`
/// records nothing.
#[must_use]
pub fn apply_skill_install(plan: &SkillInstallPlan, data: Option<&Path>) -> WriteReport {
    let step = &plan.step;
    let mut row = if step.kind == PlanKind::Write {
        install(plan)
    } else {
        step.carried()
    };
    if row.outcome == Outcome::Done {
        if let (Some(data), Some(origin)) = (data, &plan.origin) {
            let recorded = super::update::record_origin(
                data,
                &plan.name,
                &origin.display(),
                &plan.commit,
                &super::update::tree_hash(&plan.content),
            );
            if let Err(why) = recorded {
                let _ = write!(row.detail, "; its source was not recorded ({why})");
            }
        }
    }
    WriteReport { results: vec![row] }
}

fn install(plan: &SkillInstallPlan) -> Applied {
    let step = &plan.step;
    let target = &plan.target;
    let (Some(dir), Some(_)) = (target.parent(), target.file_name()) else {
        return step.applied(Outcome::Refused, "no target folder");
    };
    if fs::symlink_metadata(target).is_ok() {
        return step.applied(
            Outcome::Refused,
            format!(
                "{} appeared after the dry run; left as it is",
                target.display()
            ),
        );
    }
    if let Err(e) = fs::create_dir_all(dir) {
        return step.applied(
            Outcome::Failed,
            format!("cannot create {}: {e}", dir.display()),
        );
    }
    let partial =
        crate::fsutil::unique_temp_path(dir, &format!("{}.yardmaster-partial", plan.name));
    if let Err(e) = fs::create_dir(&partial) {
        return step.applied(
            Outcome::Failed,
            format!("cannot create {}: {e}", partial.display()),
        );
    }
    if let Err(why) = write_all(&partial, &plan.content) {
        let _ = fs::remove_dir_all(&partial);
        return step.applied(Outcome::Failed, why);
    }
    // Checked again right before the rename: a folder that appeared meanwhile stays.
    if fs::symlink_metadata(target).is_ok() {
        let _ = fs::remove_dir_all(&partial);
        return step.applied(
            Outcome::Refused,
            format!(
                "{} appeared while installing; left as it is",
                target.display()
            ),
        );
    }
    if let Err(e) = fs::rename(&partial, target) {
        let _ = fs::remove_dir_all(&partial);
        return step.applied(
            Outcome::Failed,
            format!("cannot move into {}: {e}", target.display()),
        );
    }
    match verify(target, &plan.content) {
        Ok(()) => step.applied(
            Outcome::Done,
            format!(
                "installed {} file(s) to {} from {} at {}",
                plan.content.len(),
                target.display(),
                plan.source,
                &plan.commit[..plan.commit.len().min(12)]
            ),
        ),
        Err(why) => step.applied(
            Outcome::Failed,
            format!("written to {} but not verified: {why}", target.display()),
        ),
    }
}

pub(super) fn write_all(root: &Path, content: &[Content]) -> std::result::Result<(), String> {
    for c in content {
        if c.rel
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(format!("unexpected path {}", c.rel.display()));
        }
        let path = root.join(&c.rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        file.write_all(&c.bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        set_mode(&path, c.executable)
            .map_err(|e| format!("cannot set mode of {}: {e}", path.display()))?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, executable: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(
        path,
        fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }),
    )
}

#[cfg(not(unix))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "same signature as the Unix version, which can fail"
)]
fn set_mode(_path: &Path, _executable: bool) -> std::io::Result<()> {
    Ok(())
}

/// Every planned file reads back with the planned bytes, and nothing else is there.
pub(super) fn verify(target: &Path, content: &[Content]) -> std::result::Result<(), String> {
    for c in content {
        match fs::read(target.join(&c.rel)) {
            Ok(bytes) if bytes == c.bytes => {}
            Ok(_) => return Err(format!("{} differs", slash(&c.rel))),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(format!("{} is missing", slash(&c.rel)));
            }
            Err(e) => return Err(format!("{}: {e}", slash(&c.rel))),
        }
    }
    let on_disk = read_folder(target)?;
    if on_disk.len() != content.len() {
        return Err(format!(
            "{} file(s) on disk, {} planned",
            on_disk.len(),
            content.len()
        ));
    }
    Ok(())
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::process::Command;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "yardmaster-write-install-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn git() -> PathBuf {
        find("git", Path::new("/nonexistent")).expect("git for tests")
    }

    fn run_git(dir: &Path, args: &[&str]) {
        let status = Command::new(git())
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
        assert!(status.status.success(), "{status:?}");
    }

    fn skill_md(name: &str) -> String {
        format!(
            "---\nname: {name}\ndescription: Does {name} things. Use when asked.\n---\n# {name}\n"
        )
    }

    /// A local repository `<base>/acme/<repo>.git` with `files`, committed on `main`.
    fn repo(base: &Path, repo: &str, files: &[(&str, &str)]) {
        let work = base.join(format!("work-{repo}"));
        fs::create_dir_all(&work).unwrap();
        for (path, text) in files {
            let file = work.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
        }
        run_git(&work, &["init", "--quiet", "--initial-branch=main"]);
        run_git(&work, &["add", "-A"]);
        run_git(&work, &["commit", "--quiet", "-m", "init"]);
        run_git(&work, &["tag", "v1"]);
        let remote = base.join("acme").join(format!("{repo}.git"));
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
    }

    fn base_url(base: &Path) -> String {
        format!("file://{}", base.display())
    }

    #[test]
    fn parses_sources() {
        let s = parse_skill_source("anthropics/skills").unwrap();
        assert_eq!(
            (s.owner.as_str(), s.repo.as_str()),
            ("anthropics", "skills")
        );
        assert_eq!((s.path, s.git_ref), (None, None));
        let s = parse_skill_source("acme/kit/skills/pdf@v1.2").unwrap();
        assert_eq!(s.path.as_deref(), Some("skills/pdf"));
        assert_eq!(s.git_ref.as_deref(), Some("v1.2"));
        assert_eq!(s.display(), "acme/kit/skills/pdf@v1.2");
        let s = parse_skill_source("https://github.com/acme/kit/tree/main/skills/pdf").unwrap();
        assert_eq!(s.git_ref.as_deref(), Some("main"));
        assert_eq!(s.path.as_deref(), Some("skills/pdf"));
        let s = parse_skill_source("github.com/acme/kit.git/").unwrap();
        assert_eq!(s.repo, "kit");
        assert_eq!(s.path, None);

        for bad in [
            "",
            "acme",
            "https://gitlab.com/acme/kit",
            "http://github.com/acme/kit",
            "git@github.com:acme/kit.git",
            "file:///tmp/x",
            "acme/kit/../etc",
            "acme/kit@--upload-pack=x",
            "acme/kit@a..b",
            "-acme/kit",
            "acme/-kit",
            "acme/kit/-x",
            "ac me/kit",
            "acme@main",
        ] {
            assert!(parse_skill_source(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn installs_a_single_skill_and_never_replaces() {
        let base = temp("single");
        repo(
            &base,
            "one",
            &[
                ("SKILL.md", &skill_md("tidy")),
                ("scripts/run.sh", "echo hi\n"),
            ],
        );
        let home = base.join("home");
        fs::create_dir_all(&home).unwrap();
        let roots = ConfigRoots::under(&home);
        let source = parse_skill_source("acme/one").unwrap();
        let plan = plan_from(&roots, &source, &git(), &base_url(&base)).unwrap();
        assert!(plan.writes(), "{:?}", plan.step);
        assert_eq!(plan.name, "tidy");
        assert_eq!(plan.folder, "");
        assert_eq!(plan.commit.len(), 40);
        assert_eq!(
            plan.files
                .iter()
                .map(|f| f.path.as_str())
                .collect::<Vec<_>>(),
            ["SKILL.md", "scripts/run.sh"]
        );
        assert!(plan.skill_md.contains("# tidy"));
        assert_eq!(
            plan.description.as_deref(),
            Some("Does tidy things. Use when asked.")
        );
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        // The clone is gone; nothing was written yet.
        assert!(!home.join(".agents/skills/tidy").exists());

        let report = apply_skill_install(&plan, None);
        assert_eq!(report.done(), 1, "{report:?}");
        let target = home.join(".agents/skills/tidy");
        assert_eq!(
            fs::read_to_string(target.join("SKILL.md")).unwrap(),
            skill_md("tidy")
        );
        assert!(!target.join(".git").exists());
        let leftovers: Vec<_> = fs::read_dir(home.join(".agents/skills"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");

        // A second plan is refused; applying the first again is refused by the re-check.
        let again = plan_from(&roots, &source, &git(), &base_url(&base)).unwrap();
        assert_eq!(again.step.kind, PlanKind::Refuse);
        assert!(again.step.detail.contains("already exists"));
        let report = apply_skill_install(&plan, None);
        assert_eq!(report.results[0].outcome, Outcome::Refused);
        assert_eq!(
            fs::read_to_string(target.join("SKILL.md")).unwrap(),
            skill_md("tidy")
        );
    }

    #[test]
    fn picks_one_skill_from_a_collection() {
        let base = temp("many");
        repo(
            &base,
            "kit",
            &[
                ("README.md", "kit\n"),
                ("skills/pdf/SKILL.md", &skill_md("pdf")),
                ("skills/pdf/ref.md", "ref\n"),
                ("skills/docx/SKILL.md", &skill_md("docx")),
            ],
        );
        let home = base.join("home");
        let roots = ConfigRoots::under(&home);
        let url = base_url(&base);

        let err = plan_from(
            &roots,
            &parse_skill_source("acme/kit").unwrap(),
            &git(),
            &url,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("2 skills") && err.contains("skills/docx"),
            "{err}"
        );

        for spec in ["acme/kit/skills/pdf", "acme/kit/pdf", "acme/kit/pdf@v1"] {
            let plan = plan_from(&roots, &parse_skill_source(spec).unwrap(), &git(), &url).unwrap();
            assert_eq!(plan.folder, "skills/pdf", "{spec}");
            assert_eq!(plan.files.len(), 2);
            assert_eq!(plan.others, ["skills/docx"]);
        }

        let err = plan_from(
            &roots,
            &parse_skill_source("acme/kit/xlsx").unwrap(),
            &git(),
            &url,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("no skill \"xlsx\""), "{err}");
        let err = plan_from(
            &roots,
            &parse_skill_source("acme/kit@nope").unwrap(),
            &git(),
            &url,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("cannot fetch"), "{err}");
        let err = plan_from(
            &roots,
            &parse_skill_source("acme/missing").unwrap(),
            &git(),
            &url,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("cannot fetch"), "{err}");
    }

    #[test]
    fn refuses_links_and_reports_problems() {
        let base = temp("links");
        let work = base.join("work-l");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("SKILL.md"), "no front matter\n").unwrap();
        std::os::unix::fs::symlink("/etc/hosts", work.join("hosts")).unwrap();
        run_git(&work, &["init", "--quiet", "--initial-branch=main"]);
        run_git(&work, &["add", "-A"]);
        run_git(&work, &["commit", "--quiet", "-m", "init"]);
        fs::create_dir_all(base.join("acme")).unwrap();
        run_git(
            &base,
            &[
                "clone",
                "--quiet",
                "--bare",
                work.to_str().unwrap(),
                "acme/l.git",
            ],
        );
        let roots = ConfigRoots::under(base.join("home"));
        let plan = plan_from(
            &roots,
            &parse_skill_source("acme/l").unwrap(),
            &git(),
            &base_url(&base),
        )
        .unwrap();
        assert_eq!(plan.step.kind, PlanKind::Refuse);
        assert!(
            plan.step.detail.contains("symbolic link"),
            "{}",
            plan.step.detail
        );
        let report = apply_skill_install(&plan, None);
        assert_eq!(report.results[0].outcome, Outcome::Refused);
        assert!(!base.join("home/.agents").exists());

        let content = vec![Content {
            rel: PathBuf::from("SKILL.md"),
            bytes: b"x".to_vec(),
            executable: false,
        }];
        let dir = temp("verify");
        write_all(&dir, &content).unwrap();
        assert!(verify(&dir, &content).is_ok());
        fs::write(dir.join("extra"), "x").unwrap();
        assert!(verify(&dir, &content).is_err());
    }
}
