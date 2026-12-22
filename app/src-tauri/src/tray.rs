//! Menu-bar / system-tray icon and the popover window that hangs off it.
//!
//! Left click toggles the popover directly under (or, on bottom taskbars, above) the
//! icon. Right click opens a small native menu. The item is drawn at runtime from the
//! settings: the mark (`glyph`: ring or dot, an attention badge while a server is
//! orphaned or LAN-exposed, a short pulse when the count changes) followed by the
//! menu-bar slots the user picked (`menubar`: agents, ports, tokens today, each tool's
//! limit). On macOS that is one template image; elsewhere the mark alone, with the slots
//! as the indicator label (Linux) and in the tooltip.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Monitor, Rect, WebviewWindow,
};
use tauri_plugin_autostart::ManagerExt;
use yardmaster_agents::{AgentLimits, LiveStatus};
use yardmaster_core::{AppSettings, MenuModule};

use crate::agents_view::AgentsPayload;
use crate::menubar::{self, Frame, Readings};
use crate::poller::Shared;
use crate::usage_view::Limits;
use crate::view::{self, PortRow};

/// Id of the single tray icon.
pub const TRAY_ID: &str = "main";
/// Label of the popover window, as declared in `tauri.conf.json`.
pub const WINDOW_LABEL: &str = "main";

/// Event telling the WebView where, in logical pixels from the window's left edge, the
/// tray icon's centre is, so it can draw the popover arrow there.
pub const EVENT_ANCHOR: &str = "window://anchor";

#[derive(Debug, Clone, Serialize)]
struct AnchorPayload {
    /// Arrow x in logical pixels, or `None` when the popover is not under an icon.
    arrow_x: Option<f64>,
}

/// Event asking the WebView to switch view, payload `{ "view": "settings" }`.
pub const EVENT_NAVIGATE: &str = "window://navigate";

const MENU_OPEN: &str = "open";
const MENU_RESCAN: &str = "rescan";
const MENU_AUTOSTART: &str = "autostart";
const MENU_SETTINGS: &str = "settings";
const MENU_WINDOW: &str = "window";
const MENU_QUIT: &str = "quit";

/// A tray click this soon after the popover hid on blur is the click that caused the
/// blur; honouring it would reopen the popover the user just closed.
const BLUR_CLICK_WINDOW: Duration = Duration::from_millis(300);
/// Milliseconds since [`blur_epoch`] of the last blur-hide, plus one (0 = never).
static LAST_BLUR_HIDE: AtomicU64 = AtomicU64::new(0);

fn blur_epoch() -> Instant {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// Record that the popover was just hidden because it lost focus. Call it from the
/// window's blur handler next to [`hide`].
pub fn note_hidden_by_blur() {
    let ms = u64::try_from(blur_epoch().elapsed().as_millis()).unwrap_or(u64::MAX - 1);
    LAST_BLUR_HIDE.store(ms.saturating_add(1), Ordering::Relaxed);
}

/// Whether a tray click now is the one that just blurred the popover. Only off macOS:
/// there the system tray click does not arrive after the blur.
fn click_follows_blur() -> bool {
    if cfg!(target_os = "macos") {
        return false;
    }
    let last = LAST_BLUR_HIDE.load(Ordering::Relaxed);
    if last == 0 {
        return false;
    }
    let now = u64::try_from(blur_epoch().elapsed().as_millis()).unwrap_or(u64::MAX);
    Duration::from_millis(now.saturating_sub(last - 1)) < BLUR_CLICK_WINDOW
}

/// Windows shows at most 127 characters of a tooltip (a longer one is cut mid-word or
/// dropped); cut at a character boundary there.
fn fit_tooltip(text: String) -> String {
    const WINDOWS_MAX: usize = 127;
    if cfg!(windows) && text.chars().count() > WINDOWS_MAX {
        let mut cut: String = text.chars().take(WINDOWS_MAX - 1).collect();
        cut.push('…');
        cut
    } else {
        text
    }
}

/// Gap between the icon and the popover, in logical pixels.
const GAP: f64 = 6.0;
/// Minimum distance from the work-area edge, in logical pixels.
const MARGIN: f64 = 8.0;

/// Last title sent to the tray icon (`Unset` before the first refresh).
#[derive(Default, PartialEq, Eq)]
enum LastTitle {
    #[default]
    Unset,
    Set(Option<String>),
}

/// What the item currently shows, so ticks without a change touch nothing, plus the
/// pulse guard. Kept in managed state.
#[derive(Default)]
pub struct TrayState {
    drawn: Mutex<Option<Frame>>,
    /// What the current menu lists besides its fixed items.
    menu: Mutex<MenuContent>,
    /// Serialises tray menu rebuilds so concurrent refreshes cannot install menus out of
    /// order.
    menu_rebuild: Mutex<()>,
    /// Last title pushed to the tray, so unchanged ticks skip `set_title`.
    last_title: Mutex<LastTitle>,
    /// Last tooltip pushed to the tray (`None` = never set yet).
    last_tooltip: Mutex<Option<String>>,
    /// The "Launch at Login" item of the current menu (rebuilt with the menu).
    autostart: Mutex<Option<CheckMenuItem<tauri::Wry>>>,
    last_count: Mutex<Option<usize>>,
    pulsing: AtomicBool,
    /// The newest refresh ticket handed out; a refresh older than this makes no changes.
    newest_ticket: std::sync::atomic::AtomicU64,
}

impl std::fmt::Debug for TrayState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrayState").finish_non_exhaustive()
    }
}

