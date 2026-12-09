//! Which terminal a live session runs in, so the app can bring it to the front.
//!
//! Decided from the agent process's environment markers (`TERM_PROGRAM`,
//! `ITERM_SESSION_ID`, `TERM_SESSION_ID`, `WT_SESSION`, `KITTY_WINDOW_ID`,
//! `WEZTERM_PANE`, `TMUX_PANE`) and, for the emulator's own process, from the names of
//! its ancestors. Nothing here talks to the terminal; [`focus`](crate::focus) does.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use yardmaster_core::process::{ProcessFacts, ProcessTable};

/// The terminal emulator (or editor) hosting a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Terminal {
    /// Which program.
    pub kind: TerminalKind,
    /// `iTerm2`, `Terminal`, `VS Code`, …
    pub label: String,
    /// The emulator's process (an ancestor of the agent), when found.
    pub pid: Option<u32>,
    /// The tab or pane identity the emulator gave the shell: iTerm2's session UUID,
    /// Terminal.app's `TERM_SESSION_ID`, Windows Terminal's `WT_SESSION`, kitty's
    /// window id, WezTerm's pane id.
    pub session: Option<String>,
    /// The tmux pane (`%3`) when the session runs inside tmux.
    pub tmux_pane: Option<String>,
}

/// Terminal programs this crate recognises.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalKind {
    /// macOS Terminal.app.
    AppleTerminal,
    /// iTerm2.
    ITerm,
    /// kitty.
    Kitty,
    /// WezTerm.
    WezTerm,
    /// Alacritty.
    Alacritty,
    /// Ghostty.
    Ghostty,
    /// Hyper.
    Hyper,
    /// Warp.
    Warp,
    /// Windows Terminal.
    WindowsTerminal,
    /// A plain Windows console (conhost).
    ConHost,
    /// GNOME Terminal.
    GnomeTerminal,
    /// Konsole.
    Konsole,
    /// VS Code's integrated terminal.
    VsCode,
    /// Cursor's integrated terminal.
    Cursor,
    /// Windsurf's integrated terminal.
    Windsurf,
    /// Zed's integrated terminal.
    Zed,
    /// A terminal this crate does not know; `label` is the process name.
    Other,
}

impl TerminalKind {
    /// The name shown to the user.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::AppleTerminal => "Terminal",
            Self::ITerm => "iTerm2",
            Self::Kitty => "kitty",
            Self::WezTerm => "WezTerm",
            Self::Alacritty => "Alacritty",
            Self::Ghostty => "Ghostty",
            Self::Hyper => "Hyper",
            Self::Warp => "Warp",
            Self::WindowsTerminal => "Windows Terminal",
            Self::ConHost => "the console",
            Self::GnomeTerminal => "GNOME Terminal",
            Self::Konsole => "Konsole",
            Self::VsCode => "VS Code",
            Self::Cursor => "Cursor",
            Self::Windsurf => "Windsurf",
            Self::Zed => "Zed",
            Self::Other => "the terminal",
        }
    }

    /// The macOS application name for `open -a`, when the kind is an app.
    #[must_use]
    pub fn mac_app(self) -> Option<&'static str> {
        match self {
            Self::AppleTerminal => Some("Terminal"),
            Self::ITerm => Some("iTerm"),
            Self::Kitty => Some("kitty"),
            Self::WezTerm => Some("WezTerm"),
            Self::Alacritty => Some("Alacritty"),
            Self::Ghostty => Some("Ghostty"),
            Self::Hyper => Some("Hyper"),
            Self::Warp => Some("Warp"),
            Self::VsCode => Some("Visual Studio Code"),
            Self::Cursor => Some("Cursor"),
            Self::Windsurf => Some("Windsurf"),
            Self::Zed => Some("Zed"),
            _ => None,
        }
    }
}

/// The terminal hosting `pid`, from its markers and its ancestors. `None` when
/// nothing points at a terminal (a process started by a service, for example).
#[must_use]
pub fn detect(table: &ProcessTable, pid: u32) -> Option<Terminal> {
    let facts = table.get(pid)?;
    let marker = |k: &str| facts.markers.get(k).map(String::as_str);
    let mut kind = kind_from_markers(&facts.markers);
    let ancestors = table.ancestors(pid);
    let host = ancestors
        .iter()
        .find_map(|a| kind_from_name(&a.name, a).map(|k| (k, a.pid)));
    let mut emulator_pid = None;
    if let Some((k, p)) = host {
        emulator_pid = Some(p);
        // The process tree is the better witness for which app it is; the marker is
        // the better witness for how to reach the tab (and survives tmux).
        if kind.is_none() || kind == Some(TerminalKind::Other) {
            kind = Some(k);
        }
    }
    let tmux_pane = marker("TMUX_PANE")
        .filter(|p| valid_tmux_pane(p))
        .map(str::to_owned);
    let kind = kind.or(if tmux_pane.is_some() {
        Some(TerminalKind::Other)
    } else {
        None
    })?;
    let session = match kind {
        TerminalKind::ITerm => marker("ITERM_SESSION_ID").map(iterm_uuid),
        TerminalKind::AppleTerminal => marker("TERM_SESSION_ID").map(str::to_owned),
        TerminalKind::WindowsTerminal => marker("WT_SESSION").map(str::to_owned),
        TerminalKind::Kitty => marker("KITTY_WINDOW_ID").map(str::to_owned),
        TerminalKind::WezTerm => marker("WEZTERM_PANE").map(str::to_owned),
        _ => None,
    };
    let label = match (kind, host) {
        (TerminalKind::Other, _) => ancestors
            .iter()
            .find(|a| a.pid == emulator_pid.unwrap_or(0))
            .map_or_else(|| kind.label().to_owned(), |a| a.name.clone()),
        _ => kind.label().to_owned(),
    };
    Some(Terminal {
        kind,
        label,
        pid: emulator_pid,
        session,
        tmux_pane,
    })
}

