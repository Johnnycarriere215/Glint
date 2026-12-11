//! Recordings on Linux, like OBS's Start / Stop Recording.
//!
//! A recording is its own gpu-screen-recorder next to the replay buffer (like
//! the stream), so it can have its own size, quality, container and folder,
//! can be paused and resumed (`set-paused` on its control socket, which replay
//! mode doesn't offer), and keeps running while clipping is paused. Clips keep
//! working the whole time. The webcam moves to the recording while it runs,
//! placed the same way as in clips and streams (see `camera.rs`).
//!
//! gpu-screen-recorder writes straight into the chosen folder (MKV, and MP4/MOV
//! with FFmpeg 8.1+, stay playable if the PC crashes); when it stops, the file
//! is remuxed (no video re-encode) to add Glint's name, track titles, game and
//! markers, like a clip.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::camera::{self, Camera};
use crate::clip::{Saver, Volumes};
use crate::recorder::{monitors, Recorder};
use crate::settings::{Settings, SettingsStore};
use crate::{library, toast, util};

const GSR: &str = "gpu-screen-recorder";

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatus {
    pub active: bool,
    /// Seconds recorded (time spent paused doesn't count).
    pub elapsed: f64,
    /// Windows only (long recordings at 720p); always false here.
    pub downscaled: bool,
    pub finishing: bool,
    pub paused: bool,
    /// The webcam is drawn into this recording.
    pub camera: bool,
    pub width: u32,
    pub height: u32,
    /// "mp4" | "mkv" | "mov"
    pub format: String,
}

struct Running {
    id: u64,
    child: Arc<Mutex<Child>>,
    pid: u32,
    /// Last stderr lines of gpu-screen-recorder, for errors.
    tail: Arc<Mutex<Vec<String>>>,
    /// The file gpu-screen-recorder is writing.
    file: PathBuf,
    sock: PathBuf,
    spawned: Instant,
    started: Instant,
    paused_for: Duration,
    paused_at: Option<Instant>,
    when: chrono::DateTime<chrono::Local>,
    game: Option<String>,
    /// Where the camera is drawn, [x, y, w, h] in video pixels.
    cam: Option<[u32; 4]>,
    /// The recording holds the camera (and has to give it back).
    holds_camera: bool,
    tracks: Vec<String>,
    dir: PathBuf,
    ext: String,
    width: u32,
    height: u32,
}

impl Running {
    fn elapsed(&self) -> Duration {
        let paused_now = self.paused_at.map(|t| t.elapsed()).unwrap_or_default();
        self.started.elapsed().saturating_sub(self.paused_for + paused_now)
    }
}

#[derive(Default)]
pub struct LongRecording {
    running: Mutex<Option<Running>>,
    finishing: AtomicBool,
    next_id: AtomicU64,
}

impl LongRecording {
    pub fn active(&self) -> bool {
        self.running.lock().is_some()
    }

    pub fn status(&self) -> RecordingStatus {
        let r = self.running.lock();
        let mut st = RecordingStatus { finishing: self.finishing.load(Ordering::Acquire), ..Default::default() };
        if let Some(r) = r.as_ref() {
            st.active = true;
            st.elapsed = r.elapsed().as_secs_f64();
            st.paused = r.paused_at.is_some();
            st.camera = r.cam.is_some();
            st.width = r.width;
            st.height = r.height;
            st.format = r.ext.clone();
        }
        st
    }
}

fn emit(app: &AppHandle) {
    let _ = app.emit("recording", app.state::<LongRecording>().status());
    crate::tray::refresh(app);
}

