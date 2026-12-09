//! Reclaim notifications, all off by default (Settings → Reclaim → Notifications):
//!
//! - **Worth cleaning** (`notify_reclaim_worth`): what Reclaim can clean safely passes
//!   `reclaim_worth_gb`, in all or in one target alone. Once per crossing: the total and
//!   each target re-arm only after falling under three quarters of that size (a clean,
//!   usually), so caches that hover around the line do not notify every scan.
//! - **Fast growth** (`notify_reclaim_growth`): today's growth point is more than
//!   `reclaim_growth_gb` above yesterday's in the recorded history. At most once a day,
//!   naming the target that grew most.
//! - **Low space** (`notify_low_space`): decided in `reclaim_schedule`, sent here.
//! - **Auto clean is ready**: the preview run of auto clean (it moved nothing; the next
//!   due run does), built by [`auto_preview_notice`], sent from `reclaim_schedule`. Auto
//!   clean is itself opt-in, so it has no switch of its own.
//!
//! Nothing here scans or walks the disk: the worker hands over the cached report (only
//! while it still matches the disk) and the history file the scans already write. What
//! went out is kept in `data_dir()/reclaim/notices.json` (flags, catalog target ids, a
//! day; no sizes, no paths) so a restart does not repeat a notice. A notice carries
//! sizes and catalog target names only.
//!
//! Clicking a notice opens the main window on Reclaim, on the target's page when it
//! names one, else on the overview (`dashboard::reclaim_request`, checked against the
//! catalog). `tauri-plugin-notification` reports no clicks on desktop, so on macOS and
//! Linux these notices go through `notify-rust` (the crate the plugin itself uses) with
//! one "Open Reclaim" action and a thread that waits for the answer; at most
//! [`MAX_WAITING`] wait at once, beyond that (and on Windows) the plain notice goes out.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use yardmaster_core::config::AppSettings;
use yardmaster_space::history::{changes, day_number, History, Point};
use yardmaster_space::{catalog, Class, Env, SpaceReport};

use crate::dashboard::{self, TabRequest};
use crate::poller::{self, Notice};
use crate::sessions::size_label;

/// What went out, under the Reclaim state folder.
const NOTICES_FILE: &str = "notices.json";
const GB: u64 = 1 << 30;
/// Notices waiting for a click at once; more go out without one.
pub const MAX_WAITING: usize = 4;

/// What was notified and has not re-armed yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notified {
    /// The safe total passed the size and has not fallen back under the re-arm line.
    pub worth_total: bool,
    /// Targets whose safe bytes alone passed the size, same rule.
    pub worth_targets: BTreeSet<String>,
    /// The growth-history day a fast-growth notice went out for.
    pub growth_day: Option<String>,
}

/// What `state` remembers; nothing (all armed) when the file is missing or unreadable.
#[must_use]
pub fn load(state: &Path) -> Notified {
    fs::read_to_string(state.join(NOTICES_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save(state: &Path, notified: &Notified) -> io::Result<()> {
    let text = serde_json::to_string(notified).map_err(io::Error::other)?;
    crate::util::write_atomic_private(&state.join(NOTICES_FILE), text.as_bytes())
}

/// One target's safe bytes: what moving its safe, not-kept items frees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeTarget {
    /// Catalog id.
    pub id: String,
    /// Catalog name.
    pub name: String,
    /// Bytes that would come free.
    pub bytes: u64,
}

/// The safe total of `report` (the overview's "safe to clean", [`SpaceReport::frees_of`])
/// and every target holding some, biggest first.
#[must_use]
pub fn safe_sizes(report: &SpaceReport) -> (u64, Vec<SafeTarget>) {
    let mut targets: Vec<SafeTarget> = report
        .targets
        .iter()
        .map(|t| SafeTarget {
            id: t.id.to_owned(),
            name: t.name.to_owned(),
            bytes: t
                .items
                .iter()
                .filter(|i| i.class == Class::Safe && i.keep.is_none())
                .map(|i| i.measure.frees)
                .sum(),
        })
        .filter(|t| t.bytes > 0)
        .collect();
    targets.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.id.cmp(&b.id)));
    (report.frees_of(Class::Safe), targets)
}

