//! Git worktrees agents create, as Reclaim candidates.
//!
//! - Claude Code: `<repo>/.claude/worktrees/<name>` (`claude --worktree`, the
//!   `EnterWorktree` tool). Repositories are found from the folders sessions ran in.
//! - Codex: `$CODEX_HOME/worktrees/<id>/<repo>`; the `<id>` folder is the unit.
//!
//! Cursor and Conductor clean up their own worktrees and are left to them. Only linked
//! worktrees count (`.git` is a file pointing into `<repo>/.git/worktrees/`).
//!
//! A worktree moves only when git says nothing would be lost: no uncommitted or
//! untracked changes, and a `HEAD` that some branch or tag contains. git is asked
//! read-only (`GIT_OPTIONAL_LOCKS=0` so `status` does not refresh the index, no prompts,
//! a timeout); a worktree git cannot be asked about stays. Ignored files (build output,
//! `node_modules`, a local `.env`) move to the archive with it. The repository keeps its
//! record of the worktree (`.git/worktrees/<name>`) and the branch, so a restored
//! worktree works again; `git worktree prune` makes git forget one that stays archived.

use std::collections::BTreeSet;
use std::fs;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use yardmaster_core::project::git::{read_repo, Head};
use yardmaster_core::Agent;

use crate::claude::is_plain_name;
use crate::fsutil::{subdirs, tree_bytes_to, tree_modified_ms_to};
use crate::model::Session;
use crate::prune::{Candidate, ItemKind, PruneRefusal, Roots, COPY_DEPTH};

/// How long one git command may take before the worktree is left alone.
const GIT_TIMEOUT: Duration = Duration::from_secs(30);
/// Most bytes read from a single git command's stdout.
const MAX_GIT_OUTPUT: u64 = 4 * 1024 * 1024;

/// Every agent worktree under `roots` and the repositories `sessions` ran in.
pub(crate) fn find(roots: &Roots, sessions: &[Session]) -> Vec<Candidate> {
    let mut out = Vec::new();
    for container in claude_containers(sessions) {
        for unit in subdirs(&container).unwrap_or_default() {
            if let Some(c) = candidate(&Agent::ClaudeCode, &container, unit) {
                out.push(c);
            }
        }
    }
    if let Some(container) = roots.codex.as_ref().map(|c| c.join("worktrees")) {
        for unit in subdirs(&container).unwrap_or_default() {
            if let Some(c) = candidate(&Agent::Codex, &container, unit) {
                out.push(c);
            }
        }
    }
    out
}

/// `<repo>/.claude/worktrees` for every repository a session ran in (or in one of its
/// worktrees).
fn claude_containers(sessions: &[Session]) -> BTreeSet<PathBuf> {
    let cwds: BTreeSet<&Path> = sessions.iter().filter_map(|s| s.cwd.as_deref()).collect();
    let mut out = BTreeSet::new();
    for cwd in cwds {
        let container = inside_container(cwd).or_else(|| {
            cwd.ancestors()
                .find(|dir| dir.join(".git").exists())
                .map(|repo| repo.join(".claude").join("worktrees"))
        });
        if let Some(dir) = container {
            if fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
                out.insert(dir);
            }
        }
    }
    out
}

/// `/r/.claude/worktrees/x/src` → `/r/.claude/worktrees`.
fn inside_container(cwd: &Path) -> Option<PathBuf> {
    cwd.ancestors()
        .find(|dir| dir.ends_with(Path::new(".claude").join("worktrees")))
        .map(Path::to_path_buf)
}

fn candidate(agent: &Agent, container: &Path, unit: PathBuf) -> Option<Candidate> {
    let id = unit
        .file_name()?
        .to_str()
        .filter(|n| is_plain_name(n))?
        .to_owned();
    let first = checkouts(agent, &unit).into_iter().next()?;
    let info = read_repo(&first)?;
    let title = match &info.head {
        Head::Branch(b) => Some(b.clone()),
        Head::Detached(sha) => Some(format!("detached at {sha}")),
        Head::Unknown => None,
    };
    let cwd = info.worktree.and_then(|w| w.main_root);
    Some(Candidate {
        kind: ItemKind::Worktree,
        agent: agent.clone(),
        id,
        title,
        cwd,
        modified_ms: tree_modified_ms_to(&unit, COPY_DEPTH),
        bytes: tree_bytes_to(&unit, COPY_DEPTH),
        root: Some(container.to_path_buf()),
        paths: vec![unit],
    })
}

/// The checkouts inside a unit: the unit itself for Claude Code, its folders for Codex.
fn checkouts(agent: &Agent, unit: &Path) -> Vec<PathBuf> {
    let found = match agent {
        Agent::ClaudeCode => vec![unit.to_path_buf()],
        Agent::Codex => subdirs(unit).unwrap_or_default(),
        _ => Vec::new(),
    };
    found.into_iter().filter(|d| is_linked(d)).collect()
}

/// A linked worktree: `.git` is a file (not a link) whose `gitdir` points into some
/// repository's `.git/worktrees/`.
fn is_linked(dir: &Path) -> bool {
    fs::symlink_metadata(dir.join(".git")).is_ok_and(|m| m.is_file())
        && read_repo(dir).is_some_and(|info| info.worktree.is_some())
}

