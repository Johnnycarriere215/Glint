//! Saving and trimming clips on Linux.
//!
//! A save asks gpu-screen-recorder for the replay, then stream-copies it into
//! the clips folder under Glint's name with the track titles and game tag the
//! Windows build writes (no video re-encode). Trimming works like Windows:
//! stream copy from a keyframe, otherwise a re-encode into a new file.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::library::{self, ClipInfo, Library};
use crate::recorder::encoder::EncoderKind;
use crate::recorder::Recorder;
use crate::settings::{Quality, SettingsStore};
use crate::{sound, toast, util};

pub struct Saver {
    reserved: Mutex<HashSet<String>>,
    busy: AtomicBool,
}

impl Saver {
    pub fn new() -> Self {
        let _ = std::fs::create_dir_all(util::tmp_dir());
        Saver { reserved: Mutex::new(HashSet::new()), busy: AtomicBool::new(false) }
    }

    pub(crate) fn reserve(&self, dir: &Path, stem: &str) -> PathBuf {
        let mut r = self.reserved.lock();
        let taken = |p: &Path| r.contains(&p.to_string_lossy().to_string());
        let p = util::unique_path(dir, stem, "mp4", &taken);
        r.insert(p.to_string_lossy().to_string());
        p
    }

    pub(crate) fn release(&self, p: &Path) {
        self.reserved.lock().remove(&p.to_string_lossy().to_string());
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SavedClip {
    pub clip: ClipInfo,
    pub elapsed_ms: u64,
}

pub fn request_save(app: &AppHandle) {
    request_save_len(app, None);
}

/// Saves the last `secs` seconds (or the whole buffer). Never blocks the caller.
pub fn request_save_len(app: &AppHandle, secs: Option<u32>) {
    let when = chrono::Local::now();
    let app = app.clone();
    let _ = std::thread::Builder::new().name("save".into()).spawn(move || {
        let saver = app.state::<Saver>();
        if saver.busy.swap(true, Ordering::AcqRel) {
            log::info!("save ignored: one is already running");
            return;
        }
        let game = crate::game::foreground();
        let after = app.state::<SettingsStore>().get().clip_after;
        if after > 0 {
            toast::show_message(&app, &format!("Saving in {after} seconds"), "Keep playing: the clip includes what happens next.");
            std::thread::sleep(Duration::from_secs(after as u64));
        }
        let started = Instant::now();
        let res = save(&app, when, secs, game.as_deref());
        saver.busy.store(false, Ordering::Release);
        match res {
            Ok(clip) => {
                let ms = started.elapsed().as_millis() as u64;
                log::info!("clip saved in {ms} ms: {} ({:.2}s, {:.1} MB)", clip.path, clip.duration, clip.size as f64 / 1e6);
                let settings = app.state::<SettingsStore>().get();
                if settings.save_sound {
                    sound::play_save();
                }
                if settings.copy_after_save {
                    let _ = util::copy_files_to_clipboard(&[PathBuf::from(&clip.path)]);
                }
                let _ = app.emit("clip-saved", &SavedClip { clip: clip.clone(), elapsed_ms: ms });
                let _ = app.emit("clips-changed", ());
                toast::show_saved(&app, &clip);
                crate::cleanup::after_save(&app);
            }
            Err(e) => {
                log::warn!("save failed: {e}");
                let _ = app.emit("save-error", &e);
                toast::show_message(&app, "Couldn't save clip", &e);
            }
        }
    });
}

fn save(app: &AppHandle, when: chrono::DateTime<chrono::Local>, secs: Option<u32>, game: Option<&str>) -> Result<ClipInfo, String> {
    let rec = app.state::<Arc<Recorder>>();
    let settings = app.state::<SettingsStore>().get();
    let secs = secs.filter(|s| *s > 0 && *s < settings.clip_length);
    let tracks = rec.tracks();
    let replay = rec.save_replay(secs)?;
    // The clip ends now; its marks are the ones in the last `duration` seconds.
    let end = Instant::now();
    let dur = library::parse_mp4(&replay).map(|i| i.duration).unwrap_or(0.0);
    let marks = Duration::try_from_secs_f64(dur)
        .ok()
        .and_then(|d| end.checked_sub(d))
        .map(|from| app.state::<crate::markers::Markers>().between(from, end))
        .unwrap_or_default();
    let out_dir = settings.output_dir();
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("Couldn't create {}: {e}", out_dir.display()))?;
    let saver = app.state::<Saver>();
    let out = saver.reserve(&out_dir, &settings.clip_stem(when, game));
    let vol = Volumes { desktop: settings.desktop_volume, mic: settings.mic_volume };
    let r = finalize(&replay, &out, &tracks, game, vol, &marks, rec.cam_rect(), None);
    saver.release(&out);
    let _ = std::fs::remove_file(&replay);
    r?;
    let lib = app.state::<Library>();
    lib.remember(&out);
    lib.info(&out).ok_or_else(|| "The saved clip is unreadable".into())
}

/// Stream-copies gpu-screen-recorder's file to `out` with Glint's metadata.
/// The Settings volume sliders (1.0 = as recorded, up to 2.0).
#[derive(Clone, Copy)]
pub struct Volumes {
    pub desktop: f32,
    pub mic: f32,
}

/// `-map`/codec arguments: a plain stream copy, or (when a volume slider isn't at 100 %)
/// the video copied and the audio rebuilt with those volumes. gpu-screen-recorder can't set
/// per-source volume, so it's applied here; "Mixed" is re-mixed from the adjusted tracks.
fn stream_args(tracks: &[String], vol: Volumes) -> Vec<String> {
    let changed = |v: f32| (v - 1.0).abs() > 0.005;
    let vf = |v: f32| format!("volume={v:.3}");
    let names: Vec<&str> = tracks.iter().map(|t| t.as_str()).collect();
    let mut a: Vec<String> = Vec::new();
    let mut push = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    match names.as_slice() {
        ["Mixed", "Desktop", "Microphone"] if changed(vol.desktop) || changed(vol.mic) => {
            let fc = format!(
                "[0:a:1]{},asplit=2[d1][d2];[0:a:2]{},asplit=2[m1][m2];[d1][m1]amix=inputs=2:normalize=0:duration=longest[mix]",
                vf(vol.desktop),
                vf(vol.mic)
            );
            push(&["-filter_complex", &fc, "-map", "0:v", "-map", "[mix]", "-map", "[d2]", "-map", "[m2]"]);
        }
        ["Desktop"] if changed(vol.desktop) => push(&["-map", "0", "-filter:a:0", &vf(vol.desktop)]),
        ["Microphone"] if changed(vol.mic) => push(&["-map", "0", "-filter:a:0", &vf(vol.mic)]),
        _ => {
            push(&["-map", "0", "-c", "copy"]);
            return a;
        }
    }
    push(&["-c:v", "copy", "-c:a", "aac", "-b:a", "160k"]);
    a
}

pub(crate) fn finalize(
    src: &Path,
    out: &Path,
    tracks: &[String],
    game: Option<&str>,
    vol: Volumes,
    marks: &[f64],
    cam: Option<[u32; 4]>,
    max_len: Option<f64>,
) -> Result<(), String> {
    let part = out.with_file_name(format!(".{}.part", out.file_name().unwrap_or_default().to_string_lossy()));
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-i"].iter().map(|s| s.to_string()).collect();
    a.push(src.to_string_lossy().into_owned());
    a.extend(stream_args(tracks, vol));
    a.extend(["-metadata:s:v:0", "handler_name=Glint Video"].iter().map(|s| s.to_string()));
    for (i, name) in tracks.iter().enumerate() {
        a.extend([format!("-metadata:s:a:{i}"), format!("title={name}")]);
        a.extend([format!("-metadata:s:a:{i}"), format!("handler_name={name}")]);
        a.extend([format!("-disposition:a:{i}"), if i == 0 { "default".into() } else { "0".into() }]);
    }
    if let Some(g) = game {
        a.extend(["-metadata".into(), format!("{}={g}", library::GAME_KEY)]);
    }
    if let Some([x, y, w, h]) = cam {
        a.extend(["-metadata".into(), format!("{}={x},{y},{w},{h}", library::CAM_KEY)]);
    }
    if let Some(m) = crate::markers::encode(marks) {
        a.extend(["-metadata".into(), format!("{}={m}", library::MARKERS_KEY)]);
    }
    if let Some(t) = max_len.filter(|t| *t > 1.0) {
        a.extend(["-t".into(), format!("{t:.3}")]);
    }
    a.extend(["-movflags", "+faststart+use_metadata_tags", "-f", "mp4"].iter().map(|s| s.to_string()));
    a.push(part.to_string_lossy().into_owned());
    // Long recordings take longer to copy: allow ~1 s per minute on top.
    let o = util::run_ffmpeg(&a, Duration::from_secs(120 + max_len.unwrap_or(0.0) as u64 / 60)).map_err(|e| format!("Couldn't run FFmpeg: {e}"))?;
    if !o.ok {
        let _ = std::fs::remove_file(&part);
        // Keep the user's footage even if the remux fails.
        return std::fs::copy(src, out).map(|_| ()).map_err(|e| format!("{} ({e})", util::last_lines(&o.stderr, 2)));
    }
    std::fs::rename(&part, out).map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrimResult {
    pub clip: ClipInfo,
    pub lossless: bool,
}

pub fn trim(app: &AppHandle, path: &Path, start: f64, end: f64, mute_desktop: bool, mute_mic: bool) -> Result<TrimResult, String> {
    let settings = app.state::<SettingsStore>().get();
    let library = app.state::<Library>();
    let info = library::parse_mp4(path).ok_or("Couldn't read this clip")?;
    if !(start.is_finite() && end.is_finite()) || start < 0.0 || end <= start + 0.25 {
        return Err("Choose a longer selection".into());
    }
    let end = end.min(info.duration);
    let names = &info.audio_tracks;
    let has = |n: &str| names.iter().position(|x| x.eq_ignore_ascii_case(n));
    let keep: Vec<usize> = match (has("Mixed"), has("Desktop"), has("Microphone")) {
        (Some(_), Some(d), Some(m)) if mute_desktop || mute_mic => match (mute_desktop, mute_mic) {
            (true, true) => vec![],
            (false, true) => vec![d],
            _ => vec![m],
        },
        _ => (0..names.len())
            .filter(|&i| {
                let n = names[i].to_lowercase();
                !(mute_desktop && n == "desktop") && !(mute_mic && n == "microphone")
            })
            .collect(),
    };

    let half_frame = 0.5 / info.fps.max(1.0);
    let key = if start <= half_frame { Some(0.0) } else { info.keyframes.iter().copied().find(|k| (k - start).abs() <= half_frame) };
    let lossless = key.is_some();
    let start = key.unwrap_or(start);
    let dur = end - start;

    let dir = crate::edit::out_dir(app, path);
    let dir = dir.as_path();
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Glint clip".into());
    let saver = app.state::<Saver>();
    let out = saver.reserve(dir, &format!("{stem} (trimmed)"));
    let part = dir.join(format!(".{}.part", out.file_name().unwrap().to_string_lossy()));

    let mut maps: Vec<String> = vec!["-map".into(), "0:v:0".into()];
    for &i in &keep {
        maps.extend(["-map".into(), format!("0:a:{i}")]);
    }
    for (o, &i) in keep.iter().enumerate() {
        maps.extend([format!("-disposition:a:{o}"), if o == 0 { "default".into() } else { "0".into() }]);
        let n = names.get(i).cloned().unwrap_or_default();
        maps.extend([format!("-metadata:s:a:{o}"), format!("title={n}"), format!("-metadata:s:a:{o}"), format!("handler_name={n}")]);
    }
    let head = |a: &mut Vec<String>| {
        a.extend(["-hide_banner", "-loglevel", "error", "-y"].iter().map(|s| s.to_string()));
        a.extend(["-ss".into(), format!("{start:.4}"), "-i".into(), path.to_string_lossy().into_owned(), "-t".into(), format!("{dur:.4}")]);
        a.extend(maps.clone());
    };
    let tail = |a: &mut Vec<String>| {
        a.extend(["-movflags", "+faststart+use_metadata_tags", "-f", "mp4"].iter().map(|s| s.to_string()));
        a.push(part.to_string_lossy().into_owned());
    };
    let run = |a: Vec<String>| -> Result<(), String> {
        let o = util::run_ffmpeg(&a, Duration::from_secs(600)).map_err(|e| e.to_string())?;
        if o.ok {
            Ok(())
        } else {
            let _ = std::fs::remove_file(&part);
            Err(util::last_lines(&o.stderr, 2))
        }
    };

    let result = if lossless {
        let mut a = Vec::new();
        head(&mut a);
        a.extend(["-c".into(), "copy".into()]);
        tail(&mut a);
        run(a)
    } else {
        let kind = app.state::<Arc<Recorder>>().current_encoder().unwrap_or(EncoderKind::X264);
        let mut attempts = vec![kind];
        if kind != EncoderKind::X264 {
            attempts.push(EncoderKind::X264);
        }
        let mut last = String::new();
        let mut ok = false;
        for k in attempts {
            let mut a = Vec::new();
            head(&mut a);
            a.extend(video_args(k, settings.quality));
            a.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "160k".into()]);
            tail(&mut a);
            match run(a) {
                Ok(()) => {
                    ok = true;
                    break;
                }
                Err(e) => {
                    log::warn!("trim re-encode with {k:?} failed: {e}");
                    last = e;
                }
            }
        }
        if ok {
            Ok(())
        } else {
            Err(last)
        }
    };
    if let Err(e) = result {
        saver.release(&out);
        return Err(format!("Trim failed: {e}"));
    }
    std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
    saver.release(&out);
    library.remember(&out);
    let clip = library.info(&out).ok_or("Trimmed file is unreadable")?;
    log::info!("trimmed {} → {} ({})", path.display(), out.display(), if lossless { "stream copy" } else { "re-encoded" });
    Ok(TrimResult { clip, lossless })
}

