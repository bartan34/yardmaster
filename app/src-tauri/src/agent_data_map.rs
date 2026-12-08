//! "What each agent keeps on disk" for the AI agent data page: sizes by category per
//! agent (`yardmaster_agents::data_map`, read-only) and, where Reclaim can clean a
//! category today, how much of it a 30-day clean-up would move (the prune planner's own
//! dry run, never a number of its own). The result is kept for the page; the view asks
//! again after `reclaim://changed` or on "Scan again".

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use yardmaster_agents::data_map::{self, Category, DataRoots, VendorMap};
use yardmaster_agents::{plan_prune, PrunePlan, Roots, Scope, Selection};

use crate::sessions::{agent_slug, size_label, tilde};

/// The age the "can go" figures are for; the same default the clean-up controls open at.
pub const CLEAN_AFTER_DAYS: u32 = 30;

/// Shown on the Kept category.
const KEPT_NOTE: &str = "Kept: Yardmaster never moves these";

/// The payload of the `agent_data_map` command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentDataMapPayload {
    /// One entry per agent that has a folder on this machine, largest first.
    pub vendors: Vec<VendorBar>,
}

/// One agent's bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VendorBar {
    /// Serde id of the agent (`claude-code`, `codex`, `gemini-cli`, `opencode`).
    pub agent: String,
    /// `Claude Code`.
    pub label: String,
    /// Its folder, home shortened.
    pub dir: String,
    /// Bytes across all categories.
    pub bytes: u64,
    /// `4.1 GB`.
    pub size: String,
    /// Categories with something in them, Kept last.
    pub categories: Vec<CategoryRow>,
}

/// One category of one agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CategoryRow {
    /// `sessions`, `checkpoints`, `logs`, `caches`, `other`, or `kept`.
    pub key: &'static str,
    /// `Sessions`, `Logs and debug`, `Kept`, …
    pub label: &'static str,
    /// Bytes allocated on disk.
    pub bytes: u64,
    /// `4.1 GB`.
    pub size: String,
    /// The locked category.
    pub kept: bool,
    /// `3.2 GB older than 30 days can go` where Reclaim can clean this category and the
    /// planner found something; `Nothing older than 30 days` when it found nothing;
    /// `Kept: Yardmaster never moves these` for Kept; absent otherwise.
    pub detail: Option<String>,
}

/// Bytes a clean-up of `plan` would move, per agent and category.
fn can_go(plan: &PrunePlan) -> HashMap<(String, Category), u64> {
    let mut out: HashMap<(String, Category), u64> = HashMap::new();
    for item in plan.items() {
        if let Some(category) = data_map::category_of(item.kind) {
            *out.entry((agent_slug(&item.agent), category)).or_default() += item.bytes;
        }
    }
    out
}

/// Label the maps for the view. `plan` is the dry run the "can go" figures come from;
/// without one, only sizes are shown.
#[must_use]
pub fn payload(
    maps: &[VendorMap],
    plan: Option<&PrunePlan>,
    home: Option<&Path>,
) -> AgentDataMapPayload {
    let can_go = plan.map(can_go);
    let mut vendors: Vec<VendorBar> = maps
        .iter()
        .map(|m| {
            let slug = agent_slug(&m.agent);
            let categories = m
                .categories
                .iter()
                .map(|c| CategoryRow {
                    key: c.category.key(),
                    label: c.category.label(),
                    bytes: c.bytes,
                    size: size_label(c.bytes),
                    kept: c.category == Category::Kept,
                    detail: detail(c.category, can_go.as_ref(), &slug),
                })
                .collect();
            VendorBar {
                agent: slug,
                label: m.agent.label(),
                dir: tilde(&m.dir, home),
                bytes: m.total_bytes,
                size: size_label(m.total_bytes),
                categories,
            }
        })
        .collect();
    vendors.sort_by_key(|v| std::cmp::Reverse(v.bytes));
    AgentDataMapPayload { vendors }
}

fn detail(
    category: Category,
    can_go: Option<&HashMap<(String, Category), u64>>,
    slug: &str,
) -> Option<String> {
    if category == Category::Kept {
        return Some(KEPT_NOTE.to_owned());
    }
    // What the prune planner can pick today, per agent: sessions for the three below,
    // Claude Code's debug logs, shell snapshots, and MCP logs, Codex's temporary clones
    // and files. Other categories (and OpenCode) have no figure.
    let cleanable = matches!(
        (slug, category),
        ("claude-code", Category::Sessions | Category::Logs)
            | ("codex", Category::Sessions | Category::Caches)
            | ("gemini-cli", Category::Sessions)
    );
    if !cleanable {
        return None;
    }
    let bytes = can_go?
        .get(&(slug.to_owned(), category))
        .copied()
        .unwrap_or(0);
    Some(if bytes == 0 {
        format!("Nothing older than {CLEAN_AFTER_DAYS} days")
    } else {
        format!(
            "{} older than {CLEAN_AFTER_DAYS} days can go",
            size_label(bytes)
        )
    })
}