/// "12:34" or "1:02:03".
pub fn clock(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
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

/// The video size for a display of `mw`×`mh` at the chosen height (even sizes for H.264).
fn out_size(s: &Settings, mw: u32, mh: u32) -> (u32, u32) {
    if s.rec_height == 0 || s.rec_height >= mh {
        return (mw & !1, mh & !1);
    }
    let h = s.rec_height & !1;
    let w = ((h as f64 * mw as f64 / mh.max(1) as f64).round() as u32) & !1;
    (w, h)
}

/// The gpu-screen-recorder command line for a recording into `file`; also the
/// audio track names.
fn rec_args(s: &Settings, mon: &str, w: u32, h: u32, camera: Option<&str>, file: &Path, sock: &Path) -> (Vec<String>, Vec<String>) {
    let source = match camera {
        Some(dev) => format!("{mon}|{}", camera::source(s, dev, w, h)),
        None => mon.to_string(),
    };
    let (bm, q) = match s.rec_quality.as_str() {
        "clips" => ("cbr", crate::recorder::bitrate_kbps(s.quality, w, h, s.fps).to_string()),
        q => ("qp", q.to_string()),
    };
    let mut args: Vec<String> = [
        "-w", &source, "-s", &format!("{w}x{h}"), "-f", &s.fps.to_string(), "-k", "h264", "-bm", bm, "-q", &q,
        "-ac", "aac", "-cursor", "yes", "-v", "no",
    ]
    .iter()
    .map(|a| a.to_string())
    .collect();
    let cpu = s.encoder == crate::recorder::encoder::EncoderKind::X264.id();
    if cpu {
        args.extend(["-encoder".into(), "cpu".into()]);
    } else {
        args.extend(["-fallback-cpu-encoding".into(), "yes".into()]);
    }
    let tracks = crate::recorder::audio_args(s, &mut args);
    args.extend(["-ipc".into(), sock.to_string_lossy().into_owned()]);
    // The container follows the file's extension.
    args.extend(["-o".into(), file.to_string_lossy().into_owned()]);
    (args, tracks)
}

fn spawn(args: &[String]) -> Result<(Child, Arc<Mutex<Vec<String>>>), String> {
    log::info!("starting recording: {GSR} {}", args.join(" "));
    let mut cmd = Command::new(GSR);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = util::spawn_in_job(&mut cmd).map_err(|e| format!("Couldn't start {GSR}: {e}"))?;
    let tail = Arc::new(Mutex::new(Vec::<String>::new()));
    if let Some(err) = child.stderr.take() {
        let tail = tail.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                log::debug!("recording gsr: {line}");
                let mut t = tail.lock();
                t.push(line);
                if t.len() > 8 {
                    t.remove(0);
                }
            }
        });
    }
    Ok((child, tail))
}

fn last_error(tail: &Mutex<Vec<String>>) -> String {
    let t = tail.lock();
    t.iter()
        .rev()
        .find(|l| l.to_lowercase().contains("error"))
        .or(t.last())
        .cloned()
        .unwrap_or_else(|| "The recorder stopped.".into())
        .trim_start_matches("gsr error: ")
        .to_string()
}

