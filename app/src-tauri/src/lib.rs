//! Tray app for `yardmaster`.
//!
//! The Rust side owns all facts: a poll thread (`poller`) scans with `yardmaster-core`, turns
//! snapshots into rows (`view`), and pushes diffs to the WebView. The tray (`tray`) shows
//! the count and toggles the popover. The main window (`dashboard`) adds Now, Reclaim,
//! and History views; agent sessions come from `yardmaster-agents` (`sessions`). IPC
//! (`commands`) is a thin wrapper over the core crates.

use std::sync::Arc;

use tauri::{Manager, RunEvent, WindowEvent};

pub mod agent_data_map;
pub mod agents_view;
pub mod app_icon;
pub mod claude_fetch;
pub mod commands;
pub mod config_view;
pub mod dashboard;
pub mod explain;
pub mod glyph;
pub mod health_view;
pub mod history;
pub mod hygiene_schedule;
pub mod hygiene_view;
pub mod lifecycle;
pub mod mcp_view;
pub mod menubar;
pub mod now_usage;
pub mod openers;
pub mod poller;
pub mod popover_disk;
#[cfg(target_os = "macos")]
pub mod popover_panel;
pub mod pricing_view;
pub mod reclaim;
pub mod reclaim_notify;
pub mod reclaim_schedule;
pub mod relay;
pub mod sessions;
pub mod shortcut;
pub mod skill_view;
pub mod space_cache;
pub mod space_view;
pub mod spotlight_view;
pub mod tray;
pub mod updater;
pub mod usage_page;
pub mod usage_view;
pub mod util;
pub mod vendor_archive_view;
pub mod vendor_fetch;
pub mod view;
pub mod write_view;

/// The tray, window size, shortcut, and the background threads, once Tauri is up.
fn setup(
    app: &mut tauri::App,
    shared: &Arc<poller::Shared>,
    space: space_cache::SpaceCache,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);

    // Without the panel the popover still works, only not over full-screen apps.
    #[cfg(target_os = "macos")]
    if let Err(e) = popover_panel::install(app.handle()) {
        eprintln!("yardmaster: popover panel: {e}");
        lifecycle::record("the popover stays a plain window");
    }

    let settings = shared.config().app;
    tray::build(app.handle(), &settings)?;
    tray::apply_size(app.handle(), settings.window_width, settings.window_height);
    if let Err(e) = shortcut::apply(app.handle(), settings.shortcut.as_deref()) {
        eprintln!("yardmaster: {e}");
    }
    poller::spawn(app.handle().clone(), Arc::clone(shared));
    claude_fetch::spawn(Arc::clone(shared));
    vendor_fetch::spawn(Arc::clone(shared));
    pricing_view::spawn(app.handle().clone());
    updater::spawn(app.handle().clone());
    spotlight_view::spawn(Arc::clone(shared));
    hygiene_schedule::spawn(app.handle().clone(), Arc::clone(shared));
    // A view that saw `scanning: true` reloads when the scan ends.
    let handle = app.handle().clone();
    space.on_measured(move || {
        if let Err(e) = tauri::Emitter::emit(&handle, space_cache::EVENT_MEASURED, ()) {
            eprintln!(
                "yardmaster: emit {} failed: {e}",
                space_cache::EVENT_MEASURED
            );
        }
    });
    reclaim_schedule::spawn(app.handle().clone(), Arc::clone(shared), space);
    Ok(())
}

/// Build and run the app. Blocks until quit.
pub fn run() {
    // First thing, before any thread or plugin exists: `set_var` is only sound while the
    // process is single-threaded. A Dock/Finder launch misses a shell's CLAUDE_CONFIG_DIR.
    claude_fetch::apply_config_dir_setting();
    let first_launch = lifecycle::on_start();
    let shared = Arc::new(poller::Shared::new());
    let space = space_cache::SpaceCache::default();
    let sessions = history::SessionCache::default();
    let activity = history::ActivityCache::default();
    let risks = hygiene_view::RiskCache::default();
    {
        let activity = activity.clone();
        let risks = risks.clone();
        sessions.on_store(move |live| {
            activity.retain_keys(live);
            risks.retain_keys(live);
        });
    }

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        // The macOS launcher defaults to a LaunchAgent; `macos_launcher` exists only
        // in the plugin's macOS build, so it is not called here.
        .plugin(tauri_plugin_autostart::Builder::new().build())
        // Checks and installs only through `updater`'s commands (no JS permission).
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(Arc::clone(&shared))
        .manage(dashboard::PendingTab::default())
        .manage(reclaim::PendingPlan::default())
        .manage(space.clone())
        .manage(space_cache::PendingClean::default())
        .manage(space_cache::PendingOwner::default())
        .manage(write_view::PendingWrite::default())
        .manage(sessions)
        .manage(activity)
        .manage(risks)
        .manage(Arc::new(pricing_view::Prices::default()))
        .manage(Arc::new(updater::Updates::default()))
        .invoke_handler(handlers())
        .setup(move |app| setup(app, &shared, space))
        .on_window_event(|window, event| {
            if dashboard::on_window_event(window, event) {
                return;
            }
            popover_event(window, event);
        })
        .build(tauri::generate_context!());

    match app {
        Ok(app) => app.run(move |app, event| on_run_event(app, &event, first_launch)),
        Err(e) => {
            eprintln!("yardmaster: failed to start: {e}");
            lifecycle::record("failed to start");
            std::process::exit(1);
        }
    }
}

