//! Live streaming on Linux: Twitch, YouTube or any RTMP(S) server.
//!
//! This is the only part of Glint that uses the network, and only between
//! "Go live" and "End stream". The stream is its own gpu-screen-recorder next
//! to the replay buffer (FLV over RTMP, constant bitrate), so clipping keeps
//! working while live and a slow connection can't stall the buffer. The camera
//! moves to the stream while live (see `camera.rs`).
//!
//! The stream key is kept in its own file that only the user can read
//! (mode 0600), never in settings.json and never sent to the UI.

use std::io::{BufRead, BufReader};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::camera::{self, Camera};
use crate::recorder::{monitors, Recorder};
use crate::settings::{Settings, SettingsStore};
use crate::{toast, util};

const GSR: &str = "gpu-screen-recorder";
/// Reconnect attempts after the connection drops before giving up.
const MAX_RETRIES: u32 = 5;

#[derive(Serialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum StreamState {
    #[default]
    Off,
    Connecting,
    Live,
    Reconnecting,
    Error,
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct StreamStatus {
    pub state: StreamState,
    /// Seconds live.
    pub elapsed: f64,
    /// Measured upload rate (kbps).
    pub kbps: f64,
    pub dropped: u64,
    pub error: Option<String>,
    /// e.g. "Twitch"
    pub service: String,
    /// A stream key is saved.
    pub key_set: bool,
}

#[derive(Default)]
pub struct Streaming {
    status: Mutex<StreamStatus>,
    stop: Mutex<Option<Arc<AtomicBool>>>,
    pid: Arc<Mutex<Option<u32>>>,
}

impl Streaming {
    pub fn status(&self) -> StreamStatus {
        let mut s = self.status.lock().clone();
        s.key_set = key_path().exists();
        s
    }

    pub fn is_on(&self) -> bool {
        self.stop.lock().is_some()
    }
}

fn set(app: &AppHandle, f: impl FnOnce(&mut StreamStatus)) {
    let st = {
        let s = app.state::<Streaming>();
        f(&mut s.status.lock());
        s.status()
    };
    let _ = app.emit("stream", &st);
    crate::tray::refresh(app);
}

pub fn service_label(s: &Settings) -> String {
    match s.stream_service.as_str() {
        "twitch" => "Twitch".into(),
        "youtube" => "YouTube".into(),
        _ => "your server".into(),
    }
}

/// Go live / end stream (shortcut, tray, UI). Never blocks.
pub fn toggle(app: &AppHandle) {
    if app.state::<Streaming>().is_on() {
        stop(app);
    } else if let Err(e) = start(app) {
        set(app, |s| {
            s.state = StreamState::Error;
            s.error = Some(e.clone());
        });
        toast::show_message(app, "Couldn't go live", &e);
    }
}

pub fn start(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<Streaming>();
    let mut slot = state.stop.lock();
    if slot.is_some() {
        return Ok(());
    }
    let settings = app.state::<SettingsStore>().get();
    let key = load_key().ok_or("Add your stream key in Settings → Streaming first.")?;
    let server = settings.stream_url();
    if !(server.starts_with("rtmp://") || server.starts_with("rtmps://")) {
        return Err("The server address has to start with rtmp:// or rtmps://.".into());
    }
    let url = format!("{}/{}", server.trim_end_matches('/'), key);
    let stop = Arc::new(AtomicBool::new(false));
    *slot = Some(stop.clone());
    drop(slot);
    let label = service_label(&settings);
    set(app, |s| {
        *s = StreamStatus { state: StreamState::Connecting, service: label.clone(), ..Default::default() };
    });
    // The camera goes to the stream: the replay buffer lets go of it first.
    if settings.webcam {
        app.state::<Camera>().set_streaming(true);
        app.state::<Arc<Recorder>>().apply();
    }
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("stream".into())
        .spawn(move || supervise(app2, url, stop))
        .map_err(|e| e.to_string())?;
    log::info!("stream starting to {label}");
    Ok(())
}