/// Measure the folders and run the dry run. Blocking: a walk over every agent folder
/// plus a scan of the sessions.
#[must_use]
pub fn compute(home: Option<&Path>) -> AgentDataMapPayload {
    let maps = data_map::scan(&DataRoots::default_locations());
    let scan = yardmaster_agents::scan_all();
    let plan = plan_prune(
        &Roots::default_locations(),
        &scan.sessions,
        &Selection {
            older_than_ms: Some(u64::from(CLEAN_AFTER_DAYS) * 86_400_000),
            scope: Scope {
                caches: true,
                ..Scope::SESSIONS
            },
            ..Selection::default()
        },
    );
    payload(&maps, Some(&plan), home)
}

/// The last result, kept for the page. One at a time; a view that asks without
/// `rescan` gets it at any age.
static CACHE: Mutex<Option<Arc<AgentDataMapPayload>>> = Mutex::new(None);
/// Bumped by [`invalidate`] under the cache lock, so a measurement that started before a
/// clean cannot cache the sizes from before it.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Drop the cached map so the next [`cached`] or `agent_data_map` call measures fresh
/// from disk.
pub fn invalidate() {
    let mut slot = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    *slot = None;
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// The cached payload, or a fresh one when `rescan` is set or nothing is cached.
#[must_use]
pub fn cached(rescan: bool, home: Option<&Path>) -> Arc<AgentDataMapPayload> {
    if !rescan {
        if let Some(found) = CACHE.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return found;
        }
    }
    // A measurement overtaken by an `invalidate()` is not cached and is taken again, a
    // few times at most.
    let mut attempts = 0;
    loop {
        let generation = GENERATION.load(Ordering::SeqCst);
        let fresh = Arc::new(compute(home));
        attempts += 1;
        let mut slot = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if GENERATION.load(Ordering::SeqCst) == generation {
            *slot = Some(Arc::clone(&fresh));
            return fresh;
        }
        if attempts == 3 {
            return fresh;
        }
    }
}

/// What each agent keeps on disk, by category. Measuring runs off the UI thread; the
/// last result is reused until `rescan` is true (the view passes it after
/// `reclaim://changed` and on "Scan again").
///
/// # Errors
///
/// Returns a message when the blocking task fails to run.
#[tauri::command]
pub async fn agent_data_map(rescan: bool) -> Result<AgentDataMapPayload, String> {
    crate::util::blocking(move || {
        let home = yardmaster_agents::paths::home();
        Ok((*cached(rescan, home.as_deref())).clone())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_agents::data_map::CategorySize;
    use yardmaster_core::Agent;

    fn map() -> VendorMap {
        VendorMap {
            agent: Agent::ClaudeCode,
            dir: "/home/u/.claude".into(),
            total_bytes: 3000,
            categories: vec![
                CategorySize {
                    category: Category::Sessions,
                    bytes: 2000,
                    files: 3,
                },
                CategorySize {
                    category: Category::Other,
                    bytes: 600,
                    files: 1,
                },
                CategorySize {
                    category: Category::Kept,
                    bytes: 400,
                    files: 2,
                },
            ],
        }
    }

    #[test]
    fn kept_is_labelled_and_sizes_stand_alone_without_a_plan() {
        let shown = payload(&[map()], None, Some(Path::new("/home/u")));
        let [bar] = shown.vendors.as_slice() else {
            panic!("one vendor");
        };
        assert_eq!(bar.agent, "claude-code");
        assert_eq!(bar.dir, "~/.claude");
        let kept = bar.categories.last().unwrap();
        assert!(kept.kept);
        assert_eq!(kept.detail.as_deref(), Some(KEPT_NOTE));
        // No plan: sessions show a size and nothing else, Other never has a figure.
        assert_eq!(bar.categories[0].detail, None);
        assert_eq!(bar.categories[1].detail, None);
    }

    #[test]
    fn invalidate_clears_cached_payload() {
        *CACHE.lock().unwrap() = Some(Arc::new(AgentDataMapPayload {
            vendors: Vec::new(),
        }));
        assert!(CACHE.lock().unwrap().is_some());
        invalidate();
        assert!(CACHE.lock().unwrap().is_none());
    }
}
