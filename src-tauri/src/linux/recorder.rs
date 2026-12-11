//! Linux replay buffer: one long-running `gpu-screen-recorder -r N` keeps the
//! last N seconds of the screen and audio in RAM (encoded on the GPU). A save
//! asks it over its IPC socket for the last N seconds; it replies with the
//! file it wrote, which `clip.rs` then names and moves into the clips folder.
//!
//! The control thread owns the process: it restarts it when settings change
//! the command line (`run_key`), stops it while paused, and restarts it with
//! backoff when it dies.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::settings::{Quality, Settings, SettingsStore};
use crate::camera::{self, Camera};
use crate::longrec::{self, LongRecording};
use crate::util;

pub const GSR: &str = "gpu-screen-recorder";

/// Settings types shared with the Windows build (stored in settings.json).
pub mod encoder {
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[serde(rename_all = "lowercase")]
    pub enum EncoderKind {
        Nvenc,
        Amf,
        Qsv,
        Mf,
        X264,
    }

    impl EncoderKind {
        pub const ALL: [EncoderKind; 5] =
            [EncoderKind::Nvenc, EncoderKind::Amf, EncoderKind::Qsv, EncoderKind::Mf, EncoderKind::X264];

        pub fn id(self) -> &'static str {
            match self {
                EncoderKind::Nvenc => "nvenc",
                EncoderKind::Amf => "amf",
                EncoderKind::Qsv => "qsv",
                EncoderKind::Mf => "mf",
                EncoderKind::X264 => "x264",
            }
        }
        pub fn from_id(s: &str) -> Option<Self> {
            Self::ALL.into_iter().find(|k| k.id() == s)
        }
        pub fn label(self) -> &'static str {
            match self {
                EncoderKind::Nvenc => "NVENC",
                EncoderKind::Amf => "AMD (VAAPI)",
                EncoderKind::Qsv => "Intel (VAAPI)",
                EncoderKind::Mf => "Media Foundation",
                EncoderKind::X264 => "x264 (CPU)",
            }
        }
        /// FFmpeg encoder for re-encodes (trim off a keyframe).
        pub fn codec(self) -> &'static str {
            match self {
                EncoderKind::Nvenc => "h264_nvenc",
                EncoderKind::Amf | EncoderKind::Qsv => "h264_vaapi",
                _ => "libx264",
            }
        }
    }

    #[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
    #[serde(rename_all = "lowercase")]
    pub enum FramePath {
        Zerocopy,
        Download,
    }

    #[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
    #[serde(rename_all = "camelCase")]
    pub struct EncoderChoice {
        pub kind: EncoderKind,
        pub path: FramePath,
    }

    #[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
    #[serde(rename_all = "camelCase")]
    pub struct EncoderCache {
        pub fingerprint: String,
        pub best: Option<EncoderChoice>,
        pub working: Vec<EncoderChoice>,
    }

    /// The GPU encoder gpu-screen-recorder will use on this machine.
    pub fn gpu_kind() -> EncoderKind {
        let vendor = |v: &str| {
            std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten().any(|e| {
                std::fs::read_to_string(e.path().join("device/vendor")).map(|s| s.trim() == v).unwrap_or(false)
            })
        };
        if std::path::Path::new("/proc/driver/nvidia/version").exists() || vendor("0x10de") {
            EncoderKind::Nvenc
        } else if vendor("0x1002") {
            EncoderKind::Amf
        } else {
            EncoderKind::Qsv
        }
    }
}

/// Displays, from Hyprland (`hyprctl monitors -j`).
pub mod monitors {
    use serde::Serialize;

    #[derive(Serialize, Clone, Debug)]
    #[serde(rename_all = "camelCase")]
    pub struct MonitorInfo {
        /// Connector name, e.g. `eDP-1` (what gpu-screen-recorder's `-w` takes).
        pub id: String,
        pub name: String,
        pub width: u32,
        pub height: u32,
        pub x: i32,
        pub y: i32,
        pub primary: bool,
        pub adapter_idx: u32,
        pub output_idx: u32,
        pub adapter_name: String,
    }

