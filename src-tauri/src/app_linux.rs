// Glint on Linux (included at the crate root by main.rs).
//
// The replay buffer is gpu-screen-recorder (`linux/recorder.rs`); the save key
// is a compositor bind that runs `glint --save` (`linux/ipc.rs`), because
// Wayland doesn't let apps grab global keys. Settings, the library and
// exports are shared with Windows. Shortcuts become Hyprland binds
// (`linux/hotkeys.rs`). The webcam is drawn in by gpu-screen-recorder
// (`linux/camera.rs`, placed with the layout editor in `linux/layout.rs`) and
// streaming is a second gpu-screen-recorder (`linux/stream.rs`), and so is a
// recording (`linux/longrec.rs`, Start / Stop / Pause like OBS). The crosshair
// is Windows-only for now: the UI hides it on Linux, and its commands answer
// with "not on Linux yet".

mod export;
mod library;
mod logging;
mod playtime;
mod settings;
#[path = "linux/camera.rs"]
mod camera;
#[path = "linux/cleanup.rs"]
mod cleanup;
#[path = "linux/clip.rs"]
mod clip;
#[path = "linux/edit.rs"]
mod edit;
#[path = "linux/game.rs"]
mod game;
#[path = "linux/hotkeys.rs"]
mod hotkeys;
#[path = "linux/ipc.rs"]
mod ipc;
#[path = "linux/layout.rs"]
mod layout;
#[path = "linux/longrec.rs"]
mod longrec;
#[path = "linux/screenshot.rs"]
mod screenshot;
#[path = "linux/load.rs"]
mod load;
#[path = "linux/markers.rs"]
mod markers;
#[path = "linux/media.rs"]
mod media;
#[path = "linux/meters.rs"]
mod meters;
#[path = "linux/recorder.rs"]
mod recorder;
#[path = "linux/social.rs"]
mod social;
#[path = "linux/sound.rs"]
mod sound;
#[path = "linux/stream.rs"]
mod stream;
#[path = "linux/toast.rs"]
mod toast;
#[path = "linux/tray.rs"]
mod tray;
#[path = "linux/util.rs"]
mod util;
#[path = "linux/window.rs"]
mod window;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_opener::OpenerExt;

use library::{ClipInfo, Library, Mp4Info};
use recorder::encoder::EncoderKind;
use recorder::monitors::MonitorInfo;
use playtime::{PlayTime, PlayingStatus};
use recorder::{RecStatus, Recorder};
use settings::{Settings, SettingsStore};


#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
struct BindStatus {
    accel: String,
    ok: bool,
    error: Option<String>,
}

/// Whether each shortcut is bound in the compositor (see linux/hotkeys.rs).
#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
struct HotkeyStatus {
    accelerator: String,
    ok: bool,
    error: Option<String>,
    binds: Vec<BindStatus>,
}

fn hotkey_status(app: &AppHandle) -> HotkeyStatus {
    let s = app.state::<SettingsStore>().get();
    let hk = app.state::<hotkeys::Hotkeys>();
    let main = hk.error_for(&s.hotkey);
    HotkeyStatus {
        accelerator: s.hotkey.clone(),
        ok: main.is_none(),
        error: main,
        binds: s
            .keybinds
            .iter()
            .map(|b| {
                let e = hk.error_for(&b.accel);
                BindStatus { accel: b.accel.clone(), ok: e.is_none(), error: e }
            })
            .collect(),
    }
}

use longrec::RecordingStatus;



// ------------------------------------------------------------------ app-level actions

/// Pauses or resumes clipping, if it isn't already that way.
pub fn set_paused(app: &AppHandle, paused: bool) {
    if app.state::<Arc<Recorder>>().is_paused() != paused {
        toggle_pause(app);
    }
}

/// Turns the microphone track on or off (a shortcut action).
pub fn toggle_mic(app: &AppHandle) {
    let on = !app.state::<SettingsStore>().get().mic_audio;
    let _ = update_settings(app.clone(), serde_json::json!({ "micAudio": on }));
    toast::show_message(
        app,
        if on { "Microphone on" } else { "Microphone muted" },
        if on { "Clips include your mic again." } else { "Clips won't include your mic until you turn it back on." },
    );
}