pub fn stop(app: &AppHandle) {
    let state = app.state::<Streaming>();
    let Some(flag) = state.stop.lock().take() else { return };
    flag.store(true, Ordering::Release);
    if let Some(pid) = state.pid.lock().take() {
        util::signal_pid(pid, libc::SIGINT);
    }
    give_back_camera(app);
    set(app, |s| {
        s.state = StreamState::Off;
        s.kbps = 0.0;
        s.error = None;
    });
    log::info!("stream ended");
}

fn give_back_camera(app: &AppHandle) {
    let cam = app.state::<Camera>();
    if cam.streaming() {
        cam.set_streaming(false);
        app.state::<Arc<Recorder>>().apply();
    }
}

fn friendly(err: &str) -> String {
    let l = err.to_lowercase();
    if l.contains("i/o error") || l.contains("connection refused") || l.contains("broken pipe") {
        "The server refused the connection. Check the stream key and server.".into()
    } else if l.contains("resolve") || l.contains("name or service") || l.contains("network is unreachable") {
        "Couldn't reach the server. Check your internet connection.".into()
    } else if l.contains("protocol not found") || l.contains("tls") {
        "This server address isn't supported.".into()
    } else if err.trim().is_empty() {
        "The connection closed.".into()
    } else {
        err.lines().last().unwrap_or(err).trim().trim_start_matches("gsr error: ").to_string()
    }
}

/// The gpu-screen-recorder command line for a stream to `url`.
fn stream_args(s: &Settings, monitor: &monitors::MonitorInfo, camera: Option<&str>, url: &str) -> Vec<String> {
    // The stream size: the display scaled to the stream height (even sizes for
    // H.264). `-s` scales the display to it, and the camera is placed in those
    // pixels.
    let h = s.stream_height.min(monitor.height.max(2)) & !1;
    let w = ((h as f64 * monitor.width as f64 / monitor.height.max(1) as f64).round() as u32) & !1;
    let source = match camera {
        Some(dev) => format!("{}|{}", monitor.id, camera::source(s, dev, w, h)),
        None => monitor.id.clone(),
    };
    let mut args: Vec<String> = [
        "-w", &source, "-s", &format!("{w}x{h}"), "-f", &s.stream_fps.to_string(), "-c", "flv", "-k", "h264",
        "-bm", "cbr", "-q", &s.stream_bitrate.to_string(), "-ac", "aac", "-keyint", "2", "-cursor", "yes",
        "-fallback-cpu-encoding", "yes", "-v", "no",
    ]
    .iter()
    .map(|a| a.to_string())
    .collect();
    let mic = match s.mic_device.as_str() {
        "" | "default" => "default_input".to_string(),
        id => format!("device:{id}"),
    };
    // One mixed track: that's what viewers hear.
    let audio = match (s.desktop_audio, s.mic_audio) {
        (true, true) => Some(format!("default_output|{mic}")),
        (true, false) => Some("default_output".into()),
        (false, true) => Some(mic),
        (false, false) => None,
    };
    if let Some(a) = audio {
        args.extend(["-a".into(), a]);
    }
    args.extend(["-o".into(), url.into()]);
    args
}

fn supervise(app: AppHandle, url: String, stop: Arc<AtomicBool>) {
    let mut retries = 0;
    let mut use_camera = true;
    let mut went_live = false;
    loop {
        let s = app.state::<SettingsStore>().get();
        let (_, mons) = monitors::enumerate();
        let Some(mon) = monitors::resolve(&mons, &s.monitor).cloned() else {
            fail(&app, &stop, "No display found to stream.".into());
            return;
        };
        let cam = if s.webcam && use_camera { camera::device(&s, &camera::list()) } else { None };
        let args = stream_args(&s, &mon, cam.as_ref().map(|c| c.id.as_str()), &url);
        let result = session(&app, &args, &stop, &mut went_live);
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let err = match result {
            Ok(()) => "The connection closed.".to_string(),
            Err(e) => e,
        };
        if cam.is_some() && camera::is_camera_error(&err) {
            // The replay buffer may still hold it, or another app does: one
            // more try, then stream without it.
            log::warn!("stream camera: {err}");
            if retries > 0 {
                use_camera = false;
                app.state::<Camera>().fail(&err);
            }
        }
        retries += 1;
        if retries > MAX_RETRIES || (!went_live && retries > 2 && !camera::is_camera_error(&err)) {
            fail(&app, &stop, friendly(&err));
            return;
        }
        log::warn!("stream dropped ({err}); retry {retries}/{MAX_RETRIES}");
        set(&app, |st| {
            st.state = if went_live { StreamState::Reconnecting } else { StreamState::Connecting };
            st.kbps = 0.0;
        });
        let until = Instant::now() + Duration::from_secs(retries.min(5) as u64);
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
        if stop.load(Ordering::Relaxed) {
            return;
        }
    }
}

