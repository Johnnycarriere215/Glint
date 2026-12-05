//! Main window: Mica (Windows 11) / Acrylic (Windows 10) glass, theme, and
//! show/hide. The window is created once and kept alive hidden, so opening it
//! from the tray is instant.

use tauri::{AppHandle, Emitter, Manager, Theme, WebviewWindow};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};

use crate::settings::SettingsStore;
use crate::util;

pub fn resolved_dark(app: &AppHandle) -> bool {
    match app.state::<SettingsStore>().get().theme.as_str() {
        "dark" => true,
        "light" => false,
        _ => util::system_dark_mode(),
    }
}

pub fn apply_glass(win: &WebviewWindow, dark: bool) {
    let _ = win.set_theme(Some(if dark { Theme::Dark } else { Theme::Light }));
    if util::is_windows_11() {
        if let Err(e) = window_vibrancy::apply_mica(win, Some(dark)) {
            log::warn!("Mica unavailable ({e}); using Acrylic");
            let _ = window_vibrancy::apply_acrylic(win, Some(tint(dark)));
        }
        if let Ok(h) = win.hwnd() {
            unsafe {
                let pref = DWMWCP_ROUND;
                let _ = DwmSetWindowAttribute(
                    h,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &pref as *const _ as *const core::ffi::c_void,
                    std::mem::size_of_val(&pref) as u32,
                );
                // Subtle hairline border instead of the accent-coloured default.
                let color: u32 = if dark { 0x002E2A28 } else { 0x00D8D4D2 };
                let _ = DwmSetWindowAttribute(
                    h,
                    DWMWA_BORDER_COLOR,
                    &color as *const _ as *const core::ffi::c_void,
                    4,
                );
            }
        }
    } else if let Err(e) = window_vibrancy::apply_acrylic(win, Some(tint(dark))) {
        log::warn!("Acrylic unavailable: {e}");
    }
}

fn tint(dark: bool) -> (u8, u8, u8, u8) {
    if dark {
        (24, 24, 28, 200)
    } else {
        (243, 243, 246, 200)
    }
}

pub fn apply_theme(app: &AppHandle) {
    let dark = resolved_dark(app);
    if let Some(w) = app.get_webview_window("main") {
        apply_glass(&w, dark);
    }
    let _ = app.emit("theme", if dark { "dark" } else { "light" });
}

/// Gives the window both icon sizes from the exe's own icon resource. Tauri
/// sets only the small one, and the taskbar and Alt+Tab want the large one.
pub fn set_window_icons(win: &WebviewWindow) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows::Win32::UI::WindowsAndMessaging::{
        LoadImageW, SendMessageW, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, SM_CXICON, SM_CXSMICON,
        WM_SETICON,
    };
    let Ok(hwnd) = win.hwnd() else { return };
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let dpi = GetDpiForWindow(hwnd).max(96);
        // MAKEINTRESOURCE(32512): tauri-build's WINDOWS_APP_ICON_RESOURCE_ID.
        let id = PCWSTR(32512usize as *const u16);
        for (which, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            let px = GetSystemMetricsForDpi(metric, dpi);
            if let Ok(h) = LoadImageW(Some(module.into()), id, IMAGE_ICON, px, px, LR_DEFAULTCOLOR) {
                SendMessageW(hwnd, WM_SETICON, Some(WPARAM(which as usize)), Some(LPARAM(h.0 as isize)));
            }
        }
    }
}

/// Hidden windows shed memory: WebView2 drops caches to its low memory target
/// and (for the main window) suspends script and rendering until shown again.
/// The window itself stays alive, so showing it is still instant.
pub fn set_webview_active(win: &WebviewWindow, active: bool, suspend: bool) {
    let _ = win.with_webview(move |wv| {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        };
        use windows::core::Interface;
        unsafe {
            let ctl = wv.controller();
            let Ok(core) = ctl.CoreWebView2() else { return };
            if active && suspend {
                let _ = ctl.SetIsVisible(true);
                if let Ok(c3) = core.cast::<ICoreWebView2_3>() {
                    let _ = c3.Resume();
                }
            }
            if let Ok(c19) = core.cast::<ICoreWebView2_19>() {
                let level = if active {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                } else {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                };
                let _ = c19.SetMemoryUsageTargetLevel(level);
            }
            if !active && suspend {
                // TrySuspend needs the WebView marked invisible first.
                let _ = ctl.SetIsVisible(false);
                if let Ok(c3) = core.cast::<ICoreWebView2_3>() {
                    let done = webview2_com::TrySuspendCompletedHandler::create(Box::new(|_, ok| {
                        log::debug!("main webview suspended: {ok}");
                        Ok(())
                    }));
                    let _ = c3.TrySuspend(&done);
                }
            }
        }
    });
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        set_webview_active(&w, true, true);
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        let _ = app.emit("window-visibility", true);
    }
}

pub fn hide_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
        let _ = app.emit("window-visibility", false);
        set_webview_active(&w, false, true);
    }
}

/// Watches the Windows theme (apps + taskbar) and follows it.
pub fn spawn_theme_watcher(app: AppHandle) {
    std::thread::Builder::new()
        .name("theme-watch".into())
        .spawn(move || {
            let mut last = (util::system_dark_mode(), util::taskbar_is_light());
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3));
                let now = (util::system_dark_mode(), util::taskbar_is_light());
                if now != last {
                    last = now;
                    let a = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        apply_theme(&a);
                        crate::tray::refresh(&a);
                    });
                }
            }
        })
        .ok();
}