/// Every command the WebView may call (see `commands`).
#[allow(clippy::too_many_lines)] // one line per command
fn handlers() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        spotlight_view::spotlight_report,
        spotlight_view::spotlight_cached,
        spotlight_view::spotlight_enable,
        spotlight_view::spotlight_choose,
        spotlight_view::spotlight_choose_many,
        spotlight_view::spotlight_discard,
        spotlight_view::spotlight_plan,
        spotlight_view::spotlight_apply,
        spotlight_view::spotlight_plan_off,
        spotlight_view::spotlight_apply_off,
        spotlight_view::spotlight_preview_folder,
        spotlight_view::spotlight_add_folder,
        spotlight_view::spotlight_remove_folder,
        spotlight_view::spotlight_impact,
        spotlight_view::spotlight_set_range,
        spotlight_view::open_spotlight_settings,
        spotlight_view::spotlight_pick_folder,
        commands::get_snapshot,
        commands::rescan,
        commands::hide_window,
        commands::quit_app,
        commands::app_version,
        updater::update_status,
        updater::check_for_update,
        updater::install_update,
        updater::open_release_page,
        commands::set_pinned,
        commands::reveal_cwd,
        commands::stop_port,
        commands::get_config,
        commands::set_label,
        commands::toggle_pin,
        commands::toggle_hidden,
        commands::update_settings,
        commands::menu_bar_preview,
        commands::autostart_enabled,
        commands::set_autostart,
        commands::list_openers,
        commands::open_in,
        commands::stop_all_dev,
        commands::explain_prompt,
        commands::explain_open,
        commands::open_dashboard,
        commands::take_dashboard_tab,
        commands::list_sessions,
        commands::search_sessions,
        commands::get_usage,
        commands::get_usage_page,
        commands::get_now_usage,
        pricing_view::price_status,
        pricing_view::set_prices_enabled,
        pricing_view::refresh_prices,
        pricing_view::get_price_view,
        commands::vendor_archives,
        agent_data_map::agent_data_map,
        commands::limits_relay,
        commands::plan_statusline,
        commands::plan_permission_edit,
        commands::get_agent_config,
        commands::get_config_usage,
        commands::scan_secrets,
        commands::hygiene_scan_status,
        commands::list_risks,
        commands::audit_session,
        commands::export_session,
        history::list_prompts,
        history::list_commands,
        history::list_files,
        commands::get_agents,
        commands::get_limits,
        commands::claude_limits_status,
        commands::refresh_claude_limits,
        commands::set_claude_session_key,
        commands::vendor_limits_status,
        commands::refresh_vendor_limits,
        commands::set_cursor_cookie,
        commands::set_gemini_cookie,
        commands::end_agent_session,
        commands::focus_session,
        commands::stop_leftovers,
        commands::preview_prune,
        commands::run_prune,
        commands::space_overview,
        commands::space_target,
        commands::space_make_room,
        commands::space_size_label,
        commands::space_growth,
        commands::auto_clean_status,
        reclaim_schedule::auto_clean_include,
        commands::check_reclaim_root,
        commands::preview_clean,
        commands::run_clean,
        commands::preview_owner_command,
        commands::run_owner_command,
        commands::trash_list,
        popover_disk::popover_disk_note,
        popover_disk::open_reclaim_target,
        popover_disk::reveal_trash,
        commands::restore_trash,
        commands::get_archive,
        commands::restore_archive,
        commands::empty_archive,
        commands::plan_mcp_copy,
        commands::plan_skill_links,
        commands::check_mcp_servers,
        mcp_view::get_mcp_overview,
        mcp_view::plan_mcp_connect,
        mcp_view::plan_mcp_disconnect,
        mcp_view::set_mcp_tool_enabled,
        mcp_view::test_mcp_server,
        commands::plan_skill_install,
        commands::skill_sources,
        commands::check_skill_updates,
        commands::plan_skill_update,
        commands::plan_skill_updates,
        commands::get_skill_detail,
        commands::search_skill_repos,
        commands::read_rule_file,
        commands::plan_rule_edit,
        commands::plan_drift_fix,
        commands::list_rule_backups,
        commands::plan_rule_restore,
        commands::apply_write,
    ]
}

/// The first launch, and opening the app again while it runs, show the main window:
/// otherwise a launch only adds a tray icon. Closing that window must never end a
/// menu-bar app; only Quit does. Both ends are written to the lifecycle log.
fn on_run_event(app: &tauri::AppHandle, event: &RunEvent, first_launch: bool) {
    match event {
        RunEvent::Ready if first_launch => {
            if let Err(e) = dashboard::open_welcome(app) {
                eprintln!("yardmaster: main window: {e}");
            }
        }
        // Finder, Launchpad, Spotlight, or the Dock icon.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            if let Err(e) = dashboard::open(app, None) {
                eprintln!("yardmaster: main window: {e}");
            }
        }
        RunEvent::ExitRequested { code, api, .. } => {
            if lifecycle::on_exit_requested(*code) {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => {
            spotlight_view::flush_impact();
            lifecycle::on_exit();
        }
        _ => {}
    }
}

/// Popover window: hide on blur unless pinned; close hides instead of quitting.
fn popover_event(window: &tauri::Window, event: &WindowEvent) {
    match event {
        WindowEvent::Focused(false) => {
            let app = window.app_handle();
            let pinned = app
                .try_state::<Arc<poller::Shared>>()
                .is_some_and(|s| s.is_pinned());
            if !pinned {
                tray::note_hidden_by_blur();
                tray::hide(app);
            }
        }
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            tray::hide(window.app_handle());
        }
        _ => {}
    }
}
