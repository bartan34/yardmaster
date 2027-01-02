//! Project build output: `node_modules`, `target`, `.venv`, and the like, found only
//! under the folders [`Env::project_roots`] names (the folders agents were started in
//! and the folders the user added). The home folder is never crawled.
//!
//! A folder counts as build output only when a marker file next to it names it
//! (`Cargo.toml` → `target`, `package.json` → `node_modules`, …; the marker table is
//! adapted from kondo, tbillington/kondo, MIT) and, inside a git repository, git
//! ignores it (`git check-ignore`, read-only) and tracks no file inside it (`git
//! ls-files`: a file added with `git add -f` to an ignored folder is someone's work). A
//! folder git tracks, or one in a repository git cannot read, is never offered.
//!
//! Projects split in two by their last activity (the newest change anywhere in the
//! project's own files, other than build output and dependency trees, and its
//! repository's `index`, `HEAD`, and `logs/HEAD`): untouched for [`IDLE_DAYS`] days is
//! [`crate::Class::Safe`], anything newer waits for review. So does a project whose
//! activity is not known: more than [`MAX_ACTIVITY_ENTRIES`] entries, a folder in it
//! that cannot be read, or no git repository around it (nothing then shows that git
//! ignores the folder).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::env::Env;
use crate::model::{Class, ItemSpec};
use crate::size::par_map;

/// A project untouched this many days counts as idle.
pub const IDLE_DAYS: u64 = 30;
/// How deep below a root projects are looked for (a root's own folder is depth 0).
pub const MAX_DEPTH: usize = 4;
/// At most this many folders are listed per root, so a wide root stays quick.
pub const MAX_DIRS: usize = 5_000;
/// At most this many entries of a project are looked at for its last activity; a
/// bigger project counts as recent.
pub const MAX_ACTIVITY_ENTRIES: usize = 10_000;
/// How deep below a project its files are looked at for its last activity.
const ACTIVITY_DEPTH: usize = 8;
/// git gets this long per repository.
const GIT_TIMEOUT: Duration = Duration::from_secs(5);
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// Which output folders a marker names. A marker ending in `/` is a folder whose name
/// ends with the rest (`.xcodeproj/`). Adapted from kondo's project types (MIT).
const RULES: &[(&str, &[&str])] = &[
    ("Cargo.toml", &["target"]),
    (
        "package.json",
        &[
            "node_modules",
            ".next",
            ".nuxt",
            ".svelte-kit",
            ".turbo",
            ".parcel-cache",
            ".angular",
            ".nx",
            ".astro",
            ".docusaurus",
            ".expo",
            "coverage",
            "storybook-static",
            ".vite",
            ".output",
            ".vercel/output",
        ],
    ),
    ("angular.json", &[".angular"]),
    ("nx.json", &[".nx"]),
    (
        "pyproject.toml",
        &[
            ".venv",
            "__pycache__",
            ".pytest_cache",
            ".mypy_cache",
            ".ruff_cache",
            ".tox",
            ".nox",
        ],
    ),
    (
        "requirements.txt",
        &[
            ".venv",
            "__pycache__",
            ".pytest_cache",
            ".mypy_cache",
            ".ruff_cache",
            ".tox",
            ".nox",
        ],
    ),
    ("Podfile", &["Pods"]),
    ("pubspec.yaml", &[".dart_tool", "build"]),
    ("build.gradle", &["build", ".gradle", ".cxx"]),
    ("build.gradle.kts", &["build", ".gradle", ".cxx"]),
    ("settings.gradle", &["build", ".gradle", ".cxx"]),
    ("settings.gradle.kts", &["build", ".gradle", ".cxx"]),
    ("tox.ini", &[".tox"]),
    ("noxfile.py", &[".nox"]),
    (".xcodeproj/", &["build"]),
    ("Package.swift", &[".build"]),
    ("pom.xml", &["target"]),
    ("build.sbt", &["target"]),
    ("mix.exs", &["_build", "deps", ".elixir_ls"]),
    ("build.zig", &[".zig-cache", "zig-cache", "zig-out"]),
    ("stack.yaml", &[".stack-work"]),
    ("composer.json", &["vendor"]),
    ("Gemfile", &[".bundle", "vendor/bundle"]),
    ("elm.json", &["elm-stuff"]),
    ("deps.edn", &[".cpcache"]),
    ("cabal.project", &["dist-newstyle"]),
    ("*.cabal", &["dist-newstyle"]),
    ("pixi.toml", &[".pixi"]),
    ("*.ipynb", &[".ipynb_checkpoints"]),
    ("*.tf", &[".terraform"]),
    ("project.godot", &[".godot"]),
    (
        "*.uproject",
        &["Intermediate", "Saved", "DerivedDataCache", "Binaries"],
    ),
    (
        "ProjectSettings/ProjectVersion.txt",
        &["Library", "Temp", "obj"],
    ),
];

/// Rules whose outputs are offered only while a proof file exists (relative to the
/// project folder): a `bin` or `obj` without `obj/project.assets.json` may be hand-made
/// content, a `build` without `CMakeCache.txt` is not a CMake build folder. No proof,
/// not offered at all.
const GATED: &[(&str, &[(&str, &str)])] = &[
    ("*.csproj", DOTNET),
    ("*.fsproj", DOTNET),
    ("*.sln", DOTNET),
    (
        "CMakeLists.txt",
        &[
            ("build", "build/CMakeCache.txt"),
            ("cmake-build-debug", "cmake-build-debug/CMakeCache.txt"),
            ("cmake-build-release", "cmake-build-release/CMakeCache.txt"),
        ],
    ),
];

/// .NET: `dotnet restore` writes `obj/project.assets.json`.
const DOTNET: &[(&str, &str)] = &[
    ("bin", "obj/project.assets.json"),
    ("obj", "obj/project.assets.json"),
];

/// What a tool leaves inside its own build folder, relative to it. An output of that
/// name without any of them is still offered, but only for review.
const PROOFS: &[(&str, &[&str])] = &[
    // Cargo writes both at the top of `target` (the tag since 1.x).
    ("target", &["CACHEDIR.TAG", ".rustc_info.json"]),
    // Python's venv, virtualenv, and uv all write it.
    (".venv", &["pyvenv.cfg"]),
    // npm (hidden lockfile), pnpm, Yarn 1, and Yarn Berry's node-modules linker.
    (
        "node_modules",
        &[
            ".package-lock.json",
            ".modules.yaml",
            ".yarn-integrity",
            ".yarn-state.yml",
        ],
    ),
];

/// The note of an output that lacks its proof.
const NO_PROOF_NOTE: &str = "No build marker inside; check before moving";

/// The first 43 bytes of a `CACHEDIR.TAG` that marks a cache folder (bford.info/cachedir).
const CACHEDIR_SIGNATURE: &str = "Signature: 8a477f597d28d172789f06886806bc55";

/// Folders never walked into: dependency trees (hidden folders, `.git` among them, are
/// skipped as well).
const NEVER_ENTER: &[&str] = &["node_modules", "Pods", "vendor", "target"];

/// Which projects a target takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Age {
    /// Untouched for [`IDLE_DAYS`] days.
    Idle,
    /// Touched more recently.
    Recent,
}

