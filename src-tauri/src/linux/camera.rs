//! The webcam on Linux.
//!
//! gpu-screen-recorder draws the camera into the video itself
//! (`-w "eDP-1|/dev/video2;x=…;y=…;width=…;height=…"`), so clips and streams
//! get it with no extra encoding work. A V4L2 camera can only be read by one
//! program at a time, so exactly one thing holds it:
//!
//! 1. the stream, while live (clips keep working, without the camera);
//! 2. otherwise a recording, while one runs (`longrec.rs`);
//! 3. otherwise the layout editor's live preview, while it's open;
//! 4. otherwise the replay buffer, when the webcam is on.
//!
//! The recorder asks [`Camera::for_replay`] each time it builds its command
//! line, and whoever changes the holder calls `Recorder::apply()`.

use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;

use crate::settings::Settings;
use crate::util;

const GSR: &str = "gpu-screen-recorder";
/// Width of the editor's camera preview (pixels).
const PREVIEW_W: u32 = 640;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CameraInfo {
    /// Device path, e.g. "/dev/video2".
    pub id: String,
    pub name: String,
}

/// A capture mode the camera offers.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mode {
    w: u32,
    h: u32,
    fps: u32,
    mjpeg: bool,
}

/// Parses `--list-v4l2-devices` lines: `/dev/video0|1280x720@30hz|mjpeg`.
fn parse_modes(out: &str) -> Vec<(String, Mode)> {
    out.lines()
        .filter_map(|l| {
            let mut p = l.trim().split('|');
            let dev = p.next()?.to_string();
            let (size, fps) = p.next()?.split_once('@')?;
            let (w, h) = size.split_once('x')?;
            let fps = fps.trim_end_matches("hz").parse().ok()?;
            let mjpeg = p.next()? == "mjpeg";
            Some((dev, Mode { w: w.parse().ok()?, h: h.parse().ok()?, fps, mjpeg }))
        })
        .collect()
}

fn all_modes() -> Vec<(String, Mode)> {
    util::output_of(GSR, &["--list-v4l2-devices"]).map(|s| parse_modes(&s)).unwrap_or_default()
}

/// Cameras that can capture video, in device order.
pub fn list() -> Vec<CameraInfo> {
    let mut out: Vec<CameraInfo> = Vec::new();
    for (dev, _) in all_modes() {
        if out.iter().any(|c| c.id == dev) {
            continue;
        }
        let node = Path::new(&dev).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let name = std::fs::read_to_string(format!("/sys/class/video4linux/{node}/name"))
            .ok()
            .map(|n| n.split(':').next().unwrap_or(&n).trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| dev.clone());
        out.push(CameraInfo { id: dev, name });
    }
    out
}

/// The device the settings pick: "default" is the first camera.
pub fn device(s: &Settings, cams: &[CameraInfo]) -> Option<CameraInfo> {
    match s.webcam_device.as_str() {
        "" | "default" => cams.first().cloned(),
        id => cams.iter().find(|c| c.id == id).cloned(),
    }
}

/// The camera's width as whole percent of the video width: the editor snaps to it.
pub fn width_pct(s: &Settings) -> u32 {
    (s.webcam_w * 100.0).round().clamp(4.0, 100.0) as u32
}

/// The capture-source string that puts the camera where the settings say, in a
/// video of `vw`×`vh` pixels. The camera keeps its own shape inside the box
/// (gpu-screen-recorder fits it), so the box should match the camera's aspect.
///
/// The width is given in percent on purpose: gpu-screen-recorder sizes the video
/// to cover every source given only in pixels, counting a camera at its full
/// capture size (a 640×360 camera near the right edge made 1920×1080 clips
/// 2112×1176). A source with a size in percent is left out of that, so the video
/// stays exactly the display's size. Position and height stay exact pixels.
pub fn source(s: &Settings, dev: &str, vw: u32, vh: u32) -> String {
    let pct = width_pct(s);
    let [x, y, _, h] = rect(s, vw, vh);
    format!(
        "{dev};x={x};y={y};width={pct}%;height={h};halign=start;valign=start;hflip={}",
        if s.webcam_mirror { "true" } else { "false" }
    )
}

