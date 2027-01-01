//! The catalog: every kind of dev data Reclaim knows, resolved for one machine.
//!
//! Each entry says what the data is, what happens when it goes, how safe that is
//! ([`Class`]), how its folders split into items ([`Unit`]), which running programs
//! own it, and, for data its owner tracks, where to clean it up instead. Paths honour
//! the tools' own environment variables (`npm_config_cache`, `GOMODCACHE`,
//! `GRADLE_USER_HOME`, …) before their defaults.
//!
//! Locations come from the tools' own documentation; where Mole (tw93/Mole, GPL) lists
//! the same folder we only took the idea that the folder is worth listing, never code.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::env::{Env, Os};
use crate::model::{any_child, file_name, Class, Group, Handoff, ItemSpec, Target, Unit};

/// Every target for this machine, in list order (group, then the order below). Targets
/// whose tool does not exist on `env.os` are left out; targets whose folders are
/// missing are kept (the scan skips them), so the list is the same on every machine of
/// one OS.
#[must_use]
pub fn catalog(env: &Env) -> Vec<Target> {
    let mut out = Vec::new();
    xcode_data(env, &mut out);
    simulators(env, &mut out);
    android_sdk(env, &mut out);
    gradle(env, &mut out);
    js_caches(env, &mut out);
    python_caches(env, &mut out);
    compiled_caches(env, &mut out);
    dotnet_caches(env, &mut out);
    mobile_caches(env, &mut out);
    misc_caches(env, &mut out);
    toolchains(env, &mut out);
    test_browsers(env, &mut out);
    editors(env, &mut out);
    local_ai(env, &mut out);
    containers(env, &mut out);
    projects(env, &mut out);
    downloads(env, &mut out);
    app_caches(env, &mut out);
    out
}

// ---------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------

/// The first variable that is set, else `fallback`.
fn var_or(env: &Env, keys: &[&str], fallback: PathBuf) -> PathBuf {
    keys.iter()
        .find_map(|k| env.path_var(k))
        .unwrap_or(fallback)
}

/// A safe target with no owners and no handoff; entries override what differs with
/// struct update syntax.
fn base(
    id: &'static str,
    group: Group,
    name: &'static str,
    about: &'static str,
    after: &'static str,
    unit: Unit,
    paths: Vec<PathBuf>,
) -> Target {
    Target {
        id,
        group,
        name,
        about,
        after,
        class: Class::Safe,
        unit,
        paths,
        owners: &[],
        handoff: None,
    }
}

/// Each direct child is an item, named by its file name.
fn children() -> Unit {
    Unit::Children {
        only: any_child,
        label: file_name,
    }
}

/// Each direct child that `only` keeps is an item, named by its file name.
fn children_where(only: fn(&Path) -> bool) -> Unit {
    Unit::Children {
        only,
        label: file_name,
    }
}

/// The sub-folders of `dir` that are real directories (symlinks are skipped, never
/// followed), hidden ones left out, sorted by path. An unreadable folder gives none.
fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = read
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|p| any_child(p))
        .collect();
    out.sort();
    out
}

/// `dir/rel` (a `/`-separated path), only when every step is a real directory and
/// none is a symlink.
fn real_subdir(dir: &Path, rel: &str) -> Option<PathBuf> {
    let mut path = dir.to_path_buf();
    for part in rel.split('/') {
        path.push(part);
        if !fs::symlink_metadata(&path).ok()?.is_dir() {
            return None;
        }
    }
    Some(path)
}

/// A regular file's text, at most `limit` bytes; `None` for a symlink, a missing or
/// unreadable file, or bytes that are not UTF-8.
fn read_text(path: &Path, limit: u64) -> Option<String> {
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(limit)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// One item per version folder in `dir`; folders for which `keep` holds are marked
/// with `why`.
fn version_items(dir: &Path, keep: impl Fn(&str) -> bool, why: &str) -> Vec<ItemSpec> {
    child_dirs(dir)
        .into_iter()
        .map(|path| {
            let name = file_name(&path);
            let kept = keep(&name).then(|| why.to_owned());
            ItemSpec {
                paths: vec![path],
                label: name,
                keep: kept,
                class: None,
                note: None,
                owner: None,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------
// Xcode and simulators (macOS only)
// ---------------------------------------------------------------------------------

/// One item per child of DerivedData, named after the project it was built from: the
/// `WorkspacePath` in the folder's `info.plist` (`App · ~/code/shop/ios/App`, with
/// "project gone" when that project no longer exists), else the folder name without
/// Xcode's hash.
fn derived_data(dir: &Path, env: &Env) -> Vec<ItemSpec> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut children: Vec<PathBuf> = read
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| any_child(p))
        .collect();
    children.sort();
    children
        .into_iter()
        .map(|path| {
            let label =
                workspace_label(&path, &env.home).unwrap_or_else(|| derived_data_label(&path));
            ItemSpec::one(path, label)
        })
        .collect()
}

/// `App · ~/code/shop/ios/App` from `dir/info.plist`'s `WorkspacePath`.
fn workspace_label(dir: &Path, home: &Path) -> Option<String> {
    let text = read_text(&dir.join("info.plist"), 64 * 1024)?;
    let workspace = PathBuf::from(plist_string(&text, "WorkspacePath")?);
    let name = workspace.file_stem()?.to_string_lossy().into_owned();
    let folder = workspace.parent()?;
    let shown = match folder.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => folder.display().to_string(),
    };
    let gone = if workspace.exists() {
        ""
    } else {
        " (project gone)"
    };
    Some(format!("{name} · {shown}{gone}"))
}

/// A DerivedData folder's name without Xcode's hash (`MyApp-abcdefg…` → `MyApp`).
fn derived_data_label(path: &Path) -> String {
    let name = file_name(path);
    match name.rsplit_once('-') {
        Some((project, hash))
            if hash.len() >= 20 && hash.chars().all(|c| c.is_ascii_lowercase()) =>
        {
            project.to_owned()
        }
        _ => name,
    }
}

/// Each `*.xcarchive` inside Xcode's date folders (`Archives/2024-12-03/App 3.12.24.xcarchive`),
/// named by the archive.
fn xcode_archives(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    child_dirs(dir)
        .iter()
        .flat_map(|day| child_dirs(day))
        .filter(|p| p.extension().is_some_and(|e| e == "xcarchive"))
        .map(|p| {
            let label = p
                .file_stem()
                .map_or_else(|| file_name(&p), |s| s.to_string_lossy().into_owned());
            ItemSpec::one(p, label)
        })
        .collect()
}

/// `iOS DeviceSupport/17.2 (21C62) arm64e` → `iOS 17.2 (21C62) arm64e`.
fn device_support_label(path: &Path) -> String {
    let folder = path.parent().map(file_name).unwrap_or_default();
    let platform = folder.strip_suffix(" DeviceSupport").unwrap_or(&folder);
    format!("{platform} {}", file_name(path))
}

/// The first word of a name that is a dotted number, as written (`17.2` in
/// `17.2 (21C62) arm64e` and in Xcode 26's `iPhone18,3 26.1 (23B85)`).
fn version_text(name: &str) -> Option<&str> {
    name.split_whitespace().find(|w| {
        w.starts_with(|c: char| c.is_ascii_digit())
            && w.ends_with(|c: char| c.is_ascii_digit())
            && w.chars().all(|c| c.is_ascii_digit() || c == '.')
    })
}

/// [`version_text`] as numbers, trailing zeros dropped so `18` and `18.0` compare
/// equal; `None` when the name has no version.
fn version_of(name: &str) -> Option<Vec<u32>> {
    let mut parts: Vec<u32> = version_text(name)?
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    while parts.len() > 1 && parts.last() == Some(&0) {
        parts.pop();
    }
    Some(parts)
}

/// One item per OS version folder of a `<platform> DeviceSupport` folder. The newest
/// version folder is for review (the next device you plug in needs it), older ones
/// say which version is newer.
fn device_support(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    let name = file_name(dir);
    let platform = name.strip_suffix(" DeviceSupport").unwrap_or(&name);
    let folders = child_dirs(dir);
    let newest = folders
        .iter()
        .filter_map(|p| version_of(&file_name(p)).map(|v| (v, file_name(p))))
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    folders
        .into_iter()
        .map(|path| {
            let folder = file_name(&path);
            let mut spec = ItemSpec::one(path.clone(), device_support_label(&path));
            if let (Some((top, top_name)), Some(v)) = (&newest, version_of(&folder)) {
                if &v == top {
                    spec.class = Some(Class::Review);
                    spec.note = Some(format!("Newest {platform} here"));
                } else {
                    spec.note = Some(format!(
                        "Older than {platform} {}",
                        version_text(top_name).unwrap_or_default()
                    ));
                }
            }
            spec
        })
        .collect()
}

fn xcode_data(env: &Env, out: &mut Vec<Target>) {
    if env.os != Os::Mac {
        return;
    }
    let dev = env.home_join("Library/Developer");
    let xcode = dev.join("Xcode");
    out.push(Target {
        owners: &["Xcode", "xcodebuild"],
        ..base(
            "xcode-derived-data",
            Group::Xcode,
            "Xcode build data (DerivedData)",
            "Intermediate build products, indexes, and logs Xcode keeps per project.",
            "Xcode rebuilds a project's data on its next build, which takes longer once. \
             Index and build logs of that project start over.",
            Unit::Custom(derived_data),
            vec![xcode.join("DerivedData")],
        )
    });
    out.push(Target {
        class: Class::Review,
        owners: &["Xcode"],
        ..base(
            "xcode-archives",
            Group::Xcode,
            "Xcode archives",
            "Release builds you archived for App Store or ad hoc distribution, with their \
             debug symbols.",
            "An archive cannot be rebuilt identically. Crash reports from a shipped build \
             need its symbols, so keep the archive of any version still in the field.",
            Unit::Custom(xcode_archives),
            vec![xcode.join("Archives")],
        )
    });
    out.push(Target {
        owners: &["Xcode"],
        ..base(
            "xcode-device-support",
            Group::Xcode,
            "Device support files",
            "Debug symbols Xcode copied from each iPhone, iPad, Apple Watch, Apple TV, and \
             Vision Pro you connected, one folder per OS version.",
            "Xcode copies the symbols from a device again the next time it connects, which \
             takes a few minutes.",
            Unit::Custom(device_support),
            vec![
                xcode.join("iOS DeviceSupport"),
                xcode.join("watchOS DeviceSupport"),
                xcode.join("tvOS DeviceSupport"),
                xcode.join("visionOS DeviceSupport"),
                xcode.join("xrOS DeviceSupport"),
            ],
        )
    });
    out.push(Target {
        owners: &["Xcode"],
        ..base(
            "xcode-caches",
            Group::Xcode,
            "Xcode caches",
            "Caches Xcode keeps outside of DerivedData: documentation, symbol, and download data.",
            "Xcode rebuilds them as it needs them; documentation may download again.",
            Unit::Whole,
            vec![env.home_join("Library/Caches/com.apple.dt.Xcode")],
        )
    });
    out.push(Target {
        owners: &["Xcode"],
        ..base(
            "xcode-previews",
            Group::Xcode,
            "SwiftUI previews",
            "Simulator devices and build products behind Xcode's SwiftUI previews.",
            "Xcode creates them again the next time a preview runs, which is slower once.",
            Unit::Whole,
            vec![xcode.join("UserData/Previews")],
        )
    });
    out.push(Target {
        owners: &["Xcode", "xcodebuild", "Simulator"],
        ..base(
            "xcode-test-devices",
            Group::Xcode,
            "Xcode test devices",
            "Cloned simulators Xcode makes for parallel testing.",
            "Xcode clones them again on the next parallel test run.",
            Unit::Whole,
            vec![dev.join("XCTestDevices")],
        )
    });
}

/// The label of one simulator, from its `device.plist` when that is XML text:
/// `iPhone 15 (iOS 17.2)`. Binary plists and unreadable files give `None`.
fn device_label(dir: &Path) -> Option<String> {
    let text = read_text(&dir.join("device.plist"), 64 * 1024)?;
    let name = plist_string(&text, "name")?;
    match plist_string(&text, "runtime") {
        Some(runtime) => Some(format!("{name} ({})", runtime_label(&runtime))),
        None => Some(name),
    }
}

/// The `<string>` that directly follows `<key>key</key>` in XML plist text, with the
/// five XML entities decoded. Enough for Xcode's small plists; not a plist parser.
fn plist_string(text: &str, key: &str) -> Option<String> {
    let marker = format!("<key>{key}</key>");
    let rest = text[text.find(&marker)? + marker.len()..].trim_start();
    let rest = rest.strip_prefix("<string>")?;
    let value = rest[..rest.find("</string>")?]
        .trim()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    (!value.is_empty()).then_some(value)
}

/// `com.apple.CoreSimulator.SimRuntime.iOS-17-2` → `iOS 17.2`.
#[must_use]
pub fn runtime_label(runtime: &str) -> String {
    let tail = runtime.rsplit_once('.').map_or(runtime, |(_, t)| t);
    match tail.split_once('-') {
        Some((os, version)) => format!("{os} {}", version.replace('-', ".")),
        None => tail.to_owned(),
    }
}

/// Each simulator's UUID folder, named by its device when that is cheap to read.
fn simulator_devices(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    child_dirs(dir)
        .into_iter()
        .map(|p| {
            let label = device_label(&p).unwrap_or_else(|| file_name(&p));
            ItemSpec::one(p, label)
        })
        .collect()
}

fn simulators(env: &Env, out: &mut Vec<Target>) {
    if env.os != Os::Mac {
        return;
    }
    let core = env.home_join("Library/Developer/CoreSimulator");
    out.push(Target {
        owners: &["Simulator", "Xcode"],
        ..base(
            "simulator-caches",
            Group::Xcode,
            "Simulator caches",
            "Caches the iOS Simulator and CoreSimulator keep, such as dyld shared caches.",
            "The simulator builds them again the next time a device boots, which makes that \
             first boot slower.",
            Unit::Whole,
            vec![core.join("Caches")],
        )
    });
    out.push(Target {
        class: Class::Elsewhere,
        owners: &["Simulator", "Xcode"],
        handoff: Some(Handoff {
            command: Some("xcrun simctl delete unavailable"),
            app: Some("Xcode"),
            how: "Delete simulators in Xcode (Window, Devices and Simulators) or run \
                  xcrun simctl delete unavailable for the ones whose runtime is gone.",
        }),
        ..base(
            "simulator-devices",
            Group::Xcode,
            "Simulator devices",
            "Every simulator you created, with the apps and data installed on it.",
            "A deleted simulator loses its installed apps and data; Xcode can create a new one \
             of the same model.",
            Unit::Custom(simulator_devices),
            vec![core.join("Devices")],
        )
    });
    out.push(Target {
        class: Class::Elsewhere,
        owners: &["Simulator", "Xcode"],
        handoff: Some(Handoff {
            command: Some("xcrun simctl runtime delete <runtime>"),
            app: Some("Xcode"),
            how: "Remove runtimes in Xcode (Settings, Components) or with \
                  xcrun simctl runtime delete. A runtime Xcode no longer lists stays in a \
                  folder macOS protects; neither Xcode nor simctl can remove it.",
        }),
        ..base(
            "simulator-runtimes",
            Group::Xcode,
            "Simulator runtimes",
            "The iOS, watchOS, tvOS, and visionOS systems the simulators run, each several GB.",
            "A removed runtime downloads again from Xcode's Components settings when you need it.",
            Unit::Custom(runtime_items),
            runtime_roots(&core),
        )
    });
}

/// Where simulator runtimes keep their disk images. The runtimes Xcode mounts under
/// `/Library/Developer/CoreSimulator/Volumes` are read-only views of these images, so
/// the images are what the runtimes cost on disk (measuring the mounted views counts
/// every runtime at its unpacked size and takes half a minute).
fn runtime_roots(core: &Path) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = ["iOS", "watchOS", "tvOS", "xrOS"]
        .iter()
        .map(|p| {
            PathBuf::from(format!(
                "/System/Library/AssetsV2/com_apple_MobileAsset_{p}SimulatorRuntime"
            ))
        })
        .collect();
    roots.push(PathBuf::from("/Library/Developer/CoreSimulator/Images"));
    roots.push(core.join("Profiles/Runtimes"));
    roots
}

/// CoreSimulator's list of the runtime images it manages (a binary plist), the list
/// `simctl runtime list` shows.
const RUNTIME_REGISTRY: &str = "/Library/Developer/CoreSimulator/Images/images.plist";

/// One item per runtime: each `.asset` folder of a MobileAsset root (named
/// `iOS 18.4 (22E238)` from its `Info.plist`), each `.dmg` in `CoreSimulator/Images`,
/// and each `.simruntime` bundle in the user's `Profiles/Runtimes`. An asset folder
/// CoreSimulator's registry does not name is one Xcode no longer lists: its note says
/// so, because `simctl runtime delete` cannot reach it.
fn runtime_items(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    let registry = read_registry(Path::new(RUNTIME_REGISTRY));
    runtime_items_in(dir, registry.as_deref())
}

/// The registry's bytes, when it can be read (at most 4 MiB).
fn read_registry(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    fs::read(path).ok()
}

/// Whether the registry names an asset folder. The folder name (a 40-character hash)
/// appears in the image's path, stored as plain ASCII in the binary plist. A registry
/// that is unreadable, not a plist, or names no asset folder at all (reset, another
/// layout) says nothing (`None`), so no runtime is called stranded on its word.
fn registered(registry: Option<&[u8]>, asset: &str) -> Option<bool> {
    let registry = registry?;
    let needle = asset.as_bytes();
    let plist = registry.starts_with(b"bplist") || registry.starts_with(b"<?xml");
    if needle.is_empty() || !plist || !contains(registry, b".asset/") {
        return None;
    }
    Some(contains(registry, needle))
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn runtime_items_in(dir: &Path, registry: Option<&[u8]>) -> Vec<ItemSpec> {
    let platform = file_name(dir)
        .strip_prefix("com_apple_MobileAsset_")
        .and_then(|n| n.strip_suffix("SimulatorRuntime"))
        .map(|p| {
            if p == "xrOS" {
                "visionOS".to_owned()
            } else {
                p.to_owned()
            }
        });
    let mut out = Vec::new();
    let Ok(read) = fs::read_dir(dir) else {
        return out;
    };
    let mut paths: Vec<PathBuf> = read.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let name = file_name(&path);
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let label = match (&platform, ext) {
            (Some(platform), "asset") => runtime_asset_label(&path, platform),
            (None, "dmg") => format!("Runtime disk image {}", name.trim_end_matches(".dmg")),
            (None, "simruntime") => name.trim_end_matches(".simruntime").to_owned(),
            _ => continue,
        };
        let stranded = platform.is_some() && registered(registry, &name) == Some(false);
        let mut spec = ItemSpec::one(path, label);
        if stranded {
            spec.note = Some("Xcode no longer lists it; simctl cannot remove it".to_owned());
        }
        out.push(spec);
    }
    out
}

/// `iOS 18.4 (22E238)` from a runtime asset's `Info.plist` (XML), else the folder name.
fn runtime_asset_label(asset: &Path, platform: &str) -> String {
    let text = read_text(&asset.join("Info.plist"), 64 * 1024).unwrap_or_default();
    match (
        plist_string(&text, "SimulatorVersion"),
        plist_string(&text, "Build"),
    ) {
        (Some(v), Some(b)) => format!("{platform} {v} ({b})"),
        (Some(v), None) => format!("{platform} {v}"),
        _ => format!("{platform} runtime {}", file_name(asset)),
    }
}

// ---------------------------------------------------------------------------------
// Android and Gradle
// ---------------------------------------------------------------------------------

/// Each `android-XX/<tag>/<abi>` folder under `system-images`, named `android-34 / google_apis / arm64-v8a`.
fn system_images(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    let mut out = Vec::new();
    for api in child_dirs(dir) {
        for tag in child_dirs(&api) {
            for abi in child_dirs(&tag) {
                let label = format!(
                    "{} / {} / {}",
                    file_name(&api),
                    file_name(&tag),
                    file_name(&abi)
                );
                out.push(ItemSpec::one(abi, label));
            }
        }
    }
    out
}

/// Each `X.avd` folder with its sibling `X.ini` as one item, named `X` with spaces for
/// underscores.
fn avds(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    child_dirs(dir)
        .into_iter()
        .filter_map(|avd| {
            let name = file_name(&avd);
            let stem = name.strip_suffix(".avd")?.to_owned();
            let mut paths = vec![avd];
            let ini = dir.join(format!("{stem}.ini"));
            if fs::symlink_metadata(&ini).is_ok_and(|m| m.is_file()) {
                paths.push(ini);
            }
            Some(ItemSpec {
                paths,
                label: stem.replace('_', " "),
                keep: None,
                class: None,
                note: None,
                owner: None,
            })
        })
        .collect()
}

/// Android Studio's own cache folders in the Google cache folder.
/// ccache's own sub-folders of its cache folder: one per hex digit for the cached data,
/// and `tmp`. Everything else stays, above all `ccache.conf`, which is in the cache
/// folder when `CCACHE_DIR` is set, with `~/.ccache`, and on Windows.
const CCACHE_OWN: &[&str] = &[
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "b", "c", "d", "e", "f", "tmp",
];

/// One item per ccache folder: its [`CCACHE_OWN`] sub-folders that are there, moved
/// together. The label is the folder, so `~/.ccache` and the newer location differ.
fn ccache_items(dir: &Path, env: &Env) -> Vec<ItemSpec> {
    let paths: Vec<PathBuf> = CCACHE_OWN
        .iter()
        .filter_map(|sub| real_subdir(dir, sub))
        .collect();
    if paths.is_empty() {
        return Vec::new();
    }
    let label = match dir.strip_prefix(&env.home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    };
    vec![ItemSpec {
        paths,
        label,
        keep: None,
        class: None,
        note: None,
        owner: None,
    }]
}

/// The sub-folders of an IntelliJ-based IDE's system folder that the IDE builds again
/// by itself. Everything else stays: `LocalHistory` (the IDE's own history of your
/// edits, which nothing re-creates), plugins, project settings, and whatever a future
/// version keeps there.
const IDE_REBUILT: &[&str] = &[
    "caches",
    "index",
    "tmp",
    "compile-server",
    "compiler",
    "global-model-cache",
    "gmaven.index",
    "jcef_cache",
    "vcs-log",
    "log",
];

/// One item per IDE version folder under `dir` whose name starts with one of
/// `prefixes` and ends in a version (`AndroidStudio2024.2`, `IntelliJIdea2024.1`):
/// its [`IDE_REBUILT`] sub-folders that are there, moved together. Other folders there
/// (JetBrains Toolbox on Windows, Chrome under `Google`) are never items.
///
/// Per product (`WebStorm`, `AndroidStudio`) the newest version is for review and says
/// so; older ones say which version is newer.
fn ide_system_items(dir: &Path, prefixes: &[&str]) -> Vec<ItemSpec> {
    // (product, version, item)
    let mut found: Vec<(String, Vec<u32>, ItemSpec)> = Vec::new();
    for version in child_dirs(dir) {
        let name = file_name(&version);
        let known = prefixes.iter().any(|p| name.starts_with(p));
        let tail = name
            .rsplit(|c: char| !(c.is_ascii_digit() || c == '.'))
            .next()
            .filter(|v| v.len() >= 4 && v.starts_with(|c: char| c.is_ascii_digit()))
            .unwrap_or("");
        if !known || tail.is_empty() {
            continue;
        }
        let paths: Vec<PathBuf> = IDE_REBUILT
            .iter()
            .filter_map(|sub| real_subdir(&version, sub))
            .collect();
        if paths.is_empty() {
            continue;
        }
        let product = name[..name.len() - tail.len()].to_owned();
        let number = version_of(tail).unwrap_or_default();
        found.push((
            product,
            number,
            ItemSpec {
                paths,
                label: name,
                keep: None,
                class: None,
                note: None,
                owner: None,
            },
        ));
    }
    let newest: Vec<(String, Vec<u32>, String)> = found
        .iter()
        .map(|(product, v, spec)| (product.clone(), v.clone(), spec.label.clone()))
        .collect();
    found
        .into_iter()
        .map(|(product, v, mut spec)| {
            let top = newest
                .iter()
                .filter(|(p, _, _)| *p == product)
                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.2.cmp(&a.2)));
            match top {
                Some((_, tv, _)) if *tv == v => {
                    spec.class = Some(Class::Review);
                    spec.note = Some(format!("Newest {product}; re-indexes on next open"));
                }
                Some((_, _, top_name)) => {
                    spec.note = Some(format!("Older than {top_name}"));
                }
                None => {}
            }
            spec
        })
        .collect()
}