pub fn toggle_webcam(app: &AppHandle) {
    let on = !app.state::<SettingsStore>().get().webcam;
    let _ = update_settings(app.clone(), serde_json::json!({ "webcam": on }));
    toast::show_message(
        app,
        if on { "Webcam on" } else { "Webcam off" },
        if on { "Your camera is in clips and streams again." } else { "Clips and streams won't show your camera." },
    );
}

pub fn toggle_pause(app: &AppHandle) {
    let rec = app.state::<Arc<Recorder>>();
    rec.set_paused(!rec.is_paused());
}

pub fn toggle_pause_with_notice(app: &AppHandle) {
    toggle_pause(app);
    let paused = app.state::<Arc<Recorder>>().is_paused();
    toast::show_message(
        app,
        if paused { "Clipping paused" } else { "Clipping resumed" },
        if paused { "Nothing is being buffered until you resume." } else { "Glint is keeping the last moments again." },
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

/// WebKitGTK plays `<video>` through GStreamer. Without a demuxer, decoders and
/// an audio sink its web process crashes when a clip opens (the window then
/// stops responding), so the Player only shows video when these are present.
fn playback_problem() -> Option<String> {
    let has = |e: &str| {
        std::process::Command::new("gst-inspect-1.0")
            .args(["--exists", e])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    let mut missing = Vec::new();
    for (elements, pkg) in [
        (&["qtdemux"][..], "gst-plugins-good"),
        (&["autoaudiosink"][..], "gst-plugins-good"),
        (&["avdec_h264", "nvh264dec", "vah264dec", "openh264dec"][..], "gst-libav"),
        (&["avdec_aac", "fdkaacdec", "faad"][..], "gst-libav"),
    ] {
        if !elements.iter().any(|e| has(e)) && !missing.contains(&pkg) {
            missing.push(pkg);
        }
    }
    if missing.is_empty() {
        None
    } else {
        log::warn!("clip playback disabled: missing GStreamer packages {missing:?}");
        Some(format!(
            "Glint can't play clips here until {} is installed (sudo pacman -S {}). Your clips are fine: open them in your video player.",
            missing.join(" and "),
            missing.join(" ")
        ))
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
    platform: &'static str,
    /// Why clips can't play inside Glint (missing GStreamer parts), if they can't.
    playback_problem: Option<String>,
    /// Loopback URL prefix the Player streams clips from (see linux/media.rs).
    media_base: Option<String>,
    /// Glint binds its shortcuts itself (Hyprland); otherwise the desktop must.
    compositor_binds: bool,
    /// The window manager has a minimize (tiling Hyprland doesn't).
    can_minimize: bool,
    /// An app can open clips outside Glint (a default video player is set up).
    can_open_externally: bool,
    /// Shortcut actions that work here.
    bind_actions: &'static [&'static str],
    /// A page to open first (the window was rebuilt to show it).
    route: Option<String>,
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
    desktop_latency_ms: f64,
    dark: bool,
    recording: RecordingStatus,
    stream: stream::StreamStatus,
    playing: PlayingStatus,
}

fn encoder_options() -> Vec<EncoderOption> {
    let gpu = recorder::encoder::gpu_kind();
    EncoderKind::ALL
        .iter()
        .filter(|k| **k == gpu || **k == EncoderKind::X264)
        .map(|k| EncoderOption { id: k.id(), label: k.label(), available: true })
        .collect()
}

/// The default output and input, by their descriptions (`pactl`).
fn device_names() -> (Option<String>, Option<String>) {
    let name = |kind: &str, def: &str| -> Option<String> {
        let def = util::output_of("pactl", &[&format!("get-default-{def}")])?;
        let list = util::output_of("pactl", &["-f", "json", "list", kind])?;
        let v: serde_json::Value = serde_json::from_str(&list).ok()?;
        v.as_array()?
            .iter()
            .find(|d| d["name"].as_str() == Some(def.trim()))
            .and_then(|d| d["description"].as_str())
            .map(str::to_string)
    };
    (name("sinks", "sink"), name("sources", "source"))
}

#[tauri::command]
async fn bootstrap(app: AppHandle) -> Result<Bootstrap, String> {
    let a2 = app.clone();
    let ready = tauri::async_runtime::spawn_blocking(move || {
        let t = std::time::Instant::now();
        while a2.try_state::<Arc<Recorder>>().is_none() {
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
    let (_, monitors) = tauri::async_runtime::spawn_blocking(recorder::monitors::enumerate).await.map_err(|e| e.to_string())?;
    let mics = tauri::async_runtime::spawn_blocking(recorder::list_inputs).await.map_err(|e| e.to_string())?;
    let (desk, mic) = tauri::async_runtime::spawn_blocking(device_names).await.map_err(|e| e.to_string())?;
    Ok(Bootstrap {
        version: env!("CARGO_PKG_VERSION"),
        is_win11: false,
        platform: "linux",
        playback_problem: tauri::async_runtime::spawn_blocking(playback_problem).await.unwrap_or(None),
        media_base: media::base(),
        compositor_binds: hotkeys::available(),
        can_minimize: !hotkeys::available(),
        bind_actions: hotkeys::ACTIONS,
        route: window::take_pending_route(),
        can_open_externally: tauri::async_runtime::spawn_blocking(video_player).await.ok().flatten().is_some(),
        encoders: encoder_options(),
        output_dir: s.output_dir().to_string_lossy().into_owned(),
        hotkey: hotkey_status(&app),
        settings: s,
        status: app.state::<Arc<Recorder>>().status(),
        monitors,
        mics,
        downloads_dir: util::downloads_dir().to_string_lossy().into_owned(),
        desktop_device: desk,
        mic_device: mic,
        desktop_latency_ms: 0.0,
        dark: window::resolved_dark(&app),
        recording: app.state::<longrec::LongRecording>().status(),
        stream: app.state::<stream::Streaming>().status(),
        playing: app.state::<Arc<PlayTime>>().status(),
    })
}

#[tauri::command]
fn get_status(rec: State<'_, Arc<Recorder>>) -> RecStatus {
    rec.status()
}

#[tauri::command]
fn get_encoders() -> Vec<EncoderOption> {
    encoder_options()
}

#[tauri::command]
async fn list_devices() -> Result<serde_json::Value, String> {
    let mics = tauri::async_runtime::spawn_blocking(recorder::list_inputs).await.map_err(|e| e.to_string())?;
    let (_, monitors) = tauri::async_runtime::spawn_blocking(recorder::monitors::enumerate).await.map_err(|e| e.to_string())?;
    let (desk, mic) = tauri::async_runtime::spawn_blocking(device_names).await.map_err(|e| e.to_string())?;
    let cameras = tauri::async_runtime::spawn_blocking(camera::list).await.map_err(|e| e.to_string())?;
    Ok(serde_json::json!({ "mics": mics, "monitors": monitors, "cameras": cameras, "desktopDevice": desk, "micDevice": mic }))
}

/// The editor's camera picture: `[w u32][h u32]` + RGBA (empty when there's none).
#[tauri::command]
fn webcam_preview(cam: State<'_, camera::Camera>, _full: Option<bool>) -> tauri::ipc::Response {
    tauri::ipc::Response::new(cam.frame())
}

#[tauri::command]
async fn open_layout_editor(app: AppHandle) -> Result<(), String> {
    layout::open(&app)
}

/// The editor's camera picker: preview another camera before saving.
#[tauri::command]
async fn layout_camera(app: AppHandle, device: String) {
    let _ = tauri::async_runtime::spawn_blocking(move || layout::preview_camera(&app, &device)).await;
}

#[tauri::command]
fn close_layout_editor(app: AppHandle) {
    layout::close(&app);
}

/// The editor's screen picture as JPEG bytes.
#[tauri::command]
fn screen_preview(pv: State<'_, layout::ScreenPreview>) -> tauri::ipc::Response {
    tauri::ipc::Response::new(pv.frame())
}

#[tauri::command]
fn layout_info(pv: State<'_, layout::ScreenPreview>) -> Option<layout::LayoutInfo> {
    pv.info()
}

#[tauri::command]
fn get_settings(store: State<'_, SettingsStore>) -> Settings {
    store.get()
}

/// Merges a partial settings object, persists it and applies it live.
#[tauri::command]
fn update_settings(app: AppHandle, patch: serde_json::Value) -> Result<Settings, String> {
    let store = app.state::<SettingsStore>();
    let mut merged = serde_json::to_value(store.get()).map_err(|e| e.to_string())?;
    if let (Some(m), Some(p)) = (merged.as_object_mut(), patch.as_object()) {
        for (k, v) in p {
            if m.contains_key(k) && !matches!(k.as_str(), "encoderCache" | "version" | "audioEncoder" | "loopbackLatency") {
                m.insert(k.clone(), v.clone());
            }
        }
    }
    let next: Settings = serde_json::from_value(merged).map_err(|e| format!("Invalid settings: {e}"))?;
    let (old, new) = store.update(|s| {
        let cache = s.encoder_cache.take();
        let ae = s.audio_encoder.clone();
        let lat = std::mem::take(&mut s.loopback_latency);
        let first = s.first_run_done;
        *s = next;
        s.encoder_cache = cache;
        s.audio_encoder = ae;
        s.loopback_latency = lat;
        s.first_run_done = first;
    });
    let run = |s: &Settings| {
        (s.clip_length, s.fps, s.quality, s.monitor.clone(), s.encoder.clone(), s.desktop_audio, s.mic_audio, s.mic_device.clone())
    };
    let cam = |s: &Settings| (s.webcam, s.webcam_device.clone(), s.webcam_x, s.webcam_y, s.webcam_w, s.webcam_aspect, s.webcam_mirror);
    if cam(&old) != cam(&new) {
        // A new camera or placement: try the camera again.
        app.state::<camera::Camera>().clear_error();
    }
    // The recorder restarts only if its command line actually changes.
    if run(&old) != run(&new) || cam(&old) != cam(&new) {
        app.state::<Arc<Recorder>>().apply();
    }
    if old.output_dir != new.output_dir {
        allow_asset_dir(&app, &new.output_dir());
        let _ = app.emit("clips-changed", ());
    }
    if old.theme != new.theme {
        window::apply_theme(&app);
    }
    if old.clip_length != new.clip_length || old.hotkey != new.hotkey {
        tray::refresh(&app);
    }
    if old.hotkey != new.hotkey || old.keybinds != new.keybinds {
        app.state::<hotkeys::Hotkeys>().apply(&new);
        let _ = app.emit("hotkey", hotkey_status(&app));
    }
    if old.mic_device != new.mic_device {
        let m = app.state::<Arc<meters::Meters>>();
        m.set(&app, false);
        m.set(&app, app.get_webview_window("main").and_then(|w| w.is_visible().ok()).unwrap_or(false));
    }
    let _ = app.emit("settings", &new);
    Ok(new)
}

#[tauri::command]
fn save_clip(app: AppHandle) {
    clip::request_save(&app);
}

/// CPU and memory of the recorder and of Glint (Settings → Recording).
#[tauri::command]
fn recorder_load(app: AppHandle) -> load::Load {
    let pid = app.state::<Arc<Recorder>>().pid();
    app.state::<load::LoadMeter>().read(pid)
}

/// What the storage limits would move to the Trash right now.
#[tauri::command]
async fn cleanup_preview(app: AppHandle) -> cleanup::Plan {
    tauri::async_runtime::spawn_blocking(move || cleanup::preview(&app)).await.unwrap_or_default()
}

/// Applies the storage limits now.
#[tauri::command]
async fn cleanup_now(app: AppHandle) -> cleanup::Plan {
    tauri::async_runtime::spawn_blocking(move || cleanup::run(&app)).await.unwrap_or_default()
}

/// Saves only the last `secs` seconds of the buffer.
#[tauri::command]
fn save_clip_len(app: AppHandle, secs: u32) {
    clip::request_save_len(&app, Some(secs));
}

#[tauri::command]
async fn toggle_recording(app: AppHandle) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        toggle_pause(&app);
        !app.state::<Arc<Recorder>>().is_paused()
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn record_toggle(app: AppHandle) -> Result<RecordingStatus, String> {
    tauri::async_runtime::spawn_blocking(move || longrec::toggle(&app)).await.map_err(|e| e.to_string())?
}

/// Pauses or resumes the running recording.
#[tauri::command]
async fn record_pause(app: AppHandle) -> Result<RecordingStatus, String> {
    tauri::async_runtime::spawn_blocking(move || longrec::toggle_pause(&app)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn recording_status(lr: State<'_, longrec::LongRecording>) -> RecordingStatus {
    lr.status()
}

/// Goes live or ends the stream.
#[tauri::command]
fn stream_toggle(app: AppHandle) -> stream::StreamStatus {
    stream::toggle(&app);
    app.state::<stream::Streaming>().status()
}

#[tauri::command]
fn stream_status(st: State<'_, stream::Streaming>) -> stream::StreamStatus {
    st.status()
}

/// Saves the stream key (readable only by this user); empty removes it.
#[tauri::command]
fn set_stream_key(app: AppHandle, key: String) -> Result<stream::StreamStatus, String> {
    stream::save_key(&key)?;
    let st = app.state::<stream::Streaming>().status();
    let _ = app.emit("stream", &st);
    Ok(st)
}

#[tauri::command]
fn redetect_encoders(rec: State<'_, Arc<Recorder>>) {
    rec.apply();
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

/// The desktop's default app for MP4 video, if one is set up.
fn video_player() -> Option<String> {
    util::output_of("xdg-mime", &["query", "default", "video/mp4"]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[tauri::command]
fn open_clip(app: AppHandle, path: String) -> Result<(), String> {
    let p = ensure_clip(&app, &path)?;
    if video_player().is_none() {
        return Err("No video player is installed. Install one (for example mpv or VLC) to open clips outside Glint.".into());
    }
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
    util::copy_files_to_clipboard(&[p])
}

#[tauri::command]
fn copy_clips(app: AppHandle, paths: Vec<String>) -> Result<(), String> {
    let files = paths.iter().map(|p| ensure_clip(&app, p)).collect::<Result<Vec<_>, _>>()?;
    if files.is_empty() {
        return Ok(());
    }
    util::copy_files_to_clipboard(&files)
}

#[tauri::command]
fn play_stats(pt: State<'_, Arc<PlayTime>>) -> Vec<playtime::GameStat> {
    pt.stats()
}

#[tauri::command]
fn forget_game(pt: State<'_, Arc<PlayTime>>, name: String) -> Vec<playtime::GameStat> {
    pt.forget(&name);
    pt.stats()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DiskSpace {
    free: u64,
    total: u64,
}

#[tauri::command]
fn disk_space(app: AppHandle) -> Option<DiskSpace> {
    let dir = app.state::<SettingsStore>().get().output_dir();
    util::disk_space(&dir).map(|(free, total)| DiskSpace { free, total })
}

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

#[tauri::command]
async fn join_clips(app: AppHandle, paths: Vec<String>) -> Result<ClipInfo, String> {
    let files = paths.iter().map(|p| ensure_clip(&app, p)).collect::<Result<Vec<_>, _>>()?;
    let a2 = app.clone();
    let r = tauri::async_runtime::spawn_blocking(move || export::join(&a2, &files)).await.map_err(|e| e.to_string())??;
    let _ = app.emit("clips-changed", ());
    Ok(r)
}

/// A vertical / square copy of a clip's selection (Shorts, TikTok, Reels).
#[tauri::command]
async fn export_social(app: AppHandle, path: String, req: social::Request) -> Result<ClipInfo, String> {
    let p = ensure_clip(&app, &path)?;
    let a2 = app.clone();
    let r = tauri::async_runtime::spawn_blocking(move || social::export(&a2, &p, &req)).await.map_err(|e| e.to_string())??;
    let _ = app.emit("clips-changed", ());
    Ok(r)
}

#[tauri::command]
async fn make_gif(app: AppHandle, path: String, start: f64, end: f64) -> Result<String, String> {
    let p = ensure_clip(&app, &path)?;
    let a2 = app.clone();
    let out = tauri::async_runtime::spawn_blocking(move || export::gif(&a2, &p, start, end)).await.map_err(|e| e.to_string())??;
    Ok(out.to_string_lossy().into_owned())
}

#[tauri::command]
async fn save_frame(app: AppHandle, path: String, t: f64) -> Result<String, String> {
    let p = ensure_clip(&app, &path)?;
    let a2 = app.clone();
    let out = tauri::async_runtime::spawn_blocking(move || export::frame(&a2, &p, t)).await.map_err(|e| e.to_string())??;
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
    let _ = std::fs::create_dir_all(&dir);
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
async fn trim_clip(app: AppHandle, path: String, start: f64, end: f64, mute_desktop: bool, mute_mic: bool, keep: Option<bool>) -> Result<clip::TrimResult, String> {
    let p = ensure_clip(&app, &path)?;
    let a2 = app.clone();
    let p2 = p.clone();
    let mut r = tauri::async_runtime::spawn_blocking(move || clip::trim(&a2, &p2, start, end, mute_desktop, mute_mic))
        .await
        .map_err(|e| e.to_string())??;
    if !keep.unwrap_or(false) {
        r.clip = replace_original(&app, &p, r.clip);
    }
    let _ = app.emit("clips-changed", ());
    Ok(r)
}

#[tauri::command]
async fn edit_clip(app: AppHandle, path: String, req: edit::Request) -> Result<ClipInfo, String> {
    let p = ensure_clip(&app, &path)?;
    let a2 = app.clone();
    let p2 = p.clone();
    let c = tauri::async_runtime::spawn_blocking(move || edit::edit(&a2, &p2, &req))
        .await
        .map_err(|e| e.to_string())??;
    let c = replace_original(&app, &p, c);
    let _ = app.emit("clips-changed", ());
    Ok(c)
}

/// After a trim or edit, the new file takes the original's place: the original
/// goes to the Recycle Bin and the new file gets its name (and star). Videos
/// opened from outside the clips folder are left alone, as are files the new
/// one didn't land next to.
fn replace_original(app: &AppHandle, orig: &std::path::Path, new: ClipInfo) -> ClipInfo {
    let lib = app.state::<Library>();
    let np = PathBuf::from(&new.path);
    if lib.is_opened(orig) || np.parent() != orig.parent() || crate::util::same_path(&np, orig) {
        return new;
    }
    let name = orig.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let fav = lib.is_favorite(orig);
    if let Err(e) = lib.delete(orig) {
        log::warn!("couldn't replace {}: {e}", orig.display());
        return new;
    }
    let np = match lib.rename(&np, &name) {
        Ok(p) => p,
        Err(e) => {
            log::warn!("couldn't give {} the original name: {e}", np.display());
            np
        }
    };
    if fav {
        lib.set_favorite(&np, true);
    }
    log::info!("replaced {} (original moved to the Recycle Bin)", orig.display());
    lib.info(&np).unwrap_or(new)
}

/// Opens any video file in the Player (a file picked, dropped or passed to
/// `glint <file>`).
#[tauri::command]
async fn open_video(app: AppHandle, path: String) -> Result<ClipInfo, String> {
    let p = PathBuf::from(match path.strip_prefix("file://") {
        Some(u) => media::percent_decode(u).ok_or("That isn't a file path")?,
        None => path,
    });
    let a2 = app.clone();
    let c = tauri::async_runtime::spawn_blocking(move || edit::open(&a2, &p))
        .await
        .map_err(|e| e.to_string())??;
    allow_asset_dir(&app, Path::new(&c.path).parent().unwrap_or(Path::new(".")));
    let _ = app.emit("clips-changed", ());
    Ok(c)
}

#[tauri::command]
fn set_meters(app: AppHandle, active: bool) {
    app.state::<Arc<meters::Meters>>().set(&app, active);
}

#[tauri::command]
fn suspend_hotkey(app: AppHandle, suspended: bool) {
    std::thread::spawn(move || app.state::<hotkeys::Hotkeys>().suspend(&app, suspended));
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
    window::show_main_at(&app, route);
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

/// `~/.config/autostart/glint.desktop`, for "Start with Windows" (start on login).
fn sync_autostart(enabled: bool) {
    if cfg!(debug_assertions) || util::running_from_build_dir() || util::profile().is_some() {
        return;
    }
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config"))
        .join("autostart");
    let file = dir.join("glint.desktop");
    if enabled {
        let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "glint".into());
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(
            &file,
            format!("[Desktop Entry]\nType=Application\nName=Glint\nExec={exe} --autostart\nIcon=glint\nX-GNOME-Autostart-enabled=true\n"),
        );
    } else {
        let _ = std::fs::remove_file(&file);
    }
}

fn shutdown(app: &AppHandle) {
    log::info!("shutting down");
    // Save a running recording before the recorder goes away.
    if app.try_state::<longrec::LongRecording>().is_some() {
        longrec::stop(app, true);
    }
    if let Some(hk) = app.try_state::<hotkeys::Hotkeys>() {
        hk.shutdown();
    }
    if let Some(m) = app.try_state::<Arc<meters::Meters>>() {
        m.stop();
    }
    if let Some(pt) = app.try_state::<Arc<PlayTime>>() {
        pt.save();
    }
    if app.try_state::<stream::Streaming>().is_some() {
        stream::stop(app);
    }
    if let Some(cam) = app.try_state::<camera::Camera>() {
        cam.stop_preview();
    }
    if let Some(rec) = app.try_state::<Arc<Recorder>>() {
        rec.shutdown();
    }
    let _ = std::fs::remove_file(util::control_socket());
    // Give gpu-screen-recorder a moment to exit cleanly.
    std::thread::sleep(std::time::Duration::from_millis(300));
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // `glint <video>` with Glint not running yet: open it once the window is up.
    let mut open_at_start: Option<String> = None;
    // `glint --save` and friends: hand the command to the running Glint and exit.
    if let Some(cmd) = ipc::command_from_args(&args) {
        match ipc::send(&cmd) {
            Ok(reply) if reply.starts_with("error") => {
                eprintln!("glint: {reply}");
                std::process::exit(1);
            }
            Ok(_) => std::process::exit(0),
            Err(_) if cmd == "quit" => std::process::exit(0),
            Err(_) if cmd.starts_with("save") => {
                eprintln!("glint: Glint isn't running, so there's nothing to save. Start it first.");
                std::process::exit(1);
            }
            Err(_) => open_at_start = cmd.strip_prefix("open ").map(|p| format!("open:{p}")), // start Glint
        }
    } else if util::profile().is_none() && ipc::send("show").is_ok() {
        // Already running: a plain launch just opens its window.
        std::process::exit(0);
    }

    logging::init();
    let launched_by_autostart = args.iter().any(|a| a == "--autostart");
    let store = SettingsStore::load();
    // Keep WebKitGTK's DMA-BUF renderer: without it every video frame is copied through the
    // CPU and the Player shows ~4 of 60 fps. (A machine where it draws a blank window can
    // still launch with WEBKIT_DISABLE_DMABUF_RENDERER=1.)

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(store)
        .manage(Library::new())
        .manage(clip::Saver::new())
        .manage(hotkeys::Hotkeys::default())
        .manage(camera::Camera::default())
        .manage(layout::ScreenPreview::default())
        .manage(stream::Streaming::default())
        .manage(longrec::LongRecording::default())
        .manage(markers::Markers::default())
        .manage(load::LoadMeter::default())
        .manage(Arc::new(meters::Meters::default()))
        .manage(Arc::new(PlayTime::load()))
        .setup(move |app| {
            let handle = app.handle().clone();
            let settings = app.state::<SettingsStore>().get();
            let _ = std::fs::create_dir_all(settings.output_dir());
            allow_asset_dir(&handle, &settings.output_dir());
            allow_asset_dir(&handle, &util::thumbs_dir());

            let rec = Recorder::new(handle.clone());
            app.manage(rec.clone());
            if let Err(e) = tray::create(&handle) {
                log::warn!("tray: {e}");
            }
            ipc::listen(handle.clone());
            media::start(handle.clone());
            hotkeys::start(handle.clone());
            meters::Meters::start(handle.clone());
            playtime::start(handle.clone());
            cleanup::start(handle.clone());
            sync_autostart(settings.start_with_windows);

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
                window::show_main(&handle);
            } else if open_at_start.is_some() {
                window::show_main_at_start(&handle, open_at_start.clone());
            } else if !launched_by_autostart {
                window::show_main(&handle);
            } else {
                // Started hidden in the tray: don't keep a WebView nobody is looking at.
                window::release_later(&handle, std::time::Duration::from_secs(10));
            }
            Ok(())
        })
        .on_window_event(|win, ev| {
            if win.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = ev {
                    log::debug!("main window: close requested (closing to the tray)");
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
            save_clip_len,
            cleanup_preview,
            recorder_load,
            cleanup_now,
            toggle_recording,
            record_toggle,
            record_pause,
            recording_status,
            layout_camera,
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
            export_social,
            save_frame,
            set_favorite,
            take_screenshot,
            open_folder,
            rename_clip,
            delete_clip,
            trim_clip,
            edit_clip,
            open_video,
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
            if code.is_none() {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => shutdown(app),
        _ => {}
    });
}
