//! Plain recording: start, play for as long as you like, stop.
//!
//! There's no second capture. The replay buffer already writes the screen as
//! 2 s segments on the QPC clock, so a recording just *holds* them
//! (`Recorder::hold`) instead of letting them age out, and streams the audio
//! rings to PCM files on disk as it goes (the rings only hold clip length +
//! a few seconds). Stopping joins the held segments with a stream copy and
//! adds AAC audio, exactly like a clip save.
//!
//! Recordings that run past a minute are saved at 720p (`recordDownscale`):
//! from the one-minute mark a background job re-encodes finished segments to
//! 720p in batches, keeping their timestamps, and lets the full-size ones go.
//! Disk use stays modest during long recordings and stopping only has to
//! convert the last few seconds.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::audio::AudioEngine;
use crate::clip::Saver;
use crate::library::Library;
use crate::recorder::encoder::{self, EncoderChoice, EncoderKind, FramePath, VideoParams};
use crate::recorder::{Recorder, SavePart, SaveSource, Segment};
use crate::settings::{Settings, SettingsStore};
use crate::{toast, util};

/// Past this many seconds a recording is saved at 720p.
const DOWNSCALE_AFTER: f64 = 60.0;
const DOWNSCALE_HEIGHT: u32 = 720;
/// Audio is read this far behind "now", so every source has delivered it.
const AUDIO_LAG_100NS: i64 = 4_000_000;
/// Audio spilled from this long before the start (the first segment starts up
/// to 2 s before it).
const AUDIO_PREROLL_100NS: i64 = 30_000_000;

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatus {
    pub active: bool,
    /// Seconds since the start.
    pub elapsed: f64,
    /// It will be saved at 720p.
    pub downscaled: bool,
    /// Stopped and being written.
    pub finishing: bool,
}

struct Active {
    started: Instant,
    stop: Arc<AtomicBool>,
    stop_qpc: Arc<Mutex<Option<i64>>>,
    downscaled: Arc<AtomicBool>,
}

/// Managed state.
#[derive(Default)]
pub struct Recording {
    active: Mutex<Option<Active>>,
    finishing: AtomicBool,
}