fn android_studio_items(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    ide_system_items(dir, &["AndroidStudio"])
}

fn jetbrains_items(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    ide_system_items(dir, JETBRAINS_FOLDERS)
}

/// How JetBrains names its per-version folders.
const JETBRAINS_FOLDERS: &[&str] = &[
    "IntelliJIdea",
    "IdeaIC",
    "WebStorm",
    "PyCharm",
    "PyCharmCE",
    "GoLand",
    "CLion",
    "Rider",
    "RustRover",
    "PhpStorm",
    "DataGrip",
    "RubyMine",
    "DataSpell",
    "Aqua",
    "Fleet",
];

fn android_sdk(env: &Env, out: &mut Vec<Target>) {
    let sdk_default = match env.os {
        Os::Mac => env.home_join("Library/Android/sdk"),
        Os::Linux => env.home_join("Android/Sdk"),
        Os::Windows => env.local_app_data().join("Android/Sdk"),
    };
    let sdk = var_or(env, &["ANDROID_HOME", "ANDROID_SDK_ROOT"], sdk_default);
    let avd_home = env
        .path_var("ANDROID_AVD_HOME")
        .or_else(|| env.path_var("ANDROID_USER_HOME").map(|h| h.join("avd")))
        .unwrap_or_else(|| env.home_join(".android/avd"));
    out.push(Target {
        class: Class::Elsewhere,
        owners: &["studio", "studio64", "emulator"],
        handoff: Some(Handoff {
            command: Some("sdkmanager --uninstall <package>"),
            app: Some("Android Studio"),
            how:
                "Uninstall system images in Android Studio (Settings, SDK Manager, SDK Platforms, \
                  Show Package Details) or with sdkmanager --uninstall.",
        }),
        ..base(
            "android-system-images",
            Group::Android,
            "Android system images",
            "The Android systems the emulator boots, one per API level, variant, and CPU type.",
            "A removed image downloads again from the SDK Manager; virtual devices built on it \
             will not start until it is back.",
            Unit::Custom(system_images),
            vec![sdk.join("system-images")],
        )
    });
    out.push(Target {
        class: Class::Review,
        owners: &["emulator", "qemu-system-aarch64", "qemu-system-x86_64"],
        ..base(
            "android-avds",
            Group::Android,
            "Android virtual devices",
            "Each emulator you created in Android Studio, with its apps and data.",
            "A removed virtual device loses its installed apps and data; you can create a \
             new one of the same model in Device Manager.",
            Unit::Custom(avds),
            vec![avd_home],
        )
    });
    out.push(Target {
        owners: &["studio", "studio64"],
        ..base(
            "android-studio-caches",
            Group::Android,
            "Android Studio caches",
            "Indexes and caches Android Studio keeps for each version. Its local history of \
             your edits stays.",
            "Android Studio rebuilds its indexes on the next start, which takes a few minutes.",
            Unit::Custom(android_studio_items),
            vec![env.cache_dir().join("Google")],
        )
    });
}

fn gradle(env: &Env, out: &mut Vec<Target>) {
    let home = var_or(env, &["GRADLE_USER_HOME"], env.home_join(".gradle"));
    out.push(base(
        "gradle-caches",
        Group::Android,
        "Gradle caches",
        "Downloaded dependencies, compiled build scripts, and transforms Gradle keeps for every project.",
        "Gradle downloads and compiles what a build needs on its next run, which is slower once.",
        Unit::Whole,
        vec![home.join("caches")],
    ));
    out.push(base(
        "gradle-wrapper",
        Group::Android,
        "Gradle distributions",
        "One Gradle download per version that a project's wrapper asked for.",
        "A project's wrapper downloads its Gradle version again on the next build.",
        children(),
        vec![home.join("wrapper/dists")],
    ));
}

// ---------------------------------------------------------------------------------
// Package caches
// ---------------------------------------------------------------------------------

/// Deno's cache folders, leaving `location_data` (localStorage of scripts run with
/// `--location`) alone.
fn deno_item(path: &Path) -> bool {
    any_child(path) && file_name(path) != "location_data"
}

/// Pub's caches, leaving the globally activated tools (`bin`, `global_packages`).
fn pub_item(path: &Path) -> bool {
    any_child(path) && !matches!(file_name(path).as_str(), "bin" | "global_packages")
}

fn js_caches(env: &Env, out: &mut Vec<Target>) {
    let npm_default = match env.os {
        Os::Windows => env.local_app_data().join("npm-cache"),
        _ => env.home_join(".npm"),
    };
    out.push(base(
        "npm-cache",
        Group::PackageCaches,
        "npm cache",
        "Every package tarball and registry response npm downloaded.",
        "npm downloads packages again the next time a project installs them. \
         Installed node_modules folders keep working.",
        Unit::Whole,
        vec![var_or(env, &["npm_config_cache", "NPM_CONFIG_CACHE"], npm_default).join("_cacache")],
    ));
    let pnpm_store = env
        .path_var("npm_config_store_dir")
        .or_else(|| env.path_var("PNPM_HOME").map(|h| h.join("store")))
        .unwrap_or_else(|| {
            if env.os == Os::Mac {
                env.home_join("Library/pnpm/store")
            } else {
                env.data_dir().join("pnpm/store")
            }
        });
    out.push(Target {
        class: Class::Elsewhere,
        handoff: Some(Handoff {
            command: Some("pnpm store prune"),
            app: None,
            how: "Run pnpm store prune: it removes only packages no project links to. \
                  Deleting the folder by hand would break the hard links of installed projects.",
        }),
        ..base(
            "pnpm-store",
            Group::PackageCaches,
            "pnpm content store",
            "The single copy of every package pnpm installed, hard-linked into project node_modules folders.",
            "pnpm store prune frees only what no project uses anymore; the rest stays linked. \
             Pruned packages download again when needed.",
            Unit::Whole,
            vec![pnpm_store],
        )
    });
    out.push(base(
        "pnpm-cache",
        Group::PackageCaches,
        "pnpm metadata cache",
        "Registry metadata pnpm keeps to resolve versions quickly.",
        "pnpm fetches the metadata again on the next install.",
        Unit::Whole,
        vec![if env.os == Os::Windows {
            env.local_app_data().join("pnpm-cache")
        } else {
            env.cache_dir().join("pnpm")
        }],
    ));
    yarn_bun_deno(env, out);
}

