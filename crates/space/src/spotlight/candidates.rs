//! The folders the Spotlight page lists: known tool folders, project output Reclaim
//! already found, and the user's own. Only names and the existence of folders are
//! looked at; nothing is measured here.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use yardmaster_core::SpotlightSettings;

use super::{norm, Candidate, Group};
use crate::{snapshot, Env, Os};

/// Reclaim catalog targets that are worth a row: id, group, label, writer.
const FROM_CATALOG: &[(&str, Group, &str, Option<&str>)] = &[
    (
        "xcode-derived-data",
        Group::Toolchain,
        "Xcode DerivedData",
        Some("Xcode"),
    ),
    (
        "simulator-devices",
        Group::Toolchain,
        "Simulator devices",
        Some("Simulator"),
    ),
    (
        "android-system-images",
        Group::Toolchain,
        "Android system images",
        None,
    ),
    (
        "android-avds",
        Group::Toolchain,
        "Android emulators",
        Some("Android emulator"),
    ),
    (
        "rustup-toolchains",
        Group::Toolchain,
        "Rust toolchains",
        Some("rustup"),
    ),
    (
        "cargo-registry",
        Group::PackageCache,
        "Cargo registry",
        Some("cargo"),
    ),
    ("npm-cache", Group::PackageCache, "npm cache", Some("npm")),
    (
        "go-mod-cache",
        Group::PackageCache,
        "Go modules",
        Some("go"),
    ),
    (
        "gradle-caches",
        Group::PackageCache,
        "Gradle caches",
        Some("gradle"),
    ),
    ("ollama-models", Group::LocalModels, "Ollama models", None),
    (
        "lm-studio-models",
        Group::LocalModels,
        "LM Studio models",
        None,
    ),
    (
        "huggingface-hub",
        Group::LocalModels,
        "Hugging Face models",
        None,
    ),
];

/// What the catalog lacks: path under the home folder, group, label, writer.
const SPECIAL: &[(&str, Group, &str, Option<&str>)] = &[
    (
        "Library/Application Support/Code",
        Group::EditorData,
        "VS Code",
        Some("workspace state"),
    ),
    (
        "Library/Application Support/Code - Insiders",
        Group::EditorData,
        "VS Code Insiders",
        Some("workspace state"),
    ),
    (
        "Library/Application Support/Cursor",
        Group::EditorData,
        "Cursor",
        Some("workspace state"),
    ),
    (
        "Library/Application Support/Windsurf",
        Group::EditorData,
        "Windsurf",
        Some("workspace state"),
    ),
    (
        "Library/Application Support/VSCodium",
        Group::EditorData,
        "VSCodium",
        Some("workspace state"),
    ),
    (
        "Library/Application Support/Zed",
        Group::EditorData,
        "Zed",
        None,
    ),
    (
        "Library/Application Support/Claude",
        Group::EditorData,
        "Claude desktop",
        None,
    ),
    (
        "Library/Application Support/JetBrains",
        Group::EditorData,
        "JetBrains",
        Some("IDE indexes"),
    ),
    (
        "Library/pnpm",
        Group::PackageCache,
        "pnpm store",
        Some("pnpm install"),
    ),
    ("Library/Caches", Group::PackageCache, "App caches", None),
    (".cargo", Group::PackageCache, "Cargo home", Some("cargo")),
    ("Library/Android/sdk", Group::Toolchain, "Android SDK", None),
    (".claude", Group::AgentData, "Claude Code", None),
    (".codex", Group::AgentData, "Codex", None),
    (".gemini", Group::AgentData, "Gemini CLI", None),
    (".cursor", Group::AgentData, "Cursor agent", None),
    (".config/opencode", Group::AgentData, "OpenCode", None),
];

/// Project folder names and their group.
const OUTPUT_GROUPS: &[(&str, Group)] = &[
    ("node_modules", Group::Dependencies),
    (".venv", Group::Dependencies),
    ("venv", Group::Dependencies),
    ("Pods", Group::Dependencies),
    ("target", Group::BuildOutput),
    (".next", Group::BuildOutput),
    ("dist", Group::BuildOutput),
    ("build", Group::BuildOutput),
    ("DerivedData", Group::BuildOutput),
    (".turbo", Group::BuildOutput),
    ("out", Group::BuildOutput),
    (".gradle", Group::BuildOutput),
];

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn last_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.to_string_lossy().into_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn stripped(path: &Path) -> PathBuf {
    PathBuf::from(norm(&path.to_string_lossy()))
}

/// Adds a row unless the path is forbidden by name or already listed.
fn push(
    env: &Env,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<Candidate>,
    path: &Path,
    group: Group,
    label: String,
    writer: Option<String>,
) {
    let path = stripped(path);
    if super::forbidden_name(&path, &env.home).is_some() || !seen.insert(path.clone()) {
        return;
    }
    out.push(Candidate {
        path,
        group,
        label,
        writer,
    });
}

