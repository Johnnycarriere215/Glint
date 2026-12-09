//! Save notices as desktop notifications (`notify-send`): on Wayland an app
//! can't place its own always-on-top toast window, and the notification
//! daemon already shows things where the user expects them.

use tauri::{AppHandle, Manager};

use crate::library::{ClipInfo, Library};
use crate::settings::SettingsStore;
use crate::util;

fn notify(app: &AppHandle, title: &str, body: &str, icon: Option<String>) {
    if !app.state::<SettingsStore>().get().show_toast {
        return;
    }
    let mut args: Vec<String> = vec!["--app-name=Glint".into(), "--expire-time=4000".into()];
    args.push(format!("--icon={}", icon.unwrap_or_else(|| "glint".into())));
    args.push(title.into());
    if !body.is_empty() {
        args.push(body.into());
    }
    util::spawn_detached("notify-send", &args);
}

pub fn hide(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("toast") {
        let _ = w.hide();
    }
}

pub fn show_saved(app: &AppHandle, clip: &ClipInfo) {
    let thumb = app.state::<Library>().thumbnail(std::path::Path::new(&clip.path)).ok();
    let secs = clip.duration.round() as u64;
    notify(
        app,
        "Clip saved",
        &format!("{} · {}s", clip.name, secs),
        thumb.map(|p| p.to_string_lossy().into_owned()),
    );
}

pub fn show_message(app: &AppHandle, title: &str, subtitle: &str) {
    notify(app, title, subtitle, None);
}
