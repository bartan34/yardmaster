//! Share skills from `~/.agents/skills` with each tool, as symbolic links.
//!
//! | Agent | Link (user level) |
//! |---|---|
//! | Claude Code | `<claude>/skills/<name>` (`$CLAUDE_CONFIG_DIR` or `~/.claude`) |
//! | Codex | `<codex>/skills/<name>` (`$CODEX_HOME` or `~/.codex`) |
//! | Cursor | `~/.cursor/skills/<name>` |
//! | Antigravity (the Gemini app's agent, `agy`) | `~/.gemini/config/skills/<name>` |
//! | Gemini CLI, OpenCode, Pi, Qwen Code, Kimi Code | none: each reads `~/.agents/skills` itself |
//!
//! A link is absolute (`~/.claude/skills/x -> /Users/me/.agents/skills/x`), the shape
//! `npx skills` makes. It is created only where nothing exists: a real folder, a file,
//! or a link to somewhere else stays as it is and the step is refused. Unlinking
//! removes only a link that points directly into `~/.agents/skills`, never a folder and
//! never the canonical copy. An installed agent's `skills/` folder is created when it
//! is missing. On Windows a link needs Developer Mode (or administrator rights); when
//! it cannot be made the step fails, and nothing is copied instead.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use yardmaster_core::Agent;

use super::{is_dir, Applied, Outcome, PlanKind, Planned, WriteReport};
use crate::config::skills::list_skills;
use crate::config::ConfigRoots;
use crate::error::{Error, Result};

/// The agents that get links, in the order steps are listed.
const HOSTS: [Agent; 4] = [
    Agent::ClaudeCode,
    Agent::Codex,
    Agent::Cursor,
    Agent::Antigravity,
];

/// The dry run of linking or unlinking skills. Built only by [`plan_skill_links`] or
/// [`plan_skill_unlinks`]; applied only by [`apply_skill_links`].
#[derive(Debug, Clone, Serialize)]
pub struct SkillLinkPlan {
    steps: Vec<Planned>,
    #[serde(skip)]
    ops: Vec<Option<LinkOp>>,
}

/// One link to make or remove.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LinkOp {
    /// Remove the link instead of making it.
    remove: bool,
    /// `<agent root>/skills/<name>`.
    link: PathBuf,
    /// `~/.agents/skills/<name>`.
    target: PathBuf,
    /// `~/.agents/skills`.
    canonical_dir: PathBuf,
    /// The agent's own folder (`~/.codex`), which must exist.
    host_root: PathBuf,
}

impl SkillLinkPlan {
    /// One step per skill and agent, skill by skill.
    #[must_use]
    pub fn steps(&self) -> &[Planned] {
        &self.steps
    }

    /// How many steps make or remove a link.
    #[must_use]
    pub fn writes(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| s.kind == PlanKind::Write)
            .count()
    }
}

/// Plan linking the skills `names` (every skill in `~/.agents/skills` when empty) into
/// the agents `to` (when empty: every agent that already has a user-level skills
/// folder). Writes nothing.
///
/// # Errors
///
/// [`Error::UnknownSkill`] when a name is not a skill in `~/.agents/skills`.
pub fn plan_skill_links(
    roots: &ConfigRoots,
    names: &[String],
    to: &[Agent],
) -> Result<SkillLinkPlan> {
    let canonical_dir = roots.skills.clone().unwrap_or_default();
    let canonical: BTreeMap<String, PathBuf> = list_skills(&canonical_dir).into_iter().collect();
    let names = if names.is_empty() {
        canonical.keys().cloned().collect()
    } else {
        let names = dedup(names);
        if let Some(missing) = names.iter().find(|n| !canonical.contains_key(*n)) {
            return Err(Error::UnknownSkill(missing.clone()));
        }
        names
    };
    let agents = targets(roots, to);
    let mut plan = SkillLinkPlan {
        steps: Vec::new(),
        ops: Vec::new(),
    };
    for name in &names {
        let target = canonical_dir.join(name);
        for agent in &agents {
            let (step, op) = link_step(roots, agent, name, &canonical_dir, &target);
            plan.steps.push(step);
            plan.ops.push(op);
        }
    }
    Ok(plan)
}

