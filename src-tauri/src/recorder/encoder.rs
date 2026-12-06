//! Encoder candidates, FFmpeg argument building and startup detection.
//!
//! Detection order (first that encodes a real captured frame wins):
//! NVENC → AMF → Quick Sync → Media Foundation (hardware MFT) → libx264.
//! Each GPU encoder is tried zero-copy first (D3D11 textures straight from
//! Desktop Duplication), then with a download path for hybrid-GPU laptops where
//! the display and the encoder live on different adapters.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::monitors::{AdapterInfo, MonitorInfo, VENDOR_AMD, VENDOR_INTEL, VENDOR_NVIDIA};
use crate::settings::Quality;
use crate::util;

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
            EncoderKind::Amf => "AMF",
            EncoderKind::Qsv => "Quick Sync",
            EncoderKind::Mf => "Media Foundation",
            EncoderKind::X264 => "x264 (CPU)",
        }
    }
    pub fn codec(self) -> &'static str {
        match self {
            EncoderKind::Nvenc => "h264_nvenc",
            EncoderKind::Amf => "h264_amf",
            EncoderKind::Qsv => "h264_qsv",
            EncoderKind::Mf => "h264_mf",
            EncoderKind::X264 => "libx264",
        }
    }
}

/// How captured frames reach the encoder.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FramePath {
    /// D3D11 textures go straight to the encoder (no CPU copy).
    Zerocopy,
    /// Frames are downloaded to system memory first.
    Download,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EncoderChoice {
    pub kind: EncoderKind,
    pub path: FramePath,
}

/// Cached detection result. Invalidated when GPUs, drivers or the capture
/// adapter change.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EncoderCache {
    pub fingerprint: String,
    pub best: Option<EncoderChoice>,
    /// Every working (kind, path), in preference order.
    pub working: Vec<EncoderChoice>,
}

#[derive(Clone, Debug)]
pub struct VideoParams {
    pub adapter_idx: u32,
    pub output_idx: u32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub quality: Quality,
}

impl VideoParams {
    pub fn from(m: &MonitorInfo, fps: u32, quality: Quality) -> Self {
        VideoParams {
            adapter_idx: m.adapter_idx,
            output_idx: m.output_idx,
            width: m.width.max(2),
            height: m.height.max(2),
            fps,
            quality,
        }
    }
}

pub fn fingerprint(adapters: &[AdapterInfo], adapter_idx: u32) -> String {
    let mut s = format!("ff8.1|cap{adapter_idx}");
    for a in adapters {
        s.push_str(&format!("|{:04x}:{}:{}", a.vendor_id, a.name, a.driver));
    }
    s
}

/// `ddagrab` + timestamp probe + frame path, ending in the `[v]` label.
pub fn filter_graph(choice: EncoderChoice, p: &VideoParams, probe_timestamps: bool) -> String {
    let mut g = format!("ddagrab=output_idx={}:framerate={}:draw_mouse=1", p.output_idx, p.fps);
    if probe_timestamps {
        // Logs each frame's capture time (seconds since FFmpeg's first frame) so
        // the recorder can map video time onto the QPC clock audio uses.
        g.push_str(",setpts='PTS+0*print(T)'");
    }
    let tail = match (choice.kind, choice.path) {
        (EncoderKind::Nvenc | EncoderKind::Amf, FramePath::Zerocopy) => "",
        (EncoderKind::Nvenc | EncoderKind::Amf, FramePath::Download) => ",hwdownload,format=bgra",
        (EncoderKind::Qsv, FramePath::Zerocopy) => ",hwmap=derive_device=qsv,format=qsv",
        (EncoderKind::Qsv, FramePath::Download)
        | (EncoderKind::Mf, _)
        | (EncoderKind::X264, _) => ",hwdownload,format=bgra,format=nv12",
    };
    g.push_str(tail);
    g.push_str("[v]");
    g
}

