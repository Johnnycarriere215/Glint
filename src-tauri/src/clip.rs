//! Saving clips (hotkey) and trimming them (player).
//!
//! Save = stream copy of the buffered segments (never a video re-encode),
//! exact start via an MP4 edit list (negative output offset), plus AAC audio
//! cut from the ring buffers on the same QPC timeline:
//!   track 1  Mixed (default, plays everywhere)
//!   track 2  Desktop
//!   track 3  Microphone
//! With only one source enabled the clip has that single track.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::audio::AudioEngine;
use crate::library::{self, ClipInfo, Library};
use crate::recorder::encoder::{self, EncoderChoice, EncoderKind, FramePath, VideoParams};
use crate::recorder::Recorder;
use crate::settings::{Settings, SettingsStore};
use crate::{sound, toast, util};

pub struct Saver {
    reserved: Mutex<HashSet<String>>,
    seq: AtomicU64,
}

impl Saver {
    pub fn new() -> Self {
        let _ = std::fs::create_dir_all(util::tmp_dir());
        if let Ok(rd) = std::fs::read_dir(util::tmp_dir()) {
            for e in rd.flatten() {
                let _ = std::fs::remove_file(e.path());
            }
        }
        Saver { reserved: Mutex::new(HashSet::new()), seq: AtomicU64::new(1) }
    }

    pub(crate) fn reserve(&self, dir: &Path, stem: &str) -> PathBuf {
        let mut r = self.reserved.lock();
        let taken = |p: &Path| r.contains(&p.to_string_lossy().to_lowercase());
        let p = util::unique_path(dir, stem, "mp4", &taken);
        r.insert(p.to_string_lossy().to_lowercase());
        p
    }

