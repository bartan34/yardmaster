//! `disk_footprint`: where development data sits on this disk, from a fresh read-only
//! Reclaim scan (`yardmaster_space::scan`), so an agent can see what fills the disk
//! before it suggests anything. This server never cleans: the hint sends the user to
//! Reclaim in the app or to `yardmaster reclaim --clean`, which preview first and move
//! to the system Trash. No scan is recorded, so the app's growth history is untouched.
//!
//! Scans are expensive, so [`ScanGate`] lets one run at a time per process (a second
//! call gets a clear "already running" error instead of queueing another walk) and
//! reuses a result under [`REUSE_MS`] old for the same group.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use yardmaster_space::{Class, Group, SpaceReport, TargetReport};

/// Targets listed when the caller does not say.
const DEFAULT_TOP: usize = 10;
/// The most targets one call lists.
const MAX_TOP: usize = 50;
const DAY_MS: u64 = 86_400_000;
/// A scan result this young is reused for the same group.
pub const REUSE_MS: u64 = 60_000;

/// Why no scan ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanBusy;

impl std::fmt::Display for ScanBusy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "a disk scan is already running; wait a few seconds and call disk_footprint again",
        )
    }
}

/// A stored result: its group (`None`: all), the report, and when it was made.
type Stored = (Option<Group>, Arc<SpaceReport>, u64);

/// Process-wide guard around the disk scan: one at a time, results reused for
/// [`REUSE_MS`].
#[derive(Debug, Default)]
pub struct ScanGate {
    running: AtomicBool,
    /// The last result per group (`None`: all groups).
    last: Mutex<Vec<Stored>>,
}

/// Clears the running flag when dropped, also when the scan panics.
struct Running<'a>(&'a AtomicBool);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl ScanGate {
    /// An empty gate.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            running: AtomicBool::new(false),
            last: Mutex::new(Vec::new()),
        }
    }

    /// The report for `group`: a stored one under [`REUSE_MS`] old at `now_ms()`, else the
    /// result of `scan` (which returns `None` when nothing can be scanned, e.g. no home
    /// folder), stored with the post-scan timestamp for the next call.
    ///
    /// # Errors
    ///
    /// [`ScanBusy`] when another scan is running.
    pub fn get(
        &self,
        group: Option<Group>,
        mut now_ms: impl FnMut() -> u64,
        scan: impl FnOnce() -> Option<SpaceReport>,
    ) -> Result<Option<Arc<SpaceReport>>, ScanBusy> {
        if let Some(report) = self.reusable(group, now_ms()) {
            return Ok(Some(report));
        }
        if self
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(ScanBusy);
        }
        let _running = Running(&self.running);
        let Some(report) = scan() else {
            return Ok(None);
        };
        let finished_ms = now_ms();
        let report = Arc::new(report);
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        last.retain(|(g, _, _)| *g != group);
        last.push((group, Arc::clone(&report), finished_ms));
        Ok(Some(report))
    }

    fn reusable(&self, group: Option<Group>, now_ms: u64) -> Option<Arc<SpaceReport>> {
        let last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        last.iter()
            .find(|(g, _, at)| {
                *g == group && now_ms.saturating_sub(*at) < REUSE_MS && now_ms >= *at
            })
            .map(|(_, r, _)| Arc::clone(r))
    }
}

/// Arguments of `disk_footprint`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct DiskArgs {
    /// Only this group: xcode, android, package_caches, toolchains, test_browsers,
    /// editors, local_ai, containers, projects, downloads, or app_caches. All when absent.
    pub group: Option<String>,
    /// How many of the largest targets to list (default 10, at most 50).
    pub top: Option<usize>,
}

/// The volume holding the home folder.
#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct VolumeOutput {
    /// `Macintosh HD`, or the mount point.
    pub name: String,
    /// Capacity in bytes.
    pub total_bytes: u64,
    /// Bytes free for the user.
    pub free_bytes: u64,
    /// Free space as a whole percentage of capacity.
    pub free_percent: u64,
}

/// One group's total.
#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct GroupOutput {
    /// `xcode`, `package_caches`, …
    pub group: String,
    /// `Xcode and simulators`, `Package caches`, …
    pub label: String,
    /// Bytes on disk.
    pub bytes: u64,
    /// Of those, bytes that moving the safe items (re-created on demand) frees once the
    /// Trash is emptied (a file hard-linked from outside them is not counted).
    pub safe_bytes: u64,
}

