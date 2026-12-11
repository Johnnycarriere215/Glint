//! Small edits on a clip or any MP4/MOV the user opened: keep or cut out the
//! selection, change speed and volume, fade in/out, crop to a shape, rotate
//! and flip. Always re-encodes (on the GPU when it can) into a new file:
//! `<name> (edited).mp4`. The original is never touched.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use tauri::{AppHandle, Manager};

use crate::clip::Saver;
use crate::export::{codec_args, Plan, HWACCEL};
use crate::library::{self, ClipInfo, Library, Mp4Info};
use crate::recorder::encoder::EncoderKind;
use crate::recorder::Recorder;
use crate::util;

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Request {
    pub start: f64,
    pub end: f64,
    /// Remove the selection and keep what's around it.
    pub cut: bool,
    /// 0.25 to 4.
    pub speed: f64,
    /// 0 to 3 (1 = unchanged).
    pub volume: f64,
    /// Seconds, in the edited video's time.
    pub fade_in: f64,
    pub fade_out: f64,
    /// "", "16:9", "9:16", "1:1", "4:3", "4:5", "21:9".
    pub crop: String,
    /// 0, 90, 180 or 270 degrees clockwise.
    pub rotate: u32,
    pub flip: bool,
    pub mute_desktop: bool,
    pub mute_mic: bool,
    /// Play the selection backwards (short selections only).
    pub reverse: bool,
}

/// Longest selection that may be reversed (FFmpeg holds it all in memory).
pub const REVERSE_MAX: f64 = 30.0;

/// The parts of the source to keep, in order.
fn segments(req: &Request, duration: f64) -> Result<Vec<(f64, f64)>, String> {
    let s = req.start.max(0.0);
    let e = if req.end > s { req.end.min(duration) } else { duration };
    let segs: Vec<(f64, f64)> = if req.cut {
        [(0.0, s), (e, duration)].into_iter().filter(|(a, b)| b - a >= 0.05).collect()
    } else {
        vec![(s, e)]
    };
    let total: f64 = segs.iter().map(|(a, b)| b - a).sum();
    if segs.is_empty() || total < 0.25 {
        return Err(if req.cut { "Nothing would be left. Select less to cut out.".into() } else { "Choose a longer selection".into() });
    }
    Ok(segs)
}

/// Width/height of `w`×`h` cropped to `aspect` (centered), even numbers.
fn crop_box(w: u32, h: u32, aspect: &str) -> Option<(u32, u32)> {
    let (a, b) = aspect.split_once(':')?;
    let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
    if a <= 0.0 || b <= 0.0 {
        return None;
    }
    let want = a / b;
    let (w, h) = (w as f64, h as f64);
    let (cw, ch) = if w / h > want { (h * want, h) } else { (w, w / want) };
    Some(((cw as u32) & !1, (ch as u32) & !1))
}

/// `atempo` only takes 0.5..=2 per filter, so chain them.
fn atempo(speed: f64) -> String {
    let mut parts = Vec::new();
    let mut s = speed;
    while s > 2.0 {
        parts.push("atempo=2".to_string());
        s /= 2.0;
    }
    while s < 0.5 {
        parts.push("atempo=0.5".to_string());
        s /= 0.5;
    }
    parts.push(format!("atempo={s:.4}"));
    parts.join(",")
}

/// Which audio track to edit from: Mixed, or the one the user kept.
fn audio_track(info: &Mp4Info, mute_desktop: bool, mute_mic: bool) -> Option<usize> {
    let names = &info.audio_tracks;
    let has = |n: &str| names.iter().position(|x| x.eq_ignore_ascii_case(n));
    match (has("Desktop"), has("Microphone")) {
        (Some(d), Some(m)) => match (mute_desktop, mute_mic) {
            (true, true) => None,
            (false, true) => Some(d),
            (true, false) => Some(m),
            _ => has("Mixed").or(Some(0)),
        },
        _ if names.is_empty() || (mute_desktop && mute_mic) => None,
        _ => Some(0),
    }
}

