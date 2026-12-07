//! Live streaming to Twitch, YouTube or any RTMP(S) server.
//!
//! This is the only part of Glint that uses the network, and only between
//! "Go live" and "End stream": FFmpeg sends the video to the server the user
//! chose. Nothing else is sent anywhere.
//!
//! The stream has its own FFmpeg next to the replay buffer, so clipping keeps
//! working while live and a slow connection can never stall the buffer:
//!
//! ```text
//! ddagrab → (webcam overlay) → scale → encoder (CBR) ┐
//! audio rings → mixed PCM → named pipe ──────────────┴→ FLV → rtmp(s)://…
//! ```
//!
//! Audio is placed on the video's timeline with the same trick as the buffer:
//! FFmpeg prints each frame's time, which gives the QPC instant of video time
//! 0, and audio sample n is read from the rings at that instant + n / 48 kHz.
//!
//! The stream key is stored encrypted for the current Windows user (DPAPI) in
//! its own file, never in settings.json and never sent to the UI.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::FromRawHandle;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::audio::AudioEngine;
use crate::recorder::encoder::{EncoderKind, VideoParams};
use crate::recorder::{monitors, webcam, Recorder};
use crate::settings::{Settings, SettingsStore};
use crate::{toast, util};

/// Audio is read this far behind "now" so every source has delivered it.
const AUDIO_LAG_100NS: i64 = 2_500_000;
/// Silence written first so FFmpeg can open the audio input (25 ms).
const PRIME_FRAMES: i64 = 1200;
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
    /// Measured output bitrate (kbps).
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
        let mut g = s.status.lock();
        f(&mut g);
        drop(g);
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

/// Go live / end stream (hotkey, tray, UI). Never blocks.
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
    flag.store(true, Ordering::Relaxed);
    if let Some(pid) = state.pid.lock().take() {
        util::kill_pid(pid);
    }
    set(app, |s| {
        s.state = StreamState::Off;
        s.kbps = 0.0;
        s.error = None;
    });
    log::info!("stream ended");
}