/// The camera's box in a `vw`×`vh` video: [x, y, width, height] in pixels.
pub fn rect(s: &Settings, vw: u32, vh: u32) -> [u32; 4] {
    let w = (vw as f64 * width_pct(s) as f64 / 100.0).round();
    let h = (w / s.webcam_aspect).round().max(16.0);
    let x = (s.webcam_x * vw as f64).round().clamp(0.0, (vw as f64 - w).max(0.0));
    let y = (s.webcam_y * vh as f64).round().clamp(0.0, (vh as f64 - h).max(0.0));
    [x as u32, y as u32, w as u32, h as u32]
}

/// True if gpu-screen-recorder's error is about the camera.
pub fn is_camera_error(msg: &str) -> bool {
    let l = msg.to_lowercase();
    l.contains("/dev/video") || l.contains("v4l2") || l.contains("camera")
}

/// A short, friendly reason the camera couldn't be used.
pub fn friendly_error(msg: &str) -> String {
    let l = msg.to_lowercase();
    if l.contains("busy") {
        "Another app is using the camera. Close it, then turn the webcam off and on.".into()
    } else if l.contains("no such file") || l.contains("not found") {
        "The camera was unplugged.".into()
    } else {
        "The camera couldn't be started, so clips are recorded without it.".into()
    }
}

#[derive(Default)]
struct Preview {
    gen: u64,
    pid: Option<u32>,
    /// `[w u32][h u32]` + RGBA, as the UI's camera canvas expects.
    frame: Vec<u8>,
}

/// Who holds the camera, why it failed, and the editor's preview (managed state).
#[derive(Default)]
pub struct Camera {
    editing: AtomicBool,
    streaming: AtomicBool,
    recording: AtomicBool,
    /// Set when the replay buffer couldn't open the camera; cleared when the
    /// webcam settings change or the camera is handed back.
    failed: Mutex<Option<String>>,
    preview: Arc<Mutex<Preview>>,
    frames: Arc<AtomicU64>,
}

impl Camera {
    /// The camera source for the replay buffer, or None if it shouldn't have it.
    pub fn for_replay(&self, s: &Settings, cams: &[CameraInfo]) -> Option<CameraInfo> {
        if !s.webcam || self.editing.load(Ordering::Relaxed) || self.streaming() || self.recording() {
            return None;
        }
        if self.failed.lock().is_some() {
            return None;
        }
        device(s, cams)
    }

    pub fn set_editing(&self, on: bool) {
        self.editing.store(on, Ordering::Relaxed);
        if !on {
            self.clear_error();
        }
    }

    pub fn set_streaming(&self, on: bool) {
        self.streaming.store(on, Ordering::Relaxed);
        if !on {
            self.clear_error();
        }
    }

    pub fn streaming(&self) -> bool {
        self.streaming.load(Ordering::Relaxed)
    }

    /// A recording holds the camera (unless the stream has it).
    pub fn set_recording(&self, on: bool) {
        self.recording.store(on, Ordering::Relaxed);
    }

    pub fn recording(&self) -> bool {
        self.recording.load(Ordering::Relaxed)
    }

    /// The layout editor's preview holds the camera.
    pub fn editing(&self) -> bool {
        self.editing.load(Ordering::Relaxed)
    }

    pub fn fail(&self, msg: &str) {
        log::warn!("camera: {msg}");
        *self.failed.lock() = Some(friendly_error(msg));
    }

    pub fn clear_error(&self) {
        self.failed.lock().take();
    }

    pub fn error(&self) -> Option<String> {
        self.failed.lock().clone()
    }

    /// Frames are reaching the editor's preview.
    pub fn live(&self) -> bool {
        !self.preview.lock().frame.is_empty()
    }

    pub fn frame(&self) -> Vec<u8> {
        self.preview.lock().frame.clone()
    }

