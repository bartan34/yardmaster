//! The popover as an `NSPanel` (macOS only).
//!
//! macOS shows a plain `NSWindow` over another app's full-screen space only sometimes; a
//! non-activating panel marked as a full-screen auxiliary always joins it, takes keyboard
//! input there, and leaves the other app active. No panel event handler is set: that would
//! replace the window delegate Tauri's own window events (hide on blur) come from.

use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_nspanel::{CollectionBehavior, ManagerExt, PanelLevel, StyleMask, WebviewWindowExt};

use crate::tray::WINDOW_LABEL;

/// The panel class alone, so what the macro generates needs no docs of ours.
mod class {
    #![allow(missing_docs, clippy::pedantic)] // macro-generated code

    tauri_nspanel::tauri_panel! {
        panel!(PopoverPanel {
            config: {
                can_become_key_window: true,
                can_become_main_window: false,
                is_floating_panel: true,
                hides_on_deactivate: false
            }
        })
    }
}

/// Turn the popover window into a panel. Call once, from setup (the main thread).
///
/// # Errors
///
/// Returns the error when the window is missing or `AppKit` refuses the panel style.
pub fn install(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    app.plugin(tauri_nspanel::init())?;
    let window = app
        .get_webview_window(WINDOW_LABEL)
        .ok_or("the popover window is missing")?;
    let panel = window.to_panel::<class::PopoverPanel>()?;
    panel.set_level(PanelLevel::Floating.value());
    panel.set_style_mask(
        StyleMask::from_raw(panel.as_panel().styleMask())
            .nonactivating_panel()
            .into(),
    )?;
    panel.set_collection_behavior(
        CollectionBehavior::new()
            .can_join_all_spaces()
            .full_screen_auxiliary()
            .into(),
    );
    Ok(())
}

/// Show the popover and give it the keyboard without activating Yardmaster, which could
/// switch away from the full-screen space. Falls back to the plain window when
/// [`install`] failed.
pub fn show(app: &AppHandle, window: &WebviewWindow) {
    let handle = app.clone();
    let plain = window.clone();
    let shown = app.run_on_main_thread(move || {
        if let Ok(panel) = handle.get_webview_panel(WINDOW_LABEL) {
            // Not `show_and_make_key`: it takes the focus off the WebView, and AppKit then
            // puts it, ring included, on the first button.
            panel.show();
            panel.make_key_window();
        } else {
            let _ = plain.show();
            let _ = plain.set_focus();
        }
    });
    if let Err(e) = shown {
        eprintln!("yardmaster: show the popover: {e}");
    }
}
