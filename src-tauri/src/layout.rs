//! The layout editor: a borderless, see-through window covering the recorded
//! monitor, so the camera box is arranged on top of the live screen at its real
//! size. The main window hides while it's open and comes back on Settings.

use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

use crate::recorder::monitors;
use crate::settings::SettingsStore;
use crate::window;

const LABEL: &str = "layout";

pub fn open(app: &AppHandle) -> Result<(), String> {
    let wanted = app.state::<SettingsStore>().get().monitor;
    let (_, mons) = monitors::enumerate();
    let mon = monitors::resolve(&mons, &wanted).ok_or("No display found")?.clone();

    let win = match app.get_webview_window(LABEL) {
        Some(w) => w,
        None => WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("layout.html".into()))
            .title("Arrange recording")
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .resizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible(false)
            .drag_and_drop(false)
            .build()
            .map_err(|e| e.to_string())?,
    };
    // Move onto the recorded display, then go fullscreen there: the window
    // then lines up exactly with what gets recorded. (Setting the size alone
    // came out ~1% too big: Windows adds the invisible resize border.)
    let _ = win.set_fullscreen(false);
    let _ = win.set_position(PhysicalPosition::new(mon.x + 40, mon.y + 40));
    let _ = win.set_size(PhysicalSize::new(mon.width / 2, mon.height / 2));
    let _ = win.set_fullscreen(true);
    window::set_window_icons(&win);
    window::hide_main(app);
    let _ = win.show();
    let _ = win.set_focus();
    log::info!("layout editor open on {} ({}x{})", mon.id, mon.width, mon.height);
    Ok(())
}

pub fn close(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        // Destroyed rather than hidden: it's opened rarely, and a live WebView
        // costs ~30 MB.
        let _ = w.destroy();
    }
    window::show_main(app);
}