/// A "worth cleaning" notice to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Worth {
    /// One target alone passed the size (the biggest, when several did).
    Target {
        /// The target.
        target: SafeTarget,
        /// The safe total.
        total: u64,
    },
    /// The total passed it; `biggest` holds the most.
    Total {
        /// The safe total.
        total: u64,
        /// The target holding the most, if any.
        biggest: Option<SafeTarget>,
    },
}

/// The line under which a notified size re-arms: three quarters of `limit`.
fn rearm_line(limit: u64) -> u64 {
    limit / 4 * 3
}

/// Decide the "worth cleaning" notice for the safe `total` and `targets` (biggest
/// first) against `limit`, updating `notified`. Totals and targets under the re-arm line
/// re-arm whether or not the notice is on; a notice goes out (and is remembered) only
/// while `enabled`, so turning it on above the size still notifies once.
pub fn worth(
    notified: &mut Notified,
    total: u64,
    targets: &[SafeTarget],
    limit: u64,
    enabled: bool,
) -> Option<Worth> {
    let rearm = rearm_line(limit);
    if total < rearm {
        notified.worth_total = false;
    }
    notified
        .worth_targets
        .retain(|id| targets.iter().any(|t| &t.id == id && t.bytes >= rearm));
    if !enabled {
        return None;
    }
    let fresh: Vec<&SafeTarget> = targets
        .iter()
        .filter(|t| t.bytes >= limit && !notified.worth_targets.contains(&t.id))
        .collect();
    let total_fresh = total >= limit && !notified.worth_total;
    if fresh.is_empty() && !total_fresh {
        return None;
    }
    if total >= limit {
        notified.worth_total = true;
    }
    notified
        .worth_targets
        .extend(fresh.iter().map(|t| t.id.clone()));
    Some(match fresh.first() {
        Some(target) => Worth::Target {
            target: (*target).clone(),
            total,
        },
        None => Worth::Total {
            total,
            biggest: targets.first().cloned(),
        },
    })
}

/// A fast-growth notice to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Growth {
    /// The day of the newest point.
    pub day: String,
    /// How much all targets together grew since the day before.
    pub bytes: u64,
    /// The target that grew most and by how much.
    pub top: Option<(String, u64)>,
}

/// The fast-growth notice for `points` (oldest first, one per day): only when the newest
/// point is `today`, the one before it is from the day before (a gap of several days is
/// not fast growth), dev data grew by at least `limit` between them, and no notice went
/// out for `today` yet.
#[must_use]
pub fn growth(notified: &Notified, points: &[Point], today: &str, limit: u64) -> Option<Growth> {
    let [.., before, last] = points else {
        return None;
    };
    if last.day != today || notified.growth_day.as_deref() == Some(today) {
        return None;
    }
    let since = day_number(&before.day)?;
    if day_number(&last.day)? - since != 1 {
        return None;
    }
    let bytes = last.bytes().saturating_sub(before.bytes());
    if bytes < limit {
        return None;
    }
    let top = changes(points, since).and_then(|(_, list)| {
        list.into_iter()
            .find(|c| c.after > c.before)
            .map(|c| (c.id, c.after - c.before))
    });
    Some(Growth {
        day: last.day.clone(),
        bytes,
        top,
    })
}

/// The notice for a [`Worth`] and the target it opens on.
#[must_use]
pub fn worth_notice(worth: &Worth) -> (Notice, Option<String>) {
    match worth {
        Worth::Target { target, total } => (
            Notice {
                title: format!(
                    "{}: {} safe to clean",
                    target.name,
                    size_label(target.bytes)
                ),
                body: format!(
                    "Reclaim can move {} of safe dev data to the Trash. Open Reclaim → {} to \
                     review it.",
                    size_label(*total),
                    target.name
                ),
            },
            Some(target.id.clone()),
        ),
        Worth::Total { total, biggest } => (
            Notice {
                title: format!("{} of dev data is safe to clean", size_label(*total)),
                body: match biggest {
                    Some(b) => format!(
                        "The most in {} ({}). Open Reclaim to move it to the Trash.",
                        b.name,
                        size_label(b.bytes)
                    ),
                    None => "Open Reclaim to move it to the Trash.".to_owned(),
                },
            },
            None,
        ),
    }
}