fn yarn_bun_deno(env: &Env, out: &mut Vec<Target>) {
    let yarn_default = match env.os {
        Os::Mac => env.cache_dir().join("Yarn"),
        Os::Linux => env.cache_dir().join("yarn"),
        Os::Windows => env.local_app_data().join("Yarn/Cache"),
    };
    out.push(base(
        "yarn-cache",
        Group::PackageCaches,
        "Yarn cache (v1)",
        "Package tarballs Yarn Classic downloaded.",
        "Yarn downloads packages again the next time a project installs them.",
        Unit::Whole,
        vec![var_or(env, &["YARN_CACHE_FOLDER"], yarn_default)],
    ));
    let berry = if env.os == Os::Windows {
        env.local_app_data().join("Yarn/Berry/cache")
    } else {
        env.home_join(".yarn/berry/cache")
    };
    // Review, not safe: Plug'n'Play projects run straight from these archives.
    out.push(Target {
        class: Class::Review,
        ..base(
            "yarn-berry-cache",
            Group::PackageCaches,
            "Yarn global cache (v2+)",
            "Package archives Yarn Berry shares between projects that use the global cache. \
             Projects using Plug'n'Play load their packages from here.",
            "Projects that use it stop working until you run yarn install in each; projects \
             that keep their own .yarn/cache are not touched.",
            Unit::Whole,
            vec![berry],
        )
    });
    let bun_default = env
        .path_var("BUN_INSTALL")
        .unwrap_or_else(|| env.home_join(".bun"))
        .join("install/cache");
    out.push(base(
        "bun-cache",
        Group::PackageCaches,
        "Bun cache",
        "Packages Bun downloaded, hard-linked into project node_modules folders.",
        "Bun downloads packages again on the next install. Installed projects keep working.",
        Unit::Whole,
        vec![var_or(env, &["BUN_INSTALL_CACHE_DIR"], bun_default)],
    ));
    out.push(base(
        "deno-cache",
        Group::PackageCaches,
        "Deno cache",
        "Remote modules, npm packages, and compiled output Deno keeps.",
        "Deno downloads and compiles modules again the next time a script needs them.",
        children_where(deno_item),
        vec![var_or(env, &["DENO_DIR"], env.cache_dir().join("deno"))],
    ));
}

/// Poetry's cache root.
fn poetry_root(env: &Env) -> PathBuf {
    let default = if env.os == Os::Windows {
        env.local_app_data().join("pypoetry/Cache")
    } else {
        env.cache_dir().join("pypoetry")
    };
    var_or(env, &["POETRY_CACHE_DIR"], default)
}

/// Poetry's cache folders other than its virtual environments.
fn python_caches(env: &Env, out: &mut Vec<Target>) {
    let pip_default = if env.os == Os::Windows {
        env.local_app_data().join("pip/Cache")
    } else {
        env.cache_dir().join("pip")
    };
    out.push(base(
        "pip-cache",
        Group::PackageCaches,
        "pip cache",
        "Wheels and HTTP responses pip downloaded.",
        "pip downloads packages again the next time something installs them.",
        Unit::Whole,
        vec![var_or(env, &["PIP_CACHE_DIR"], pip_default)],
    ));
    let uv_default = match env.os {
        Os::Windows => env.local_app_data().join("uv/cache"),
        Os::Mac => env
            .path_var("XDG_CACHE_HOME")
            .unwrap_or_else(|| env.home_join(".cache"))
            .join("uv"),
        Os::Linux => env.cache_dir().join("uv"),
    };
    out.push(base(
        "uv-cache",
        Group::PackageCaches,
        "uv cache",
        "Wheels, source builds, and Python downloads uv keeps, hard-linked into virtual environments.",
        "uv downloads and builds packages again on the next install. Existing virtual \
         environments keep working.",
        Unit::Whole,
        vec![var_or(env, &["UV_CACHE_DIR"], uv_default)],
    ));
    let poetry = poetry_root(env);
    out.push(base(
        "poetry-cache",
        Group::PackageCaches,
        "Poetry cache",
        "Package archives and repository metadata Poetry downloaded.",
        "Poetry downloads packages again on the next install.",
        Unit::Whole,
        vec![poetry.join("cache"), poetry.join("artifacts")],
    ));
    out.push(Target {
        class: Class::Review,
        ..base(
            "poetry-virtualenvs",
            Group::PackageCaches,
            "Poetry virtual environments",
            "The virtual environments Poetry created for your projects.",
            "A project's environment is gone until poetry install builds it again; packages \
             download again unless cached.",
            children(),
            vec![poetry.join("virtualenvs")],
        )
    });
    out.push(base(
        "conda-pkgs",
        Group::PackageCaches,
        "Conda package cache",
        "Package archives and unpacked copies conda keeps; environments hard-link their files from them.",
        "conda downloads packages again when an environment needs them. Existing \
         environments keep working.",
        Unit::Whole,
        ["miniconda3", "anaconda3", "miniforge3", "mambaforge", "micromamba", ".conda"]
            .iter()
            .map(|d| env.home_join(d).join("pkgs"))
            .collect(),
    ));
}

/// `$GOPATH` (first entry) `/pkg/mod`, `$GOMODCACHE`, or `~/go/pkg/mod`.
fn go_mod_cache(env: &Env) -> PathBuf {
    if let Some(p) = env.path_var("GOMODCACHE") {
        return p;
    }
    let separator = if env.os == Os::Windows { ';' } else { ':' };
    let gopath = env
        .var("GOPATH")
        .and_then(|v| v.split(separator).find(|s| !s.is_empty()))
        .map_or_else(
            || env.home_join("go"),
            |first| {
                let p = PathBuf::from(first);
                if p.is_absolute() {
                    p
                } else {
                    env.home.join(p)
                }
            },
        );
    gopath.join("pkg/mod")
}

fn compiled_caches(env: &Env, out: &mut Vec<Target>) {
    let cargo = var_or(env, &["CARGO_HOME"], env.home_join(".cargo"));
    out.push(Target {
        owners: &["cargo"],
        ..base(
            "cargo-registry",
            Group::PackageCaches,
            "Cargo registry",
            "Crate archives, unpacked sources, and the index Cargo downloaded.",
            "Cargo downloads crates again on the next build that needs them. Builds are \
             slower once.",
            Unit::Whole,
            vec![cargo.join("registry")],
        )
    });
    out.push(Target {
        owners: &["cargo"],
        ..base(
            "cargo-git",
            Group::PackageCaches,
            "Cargo git checkouts",
            "Clones and checkouts of git dependencies Cargo fetched.",
            "Cargo clones them again on the next build that needs them.",
            Unit::Whole,
            vec![cargo.join("git")],
        )
    });
    out.push(base(
        "go-mod-cache",
        Group::PackageCaches,
        "Go module cache",
        "Source of every Go module your builds downloaded. Its files are read-only.",
        "Go downloads modules again on the next build that needs them.",
        Unit::Whole,
        vec![go_mod_cache(env)],
    ));
    out.push(base(
        "go-build-cache",
        Group::PackageCaches,
        "Go build cache",
        "Compiled packages and test results Go reuses between builds.",
        "Go compiles everything again on the next build, which is slower once.",
        Unit::Whole,
        vec![var_or(env, &["GOCACHE"], env.cache_dir().join("go-build"))],
    ));
    let sccache_default = match env.os {
        Os::Mac => env.cache_dir().join("Mozilla.sccache"),
        Os::Linux => env.cache_dir().join("sccache"),
        Os::Windows => env.local_app_data().join("Mozilla/sccache/cache"),
    };
    out.push(Target {
        owners: &["sccache"],
        ..base(
            "sccache-cache",
            Group::PackageCaches,
            "sccache cache",
            "Compiled C, C++, and Rust objects sccache reuses between builds.",
            "The next build compiles from scratch once; sccache fills the cache again \
             as it goes.",
            Unit::Whole,
            vec![var_or(env, &["SCCACHE_DIR"], sccache_default)],
        )
    });
    // ccache moved from `~/.ccache` to the cache folder; either may hold the cache.
    let ccache_paths = env.path_var("CCACHE_DIR").map_or_else(
        || vec![env.home_join(".ccache"), env.cache_dir().join("ccache")],
        |p| vec![p],
    );
    out.push(Target {
        owners: &["ccache"],
        ..base(
            "ccache-cache",
            Group::PackageCaches,
            "ccache cache",
            "Compiled C and C++ objects ccache reuses between builds.",
            "The next build compiles from scratch once; ccache fills the cache again \
             as it goes.",
            Unit::Custom(ccache_items),
            ccache_paths,
        )
    });
    // Review: `mvn install` puts the user's own builds here, which nothing downloads back.
    out.push(Target {
        class: Class::Review,
        ..base(
            "maven-repository",
            Group::PackageCaches,
            "Maven local repository",
            "Every artifact Maven downloaded, plus anything you put there with mvn install.",
            "Maven downloads dependencies again on the next build. Artifacts you built \
         yourself with mvn install are gone until you install them again.",
            Unit::Whole,
            vec![env.home_join(".m2/repository")],
        )
    });
}

fn dotnet_caches(env: &Env, out: &mut Vec<Target>) {
    out.push(Target {
        owners: &["dotnet"],
        ..base(
            "nuget-cache",
            Group::PackageCaches,
            "NuGet packages",
            "Packages .NET builds downloaded and unpacked.",
            "NuGet restores the packages on the next build that needs them.",
            Unit::Whole,
            vec![var_or(
                env,
                &["NUGET_PACKAGES"],
                env.home_join(".nuget/packages"),
            )],
        )
    });
}

fn mobile_caches(env: &Env, out: &mut Vec<Target>) {
    if env.os == Os::Mac {
        out.push(base(
            "cocoapods-cache",
            Group::PackageCaches,
            "CocoaPods cache",
            "Pod sources and specs CocoaPods downloaded.",
            "CocoaPods downloads pods again on the next pod install.",
            Unit::Whole,
            vec![env.cache_dir().join("CocoaPods")],
        ));
        out.push(base(
            "carthage-cache",
            Group::PackageCaches,
            "Carthage cache",
            "Frameworks and repositories Carthage downloaded.",
            "Carthage downloads and builds them again on the next update.",
            Unit::Whole,
            vec![env.cache_dir().join("org.carthage.CarthageKit")],
        ));
    }
    if env.os != Os::Windows {
        out.push(base(
            "swiftpm-cache",
            Group::PackageCaches,
            "Swift Package Manager cache",
            "Repositories and manifests Swift packages downloaded.",
            "Swift Package Manager fetches packages again on the next resolve.",
            Unit::Whole,
            vec![env.cache_dir().join("org.swift.swiftpm")],
        ));
    }
    let pub_default = if env.os == Os::Windows {
        env.local_app_data().join("Pub/Cache")
    } else {
        env.home_join(".pub-cache")
    };
    out.push(base(
        "pub-cache",
        Group::PackageCaches,
        "Dart and Flutter pub cache",
        "Packages Dart and Flutter downloaded. Tools installed with dart pub global activate are left alone.",
        "pub downloads packages again on the next pub get.",
        children_where(pub_item),
        vec![var_or(env, &["PUB_CACHE"], pub_default)],
    ));
}

fn misc_caches(env: &Env, out: &mut Vec<Target>) {
    if env.os != Os::Windows {
        out.push(base(
            "homebrew-downloads",
            Group::PackageCaches,
            "Homebrew downloads",
            "Bottles and installers Homebrew downloaded.",
            "Homebrew downloads them again the next time a formula or cask needs them.",
            Unit::Whole,
            vec![var_or(
                env,
                &["HOMEBREW_CACHE"],
                env.cache_dir().join("Homebrew"),
            )],
        ));
    }
    let composer = match env.os {
        Os::Mac => vec![
            env.home_join(".composer/cache"),
            env.cache_dir().join("composer"),
        ],
        Os::Linux => vec![
            env.cache_dir().join("composer"),
            env.home_join(".composer/cache"),
        ],
        Os::Windows => vec![env.local_app_data().join("Composer")],
    };
    out.push(base(
        "composer-cache",
        Group::PackageCaches,
        "Composer cache",
        "Package archives Composer downloaded.",
        "Composer downloads packages again on the next install.",
        Unit::Whole,
        env.path_var("COMPOSER_CACHE_DIR")
            .map_or(composer, |p| vec![p]),
    ));
    out.push(base(
        "bundler-cache",
        Group::PackageCaches,
        "Bundler cache",
        "Gem files Bundler downloaded and the compact index it fetched. Installed gems are not here.",
        "Bundler downloads them again on the next bundle install.",
        Unit::Whole,
        vec![var_or(env, &["BUNDLE_USER_CACHE"], env.home_join(".bundle/cache"))],
    ));
    let gyp = if env.os == Os::Windows {
        env.local_app_data().join("node-gyp/Cache")
    } else {
        env.cache_dir().join("node-gyp")
    };
    out.push(base(
        "node-gyp-cache",
        Group::PackageCaches,
        "node-gyp headers",
        "Node.js header files node-gyp downloaded, one folder per Node version.",
        "node-gyp downloads the headers again the next time a native module builds.",
        children(),
        vec![gyp],
    ));
    let electron = if env.os == Os::Windows {
        env.local_app_data().join("electron/Cache")
    } else {
        env.cache_dir().join("electron")
    };
    out.push(base(
        "electron-cache",
        Group::PackageCaches,
        "Electron downloads",
        "Electron binaries downloaded when a project installed them.",
        "Electron downloads the binaries again the next time a project installs them.",
        Unit::Whole,
        vec![var_or(env, &["ELECTRON_CACHE"], electron)],
    ));
}

// ---------------------------------------------------------------------------------
// Toolchains
// ---------------------------------------------------------------------------------

/// The value of a top-level `key = "value"` line in TOML text, read as plain text.
fn toml_string(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let rest = line
            .trim()
            .strip_prefix(key)?
            .trim_start()
            .strip_prefix('=')?;
        let value = rest.trim().trim_matches(['"', '\'']);
        (!value.is_empty()).then(|| value.to_owned())
    })
}

/// Whether the toolchain folder `name` is the rustup default `default`: the same name
/// (`stable-aarch64-apple-darwin`), or the default as a prefix followed by a host
/// triple. A dated nightly (`nightly-2024-01-01-…`) is not the default `nightly`.
fn is_default_toolchain(name: &str, default: &str) -> bool {
    if name == default {
        return true;
    }
    name.strip_prefix(default)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|triple| triple.chars().next().is_some_and(|c| !c.is_ascii_digit()))
}