    pub fn enumerate() -> ((), Vec<MonitorInfo>) {
        let mut out = Vec::new();
        if let Some(j) = crate::util::output_of("hyprctl", &["monitors", "-j"]) {
            if let Ok(serde_json::Value::Array(ms)) = serde_json::from_str::<serde_json::Value>(&j) {
                for (i, m) in ms.iter().enumerate() {
                    let id = m["name"].as_str().unwrap_or_default().to_string();
                    let desc = m["description"].as_str().unwrap_or_default();
                    let num = |k: &str| m[k].as_i64().unwrap_or(0);
                    out.push(MonitorInfo {
                        name: if desc.is_empty() { id.clone() } else { format!("{id} · {desc}") },
                        id,
                        width: num("width") as u32,
                        height: num("height") as u32,
                        x: num("x") as i32,
                        y: num("y") as i32,
                        primary: i == 0,
                        adapter_idx: 0,
                        output_idx: i as u32,
                        adapter_name: String::new(),
                    });
                }
            }
        }
        if out.is_empty() {
            // Not Hyprland: ask gpu-screen-recorder ("eDP-1|1920x1080").
            if let Some(s) = crate::util::output_of(super::GSR, &["--list-monitors"]) {
                for (i, l) in s.lines().enumerate() {
                    let Some((id, size)) = l.split_once('|') else { continue };
                    let (w, h) = size.split_once('x').unwrap_or(("0", "0"));
                    out.push(MonitorInfo {
                        id: id.into(),
                        name: id.into(),
                        width: w.parse().unwrap_or(0),
                        height: h.parse().unwrap_or(0),
                        x: 0,
                        y: 0,
                        primary: i == 0,
                        adapter_idx: 0,
                        output_idx: i as u32,
                        adapter_name: String::new(),
                    });
                }
            }
        }
        ((), out)
    }

    pub fn resolve<'a>(monitors: &'a [MonitorInfo], wanted: &str) -> Option<&'a MonitorInfo> {
        monitors.iter().find(|m| m.id == wanted).or_else(|| monitors.iter().find(|m| m.primary))
    }
}