fn supervise(app: AppHandle, url: String, stop: Arc<AtomicBool>) {
    let started = Instant::now();
    let mut retries = 0u32;
    let mut announced = false;
    while !stop.load(Ordering::Relaxed) {
        let session_start = Instant::now();
        let res = session(&app, &url, &stop, started, &mut announced);
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let err = res.err().unwrap_or_else(|| "The connection closed".into());
        // A session that ran a while resets the retry budget.
        if session_start.elapsed() > Duration::from_secs(60) {
            retries = 0;
        }
        retries += 1;
        log::warn!("stream: {err} (attempt {retries}/{MAX_RETRIES})");
        if retries > MAX_RETRIES || !announced {
            // Never connected at all: likely a wrong key or server, don't loop.
            let msg = friendly(&err);
            app.state::<Streaming>().stop.lock().take();
            set(&app, |s| {
                s.state = StreamState::Error;
                s.error = Some(msg.clone());
                s.kbps = 0.0;
            });
            toast::show_message(&app, "Stream ended", &msg);
            return;
        }
        set(&app, |s| {
            s.state = StreamState::Reconnecting;
            s.kbps = 0.0;
        });
        let wait = Duration::from_secs(2u64 << retries.min(4));
        let until = Instant::now() + wait;
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn friendly(err: &str) -> String {
    let l = err.to_lowercase();
    if l.contains("i/o error") || l.contains("connection refused") || l.contains("error number -10053") {
        "The server refused the connection. Check the stream key and server.".into()
    } else if l.contains("resolve") || l.contains("getaddrinfo") || l.contains("network is unreachable") {
        "Couldn't reach the server. Check your internet connection.".into()
    } else if l.contains("protocol not found") || l.contains("tls") {
        "This server address isn't supported.".into()
    } else if err.trim().is_empty() {
        "The connection closed.".into()
    } else {
        err.lines().last().unwrap_or(err).trim().to_string()
    }
}

/// One FFmpeg run, until it exits or `stop` is set.
fn session(
    app: &AppHandle,
    url: &str,
    stop: &Arc<AtomicBool>,
    started: Instant,
    announced: &mut bool,
) -> Result<(), String> {
    let settings = app.state::<SettingsStore>().get();
    let rec = app.state::<Arc<Recorder>>();
    let (_, mons) = monitors::enumerate();
    let mon = monitors::resolve(&mons, &settings.monitor).ok_or("No display found")?.clone();
    let kind = rec.current_encoder().unwrap_or(EncoderKind::X264);
    let out_h = settings.stream_height.min(mon.height) & !1;
    let out_w = ((mon.width as f64 * out_h as f64 / mon.height.max(1) as f64 / 2.0).round() as u32 * 2).max(2);
    let fps = settings.stream_fps;
    let params = VideoParams::from(&mon, fps, settings.quality);

    let cam = (settings.webcam && rec.webcam.status().live).then(|| webcam::geometry(mon.width, mon.height, &settings));
    let pipe_name = format!(r"\\.\pipe\glint-stream-{}-{}", std::process::id(), started.elapsed().as_millis());
    let pipe = create_pipe(&pipe_name)?;

    let mut args: Vec<String> = ["-hide_banner", "-nostats", "-loglevel", "info"].iter().map(|s| s.to_string()).collect();
    args.extend(crate::recorder::encoder::device_args(&params));
    if let Some(g) = &cam {
        for a in [
            "-f", "rawvideo", "-pixel_format", "bgra",
            "-video_size", &format!("{}x{}", g.w, g.h),
            "-framerate", &webcam::FEED_FPS.to_string(),
            "-thread_queue_size", "8", "-probesize", "32", "-analyzeduration", "0",
            "-i", "pipe:0",
        ] {
            args.push(a.to_string());
        }
    }
    let audio_in = if cam.is_some() { 1 } else { 0 };
    for a in [
        "-f", "s16le", "-ar", "48000", "-ac", "2",
        "-thread_queue_size", "64", "-probesize", "32", "-analyzeduration", "0",
        "-i", &pipe_name,
    ] {
        args.push(a.to_string());
    }
    let scale = format!("scale={out_w}:{out_h}:flags=bicubic,format=nv12");
    let graph = match &cam {
        Some(g) => format!(
            "ddagrab=output_idx={o}:framerate={fps}:draw_mouse=1,setpts='PTS+0*print(T)',hwdownload,format=bgra[scr];\
             [0:v]settb=AVTB,setpts='RTCTIME-RTCSTART+{lead}'[cam];\
             [scr][cam]overlay=x={x}:y={y}:eof_action=pass:repeatlast=1:format=rgb,{scale}[v]",
            o = mon.output_idx,
            lead = (webcam::LEAD_SECS * 1e6).round() as i64,
            x = g.x,
            y = g.y,
        ),
        None => format!(
            "ddagrab=output_idx={}:framerate={fps}:draw_mouse=1,setpts='PTS+0*print(T)',hwdownload,format=bgra,{scale}[v]",
            mon.output_idx
        ),
    };
    args.extend(["-filter_complex".into(), graph, "-map".into(), "[v]".into(), "-map".into(), format!("{audio_in}:a:0")]);
    args.extend(encoder_args(kind, settings.stream_bitrate, fps));
    args.extend(["-c:a", "aac", "-b:a", "160k", "-ar", "48000"].iter().map(|s| s.to_string()));
    args.extend(["-progress", "pipe:1", "-stats_period", "1"].iter().map(|s| s.to_string()));
    args.extend(["-f", "flv", "-flvflags", "no_duration_filesize"].iter().map(|s| s.to_string()));
    args.push(url.to_string());

    let mut cmd = util::ffmpeg_command();
    cmd.args(&args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if cam.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = util::spawn_in_job(&mut cmd).map_err(|e| format!("FFmpeg couldn't start: {e}"))?;
    *app.state::<Streaming>().pid.lock() = Some(child.id());
    log::info!(
        "stream FFmpeg started: {out_w}x{out_h}@{fps} {kind:?} {} kbps{}",
        settings.stream_bitrate,
        if cam.is_some() { " + webcam" } else { "" }
    );
    if let (Some(g), Some(stdin)) = (&cam, child.stdin.take()) {
        rec.webcam.feed(stdin, g.w, g.h);
    }

    // Video time 0 on the QPC clock (min of read time − frame time).
    let anchor = Arc::new(AtomicI64::new(i64::MAX));
    let done = Arc::new(AtomicBool::new(false));

    // Audio writer.
    {
        let app = app.clone();
        let anchor = anchor.clone();
        let done = done.clone();
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("stream-audio".into())
            .spawn(move || audio_writer(app, pipe, anchor, done, stop))
            .ok();
    }

    // stderr: frame times for the anchor, plus the last lines for errors.
    let stderr = child.stderr.take().unwrap();
    let tail = Arc::new(Mutex::new(VecDeque::<String>::new()));
    {
        let anchor = anchor.clone();
        let tail = tail.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stderr);
            let mut line = Vec::new();
            let mut seen = 0u32;
            loop {
                line.clear();
                match r.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let now = util::qpc_now_100ns();
                let l = String::from_utf8_lossy(&line);
                let l = l.trim_end();
                if let Some(rest) = l.strip_prefix("[Eval @") {
                    // Refine the anchor over the first few seconds only.
                    if seen < 600 {
                        if let Some(t) = rest.rsplit(' ').next().and_then(|x| x.parse::<f64>().ok()) {
                            seen += 1;
                            let cand = now - (t * 1e7).round() as i64;
                            anchor.fetch_min(cand, Ordering::Relaxed);
                        }
                    }
                    continue;
                }
                let mut t = tail.lock();
                t.push_back(l.to_string());
                if t.len() > 12 {
                    t.pop_front();
                }
            }
        });
    }

    // stdout: -progress blocks (bitrate, drops, size).
    let stdout = child.stdout.take().unwrap();
    let mut r = BufReader::new(stdout);
    let mut line = String::new();
    let mut kbps = 0.0f64;
    let mut dropped = 0u64;
    let mut size = 0u64;
    loop {
        line.clear();
        match r.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let l = line.trim();
        if let Some(v) = l.strip_prefix("bitrate=") {
            kbps = v.trim_end_matches("kbits/s").trim().parse().unwrap_or(kbps);
        } else if let Some(v) = l.strip_prefix("drop_frames=") {
            dropped = v.parse().unwrap_or(dropped);
        } else if let Some(v) = l.strip_prefix("total_size=") {
            size = v.parse().unwrap_or(size);
        } else if l.starts_with("progress=") {
            if size > 0 && !*announced {
                *announced = true;
                toast::show_message(app, "You're live", "Clips keep working while you stream.");
            }
            let live = size > 0;
            set(app, |s| {
                s.state = if live { StreamState::Live } else { StreamState::Connecting };
                s.elapsed = started.elapsed().as_secs_f64();
                s.kbps = kbps;
                s.dropped = dropped;
                s.error = None;
            });
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
    }
    done.store(true, Ordering::Relaxed);
    let _ = child.kill();
    let _ = child.wait();
    app.state::<Streaming>().pid.lock().take();
    let t = tail.lock().iter().cloned().collect::<Vec<_>>().join("\n");
    Err(util::last_lines(&t, 2))
}

/// CBR settings the services expect: keyframe every 2 s, high profile.
fn encoder_args(kind: EncoderKind, kbps: u32, fps: u32) -> Vec<String> {
    let b = format!("{kbps}k");
    let buf = format!("{}k", kbps * 2);
    let gop = (fps * 2).to_string();
    let mut a: Vec<String> = Vec::new();
    let mut p = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    p(&["-c:v", kind.codec()]);
    match kind {
        EncoderKind::Nvenc => {
            p(&["-preset", "p5", "-tune", "hq", "-profile:v", "high", "-rc", "cbr"]);
            p(&["-b:v", &b, "-maxrate", &b, "-bufsize", &buf, "-bf", "2", "-spatial-aq", "1"]);
        }
        EncoderKind::Amf => {
            p(&["-usage", "transcoding", "-quality", "quality", "-profile:v", "high", "-rc", "cbr"]);
            p(&["-b:v", &b, "-maxrate", &b, "-bufsize", &buf]);
        }
        EncoderKind::Qsv => {
            p(&["-preset", "faster", "-profile:v", "high"]);
            p(&["-b:v", &b, "-maxrate", &b, "-bufsize", &buf]);
        }
        EncoderKind::Mf => {
            p(&["-hw_encoding", "1", "-rate_control", "cbr", "-b:v", &b]);
        }
        EncoderKind::X264 => {
            p(&["-preset", "veryfast", "-profile:v", "high"]);
            p(&["-b:v", &b, "-maxrate", &b, "-bufsize", &buf, "-x264-params", "nal-hrd=cbr"]);
        }
    }
    p(&["-g", &gop, "-keyint_min", &gop, "-r", &fps.to_string(), "-fps_mode", "cfr"]);
    a
}

fn create_pipe(name: &str) -> Result<File, String> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::PIPE_ACCESS_OUTBOUND;
    use windows::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT};
    unsafe {
        let h = CreateNamedPipeW(
            &HSTRING::from(name),
            PIPE_ACCESS_OUTBOUND,
            PIPE_TYPE_BYTE | PIPE_WAIT,
            1,
            1 << 20,
            0,
            0,
            None,
        );
        if h.is_invalid() {
            return Err("Couldn't set up the audio for the stream".into());
        }
        Ok(File::from_raw_handle(h.0 as _))
    }
}

