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

/// Hardware decoding for re-encodes (FFmpeg picks the GPU API on Linux).
#[cfg(windows)]
const HWACCEL: &str = "d3d11va";
#[cfg(not(windows))]
pub(crate) const HWACCEL: &str = "auto";

/// Puts a new file on the clipboard, ready to paste into a chat.
fn copy_to_clipboard(app: &AppHandle, path: &Path) {
    #[cfg(windows)]
    if let Some(h) = app.get_webview_window("main").and_then(|w| w.hwnd().ok()) {
        let _ = util::copy_file_to_clipboard(h, path);
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        let _ = util::copy_files_to_clipboard(&[path.to_path_buf()]);
    }
}

/// Discord's upload limit without Nitro is 10 MB; aim a little under it.
pub const DISCORD_BYTES: u64 = 10 * 1000 * 1000;
const AUDIO_KBPS: u32 = 96;

pub(crate) struct Plan {
    pub(crate) video_kbps: u32,
    /// 0: keep the aspect ratio (scale by height only).
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) fps: u32,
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
    Ok(Plan { video_kbps: video as u32, width: 0, height: height & !1, fps })
}

fn encode_args(src: &Path, out: &Path, kind: EncoderKind, hw: bool, p: &Plan, audio_track: Option<usize>) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].iter().map(|s| s.to_string()).collect();
    if hw {
        a.extend(["-hwaccel".into(), HWACCEL.into()]);
    }
    a.extend(["-i".into(), src.to_string_lossy().into_owned(), "-map".into(), "0:v:0".into()]);
    if let Some(t) = audio_track {
        a.extend(["-map".into(), format!("0:a:{t}")]);
    }
    a.extend(["-vf".into(), format!("scale=-2:{}:flags=bicubic,format=nv12", p.height), "-r".into(), p.fps.to_string()]);
    a.extend(codec_args(kind, p));
    if audio_track.is_some() {
        a.extend(["-c:a", "aac", "-b:a", &format!("{AUDIO_KBPS}k"), "-ac", "2"].iter().map(|s| s.to_string()));
    }
    a.extend(["-map_metadata", "0", "-movflags", "+faststart+use_metadata_tags", "-f", "mp4"].iter().map(|s| s.to_string()));
    a.push(out.to_string_lossy().into_owned());
    a
}

/// Video encoder arguments for a bitrate-targeted encode with `kind`.
pub(crate) fn codec_args(kind: EncoderKind, p: &Plan) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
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
    // The shrunken copy goes on the clipboard, ready to paste into a chat.
    finish(app, &saver, &library, result, &part, &out, true)
}

/// Video bitrate (kbps) for a re-encoded join at this size: roughly what the
/// clips were recorded at, so joining doesn't visibly lower the quality.
fn join_kbps(height: u32, fps: f64) -> u32 {
    let base = match height {
        h if h >= 1440 => 24000,
        h if h >= 1080 => 14000,
        h if h >= 720 => 8000,
        _ => 4000,
    };
    if fps > 31.0 { base } else { base * 2 / 3 }
}