impl TrayState {
    /// A fresh ticket for one refresh.
    fn next_ticket(&self) -> u64 {
        self.newest_ticket
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1
    }

    /// Whether no newer refresh has started since `ticket` was taken.
    fn is_newest(&self, ticket: u64) -> bool {
        self.newest_ticket.load(std::sync::atomic::Ordering::SeqCst) == ticket
    }

    fn drawn(&self) -> Option<Frame> {
        self.drawn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The item's image: on macOS the whole frame as one template image, as wide as its
/// slots; elsewhere the square mark alone, in the platform colour.
fn item_image(frame: &Frame) -> Image<'static> {
    #[cfg(target_os = "macos")]
    {
        let (rgba, width) = menubar::render(frame);
        Image::new_owned(rgba, width, menubar::HEIGHT)
    }
    #[cfg(not(target_os = "macos"))]
    {
        crate::glyph::image(
            crate::glyph::Spec::platform(frame.icon, frame.attention).with_alpha(frame.mark_alpha),
        )
    }
}

/// Replace the item's image. On macOS `set_icon` alone draws the image as-is, leaving
/// black ink that vanishes on a dark menu bar, so it is set as a template in the same call.
fn set_image(tray: &tauri::tray::TrayIcon, frame: &Frame) {
    let _ = tray.set_icon_templated(Some(item_image(frame)));
}

/// What the item draws for these settings and numbers. Off macOS only the mark is
/// drawn, so the slots and numbers stay out of the frame (they would only cause
/// redraws of an unchanged image).
fn frame_for(settings: &AppSettings, readings: Readings, attention: bool) -> Frame {
    let (slots, readings) = if cfg!(target_os = "macos") {
        (settings.menu_bar(), readings)
    } else {
        (Vec::new(), Readings::default())
    };
    Frame {
        slots,
        readings,
        icon: settings.tray_icon,
        attention,
        mark_alpha: 1.0,
    }
}

/// How long a free-space reading is reused: the volume table is cheap to read but not
/// worth reading on every poll tick.
const DISK_READ_EVERY: Duration = Duration::from_secs(60);

/// Free bytes on the home volume, read at most once a minute (the last reading, even a
/// failed one, is reused in between). Only asked for while a Disk slot is on the bar.
fn home_free_bytes() -> Option<u64> {
    static LAST: Mutex<Option<(Instant, Option<u64>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, free)) = *last {
        if at.elapsed() < DISK_READ_EVERY {
            return free;
        }
    }
    let free = yardmaster_agents::paths::home()
        .and_then(|home| yardmaster_space::disk::disk_for(&home))
        .map(|d| d.available);
    *last = Some((Instant::now(), free));
    free
}

/// Free space under `low_gb` gigabytes (GiB, as the low-space notice counts) is a hot
/// reading: the mark gets its attention badge, like a plan limit near its end.
fn disk_hot(free: Option<u64>, low_gb: u16) -> bool {
    free.is_some_and(|f| f < u64::from(low_gb) * (1 << 30))
}

/// The numbers the menu-bar slots show, from one tick's rows and sessions plus the
/// shared limit readings and token count.
fn readings_from(rows: &[PortRow], agents: &AgentsPayload, shared: Option<&Shared>) -> Readings {
    let mut readings = Readings {
        running: agents.rows.len(),
        waiting: agents.waiting,
        ports: view::visible_count(rows),
        dev_ports: view::dev_count(rows),
        tokens_today: shared.and_then(Shared::tokens_today),
        ..Readings::default()
    };
    if let Some(shared) = shared {
        if cfg!(target_os = "macos")
            && shared
                .config()
                .app
                .menu_bar()
                .iter()
                .any(|s| s.module == MenuModule::Disk)
        {
            readings.free_bytes = home_free_bytes();
        }
        readings.set_limits(
            &shared.quota(),
            &shared.config().app.limits_windows_hidden,
            crate::poller::now_ms(),
        );
    }
    readings
}