/// Like [`filter_graph`], with the webcam (input `cam_input`, raw BGRA at
/// [`super::webcam::FEED_FPS`]) overlaid at `g`. The screen is downloaded to
/// system memory for the overlay; NVENC takes BGRA directly (it converts to
/// YUV on the GPU), the others get NV12.
pub fn filter_graph_cam(choice: EncoderChoice, p: &VideoParams, cam_input: usize, g: &super::webcam::Geometry) -> String {
    let mut s = format!(
        "ddagrab=output_idx={}:framerate={}:draw_mouse=1,setpts='PTS+0*print(T)',hwdownload,format=bgra[scr];",
        p.output_idx, p.fps
    );
    // Camera frames are stamped with the time they reach the graph (both
    // branches count from the graph's start), plus a small lead so the overlay
    // always has the next camera frame and never holds up the screen.
    s.push_str(&format!(
        "[{cam_input}:v]settb=AVTB,setpts='RTCTIME-RTCSTART+{}'[cam];",
        (super::webcam::LEAD_SECS * 1e6).round() as i64
    ));
    s.push_str(&format!("[scr][cam]overlay=x={}:y={}:eof_action=pass:repeatlast=1:format=rgb", g.x, g.y));
    if choice.kind != EncoderKind::Nvenc {
        s.push_str(",format=nv12");
    } else if choice.path == FramePath::Zerocopy {
        // Back onto the GPU NVENC encodes from: it then reads the D3D11
        // texture instead of keeping its own system-memory input copies
        // (~55 MB less at 1080p, same CPU). Not on the download path, where
        // the encoder sits on another GPU than this device.
        s.push_str(",hwupload");
    }
    s.push_str("[v]");
    s
}

/// Rate control targets for 1080p60, scaled to the real resolution/fps.
fn rates(p: &VideoParams) -> (u32 /*cq*/, u32 /*max kbps*/) {
    let (cq, base_mbps) = match p.quality {
        Quality::Performance => (28u32, 12.0f64),
        Quality::Balanced => (23, 20.0),
        Quality::Quality => (19, 35.0),
    };
    let pixels = (p.width as f64 * p.height as f64) / (1920.0 * 1080.0);
    let fps = (p.fps as f64 / 60.0).sqrt();
    let max = (base_mbps * pixels * fps).clamp(4.0, 160.0);
    (cq, (max * 1000.0) as u32)
}

pub fn encoder_args(choice: EncoderChoice, p: &VideoParams) -> Vec<String> {
    let (cq, max_k) = rates(p);
    let gop = (p.fps * 2).to_string();
    let maxrate = format!("{max_k}k");
    let bufsize = format!("{}k", max_k * 2);
    let target = format!("{}k", max_k * 6 / 10);
    let mut a: Vec<String> = Vec::new();
    let mut push = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    push(&["-c:v", choice.kind.codec()]);
    match choice.kind {
        EncoderKind::Nvenc => {
            let preset = match p.quality {
                Quality::Performance => "p2",
                Quality::Balanced => "p4",
                Quality::Quality => "p5",
            };
            push(&["-preset", preset, "-tune", "hq", "-profile:v", "high"]);
            push(&["-rc", "vbr", "-cq", &cq.to_string(), "-b:v", "0"]);
            push(&["-maxrate", &maxrate, "-bufsize", &bufsize]);
            push(&["-bf", "0", "-rc-lookahead", "0", "-spatial-aq", "1", "-forced-idr", "1"]);
            // Hand each frame out as soon as it's encoded. NVENC otherwise holds
            // several frames back, so a save on a quiet screen lost its tail.
            push(&["-delay", "0"]);
        }
        EncoderKind::Amf => {
            let q = match p.quality {
                Quality::Performance => "speed",
                Quality::Balanced => "balanced",
                Quality::Quality => "quality",
            };
            push(&["-usage", "lowlatency", "-quality", q, "-profile:v", "high"]);
            push(&["-rc", "vbr_peak", "-b:v", &target, "-maxrate", &maxrate, "-bufsize", &bufsize]);
            push(&["-bf", "0"]);
        }
        EncoderKind::Qsv => {
            let preset = match p.quality {
                Quality::Performance => "veryfast",
                Quality::Balanced => "faster",
                Quality::Quality => "medium",
            };
            push(&["-preset", preset, "-profile:v", "high"]);
            push(&["-b:v", &target, "-maxrate", &maxrate, "-bufsize", &bufsize]);
            push(&["-look_ahead", "0", "-bf", "0"]);
        }
        EncoderKind::Mf => {
            push(&["-hw_encoding", "1", "-scenario", "display_remoting"]);
            push(&["-rate_control", "u_vbr", "-b:v", &target, "-maxrate", &maxrate]);
            push(&["-bf", "0"]);
        }
        EncoderKind::X264 => {
            push(&["-preset", "ultrafast", "-tune", "zerolatency"]);
            push(&["-crf", &cq.to_string(), "-maxrate", &maxrate, "-bufsize", &bufsize]);
            push(&["-keyint_min", &gop, "-sc_threshold", "0", "-forced-idr", "1"]);
        }
    }
    // Shared: constant frame rate, an IDR keyframe exactly every 2 s so the
    // 2-second segments always start on a clean cut point.
    push(&["-g", &gop, "-force_key_frames", "expr:gte(t,n_forced*2)"]);
    push(&["-r", &p.fps.to_string(), "-fps_mode", "cfr"]);
    a
}

