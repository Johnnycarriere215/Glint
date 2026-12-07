//! "Shrink for Discord": a copy of a clip that fits an upload limit.
//!
//! This is the one place besides trimming where Glint re-encodes video, and
//! only because the user asked for it. The original is never touched. The
//! bitrate comes from the size budget and the duration; resolution and frame
//! rate step down when the budget is small so the picture stays clean. The
//! hardware encoder's rate control can overshoot a little, so a result over
//! the limit is redone at a lower bitrate.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Manager};

use crate::clip::Saver;
use crate::library::{self, ClipInfo, Library};
use crate::recorder::encoder::EncoderKind;
use crate::recorder::Recorder;
use crate::util;

/// Discord's upload limit without Nitro is 10 MB; aim a little under it.
pub const DISCORD_BYTES: u64 = 10 * 1000 * 1000;
const AUDIO_KBPS: u32 = 96;

struct Plan {
    video_kbps: u32,
    height: u32,
    fps: u32,
}

/// Bitrate, height and frame rate for `limit` bytes over `secs` seconds.
fn plan(limit: u64, secs: f64, src_h: u32, src_fps: f64, factor: f64) -> Result<Plan, String> {
    // 4% for the container and rate-control wiggle.
    let total_kbps = (limit as f64 * 8.0 * 0.96 / 1000.0 / secs.max(0.5)) * factor;
    let video = total_kbps - AUDIO_KBPS as f64;
    if video < 250.0 {
        let max_secs = (limit as f64 * 8.0 * 0.96 / 1000.0 / (250.0 + AUDIO_KBPS as f64)).floor();
        return Err(format!("This clip is too long to fit. Trim it to about {max_secs:.0} seconds first."));
    }
    let height = match video {
        v if v >= 4500.0 => 1080,
        v if v >= 2200.0 => 720,
        v if v >= 1000.0 => 540,
        _ => 360,
    }
    .min(src_h.max(2));
    let fps = if video < 1800.0 && src_fps > 31.0 { 30 } else { src_fps.round().clamp(1.0, 60.0) as u32 };
    Ok(Plan { video_kbps: video as u32, height: height & !1, fps })
}

fn encode_args(src: &Path, out: &Path, kind: EncoderKind, hw: bool, p: &Plan, audio_track: Option<usize>) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].iter().map(|s| s.to_string()).collect();
    if hw {
        a.extend(["-hwaccel".into(), "d3d11va".into()]);
    }
    a.extend(["-i".into(), src.to_string_lossy().into_owned(), "-map".into(), "0:v:0".into()]);
    if let Some(t) = audio_track {
        a.extend(["-map".into(), format!("0:a:{t}")]);
    }
    a.extend(["-vf".into(), format!("scale=-2:{}:flags=bicubic,format=nv12", p.height), "-r".into(), p.fps.to_string()]);
    let b = format!("{}k", p.video_kbps);
    let max = format!("{}k", p.video_kbps * 3 / 2);
    let buf = format!("{}k", p.video_kbps * 2);
    let gop = (p.fps * 4).to_string();
    let mut push = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    push(&["-c:v", kind.codec()]);
    match kind {
        EncoderKind::Nvenc => push(&[
            "-preset", "p6", "-tune", "hq", "-profile:v", "high", "-rc", "vbr", "-multipass", "fullres",
            "-b:v", &b, "-maxrate", &max, "-bufsize", &buf, "-spatial-aq", "1", "-bf", "3",
        ]),
        EncoderKind::Amf => push(&[
            "-usage", "transcoding", "-quality", "quality", "-profile:v", "high", "-rc", "vbr_peak",
            "-b:v", &b, "-maxrate", &max, "-bufsize", &buf,
        ]),
        EncoderKind::Qsv => push(&["-preset", "slower", "-profile:v", "high", "-b:v", &b, "-maxrate", &max, "-bufsize", &buf]),
        EncoderKind::Mf => push(&["-hw_encoding", "1", "-rate_control", "u_vbr", "-b:v", &b, "-maxrate", &max]),
        EncoderKind::X264 => push(&["-preset", "medium", "-b:v", &b, "-maxrate", &max, "-bufsize", &buf]),
    }
    push(&["-g", &gop]);
    if audio_track.is_some() {
        push(&["-c:a", "aac", "-b:a", &format!("{AUDIO_KBPS}k"), "-ac", "2"]);
    }
    push(&["-map_metadata", "0", "-movflags", "+faststart+use_metadata_tags", "-f", "mp4"]);
    a.push(out.to_string_lossy().into_owned());
    a
}