/// The notice for a [`Growth`], with the grown target's catalog `name` when known, and
/// the target it opens on.
#[must_use]
pub fn growth_notice(growth: &Growth, name: Option<&str>) -> (Notice, Option<String>) {
    let title = format!("Dev data grew {} since yesterday", size_label(growth.bytes));
    match (&growth.top, name) {
        (Some((id, bytes)), Some(name)) => (
            Notice {
                title,
                body: format!(
                    "{name} grew most: +{}. Open Reclaim → {name} to see it.",
                    size_label(*bytes)
                ),
            },
            Some(id.clone()),
        ),
        _ => (
            Notice {
                title,
                body: "Open Reclaim to see what grew.".to_owned(),
            },
            None,
        ),
    }
}

/// The notice for auto clean's preview run (the first due run moves nothing): the size
/// and the number of places (targets) it would move from, nothing else.
#[must_use]
pub fn auto_preview_notice(bytes: u64, places: usize) -> Notice {
    Notice {
        title: "Auto clean is ready".to_owned(),
        body: format!(
            "It would move {} from {}. It runs next time; open Reclaim to review.",
            size_label(bytes),
            if places == 1 {
                "1 place".to_owned()
            } else {
                format!("{places} places")
            }
        ),
    }
}

/// One pass, from the worker: decide and send the worth-cleaning and fast-growth notices.
/// `report` is the cached scan (`None` while a clean or restore made it stale); `today`
/// the local day. Reads the history file; scans nothing.
pub fn check(
    app: &AppHandle,
    report: Option<&SpaceReport>,
    settings: &AppSettings,
    env: &Env,
    state: &Path,
    today: &str,
) {
    let before = load(state);
    let mut notified = before.clone();
    let mut out: Vec<(Notice, Option<String>)> = Vec::new();

    if let Some(report) = report {
        let (total, targets) = safe_sizes(report);
        let limit = u64::from(settings.reclaim_worth_gb) * GB;
        if let Some(w) = worth(
            &mut notified,
            total,
            &targets,
            limit,
            settings.notify_reclaim_worth,
        ) {
            out.push(worth_notice(&w));
        }
    }

    if settings.notify_reclaim_growth {
        let points = History::new(state).load();
        let limit = u64::from(settings.reclaim_growth_gb) * GB;
        if let Some(g) = growth(&notified, &points, today, limit) {
            notified.growth_day = Some(g.day.clone());
            let targets = catalog(env);
            let name = g
                .top
                .as_ref()
                .and_then(|(id, _)| targets.iter().find(|t| t.id == id))
                .map(|t| t.name);
            out.push(growth_notice(&g, name));
        }
    }

    if notified != before {
        if let Err(e) = save(state, &notified) {
            eprintln!("yardmaster: reclaim notices record: {e}");
        }
    }
    if out.is_empty() {
        return;
    }
    let targets = catalog(env);
    let known: Vec<&str> = targets.iter().map(|t| t.id).collect();
    for (notice, target) in out {
        send(
            app,
            &notice,
            dashboard::reclaim_request(target.as_deref(), &known),
        );
    }
}

