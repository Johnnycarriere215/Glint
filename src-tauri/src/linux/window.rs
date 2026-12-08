//! Main window show/hide and theme on Linux (no Mica/acrylic: plain window).

use tauri::{AppHandle, Emitter, Manager};

use crate::settings::SettingsStore;
use crate::util;

pub fn resolved_dark(app: &AppHandle) -> bool {
    match app.state::<SettingsStore>().get().theme.as_str() {
        "dark" => true,
        "light" => false,
        _ => util::system_dark_mode(),
    }
}

pub fn apply_theme(app: &AppHandle) {
    let dark = resolved_dark(app);
    let _ = app.emit("theme", if dark { "dark" } else { "light" });
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        let _ = app.emit("window-visibility", true);
    }
}

pub fn hide_main(app: &AppHandle) {
    log::debug!("hiding the main window");
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
        let _ = app.emit("window-visibility", false);
    }
}