/// One item per rustup toolchain; the default one (from `settings.toml`) is kept.
fn rustup_toolchains(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    let default = dir
        .parent()
        .and_then(|root| read_text(&root.join("settings.toml"), 64 * 1024))
        .and_then(|text| toml_string(&text, "default_toolchain"));
    version_items(
        dir,
        |name| {
            default
                .as_deref()
                .is_some_and(|d| is_default_toolchain(name, d))
        },
        "The default toolchain",
    )
}

/// One item per nvm Node version; the one `alias/default` names exactly is kept.
fn nvm_versions(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    let default = dir
        .parent()
        .and_then(Path::parent)
        .and_then(|root| read_text(&root.join("alias/default"), 4096))
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty());
    version_items(
        dir,
        |name| {
            default
                .as_deref()
                .is_some_and(|d| name == d || name == format!("v{d}"))
        },
        "The default Node version",
    )
}

/// One item per pyenv Python; every version `version` (the global setting) lists is kept.
fn pyenv_versions(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    let selected: Vec<String> = dir
        .parent()
        .and_then(|root| read_text(&root.join("version"), 4096))
        .map(|t| {
            t.lines()
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default();
    version_items(
        dir,
        |name| selected.iter().any(|s| s == name),
        "The global Python version",
    )
}

fn toolchains(env: &Env, out: &mut Vec<Target>) {
    let rustup = var_or(env, &["RUSTUP_HOME"], env.home_join(".rustup"));
    out.push(Target {
        class: Class::Review,
        owners: &["rustc", "cargo"],
        ..base(
            "rustup-toolchains",
            Group::Toolchains,
            "Rust toolchains",
            "Every Rust toolchain rustup installed (stable, beta, nightly, pinned versions), \
             about a GB each.",
            "A removed toolchain installs again with rustup toolchain install; a project that \
             pins it in rust-toolchain.toml installs it on the next build.",
            Unit::Custom(rustup_toolchains),
            vec![rustup.join("toolchains")],
        )
    });
    if env.os != Os::Windows {
        let nvm = var_or(env, &["NVM_DIR"], env.home_join(".nvm"));
        out.push(Target {
            class: Class::Review,
            ..base(
                "nvm-node-versions",
                Group::Toolchains,
                "Node versions (nvm)",
                "Every Node.js version installed through nvm.",
                "A removed version installs again with nvm install; global npm packages \
                 installed under it are lost.",
                Unit::Custom(nvm_versions),
                vec![nvm.join("versions/node")],
            )
        });
    }
    out.push(Target {
        class: Class::Review,
        ..base(
            "fnm-node-versions",
            Group::Toolchains,
            "Node versions (fnm)",
            "Every Node.js version installed through fnm.",
            "A removed version installs again with fnm install; global npm packages \
             installed under it are lost.",
            children(),
            vec![var_or(env, &["FNM_DIR"], env.data_dir().join("fnm")).join("node-versions")],
        )
    });
    let volta = var_or(
        env,
        &["VOLTA_HOME"],
        if env.os == Os::Windows {
            env.local_app_data().join("Volta")
        } else {
            env.home_join(".volta")
        },
    );
    out.push(Target {
        class: Class::Review,
        ..base(
            "volta-node-versions",
            Group::Toolchains,
            "Node versions (Volta)",
            "Every Node.js version Volta unpacked.",
            "Volta downloads a version again when a project that pins it runs; global tools \
             installed under it are lost.",
            children(),
            vec![volta.join("tools/image/node")],
        )
    });
    let pyenv_default = if env.os == Os::Windows {
        env.home_join(".pyenv/pyenv-win")
    } else {
        env.home_join(".pyenv")
    };
    out.push(Target {
        class: Class::Review,
        ..base(
            "pyenv-versions",
            Group::Toolchains,
            "Python versions (pyenv)",
            "Every Python version pyenv built or installed, with the packages installed into it.",
            "A removed version installs again with pyenv install, which can take minutes to \
             compile; packages installed into it are lost.",
            Unit::Custom(pyenv_versions),
            vec![var_or(env, &["PYENV_ROOT"], pyenv_default).join("versions")],
        )
    });
}

// ---------------------------------------------------------------------------------
// Test browsers
// ---------------------------------------------------------------------------------

fn test_browsers(env: &Env, out: &mut Vec<Target>) {
    // `PLAYWRIGHT_BROWSERS_PATH=0` means "inside node_modules", not a folder.
    let playwright = env
        .var("PLAYWRIGHT_BROWSERS_PATH")
        .filter(|v| *v != "0")
        .and_then(|_| env.path_var("PLAYWRIGHT_BROWSERS_PATH"))
        .unwrap_or_else(|| env.cache_dir().join("ms-playwright"));
    out.push(base(
        "playwright-browsers",
        Group::TestBrowsers,
        "Playwright browsers",
        "Chromium, Firefox, and WebKit builds Playwright downloaded, one folder per browser build.",
        "Playwright downloads a browser again with npx playwright install, or when a test run asks.",
        children(),
        vec![playwright],
    ));
    out.push(base(
        "puppeteer-browsers",
        Group::TestBrowsers,
        "Puppeteer browsers",
        "Chrome builds Puppeteer downloaded.",
        "Puppeteer downloads Chrome again on the next install or launch that needs it.",
        children(),
        vec![var_or(
            env,
            &["PUPPETEER_CACHE_DIR"],
            env.home_join(".cache/puppeteer"),
        )],
    ));
    let cypress = if env.os == Os::Windows {
        env.local_app_data().join("Cypress/Cache")
    } else {
        env.cache_dir().join("Cypress")
    };
    out.push(base(
        "cypress-binaries",
        Group::TestBrowsers,
        "Cypress binaries",
        "One Cypress app download per version.",
        "Cypress downloads a version again with cypress install, or when a project needs it.",
        children(),
        vec![var_or(env, &["CYPRESS_CACHE_FOLDER"], cypress)],
    ));
}

// ---------------------------------------------------------------------------------
// Editors and IDEs
// ---------------------------------------------------------------------------------

/// Cache folders inside an Electron editor's data folder, with their names. Settings,
/// extensions' data, workspace storage, backups, and history are never listed.
const EDITOR_CACHES: [(&str, &str); 9] = [
    ("Cache", "Web cache"),
    ("CachedData", "Compiled code cache"),
    ("CachedExtensionVSIXs", "Downloaded extension packages"),
    ("Code Cache", "JavaScript code cache"),
    ("GPUCache", "GPU cache"),
    ("DawnGraphiteCache", "Graphics shader cache"),
    ("DawnWebGPUCache", "WebGPU shader cache"),
    ("logs", "Logs"),
    ("Service Worker/CacheStorage", "Service worker cache"),
];

/// The cache folders of [`EDITOR_CACHES`] that exist in the editor's data folder, each
/// one item.
fn editor_caches(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    EDITOR_CACHES
        .iter()
        .filter_map(|(rel, label)| real_subdir(dir, rel).map(|p| ItemSpec::one(p, *label)))
        .collect()
}

const EDITOR_AFTER: &str =
    "The editor rebuilds these on its next start, which can be a little slower once. \
                            Settings, extensions, and workspace data are not touched.";

fn editor_target(
    env: &Env,
    id: &'static str,
    name: &'static str,
    folder: &str,
    owners: &'static [&'static str],
) -> Target {
    Target {
        owners,
        ..base(
            id,
            Group::Editors,
            name,
            "Web, code, and graphics caches and logs the editor keeps in its data folder.",
            EDITOR_AFTER,
            Unit::Custom(editor_caches),
            vec![env.app_support().join(folder)],
        )
    }
}

/// Cursor's chat database in `globalStorage`: `state.vscdb` with its `-wal` and `-shm`
/// files, one item (shown and handed off, never moved).
fn cursor_state_items(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    let regular = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_file());
    let db = dir.join("state.vscdb");
    if !regular(&db) {
        return Vec::new();
    }
    let mut paths = vec![db];
    for ext in ["state.vscdb-wal", "state.vscdb-shm"] {
        let side = dir.join(ext);
        if regular(&side) {
            paths.push(side);
        }
    }
    vec![ItemSpec {
        paths,
        label: "Chats and editor state".to_owned(),
        keep: None,
        class: None,
        note: None,
        owner: None,
    }]
}

/// The data folders of the editors that have their own targets above.
const EDITOR_FOLDERS: &[&str] = &["Code", "Code - Insiders", "Cursor", "Windsurf", "VSCodium"];

fn editors(env: &Env, out: &mut Vec<Target>) {
    out.push(editor_target(
        env,
        "vscode-caches",
        "VS Code caches",
        "Code",
        &["Code", "Code Helper"],
    ));
    out.push(editor_target(
        env,
        "vscode-insiders-caches",
        "VS Code Insiders caches",
        "Code - Insiders",
        &["Code - Insiders", "Code - Insiders Helper"],
    ));
    out.push(editor_target(
        env,
        "cursor-caches",
        "Cursor caches",
        "Cursor",
        &["Cursor", "Cursor Helper"],
    ));
    out.push(editor_target(
        env,
        "windsurf-caches",
        "Windsurf caches",
        "Windsurf",
        &["Windsurf", "Windsurf Helper"],
    ));
    out.push(Target {
        class: Class::Elsewhere,
        owners: &["Cursor", "Cursor Helper"],
        handoff: Some(Handoff {
            command: None,
            app: Some("Cursor"),
            how: "In Cursor, delete chats you no longer need from its chat history; the \
                  database shrinks after that. Yardmaster never touches this file: it holds \
                  your chats and settings.",
        }),
        ..base(
            "cursor-state-db",
            Group::Editors,
            "Cursor chat database",
            "Cursor keeps its agent chats and editor state in one database. It can grow to \
             tens or hundreds of GB.",
            "Deleting chats in Cursor frees the space; the chats are gone. Moving the file \
             yourself would also lose your Cursor settings.",
            Unit::Custom(cursor_state_items),
            vec![env.app_support().join("Cursor/User/globalStorage")],
        )
    });
    if env.os == Os::Mac {
        out.push(Target {
            owners: &["Code", "Cursor", "Windsurf"],
            ..base(
                "editor-updaters",
                Group::Editors,
                "Editor update downloads",
                "Update packages VS Code, Cursor, and Windsurf downloaded before installing them.",
                "The editor downloads its next update again when it checks for one.",
                children(),
                vec![
                    env.cache_dir().join("com.microsoft.VSCode.ShipIt"),
                    env.cache_dir().join("com.todesktop.230313mzl4w4u92.ShipIt"),
                    env.cache_dir().join("com.exafunction.windsurf.ShipIt"),
                ],
            )
        });
        out.push(Target {
            owners: JETBRAINS,
            ..base(
                "jetbrains-logs",
                Group::Editors,
                "JetBrains logs",
                "Log files of each JetBrains IDE version.",
                "The IDE writes new logs as it runs; the old ones are gone.",
                children(),
                vec![env.home_join("Library/Logs/JetBrains")],
            )
        });
    }
    out.push(Target {
        owners: JETBRAINS,
        ..base(
            "jetbrains-caches",
            Group::Editors,
            "JetBrains caches",
            "Indexes and caches of each JetBrains IDE version, one item per product and \
             version. Its local history of your edits stays.",
            "The IDE rebuilds its indexes the next time you open a project, which takes \
             minutes on a large one.",
            Unit::Custom(jetbrains_items),
            vec![env.cache_dir().join("JetBrains")],
        )
    });
}

/// Process names of the JetBrains IDEs.
const JETBRAINS: &[&str] = &[
    "idea",
    "webstorm",
    "pycharm",
    "goland",
    "clion",
    "rider",
    "rustrover",
    "phpstorm",
    "datagrip",
];

// ---------------------------------------------------------------------------------
// Local AI
// ---------------------------------------------------------------------------------

/// Each `<publisher>/<model>` folder in LM Studio's models folder, named `publisher/model`.
fn lm_studio_models(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    let mut out = Vec::new();
    for publisher in child_dirs(dir) {
        for model in child_dirs(&publisher) {
            let label = format!("{}/{}", file_name(&publisher), file_name(&model));
            out.push(ItemSpec::one(model, label));
        }
    }
    out
}

/// `models--org--name` → `org/name`, `datasets--org--name` → `org/name (dataset)`,
/// `spaces--…` → `… (space)`; `None` for anything else in the cache folder.
fn hf_label(folder: &str) -> Option<String> {
    let (kind, rest) = folder.split_once("--")?;
    let name = rest.replace("--", "/");
    match kind {
        "models" => Some(name),
        "datasets" => Some(format!("{name} (dataset)")),
        "spaces" => Some(format!("{name} (space)")),
        _ => None,
    }
}

/// Each downloaded repository in the Hugging Face hub cache.
fn hf_repos(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    child_dirs(dir)
        .into_iter()
        .filter_map(|p| {
            let label = hf_label(&file_name(&p))?;
            Some(ItemSpec::one(p, label))
        })
        .collect()
}

fn local_ai(env: &Env, out: &mut Vec<Target>) {
    out.push(Target {
        class: Class::Review,
        owners: &["LM Studio", "LM-Studio", "lm-studio"],
        ..base(
            "lm-studio-models",
            Group::LocalAi,
            "LM Studio models",
            "Language models downloaded in LM Studio, one folder per publisher and model.",
            "A removed model downloads again from LM Studio, which can be many GB.",
            Unit::Custom(lm_studio_models),
            vec![
                env.home_join(".lmstudio/models"),
                env.home_join(".cache/lm-studio/models"),
            ],
        )
    });
    out.push(Target {
        class: Class::Elsewhere,
        owners: &["ollama"],
        handoff: Some(Handoff {
            command: Some("ollama rm <model>"),
            app: Some("Ollama"),
            how: "List models with ollama list and remove the ones you do not use with ollama rm.",
        }),
        ..base(
            "ollama-models",
            Group::LocalAi,
            "Ollama models",
            "Model layers Ollama pulled, shared between models, so a folder cannot be split per model.",
            "ollama rm frees the layers no other model uses; a removed model downloads again \
             with ollama pull.",
            Unit::Whole,
            vec![var_or(env, &["OLLAMA_MODELS"], env.home_join(".ollama/models"))],
        )
    });
    let hf = env
        .path_var("HF_HUB_CACHE")
        .or_else(|| env.path_var("HF_HOME").map(|h| h.join("hub")))
        .or_else(|| {
            env.path_var("XDG_CACHE_HOME")
                .map(|c| c.join("huggingface/hub"))
        })
        .unwrap_or_else(|| env.home_join(".cache/huggingface/hub"));
    out.push(Target {
        class: Class::Review,
        ..base(
            "huggingface-hub",
            Group::LocalAi,
            "Hugging Face models and datasets",
            "Models, datasets, and spaces downloaded through Hugging Face libraries, one folder per repository.",
            "A removed repository downloads again the next time code asks for it, which can \
             be many GB. Fine-tuned weights saved only here are lost.",
            Unit::Custom(hf_repos),
            vec![hf],
        )
    });
}

// ---------------------------------------------------------------------------------
// Containers and VMs
// ---------------------------------------------------------------------------------