/// One target (a kind of dev data).
#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct TargetOutput {
    /// Stable id (`npm-cache`, `xcode-derived-data`), as `yardmaster reclaim --target` takes it.
    pub id: String,
    /// `npm cache`.
    pub name: String,
    /// Its group.
    pub group: String,
    /// `safe` (re-created on demand), `review` (the user decides), or `elsewhere` (its owner
    /// tracks it; see `clean_up`).
    pub class: String,
    /// Bytes on disk.
    pub bytes: u64,
    /// Items found (folders or files that move one by one).
    pub items: usize,
    /// Days since anything inside changed, when known.
    pub changed_days_ago: Option<u64>,
    /// What happens when it goes.
    pub after: String,
    /// For `elsewhere` targets: the owner's command or app.
    pub clean_up: Option<String>,
}

/// Result of `disk_footprint`.
#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct DiskOutput {
    /// The volume holding the home folder, when the OS reports it.
    pub disk: Option<VolumeOutput>,
    /// Bytes of dev data measured (the listed groups).
    pub measured_bytes: u64,
    /// Bytes that moving the safe items (caches and build data, re-created on demand)
    /// frees once the Trash is emptied; files hard-linked from elsewhere are not counted.
    pub safe_bytes: u64,
    /// Bytes that moving the items the user should look at first (downloads, devices,
    /// models, …) frees once the Trash is emptied.
    pub review_bytes: u64,
    /// Bytes whose owner tracks them; cleaned with the owner's command or app.
    pub elsewhere_bytes: u64,
    /// Groups, largest first; empty groups left out.
    pub groups: Vec<GroupOutput>,
    /// The largest targets.
    pub targets: Vec<TargetOutput>,
    /// Targets found but not listed.
    pub more_targets: usize,
    /// How long the scan took, ms.
    pub took_ms: u64,
    /// What to do with this.
    pub hint: String,
}

