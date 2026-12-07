//! Coarse categorisation of listeners for default filtering and kill protection.
//!
//! Lists adapted from portman `Core/Models.swift` (MIT), PortNanny
//! `KnownEditors.swift` and `PortManager+Visibility.swift` (MIT), chrisstampar/ports
//! `Constants.swift` (MIT), and WhatThePort `ServerMonitor.swift` (MIT).

use std::path::Path;

use serde::{Deserialize, Serialize};

/// What kind of thing is holding the port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    /// A development server or tool with a recognisable project or runtime.
    Dev,
    /// A database or cache server.
    Database,
    /// Docker / container runtime port forwarding.
    Docker,
    /// An editor or IDE helper process.
    Editor,
    /// Operating-system or vendor daemon.
    System,
    /// Anything else.
    Other,
}

/// Category plus the flags clients use to decide what to show and what to protect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Classification {
    /// Coarse category.
    pub category: Category,
    /// Hidden from the default "dev ports" view; still visible with `--all`.
    pub hidden_by_default: bool,
    /// Node inspector or ephemeral helper port that belongs to another row.
    pub helper_port: bool,
    /// Killing this needs an explicit override.
    pub protected_by_default: bool,
}

/// Inputs to [`classify`], decoupled from `PortEntry` for testability.
#[derive(Debug, Clone, Copy)]
pub struct ClassifyInput<'a> {
    /// Kernel process name.
    pub process_name: &'a str,
    /// Executable path, when known.
    pub exe: Option<&'a Path>,
    /// Port number.
    pub port: u16,
    /// Owned by the user running this tool.
    pub same_user: bool,
    /// A project was inferred for the working directory.
    pub has_project: bool,
    /// The entry was flagged as orphaned (orphans are never hidden).
    pub is_orphan: bool,
}

const DOCKER_NAMES: &[&str] = &[
    "com.docker.backend",
    "docker-proxy",
    "vpnkit",
    "orbstack",
    "dockerd",
];

const DATABASE_NAMES: &[&str] = &[
    "postgres",
    "mysqld",
    "mariadbd",
    "mariadb",
    "mongod",
    "redis-server",
    "valkey-server",
    "memcached",
    "elasticsearch",
    "clickhouse",
    "influxd",
    "cockroach",
    "surreal",
    "rabbitmq",
];

/// Substrings (lower-cased) from PortNanny's `KnownEditors` list.
const EDITOR_PARTS: &[&str] = &[
    "code helper",
    "cursor",
    "trae",
    "windsurf",
    "zed",
    "fleet",
    "xcode",
    "antigravi",
    "intellij",
    "idea",
    "pycharm",
    "webstorm",
    "phpstorm",
    "goland",
    "rider",
    "rubymine",
    "datagrip",
    "appcode",
    "clion",
    "android studio",
    "sublime text",
    "nova",
    "bbedit",
    "textmate",
];

const SYSTEM_NAMES: &[&str] = &[
    "controlcenter",
    "rapportd",
    "sharingd",
    "remoted",
    "airplayxpchelper",
    "identityservicesd",
    "apsd",
    "nsurlsessiond",
    "trustd",
    "syncdefaultsd",
    "cloudd",
    "wifiagent",
    "raycast",
    "ollama",
    "mdnsresponder",
    "launchd",
    // Windows
    "svchost",
    "system",
    "wininit",
    "lsass",
    "spoolsv",
    "services",
    // Linux
    "systemd-resolved",
    "cupsd",
    "avahi-daemon",
    "sshd",
    "containerd",
    "snapd",
];

const SYSTEM_PATH_PREFIXES: &[&str] = &[
    "/system/",
    "/usr/libexec/",
    "/usr/sbin/",
    "/sbin/",
    "/library/apple/",
    "c:\\windows\\",
];

/// Runtimes that make a row "dev" even without a detectable project.
const DEV_RUNTIMES: &[&str] = &[
    "node",
    "npm",
    "npx",
    "deno",
    "bun",
    "python",
    "python3",
    "uvicorn",
    "gunicorn",
    "flask",
    "django",
    "ruby",
    "rails",
    "puma",
    "unicorn",
    "php",
    "php-fpm",
    "java",
    "gradle",
    "mvn",
    "go",
    "air",
    "cargo",
    "rustc",
    "dotnet",
    "beam.smp",
    "elixir",
    "mix",
    "nginx",
    "httpd",
    "apache",
    "caddy",
    "next-server",
    "vite",
    "webpack",
];

fn strip_exe(mut name: String) -> String {
    if Path::new(&name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        name.truncate(name.len() - 4);
    }
    name
}

fn exe_basename(input: &ClassifyInput<'_>) -> String {
    let raw = input
        .exe
        .and_then(Path::file_name)
        .map_or_else(
            || input.process_name.to_owned(),
            |n| n.to_string_lossy().into_owned(),
        )
        .to_ascii_lowercase();
    strip_exe(raw)
}