/// Plan removing the links `names` (every skill in `~/.agents/skills` when empty) from
/// the agents `from` (when empty: every agent that has a user-level skills folder).
/// Only links into `~/.agents/skills` are removed. Writes nothing.
///
/// # Errors
///
/// [`Error::UnknownSkill`] when a name is not a plain folder name.
pub fn plan_skill_unlinks(
    roots: &ConfigRoots,
    names: &[String],
    from: &[Agent],
) -> Result<SkillLinkPlan> {
    let canonical_dir = roots.skills.clone().unwrap_or_default();
    let agents = targets(roots, from);
    let names = if names.is_empty() {
        let mut set: BTreeSet<String> = list_skills(&canonical_dir)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        for agent in &agents {
            if let Some(skills_dir) = host_root(roots, agent).map(|r| r.join("skills")) {
                if let Ok(entries) = fs::read_dir(&skills_dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        let is_link =
                            fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink());
                        if is_link && points_into(&path, &canonical_dir) {
                            if let Some(name) = entry.file_name().to_str().filter(|n| plain_name(n))
                            {
                                set.insert(name.to_owned());
                            }
                        }
                    }
                }
            }
        }
        set.into_iter().collect()
    } else {
        let names = dedup(names);
        if let Some(bad) = names.iter().find(|n| !plain_name(n)) {
            return Err(Error::UnknownSkill(bad.clone()));
        }
        names
    };
    let mut plan = SkillLinkPlan {
        steps: Vec::new(),
        ops: Vec::new(),
    };
    for name in &names {
        for agent in &agents {
            let (step, op) = unlink_step(roots, agent, name, &canonical_dir);
            plan.steps.push(step);
            plan.ops.push(op);
        }
    }
    Ok(plan)
}

/// Apply a plan: re-check each step on disk, make or remove the link, and check the
/// result. Steps that were not writes are reported as they were planned.
#[must_use]
pub fn apply_skill_links(plan: &SkillLinkPlan) -> WriteReport {
    let results = plan
        .steps
        .iter()
        .zip(&plan.ops)
        .map(|(step, op)| match op {
            Some(op) if step.kind == PlanKind::Write => {
                if op.remove {
                    remove(step, op)
                } else {
                    create(step, op)
                }
            }
            _ => step.carried(),
        })
        .collect();
    WriteReport { results }
}

fn dedup(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        if !out.contains(name) {
            out.push(name.clone());
        }
    }
    out
}

/// The agents asked for, or every host with a user-level skills folder.
fn targets(roots: &ConfigRoots, asked: &[Agent]) -> Vec<Agent> {
    if asked.is_empty() {
        HOSTS
            .into_iter()
            .filter(|a| host_root(roots, a).is_some_and(|r| r.join("skills").is_dir()))
            .collect()
    } else {
        dedup_agents(asked)
    }
}

fn dedup_agents(agents: &[Agent]) -> Vec<Agent> {
    let mut out: Vec<Agent> = Vec::new();
    for agent in agents {
        if !out.contains(agent) {
            out.push(agent.clone());
        }
    }
    out
}

/// Agents that load `~/.agents/skills` without a link.
fn reads_canonical(agent: &Agent) -> bool {
    matches!(
        agent,
        Agent::GeminiCli | Agent::OpenCode | Agent::Pi | Agent::QwenCode | Agent::KimiCode
    )
}

/// The agent's own folder, for the agents that get links.
fn host_root(roots: &ConfigRoots, agent: &Agent) -> Option<PathBuf> {
    match agent {
        Agent::ClaudeCode => roots.claude.clone(),
        Agent::Codex => roots.codex.clone(),
        Agent::Cursor => roots.cursor.clone(),
        Agent::Antigravity => roots.antigravity_config.clone(),
        _ => None,
    }
}

