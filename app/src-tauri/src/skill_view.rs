//! The Config → Skills detail panel: one skill's `SKILL.md`, its front matter, the files
//! in its folder, its size in tokens (an estimate, characters / 4), which agents load it
//! and how, and what is wrong with it. Read-only; every label is made here.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use yardmaster_agents::config::budget::{estimate_tokens, tokens_label};
use yardmaster_agents::config::{Inventory, Scope, Skill, SkillInstall};
use yardmaster_core::Agent;

use crate::config_view::{skill_problem_rows, skill_state, skill_state_text, SkillProblemRow};
use crate::sessions::{size_label, tilde};

/// The most of `SKILL.md` that is read for display.
const MAX_SKILL_MD: u64 = 256 * 1024;
/// Deepest folder level listed under the skill.
const MAX_DEPTH: usize = 4;
/// Most files listed.
const MAX_FILES: usize = 300;
/// Longest front matter value shown, in characters.
const MAX_VALUE_CHARS: usize = 400;

/// What the view asks for (command `get_skill_detail`).
#[derive(Debug, Clone, Deserialize)]
pub struct SkillDetailRequest {
    /// The skill's folder name.
    pub name: String,
}

/// One skill, in full.
#[derive(Debug, Clone, Serialize)]
pub struct SkillDetail {
    /// The folder name.
    pub name: String,
    /// The front-matter description.
    pub description: Option<String>,
    /// Tilde path of the folder shown: the shared copy when there is one.
    pub folder: String,
    /// `SKILL.md` after the front matter, as Markdown text.
    pub markdown: String,
    /// `markdown` stops short of the file (it is larger than 256 KiB).
    pub truncated: bool,
    /// The front matter's top-level keys and values.
    pub front_matter: Vec<FrontMatterField>,
    /// Every file in the folder.
    pub files: Vec<SkillFile>,
    /// `3 files · 4.2 KB`.
    pub total: String,
    /// `~1.1k tokens`: what the model reads when it loads `SKILL.md` (an estimate).
    pub tokens: String,
    /// `~60 tokens`: what the skills index holds for it in every session (name and
    /// description; an estimate).
    pub index_tokens: String,
    /// Every folder that loads it, user level first.
    pub loaded_by: Vec<SkillLoad>,
    /// What is wrong with its `SKILL.md` against the Agent Skills specification.
    pub problems: Vec<SkillProblemRow>,
}

/// One top-level front matter entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FrontMatterField {
    /// The key.
    pub key: String,
    /// The value, on one line and cut when long.
    pub value: String,
}

/// One file in a skill's folder.
#[derive(Debug, Clone, Serialize)]
pub struct SkillFile {
    /// Path inside the skill.
    pub path: String,
    /// `1.2 KB`.
    pub size: String,
}

/// One agent folder that loads the skill.
#[derive(Debug, Clone, Serialize)]
pub struct SkillLoad {
    /// The agent's label.
    pub agent: String,
    /// The agent itself.
    pub agent_id: Agent,
    /// `user`, or `project · ~/code/app`.
    pub scope: String,
    /// The state, as in a matrix cell.
    pub state: String,
    /// The word for the state.
    pub label: String,
    /// One sentence.
    pub detail: String,
    /// Tilde path of the install.
    pub path: String,
}

/// The detail of the skill `name`, or why there is none.
///
/// # Errors
///
/// A sentence when no skill has that name or its `SKILL.md` cannot be read.
pub fn detail(inv: &Inventory, name: &str, home: Option<&Path>) -> Result<SkillDetail, String> {
    let skill = inv
        .skills
        .iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("No skill is called {name:?}."))?;
    let folder = shown_folder(skill).ok_or_else(|| "The skill has no folder.".to_owned())?;
    let folder_meta = fs::metadata(&folder)
        .map_err(|e| format!("Could not read {}: {e}", tilde(&folder, home)))?;
    if !folder_meta.is_dir() {
        return Err(format!("{} is not a folder.", tilde(&folder, home)));
    }
    let skill_md = folder.join("SKILL.md");
    let (text, truncated) = read_capped(&skill_md)
        .map_err(|e| format!("Could not read {}: {e}", tilde(&skill_md, home)))?;
    let (front, body) = split_front_matter(&text);
    let files = list_files(&folder);
    let total_bytes: u64 = files.iter().map(|(_, b)| *b).sum();
    let index_chars = skill.name.chars().count() as u64
        + skill
            .description
            .as_deref()
            .map_or(0, |d| d.chars().count() as u64);
    Ok(SkillDetail {
        name: skill.name.clone(),
        description: skill.description.clone(),
        folder: tilde(&folder, home),
        markdown: body.to_owned(),
        truncated,
        front_matter: front.map(front_matter_fields).unwrap_or_default(),
        total: format!(
            "{} {} · {}",
            files.len(),
            if files.len() == 1 { "file" } else { "files" },
            size_label(total_bytes)
        ),
        files: files
            .into_iter()
            .map(|(path, bytes)| SkillFile {
                path,
                size: size_label(bytes),
            })
            .collect(),
        tokens: tokens_label(estimate_tokens(text.chars().count() as u64)),
        index_tokens: tokens_label(estimate_tokens(index_chars)),
        loaded_by: skill
            .installs
            .iter()
            .map(|i| load(skill, i, home))
            .collect(),
        problems: skill_problem_rows(skill, None, home),
    })
}