/// The numbers the menu bar shows right now (for the Settings preview).
#[must_use]
pub fn current_readings(shared: &Shared) -> Readings {
    readings_from(&shared.rows(), &shared.agents(), Some(shared))
}

/// Longest label of a "waiting" menu item, in characters.
const WAITING_LABEL_CHARS: usize = 40;
/// Prefix of menu ids that focus a waiting session.
const MENU_FOCUS_PREFIX: &str = "focus:";

/// `name — waiting`, with the name cut so the whole label fits in `max` characters.
fn waiting_label(name: &str, max: usize) -> String {
    const SUFFIX: &str = " — waiting";
    let room = max.saturating_sub(SUFFIX.chars().count()).max(1);
    if name.chars().count() <= room {
        format!("{name}{SUFFIX}")
    } else {
        let cut: String = name.chars().take(room.saturating_sub(1)).collect();
        format!("{}…{SUFFIX}", cut.trim_end())
    }
}

/// What the native menu lists besides its fixed items; it is rebuilt when this changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct MenuContent {
    /// One line per tool, from [`limit_line`].
    limits: Vec<String>,
    /// Sessions waiting for the user: key and label.
    waiting: Vec<(String, String)>,
}

/// `Claude Code: 5-hour 13% (resets 16:00) · Weekly 12%`, or `Codex: no local data`.
fn limit_line(l: &Limits) -> String {
    let name = l.agent.label();
    if l.windows.is_empty() {
        if !l.hidden_windows.is_empty() {
            return format!("{name}: bars hidden");
        }
        return format!("{name}: no local data");
    }
    let windows: Vec<String> = l
        .windows
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let mut part = format!("{} {}%", w.label, w.percent);
            // The shortest window's reset is the one worth a glance.
            if i == 0 && !w.reset.is_empty() {
                let mut reset = w.reset.clone();
                if let Some(first) = reset.get_mut(..1) {
                    first.make_ascii_lowercase();
                }
                let _ = write!(part, " ({reset})");
            }
            part
        })
        .collect();
    format!("{name}: {}", windows.join(" · "))
}

/// The tray menu: each tool's limits, the fixed items, then the sessions waiting for
/// the user.
fn build_menu(
    app: &AppHandle,
    content: &MenuContent,
) -> tauri::Result<(Menu<tauri::Wry>, CheckMenuItem<tauri::Wry>)> {
    let open = MenuItem::with_id(app, MENU_OPEN, "Open Yardmaster", true, None::<&str>)?;
    let window = MenuItem::with_id(app, MENU_WINDOW, "Open Window…", true, None::<&str>)?;
    let rescan = MenuItem::with_id(app, MENU_RESCAN, "Rescan Now", true, Some("CmdOrCtrl+R"))?;
    let autostart_on = app.autolaunch().is_enabled().unwrap_or(false);
    let autostart = CheckMenuItem::with_id(
        app,
        MENU_AUTOSTART,
        "Launch at Login",
        true,
        autostart_on,
        None::<&str>,
    )?;
    let settings_item =
        MenuItem::with_id(app, MENU_SETTINGS, "Settings…", true, Some("CmdOrCtrl+,"))?;
    let quit = MenuItem::with_id(app, MENU_QUIT, "Quit Yardmaster", true, Some("CmdOrCtrl+Q"))?;
    let mut limits: Vec<MenuItem<tauri::Wry>> = Vec::new();
    for (i, line) in content.limits.iter().enumerate() {
        limits.push(MenuItem::with_id(
            app,
            format!("limit:{i}"),
            line,
            false,
            None::<&str>,
        )?);
    }
    let mut items: Vec<MenuItem<tauri::Wry>> = Vec::new();
    for (key, label) in &content.waiting {
        items.push(MenuItem::with_id(
            app,
            format!("{MENU_FOCUS_PREFIX}{key}"),
            label,
            true,
            None::<&str>,
        )?);
    }
    if items.is_empty() {
        items.push(MenuItem::with_id(
            app,
            "nothing-waiting",
            "Nothing waiting for you",
            false,
            None::<&str>,
        )?);
    }
    let sep_limits = PredefinedMenuItem::separator(app)?;
    let sep_top = PredefinedMenuItem::separator(app)?;
    let sep_waiting = PredefinedMenuItem::separator(app)?;
    let sep_bottom = PredefinedMenuItem::separator(app)?;
    let mut all: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = Vec::new();
    for item in &limits {
        all.push(item);
    }
    if !limits.is_empty() {
        all.push(&sep_limits);
    }
    all.extend([
        &open as &dyn tauri::menu::IsMenuItem<tauri::Wry>,
        &window,
        &rescan,
        &sep_top,
    ]);
    for item in &items {
        all.push(item);
    }
    all.push(&sep_waiting);
    all.push(&autostart);
    all.push(&settings_item);
    all.push(&sep_bottom);
    all.push(&quit);
    let menu = Menu::with_items(app, &all)?;
    Ok((menu, autostart))
}