/// One output folder found under a root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// The project folder (where the marker is).
    pub project: PathBuf,
    /// The output folder.
    pub path: PathBuf,
    /// The project's last activity, Unix ms. When the walk was told a cutoff (see
    /// [`find_with`]), it stops at the first change at or after it, so this is then
    /// that change, not necessarily the newest: the project is recent either way.
    pub active_ms: Option<u64>,
    /// True when the folder lacks the file its tool leaves inside it (a Cargo `target`
    /// without `CACHEDIR.TAG`): offered for review only.
    pub unproven: bool,
    /// How the folder comes back (`Comes back with cargo build`), or why it needs a
    /// look first.
    pub note: String,
}

/// Walker threads for the per-project work (activity walks, `git check-ignore`) when
/// no [`session`] says otherwise.
const PROJECT_THREADS: usize = 8;

/// What one resolve session found under one root: its outputs (git-checked) and the
/// moment their ages are judged at.
struct Found {
    now_ms: u64,
    outputs: Vec<Output>,
}

#[derive(Default)]
struct Session {
    threads: usize,
    roots: HashMap<PathBuf, Found>,
}

thread_local! {
    /// Set while [`session`] runs on this thread.
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

/// Runs `f` with one project discovery per root: the idle and the recent targets
/// share the same walk, git answers, and moment, so an output is in exactly one of
/// them, and a root is not walked twice. Nothing is kept once `f` returns, so a later
/// resolve (the cleaner's re-check) always reads the disk again. `threads` bounds the
/// per-project work (0: the default). Nested calls join the outer session.
pub(crate) fn session<R>(threads: usize, f: impl FnOnce() -> R) -> R {
    // Closed even when `f` panics, so a later call on this thread starts clean.
    struct Close(bool);
    impl Drop for Close {
        fn drop(&mut self) {
            if self.0 {
                SESSION.with(|s| *s.borrow_mut() = None);
            }
        }
    }
    let opened = SESSION.with(|s| {
        let mut s = s.borrow_mut();
        if s.is_some() {
            return false;
        }
        *s = Some(Session {
            threads,
            roots: HashMap::new(),
        });
        true
    });
    let _close = Close(opened);
    f()
}

/// The outputs under `root` (git-checked) and the moment to judge them at: the
/// session's when one runs and already looked at `root`, else a fresh discovery.
fn discovered(root: &Path, now_ms: u64) -> (Vec<Output>, u64) {
    let cached = SESSION.with(|s| {
        s.borrow()
            .as_ref()
            .and_then(|s| s.roots.get(root))
            .map(|f| (f.outputs.clone(), f.now_ms))
    });
    if let Some(hit) = cached {
        return hit;
    }
    let threads = SESSION.with(|s| s.borrow().as_ref().map_or(0, |s| s.threads));
    let threads = if threads == 0 {
        PROJECT_THREADS
    } else {
        threads
    };
    let mut outputs = find_with(root, Some(recent_from(now_ms)), threads);
    keep_ignored(
        &mut outputs,
        &|repo, rel| ignored_untracked(repo, rel),
        threads,
    );
    SESSION.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            s.roots.insert(
                root.to_path_buf(),
                Found {
                    now_ms,
                    outputs: outputs.clone(),
                },
            );
        }
    });
    (outputs, now_ms)
}

/// The first moment that still counts as recent at `now_ms`: a change at or after it
/// makes a project recent, whatever else the walk would find.
fn recent_from(now_ms: u64) -> u64 {
    now_ms.saturating_sub(IDLE_DAYS * DAY_MS) + 1
}

/// The output folders of the projects under `root` whose age is `age` at `now_ms`, as
/// items named by their path from the root's own folder (`code/site/node_modules`).
/// Inside a git repository only folders git ignores.
#[must_use]
pub fn items(root: &Path, age: Age, now_ms: u64) -> Vec<ItemSpec> {
    let (found, now_ms) = discovered(root, now_ms);
    found
        .into_iter()
        .filter(|o| {
            // Outside a repository nothing shows the folder is build output git
            // ignores: always review.
            let known = repository(&o.project).is_some();
            let age_now = if known {
                age_of(o.active_ms, now_ms)
            } else {
                Age::Recent
            };
            age_now == age
        })
        .map(|o| {
            let label = label(root, &o.path);
            let mut spec = ItemSpec::one(o.path, label);
            if o.unproven {
                spec.class = Some(Class::Review);
            }
            spec.note = Some(o.note);
            spec
        })
        .collect()
}

/// [`Unit::Custom`](crate::Unit::Custom) for idle projects.
pub(crate) fn idle_items(root: &Path, _env: &Env) -> Vec<ItemSpec> {
    items(root, Age::Idle, now_ms())
}

/// [`Unit::Custom`](crate::Unit::Custom) for recent projects.
pub(crate) fn recent_items(root: &Path, _env: &Env) -> Vec<ItemSpec> {
    items(root, Age::Recent, now_ms())
}

fn age_of(active_ms: Option<u64>, now_ms: u64) -> Age {
    match active_ms {
        Some(t) if now_ms.saturating_sub(t) >= IDLE_DAYS * DAY_MS => Age::Idle,
        // Unknown activity is treated as recent: review, never quick clean.
        _ => Age::Recent,
    }
}

/// The output's path from the root's own folder (`code/site/node_modules` under
/// `~/code`), so two projects with the same name stay apart.
fn label(root: &Path, path: &Path) -> String {
    let from = root.parent().unwrap_or(root);
    slashed(path.strip_prefix(from).unwrap_or(path))
}

/// Every output folder under `root`, breadth first, at most [`MAX_DEPTH`] deep and
/// [`MAX_DIRS`] folders. Links are never followed; hidden folders, output folders,
/// and dependency trees are never walked into. Output folders that hold no regular
/// files (empty, or only folders and links) are left out, unless a folder inside cannot
/// be read.
#[must_use]
pub fn find(root: &Path) -> Vec<Output> {
    find_with(root, None, PROJECT_THREADS)
}

/// A folder holding at least one output folder: the outputs its markers name (left
/// out of its activity) and the ones that exist.
struct Project {
    dir: PathBuf,
    named: Vec<String>,
    present: Vec<String>,
}

/// `dir/rel` for a `/`-separated `rel` (`vendor/bundle`), joined part by part.
fn join_rel(dir: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(dir.to_path_buf(), |p, part| p.join(part))
}

/// Whether `path` is a real folder (a link to one is not).
fn real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Whether `path` is a regular file (a link to one is not).
fn real_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

/// Whether `dir` holds at least one regular file anywhere inside it, without following
/// links. Stops at the first real file so large build folders stay cheap to check. If
/// `dir` or any folder inside it cannot be read, returns `true` so the row stays listed.
fn has_real_file(dir: &Path) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let read = match fs::read_dir(&cur) {
            Ok(read) => read,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if cur == dir {
                    return false;
                }
                continue;
            }
            Err(_) => return true,
        };
        for entry in read {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return true,
            };
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return true,
            };
            if kind.is_file() {
                return true;
            }
            if kind.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    false
}

/// Whether `dir` holds a `CACHEDIR.TAG` that starts with the standard signature.
fn tagged_cache(dir: &Path) -> bool {
    let tag = dir.join("CACHEDIR.TAG");
    if !real_file(&tag) {
        return false;
    }
    let mut head = [0u8; CACHEDIR_SIGNATURE.len()];
    fs::File::open(&tag)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && head == *CACHEDIR_SIGNATURE.as_bytes()
}