/// The snake_case name serde gives a group or class (`package_caches`, `safe`).
fn name_of<T: Serialize>(value: T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Parses a group name; the error lists the valid ones.
///
/// # Errors
///
/// A message naming the valid groups when `text` is none of them.
pub fn parse_group(text: &str) -> Result<Group, String> {
    let wanted = text.trim().to_ascii_lowercase().replace('-', "_");
    // Agent data has its own tools; it is not a disk_footprint group.
    Group::ALL
        .into_iter()
        .filter(|g| *g != Group::AgentData)
        .find(|g| name_of(*g) == wanted)
        .ok_or_else(|| {
            let names: Vec<String> = Group::ALL
                .into_iter()
                .filter(|g| *g != Group::AgentData)
                .map(name_of)
                .collect();
            format!("unknown group `{text}`; valid groups: {}", names.join(", "))
        })
}

/// The output for a finished scan.
#[must_use]
pub fn disk_output(report: &SpaceReport, top: Option<usize>, now_ms: u64) -> DiskOutput {
    let top = top.unwrap_or(DEFAULT_TOP).clamp(1, MAX_TOP);
    let mut groups: Vec<GroupOutput> = Group::ALL
        .into_iter()
        .filter_map(|g| {
            let of: Vec<&TargetReport> = report.targets.iter().filter(|t| t.group == g).collect();
            let bytes: u64 = of.iter().map(|t| t.total.bytes).sum();
            (bytes > 0).then(|| GroupOutput {
                group: name_of(g),
                label: g.label().to_owned(),
                bytes,
                safe_bytes: of
                    .iter()
                    .flat_map(|t| &t.items)
                    .filter(|i| i.class == Class::Safe && i.keep.is_none())
                    .map(|i| i.measure.frees)
                    .sum(),
            })
        })
        .collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.bytes));

    let mut targets: Vec<&TargetReport> = report
        .targets
        .iter()
        .filter(|t| t.total.bytes > 0)
        .collect();
    targets.sort_by_key(|t| std::cmp::Reverse(t.total.bytes));
    let more_targets = targets.len().saturating_sub(top);
    let targets = targets
        .into_iter()
        .take(top)
        .map(|t| TargetOutput {
            id: t.id.to_owned(),
            name: t.name.to_owned(),
            group: name_of(t.group),
            class: name_of(t.class),
            bytes: t.total.bytes,
            items: t.items.len(),
            changed_days_ago: t
                .total
                .newest_ms
                .map(|ms| now_ms.saturating_sub(ms) / DAY_MS),
            after: t.after.to_owned(),
            clean_up: t.handoff.as_ref().map(|h| match (h.command, h.app) {
                (Some(cmd), Some(app)) => format!("`{cmd}`, or in {app}"),
                (Some(cmd), None) => format!("`{cmd}`"),
                (None, Some(app)) => format!("in {app}"),
                (None, None) => h.how.to_owned(),
            }),
        })
        .collect();

    DiskOutput {
        disk: report.disk.as_ref().map(|d| VolumeOutput {
            name: d.name.clone(),
            total_bytes: d.total,
            free_bytes: d.available,
            free_percent: d
                .available
                .saturating_mul(100)
                .checked_div(d.total)
                .unwrap_or(0),
        }),
        measured_bytes: report.targets.iter().map(|t| t.total.bytes).sum(),
        safe_bytes: report.frees_of(Class::Safe),
        review_bytes: report.frees_of(Class::Review),
        elsewhere_bytes: report.bytes_of(Class::Elsewhere),
        groups,
        targets,
        more_targets,
        took_ms: report.took_ms,
        hint: "Read-only: this server never moves or deletes anything. To free space, ask the \
               user to open Yardmaster -> Reclaim, where safe items move to the system Trash \
               after a preview and can be put back, or to run `yardmaster reclaim --clean \
               --target <id>` themselves (it previews first and asks before moving). \
               `elsewhere` targets are cleaned with their owner's command or app (clean_up). \
               AI agent sessions are not included; Reclaim -> AI agent data lists them."
            .to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use yardmaster_space::{Disk, Handoff, Item, Measure};

    const GB: u64 = 1024 * 1024 * 1024;
    const NOW: u64 = 1_800_000_000_000;

    fn item(class: Class, bytes: u64, keep: Option<&str>) -> Item {
        Item {
            paths: vec![PathBuf::from("/h/x")],
            label: "x".into(),
            class,
            keep: keep.map(str::to_owned),
            note: None,
            measure: Measure {
                bytes,
                frees: bytes,
                files: 1,
                newest_ms: Some(NOW - 3 * DAY_MS),
                unreadable: 0,
            },
        }
    }

    fn target(
        id: &'static str,
        group: Group,
        class: Class,
        items: Vec<Item>,
        handoff: Option<Handoff>,
    ) -> TargetReport {
        let bytes = items.iter().map(|i| i.measure.bytes).sum();
        TargetReport {
            id,
            group,
            name: id,
            about: "",
            after: "It comes back.",
            class,
            handoff,
            roots: Vec::new(),
            items,
            total: Measure {
                bytes,
                frees: bytes,
                files: 1,
                newest_ms: Some(NOW - 3 * DAY_MS),
                unreadable: 0,
            },
        }
    }

    fn report() -> SpaceReport {
        SpaceReport {
            measured_at_ms: NOW,
            took_ms: 1200,
            disk: Some(Disk {
                name: "Macintosh HD".into(),
                mount: PathBuf::from("/"),
                total: 500 * GB,
                available: 50 * GB,
            }),
            targets: vec![
                target(
                    "npm-cache",
                    Group::PackageCaches,
                    Class::Safe,
                    vec![
                        item(Class::Safe, 2 * GB, None),
                        item(Class::Safe, GB, Some("busy")),
                    ],
                    None,
                ),
                target(
                    "simulator-devices",
                    Group::Xcode,
                    Class::Elsewhere,
                    vec![item(Class::Elsewhere, 8 * GB, None)],
                    Some(Handoff {
                        command: Some("xcrun simctl delete unavailable"),
                        app: Some("Xcode"),
                        how: "",
                    }),
                ),
                target(
                    "xcode-derived-data",
                    Group::Xcode,
                    Class::Safe,
                    vec![item(Class::Safe, 4 * GB, None)],
                    None,
                ),
                target("empty", Group::Editors, Class::Safe, Vec::new(), None),
            ],
        }
    }

    #[test]
    fn totals_groups_and_largest_targets() {
        let out = disk_output(&report(), Some(2), NOW);
        assert_eq!(out.measured_bytes, 15 * GB);
        assert_eq!(out.safe_bytes, 6 * GB, "kept items are not counted as safe");
        assert_eq!(out.elsewhere_bytes, 8 * GB);
        assert_eq!(out.disk.as_ref().map(|d| d.free_percent), Some(10));
        let groups: Vec<(&str, u64, u64)> = out
            .groups
            .iter()
            .map(|g| (g.group.as_str(), g.bytes, g.safe_bytes))
            .collect();
        assert_eq!(
            groups,
            vec![
                ("xcode", 12 * GB, 4 * GB),
                ("package_caches", 3 * GB, 2 * GB)
            ]
        );
        let ids: Vec<&str> = out.targets.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["simulator-devices", "xcode-derived-data"]);
        assert_eq!(out.more_targets, 1, "the empty target is left out");
        assert_eq!(out.targets[0].class, "elsewhere");
        assert_eq!(
            out.targets[0].clean_up.as_deref(),
            Some("`xcrun simctl delete unavailable`, or in Xcode")
        );
        assert_eq!(out.targets[1].changed_days_ago, Some(3));
        assert!(out.hint.contains("never moves or deletes"));
    }

    #[test]
    fn top_is_clamped_and_groups_parse() {
        assert_eq!(disk_output(&report(), Some(0), NOW).targets.len(), 1);
        assert_eq!(disk_output(&report(), Some(500), NOW).targets.len(), 3);
        assert_eq!(parse_group("package-caches"), Ok(Group::PackageCaches));
        assert_eq!(parse_group(" Xcode "), Ok(Group::Xcode));
        let agent = parse_group("agent_data").unwrap_err();
        assert!(agent.starts_with("unknown group `agent_data`"), "{agent}");
        assert!(
            agent.contains("xcode") && !agent.contains("agent_data;"),
            "{agent}"
        );
        assert!(parse_group("agent-data").is_err());
        let err = parse_group("nope").unwrap_err();
        assert!(
            err.contains("local_ai") && !err.contains("agent_data"),
            "{err}"
        );
    }

    #[test]
    fn a_second_scan_is_refused_while_one_runs() {
        let gate = ScanGate::new();
        let inner = gate.get(
            None,
            || NOW,
            || {
                // Called from inside the first scan.
                assert_eq!(gate.get(Some(Group::Xcode), || NOW, || None), Err(ScanBusy));
                Some(report())
            },
        );
        assert!(inner.unwrap().is_some());
        // The flag is clear again.
        assert!(gate
            .get(Some(Group::Xcode), || NOW, || Some(report()))
            .is_ok());
        assert!(ScanBusy.to_string().contains("already running"));
    }

    #[test]
    fn a_young_result_is_reused_for_the_same_group_only() {
        let gate = ScanGate::new();
        let runs = std::cell::Cell::new(0);
        let scan = |group, at| {
            gate.get(
                group,
                || at,
                || {
                    runs.set(runs.get() + 1);
                    Some(report())
                },
            )
            .unwrap()
            .unwrap()
        };
        scan(None, NOW);
        scan(None, NOW + REUSE_MS - 1);
        scan(Some(Group::Xcode), NOW + 1);
        scan(Some(Group::Xcode), NOW + 2);
        assert_eq!(runs.get(), 2, "all groups once, xcode once");
        scan(None, NOW + REUSE_MS);
        assert_eq!(runs.get(), 3, "expired after a minute");
    }

    #[test]
    fn slow_scan_records_post_scan_timestamp() {
        let gate = ScanGate::new();
        let clock = std::cell::Cell::new(NOW);
        let runs = std::cell::Cell::new(0);
        let _ = gate
            .get(
                None,
                || clock.get(),
                || {
                    runs.set(runs.get() + 1);
                    // Simulate a 45-second scan.
                    clock.set(NOW + 45_000);
                    Some(report())
                },
            )
            .unwrap()
            .unwrap();
        // 30 seconds after scan finish (75s after start > REUSE_MS): must still reuse.
        clock.set(NOW + 75_000);
        let _ = gate
            .get(
                None,
                || clock.get(),
                || {
                    runs.set(runs.get() + 1);
                    Some(report())
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(runs.get(), 1);
        // 60 seconds after scan finish: now expired.
        clock.set(NOW + 45_000 + REUSE_MS);
        let _ = gate
            .get(
                None,
                || clock.get(),
                || {
                    runs.set(runs.get() + 1);
                    Some(report())
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(runs.get(), 2);
    }

    #[test]
    fn a_panicking_scan_does_not_leave_the_gate_closed() {
        let gate = ScanGate::new();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = gate.get(None, || NOW, || panic!("boom"));
        }));
        assert!(r.is_err());
        assert!(gate.get(None, || NOW, || Some(report())).is_ok());
    }
}