fn fail(app: &AppHandle, stop: &Arc<AtomicBool>, msg: String) {
    let state = app.state::<Streaming>();
    // Only if this run is still the current one.
    let mut slot = state.stop.lock();
    if !slot.as_ref().is_some_and(|s| Arc::ptr_eq(s, stop)) {
        return;
    }
    slot.take();
    drop(slot);
    give_back_camera(app);
    log::warn!("stream failed: {msg}");
    set(app, |s| {
        s.state = StreamState::Error;
        s.kbps = 0.0;
        s.error = Some(msg.clone());
    });
    toast::show_message(app, "Stream stopped", &msg);
}

/// Bytes the server has acknowledged on the process's TCP connections (`ss`
/// prints each socket's counters on the line after it).
fn written(pid: u32) -> Option<u64> {
    let out = util::output_of("ss", &["-tinpH"])?;
    Some(sent_by(&out, pid))
}

fn sent_by(ss: &str, pid: u32) -> u64 {
    let tag = format!("pid={pid},");
    let mut lines = ss.lines();
    let mut total = 0;
    while let Some(l) = lines.next() {
        if !l.contains(&tag) {
            continue;
        }
        let Some(info) = lines.next() else { break };
        let field = |name: &str| {
            info.split_whitespace().find_map(|f| f.strip_prefix(name)).and_then(|v| v.parse::<u64>().ok())
        };
        total += field("bytes_acked:").or_else(|| field("bytes_sent:")).unwrap_or(0);
    }
    total
}