impl Recording {
    pub fn status(&self) -> RecordingStatus {
        let a = self.active.lock();
        RecordingStatus {
            active: a.is_some(),
            elapsed: a.as_ref().map(|a| a.started.elapsed().as_secs_f64()).unwrap_or(0.0),
            downscaled: a.as_ref().map(|a| a.downscaled.load(Ordering::Relaxed)).unwrap_or(false),
            finishing: self.finishing.load(Ordering::Relaxed),
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.lock().is_some()
    }
}

fn emit(app: &AppHandle) {
    let st = app.state::<Recording>().status();
    let _ = app.emit("recording", &st);
    crate::tray::refresh(app);
}

/// Starts or stops a recording (hotkey, tray, UI). Never blocks.
pub fn toggle(app: &AppHandle) {
    if app.state::<Recording>().is_active() {
        stop(app);
    } else if let Err(e) = start(app) {
        toast::show_message(app, "Couldn't start recording", &e);
    }
}

pub fn start(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<Recording>();
    let rec = app.state::<Arc<Recorder>>();
    if rec.is_paused() {
        return Err("Resume recording first: Glint is paused.".into());
    }
    if state.finishing.load(Ordering::Relaxed) {
        return Err("The last recording is still being saved.".into());
    }
    let mut slot = state.active.lock();
    if slot.is_some() {
        return Ok(());
    }
    let t_start = util::qpc_now_100ns();
    rec.hold(Some(t_start));
    let stop = Arc::new(AtomicBool::new(false));
    let stop_qpc = Arc::new(Mutex::new(None));
    let downscaled = Arc::new(AtomicBool::new(false));
    let ctx = Ctx {
        app: app.clone(),
        t_start,
        when: chrono::Local::now(),
        game: crate::game::foreground(),
        stop: stop.clone(),
        stop_qpc: stop_qpc.clone(),
        downscaled: downscaled.clone(),
    };
    std::thread::Builder::new()
        .name("recording".into())
        .spawn(move || run(ctx))
        .map_err(|e| e.to_string())?;
    *slot = Some(Active { started: Instant::now(), stop, stop_qpc, downscaled });
    drop(slot);
    log::info!("recording started");
    toast::show_message(app, "Recording", "Press the record key again, or use the tray, to stop.");
    emit(app);
    Ok(())
}

pub fn stop(app: &AppHandle) {
    let state = app.state::<Recording>();
    let Some(a) = state.active.lock().take() else { return };
    *a.stop_qpc.lock() = Some(util::qpc_now_100ns());
    state.finishing.store(true, Ordering::Relaxed);
    a.stop.store(true, Ordering::Relaxed);
    emit(app);
}

struct Ctx {
    app: AppHandle,
    t_start: i64,
    when: chrono::DateTime<chrono::Local>,
    game: Option<String>,
    stop: Arc<AtomicBool>,
    stop_qpc: Arc<Mutex<Option<i64>>>,
    downscaled: Arc<AtomicBool>,
}

fn run(ctx: Ctx) {
    let app = ctx.app.clone();
    let result = record(&ctx);
    app.state::<Arc<Recorder>>().hold(None);
    app.state::<Recording>().finishing.store(false, Ordering::Relaxed);
    match result {
        Ok(clip) => {
            let secs = clip.duration.round() as u64;
            log::info!("recording saved: {} ({:.1}s, {:.1} MB)", clip.path, clip.duration, clip.size as f64 / 1e6);
            if app.state::<SettingsStore>().get().save_sound {
                crate::sound::play_save();
            }
            let _ = app.emit("clips-changed", ());
            toast::show_saved_as(&app, &clip, format!("Recording saved · {}:{:02}", secs / 60, secs % 60));
        }
        Err(e) => {
            log::warn!("recording failed: {e}");
            toast::show_message(&app, "Couldn't save the recording", &e);
        }
    }
    emit(&app);
}

/// Audio tracks written to disk while recording.
struct Spill {
    t0: i64,
    written: i64,
    desk: bool,
    mic: bool,
    /// (track name, file, path) in clip order: Mixed, Desktop, Microphone.
    files: Vec<(&'static str, BufWriter<File>, PathBuf)>,
}

impl Spill {
    fn new(dir: &Path, t0: i64, s: &Settings) -> Result<Self, String> {
        let (desk, mic) = (s.desktop_audio, s.mic_audio);
        let names: Vec<&'static str> = match (desk, mic) {
            (true, true) => vec!["Mixed", "Desktop", "Microphone"],
            (true, false) => vec!["Desktop"],
            (false, true) => vec!["Microphone"],
            (false, false) => vec![],
        };
        let mut files = Vec::new();
        for (i, n) in names.into_iter().enumerate() {
            let p = dir.join(format!("audio{i}.pcm"));
            let f = File::create(&p).map_err(|e| format!("Couldn't write temp audio: {e}"))?;
            files.push((n, BufWriter::with_capacity(256 * 1024, f), p));
        }
        Ok(Spill { t0, written: 0, desk, mic, files })
    }

    /// Appends audio up to QPC `upto`, sample-exact against `t0`.
    fn pump(&mut self, audio: &AudioEngine, s: &Settings, upto: i64) -> Result<(), String> {
        if self.files.is_empty() {
            return Ok(());
        }
        let n1 = ((upto - self.t0) as i128 * 48_000 / 10_000_000) as i64;
        let frames = n1 - self.written;
        if frames <= 0 {
            return Ok(());
        }
        let a = self.t0 + (self.written as i128 * 10_000_000 / 48_000) as i64;
        let b = self.t0 + (n1 as i128 * 10_000_000 / 48_000) as i64;
        let want = frames as usize * 2;
        let read = |src: &crate::audio::Source, on: bool, gain: f32| -> Vec<f32> {
            let mut v = if on && src.is_running() { src.slice(a, b, gain) } else { Vec::new() };
            v.resize(want, 0.0);
            v
        };
        let d = self.desk.then(|| read(&audio.desktop, s.desktop_audio, s.desktop_volume));
        let m = self.mic.then(|| read(&audio.mic, s.mic_audio, s.mic_volume));
        let tracks: Vec<Vec<f32>> = match (d, m) {
            (Some(d), Some(m)) => vec![crate::clip::mix(&d, &m), d, m],
            (Some(d), None) => vec![d],
            (None, Some(m)) => vec![m],
            (None, None) => vec![],
        };
        for ((_, f, _), t) in self.files.iter_mut().zip(tracks) {
            f.write_all(&crate::clip::to_s16(&t)).map_err(|e| format!("Couldn't write temp audio: {e}"))?;
        }
        self.written = n1;
        Ok(())
    }