fn containers(env: &Env, out: &mut Vec<Target>) {
    let docker = match env.os {
        Os::Mac => env.home_join("Library/Containers/com.docker.docker/Data/vms"),
        Os::Linux => env.home_join(".docker/desktop/vms"),
        Os::Windows => env.local_app_data().join("Docker/wsl"),
    };
    out.push(Target {
        class: Class::Elsewhere,
        owners: &["Docker Desktop", "com.docker.backend", "Docker"],
        handoff: Some(Handoff {
            command: Some("docker system prune"),
            app: Some("Docker Desktop"),
            how: "Remove unused images, containers, and build cache in Docker Desktop or with \
                  docker system prune; the disk image shrinks afterwards.",
        }),
        ..base(
            "docker-desktop-disk",
            Group::Containers,
            "Docker Desktop disk",
            "The virtual disk holding every image, container, volume, and build cache of Docker Desktop.",
            "The disk image does not shrink by itself; pruning inside Docker frees space \
             and the image shrinks afterwards. Volumes hold data that cannot be rebuilt.",
            Unit::Whole,
            vec![docker],
        )
    });
    if env.os == Os::Mac {
        out.push(Target {
            class: Class::Elsewhere,
            owners: &["OrbStack"],
            handoff: Some(Handoff {
                command: None,
                app: Some("OrbStack"),
                how: "Remove unused images, containers, and volumes in OrbStack; its disk \
                      shrinks by itself afterwards.",
            }),
            ..base(
                "orbstack-data",
                Group::Containers,
                "OrbStack data",
                "The disk holding OrbStack's images, containers, volumes, and Linux machines.",
                "Removing items inside OrbStack frees space. Volumes and machines hold data \
                 that cannot be rebuilt.",
                Unit::Whole,
                vec![env.home_join(".orbstack/data")],
            )
        });
    }
    if env.os != Os::Windows {
        out.push(Target {
            class: Class::Elsewhere,
            owners: &["colima", "limactl"],
            handoff: Some(Handoff {
                command: Some("colima ssh -- docker system prune"),
                app: None,
                how: "Prune inside the VM with colima ssh -- docker system prune; deleting \
                      the Colima folder would remove the VM and everything in it.",
            }),
            ..base(
                "colima-vm",
                Group::Containers,
                "Colima and Lima VMs",
                "The virtual machine disks of Colima and Lima, with their images, containers, and volumes.",
                "Pruning inside the VM frees space. Deleting the folder removes the whole VM \
                 and its data.",
                Unit::Whole,
                vec![env.home_join(".colima"), env.home_join(".lima")],
            )
        });
    }
    let podman = if env.os == Os::Linux {
        env.data_dir().join("containers/podman/machine")
    } else {
        env.home_join(".local/share/containers/podman/machine")
    };
    out.push(Target {
        class: Class::Elsewhere,
        owners: &["podman", "gvproxy"],
        handoff: Some(Handoff {
            command: Some("podman system prune"),
            app: None,
            how: "Run podman system prune; deleting the machine folder removes the VM \
                  and everything in it.",
        }),
        ..base(
            "podman-machine",
            Group::Containers,
            "Podman machine disk",
            "The virtual machine disk Podman runs its containers in.",
            "Pruning frees space inside the machine. Deleting the folder removes the machine \
             and its data.",
            Unit::Whole,
            vec![podman],
        )
    });
}

// ---------------------------------------------------------------------------------
// Project build output and Downloads
// ---------------------------------------------------------------------------------

/// Build output under the project roots (see [`crate::projects`]), split by how long
/// the project has been idle. With no roots both targets are kept, with no folders.
fn projects(env: &Env, out: &mut Vec<Target>) {
    let roots = env.project_roots().to_vec();
    out.push(base(
        "project-output-idle",
        Group::Projects,
        "Idle projects",
        "Dependencies, build output, and framework caches (node_modules, target, .venv, \
         Pods, build, .angular, .nx, …) of projects untouched for 30 days, in the folders agents worked in and the folders \
         you added. Only folders a project file names and git ignores.",
        "The next install or build in that project brings them back (npm install, cargo \
         build, …).",
        Unit::Custom(crate::projects::idle_items),
        roots.clone(),
    ));
    out.push(Target {
        class: Class::Review,
        ..base(
            "project-output-recent",
            Group::Projects,
            "Recent projects",
            "Dependencies and build output of projects changed in the last 30 days. Only \
             folders a project file names and git ignores.",
            "The next install or build brings them back, which takes a while in a project \
             you are working on.",
            Unit::Custom(crate::projects::recent_items),
            roots,
        )
    });
}

// ---------------------------------------------------------------------------------
// Other apps' caches
// ---------------------------------------------------------------------------------

/// `<DARWIN_USER_CACHE_DIR>` (`/private/var/folders/xx/yyyy/C`), derived from `TMPDIR`
/// (`/var/folders/xx/yyyy/T/`) without asking the system. `None` when `TMPDIR` is not
/// of that shape. `/var` is a link to `/private/var`, so the folder is resolved when it
/// exists: a path with a linked folder in it is never moved.
fn darwin_cache_dir(env: &Env) -> Option<PathBuf> {
    let tmp = PathBuf::from(env.var("TMPDIR")?);
    let names: Vec<String> = tmp
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let n = names.len();
    if n < 4 || names[n - 1] != "T" || names[n - 4] != "folders" {
        return None;
    }
    let cache = tmp.parent()?.join("C");
    Some(fs::canonicalize(&cache).unwrap_or(cache))
}

/// A regular file that is not hidden.
fn visible_file(path: &Path) -> bool {
    any_child(path) && fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

/// Cache folders at the top of a Chromium or Electron app's data folder, and its
/// crash report folders. Cookies, `Local Storage`, `IndexedDB`, and `Service Worker`
/// are never listed.
const CHROMIUM_CACHES: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "Crashpad/completed",
    "Crashpad/pending",
];

/// The data folders of Chromium-based apps directly inside `root`: each has a
/// `Local State` file, which a Chromium profile root always has. The editors with their
/// own targets are left out.
fn chromium_app_folders(root: &Path) -> Vec<PathBuf> {
    child_dirs(root)
        .into_iter()
        .filter(|p| !EDITOR_FOLDERS.contains(&file_name(p).as_str()))
        .filter(|p| fs::symlink_metadata(p.join("Local State")).is_ok_and(|m| m.is_file()))
        .collect()
}

/// One item for an app's data folder: its [`CHROMIUM_CACHES`] that are there.
fn chromium_app_items(dir: &Path, _env: &Env) -> Vec<ItemSpec> {
    if !fs::symlink_metadata(dir.join("Local State")).is_ok_and(|m| m.is_file()) {
        return Vec::new();
    }
    let paths: Vec<PathBuf> = CHROMIUM_CACHES
        .iter()
        .filter_map(|rel| real_subdir(dir, rel))
        .collect();
    if paths.is_empty() {
        return Vec::new();
    }
    vec![ItemSpec {
        paths,
        label: file_name(dir),
        keep: None,
        class: None,
        note: None,
        owner: Some(file_name(dir)),
    }]
}

fn app_caches(env: &Env, out: &mut Vec<Target>) {
    if env.os == Os::Mac {
        out.push(base(
            "wallpaper-cache",
            Group::AppCaches,
            "Wallpaper cache",
            "Images macOS keeps for your desktop wallpaper. Apps that change the wallpaper \
             often can let it grow to tens of GB.",
            "macOS creates again what it needs; the wallpaper may take a moment longer to \
             draw once.",
            children(),
            darwin_cache_dir(env)
                .map(|c| c.join("com.apple.wallpaper.caches"))
                .into_iter()
                .collect(),
        ));
        out.push(Target {
            class: Class::Review,
            ..base(
                "wallpaper-aerials",
                Group::AppCaches,
                "Aerial wallpaper videos",
                "The aerial wallpapers and screen savers macOS downloaded, one video each.",
                "An aerial wallpaper or screen saver downloads again when you choose it.",
                children_where(visible_file),
                vec![
                    env.home_join("Library/Application Support/com.apple.wallpaper/aerials/videos")
                ],
            )
        });
        out.push(Target {
            class: Class::Review,
            ..base(
                "crash-reports",
                Group::AppCaches,
                "Crash reports",
                "Crash and hang reports macOS kept for apps and system processes.",
                "You lose the report, nothing else. Apps and macOS are not affected.",
                children_where(visible_file),
                vec![env.home_join("Library/Logs/DiagnosticReports")],
            )
        });
    }
    out.push(base(
        "electron-app-caches",
        Group::AppCaches,
        "Electron and Chromium app caches",
        "Web, code, and graphics caches and crash reports of apps built on Electron or \
         Chromium (chat, notes, and design apps), one item per app. Logins, cookies, and \
         local data are never touched.",
        "Each app rebuilds these on its next start, which can be a little slower once. \
         Logins and local data stay.",
        Unit::Custom(chromium_app_items),
        chromium_app_folders(&env.app_support()),
    ));
}

/// File endings of installers and archives offered in Downloads.
const INSTALLER_ENDINGS: &[&str] = &[
    ".dmg",
    ".pkg",
    ".zip",
    ".iso",
    ".exe",
    ".msi",
    ".appimage",
    ".deb",
    ".rpm",
    ".tar.gz",
    ".tgz",
    ".7z",
    ".rar",
    ".xip",
];

/// Installers and archives in Downloads stay this many days before they are offered.
const DOWNLOAD_DAYS: u64 = 30;

/// A regular file (never a link) with an installer ending, unchanged for
/// [`DOWNLOAD_DAYS`] days.
fn old_installer(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    if name.starts_with('.') || !INSTALLER_ENDINGS.iter().any(|e| lower.ends_with(e)) {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    meta.is_file()
        && arrived(&meta)
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() >= DOWNLOAD_DAYS * 24 * 60 * 60)
}

/// When a file last changed on this disk: the newest of its modification time and its
/// status-change time (Unix) or creation time (Windows). Browsers often set the
/// modification time to the server's date, so a file downloaded a minute ago can look
/// years old by that alone; the status-change time cannot be set back.
fn arrived(meta: &fs::Metadata) -> Option<std::time::SystemTime> {
    #[cfg(unix)]
    let other = {
        use std::os::unix::fs::MetadataExt;
        u64::try_from(meta.ctime())
            .ok()
            .map(|s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s))
    };
    #[cfg(not(unix))]
    let other = meta.created().ok();
    newest(meta.modified().ok(), other)
}