pub fn start(app: &AppHandle) -> Result<(), String> {
    let lr = app.state::<LongRecording>();
    if lr.finishing.load(Ordering::Acquire) {
        return Err("The last recording is still being saved".into());
    }
    if lr.active() {
        return Ok(());
    }
    let s = app.state::<SettingsStore>().get();
    let (_, mons) = monitors::enumerate();
    let mon = monitors::resolve(&mons, &s.monitor).cloned().ok_or("No display found to record.")?;
    let (w, h) = out_size(&s, mon.width, mon.height);
    let dir = s.rec_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    let when = chrono::Local::now();
    let ext = s.rec_format.clone();
    let taken = |_: &Path| false;
    let file = util::unique_path(&dir, &format!("Recording {} (in progress)", when.format("%Y-%m-%d %H-%M-%S")), &ext, &taken);
    let sock = util::recording_socket();
    let _ = std::fs::remove_file(&sock);

    // The camera comes along unless the stream or the layout editor has it.
    let cam = app.state::<Camera>();
    let dev = if s.webcam && !cam.streaming() && !cam.editing() { camera::device(&s, &camera::list()) } else { None };
    if dev.is_some() {
        cam.set_recording(true);
        let rec = app.state::<Arc<Recorder>>();
        rec.apply();
        // Wait for the replay buffer to let go of it.
        let t = Instant::now();
        while rec.cam_rect().is_some() && !rec.is_paused() && t.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let (args, tracks) = rec_args(&s, &mon.id, w, h, dev.as_ref().map(|d| d.id.as_str()), &file, &sock);
    // gpu-screen-recorder is started (and watched) by the recording's own
    // thread: its parent-death signal fires when the *thread* that spawned it
    // ends, and callers here are short-lived threads.
    let id = lr.next_id.fetch_add(1, Ordering::Relaxed);
    let (spawned_tx, spawned_rx) = std::sync::mpsc::channel();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<bool>();
    let a2 = app.clone();
    let thread = std::thread::Builder::new().name("recording".into()).spawn(move || {
        let _ = spawned_tx.send(spawn(&args));
        if ready_rx.recv() == Ok(true) {
            watch(a2, id);
        }
    });
    let spawned = match thread {
        Ok(_) => spawned_rx.recv().unwrap_or_else(|_| Err("The recording thread stopped".into())),
        Err(e) => Err(e.to_string()),
    };
    let (child, tail) = match spawned {
        Ok(c) => c,
        Err(e) => {
            let _ = ready_tx.send(false);
            give_back_camera(app, dev.is_some());
            return Err(e);
        }
    };
    let now = Instant::now();
    *lr.running.lock() = Some(Running {
        id,
        pid: child.id(),
        child: Arc::new(Mutex::new(child)),
        tail,
        file,
        sock,
        spawned: now,
        started: now,
        paused_for: Duration::ZERO,
        paused_at: None,
        when,
        game: crate::game::foreground(),
        cam: dev.as_ref().map(|_| camera::rect(&s, w, h)),
        holds_camera: dev.is_some(),
        tracks,
        dir,
        ext,
        width: w,
        height: h,
    });
    log::info!("recording started ({w}x{h}@{} {}, {})", s.fps, s.rec_format, s.rec_quality);
    let _ = ready_tx.send(true);
    emit(app);
    toast::show_message(app, "Recording", "Stop it on Home, in the tray or with your record key.");
    Ok(())
}

/// Runs on the recording's own thread (see `start`): ticks the tray clock, and
/// notices a recorder that stopped on its own (a camera it couldn't open is
/// dropped once, right after the start, and the recorder restarted from here).
fn watch(app: AppHandle, id: u64) {
    let lr = app.state::<LongRecording>();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let mut slot = lr.running.lock();
        let Some(run) = slot.as_mut().filter(|r| r.id == id) else { return };
        let exited = run.child.lock().try_wait().ok().flatten().is_some();
        if !exited {
            drop(slot);
            crate::tray::refresh(&app);
            continue;
        }
        let err = last_error(&run.tail);
        if run.cam.is_some() && camera::is_camera_error(&err) && run.spawned.elapsed() < Duration::from_secs(10) {
            // Record without the camera instead.
            log::warn!("recording camera: {err}");
            let s = app.state::<SettingsStore>().get();
            let _ = std::fs::remove_file(&run.file);
            let (_, mons) = monitors::enumerate();
            let mon = monitors::resolve(&mons, &s.monitor).map(|m| m.id.clone()).unwrap_or_else(|| "screen".into());
            let (args, tracks) = rec_args(&s, &mon, run.width, run.height, None, &run.file, &run.sock);
            if let Ok((child, tail)) = spawn(&args) {
                let held = run.holds_camera;
                run.pid = child.id();
                run.child = Arc::new(Mutex::new(child));
                run.tail = tail;
                run.tracks = tracks;
                run.cam = None;
                run.holds_camera = false;
                run.spawned = Instant::now();
                run.started = Instant::now();
                run.paused_for = Duration::ZERO;
                run.paused_at = None;
                drop(slot);
                app.state::<Camera>().fail(&err);
                give_back_camera(&app, held);
                emit(&app);
                toast::show_message(&app, "Recording without the camera", &camera::friendly_error(&err));
                continue;
            }
        }
        drop(slot);
        log::warn!("recorder stopped during a recording: {err}");
        end(&app, false, 0, Some(err));
        return;
    }
}