    fn finish(&mut self) -> Result<(), String> {
        for (_, f, _) in &mut self.files {
            f.flush().map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// 720p copies of held segments, made from the one-minute mark on.
struct Converter {
    dir: PathBuf,
    /// Converted chunks, in order (same session/qpc fields as the originals).
    chunks: Vec<Segment>,
    /// QPC up to which footage has been converted.
    cursor: i64,
    seq: u32,
    kind: EncoderKind,
    params: VideoParams,
}

impl Converter {
    /// Converts `segs` (consecutive, one session per call) into one chunk.
    fn convert(&mut self, segs: &[Segment]) -> Result<(), String> {
        let Some(first) = segs.first() else { return Ok(()) };
        let last = segs.last().unwrap();
        let out = self.dir.join(format!("c{:05}.ts", self.seq));
        self.seq += 1;
        let concat = segs.iter().map(|s| s.path.to_string_lossy().into_owned()).collect::<Vec<_>>().join("|");
        let mut last_err = String::new();
        // Hardware decode + the encoder in use, then software decode, then x264.
        for (kind, hw) in [(self.kind, true), (self.kind, false), (EncoderKind::X264, false)] {
            let args = convert_args(&concat, &out, kind, hw, &self.params);
            match util::run_ffmpeg(&args, Duration::from_secs(120)) {
                Ok(o) if o.ok && out.exists() => {
                    self.chunks.push(Segment {
                        path: out,
                        session: first.session,
                        qpc0: first.qpc0,
                        qpc1: last.qpc1,
                        fmt: Arc::from("720"),
                    });
                    self.cursor = last.qpc1;
                    if kind != self.kind {
                        self.kind = kind; // keep what worked
                    }
                    return Ok(());
                }
                Ok(o) => last_err = util::last_lines(&o.stderr, 2),
                Err(e) => last_err = e.to_string(),
            }
            log::warn!("recording: 720p conversion with {kind:?} (hw decode {hw}) failed: {last_err}");
            let _ = std::fs::remove_file(&out);
        }
        Err(format!("Couldn't convert to 720p ({last_err})"))
    }

    /// Converts `segs`, one batch per capture session.
    fn convert_all(&mut self, segs: &[Segment]) -> Result<(), String> {
        let mut i = 0;
        while i < segs.len() {
            let mut j = i + 1;
            while j < segs.len() && segs[j].session == segs[i].session {
                j += 1;
            }
            self.convert(&segs[i..j])?;
            i = j;
        }
        Ok(())
    }
}

/// Re-encodes TS segments to 720p, keeping their timestamps (`-copyts`), so
/// the chunks of one session byte-concatenate into the same timeline.
fn convert_args(concat: &str, out: &Path, kind: EncoderKind, hw_decode: bool, p: &VideoParams) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].iter().map(|s| s.to_string()).collect();
    if hw_decode {
        a.extend(["-hwaccel".into(), "d3d11va".into()]);
    }
    a.extend(["-copyts".into(), "-i".into(), format!("concat:{concat}")]);
    a.extend(["-map".into(), "0:v:0".into(), "-an".into()]);
    a.extend(["-vf".into(), format!("scale={}:{}:flags=bicubic,format=nv12", p.width, p.height)]);
    let enc = encoder::encoder_args(EncoderChoice { kind, path: FramePath::Download }, p);
    // Same frames, same times: no frame-rate conversion (with -copyts it
    // would fill from zero).
    let mut skip = false;
    for x in enc {
        if skip {
            skip = false;
        } else if x == "-r" || x == "-fps_mode" {
            skip = true;
        } else {
            a.push(x);
        }
    }
    a.extend(["-fps_mode".into(), "passthrough".into()]);
    a.extend(["-muxdelay".into(), "0".into(), "-muxpreload".into(), "0".into()]);
    a.extend(["-f".into(), "mpegts".into(), out.to_string_lossy().into_owned()]);
    a
}

/// A save source covering `[start, end]` from `segs` (time order), joined per
/// session like `Recorder::snapshot`. Only the newest format is used.
fn source_from(segs: &[Segment], start: i64, end: i64) -> Result<SaveSource, String> {
    let newest = segs.last().ok_or("Nothing was recorded")?;
    let from = segs.iter().rposition(|s| s.fmt != newest.fmt).map(|i| i + 1).unwrap_or(0);
    let segs = &segs[from..];
    let seg0 = segs[0].qpc0;
    let start_eff = start.max(seg0);
    let duration = (end - start_eff) as f64 / 1e7;
    if duration < 0.5 {
        return Err("The recording is too short".into());
    }
    let mut parts: Vec<SavePart> = Vec::new();
    let mut heads: Vec<(u64, i64)> = Vec::new();
    for s in segs {
        if heads.last().map(|h| h.0 == s.session).unwrap_or(false) {
            parts.last_mut().unwrap().paths.push(s.path.clone());
        } else {
            parts.push(SavePart { paths: vec![s.path.clone()], duration: None });
            heads.push((s.session, s.qpc0));
        }
    }
    for i in 0..parts.len().saturating_sub(1) {
        parts[i].duration = Some((heads[i + 1].1 - heads[i].1) as f64 / 1e7);
    }
    Ok(SaveSource {
        joined: parts.len() > 1,
        parts,
        seg0_qpc: seg0,
        offset: (start_eff - seg0) as f64 / 1e7,
        duration,
    })
}

/// Converts finished segments to 720p in batches of ~10 s until `stop`, and
/// moves the hold forward so the full-size originals can age out.
fn convert_loop(
    app: &AppHandle,
    rec: &Arc<Recorder>,
    conv: &Mutex<Converter>,
    stop: &AtomicBool,
    failed: &AtomicBool,
    downscaled: &AtomicBool,
    t_start: i64,
) {
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(500));
        let mut c = conv.lock();
        let pending = rec.completed_between(c.cursor, util::qpc_now_100ns());
        let secs: f64 = pending.iter().map(|x| (x.qpc1 - x.qpc0) as f64 / 1e7).sum();
        if secs < 10.0 {
            continue;
        }
        let t = Instant::now();
        match c.convert_all(&pending) {
            Ok(()) => {
                log::debug!("recording: {secs:.0} s converted to 720p in {} ms", t.elapsed().as_millis());
                rec.hold(Some(c.cursor));
            }
            Err(e) => {
                // Keep full resolution instead: a bigger file beats none.
                log::warn!("recording: {e}; keeping full resolution");
                failed.store(true, Ordering::Relaxed);
                downscaled.store(false, Ordering::Relaxed);
                rec.hold(Some(t_start));
                emit(app);
                return;
            }
        }
    }
}

