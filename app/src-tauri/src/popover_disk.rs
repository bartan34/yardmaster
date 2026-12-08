//! Small commands behind the popover's Disk tab that the Reclaim commands do not cover:
//! the quiet line about the last auto clean, opening Reclaim on one target, and showing
//! the Trash in the file manager. Nothing here scans, moves, or deletes.

// Tauri's command macro requires `State` and `AppHandle` arguments by value.
#![allow(clippy::needless_pass_by_value)]

use std::sync::Arc;

use tauri::AppHandle;
use tauri::State;
use tauri_plugin_opener::OpenerExt;
use yardmaster_space::history::day_number;

use crate::dashboard;
use crate::poller::{now_ms, Shared};
use crate::reclaim_schedule::AutoRun;
use crate::sessions::size_label;

/// An auto clean older than this is not mentioned.
const NOTE_DAYS: i64 = 7;

/// Where an auto clean run falls: days before today (0 = today), from local `YYYY-MM-DD`
/// dates; `None` when either does not parse.
fn days_ago(run_day: &str, today: &str) -> Option<i64> {
    Some(day_number(today)? - day_number(run_day)?)
}

/// `Auto clean moved 1.1 GB on Monday` for a run that moved something within the last
/// week (`today`, `yesterday`, or the weekday name), else `None`.
fn note_text(run: &AutoRun, ago: i64, weekday: &str) -> Option<String> {
    if run.moved == 0 || !(0..NOTE_DAYS).contains(&ago) {
        return None;
    }
    let when = match ago {
        0 => "today".to_owned(),
        1 => "yesterday".to_owned(),
        _ => format!("on {weekday}"),
    };
    Some(format!("Auto clean moved {} {when}", size_label(run.bytes)))
}

/// The last auto clean as one quiet line, only when it moved something in the last 7
/// days. Reads the small run record; never scans.
///
/// # Errors
///
/// Returns a message when the blocking task fails to run.
#[tauri::command]
pub async fn popover_disk_note() -> Result<Option<String>, String> {
    crate::util::blocking(|| {
        let Some(run) = crate::reclaim_schedule::last_run() else {
            return Ok(None);
        };
        let now = now_ms();
        let fmt = |ms: u64| yardmaster_agents::usage::local_format(ms, "%Y-%m-%d");
        let Some(ago) = days_ago(&fmt(run.at_ms), &fmt(now)) else {
            return Ok(None);
        };
        let weekday = yardmaster_agents::usage::local_format(run.at_ms, "%A");
        Ok(note_text(&run, ago, &weekday))
    })
    .await
}

/// Open the main window on Reclaim, on `target`'s page when the catalog has it, else on
/// the overview.
///
/// # Errors
///
/// Returns a message when no home folder is known or the window cannot be shown.
#[tauri::command]
pub async fn open_reclaim_target(
    app: AppHandle,
    shared: State<'_, Arc<Shared>>,
    target: Option<String>,
) -> Result<(), String> {
    let settings = shared.config().app;
    let request = crate::util::blocking(move || {
        let env = yardmaster_agents::reclaim::reclaim_env(&settings)
            .ok_or_else(|| "no home folder known".to_owned())?;
        let targets = yardmaster_space::catalog(&env);
        let known: Vec<&str> = targets.iter().map(|t| t.id).collect();
        Ok(dashboard::reclaim_request(target.as_deref(), &known))
    })
    .await?;
    dashboard::open_with(&app, Some(request)).map_err(|e| e.to_string())
}

/// Show the Trash in the file manager. Yardmaster never empties it.
///
/// # Errors
///
/// Returns a message when no Trash folder is known (Windows) or the OS refuses.
#[tauri::command]
pub fn reveal_trash(app: AppHandle) -> Result<(), String> {
    let trash = yardmaster_space::Trash::default_location()
        .ok_or_else(|| "no Trash folder known".to_owned())?;
    let bin = trash.bin();
    if bin.as_os_str().is_empty() {
        return Err("the Trash has no folder on this system; open it from the Recycle Bin".into());
    }
    app.opener()
        .open_path(bin.to_string_lossy(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(moved: usize, bytes: u64) -> AutoRun {
        AutoRun {
            at_ms: 0,
            moved,
            bytes,
            refused: 0,
            batch: None,
        }
    }

    #[test]
    fn a_run_this_week_is_one_quiet_line() {
        let r = run(3, 1_181_116_006);
        assert_eq!(
            note_text(&r, 3, "Monday").as_deref(),
            Some("Auto clean moved 1.1 GB on Monday")
        );
        assert_eq!(
            note_text(&r, 0, "Monday").as_deref(),
            Some("Auto clean moved 1.1 GB today")
        );
        assert_eq!(
            note_text(&r, 1, "Monday").as_deref(),
            Some("Auto clean moved 1.1 GB yesterday")
        );
    }

    #[test]
    fn nothing_moved_or_older_than_a_week_is_not_mentioned() {
        assert_eq!(note_text(&run(0, 0), 1, "Monday"), None);
        assert_eq!(note_text(&run(3, 1_000), 7, "Monday"), None);
        assert_eq!(note_text(&run(3, 1_000), -1, "Monday"), None);
    }

    #[test]
    fn days_ago_counts_calendar_days() {
        assert_eq!(days_ago("2026-12-01", "2026-12-04"), Some(3));
        assert_eq!(days_ago("2026-11-30", "2026-12-01"), Some(1));
        assert_eq!(days_ago("junk", "2026-12-01"), None);
    }
}