/// Pauses or resumes the recording. Paused time isn't in the file.
pub fn toggle_pause(app: &AppHandle) -> Result<RecordingStatus, String> {
    let lr = app.state::<LongRecording>();
    {
        let mut slot = lr.running.lock();
        let run = slot.as_mut().ok_or("Nothing is being recorded")?;
        let pause = run.paused_at.is_none();
        ipc(&run.sock, "set-paused", serde_json::Value::Bool(pause))?;
        if pause {
            run.paused_at = Some(Instant::now());
        } else if let Some(t) = run.paused_at.take() {
            run.paused_for += t.elapsed();
        }
        log::info!("recording {}", if pause { "paused" } else { "resumed" });
    }
    emit(app);
    Ok(lr.status())
}

/// One request on the recording's control socket.
fn ipc(sock: &Path, name: &str, data: serde_json::Value) -> Result<(), String> {
    let mut s = UnixStream::connect(sock).map_err(|e| format!("The recorder isn't answering ({e})"))?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    writeln!(s, "{}", serde_json::json!({ "id": 1, "name": name, "data": data })).map_err(|e| format!("The recorder isn't answering ({e})"))?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).map_err(|e| format!("The recorder didn't answer ({e})"))?;
    let v: serde_json::Value = serde_json::from_str(line.trim()).map_err(|_| "The recorder didn't answer".to_string())?;
    match v["result"].as_str() {
        Some("ok") => Ok(()),
        _ => Err(format!("The recorder couldn't do that: {}", v["data"].as_str().unwrap_or("refused"))),
    }
}

fn give_back_camera(app: &AppHandle, held: bool) {
    if held {
        app.state::<Camera>().set_recording(false);
        app.state::<Arc<Recorder>>().apply();
    }
}

/// Stops the recording and saves it (in the background unless `wait`). Safe to
/// call when none runs.
pub fn stop(app: &AppHandle, wait: bool) {
    end(app, wait, 0, None);
}

/// Like [`stop`], leaving out the last `tail` seconds (an automatic recording's
/// wait after the game closed).
pub fn stop_trimmed(app: &AppHandle, wait: bool, tail: u64) {
    end(app, wait, tail, None);
}