/// One gpu-screen-recorder run, until it exits or `stop` is set.
fn session(app: &AppHandle, args: &[String], stop: &Arc<AtomicBool>, went_live: &mut bool) -> Result<(), String> {
    log::info!("starting stream: {GSR} {}", redact(args));
    let mut cmd = Command::new(GSR);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = util::spawn_in_job(&mut cmd).map_err(|e| format!("Couldn't start {GSR}: {e}"))?;
    let pid = child.id();
    *app.state::<Streaming>().pid.lock() = Some(pid);
    let tail = Arc::new(Mutex::new(Vec::<String>::new()));
    if let Some(err) = child.stderr.take() {
        let tail = tail.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                log::debug!("stream gsr: {line}");
                let mut t = tail.lock();
                t.push(line);
                if t.len() > 8 {
                    t.remove(0);
                }
            }
        });
    }

    let started = Instant::now();
    let mut live_since: Option<Instant> = None;
    let mut last = (Instant::now(), written(pid).unwrap_or(0));
    let status = loop {
        if stop.load(Ordering::Relaxed) {
            break None;
        }
        if let Ok(Some(st)) = child.try_wait() {
            break Some(st);
        }
        std::thread::sleep(Duration::from_millis(500));
        let (t0, b0) = last;
        let Some(b) = written(pid) else { continue };
        if t0.elapsed() < Duration::from_secs(1) {
            continue;
        }
        let kbps = (b.saturating_sub(b0)) as f64 * 8.0 / 1000.0 / t0.elapsed().as_secs_f64();
        last = (Instant::now(), b);
        // Data flowing for a couple of seconds: the server took the stream.
        if live_since.is_none() && kbps > 50.0 && started.elapsed() > Duration::from_secs(2) {
            live_since = Some(Instant::now());
            *went_live = true;
        }
        let elapsed = app.state::<Streaming>().status.lock().elapsed;
        set(app, |s| {
            // Checked under the status lock: an ended stream never flips back to Live.
            if stop.load(Ordering::Acquire) {
                return;
            }
            s.kbps = kbps;
            if live_since.is_some() {
                if s.state != StreamState::Live {
                    s.state = StreamState::Live;
                    s.error = None;
                }
                s.elapsed = elapsed + t0.elapsed().as_secs_f64();
            }
        });
    };
    // Stop it gently (SIGINT finishes the FLV), then for sure.
    if status.is_none() {
        util::signal_pid(pid, libc::SIGINT);
        let t = Instant::now();
        while child.try_wait().ok().flatten().is_none() {
            if t.elapsed() > Duration::from_secs(3) {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    app.state::<Streaming>().pid.lock().take();
    match status {
        None => Ok(()),
        Some(st) => {
            let t = tail.lock();
            let msg = t.iter().rev().find(|l| l.to_lowercase().contains("error")).or(t.last()).cloned();
            Err(msg.unwrap_or_else(|| format!("stopped ({st})")))
        }
    }
}

/// The command line for the log, with the stream key cut off the URL.
fn redact(args: &[String]) -> String {
    args.iter()
        .map(|a| if a.starts_with("rtmp") { a.rsplit_once('/').map(|(base, _)| format!("{base}/<key>")).unwrap_or_default() } else { a.clone() })
        .collect::<Vec<_>>()
        .join(" ")
}

// ------------------------------------------------------------ stream key

fn key_path() -> std::path::PathBuf {
    util::roaming_dir().join("stream-key")
}

/// Saves the key (readable only by this user); an empty key removes it.
pub fn save_key(key: &str) -> Result<(), String> {
    let path = key_path();
    let key = key.trim();
    if key.is_empty() {
        let _ = std::fs::remove_file(&path);
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("Couldn't save the stream key: {e}"))?;
    // An older file may have been created with wider permissions.
    let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
    std::io::Write::write_all(&mut f, key.as_bytes()).map_err(|e| format!("Couldn't save the stream key: {e}"))
}

fn load_key() -> Option<String> {
    std::fs::read_to_string(key_path()).ok().map(|k| k.trim().to_string()).filter(|k| !k.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon() -> monitors::MonitorInfo {
        monitors::MonitorInfo {
            id: "eDP-1".into(),
            name: "eDP-1".into(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            primary: true,
            adapter_idx: 0,
            output_idx: 0,
            adapter_name: String::new(),
        }
    }

    #[test]
    fn stream_command_line() {
        let s = Settings { stream_height: 720, stream_fps: 30, stream_bitrate: 4500, webcam: true, ..Settings::default() };
        let a = stream_args(&s, &mon(), Some("/dev/video2"), "rtmp://live.example/app/KEY");
        let get = |k: &str| a[a.iter().position(|x| x == k).unwrap() + 1].clone();
        assert_eq!(get("-s"), "1280x720");
        assert_eq!(get("-c"), "flv");
        assert_eq!(get("-q"), "4500");
        assert!(get("-w").starts_with("eDP-1|/dev/video2;x=980;"), "{}", get("-w"));
        assert_eq!(a.last().unwrap(), "rtmp://live.example/app/KEY");
        assert!(!redact(&a).contains("KEY"));
    }

    #[test]
    fn upload_from_ss() {
        let ss = "ESTAB 0 0 127.0.0.1:1 127.0.0.1:2 users:((\"gpu-screen-reco\",pid=42,fd=9))\n\t cubic bytes_sent:500 bytes_acked:400 segs_out:3\nESTAB 0 0 a b users:((\"x\",pid=7,fd=1))\n\t bytes_acked:99\n";
        assert_eq!(sent_by(ss, 42), 400);
        assert_eq!(sent_by(ss, 8), 0);
    }

    #[test]
    fn errors_read_well() {
        assert!(friendly("gsr error: Connection refused").contains("refused"));
        assert!(friendly("").contains("closed"));
    }
}
