//! The main window: a normal, resizable, decorated window with a sidebar (Now, Reclaim,
//! History, Settings). Created on demand and destroyed on close, so the app costs
//! nothing extra while only the tray is in use.
//!
//! On macOS the app runs as an accessory (no Dock icon, no app switcher entry). While
//! the main window exists it switches to a regular app so the window can be found with
//! ⌘-Tab and the Dock, and back to accessory when the window closes.

#[cfg(target_os = "macos")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, Window, WindowEvent};

use crate::poller::Shared;
use crate::tray;

/// Window label; the frontend renders the dashboard when it runs in this window.
pub const WINDOW_LABEL: &str = "dashboard";

/// Event asking an open dashboard to switch tab, payload a [`TabRequest`]:
/// `{ "tab": "history" }`, or `{ "tab": "reclaim", "focus": { "target": "npm" } }`.
pub const EVENT_TAB: &str = "dashboard://tab";

/// Tabs the frontend knows. Anything else is ignored rather than forwarded.
const TABS: [&str; 7] = [
    "now", "reclaim", "history", "usage", "config", "hygiene", "settings",
];

const DEFAULT_SIZE: (f64, f64) = (1040.0, 700.0);
const MIN_SIZE: (f64, f64) = (760.0, 480.0);
/// How long the first launch waits before it asks for the focus again, and how often it
/// asks (a minute in all: the first permission prompt can stay up that long).
#[cfg(target_os = "macos")]
const FIRST_FOCUS_DELAY: std::time::Duration = std::time::Duration::from_millis(500);
#[cfg(target_os = "macos")]
const FIRST_FOCUS_TRIES: u32 = 120;

/// The Reclaim page a request opens: a catalog target's page, or the overview when
/// `target` is `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReclaimFocus {
    /// A catalog target id (`npm`, `xcode-derived-data`).
    pub target: Option<String>,
}

/// A tab to switch to and, for Reclaim, the page to show there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TabRequest {
    /// One of the known tabs.
    pub tab: &'static str,
    /// Set only for `reclaim`; without it the view keeps its page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<ReclaimFocus>,
    /// The app's first launch: the window says where Yardmaster lives once it closes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub welcome: bool,
}

/// Tab requested before the window's WebView was ready to listen for [`EVENT_TAB`].
#[derive(Debug, Default)]
pub struct PendingTab(Mutex<Option<TabRequest>>);

impl PendingTab {
    /// Take the pending request, leaving none.
    pub fn take(&self) -> Option<TabRequest> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    fn set(&self, request: Option<TabRequest>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = request;
    }
}

/// `tab` if the frontend knows it.
#[must_use]
pub fn known_tab(tab: Option<&str>) -> Option<&'static str> {
    let tab = tab?;
    TABS.iter().copied().find(|t| *t == tab)
}

/// The request for Reclaim on `target`'s page when `known` (the catalog's target ids)
/// lists it, else on the overview. Anything else the caller passes never reaches the
/// WebView.
#[must_use]
pub fn reclaim_request(target: Option<&str>, known: &[&str]) -> TabRequest {
    let target = target.filter(|t| known.contains(t)).map(str::to_owned);
    TabRequest {
        tab: "reclaim",
        focus: Some(ReclaimFocus { target }),
        welcome: false,
    }
}

/// Show the main window (creating it if needed), focus it, and switch to `tab` when
/// given. Hides the popover: the window takes over.
///
/// # Errors
///
/// Returns the Tauri error when the window cannot be created or shown.
pub fn open(app: &AppHandle, tab: Option<&str>) -> tauri::Result<()> {
    let request = known_tab(tab).map(|tab| TabRequest {
        tab,
        focus: None,
        welcome: false,
    });
    open_with(app, request)
}

/// Open the main window on the app's first launch. A new tray icon alone is easy to
/// miss, and looks as if nothing had started.
///
/// # Errors
///
/// Returns the Tauri error when the window cannot be created or shown.
pub fn open_welcome(app: &AppHandle) -> tauri::Result<()> {
    let request = TabRequest {
        tab: "now",
        focus: None,
        welcome: true,
    };
    open_with(app, Some(request))?;
    #[cfg(target_os = "macos")]
    focus_once_regular(app);
    Ok(())
}