fn end(app: &AppHandle, wait: bool, tail: u64, died: Option<String>) {
    let lr = app.state::<LongRecording>();
    let Some(run) = lr.running.lock().take() else { return };
    lr.finishing.store(true, Ordering::Release);
    emit(app);
    let secs = run.elapsed().as_secs().saturating_sub(tail).max(1);
    let keep = (tail > 0).then_some(secs as f64);
    // SIGINT stops and saves; wait for the file to be closed.
    if died.is_none() {
        util::signal_pid(run.pid, libc::SIGINT);
    }
    let t = Instant::now();
    while run.child.lock().try_wait().ok().flatten().is_none() {
        if t.elapsed() > Duration::from_secs(60) {
            log::warn!("recorder didn't stop; killing it");
            let mut c = run.child.lock();
            let _ = c.kill();
            let _ = c.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_file(&run.sock);
    give_back_camera(app, run.holds_camera);
    let app = app.clone();
    let worker = std::thread::spawn(move || {
        let r = finish(&app, &run, secs, keep);
        app.state::<LongRecording>().finishing.store(false, Ordering::Release);
        emit(&app);
        match r {
            Ok(path) => {
                let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                log::info!("recording saved: {} ({secs}s)", path.display());
                let _ = app.emit("clips-changed", ());
                let title = match &died {
                    Some(_) => format!("Recording stopped · {} saved", clock(secs)),
                    None => format!("Recording saved · {}", clock(secs)),
                };
                toast::show_message(&app, &title, &name);
            }
            Err(e) => {
                log::warn!("recording failed: {e}");
                let why = died.as_deref().unwrap_or(&e);
                toast::show_message(&app, "Couldn't save the recording", why);
            }
        }
    });
    if wait {
        let _ = worker.join();
    }
}

/// Names and labels the finished file in its folder; returns where it is.
fn finish(app: &AppHandle, run: &Running, secs: u64, keep: Option<f64>) -> Result<PathBuf, String> {
    let src = &run.file;
    if std::fs::metadata(src).map(|m| m.len() == 0).unwrap_or(true) {
        let _ = std::fs::remove_file(src);
        return Err("Nothing was recorded.".into());
    }
    let mut s = app.state::<SettingsStore>().get();
    // "{length}" in the name pattern is the recording's length here.
    s.clip_length = secs.max(1) as u32;
    let stem = s.clip_stem(run.when, run.game.as_deref());
    let mp4 = run.ext == "mp4";
    let saver = app.state::<Saver>();
    let out = if mp4 {
        saver.reserve(&run.dir, &stem)
    } else {
        let taken = |_: &Path| false;
        util::unique_path(&run.dir, &stem, &run.ext, &taken)
    };
    let marks = app.state::<crate::markers::Markers>().between(run.started, run.started + Duration::from_secs(secs + 1));
    let vol = Volumes { desktop: s.desktop_volume, mic: s.mic_volume };
    let r = match remux(src, &out, run, &marks, vol, keep) {
        Ok(()) => {
            let _ = std::fs::remove_file(src);
            Ok(())
        }
        // Keep the footage under its final name, unlabeled.
        Err(e) => {
            log::warn!("recording remux failed ({e}); keeping the file as recorded");
            std::fs::rename(src, &out).map_err(|e| format!("Couldn't name the recording: {e}"))
        }
    };
    if mp4 {
        saver.release(&out);
    }
    r?;
    if mp4 {
        app.state::<library::Library>().remember(&out);
    }
    Ok(out)
}

/// `-map`/codec arguments: a stream copy, or the audio rebuilt at the volume
/// sliders' levels (like a clip; gpu-screen-recorder can't set per-source volume).
fn stream_args(tracks: &[String], vol: Volumes) -> Vec<String> {
    let changed = |v: f32| (v - 1.0).abs() > 0.005;
    let vf = |v: f32| format!("volume={v:.3}");
    let names: Vec<&str> = tracks.iter().map(|t| t.as_str()).collect();
    let mut a: Vec<String> = Vec::new();
    let mut push = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    match names.as_slice() {
        ["Mixed", "Desktop", "Microphone"] if changed(vol.desktop) || changed(vol.mic) => {
            let fc = format!(
                "[0:a:1]{},asplit=2[d1][d2];[0:a:2]{},asplit=2[m1][m2];[d1][m1]amix=inputs=2:normalize=0:duration=longest[mix]",
                vf(vol.desktop),
                vf(vol.mic)
            );
            push(&["-filter_complex", &fc, "-map", "0:v", "-map", "[mix]", "-map", "[d2]", "-map", "[m2]"]);
        }
        ["Desktop"] if changed(vol.desktop) => push(&["-map", "0", "-filter:a:0", &vf(vol.desktop)]),
        ["Microphone"] if changed(vol.mic) => push(&["-map", "0", "-filter:a:0", &vf(vol.mic)]),
        _ => {
            push(&["-map", "0", "-c", "copy"]);
            return a;
        }
    }
    push(&["-c:v", "copy", "-c:a", "aac", "-b:a", "160k"]);
    a
}

fn remux_args(src: &Path, part: &Path, run: &Running, marks: &[f64], vol: Volumes, keep: Option<f64>) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-i"].iter().map(|s| s.to_string()).collect();
    a.push(src.to_string_lossy().into_owned());
    a.extend(stream_args(&run.tracks, vol));
    a.extend(["-metadata:s:v:0", "handler_name=Glint Video"].iter().map(|s| s.to_string()));
    for (i, name) in run.tracks.iter().enumerate() {
        a.extend([format!("-metadata:s:a:{i}"), format!("title={name}")]);
        a.extend([format!("-metadata:s:a:{i}"), format!("handler_name={name}")]);
        a.extend([format!("-disposition:a:{i}"), if i == 0 { "default".into() } else { "0".into() }]);
    }
    if let Some(g) = &run.game {
        a.extend(["-metadata".into(), format!("{}={g}", library::GAME_KEY)]);
    }
    if let Some([x, y, w, h]) = run.cam {
        a.extend(["-metadata".into(), format!("{}={x},{y},{w},{h}", library::CAM_KEY)]);
    }
    if let Some(m) = crate::markers::encode(marks) {
        a.extend(["-metadata".into(), format!("{}={m}", library::MARKERS_KEY)]);
    }
    if let Some(t) = keep.filter(|t| *t > 1.0) {
        a.extend(["-t".into(), format!("{t:.3}")]);
    }
    let fmt: &[&str] = match run.ext.as_str() {
        "mkv" => &["-f", "matroska"],
        "mov" => &["-movflags", "+faststart+use_metadata_tags", "-f", "mov"],
        _ => &["-movflags", "+faststart+use_metadata_tags", "-f", "mp4"],
    };
    a.extend(fmt.iter().map(|s| s.to_string()));
    a.push(part.to_string_lossy().into_owned());
    a
}

fn remux(src: &Path, out: &Path, run: &Running, marks: &[f64], vol: Volumes, keep: Option<f64>) -> Result<(), String> {
    let part = out.with_file_name(format!(".{}.part", out.file_name().unwrap_or_default().to_string_lossy()));
    let a = remux_args(src, &part, run, marks, vol, keep);
    // A copy runs at disk speed: allow 5 minutes plus 1 s per 20 MB.
    let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    let timeout = Duration::from_secs(300 + size / 20_000_000);
    let o = util::run_ffmpeg(&a, timeout).map_err(|e| format!("Couldn't run FFmpeg: {e}"))?;
    if !o.ok {
        let _ = std::fs::remove_file(&part);
        return Err(util::last_lines(&o.stderr, 2));
    }
    std::fs::rename(&part, out).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_follows_the_height_setting() {
        let mut s = Settings::default();
        assert_eq!(out_size(&s, 2560, 1440), (2560, 1440));
        s.rec_height = 1080;
        assert_eq!(out_size(&s, 2560, 1440), (1920, 1080));
        s.rec_height = 1440;
        assert_eq!(out_size(&s, 1920, 1080), (1920, 1080));
        s.rec_height = 720;
        assert_eq!(out_size(&s, 3440, 1440), (1720, 720));
    }

    #[test]
    fn command_line() {
        let s = Settings { webcam: true, rec_quality: "ultra".into(), rec_height: 720, ..Settings::default() };
        let (a, tracks) = rec_args(&s, "DP-1", 1280, 720, Some("/dev/video2"), Path::new("/v/r.mkv"), Path::new("/run/s.sock"));
        let get = |k: &str| a[a.iter().position(|x| x == k).unwrap() + 1].clone();
        assert_eq!(get("-s"), "1280x720");
        assert_eq!(get("-bm"), "qp");
        assert_eq!(get("-q"), "ultra");
        assert_eq!(get("-o"), "/v/r.mkv");
        assert_eq!(get("-ipc"), "/run/s.sock");
        assert!(get("-w").starts_with("DP-1|/dev/video2;"), "{}", get("-w"));
        assert!(!a.iter().any(|x| x == "-r"), "not a replay");
        assert_eq!(tracks.len(), crate::recorder::audio_args(&s, &mut Vec::new()).len());

        let s = Settings { rec_quality: "clips".into(), ..Settings::default() };
        let (a, _) = rec_args(&s, "DP-1", 1920, 1080, None, Path::new("/v/r.mp4"), Path::new("/s"));
        let get = |k: &str| a[a.iter().position(|x| x == k).unwrap() + 1].clone();
        assert_eq!(get("-bm"), "cbr");
        assert_eq!(get("-w"), "DP-1");
        assert!(get("-q").parse::<u32>().unwrap() > 1000);
    }

    #[test]
    fn clocks() {
        assert_eq!(clock(5), "0:05");
        assert_eq!(clock(754), "12:34");
        assert_eq!(clock(3723), "1:02:03");
    }
}
