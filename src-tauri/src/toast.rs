//! The save toast: a small always-on-top window, bottom-right, that never
//! takes focus (WS_EX_NOACTIVATE + SW_SHOWNOACTIVATE). The window is created
//! once at startup and only shown/hidden.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW,
    GWL_EXSTYLE, HWND_TOPMOST, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

use crate::library::ClipInfo;
use crate::settings::SettingsStore;
use crate::util;

const W: f64 = 384.0;
const H: f64 = 112.0;

static TOAST_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ToastPayload {
    pub id: u64,
    pub kind: &'static str,
    pub title: String,
    pub subtitle: String,
    pub path: Option<String>,
    pub thumb: Option<String>,
    /// Theme and accent, so the toast window needs no bootstrap round-trip.
    pub dark: bool,
    pub accent: String,
}

fn hwnd(app: &AppHandle) -> Option<HWND> {
    app.get_webview_window("toast")?.hwnd().ok()
}

pub fn init(app: &AppHandle) {
    // The toast is a tiny page: keep its WebView on the low memory target. It is
    // never suspended, so it can appear the instant a clip is saved.
    if let Some(w) = app.get_webview_window("toast") {
        crate::window::set_webview_active(&w, false, false);
    }
    if let Some(h) = hwnd(app) {
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(
                h,
                GWL_EXSTYLE,
                ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0) as isize,
            );
        }
    }
}

fn place(app: &AppHandle) {
    let Some(win) = app.get_webview_window("toast") else { return };
    let scale = win
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(1.0);
    let mut wa = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut wa as *mut RECT as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    if !ok {
        return;
    }
    let w = (W * scale).round() as i32;
    let h = (H * scale).round() as i32;
    let margin = (8.0 * scale).round() as i32;
    let _ = win.set_size(PhysicalSize::new(w as u32, h as u32));
    let _ = win.set_position(PhysicalPosition::new(wa.right - w - margin, wa.bottom - h - margin));
}

fn show(app: &AppHandle, mut payload: ToastPayload) {
    let settings = app.state::<SettingsStore>().get();
    payload.dark = crate::window::resolved_dark(app);
    payload.accent = settings.accent.clone();
    if !settings.show_toast {
        return;
    }
    if util::exclusive_fullscreen_running() {
        log::info!("exclusive fullscreen app running; toast skipped");
        return;
    }
    place(app);
    let id = payload.id;
    let _ = app.emit_to("toast", "toast", &payload);
    if let Some(h) = hwnd(app) {
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                h,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
    // Safety net in case the toast page never reports it finished.
    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(6000));
        if TOAST_SEQ.load(Ordering::SeqCst) == id + 1 {
            hide(&app2);
        }
    });
}

pub fn hide(app: &AppHandle) {
    if let Some(h) = hwnd(app) {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

fn next_id() -> u64 {
    TOAST_SEQ.fetch_add(1, Ordering::SeqCst)
}

pub fn show_saved(app: &AppHandle, clip: &ClipInfo) {
    let secs = clip.duration.round() as u64;
    show_saved_as(app, clip, format!("Clip saved · {secs}s"));
}

/// The saved toast with a custom title (recordings).
pub fn show_saved_as(app: &AppHandle, clip: &ClipInfo, title: String) {
    let id = next_id();
    show(
        app,
        ToastPayload {
            id,
            kind: "saved",
            title,
            subtitle: clip.name.clone(),
            path: Some(clip.path.clone()),
            thumb: clip.thumb.clone(),
            dark: true,
            accent: String::new(),
        },
    );
    // The thumbnail takes ~100 ms; the toast fades it in when ready.
    let app2 = app.clone();
    let path = clip.path.clone();
    std::thread::spawn(move || {
        let lib = app2.state::<crate::library::Library>();
        if let Ok(t) = lib.thumbnail(std::path::Path::new(&path)) {
            #[derive(Serialize, Clone)]
            struct Thumb {
                id: u64,
                thumb: String,
            }
            let _ = app2.emit_to("toast", "toast-thumb", Thumb { id, thumb: t.to_string_lossy().into_owned() });
            let _ = app2.emit("clips-changed", ());
        }
    });
}

/// A saved-file toast for something that isn't a clip (screenshots): the file
/// is its own thumbnail.
pub fn show_file(app: &AppHandle, title: &str, subtitle: &str, path: &std::path::Path) {
    let p = path.to_string_lossy().into_owned();
    show(
        app,
        ToastPayload {
            id: next_id(),
            kind: "saved",
            title: title.to_string(),
            subtitle: subtitle.to_string(),
            path: Some(p.clone()),
            thumb: Some(p),
            dark: true,
            accent: String::new(),
        },
    );
}

pub fn show_message(app: &AppHandle, title: &str, subtitle: &str) {
    show(
        app,
        ToastPayload {
            id: next_id(),
            kind: "info",
            title: title.to_string(),
            subtitle: subtitle.to_string(),
            path: None,
            thumb: None,
            dark: true,
            accent: String::new(),
        },
    );
}
