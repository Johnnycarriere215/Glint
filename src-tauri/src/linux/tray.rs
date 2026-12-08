//! Tray icon (StatusNotifierItem, shown by the bar's system tray).

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::recorder::{RecState, Recorder};
use crate::settings::SettingsStore;
use crate::{clip, window};

pub struct TrayItems {
    save: MenuItem<Wry>,
    pause: MenuItem<Wry>,
}

fn icon(recording: bool, paused: bool) -> Option<Image<'static>> {
    let bytes: &'static [u8] = match (recording, paused) {
        (true, _) => include_bytes!("../../icons/tray/tray-rec-white-32.png"),
        (_, true) => include_bytes!("../../icons/tray/tray-paused-white-32.png"),
        _ => include_bytes!("../../icons/tray/tray-idle-white-32.png"),
    };
    Image::from_bytes(bytes).ok()
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let hotkey = app.state::<SettingsStore>().get().hotkey;
    let save = MenuItem::with_id(app, "save", format!("Save clip ({hotkey})"), true, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Open Glint", true, None::<&str>)?;
    let library = MenuItem::with_id(app, "library", "Library", true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", "Pause clipping", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Glint", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&save, &open, &library, &sep, &pause, &sep2, &quit])?;
    TrayIconBuilder::with_id("glint")
        .icon(icon(false, false).unwrap_or_else(|| app.default_window_icon().cloned().expect("icon")))
        .tooltip("Glint")
        .menu(&menu)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "save" => clip::request_save(app),
            "open" => window::show_main(app),
            "library" => {
                window::show_main(app);
                let _ = app.emit("navigate", "library");
            }
            "pause" => {
                let app = app.clone();
                std::thread::spawn(move || crate::toggle_pause(&app));
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    app.manage(TrayItems { save, pause });
    Ok(())
}

/// Syncs icon, tooltip and menu text with the recorder / settings.
pub fn refresh(app: &AppHandle) {
    let Some(tray) = app.tray_by_id("glint") else { return };
    let Some(rec) = app.try_state::<std::sync::Arc<Recorder>>() else { return };
    let st = rec.status();
    let settings = app.state::<SettingsStore>().get();
    let paused = st.state == RecState::Paused;
    let _ = tray.set_icon(icon(st.state == RecState::Recording, paused));
    let tip = match st.state {
        RecState::Recording => format!("Glint · Recording · last {}s · {} saves", settings.clip_length, settings.hotkey),
        RecState::Paused => "Glint · Paused".to_string(),
        RecState::Starting => "Glint · Starting…".to_string(),
        RecState::Error => format!("Glint · {}", st.error.unwrap_or_else(|| "Error".into())),
    };
    let _ = tray.set_tooltip(Some(tip));
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.pause.set_text(if paused { "Resume clipping" } else { "Pause clipping" });
        let _ = items.save.set_text(format!("Save clip ({})", settings.hotkey));
        let _ = items.save.set_enabled(!paused);
    }
}
