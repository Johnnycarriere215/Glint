//! Tray icon and menu. The icon shows a red dot while recording and a dimmed
//! glyph while paused; white or dark glyph to match the taskbar theme.

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};

use crate::recorder::{RecState, Recorder};
use crate::settings::SettingsStore;
use crate::{clip, util, window};

pub struct TrayItems {
    save: MenuItem<Wry>,
    record: MenuItem<Wry>,
    stream: MenuItem<Wry>,
    pause: MenuItem<Wry>,
}

macro_rules! icon_set {
    ($state:literal, $theme:literal) => {
        [
            (16u32, &include_bytes!(concat!("../icons/tray/tray-", $state, "-", $theme, "-16.png"))[..]),
            (20, &include_bytes!(concat!("../icons/tray/tray-", $state, "-", $theme, "-20.png"))[..]),
            (24, &include_bytes!(concat!("../icons/tray/tray-", $state, "-", $theme, "-24.png"))[..]),
            (32, &include_bytes!(concat!("../icons/tray/tray-", $state, "-", $theme, "-32.png"))[..]),
        ]
    };
}

fn icon(recording: bool, paused: bool) -> Option<Image<'static>> {
    let light_taskbar = util::taskbar_is_light();
    let set: [(u32, &'static [u8]); 4] = match (recording, paused, light_taskbar) {
        (true, _, false) => icon_set!("rec", "white"),
        (true, _, true) => icon_set!("rec", "dark"),
        (_, true, false) => icon_set!("paused", "white"),
        (_, true, true) => icon_set!("paused", "dark"),
        (_, _, false) => icon_set!("idle", "white"),
        (_, _, true) => icon_set!("idle", "dark"),
    };
    let want = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
    let bytes = set.iter().find(|(s, _)| *s >= want).unwrap_or(&set[3]).1;
    Image::from_bytes(bytes).ok()
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let hotkey = app.state::<SettingsStore>().get().hotkey;
    let save = MenuItem::with_id(app, "save", format!("Save clip\t{hotkey}"), true, None::<&str>)?;
    let record = MenuItem::with_id(app, "record", "Start recording", true, None::<&str>)?;
    let stream = MenuItem::with_id(app, "stream", "Go live", true, None::<&str>)?;
    let screenshot = MenuItem::with_id(app, "screenshot", "Take screenshot", true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", "Pause clipping", true, None::<&str>)?;
    let library = MenuItem::with_id(app, "library", "Open Library", true, None::<&str>)?;
    let arrange = MenuItem::with_id(app, "arrange", "Arrange webcam…", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Glint", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &save,
            &record,
            &screenshot,
            &stream,
            &PredefinedMenuItem::separator(app)?,
            &pause,
            &PredefinedMenuItem::separator(app)?,
            &library,
            &arrange,
            &settings,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;
    let mut builder = TrayIconBuilder::with_id("glint")
        .tooltip("Glint · Starting…")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "save" => clip::request_save(app),
            "record" => crate::record::toggle(app),
            "screenshot" => crate::screenshot::request(app),
            "stream" => crate::stream::toggle(app),
            "pause" => {
                // Restarting audio streams can take a moment: keep the tray responsive.
                let app = app.clone();
                std::thread::spawn(move || crate::toggle_pause(&app));
            }
            "library" => {
                window::show_main(app);
                let _ = app.emit("navigate", "library");
            }
            "settings" => {
                window::show_main(app);
                let _ = app.emit("navigate", "settings");
            }
            "arrange" => {
                // Building a window from the menu handler would block the event loop.
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = crate::layout::open(&app) {
                        log::warn!("layout editor: {e}");
                    }
                });
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                window::show_main(tray.app_handle());
            }
        });
    if let Some(img) = icon(false, false) {
        builder = builder.icon(img);
    }
    builder.build(app)?;
    app.manage(TrayItems { save, record, stream, pause });
    Ok(())
}

/// Syncs icon, tooltip and menu text with the recorder / settings.
pub fn refresh(app: &AppHandle) {
    let Some(tray) = app.tray_by_id("glint") else { return };
    let Some(rec) = app.try_state::<std::sync::Arc<Recorder>>() else { return };
    let st = rec.status();
    let settings = app.state::<SettingsStore>().get();
    let recording = st.state == RecState::Recording;
    let paused = st.state == RecState::Paused;
    let _ = tray.set_icon(icon(recording, paused));
    let tip = match st.state {
        RecState::Recording => format!(
            "Glint · Recording · last {}s\nPress {} to save",
            settings.clip_length, settings.hotkey
        ),
        RecState::Paused => "Glint · Paused".to_string(),
        RecState::Starting => "Glint · Starting…".to_string(),
        RecState::Error => format!("Glint · {}", st.error.unwrap_or_else(|| "Error".into())),
    };
    let recording = app.try_state::<crate::record::Recording>().map(|r| r.status()).unwrap_or_default();
    let live = app.try_state::<crate::stream::Streaming>().map(|s| s.status()).unwrap_or_default();
    let mut tip = tip;
    if recording.active {
        let t = recording.elapsed as u64;
        tip.push_str(&format!("\nRecording {}:{:02}", t / 60, t % 60));
    }
    if live.state == crate::stream::StreamState::Live {
        tip.push_str(&format!("\nLive on {}", live.service));
    }
    let _ = tray.set_tooltip(Some(tip));
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.pause.set_text(if paused { "Resume clipping" } else { "Pause clipping" });
        let _ = items.record.set_text(if recording.active {
            let t = recording.elapsed as u64;
            format!("Stop recording ({}:{:02})", t / 60, t % 60)
        } else if recording.finishing {
            "Saving recording…".to_string()
        } else {
            "Start recording".to_string()
        });
        let _ = items.record.set_enabled(!recording.finishing && (!paused || recording.active));
        let on = app.try_state::<crate::stream::Streaming>().map(|s| s.is_on()).unwrap_or(false);
        let _ = items.stream.set_text(if on { "End stream" } else { "Go live" });
        let _ = items.save.set_text(format!("Save clip\t{}", settings.hotkey));
        let _ = items.save.set_enabled(!paused);
    }
}