    /// Reads `dev` with FFmpeg into small RGBA frames until [`stop_preview`].
    /// Retries for a few seconds: the replay buffer may still be letting go.
    pub fn start_preview(&self, dev: &str) {
        self.stop_preview();
        let gen = {
            let mut p = self.preview.lock();
            p.gen += 1;
            p.gen
        };
        // The smallest MJPEG mode at least PREVIEW_W wide (cheap to decode), else any.
        let mut modes: Vec<Mode> = all_modes().into_iter().filter(|(d, _)| d == dev).map(|(_, m)| m).collect();
        modes.sort_by_key(|m| (!m.mjpeg, m.w < PREVIEW_W, m.w * m.h, std::cmp::Reverse(m.fps)));
        let mode = modes.first().copied();
        let (pw, ph) = match mode {
            Some(m) => (PREVIEW_W, ((PREVIEW_W as f64 * m.h as f64 / m.w as f64 / 2.0).round() as u32 * 2).max(2)),
            None => (PREVIEW_W, PREVIEW_W * 9 / 16),
        };
        let mut args: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into(), "-f".into(), "v4l2".into()];
        if let Some(m) = mode {
            args.extend([
                "-input_format".into(),
                if m.mjpeg { "mjpeg" } else { "yuyv422" }.into(),
                "-video_size".into(),
                format!("{}x{}", m.w, m.h),
            ]);
        }
        args.extend([
            "-i".into(),
            dev.into(),
            "-vf".into(),
            format!("scale={pw}:{ph},fps=15"),
            "-pix_fmt".into(),
            "rgba".into(),
            "-f".into(),
            "rawvideo".into(),
            "-".into(),
        ]);
        let preview = self.preview.clone();
        let frames = self.frames.clone();
        std::thread::Builder::new()
            .name("cam-preview".into())
            .spawn(move || {
                let until = Instant::now() + Duration::from_secs(6);
                while preview.lock().gen == gen {
                    let mut cmd = util::ffmpeg_command();
                    cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
                    let Ok(mut child) = util::spawn_in_job(&mut cmd) else { return };
                    {
                        let mut p = preview.lock();
                        if p.gen != gen {
                            util::kill_pid(child.id());
                            let _ = child.wait();
                            return;
                        }
                        p.pid = Some(child.id());
                    }
                    let size = (pw * ph * 4) as usize;
                    let mut buf = vec![0u8; size];
                    let mut out = child.stdout.take();
                    let mut got = false;
                    while let Some(o) = out.as_mut() {
                        if o.read_exact(&mut buf).is_err() {
                            break;
                        }
                        got = true;
                        let mut p = preview.lock();
                        if p.gen != gen {
                            break;
                        }
                        let mut f = Vec::with_capacity(8 + size);
                        f.extend_from_slice(&pw.to_le_bytes());
                        f.extend_from_slice(&ph.to_le_bytes());
                        f.extend_from_slice(&buf);
                        p.frame = f;
                        frames.fetch_add(1, Ordering::Relaxed);
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    let mut p = preview.lock();
                    if p.gen == gen {
                        p.pid = None;
                        p.frame = Vec::new();
                    }
                    drop(p);
                    // Busy at first (the recorder is releasing it): try again shortly.
                    if got || Instant::now() > until {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            })
            .ok();
    }

    pub fn stop_preview(&self) {
        let mut p = self.preview.lock();
        p.gen += 1;
        if let Some(pid) = p.pid.take() {
            util::kill_pid(pid);
        }
        p.frame = Vec::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modes() {
        let m = parse_modes("/dev/video0|1280x720@30hz|mjpeg\n/dev/video2|640x480@30hz|yuyv\nbad line\n");
        assert_eq!(m.len(), 2);
        assert_eq!(m[0], ("/dev/video0".into(), Mode { w: 1280, h: 720, fps: 30, mjpeg: true }));
        assert!(!m[1].1.mjpeg);
    }

    #[test]
    fn source_places_the_box_in_pixels() {
        let s = Settings { webcam_x: 0.75, webcam_y: 0.7, webcam_w: 0.2, webcam_aspect: 16.0 / 9.0, webcam_mirror: true, ..Settings::default() };
        assert_eq!(
            source(&s, "/dev/video2", 1920, 1080),
            "/dev/video2;x=1440;y=756;width=20%;height=216;halign=start;valign=start;hflip=true"
        );
        // Kept inside the frame.
        let s = Settings { webcam_x: 0.95, webcam_y: 0.95, webcam_w: 0.2, webcam_aspect: 16.0 / 9.0, ..s };
        assert!(source(&s, "/dev/video0", 1920, 1080).contains("x=1536;y=864"));
    }

    #[test]
    fn camera_errors() {
        assert!(is_camera_error("gsr error: failed to open /dev/video2: Device or resource busy"));
        assert!(!is_camera_error("gsr error: failed to create encoder"));
        assert!(friendly_error("open /dev/video2: Device or resource busy").contains("Another app"));
    }
}