/// Arguments that select the capture adapter for ddagrab (and zero-copy encoders).
pub fn device_args(p: &VideoParams) -> Vec<String> {
    vec![
        "-init_hw_device".into(),
        format!("d3d11va=glint:{}", p.adapter_idx),
        "-filter_hw_device".into(),
        "glint".into(),
    ]
}

/// Encodes one real captured frame with this choice. Ok(()) means it works.
pub fn test(choice: EncoderChoice, p: &VideoParams) -> Result<(), String> {
    let mut args: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into()];
    args.extend(device_args(p));
    args.push("-filter_complex".into());
    args.push(filter_graph(choice, p, false));
    args.extend(["-map".into(), "[v]".into()]);
    args.extend(encoder_args(choice, p));
    args.extend(["-frames:v".into(), "1".into(), "-f".into(), "null".into(), "-".into()]);
    match util::run_ffmpeg(&args, Duration::from_secs(10)) {
        Ok(out) if out.ok => Ok(()),
        Ok(out) if out.timed_out => Err("timed out".into()),
        Ok(out) => Err(util::last_lines(&out.stderr, 2)),
        Err(e) => Err(e.to_string()),
    }
}

/// Candidates worth testing on this machine, in preference order.
pub fn candidates(adapters: &[AdapterInfo]) -> Vec<EncoderChoice> {
    let has = |v: u32| adapters.iter().any(|a| a.vendor_id == v);
    let mut c = Vec::new();
    let mut gpu = |kind: EncoderKind| {
        c.push(EncoderChoice { kind, path: FramePath::Zerocopy });
        c.push(EncoderChoice { kind, path: FramePath::Download });
    };
    if has(VENDOR_NVIDIA) {
        gpu(EncoderKind::Nvenc);
    }
    if has(VENDOR_AMD) {
        gpu(EncoderKind::Amf);
    }
    if has(VENDOR_INTEL) {
        gpu(EncoderKind::Qsv);
    }
    if !adapters.is_empty() {
        c.push(EncoderChoice { kind: EncoderKind::Mf, path: FramePath::Download });
    }
    c.push(EncoderChoice { kind: EncoderKind::X264, path: FramePath::Download });
    c
}

/// Tests every candidate. A kind's download path is only tested when its
/// zero-copy path fails. Returns the cache entry to store.
pub fn detect(adapters: &[AdapterInfo], p: &VideoParams) -> EncoderCache {
    let mut working: Vec<EncoderChoice> = Vec::new();
    let started = std::time::Instant::now();
    for cand in candidates(adapters) {
        if cand.path == FramePath::Download && working.iter().any(|w| w.kind == cand.kind) {
            continue;
        }
        let t = std::time::Instant::now();
        match test(cand, p) {
            Ok(()) => {
                log::info!("encoder {:?}/{:?}: OK ({} ms)", cand.kind, cand.path, t.elapsed().as_millis());
                working.push(cand);
            }
            Err(e) => log::info!(
                "encoder {:?}/{:?}: unavailable ({} ms): {}",
                cand.kind,
                cand.path,
                t.elapsed().as_millis(),
                e.replace('\n', " | ")
            ),
        }
    }
    log::info!("encoder detection finished in {} ms", started.elapsed().as_millis());
    EncoderCache {
        fingerprint: fingerprint(adapters, p.adapter_idx),
        best: working.first().copied(),
        working,
    }
}