/// The UI's camera block (no webcam overlay on Linux yet).
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CamStatus {
    pub enabled: bool,
    pub live: bool,
    pub name: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RecState {
    Starting,
    Recording,
    Paused,
    Error,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecStatus {
    pub state: RecState,
    pub encoder: Option<String>,
    pub encoder_label: Option<String>,
    pub zero_copy: bool,
    pub detecting: bool,
    pub error: Option<String>,
    pub monitor: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub buffered: f64,
    pub clip_length: u32,
    pub camera: CamStatus,
}

/// What a running gpu-screen-recorder was started with.
#[derive(Clone, PartialEq, Debug)]
struct RunConfig {
    args: Vec<String>,
    monitor: String,
    width: u32,
    height: u32,
    fps: u32,
    clip_length: u32,
    kind: encoder::EncoderKind,
    /// Audio track names in file order.
    tracks: Vec<String>,
    /// The camera drawn into the video, if any.
    camera: Option<camera::CameraInfo>,
    /// Where it's drawn: [x, y, w, h] pixels (saved with clips for the vertical export).
    cam_rect: Option<[u32; 4]>,
}

struct Ctl {
    paused: bool,
    shutdown: bool,
    /// Bumped by `apply()`; the control thread restarts when it changes.
    gen: u64,
    state: RecState,
    error: Option<String>,
    run: Option<RunConfig>,
    started: Option<Instant>,
    pid: Option<u32>,
}

pub struct Recorder {
    app: AppHandle,
    ctl: Mutex<Ctl>,
    cv: Condvar,
    saving: AtomicBool,
    req_id: AtomicU64,
}

impl Recorder {
    pub fn new(app: AppHandle) -> Arc<Self> {
        let _ = std::fs::create_dir_all(util::buffer_dir());
        let r = Arc::new(Recorder {
            app,
            ctl: Mutex::new(Ctl {
                paused: false,
                shutdown: false,
                gen: 0,
                state: RecState::Starting,
                error: None,
                run: None,
                started: None,
                pid: None,
            }),
            cv: Condvar::new(),
            saving: AtomicBool::new(false),
            req_id: AtomicU64::new(1),
        });
        let r2 = r.clone();
        std::thread::Builder::new()
            .name("gsr-control".into())
            .spawn(move || r2.control_loop())
            .expect("spawn recorder thread");
        r
    }

    /// Re-reads settings; restarts the recorder if its command line changed.
    pub fn apply(&self) {
        let mut c = self.ctl.lock();
        c.gen += 1;
        self.cv.notify_all();
    }

    pub fn set_paused(&self, paused: bool) {
        let mut c = self.ctl.lock();
        if c.paused != paused {
            c.paused = paused;
            c.gen += 1;
            self.cv.notify_all();
        }
        drop(c);
        self.emit();
        crate::tray::refresh(&self.app);
    }

    pub fn is_paused(&self) -> bool {
        self.ctl.lock().paused
    }

    pub fn shutdown(&self) {
        let pid = {
            let mut c = self.ctl.lock();
            c.shutdown = true;
            self.cv.notify_all();
            c.pid
        };
        if let Some(pid) = pid {
            util::signal_pid(pid, libc::SIGINT);
        }
    }

    pub fn status(&self) -> RecStatus {
        let c = self.ctl.lock();
        let s = self.app.state::<SettingsStore>().get();
        let run = c.run.as_ref();
        let kind = run.map(|r| r.kind);
        let state = if c.paused { RecState::Paused } else { c.state };
        RecStatus {
            state,
            encoder: kind.map(|k| k.id().to_string()),
            encoder_label: kind.map(|k| format!("{} · gpu-screen-recorder", k.label())),
            zero_copy: kind.map(|k| k != encoder::EncoderKind::X264).unwrap_or(false),
            detecting: false,
            error: c.error.clone(),
            monitor: run.map(|r| r.monitor.clone()),
            width: run.map(|r| r.width).unwrap_or(0),
            height: run.map(|r| r.height).unwrap_or(0),
            fps: run.map(|r| r.fps).unwrap_or(s.fps),
            buffered: match (state, c.started) {
                (RecState::Recording, Some(t)) => {
                    t.elapsed().as_secs_f64().min(run.map(|r| r.clip_length).unwrap_or(s.clip_length) as f64)
                }
                _ => 0.0,
            },
            clip_length: run.map(|r| r.clip_length).unwrap_or(s.clip_length),
            camera: {
                let cam = self.app.state::<Camera>();
                CamStatus {
                    enabled: s.webcam,
                    live: cam.live(),
                    name: run.and_then(|r| r.camera.as_ref().map(|c| c.name.clone())),
                    error: if s.webcam { cam.error() } else { None },
                }
            },
        }
    }

    fn emit(&self) {
        let _ = self.app.emit("status", self.status());
    }

    /// The audio tracks a save will contain, in order.
    pub fn tracks(&self) -> Vec<String> {
        self.ctl.lock().run.as_ref().map(|r| r.tracks.clone()).unwrap_or_default()
    }

    /// The recorder's process id while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.ctl.lock().pid
    }

    /// Where the camera is in what's being recorded now, if it's in it.
    pub fn cam_rect(&self) -> Option<[u32; 4]> {
        self.ctl.lock().run.as_ref().and_then(|r| r.cam_rect)
    }

    pub fn current_encoder(&self) -> Option<encoder::EncoderKind> {
        self.ctl.lock().run.as_ref().map(|r| r.kind)
    }

    /// Asks gpu-screen-recorder to write the last `secs` seconds (or the whole
    /// buffer) and returns the file it wrote. Blocks until it's on disk.
    pub fn save_replay(&self, secs: Option<u32>) -> Result<PathBuf, String> {
        {
            let c = self.ctl.lock();
            if c.paused {
                return Err("Clipping is paused".into());
            }
            if c.state != RecState::Recording {
                return Err(c.error.clone().unwrap_or_else(|| "Glint is still starting the recorder".into()));
            }
        }
        if self.saving.swap(true, Ordering::AcqRel) {
            return Err("A clip is already being saved".into());
        }
        let r = self.ipc_save(secs);
        self.saving.store(false, Ordering::Release);
        r
    }

    fn ipc_save(&self, secs: Option<u32>) -> Result<PathBuf, String> {
        let data = match secs {
            Some(s) if s > 0 => serde_json::json!({ "seconds": s }),
            _ => serde_json::Value::Null,
        };
        match self.ipc("save-replay", data) {
            Ok(Some(p)) if !p.is_empty() => Ok(PathBuf::from(p)),
            Ok(_) => Err("The recorder couldn't save the replay".into()),
            Err(e) => Err(e),
        }
    }

    /// True while the replay buffer is up (a request over its socket can work).
    pub fn is_running(&self) -> bool {
        let c = self.ctl.lock();
        c.state == RecState::Recording && !c.paused
    }

    /// One request over gpu-screen-recorder's control socket; the reply's `data`
    /// (a saved file's path, for the requests that save one).
    pub fn ipc(&self, name: &str, data: serde_json::Value) -> Result<Option<String>, String> {
        let mut sock = UnixStream::connect(util::gsr_socket()).map_err(|e| format!("The recorder isn't answering ({e})"))?;
        sock.set_read_timeout(Some(Duration::from_secs(60))).ok();
        let id = self.req_id.fetch_add(1, Ordering::Relaxed);
        let req = serde_json::json!({ "id": id, "name": name, "data": data });
        writeln!(sock, "{req}").map_err(|e| format!("The recorder isn't answering ({e})"))?;
        let mut reader = BufReader::new(sock);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).map_err(|e| format!("The recorder didn't answer ({e})"))? == 0 {
                return Err("The recorder closed the connection".into());
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else { continue };
            if v["id"].as_u64() != Some(id) {
                continue;
            }
            return match (v["result"].as_str(), v["data"].as_str()) {
                (Some("ok"), d) => Ok(d.map(str::to_string)),
                (_, Some(e)) => Err(format!("The recorder couldn't do that: {e}")),
                _ => Err("The recorder refused the request".into()),
            };
        }
    }

    // ------------------------------------------------------------ control

    fn control_loop(self: Arc<Self>) {
        let mut backoff = Duration::from_secs(1);
        loop {
            // Wait until we should be running.
            let gen = {
                let mut c = self.ctl.lock();
                while c.paused && !c.shutdown {
                    c.state = RecState::Paused;
                    c.started = None;
                    self.cv.wait(&mut c);
                }
                if c.shutdown {
                    return;
                }
                c.state = RecState::Starting;
                c.gen
            };
            self.emit();

            let cfg = self.config();
            let started_at = Instant::now();
            match self.run_once(&cfg, gen) {
                Exit::Restart => {
                    backoff = Duration::from_secs(1);
                }
                Exit::Shutdown => return,
                // The camera is busy or gone: carry on without it and say so.
                Exit::Died(err) if cfg.camera.is_some() && camera::is_camera_error(&err) => {
                    longrec::lost(&self.app, &err);
                    self.app.state::<Camera>().fail(&err);
                    self.emit();
                }
                Exit::Died(err) => {
                    log::warn!("gpu-screen-recorder exited: {err}");
                    longrec::lost(&self.app, &err);
                    {
                        let mut c = self.ctl.lock();
                        c.state = RecState::Error;
                        c.error = Some(err);
                        c.started = None;
                    }
                    self.emit();
                    crate::tray::refresh(&self.app);
                    if started_at.elapsed() > Duration::from_secs(60) {
                        backoff = Duration::from_secs(1);
                    }
                    // Wait out the backoff, but wake for settings / pause / quit.
                    let mut c = self.ctl.lock();
                    let _ = self.cv.wait_for(&mut c, backoff);
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }
        }
    }

    /// The command line the current settings (and camera holder) ask for.
    fn config(&self) -> RunConfig {
        let s = self.app.state::<SettingsStore>().get();
        let cam = if s.webcam { self.app.state::<Camera>().for_replay(&s, &camera::list()) } else { None };
        run_config(&s, cam.as_ref())
    }

    fn run_once(&self, cfg: &RunConfig, mut gen: u64) -> Exit {
        let sock = util::gsr_socket();
        let _ = std::fs::remove_file(&sock);
        log::info!("starting {GSR} {}", cfg.args.join(" "));
        let mut cmd = Command::new(GSR);
        cmd.args(&cfg.args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = match util::spawn_in_job(&mut cmd) {
            Ok(c) => c,
            Err(e) => return Exit::Died(format!("Couldn't start {GSR}: {e}")),
        };
        let pid = child.id();
        // Keep the last few stderr lines for the error message.
        let tail = Arc::new(Mutex::new(Vec::<String>::new()));
        if let Some(err) = child.stderr.take() {
            let tail = tail.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    log::debug!("gsr: {line}");
                    let mut t = tail.lock();
                    t.push(line);
                    if t.len() > 8 {
                        t.remove(0);
                    }
                }
            });
        }
        {
            let mut c = self.ctl.lock();
            c.pid = Some(pid);
            c.run = Some(cfg.clone());
            c.error = None;
        }

        let mut last_emit = Instant::now();
        let mut last_buffered = -1i64;
        let exit = loop {
            if let Ok(Some(st)) = child.try_wait() {
                let t = tail.lock();
                let msg = t
                    .iter()
                    .rev()
                    .find(|l| l.to_lowercase().contains("error"))
                    .or(t.last())
                    .cloned()
                    .unwrap_or_else(|| format!("stopped ({st})"));
                break Exit::Died(msg.trim_start_matches("gsr error: ").to_string());
            }
            {
                let mut c = self.ctl.lock();
                let recording = || self.app.state::<LongRecording>().active();
                if c.shutdown {
                    break Exit::Shutdown;
                }
                if c.paused {
                    drop(c);
                    // A recording in this process would be lost: save it first.
                    if recording() {
                        longrec::stop(&self.app, true);
                    }
                    break Exit::Restart;
                }
                if c.gen != gen {
                    // Only restart (and lose the buffer) if the command line changed.
                    let now = c.gen;
                    drop(c);
                    if self.config() != *cfg {
                        if !recording() {
                            break Exit::Restart;
                        }
                        // Not in the middle of a recording: it applies when it ends.
                        log::info!("settings change waits for the recording to end");
                    }
                    gen = now;
                    continue;
                }
                if c.state == RecState::Starting && sock.exists() {
                    c.state = RecState::Recording;
                    c.started = Some(Instant::now());
                    drop(c);
                    log::info!("replay buffer running ({}x{}@{} on {})", cfg.width, cfg.height, cfg.fps, cfg.monitor);
                    self.emit();
                    crate::tray::refresh(&self.app);
                } else {
                    let _ = self.cv.wait_for(&mut c, Duration::from_millis(250));
                }
            }
            // Let the UI's "buffered" meter fill up, once a second.
            let b = self.status().buffered as i64;
            if b != last_buffered && last_emit.elapsed() >= Duration::from_millis(900) {
                last_buffered = b;
                last_emit = Instant::now();
                self.emit();
            }
        };

        // Stop it: SIGINT ends replay mode without writing a file.
        if child.try_wait().ok().flatten().is_none() {
            util::signal_pid(pid, libc::SIGINT);
            let t = Instant::now();
            while child.try_wait().ok().flatten().is_none() {
                if t.elapsed() > Duration::from_secs(4) {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let mut c = self.ctl.lock();
        c.pid = None;
        c.started = None;
        exit
    }
}

enum Exit {
    Restart,
    Shutdown,
    Died(String),
}

/// CBR bitrate (kbps) for the quality preset, scaled from 1080p60.
fn bitrate_kbps(q: Quality, w: u32, h: u32, fps: u32) -> u32 {
    let base = match q {
        Quality::Performance => 12_000.0,
        Quality::Balanced => 20_000.0,
        Quality::Quality => 32_000.0,
    };
    let scale = (w.max(640) as f64 * h.max(360) as f64 * fps.max(30) as f64) / (1920.0 * 1080.0 * 60.0);
    (base * scale.clamp(0.35, 3.0)).round() as u32
}

fn mic_source(s: &Settings) -> String {
    match s.mic_device.as_str() {
        "" | "default" => "default_input".into(),
        id => format!("device:{id}"),
    }
}

fn run_config(s: &Settings, camera: Option<&camera::CameraInfo>) -> RunConfig {
    let (_, mons) = monitors::enumerate();
    let mon = monitors::resolve(&mons, &s.monitor).cloned();
    let (monitor, width, height) = match &mon {
        Some(m) => (m.id.clone(), m.width, m.height),
        None => ("screen".to_string(), 1920, 1080),
    };
    let kind = match encoder::EncoderKind::from_id(&s.encoder) {
        Some(encoder::EncoderKind::X264) => encoder::EncoderKind::X264,
        _ => encoder::gpu_kind(),
    };
    let fps = s.fps;
    let source = match camera {
        Some(cam) => format!("{monitor}|{}", camera::source(s, &cam.id, width, height)),
        None => monitor.clone(),
    };
    let mut args: Vec<String> = vec![
        "-w".into(),
        source,
        "-c".into(),
        "mp4".into(),
        "-k".into(),
        "h264".into(),
        "-f".into(),
        fps.to_string(),
        "-r".into(),
        s.clip_length.to_string(),
        "-replay-storage".into(),
        "ram".into(),
        "-bm".into(),
        "cbr".into(),
        "-q".into(),
        bitrate_kbps(s.quality, width, height, fps).to_string(),
        "-ac".into(),
        "aac".into(),
        "-cursor".into(),
        "yes".into(),
        "-v".into(),
        "no".into(),
        "-ipc".into(),
        util::gsr_socket().to_string_lossy().into_owned(),
        "-o".into(),
        util::buffer_dir().to_string_lossy().into_owned(),
        // Long recordings (see longrec.rs) are written here, then finished into the clips folder.
        "-ro".into(),
        crate::longrec::work_dir().to_string_lossy().into_owned(),
    ];
    if kind == encoder::EncoderKind::X264 {
        args.extend(["-encoder".into(), "cpu".into()]);
    } else {
        args.extend(["-fallback-cpu-encoding".into(), "yes".into()]);
    }
    // Same track layout as Windows: Mixed, Desktop, Microphone when both are on.
    let mut tracks = Vec::new();
    let desk = "default_output".to_string();
    let mic = mic_source(s);
    match (s.desktop_audio, s.mic_audio) {
        (true, true) => {
            args.extend(["-a".into(), format!("{desk}|{mic}"), "-a".into(), desk, "-a".into(), mic]);
            tracks = vec!["Mixed".into(), "Desktop".into(), "Microphone".into()];
        }
        (true, false) => {
            args.extend(["-a".into(), desk]);
            tracks.push("Desktop".into());
        }
        (false, true) => {
            args.extend(["-a".into(), mic]);
            tracks.push("Microphone".into());
        }
        (false, false) => {}
    }
    let cam_rect = camera.map(|_| camera::rect(s, width, height));
    RunConfig { args, monitor, width, height, fps, clip_length: s.clip_length, kind, tracks, camera: camera.cloned(), cam_rect }
}

/// Input devices for the microphone picker (`--list-audio-devices`).
pub fn list_inputs() -> Vec<crate::AudioDevice> {
    let mut out = Vec::new();
    if let Some(s) = util::output_of(GSR, &["--list-audio-devices"]) {
        for l in s.lines() {
            let Some((id, name)) = l.split_once('|') else { continue };
            if id.starts_with("default_") || id.ends_with(".monitor") {
                continue;
            }
            out.push(crate::AudioDevice { id: id.into(), name: name.into(), is_default: false });
        }
    }
    // Mark the default source.
    if let Some(def) = util::output_of("pactl", &["get-default-source"]) {
        let def = def.trim();
        for d in &mut out {
            d.is_default = d.id == def;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitrate_scales_with_pixels() {
        assert_eq!(bitrate_kbps(Quality::Balanced, 1920, 1080, 60), 20_000);
        assert!(bitrate_kbps(Quality::Balanced, 2560, 1440, 144) > 40_000);
        assert!(bitrate_kbps(Quality::Performance, 1280, 720, 30) >= 4_000);
    }

    #[test]
    fn both_audio_sources_make_three_tracks() {
        let s = Settings { desktop_audio: true, mic_audio: true, ..Settings::default() };
        let c = run_config(&s, None);
        assert_eq!(c.tracks, ["Mixed", "Desktop", "Microphone"]);
        assert!(c.args.windows(2).any(|w| w[0] == "-a" && w[1] == "default_output|default_input"));
        assert!(c.args.windows(2).any(|w| w[0] == "-r" && w[1] == s.clip_length.to_string()));
    }

    #[test]
    fn camera_joins_the_display_source() {
        let s = Settings { webcam: true, ..Settings::default() };
        let cam = camera::CameraInfo { id: "/dev/video2".into(), name: "Webcam".into() };
        let c = run_config(&s, Some(&cam));
        let w = &c.args[c.args.iter().position(|a| a == "-w").unwrap() + 1];
        assert!(w.contains("|/dev/video2;x="), "{w}");
        assert_eq!(c.camera, Some(cam));
        assert!(!run_config(&s, None).args.iter().any(|a| a.contains("/dev/video")));
    }
}