/// Whether `root` is a folder agents keep worktrees in.
pub(crate) fn is_container(agent: &Agent, root: &Path, roots: &Roots) -> bool {
    match agent {
        Agent::ClaudeCode => {
            root.is_absolute() && root.ends_with(Path::new(".claude").join("worktrees"))
        }
        Agent::Codex => roots.codex.as_ref().map(|c| c.join("worktrees")).as_deref() == Some(root),
        _ => false,
    }
}

/// What restore accepts from a manifest (the Codex folder may have moved since).
pub(crate) fn looks_like_container(root: &Path) -> bool {
    root.is_absolute() && root.file_name().is_some_and(|n| n == "worktrees")
}

/// A worktree is one plain folder directly inside its container.
pub(crate) fn is_shape(parts: &[&str], id: &str) -> bool {
    matches!(parts, [name] if *name == id && is_plain_name(name))
}

/// The first running process that works inside `unit`: pid and name.
pub(crate) fn user(unit: &Path, busy: &[(u32, String, PathBuf)]) -> Option<(u32, String)> {
    let resolved = fs::canonicalize(unit).ok();
    busy.iter()
        .find(|(_, _, cwd)| {
            cwd.starts_with(unit) || resolved.as_deref().is_some_and(|r| cwd.starts_with(r))
        })
        .map(|(pid, name, _)| (*pid, name.clone()))
}

/// Refuse a worktree that holds work git does not have elsewhere.
pub(crate) fn check_committed(agent: &Agent, unit: &Path) -> Result<(), PruneRefusal> {
    let found = checkouts(agent, unit);
    if found.is_empty() {
        return Err(PruneRefusal::NotSessionData {
            path: unit.to_path_buf(),
        });
    }
    for checkout in found {
        let failed = |message: String| PruneRefusal::GitFailed { message };
        let status = git(
            &checkout,
            &[
                "status",
                "--porcelain=v1",
                "--branch",
                "--untracked-files=normal",
            ],
        )
        .map_err(failed)?;
        let (clean, detached) = parse_status(&status);
        if !clean {
            return Err(PruneRefusal::Uncommitted);
        }
        if detached {
            let refs = git(
                &checkout,
                &[
                    "for-each-ref",
                    "--count=1",
                    "--contains",
                    "HEAD",
                    "--format=%(refname)",
                    "refs/heads",
                    "refs/remotes",
                    "refs/tags",
                ],
            )
            .map_err(failed)?;
            if refs.trim().is_empty() {
                return Err(PruneRefusal::CommitsOnNoBranch);
            }
        }
    }
    Ok(())
}

/// Whether a worktree that passed [`check_committed`] is finished: every checkout's
/// `HEAD` is already in the repository's main line (`origin/HEAD`, `main`, or `master`,
/// local or on `origin`), and no stash was made on its branch. Squash merges read as
/// not finished. Anything git cannot answer counts as not finished, so the user
/// reviews it.
pub(crate) fn is_finished(agent: &Agent, unit: &Path) -> bool {
    let found = checkouts(agent, unit);
    !found.is_empty() && found.iter().all(|c| checkout_finished(c))
}

fn checkout_finished(checkout: &Path) -> bool {
    let mains = main_lines(checkout);
    if mains.is_empty() {
        return false;
    }
    let merged = mains.iter().any(|m| {
        git(
            checkout,
            &["merge-base", "--is-ancestor", "HEAD", m.as_str()],
        )
        .is_ok()
    });
    if !merged {
        return false;
    }
    let branch = match read_repo(checkout).map(|i| i.head) {
        Some(Head::Branch(b)) => b,
        Some(Head::Detached(_)) => "(no branch)".to_owned(),
        _ => return false,
    };
    match git(checkout, &["stash", "list", "--format=%gs"]) {
        Ok(list) => !stash_on(&list, &branch),
        Err(_) => false,
    }
}

/// The main-line refs that exist in the repository of `checkout`.
fn main_lines(checkout: &Path) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    if let Ok(origin_head) = git(
        checkout,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    ) {
        let r = origin_head.trim();
        if !r.is_empty() {
            names.push(r.to_owned());
        }
    }
    for r in [
        "refs/heads/main",
        "refs/heads/master",
        "refs/remotes/origin/main",
        "refs/remotes/origin/master",
    ] {
        names.push(r.to_owned());
    }
    let mut out: Vec<String> = Vec::new();
    for name in names {
        let probe = format!("{name}^{{commit}}");
        if !out.contains(&name)
            && git(
                checkout,
                &["rev-parse", "--verify", "--quiet", probe.as_str()],
            )
            .is_ok()
        {
            out.push(name);
        }
    }
    out
}

/// Whether `git stash list --format=%gs` names a stash made on `branch`
/// (`WIP on <branch>: …` or `On <branch>: …`).
fn stash_on(list: &str, branch: &str) -> bool {
    list.lines().any(|line| {
        let rest = line
            .strip_prefix("WIP on ")
            .or_else(|| line.strip_prefix("On "));
        rest.and_then(|r| r.strip_prefix(branch))
            .is_some_and(|r| r.starts_with(':'))
    })
}