/// Rebuild the menu when the limit lines or the set of waiting sessions changed.
fn sync_menu(app: &AppHandle, state: &TrayState, agents: &AgentsPayload, limits: &[Limits]) {
    let waiting: Vec<(String, String)> = agents
        .rows
        .iter()
        .filter(|r| r.display.status == LiveStatus::Waiting && r.display.can_focus)
        .map(|r| {
            let name = r.display.project.as_deref().unwrap_or(&r.display.title);
            (r.key.clone(), waiting_label(name, WAITING_LABEL_CHARS))
        })
        .collect();
    let content = MenuContent {
        limits: limits.iter().map(limit_line).collect(),
        waiting,
    };
    if *state.menu.lock().unwrap_or_else(PoisonError::into_inner) == content {
        return;
    }
    // The menu is built and installed under the rebuild lock, but that lock is taken last
    // and dropped before anything else: `set_menu` round-trips to the main thread, so
    // holding a lock across it would deadlock a future main-thread `refresh` that wants
    // the same one. Building outside the lock keeps the builder serial in
    // `build_menu`'s own order (`menu_rebuild` is still what stops two refreshes from
    // installing menus out of order).
    let rebuild = state
        .menu_rebuild
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if *state.menu.lock().unwrap_or_else(PoisonError::into_inner) == content {
        return;
    }
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let built = build_menu(app, &content);
    drop(rebuild);
    match built {
        Ok((menu, autostart)) => {
            if tray.set_menu(Some(menu)).is_ok() {
                *state
                    .autostart
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(autostart);
                *state.menu.lock().unwrap_or_else(PoisonError::into_inner) = content;
            }
        }
        Err(e) => eprintln!("yardmaster: tray menu: {e}"),
    }
}

/// Create the tray icon. Call once from `setup`.
///
/// # Errors
///
/// Returns the Tauri error when the icon or its menu cannot be created.
pub fn build(app: &AppHandle, settings: &AppSettings) -> tauri::Result<()> {
    let state = TrayState::default();
    let (menu, autostart) = build_menu(app, &MenuContent::default())?;
    *state
        .autostart
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(autostart);
    let frame = frame_for(settings, Readings::default(), false);
    // Drawn at runtime as a template image (alpha only); macOS tints it to the bar.
    let icon = item_image(&frame);
    *state.drawn.lock().unwrap_or_else(PoisonError::into_inner) = Some(frame);
    app.manage(state);

    TrayIconBuilder::with_id(TRAY_ID)
        .icon_templated(icon)
        .tooltip("Yardmaster")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| on_menu(app, &event))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = event
            {
                let app = tray.app_handle();
                if click_follows_blur() {
                    return;
                }
                if let Some(shared) = app.try_state::<std::sync::Arc<Shared>>() {
                    shared.set_anchor(rect);
                }
                toggle(app, Some(rect));
            }
        })
        .build(app)?;
    Ok(())
}

fn on_menu(app: &AppHandle, event: &MenuEvent) {
    match event.id().as_ref() {
        MENU_OPEN => show(app, None),
        MENU_WINDOW => {
            if let Err(e) = crate::dashboard::open(app, None) {
                eprintln!("yardmaster: main window: {e}");
            }
        }
        MENU_RESCAN => {
            if let Some(shared) = app.try_state::<std::sync::Arc<Shared>>() {
                shared.request_scan();
            }
        }
        MENU_AUTOSTART => {
            let manager = app.autolaunch();
            let result = if manager.is_enabled().unwrap_or(false) {
                manager.disable()
            } else {
                manager.enable()
            };
            if let Err(e) = result {
                eprintln!("yardmaster: launch at login: {e}");
            }
            // The check mark follows the real state; re-read it rather than trusting the toggle.
            sync_autostart(app);
        }
        MENU_SETTINGS => {
            show(app, None);
            let _ = app.emit(EVENT_NAVIGATE, serde_json::json!({ "view": "settings" }));
        }
        MENU_QUIT => app.exit(0),
        id => {
            if let Some(key) = id.strip_prefix(MENU_FOCUS_PREFIX) {
                focus_waiting(app, key.to_owned());
            }
        }
    }
}

