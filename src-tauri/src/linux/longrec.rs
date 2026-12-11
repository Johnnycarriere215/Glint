//! Long recordings on Linux: the replay's own gpu-screen-recorder writes a full
//! recording alongside the buffer (`start-replay-recording` over its control
//! socket, with `-ro`), so there's no second capture and the clip key keeps
//! working while it runs. The file is finished like a clip (metadata, track
//! names, volumes) and lands in the clips folder.
//!
//! The recorder holds off restarts for settings changes while a recording runs,
//! and saves it first when it has to stop (pause, quit).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::clip::{self, Saver, Volumes};
use crate::recorder::Recorder;
use crate::settings::SettingsStore;
use crate::{toast, util};

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatus {
    pub active: bool,
    pub elapsed: f64,
    pub downscaled: bool,
    pub finishing: bool,
}

struct Running {
    started: Instant,
    cam: Option<[u32; 4]>,
    when: chrono::DateTime<chrono::Local>,
    game: Option<String>,
}

#[derive(Default)]
pub struct LongRecording {
    running: Mutex<Option<Running>>,
    finishing: AtomicBool,
}

impl LongRecording {
    pub fn active(&self) -> bool {
        self.running.lock().is_some()
    }

    pub fn status(&self) -> RecordingStatus {
        let r = self.running.lock();
        RecordingStatus {
            active: r.is_some(),
            elapsed: r.as_ref().map(|r| r.started.elapsed().as_secs_f64()).unwrap_or(0.0),
            downscaled: false,
            finishing: self.finishing.load(Ordering::Acquire),
        }
    }
}

fn emit(app: &AppHandle) {
    let _ = app.emit("recording", app.state::<LongRecording>().status());
    crate::tray::refresh(app);
}

/// Starts or stops a recording.
pub fn toggle(app: &AppHandle) -> Result<RecordingStatus, String> {
    let lr = app.state::<LongRecording>();
    if lr.active() {
        stop(app, false);
    } else {
        start(app)?;
    }
    Ok(lr.status())
}

pub fn start(app: &AppHandle) -> Result<(), String> {
    let lr = app.state::<LongRecording>();
    if lr.finishing.load(Ordering::Acquire) {
        return Err("The last recording is still being saved".into());
    }
    let rec = app.state::<std::sync::Arc<Recorder>>();
    if !rec.is_running() {
        return Err("The recorder isn't running (clipping is paused or starting)".into());
    }
    rec.ipc("start-replay-recording", serde_json::Value::Null)?;
    *lr.running.lock() = Some(Running { started: Instant::now(), cam: rec.cam_rect(), when: chrono::Local::now(), game: crate::game::foreground() });
    log::info!("long recording started");
    emit(app);
    toast::show_message(app, "Recording", "Press the record key again, or use the tray, to stop.");
    Ok(())
}

/// Stops the recording and saves it (in the background unless `wait`). Safe to
/// call when none runs.
pub fn stop(app: &AppHandle, wait: bool) {
    stop_trimmed(app, wait, 0);
}

/// Like [`stop`], leaving out the last `tail` seconds (an automatic recording's
/// wait after the game closed).
pub fn stop_trimmed(app: &AppHandle, wait: bool, tail: u64) {
    let lr = app.state::<LongRecording>();
    let Some(run) = lr.running.lock().take() else { return };
    lr.finishing.store(true, Ordering::Release);
    emit(app);
    let secs = run.started.elapsed().as_secs().saturating_sub(tail).max(1);
    let keep = (tail > 0).then_some(secs as f64);
    let rec = app.state::<std::sync::Arc<Recorder>>();
    let tracks = rec.tracks();
    // Blocks until gpu-screen-recorder has closed the file.
    let res = rec.ipc("stop-replay-recording", serde_json::Value::Null);
    // Settings changes held back while recording can apply now.
    rec.apply();
    let app = app.clone();
    let worker = std::thread::spawn(move || {
        let r = res.and_then(|p| p.ok_or_else(|| "The recorder didn't say where it saved".to_string())).and_then(|src| {
            let src = std::path::PathBuf::from(src);
            let r = finish(&app, &src, &run, secs, &tracks, keep);
            let _ = std::fs::remove_file(&src);
            r
        });
        app.state::<LongRecording>().finishing.store(false, Ordering::Release);
        emit(&app);
        match r {
            Ok(info) => {
                log::info!("recording saved: {} ({secs}s)", info.path);
                let _ = app.emit("clips-changed", ());
                toast::show_message(&app, &format!("Recording saved · {}:{:02}", secs / 60, secs % 60), &info.name);
            }
            Err(e) => {
                log::warn!("recording failed: {e}");
                toast::show_message(&app, "Couldn't save the recording", &e);
            }
        }
    });
    if wait {
        let _ = worker.join();
    }
}

fn finish(
    app: &AppHandle,
    src: &std::path::Path,
    run: &Running,
    secs: u64,
    tracks: &[String],
    keep: Option<f64>,
) -> Result<crate::library::ClipInfo, String> {
    let mut s = app.state::<SettingsStore>().get();
    // "{length}" in the name pattern is the recording's length here.
    s.clip_length = secs.max(1) as u32;
    let out_dir = s.output_dir();
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("Couldn't create {}: {e}", out_dir.display()))?;
    let saver = app.state::<Saver>();
    let out = saver.reserve(&out_dir, &s.clip_stem(run.when, run.game.as_deref()));
    let marks = app.state::<crate::markers::Markers>().between(run.started, run.started + std::time::Duration::from_secs(secs + 1));
    let r = clip::finalize(src, &out, tracks, run.game.as_deref(), Volumes { desktop: s.desktop_volume, mic: s.mic_volume }, &marks, run.cam, keep);
    saver.release(&out);
    r?;
    let lib = app.state::<crate::library::Library>();
    lib.remember(&out);
    lib.info(&out).ok_or_else(|| "The saved recording is unreadable".into())
}

/// The folder gpu-screen-recorder writes recordings to before they're finished.
pub fn work_dir() -> std::path::PathBuf {
    util::buffer_dir()
}

/// The recorder died mid-recording: forget it (gpu-screen-recorder couldn't finish the file).
pub fn lost(app: &AppHandle, why: &str) {
    if app.state::<LongRecording>().running.lock().take().is_some() {
        log::warn!("recording lost: {why}");
        emit(app);
        toast::show_message(app, "Recording stopped", why);
    }
}