/// A single folder name: no separators, not `.` or `..`, not hidden.
fn plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(_)))
        && parts.next().is_none()
        && !name.contains(['/', '\\'])
        && !name.starts_with('.')
}

/// Where the agent's link for `name` goes, or the refusal when there is none.
fn host_link(
    roots: &ConfigRoots,
    agent: &Agent,
    name: &str,
) -> std::result::Result<(PathBuf, PathBuf), Planned> {
    let Some(root) = host_root(roots, agent) else {
        let (kind, why) = if reads_canonical(agent) {
            (
                PlanKind::Skip,
                format!("{} reads ~/.agents/skills itself", agent.label()),
            )
        } else {
            (
                PlanKind::Refuse,
                format!("{} has no skills folder Yardmaster knows", agent.label()),
            )
        };
        return Err(Planned::new(agent, name, kind, why));
    };
    if !is_dir(Some(&root)) {
        return Err(Planned::new(
            agent,
            name,
            PlanKind::Refuse,
            format!("{} is not installed here", agent.label()),
        ));
    }
    let link = root.join("skills").join(name);
    Ok((root, link))
}

fn link_step(
    roots: &ConfigRoots,
    agent: &Agent,
    name: &str,
    canonical_dir: &Path,
    target: &Path,
) -> (Planned, Option<LinkOp>) {
    let (root, link) = match host_link(roots, agent, name) {
        Ok(found) => found,
        Err(step) => return (step, None),
    };
    let planned = |kind: PlanKind, detail: String| (Planned::new(agent, name, kind, detail), None);
    match fs::symlink_metadata(&link) {
        Err(e) if e.kind() == ErrorKind::NotFound => (
            Planned::new(
                agent,
                name,
                PlanKind::Write,
                format!("link {} → {}", link.display(), target.display()),
            ),
            Some(LinkOp {
                remove: false,
                link,
                target: target.to_path_buf(),
                canonical_dir: canonical_dir.to_path_buf(),
                host_root: root,
            }),
        ),
        Err(e) => planned(
            PlanKind::Refuse,
            format!("cannot look at {}: {e}", link.display()),
        ),
        Ok(meta) if meta.file_type().is_symlink() => {
            if resolves_to(&link, target) {
                planned(PlanKind::Skip, "already linked".to_owned())
            } else {
                planned(
                    PlanKind::Refuse,
                    format!(
                        "{} is a link to somewhere else; it stays as it is",
                        link.display()
                    ),
                )
            }
        }
        Ok(meta) if meta.is_dir() => planned(
            PlanKind::Refuse,
            format!(
                "{} is a separate folder; Yardmaster does not replace folders",
                link.display()
            ),
        ),
        Ok(_) => planned(
            PlanKind::Refuse,
            format!("{} is a file; it stays as it is", link.display()),
        ),
    }
}

fn unlink_step(
    roots: &ConfigRoots,
    agent: &Agent,
    name: &str,
    canonical_dir: &Path,
) -> (Planned, Option<LinkOp>) {
    if reads_canonical(agent) {
        let why = format!(
            "{} reads ~/.agents/skills itself; there is no link to remove",
            agent.label()
        );
        return (Planned::new(agent, name, PlanKind::Refuse, why), None);
    }
    let (root, link) = match host_link(roots, agent, name) {
        Ok(found) => found,
        Err(step) => return (step, None),
    };
    let planned = |kind: PlanKind, detail: String| (Planned::new(agent, name, kind, detail), None);
    match fs::symlink_metadata(&link) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            planned(PlanKind::Skip, "not linked".to_owned())
        }
        Err(e) => planned(
            PlanKind::Refuse,
            format!("cannot look at {}: {e}", link.display()),
        ),
        Ok(meta) if meta.file_type().is_symlink() => {
            if points_into(&link, canonical_dir) {
                let target = canonical_dir.join(name);
                (
                    Planned::new(
                        agent,
                        name,
                        PlanKind::Write,
                        format!("remove the link {}", link.display()),
                    ),
                    Some(LinkOp {
                        remove: true,
                        link,
                        target,
                        canonical_dir: canonical_dir.to_path_buf(),
                        host_root: root,
                    }),
                )
            } else {
                planned(
                    PlanKind::Refuse,
                    format!(
                        "{} links somewhere other than ~/.agents/skills; it stays as it is",
                        link.display()
                    ),
                )
            }
        }
        Ok(_) => planned(
            PlanKind::Refuse,
            format!(
                "{} is not a link; Yardmaster removes only links",
                link.display()
            ),
        ),
    }
}

