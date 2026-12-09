//! Edit the rule files agents load, and fix drift between them.
//!
//! Only `CLAUDE.md`, `AGENTS.md`, and `GEMINI.md` that the config inventory found (user
//! level or a project) can be changed, and only when the path is a plain file (a link
//! is refused with its target), UTF-8, and at most 1 MiB. These are the user's own
//! instruction files, not vendor configuration; every other vendor file stays
//! read-only.
//!
//! Every change is a dry run first ([`plan_rule_edit`], [`plan_drift_fix`]) that shows
//! a line diff. Applying it ([`apply_rule_edit`]):
//!
//! 1. reads the file again and refuses when it changed since the preview;
//! 2. copies the current bytes to Yardmaster's data folder (`rule-backups/`) and reads
//!    the copy back;
//! 3. writes the new text to a temporary file in the same folder, with the same
//!    permissions, and renames it over the file (one atomic step);
//! 4. reads the file back and compares.
//!
//! A drift fix replaces `CLAUDE.md` (or `GEMINI.md`) with one import of the `AGENTS.md`
//! next to it, `@AGENTS.md` (Claude Code also reaches a user-level `AGENTS.md` with a
//! relative path such as `@../.codex/AGENTS.md`; Gemini CLI only imports from the same
//! folder). The plan counts the lines that are only in the replaced file, so the
//! preview says what would stop loading; the backup keeps them.

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use yardmaster_core::Agent;

use super::tx;
#[cfg(test)]
use super::tx::back_up;
use super::{Applied, PlanKind, Planned, WriteReport};
use crate::config::{DriftState, Inventory, RuleFile, RuleKind, Scope};
use crate::error::{Error, Result};

/// The largest rule file Yardmaster edits.
pub const MAX_RULE_BYTES: usize = 1024 * 1024;
/// Unchanged lines shown around each change.
const CONTEXT: usize = 3;
/// Above this many line pairs the diff shows the changed block whole instead of
/// aligning it line by line.
const MAX_CELLS: usize = 4_000_000;

/// What a rule-file change is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuleChange {
    /// New text written by the user.
    Edit,
    /// The file becomes one import of `agents_md`.
    DriftFix {
        /// The `AGENTS.md` it will import.
        agents_md: PathBuf,
        /// The import line written.
        import: String,
        /// Lines (non-blank) of the current file that `AGENTS.md` does not have.
        lines_only_here: usize,
    },
}

/// One line of a diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffLine {
    /// Kept, added, removed, or a gap between hunks.
    pub tag: DiffTag,
    /// Line number in the current file (1-based), for kept and removed lines.
    pub old: Option<u32>,
    /// Line number in the new text (1-based), for kept and added lines.
    pub new: Option<u32>,
    /// The line, without its line ending.
    pub text: String,
}

/// Kinds of diff lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffTag {
    /// Unchanged.
    Context,
    /// Only in the new text.
    Add,
    /// Only in the current file.
    Remove,
    /// Unchanged lines left out between two hunks.
    Gap,
}

/// The dry run of changing one rule file. Built only by [`plan_rule_edit`] or
/// [`plan_drift_fix`]; applied only by [`apply_rule_edit`].
#[derive(Debug, Clone, Serialize)]
pub struct RuleEditPlan {
    /// The file.
    pub path: PathBuf,
    /// `CLAUDE.md`, `AGENTS.md`, or `GEMINI.md`.
    pub kind: RuleKind,
    /// User level or project.
    pub scope: Scope,
    /// The project, for a project file.
    pub project: Option<PathBuf>,
    /// The agents that load it.
    pub readers: Vec<Agent>,
    /// An edit or a drift fix.
    pub change: RuleChange,
    /// The diff, in hunks with three lines of context.
    pub diff: Vec<DiffLine>,
    /// Lines added.
    pub added: usize,
    /// Lines removed.
    pub removed: usize,
    /// Write, nothing to do, or refused.
    pub step: Planned,
    #[serde(skip)]
    before: Vec<u8>,
    #[serde(skip)]
    after: Vec<u8>,
}

