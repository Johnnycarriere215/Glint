//! Global shortcuts: the main "save clip" hotkey (default F8) plus any extra
//! shortcuts the user added (save a different length, pause, mic, open).

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

use crate::settings::{Keybind, SettingsStore};

#[derive(Serialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BindStatus {
    pub accel: String,
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyStatus {
    pub accelerator: String,
    pub ok: bool,
    pub error: Option<String>,
    /// One entry per extra shortcut, in settings order.
    pub binds: Vec<BindStatus>,
}

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Save(Option<u32>),
    Record,
    Stream,
    Screenshot,
    Pause,
    Mic,
    Webcam,
    Crosshair,
    Show,
    Library,
}

#[derive(Default)]
pub struct HotkeyState(pub Mutex<HotkeyStatus>, Mutex<Vec<(u32, Action)>>);

fn parse(accel: &str) -> Result<Shortcut, String> {
    accel
        .parse::<Shortcut>()
        .map_err(|e| format!("\"{accel}\" isn't a valid shortcut ({e})"))
}

fn action_of(b: &Keybind) -> Action {
    match b.action.as_str() {
        "record" => Action::Record,
        "stream" => Action::Stream,
        "screenshot" => Action::Screenshot,
        "crosshair" => Action::Crosshair,
        "pause" => Action::Pause,
        "mic" => Action::Mic,
        "webcam" => Action::Webcam,
        "show" => Action::Show,
        "library" => Action::Library,
        _ => Action::Save((b.seconds > 0).then_some(b.seconds)),
    }
}

/// Replaces every registration: `main` first, then each extra shortcut.
fn register_all(app: &AppHandle, main: &str, binds: &[Keybind]) -> (Result<(), String>, Vec<BindStatus>, Vec<(u32, Action)>) {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let mut routes = Vec::new();
    let main_res = parse(main).and_then(|sc| {
        gs.register(sc).map_err(|e| {
            log::warn!("hotkey {main} registration failed: {e}");
            format!("{main} is already used by another app. Pick a different key.")
        })?;
        routes.push((sc.id(), Action::Save(None)));
        log::debug!("shortcut {main} id={} → save", sc.id());
        Ok(())
    });
    let mut status = Vec::new();
    for b in binds {
        let res = parse(&b.accel).and_then(|sc| {
            if routes.iter().any(|(id, _)| *id == sc.id()) {
                return Err("Glint already uses this shortcut".to_string());
            }
            gs.register(sc).map_err(|e| {
                log::warn!("shortcut {} registration failed: {e}", b.accel);
                format!("{} is already used by another app", b.accel)
            })?;
            routes.push((sc.id(), action_of(b)));
            log::debug!("shortcut {} id={} → {:?}", b.accel, sc.id(), action_of(b));
            Ok(())
        });
        status.push(BindStatus { accel: b.accel.clone(), ok: res.is_ok(), error: res.err() });
    }
    (main_res, status, routes)
}

/// Registers `accel` as the save hotkey plus `binds`. If `accel` fails, tries
/// to keep `fallback` instead. Errors only for the main hotkey; extra
/// shortcuts report their own problems in the status.
pub fn set(app: &AppHandle, accel: &str, fallback: Option<&str>, binds: &[Keybind]) -> Result<(), String> {
    let (res, mut bs, mut routes) = register_all(app, accel, binds);
    let mut used = accel.to_string();
    let mut ok = res.is_ok();
    if res.is_err() {
        if let Some(f) = fallback {
            let (r2, bs2, routes2) = register_all(app, f, binds);
            if r2.is_ok() {
                used = f.to_string();
                ok = true;
                bs = bs2;
                routes = routes2;
            }
        }
    }
    let state = app.state::<HotkeyState>();
    *state.1.lock() = routes;
    *state.0.lock() = HotkeyStatus {
        accelerator: used.clone(),
        ok,
        error: if ok { None } else { res.as_ref().err().cloned() },
        binds: bs,
    };
    if ok {
        log::info!("hotkey registered: {used} (+{} shortcuts)", binds.len());
    }
    let st = state.0.lock().clone();
    let _ = app.emit("hotkey", &st);
    crate::tray::refresh(app);
    res
}

/// Runs the action bound to `shortcut` (called from the plugin's handler).
pub fn dispatch(app: &AppHandle, shortcut: &Shortcut) {
    let id = shortcut.id();
    let action = app.state::<HotkeyState>().1.lock().iter().find(|(i, _)| *i == id).map(|(_, a)| *a);
    let Some(action) = action else { return };
    // Never block the event loop: pause/mic restart audio streams.
    let app = app.clone();
    std::thread::spawn(move || match action {
        Action::Save(secs) => crate::clip::request_save_len(&app, secs),
        Action::Record => crate::record::toggle(&app),
        Action::Stream => crate::stream::toggle(&app),
        Action::Screenshot => crate::screenshot::request(&app),
        Action::Crosshair => crate::crosshair::toggle(&app),
        Action::Pause => crate::toggle_pause_with_notice(&app),
        Action::Mic => crate::toggle_mic(&app),
        Action::Webcam => crate::toggle_webcam(&app),
        Action::Show => crate::window::show_main(&app),
        Action::Library => {
            crate::window::show_main(&app);
            let _ = app.emit("navigate", "library");
        }
    });
}

/// Temporarily releases every shortcut while the user records a new one.
pub fn suspend(app: &AppHandle, suspended: bool) {
    if suspended {
        let _ = app.global_shortcut().unregister_all();
        app.state::<HotkeyState>().1.lock().clear();
    } else {
        let s = app.state::<SettingsStore>().get();
        let _ = set(app, &s.hotkey, None, &s.keybinds);
    }
}
