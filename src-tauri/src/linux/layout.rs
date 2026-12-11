//! The layout editor on Linux: the same OBS-style window as on Windows (the UI
//! is shared), fed differently.
//!
//! - The screen picture is one snapshot (`grim`), taken after Glint's own window
//!   hides and before the editor shows. Wayland has no way to keep a window out
//!   of a capture, so a live picture would show the editor inside itself.
//! - The camera picture is live: the editor borrows the camera from the replay
//!   buffer while it's open (see `camera.rs`) and gives it back on close, with
//!   the new placement.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::camera::{self, Camera};
use crate::recorder::{monitors, Recorder};
use crate::settings::SettingsStore;
use crate::window;

const LABEL: &str = "layout";

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LayoutInfo {
    /// The recorded display, in physical pixels.
    pub width: u32,
    pub height: u32,
    pub name: String,
}

#[derive(Default)]
struct Inner {
    jpeg: Vec<u8>,
    info: Option<LayoutInfo>,
}

/// The editor's screen picture (managed state).
#[derive(Default, Clone)]
pub struct ScreenPreview(Arc<Mutex<Inner>>);

impl ScreenPreview {
    pub fn frame(&self) -> Vec<u8> {
        self.0.lock().jpeg.clone()
    }

    pub fn info(&self) -> Option<LayoutInfo> {
        self.0.lock().info.clone()
    }

    fn clear(&self) {
        *self.0.lock() = Inner::default();
    }
}

/// A half-size JPEG of the display, or nothing if `grim` can't take one.
fn snapshot(output: &str) -> Vec<u8> {
    std::process::Command::new("grim")
        .args(["-o", output, "-t", "jpeg", "-q", "85", "-s", "0.5", "-"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| o.stdout)
        .unwrap_or_default()
}

pub fn open(app: &AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    let s = app.state::<SettingsStore>().get();
    let (_, mons) = monitors::enumerate();
    let mon = monitors::resolve(&mons, &s.monitor).ok_or("No display found")?.clone();

    // Borrow the camera for the live preview (unless a stream or recording has it).
    let cam = app.state::<Camera>();
    cam.set_editing(true);
    app.state::<Arc<Recorder>>().apply();
    if !cam.streaming() && !cam.recording() {
        if let Some(dev) = camera::device(&s, &camera::list()) {
            cam.start_preview(&dev.id);
        }
    }

    // Glint's window out of the way, then the picture.
    window::hide_main(app);
    std::thread::sleep(Duration::from_millis(350));
    let jpeg = snapshot(&mon.id);
    *app.state::<ScreenPreview>().0.lock() =
        Inner { jpeg, info: Some(LayoutInfo { width: mon.width, height: mon.height, name: mon.name.clone() }) };

    let win = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("layout.html".into()))
        .title("Arrange recording")
        .inner_size(1280.0, 800.0)
        .min_inner_size(640.0, 480.0)
        .center()
        .decorations(false)
        .resizable(true)
        .visible(false)
        .disable_drag_drop_handler()
        .build()
        .map_err(|e| {
            finish(app);
            e.to_string()
        })?;
    let a2 = app.clone();
    win.on_window_event(move |e| {
        if let WindowEvent::Destroyed = e {
            finish(&a2);
        }
    });
    let _ = win.show();
    let _ = win.set_focus();
    log::info!("layout editor open for {} ({}x{})", mon.id, mon.width, mon.height);
    Ok(())
}

/// Shows another camera in the editor's preview (the choice is saved with the layout).
pub fn preview_camera(app: &AppHandle, device: &str) {
    let cam = app.state::<Camera>();
    if cam.streaming() || cam.recording() {
        return;
    }
    let mut s = app.state::<SettingsStore>().get();
    s.webcam_device = device.to_string();
    match camera::device(&s, &camera::list()) {
        Some(dev) => cam.start_preview(&dev.id),
        None => cam.stop_preview(),
    }
}

/// Hands the camera back to the replay buffer (with the saved placement).
fn finish(app: &AppHandle) {
    let cam = app.state::<Camera>();
    cam.stop_preview();
    cam.set_editing(false);
    app.state::<ScreenPreview>().clear();
    app.state::<Arc<Recorder>>().apply();
}

pub fn close(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        // Destroyed rather than hidden: it's opened rarely, and a live WebView is heavy.
        let _ = w.destroy();
    }
    finish(app);
    window::show_main(app);
}
