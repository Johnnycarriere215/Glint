#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod clip;
mod crosshair;
mod hotkey;
mod export;
mod game;
mod layout;
mod record;
mod screenshot;
mod stream;
mod library;
mod logging;
mod playtime;
mod recorder;
mod settings;
mod sound;
mod toast;
mod tray;
mod util;
mod window;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::ShortcutState;
use tauri_plugin_opener::OpenerExt;

use audio::{AudioDevice, AudioEngine};
use hotkey::{HotkeyState, HotkeyStatus};
use library::{ClipInfo, Library, Mp4Info};
use recorder::encoder::EncoderKind;
use recorder::monitors::MonitorInfo;
use recorder::{RecStatus, Recorder};
use settings::{Settings, SettingsStore};

// ------------------------------------------------------------------ app-level actions

/// Pauses or resumes clipping, if it isn't already that way.
pub fn set_paused(app: &AppHandle, paused: bool) {
    if app.state::<Arc<Recorder>>().is_paused() != paused {
        toggle_pause(app);
    }
}

pub fn toggle_pause(app: &AppHandle) {
    let rec = app.state::<Arc<Recorder>>();
    let paused = !rec.is_paused();
    if paused {
        // A recording needs the capture: save what there is first.
        record::stop(app);
    }
    rec.set_paused(paused);
    let s = app.state::<SettingsStore>().get();
    app.state::<Arc<AudioEngine>>().apply(&s, paused);
}

/// Pause/resume from a shortcut, with a small notice (there's no window to show it).
pub fn toggle_pause_with_notice(app: &AppHandle) {
    toggle_pause(app);
    let paused = app.state::<Arc<Recorder>>().is_paused();
    toast::show_message(
        app,
        if paused { "Clipping paused" } else { "Clipping resumed" },
        if paused { "Nothing is being buffered until you resume." } else { "Glint is keeping the last moments again." },
    );
}

/// Turns the microphone track on or off (a saved setting, like the toggle in Settings).
pub fn toggle_mic(app: &AppHandle) {
    let on = !app.state::<SettingsStore>().get().mic_audio;
    let _ = update_settings(app.clone(), serde_json::json!({ "micAudio": on }));
    toast::show_message(
        app,
        if on { "Microphone on" } else { "Microphone muted" },
        if on { "Clips include your mic again." } else { "Clips won't include your mic until you turn it back on." },
    );
}

/// Turns the webcam overlay on or off (restarts the buffer, like the toggle in Settings).
pub fn toggle_webcam(app: &AppHandle) {
    let on = !app.state::<SettingsStore>().get().webcam;
    let _ = update_settings(app.clone(), serde_json::json!({ "webcam": on }));
    toast::show_message(
        app,
        if on { "Webcam on" } else { "Webcam off" },
        if on { "New clips show your camera." } else { "New clips won't show your camera." },
    );
}

fn allow_asset_dir(app: &AppHandle, dir: &Path) {
    let _ = app.asset_protocol_scope().allow_directory(dir, false);
}

fn ensure_clip(app: &AppHandle, path: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(path);
    let out = app.state::<SettingsStore>().get().output_dir();
    if app.state::<Library>().is_clip(&p, &out) {
        Ok(p)
    } else {
        Err("That file isn't a Glint clip".into())
    }
}

// ------------------------------------------------------------------ commands

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EncoderOption {
    id: &'static str,
    label: &'static str,
    available: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    version: &'static str,
    is_win11: bool,
    settings: Settings,
    status: RecStatus,
    hotkey: HotkeyStatus,
    monitors: Vec<MonitorInfo>,
    mics: Vec<AudioDevice>,
    encoders: Vec<EncoderOption>,
    downloads_dir: String,
    output_dir: String,
    desktop_device: Option<String>,
    mic_device: Option<String>,
    /// Loopback latency compensation applied to desktop audio.
    desktop_latency_ms: f64,
    dark: bool,
    recording: record::RecordingStatus,
    stream: stream::StreamStatus,
    playing: playtime::PlayingStatus,
}