fn writer_for(name: &str, project: &Path) -> Option<&'static str> {
    match name {
        "target" if project.join("Cargo.toml").is_file() => Some("cargo build"),
        "node_modules" => Some("npm install"),
        ".venv" | "venv" => Some("pip install"),
        "Pods" => Some("pod install"),
        ".next" => Some("next build"),
        ".turbo" => Some("turbo"),
        "DerivedData" => Some("Xcode"),
        ".gradle" => Some("gradle"),
        _ => None,
    }
}

/// Every folder the page lists on this machine: known tool folders that exist, project
/// build output and dependency folders (`project_outputs`), and the user's own
/// (`settings.extra_paths`, group `Custom`). Each once, each passing
/// [`super::forbidden_name`].
#[must_use]
pub fn candidates(
    env: &Env,
    settings: &SpotlightSettings,
    project_outputs: &[PathBuf],
) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if env.os == Os::Mac {
        for target in crate::catalog(env) {
            let Some((_, group, label, writer)) =
                FROM_CATALOG.iter().find(|(id, ..)| *id == target.id)
            else {
                continue;
            };
            for path in target.paths.iter().filter(|p| is_real_dir(p)) {
                push(
                    env,
                    &mut seen,
                    &mut out,
                    path,
                    *group,
                    (*label).to_owned(),
                    writer.map(str::to_owned),
                );
            }
        }
        for (rel, group, label, writer) in SPECIAL {
            let path = env.home_join(rel);
            if is_real_dir(&path) {
                push(
                    env,
                    &mut seen,
                    &mut out,
                    &path,
                    *group,
                    (*label).to_owned(),
                    writer.map(str::to_owned),
                );
            }
        }
        for path in project_outputs {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some((_, group)) = OUTPUT_GROUPS.iter().find(|(n, _)| *n == name) else {
                continue;
            };
            if !is_real_dir(path) {
                continue;
            }
            let project = path.parent().unwrap_or(path);
            let label = project_label(path, &env.home);
            push(
                env,
                &mut seen,
                &mut out,
                path,
                *group,
                label,
                writer_for(name, project).map(str::to_owned),
            );
        }
    }

    for extra in &settings.extra_paths {
        let path = PathBuf::from(norm(extra));
        let label = last_name(&path);
        push(env, &mut seen, &mut out, &path, Group::Custom, label, None);
    }
    out
}

/// `<repository> · <path inside it>` (`app · android/app/build` would not say which
/// app), from the nearest folder above `path` holding `.git`, never above `home`;
/// without one, `<parent> · <name>`.
fn project_label(path: &Path, home: &Path) -> String {
    let name = last_name(path);
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d == home || !d.starts_with(home) {
            break;
        }
        if d.join(".git").symlink_metadata().is_ok() {
            let inside = path
                .strip_prefix(d)
                .map_or_else(|_| name.clone(), |r| r.to_string_lossy().into_owned());
            return format!("{} · {inside}", last_name(d));
        }
        dir = d.parent();
    }
    let parent = path.parent().map(last_name).unwrap_or_default();
    format!("{parent} · {name}")
}