/// `git status --porcelain=v1 --branch` → (no changes, `HEAD` detached).
fn parse_status(out: &str) -> (bool, bool) {
    let mut clean = true;
    let mut detached = false;
    for line in out.lines().filter(|l| !l.is_empty()) {
        match line.strip_prefix("## ") {
            Some(head) => detached = head.starts_with("HEAD (no branch)"),
            None => clean = false,
        }
    }
    (clean, detached)
}

/// Run git read-only in `dir` and return its output. Our own child is ended when it
/// takes longer than [`GIT_TIMEOUT`]; no other process is touched here.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut cmd = Command::new("git");
    // A repository's own config could name a program for `core.fsmonitor` (run by
    // `git status`) or `core.hooksPath`; turn both off, and ignore any GIT_* override
    // from our environment (the same hardening as `yardmaster-space`'s `check-ignore`).
    cmd.arg("-C")
        .arg(dir)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            &format!("core.hooksPath={null}"),
        ])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_CEILING_DIRECTORIES")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    yardmaster_core::no_console_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("cannot run git: {e}"))?;
    // Drained, not merely capped: `take(MAX).read_to_end` stops reading at the cap and
    // leaves git blocked on a full pipe. The output comes back over a channel with a
    // deadline, because a descendant of git that keeps the pipe open would hold the
    // reader forever; on a timeout the reader is left to end when the pipe closes.
    let stdout = child.stdout.take();
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut out) = stdout {
            let mut chunk = [0u8; 8192];
            loop {
                match std::io::Read::read(&mut out, &mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let room = usize::try_from(MAX_GIT_OUTPUT)
                            .unwrap_or(usize::MAX)
                            .saturating_sub(bytes.len());
                        if room > 0 {
                            bytes.extend_from_slice(&chunk[..n.min(room)]);
                        }
                    }
                }
            }
        }
        let _ = sent.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    let deadline = Instant::now() + GIT_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("git {} took too long", args[0]));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("git {}: {e}", args[0]));
            }
        }
    };
    let text = received
        .recv_timeout(
            deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_secs(1)),
        )
        .map_err(|_| format!("git {}: output did not end", args[0]))?;
    if status.success() {
        Ok(text)
    } else {
        Err(format!("git {} failed ({status})", args[0]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stashes_are_matched_by_branch() {
        let list = "WIP on feat/x: 1a2b3c msg\nOn main: saved\nWIP on feat/xy: 9 m\n";
        assert!(stash_on(list, "feat/x"));
        assert!(stash_on(list, "main"));
        assert!(stash_on(list, "feat/xy"));
        assert!(!stash_on(list, "feat"));
        assert!(!stash_on(list, "other"));
        assert!(stash_on("WIP on (no branch): 1 m", "(no branch)"));
    }

    #[test]
    fn status_lines_are_read() {
        assert_eq!(
            parse_status("## main...origin/main [ahead 2]\n"),
            (true, false)
        );
        assert_eq!(parse_status("## HEAD (no branch)\n"), (true, true));
        assert_eq!(parse_status("## main\n M src/a.rs\n"), (false, false));
        assert_eq!(parse_status("## main\n?? notes.txt\n"), (false, false));
        assert_eq!(parse_status(""), (true, false));
    }

    #[test]
    fn containers_and_shapes() {
        let base = std::env::temp_dir();
        let codex = base.join(".codex");
        let roots = Roots {
            codex: Some(codex.clone()),
            ..Roots::default()
        };
        let claude = base.join("app").join(".claude").join("worktrees");
        assert!(is_container(&Agent::ClaudeCode, &claude, &roots));
        assert!(!is_container(
            &Agent::ClaudeCode,
            &base.join("app/.claude"),
            &roots
        ));
        assert!(!is_container(
            &Agent::ClaudeCode,
            Path::new(".claude/worktrees"),
            &roots
        ));
        assert!(is_container(
            &Agent::Codex,
            &codex.join("worktrees"),
            &roots
        ));
        assert!(!is_container(
            &Agent::Codex,
            &base.join("worktrees"),
            &roots
        ));
        assert!(!is_container(&Agent::Cursor, &claude, &roots));
        assert!(looks_like_container(&codex.join("worktrees")));
        assert!(!looks_like_container(&codex));
        assert!(is_shape(&["feature-x"], "feature-x"));
        assert!(!is_shape(&["feature-x", "src"], "feature-x"));
        assert!(!is_shape(&[".hidden"], ".hidden"));
        assert_eq!(
            inside_container(&claude.join("x").join("src")),
            Some(claude)
        );
    }

    #[test]
    fn users_are_found_by_working_folder() {
        let busy = vec![(7, "node".to_owned(), PathBuf::from("/r/wt/x/web"))];
        assert_eq!(
            user(Path::new("/r/wt/x"), &busy),
            Some((7, "node".to_owned()))
        );
        assert_eq!(user(Path::new("/r/wt/xy"), &busy), None);
    }
}