fn video_args(k: EncoderKind, q: Quality) -> Vec<String> {
    let cq = match q {
        Quality::Performance => 26,
        Quality::Balanced => 23,
        Quality::Quality => 20,
    };
    let v: Vec<String> = match k {
        EncoderKind::Nvenc => vec!["-c:v".into(), "h264_nvenc".into(), "-preset".into(), "p5".into(), "-rc".into(), "vbr".into(), "-cq".into(), cq.to_string(), "-b:v".into(), "0".into()],
        _ => vec!["-c:v".into(), "libx264".into(), "-preset".into(), "veryfast".into(), "-crf".into(), cq.to_string()],
    };
    let mut v = v;
    v.extend(["-pix_fmt".into(), "yuv420p".into()]);
    v
}

#[cfg(test)]
mod volume_tests {
    use super::{stream_args, Volumes};

    fn t(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn copies_at_full_volume() {
        let a = stream_args(&t(&["Mixed", "Desktop", "Microphone"]), Volumes { desktop: 1.0, mic: 1.0 });
        assert_eq!(a, t(&["-map", "0", "-c", "copy"]));
    }

    #[test]
    fn remixes_when_a_slider_moved() {
        let a = stream_args(&t(&["Mixed", "Desktop", "Microphone"]), Volumes { desktop: 1.0, mic: 0.5 });
        let fc = &a[a.iter().position(|x| x == "-filter_complex").unwrap() + 1];
        assert!(fc.contains("[0:a:2]volume=0.500"), "{fc}");
        assert!(a.ends_with(&t(&["-c:v", "copy", "-c:a", "aac", "-b:a", "160k"])));
        let one = stream_args(&t(&["Desktop"]), Volumes { desktop: 1.5, mic: 1.0 });
        assert!(one.contains(&"volume=1.500".to_string()));
    }
}