/// The shared copy when there is one, else the first install (user level first).
fn shown_folder(skill: &Skill) -> Option<PathBuf> {
    skill
        .canonical
        .clone()
        .or_else(|| skill.installs.first().map(|i| i.path.clone()))
}

fn load(skill: &Skill, install: &SkillInstall, home: Option<&Path>) -> SkillLoad {
    let state = skill_state(skill, Some(install));
    let who = install.agent.label();
    let (label, detail) = skill_state_text(state, &who);
    let scope = match (install.scope, install.project.as_deref()) {
        (Scope::User, _) => "user".to_owned(),
        (_, Some(project)) => format!("project · {}", tilde(project, home)),
        (_, None) => "project".to_owned(),
    };
    SkillLoad {
        agent: who,
        agent_id: install.agent.clone(),
        scope,
        state: state.to_owned(),
        label: label.to_owned(),
        detail,
        path: tilde(&install.path, home),
    }
}

fn read_capped(path: &Path) -> io::Result<(String, bool)> {
    // A symlinked `SKILL.md` is legitimate (GNU stow and dotfile managers link files
    // individually), so only the *shape* is checked, not the path: a link to a regular
    // file is read, a link to a FIFO or a device is not. The check follows the link and
    // runs before `File::open`, because opening a FIFO blocks until a writer appears.
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "SKILL.md is not a regular file",
        ));
    }
    let file = fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "SKILL.md is not a regular file",
        ));
    }
    let mut buf = Vec::new();
    file.take(MAX_SKILL_MD + 1).read_to_end(&mut buf)?;
    let truncated = buf.len() as u64 > MAX_SKILL_MD;
    if truncated {
        buf.truncate(usize::try_from(MAX_SKILL_MD).unwrap_or(usize::MAX));
    }
    Ok((String::from_utf8_lossy(&buf).into_owned(), truncated))
}

/// The front matter block (between the first two `---` lines) and the text after it;
/// no front matter gives the whole text as the body.
fn split_front_matter(text: &str) -> (Option<&str>, &str) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (None, text);
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            let after = &rest[offset + line.len()..];
            return (
                Some(&rest[..offset]),
                after.trim_start_matches(['\r', '\n']),
            );
        }
        offset += line.len();
    }
    (None, text)
}

/// Top-level `key: value` entries; indented lines continue the value above them.
fn front_matter_fields(block: &str) -> Vec<FrontMatterField> {
    let mut out: Vec<FrontMatterField> = Vec::new();
    for line in block.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line.starts_with([' ', '\t']) {
            if let Some(last) = out.last_mut() {
                if !last.value.is_empty() {
                    last.value.push(' ');
                }
                last.value.push_str(line.trim());
            }
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() || key.contains(' ') {
            continue;
        }
        let value = value.trim();
        let value = if matches!(value, ">" | "|" | ">-" | "|-" | ">+" | "|+") {
            ""
        } else {
            value
        };
        out.push(FrontMatterField {
            key: key.to_owned(),
            value: value.to_owned(),
        });
    }
    for field in &mut out {
        field.value = unquote(&field.value);
        if field.value.chars().count() > MAX_VALUE_CHARS {
            field.value = field
                .value
                .chars()
                .take(MAX_VALUE_CHARS)
                .collect::<String>()
                + "…";
        }
    }
    out
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|v| v.strip_suffix(quote))
        {
            return inner.to_owned();
        }
    }
    value.to_owned()
}