/// Send `notice`; a click opens the main window with `request` (a Reclaim page).
pub fn send(app: &AppHandle, notice: &Notice, request: TabRequest) {
    if !clickable::send(app, notice, request) {
        poller::notify(app, notice);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod clickable {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use tauri::AppHandle;

    use super::MAX_WAITING;
    use crate::dashboard::{self, TabRequest};
    use crate::poller::Notice;

    /// Notices whose thread waits for a click now.
    static WAITING: AtomicUsize = AtomicUsize::new(0);

    /// Claims one waiter slot and releases it on drop (also on panic or spawn failure).
    pub(super) struct WaitSlot(());

    impl WaitSlot {
        pub(super) fn acquire() -> Option<Self> {
            let mut current = WAITING.load(Ordering::SeqCst);
            loop {
                if current >= MAX_WAITING {
                    return None;
                }
                match WAITING.compare_exchange_weak(
                    current,
                    current + 1,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                ) {
                    Ok(_) => return Some(Self(())),
                    Err(actual) => current = actual,
                }
            }
        }
    }

    impl Drop for WaitSlot {
        fn drop(&mut self) {
            WAITING.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// The action a click on the notice (or its button) reports.
    const OPEN: &str = "default";

    /// Show `notice` with an "Open Reclaim" action and wait for it on a thread of its
    /// own; `false` (nothing shown) when [`MAX_WAITING`] notices wait already or the
    /// thread cannot start, so the caller sends the plain notice.
    pub fn send(app: &AppHandle, notice: &Notice, request: TabRequest) -> bool {
        let Some(slot) = WaitSlot::acquire() else {
            return false;
        };
        // The same sender the notification plugin sets (the first call wins): in
        // `tauri dev` there is no bundle, so macOS would drop a notice from an unknown one.
        #[cfg(target_os = "macos")]
        {
            let id = app.config().identifier.clone();
            let _ = notify_rust::set_application(if tauri::is_dev() {
                "com.apple.Terminal"
            } else {
                &id
            });
        }
        let mut n = notify_rust::Notification::new();
        n.summary(&notice.title)
            .body(&notice.body)
            .action(OPEN, "Open Reclaim")
            .auto_icon();
        let app = app.clone();
        let spawned = thread::Builder::new()
            .name("yardmaster-reclaim-notice".into())
            .spawn(move || {
                let _slot = slot;
                match n.show() {
                    Ok(handle) => handle.wait_for_action(|action| {
                        if action == OPEN {
                            open(&app, request);
                        }
                    }),
                    Err(e) => eprintln!("yardmaster: notification failed: {e}"),
                }
            });
        if let Err(e) = spawned {
            eprintln!("yardmaster: could not start a notice thread: {e}");
            return false;
        }
        true
    }

    /// Open the main window on the main thread, where windows are made.
    fn open(app: &AppHandle, request: TabRequest) {
        let handle = app.clone();
        let result = app.run_on_main_thread(move || {
            if let Err(e) = dashboard::open_with(&handle, Some(request)) {
                eprintln!("yardmaster: could not open the main window: {e}");
            }
        });
        if let Err(e) = result {
            eprintln!("yardmaster: could not open the main window: {e}");
        }
    }
}

/// Windows: the plugin's notice, which reports no click.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod clickable {
    use tauri::AppHandle;

    use crate::dashboard::TabRequest;
    use crate::poller::Notice;

    pub fn send(_app: &AppHandle, _notice: &Notice, _request: TabRequest) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn t(id: &str, gb: u64) -> SafeTarget {
        SafeTarget {
            id: id.to_owned(),
            name: format!("{id} cache"),
            bytes: gb * GB,
        }
    }

    #[test]
    fn the_total_notifies_once_per_crossing_and_re_arms_well_under_it() {
        let limit = 10 * GB;
        let mut n = Notified::default();
        let small = [t("npm", 3)];
        assert_eq!(worth(&mut n, 8 * GB, &small, limit, true), None);
        let first = worth(&mut n, 12 * GB, &small, limit, true);
        assert!(matches!(first, Some(Worth::Total { total, ref biggest })
            if total == 12 * GB && biggest.as_ref().is_some_and(|b| b.id == "npm")));
        assert!(n.worth_total);
        // Every later scan above the size, or just under it: quiet.
        assert_eq!(worth(&mut n, 14 * GB, &small, limit, true), None);
        assert_eq!(worth(&mut n, 9 * GB, &small, limit, true), None);
        assert_eq!(worth(&mut n, 12 * GB, &small, limit, true), None);
        // A clean takes it under three quarters: re-armed, the next crossing notifies.
        assert_eq!(worth(&mut n, 2 * GB, &small, limit, true), None);
        assert!(!n.worth_total);
        assert!(worth(&mut n, 11 * GB, &small, limit, true).is_some());
    }

    #[test]
    fn a_single_target_past_the_size_leads_and_notifies_once() {
        let limit = 10 * GB;
        let mut n = Notified::default();
        let targets = [t("xcode", 11), t("npm", 2)];
        let got = worth(&mut n, 13 * GB, &targets, limit, true);
        assert!(matches!(got, Some(Worth::Target { ref target, total })
            if target.id == "xcode" && total == 13 * GB));
        assert!(n.worth_total && n.worth_targets.contains("xcode"));
        assert_eq!(worth(&mut n, 13 * GB, &targets, limit, true), None);
        // Another target crosses later while the total stays notified: its own notice.
        let later = [t("xcode", 11), t("gradle", 10)];
        let got = worth(&mut n, 21 * GB, &later, limit, true);
        assert!(matches!(got, Some(Worth::Target { ref target, .. }) if target.id == "gradle"));
        // A target that vanished or shrank under the line re-arms alone.
        let after = [t("gradle", 10)];
        assert_eq!(worth(&mut n, 10 * GB, &after, limit, true), None);
        assert!(!n.worth_targets.contains("xcode"));
        assert!(n.worth_targets.contains("gradle"));
    }

    #[test]
    fn worth_off_sends_nothing_remembers_nothing_and_still_re_arms() {
        let limit = 10 * GB;
        let mut n = Notified::default();
        let big = [t("xcode", 12)];
        assert_eq!(worth(&mut n, 12 * GB, &big, limit, false), None);
        assert_eq!(n, Notified::default(), "off: nothing remembered");
        // Turned on while above the size: one notice.
        assert!(worth(&mut n, 12 * GB, &big, limit, true).is_some());
        // Off again, then a clean: the flags clear anyway.
        assert_eq!(worth(&mut n, 0, &[], limit, false), None);
        assert_eq!(n, Notified::default());
    }

    fn point(day: &str, targets: &[(&str, u64)]) -> Point {
        Point {
            day: day.to_owned(),
            at_ms: 0,
            disk_total: None,
            disk_free: None,
            targets: targets
                .iter()
                .map(|(id, gb)| ((*id).to_owned(), gb * GB))
                .collect::<BTreeMap<_, _>>(),
        }
    }

    #[test]
    fn growth_compares_today_with_yesterday_and_names_the_top_grower() {
        let limit = 5 * GB;
        let n = Notified::default();
        let points = [
            point("2026-12-02", &[("npm", 1)]),
            point("2026-12-03", &[("npm", 2), ("xcode", 10)]),
            point("2026-12-04", &[("npm", 3), ("xcode", 17), ("cargo", 1)]),
        ];
        let g = growth(&n, &points, "2026-12-04", limit).expect("grew 9 GB");
        assert_eq!(g.day, "2026-12-04");
        assert_eq!(g.bytes, 9 * GB);
        assert_eq!(g.top, Some(("xcode".to_owned(), 7 * GB)));
        // Under the size: nothing.
        assert_eq!(growth(&n, &points, "2026-12-04", 10 * GB), None);
    }

    #[test]
    fn growth_needs_today_yesterday_and_no_notice_yet() {
        let limit = GB;
        let points = [
            point("2026-12-01", &[("npm", 1)]),
            point("2026-12-04", &[("npm", 9)]),
        ];
        assert_eq!(
            growth(&Notified::default(), &points, "2026-12-04", limit),
            None,
            "three days apart: not fast growth"
        );
        let points = [
            point("2026-12-03", &[("npm", 1)]),
            point("2026-12-04", &[("npm", 9)]),
        ];
        assert_eq!(
            growth(&Notified::default(), &points, "2026-12-05", limit),
            None,
            "no point today yet: old news"
        );
        let done = Notified {
            growth_day: Some("2026-12-04".to_owned()),
            ..Notified::default()
        };
        assert_eq!(
            growth(&done, &points, "2026-12-04", limit),
            None,
            "once a day"
        );
        assert!(growth(&Notified::default(), &points, "2026-12-04", limit).is_some());
        assert_eq!(
            growth(&Notified::default(), &points[1..], "2026-12-04", limit),
            None
        );
        let shrank = [
            point("2026-12-03", &[("npm", 9)]),
            point("2026-12-04", &[("npm", 1)]),
        ];
        assert_eq!(
            growth(&Notified::default(), &shrank, "2026-12-04", limit),
            None
        );
    }

    #[test]
    fn notices_carry_sizes_and_catalog_names_only() {
        let (n, target) = worth_notice(&Worth::Target {
            target: SafeTarget {
                id: "xcode-derived-data".to_owned(),
                name: "Xcode DerivedData".to_owned(),
                bytes: 11 * GB,
            },
            total: 13 * GB,
        });
        assert_eq!(n.title, "Xcode DerivedData: 11.0 GB safe to clean");
        assert!(n.body.contains("13.0 GB"), "{}", n.body);
        assert_eq!(target.as_deref(), Some("xcode-derived-data"));
        let (n, target) = worth_notice(&Worth::Total {
            total: 12 * GB,
            biggest: None,
        });
        assert_eq!(n.title, "12.0 GB of dev data is safe to clean");
        assert_eq!(target, None, "the total opens the overview");
        let g = Growth {
            day: "2026-12-04".to_owned(),
            bytes: 9 * GB,
            top: Some(("npm".to_owned(), 7 * GB)),
        };
        let (n, target) = growth_notice(&g, Some("npm cache"));
        assert_eq!(n.title, "Dev data grew 9.0 GB since yesterday");
        assert!(n.body.starts_with("npm cache grew most: +7.0 GB."));
        assert_eq!(target.as_deref(), Some("npm"));
        let (n, target) = growth_notice(&g, None);
        assert_eq!(n.body, "Open Reclaim to see what grew.");
        assert_eq!(target, None);
        for text in [&n.title, &n.body] {
            assert!(!text.contains('/') && !text.contains('~'));
        }
    }

    #[test]
    fn the_auto_preview_notice_carries_a_size_and_a_count_only() {
        let n = auto_preview_notice(3 * GB + GB / 10, 4);
        assert_eq!(n.title, "Auto clean is ready");
        assert_eq!(
            n.body,
            "It would move 3.1 GB from 4 places. It runs next time; open Reclaim to review."
        );
        assert!(auto_preview_notice(GB, 1).body.contains("from 1 place."));
    }

    #[test]
    fn what_was_notified_round_trips_and_a_missing_file_is_all_armed() {
        let dir = std::env::temp_dir().join(format!("ym-notices-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(load(&dir), Notified::default());
        let n = Notified {
            worth_total: true,
            worth_targets: ["npm".to_owned()].into_iter().collect(),
            growth_day: Some("2026-12-04".to_owned()),
        };
        save(&dir, &n).unwrap();
        assert_eq!(load(&dir), n);
        fs::write(dir.join(NOTICES_FILE), "not json").unwrap();
        assert_eq!(load(&dir), Notified::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn wait_slot_caps_at_max_waiting_and_releases_on_drop_or_unwind() {
        let mut slots = Vec::new();
        for _ in 0..MAX_WAITING {
            slots.push(clickable::WaitSlot::acquire().expect("slot available"));
        }
        assert!(clickable::WaitSlot::acquire().is_none(), "cap enforced");
        drop(slots.pop());
        let panicked = std::panic::catch_unwind(|| {
            let _slot = clickable::WaitSlot::acquire().expect("slot reacquired");
            panic!("boom");
        });
        assert!(panicked.is_err());
        let reclaimed = clickable::WaitSlot::acquire().expect("released on unwind");
        drop(reclaimed);
        drop(slots);
    }
}