/// FFmpeg arguments that join `inputs` end to end, re-encoding to the first
/// clip's size and frame rate (others are letterboxed to fit). `tracks` audio
/// tracks are kept, named `names`; every input must have at least that many.
fn join_encode_args(inputs: &[PathBuf], out: &Path, kind: EncoderKind, hw: bool, p: &Plan, tracks: usize, names: &[String]) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].iter().map(|s| s.to_string()).collect();
    for i in inputs {
        if hw {
            a.extend(["-hwaccel".into(), HWACCEL.into()]);
        }
        a.extend(["-i".into(), i.to_string_lossy().into_owned()]);
    }
    let (w, h) = (p.width, p.height);
    let mut f = String::new();
    for i in 0..inputs.len() {
        f.push_str(&format!(
            "[{i}:v:0]scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,fps={},setsar=1,format=nv12[v{i}];",
            p.fps
        ));
        for t in 0..tracks {
            f.push_str(&format!("[{i}:a:{t}]aresample=48000,aformat=channel_layouts=stereo[a{i}_{t}];"));
        }
    }
    for i in 0..inputs.len() {
        f.push_str(&format!("[v{i}]"));
        for t in 0..tracks {
            f.push_str(&format!("[a{i}_{t}]"));
        }
    }
    f.push_str(&format!("concat=n={}:v=1:a={tracks}[v]", inputs.len()));
    for t in 0..tracks {
        f.push_str(&format!("[a{t}]"));
    }
    a.extend(["-filter_complex".into(), f, "-map".into(), "[v]".into()]);
    for t in 0..tracks {
        a.extend(["-map".into(), format!("[a{t}]")]);
    }
    a.extend(codec_args(kind, p));
    a.extend(["-metadata:s:v:0".into(), "handler_name=Glint Video".into()]);
    if tracks > 0 {
        a.extend(["-c:a", "aac", "-b:a", "160k"].iter().map(|s| s.to_string()));
    }
    for (t, n) in names.iter().take(tracks).enumerate() {
        a.extend([format!("-metadata:s:a:{t}"), format!("title={n}"), format!("-metadata:s:a:{t}"), format!("handler_name={n}")]);
    }
    a.extend(["-map_metadata", "0", "-movflags", "+faststart+use_metadata_tags", "-f", "mp4"].iter().map(|s| s.to_string()));
    a.push(out.to_string_lossy().into_owned());
    a
}

/// Joins clips end to end, in the order given, into `<first> (joined).mp4`.
///
/// Always re-encoded (on the GPU): Glint clips begin on a keyframe up to a
/// second before the saved moment and hide that lead-in with an edit list,
/// which a stream-copy join can't carry over, so the clips would overlap at
/// each seam. Re-encoding also lets clips of different sizes be joined.
/// Every audio track all the clips share is kept; the originals are untouched.
pub fn join(app: &AppHandle, paths: &[PathBuf]) -> Result<ClipInfo, String> {
    if paths.len() < 2 {
        return Err("Pick at least two clips to join.".into());
    }
    let mut infos = Vec::new();
    for p in paths {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        infos.push(library::parse_mp4(p).ok_or_else(|| format!("Couldn't read {name}"))?);
    }
    let first = &infos[0];
    let tracks = infos.iter().map(|i| i.audio_tracks.len()).min().unwrap_or(0);
    if tracks == 0 && infos.iter().any(|i| !i.audio_tracks.is_empty()) {
        return Err("One of these clips has no sound, so they can't be joined.".into());
    }
    let library = app.state::<Library>();
    let dir = paths[0].parent().ok_or("Invalid path")?;
    let stem = paths[0].file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Glint clip".into());
    let saver = app.state::<Saver>();
    let out = saver.reserve(dir, &format!("{stem} (joined)"));
    let part: PathBuf = dir.join(format!(".{}.part", out.file_name().unwrap().to_string_lossy()));
    let kind = app.state::<Arc<Recorder>>().current_encoder().unwrap_or(EncoderKind::X264);
    let p = Plan {
        video_kbps: join_kbps(first.height, first.fps),
        width: first.width & !1,
        height: first.height & !1,
        fps: first.fps.round().clamp(1.0, 240.0) as u32,
    };
    let result = (|| -> Result<(), String> {
        let mut last_err = String::new();
        for (k, hw) in [(kind, true), (kind, false), (EncoderKind::X264, false)] {
            let args = join_encode_args(paths, &part, k, hw, &p, tracks, &first.audio_tracks);
            match util::run_ffmpeg(&args, Duration::from_secs(1800)) {
                Ok(o) if o.ok => return Ok(()),
                Ok(o) => last_err = util::last_lines(&o.stderr, 1),
                Err(e) => last_err = e.to_string(),
            }
            log::warn!("join with {k:?} (hw decode {hw}) failed: {last_err}");
        }
        Err(format!("Couldn't join the clips ({last_err})"))
    })();
    finish(app, &saver, &library, result, &part, &out, false)
}