impl RuleEditPlan {
    /// The step writes when applied.
    #[must_use]
    pub fn writes(&self) -> bool {
        self.step.kind == PlanKind::Write
    }
}

/// The folder backups go to: `<data dir>/rule-backups`.
#[must_use]
pub fn rule_backup_dir() -> Option<PathBuf> {
    yardmaster_core::config::data_dir().map(|d| d.join("rule-backups"))
}

/// The text of a rule file Yardmaster can edit (for an editor to start from).
///
/// # Errors
///
/// [`Error::RuleFile`] when `path` is not an editable rule file in `inv`, is a link,
/// is larger than 1 MiB, or is not UTF-8.
pub fn read_rule(inv: &Inventory, path: &Path) -> Result<String> {
    let file = editable(inv, path)?;
    let bytes = read_plain(&file.path)?;
    String::from_utf8(bytes).map_err(|_| rule_err(path, "is not UTF-8 text"))
}

/// Plan replacing the text of the rule file `path` with `after`. Writes nothing.
///
/// # Errors
///
/// [`Error::RuleFile`] as for [`read_rule`], or when `after` is larger than 1 MiB or
/// contains a NUL character.
pub fn plan_rule_edit(inv: &Inventory, path: &Path, after: &str) -> Result<RuleEditPlan> {
    let file = editable(inv, path)?;
    let before = read_plain(&file.path)?;
    let before_text =
        std::str::from_utf8(&before).map_err(|_| rule_err(path, "is not UTF-8 text"))?;
    if after.contains('\0') {
        return Err(rule_err(path, "the new text contains a NUL character"));
    }
    // Keep Windows line endings when the file has them and the new text has none.
    let after = if before_text.contains("\r\n") && !after.contains('\r') {
        after.replace('\n', "\r\n")
    } else {
        after.to_owned()
    };
    if after.len() > MAX_RULE_BYTES {
        return Err(rule_err(path, "the new text is larger than 1 MiB"));
    }
    Ok(build(file, RuleChange::Edit, before, after.into_bytes()))
}

/// Plan the drift fix for `left` (a `CLAUDE.md` or `GEMINI.md` the inventory pairs
/// with an `AGENTS.md`): replace it with one import of that `AGENTS.md`. Writes
/// nothing.
///
/// # Errors
///
/// [`Error::RuleFile`] when `left` is not the first file of a drift pair, the pair is
/// already linked or imported, Gemini CLI could not reach the `AGENTS.md` (another
/// folder), or as for [`read_rule`] (either file).
pub fn plan_drift_fix(inv: &Inventory, left: &Path) -> Result<RuleEditPlan> {
    let drift = inv
        .drift
        .iter()
        .find(|d| d.left == left)
        .ok_or_else(|| rule_err(left, "has no AGENTS.md to import"))?;
    match drift.state {
        DriftState::Linked | DriftState::Imported => {
            return Err(rule_err(left, "already loads AGENTS.md"));
        }
        DriftState::Same | DriftState::Different => {}
    }
    let file = editable(inv, left)?;
    let right = editable(inv, &drift.right)?;
    let before = read_plain(&file.path)?;
    let agents = read_plain(&right.path)?;
    let import = import_path(&file.path, &right.path)
        .ok_or_else(|| rule_err(left, "cannot write a relative path to AGENTS.md"))?;
    if file.kind == RuleKind::GeminiMd && import.contains('/') {
        return Err(rule_err(
            left,
            "Gemini CLI imports only from its own folder; AGENTS.md is elsewhere",
        ));
    }
    let line = format!("@{import}");
    let change = RuleChange::DriftFix {
        agents_md: right.path.clone(),
        import: line.clone(),
        lines_only_here: lines_only_in(&before, &agents),
    };
    Ok(build(
        file,
        change,
        before,
        format!("{line}\n").into_bytes(),
    ))
}