/// Whether the output `name` of the project `dir` lacks the proof its tool leaves
/// inside it ([`PROOFS`]). Outputs with no known proof never lack one; `target` is
/// judged only beside a `Cargo.toml` (Maven and sbt use the name too).
fn lacks_proof(dir: &Path, name: &str) -> bool {
    let Some((_, files)) = PROOFS.iter().find(|(n, _)| *n == name) else {
        return false;
    };
    if name == "target" && !real_file(&dir.join("Cargo.toml")) {
        return false;
    }
    let inside = dir.join(name);
    !files.iter().any(|f| real_file(&inside.join(f)))
}

/// The JavaScript package manager a project uses, from its lockfile (`npm` when none).
fn js_manager(dir: &Path) -> &'static str {
    let has = |f: &str| real_file(&dir.join(f));
    if has("pnpm-lock.yaml") {
        "pnpm"
    } else if has("yarn.lock") {
        "yarn"
    } else if has("bun.lockb") || has("bun.lock") {
        "bun"
    } else {
        "npm"
    }
}

/// One short phrase on how the output `name` of the project `dir` comes back.
fn comes_back(dir: &Path, name: &str) -> String {
    let how = match name {
        "target" if real_file(&dir.join("Cargo.toml")) => "cargo build".to_owned(),
        "node_modules" => format!("{} install", js_manager(dir)),
        ".venv" if real_file(&dir.join("uv.lock")) => "uv sync".to_owned(),
        ".venv" => "pip install".to_owned(),
        "Pods" => "pod install".to_owned(),
        "vendor" => "composer install".to_owned(),
        ".bundle" | "vendor/bundle" => "bundle install".to_owned(),
        ".terraform" => "terraform init".to_owned(),
        ".pixi" => "pixi install".to_owned(),
        _ => return "Comes back on the next build".to_owned(),
    };
    format!("Comes back with {how}")
}

/// [`find`], judging the projects' activity on up to `threads` threads. With
/// `recent_from`, a project's activity walk stops at the first change at or after that
/// moment (the project is recent whatever else it holds), so a busy project costs a
/// few reads instead of up to [`MAX_ACTIVITY_ENTRIES`].
fn find_with(root: &Path, recent_from: Option<u64>, threads: usize) -> Vec<Output> {
    // List the folders first (cheap), then judge the projects that hold an output
    // folder in parallel: their activity walks are most of the time.
    let mut projects: Vec<Project> = Vec::new();
    let mut queue = std::collections::VecDeque::from([(root.to_path_buf(), 0usize)]);
    let mut listed = 0usize;
    while let Some((dir, depth)) = queue.pop_front() {
        if listed >= MAX_DIRS {
            break;
        }
        listed += 1;
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for entry in read.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if kind.is_dir() {
                dirs.push(name);
            } else if kind.is_file() {
                files.push(name);
            }
        }
        let mut outputs = outputs_named(&dir, &files, &dirs);
        // A folder marked with `CACHEDIR.TAG` is a cache whatever its name.
        for d in &dirs {
            if d != ".git" && !outputs.contains(d) && tagged_cache(&dir.join(d)) {
                outputs.push(d.clone());
            }
        }
        // A marker without its output folder (a `Cargo.toml` never built) offers
        // nothing, so its activity is never needed.
        let present: Vec<String> = outputs
            .iter()
            .filter(|name| real_dir(&join_rel(&dir, name)))
            .cloned()
            .collect();
        if !present.is_empty() {
            projects.push(Project {
                dir: dir.clone(),
                named: outputs.clone(),
                present,
            });
        }
        if depth < MAX_DEPTH {
            let mut next: Vec<&String> = dirs
                .iter()
                .filter(|d| {
                    !d.starts_with('.')
                        && !NEVER_ENTER.contains(&d.as_str())
                        && !outputs.iter().any(|o| o == *d)
                })
                .collect();
            next.sort();
            queue.extend(next.into_iter().map(|d| (dir.join(d), depth + 1)));
        }
    }
    let judged = par_map(&projects, threads, |p| {
        let present: Vec<String> = p
            .present
            .iter()
            .filter(|name| has_real_file(&join_rel(&p.dir, name)))
            .cloned()
            .collect();
        if present.is_empty() {
            return (present, None);
        }
        let active_ms = activity_until(&p.dir, &p.named, recent_from);
        (present, active_ms)
    });
    let mut out = Vec::new();
    for (p, (present, active_ms)) in projects.into_iter().zip(judged) {
        for name in &present {
            let unproven = lacks_proof(&p.dir, name);
            let note = if unproven {
                NO_PROOF_NOTE.to_owned()
            } else {
                comes_back(&p.dir, name)
            };
            out.push(Output {
                project: p.dir.clone(),
                path: join_rel(&p.dir, name),
                active_ms,
                unproven,
                note,
            });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Whether `marker` names something in the project folder `dir`, whose files and
/// folders are `files` and `dirs`: a file name, `*.ext` for a file ending in `.ext`,
/// `a/b` for a file below the folder, or `.ext/` for a folder ending in `.ext`.
fn marker_hit(dir: &Path, marker: &str, files: &[String], dirs: &[String]) -> bool {
    if let Some(suffix) = marker.strip_suffix('/') {
        dirs.iter().any(|d| d.ends_with(suffix))
    } else if let Some(ext) = marker.strip_prefix('*') {
        files
            .iter()
            .any(|f| f.len() > ext.len() && f.ends_with(ext))
    } else if marker.contains('/') {
        real_file(&join_rel(dir, marker))
    } else {
        files.iter().any(|f| f == marker)
    }
}

/// The output names the markers in the project folder `dir` (holding `files` and
/// `dirs`) give, each once; gated ones ([`GATED`]) only with their proof file.
fn outputs_named(dir: &Path, files: &[String], dirs: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        if !out.iter().any(|o| o == name) {
            out.push(name.to_owned());
        }
    };
    for (marker, names) in RULES {
        if marker_hit(dir, marker, files, dirs) {
            names.iter().for_each(|n| add(n));
        }
    }
    for (marker, names) in GATED {
        if marker_hit(dir, marker, files, dirs) {
            for (name, proof) in *names {
                if real_file(&join_rel(dir, proof)) {
                    add(name);
                }
            }
        }
    }
    out
}

/// The newest change in `project`: every entry below it (links not followed, at most
/// [`ACTIVITY_DEPTH`] deep) other than `outputs` at its top, `.git`, and the insides
/// of hidden folders and dependency trees; and its repository's `index`, `HEAD`, and
/// `logs/HEAD`. `None` when that is not known: more than [`MAX_ACTIVITY_ENTRIES`]
/// entries, or a folder that cannot be read.
#[cfg(test)]
fn activity(project: &Path, outputs: &[String]) -> Option<u64> {
    activity_until(project, outputs, None)
}

/// [`activity`], stopping at the first change at or after `recent_from` and returning
/// it: the project is recent then, whatever the rest of the walk would find (a newer
/// change, too many entries, or an unreadable folder all make it recent too). The
/// repository's files are looked at first, since a commit or a staged change is the
/// usual sign of a busy project.
fn activity_until(project: &Path, outputs: &[String], recent_from: Option<u64>) -> Option<u64> {
    fn ms(meta: &fs::Metadata) -> Option<u64> {
        meta.modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| u64::try_from(d.as_millis()).ok())
    }
    let is_recent = |t: Option<u64>| matches!((t, recent_from), (Some(t), Some(from)) if t >= from);
    let mut newest: Option<u64> = None;
    let mut see = |t: Option<u64>| {
        if let Some(t) = t {
            newest = Some(newest.map_or(t, |n| n.max(t)));
        }
    };
    if let Some(repo) = repository(project) {
        let git = yardmaster_core::project::git::read_repo(&repo)
            .map_or_else(|| repo.join(".git"), |info| info.git_dir);
        for rel in ["index", "HEAD", "logs/HEAD"] {
            let t = fs::symlink_metadata(git.join(rel))
                .ok()
                .as_ref()
                .and_then(ms);
            if is_recent(t) {
                return t;
            }
            see(t);
        }
    }
    let mut seen = 0usize;
    let mut stack = vec![(project.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let read = fs::read_dir(&dir).ok()?;
        for entry in read {
            let entry = entry.ok()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if depth == 0 && (name == ".git" || outputs.contains(&name)) {
                continue;
            }
            seen += 1;
            if seen > MAX_ACTIVITY_ENTRIES {
                return None;
            }
            // `DirEntry::metadata` does not follow links.
            let Ok(meta) = entry.metadata() else {
                return None;
            };
            let t = ms(&meta);
            if is_recent(t) {
                return t;
            }
            see(t);
            if meta.is_dir()
                && depth < ACTIVITY_DEPTH
                && !name.starts_with('.')
                && !NEVER_ENTER.contains(&name.as_str())
            {
                stack.push((entry.path(), depth + 1));
            }
        }
    }
    newest
}

/// The folder holding the `.git` (folder or file) `path` is inside, if any.
fn repository(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|a| fs::symlink_metadata(a.join(".git")).is_ok())
        .map(Path::to_path_buf)
}