/// Focus a waiting session's terminal off the main thread (it may run a script).
fn focus_waiting(app: &AppHandle, key: String) {
    let app = app.clone();
    let spawned = thread::Builder::new()
        .name("yardmaster-tray-focus".into())
        .spawn(move || {
            let Some(shared) = app.try_state::<std::sync::Arc<Shared>>() else {
                return;
            };
            if let Err(e) = crate::commands::focus_by_key(&shared, &key) {
                eprintln!("yardmaster: focus: {e}");
            }
        });
    if let Err(e) = spawned {
        eprintln!("yardmaster: focus: {e}");
    }
}

/// Sync the tray menu's "Launch at Login" checkbox with the real OS autostart state.
pub fn sync_autostart(app: &AppHandle) {
    if let Some(item) = autostart_item(app) {
        let _ = item.set_checked(app.autolaunch().is_enabled().unwrap_or(false));
    }
}

/// The "Launch at Login" check item of the current menu, kept in managed state because
/// Tauri's tray icon does not expose its menu for lookup.
fn autostart_item(app: &AppHandle) -> Option<CheckMenuItem<tauri::Wry>> {
    app.try_state::<TrayState>().and_then(|state| {
        state
            .autostart
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    })
}

/// `Yardmaster — 5 ports listening · 2 agents · 1 waiting`.
fn tooltip(listening: usize, noun: &str, agents: &[&str]) -> String {
    let mut out = format!("Yardmaster — {listening} {noun} listening");
    for part in agents.iter().filter(|p| !p.is_empty()) {
        out.push_str(" · ");
        out.push_str(part);
    }
    out
}