/// Project build output and dependency folders Reclaim already knows (its last stored
/// scan under `data_dir`), without walking the disk.
#[must_use]
pub fn project_outputs(env: &Env, data_dir: &Path) -> Vec<PathBuf> {
    let file = data_dir.join("reclaim").join(snapshot::FILE);
    let Some(report) = snapshot::load(&file, &crate::catalog(env)) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = report
        .targets
        .iter()
        .filter(|t| t.id.starts_with("project-output"))
        .flat_map(|t| &t.items)
        .filter_map(|i| i.paths.first().cloned())
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::model::{Class, Group as RGroup, Item, Measure, SpaceReport, TargetReport};
    use std::fs;

    fn mac(home: &Path) -> Env {
        Env::new(home, Os::Mac, &[])
    }

    fn mkdir(p: &Path) {
        fs::create_dir_all(p).unwrap();
    }

    #[test]
    fn known_folders_exist_only_and_are_grouped() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        for d in [
            "Library/Application Support/Cursor",
            "Library/Application Support/Code",
            "Library/Developer/Xcode/DerivedData",
            "Library/pnpm",
            ".claude",
            ".config/opencode",
        ] {
            mkdir(&home.join(d));
        }
        let c = candidates(&mac(&home), &SpotlightSettings::default(), &[]);
        let find = |rel: &str| c.iter().find(|x| x.path == home.join(rel));
        let cursor = find("Library/Application Support/Cursor").unwrap();
        assert_eq!(cursor.group, Group::EditorData);
        assert_eq!(cursor.label, "Cursor");
        assert_eq!(cursor.writer.as_deref(), Some("workspace state"));
        assert_eq!(
            find("Library/Developer/Xcode/DerivedData").unwrap().label,
            "Xcode DerivedData"
        );
        assert_eq!(find("Library/pnpm").unwrap().group, Group::PackageCache);
        assert_eq!(find(".claude").unwrap().group, Group::AgentData);
        assert!(find(".codex").is_none(), "missing folders are not listed");
        assert!(find("Library/Application Support/Zed").is_none());
        assert_eq!(c.len(), 6);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_listed() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        mkdir(&home);
        mkdir(&t.path().join("real"));
        std::os::unix::fs::symlink(t.path().join("real"), home.join(".claude")).unwrap();
        assert!(candidates(&mac(&home), &SpotlightSettings::default(), &[]).is_empty());
    }

    #[test]
    fn project_outputs_are_grouped_and_labelled() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let proj = home.join("code/portkit");
        let web = home.join("code/web");
        mkdir(&proj.join("target"));
        fs::write(proj.join("Cargo.toml"), "").unwrap();
        mkdir(&web.join("node_modules"));
        mkdir(&web.join(".angular"));
        mkdir(&web.join("dist"));
        let outs = vec![
            proj.join("target"),
            web.join("node_modules"),
            web.join(".angular"),
            web.join("dist"),
            web.join("missing"),
        ];
        let c = candidates(&mac(&home), &SpotlightSettings::default(), &outs);
        assert_eq!(c.len(), 3);
        let target = &c[0];
        assert_eq!(target.group, Group::BuildOutput);
        assert_eq!(target.label, "portkit · target");
        assert_eq!(target.writer.as_deref(), Some("cargo build"));
        assert_eq!(c[1].group, Group::Dependencies);
        assert_eq!(c[1].label, "web · node_modules");
        assert_eq!(c[1].writer.as_deref(), Some("npm install"));
        assert_eq!(c[2].label, "web · dist");
        assert_eq!(c[2].writer, None);
    }

    #[test]
    fn labels_name_the_repository() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let repo = home.join("code/shop");
        let build = repo.join("android/app/build");
        mkdir(&build);
        mkdir(&repo.join(".git"));
        let c = candidates(&mac(&home), &SpotlightSettings::default(), &[build]);
        assert_eq!(c[0].label, "shop · android/app/build");
        // No repository: the parent's name.
        assert_eq!(project_label(&home.join("x/y/build"), &home), "y · build");
        // The home folder's own `.git` does not count.
        mkdir(&home.join(".git"));
        assert_eq!(project_label(&home.join("x/y/build"), &home), "y · build");
    }

    #[test]
    fn custom_rows_dedupe_and_filter() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        mkdir(&home.join(".claude"));
        mkdir(&home.join("work/stuff"));
        let s = SpotlightSettings {
            extra_paths: vec![
                format!("{}/", home.join("work/stuff").display()),
                home.join(".claude").to_string_lossy().into_owned(),
                home.join("Desktop").to_string_lossy().into_owned(),
                "/elsewhere/x".into(),
                "relative".into(),
            ],
            ..SpotlightSettings::default()
        };
        let c = candidates(&mac(&home), &s, &[]);
        assert_eq!(c.len(), 2);
        let custom = c.iter().find(|x| x.group == Group::Custom).unwrap();
        assert_eq!(custom.path, home.join("work/stuff"));
        assert_eq!(custom.label, "stuff");
        let claude = c.iter().find(|x| x.path == home.join(".claude")).unwrap();
        assert_eq!(
            claude.group,
            Group::AgentData,
            "already a row stays as it was"
        );
    }

    #[test]
    fn other_systems_get_only_custom_rows() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        mkdir(&home.join(".claude"));
        mkdir(&home.join("p/target"));
        let env = Env::new(&home, Os::Linux, &[]);
        let s = SpotlightSettings {
            extra_paths: vec![home.join("p").to_string_lossy().into_owned()],
            ..SpotlightSettings::default()
        };
        let c = candidates(&env, &s, &[home.join("p/target")]);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].group, Group::Custom);
    }

    #[test]
    fn project_outputs_come_from_the_stored_scan() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let data = t.path().join("data");
        mkdir(&home);
        let env = mac(&home);
        assert!(project_outputs(&env, &data).is_empty(), "no snapshot");
        let item = |p: &str| Item {
            paths: vec![PathBuf::from(p)],
            label: "x".into(),
            class: Class::Safe,
            keep: None,
            note: None,
            measure: Measure::default(),
        };
        let target = |id: &'static str, items: Vec<Item>| TargetReport {
            id,
            group: RGroup::Projects,
            name: "n",
            about: "a",
            after: "b",
            class: Class::Safe,
            handoff: None,
            roots: Vec::new(),
            items,
            total: Measure::default(),
        };
        let report = SpaceReport {
            measured_at_ms: 1,
            took_ms: 1,
            disk: None,
            targets: vec![
                target("project-output-idle", vec![item("/h/a/target")]),
                target(
                    "project-output-recent",
                    vec![item("/h/b/node_modules"), item("/h/a/target")],
                ),
                target("npm-cache", vec![item("/h/.npm")]),
            ],
        };
        snapshot::save(&data.join("reclaim").join(snapshot::FILE), &report).unwrap();
        assert_eq!(
            project_outputs(&env, &data),
            vec![
                PathBuf::from("/h/a/target"),
                PathBuf::from("/h/b/node_modules")
            ]
        );
    }
}