fn build(file: &RuleFile, change: RuleChange, before: Vec<u8>, after: Vec<u8>) -> RuleEditPlan {
    let old = String::from_utf8_lossy(&before);
    let new = String::from_utf8_lossy(&after);
    let (diff, added, removed) = diff_lines(&old, &new);
    let agent = match file.readers.as_slice() {
        [one] => one.clone(),
        _ => Agent::Other(kind_name(file.kind).to_owned()),
    };
    let item = file.path.display().to_string();
    let step = if before == after {
        Planned::new(&agent, &item, PlanKind::Skip, "no change")
    } else {
        let what = match &change {
            RuleChange::Edit => format!("write {added} added and {removed} removed line(s)"),
            RuleChange::DriftFix { import, .. } => format!("replace the file with {import}"),
        };
        Planned::new(
            &agent,
            &item,
            PlanKind::Write,
            format!("{what}; the current file is backed up first"),
        )
    };
    RuleEditPlan {
        path: file.path.clone(),
        kind: file.kind,
        scope: file.scope,
        project: file.project.clone(),
        readers: file.readers.clone(),
        change,
        diff,
        added,
        removed,
        step,
        before,
        after,
    }
}

fn kind_name(kind: RuleKind) -> &'static str {
    match kind {
        RuleKind::ClaudeMd => "CLAUDE.md",
        RuleKind::AgentsMd => "AGENTS.md",
        RuleKind::GeminiMd => "GEMINI.md",
        RuleKind::QwenMd => "QWEN.md",
        RuleKind::ClaudeLocalMd => "CLAUDE.local.md",
        RuleKind::ClaudeRule => ".claude/rules",
        RuleKind::CursorRule => ".cursor/rules",
        RuleKind::Cursorrules => ".cursorrules",
    }
}

fn rule_err(path: &Path, why: &str) -> Error {
    Error::RuleFile(format!("{}: {why}", path.display()))
}

/// The inventory's entry for `path`, when it is a kind Yardmaster edits.
fn editable<'a>(inv: &'a Inventory, path: &Path) -> Result<&'a RuleFile> {
    let file = inv
        .rules
        .iter()
        .find(|f| f.path == path)
        .ok_or_else(|| rule_err(path, "is not a rule file Yardmaster found"))?;
    if !matches!(
        file.kind,
        RuleKind::ClaudeMd | RuleKind::AgentsMd | RuleKind::GeminiMd
    ) {
        return Err(rule_err(
            path,
            "only CLAUDE.md, AGENTS.md, and GEMINI.md can be edited",
        ));
    }
    Ok(file)
}

/// The bytes of a plain file (not a link) of at most [`MAX_RULE_BYTES`].
fn read_plain(path: &Path) -> Result<Vec<u8>> {
    tx::read_plain(
        path,
        MAX_RULE_BYTES as u64,
        None,
        "edit that file",
        rule_err,
    )
}

/// `right` written relative to the folder of `left`, with `/` separators.
fn import_path(left: &Path, right: &Path) -> Option<String> {
    let from: Vec<Component> = left.parent()?.components().collect();
    let to: Vec<Component> = right.components().collect();
    if from
        .iter()
        .chain(&to)
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return None;
    }
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    if common == 0 {
        return None;
    }
    let mut parts: Vec<String> = vec!["..".to_owned(); from.len() - common];
    parts.extend(
        to[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    Some(parts.join("/"))
}

/// Non-blank lines of `here` that do not appear (trimmed) anywhere in `there`.
fn lines_only_in(here: &[u8], there: &[u8]) -> usize {
    let there = String::from_utf8_lossy(there);
    let known: std::collections::HashSet<&str> = there.lines().map(str::trim).collect();
    String::from_utf8_lossy(here)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !known.contains(l))
        .count()
}