    pub(crate) fn release(&self, p: &Path) {
        self.reserved.lock().remove(&p.to_string_lossy().to_lowercase());
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SavedClip {
    pub clip: ClipInfo,
    pub elapsed_ms: u64,
}

/// Called from the hotkey / tray / UI. Never blocks: the save runs on its own thread.
pub fn request_save(app: &AppHandle) {
    request_save_len(app, None);
}

/// Saves the last `secs` seconds (capped at the buffer's clip length), or the
/// normal clip length.
pub fn request_save_len(app: &AppHandle, secs: Option<u32>) {
    let t_press = util::qpc_now_100ns();
    let when = chrono::Local::now();
    let app = app.clone();
    let _ = std::thread::Builder::new().name("save".into()).spawn(move || {
        let game = crate::game::foreground();
        // "Clip the next few seconds too": the clip ends that much after the key.
        let after = app.state::<SettingsStore>().get().clip_after;
        let t_end = t_press + after as i64 * 10_000_000;
        if after > 0 {
            toast::show_message(&app, &format!("Saving in {after} seconds"), "Keep playing: the clip includes what happens next.");
            std::thread::sleep(Duration::from_secs(after as u64) + Duration::from_millis(150));
        }
        let started = Instant::now();
        match save(&app, t_end, when, secs, game.as_deref()) {
            Ok(saved) => {
                let ms = started.elapsed().as_millis() as u64;
                log::info!(
                    "clip saved in {ms} ms: {} ({:.2}s, {:.1} MB)",
                    saved.clip.path,
                    saved.clip.duration,
                    saved.clip.size as f64 / 1e6
                );
                let settings = app.state::<SettingsStore>().get();
                if settings.save_sound {
                    sound::play_save();
                }
                if settings.copy_after_save {
                    if let Some(h) = app.get_webview_window("main").and_then(|w| w.hwnd().ok()) {
                        let _ = util::copy_file_to_clipboard(h, Path::new(&saved.clip.path));
                    }
                }
                let payload = SavedClip { clip: saved.clip.clone(), elapsed_ms: ms };
                let _ = app.emit("clip-saved", &payload);
                toast::show_saved(&app, &saved.clip);
            }
            Err(e) => {
                log::warn!("save failed: {e}");
                let _ = app.emit("save-error", &e);
                toast::show_message(&app, "Couldn't save clip", &e);
            }
        }
    });
}

struct Saved {
    clip: ClipInfo,
}

pub(crate) fn to_s16(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Desktop + mic with a soft knee above −1 dBFS so loud moments don't clip harshly.
pub(crate) fn mix(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter()
        .zip(b)
        .map(|(x, y)| {
            let s = x + y;
            let m = s.abs();
            if m <= 0.89 {
                s
            } else {
                s.signum() * (0.89 + 0.11 * ((m - 0.89) / 0.11).tanh())
            }
        })
        .collect()
}

fn save(
    app: &AppHandle,
    t_press: i64,
    when: chrono::DateTime<chrono::Local>,
    secs: Option<u32>,
    game: Option<&str>,
) -> Result<Saved, String> {
    let settings = app.state::<SettingsStore>().get();
    let rec = app.state::<Arc<Recorder>>();
    let audio = app.state::<Arc<AudioEngine>>();
    let saver = app.state::<Saver>();
    let library = app.state::<Library>();

    let _guard = rec.begin_save();
    let t0 = Instant::now();
    let secs = secs.map(|s| s.min(settings.clip_length)).unwrap_or(settings.clip_length);
    let len = secs as i64 * 10_000_000;
    let src = rec.snapshot(t_press - len, t_press)?;
    log::debug!(
        "save window: press={t_press} seg0_qpc={} offset={:.4}s duration={:.4}s parts={} joined={}",
        src.seg0_qpc,
        src.offset,
        src.duration,
        src.parts.len(),
        src.joined
    );

    // Audio for [first segment start, press]: the video before the clip start
    // is pre-roll hidden by the edit list, audio gets the same treatment.
    audio.wait_covered(t_press, Duration::from_millis(60));
    let a_start = src.seg0_qpc;
    let a_end = a_start + ((src.offset + src.duration) * 1e7).round() as i64;
    let desk = (settings.desktop_audio && audio.desktop.is_running())
        .then(|| audio.desktop.slice(a_start, a_end, settings.desktop_volume));
    let mic = (settings.mic_audio && audio.mic.is_running())
        .then(|| audio.mic.slice(a_start, a_end, settings.mic_volume));
    let mut tracks: Vec<(&str, Vec<f32>)> = Vec::new();
    match (desk, mic) {
        (Some(d), Some(m)) => {
            tracks.push(("Mixed", mix(&d, &m)));
            tracks.push(("Desktop", d));
            tracks.push(("Microphone", m));
        }
        (Some(d), None) => tracks.push(("Desktop", d)),
        (None, Some(m)) => tracks.push(("Microphone", m)),
        (None, None) => {}
    }

    let t_audio = t0.elapsed();
    let id = saver.seq.fetch_add(1, Ordering::SeqCst);
    let tmp = util::tmp_dir();
    let _ = std::fs::create_dir_all(&tmp);
    let mut raws: Vec<PathBuf> = Vec::new();
    for (i, (_, pcm)) in tracks.iter().enumerate() {
        let p = tmp.join(format!("save{id}_{i}.pcm"));
        std::fs::write(&p, to_s16(pcm)).map_err(|e| format!("Couldn't write temp audio: {e}"))?;
        raws.push(p);
    }
    // Footage spanning a capture restart: an ffconcat list places each piece
    // at its real time (see `SaveSource::parts`).
    let list = if src.joined {
        let p = tmp.join(format!("save{id}.ffconcat"));
        std::fs::write(&p, ffconcat(&src)).map_err(|e| format!("Couldn't write temp list: {e}"))?;
        Some(p)
    } else {
        None
    };
    let t_pcm = t0.elapsed();

    let out_dir = settings.output_dir();
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("Output folder unavailable: {e}"))?;
    let final_path = saver.reserve(&out_dir, &settings.clip_stem(when, game));
    let part = out_dir.join(format!(
        ".{}.part",
        final_path.file_name().unwrap().to_string_lossy()
    ));

    let result = (|| {
        let mut audio_codec = settings.audio_encoder.clone();
        for attempt in 0..2 {
            let args = save_args(&src, list.as_deref(), &tracks, &raws, &[], &audio_codec, game, &part);
            let timeout = Duration::from_secs(30 + settings.clip_length as u64 / 2);
            let out = util::run_ffmpeg(&args, timeout).map_err(|e| e.to_string())?;
            if out.ok {
                return Ok(());
            }
            let _ = std::fs::remove_file(&part);
            log::warn!("save ffmpeg failed ({audio_codec}): {}", util::last_lines(&out.stderr, 4));
            if attempt == 0 && audio_codec == "aac_mf" && !tracks.is_empty() {
                // Media Foundation missing (Windows N editions) → native AAC.
                audio_codec = "aac".into();
                app.state::<SettingsStore>().update(|s| s.audio_encoder = "aac".into());
                continue;
            }
            return Err(format!("FFmpeg couldn't write the clip ({})", util::last_lines(&out.stderr, 1)));
        }
        Err("FFmpeg couldn't write the clip".into())
    })();
    let t_ffmpeg = t0.elapsed();
    for r in raws.iter().chain(list.iter()) {
        let _ = std::fs::remove_file(r);
    }
    if let Err(e) = result {
        saver.release(&final_path);
        return Err(e);
    }
    let mut dest = final_path.clone();
    if dest.exists() {
        dest = saver.reserve(&out_dir, &settings.clip_stem(when, game));
        saver.release(&final_path);
    }
    std::fs::rename(&part, &dest).map_err(|e| format!("Couldn't finish the file: {e}"))?;
    saver.release(&dest);
    saver.release(&final_path);
    library.remember(&dest);
    let clip = library.info(&dest).ok_or("Saved file is unreadable")?;
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    log::debug!(
        "save timing: snapshot+audio {:.0} ms, temp files {:.0} ms, ffmpeg {:.0} ms, finish {:.0} ms",
        ms(t_audio),
        ms(t_pcm - t_audio),
        ms(t_ffmpeg - t_pcm),
        ms(t0.elapsed() - t_ffmpeg)
    );
    Ok(Saved { clip })
}

/// ffconcat list: one byte-concatenated entry per capture session; every entry
/// but the last carries its duration on the output timeline.
pub(crate) fn ffconcat(src: &crate::recorder::SaveSource) -> String {
    let mut out = String::from("ffconcat version 1.0\n");
    for part in &src.parts {
        // Forward slashes; a quote inside a quoted token is written as '\''.
        let joined = part.paths.iter().map(|p| p.to_string_lossy().replace('\\', "/")).collect::<Vec<_>>().join("|");
        let url = format!("concat:{joined}").replace('\'', r"'\''");
        out.push_str(&format!("file '{url}'\n"));
        if let Some(d) = part.duration {
            out.push_str(&format!("duration {d:.6}\n"));
        }
    }
    out
}

/// FFmpeg arguments that write `src` plus the raw PCM `raws` (one per track,
/// s16le 48 kHz stereo; `skips[i]` seconds are dropped from the start of
/// raw `i`, missing = 0) as an MP4 at `out`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn save_args(
    src: &crate::recorder::SaveSource,
    list: Option<&Path>,
    tracks: &[(&str, Vec<f32>)],
    raws: &[PathBuf],
    skips: &[f64],
    audio_codec: &str,
    game: Option<&str>,
    out: &Path,
) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut p = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    p(&["-hide_banner", "-loglevel", "error", "-y"]);
    let t = format!("{:.4}", src.offset + src.duration);
    match list {
        // Pieces from several capture sessions, placed by the list's durations.
        Some(l) => p(&[
            "-f", "concat", "-safe", "0", "-protocol_whitelist", "file,concat",
            "-t", &t, "-i", &l.to_string_lossy(),
        ]),
        // One session: byte-concatenate the segments (one continuous timeline).
        None => {
            let concat = src
                .parts
                .iter()
                .flat_map(|part| part.paths.iter())
                .map(|s| s.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("|");
            p(&["-t", &t, "-i", &format!("concat:{concat}")]);
        }
    }
    for (i, r) in raws.iter().enumerate() {
        let skip = skips.get(i).copied().unwrap_or(0.0);
        if skip > 0.0005 {
            p(&["-ss", &format!("{skip:.4}")]);
        }
        p(&["-f", "s16le", "-ar", "48000", "-ac", "2", "-i", &r.to_string_lossy()]);
    }
    p(&["-map", "0:v:0"]);
    for i in 0..raws.len() {
        p(&["-map", &format!("{}:a:0", i + 1)]);
    }
    p(&["-c:v", "copy", "-metadata:s:v:0", "handler_name=Glint Video"]);
    if !raws.is_empty() {
        p(&["-c:a", audio_codec, "-b:a", "160k"]);
        for (i, (name, _)) in tracks.iter().enumerate() {
            p(&[&format!("-metadata:s:a:{i}"), &format!("title={name}")]);
            p(&[&format!("-metadata:s:a:{i}"), &format!("handler_name={name}")]);
            p(&[&format!("-disposition:a:{i}"), if i == 0 { "default" } else { "0" }]);
        }
    }
    if src.offset > 0.0005 {
        // Frames before the requested start become negative → MP4 edit list,
        // so players start exactly at the clip start with no re-encode.
        p(&["-output_ts_offset", &format!("-{:.4}", src.offset)]);
    }
    if let Some(g) = game {
        p(&["-metadata", &format!("{}={g}", library::GAME_KEY)]);
    }
    p(&["-movflags", "+faststart+use_metadata_tags", "-f", "mp4"]);
    a.push(out.to_string_lossy().into_owned());
    a
}

// ------------------------------------------------------------------ trim

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TrimResult {
    pub clip: ClipInfo,
    pub lossless: bool,
}

pub fn trim(
    app: &AppHandle,
    path: &Path,
    start: f64,
    end: f64,
    mute_desktop: bool,
    mute_mic: bool,
) -> Result<TrimResult, String> {
    let settings: Settings = app.state::<SettingsStore>().get();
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
            (true, false) => vec![m],
            _ => unreachable!(),
        },
        _ => (0..names.len())
            .filter(|&i| {
                let n = names[i].to_lowercase();
                !(mute_desktop && n == "desktop") && !(mute_mic && n == "microphone")
            })
            .collect(),
    };

    // Lossless when the start lands on a keyframe (within half a frame).
    let half_frame = 0.5 / info.fps.max(1.0);
    let key = if start <= half_frame {
        Some(0.0)
    } else {
        info.keyframes.iter().copied().find(|k| (k - start).abs() <= half_frame)
    };
    let lossless = key.is_some();
    let start = key.unwrap_or(start);
    let dur = end - start;

    let dir = path.parent().ok_or("Invalid path")?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Glint clip".into());
    let saver = app.state::<Saver>();
    let out = saver.reserve(dir, &format!("{stem} (trimmed)"));
    let part = dir.join(format!(".{}.part", out.file_name().unwrap().to_string_lossy()));

    let mut common_out: Vec<String> = vec!["-map".into(), "0:v:0".into()];
    for &i in &keep {
        common_out.extend(["-map".into(), format!("0:a:{i}")]);
    }
    for (o, &i) in keep.iter().enumerate() {
        common_out.extend([format!("-disposition:a:{o}"), if o == 0 { "default".into() } else { "0".into() }]);
        let n = names.get(i).cloned().unwrap_or_default();
        common_out.extend([format!("-metadata:s:a:{o}"), format!("title={n}")]);
        common_out.extend([format!("-metadata:s:a:{o}"), format!("handler_name={n}")]);
    }

    let run = |args: Vec<String>| -> Result<(), String> {
        let o = util::run_ffmpeg(&args, Duration::from_secs(600)).map_err(|e| e.to_string())?;
        if o.ok {
            Ok(())
        } else {
            let _ = std::fs::remove_file(&part);
            Err(util::last_lines(&o.stderr, 2))
        }
    };

    let result = if lossless {
        let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].iter().map(|s| s.to_string()).collect();
        a.extend(["-ss".into(), format!("{start:.4}"), "-i".into(), path.to_string_lossy().into_owned()]);
        a.extend(["-t".into(), format!("{dur:.4}")]);
        a.extend(common_out.clone());
        a.extend(["-c".into(), "copy".into(), "-movflags".into(), "+faststart+use_metadata_tags".into(), "-f".into(), "mp4".into()]);
        a.push(part.to_string_lossy().into_owned());
        run(a)
    } else {
        // Re-encode with the hardware encoder in use (fast), falling back to
        // software decode, then x264.
        let rec = app.state::<Arc<Recorder>>();
        let kind = rec.current_encoder().unwrap_or(EncoderKind::X264);
        let params = VideoParams {
            adapter_idx: 0,
            output_idx: 0,
            width: info.width.max(2),
            height: info.height.max(2),
            fps: info.fps.round().max(1.0) as u32,
            quality: settings.quality,
        };
        let attempts: Vec<(EncoderKind, bool)> = vec![(kind, true), (kind, false), (EncoderKind::X264, false)];
        let mut last_err = String::new();
        let mut ok = false;
        for (k, hw_decode) in attempts {
            let choice = EncoderChoice { kind: k, path: FramePath::Download };
            let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].iter().map(|s| s.to_string()).collect();
            if hw_decode {
                match k {
                    EncoderKind::Nvenc | EncoderKind::Amf => a.extend(
                        ["-hwaccel", "d3d11va", "-hwaccel_output_format", "d3d11"].iter().map(|s| s.to_string()),
                    ),
                    EncoderKind::Qsv => a.extend(
                        ["-hwaccel", "qsv", "-hwaccel_output_format", "qsv"].iter().map(|s| s.to_string()),
                    ),
                    _ => a.extend(["-hwaccel", "d3d11va"].iter().map(|s| s.to_string())),
                }
            }
            a.extend(["-ss".into(), format!("{start:.4}"), "-i".into(), path.to_string_lossy().into_owned()]);
            a.extend(["-t".into(), format!("{dur:.4}")]);
            a.extend(common_out.clone());
            let enc = encoder::encoder_args(choice, &params);
            a.extend(enc);
            a.extend(["-c:a".into(), settings.audio_encoder.clone(), "-b:a".into(), "160k".into()]);
            a.extend(["-movflags".into(), "+faststart+use_metadata_tags".into(), "-f".into(), "mp4".into()]);
            a.push(part.to_string_lossy().into_owned());
            match run(a) {
                Ok(()) => {
                    ok = true;
                    break;
                }
                Err(e) => {
                    log::warn!("trim re-encode with {k:?} (hw decode {hw_decode}) failed: {e}");
                    last_err = e;
                }
            }
        }
        if ok {
            Ok(())
        } else {
            Err(last_err)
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