/// The filter graph: `[v]` (and `[a]` when `audio` is some) out. Returns the
/// graph, the output size and the output length in seconds.
fn graph(req: &Request, info: &Mp4Info, audio: Option<usize>) -> Result<(String, u32, u32, f64), String> {
    let segs = segments(req, info.duration)?;
    let speed = if req.speed > 0.0 { req.speed } else { 1.0 };
    let mut g = Vec::new();
    let n = segs.len();
    for (i, (a, b)) in segs.iter().enumerate() {
        g.push(format!("[0:v]trim=start={a:.4}:end={b:.4},setpts=PTS-STARTPTS[v{i}]"));
        if let Some(t) = audio {
            g.push(format!("[0:a:{t}]atrim=start={a:.4}:end={b:.4},asetpts=PTS-STARTPTS[a{i}]"));
        }
    }
    let (vin, ain) = if n == 1 {
        ("[v0]".to_string(), "[a0]".to_string())
    } else {
        let ins: String = (0..n).map(|i| if audio.is_some() { format!("[v{i}][a{i}]") } else { format!("[v{i}]") }).collect();
        g.push(format!("{ins}concat=n={n}:v=1:a={}[vc]{}", audio.is_some() as u8, if audio.is_some() { "[ac]" } else { "" }));
        ("[vc]".to_string(), "[ac]".to_string())
    };

    let len = segs.iter().map(|(a, b)| b - a).sum::<f64>() / speed;
    let (mut w, mut h) = (info.width.max(2), info.height.max(2));
    let mut v: Vec<String> = Vec::new();
    if req.reverse {
        v.push("reverse".into());
    }
    if !req.crop.is_empty() {
        let (cw, ch) = crop_box(w, h, &req.crop).ok_or("Unknown crop shape")?;
        v.push(format!("crop={cw}:{ch}"));
        (w, h) = (cw, ch);
    }
    match req.rotate % 360 {
        90 => {
            v.push("transpose=1".into());
            (w, h) = (h, w);
        }
        180 => v.push("hflip,vflip".into()),
        270 => {
            v.push("transpose=2".into());
            (w, h) = (h, w);
        }
        _ => {}
    }
    if req.flip {
        v.push("hflip".into());
    }
    if (speed - 1.0).abs() > 1e-3 {
        v.push(format!("setpts=PTS/{speed:.4}"));
    }
    let fi = req.fade_in.clamp(0.0, len / 2.0);
    let fo = req.fade_out.clamp(0.0, len / 2.0);
    if fi > 0.0 {
        v.push(format!("fade=t=in:st=0:d={fi:.3}"));
    }
    if fo > 0.0 {
        v.push(format!("fade=t=out:st={:.3}:d={fo:.3}", len - fo));
    }
    v.push("format=yuv420p".into());
    g.push(format!("{vin}{}[v]", v.join(",")));

    if audio.is_some() {
        let mut a: Vec<String> = Vec::new();
        if req.reverse {
            a.push("areverse".into());
        }
        if (speed - 1.0).abs() > 1e-3 {
            a.push(atempo(speed));
        }
        let vol = if req.volume > 0.0 { req.volume } else { 1.0 };
        if (vol - 1.0).abs() > 1e-3 {
            a.push(format!("volume={vol:.3}"));
        }
        if fi > 0.0 {
            a.push(format!("afade=t=in:st=0:d={fi:.3}"));
        }
        if fo > 0.0 {
            a.push(format!("afade=t=out:st={:.3}:d={fo:.3}", len - fo));
        }
        if a.is_empty() {
            a.push("anull".into());
        }
        g.push(format!("{ain}{}[a]", a.join(",")));
    }
    Ok((g.join(";"), w, h, len))
}

/// Where an edit of `path` goes: next to a clip, or into the clips folder for
/// a video opened from elsewhere.
pub fn out_dir(app: &AppHandle, path: &Path) -> PathBuf {
    let out = app.state::<crate::settings::SettingsStore>().get().output_dir();
    if app.state::<Library>().is_opened(path) {
        out
    } else {
        path.parent().map(Path::to_path_buf).unwrap_or(out)
    }
}

/// Containers opened in place (the Player plays them as they are).
const IN_PLACE: [&str; 3] = ["mp4", "m4v", "mov"];
/// Containers copied into an MP4 in the clips folder first.
const IMPORT: [&str; 13] = ["mkv", "webm", "avi", "flv", "ts", "mts", "m2ts", "wmv", "mpg", "mpeg", "ogv", "3gp", "mxf"];