/// For one repository and paths relative to it, the ones git ignores; `None` when git
/// could not answer.
type IgnoredFn<'a> = dyn Fn(&Path, &[String]) -> Option<Vec<String>> + Sync + 'a;

/// Drops every output inside a git repository that git does not ignore. `ignored`
/// answers, for one repository and paths relative to it, which of them git ignores;
/// `None` (git missing, failed, or too slow) drops that repository's outputs. Up to
/// `threads` repositories are asked at once.
fn keep_ignored(found: &mut Vec<Output>, ignored: &IgnoredFn, threads: usize) {
    let mut by_repo: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for o in found.iter() {
        if let Some(repo) = repository(&o.project) {
            if let Ok(rel) = o.path.strip_prefix(&repo) {
                by_repo.entry(repo).or_default().push(slashed(rel));
            }
        }
    }
    let asked: Vec<(PathBuf, Vec<String>)> = by_repo.into_iter().collect();
    let yes = par_map(&asked, threads, |(repo, rels)| {
        ignored(repo, rels).unwrap_or_default()
    });
    let answers: BTreeMap<PathBuf, Vec<String>> =
        asked.into_iter().map(|(repo, _)| repo).zip(yes).collect();
    found.retain(|o| match repository(&o.project) {
        None => true,
        Some(repo) => o.path.strip_prefix(&repo).is_ok_and(|rel| {
            let rel = slashed(rel);
            answers
                .get(&repo)
                .is_some_and(|yes| yes.iter().any(|y| y.replace('\\', "/") == rel))
        }),
    });
}

