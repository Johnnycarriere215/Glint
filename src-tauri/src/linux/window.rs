//! Main window show/hide and theme on Linux (no Mica/acrylic: plain window).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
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

/// How long the window may sit hidden in the tray before its WebView is freed.
/// The page (~150-300 MB of WebKit memory) is rebuilt in well under a second when
/// the window is shown again; recording, hotkeys, the tray and toasts never need it.
/// (GLINT_RELEASE_AFTER=<seconds> overrides it, for testing.)
fn release_after() -> Duration {
    let secs = std::env::var("GLINT_RELEASE_AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
    Duration::from_secs(secs)
}

/// Bumped on every show/hide, so a pending release can tell it's stale.
static VISIBILITY: AtomicU64 = AtomicU64::new(0);
/// A page to open when the window is rebuilt (the "navigate" event would be missed).
static PENDING_ROUTE: Mutex<Option<String>> = Mutex::new(None);

/// The page the rebuilt window should open, once.
pub fn take_pending_route() -> Option<String> {
    PENDING_ROUTE.lock().take()
}

/// Shows the main window at launch. Its page is still loading, so `route` waits for it.
pub fn show_main_at_start(app: &AppHandle, route: Option<String>) {
    *PENDING_ROUTE.lock() = route;
    show_main(app);
}

/// Shows the main window, rebuilding it if its WebView was released. `route` opens a page.
pub fn show_main_at(app: &AppHandle, route: Option<String>) {
    VISIBILITY.fetch_add(1, Ordering::AcqRel);
    let w = match app.get_webview_window("main") {
        Some(w) => {
            if let Some(r) = route {
                let _ = app.emit("navigate", r);
            }
            w
        }
        None => {
            *PENDING_ROUTE.lock() = route;
            match rebuild(app) {
                Some(w) => w,
                None => return,
            }
        }
    };
    // Wayland compositors may ignore a focus request, leaving a window that's open on another
    // workspace there. Mapping it again brings it to the workspace the user is on.
    if w.is_visible().unwrap_or(false) && !w.is_focused().unwrap_or(true) {
        let _ = w.hide();
    }
    let _ = w.unminimize();
    let _ = w.show();
    let _ = w.set_focus();
    let _ = app.emit("window-visibility", true);
}

pub fn show_main(app: &AppHandle) {
    show_main_at(app, None);
}

fn rebuild(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    let cfg = app.config().app.windows.iter().find(|w| w.label == "main")?.clone();
    log::debug!("rebuilding the main window");
    match tauri::WebviewWindowBuilder::from_config(app, &cfg).and_then(|b| b.build()) {
        Ok(w) => Some(w),
        Err(e) => {
            log::warn!("couldn't rebuild the main window: {e}");
            None
        }
    }
}

pub fn hide_main(app: &AppHandle) {
    log::debug!("hiding the main window");
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
        let _ = app.emit("window-visibility", false);
    }
    release_later(app, release_after());
}

/// Frees the hidden window's WebView after `after`, unless it's shown again first.
pub fn release_later(app: &AppHandle, after: Duration) {
    let gen = VISIBILITY.fetch_add(1, Ordering::AcqRel) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(after);
        if VISIBILITY.load(Ordering::Acquire) != gen {
            return;
        }
        if let Some(w) = app.get_webview_window("main") {
            if w.is_visible().unwrap_or(true) {
                return;
            }
            log::info!("releasing the hidden window's WebView to save memory");
            let _ = w.destroy();
        }
    });
}
