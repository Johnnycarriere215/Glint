//! "Export for Shorts / TikTok / Reels": a vertical (9:16) or square copy of a
//! clip's selection, optionally slowed down or sped up. Three layouts:
//!
//! - fill: the middle of the gameplay, cropped to the new shape;
//! - fit: the whole picture, over a blurred, darkened copy of itself;
//! - facecam (vertical only): the webcam on top, gameplay below. Uses the
//!   camera box Glint saves with each clip ([`crate::library::CAM_KEY`]).
//!
//! The original is never touched; the copy lands next to it as
//! `<name> (Vertical).mp4` / `(Square)` and shows up in the Library.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use tauri::{AppHandle, Manager};

use crate::clip::Saver;
use crate::export::{codec_args, Plan, HWACCEL};
use crate::library::{self, ClipInfo, Library};
use crate::recorder::encoder::EncoderKind;
use crate::recorder::Recorder;
use crate::util;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    Vertical,
    Square,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    Fill,
    Fit,
    Facecam,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub start: f64,
    pub end: f64,
    pub shape: Shape,
    pub layout: Layout,
    /// 0.25 to 2.
    pub speed: f64,
}

/// Output size for a shape.
fn size(shape: Shape) -> (u32, u32) {
    match shape {
        Shape::Vertical => (1080, 1920),
        Shape::Square => (1080, 1080),
    }
}

/// The share of a vertical frame the webcam gets in the facecam layout.
const CAM_SHARE: f64 = 1.0 / 3.0;

/// The -filter_complex graph: `[0:v]` → `[v]`, and `[0:a:0]` → `[a]` when `audio`.
pub fn graph(shape: Shape, layout: Layout, cam: Option<[u32; 4]>, speed: f64, audio: bool) -> Result<String, String> {
    let (w, h) = size(shape);
    let pts = if (speed - 1.0).abs() > 0.001 { format!(",setpts=PTS/{speed}") } else { String::new() };
    let fill = |ow: u32, oh: u32| format!("scale={ow}:{oh}:force_original_aspect_ratio=increase:flags=bicubic,crop={ow}:{oh}");
    let video = match layout {
        Layout::Fill => format!("[0:v]{}{pts},setsar=1,format=nv12[v]", fill(w, h)),
        Layout::Fit => format!(
            "[0:v]split=2[bg][fg];[bg]{},boxblur=24:2,eq=brightness=-0.12[b];[fg]scale={w}:{h}:force_original_aspect_ratio=decrease:flags=bicubic[f];[b][f]overlay=(W-w)/2:(H-h)/2{pts},setsar=1,format=nv12[v]",
            // Blur a small copy: same look, a fraction of the work.
            format!("scale={}:{}:force_original_aspect_ratio=increase,crop={}:{},scale={w}:{h}", w / 4, h / 4, w / 4, h / 4),
        ),
        Layout::Facecam => {
            if shape != Shape::Vertical {
                return Err("The facecam layout is for vertical videos.".into());
            }
            let [cx, cy, cw, ch] = cam.ok_or("This clip doesn't have a webcam in it.")?;
            let top = ((h as f64 * CAM_SHARE).round() as u32) & !1;
            let bottom = h - top;
            format!(
                "[0:v]split=2[c][g];[c]crop={cw}:{ch}:{cx}:{cy},{}[top];[g]{}[bot];[top][bot]vstack=inputs=2{pts},setsar=1,format=nv12[v]",
                fill(w, top),
                fill(w, bottom),
            )
        }
    };
    if !audio {
        return Ok(video);
    }
    Ok(format!("{video};[0:a:0]{}[a]", atempo(speed)))
}

/// atempo filters for `speed` (each one takes 0.5..2).
fn atempo(speed: f64) -> String {
    let mut s = speed.clamp(0.25, 2.0);
    let mut parts = Vec::new();
    while s < 0.5 {
        parts.push("atempo=0.5".to_string());
        s /= 0.5;
    }
    parts.push(format!("atempo={s}"));
    parts.join(",")
}

fn label(shape: Shape, speed: f64) -> String {
    let shape = match shape {
        Shape::Vertical => "Vertical",
        Shape::Square => "Square",
    };
    if (speed - 1.0).abs() > 0.001 {
        format!("{shape}, {speed}x")
    } else {
        shape.to_string()
    }
}