/// A relative path with `/` between its parts, as git prints it on every OS.
fn slashed(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The paths among `rels` (relative to `repo`) that git ignores and that hold no file
/// git tracks: [`check_ignore`], then one [`tracked_inside`] over what it named. `None`
/// when either git run fails, so that repository's outputs are all dropped.
fn ignored_untracked(repo: &Path, rels: &[String]) -> Option<Vec<String>> {
    let ignored = check_ignore(repo, rels)?;
    if ignored.is_empty() {
        return Some(ignored);
    }
    let tracked = tracked_inside(repo, &ignored)?;
    Some(without_tracked(ignored, &tracked))
}

/// `ignored` minus every path that is, or holds, one of `tracked` (all `/`-separated
/// and relative to the repository).
fn without_tracked(ignored: Vec<String>, tracked: &[String]) -> Vec<String> {
    ignored
        .into_iter()
        .filter(|dir| {
            let dir = dir.trim_end_matches('/');
            !tracked.iter().any(|t| {
                t == dir
                    || t.strip_prefix(dir)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
        })
        .collect()
}

/// `git check-ignore` in `repo` for `rels`: the ones git ignores. Read-only; `--stdin -z`
/// disables C-style path quoting for non-ASCII names and delimits entries with NUL.
fn check_ignore(repo: &Path, rels: &[String]) -> Option<Vec<String>> {
    if rels.is_empty() {
        return Some(Vec::new());
    }
    let mut input = Vec::new();
    for rel in rels {
        input.extend_from_slice(rel.as_bytes());
        input.push(0);
    }
    // 0: some are ignored; 1: none is; anything else is an error.
    match git_read_with_stdin(repo, &["check-ignore", "--stdin", "-z"], &[], Some(&input))? {
        (0, text) => Some(
            text.split('\0')
                .filter(|t| !t.is_empty())
                .map(|t| t.replace('\\', "/"))
                .collect(),
        ),
        (1, _) => Some(Vec::new()),
        _ => None,
    }
}

/// `git ls-files` in `repo` for `rels`: every tracked file inside them, `/`-separated.
/// Read-only; `-z` so no name is quoted.
fn tracked_inside(repo: &Path, rels: &[String]) -> Option<Vec<String>> {
    if rels.is_empty() {
        return Some(Vec::new());
    }
    match git_read_with_stdin(repo, &["ls-files", "-z", "--"], rels, None)? {
        (0, text) => Some(
            text.split('\0')
                .filter(|t| !t.is_empty())
                .map(|t| t.replace('\\', "/"))
                .collect(),
        ),
        _ => None,
    }
}

/// Runs a read-only git command in `repo` with `args`, `paths`, and optional `stdin_bytes`,
/// and returns its exit code and standard output. No optional locks, no prompt, the
/// file-system monitor off (a repository's own config could name a program for it), our
/// own child ended after [`GIT_TIMEOUT`]. `None` when git could not be started, was ended,
/// or died by signal.
fn git_read_with_stdin(
    repo: &Path,
    args: &[&str],
    paths: &[String],
    stdin_bytes: Option<&[u8]>,
) -> Option<(i32, String)> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .args(paths)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        // Asked about `repo` only, whatever the app was started with.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_CEILING_DIRECTORIES")
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    yardmaster_core::no_console_window(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    let writer = stdin_bytes.map(|bytes| {
        let bytes = bytes.to_vec();
        let stdin = child.stdin.take();
        std::thread::spawn(move || {
            if let Some(mut inp) = stdin {
                let _ = inp.write_all(&bytes);
            }
        })
    });
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut out) = stdout {
            let _ = out.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let deadline = Instant::now() + GIT_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(w) = writer {
                    let _ = w.join();
                }
                return None;
            }
        }
    };
    if let Some(w) = writer {
        let _ = w.join();
    }
    let text = reader.join().ok()?;
    Some((status.code()?, text))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Cleans up the folders to look in: absolute paths only, never `/`, the home folder,
/// or a folder above it, each once, and none inside another.
#[must_use]
pub fn roots(home: &Path, candidates: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = candidates
        .into_iter()
        .filter(|p| p.is_absolute() && p.parent().is_some() && !home.starts_with(p))
        .filter(|p| {
            !p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        })
        .collect();
    all.sort();
    all.dedup();
    let mut out: Vec<PathBuf> = Vec::new();
    for p in all {
        if !out.iter().any(|o| p.starts_with(o)) {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ym-projects-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"x").unwrap();
    }

    fn rels(found: &[Output], root: &Path) -> Vec<String> {
        found
            .iter()
            .map(|o| {
                let rel = o.path.strip_prefix(root).unwrap();
                rel.to_string_lossy().replace('\\', "/")
            })
            .collect()
    }

    #[test]
    fn markers_name_the_output_folders() {
        let root = tmp("markers");
        touch(&root.join("rusty/Cargo.toml"));
        touch(&root.join("rusty/target/debug/x"));
        touch(&root.join("rusty/build/keep")); // no marker names `build` here
        touch(&root.join("web/package.json"));
        touch(&root.join("web/node_modules/a/index.js"));
        touch(&root.join("web/node_modules/b/package.json")); // never walked into
        touch(&root.join("web/.next/cache"));
        touch(&root.join("py/pyproject.toml"));
        touch(&root.join("py/.venv/bin/python"));
        touch(&root.join("ios/App.xcodeproj/project.pbxproj"));
        touch(&root.join("ios/build/x"));
        touch(&root.join("plain/target/x")); // no marker
        let found = find(&root);
        assert_eq!(
            rels(&found, &root),
            [
                "ios/build",
                "py/.venv",
                "rusty/target",
                "web/.next",
                "web/node_modules"
            ]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn framework_and_toolchain_caches_are_found() {
        let root = tmp("more-markers");
        touch(&root.join("ng/angular.json"));
        touch(&root.join("ng/.angular/cache/x"));
        touch(&root.join("mono/package.json"));
        touch(&root.join("mono/nx.json"));
        touch(&root.join("mono/.nx/cache/x"));
        touch(&root.join("mono/dist/keep")); // `dist` may be a deliverable: never named
        touch(&root.join("swift/Package.swift"));
        touch(&root.join("swift/.build/x"));
        touch(&root.join("java/pom.xml"));
        touch(&root.join("java/target/x"));
        touch(&root.join("ex/mix.exs"));
        touch(&root.join("ex/_build/x"));
        touch(&root.join("ex/deps/x"));
        touch(&root.join("zig/build.zig"));
        touch(&root.join("zig/.zig-cache/x"));
        touch(&root.join("zig/zig-out/x"));
        touch(&root.join("hs/stack.yaml"));
        touch(&root.join("hs/.stack-work/x"));
        touch(&root.join("py/tox.ini"));
        touch(&root.join("py/.tox/x"));
        touch(&root.join("loose/.angular/x")); // no marker
        let found = find(&root);
        assert_eq!(
            rels(&found, &root),
            [
                "ex/_build",
                "ex/deps",
                "hs/.stack-work",
                "java/target",
                "mono/.nx",
                "ng/.angular",
                "py/.tox",
                "swift/.build",
                "zig/.zig-cache",
                "zig/zig-out",
            ]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn depth_is_limited_and_hidden_folders_are_skipped() {
        let root = tmp("depth");
        touch(&root.join("a/b/c/d/Cargo.toml"));
        touch(&root.join("a/b/c/d/target/x"));
        touch(&root.join("a/b/c/d/e/Cargo.toml"));
        touch(&root.join("a/b/c/d/e/target/x")); // depth 5
        touch(&root.join(".hidden/Cargo.toml"));
        touch(&root.join(".hidden/target/x"));
        assert_eq!(rels(&find(&root), &root), ["a/b/c/d/target"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_are_never_followed_or_offered() {
        let root = tmp("links");
        let elsewhere = tmp("links-elsewhere");
        touch(&elsewhere.join("Cargo.toml"));
        touch(&elsewhere.join("target/x"));
        std::os::unix::fs::symlink(&elsewhere, root.join("linked")).unwrap();
        touch(&root.join("p/Cargo.toml"));
        std::os::unix::fs::symlink(elsewhere.join("target"), root.join("p/target")).unwrap();
        let found = find(&root);
        assert!(found.is_empty(), "{found:?}");
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&elsewhere).unwrap();
    }

    #[test]
    fn inside_a_repository_only_ignored_folders_stay() {
        let root = tmp("repo");
        touch(&root.join("repo/.git/HEAD"));
        touch(&root.join("repo/Cargo.toml"));
        touch(&root.join("repo/target/x"));
        touch(&root.join("repo/web/package.json"));
        touch(&root.join("repo/web/node_modules/x"));
        touch(&root.join("loose/Cargo.toml"));
        touch(&root.join("loose/target/x"));
        let mut found = find(&root);
        let asked = std::sync::Mutex::new(Vec::new());
        keep_ignored(
            &mut found,
            &|repo, rels| {
                asked
                    .lock()
                    .unwrap()
                    .push((repo.to_path_buf(), rels.to_vec()));
                Some(vec!["web/node_modules".to_owned()])
            },
            4,
        );
        assert_eq!(
            rels(&found, &root),
            ["loose/target", "repo/web/node_modules"]
        );
        assert_eq!(asked.lock().unwrap().len(), 1, "one call per repository");

        // git unavailable: nothing inside the repository stays.
        let mut found = find(&root);
        keep_ignored(&mut found, &|_, _| None, 4);
        assert_eq!(rels(&found, &root), ["loose/target"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn real_git_ignores_only_what_gitignore_names() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let root = tmp("realgit");
        let repo = root.join("r");
        fs::create_dir_all(&repo).unwrap();
        let ok = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return;
        }
        fs::write(repo.join(".gitignore"), "node_modules/\n").unwrap();
        touch(&repo.join("package.json"));
        touch(&repo.join("node_modules/x"));
        touch(&repo.join(".next/x"));
        let got = check_ignore(&repo, &["node_modules".into(), ".next".into()]);
        assert_eq!(got, Some(vec!["node_modules".to_owned()]));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_ignored_folder_with_a_tracked_file_stays() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let root = tmp("tracked");
        let repo = root.join("r");
        fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .status()
                .is_ok_and(|s| s.success())
        };
        if !git(&["init", "-q"]) {
            return;
        }
        fs::write(repo.join(".gitignore"), "vendor/\nnode_modules/\n").unwrap();
        touch(&repo.join("composer.json"));
        touch(&repo.join("vendor/patched/lib.php"));
        touch(&repo.join("node_modules/x"));
        assert!(git(&["add", "-f", "vendor/patched/lib.php"]));
        let rels = vec!["vendor".to_owned(), "node_modules".to_owned()];
        // Current git already leaves a folder with tracked files out of `check-ignore`;
        // `ls-files` is the explicit second check that does not rely on that.
        assert_eq!(
            tracked_inside(&repo, &rels),
            Some(vec!["vendor/patched/lib.php".to_owned()])
        );
        assert_eq!(
            ignored_untracked(&repo, &rels),
            Some(vec!["node_modules".to_owned()])
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tracked_files_drop_the_folders_that_hold_them() {
        let ignored = vec![
            "vendor".to_owned(),
            "app/build".to_owned(),
            "venv".to_owned(),
        ];
        let tracked = vec!["vendor/a/b.php".to_owned(), "app/build-tools/x".to_owned()];
        assert_eq!(
            without_tracked(ignored, &tracked),
            ["app/build".to_owned(), "venv".to_owned()]
        );
    }

    fn set_age(path: &Path, days: u64) {
        let when = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        set_mtime(path, when);
    }

    /// Sets a file's or folder's modified time. Windows needs a handle that may write
    /// attributes, and opens a folder only with backup semantics.
    fn set_mtime(path: &Path, when: SystemTime) {
        let mut options = fs::OpenOptions::new();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_WRITE_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS
            options.access_mode(0x100).custom_flags(0x0200_0000);
        }
        #[cfg(not(windows))]
        options.read(true);
        options.open(path).unwrap().set_modified(when).unwrap();
    }

    /// Dates `path` and everything below it `days` back.
    fn age_tree(path: &Path, days: u64) {
        if path.is_dir() {
            for e in fs::read_dir(path).unwrap().flatten() {
                age_tree(&e.path(), days);
            }
        }
        set_age(path, days);
    }

    #[test]
    fn a_file_edited_deep_in_the_project_keeps_it_recent() {
        let root = tmp("deep-edit");
        let p = root.join("app");
        touch(&p.join(".git/HEAD"));
        touch(&p.join("package.json"));
        touch(&p.join("src/lib/util.ts"));
        touch(&p.join("node_modules/x/index.js"));
        age_tree(&root, 60);
        let now = now_ms();
        let quiet = activity(&p, &["node_modules".into()]).unwrap();
        assert!(now - quiet > 59 * DAY_MS);
        // Edited in place: no folder's own time changes.
        fs::write(p.join("src/lib/util.ts"), b"edited").unwrap();
        set_age(&p.join("src/lib"), 60);
        set_age(&p.join("src"), 60);
        let active = activity(&p, &["node_modules".into()]).unwrap();
        assert!(now.abs_diff(active) < DAY_MS);
        // Writes inside the output itself do not count as activity.
        age_tree(&p.join("src"), 60);
        fs::write(p.join("node_modules/x/index.js"), b"rebuilt").unwrap();
        set_age(&p.join("node_modules/x"), 60);
        set_age(&p.join("node_modules"), 60);
        let still = activity(&p, &["node_modules".into()]).unwrap();
        assert!(now - still > 59 * DAY_MS);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_commit_counts_as_activity() {
        let root = tmp("commit");
        let p = root.join("app");
        touch(&p.join("Cargo.toml"));
        touch(&p.join(".git/HEAD"));
        touch(&p.join(".git/logs/HEAD"));
        age_tree(&root, 60);
        fs::write(p.join(".git/logs/HEAD"), b"commit").unwrap();
        let t = activity(&p, &["target".into()]).unwrap();
        assert!(now_ms().abs_diff(t) < DAY_MS);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn linked_worktree_git_activity_is_detected() {
        let root = tmp("worktree-activity");
        let main = root.join("main");
        let wt = root.join("wt");
        touch(&main.join(".git/HEAD"));
        touch(&main.join(".git/worktrees/wt/HEAD"));
        touch(&main.join(".git/worktrees/wt/logs/HEAD"));
        touch(&wt.join("Cargo.toml"));
        fs::write(wt.join(".git"), "gitdir: ../main/.git/worktrees/wt\n").unwrap();
        age_tree(&root, 60);

        let quiet = activity(&wt, &["target".into()]).unwrap();
        assert!(now_ms() - quiet > 59 * DAY_MS);

        fs::write(main.join(".git/worktrees/wt/logs/HEAD"), b"commit").unwrap();
        let active = activity(&wt, &["target".into()]).unwrap();
        assert!(now_ms().abs_diff(active) < DAY_MS);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn check_ignore_handles_non_ascii_paths_without_quoting() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let root = tmp("nonascii");
        let repo = root.join("r");
        fs::create_dir_all(&repo).unwrap();
        let ok = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            fs::remove_dir_all(&root).unwrap();
            return;
        }
        fs::write(repo.join(".gitignore"), "node_modules/\n").unwrap();
        touch(&repo.join("café/package.json"));
        touch(&repo.join("café/node_modules/x"));
        let rel = "café/node_modules".to_owned();
        let got = check_ignore(&repo, std::slice::from_ref(&rel));
        assert_eq!(got, Some(vec![rel]));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn too_big_a_project_has_no_known_activity() {
        let root = tmp("big");
        let p = root.join("app");
        touch(&p.join("Cargo.toml"));
        for i in 0..=MAX_ACTIVITY_ENTRIES {
            fs::write(p.join(format!("f{i}")), b"").unwrap();
        }
        assert_eq!(activity(&p, &["target".into()]), None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn outside_a_repository_output_is_never_idle() {
        let root = tmp("norepo");
        touch(&root.join("loose/Cargo.toml"));
        touch(&root.join("loose/target/x"));
        touch(&root.join("repo/.git/HEAD"));
        touch(&root.join("repo/Cargo.toml"));
        touch(&root.join("repo/target/x"));
        age_tree(&root, 60);
        let now = now_ms();
        // No git here, so only the loose one is judged (the repo's needs git to answer).
        let idle = items(&root, Age::Idle, now);
        assert!(idle.iter().all(|i| !i.label.contains("loose")), "{idle:?}");
        let recent = items(&root, Age::Recent, now);
        assert!(recent.iter().any(|i| i.label.ends_with("loose/target")));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn age_splits_idle_and_recent() {
        let now = 100 * DAY_MS;
        assert_eq!(age_of(Some(now - IDLE_DAYS * DAY_MS), now), Age::Idle);
        assert_eq!(age_of(Some(now - IDLE_DAYS * DAY_MS + 1), now), Age::Recent);
        assert_eq!(age_of(None, now), Age::Recent);
    }

    /// An absolute path on this system: `/a/b` on Unix, `C:/a/b` on Windows.
    fn abs(path: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("C:{path}"))
        } else {
            PathBuf::from(path)
        }
    }

    #[test]
    fn roots_refuse_home_and_above_and_fold_nested_ones() {
        let home = abs("/Users/me");
        let got = roots(
            &home,
            [
                abs("/"),
                abs("/Users"),
                abs("/Users/me"),
                PathBuf::from("relative/x"),
                abs("/Users/me/code"),
                abs("/Users/me/code/app"),
                abs("/Users/me/code/../etc"),
                abs("/Volumes/src/x"),
                abs("/Users/me/code"),
            ],
        );
        assert_eq!(got, [abs("/Users/me/code"), abs("/Volumes/src/x")]);
    }

    #[test]
    fn labels_start_at_the_root_folder() {
        let root = Path::new("/x/code");
        assert_eq!(
            label(root, Path::new("/x/code/site/node_modules")),
            "code/site/node_modules"
        );
        assert_eq!(
            label(Path::new("/x/code/site"), Path::new("/x/code/site/target")),
            "site/target"
        );
    }

    #[test]
    fn more_ecosystems_name_their_output() {
        let root = tmp("ecosystems");
        touch(&root.join("php/composer.json"));
        touch(&root.join("php/vendor/autoload.php"));
        touch(&root.join("rb/Gemfile"));
        touch(&root.join("rb/.bundle/config"));
        touch(&root.join("rb/vendor/bundle/x"));
        touch(&root.join("elm/elm.json"));
        touch(&root.join("elm/elm-stuff/x"));
        touch(&root.join("clj/deps.edn"));
        touch(&root.join("clj/.cpcache/x"));
        touch(&root.join("hs/cabal.project"));
        touch(&root.join("hs/dist-newstyle/x"));
        touch(&root.join("hs2/app.cabal"));
        touch(&root.join("hs2/dist-newstyle/x"));
        touch(&root.join("px/pixi.toml"));
        touch(&root.join("px/.pixi/x"));
        touch(&root.join("nb/a.ipynb"));
        touch(&root.join("nb/.ipynb_checkpoints/x"));
        touch(&root.join("tf/main.tf"));
        touch(&root.join("tf/.terraform/x"));
        touch(&root.join("gd/project.godot"));
        touch(&root.join("gd/.godot/x"));
        touch(&root.join("ex/mix.exs"));
        touch(&root.join("ex/.elixir_ls/x"));
        touch(&root.join("an/build.gradle"));
        touch(&root.join("an/.cxx/x"));
        touch(&root.join("js/package.json"));
        for d in [
            "coverage",
            "storybook-static",
            ".vite",
            ".output",
            ".vercel/output",
        ] {
            touch(&root.join("js").join(d).join("x"));
        }
        touch(&root.join("loose/vendor/x")); // no composer.json
        touch(&root.join("loose/coverage/x")); // no package.json
        let got = rels(&find(&root), &root);
        for want in [
            "php/vendor",
            "rb/.bundle",
            "rb/vendor/bundle",
            "elm/elm-stuff",
            "clj/.cpcache",
            "hs/dist-newstyle",
            "hs2/dist-newstyle",
            "px/.pixi",
            "nb/.ipynb_checkpoints",
            "tf/.terraform",
            "gd/.godot",
            "ex/.elixir_ls",
            "an/.cxx",
            "js/coverage",
            "js/storybook-static",
            "js/.vite",
            "js/.output",
            "js/.vercel/output",
        ] {
            assert!(got.iter().any(|g| g == want), "{want} in {got:?}");
        }
        assert!(got.iter().all(|g| !g.starts_with("loose")), "{got:?}");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn game_engines_need_their_project_file() {
        let root = tmp("engines");
        touch(&root.join("unity/ProjectSettings/ProjectVersion.txt"));
        for d in ["Library", "Temp", "obj"] {
            touch(&root.join("unity").join(d).join("x"));
        }
        touch(&root.join("ue/Game.uproject"));
        for d in ["Intermediate", "Saved", "DerivedDataCache", "Binaries"] {
            touch(&root.join("ue").join(d).join("x"));
        }
        touch(&root.join("notunity/Library/x"));
        touch(&root.join("notunity/Temp/x"));
        let got = rels(&find(&root), &root);
        assert_eq!(
            got,
            [
                "ue/Binaries",
                "ue/DerivedDataCache",
                "ue/Intermediate",
                "ue/Saved",
                "unity/Library",
                "unity/Temp",
                "unity/obj",
            ]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn dotnet_and_cmake_need_their_proof_file() {
        let root = tmp("gated");
        // .NET restored: bin and obj are offered.
        touch(&root.join("net/App.csproj"));
        touch(&root.join("net/obj/project.assets.json"));
        touch(&root.join("net/bin/x"));
        // .NET never restored: nothing.
        touch(&root.join("net2/App.fsproj"));
        touch(&root.join("net2/obj/x"));
        touch(&root.join("net2/bin/x"));
        // CMake configured: only the folder with a cache.
        touch(&root.join("cm/CMakeLists.txt"));
        touch(&root.join("cm/build/CMakeCache.txt"));
        touch(&root.join("cm/cmake-build-debug/CMakeCache.txt"));
        touch(&root.join("cm/cmake-build-release/x"));
        // CMake folder without a cache: not a build folder.
        touch(&root.join("cm2/CMakeLists.txt"));
        touch(&root.join("cm2/build/keep"));
        let got = rels(&find(&root), &root);
        assert_eq!(
            got,
            ["cm/build", "cm/cmake-build-debug", "net/bin", "net/obj"]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_output_without_its_proof_is_for_review() {
        let root = tmp("proof");
        touch(&root.join("a/Cargo.toml"));
        touch(&root.join("a/target/CACHEDIR.TAG"));
        touch(&root.join("b/Cargo.toml"));
        touch(&root.join("b/target/.rustc_info.json"));
        touch(&root.join("c/Cargo.toml"));
        touch(&root.join("c/target/x"));
        touch(&root.join("d/pyproject.toml"));
        touch(&root.join("d/.venv/pyvenv.cfg"));
        touch(&root.join("e/pyproject.toml"));
        touch(&root.join("e/.venv/bin/python"));
        touch(&root.join("f/package.json"));
        touch(&root.join("f/node_modules/.modules.yaml"));
        touch(&root.join("g/package.json"));
        touch(&root.join("g/node_modules/left-pad/index.js"));
        touch(&root.join("h/pom.xml"));
        touch(&root.join("h/target/x")); // Maven: no proof defined
        let found = find(&root);
        let unproven: Vec<String> = found
            .iter()
            .filter(|o| o.unproven)
            .map(|o| rels(std::slice::from_ref(o), &root).remove(0))
            .collect();
        assert_eq!(unproven, ["c/target", "e/.venv", "g/node_modules"]);
        let c = found.iter().find(|o| o.path.ends_with("c/target")).unwrap();
        assert_eq!(c.note, "No build marker inside; check before moving");

        let specs = items(&root, Age::Recent, now_ms());
        let spec = specs
            .iter()
            .find(|s| s.label.ends_with("c/target"))
            .unwrap();
        assert_eq!(spec.class, Some(Class::Review));
        let ok = specs.iter().find(|s| s.label.ends_with("a/target"));
        // Not a repository: always recent, and a proven folder keeps its target's class.
        assert_eq!(ok.map(|s| s.class), Some(None));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cachedir_tag_marks_a_cache_without_a_rule() {
        let root = tmp("tag");
        let sig = format!("{CACHEDIR_SIGNATURE}\n# This file is a cache directory tag.\n");
        fs::create_dir_all(root.join("p/mycache")).unwrap();
        fs::write(root.join("p/mycache/CACHEDIR.TAG"), &sig).unwrap();
        fs::create_dir_all(root.join("p/.hiddencache")).unwrap();
        fs::write(root.join("p/.hiddencache/CACHEDIR.TAG"), &sig).unwrap();
        fs::create_dir_all(root.join("p/fake")).unwrap();
        fs::write(root.join("p/fake/CACHEDIR.TAG"), "Signature: nope\n").unwrap();
        fs::create_dir_all(root.join("p/short")).unwrap();
        fs::write(root.join("p/short/CACHEDIR.TAG"), "Signature").unwrap();
        touch(&root.join("p/plain/x"));
        let got = rels(&find(&root), &root);
        assert_eq!(got, ["p/.hiddencache", "p/mycache"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_cachedir_tag_or_proof_does_not_count() {
        let root = tmp("tag-link");
        let sig = format!("{CACHEDIR_SIGNATURE}\n");
        fs::write(root.join("real.tag"), &sig).unwrap();
        fs::create_dir_all(root.join("p/c")).unwrap();
        std::os::unix::fs::symlink(root.join("real.tag"), root.join("p/c/CACHEDIR.TAG")).unwrap();
        assert!(find(&root).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn notes_say_how_an_output_comes_back() {
        let root = tmp("notes");
        let make = |name: &str, files: &[&str], out: &str| {
            let p = root.join(name);
            for f in files {
                touch(&p.join(f));
            }
            touch(&p.join(out).join("x"));
        };
        make("rust", &["Cargo.toml"], "target");
        make("pn", &["package.json", "pnpm-lock.yaml"], "node_modules");
        make("yn", &["package.json", "yarn.lock"], "node_modules");
        make("bn", &["package.json", "bun.lockb"], "node_modules");
        make("np", &["package.json", "package-lock.json"], "node_modules");
        make("nl", &["package.json"], "node_modules");
        make("uv", &["pyproject.toml", "uv.lock"], ".venv");
        make("pip", &["requirements.txt"], ".venv");
        make("nx", &["package.json"], ".next");
        make("pods", &["Podfile"], "Pods");
        let notes: std::collections::BTreeMap<String, String> = find(&root)
            .into_iter()
            .map(|o| (rels(std::slice::from_ref(&o), &root).remove(0), o.note))
            .collect();
        // Folders without the proof file are reviewed; their note is the review one.
        for (k, v) in &notes {
            assert!(v.len() < 45, "{k}: {v}");
        }
        assert_eq!(notes["rust/target"], NO_PROOF_NOTE);
        assert_eq!(notes["nx/.next"], "Comes back on the next build");
        assert_eq!(notes["pods/Pods"], "Comes back with pod install");

        let how = |dir: &str, name: &str| comes_back(&root.join(dir), name);
        assert_eq!(how("rust", "target"), "Comes back with cargo build");
        assert_eq!(how("pn", "node_modules"), "Comes back with pnpm install");
        assert_eq!(how("yn", "node_modules"), "Comes back with yarn install");
        assert_eq!(how("bn", "node_modules"), "Comes back with bun install");
        assert_eq!(how("np", "node_modules"), "Comes back with npm install");
        assert_eq!(how("nl", "node_modules"), "Comes back with npm install");
        assert_eq!(how("uv", ".venv"), "Comes back with uv sync");
        assert_eq!(how("pip", ".venv"), "Comes back with pip install");
        assert_eq!(how("nx", ".next"), "Comes back on the next build");
        assert_eq!(how("nx", "target"), "Comes back on the next build");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn empty_and_folder_only_outputs_are_not_listed() {
        let root = tmp("empty-outputs");
        touch(&root.join("empty/package.json"));
        fs::create_dir_all(root.join("empty/node_modules")).unwrap();
        touch(&root.join("folders/package.json"));
        fs::create_dir_all(root.join("folders/node_modules/@scope/pkg/dist")).unwrap();
        fs::create_dir_all(root.join("folders/node_modules/.bin")).unwrap();
        touch(&root.join("mixed/package.json"));
        fs::create_dir_all(root.join("mixed/node_modules")).unwrap();
        touch(&root.join("mixed/.next/cache/chunk.js"));
        touch(&root.join("deep/package.json"));
        touch(&root.join("deep/node_modules/@scope/pkg/lib/index.js"));

        assert_eq!(
            rels(&find(&root), &root),
            ["deep/node_modules", "mixed/.next"]
        );
        let listed: Vec<String> = items(&root, Age::Recent, now_ms())
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(listed.len(), 2, "{listed:?}");
        assert!(listed[0].ends_with("deep/node_modules"), "{listed:?}");
        assert!(listed[1].ends_with("mixed/.next"), "{listed:?}");

        let env = Env::new(root.parent().unwrap(), crate::env::Os::Linux, &[])
            .with_projects([root.clone()]);
        let targets = crate::catalog::catalog(&env);
        let report = crate::scan::scan(
            &targets,
            &env,
            &crate::scan::ScanOptions {
                only: Some(vec!["project-output-recent".into()]),
                threads: 2,
            },
        );
        let mut scan_paths: Vec<PathBuf> = report
            .targets
            .iter()
            .flat_map(|t| t.items.iter().flat_map(|i| i.paths.clone()))
            .collect();
        scan_paths.sort();
        assert_eq!(
            scan_paths,
            [root.join("deep/node_modules"), root.join("mixed/.next")]
        );

        let plan = crate::clean::plan_clean(
            &targets,
            &env,
            &crate::clean::Selection::Target {
                id: "project-output-recent".into(),
            },
        );
        let mut plan_paths: Vec<PathBuf> = plan
            .items()
            .iter()
            .flat_map(|i| i.paths.clone())
            .chain(plan.refused().iter().flat_map(|r| r.paths.clone()))
            .collect();
        plan_paths.sort();
        assert_eq!(
            plan_paths,
            [root.join("deep/node_modules"), root.join("mixed/.next")]
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn outputs_with_only_folders_and_links_are_not_listed() {
        let root = tmp("link-only-outputs");
        let store = tmp("link-only-store");
        touch(&store.join("pkg/index.js"));
        touch(&store.join("bin/tool"));

        touch(&root.join("empty/package.json"));
        fs::create_dir_all(root.join("empty/node_modules")).unwrap();

        touch(&root.join("links/package.json"));
        fs::create_dir_all(root.join("links/node_modules/@scope")).unwrap();
        fs::create_dir_all(root.join("links/node_modules/.bin")).unwrap();
        std::os::unix::fs::symlink(
            store.join("pkg"),
            root.join("links/node_modules/@scope/pkg"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            store.join("bin/tool"),
            root.join("links/node_modules/.bin/tool"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            store.join("missing/dep"),
            root.join("links/node_modules/broken"),
        )
        .unwrap();

        touch(&root.join("deep/package.json"));
        fs::create_dir_all(root.join("deep/node_modules/.bin")).unwrap();
        std::os::unix::fs::symlink(store.join("pkg"), root.join("deep/node_modules/linked"))
            .unwrap();
        touch(&root.join("deep/node_modules/a/b/c/real.js"));

        assert_eq!(rels(&find(&root), &root), ["deep/node_modules"]);
        let listed = items(&root, Age::Recent, now_ms());
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert!(listed[0].label.ends_with("deep/node_modules"), "{listed:?}");

        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&store).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn outputs_with_only_folders_and_junctions_are_not_listed() {
        let root = tmp("junction-only-outputs");
        let store = tmp("junction-only-store");
        touch(&store.join("pkg/index.js"));
        let gone_target = store.join("gone");
        fs::create_dir_all(&gone_target).unwrap();

        touch(&root.join("empty/package.json"));
        fs::create_dir_all(root.join("empty/node_modules")).unwrap();

        touch(&root.join("links/package.json"));
        let scope_dir = root.join("links").join("node_modules").join("@scope");
        fs::create_dir_all(&scope_dir).unwrap();
        let make_junction = |link: PathBuf, target: PathBuf| {
            Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(&target)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        assert!(make_junction(scope_dir.join("pkg"), store.join("pkg")));
        assert!(make_junction(
            root.join("links").join("node_modules").join("broken"),
            gone_target.clone(),
        ));
        fs::remove_dir(&gone_target).unwrap();

        touch(&root.join("deep/package.json"));
        touch(&root.join("deep/node_modules/a/b/c/real.js"));

        assert_eq!(rels(&find(&root), &root), ["deep/node_modules"]);
        let listed = items(&root, Age::Recent, now_ms());
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert!(listed[0].label.ends_with("deep/node_modules"), "{listed:?}");

        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&store).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_subfolder_inside_output_keeps_the_row() {
        use std::os::unix::fs::PermissionsExt;
        let root = tmp("unreadable-output");
        touch(&root.join("locked/package.json"));
        let sub = root.join("locked/node_modules/nested/secret");
        fs::create_dir_all(&sub).unwrap();
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o000)).unwrap();
        let blocked = fs::read_dir(&sub).is_err();
        let found = find(&root);
        let listed = items(&root, Age::Recent, now_ms());
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
        if blocked {
            assert_eq!(rels(&found, &root), ["locked/node_modules"]);
            assert_eq!(listed.len(), 1, "{listed:?}");
            assert!(
                listed[0].label.ends_with("locked/node_modules"),
                "{listed:?}"
            );
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
