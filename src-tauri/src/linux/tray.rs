//! Tray icon (StatusNotifierItem, shown by the bar's system tray).

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};

use crate::recorder::{RecState, Recorder};
use crate::settings::SettingsStore;
use crate::{clip, window};

pub struct TrayItems {
    save: MenuItem<Wry>,
    record: MenuItem<Wry>,
    record_pause: MenuItem<Wry>,
    stream: MenuItem<Wry>,
    pause: MenuItem<Wry>,
}

/// The tray's "Save the last…" lengths.
pub const SAVE_LENGTHS: &[(u32, &str)] = &[(10, "10 seconds"), (15, "15 seconds"), (60, "1 minute"), (120, "2 minutes"), (300, "5 minutes")];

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
    let stream = MenuItem::with_id(app, "stream", "Go live", true, None::<&str>)?;
    let record = MenuItem::with_id(app, "record", "Start recording", true, None::<&str>)?;
    let record_pause = MenuItem::with_id(app, "recpause", "Pause recording", false, None::<&str>)?;
    let shot = MenuItem::with_id(app, "screenshot", "Take screenshot", true, None::<&str>)?;
    // Shorter saves than the whole buffer (the buffer length is the "Save clip" item).
    let lens: Vec<MenuItem<Wry>> = SAVE_LENGTHS
        .iter()
        .map(|(secs, label)| MenuItem::with_id(app, format!("save:{secs}"), *label, true, None::<&str>))
        .collect::<tauri::Result<_>>()?;
    let len_refs: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = lens.iter().map(|m| m as &dyn tauri::menu::IsMenuItem<Wry>).collect();
    let save_len = Submenu::with_items(app, "Save the last…", true, &len_refs)?;
    let pause = MenuItem::with_id(app, "pause", "Pause clipping", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Glint", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&save, &save_len, &shot, &sep, &record, &record_pause, &stream, &pause, &sep2, &open, &library, &quit])?;
    TrayIconBuilder::with_id("glint")
        .icon(icon(false, false).unwrap_or_else(|| app.default_window_icon().cloned().expect("icon")))
        .tooltip("Glint")
        .menu(&menu)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "save" => clip::request_save(app),
            "open" => window::show_main(app),
            "library" => {
                window::show_main_at(app, Some("library".into()));
            }
            "stream" => crate::stream::toggle(app),
            "screenshot" => crate::screenshot::request(app),
            "record" => {
                let app = app.clone();
                std::thread::spawn(move || {
                    if let Err(e) = crate::longrec::toggle(&app) {
                        crate::toast::show_message(&app, "Couldn't start recording", &e);
                    }
                });
            }
            "recpause" => {
                let app = app.clone();
                std::thread::spawn(move || {
                    if let Err(e) = crate::longrec::toggle_pause(&app) {
                        crate::toast::show_message(&app, "Couldn't pause the recording", &e);
                    }
                });
            }
            id if id.starts_with("save:") => {
                clip::request_save_len(app, id[5..].parse().ok());
            }
            "pause" => {
                let app = app.clone();
                std::thread::spawn(move || crate::toggle_pause(&app));
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    app.manage(TrayItems { save, record, record_pause, stream, pause });
    Ok(())
}

/// Syncs icon, tooltip and menu text with the recorder / settings.
pub fn refresh(app: &AppHandle) {
    let Some(tray) = app.tray_by_id("glint") else { return };
    let Some(rec) = app.try_state::<std::sync::Arc<Recorder>>() else { return };
    let st = rec.status();
    let settings = app.state::<SettingsStore>().get();
    let paused = st.state == RecState::Paused;
    let lr = app.try_state::<crate::longrec::LongRecording>().map(|l| l.status()).unwrap_or_default();
    let rec_clock = crate::longrec::clock(lr.elapsed as u64);
    let _ = tray.set_icon(icon(st.state == RecState::Recording || (lr.active && !lr.paused), paused && !lr.active));
    let live = app.try_state::<crate::stream::Streaming>().map(|s| s.status()).unwrap_or_default();
    let tip = match st.state {
        _ if live.state == crate::stream::StreamState::Live => format!("Glint · Live on {}", live.service),
        _ if lr.active && lr.paused => format!("Glint · Recording paused at {rec_clock}"),
        _ if lr.active => format!("Glint · Recording {rec_clock}"),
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
        let on = app.try_state::<crate::stream::Streaming>().map(|s| s.is_on()).unwrap_or(false);
        let _ = items.stream.set_text(if on { "End stream" } else { "Go live" });
        let _ = items.record.set_text(if lr.finishing {
            "Saving recording…".to_string()
        } else if lr.active {
            format!("Stop recording ({rec_clock})")
        } else {
            "Start recording".to_string()
        });
        let _ = items.record.set_enabled(!lr.finishing);
        let _ = items.record_pause.set_text(if lr.paused { "Resume recording" } else { "Pause recording" });
        let _ = items.record_pause.set_enabled(lr.active);
    }
}