fn encoder_options(s: &Settings) -> Vec<EncoderOption> {
    let working = s.encoder_cache.as_ref().map(|c| c.working.clone()).unwrap_or_default();
    EncoderKind::ALL
        .iter()
        .map(|k| EncoderOption { id: k.id(), label: k.label(), available: working.iter().any(|w| w.kind == *k) })
        .collect()
}

#[tauri::command]
async fn bootstrap(app: AppHandle) -> Result<Bootstrap, String> {
    // The window can load before `setup` has registered the recorder and audio
    // engine; `state()` would panic and the call would never answer.
    let a2 = app.clone();
    let ready = tauri::async_runtime::spawn_blocking(move || {
        let t = std::time::Instant::now();
        while a2.try_state::<Arc<Recorder>>().is_none() || a2.try_state::<Arc<AudioEngine>>().is_none() {
            if t.elapsed() > std::time::Duration::from_secs(10) {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        true
    })
    .await
    .unwrap_or(false);
    if !ready {
        return Err("Glint is still starting; try again in a moment".into());
    }
    let s = app.state::<SettingsStore>().get();
    let (_, monitors) = tauri::async_runtime::spawn_blocking(recorder::monitors::enumerate)
        .await
        .map_err(|e| e.to_string())?;
    let mics = tauri::async_runtime::spawn_blocking(audio::list_inputs).await.map_err(|e| e.to_string())?;
    let (desk, mic) = app.state::<Arc<AudioEngine>>().device_names();
    Ok(Bootstrap {
        version: env!("CARGO_PKG_VERSION"),
        is_win11: util::is_windows_11(),
        encoders: encoder_options(&s),
        output_dir: s.output_dir().to_string_lossy().into_owned(),
        settings: s,
        status: app.state::<Arc<Recorder>>().status(),
        hotkey: app.state::<HotkeyState>().0.lock().clone(),
        monitors,
        mics,
        downloads_dir: util::downloads_dir().to_string_lossy().into_owned(),
        desktop_device: desk,
        mic_device: mic,
        desktop_latency_ms: app.state::<Arc<AudioEngine>>().desktop.latency_ms(),
        dark: window::resolved_dark(&app),
        recording: app.state::<record::Recording>().status(),
        stream: app.state::<stream::Streaming>().status(),
        playing: app.state::<Arc<playtime::PlayTime>>().status(),
    })
}

#[tauri::command]
fn get_status(rec: State<'_, Arc<Recorder>>) -> RecStatus {
    rec.status()
}

#[tauri::command]
fn get_encoders(store: State<'_, SettingsStore>) -> Vec<EncoderOption> {
    encoder_options(&store.get())
}

#[tauri::command]
async fn list_devices(app: AppHandle) -> Result<serde_json::Value, String> {
    let mics = tauri::async_runtime::spawn_blocking(audio::list_inputs).await.map_err(|e| e.to_string())?;
    let (_, monitors) = tauri::async_runtime::spawn_blocking(recorder::monitors::enumerate)
        .await
        .map_err(|e| e.to_string())?;
    let cameras = tauri::async_runtime::spawn_blocking(recorder::webcam::list).await.map_err(|e| e.to_string())?;
    let (desk, mic) = app.state::<Arc<AudioEngine>>().device_names();
    Ok(serde_json::json!({ "mics": mics, "monitors": monitors, "cameras": cameras, "desktopDevice": desk, "micDevice": mic }))
}

/// The webcam's latest frame for a preview: `[w][h]` (u32 LE) then BGRA
/// pixels, or nothing while the camera has no picture. Half size unless `full`.
#[tauri::command]
fn webcam_preview(rec: State<'_, Arc<Recorder>>, full: Option<bool>) -> tauri::ipc::Response {
    tauri::ipc::Response::new(rec.webcam.preview(full.unwrap_or(false)))
}

/// Opens the layout editor (live preview of the recorded display). Async: a
/// window can't be created from a synchronous command on Windows (deadlock).
#[tauri::command]
async fn open_layout_editor(app: AppHandle) -> Result<(), String> {
    layout::open(&app)
}

/// Current settings, for windows that don't need the whole bootstrap.
#[tauri::command]
fn get_settings(store: State<'_, SettingsStore>) -> Settings {
    store.get()
}

/// The editor's latest screen picture as JPEG bytes (empty until the first frame).
#[tauri::command]
fn screen_preview(pv: State<'_, layout::ScreenPreview>) -> tauri::ipc::Response {
    tauri::ipc::Response::new(pv.frame())
}

/// The display the editor shows.
#[tauri::command]
fn layout_info(pv: State<'_, layout::ScreenPreview>) -> Option<layout::LayoutInfo> {
    pv.info()
}

#[tauri::command]
fn close_layout_editor(app: AppHandle) {
    layout::close(&app);
}

/// Merges a partial settings object, persists it and applies it live.
#[tauri::command]
fn update_settings(app: AppHandle, patch: serde_json::Value) -> Result<Settings, String> {
    let store = app.state::<SettingsStore>();
    let current = serde_json::to_value(store.get()).map_err(|e| e.to_string())?;
    let mut merged = current.clone();
    if let (Some(m), Some(p)) = (merged.as_object_mut(), patch.as_object()) {
        for (k, v) in p {
            // Internal fields can't be changed from the UI.
            if m.contains_key(k)
                && !matches!(k.as_str(), "encoderCache" | "version" | "audioEncoder" | "loopbackLatency")
            {
                m.insert(k.clone(), v.clone());
            }
        }
    }
    let next: Settings = serde_json::from_value(merged).map_err(|e| format!("Invalid settings: {e}"))?;

    // Hotkey first: if the new key can't be registered keep the old one.
    let old_hotkey = store.get().hotkey;
    let mut hotkey_err = None;
    if next.hotkey != old_hotkey || next.keybinds != store.get().keybinds {
        if let Err(e) = hotkey::set(&app, &next.hotkey, Some(&old_hotkey), &next.keybinds) {
            hotkey_err = Some(e);
        }
    }
    let (old, new) = store.update(|s| {
        let keep_hotkey = s.hotkey.clone();
        let cache = s.encoder_cache.take();
        let ae = s.audio_encoder.clone();
        let lat = std::mem::take(&mut s.loopback_latency);
        let first = s.first_run_done;
        *s = next;
        s.encoder_cache = cache;
        s.audio_encoder = ae;
        s.loopback_latency = lat;
        s.first_run_done = first;
        if hotkey_err.is_some() {
            s.hotkey = keep_hotkey;
        }
    });

    let paused = app.state::<Arc<Recorder>>().is_paused();
    let cam = |s: &Settings| {
        (s.webcam, s.webcam_device.clone(), s.webcam_mirror, [s.webcam_x, s.webcam_y, s.webcam_w, s.webcam_aspect].map(f64::to_bits))
    };
    if old.webcam_shape != new.webcam_shape {
        app.state::<Arc<Recorder>>().webcam.set_shape(recorder::webcam::Shape::parse(&new.webcam_shape));
    }
    if (old.clip_length, old.fps, old.quality, &old.monitor, &old.encoder, cam(&old))
        != (new.clip_length, new.fps, new.quality, &new.monitor, &new.encoder, cam(&new))
    {
        app.state::<Arc<Recorder>>().apply();
    }
    if (old.clip_length, old.desktop_audio, old.mic_audio, &old.mic_device)
        != (new.clip_length, new.desktop_audio, new.mic_audio, &new.mic_device)
    {
        let eng = app.state::<Arc<AudioEngine>>().inner().clone();
        let s2 = new.clone();
        std::thread::spawn(move || eng.apply(&s2, paused));
    }
    if old.output_dir != new.output_dir {
        allow_asset_dir(&app, &new.output_dir());
        let _ = app.emit("clips-changed", ());
    }
    if old.start_with_windows != new.start_with_windows {
        sync_autostart(&app, new.start_with_windows);
    }
    if old.theme != new.theme {
        window::apply_theme(&app);
    }
    let look = |s: &Settings| (s.crosshair, crosshair::Look::from(s), s.monitor.clone());
    if look(&old) != look(&new) {
        crosshair::apply(&app);
    }
    if old.clip_length != new.clip_length || old.hotkey != new.hotkey {
        tray::refresh(&app);
    }
    let _ = app.emit("settings", &new);
    match hotkey_err {
        Some(e) => Err(e),
        None => Ok(new),
    }
}

#[tauri::command]
fn save_clip(app: AppHandle) {
    clip::request_save(&app);
}

#[tauri::command]
async fn toggle_recording(app: AppHandle) -> Result<bool, String> {
    // Off the UI thread: restarting audio streams waits for the old ones.
    tauri::async_runtime::spawn_blocking(move || {
        toggle_pause(&app);
        !app.state::<Arc<Recorder>>().is_paused()
    })
    .await
    .map_err(|e| e.to_string())
}

/// Starts or stops a plain recording.
#[tauri::command]
fn record_toggle(app: AppHandle) -> Result<record::RecordingStatus, String> {
    let st = app.state::<record::Recording>();
    if st.is_active() {
        record::stop(&app);
    } else {
        record::start(&app)?;
    }
    Ok(st.status())
}

#[tauri::command]
fn recording_status(st: State<'_, record::Recording>) -> record::RecordingStatus {
    st.status()
}

/// Goes live or ends the stream.
#[tauri::command]
fn stream_toggle(app: AppHandle) -> Result<stream::StreamStatus, String> {
    let st = app.state::<stream::Streaming>();
    if st.is_on() {
        stream::stop(&app);
    } else {
        stream::start(&app)?;
    }
    Ok(st.status())
}

#[tauri::command]
fn stream_status(st: State<'_, stream::Streaming>) -> stream::StreamStatus {
    st.status()
}

/// Saves (or with an empty string, removes) the stream key. It's encrypted
/// for this Windows user and never read back by the UI.
#[tauri::command]
fn set_stream_key(app: AppHandle, key: String) -> Result<stream::StreamStatus, String> {
    stream::save_key(&key)?;
    let st = app.state::<stream::Streaming>().status();
    let _ = app.emit("stream", &st);
    Ok(st)
}

#[tauri::command]
fn redetect_encoders(rec: State<'_, Arc<Recorder>>) {
    rec.redetect();
}

#[tauri::command]
async fn list_clips(app: AppHandle) -> Result<Vec<ClipInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let out = app.state::<SettingsStore>().get().output_dir();
        app.state::<Library>().list(&out)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn clip_thumb(app: AppHandle, path: String) -> Result<String, String> {
    let p = ensure_clip(&app, &path)?;
    tauri::async_runtime::spawn_blocking(move || app.state::<Library>().thumbnail(&p))
        .await
        .map_err(|e| e.to_string())?
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
async fn clip_sprite(app: AppHandle, path: String) -> Result<String, String> {
    let p = ensure_clip(&app, &path)?;
    tauri::async_runtime::spawn_blocking(move || app.state::<Library>().sprite(&p))
        .await
        .map_err(|e| e.to_string())?
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
async fn clip_details(app: AppHandle, path: String) -> Result<Mp4Info, String> {
    let p = ensure_clip(&app, &path)?;
    allow_asset_dir(&app, p.parent().unwrap_or(Path::new(".")));
    tauri::async_runtime::spawn_blocking(move || library::parse_mp4(&p).ok_or("Couldn't read this clip".to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn open_clip(app: AppHandle, path: String) -> Result<(), String> {
    let p = ensure_clip(&app, &path)?;
    app.opener().open_path(p.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn reveal_clip(app: AppHandle, path: String) -> Result<(), String> {
    let p = ensure_clip(&app, &path)?;
    app.opener().reveal_item_in_dir(&p).map_err(|e| e.to_string())
}

#[tauri::command]
fn copy_clip(app: AppHandle, path: String) -> Result<(), String> {
    let p = ensure_clip(&app, &path)?;
    let owner = app
        .get_webview_window("main")
        .and_then(|w| w.hwnd().ok())
        .ok_or("Couldn't copy the clip")?;
    util::copy_file_to_clipboard(owner, &p)?;
    log::info!("copied {} to the clipboard", p.display());
    Ok(())
}

/// Play time per game, most recently played first.
#[tauri::command]
fn play_stats(app: AppHandle) -> Vec<playtime::GameStat> {
    app.state::<Arc<playtime::PlayTime>>().stats()
}

/// Clears one game's play time.
#[tauri::command]
fn forget_game(app: AppHandle, name: String) -> Vec<playtime::GameStat> {
    let pt = app.state::<Arc<playtime::PlayTime>>();
    pt.forget(&name);
    pt.stats()
}

/// Puts several clips on the clipboard at once.
#[tauri::command]
fn copy_clips(app: AppHandle, paths: Vec<String>) -> Result<(), String> {
    let files = paths.iter().map(|p| ensure_clip(&app, p)).collect::<Result<Vec<_>, _>>()?;
    if files.is_empty() {
        return Ok(());
    }
    let owner = app
        .get_webview_window("main")
        .and_then(|w| w.hwnd().ok())
        .ok_or("Couldn't copy the clips")?;
    util::copy_files_to_clipboard(owner, &files)?;
    log::info!("copied {} clips to the clipboard", files.len());
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DiskSpace {
    free: u64,
    total: u64,
}

/// Free and total space on the drive that holds the clips folder.
#[tauri::command]
fn disk_space(app: AppHandle) -> Option<DiskSpace> {
    let dir = app.state::<SettingsStore>().get().output_dir();
    util::disk_space(&dir).map(|(free, total)| DiskSpace { free, total })
}

/// Makes a copy small enough for Discord's upload limit (re-encodes, on
/// request only) and puts it on the clipboard.
#[tauri::command]
async fn shrink_clip(app: AppHandle, path: String) -> Result<ClipInfo, String> {
    let p = ensure_clip(&app, &path)?;
    let a2 = app.clone();
    let r = tauri::async_runtime::spawn_blocking(move || export::shrink(&a2, &p, export::DISCORD_BYTES))
        .await
        .map_err(|e| e.to_string())??;
    let _ = app.emit("clips-changed", ());
    Ok(r)
}

/// Joins clips end to end into a new clip (the originals are kept).
#[tauri::command]
async fn join_clips(app: AppHandle, paths: Vec<String>) -> Result<ClipInfo, String> {
    let files = paths.iter().map(|p| ensure_clip(&app, p)).collect::<Result<Vec<_>, _>>()?;
    let a2 = app.clone();
    let r = tauri::async_runtime::spawn_blocking(move || export::join(&a2, &files))
        .await
        .map_err(|e| e.to_string())??;
    let _ = app.emit("clips-changed", ());
    Ok(r)
}

/// A GIF of part of a clip, saved next to it and put on the clipboard.
#[tauri::command]
async fn make_gif(app: AppHandle, path: String, start: f64, end: f64) -> Result<String, String> {
    let p = ensure_clip(&app, &path)?;
    let a2 = app.clone();
    let out = tauri::async_runtime::spawn_blocking(move || export::gif(&a2, &p, start, end))
        .await
        .map_err(|e| e.to_string())??;
    Ok(out.to_string_lossy().into_owned())
}

/// The frame at `t` seconds as a PNG next to the clip, put on the clipboard.
#[tauri::command]
async fn save_frame(app: AppHandle, path: String, t: f64) -> Result<String, String> {
    let p = ensure_clip(&app, &path)?;
    let a2 = app.clone();
    let out = tauri::async_runtime::spawn_blocking(move || export::frame(&a2, &p, t))
        .await
        .map_err(|e| e.to_string())??;
    Ok(out.to_string_lossy().into_owned())
}

#[tauri::command]
fn set_favorite(app: AppHandle, path: String, on: bool) -> Result<ClipInfo, String> {
    let p = ensure_clip(&app, &path)?;
    let lib = app.state::<Library>();
    lib.set_favorite(&p, on);
    lib.info(&p).ok_or_else(|| "Clip is unreadable".into())
}

#[tauri::command]
fn take_screenshot(app: AppHandle) {
    screenshot::request(&app);
}

#[tauri::command]
fn open_folder(app: AppHandle) -> Result<(), String> {
    let dir = app.state::<SettingsStore>().get().output_dir();
    app.opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn rename_clip(app: AppHandle, path: String, name: String) -> Result<ClipInfo, String> {
    let p = ensure_clip(&app, &path)?;
    let lib = app.state::<Library>();
    let np = lib.rename(&p, &name)?;
    let _ = app.emit("clips-changed", ());
    lib.info(&np).ok_or_else(|| "Renamed file is unreadable".into())
}

#[tauri::command]
fn delete_clip(app: AppHandle, path: String) -> Result<(), String> {
    let p = ensure_clip(&app, &path)?;
    app.state::<Library>().delete(&p)?;
    let _ = app.emit("clips-changed", ());
    Ok(())
}

#[tauri::command]
async fn trim_clip(
    app: AppHandle,
    path: String,
    start: f64,
    end: f64,
    mute_desktop: bool,
    mute_mic: bool,
) -> Result<clip::TrimResult, String> {
    let p = ensure_clip(&app, &path)?;
    let a2 = app.clone();
    let r = tauri::async_runtime::spawn_blocking(move || clip::trim(&a2, &p, start, end, mute_desktop, mute_mic))
        .await
        .map_err(|e| e.to_string())??;
    let _ = app.emit("clips-changed", ());
    Ok(r)
}

#[tauri::command]
fn set_meters(engine: State<'_, Arc<AudioEngine>>, active: bool) {
    engine.set_meters(active);
}

#[tauri::command]
fn suspend_hotkey(app: AppHandle, suspended: bool) {
    hotkey::suspend(&app, suspended);
}

#[tauri::command]
fn toast_done(app: AppHandle) {
    toast::hide(&app);
}

#[tauri::command]
fn window_minimize(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.minimize();
    }
}

#[tauri::command]
fn window_hide(app: AppHandle) {
    window::hide_main(&app);
}

#[tauri::command]
fn show_main_window(app: AppHandle, route: Option<String>) {
    window::show_main(&app);
    if let Some(r) = route {
        let _ = app.emit("navigate", r);
    }
}

#[tauri::command]
fn log_from_ui(level: String, message: String) {
    match level.as_str() {
        "error" => log::error!("ui: {message}"),
        "warn" => log::warn!("ui: {message}"),
        _ => log::info!("ui: {message}"),
    }
}

// ------------------------------------------------------------------ setup

fn sync_autostart(app: &AppHandle, enabled: bool) {
    // Never register a dev build, or a release build run from the build
    // folder, to start with Windows: only an installed Glint does that.
    if cfg!(debug_assertions) || util::running_from_build_dir() || util::profile().is_some() {
        return;
    }
    let al = app.autolaunch();
    let res = if enabled { al.enable() } else { al.disable() };
    if let Err(e) = res {
        log::warn!("autostart {}: {e}", if enabled { "enable" } else { "disable" });
    }
}

fn shutdown(app: &AppHandle) {
    log::info!("shutting down");
    crosshair::hide();
    if let Some(pt) = app.try_state::<Arc<playtime::PlayTime>>() {
        pt.save();
    }
    stream::stop(app);
    if app.try_state::<record::Recording>().map(|r| r.is_active()).unwrap_or(false) {
        // Save the recording before the buffer goes away (up to ~20 s).
        record::stop(app);
        let t = std::time::Instant::now();
        while app.state::<record::Recording>().status().finishing && t.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    if let Some(rec) = app.try_state::<Arc<Recorder>>() {
        rec.shutdown();
    }
    if let Some(eng) = app.try_state::<Arc<AudioEngine>>() {
        eng.stop_all();
    }
    if let Ok(rd) = std::fs::read_dir(util::tmp_dir()) {
        for e in rd.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn main() {
    logging::init();
    let launched_by_autostart = std::env::args().any(|a| a == "--autostart");
    let store = SettingsStore::load();

    let mut builder = tauri::Builder::default();
    if util::profile().is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // `glint.exe --quit` asks the running Glint to quit (same path as
            // Quit in the tray); any other launch just opens the window.
            if args.iter().any(|a| a == "--quit") {
                log::info!("quit requested by another launch");
                app.exit(0);
            } else {
                window::show_main(app);
            }
        }));
    } else {
        // A test profile keeps its own WebView2 data, so it can run beside the
        // installed Glint (WebView2 refuses to share a folder across options).
        let wv = util::local_dir().join("webview");
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", wv);
    }
    let app = builder
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        hotkey::dispatch(app, shortcut);
                    }
                })
                .build(),
        )
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(store)
        .manage(HotkeyState::default())
        .manage(Library::new())
        .manage(layout::ScreenPreview::default())
        .manage(clip::Saver::new())
        .manage(record::Recording::default())
        .manage(stream::Streaming::default())
        .manage(Arc::new(playtime::PlayTime::load()))
        .setup(move |app| {
            // `--quit` with no Glint running: nothing to quit, so don't start one.
            if std::env::args().any(|a| a == "--quit") {
                std::process::exit(0);
            }
            let handle = app.handle().clone();
            let settings = app.state::<SettingsStore>().get();
            // First: the window is already loading and asks for thumbnails right away.
            allow_asset_dir(&handle, &settings.output_dir());
            allow_asset_dir(&handle, &util::thumbs_dir());

            if let Some(main) = app.get_webview_window("main") {
                window::apply_glass(&main, window::resolved_dark(&handle));
                window::set_window_icons(&main);
            }
            toast::init(&handle);

            let rec = Recorder::new(handle.clone());
            app.manage(rec.clone());
            let audio = AudioEngine::new(handle.clone());
            app.manage(audio.clone());
            tray::create(&handle)?;

            let _ = hotkey::set(&handle, &settings.hotkey, None, &settings.keybinds);
            sync_autostart(&handle, settings.start_with_windows);

            // Recording starts immediately; nothing here blocks the UI thread.
            {
                let audio = audio.clone();
                let s = settings.clone();
                std::thread::spawn(move || audio.apply(&s, false));
            }
            rec.apply();
            window::spawn_theme_watcher(handle.clone());
            playtime::start(handle.clone());
            crosshair::apply(&handle);

            if !settings.first_run_done {
                let h2 = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    let s = h2.state::<SettingsStore>().get();
                    toast::show_message(
                        &h2,
                        "Glint is recording",
                        &format!("Press {} to save the last {}s. Glint lives in the tray.", s.hotkey, s.clip_length),
                    );
                    h2.state::<SettingsStore>().update(|s| s.first_run_done = true);
                });
            } else if !launched_by_autostart {
                window::show_main(&handle);
            }
            // Started in the tray: once the page has loaded, let the hidden
            // window's WebView shed memory until it is first opened.
            {
                let h2 = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(8));
                    if let Some(w) = h2.get_webview_window("main") {
                        if !w.is_visible().unwrap_or(true) {
                            window::set_webview_active(&w, false, true);
                        }
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|win, ev| {
            if win.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = ev {
                    api.prevent_close();
                    window::hide_main(win.app_handle());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            get_status,
            get_encoders,
            list_devices,
            webcam_preview,
            open_layout_editor,
            close_layout_editor,
            screen_preview,
            layout_info,
            get_settings,
            update_settings,
            save_clip,
            toggle_recording,
            record_toggle,
            recording_status,
            stream_toggle,
            stream_status,
            set_stream_key,
            redetect_encoders,
            list_clips,
            clip_thumb,
            clip_sprite,
            clip_details,
            open_clip,
            reveal_clip,
            copy_clip,
            copy_clips,
            disk_space,
            play_stats,
            forget_game,
            shrink_clip,
            join_clips,
            make_gif,
            save_frame,
            set_favorite,
            take_screenshot,
            open_folder,
            rename_clip,
            delete_clip,
            trim_clip,
            set_meters,
            suspend_hotkey,
            toast_done,
            window_minimize,
            window_hide,
            show_main_window,
            log_from_ui,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Glint");

    app.run(|app, event| match event {
        RunEvent::ExitRequested { api, code, .. } => {
            // Hidden windows are not a reason to quit; only explicit Quit is.
            if code.is_none() {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => shutdown(app),
        _ => {}
    });
}