/// `link` and `target` resolve to the same folder.
fn resolves_to(link: &Path, target: &Path) -> bool {
    match (fs::canonicalize(link), fs::canonicalize(target)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The link points at a direct child of `dir`: by its written target (so a link whose
/// skill was deleted still counts), or by where it resolves.
fn points_into(link: &Path, dir: &Path) -> bool {
    let Ok(written) = fs::read_link(link) else {
        return false;
    };
    let written = match link.parent() {
        Some(parent) if written.is_relative() => parent.join(written),
        _ => written,
    };
    if lexical(&written).parent() == Some(lexical(dir).as_path()) {
        return true;
    }
    match (fs::canonicalize(link), fs::canonicalize(dir)) {
        (Ok(resolved), Ok(dir)) => resolved.parent() == Some(dir.as_path()),
        _ => false,
    }
}

/// `path` with `.` and `..` worked out without asking the filesystem.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn create(step: &Planned, op: &LinkOp) -> Applied {
    match fs::symlink_metadata(&op.link) {
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Ok(_) if resolves_to(&op.link, &op.target) => {
            return step.applied(Outcome::Skipped, "already linked");
        }
        Ok(_) => {
            return step.applied(
                Outcome::Refused,
                format!("{} appeared since the dry run", op.link.display()),
            );
        }
        Err(e) => {
            return step.applied(
                Outcome::Failed,
                format!("cannot look at {}: {e}", op.link.display()),
            );
        }
    }
    if !op.target.join("SKILL.md").is_file() || !op.target.starts_with(&op.canonical_dir) {
        return step.applied(
            Outcome::Refused,
            "the skill is no longer in ~/.agents/skills",
        );
    }
    if !op.host_root.is_dir() {
        return step.applied(
            Outcome::Refused,
            format!("{} is no longer installed", step.agent.label()),
        );
    }
    if let Some(folder) = op.link.parent() {
        if !folder.is_dir() {
            if let Err(e) = fs::create_dir(folder) {
                return step.applied(
                    Outcome::Failed,
                    format!("cannot create {}: {e}", folder.display()),
                );
            }
        }
    }
    if let Err(e) = make_link(&op.target, &op.link) {
        return step.applied(Outcome::Failed, link_error(&op.link, &e));
    }
    let is_link = fs::symlink_metadata(&op.link).is_ok_and(|m| m.file_type().is_symlink());
    if is_link && resolves_to(&op.link, &op.target) {
        step.applied(
            Outcome::Done,
            format!("linked {} → {}", op.link.display(), op.target.display()),
        )
    } else {
        step.applied(
            Outcome::Failed,
            format!(
                "{} was made but does not lead to the skill",
                op.link.display()
            ),
        )
    }
}

fn remove(step: &Planned, op: &LinkOp) -> Applied {
    match fs::symlink_metadata(&op.link) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return step.applied(Outcome::Skipped, "not linked");
        }
        Err(e) => {
            return step.applied(
                Outcome::Failed,
                format!("cannot look at {}: {e}", op.link.display()),
            );
        }
        Ok(meta) if !meta.file_type().is_symlink() => {
            return step.applied(
                Outcome::Refused,
                format!("{} is no longer a link", op.link.display()),
            );
        }
        Ok(_) if !points_into(&op.link, &op.canonical_dir) => {
            return step.applied(
                Outcome::Refused,
                format!(
                    "{} now links somewhere other than ~/.agents/skills",
                    op.link.display()
                ),
            );
        }
        Ok(_) => {}
    }
    let had_skill = op.target.exists();
    if let Err(e) = remove_link(&op.link) {
        return step.applied(
            Outcome::Failed,
            format!("cannot remove {}: {e}", op.link.display()),
        );
    }
    let gone = matches!(fs::symlink_metadata(&op.link), Err(e) if e.kind() == ErrorKind::NotFound);
    if gone && op.target.exists() == had_skill {
        step.applied(
            Outcome::Done,
            format!(
                "removed the link {}; the skill stays in {}",
                op.link.display(),
                op.canonical_dir.display()
            ),
        )
    } else {
        step.applied(
            Outcome::Failed,
            format!("{} is still there", op.link.display()),
        )
    }
}