/// A line diff of `old` and `new` in hunks with [`CONTEXT`] lines of context, and the
/// number of added and removed lines.
pub(super) fn diff_lines(old: &str, new: &str) -> (Vec<DiffLine>, usize, usize) {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let ops = align(&a, &b);
    let added = ops.iter().filter(|o| matches!(o, Op::Add(_))).count();
    let removed = ops.iter().filter(|o| matches!(o, Op::Remove(_))).count();

    // Keep every change and the context lines around it.
    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, o)| !matches!(o, Op::Keep(..)))
        .map(|(i, _)| i)
        .collect();
    let mut keep = vec![false; ops.len()];
    for &i in &changed {
        let lo = i.saturating_sub(CONTEXT);
        let hi = (i + CONTEXT + 1).min(ops.len());
        keep[lo..hi].iter_mut().for_each(|k| *k = true);
    }
    let num = |i: usize| u32::try_from(i + 1).ok();
    let mut out = Vec::new();
    let mut skipped = false;
    for (i, op) in ops.iter().enumerate() {
        if !keep[i] {
            skipped = true;
            continue;
        }
        if skipped && !out.is_empty() {
            out.push(DiffLine {
                tag: DiffTag::Gap,
                old: None,
                new: None,
                text: String::new(),
            });
        }
        skipped = false;
        out.push(match *op {
            Op::Keep(x, y) => DiffLine {
                tag: DiffTag::Context,
                old: num(x),
                new: num(y),
                text: a[x].to_owned(),
            },
            Op::Remove(x) => DiffLine {
                tag: DiffTag::Remove,
                old: num(x),
                new: None,
                text: a[x].to_owned(),
            },
            Op::Add(y) => DiffLine {
                tag: DiffTag::Add,
                old: None,
                new: num(y),
                text: b[y].to_owned(),
            },
        });
    }
    (out, added, removed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Keep(usize, usize),
    Remove(usize),
    Add(usize),
}