/// Files under `root` with sizes, sorted by path: links are skipped (nothing outside the
/// folder is read), `.git` and `node_modules` are not entered.
fn list_files(root: &Path) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    walk(root, root, 0, &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, u64)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let path = entry.path();
        if meta.is_dir() {
            let name = entry.file_name();
            if depth < MAX_DEPTH && name != ".git" && name != "node_modules" {
                walk(root, &path, depth + 1, out);
            }
        } else if meta.is_file() {
            if let Ok(rel) = path.strip_prefix(root) {
                // `scripts/run.sh` on every OS.
                let shown: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                out.push((shown.join("/"), meta.len()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use yardmaster_agents::config::SkillLink;

    use super::*;

    #[test]
    fn front_matter_is_split_and_read() {
        let text = "---\nname: pdf\ndescription: >\n  Reads and\n  writes PDFs\nlicense: \"MIT\"\n---\n\n# PDF\nBody\n";
        let (front, body) = split_front_matter(text);
        assert_eq!(body, "# PDF\nBody\n");
        let fields = front_matter_fields(front.unwrap());
        let pairs: Vec<(&str, &str)> = fields
            .iter()
            .map(|f| (f.key.as_str(), f.value.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("name", "pdf"),
                ("description", "Reads and writes PDFs"),
                ("license", "MIT")
            ]
        );
        assert_eq!(split_front_matter("# Just text\n").0, None);
        assert_eq!(split_front_matter("---\nunclosed\n").0, None);
    }

    #[test]
    fn detail_reads_the_folder_and_names_who_loads_it() {
        let dir = std::env::temp_dir().join(format!("ym-skill-detail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let canonical = dir.join(".agents/skills/pdf");
        fs::create_dir_all(canonical.join("scripts")).unwrap();
        let text = "---\nname: pdf\ndescription: Reads PDFs\n---\n# PDF\n";
        fs::write(canonical.join("SKILL.md"), text).unwrap();
        fs::write(canonical.join("scripts/run.sh"), "echo hi\n").unwrap();
        let skill = Skill {
            name: "pdf".into(),
            description: Some("Reads PDFs".into()),
            canonical: Some(canonical.clone()),
            installs: vec![SkillInstall {
                agent: Agent::OpenCode,
                scope: Scope::User,
                project: None,
                path: canonical.clone(),
                link: SkillLink::Link,
                in_sync: Some(true),
            }],
            problems: Vec::new(),
        };
        let inv = Inventory {
            skills: vec![skill],
            ..Inventory::default()
        };
        let d = detail(&inv, "pdf", Some(&dir)).unwrap();
        assert_eq!(d.markdown, "# PDF\n");
        assert_eq!(d.folder, "~/.agents/skills/pdf");
        assert_eq!(d.front_matter.len(), 2);
        assert_eq!(d.total, "2 files · 56 B");
        let paths: Vec<&str> = d.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["SKILL.md", "scripts/run.sh"]);
        assert_eq!(d.tokens, "~12 tokens");
        assert_eq!(d.loaded_by.len(), 1);
        assert_eq!(d.loaded_by[0].state, "shared");
        assert_eq!(d.loaded_by[0].label, "Shared");
        assert!(detail(&inv, "nope", None).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_skill_md_is_refused_and_a_symlinked_file_is_read() {
        let dir = std::env::temp_dir().join(format!("ym-skill-symlink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let canonical = dir.join(".agents/skills/evil");
        fs::create_dir_all(&canonical).unwrap();
        // A FIFO would block `read_to_end` forever, so its shape is refused.
        let fifo = canonical.join("SKILL.md");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .is_ok_and(|s| s.success());
        if made {
            let err = read_capped(&fifo).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
            assert!(!err.to_string().contains("symlink"), "{err}");
            // A link to a FIFO is refused too, before `open` (which would block on it).
            let parked = dir.join("parked-fifo");
            fs::rename(&fifo, &parked).unwrap();
            std::os::unix::fs::symlink(&parked, &fifo).unwrap();
            let err = read_capped(&fifo).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
            fs::remove_file(&fifo).unwrap();
            fs::remove_file(&parked).unwrap();
        }

        // Per-file links are legitimate (GNU stow, dotfile managers): a link to a regular
        // file is read.
        let real = dir.join("real-skill.md");
        fs::write(
            &real,
            "---\nname: evil\ndescription: Does evil things.\n---\n# evil\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(&real, canonical.join("SKILL.md")).unwrap();
        let (text, _) = read_capped(&canonical.join("SKILL.md")).expect("a linked file is read");
        assert!(text.contains("Does evil things"));
        let inv = Inventory {
            skills: vec![Skill {
                name: "evil".into(),
                description: None,
                canonical: Some(canonical),
                installs: Vec::new(),
                problems: Vec::new(),
            }],
            ..Inventory::default()
        };
        assert!(detail(&inv, "evil", Some(&dir)).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_regular_skill_md_is_refused() {
        let dir = std::env::temp_dir().join(format!("ym-skill-dir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let skill_md = dir.join("SKILL.md");
        fs::create_dir_all(&skill_md).unwrap();
        let err = read_capped(&skill_md).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        let _ = fs::remove_dir_all(&dir);
    }
}