/// `Claude Code 5-hour 13 % · Codex 5-hour 0 %`: the shortest window of each tool's
/// reading, as used at `now_ms` (0 % once it has reset).
fn quota_summary(limits: &[AgentLimits], now_ms: u64) -> String {
    limits
        .iter()
        .filter_map(|l| {
            let w = l
                .limits
                .windows
                .iter()
                .min_by_key(|w| w.window_minutes.unwrap_or(u64::MAX))?;
            Some(format!(
                "{} {} {:.0} %",
                l.agent.label(),
                yardmaster_agents::usage::window_label(w.window_minutes),
                w.used_at(now_ms)
            ))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Update glyph, count, and tooltip from the latest rows. Safe to call from any thread;
/// the icon and title changes are marshalled to the main thread by Tauri.
pub fn refresh(
    app: &AppHandle,
    rows: &[PortRow],
    agents: &AgentsPayload,
    settings: &AppSettings,
    quota_hot: bool,
) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let shared = app.try_state::<std::sync::Arc<Shared>>();
    let shared = shared.as_deref().map(std::sync::Arc::as_ref);
    let readings = readings_from(rows, agents, shared);
    let listening = readings.ports;
    let noun = if listening == 1 { "port" } else { "ports" };
    let Some(state) = app.try_state::<TrayState>() else {
        return;
    };
    // macOS draws the slots into the image; elsewhere they are the label (Linux; Windows
    // has none).
    let title = if cfg!(target_os = "macos") {
        None
    } else {
        Some(menubar::text_line(&settings.menu_bar(), &readings)).filter(|t| !t.is_empty())
    };
    // A slower refresh that computed an older title must not win over a newer one, so
    // each refresh takes a ticket and only the newest ticket may write the item. The
    // lock is released before `set_title`, which round-trips to the main thread; holding
    // it across that call would deadlock a future main-thread `refresh`.
    let ticket = state.next_ticket();
    let title_changed = {
        let mut last = state
            .last_title
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let next = LastTitle::Set(title.clone());
        // An older refresh must not touch the cache either, or a newer one that computed
        // the same title as the cache would skip `set_title` and leave the older text up.
        if !state.is_newest(ticket) || *last == next {
            false
        } else {
            *last = next;
            true
        }
    };
    if title_changed {
        let _ = tray.set_title(title);
    }
    let quota_text = shared
        .map(|shared| quota_summary(&shared.quota(), crate::poller::now_ms()))
        .unwrap_or_default();
    let next_tooltip = fit_tooltip(tooltip(
        listening,
        noun,
        &[&agents.summary, &agents.leftover_summary, &quota_text],
    ));
    let tooltip_changed = {
        let mut last = state
            .last_tooltip
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !state.is_newest(ticket) || last.as_ref() == Some(&next_tooltip) {
            false
        } else {
            *last = Some(next_tooltip.clone());
            true
        }
    };
    if tooltip_changed {
        let _ = tray.set_tooltip(Some(next_tooltip));
    }
    let limits = crate::usage_view::without_hidden(
        shared.map(Shared::limits).unwrap_or_default(),
        &settings.limits_hidden,
    );
    sync_menu(app, &state, agents, &limits);
    let disk_low = settings
        .menu_bar()
        .iter()
        .any(|s| s.module == MenuModule::Disk)
        && disk_hot(readings.free_bytes, settings.low_space_gb);
    let attention = settings.tray_attention
        && (view::needs_attention(rows)
            || agents.waiting > 0
            || agents.sweepable > 0
            || quota_hot
            || disk_low);
    let want = frame_for(settings, readings, attention);
    let redraw = {
        let mut drawn = state.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = drawn.as_ref() != Some(&want);
        if changed {
            *drawn = Some(want.clone());
        }
        changed
    };
    if redraw {
        set_image(&tray, &want);
    }
    let previous = state
        .last_count
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .replace(listening);
    if settings.tray_pulse && previous.is_some_and(|p| p != listening) {
        pulse(app.clone());
    }
}

/// Clears `TrayState::pulsing` on drop, even if the pulse thread panics, the tray icon
/// disappears, or spawning fails.
struct PulseGuard(AppHandle);

impl Drop for PulseGuard {
    fn drop(&mut self) {
        if let Some(state) = self.0.try_state::<TrayState>() {
            state.pulsing.store(false, Ordering::Relaxed);
        }
    }
}

/// Fade the mark out and back twice, about half a second in total; the slots after it
/// stay put. Skipped while a pulse is already running.
fn pulse(app: AppHandle) {
    const FRAMES: [f32; 6] = [0.3, 0.65, 1.0, 0.3, 0.65, 1.0];
    const FRAME: Duration = Duration::from_millis(90);
    let already = app
        .try_state::<TrayState>()
        .is_none_or(|state| state.pulsing.swap(true, Ordering::Relaxed));
    if already {
        return;
    }
    let guard = PulseGuard(app.clone());
    let spawned = thread::Builder::new()
        .name("yardmaster-tray-pulse".into())
        .spawn(move || {
            let _guard = guard;
            if let (Some(tray), Some(state)) =
                (app.tray_by_id(TRAY_ID), app.try_state::<TrayState>())
            {
                for alpha in FRAMES {
                    // Re-read each frame so a redraw during the pulse is not undone.
                    let Some(frame) = state.drawn() else {
                        break;
                    };
                    let faded = Frame {
                        mark_alpha: alpha,
                        ..frame
                    };
                    set_image(&tray, &faded);
                    thread::sleep(FRAME);
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("yardmaster: tray pulse: {e}");
    }
}

/// Resize the popover to the configured size and, if it is showing, re-anchor it.
pub fn apply_size(app: &AppHandle, width: u16, height: u16) {
    let Some(window) = app.get_webview_window(WINDOW_LABEL) else {
        return;
    };
    let _ = window.set_size(LogicalSize::new(f64::from(width), f64::from(height)));
    if window.is_visible().unwrap_or(false) {
        show(app, None);
    }
}

/// Show the popover if hidden, hide it otherwise.
pub fn toggle(app: &AppHandle, anchor: Option<Rect>) {
    let Some(window) = app.get_webview_window(WINDOW_LABEL) else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        hide(app);
    } else {
        show(app, anchor);
    }
}

/// Show and focus the popover, positioned relative to the tray icon when known.
///
/// Without an anchor (menu item, global shortcut) the last clicked tray rect is reused;
/// before any click the popover opens at the top centre of the monitor under the cursor.
pub fn show(app: &AppHandle, anchor: Option<Rect>) {
    let Some(window) = app.get_webview_window(WINDOW_LABEL) else {
        return;
    };
    let shared = app.try_state::<std::sync::Arc<Shared>>();
    let anchor = anchor.or_else(|| shared.as_ref().and_then(|s| s.anchor()));
    let placed = match anchor {
        Some(rect) => position_for(app, &window, &rect),
        None => fallback_position(app, &window).map(|p| (p, None)),
    };
    if let Some((pos, arrow_x)) = placed {
        let _ = window.set_position(pos);
        let _ = app.emit(EVENT_ANCHOR, AnchorPayload { arrow_x });
    }
    #[cfg(target_os = "macos")]
    crate::popover_panel::show(app, &window);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window.show();
        let _ = window.set_focus();
    }
    if let Some(shared) = app.try_state::<std::sync::Arc<Shared>>() {
        shared.set_visible(true);
    }
}

/// Hide the popover and drop polling to the background cadence.
pub fn hide(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        let _ = window.hide();
    }
    if let Some(shared) = app.try_state::<std::sync::Arc<Shared>>() {
        shared.set_visible(false);
    }
}

/// Logical position that places the popover next to the icon on the icon's monitor,
/// plus the arrow offset inside the window (only when hanging below the icon).
fn position_for(
    app: &AppHandle,
    window: &WebviewWindow,
    rect: &Rect,
) -> Option<(LogicalPosition<f64>, Option<f64>)> {
    let monitor = monitor_containing(app, rect)?;
    let scale = monitor.scale_factor();

    let icon_pos = rect.position.to_logical::<f64>(scale);
    let icon_size = rect.size.to_logical::<f64>(scale);
    let icon = Box2 {
        x: icon_pos.x,
        y: icon_pos.y,
        w: icon_size.width,
        h: icon_size.height,
    };

    let work = monitor.work_area();
    let work_pos = work.position.to_logical::<f64>(scale);
    let work_size = work.size.to_logical::<f64>(scale);
    let work = Box2 {
        x: work_pos.x,
        y: work_pos.y,
        w: work_size.width,
        h: work_size.height,
    };

    let size = window.outer_size().ok()?.to_logical::<f64>(scale);
    let (x, y) = popover_origin(icon, (size.width, size.height), work);
    let below = y > icon.y;
    let arrow_x = below.then(|| (icon.x + icon.w / 2.0 - x).clamp(16.0, size.width - 16.0));
    Some((LogicalPosition::new(x, y), arrow_x))
}

/// Top centre of the monitor under the cursor (or the primary one).
fn fallback_position(app: &AppHandle, window: &WebviewWindow) -> Option<LogicalPosition<f64>> {
    let cursor = app.cursor_position().ok();
    let monitors = app.available_monitors().ok()?;
    let monitor = cursor
        .and_then(|c| {
            monitors.into_iter().find(|m| {
                let p = m.position();
                let s = m.size();
                c.x >= f64::from(p.x)
                    && c.x < f64::from(p.x) + f64::from(s.width)
                    && c.y >= f64::from(p.y)
                    && c.y < f64::from(p.y) + f64::from(s.height)
            })
        })
        .or_else(|| app.primary_monitor().ok().flatten())?;
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    let work_pos = work.position.to_logical::<f64>(scale);
    let work_size = work.size.to_logical::<f64>(scale);
    let size = window.outer_size().ok()?.to_logical::<f64>(scale);
    let x = work_pos.x + (work_size.width - size.width) / 2.0;
    let y = work_pos.y + MARGIN;
    Some(LogicalPosition::new(x, y))
}

/// Monitor whose physical bounds contain the centre of the tray icon.
fn monitor_containing(app: &AppHandle, rect: &Rect) -> Option<Monitor> {
    let monitors = app.available_monitors().ok()?;
    // Physical centre; tray rects are reported in physical pixels with a top-left origin.
    let (cx, cy) = match (rect.position, rect.size) {
        (tauri::Position::Physical(p), tauri::Size::Physical(s)) => (
            f64::from(p.x) + f64::from(s.width) / 2.0,
            f64::from(p.y) + f64::from(s.height) / 2.0,
        ),
        (pos, size) => {
            // Logical variants: convert with the primary monitor's scale as a best effort.
            let scale = app
                .primary_monitor()
                .ok()
                .flatten()
                .map_or(1.0, |m| m.scale_factor());
            let p = pos.to_physical::<f64>(scale);
            let s = size.to_physical::<f64>(scale);
            (p.x + s.width / 2.0, p.y + s.height / 2.0)
        }
    };
    monitors
        .into_iter()
        .find(|m| {
            let p = m.position();
            let s = m.size();
            let x0 = f64::from(p.x);
            let y0 = f64::from(p.y);
            cx >= x0 && cx < x0 + f64::from(s.width) && cy >= y0 && cy < y0 + f64::from(s.height)
        })
        .or_else(|| app.primary_monitor().ok().flatten())
}

/// Axis-aligned box in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Box2 {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Top-left corner for a popover of `size` anchored to `icon`, kept inside `work`.
///
/// Prefers hanging below the icon (macOS menu bar); flips above when the icon sits in the
/// lower half of the work area (Windows / Linux bottom panels).
fn popover_origin(icon: Box2, size: (f64, f64), work: Box2) -> (f64, f64) {
    let (w, h) = size;
    let min_x = work.x + MARGIN;
    let max_x = (work.x + work.w - w - MARGIN).max(min_x);
    let x = (icon.x + icon.w / 2.0 - w / 2.0).clamp(min_x, max_x);

    let icon_center_y = icon.y + icon.h / 2.0;
    let below = icon.y + icon.h + GAP;
    let above = icon.y - h - GAP;
    let min_y = work.y + MARGIN;
    let max_y = (work.y + work.h - h - MARGIN).max(min_y);
    let y = if icon_center_y < work.y + work.h / 2.0 {
        below
    } else {
        above
    };
    (x, y.clamp(min_y, max_y))
}

#[cfg(test)]
mod tests {
    // The expected values are small integers in f64; exact comparison is intended.
    #![allow(clippy::float_cmp)]

    use super::*;

    #[test]
    fn free_space_under_the_limit_is_hot() {
        const GIB: u64 = 1 << 30;
        assert!(!disk_hot(None, 15));
        assert!(disk_hot(Some(15 * GIB - 1), 15));
        assert!(!disk_hot(Some(15 * GIB), 15));
        assert!(!disk_hot(Some(212 * GIB), 15));
    }

    const WORK: Box2 = Box2 {
        x: 0.0,
        y: 25.0,
        w: 1440.0,
        h: 875.0,
    };

    #[test]
    fn limit_lines_name_each_window_or_the_missing_data() {
        use yardmaster_agents::{RateLimits, RateWindow};
        use yardmaster_core::Agent;
        let window = |used_percent, window_minutes| RateWindow {
            used_percent,
            window_minutes: Some(window_minutes),
            resets_at_ms: None,
            scope: None,
        };
        let codex = AgentLimits {
            agent: Agent::Codex,
            limits: RateLimits {
                at_ms: 0,
                plan: Some("plus".into()),
                windows: vec![window(44.2, 300), window(12.0, 10_080)],
                source: None,
                resets: None,
            },
        };
        let all = crate::usage_view::live_limits(
            &[codex],
            &[],
            0,
            crate::usage_view::Display::default(),
            None,
            None,
        );
        let lines: Vec<String> = all.iter().map(limit_line).collect();
        assert_eq!(
            lines,
            [
                "Claude Code: no local data",
                "Codex: 5-hour 44% · Weekly 12%"
            ]
        );
    }

    #[test]
    fn waiting_labels_are_cut_to_fit() {
        assert_eq!(waiting_label("web", 40), "web — waiting");
        let long = "a-very-long-project-name-that-keeps-going-and-going";
        let label = waiting_label(long, 40);
        assert!(label.chars().count() <= 40, "{label}");
        assert!(label.ends_with("… — waiting"));
    }

    #[test]
    fn hangs_below_a_menu_bar_icon_centred() {
        let icon = Box2 {
            x: 1200.0,
            y: 0.0,
            w: 40.0,
            h: 24.0,
        };
        let (x, y) = popover_origin(icon, (400.0, 520.0), WORK);
        assert_eq!(x, 1020.0);
        assert_eq!(y, 25.0 + MARGIN); // clamped to the work area top, just under the bar
    }

    #[test]
    fn clamps_to_the_right_edge() {
        let icon = Box2 {
            x: 1420.0,
            y: 0.0,
            w: 20.0,
            h: 24.0,
        };
        let (x, _) = popover_origin(icon, (400.0, 520.0), WORK);
        assert_eq!(x, 1440.0 - 400.0 - MARGIN);
    }

    #[test]
    fn flips_above_a_bottom_taskbar_icon() {
        let work = Box2 {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1040.0,
        };
        let icon = Box2 {
            x: 1800.0,
            y: 1044.0,
            w: 24.0,
            h: 24.0,
        };
        let (_, y) = popover_origin(icon, (400.0, 520.0), work);
        assert_eq!(y, 1040.0 - 520.0 - MARGIN);
    }

    #[test]
    fn secondary_monitor_offset_is_respected() {
        let work = Box2 {
            x: 1440.0,
            y: 25.0,
            w: 1920.0,
            h: 1055.0,
        };
        let icon = Box2 {
            x: 1500.0,
            y: 0.0,
            w: 24.0,
            h: 24.0,
        };
        let (x, _) = popover_origin(icon, (400.0, 520.0), work);
        assert_eq!(x, 1448.0);
    }

    #[test]
    fn tooltip_fits_windows_limit_on_a_char_boundary() {
        let long = "é".repeat(300);
        let fit = fit_tooltip(long.clone());
        if cfg!(windows) {
            assert_eq!(fit.chars().count(), 127);
        } else {
            assert_eq!(fit, long);
        }
        assert_eq!(fit_tooltip("short".to_owned()), "short");
    }
}