/// `true` when the executable is a known development runtime or server (node, python,
/// cargo, …). Used for the weak "launcher gone" orphan hint, which must not fire for
/// arbitrary daemons that merely run inside a project directory (adb, for example).
#[must_use]
pub fn is_dev_runtime(process_name: &str, exe: Option<&Path>) -> bool {
    let input = ClassifyInput {
        process_name,
        exe,
        port: 0,
        same_user: true,
        has_project: false,
        is_orphan: false,
    };
    let exe = exe_basename(&input);
    let name = strip_exe(process_name.to_ascii_lowercase());
    DEV_RUNTIMES.iter().any(|r| exe == *r || name == *r) || exe.starts_with("python")
}

fn is_helper_port(port: u16) -> bool {
    (9229..=9329).contains(&port) || port >= 49152
}

/// Classify a listener.
#[must_use]
pub fn classify(input: &ClassifyInput<'_>) -> Classification {
    let name = strip_exe(input.process_name.to_ascii_lowercase());
    let exe = exe_basename(input);
    let exe_path = input
        .exe
        .map(|p| p.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let helper_port = is_helper_port(input.port);

    let make = |category: Category, hidden: bool, protected: bool| Classification {
        category,
        hidden_by_default: hidden && !input.is_orphan,
        helper_port,
        protected_by_default: protected,
    };

    if DOCKER_NAMES.iter().any(|d| name == *d || exe == *d) {
        return make(Category::Docker, false, true);
    }
    if DATABASE_NAMES
        .iter()
        .any(|d| exe == *d || name.starts_with(d))
    {
        return make(Category::Database, false, true);
    }
    if EDITOR_PARTS
        .iter()
        .any(|e| name.contains(e) || exe.contains(e))
    {
        return make(Category::Editor, true, true);
    }
    if input.has_project || is_dev_runtime(input.process_name, input.exe) {
        return make(Category::Dev, false, false);
    }
    let system_by_name = SYSTEM_NAMES.iter().any(|s| name == *s || exe == *s);
    let system_by_path = SYSTEM_PATH_PREFIXES.iter().any(|p| exe_path.starts_with(p));
    if input.port < 1024 || system_by_name || system_by_path || !input.same_user {
        return make(Category::System, true, true);
    }
    make(Category::Other, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input<'a>(name: &'a str, exe: Option<&'a Path>, port: u16) -> ClassifyInput<'a> {
        ClassifyInput {
            process_name: name,
            exe,
            port,
            same_user: true,
            has_project: false,
            is_orphan: false,
        }
    }

    #[test]
    fn control_center_is_hidden_system() {
        let c = classify(&input("ControlCenter", None, 5000));
        assert_eq!(c.category, Category::System);
        assert!(c.hidden_by_default);
    }

    #[test]
    fn flask_on_5000_is_dev_not_system() {
        let c = classify(&input(
            "python3",
            Some(Path::new("/opt/venv/bin/python3")),
            5000,
        ));
        assert_eq!(c.category, Category::Dev);
        assert!(!c.hidden_by_default);
    }

    #[test]
    fn postgres_is_protected_database() {
        let c = classify(&input(
            "postgres",
            Some(Path::new("/opt/homebrew/bin/postgres")),
            5432,
        ));
        assert_eq!(c.category, Category::Database);
        assert!(c.protected_by_default);
    }

    #[test]
    fn orphans_are_never_hidden() {
        let mut i = input("rapportd", None, 52168);
        i.is_orphan = true;
        assert!(!classify(&i).hidden_by_default);
        assert!(classify(&i).helper_port);
    }

    #[test]
    fn other_users_processes_are_system() {
        let mut i = input("mystery", None, 4000);
        i.same_user = false;
        assert_eq!(classify(&i).category, Category::System);
    }

    #[test]
    fn windows_exe_suffixes_match_dev_docker_database_and_system() {
        assert_eq!(
            classify(&input("node.exe", Some(Path::new("/bin/node.exe")), 3000)).category,
            Category::Dev
        );
        assert_eq!(
            classify(&input("CARGO.EXE", Some(Path::new("/bin/CARGO.EXE")), 8080)).category,
            Category::Dev
        );
        assert_eq!(
            classify(&input(
                "dockerd.exe",
                Some(Path::new("/bin/dockerd.exe")),
                2375
            ))
            .category,
            Category::Docker
        );
        assert_eq!(
            classify(&input(
                "postgres.exe",
                Some(Path::new("/bin/postgres.exe")),
                5432
            ))
            .category,
            Category::Database
        );
        assert_eq!(
            classify(&input("svchost.exe", None, 5000)).category,
            Category::System
        );
        assert!(is_dev_runtime("node.exe", Some(Path::new("/bin/node.exe"))));
    }
}