/// Align two line lists: common prefix and suffix, then a longest-common-subsequence
/// alignment of the middle (or the middle removed and added whole when it is large).
fn align(old: &[&str], new: &[&str]) -> Vec<Op> {
    let prefix = old.iter().zip(new).take_while(|(x, y)| x == y).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (old_mid, new_mid) = (
        &old[prefix..old.len() - suffix],
        &new[prefix..new.len() - suffix],
    );
    let mut ops: Vec<Op> = (0..prefix).map(|i| Op::Keep(i, i)).collect();
    let (rows, cols) = (old_mid.len(), new_mid.len());
    if rows.saturating_mul(cols) > MAX_CELLS {
        ops.extend((0..rows).map(|i| Op::Remove(prefix + i)));
        ops.extend((0..cols).map(|j| Op::Add(prefix + j)));
    } else {
        // lcs[i][j]: longest common subsequence of old_mid[i..] and new_mid[j..].
        let mut lcs = vec![0u32; (rows + 1) * (cols + 1)];
        let at = |i: usize, j: usize| i * (cols + 1) + j;
        for i in (0..rows).rev() {
            for j in (0..cols).rev() {
                lcs[at(i, j)] = if old_mid[i] == new_mid[j] {
                    lcs[at(i + 1, j + 1)] + 1
                } else {
                    lcs[at(i + 1, j)].max(lcs[at(i, j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < rows || j < cols {
            if i < rows && j < cols && old_mid[i] == new_mid[j] {
                ops.push(Op::Keep(prefix + i, prefix + j));
                i += 1;
                j += 1;
            } else if i < rows && (j == cols || lcs[at(i + 1, j)] >= lcs[at(i, j + 1)]) {
                ops.push(Op::Remove(prefix + i));
                i += 1;
            } else {
                ops.push(Op::Add(prefix + j));
                j += 1;
            }
        }
    }
    let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
    ops.extend((0..suffix).map(|k| Op::Keep(old_end + k, new_end + k)));
    ops
}

/// Apply a rule-file plan: re-check the file, back it up into `backups`, write the new
/// text atomically, and read it back. A plan that does not write is reported as it
/// was planned.
#[must_use]
pub fn apply_rule_edit(plan: &RuleEditPlan, backups: &Path) -> WriteReport {
    let row = if plan.step.kind == PlanKind::Write {
        write(plan, backups)
    } else {
        plan.step.carried()
    };
    WriteReport { results: vec![row] }
}

fn write(plan: &RuleEditPlan, backups: &Path) -> Applied {
    tx::replace(
        &plan.step,
        &plan.path,
        Some(&plan.before),
        &plan.after,
        backups,
        "the file",
        || read_plain(&plan.path).map(Some),
    )
}

fn flat_name(path: &Path) -> String {
    tx::flat_name(path)
}

/// The most backups [`list_rule_backups`] returns, newest first.
pub const MAX_LISTED_BACKUPS: usize = 20;

/// A copy of a rule file taken before Yardmaster changed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleBackup {
    /// The file name inside the backup folder: `<Unix ms>-<flattened path>`.
    pub name: String,
    /// When it was taken (Unix ms).
    pub taken_ms: u64,
    /// Its size in bytes.
    pub bytes: u64,
    /// Lines restoring it would add to the current file.
    pub added: usize,
    /// Lines restoring it would remove from the current file.
    pub removed: usize,
}

/// The time a backup named `name` of `path` was taken, when `name` is one: a single
/// file name `<digits>-<flat_name(path)>`.
fn backup_time(name: &str, path: &Path) -> Option<u64> {
    let (ms, rest) = name.split_once('-')?;
    if ms.is_empty() || !ms.bytes().all(|b| b.is_ascii_digit()) || rest != flat_name(path) {
        return None;
    }
    ms.parse().ok()
}

/// The backups Yardmaster took of the rule file `path` in `backups` (normally
/// [`rule_backup_dir`]), newest first, at most [`MAX_LISTED_BACKUPS`], each with the
/// lines restoring it would add and remove. Reads only; a backup that is a link, not
/// a plain file, larger than 1 MiB, or not UTF-8 is left out.
///
/// # Errors
///
/// [`Error::RuleFile`] as for [`read_rule`] (the current file), or when the backup
/// folder exists but cannot be read.
pub fn list_rule_backups(inv: &Inventory, path: &Path, backups: &Path) -> Result<Vec<RuleBackup>> {
    let file = editable(inv, path)?;
    let current = read_plain(&file.path)?;
    let current = String::from_utf8(current).map_err(|_| rule_err(path, "is not UTF-8 text"))?;
    let entries = match fs::read_dir(backups) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(rule_err(backups, &e.to_string())),
    };
    let mut found: Vec<(u64, String)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let taken = backup_time(&name, &file.path)?;
            Some((taken, name))
        })
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    let mut out = Vec::new();
    for (taken_ms, name) in found {
        if out.len() >= MAX_LISTED_BACKUPS {
            break;
        }
        let Ok(bytes) = read_plain(&backups.join(&name)) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let (_, added, removed) = diff_lines(&current, &text);
        out.push(RuleBackup {
            name,
            taken_ms,
            bytes: text.len() as u64,
            added,
            removed,
        });
    }
    Ok(out)
}

/// The text of the backup `name` of the rule file `path` in `backups`, to hand to
/// [`plan_rule_edit`] as the new text: a restore is an edit, with its dry run,
/// backup of the current text, atomic rename, and read-back. Reads only.
///
/// # Errors
///
/// [`Error::RuleFile`] as for [`read_rule`] (the current file), when `name` is not a
/// backup of `path` (a single file name `<Unix ms>-<flattened path>`), or when the
/// backup is a link, not a plain file, larger than 1 MiB, or not UTF-8.
pub fn read_rule_backup(
    inv: &Inventory,
    path: &Path,
    backups: &Path,
    name: &str,
) -> Result<String> {
    let file = editable(inv, path)?;
    let single = matches!(
        Path::new(name).components().collect::<Vec<_>>().as_slice(),
        [Component::Normal(_)]
    );
    if !single || backup_time(name, &file.path).is_none() {
        return Err(rule_err(path, &format!("{name} is not one of its backups")));
    }
    let bytes = read_plain(&backups.join(name))?;
    String::from_utf8(bytes).map_err(|_| rule_err(&backups.join(name), "is not UTF-8 text"))
}

#[cfg(test)]
mod tests {
    use super::super::Outcome;
    use super::*;
    use crate::config::{inventory, ConfigRoots};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "yardmaster-write-rules-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn inv(home: &Path, projects: &[PathBuf]) -> Inventory {
        inventory(&ConfigRoots::under(home), projects)
    }

    #[test]
    fn two_backups_in_the_same_millisecond_both_land() {
        let dir = temp("same-ms");
        let path = dir.join("CLAUDE.md");
        let backups = dir.join("backups");
        let first = back_up(&path, b"one\n", &backups).unwrap();
        let second = back_up(&path, b"two\n", &backups).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(&first).unwrap(), b"one\n");
        assert_eq!(fs::read(&second).unwrap(), b"two\n");
        let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
        let (a, b) = (
            backup_time(&name(&first), &path).unwrap(),
            backup_time(&name(&second), &path).unwrap(),
        );
        assert!(a < b);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn diffs_in_hunks() {
        use DiffTag::{Add, Context, Gap, Remove};
        let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\n";
        let new = "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n";
        let (diff, added, removed) = diff_lines(old, new);
        assert_eq!((added, removed), (2, 1));
        let tags: Vec<DiffTag> = diff.iter().map(|d| d.tag).collect();
        assert_eq!(
            tags,
            [
                Context, Remove, Add, Context, Context, Context, Gap, Context, Context, Context,
                Add
            ]
        );
        assert_eq!(diff[1].old, Some(2));
        assert_eq!(diff[2].new, Some(2));
        assert_eq!(diff.last().unwrap().text, "l");
        assert_eq!(diff_lines("x\n", "x\n").0, []);
        let (all_new, added, removed) = diff_lines("", "one\ntwo\n");
        assert_eq!((all_new.len(), added, removed), (2, 2, 0));
    }

    #[test]
    fn relative_imports() {
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(
            import_path(&p("/p/CLAUDE.md"), &p("/p/AGENTS.md")).as_deref(),
            Some("AGENTS.md")
        );
        assert_eq!(
            import_path(&p("/p/.claude/CLAUDE.md"), &p("/p/AGENTS.md")).as_deref(),
            Some("../AGENTS.md")
        );
        assert_eq!(
            import_path(&p("/h/.claude/CLAUDE.md"), &p("/h/.codex/AGENTS.md")).as_deref(),
            Some("../.codex/AGENTS.md")
        );
        assert_eq!(import_path(&p("/a/../CLAUDE.md"), &p("/AGENTS.md")), None);
    }

    #[test]
    fn edits_with_backup_and_refuses_stale_previews() {
        let home = temp("edit");
        let project = home.join("proj");
        fs::create_dir_all(&project).unwrap();
        let claude = project.join("CLAUDE.md");
        fs::write(&claude, "# Rules\nUse tabs.\n").unwrap();
        let backups = home.join("backups");
        let inv = inv(&home, std::slice::from_ref(&project));

        assert_eq!(read_rule(&inv, &claude).unwrap(), "# Rules\nUse tabs.\n");
        let same = plan_rule_edit(&inv, &claude, "# Rules\nUse tabs.\n").unwrap();
        assert_eq!(same.step.kind, PlanKind::Skip);

        let plan = plan_rule_edit(&inv, &claude, "# Rules\nUse spaces.\n").unwrap();
        assert!(plan.writes());
        assert_eq!((plan.added, plan.removed), (1, 1));
        assert_eq!(fs::read_to_string(&claude).unwrap(), "# Rules\nUse tabs.\n");

        let report = apply_rule_edit(&plan, &backups);
        assert_eq!(report.done(), 1, "{report:?}");
        assert_eq!(
            fs::read_to_string(&claude).unwrap(),
            "# Rules\nUse spaces.\n"
        );
        let saved: Vec<_> = fs::read_dir(&backups).unwrap().flatten().collect();
        assert_eq!(saved.len(), 1);
        assert_eq!(
            fs::read_to_string(saved[0].path()).unwrap(),
            "# Rules\nUse tabs.\n"
        );
        // No temporary file is left next to it.
        assert_eq!(fs::read_dir(&project).unwrap().count(), 1);

        // The same plan again: the file changed since its preview.
        let report = apply_rule_edit(&plan, &backups);
        assert_eq!(report.results[0].outcome, Outcome::Refused);
        assert_eq!(
            fs::read_to_string(&claude).unwrap(),
            "# Rules\nUse spaces.\n"
        );
    }

    #[test]
    fn lists_backups_newest_first_and_restores_through_an_edit() {
        let home = temp("backups");
        let project = home.join("proj");
        fs::create_dir_all(&project).unwrap();
        let claude = project.join("CLAUDE.md");
        let agents = project.join("AGENTS.md");
        fs::write(&claude, "# Rules\nUse tabs.\n").unwrap();
        fs::write(&agents, "# Agents\n").unwrap();
        let backups = home.join("data").join("rule-backups");
        let inv = inv(&home, std::slice::from_ref(&project));

        // No backup folder yet: nothing to list.
        let got = list_rule_backups(&inv, &claude, &backups).unwrap();
        assert!(got.is_empty(), "{got:?}");

        let plan = plan_rule_edit(&inv, &claude, "# Rules\nUse spaces.\nWrap at 80.\n").unwrap();
        assert_eq!(apply_rule_edit(&plan, &backups).done(), 1);
        // An older backup, another file's backup, and names that are not backups.
        let flat = flat_name(&claude);
        fs::write(backups.join(format!("1000-{flat}")), "# Old\n").unwrap();
        fs::write(backups.join(format!("2000-{}", flat_name(&agents))), "x\n").unwrap();
        fs::write(backups.join(format!("x1-{flat}")), "nope\n").unwrap();
        fs::write(backups.join(format!("-{flat}")), "nope\n").unwrap();
        fs::write(backups.join("notes.txt"), "nope\n").unwrap();

        let listed = list_rule_backups(&inv, &claude, &backups).unwrap();
        assert_eq!(listed.len(), 2, "{listed:?}");
        assert!(listed[0].taken_ms > listed[1].taken_ms);
        assert_eq!(listed[1].name, format!("1000-{flat}"));
        // Restoring the newest (the text before the edit) changes one line, drops one.
        assert_eq!((listed[0].added, listed[0].removed), (1, 2));
        assert_eq!(listed[0].bytes, "# Rules\nUse tabs.\n".len() as u64);
        assert_eq!((listed[1].added, listed[1].removed), (1, 3));

        // Names outside the folder or of another file are refused.
        for bad in [
            "../CLAUDE.md".to_owned(),
            format!("sub/1000-{flat}"),
            format!("2000-{}", flat_name(&agents)),
            "notes.txt".to_owned(),
        ] {
            assert!(
                read_rule_backup(&inv, &claude, &backups, &bad).is_err(),
                "{bad}"
            );
        }

        // A restore is an edit: dry run, then apply with a backup of the current text.
        let text = read_rule_backup(&inv, &claude, &backups, &listed[0].name).unwrap();
        assert_eq!(text, "# Rules\nUse tabs.\n");
        let restore = plan_rule_edit(&inv, &claude, &text).unwrap();
        assert_eq!((restore.added, restore.removed), (1, 2));
        assert_eq!(
            fs::read_to_string(&claude).unwrap(),
            "# Rules\nUse spaces.\nWrap at 80.\n"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(apply_rule_edit(&restore, &backups).done(), 1);
        assert_eq!(fs::read_to_string(&claude).unwrap(), "# Rules\nUse tabs.\n");
        let after = list_rule_backups(&inv, &claude, &backups).unwrap();
        assert_eq!(after.len(), 3);
        // The newest backup now holds the text the restore replaced.
        assert_eq!(
            read_rule_backup(&inv, &claude, &backups, &after[0].name).unwrap(),
            "# Rules\nUse spaces.\nWrap at 80.\n"
        );
        // Listing compares with the current file: the restored backup is identical.
        assert_eq!((after[1].added, after[1].removed), (0, 0));

        // A file Yardmaster does not edit has no backups to list.
        assert!(list_rule_backups(&inv, &home.join("other.md"), &backups).is_err());
    }

    #[test]
    fn refuses_what_it_does_not_edit() {
        let home = temp("refuse");
        let project = home.join("proj");
        fs::create_dir_all(project.join(".cursor/rules")).unwrap();
        fs::write(project.join(".cursor/rules/a.mdc"), "x\n").unwrap();
        fs::write(project.join("AGENTS.md"), "x\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("AGENTS.md", project.join("CLAUDE.md")).unwrap();
        let inv = inv(&home, std::slice::from_ref(&project));

        let err = plan_rule_edit(&inv, &project.join(".cursor/rules/a.mdc"), "y")
            .unwrap_err()
            .to_string();
        assert!(err.contains("only CLAUDE.md"), "{err}");
        let err = plan_rule_edit(&inv, &home.join("elsewhere.md"), "y")
            .unwrap_err()
            .to_string();
        assert!(err.contains("not a rule file"), "{err}");
        #[cfg(unix)]
        {
            let err = plan_rule_edit(&inv, &project.join("CLAUDE.md"), "y")
                .unwrap_err()
                .to_string();
            assert!(err.contains("is a link"), "{err}");
            let err = plan_drift_fix(&inv, &project.join("CLAUDE.md"))
                .unwrap_err()
                .to_string();
            assert!(err.contains("already loads"), "{err}");
        }
        let err = plan_rule_edit(&inv, &project.join("AGENTS.md"), "a\0b")
            .unwrap_err()
            .to_string();
        assert!(err.contains("NUL"), "{err}");
    }

    #[test]
    fn drift_fix_imports_agents_md() {
        let home = temp("drift");
        let project = home.join("proj");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("AGENTS.md"), "# Rules\nUse tabs.\n").unwrap();
        fs::write(
            project.join("CLAUDE.md"),
            "# Rules\nUse tabs.\nClaude only.\n",
        )
        .unwrap();
        fs::write(project.join("GEMINI.md"), "# Rules\nUse tabs.\n").unwrap();
        let backups = home.join("backups");
        let inventory = inv(&home, std::slice::from_ref(&project));

        let plan = plan_drift_fix(&inventory, &project.join("CLAUDE.md")).unwrap();
        assert_eq!(
            plan.change,
            RuleChange::DriftFix {
                agents_md: project.join("AGENTS.md"),
                import: "@AGENTS.md".into(),
                lines_only_here: 1,
            }
        );
        assert_eq!(apply_rule_edit(&plan, &backups).done(), 1);
        assert_eq!(
            fs::read_to_string(project.join("CLAUDE.md")).unwrap(),
            "@AGENTS.md\n"
        );
        let plan = plan_drift_fix(&inventory, &project.join("GEMINI.md")).unwrap();
        assert_eq!(apply_rule_edit(&plan, &backups).done(), 1);

        // Read again, both pairs now count as imported.
        let after = inv(&home, std::slice::from_ref(&project));
        assert!(after.drift.iter().all(|d| d.state == DriftState::Imported));
        let err = plan_drift_fix(&after, &project.join("CLAUDE.md"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("already loads"), "{err}");
    }

    #[test]
    fn gemini_drift_fix_stays_in_its_folder() {
        let home = temp("gemini");
        fs::create_dir_all(home.join(".codex")).unwrap();
        fs::create_dir_all(home.join(".gemini")).unwrap();
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(home.join(".codex/AGENTS.md"), "a\n").unwrap();
        fs::write(home.join(".gemini/GEMINI.md"), "b\n").unwrap();
        fs::write(home.join(".claude/CLAUDE.md"), "c\n").unwrap();
        let inventory = inv(&home, &[]);
        let err = plan_drift_fix(&inventory, &home.join(".gemini/GEMINI.md"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("own folder"), "{err}");
        let plan = plan_drift_fix(&inventory, &home.join(".claude/CLAUDE.md")).unwrap();
        assert!(matches!(
            &plan.change,
            RuleChange::DriftFix { import, .. } if import == "@../.codex/AGENTS.md"
        ));
    }
}