/// Writes `<name> (Discord).mp4` next to `path`, under `limit` bytes.
pub fn shrink(app: &AppHandle, path: &Path, limit: u64) -> Result<ClipInfo, String> {
    let info = library::parse_mp4(path).ok_or("Couldn't read this clip")?;
    if info.duration <= 0.0 {
        return Err("Couldn't read this clip".into());
    }
    let library = app.state::<Library>();
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(u64::MAX);
    if size <= limit {
        return Err("This clip is already small enough to upload as it is.".into());
    }
    // One track: the mix (or the only one there is).
    let audio = (!info.audio_tracks.is_empty()).then_some(0);
    let dir = path.parent().ok_or("Invalid path")?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Glint clip".into());
    let saver = app.state::<Saver>();
    let out = saver.reserve(dir, &format!("{stem} (Discord)"));
    let part: PathBuf = dir.join(format!(".{}.part", out.file_name().unwrap().to_string_lossy()));
    let kind = app.state::<Arc<Recorder>>().current_encoder().unwrap_or(EncoderKind::X264);

    let result = (|| -> Result<(), String> {
        let mut factor = 1.0;
        let mut last_err = String::new();
        for _round in 0..3 {
            let p = plan(limit, info.duration, info.height, info.fps, factor)?;
            let mut done = false;
            for (k, hw) in [(kind, true), (kind, false), (EncoderKind::X264, false)] {
                let args = encode_args(path, &part, k, hw, &p, audio);
                match util::run_ffmpeg(&args, Duration::from_secs(600)) {
                    Ok(o) if o.ok => {
                        done = true;
                        break;
                    }
                    Ok(o) => last_err = util::last_lines(&o.stderr, 1),
                    Err(e) => last_err = e.to_string(),
                }
                log::warn!("discord export with {k:?} (hw decode {hw}) failed: {last_err}");
            }
            if !done {
                return Err(format!("Couldn't make the copy ({last_err})"));
            }
            let got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(u64::MAX);
            log::info!(
                "discord export: {}p{} at {} kbps → {:.2} MB (limit {:.2} MB)",
                p.height,
                p.fps,
                p.video_kbps,
                got as f64 / 1e6,
                limit as f64 / 1e6
            );
            if got <= limit {
                return Ok(());
            }
            factor *= (limit as f64 / got as f64) * 0.95;
        }
        Err("Couldn't get the copy small enough. Trim the clip and try again.".into())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        saver.release(&out);
        return Err(e);
    }
    let renamed = std::fs::rename(&part, &out).map_err(|e| e.to_string());
    saver.release(&out);
    renamed?;
    library.remember(&out);
    // The shrunken copy goes on the clipboard, ready to paste into a chat.
    if let Some(h) = app.get_webview_window("main").and_then(|w| w.hwnd().ok()) {
        let _ = util::copy_file_to_clipboard(h, &out);
    }
    library.info(&out).ok_or_else(|| "The copy is unreadable".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_fit_the_budget() {
        let p = plan(DISCORD_BYTES, 30.0, 1080, 60.0, 1.0).unwrap();
        assert!(p.video_kbps > 2000 && p.video_kbps < 2600, "{}", p.video_kbps);
        assert_eq!((p.height, p.fps), (720, 60));
        let p = plan(DISCORD_BYTES, 60.0, 1080, 60.0, 1.0).unwrap();
        assert_eq!((p.height, p.fps), (540, 30));
        assert!(plan(DISCORD_BYTES, 600.0, 1080, 60.0, 1.0).is_err());
    }
}
