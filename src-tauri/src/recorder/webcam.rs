//! Webcam overlay.
//!
//! The camera runs in its own FFmpeg process (DirectShow in, scaled BGRA frames
//! out on stdout) and Glint keeps only its latest frame. Each recording session
//! gets that frame fed into its stdin at a steady 30 fps, where the capture
//! graph overlays it on the screen.
//!
//! Why not open the camera in the recording FFmpeg directly: its overlay waits
//! for the camera's next frame before it pulls the next screen frame, so a
//! camera that slows to 5 fps in a dark room (common for laptop cameras) slowed
//! the screen capture to 5 fps too. Fed from here, the overlay input never
//! stalls, a camera that is unplugged or busy just disappears from the picture,
//! and the screen keeps recording at full rate whatever the camera does.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{ChildStdin, Stdio};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::settings::Settings;
use crate::util;

/// Frames per second fed to the recording.
pub const FEED_FPS: u32 = 30;
/// Camera timestamps are moved this far ahead so the overlay always has the
/// next camera frame on hand and never waits (which would stall the screen).
/// It is also how much the camera picture lags the screen and audio.
pub const LEAD_SECS: f64 = 0.1;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CameraInfo {
    /// DirectShow device path ("Alternative name"); stable across renames.
    pub id: String,
    pub name: String,
}

/// Lists video capture devices.
pub fn list() -> Vec<CameraInfo> {
    let args: Vec<String> =
        ["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"].iter().map(|s| s.to_string()).collect();
    let Ok(out) = util::run_ffmpeg(&args, Duration::from_secs(8)) else {
        return Vec::new();
    };
    parse_devices(&out.stderr)
}

fn parse_devices(text: &str) -> Vec<CameraInfo> {
    let mut cams: Vec<CameraInfo> = Vec::new();
    let mut last_video = false;
    for line in text.lines() {
        let Some(body) = line.split_once("] ").map(|x| x.1.trim()) else { continue };
        if let Some(rest) = body.strip_prefix("Alternative name \"") {
            if last_video {
                if let (Some(id), Some(c)) = (rest.strip_suffix('"'), cams.last_mut()) {
                    c.id = id.to_string();
                }
            }
            continue;
        }
        last_video = false;
        if let Some(rest) = body.strip_prefix('"') {
            if let Some((name, kind)) = rest.rsplit_once("\" (") {
                if kind.trim_end_matches(')') == "video" {
                    cams.push(CameraInfo { id: name.to_string(), name: name.to_string() });
                    last_video = true;
                }
            }
        }
    }
    cams
}

#[derive(Clone, Debug, PartialEq)]
struct Mode {
    w: u32,
    h: u32,
    fps: f64,
    /// ("pixel_format" | "vcodec", value)
    fmt: (String, String),
}

fn modes(device: &str) -> Vec<Mode> {
    let args: Vec<String> = vec![
        "-hide_banner".into(),
        "-list_options".into(),
        "true".into(),
        "-f".into(),
        "dshow".into(),
        "-i".into(),
        format!("video={device}"),
    ];
    let Ok(out) = util::run_ffmpeg(&args, Duration::from_secs(8)) else {
        return Vec::new();
    };
    let mut v = Vec::new();
    for line in out.stderr.lines() {
        let Some(body) = line.split_once("] ").map(|x| x.1.trim()) else { continue };
        let Some((head, rest)) = body.split_once(char::is_whitespace) else { continue };
        let Some((key, val)) = head.split_once('=') else { continue };
        if key != "pixel_format" && key != "vcodec" {
            continue;
        }
        // "min s=640x360 fps=30 max s=640x360 fps=30": use the max.
        let Some(max) = rest.split("max ").nth(1) else { continue };
        let mut w = 0;
        let mut h = 0;
        let mut fps = 0.0;
        for tok in max.split_whitespace() {
            if let Some(s) = tok.strip_prefix("s=") {
                if let Some((a, b)) = s.split_once('x') {
                    w = a.parse().unwrap_or(0);
                    h = b.parse().unwrap_or(0);
                }
            } else if let Some(f) = tok.strip_prefix("fps=") {
                fps = f.parse().unwrap_or(0.0);
            }
        }
        if w > 0 && h > 0 {
            v.push(Mode { w, h, fps, fmt: (key.to_string(), val.to_string()) });
        }
    }
    v
}