fn record(ctx: &Ctx) -> Result<crate::library::ClipInfo, String> {
    let app = &ctx.app;
    let rec = app.state::<Arc<Recorder>>();
    let audio = app.state::<Arc<AudioEngine>>();
    let settings = app.state::<SettingsStore>().get();
    let dir = util::tmp_dir().join(format!("rec{}", ctx.t_start));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create a temp folder: {e}"))?;
    let result = record_in(ctx, &dir, &rec, &audio, &settings);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn record_in(
    ctx: &Ctx,
    dir: &Path,
    rec: &Arc<Recorder>,
    audio: &Arc<AudioEngine>,
    start_settings: &Settings,
) -> Result<crate::library::ClipInfo, String> {
    let app = &ctx.app;
    let spill_t0 = ctx.t_start - AUDIO_PREROLL_100NS;
    let mut spill = Spill::new(dir, spill_t0, start_settings)?;
    // The 720p converter runs on its own thread: a slow conversion must never
    // hold up the audio spill (the rings only cover a few seconds).
    let mut conv: Option<(Arc<Mutex<Converter>>, Arc<AtomicBool>, std::thread::JoinHandle<()>)> = None;
    let conv_failed = Arc::new(AtomicBool::new(false));
    let mut last_emit = Instant::now();

    while !ctx.stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(250));
        let now = util::qpc_now_100ns();
        let s = app.state::<SettingsStore>().get();
        spill.pump(audio, &s, now - AUDIO_LAG_100NS)?;

        let elapsed = (now - ctx.t_start) as f64 / 1e7;
        let (w, h, fps) = rec.capture_size();
        if conv.is_none()
            && !conv_failed.load(Ordering::Relaxed)
            && s.record_downscale
            && elapsed >= DOWNSCALE_AFTER
            && h > DOWNSCALE_HEIGHT
        {
            let width = ((w as f64 * DOWNSCALE_HEIGHT as f64 / h.max(1) as f64 / 2.0).round() as u32 * 2).max(2);
            let cdir = dir.join("720");
            std::fs::create_dir_all(&cdir).map_err(|e| e.to_string())?;
            let c = Arc::new(Mutex::new(Converter {
                dir: cdir,
                chunks: Vec::new(),
                cursor: ctx.t_start,
                seq: 0,
                kind: rec.current_encoder().unwrap_or(EncoderKind::X264),
                params: VideoParams {
                    adapter_idx: 0,
                    output_idx: 0,
                    width,
                    height: DOWNSCALE_HEIGHT,
                    fps: fps.max(1),
                    quality: s.quality,
                },
            }));
            let cstop = Arc::new(AtomicBool::new(false));
            let handle = {
                let (c, cstop, failed) = (c.clone(), cstop.clone(), conv_failed.clone());
                let (rec, app, downscaled, t_start) = (rec.clone(), app.clone(), ctx.downscaled.clone(), ctx.t_start);
                std::thread::Builder::new()
                    .name("recording-720p".into())
                    .spawn(move || convert_loop(&app, &rec, &c, &cstop, &failed, &downscaled, t_start))
                    .map_err(|e| e.to_string())?
            };
            conv = Some((c, cstop, handle));
            ctx.downscaled.store(true, Ordering::Relaxed);
            log::info!("recording passed {DOWNSCALE_AFTER} s: saving at {width}x{DOWNSCALE_HEIGHT}");
            emit(app);
        }
        if last_emit.elapsed() >= Duration::from_secs(1) {
            last_emit = Instant::now();
            emit(app);
        }
    }

    // Stopped: let the capture pass the stop instant (and the encoder write
    // those frames), then finish the audio.
    let t_stop = ctx.stop_qpc.lock().unwrap_or_else(util::qpc_now_100ns);
    let deadline = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < deadline {
        let segs = rec.segments_between(t_stop - 1, t_stop + 1);
        if rec.is_paused() || segs.last().map(|s| s.qpc1 >= t_stop).unwrap_or(false) {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    if !rec.is_paused() {
        std::thread::sleep(Duration::from_millis(400));
    }
    audio.wait_covered(t_stop, Duration::from_millis(300));
    let s = app.state::<SettingsStore>().get();
    spill.pump(audio, &s, t_stop + 2_000_000)?;
    spill.finish()?;

    let conv = match conv {
        Some((c, cstop, handle)) => {
            cstop.store(true, Ordering::Relaxed);
            let _ = handle.join();
            (!conv_failed.load(Ordering::Relaxed)).then_some(c)
        }
        None => None,
    };
    let src = match conv {
        Some(c) => {
            let mut c = c.lock();
            let rest = rec.segments_between(c.cursor, t_stop);
            let t = Instant::now();
            c.convert_all(&rest)?;
            log::info!("recording: converted the last {} segments to 720p in {} ms", rest.len(), t.elapsed().as_millis());
            source_from(&c.chunks, ctx.t_start, t_stop)?
        }
        None => source_from(&rec.segments_between(ctx.t_start, t_stop), ctx.t_start, t_stop)?,
    };

    let list = if src.joined {
        let p = dir.join("list.ffconcat");
        std::fs::write(&p, crate::clip::ffconcat(&src)).map_err(|e| e.to_string())?;
        Some(p)
    } else {
        None
    };
    let skip = ((src.seg0_qpc - spill_t0) as f64 / 1e7).max(0.0);
    let tracks: Vec<(&str, Vec<f32>)> = spill.files.iter().map(|(n, _, _)| (*n, Vec::new())).collect();
    let raws: Vec<PathBuf> = spill.files.iter().map(|(_, _, p)| p.clone()).collect();
    let skips = vec![skip; raws.len()];

    let saver = app.state::<Saver>();
    let library = app.state::<Library>();
    let out_dir = s.output_dir();
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("Output folder unavailable: {e}"))?;
    let stem = s.clip_stem(ctx.when, ctx.game.as_deref());
    let final_path = saver.reserve(&out_dir, &stem);
    let part = out_dir.join(format!(".{}.part", final_path.file_name().unwrap().to_string_lossy()));
    let timeout = Duration::from_secs(120 + (src.duration / 4.0) as u64);
    let mut codec = s.audio_encoder.clone();
    let mut res: Result<(), String> = Err(String::new());
    for _ in 0..2 {
        let args =
            crate::clip::save_args(&src, list.as_deref(), &tracks, &raws, &skips, &codec, ctx.game.as_deref(), &part);
        match util::run_ffmpeg(&args, timeout) {
            Ok(o) if o.ok => {
                res = Ok(());
                break;
            }
            Ok(o) => res = Err(util::last_lines(&o.stderr, 1)),
            Err(e) => res = Err(e.to_string()),
        }
        let _ = std::fs::remove_file(&part);
        if codec == "aac" || raws.is_empty() {
            break;
        }
        codec = "aac".into();
    }
    if let Err(e) = res {
        saver.release(&final_path);
        return Err(format!("FFmpeg couldn't write the recording ({e})"));
    }
    let mut dest = final_path.clone();
    if dest.exists() {
        dest = saver.reserve(&out_dir, &stem);
    }
    let renamed = std::fs::rename(&part, &dest).map_err(|e| format!("Couldn't finish the file: {e}"));
    saver.release(&dest);
    saver.release(&final_path);
    renamed?;
    library.remember(&dest);
    library.info(&dest).ok_or_else(|| "Saved file is unreadable".into())
}