/// Waits for FFmpeg to open the pipe, primes it with a little silence, then
/// streams mixed audio placed by the video anchor until the session ends.
fn audio_writer(app: AppHandle, mut pipe: File, anchor: Arc<AtomicI64>, done: Arc<AtomicBool>, stop: Arc<AtomicBool>) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Pipes::ConnectNamedPipe;
    unsafe {
        // Blocks until FFmpeg opens its input (or fails if it already has).
        let _ = ConnectNamedPipe(HANDLE(pipe.as_raw_handle() as _), None);
    }
    if pipe.write_all(&vec![0u8; PRIME_FRAMES as usize * 4]).is_err() {
        return;
    }
    let audio = app.state::<Arc<AudioEngine>>();
    // Wait for the first video frames.
    let t = Instant::now();
    while anchor.load(Ordering::Relaxed) == i64::MAX {
        if done.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed) || t.elapsed() > Duration::from_secs(20) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // Let the anchor settle on its minimum before using it.
    std::thread::sleep(Duration::from_millis(300));
    let mut written = PRIME_FRAMES;
    while !done.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
        let t0 = anchor.load(Ordering::Relaxed);
        let upto = util::qpc_now_100ns() - AUDIO_LAG_100NS;
        let n1 = ((upto - t0) as i128 * 48_000 / 10_000_000) as i64;
        if n1 > written {
            let a = t0 + (written as i128 * 10_000_000 / 48_000) as i64;
            let b = t0 + (n1 as i128 * 10_000_000 / 48_000) as i64;
            let want = (n1 - written) as usize * 2;
            let s = app.state::<SettingsStore>().get();
            let read = |src: &crate::audio::Source, on: bool, gain: f32| -> Vec<f32> {
                let mut v = if on && src.is_running() { src.slice(a, b, gain) } else { Vec::new() };
                v.resize(want, 0.0);
                v
            };
            let d = read(&audio.desktop, s.desktop_audio, s.desktop_volume);
            let m = read(&audio.mic, s.mic_audio, s.mic_volume);
            let mixed = crate::clip::mix(&d, &m);
            if pipe.write_all(&crate::clip::to_s16(&mixed)).is_err() {
                return;
            }
            written = n1;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ------------------------------------------------------------------ key storage

fn key_path() -> std::path::PathBuf {
    util::roaming_dir().join("stream.key")
}

/// Saves the stream key encrypted for this Windows user; empty removes it.
pub fn save_key(key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        let _ = std::fs::remove_file(key_path());
        return Ok(());
    }
    if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("A stream key has no spaces.".into());
    }
    let blob = dpapi(key.as_bytes(), true)?;
    let _ = std::fs::create_dir_all(util::roaming_dir());
    std::fs::write(key_path(), blob).map_err(|e| format!("Couldn't save the key: {e}"))
}

fn load_key() -> Option<String> {
    let blob = std::fs::read(key_path()).ok()?;
    let plain = dpapi(&blob, false).ok()?;
    String::from_utf8(plain).ok().filter(|k| !k.is_empty())
}

fn dpapi(data: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let r = if protect {
            CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        r.map_err(|e| e.to_string())?;
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
        Ok(v)
    }
}