#[cfg(unix)]
fn make_link(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn make_link(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
}

#[cfg(not(any(unix, windows)))]
fn make_link(_target: &Path, _link: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        ErrorKind::Unsupported,
        "links are not supported on this system",
    ))
}

/// Remove the link itself (a directory link on Windows is removed like a folder; the
/// folder it points to is not touched).
#[cfg(windows)]
fn remove_link(link: &Path) -> std::io::Result<()> {
    fs::remove_dir(link).or_else(|_| fs::remove_file(link))
}

/// Remove the link itself (`unlink`; fails on a real folder).
#[cfg(not(windows))]
fn remove_link(link: &Path) -> std::io::Result<()> {
    fs::remove_file(link)
}

/// Why a link could not be made, with what to do about it on Windows.
fn link_error(link: &Path, e: &std::io::Error) -> String {
    // ERROR_PRIVILEGE_NOT_HELD: creating links needs Developer Mode or elevation.
    if cfg!(windows) && e.raw_os_error() == Some(1314) {
        return format!(
            "cannot link {}: Windows allows links only with Developer Mode on (Settings, System, For developers) or as administrator; Yardmaster does not copy skills instead",
            link.display()
        );
    }
    format!("cannot link {}: {e}", link.display())
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "yardmaster-write-skills-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn skill(dir: &Path, name: &str) {
        let folder = dir.join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Test skill {name}.\n---\nBody.\n"),
        )
        .unwrap();
    }

    /// Canonical `a` and `b`; Claude Code links `a`; Codex has its own folder `b`;
    /// Cursor is installed without a skills folder.
    fn home(name: &str) -> (PathBuf, ConfigRoots) {
        let home = temp(name);
        let canonical = home.join(".agents").join("skills");
        skill(&canonical, "a");
        skill(&canonical, "b");
        fs::create_dir_all(home.join(".claude").join("skills")).unwrap();
        std::os::unix::fs::symlink(canonical.join("a"), home.join(".claude/skills/a")).unwrap();
        skill(&home.join(".codex").join("skills"), "b");
        fs::create_dir_all(home.join(".cursor")).unwrap();
        (home.clone(), ConfigRoots::under(&home))
    }

    fn kinds(plan: &SkillLinkPlan) -> Vec<(String, String, PlanKind)> {
        plan.steps()
            .iter()
            .map(|s| (s.item.clone(), s.agent.label(), s.kind))
            .collect()
    }

    fn row(item: &str, agent: &str, kind: PlanKind) -> (String, String, PlanKind) {
        (item.to_owned(), agent.to_owned(), kind)
    }

    #[test]
    fn links_where_nothing_is_and_leaves_folders_alone() {
        let (home, roots) = home("link");
        let plan = plan_skill_links(&roots, &[], &[]).unwrap();
        assert_eq!(
            kinds(&plan),
            vec![
                row("a", "Claude Code", PlanKind::Skip),
                row("a", "Codex", PlanKind::Write),
                row("b", "Claude Code", PlanKind::Write),
                row("b", "Codex", PlanKind::Refuse),
            ],
            "only agents with a skills folder are default targets"
        );
        assert!(plan.steps()[3].detail.contains("separate folder"));
        let report = apply_skill_links(&plan);
        assert_eq!((report.done(), report.failed()), (2, 0));
        for link in [".codex/skills/a", ".claude/skills/b"] {
            let path = home.join(link);
            assert!(fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink());
            let name = path.file_name().unwrap();
            assert_eq!(
                fs::read_link(&path).unwrap(),
                home.join(".agents/skills").join(name),
                "absolute link into the canonical folder"
            );
        }
        // Codex's own folder is untouched.
        assert!(!fs::symlink_metadata(home.join(".codex/skills/b"))
            .unwrap()
            .file_type()
            .is_symlink());

        let again = apply_skill_links(&plan);
        assert_eq!(again.results[1].outcome, Outcome::Skipped);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn the_gemini_app_gets_links_in_its_config_folder() {
        let (home, roots) = home("antigravity");
        fs::create_dir_all(home.join(".gemini/config")).unwrap();
        let plan = plan_skill_links(&roots, &["a".to_owned()], &[Agent::Antigravity]).unwrap();
        assert_eq!(kinds(&plan), vec![row("a", "Antigravity", PlanKind::Write)]);
        let report = apply_skill_links(&plan);
        assert_eq!(report.results[0].outcome, Outcome::Done);
        assert!(resolves_to(
            &home.join(".gemini/config/skills/a"),
            &home.join(".agents/skills/a")
        ));
        assert!(!home.join(".gemini/skills").exists());
        let undo = plan_skill_unlinks(&roots, &["a".to_owned()], &[Agent::Antigravity]).unwrap();
        assert_eq!(apply_skill_links(&undo).results[0].outcome, Outcome::Done);
        assert!(!home.join(".gemini/config/skills/a").exists());
        assert!(home.join(".agents/skills/a/SKILL.md").is_file());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn explicit_agents_and_unknown_skills() {
        let (home, roots) = home("explicit");
        let names = vec!["a".to_owned()];
        let plan = plan_skill_links(
            &roots,
            &names,
            &[
                Agent::Cursor,
                Agent::OpenCode,
                Agent::GeminiCli,
                Agent::Antigravity,
                Agent::Aider,
            ],
        )
        .unwrap();
        assert_eq!(
            kinds(&plan),
            vec![
                row("a", "Cursor", PlanKind::Write),
                row("a", "OpenCode", PlanKind::Skip),
                row("a", "Gemini CLI", PlanKind::Skip),
                row("a", "Antigravity", PlanKind::Refuse),
                row("a", "Aider", PlanKind::Refuse),
            ]
        );
        let report = apply_skill_links(&plan);
        assert_eq!(report.results[0].outcome, Outcome::Done);
        assert!(resolves_to(
            &home.join(".cursor/skills/a"),
            &home.join(".agents/skills/a")
        ));
        assert!(matches!(
            plan_skill_links(&roots, &["nope".to_owned()], &[]),
            Err(Error::UnknownSkill(n)) if n == "nope"
        ));
        assert!(matches!(
            plan_skill_unlinks(&roots, &["../a".to_owned()], &[]),
            Err(Error::UnknownSkill(_))
        ));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn something_that_appears_after_the_dry_run_is_left_alone() {
        let (home, roots) = home("race");
        let plan = plan_skill_links(&roots, &["b".to_owned()], &[Agent::ClaudeCode]).unwrap();
        assert_eq!(plan.writes(), 1);
        skill(&home.join(".claude").join("skills"), "b");
        let report = apply_skill_links(&plan);
        assert_eq!(report.results[0].outcome, Outcome::Refused);
        assert!(home.join(".claude/skills/b/SKILL.md").is_file());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn unlink_removes_only_links_into_the_canonical_folder() {
        let (home, roots) = home("unlink");
        let elsewhere = home.join("elsewhere");
        skill(&elsewhere, "c");
        std::os::unix::fs::symlink(elsewhere.join("c"), home.join(".claude/skills/c")).unwrap();
        // A link whose skill was deleted from the canonical folder still counts.
        std::os::unix::fs::symlink(
            home.join(".agents/skills/gone"),
            home.join(".claude/skills/gone"),
        )
        .unwrap();
        let names: Vec<String> = ["a", "b", "c", "gone"].map(String::from).to_vec();
        let plan = plan_skill_unlinks(&roots, &names, &[Agent::ClaudeCode, Agent::Codex]).unwrap();
        assert_eq!(
            kinds(&plan),
            vec![
                row("a", "Claude Code", PlanKind::Write),
                row("a", "Codex", PlanKind::Skip),
                row("b", "Claude Code", PlanKind::Skip),
                row("b", "Codex", PlanKind::Refuse),
                row("c", "Claude Code", PlanKind::Refuse),
                row("c", "Codex", PlanKind::Skip),
                row("gone", "Claude Code", PlanKind::Write),
                row("gone", "Codex", PlanKind::Skip),
            ]
        );
        let report = apply_skill_links(&plan);
        assert_eq!((report.done(), report.failed()), (2, 0));
        assert!(fs::symlink_metadata(home.join(".claude/skills/a")).is_err());
        assert!(fs::symlink_metadata(home.join(".claude/skills/gone")).is_err());
        assert!(
            home.join(".agents/skills/a/SKILL.md").is_file(),
            "the skill stays"
        );
        assert!(
            home.join(".codex/skills/b/SKILL.md").is_file(),
            "folders stay"
        );
        assert!(home.join(".claude/skills/c").exists(), "foreign links stay");
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn unlink_refuses_a_folder_swapped_in_after_the_dry_run() {
        let (home, roots) = home("swap");
        let plan = plan_skill_unlinks(&roots, &["a".to_owned()], &[Agent::ClaudeCode]).unwrap();
        assert_eq!(plan.writes(), 1);
        fs::remove_file(home.join(".claude/skills/a")).unwrap();
        skill(&home.join(".claude").join("skills"), "a");
        let report = apply_skill_links(&plan);
        assert_eq!(report.results[0].outcome, Outcome::Refused);
        assert!(home.join(".claude/skills/a/SKILL.md").is_file());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn names_and_paths() {
        for good in ["a", "avoid-ai-writing", "x_y"] {
            assert!(plain_name(good), "{good}");
        }
        for bad in ["", ".", "..", "../a", "a/b", ".hidden", "a\\b"] {
            assert!(!plain_name(bad), "{bad}");
        }
        assert_eq!(lexical(Path::new("/a/b/../c/./d")), PathBuf::from("/a/c/d"));
    }

    #[test]
    fn unlink_all_includes_dangling_links_into_canonical_dir() {
        let (home, roots) = home("dangling");
        std::os::unix::fs::symlink(
            home.join(".agents/skills/deleted-skill"),
            home.join(".claude/skills/deleted-skill"),
        )
        .unwrap();
        let plan = plan_skill_unlinks(&roots, &[], &[Agent::ClaudeCode]).unwrap();
        let items: Vec<(&str, PlanKind)> = plan
            .steps()
            .iter()
            .map(|s| (s.item.as_str(), s.kind))
            .collect();
        assert!(
            items.contains(&("deleted-skill", PlanKind::Write)),
            "{items:?}"
        );
        let report = apply_skill_links(&plan);
        assert_eq!(report.done(), 2);
        assert!(fs::symlink_metadata(home.join(".claude/skills/deleted-skill")).is_err());
        let _ = fs::remove_dir_all(&home);
    }
}