/// The smallest mode that still covers `target_w` at 30 fps, preferring raw
/// formats over MJPEG (no decode cost).
fn pick_mode(modes: &[Mode], target_w: u32) -> Option<&Mode> {
    let fast: Vec<&Mode> = modes.iter().filter(|m| m.fps >= 29.0).collect();
    let pool: Vec<&Mode> = if fast.is_empty() { modes.iter().collect() } else { fast };
    let cost = |m: &&Mode| (m.w as u64 * m.h as u64, (m.fmt.0 == "vcodec") as u8);
    pool.iter().copied().filter(|m| m.w >= target_w).min_by_key(cost).or_else(|| {
        pool.iter().copied().max_by_key(|m| (m.w as u64 * m.h as u64, (m.fmt.0 != "vcodec") as u8))
    })
}

/// Where the camera sits in the recording, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub w: u32,
    pub h: u32,
    pub x: u32,
    pub y: u32,
}

fn even(v: f64) -> u32 {
    ((v / 2.0).round() as u32).max(1) * 2
}

/// The camera box from Settings (shares of the screen) in pixels: even sizes,
/// kept inside the screen.
pub fn geometry(screen_w: u32, screen_h: u32, s: &Settings) -> Geometry {
    let (sw, sh) = (screen_w as f64, screen_h as f64);
    let aspect = s.webcam_aspect.clamp(0.25, 4.0);
    let mut w = sw * s.webcam_w.clamp(0.04, 1.0);
    let mut h = w / aspect;
    if h > sh {
        h = sh;
        w = h * aspect;
    }
    let w = even(w).min(screen_w & !1);
    let h = even(h).min(screen_h & !1);
    let x = ((sw * s.webcam_x).round().max(0.0) as u32).min(screen_w - w);
    let y = ((sh * s.webcam_y).round().max(0.0) as u32).min(screen_h - h);
    Geometry { w, h, x, y }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Rounded,
    Square,
    Circle,
}