fn newest(
    a: Option<std::time::SystemTime>,
    b: Option<std::time::SystemTime>,
) -> Option<std::time::SystemTime> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// Old installers and archives in Downloads, only when the user turned it on.
fn downloads(env: &Env, out: &mut Vec<Target>) {
    let paths = if env.downloads() {
        vec![env.home_join("Downloads")]
    } else {
        Vec::new()
    };
    out.push(Target {
        class: Class::Review,
        ..base(
            "downloads-installers",
            Group::Downloads,
            "Old installers and archives",
            "Disk images, installer packages, and archives in Downloads that have not \
             changed for 30 days.",
            "Anything you still need from them has to be downloaded again. Check each one: \
             an archive may be the only copy of something.",
            children_where(old_installer),
            paths,
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_oses() -> Vec<Env> {
        vec![
            Env::new("/home/u", Os::Mac, &[]),
            Env::new("/home/u", Os::Linux, &[]),
            Env::new(
                "C:/Users/u",
                Os::Windows,
                &[("LOCALAPPDATA", "C:/Users/u/AppData/Local")],
            ),
        ]
    }

    /// The item specs of target `id`, from every existing folder of it.
    fn items(env: &Env, id: &str) -> Vec<ItemSpec> {
        let t = catalog(env)
            .into_iter()
            .find(|t| t.id == id)
            .expect("target exists");
        let Unit::Custom(f) = t.unit else {
            panic!("{id} is not a custom unit")
        };
        t.paths
            .iter()
            .filter(|p| p.is_dir())
            .flat_map(|p| f(p, env))
            .collect()
    }

    fn mkdir(p: &Path) {
        fs::create_dir_all(p).expect("mkdir");
    }

    fn touch(p: &Path) {
        mkdir(p.parent().expect("parent"));
        fs::write(p, b"x").expect("write");
    }

    fn paths_of(env: &Env, id: &str) -> Vec<PathBuf> {
        catalog(env)
            .into_iter()
            .find(|t| t.id == id)
            .map(|t| t.paths)
            .unwrap_or_default()
    }

    #[test]
    fn ids_are_unique_kebab_case() {
        for env in all_oses() {
            let mut seen = std::collections::HashSet::new();
            for t in catalog(&env) {
                assert!(seen.insert(t.id), "duplicate id {}", t.id);
                assert!(
                    t.id.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                    "id {} is not kebab case",
                    t.id
                );
                // `agent-` is the agent data merged in by the app (prune).
                assert!(
                    !t.id.starts_with("agent-"),
                    "{} uses a reserved prefix",
                    t.id
                );
            }
        }
    }

    #[test]
    fn every_target_is_complete() {
        for env in all_oses() {
            for t in catalog(&env) {
                assert!(
                    !t.name.is_empty() && !t.about.is_empty() && !t.after.is_empty(),
                    "{}",
                    t.id
                );
                // Only the folders the user chose may be none.
                // The wallpaper cache needs `TMPDIR`, and the Chromium apps are found
                // on disk, so a made-up machine has none.
                let chosen = matches!(t.group, Group::Projects | Group::Downloads)
                    || matches!(t.id, "wallpaper-cache" | "electron-app-caches");
                assert!(chosen || !t.paths.is_empty(), "{} has no folder", t.id);
                for p in &t.paths {
                    // Rooted, not `is_absolute`: the fake homes are Unix paths, which
                    // have no drive letter when the test runs on Windows.
                    assert!(
                        p.has_root() || env.os == Os::Windows,
                        "{}: {}",
                        t.id,
                        p.display()
                    );
                    assert_ne!(p, &env.home, "{} points at the home folder itself", t.id);
                }
                assert_eq!(
                    t.class == Class::Elsewhere,
                    t.handoff.is_some(),
                    "{}: a handoff exactly when the class is Elsewhere",
                    t.id
                );
            }
        }
    }

    #[test]
    fn groups_come_in_list_order() {
        for env in all_oses() {
            let groups: Vec<Group> = catalog(&env).iter().map(|t| t.group).collect();
            let mut sorted = groups.clone();
            sorted.sort();
            assert_eq!(groups, sorted);
        }
    }

    #[test]
    fn env_overrides_win() {
        let env = Env::new("/h", Os::Linux, &[("npm_config_cache", "/c/npm")]);
        let npm = catalog(&env)
            .into_iter()
            .find(|t| t.id == "npm-cache")
            .map(|t| t.paths);
        assert_eq!(npm, Some(vec![PathBuf::from("/c/npm/_cacache")]));
    }

    #[test]
    fn derived_data_items_are_named_after_their_project() {
        let root = std::env::temp_dir().join(format!("ym-dd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        let dd = home.join("Library/Developer/Xcode/DerivedData");
        let project = home.join("code/shop/ios/App");
        fs::create_dir_all(project.join("App.xcodeproj")).unwrap();
        let plist = |ws: &str| {
            format!(
                "<?xml version=\"1.0\"?>\n<plist version=\"1.0\">\n<dict>\n\
                 \t<key>LastAccessedDate</key>\n\t<date>2026-12-01T13:39:13Z</date>\n\
                 \t<key>WorkspacePath</key>\n\t<string>{ws}</string>\n</dict>\n</plist>\n"
            )
        };
        for (dir, ws) in [
            (
                "App-aaaaaaaaaaaaaaaaaaaaaaaaaa",
                project.join("App.xcodeproj"),
            ),
            (
                "App-bbbbbbbbbbbbbbbbbbbbbbbbbb",
                home.join("old/R&amp;D/App.xcworkspace"),
            ),
        ] {
            fs::create_dir_all(dd.join(dir)).unwrap();
            fs::write(
                dd.join(dir).join("info.plist"),
                plist(&ws.display().to_string()),
            )
            .unwrap();
        }
        fs::create_dir_all(dd.join("ModuleCache.noindex")).unwrap();
        fs::create_dir_all(dd.join("Tool-cccccccccccccccccccccccccc")).unwrap();

        let env = Env::new(&home, Os::Mac, &[]);
        let labels: Vec<String> = derived_data(&dd, &env)
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(
            labels,
            vec![
                "App · ~/code/shop/ios/App".to_owned(),
                "App · ~/old/R&D (project gone)".to_owned(),
                "ModuleCache.noindex".to_owned(),
                "Tool".to_owned(),
            ]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn derived_data_names_drop_the_hash() {
        assert_eq!(
            derived_data_label(Path::new("/d/MyApp-abcdefghijklmnopqrstuvwxyz")),
            "MyApp"
        );
        assert_eq!(
            derived_data_label(Path::new("/d/My-App-abcdefghijklmnopqrstuvwxyz")),
            "My-App"
        );
        assert_eq!(
            derived_data_label(Path::new("/d/ModuleCache.noindex")),
            "ModuleCache.noindex"
        );
    }

    #[test]
    fn safe_and_review_paths_stay_inside_home() {
        for env in all_oses() {
            for t in catalog(&env).iter().filter(|t| t.class != Class::Elsewhere) {
                // macOS keeps the wallpaper cache in its per-user cache folder, outside
                // home (`/private/var/folders/..`).
                if t.id == "wallpaper-cache" {
                    continue;
                }
                for p in &t.paths {
                    assert!(
                        p.starts_with(&env.home),
                        "{} ({:?}): {}",
                        t.id,
                        env.os,
                        p.display()
                    );
                    assert_ne!(p, &env.home, "{}", t.id);
                }
            }
        }
    }

    #[test]
    fn broad_parents_are_never_targets() {
        for env in all_oses() {
            let broad = [
                env.cache_dir(),
                env.app_support(),
                env.home_join(".cargo"),
                env.home_join(".gradle"),
                env.home_join(".android"),
                env.home_join(".rustup"),
                env.home_join(".nvm"),
            ];
            for t in catalog(&env) {
                for p in &t.paths {
                    assert!(
                        !broad.contains(p),
                        "{} lists the broad folder {}",
                        t.id,
                        p.display()
                    );
                }
            }
        }
    }

    #[test]
    fn env_overrides_for_tools() {
        let env = Env::new(
            "/h",
            Os::Linux,
            &[
                ("GOMODCACHE", "/m/mod"),
                ("CARGO_HOME", "/c/cargo"),
                ("GRADLE_USER_HOME", "/g"),
                ("PUB_CACHE", "~/pub"),
                ("OLLAMA_MODELS", "/o"),
                ("HF_HOME", "/hf"),
                ("ANDROID_HOME", "/sdk"),
                ("ANDROID_AVD_HOME", "/avd"),
                ("RUSTUP_HOME", "/ru"),
            ],
        );
        assert_eq!(
            paths_of(&env, "go-mod-cache"),
            vec![PathBuf::from("/m/mod")]
        );
        assert_eq!(
            paths_of(&env, "cargo-registry"),
            vec![PathBuf::from("/c/cargo/registry")]
        );
        assert_eq!(
            paths_of(&env, "cargo-git"),
            vec![PathBuf::from("/c/cargo/git")]
        );
        assert_eq!(
            paths_of(&env, "gradle-caches"),
            vec![PathBuf::from("/g/caches")]
        );
        assert_eq!(
            paths_of(&env, "gradle-wrapper"),
            vec![PathBuf::from("/g/wrapper/dists")]
        );
        assert_eq!(paths_of(&env, "pub-cache"), vec![PathBuf::from("/h/pub")]);
        assert_eq!(paths_of(&env, "ollama-models"), vec![PathBuf::from("/o")]);
        assert_eq!(
            paths_of(&env, "huggingface-hub"),
            vec![PathBuf::from("/hf/hub")]
        );
        assert_eq!(
            paths_of(&env, "android-system-images"),
            vec![PathBuf::from("/sdk/system-images")]
        );
        assert_eq!(paths_of(&env, "android-avds"), vec![PathBuf::from("/avd")]);
        assert_eq!(
            paths_of(&env, "rustup-toolchains"),
            vec![PathBuf::from("/ru/toolchains")]
        );
    }

    #[test]
    fn go_paths_follow_gomodcache_then_gopath() {
        let gopath = Env::new("/h", Os::Linux, &[("GOPATH", "/a:/b")]);
        assert_eq!(
            paths_of(&gopath, "go-mod-cache"),
            vec![PathBuf::from("/a/pkg/mod")]
        );
        let plain = Env::new("/h", Os::Linux, &[]);
        assert_eq!(
            paths_of(&plain, "go-mod-cache"),
            vec![PathBuf::from("/h/go/pkg/mod")]
        );
        let both = Env::new("/h", Os::Linux, &[("GOPATH", "/a"), ("GOMODCACHE", "/mc")]);
        assert_eq!(paths_of(&both, "go-mod-cache"), vec![PathBuf::from("/mc")]);
    }

    #[test]
    fn nuget_cache_follows_nuget_packages_then_home() {
        for os in [Os::Linux, Os::Mac, Os::Windows] {
            let plain = Env::new("/h", os, &[]);
            assert_eq!(
                paths_of(&plain, "nuget-cache"),
                vec![PathBuf::from("/h/.nuget/packages")]
            );
        }
        let moved = Env::new("/h", Os::Linux, &[("NUGET_PACKAGES", "/n")]);
        assert_eq!(paths_of(&moved, "nuget-cache"), vec![PathBuf::from("/n")]);
    }

    #[test]
    fn compiler_caches_follow_env_then_per_os_defaults() {
        let linux = Env::new("/h", Os::Linux, &[]);
        assert_eq!(
            paths_of(&linux, "sccache-cache"),
            vec![PathBuf::from("/h/.cache/sccache")]
        );
        assert_eq!(
            paths_of(&linux, "ccache-cache"),
            vec![
                PathBuf::from("/h/.ccache"),
                PathBuf::from("/h/.cache/ccache")
            ]
        );

        let mac = Env::new("/h", Os::Mac, &[]);
        assert_eq!(
            paths_of(&mac, "sccache-cache"),
            vec![PathBuf::from("/h/Library/Caches/Mozilla.sccache")]
        );
        assert_eq!(
            paths_of(&mac, "ccache-cache"),
            vec![
                PathBuf::from("/h/.ccache"),
                PathBuf::from("/h/Library/Caches/ccache")
            ]
        );

        let windows = Env::new("/h", Os::Windows, &[("LOCALAPPDATA", "/h/AppData/Local")]);
        assert_eq!(
            paths_of(&windows, "sccache-cache"),
            vec![PathBuf::from("/h/AppData/Local/Mozilla/sccache/cache")]
        );
        assert_eq!(
            paths_of(&windows, "ccache-cache"),
            vec![
                PathBuf::from("/h/.ccache"),
                PathBuf::from("/h/AppData/Local/ccache")
            ]
        );

        let overridden = Env::new(
            "/h",
            Os::Linux,
            &[("SCCACHE_DIR", "/s"), ("CCACHE_DIR", "/c")],
        );
        assert_eq!(
            paths_of(&overridden, "sccache-cache"),
            vec![PathBuf::from("/s")]
        );
        assert_eq!(
            paths_of(&overridden, "ccache-cache"),
            vec![PathBuf::from("/c")]
        );

        for env in all_oses() {
            for (id, owner) in [("sccache-cache", "sccache"), ("ccache-cache", "ccache")] {
                let target = catalog(&env)
                    .into_iter()
                    .find(|t| t.id == id)
                    .expect("target exists");
                assert_eq!(target.owners, &[owner], "{id}");
            }
        }
    }

    #[test]
    fn ccache_keeps_its_config_and_unknown_folders() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Linux, &[]);
        let old = tmp.path().join(".ccache");
        for sub in ["0", "f", "tmp", "other"] {
            mkdir(&old.join(sub));
        }
        touch(&old.join("ccache.conf"));
        let new = tmp.path().join(".cache/ccache");
        mkdir(&new.join("a"));
        touch(&new.join("ccache.conf"));
        let found = items(&env, "ccache-cache");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].label, "~/.ccache");
        assert_eq!(
            found[0].paths,
            vec![old.join("0"), old.join("f"), old.join("tmp")]
        );
        assert_eq!(found[1].label, "~/.cache/ccache");
        assert_eq!(found[1].paths, vec![new.join("a")]);
    }

    #[test]
    fn playwright_zero_means_no_folder() {
        let env = Env::new("/h", Os::Linux, &[("PLAYWRIGHT_BROWSERS_PATH", "0")]);
        assert_eq!(
            paths_of(&env, "playwright-browsers"),
            vec![PathBuf::from("/h/.cache/ms-playwright")]
        );
        let env = Env::new("/h", Os::Linux, &[("PLAYWRIGHT_BROWSERS_PATH", "/pw")]);
        assert_eq!(
            paths_of(&env, "playwright-browsers"),
            vec![PathBuf::from("/pw")]
        );
    }

    #[test]
    fn pnpm_store_follows_store_dir_then_pnpm_home() {
        let mac = Env::new("/h", Os::Mac, &[]);
        assert_eq!(
            paths_of(&mac, "pnpm-store"),
            vec![PathBuf::from("/h/Library/pnpm/store")]
        );
        let home = Env::new("/h", Os::Linux, &[("PNPM_HOME", "/p")]);
        assert_eq!(
            paths_of(&home, "pnpm-store"),
            vec![PathBuf::from("/p/store")]
        );
        let dir = Env::new(
            "/h",
            Os::Linux,
            &[("npm_config_store_dir", "/s"), ("PNPM_HOME", "/p")],
        );
        assert_eq!(paths_of(&dir, "pnpm-store"), vec![PathBuf::from("/s")]);
    }

    #[test]
    fn avd_and_ini_move_together() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Linux, &[]);
        let avd = tmp.path().join(".android/avd");
        mkdir(&avd.join("Pixel_7_API_34.avd"));
        touch(&avd.join("Pixel_7_API_34.ini"));
        mkdir(&avd.join("NoIni.avd"));
        touch(&avd.join("Stray.ini"));
        let found = items(&env, "android-avds");
        assert_eq!(found.len(), 2);
        let pixel = found
            .iter()
            .find(|i| i.label == "Pixel 7 API 34")
            .expect("pixel");
        assert_eq!(
            pixel.paths,
            vec![
                avd.join("Pixel_7_API_34.avd"),
                avd.join("Pixel_7_API_34.ini")
            ]
        );
        let lone = found.iter().find(|i| i.label == "NoIni").expect("lone");
        assert_eq!(lone.paths, vec![avd.join("NoIni.avd")]);
    }

    #[test]
    fn system_images_list_each_abi() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Linux, &[]);
        let root = tmp.path().join("Android/Sdk/system-images");
        mkdir(&root.join("android-34/google_apis/arm64-v8a"));
        mkdir(&root.join("android-34/google_apis_playstore/x86_64"));
        touch(&root.join("android-34/readme.txt"));
        let labels: Vec<String> = items(&env, "android-system-images")
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert_eq!(
            labels,
            vec![
                "android-34 / google_apis / arm64-v8a",
                "android-34 / google_apis_playstore / x86_64"
            ]
        );
    }

    #[test]
    fn rustup_default_is_kept() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Linux, &[]);
        let root = tmp.path().join(".rustup");
        let tc = root.join("toolchains");
        for name in [
            "stable-aarch64-apple-darwin",
            "nightly-aarch64-apple-darwin",
            "1.70.0-aarch64-apple-darwin",
        ] {
            mkdir(&tc.join(name));
        }
        fs::write(
            root.join("settings.toml"),
            "version = \"12\"\ndefault_toolchain = \"stable\"\nprofile = \"default\"\n",
        )
        .expect("write");
        let found = items(&env, "rustup-toolchains");
        assert_eq!(found.len(), 3);
        for item in &found {
            let kept = item.keep.as_deref();
            if item.label == "stable-aarch64-apple-darwin" {
                assert_eq!(kept, Some("The default toolchain"));
            } else {
                assert_eq!(kept, None, "{}", item.label);
            }
        }
    }

    #[test]
    fn default_toolchain_matching() {
        assert!(is_default_toolchain(
            "stable-x86_64-unknown-linux-gnu",
            "stable"
        ));
        assert!(is_default_toolchain(
            "stable-x86_64-unknown-linux-gnu",
            "stable-x86_64-unknown-linux-gnu"
        ));
        assert!(is_default_toolchain(
            "1.75.0-aarch64-apple-darwin",
            "1.75.0"
        ));
        assert!(!is_default_toolchain(
            "nightly-2024-01-01-aarch64-apple-darwin",
            "nightly"
        ));
        assert!(is_default_toolchain(
            "nightly-2024-01-01-aarch64-apple-darwin",
            "nightly-2024-01-01"
        ));
        assert!(!is_default_toolchain("stable-aarch64-apple-darwin", "beta"));
        assert_eq!(
            toml_string(
                "default_toolchain_x = \"a\"\ndefault_toolchain = 'b'\n",
                "default_toolchain"
            ),
            Some("b".into())
        );
    }

    #[test]
    fn nvm_and_pyenv_keep_their_defaults() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Linux, &[]);
        let nvm = tmp.path().join(".nvm");
        mkdir(&nvm.join("versions/node/v18.19.0"));
        mkdir(&nvm.join("versions/node/v20.11.0"));
        touch(&nvm.join("alias/default"));
        fs::write(nvm.join("alias/default"), "20.11.0\n").expect("write");
        let found = items(&env, "nvm-node-versions");
        let kept: Vec<&str> = found
            .iter()
            .filter(|i| i.keep.is_some())
            .map(|i| i.label.as_str())
            .collect();
        assert_eq!(kept, vec!["v20.11.0"]);
        // A non-exact alias keeps nothing.
        fs::write(nvm.join("alias/default"), "lts/*\n").expect("write");
        assert!(items(&env, "nvm-node-versions")
            .iter()
            .all(|i| i.keep.is_none()));

        let py = tmp.path().join(".pyenv");
        mkdir(&py.join("versions/3.11.4"));
        mkdir(&py.join("versions/3.12.1"));
        fs::write(py.join("version"), "3.12.1\n").expect("write");
        let found = items(&env, "pyenv-versions");
        let kept: Vec<&str> = found
            .iter()
            .filter(|i| i.keep.is_some())
            .map(|i| i.label.as_str())
            .collect();
        assert_eq!(kept, vec!["3.12.1"]);
    }

    #[test]
    fn lm_studio_models_are_publisher_slash_model() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Mac, &[]);
        let models = tmp.path().join(".lmstudio/models");
        mkdir(&models.join("lmstudio-community/Llama-3-8B-GGUF"));
        mkdir(&models.join("lmstudio-community/Qwen2-7B-GGUF"));
        mkdir(&models.join("TheBloke/Mistral-7B"));
        touch(&models.join("stray.txt"));
        touch(&models.join("TheBloke/notes.txt"));
        let labels: Vec<String> = items(&env, "lm-studio-models")
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert_eq!(
            labels,
            vec![
                "TheBloke/Mistral-7B",
                "lmstudio-community/Llama-3-8B-GGUF",
                "lmstudio-community/Qwen2-7B-GGUF"
            ]
        );
    }

    #[test]
    fn hugging_face_labels() {
        assert_eq!(
            hf_label("models--meta-llama--Llama-2-7b"),
            Some("meta-llama/Llama-2-7b".into())
        );
        assert_eq!(hf_label("models--gpt2"), Some("gpt2".into()));
        assert_eq!(
            hf_label("datasets--org--data"),
            Some("org/data (dataset)".into())
        );
        assert_eq!(hf_label("version.txt"), None);
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Linux, &[]);
        let hub = tmp.path().join(".cache/huggingface/hub");
        mkdir(&hub.join("models--org--name"));
        mkdir(&hub.join(".locks"));
        mkdir(&hub.join("other"));
        let labels: Vec<String> = items(&env, "huggingface-hub")
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert_eq!(labels, vec!["org/name"]);
    }

    #[test]
    fn simulator_labels_fall_back_to_the_uuid() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Mac, &[]);
        let devices = tmp.path().join("Library/Developer/CoreSimulator/Devices");
        let xml = devices.join("AAAA-1111");
        mkdir(&xml);
        fs::write(
            xml.join("device.plist"),
            "<?xml version=\"1.0\"?>\n<plist version=\"1.0\"><dict>\n\t<key>name</key>\n\t<string>iPhone 15</string>\n\t<key>runtime</key>\n\t<string>com.apple.CoreSimulator.SimRuntime.iOS-17-2</string>\n</dict></plist>\n",
        )
        .expect("write");
        let binary = devices.join("BBBB-2222");
        mkdir(&binary);
        fs::write(binary.join("device.plist"), b"bplist00\xff\xfe\x00name").expect("write");
        mkdir(&devices.join("CCCC-3333"));
        touch(&devices.join("device_set.plist"));
        let labels: Vec<String> = items(&env, "simulator-devices")
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert_eq!(
            labels,
            vec!["iPhone 15 (iOS 17.2)", "BBBB-2222", "CCCC-3333"]
        );
        assert_eq!(
            runtime_label("com.apple.CoreSimulator.SimRuntime.watchOS-10-0"),
            "watchOS 10.0"
        );
    }

    #[test]
    fn xcode_archives_are_listed_by_name() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Mac, &[]);
        let archives = tmp.path().join("Library/Developer/Xcode/Archives");
        mkdir(&archives.join("2024-12-03/MyApp 12-3-24, 10.15 AM.xcarchive"));
        mkdir(&archives.join("2024-12-03/notes"));
        mkdir(&archives.join("2024-11-01/Other.xcarchive"));
        let labels: Vec<String> = items(&env, "xcode-archives")
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert_eq!(labels, vec!["Other", "MyApp 12-3-24, 10.15 AM"]);
    }

    #[test]
    fn device_support_labels_name_the_platform() {
        assert_eq!(
            device_support_label(Path::new("/x/iOS DeviceSupport/17.2 (21C62) arm64e")),
            "iOS 17.2 (21C62) arm64e"
        );
    }

    #[test]
    fn editor_caches_never_include_user_data() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Mac, &[]);
        let code = tmp.path().join("Library/Application Support/Code");
        for sub in [
            "Cache",
            "CachedData",
            "Code Cache",
            "GPUCache",
            "logs",
            "Service Worker/CacheStorage",
            "Service Worker/Database",
            "User",
            "Local Storage",
            "IndexedDB",
            "globalStorage",
            "workspaceStorage",
            "Backups",
            "History",
        ] {
            mkdir(&code.join(sub));
        }
        let found = items(&env, "vscode-caches");
        let names: Vec<String> = found.iter().map(|i| file_name(&i.paths[0])).collect();
        assert_eq!(
            names,
            vec![
                "Cache",
                "CachedData",
                "Code Cache",
                "GPUCache",
                "logs",
                "CacheStorage"
            ]
        );
        for item in &found {
            for p in &item.paths {
                assert!(p.starts_with(&code));
                for banned in [
                    "User",
                    "Local Storage",
                    "IndexedDB",
                    "globalStorage",
                    "workspaceStorage",
                    "Backups",
                    "History",
                    "Database",
                ] {
                    assert!(
                        !p.components().any(|c| c.as_os_str() == banned),
                        "{}",
                        p.display()
                    );
                }
            }
        }
        let found = items(&env, "cursor-caches");
        assert!(found.is_empty(), "{found:?}");
    }

    #[cfg(unix)]
    #[test]
    fn custom_units_do_not_follow_symlinks() {
        let tmp = tempfile::tempdir().expect("tmp");
        let outside = tempfile::tempdir().expect("outside");
        let env = Env::new(tmp.path(), Os::Linux, &[]);
        let models = tmp.path().join(".lmstudio/models");
        mkdir(&models.join("pub"));
        std::os::unix::fs::symlink(outside.path(), models.join("pub/linked")).expect("symlink");
        std::os::unix::fs::symlink(outside.path(), models.join("evil")).expect("symlink");
        let found = items(&env, "lm-studio-models");
        assert!(found.is_empty(), "{found:?}");

        let code = tmp.path().join(".config/Code");
        mkdir(&code);
        std::os::unix::fs::symlink(outside.path(), code.join("Cache")).expect("symlink");
        let found = items(&env, "vscode-caches");
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn unreadable_or_missing_folders_give_no_items() {
        let env = Env::new("/nonexistent-home", Os::Linux, &[]);
        let found = child_dirs(Path::new("/nonexistent-home/x"));
        assert!(found.is_empty(), "{found:?}");
        let found = avds(Path::new("/nonexistent-home/x"), &env);
        assert!(found.is_empty(), "{found:?}");
        let found = rustup_toolchains(Path::new("/nonexistent-home/x"), &env);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn no_target_folder_lies_inside_another_targets_folder() {
        // An item counted by two targets would be measured twice and could be moved by
        // a plan that only meant one of them.
        for os in [Os::Mac, Os::Linux, Os::Windows] {
            let env = Env::new(
                "/h",
                os,
                &[
                    ("LOCALAPPDATA", "/h/AppData/Local"),
                    ("APPDATA", "/h/AppData/Roaming"),
                ],
            );
            let all: Vec<(&str, PathBuf)> = catalog(&env)
                .iter()
                .flat_map(|t| t.paths.iter().map(move |p| (t.id, p.clone())))
                .collect();
            for (a, pa) in &all {
                for (b, pb) in &all {
                    // The chat database is a file in Cursor's data folder; the cache
                    // target lists only cache folders there, never `globalStorage`.
                    if (*a, *b) == ("cursor-state-db", "cursor-caches") {
                        continue;
                    }
                    if a != b {
                        assert!(
                            !pa.starts_with(pb),
                            "{os:?}: {a} ({}) lies inside {b} ({})",
                            pa.display(),
                            pb.display()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn runtime_items_are_named_from_their_plist() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("com_apple_MobileAsset_iOSSimulatorRuntime");
        let asset = root.join("abc.asset");
        fs::create_dir_all(&asset).unwrap();
        fs::write(
            asset.join("Info.plist"),
            "<?xml version=\"1.0\"?><plist><dict><key>Build</key>\n<string>22E238</string>\
             <key>SimulatorVersion</key><string>18.4</string></dict></plist>",
        )
        .unwrap();
        fs::create_dir_all(root.join("plain")).unwrap();
        fs::write(root.join("x.xml"), "").unwrap();
        let items = runtime_items_in(&root, None);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "iOS 18.4 (22E238)");
        assert_eq!(items[0].note, None, "an unread registry says nothing");

        // The registry names the image by a path inside its asset folder.
        let listed = b"bplist00\x01file:///System/Library/AssetsV2/x/abc.asset/AssetData/a.dmg";
        assert_eq!(runtime_items_in(&root, Some(listed))[0].note, None);
        let other = b"bplist00\x01file:///System/Library/AssetsV2/x/def.asset/AssetData/a.dmg";
        let stranded = runtime_items_in(&root, Some(other));
        assert!(stranded[0]
            .note
            .as_deref()
            .is_some_and(|n| n.contains("no longer lists")));
        assert_eq!(registered(Some(b"abc"), ""), None);
        // An empty registry, or one naming no asset folder, is not taken at its word.
        assert_eq!(runtime_items_in(&root, Some(b""))[0].note, None);
        assert_eq!(
            runtime_items_in(&root, Some(b"bplist00images"))[0].note,
            None
        );
        assert_eq!(
            registered(Some(b"junk x.asset/AssetData"), "abc.asset"),
            None,
            "not a plist"
        );

        let images = tmp.path().join("Images");
        fs::create_dir_all(images.join("Inbox")).unwrap();
        fs::write(images.join("4DEC.dmg"), "").unwrap();
        fs::write(images.join("images.plist"), "").unwrap();
        let items = runtime_items_in(&images, Some(b""));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "Runtime disk image 4DEC");
        assert_eq!(items[0].note, None, "only asset folders are checked");
    }

    #[test]
    fn handoffs_exist_for_the_elsewhere_targets() {
        let env = Env::new("/h", Os::Mac, &[]);
        let ids: Vec<&str> = catalog(&env)
            .iter()
            .filter(|t| t.class == Class::Elsewhere)
            .map(|t| t.id)
            .collect();
        for id in [
            "simulator-devices",
            "simulator-runtimes",
            "android-system-images",
            "pnpm-store",
            "ollama-models",
            "docker-desktop-disk",
            "colima-vm",
            "podman-machine",
        ] {
            assert!(ids.contains(&id), "{id}");
        }
    }

    #[test]
    fn project_output_comes_only_from_chosen_roots() {
        let home = std::env::temp_dir().join(format!("ym-cat-proj-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        touch(&home.join("code/app/package.json"));
        touch(&home.join("code/app/node_modules/x/index.js"));
        touch(&home.join("elsewhere/Cargo.toml"));
        touch(&home.join("elsewhere/target/x"));
        let none = Env::new(&home, Os::Mac, &[]);
        let found = paths_of(&none, "project-output-recent");
        assert!(found.is_empty(), "{found:?}");
        let env = Env::new(&home, Os::Mac, &[]).with_projects([
            home.clone(),
            home.join("code"),
            home.join("code/app"),
        ]);
        assert_eq!(paths_of(&env, "project-output-recent"), [home.join("code")]);
        // Just written, so recent, never idle.
        let recent: Vec<String> = items(&env, "project-output-recent")
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert_eq!(recent, ["code/app/node_modules"]);
        let found = items(&env, "project-output-idle");
        assert!(found.is_empty(), "{found:?}");
        fs::remove_dir_all(&home).expect("cleanup");
    }

    #[test]
    fn downloads_are_opt_in_and_only_old_installers() {
        let home = std::env::temp_dir().join(format!("ym-cat-dl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let dl = home.join("Downloads");
        touch(&dl.join("Fresh.dmg"));
        touch(&dl.join("notes.txt"));
        let old = dl.join("Old.PKG");
        touch(&old);
        let month_ago = std::time::SystemTime::now()
            - std::time::Duration::from_secs((DOWNLOAD_DAYS + 1) * 24 * 60 * 60);
        fs::File::options()
            .write(true)
            .open(&old)
            .expect("open")
            .set_modified(month_ago)
            .expect("set mtime");
        let found = paths_of(&Env::new(&home, Os::Mac, &[]), "downloads-installers");
        assert!(found.is_empty(), "{found:?}");
        let env = Env::new(&home, Os::Mac, &[]).with_downloads(true);
        assert_eq!(
            paths_of(&env, "downloads-installers"),
            std::slice::from_ref(&dl)
        );
        // Its modification time is a month back, but it arrived just now (as when a
        // browser keeps the server's date): not offered.
        assert!(!old_installer(&old));
        assert!(!old_installer(&dl.join("Fresh.dmg")));
        assert!(!old_installer(&dl.join("notes.txt")));
        fs::remove_dir_all(&home).expect("cleanup");
    }

    #[test]
    fn a_download_is_as_old_as_its_newest_time() {
        let now = std::time::SystemTime::now();
        let old = now - std::time::Duration::from_secs(90 * 24 * 60 * 60);
        assert_eq!(newest(Some(old), Some(now)), Some(now));
        assert_eq!(newest(Some(now), Some(old)), Some(now));
        assert_eq!(newest(Some(old), None), Some(old));
        assert_eq!(newest(None, Some(old)), Some(old));
        assert_eq!(newest(None, None), None);
    }

    /// What an IDE keeps that nothing re-creates.
    const IDE_KEEPS: &[&str] = &[
        "LocalHistory",
        "plugins",
        "projects",
        "options",
        "workspace",
    ];

    fn ide_tree(root: &Path, version: &str) {
        for sub in ["caches", "index", "log", "tmp"].iter().chain(IDE_KEEPS) {
            mkdir(&root.join(version).join(sub));
        }
    }

    #[test]
    fn ide_caches_never_include_local_history_or_plugins() {
        let home = std::env::temp_dir().join(format!("ym-cat-ide-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let env = Env::new(&home, Os::Mac, &[]);
        let google = env.cache_dir().join("Google");
        ide_tree(&google, "AndroidStudio2024.2");
        ide_tree(&google, "AndroidStudioPreview2025.1.2");
        mkdir(&google.join("Chrome/Default"));
        mkdir(&google.join("AndroidStudio/caches")); // no version: not an IDE folder
        let jetbrains = env.cache_dir().join("JetBrains");
        ide_tree(&jetbrains, "IntelliJIdea2024.1");
        ide_tree(&jetbrains, "PyCharmCE2023.3");
        mkdir(&jetbrains.join("Toolbox/caches"));
        mkdir(&jetbrains.join("Unknown2024.1/caches"));

        for (id, want) in [
            (
                "android-studio-caches",
                vec!["AndroidStudio2024.2", "AndroidStudioPreview2025.1.2"],
            ),
            (
                "jetbrains-caches",
                vec!["IntelliJIdea2024.1", "PyCharmCE2023.3"],
            ),
        ] {
            let mut got = items(&env, id);
            got.sort_by(|a, b| a.label.cmp(&b.label));
            let labels: Vec<&str> = got.iter().map(|i| i.label.as_str()).collect();
            assert_eq!(labels, want, "{id}");
            for item in &got {
                let mut subs: Vec<&str> = item
                    .paths
                    .iter()
                    .map(|p| p.file_name().and_then(|n| n.to_str()).expect("name"))
                    .collect();
                subs.sort_unstable();
                assert_eq!(
                    subs,
                    ["caches", "index", "log", "tmp"],
                    "{id} {}",
                    item.label
                );
                for p in &item.paths {
                    assert_eq!(
                        p.parent().map(file_name).as_deref(),
                        Some(item.label.as_str())
                    );
                }
            }
        }
        fs::remove_dir_all(&home).expect("cleanup");
    }

    #[test]
    fn no_safe_target_reaches_what_an_ide_keeps() {
        for env in all_oses() {
            for t in catalog(&env).into_iter().filter(|t| t.class == Class::Safe) {
                for p in &t.paths {
                    for keep in IDE_KEEPS.iter().chain(&["Toolbox"]) {
                        assert!(
                            !p.components().any(|c| c.as_os_str() == *keep),
                            "{} reaches {keep}: {}",
                            t.id,
                            p.display()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn yarn_berry_cache_is_reviewed() {
        for env in all_oses() {
            let t = catalog(&env)
                .into_iter()
                .find(|t| t.id == "yarn-berry-cache")
                .expect("target");
            assert_eq!(t.class, Class::Review);
        }
    }

    fn names(specs: &[ItemSpec]) -> Vec<(String, Option<Class>, Option<String>)> {
        let mut v: Vec<_> = specs
            .iter()
            .map(|i| (i.label.clone(), i.class, i.note.clone()))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn newest_device_support_is_reviewed() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Mac, &[]);
        let xcode = tmp.path().join("Library/Developer/Xcode");
        for d in [
            "17.2 (21C62) arm64e",
            "18.0 (22A3354)",
            "18.2 (22C152)",
            "9.3 (13E233)",
        ] {
            mkdir(&xcode.join("iOS DeviceSupport").join(d));
        }
        mkdir(&xcode.join("watchOS DeviceSupport/10.1 (21S77)"));
        mkdir(&xcode.join("tvOS DeviceSupport/Unknown build"));
        touch(&xcode.join("iOS DeviceSupport/.DS_Store"));
        let got = names(&items(&env, "xcode-device-support"));
        let want = |label: &str, class: Option<Class>, note: Option<&str>| {
            (label.to_owned(), class, note.map(str::to_owned))
        };
        assert_eq!(
            got,
            vec![
                want("iOS 17.2 (21C62) arm64e", None, Some("Older than iOS 18.2")),
                want("iOS 18.0 (22A3354)", None, Some("Older than iOS 18.2")),
                want(
                    "iOS 18.2 (22C152)",
                    Some(Class::Review),
                    Some("Newest iOS here")
                ),
                want("iOS 9.3 (13E233)", None, Some("Older than iOS 18.2")),
                want("tvOS Unknown build", None, None),
                want(
                    "watchOS 10.1 (21S77)",
                    Some(Class::Review),
                    Some("Newest watchOS here")
                ),
            ]
        );
        let target = catalog(&env)
            .into_iter()
            .find(|t| t.id == "xcode-device-support")
            .expect("target");
        assert_eq!(target.class, Class::Safe);
        // A review item is stricter than its safe target; the others stay safe.
        for spec in items(&env, "xcode-device-support") {
            let want = if spec
                .note
                .as_deref()
                .is_some_and(|n| n.starts_with("Newest"))
            {
                Class::Review
            } else {
                Class::Safe
            };
            assert_eq!(spec.class_in(&target), want, "{}", spec.label);
        }
    }

    #[test]
    fn version_parsing_orders_numbers_not_text() {
        assert_eq!(version_of("17.2 (21C62) arm64e"), Some(vec![17, 2]));
        assert_eq!(version_of("18.0 (22A3354)"), Some(vec![18]));
        assert_eq!(version_of("18 (x)"), Some(vec![18]));
        assert!(version_of("9.3") < version_of("17.2"));
        assert_eq!(version_of("Unknown"), None);
        assert_eq!(version_of(""), None);
        assert_eq!(version_text("17.2 (21C62) arm64e"), Some("17.2"));
        // Xcode 26 puts the device model first.
        assert_eq!(version_of("iPhone18,3 26.1 (23B85)"), Some(vec![26, 1]));
        assert_eq!(version_text("iPhone18,3 26.1 (23B85)"), Some("26.1"));
        assert_eq!(version_of("Unknown build"), None);
    }

    #[test]
    fn newest_ide_version_is_reviewed_per_product() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Mac, &[]);
        let jb = env.cache_dir().join("JetBrains");
        for v in [
            "WebStorm2024.3",
            "WebStorm2025.2",
            "WebStorm2025.10",
            "PyCharm2025.1",
        ] {
            ide_tree(&jb, v);
        }
        let google = env.cache_dir().join("Google");
        ide_tree(&google, "AndroidStudio2024.1");
        ide_tree(&google, "AndroidStudio2024.2");
        let got = names(&items(&env, "jetbrains-caches"));
        let review = Some(Class::Review);
        assert_eq!(
            got,
            vec![
                (
                    "PyCharm2025.1".to_owned(),
                    review,
                    Some("Newest PyCharm; re-indexes on next open".to_owned())
                ),
                (
                    "WebStorm2024.3".to_owned(),
                    None,
                    Some("Older than WebStorm2025.10".to_owned())
                ),
                (
                    "WebStorm2025.10".to_owned(),
                    review,
                    Some("Newest WebStorm; re-indexes on next open".to_owned())
                ),
                (
                    "WebStorm2025.2".to_owned(),
                    None,
                    Some("Older than WebStorm2025.10".to_owned())
                ),
            ]
        );
        let got = names(&items(&env, "android-studio-caches"));
        assert_eq!(
            got,
            vec![
                (
                    "AndroidStudio2024.1".to_owned(),
                    None,
                    Some("Older than AndroidStudio2024.2".to_owned())
                ),
                (
                    "AndroidStudio2024.2".to_owned(),
                    review,
                    Some("Newest AndroidStudio; re-indexes on next open".to_owned())
                ),
            ]
        );
    }

    #[test]
    fn wallpaper_cache_comes_from_tmpdir() {
        let tmp = tempfile::tempdir().expect("tmp");
        let base = tmp.path().join("var/folders/xx/yyyy");
        let cache = base.join("C/com.apple.wallpaper.caches");
        touch(&cache.join("thumb"));
        let tmpdir = format!("{}/T/", base.display());
        let env = Env::new(tmp.path(), Os::Mac, &[("TMPDIR", tmpdir.as_str())]);
        let want = fs::canonicalize(base.join("C"))
            .expect("exists")
            .join("com.apple.wallpaper.caches");
        assert_eq!(paths_of(&env, "wallpaper-cache"), [want]);
        let t = catalog(&env)
            .into_iter()
            .find(|t| t.id == "wallpaper-cache")
            .expect("target");
        assert_eq!(t.class, Class::Safe);
        assert!(t.owners.is_empty());
        assert_eq!(t.group, Group::AppCaches);

        // A TMPDIR of another shape, or none, gives no folder; other systems have no target.
        for vars in [
            &[("TMPDIR", "/tmp/")][..],
            &[("TMPDIR", "/var/folders/xx/T/")],
            &[],
        ] {
            let env = Env::new(tmp.path(), Os::Mac, vars);
            assert!(paths_of(&env, "wallpaper-cache").is_empty(), "{vars:?}");
        }
        for os in [Os::Linux, Os::Windows] {
            let env = Env::new(tmp.path(), os, &[("TMPDIR", tmpdir.as_str())]);
            assert!(catalog(&env).iter().all(|t| t.id != "wallpaper-cache"));
        }
        // Not yet created: the path is still derived (the scan skips it).
        let env = Env::new(
            "/nonexistent-home",
            Os::Mac,
            &[("TMPDIR", "/var/folders/xx/yyyy/T/")],
        );
        assert_eq!(
            paths_of(&env, "wallpaper-cache"),
            [PathBuf::from(
                "/var/folders/xx/yyyy/C/com.apple.wallpaper.caches"
            )]
        );
    }

    #[test]
    fn aerials_and_crash_reports_list_files() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Mac, &[]);
        let videos = tmp
            .path()
            .join("Library/Application Support/com.apple.wallpaper/aerials/videos");
        touch(&videos.join("A.mov"));
        touch(&videos.join("B.mov"));
        touch(&videos.join(".hidden"));
        let reports = tmp.path().join("Library/Logs/DiagnosticReports");
        touch(&reports.join("App-2026.ips"));
        touch(&reports.join("Retired/Old.ips"));
        for id in ["wallpaper-aerials", "crash-reports"] {
            let t = catalog(&env).into_iter().find(|t| t.id == id).expect(id);
            assert_eq!(t.class, Class::Review, "{id}");
            assert_eq!(t.group, Group::AppCaches);
            let Unit::Children { only, .. } = t.unit else {
                panic!("{id}: children")
            };
            let mut got: Vec<String> = fs::read_dir(&t.paths[0])
                .expect("read")
                .flatten()
                .map(|e| e.path())
                .filter(|p| only(p))
                .map(|p| file_name(&p))
                .collect();
            got.sort();
            let want: &[&str] = if id == "crash-reports" {
                &["App-2026.ips"]
            } else {
                &["A.mov", "B.mov"]
            };
            assert_eq!(got, want, "{id}");
        }
        let linux = Env::new(tmp.path(), Os::Linux, &[]);
        assert!(catalog(&linux)
            .iter()
            .all(|t| !matches!(t.id, "wallpaper-aerials" | "crash-reports")));
    }

    #[test]
    fn chromium_apps_give_only_their_caches() {
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Linux, &[]);
        let cfg = tmp.path().join(".config");
        // A Chromium app with caches and data that must stay.
        let slack = cfg.join("Slack");
        touch(&slack.join("Local State"));
        for d in [
            "Cache",
            "Code Cache",
            "GPUCache",
            "DawnGraphiteCache",
            "DawnWebGPUCache",
            "Crashpad/completed",
            "Crashpad/pending",
            "Crashpad/attachments",
            "Service Worker/CacheStorage",
            "IndexedDB",
            "Local Storage",
        ] {
            touch(&slack.join(d).join("x"));
        }
        touch(&slack.join("Cookies"));
        // No `Local State`: not a Chromium app.
        touch(&cfg.join("notchromium/Cache/x"));
        // `Local State` but no caches yet.
        touch(&cfg.join("Fresh/Local State"));
        // An editor with its own target.
        touch(&cfg.join("Code/Local State"));
        touch(&cfg.join("Code/Cache/x"));
        touch(&cfg.join("Cursor/Local State"));
        // `Local State` as a folder is not the proof.
        mkdir(&cfg.join("Odd/Local State"));
        mkdir(&cfg.join("Odd/Cache"));

        let t = catalog(&env)
            .into_iter()
            .find(|t| t.id == "electron-app-caches")
            .expect("target");
        assert_eq!(t.class, Class::Safe);
        assert_eq!(t.group, Group::AppCaches);
        let mut roots: Vec<String> = t.paths.iter().map(|p| file_name(p)).collect();
        roots.sort();
        assert_eq!(roots, ["Fresh", "Slack"]);

        let got = items(&env, "electron-app-caches");
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].label, "Slack");
        let mut subs: Vec<String> = got[0]
            .paths
            .iter()
            .map(|p| {
                p.strip_prefix(&slack)
                    .expect("inside")
                    .display()
                    .to_string()
                    .replace('\\', "/")
            })
            .collect();
        subs.sort();
        assert_eq!(
            subs,
            [
                "Cache",
                "Code Cache",
                "Crashpad/completed",
                "Crashpad/pending",
                "DawnGraphiteCache",
                "DawnWebGPUCache",
                "GPUCache",
            ]
        );
        // No editor folder is counted twice.
        let editors: Vec<PathBuf> = catalog(&env)
            .iter()
            .filter(|t| t.group == Group::Editors)
            .flat_map(|t| t.paths.clone())
            .collect();
        for root in &t.paths {
            assert!(!editors.contains(root), "{}", root.display());
        }
    }

    #[cfg(unix)]
    #[test]
    fn chromium_caches_are_never_followed_through_links() {
        let tmp = tempfile::tempdir().expect("tmp");
        let outside = tempfile::tempdir().expect("outside");
        let env = Env::new(tmp.path(), Os::Linux, &[]);
        let app = tmp.path().join(".config/App");
        touch(&app.join("Local State"));
        std::os::unix::fs::symlink(outside.path(), app.join("Cache")).expect("symlink");
        mkdir(&app.join("Crashpad"));
        std::os::unix::fs::symlink(outside.path(), app.join("Crashpad/completed"))
            .expect("symlink");
        assert!(items(&env, "electron-app-caches").is_empty());
        // A linked app folder is no root.
        std::os::unix::fs::symlink(outside.path(), tmp.path().join(".config/Linked"))
            .expect("symlink");
        touch(&outside.path().join("Local State"));
        assert!(paths_of(&env, "electron-app-caches")
            .iter()
            .all(|p| file_name(p) != "Linked"));
    }

    #[test]
    fn chromium_app_folders_per_os() {
        let tmp = tempfile::tempdir().expect("tmp");
        let mac = Env::new(tmp.path(), Os::Mac, &[]);
        touch(
            &tmp.path()
                .join("Library/Application Support/Notion/Local State"),
        );
        assert_eq!(
            paths_of(&mac, "electron-app-caches"),
            [tmp.path().join("Library/Application Support/Notion")]
        );
        let xdg = Env::new(tmp.path(), Os::Linux, &[("XDG_CONFIG_HOME", "~/cfg")]);
        touch(&tmp.path().join("cfg/Discord/Local State"));
        assert_eq!(
            paths_of(&xdg, "electron-app-caches"),
            [tmp.path().join("cfg/Discord")]
        );
        let win = Env::new(tmp.path(), Os::Windows, &[("APPDATA", "~/Roaming")]);
        touch(&tmp.path().join("Roaming/Figma/Local State"));
        assert_eq!(
            paths_of(&win, "electron-app-caches"),
            [tmp.path().join("Roaming/Figma")]
        );
    }

    #[test]
    fn cursor_chat_database_is_handed_off() {
        for os in [Os::Mac, Os::Linux, Os::Windows] {
            let tmp = tempfile::tempdir().expect("tmp");
            let env = Env::new(tmp.path(), os, &[]);
            let t = catalog(&env)
                .into_iter()
                .find(|t| t.id == "cursor-state-db")
                .expect("target");
            assert_eq!(t.class, Class::Elsewhere);
            assert_eq!(t.group, Group::Editors);
            let h = t.handoff.expect("handoff");
            assert_eq!(h.app, Some("Cursor"));
            assert_eq!(h.command, None);
            assert!(h.how.contains("never touches"));
            let gs = env.app_support().join("Cursor/User/globalStorage");
            assert_eq!(t.paths, std::slice::from_ref(&gs));
            touch(&gs.join("state.vscdb"));
            touch(&gs.join("state.vscdb-wal"));
            touch(&gs.join("state.vscdb-shm"));
            touch(&gs.join("state.vscdb.backup"));
            touch(&gs.join("storage.json"));
            let got = items(&env, "cursor-state-db");
            assert_eq!(got.len(), 1, "{os:?}");
            let mut files: Vec<String> = got[0].paths.iter().map(|p| file_name(p)).collect();
            files.sort();
            assert_eq!(files, ["state.vscdb", "state.vscdb-shm", "state.vscdb-wal"]);
        }
        // No database: no item.
        let tmp = tempfile::tempdir().expect("tmp");
        let env = Env::new(tmp.path(), Os::Linux, &[]);
        mkdir(&env.app_support().join("Cursor/User/globalStorage"));
        assert!(items(&env, "cursor-state-db").is_empty());
    }
}