/// `%` followed by one or more ASCII digits (`%0`, `%12`): the only tmux pane id
/// shape Yardmaster accepts from process environments.
pub(crate) fn valid_tmux_pane(pane: &str) -> bool {
    pane.strip_prefix('%')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// `w0t1p0:UUID` → `UUID` (iTerm2's AppleScript knows the session by its UUID).
fn iterm_uuid(value: &str) -> String {
    value.rsplit(':').next().unwrap_or(value).to_owned()
}

/// The kind from the environment the emulator gave the shell.
fn kind_from_markers(markers: &BTreeMap<&'static str, String>) -> Option<TerminalKind> {
    let marker = |k: &str| markers.get(k).map(String::as_str);
    if marker("ITERM_SESSION_ID").is_some() {
        return Some(TerminalKind::ITerm);
    }
    if marker("WT_SESSION").is_some() {
        return Some(TerminalKind::WindowsTerminal);
    }
    if marker("KITTY_WINDOW_ID").is_some() {
        return Some(TerminalKind::Kitty);
    }
    if marker("WEZTERM_PANE").is_some() {
        return Some(TerminalKind::WezTerm);
    }
    match marker("TERM_PROGRAM")? {
        "iTerm.app" => Some(TerminalKind::ITerm),
        "Apple_Terminal" => Some(TerminalKind::AppleTerminal),
        "WezTerm" => Some(TerminalKind::WezTerm),
        "ghostty" => Some(TerminalKind::Ghostty),
        "Hyper" => Some(TerminalKind::Hyper),
        "WarpTerminal" => Some(TerminalKind::Warp),
        "kitty" => Some(TerminalKind::Kitty),
        "alacritty" | "Alacritty" => Some(TerminalKind::Alacritty),
        "zed" => Some(TerminalKind::Zed),
        "vscode" => {
            let askpass = marker("VSCODE_GIT_ASKPASS_MAIN")
                .or_else(|| marker("VSCODE_GIT_ASKPASS_NODE"))
                .unwrap_or("")
                .to_ascii_lowercase();
            Some(
                if askpass.contains("/cursor.app/") || askpass.contains("\\cursor\\") {
                    TerminalKind::Cursor
                } else if askpass.contains("windsurf") {
                    TerminalKind::Windsurf
                } else {
                    TerminalKind::VsCode
                },
            )
        }
        "tmux" => None,
        _ => Some(TerminalKind::Other),
    }
}

/// The kind from an ancestor's process name (and executable, for Electron apps).
fn kind_from_name(name: &str, facts: &ProcessFacts) -> Option<TerminalKind> {
    let exe = facts
        .exe
        .as_ref()
        .map(|p| p.to_string_lossy().replace('\\', "/").to_ascii_lowercase())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    let lower = lower.trim_end_matches(".exe");
    Some(match lower {
        "terminal" if cfg!(target_os = "macos") => TerminalKind::AppleTerminal,
        "iterm2" | "iterm" => TerminalKind::ITerm,
        "kitty" => TerminalKind::Kitty,
        "wezterm-gui" | "wezterm" => TerminalKind::WezTerm,
        "alacritty" => TerminalKind::Alacritty,
        "ghostty" => TerminalKind::Ghostty,
        "hyper" => TerminalKind::Hyper,
        "warp" => TerminalKind::Warp,
        "windowsterminal" => TerminalKind::WindowsTerminal,
        "conhost" | "openconsole" => TerminalKind::ConHost,
        "gnome-terminal-server" | "gnome-terminal" => TerminalKind::GnomeTerminal,
        "konsole" => TerminalKind::Konsole,
        "code" | "code helper" | "code - insiders" | "electron"
            if exe.contains("visual studio code") || exe.contains("/code/") || lower == "code" =>
        {
            TerminalKind::VsCode
        }
        "cursor" => TerminalKind::Cursor,
        "windsurf" => TerminalKind::Windsurf,
        "zed" => TerminalKind::Zed,
        "stable" if exe.contains("warp") => TerminalKind::Warp,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_from_markers() {
        let m = |pairs: &[(&'static str, &str)]| -> BTreeMap<&'static str, String> {
            pairs.iter().map(|(k, v)| (*k, (*v).to_owned())).collect()
        };
        assert_eq!(
            kind_from_markers(&m(&[
                ("TERM_PROGRAM", "iTerm.app"),
                ("ITERM_SESSION_ID", "w0t0p0:ABC")
            ])),
            Some(TerminalKind::ITerm)
        );
        assert_eq!(
            kind_from_markers(&m(&[("TERM_PROGRAM", "Apple_Terminal")])),
            Some(TerminalKind::AppleTerminal)
        );
        assert_eq!(
            kind_from_markers(&m(&[("WT_SESSION", "x")])),
            Some(TerminalKind::WindowsTerminal)
        );
        assert_eq!(
            kind_from_markers(&m(&[
                ("TERM_PROGRAM", "vscode"),
                ("VSCODE_GIT_ASKPASS_MAIN", "/Applications/Cursor.app/x")
            ])),
            Some(TerminalKind::Cursor)
        );
        assert_eq!(
            kind_from_markers(&m(&[("TERM_PROGRAM", "vscode")])),
            Some(TerminalKind::VsCode)
        );
        assert_eq!(
            kind_from_markers(&m(&[("TERM_PROGRAM", "tmux"), ("TMUX_PANE", "%1")])),
            None
        );
        assert_eq!(kind_from_markers(&m(&[])), None);
        assert_eq!(iterm_uuid("w0t1p0:ABC-DEF"), "ABC-DEF");
        assert_eq!(iterm_uuid("ABC"), "ABC");
        assert!(valid_tmux_pane("%0"));
        assert!(valid_tmux_pane("%42"));
        for bad in ["", "%", "42", "-t", "%1;rm", "%1a", "%-1", " %1"] {
            assert!(!valid_tmux_pane(bad), "{bad}");
        }
    }

    /// A child started with iTerm2's markers is seen as running in iTerm2, with the
    /// session UUID the AppleScript needs.
    #[cfg(unix)]
    #[test]
    fn detects_from_a_real_process() {
        use yardmaster_core::process::ProcessScanner;
        let Ok(mut child) = std::process::Command::new("sleep")
            .arg("30")
            .env("TERM_PROGRAM", "iTerm.app")
            .env("ITERM_SESSION_ID", "w0t1p0:ABCDEF-123")
            .env("TMUX_PANE", "%4")
            .spawn()
        else {
            return;
        };
        let pid = child.id();
        let mut scanner = ProcessScanner::new();
        let mut table = scanner.all();
        scanner.load_markers(&mut table, &[pid]);
        let readable = table.get(pid).is_some_and(|f| !f.markers.is_empty());
        let found = detect(&table, pid);
        let _ = child.kill();
        let _ = child.wait();
        if !readable {
            // Some sandboxes refuse another process's environment; the pure
            // functions above cover the decision, this covers the plumbing.
            eprintln!("skipped: the child's environment is not readable here");
            return;
        }
        let t = found.expect("markers of our own child are readable");
        assert_eq!(t.kind, TerminalKind::ITerm);
        assert_eq!(t.session.as_deref(), Some("ABCDEF-123"));
        assert_eq!(t.tmux_pane.as_deref(), Some("%4"));
        assert_eq!(t.label, "iTerm2");
    }

    #[test]
    fn kinds_from_names() {
        let facts = ProcessFacts {
            pid: 1,
            parent_pid: None,
            name: String::new(),
            exe: None,
            cmdline: Vec::new(),
            cwd: None,
            started_at: None,
            user: None,
            cpu_percent: 0.0,
            memory_bytes: 0,
            markers: BTreeMap::new(),
        };
        assert_eq!(kind_from_name("iTerm2", &facts), Some(TerminalKind::ITerm));
        assert_eq!(
            kind_from_name("WindowsTerminal.exe", &facts),
            Some(TerminalKind::WindowsTerminal)
        );
        assert_eq!(
            kind_from_name("gnome-terminal-server", &facts),
            Some(TerminalKind::GnomeTerminal)
        );
        assert_eq!(kind_from_name("Cursor", &facts), Some(TerminalKind::Cursor));
        assert_eq!(kind_from_name("zsh", &facts), None);
        assert_eq!(TerminalKind::ITerm.mac_app(), Some("iTerm"));
        assert_eq!(TerminalKind::ConHost.mac_app(), None);
    }

    #[test]
    fn vs_code_by_windows_path() {
        let facts = ProcessFacts {
            pid: 1,
            parent_pid: None,
            name: "Code.exe".into(),
            exe: Some(std::path::PathBuf::from(
                r"C:\Users\me\AppData\Local\Programs\Code\Code.exe",
            )),
            cmdline: Vec::new(),
            cwd: None,
            started_at: None,
            user: None,
            cpu_percent: 0.0,
            memory_bytes: 0,
            markers: BTreeMap::new(),
        };
        assert_eq!(
            kind_from_name("Electron", &facts),
            Some(TerminalKind::VsCode)
        );
    }
}
