//! The machine a catalog resolves against: home folder, OS, and environment variables.
//!
//! Every catalog path comes from an [`Env`], never from `std::env` directly, so tests
//! resolve the whole catalog inside a temporary home with chosen variables.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The operating system a catalog resolves for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// macOS.
    Mac,
    /// Linux and other Unix-likes that follow the XDG base directories.
    Linux,
    /// Windows.
    Windows,
}

impl Os {
    /// The OS this binary was built for.
    #[must_use]
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Home folder, OS, and the environment variables a catalog may read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Env {
    /// The user's home folder.
    pub home: PathBuf,
    /// The OS.
    pub os: Os,
    vars: BTreeMap<String, String>,
    projects: Vec<PathBuf>,
    downloads: bool,
    excluded: Vec<PathBuf>,
}

fn normalize_key(os: Os, key: &str) -> String {
    if os == Os::Windows {
        key.to_ascii_uppercase()
    } else {
        key.to_owned()
    }
}

impl Env {
    /// This process's home folder, OS, and environment. `None` without a home folder.
    #[must_use]
    pub fn current() -> Option<Self> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)?;
        let os = Os::current();
        let vars = std::env::vars()
            .map(|(k, v)| (normalize_key(os, &k), v))
            .collect();
        Some(Self {
            home,
            os,
            vars,
            projects: Vec::new(),
            downloads: false,
            excluded: Vec::new(),
        })
    }

    /// A made-up machine, for tests.
    #[must_use]
    pub fn new(home: impl Into<PathBuf>, os: Os, vars: &[(&str, &str)]) -> Self {
        Self {
            home: home.into(),
            os,
            vars: vars
                .iter()
                .map(|(k, v)| (normalize_key(os, k), (*v).to_owned()))
                .collect(),
            projects: Vec::new(),
            downloads: false,
            excluded: Vec::new(),
        }
    }

    /// The same machine, looking for project build output under `roots` (the folders
    /// agents worked in and the folders the user added). Cleaned up by
    /// [`crate::projects::roots`]: absolute, never the home folder or above it, each
    /// once, none inside another.
    #[must_use]
    pub fn with_projects(mut self, roots: impl IntoIterator<Item = PathBuf>) -> Self {
        self.projects = crate::projects::roots(&self.home, roots);
        self
    }

    /// The same machine, with old installers in Downloads offered (off by default).
    #[must_use]
    pub fn with_downloads(mut self, on: bool) -> Self {
        self.downloads = on;
        self
    }

    /// The same machine, with folders the user never wants offered: an item inside one,
    /// or one that holds one, is kept ("You excluded this folder"). Only absolute paths
    /// count; the home folder and anything above it are ignored (they would exclude
    /// everything, which the off switch already does).
    #[must_use]
    pub fn with_excluded(mut self, folders: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut out: Vec<PathBuf> = Vec::new();
        for f in folders {
            if f.is_absolute() && !self.home.starts_with(&f) && !out.contains(&f) {
                out.push(f);
            }
        }
        self.excluded = out;
        self
    }

    /// The folders the user excluded.
    #[must_use]
    pub fn excluded(&self) -> &[PathBuf] {
        &self.excluded
    }

    /// Whether `path` lies inside an excluded folder or holds one.
    #[must_use]
    pub fn is_excluded(&self, path: &Path) -> bool {
        self.excluded
            .iter()
            .any(|ex| path.starts_with(ex) || ex.starts_with(path))
    }

    /// The folders project build output is looked for under.
    #[must_use]
    pub fn project_roots(&self) -> &[PathBuf] {
        &self.projects
    }

    /// Whether old installers in Downloads are offered.
    #[must_use]
    pub fn downloads(&self) -> bool {
        self.downloads
    }

    /// A variable's value; empty counts as unset.
    #[must_use]
    pub fn var(&self, key: &str) -> Option<&str> {
        let value = if self.os == Os::Windows {
            self.vars.get(&key.to_ascii_uppercase())
        } else {
            self.vars.get(key)
        };
        value.map(String::as_str).filter(|v| !v.is_empty())
    }

    /// A variable holding a path. A relative or `~`-prefixed value is resolved against
    /// the home folder (`~/x`, `x`), since tools do the same.
    #[must_use]
    pub fn path_var(&self, key: &str) -> Option<PathBuf> {
        let v = self.var(key)?;
        let p = PathBuf::from(v);
        if let Ok(rest) = p.strip_prefix("~") {
            return Some(self.home.join(rest));
        }
        Some(if p.is_absolute() {
            p
        } else {
            self.home.join(p)
        })
    }

    /// `home/<rel>`.
    #[must_use]
    pub fn home_join(&self, rel: &str) -> PathBuf {
        self.home.join(rel)
    }

    /// The user cache folder: `~/Library/Caches`, `$XDG_CACHE_HOME` or `~/.cache`,
    /// `%LOCALAPPDATA%`.
    #[must_use]
    pub fn cache_dir(&self) -> PathBuf {
        match self.os {
            Os::Mac => self.home.join("Library/Caches"),
            Os::Linux => self
                .path_var("XDG_CACHE_HOME")
                .unwrap_or_else(|| self.home.join(".cache")),
            Os::Windows => self.local_app_data(),
        }
    }

    /// Per-user application data that roams with settings: `~/Library/Application
    /// Support`, `$XDG_CONFIG_HOME` or `~/.config`, `%APPDATA%`. Editors keep their
    /// caches here (`Code/CachedData`).
    #[must_use]
    pub fn app_support(&self) -> PathBuf {
        match self.os {
            Os::Mac => self.home.join("Library/Application Support"),
            Os::Linux => self
                .path_var("XDG_CONFIG_HOME")
                .unwrap_or_else(|| self.home.join(".config")),
            Os::Windows => self
                .path_var("APPDATA")
                .unwrap_or_else(|| self.home.join("AppData/Roaming")),
        }
    }

    /// Per-user data: `~/Library/Application Support`, `$XDG_DATA_HOME` or
    /// `~/.local/share`, `%LOCALAPPDATA%`.
    #[must_use]
    pub fn data_dir(&self) -> PathBuf {
        match self.os {
            Os::Mac => self.home.join("Library/Application Support"),
            Os::Linux => self
                .path_var("XDG_DATA_HOME")
                .unwrap_or_else(|| self.home.join(".local/share")),
            Os::Windows => self.local_app_data(),
        }
    }

    /// `%LOCALAPPDATA%`, or `~/AppData/Local` without it (any OS, for tests).
    #[must_use]
    pub fn local_app_data(&self) -> PathBuf {
        self.path_var("LOCALAPPDATA")
            .unwrap_or_else(|| self.home.join("AppData/Local"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_vars_resolve_against_home() {
        let env = Env::new(
            "/h",
            Os::Linux,
            &[("A", "/abs"), ("B", "~/x"), ("C", "rel"), ("D", "")],
        );
        assert_eq!(env.path_var("A"), Some(PathBuf::from("/abs")));
        assert_eq!(env.path_var("B"), Some(PathBuf::from("/h/x")));
        assert_eq!(env.path_var("C"), Some(PathBuf::from("/h/rel")));
        assert_eq!(env.path_var("D"), None);
        assert_eq!(env.path_var("E"), None);
    }

    #[test]
    fn cache_dir_per_os() {
        let mac = Env::new("/h", Os::Mac, &[]);
        assert_eq!(mac.cache_dir(), PathBuf::from("/h/Library/Caches"));
        let linux = Env::new("/h", Os::Linux, &[]);
        assert_eq!(linux.cache_dir(), PathBuf::from("/h/.cache"));
        let xdg = Env::new("/h", Os::Linux, &[("XDG_CACHE_HOME", "/c")]);
        assert_eq!(xdg.cache_dir(), PathBuf::from("/c"));
        let win = Env::new("/h", Os::Windows, &[("LOCALAPPDATA", "/l")]);
        assert_eq!(win.cache_dir(), PathBuf::from("/l"));
    }

    #[test]
    fn windows_env_var_lookup_is_case_insensitive() {
        let win = Env::new("/h", Os::Windows, &[("LocalAppData", "/local")]);
        assert_eq!(win.var("LOCALAPPDATA"), Some("/local"));
        assert_eq!(win.var("LocalAppData"), Some("/local"));
        assert_eq!(win.var("localappdata"), Some("/local"));
        assert_eq!(win.cache_dir(), PathBuf::from("/local"));

        // Non-Windows stays case-sensitive.
        let linux = Env::new("/h", Os::Linux, &[("Xdg_Cache_Home", "/c")]);
        assert_eq!(linux.var("XDG_CACHE_HOME"), None);
        assert_eq!(linux.var("Xdg_Cache_Home"), Some("/c"));
    }
}
