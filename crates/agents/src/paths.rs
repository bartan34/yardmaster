//! Default data directories per vendor.
//!
//! Claude Code, Codex, Gemini CLI, Pi, Qwen Code, and Kimi Code document an override
//! variable: `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `GEMINI_CLI_HOME`,
//! `PI_CODING_AGENT_DIR` (and `PI_CODING_AGENT_SESSION_DIR`), `QWEN_HOME` (and
//! `QWEN_RUNTIME_DIR`), and `KIMI_CODE_HOME`; OpenCode follows `XDG_DATA_HOME` /
//! `XDG_CONFIG_HOME`. Cursor and Antigravity document none. An empty value is treated
//! as unset.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The current user's home directory (`HOME`, then `USERPROFILE` on Windows).
#[must_use]
pub fn home() -> Option<PathBuf> {
    non_empty("HOME")
        .or_else(|| non_empty("USERPROFILE"))
        .map(PathBuf::from)
}

/// Claude Code's data directory: `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
#[must_use]
pub fn claude_root() -> Option<PathBuf> {
    non_empty("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".claude")))
}

/// Codex's data directory: `$CODEX_HOME`, else `~/.codex`.
#[must_use]
pub fn codex_root() -> Option<PathBuf> {
    non_empty("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".codex")))
}

/// Gemini CLI's directory: `$GEMINI_CLI_HOME/.gemini`, else `~/.gemini`
/// (`GEMINI_CLI_HOME` stands in for the home folder, so `.gemini` is still appended).
#[must_use]
pub fn gemini_root() -> Option<PathBuf> {
    non_empty("GEMINI_CLI_HOME")
        .map(PathBuf::from)
        .or_else(home)
        .map(|h| h.join(".gemini"))
}

/// OpenCode's data directory (sessions in `opencode.db`). OpenCode uses
/// `xdg-basedir` on every OS, so this is `$XDG_DATA_HOME/opencode`, else
/// `~/.local/share/opencode`, on macOS and Windows too.
#[must_use]
pub fn opencode_root() -> Option<PathBuf> {
    non_empty("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".local").join("share")))
        .map(|d| d.join("opencode"))
}

/// OpenCode's user configuration directory (`opencode.json`, `AGENTS.md`, skills):
/// `$XDG_CONFIG_HOME/opencode`, else `~/.config/opencode`, on every OS.
#[must_use]
pub fn opencode_config_dir() -> Option<PathBuf> {
    non_empty("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".config")))
        .map(|d| d.join("opencode"))
}

/// Claude Code's cache folder (`env-paths` for `claude-cli`): MCP server logs per
/// project. `~/Library/Caches/claude-cli-nodejs` on macOS,
/// `%LOCALAPPDATA%\claude-cli-nodejs\Cache` on Windows, and
/// `$XDG_CACHE_HOME/claude-cli-nodejs` (default `~/.cache/…`) elsewhere.
#[must_use]
pub fn claude_cache_root() -> Option<PathBuf> {
    const NAME: &str = "claude-cli-nodejs";
    if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library/Caches").join(NAME))
    } else if cfg!(windows) {
        non_empty("LOCALAPPDATA").map(|d| PathBuf::from(d).join(NAME).join("Cache"))
    } else {
        non_empty("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".cache")))
            .map(|d| d.join(NAME))
    }
}

/// Cursor's per-user agent directory: `~/.cursor` (agent transcripts in `projects/`,
/// `mcp.json`, rules, skills). Shared by the editor and the `cursor-agent` CLI.
#[must_use]
pub fn cursor_root() -> Option<PathBuf> {
    home().map(|h| h.join(".cursor"))
}

/// The Cursor editor's VS Code user folder, whose `workspaceStorage/*/workspace.json`
/// names the folders Cursor opened: `~/Library/Application Support/Cursor/User` on
/// macOS, `%APPDATA%\Cursor\User` on Windows, `$XDG_CONFIG_HOME/Cursor/User` (default
/// `~/.config/…`) elsewhere.
#[must_use]
pub fn cursor_user_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library/Application Support/Cursor/User"))
    } else if cfg!(windows) {
        non_empty("APPDATA").map(|d| PathBuf::from(d).join("Cursor").join("User"))
    } else {
        non_empty("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".config")))
            .map(|d| d.join("Cursor").join("User"))
    }
}

/// Claude Desktop's user data folder (`Cookies` / `Network/Cookies` live here):
/// `~/Library/Application Support/Claude` on macOS, `%APPDATA%\Claude` on Windows,
/// `$XDG_CONFIG_HOME/Claude` (default `~/.config/Claude`) elsewhere.
#[must_use]
pub fn claude_desktop_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library/Application Support/Claude"))
    } else if cfg!(windows) {
        non_empty("APPDATA").map(|d| PathBuf::from(d).join("Claude"))
    } else {
        non_empty("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".config")))
            .map(|d| d.join("Claude"))
    }
}

/// Antigravity's data directory: `~/.gemini/antigravity` (inside Gemini CLI's folder,
/// but not moved by `GEMINI_CLI_HOME`).
#[must_use]
pub fn antigravity_root() -> Option<PathBuf> {
    home().map(|h| h.join(".gemini").join("antigravity"))
}

/// Every folder that holds Antigravity conversations in the same layout (`brain/`,
/// `conversations/`, `conversation_summaries.db`): the Gemini app's
/// ([`antigravity_root`]), the `agy` CLI's `~/.gemini/antigravity-cli`, and the
/// Antigravity IDE's `~/.gemini/antigravity-ide` (checked 2026-12-05 against the paths
/// in the shipped `agy` binaries and a real machine). Not moved by `GEMINI_CLI_HOME`.
///
/// After those come the private folders T3 Code gives the Antigravity sessions it runs
/// ([`t3_antigravity_roots`]). Every root here is read for session lists and usage
/// only: Antigravity is never a Reclaim candidate (`prune::Roots` has no Antigravity
/// root), so nothing in these folders is ever moved or removed.
#[must_use]
pub fn antigravity_session_roots() -> Vec<PathBuf> {
    let Some(home) = home() else {
        return Vec::new();
    };
    let gemini = home.join(".gemini");
    let mut roots: Vec<PathBuf> = ["antigravity", "antigravity-cli", "antigravity-ide"]
        .iter()
        .map(|name| gemini.join(name))
        .collect();
    roots.extend(t3_antigravity_roots(&home.join(".t3")));
    roots
}

/// The Antigravity folders T3 Code keeps under its own data folder `t3_home`
/// (normally `~/.t3`): `userdata/providers/antigravity/<hash>/antigravity-acp`, one per
/// `<hash>`, in the same layout as `~/.gemini/antigravity` (`brain/`,
/// `conversation_summaries.db`; checked 2026-12-18 on a real machine). Another app's
/// data: read only, for session lists and usage. Links are not followed; sorted by
/// path.
#[must_use]
pub fn t3_antigravity_roots(t3_home: &Path) -> Vec<PathBuf> {
    let providers = t3_home
        .join("userdata")
        .join("providers")
        .join("antigravity");
    let is_dir = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_dir());
    let Ok(entries) = std::fs::read_dir(&providers) else {
        return Vec::new();
    };
    let mut roots: Vec<PathBuf> = entries
        .filter_map(std::result::Result::ok)
        .map(|e| e.path())
        .filter(|hash| is_dir(hash))
        .map(|hash| hash.join("antigravity-acp"))
        .filter(|root| is_dir(root))
        .collect();
    roots.sort();
    roots
}

/// The settings folder the Gemini app's Antigravity agent, `agy`, and the Antigravity
/// IDE share: `~/.gemini/config` (`skills/`, `mcp_config.json`, `config.json`; checked
/// 2026-11-28 against the paths in the shipped `agy` binary). Not moved by
/// `GEMINI_CLI_HOME`.
#[must_use]
pub fn antigravity_config_root() -> Option<PathBuf> {
    home().map(|h| h.join(".gemini").join("config"))
}

/// Pi's agent directory: `$PI_CODING_AGENT_DIR`, else `~/.pi/agent` (`mcp.json`,
/// `AGENTS.md`, skills, and by default the sessions).
#[must_use]
pub fn pi_root() -> Option<PathBuf> {
    non_empty("PI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".pi").join("agent")))
}

/// Pi's session directory: `$PI_CODING_AGENT_SESSION_DIR`, else `sessions` in
/// [`pi_root`].
#[must_use]
pub fn pi_sessions_root() -> Option<PathBuf> {
    non_empty("PI_CODING_AGENT_SESSION_DIR")
        .map(PathBuf::from)
        .or_else(|| pi_root().map(|r| r.join("sessions")))
}

/// Qwen Code's directory: `$QWEN_HOME`, else `~/.qwen` (settings, skills, and the
/// live-session registry in `sessions/`).
#[must_use]
pub fn qwen_root() -> Option<PathBuf> {
    non_empty("QWEN_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".qwen")))
}

/// Where Qwen Code writes transcripts (`projects/<folder>/chats/`):
/// `$QWEN_RUNTIME_DIR`, else [`qwen_root`].
#[must_use]
pub fn qwen_runtime_root() -> Option<PathBuf> {
    non_empty("QWEN_RUNTIME_DIR")
        .map(PathBuf::from)
        .or_else(qwen_root)
}

/// Kimi Code's directory: `$KIMI_CODE_HOME`, else `~/.kimi-code`.
#[must_use]
pub fn kimi_root() -> Option<PathBuf> {
    non_empty("KIMI_CODE_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".kimi-code")))
}

fn non_empty(key: &str) -> Option<OsString> {
    std::env::var_os(key).filter(|v| !v.is_empty())
}