/// Opens a video from anywhere for playing and editing. MP4/MOV play where
/// they are; other formats are copied into an MP4 in the clips folder.
pub fn open(app: &AppHandle, path: &Path) -> Result<ClipInfo, String> {
    if !path.is_file() {
        return Err("That file doesn't exist anymore".into());
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let lib = app.state::<Library>();
    if IN_PLACE.contains(&ext.as_str()) && library::parse_mp4(path).map(|m| m.duration > 0.0).unwrap_or(false) {
        lib.open_external(path);
        return lib.info(path).ok_or_else(|| "Couldn't read this video".into());
    }
    if !IMPORT.contains(&ext.as_str()) && !IN_PLACE.contains(&ext.as_str()) {
        return Err("Glint opens video files (MP4, MKV, MOV, WebM, AVI…)".into());
    }
    import(app, path)
}

/// Copies a video into `<clips>/<name>.mp4`: streams as they are when MP4
/// can hold them, otherwise re-encoded.
fn import(app: &AppHandle, path: &Path) -> Result<ClipInfo, String> {
    let dir = app.state::<crate::settings::SettingsStore>().get().output_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Video".into());
    let saver = app.state::<Saver>();
    let out = saver.reserve(&dir, &stem);
    let part = dir.join(format!(".{}.part", out.file_name().unwrap_or_default().to_string_lossy()));
    let src = path.to_string_lossy().into_owned();
    let codec = util::output_of(
        "ffprobe",
        &["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name", "-of", "csv=p=0", &src],
    )
    .unwrap_or_default();
    let copyable = matches!(codec.trim(), "h264" | "hevc");
    let mut attempts: Vec<Vec<&str>> = Vec::new();
    if copyable {
        attempts.push(vec!["-c:v", "copy", "-c:a", "aac", "-b:a", "192k"]);
    }
    attempts.push(vec!["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"]);
    let mut last = String::new();
    for codec_args in attempts {
        let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-i", &src, "-map", "0:v:0", "-map", "0:a?"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        a.extend(codec_args.iter().map(|s| s.to_string()));
        a.extend(["-movflags", "+faststart", "-f", "mp4"].iter().map(|s| s.to_string()));
        a.push(part.to_string_lossy().into_owned());
        match util::run_ffmpeg(&a, Duration::from_secs(3600)) {
            Ok(o) if o.ok => {
                last.clear();
                break;
            }
            Ok(o) => last = util::last_lines(&o.stderr, 1),
            Err(e) => last = e.to_string(),
        }
        log::warn!("import of {} failed: {last}", path.display());
    }
    if !last.is_empty() {
        let _ = std::fs::remove_file(&part);
        saver.release(&out);
        return Err(format!("Couldn't open this video ({last})"));
    }
    let renamed = std::fs::rename(&part, &out).map_err(|e| e.to_string());
    saver.release(&out);
    renamed?;
    let lib = app.state::<Library>();
    lib.remember(&out);
    log::info!("imported {} → {}", path.display(), out.display());
    lib.info(&out).ok_or_else(|| "The copied video is unreadable".into())
}

pub fn edit(app: &AppHandle, path: &Path, req: &Request) -> Result<ClipInfo, String> {
    let info = library::parse_mp4(path).ok_or("Couldn't read this video")?;
    if !(0.25..=4.0).contains(&req.speed) {
        return Err("Speed must be between 0.25x and 4x".into());
    }
    if !(0.0..=3.0).contains(&req.volume) {
        return Err("Volume must be between 0 and 300%".into());
    }
    if req.reverse && (req.cut || req.end - req.start > REVERSE_MAX) {
        return Err(format!("Reverse works on a selection of {REVERSE_MAX:.0} seconds or less"));
    }
    let audio = if req.volume == 0.0 { None } else { audio_track(&info, req.mute_desktop, req.mute_mic) };
    let (g, w, h, len) = graph(req, &info, audio)?;
    let fps = info.fps.round().clamp(24.0, 60.0) as u32;
    // About what the recorder uses per pixel, so edits don't look worse.
    let kbps = ((w as f64 * h as f64 * fps as f64) * 0.12 / 1000.0).clamp(3_000.0, 40_000.0) as u32;
    let p = Plan { video_kbps: kbps, width: w, height: h, fps };

    let dir = out_dir(app, path);
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Glint clip".into());
    let stem = stem.trim_end_matches(" (edited)").to_string();
    let saver = app.state::<Saver>();
    let out = saver.reserve(&dir, &format!("{stem} (edited)"));
    let part = dir.join(format!(".{}.part", out.file_name().unwrap_or_default().to_string_lossy()));
    let kind = app.state::<Arc<Recorder>>().current_encoder().unwrap_or(EncoderKind::X264);
    let timeout = Duration::from_secs((len * 6.0 + info.duration + 120.0) as u64);

    let mut last_err = String::new();
    let mut ok = false;
    for (k, hw) in [(kind, true), (kind, false), (EncoderKind::X264, false)] {
        let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].iter().map(|s| s.to_string()).collect();
        if hw {
            a.extend(["-hwaccel".into(), HWACCEL.into()]);
        }
        a.extend(["-i".into(), path.to_string_lossy().into_owned()]);
        a.extend(["-filter_complex".into(), g.clone(), "-map".into(), "[v]".into()]);
        if audio.is_some() {
            a.extend(["-map".into(), "[a]".into()]);
        }
        a.extend(["-r".into(), fps.to_string()]);
        a.extend(codec_args(k, &p));
        if audio.is_some() {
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
        log::warn!("edit with {k:?} (hw decode {hw}) failed: {last_err}");
    }
    if !ok {
        let _ = std::fs::remove_file(&part);
        saver.release(&out);
        return Err(format!("Couldn't save the edit ({last_err})"));
    }
    let renamed = std::fs::rename(&part, &out).map_err(|e| e.to_string());
    saver.release(&out);
    renamed?;
    let lib = app.state::<Library>();
    lib.remember(&out);
    log::info!("edited {} → {} ({len:.1}s, {w}x{h})", path.display(), out.display());
    lib.info(&out).ok_or_else(|| "The edited video is unreadable".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> Mp4Info {
        Mp4Info {
            duration: 30.0,
            width: 1920,
            height: 1080,
            fps: 60.0,
            audio_tracks: vec!["Mixed".into(), "Desktop".into(), "Microphone".into()],
            ..Default::default()
        }
    }

    fn req() -> Request {
        Request { start: 5.0, end: 15.0, speed: 1.0, volume: 1.0, ..Default::default() }
    }

    #[test]
    fn keeps_the_selection() {
        let (g, w, h, len) = graph(&req(), &info(), Some(0)).unwrap();
        assert!(g.contains("[0:v]trim=start=5.0000:end=15.0000"), "{g}");
        assert!(!g.contains("concat"));
        assert_eq!((w, h, len), (1920, 1080, 10.0));
    }

    #[test]
    fn cut_joins_what_is_around() {
        let r = Request { cut: true, ..req() };
        let (g, _, _, len) = graph(&r, &info(), Some(0)).unwrap();
        assert!(g.contains("trim=start=0.0000:end=5.0000"), "{g}");
        assert!(g.contains("trim=start=15.0000:end=30.0000"), "{g}");
        assert!(g.contains("[v0][a0][v1][a1]concat=n=2:v=1:a=1[vc][ac]"), "{g}");
        assert_eq!(len, 20.0);
        let all = Request { cut: true, start: 0.0, end: 30.0, ..req() };
        assert!(graph(&all, &info(), None).is_err());
    }

    #[test]
    fn crop_rotate_speed_fade() {
        let r = Request { crop: "9:16".into(), rotate: 90, speed: 2.0, fade_out: 1.0, volume: 1.5, ..req() };
        let (g, w, h, len) = graph(&r, &info(), Some(0)).unwrap();
        assert!(g.contains("crop=606:1080"), "{g}");
        assert!(g.contains("transpose=1"));
        assert_eq!((w, h), (1080, 606));
        assert_eq!(len, 5.0);
        assert!(g.contains("fade=t=out:st=4.000:d=1.000"), "{g}");
        assert!(g.contains("atempo=2.0000,volume=1.500,afade=t=out"), "{g}");
    }

    #[test]
    fn picks_the_track_to_keep() {
        let i = info();
        assert_eq!(audio_track(&i, false, false), Some(0));
        assert_eq!(audio_track(&i, false, true), Some(1));
        assert_eq!(audio_track(&i, true, false), Some(2));
        assert_eq!(audio_track(&i, true, true), None);
        assert_eq!(atempo(0.25), "atempo=0.5,atempo=0.5000");
        assert_eq!(atempo(4.0), "atempo=2,atempo=2.0000");
    }
}