/// macOS launches an app without a Dock icon behind the others, and ignores a request to
/// come forward until the switch to a regular app has settled, or while a permission
/// prompt is up. Ask again until the window has the focus once, or the first window stays
/// behind other windows or on another space.
#[cfg(target_os = "macos")]
fn focus_once_regular(app: &AppHandle) {
    let Some(window) = app.get_webview_window(WINDOW_LABEL) else {
        return;
    };
    // Kept by the event: a look every half second misses a user who switches away in
    // between, and would pull them back.
    let focused = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&focused);
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Focused(true)) {
            seen.store(true, Ordering::Relaxed);
        }
    });
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("yardmaster-first-focus".into())
        .spawn(move || {
            for _ in 0..FIRST_FOCUS_TRIES {
                std::thread::sleep(FIRST_FOCUS_DELAY);
                // The window is gone when the user closed it already.
                let Some(window) = app.get_webview_window(WINDOW_LABEL) else {
                    return;
                };
                if focused.load(Ordering::Relaxed) || window.is_focused().unwrap_or(false) {
                    return;
                }
                if let Err(e) = window.set_focus() {
                    eprintln!("yardmaster: main window: {e}");
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("yardmaster: main window: {e}");
    }
}

/// [`open`] with a checked request ([`reclaim_request`] for a Reclaim page). A Reclaim
/// notification's click lands here.
///
/// # Errors
///
/// Returns the Tauri error when the window cannot be created or shown.
pub fn open_with(app: &AppHandle, tab: Option<TabRequest>) -> tauri::Result<()> {
    tray::hide(app);
    // Before the window shows: a menu-bar app's window sticks to another app's full-screen
    // space, while becoming a regular app switches to the desktop, away from it.
    set_regular_app(app, true);
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        let _ = window.unminimize();
        window.show()?;
        window.set_focus()?;
        if let Some(tab) = tab {
            // Pending too: a window made a moment ago is not listening yet. A leftover is
            // harmless, the next window sets its own.
            if let Some(pending) = app.try_state::<PendingTab>() {
                pending.set(Some(tab.clone()));
            }
            app.emit_to(WINDOW_LABEL, EVENT_TAB, tab)?;
        }
    } else {
        if let Some(pending) = app.try_state::<PendingTab>() {
            pending.set(tab);
        }
        let built =
            WebviewWindowBuilder::new(app, WINDOW_LABEL, WebviewUrl::App("index.html".into()))
                .title("Yardmaster")
                .inner_size(DEFAULT_SIZE.0, DEFAULT_SIZE.1)
                .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
                .resizable(true)
                .center()
                .focused(true)
                .build();
        if let Err(e) = built {
            set_regular_app(app, false);
            return Err(e);
        }
        crate::lifecycle::record("main window opened");
    }
    if let Some(shared) = app.try_state::<Arc<Shared>>() {
        shared.set_dashboard_open(true);
        shared.opened();
    }
    Ok(())
}

/// Window events for the main window. Returns `true` when `window` is the main window
/// (so the caller skips its popover handling).
pub fn on_window_event(window: &Window, event: &WindowEvent) -> bool {
    if window.label() != WINDOW_LABEL {
        return false;
    }
    if let WindowEvent::Destroyed = event {
        crate::lifecycle::record("main window closed");
        let app = window.app_handle();
        set_regular_app(app, false);
        if let Some(shared) = app.try_state::<Arc<Shared>>() {
            shared.set_dashboard_open(false);
        }
    }
    true
}

#[cfg(target_os = "macos")]
fn set_regular_app(app: &AppHandle, regular: bool) {
    let policy = if regular {
        tauri::ActivationPolicy::Regular
    } else {
        tauri::ActivationPolicy::Accessory
    };
    if let Err(e) = app.set_activation_policy(policy) {
        eprintln!("yardmaster: activation policy: {e}");
    }
}

/// Windows and Linux show every decorated window in the taskbar already.
#[cfg(not(target_os = "macos"))]
fn set_regular_app(_app: &AppHandle, _regular: bool) {}

#[cfg(test)]
mod tests {
    use super::{known_tab, reclaim_request, ReclaimFocus, TabRequest};

    #[test]
    fn a_reclaim_request_keeps_only_a_catalog_target() {
        let known = ["npm", "simulator-devices"];
        let focus = |r: TabRequest| r.focus.and_then(|f| f.target);
        assert_eq!(
            focus(reclaim_request(Some("simulator-devices"), &known)),
            Some("simulator-devices".to_owned())
        );
        assert_eq!(focus(reclaim_request(Some("../etc"), &known)), None);
        assert_eq!(focus(reclaim_request(None, &known)), None);
        let overview = reclaim_request(Some("bogus"), &known);
        assert_eq!(overview.tab, "reclaim");
        assert_eq!(overview.focus, Some(ReclaimFocus { target: None }));
        assert_eq!(
            serde_json::to_value(reclaim_request(Some("npm"), &known)).unwrap(),
            serde_json::json!({ "tab": "reclaim", "focus": { "target": "npm" } })
        );
        assert_eq!(
            serde_json::to_value(TabRequest {
                tab: "history",
                focus: None,
                welcome: false
            })
            .unwrap(),
            serde_json::json!({ "tab": "history" })
        );
        assert_eq!(
            serde_json::to_value(TabRequest {
                tab: "now",
                focus: None,
                welcome: true
            })
            .unwrap(),
            serde_json::json!({ "tab": "now", "welcome": true })
        );
    }

    #[test]
    fn only_known_tabs_pass() {
        assert_eq!(known_tab(Some("history")), Some("history"));
        assert_eq!(known_tab(Some("usage")), Some("usage"));
        assert_eq!(known_tab(Some("config")), Some("config"));
        assert_eq!(known_tab(Some("hygiene")), Some("hygiene"));
        assert_eq!(known_tab(Some("bogus")), None);
        assert_eq!(known_tab(None), None);
    }
}
