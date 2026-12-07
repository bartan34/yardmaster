//! The Reclaim tab's list of chats the agents archived themselves (read-only).
//! Mirrors `VendorArchivesPayload` in `app/src/types.ts`.

use std::fmt::Write as _;
use std::path::Path;

use serde::Serialize;
use yardmaster_agents::VendorArchive;

use crate::sessions::{agent_slug, size_label, tilde};
use crate::view::human_age;

/// What the `vendor_archives` command returns.
#[derive(Debug, Clone, Serialize)]
pub struct VendorArchivesPayload {
    /// One group per agent with archived chats, largest first.
    pub groups: Vec<VendorArchiveGroup>,
}

/// One agent's own archive.
#[derive(Debug, Clone, Serialize)]
pub struct VendorArchiveGroup {
    /// Serde id of the agent (`codex`, `opencode`).
    pub agent: String,
    /// `Codex`.
    pub label: String,
    /// Archived chats.
    pub sessions: usize,
    /// Their size in bytes.
    pub bytes: u64,
    /// `12.3 MB`.
    pub size: String,
    /// Where they live, home shortened.
    pub dir: String,
    /// `Archived in Codex · newest 3 days ago`.
    pub detail: String,
}

/// Turn the scan into the payload.
#[must_use]
pub fn payload(
    archives: &[VendorArchive],
    now_s: u64,
    home: Option<&Path>,
) -> VendorArchivesPayload {
    let groups = archives
        .iter()
        .filter(|a| a.sessions > 0)
        .map(|a| {
            let label = a.agent.label();
            let mut detail = format!("Archived in {label}");
            if let Some(ms) = a.newest_ms {
                let _ = write!(detail, " · newest {}", human_age(now_s, ms / 1000));
            }
            VendorArchiveGroup {
                agent: agent_slug(&a.agent),
                label,
                sessions: a.sessions,
                bytes: a.bytes,
                size: size_label(a.bytes),
                dir: tilde(&a.dir, home),
                detail,
            }
        })
        .collect();
    VendorArchivesPayload { groups }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use yardmaster_core::Agent;

    use super::*;

    #[test]
    fn labels_a_group() {
        let archives = [VendorArchive {
            agent: Agent::Codex,
            sessions: 3,
            bytes: 2 * 1024 * 1024,
            dir: PathBuf::from("/home/u/.codex/archived_sessions"),
            newest_ms: Some(1_000_000_000_000 - 3 * 86_400_000),
        }];
        let p = payload(&archives, 1_000_000_000, Some(Path::new("/home/u")));
        let g = &p.groups[0];
        assert_eq!(g.agent, "codex");
        assert_eq!(g.size, "2.0 MB");
        assert!(g.dir.starts_with('~'));
        assert_eq!(g.detail, "Archived in Codex · newest 3 days ago");
    }
}