impl Shape {
    pub fn parse(s: &str) -> Shape {
        match s {
            "square" => Shape::Square,
            "circle" => Shape::Circle,
            _ => Shape::Rounded,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CamConfig {
    /// "default" or a device id from [`list`].
    pub device: String,
    pub w: u32,
    pub h: u32,
    pub mirror: bool,
}

impl CamConfig {
    pub fn from_settings(s: &Settings, g: Geometry) -> Self {
        CamConfig { device: s.webcam_device.clone(), w: g.w, h: g.h, mirror: s.webcam_mirror }
    }
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CamStatus {
    /// The camera is wanted (webcam on and recording).
    pub enabled: bool,
    /// Frames are arriving.
    pub live: bool,
    pub name: Option<String>,
    pub error: Option<String>,
}

struct Frame {
    w: u32,
    h: u32,
    data: Vec<u8>,
    /// Bumped on every new frame; 0 = none (transparent).
    seq: u64,
}

struct Ctl {
    want: Option<CamConfig>,
    shape: Shape,
    pid: Option<u32>,
    gen: u64,
}

pub struct Webcam {
    app: AppHandle,
    frame: Arc<Mutex<Frame>>,
    ctl: Mutex<Ctl>,
    status: Mutex<CamStatus>,
    /// Bumped when the shape changes, so the reader rebuilds its mask without
    /// restarting the camera.
    shape_gen: AtomicU64,
    /// `-list_options` results per device: asking takes ~0.5 s and a camera's
    /// modes don't change while it's plugged in.
    modes: Mutex<HashMap<String, Vec<Mode>>>,
}

impl Webcam {
    pub fn new(app: AppHandle) -> Arc<Self> {
        Arc::new(Webcam {
            app,
            frame: Arc::new(Mutex::new(Frame { w: 0, h: 0, data: Vec::new(), seq: 0 })),
            ctl: Mutex::new(Ctl { want: None, shape: Shape::Rounded, pid: None, gen: 0 }),
            status: Mutex::new(CamStatus::default()),
            shape_gen: AtomicU64::new(0),
            modes: Mutex::new(HashMap::new()),
        })
    }

    pub fn status(&self) -> CamStatus {
        self.status.lock().clone()
    }

    fn set_status(&self, f: impl FnOnce(&mut CamStatus)) {
        let changed = {
            let mut s = self.status.lock();
            let before = s.clone();
            f(&mut s);
            *s != before
        };
        if changed {
            if let Some(rec) = self.app.try_state::<Arc<super::Recorder>>() {
                let _ = self.app.emit("status", rec.status());
            }
        }
    }

    /// The webcam is on in Settings but can't be recorded right now.
    pub fn report_unusable(&self, msg: &str) {
        self.set_status(|s| {
            s.enabled = true;
            s.live = false;
            s.error = Some(msg.to_string());
        });
    }

    /// Changes the cut-out shape; takes effect from the next camera frame.
    pub fn set_shape(&self, shape: Shape) {
        let mut c = self.ctl.lock();
        if c.shape != shape {
            c.shape = shape;
            self.shape_gen.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn shape(&self) -> Shape {
        self.ctl.lock().shape
    }

    /// Starts, restarts or stops the camera so it matches `cfg` (None = off).
    pub fn ensure(self: &Arc<Self>, cfg: Option<CamConfig>) {
        let gen = {
            let mut c = self.ctl.lock();
            if c.want == cfg {
                return;
            }
            if let Some(pid) = c.pid.take() {
                util::kill_pid(pid);
            }
            c.want = cfg.clone();
            c.gen += 1;
            c.gen
        };
        self.clear_frame();
        match cfg {
            None => {
                log::info!("webcam off");
                self.set_status(|s| *s = CamStatus::default());
            }
            Some(cfg) => {
                self.set_status(|s| {
                    s.enabled = true;
                    s.live = false;
                    s.error = None;
                });
                let me = self.clone();
                std::thread::Builder::new()
                    .name("webcam".into())
                    .spawn(move || me.supervise(gen, cfg))
                    .ok();
            }
        }
    }

    fn current(&self, gen: u64) -> bool {
        self.ctl.lock().gen == gen
    }

    fn clear_frame(&self) {
        let mut f = self.frame.lock();
        f.seq = 0;
        f.data.clear();
    }

    /// Keeps the camera process running while this config is wanted, retrying
    /// when the camera is unplugged or busy.
    fn supervise(self: Arc<Self>, gen: u64, cfg: CamConfig) {
        let mut failures = 0u32;
        while self.current(gen) {
            let started = Instant::now();
            match self.run_once(gen, &cfg) {
                Ok(()) => {}
                Err(e) => {
                    if failures == 0 {
                        log::warn!("webcam: {e}");
                    }
                    self.set_status(|s| {
                        s.live = false;
                        s.error = Some(e);
                    });
                }
            }
            self.clear_frame();
            if !self.current(gen) {
                break;
            }
            failures = if started.elapsed() > Duration::from_secs(20) { 1 } else { failures + 1 };
            // Unplugged or in use elsewhere: check again every few seconds.
            let wait = Duration::from_secs((2u64 << failures.min(3)).min(10));
            let until = Instant::now() + wait;
            while Instant::now() < until && self.current(gen) {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }

    fn run_once(&self, gen: u64, cfg: &CamConfig) -> Result<(), String> {
        let cams = list();
        let cam = if cfg.device == "default" {
            cams.first().cloned()
        } else {
            cams.iter().find(|c| c.id == cfg.device).cloned()
        };
        let Some(cam) = cam else {
            return Err(if cams.is_empty() { "No camera found" } else { "The chosen camera isn't connected" }.into());
        };
        if !self.current(gen) {
            return Ok(());
        }
        self.set_status(|s| s.name = Some(cam.name.clone()));

        let mut args: Vec<String> =
            ["-hide_banner", "-nostats", "-loglevel", "error", "-f", "dshow", "-rtbufsize", "16M"]
                .iter()
                .map(|s| s.to_string())
                .collect();
        let ms = {
            let cached = self.modes.lock().get(&cam.id).cloned();
            match cached {
                Some(ms) => ms,
                None => {
                    let ms = modes(&cam.id);
                    if !ms.is_empty() {
                        self.modes.lock().insert(cam.id.clone(), ms.clone());
                    }
                    ms
                }
            }
        };
        if let Some(m) = pick_mode(&ms, cfg.w) {
            args.extend(["-video_size".into(), format!("{}x{}", m.w, m.h), "-framerate".into(), format!("{}", m.fps)]);
            args.extend([format!("-{}", m.fmt.0), m.fmt.1.clone()]);
            log::info!("webcam {}: {}x{}@{} {}={}", cam.name, m.w, m.h, m.fps, m.fmt.0, m.fmt.1);
        }
        args.extend(["-i".into(), format!("video={}", cam.id)]);
        let mut vf = format!(
            "scale={w}:{h}:force_original_aspect_ratio=increase:flags=bilinear,crop={w}:{h}",
            w = cfg.w,
            h = cfg.h
        );
        if cfg.mirror {
            vf.push_str(",hflip");
        }
        vf.push_str(",format=bgra");
        args.extend(["-vf".into(), vf, "-fps_mode".into(), "passthrough".into()]);
        args.extend(["-f".into(), "rawvideo".into(), "-pix_fmt".into(), "bgra".into(), "pipe:1".into()]);

        let mut cmd = util::ffmpeg_command();
        cmd.args(&args).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = util::spawn_in_job(&mut cmd).map_err(|e| format!("could not start FFmpeg: {e}"))?;
        {
            let mut c = self.ctl.lock();
            if c.gen != gen {
                util::kill_pid(child.id());
                let _ = child.wait();
                return Ok(());
            }
            c.pid = Some(child.id());
        }
        let stderr = child.stderr.take().unwrap();
        let err_tail = std::thread::spawn(move || {
            let mut tail = Vec::new();
            for l in BufReader::new(stderr).lines().map_while(Result::ok) {
                tail.push(l);
                if tail.len() > 4 {
                    tail.remove(0);
                }
            }
            tail.join(" | ")
        });

        let size = (cfg.w * cfg.h * 4) as usize;
        let mut mask_gen = u64::MAX;
        let mut mask = Vec::new();
        let mut out = child.stdout.take().unwrap();
        let mut buf = vec![0u8; size];
        let mut frames = 0u64;
        let opened = Instant::now();
        while out.read_exact(&mut buf).is_ok() {
            let g = self.shape_gen.load(Ordering::Relaxed);
            if g != mask_gen {
                mask_gen = g;
                mask = shape_mask(self.shape(), cfg.w, cfg.h);
            }
            for &(i, a) in &mask {
                buf[i * 4 + 3] = a;
            }
            {
                let mut f = self.frame.lock();
                if !self.current(gen) {
                    break;
                }
                f.w = cfg.w;
                f.h = cfg.h;
                std::mem::swap(&mut f.data, &mut buf);
                if buf.len() != size {
                    buf.resize(size, 0);
                }
                f.seq = f.seq.wrapping_add(1).max(1);
            }
            frames += 1;
            if frames == 1 {
                log::info!("webcam {} live after {} ms", cam.name, opened.elapsed().as_millis());
                self.set_status(|s| {
                    s.live = true;
                    s.error = None;
                });
            }
        }
        let _ = child.wait();
        self.ctl.lock().pid.take_if(|p| *p == child.id());
        let tail = err_tail.join().unwrap_or_default();
        if !self.current(gen) {
            return Ok(());
        }
        let lower = tail.to_lowercase();
        Err(if frames > 0 {
            "The camera stopped sending video".into()
        } else if lower.contains("busy") || lower.contains("in use") || lower.contains("0x800705aa") {
            "The camera is in use by another app".into()
        } else if lower.contains("could not") || lower.contains("error") {
            format!("Couldn't open {}", cam.name)
        } else {
            format!("{} didn't send any video", cam.name)
        })
    }

    /// Feeds the latest frame into a recording FFmpeg's stdin at [`FEED_FPS`]
    /// until it exits. Sends a transparent frame while the camera has none.
    pub fn feed(self: &Arc<Self>, mut stdin: ChildStdin, w: u32, h: u32) {
        let frame = self.frame.clone();
        std::thread::Builder::new()
            .name("webcam-feed".into())
            .spawn(move || {
                let size = (w * h * 4) as usize;
                let blank = vec![0u8; size];
                let mut cur = vec![0u8; size];
                let mut cur_seq = 0u64;
                let step = Duration::from_secs_f64(1.0 / FEED_FPS as f64);
                let mut next = Instant::now();
                loop {
                    {
                        let f = frame.lock();
                        if f.seq == 0 || f.w != w || f.h != h || f.data.len() != size {
                            cur_seq = 0;
                        } else if f.seq != cur_seq {
                            cur.copy_from_slice(&f.data);
                            cur_seq = f.seq;
                        }
                    }
                    let data = if cur_seq == 0 { &blank } else { &cur };
                    if stdin.write_all(data).is_err() {
                        break; // the recording ended
                    }
                    next += step;
                    let now = Instant::now();
                    if next > now {
                        std::thread::sleep(next - now);
                    } else if now - next > step * 3 {
                        // Fell behind (FFmpeg starting up): don't burst to catch up.
                        next = now;
                    }
                }
            })
            .ok();
    }

    /// The latest frame as `[w u32 LE][h u32 LE][RGBA…]`, at half size unless
    /// `full`, for the previews: RGBA so the page can hand it to a canvas as is.
    /// Empty when the camera has no picture.
    pub fn preview(&self, full: bool) -> Vec<u8> {
        let f = self.frame.lock();
        if f.seq == 0 || f.data.len() != (f.w * f.h * 4) as usize {
            return Vec::new();
        }
        if full {
            let mut out = Vec::with_capacity(8 + f.data.len());
            out.extend_from_slice(&f.w.to_le_bytes());
            out.extend_from_slice(&f.h.to_le_bytes());
            for px in f.data.chunks_exact(4) {
                out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
            return out;
        }
        let (w, h) = (f.w / 2, f.h / 2);
        let mut out = Vec::with_capacity(8 + (w * h * 4) as usize);
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        let stride = (f.w * 4) as usize;
        for y in 0..h as usize {
            let r0 = &f.data[(y * 2) * stride..];
            let r1 = &f.data[(y * 2 + 1) * stride..];
            for x in 0..w as usize {
                for c in [2, 1, 0, 3] {
                    let i = x * 8 + c;
                    let s = r0[i] as u32 + r0[i + 4] as u32 + r1[i] as u32 + r1[i + 4] as u32;
                    out.push(((s + 2) / 4) as u8);
                }
            }
        }
        out
    }
}

/// Alpha for every pixel that isn't fully opaque in this shape.
fn shape_mask(shape: Shape, w: u32, h: u32) -> Vec<(usize, u8)> {
    match shape {
        Shape::Square => Vec::new(),
        Shape::Rounded => corner_mask(w, h),
        Shape::Circle => ellipse_mask(w, h),
    }
}

/// An ellipse filling the box (a circle when it's square), anti-aliased.
fn ellipse_mask(w: u32, h: u32) -> Vec<(usize, u8)> {
    let (rx, ry) = (w as f64 / 2.0, h as f64 / 2.0);
    let mut v = Vec::new();
    for y in 0..h {
        let ny = (y as f64 + 0.5 - ry) / ry;
        for x in 0..w {
            let nx = (x as f64 + 0.5 - rx) / rx;
            let f = nx * nx + ny * ny - 1.0;
            // f over its gradient: the distance to the edge in pixels.
            let grad = 2.0 * ((nx / rx).powi(2) + (ny / ry).powi(2)).sqrt();
            let d = if grad > 0.0 { f / grad } else { -1.0 };
            let a = (0.5 - d).clamp(0.0, 1.0);
            if a < 1.0 {
                v.push(((y * w + x) as usize, (a * 255.0).round() as u8));
            }
        }
    }
    v
}

/// Alpha for the pixels near each corner, for slightly rounded corners.
fn corner_mask(w: u32, h: u32) -> Vec<(usize, u8)> {
    let r = (h as f64 / 18.0).max(2.0);
    let n = r.ceil() as u32;
    let mut v = Vec::new();
    for dy in 0..n.min(h) {
        for dx in 0..n.min(w) {
            // Distance from this pixel's centre to the corner circle's centre.
            let cx = r - (dx as f64 + 0.5);
            let cy = r - (dy as f64 + 0.5);
            let d = (cx * cx + cy * cy).sqrt();
            let a = (r - d + 0.5).clamp(0.0, 1.0);
            if a >= 1.0 || cx < 0.0 || cy < 0.0 {
                continue;
            }
            let alpha = (a * 255.0).round() as u8;
            for (x, y) in [(dx, dy), (w - 1 - dx, dy), (dx, h - 1 - dy), (w - 1 - dx, h - 1 - dy)] {
                v.push(((y * w + x) as usize, alpha));
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_devices() {
        let t = r#"[in#0 @ 0001] "Integrated Camera" (video)
[in#0 @ 0001]   Alternative name "@device_pnp_\\?\usb#vid_04f2"
[in#0 @ 0001] "OBS Virtual Camera" (none)
[in#0 @ 0001]   Alternative name "@device_sw_{860BB310}"
[in#0 @ 0001] "Microphone (Realtek(R) Audio)" (audio)
[in#0 @ 0001]   Alternative name "@device_cm_{33D9A762}"
"#;
        let c = parse_devices(t);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].name, "Integrated Camera");
        assert_eq!(c[0].id, r"@device_pnp_\\?\usb#vid_04f2");
    }

    #[test]
    fn picks_small_raw_mode() {
        let m = |w, h, fps, k: &str, v: &str| Mode { w, h, fps, fmt: (k.into(), v.into()) };
        let modes = vec![
            m(1280, 720, 30.0, "pixel_format", "nv12"),
            m(640, 360, 30.0, "pixel_format", "nv12"),
            m(640, 360, 30.0, "vcodec", "mjpeg"),
            m(320, 180, 30.0, "pixel_format", "nv12"),
            m(960, 540, 15.0, "pixel_format", "yuyv422"),
        ];
        let p = pick_mode(&modes, 422).unwrap();
        assert_eq!((p.w, p.fmt.1.as_str()), (640, "nv12"));
        let p = pick_mode(&modes, 2000).unwrap();
        assert_eq!(p.w, 1280);
    }

    #[test]
    fn geometry_fits_screen() {
        let mut s = Settings::default();
        let g = geometry(1920, 1080, &s);
        assert_eq!((g.w, g.h), (422, 238));
        assert!(g.x + g.w <= 1920 && g.y + g.h <= 1080);
        s.webcam_x = 0.95;
        s.webcam_y = 0.99;
        s.webcam_w = 0.5;
        s.webcam_aspect = 1.0;
        let g = geometry(1920, 1080, &s);
        assert_eq!((g.w, g.h), (960, 960));
        assert_eq!((g.x, g.y), (960, 120));
    }

    #[test]
    fn circle_mask_corners_clear_centre_solid() {
        let m: HashMap<usize, u8> = ellipse_mask(100, 100).into_iter().collect();
        assert_eq!(m.get(&0), Some(&0));
        assert!(!m.contains_key(&(50 * 100 + 50)));
        assert!(shape_mask(Shape::Square, 100, 100).is_empty());
    }

    #[test]
    fn migrates_v1_presets() {
        let s: Settings = serde_json::from_str(r#"{"webcamSize":"small","webcamPosition":"top-left"}"#).unwrap();
        let s = s.sanitized();
        assert!((s.webcam_w - 0.16).abs() < 1e-6);
        assert!(s.webcam_x < 0.02 && s.webcam_y < 0.03);
    }
}