pub fn export(app: &AppHandle, path: &Path, req: &Request) -> Result<ClipInfo, String> {
    let info = library::parse_mp4(path).ok_or("Couldn't read this clip")?;
    let start = req.start.max(0.0);
    let end = if req.end > start { req.end.min(info.duration) } else { info.duration };
    if end - start < 0.5 {
        return Err("Choose a longer selection".into());
    }
    if !(0.25..=2.0).contains(&req.speed) {
        return Err("Speed must be between 0.25x and 2x".into());
    }
    let audio = !info.audio_tracks.is_empty();
    let g = graph(req.shape, req.layout, info.camera, req.speed, audio)?;
    let (w, h) = size(req.shape);
    let fps = info.fps.round().clamp(24.0, 60.0) as u32;
    // Rich enough for the platforms to re-encode from without visible loss.
    let p = Plan { video_kbps: if req.shape == Shape::Vertical { 12_000 } else { 8_000 } * fps / 60 + 2_000, width: w, height: h, fps };

    let dir = path.parent().ok_or("Invalid path")?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Glint clip".into());
    let saver = app.state::<Saver>();
    let out = saver.reserve(dir, &format!("{stem} ({})", label(req.shape, req.speed)));
    let part = dir.join(format!(".{}.part", out.file_name().unwrap_or_default().to_string_lossy()));
    let kind = app.state::<Arc<Recorder>>().current_encoder().unwrap_or(EncoderKind::X264);
    // Long exports at slow speed take a while: allow ~4x realtime of the output.
    let timeout = Duration::from_secs((((end - start) / req.speed) * 4.0 + 120.0) as u64);

    let mut last_err = String::new();
    let mut ok = false;
    for (k, hw) in [(kind, true), (kind, false), (EncoderKind::X264, false)] {
        let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].iter().map(|s| s.to_string()).collect();
        if hw {
            a.extend(["-hwaccel".into(), HWACCEL.into()]);
        }
        a.extend(["-ss".into(), format!("{start:.3}"), "-to".into(), format!("{end:.3}"), "-i".into(), path.to_string_lossy().into_owned()]);
        a.extend(["-filter_complex".into(), g.clone(), "-map".into(), "[v]".into()]);
        if audio {
            a.extend(["-map".into(), "[a]".into()]);
        }
        a.extend(["-r".into(), fps.to_string()]);
        a.extend(codec_args(k, &p));
        if audio {
            a.extend(["-c:a", "aac", "-b:a", "192k", "-ac", "2"].iter().map(|s| s.to_string()));
        }
        if let Some(game) = &info.game {
            a.extend(["-metadata".into(), format!("{}={game}", library::GAME_KEY)]);
        }
        a.extend(["-movflags", "+faststart+use_metadata_tags", "-f", "mp4"].iter().map(|s| s.to_string()));
        a.push(part.to_string_lossy().into_owned());
        match util::run_ffmpeg(&a, timeout) {
            Ok(o) if o.ok => {
                ok = true;
                break;
            }
            Ok(o) => last_err = util::last_lines(&o.stderr, 1),
            Err(e) => last_err = e.to_string(),
        }
        log::warn!("social export with {k:?} (hw decode {hw}) failed: {last_err}");
    }
    if !ok {
        let _ = std::fs::remove_file(&part);
        saver.release(&out);
        return Err(format!("Couldn't export the clip ({last_err})"));
    }
    let renamed = std::fs::rename(&part, &out).map_err(|e| e.to_string());
    saver.release(&out);
    renamed?;
    let lib = app.state::<Library>();
    lib.remember(&out);
    lib.info(&out).ok_or_else(|| "The new clip is unreadable".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_crops_to_the_shape() {
        let g = graph(Shape::Vertical, Layout::Fill, None, 1.0, true).unwrap();
        assert!(g.starts_with("[0:v]scale=1080:1920:force_original_aspect_ratio=increase"), "{g}");
        assert!(g.contains("crop=1080:1920"));
        assert!(g.ends_with("[0:a:0]atempo=1[a]"), "{g}");
    }

    #[test]
    fn facecam_stacks_camera_over_gameplay() {
        let g = graph(Shape::Vertical, Layout::Facecam, Some([1440, 756, 384, 216]), 1.0, false).unwrap();
        assert!(g.contains("crop=384:216:1440:756"), "{g}");
        assert!(g.contains("crop=1080:640[top]"), "{g}");
        assert!(g.contains("crop=1080:1280[bot]"), "{g}");
        assert!(g.contains("vstack"));
    }

    #[test]
    fn facecam_needs_a_camera_and_a_vertical_frame() {
        assert!(graph(Shape::Vertical, Layout::Facecam, None, 1.0, false).is_err());
        assert!(graph(Shape::Square, Layout::Facecam, Some([0, 0, 10, 10]), 1.0, false).is_err());
    }

    #[test]
    fn speed_changes_video_and_audio() {
        let g = graph(Shape::Square, Layout::Fill, None, 0.25, true).unwrap();
        assert!(g.contains("setpts=PTS/0.25"));
        assert!(g.ends_with("atempo=0.5,atempo=0.5[a]"), "{g}");
        assert_eq!(atempo(2.0), "atempo=2");
    }
}