/// Renames the finished `.part` into place, or cleans up after a failure.
fn finish(
    app: &AppHandle,
    saver: &Saver,
    library: &Library,
    result: Result<(), String>,
    part: &Path,
    out: &Path,
    copy: bool,
) -> Result<ClipInfo, String> {
    if let Err(e) = result {
        let _ = std::fs::remove_file(part);
        saver.release(out);
        return Err(e);
    }
    let renamed = std::fs::rename(part, out).map_err(|e| e.to_string());
    saver.release(out);
    renamed?;
    library.remember(out);
    if copy {
        copy_to_clipboard(app, out);
    }
    library.info(out).ok_or_else(|| "The new clip is unreadable".into())
}

/// Makes `<name>.gif` next to the clip from `start`..`end` seconds: 480 px
/// wide (or less), 15 fps, a palette made for the clip so colours stay true.
/// Saved next to the clip and put on the clipboard; it isn't a clip, so it
/// doesn't show up in the Library.
pub fn gif(app: &AppHandle, path: &Path, start: f64, end: f64) -> Result<PathBuf, String> {
    let len = end - start;
    if len <= 0.05 {
        return Err("Pick a part of the clip first.".into());
    }
    if len > MAX_GIF_SECS {
        return Err(format!("GIFs are limited to {MAX_GIF_SECS:.0} seconds. Set a shorter In and Out first."));
    }
    let dir = path.parent().ok_or("Invalid path")?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Glint clip".into());
    let out = util::unique_path(dir, &stem, "gif", &|_| false);
    let part = dir.join(format!(".{}.part", out.file_name().unwrap().to_string_lossy()));
    let filter = "fps=15,scale='min(480,iw)':-2:flags=lanczos,split[a][b];[a]palettegen=max_colors=192:stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4:diff_mode=rectangle";
    let args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-ss".into(),
        format!("{start:.3}"),
        "-t".into(),
        format!("{len:.3}"),
        "-i".into(),
        path.to_string_lossy().into_owned(),
        "-an".into(),
        "-filter_complex".into(),
        filter.into(),
        "-loop".into(),
        "0".into(),
        "-f".into(),
        "gif".into(),
        part.to_string_lossy().into_owned(),
    ];
    let o = util::run_ffmpeg(&args, Duration::from_secs(300)).map_err(|e| e.to_string())?;
    if !o.ok || !part.exists() {
        let _ = std::fs::remove_file(&part);
        return Err(format!("Couldn't make the GIF ({})", util::last_lines(&o.stderr, 1)));
    }
    std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
    copy_to_clipboard(app, &out);
    Ok(out)
}

/// Longest GIF: they get big fast.
pub const MAX_GIF_SECS: f64 = 15.0;

/// One frame at `t` seconds as `<name> at 0m12s.png` next to the clip,
/// put on the clipboard.
pub fn frame(app: &AppHandle, path: &Path, t: f64) -> Result<PathBuf, String> {
    let dir = path.parent().ok_or("Invalid path")?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Glint clip".into());
    // A request at (or past) the very end would find no frame: stay inside the clip.
    let dur = library::parse_mp4(path).map(|i| i.duration).unwrap_or(f64::MAX);
    let secs = t.min(dur - 0.1).max(0.0);
    let name = format!("{stem} at {}m{:02}s", (secs / 60.0) as u32, (secs % 60.0) as u32);
    let out = util::unique_path(dir, &name, "png", &|_| false);
    let args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-ss".into(),
        format!("{secs:.3}"),
        "-i".into(),
        path.to_string_lossy().into_owned(),
        "-frames:v".into(),
        "1".into(),
        "-c:v".into(),
        "png".into(),
        out.to_string_lossy().into_owned(),
    ];
    let o = util::run_ffmpeg(&args, Duration::from_secs(30)).map_err(|e| e.to_string())?;
    if !o.ok || !out.exists() {
        let why = util::last_lines(&o.stderr, 1);
        return Err(if why.trim().is_empty() { "Couldn't save the frame".into() } else { format!("Couldn't save the frame ({why})") });
    }
    copy_to_clipboard(app, &out);
    Ok(out)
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
