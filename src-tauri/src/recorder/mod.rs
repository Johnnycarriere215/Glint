//! The replay buffer.
//!
//! FFmpeg captures the desktop with `ddagrab` and writes 2-second MPEG-TS
//! segments (IDR keyframe every 2 s) into `%LOCALAPPDATA%\Glint\buffer`.
//! The segment muxer prints each finished segment on stdout; we keep only the
//! ones needed for clip length + 4 s and delete the rest, so disk use is flat.
//!
//! A/V sync: every captured frame's timestamp (seconds since FFmpeg's first
//! frame) is printed to stderr. Taking the minimum of `(read time − T)` over a
//! sliding window recovers the QPC instant of video time 0 to well under a
//! millisecond, and WASAPI packets are stamped on the same QPC clock.
//!
//! Continuity: if capture is interrupted (UAC prompt, lock screen, a game
//! switching display mode), FFmpeg exits and a new session starts within a
//! fraction of a second. Segments from the old session are kept, each stamped
//! with its QPC start, so a clip can span the restart: the save joins them on
//! the QPC timeline and the last frame simply holds through the short gap.

pub mod encoder;
pub mod monitors;
pub mod webcam;

use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use encoder::{EncoderCache, EncoderChoice, EncoderKind, FramePath, VideoParams};
use monitors::MonitorInfo;

use crate::settings::{Settings, SettingsStore};
use crate::util;

const SEGMENT_SECONDS: f64 = 2.0;
const ANCHOR_WINDOW_100NS: i64 = 5 * 10_000_000;
const ANCHOR_WINDOWS: usize = 12;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RecState {
    Starting,
    Recording,
    Paused,
    Error,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RecStatus {
    pub state: RecState,
    pub encoder: Option<String>,
    pub encoder_label: Option<String>,
    pub zero_copy: bool,
    pub detecting: bool,
    pub error: Option<String>,
    pub monitor: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Seconds of footage currently available (capped at the clip length).
    pub buffered: f64,
    pub clip_length: u32,
    pub camera: webcam::CamStatus,
}

#[derive(Clone, Debug)]
pub struct Segment {
    pub path: PathBuf,
    pub session: u64,
    /// QPC (100 ns) of the segment's first frame and of its end.
    pub qpc0: i64,
    pub qpc1: i64,
    /// Resolution / fps / encoder: only identical formats can be joined losslessly.
    pub fmt: Arc<str>,
}

/// One capture session's run of segments in a save, and how long it lasts on
/// the output timeline (`None` for the last run, which `-t` cuts).
pub struct SavePart {
    pub paths: Vec<PathBuf>,
    pub duration: Option<f64>,
}

/// What a save needs from the buffer.
pub struct SaveSource {
    pub parts: Vec<SavePart>,
    /// True when the parts come from more than one FFmpeg session.
    pub joined: bool,
    /// QPC (100 ns) instant of the first segment's first frame = output time 0.
    pub seg0_qpc: i64,
    /// Seconds from the first segment's start to the clip start.
    pub offset: f64,
    /// Clip duration in seconds.
    pub duration: f64,
}

struct Buffer {
    session: u64,
    dir: PathBuf,
    completed: VecDeque<Segment>,
    current_path: Option<PathBuf>,
    current_start: f64,
    anchor: Option<i64>,
    windows: VecDeque<(i64, i64)>,
    /// Latest frame time seen in this session (s).
    last_frame: f64,
    frame_dur: f64,
    fmt: Arc<str>,
    retain_secs: f64,
    clip_length: u32,
    pending_delete: Vec<PathBuf>,
    /// While a recording runs: footage from this QPC instant on is kept
    /// whatever the clip length (see `record.rs`).
    hold_from: Option<i64>,
}

fn to_100ns(secs: f64) -> i64 {
    (secs * 1e7).round() as i64
}

impl Buffer {
    /// Starts a new session. With `keep`, footage of the previous session stays
    /// available to saves (an interruption, not a deliberate change); the segment
    /// it was writing when it stopped is salvaged up to its last frame.
    fn reset(&mut self, session: u64, fmt: Arc<str>, frame_dur: f64, keep: bool) {
        if keep || self.hold_from.is_some() {
            if let Some(p) = self.current_path.take() {
                let end = self.last_frame + self.frame_dur;
                match self.anchor {
                    Some(anchor) if end > self.current_start + 0.05 && p.exists() => {
                        self.completed.push_back(Segment {
                            path: p,
                            session: self.session,
                            qpc0: anchor + to_100ns(self.current_start),
                            qpc1: anchor + to_100ns(end),
                            fmt: self.fmt.clone(),
                        });
                    }
                    _ => self.pending_delete.push(p),
                }
            }
        } else {
            for s in self.completed.drain(..) {
                self.pending_delete.push(s.path);
            }
            if let Some(p) = self.current_path.take() {
                self.pending_delete.push(p);
            }
        }
        self.session = session;
        self.fmt = fmt;
        self.frame_dur = frame_dur;
        self.current_start = 0.0;
        self.last_frame = 0.0;
        self.current_path = (session != 0).then(|| self.dir.join(seg_name(session, 0)));
        self.anchor = None;
        self.windows.clear();
    }

    /// Records a finished segment reported by FFmpeg's segment list.
    fn complete(&mut self, path: PathBuf, start: f64, end: f64) {
        let Some(anchor) = self.anchor else {
            // No frame timestamps yet: can't place it on the QPC timeline.
            self.pending_delete.push(path);
            return;
        };
        self.completed.push_back(Segment {
            path,
            session: self.session,
            qpc0: anchor + to_100ns(start),
            qpc1: anchor + to_100ns(end),
            fmt: self.fmt.clone(),
        });
    }

    fn observe_frame(&mut self, read_qpc: i64, t: f64) -> bool {
        if t > self.last_frame {
            self.last_frame = t;
        }
        let cand = read_qpc - (t * 1e7).round() as i64;
        let w = read_qpc / ANCHOR_WINDOW_100NS;
        match self.windows.back_mut() {
            Some((wi, m)) if *wi == w => {
                if cand < *m {
                    *m = cand;
                }
            }
            _ => {
                self.windows.push_back((w, cand));
                while self.windows.len() > ANCHOR_WINDOWS {
                    self.windows.pop_front();
                }
            }
        }
        let first = self.anchor.is_none();
        self.anchor = self.windows.iter().map(|x| x.1).min();
        first
    }

    /// Drops segments no clip can need any more (older than clip length + 4 s).
    fn trim(&mut self, now_qpc: i64) {
        let mut keep_after = now_qpc - to_100ns(self.retain_secs);
        if let Some(h) = self.hold_from {
            keep_after = keep_after.min(h);
        }
        while let Some(front) = self.completed.front() {
            if front.qpc1 <= keep_after {
                let s = self.completed.pop_front().unwrap();
                self.pending_delete.push(s.path);
            } else {
                break;
            }
        }
    }

    fn flush_deletes(&mut self) {
        self.pending_delete.retain(|p| match std::fs::remove_file(p) {
            Ok(()) => false,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => true, // still open (e.g. FFmpeg just killed); retry later
        });
    }

    fn is_live(&self, p: &Path) -> bool {
        self.completed.iter().any(|s| util::same_path(&s.path, p))
            || self.current_path.as_deref().map(|c| util::same_path(c, p)).unwrap_or(false)
            || self.pending_delete.iter().any(|q| util::same_path(q, p))
    }
}

fn seg_name(session: u64, idx: u32) -> String {
    format!("s{session}_{idx:06}.ts")
}

fn next_seg_name(name: &str) -> Option<String> {
    let (prefix, rest) = name.rsplit_once('_')?;
    let idx: u32 = rest.trim_end_matches(".ts").parse().ok()?;
    Some(format!("{prefix}_{:06}.ts", idx + 1))
}

enum Cmd {
    Apply,
    SetPaused(bool),
    Redetect,
    Exited { session: u64, uptime: Duration, tail: String, capture_lost: bool },
    Shutdown(mpsc::Sender<()>),
}

pub struct Recorder {
    app: AppHandle,
    tx: Sender<Cmd>,
    buffer: Arc<Mutex<Buffer>>,
    status: Mutex<RecStatus>,
    saving: AtomicUsize,
    pub webcam: Arc<webcam::Webcam>,
}

pub struct SaveGuard<'a>(&'a Recorder);
impl Drop for SaveGuard<'_> {
    fn drop(&mut self) {
        self.0.saving.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Recorder {
    pub fn new(app: AppHandle) -> Arc<Self> {
        let dir = util::buffer_dir();
        let _ = std::fs::create_dir_all(&dir);
        // Anything left from a previous run (crash, power loss) is stale.
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let _ = std::fs::remove_file(e.path());
            }
        }
        let (tx, rx) = mpsc::channel();
        let rec = Arc::new(Recorder {
            webcam: webcam::Webcam::new(app.clone()),
            app,
            tx,
            buffer: Arc::new(Mutex::new(Buffer {
                session: 0,
                dir,
                completed: VecDeque::new(),
                current_path: None,
                current_start: 0.0,
                anchor: None,
                windows: VecDeque::new(),
                last_frame: 0.0,
                frame_dur: 1.0 / 60.0,
                fmt: Arc::from(""),
                retain_secs: 64.0,
                clip_length: 30,
                pending_delete: Vec::new(),
                hold_from: None,
            })),
            status: Mutex::new(RecStatus {
                state: RecState::Starting,
                encoder: None,
                encoder_label: None,
                zero_copy: false,
                detecting: false,
                error: None,
                monitor: None,
                width: 0,
                height: 0,
                fps: 60,
                buffered: 0.0,
                clip_length: 30,
                camera: Default::default(),
            }),
            saving: AtomicUsize::new(0),
        });
        let r2 = rec.clone();
        std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || control_loop(r2, rx))
            .expect("spawn recorder thread");
        rec
    }

    /// Re-reads settings; restarts FFmpeg only if capture parameters changed.
    pub fn apply(&self) {
        let _ = self.tx.send(Cmd::Apply);
    }
    pub fn set_paused(&self, paused: bool) {
        let _ = self.tx.send(Cmd::SetPaused(paused));
    }
    pub fn redetect(&self) {
        let _ = self.tx.send(Cmd::Redetect);
    }
    /// Stops FFmpeg and deletes the buffer. Blocks up to ~3 s.
    pub fn shutdown(&self) {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(Cmd::Shutdown(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(4));
        }
    }

    pub fn status(&self) -> RecStatus {
        let mut s = self.status.lock().clone();
        let b = self.buffer.lock();
        s.buffered = 0.0;
        if let (Some(anchor), RecState::Recording) = (b.anchor, s.state) {
            let first = b
                .completed
                .iter()
                .find(|x| x.fmt == b.fmt)
                .map(|x| x.qpc0)
                .unwrap_or(anchor + to_100ns(b.current_start));
            s.buffered = ((util::qpc_now_100ns() - first) as f64 / 1e7).clamp(0.0, b.clip_length as f64);
        }
        s.clip_length = b.clip_length;
        drop(b);
        s.camera = self.webcam.status();
        s
    }

    pub fn is_paused(&self) -> bool {
        self.status.lock().state == RecState::Paused
    }

    fn set_status(&self, f: impl FnOnce(&mut RecStatus)) {
        let changed = {
            let mut s = self.status.lock();
            let before = (s.state, s.encoder.clone(), s.error.clone(), s.detecting);
            f(&mut s);
            before != (s.state, s.encoder.clone(), s.error.clone(), s.detecting)
        };
        let st = self.status();
        let _ = self.app.emit("status", &st);
        if changed {
            crate::tray::refresh(&self.app);
        }
    }

    /// Holds off segment deletion while a save reads the buffer.
    pub fn begin_save(&self) -> SaveGuard<'_> {
        self.saving.fetch_add(1, Ordering::SeqCst);
        SaveGuard(self)
    }

    /// Picks the segments covering `[start, end]` (QPC, 100 ns), across
    /// capture restarts when the format allows joining them losslessly.
    pub fn snapshot(&self, start_qpc: i64, end_qpc: i64) -> Result<SaveSource, String> {
        if self.is_paused() {
            return Err("Recording is paused".into());
        }
        let b = self.buffer.lock();
        struct Cand {
            path: PathBuf,
            session: u64,
            qpc0: i64,
            fmt: Arc<str>,
        }
        let mut segs: Vec<Cand> = b
            .completed
            .iter()
            .filter(|s| s.qpc1 > start_qpc && s.qpc0 < end_qpc)
            .map(|s| Cand { path: s.path.clone(), session: s.session, qpc0: s.qpc0, fmt: s.fmt.clone() })
            .collect();
        if let (Some(cp), Some(anchor)) = (&b.current_path, b.anchor) {
            let qpc0 = anchor + to_100ns(b.current_start);
            if qpc0 < end_qpc && cp.exists() {
                segs.push(Cand { path: cp.clone(), session: b.session, qpc0, fmt: b.fmt.clone() });
            }
        }
        let Some(newest) = segs.last() else {
            return Err(if b.anchor.is_none() { "Recording is still starting" } else { "Nothing recorded yet" }.into());
        };
        // Only footage in the newest format can be joined without re-encoding.
        let fmt = newest.fmt.clone();
        let from = segs.iter().rposition(|s| s.fmt != fmt).map(|i| i + 1).unwrap_or(0);
        let segs = &segs[from..];
        let seg0_qpc = segs[0].qpc0;
        let start_eff = start_qpc.max(seg0_qpc);
        let duration = (end_qpc - start_eff) as f64 / 1e7;
        if duration < 0.5 {
            return Err("Not enough footage recorded yet".into());
        }
        // One part per session (its segments share one continuous timeline);
        // each lasts until the next session's first frame, by the QPC clock,
        // so every session lands exactly where it happened.
        let mut parts: Vec<SavePart> = Vec::new();
        let mut run_qpc0 = Vec::new();
        for s in segs {
            match parts.last_mut() {
                Some(p) if run_qpc0.last().map(|(sess, _)| *sess == s.session).unwrap_or(false) => {
                    p.paths.push(s.path.clone())
                }
                _ => {
                    parts.push(SavePart { paths: vec![s.path.clone()], duration: None });
                    run_qpc0.push((s.session, s.qpc0));
                }
            }
        }
        for i in 0..parts.len().saturating_sub(1) {
            parts[i].duration = Some((run_qpc0[i + 1].1 - run_qpc0[i].1) as f64 / 1e7);
        }
        let sessions: HashSet<u64> = segs.iter().map(|s| s.session).collect();
        Ok(SaveSource {
            parts,
            joined: sessions.len() > 1,
            seg0_qpc,
            offset: (start_eff - seg0_qpc) as f64 / 1e7,
            duration,
        })
    }

    /// Keeps footage from `from` (QPC) on, or releases it (`None`).
    pub fn hold(&self, from: Option<i64>) {
        self.buffer.lock().hold_from = from;
    }

    /// Segments overlapping `[from, to]` (QPC) in time order, including the one
    /// being written (its `qpc1` is the latest frame so far).
    pub fn segments_between(&self, from: i64, to: i64) -> Vec<Segment> {
        let b = self.buffer.lock();
        let mut out: Vec<Segment> =
            b.completed.iter().filter(|s| s.qpc1 > from && s.qpc0 < to).cloned().collect();
        if let (Some(cp), Some(anchor)) = (&b.current_path, b.anchor) {
            let qpc0 = anchor + to_100ns(b.current_start);
            let qpc1 = anchor + to_100ns(b.last_frame + b.frame_dur);
            if qpc0 < to && qpc1 > from && cp.exists() {
                out.push(Segment { path: cp.clone(), session: b.session, qpc0, qpc1, fmt: b.fmt.clone() });
            }
        }
        out
    }

    /// Finished segments only (safe to read whole), overlapping `[from, to]`.
    pub fn completed_between(&self, from: i64, to: i64) -> Vec<Segment> {
        self.buffer.lock().completed.iter().filter(|s| s.qpc1 > from && s.qpc0 < to).cloned().collect()
    }

    /// The capture size and fps of the running session.
    pub fn capture_size(&self) -> (u32, u32, u32) {
        let s = self.status.lock();
        (s.width, s.height, s.fps)
    }

    pub fn current_encoder(&self) -> Option<EncoderKind> {
        self.status.lock().encoder.as_deref().and_then(EncoderKind::from_id)
    }
}

// ------------------------------------------------------------------ control

struct Running {
    session: u64,
    pid: u32,
    key: String,
}

struct Ctl {
    running: Option<Running>,
    paused: bool,
    next_session: u64,
    failures: u32,
    /// Consecutive capture interruptions (display lost), retried quickly.
    capture_retries: u32,
    restart_at: Option<Instant>,
    force_detect: bool,
    /// Encoders that failed at runtime this launch (skipped until re-detect).
    blacklist: Vec<EncoderChoice>,
    /// The webcam overlay made FFmpeg fail: record without it until the
    /// recording settings change.
    cam_broken: bool,
    last_sweep: Instant,
}

fn control_loop(rec: Arc<Recorder>, rx: mpsc::Receiver<Cmd>) {
    let mut ctl = Ctl {
        running: None,
        paused: false,
        next_session: 1,
        failures: 0,
        capture_retries: 0,
        restart_at: None,
        force_detect: false,
        blacklist: Vec::new(),
        cam_broken: false,
        last_sweep: Instant::now(),
    };
    loop {
        let wait = ctl
            .restart_at
            .map(|t| t.saturating_duration_since(Instant::now()))
            .unwrap_or(Duration::from_secs(1))
            .min(Duration::from_secs(1));
        match rx.recv_timeout(wait) {
            Ok(Cmd::Apply) => {
                let settings = rec.app.state::<SettingsStore>().get();
                {
                    let mut b = rec.buffer.lock();
                    b.retain_secs = settings.clip_length as f64 + 4.0;
                    b.clip_length = settings.clip_length;
                }
                if !ctl.paused {
                    let key = run_key(&settings);
                    let same = ctl.running.as_ref().map(|r| r.key == key).unwrap_or(false);
                    if !same {
                        ctl.cam_broken = false;
                        stop(&rec, &mut ctl);
                        start(&rec, &mut ctl, &settings);
                    }
                }
                let _ = rec.app.emit("status", rec.status());
            }
            Ok(Cmd::SetPaused(p)) => {
                if p == ctl.paused {
                    continue;
                }
                ctl.paused = p;
                if p {
                    stop(&rec, &mut ctl);
                    rec.webcam.ensure(None); // the camera light goes off while paused
                    ctl.restart_at = None;
                    rec.set_status(|s| {
                        s.state = RecState::Paused;
                        s.error = None;
                    });
                } else {
                    ctl.failures = 0;
                    let settings = rec.app.state::<SettingsStore>().get();
                    start(&rec, &mut ctl, &settings);
                }
            }
            Ok(Cmd::Redetect) => {
                ctl.force_detect = true;
                ctl.blacklist.clear();
                ctl.cam_broken = false;
                if !ctl.paused {
                    stop(&rec, &mut ctl);
                    let settings = rec.app.state::<SettingsStore>().get();
                    start(&rec, &mut ctl, &settings);
                }
            }
            Ok(Cmd::Exited { session, uptime, tail, capture_lost }) => {
                let ours = ctl.running.as_ref().map(|r| r.session == session).unwrap_or(false);
                if !ours {
                    continue; // we stopped it on purpose
                }
                let running = ctl.running.take().unwrap();
                // While the display stays unavailable (asleep, secure desktop) the
                // same failure repeats every 2 s: report it once, then quietly.
                let repeat = capture_lost && ctl.capture_retries >= 3 && uptime < Duration::from_secs(10);
                if !repeat {
                    log::warn!(
                        "FFmpeg (session {session}) exited after {:.1}s{}: {}",
                        uptime.as_secs_f64(),
                        if capture_lost { " (capture interrupted)" } else { "" },
                        tail.replace('\n', " | ")
                    );
                } else if ctl.capture_retries == 3 {
                    log::info!("the display is unavailable (asleep, locked or a secure prompt); retrying every 2 s until it's back");
                } else {
                    log::debug!("FFmpeg (session {session}) exited after {:.1}s (display still unavailable)", uptime.as_secs_f64());
                }
                // The buffer keeps this session's footage; the next session joins it.
                if capture_lost {
                    // Display mode change, UAC, lock screen: not the encoder's fault.
                    // Retry fast; back off only while the desktop stays unavailable.
                    ctl.capture_retries = if uptime < Duration::from_secs(10) { ctl.capture_retries + 1 } else { 1 };
                    let backoff = Duration::from_millis((125u64 << ctl.capture_retries.min(4)).min(2_000));
                    ctl.restart_at = Some(Instant::now() + backoff);
                    rec.set_status(|s| {
                        s.state = RecState::Starting;
                        s.error = Some("Reconnecting to the display…".into());
                    });
                    continue;
                }
                ctl.failures = if uptime < Duration::from_secs(10) { ctl.failures + 1 } else { 1 };
                // A choice that dies right away twice is treated as broken (driver
                // update, GPU switched…) and the next start falls back.
                if ctl.failures >= 2 && running.key.contains("|cam:") && !ctl.cam_broken {
                    log::warn!("recording with the webcam overlay keeps failing; recording without it");
                    ctl.cam_broken = true;
                    ctl.failures = 0;
                } else if ctl.failures >= 2 {
                    if let Some(choice) = choice_from_key(&running.key) {
                        if !ctl.blacklist.contains(&choice) {
                            log::warn!("blacklisting encoder {:?}/{:?} for this run", choice.kind, choice.path);
                            ctl.blacklist.push(choice);
                        }
                    }
                }
                let backoff = Duration::from_millis((500u64 << ctl.failures.min(4)).min(8_000));
                ctl.restart_at = Some(Instant::now() + backoff);
                let msg = friendly_ffmpeg_error(&tail);
                rec.set_status(|s| {
                    s.state = RecState::Error;
                    s.error = Some(msg);
                });
            }
            Ok(Cmd::Shutdown(done)) => {
                stop(&rec, &mut ctl);
                rec.webcam.ensure(None);
                let dir = util::buffer_dir();
                for _ in 0..20 {
                    let mut b = rec.buffer.lock();
                    b.reset(0, Arc::from(""), 1.0 / 60.0, false);
                    b.flush_deletes();
                    let left = std::fs::read_dir(&dir).map(|r| r.count()).unwrap_or(0);
                    drop(b);
                    if left == 0 {
                        break;
                    }
                    if let Ok(rd) = std::fs::read_dir(&dir) {
                        for e in rd.flatten() {
                            let _ = std::fs::remove_file(e.path());
                        }
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                let _ = std::fs::remove_dir(&dir);
                let _ = done.send(());
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }

        if let Some(t) = ctl.restart_at {
            if Instant::now() >= t && !ctl.paused && ctl.running.is_none() {
                ctl.restart_at = None;
                let settings = rec.app.state::<SettingsStore>().get();
                start(&rec, &mut ctl, &settings);
            }
        }

        // Housekeeping: delete expired segments when no save is reading them,
        // and sweep files nothing refers to (killed sessions, previous runs).
        if rec.saving.load(Ordering::SeqCst) == 0 {
            let mut b = rec.buffer.lock();
            b.trim(util::qpc_now_100ns());
            b.flush_deletes();
            if ctl.last_sweep.elapsed() > Duration::from_secs(10) {
                ctl.last_sweep = Instant::now();
                if let Ok(rd) = std::fs::read_dir(&b.dir) {
                    // FFmpeg may already be writing a segment we haven't heard
                    // about yet: never touch the current session's newer files.
                    let prefix = format!("s{}_", b.session);
                    let current_idx = b
                        .current_path
                        .as_deref()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .and_then(seg_index)
                        .unwrap_or(0);
                    for e in rd.flatten() {
                        let p = e.path();
                        let name = e.file_name().to_string_lossy().to_string();
                        let newer_live = name.starts_with(&prefix)
                            && seg_index(&name).map(|i| i >= current_idx).unwrap_or(false);
                        if !newer_live && !b.is_live(&p) {
                            let _ = std::fs::remove_file(&p);
                        }
                    }
                }
            }
        }
    }
}

fn seg_index(name: &str) -> Option<u32> {
    name.rsplit_once('_')?.1.trim_end_matches(".ts").parse().ok()
}

fn run_key(s: &Settings) -> String {
    let cam = if s.webcam {
        // Shape is left out: it changes without a restart (Webcam::set_shape).
        format!(
            "cam:{}:{:.4}:{:.4}:{:.4}:{:.4}:{}",
            s.webcam_device, s.webcam_x, s.webcam_y, s.webcam_w, s.webcam_aspect, s.webcam_mirror
        )
    } else {
        "nocam".into()
    };
    format!("{}|{}|{:?}|{}|{cam}", s.monitor, s.fps, s.quality, s.encoder)
}

fn choice_from_key(key: &str) -> Option<EncoderChoice> {
    // The running key gets "#kind/path" appended once the encoder is resolved.
    let (_, tail) = key.rsplit_once('#')?;
    let (k, p) = tail.split_once('/')?;
    Some(EncoderChoice {
        kind: EncoderKind::from_id(k)?,
        path: if p == "zerocopy" { FramePath::Zerocopy } else { FramePath::Download },
    })
}

fn stop(rec: &Recorder, ctl: &mut Ctl) {
    if let Some(r) = ctl.running.take() {
        log::info!("stopping FFmpeg session {}", r.session);
        util::kill_pid(r.pid);
    }
    // A deliberate stop (pause, settings change): old footage is not joined.
    rec.buffer.lock().reset(0, Arc::from(""), 1.0 / 60.0, false);
}

fn friendly_ffmpeg_error(tail: &str) -> String {
    let t = tail.to_lowercase();
    if t.contains("ddagrab") || t.contains("dxgi") || t.contains("duplicat") {
        "Screen capture was interrupted (display change, lock screen or UAC prompt). Retrying…".into()
    } else if t.contains("nvenc") || t.contains("amf") || t.contains("qsv") || t.contains("encoder") {
        "The video encoder stopped. Retrying…".into()
    } else {
        "Recording stopped unexpectedly. Retrying…".into()
    }
}

/// Resolves the encoder to use, running detection if the cache is stale.
fn resolve_encoder(
    rec: &Recorder,
    ctl: &mut Ctl,
    settings: &Settings,
    adapters: &[monitors::AdapterInfo],
    params: &VideoParams,
) -> Option<EncoderChoice> {
    let fp = encoder::fingerprint(adapters, params.adapter_idx);
    let mut cache: Option<EncoderCache> =
        settings.encoder_cache.clone().filter(|c| c.fingerprint == fp && !ctl.force_detect);
    if cache.is_none() {
        rec.set_status(|s| s.detecting = true);
        let c = encoder::detect(adapters, params);
        rec.app.state::<SettingsStore>().update(|s| s.encoder_cache = Some(c.clone()));
        ctl.force_detect = false;
        rec.set_status(|s| s.detecting = false);
        let _ = rec.app.emit("encoders-changed", ());
        cache = Some(c);
    }
    let cache = cache.unwrap();
    let usable = |c: &&EncoderChoice| !ctl.blacklist.contains(c);
    if let Some(kind) = EncoderKind::from_id(&settings.encoder) {
        if let Some(c) = cache.working.iter().filter(usable).find(|c| c.kind == kind) {
            return Some(*c);
        }
        log::warn!("encoder override {kind:?} is not available; using automatic choice");
    }
    cache.working.iter().find(usable).copied()
}

fn start(rec: &Arc<Recorder>, ctl: &mut Ctl, settings: &Settings) {
    let (adapters, monitors) = monitors::enumerate();
    let Some(mon): Option<MonitorInfo> = monitors::resolve(&monitors, &settings.monitor).cloned() else {
        rec.set_status(|s| {
            s.state = RecState::Error;
            s.error = Some("No display found to capture".into());
        });
        ctl.restart_at = Some(Instant::now() + Duration::from_secs(3));
        return;
    };
    let params = VideoParams::from(&mon, settings.fps, settings.quality);
    rec.set_status(|s| {
        s.state = RecState::Starting;
        s.error = None;
        s.monitor = Some(mon.name.clone());
        s.width = mon.width;
        s.height = mon.height;
        s.fps = settings.fps;
    });

    let Some(choice) = resolve_encoder(rec, ctl, settings, &adapters, &params) else {
        rec.set_status(|s| {
            s.state = RecState::Error;
            s.error = Some("No working video encoder was found".into());
            s.encoder = None;
            s.encoder_label = None;
        });
        // Retry later; detection runs again in case the issue was transient.
        ctl.force_detect = true;
        ctl.restart_at = Some(Instant::now() + Duration::from_secs(10));
        return;
    };

    let session = ctl.next_session;
    ctl.next_session += 1;
    let dir = util::buffer_dir();
    let _ = std::fs::create_dir_all(&dir);

    // Webcam overlay: the camera runs on its own and its frames come in on stdin.
    let cam_geom = (settings.webcam && !ctl.cam_broken).then(|| webcam::geometry(mon.width, mon.height, settings));
    rec.webcam.set_shape(webcam::Shape::parse(&settings.webcam_shape));
    rec.webcam.ensure(cam_geom.map(|g| webcam::CamConfig::from_settings(settings, g)));
    if settings.webcam && ctl.cam_broken {
        rec.webcam.report_unusable("Glint couldn't add the camera to the recording, so it's recording the screen without it.");
    }

    let mut args: Vec<String> =
        ["-hide_banner", "-nostats", "-loglevel", "info"].iter().map(|s| s.to_string()).collect();
    args.extend(encoder::device_args(&params));
    if let Some(g) = &cam_geom {
        for a in [
            "-f", "rawvideo",
            "-pixel_format", "bgra",
            "-video_size", &format!("{}x{}", g.w, g.h),
            "-framerate", &webcam::FEED_FPS.to_string(),
            "-thread_queue_size", "8",
            "-probesize", "32",
            "-analyzeduration", "0",
            "-i", "pipe:0",
        ] {
            args.push(a.to_string());
        }
    }
    args.push("-filter_complex".into());
    args.push(match &cam_geom {
        Some(g) => encoder::filter_graph_cam(choice, &params, 0, g),
        None => encoder::filter_graph(choice, &params, true),
    });
    args.extend(["-map".into(), "[v]".into()]);
    args.extend(encoder::encoder_args(choice, &params));
    for s in [
        "-f", "segment",
        "-segment_time", "2",
        "-segment_format", "mpegts",
        // flush_packets on the inner MPEG-TS writer: every frame reaches the
        // segment file as it's encoded. Otherwise the segment being written
        // stays in a 32 KB buffer, and on a quiet (low-bitrate) screen a save
        // came out ~0.2–1.2 s short of the requested length.
        "-segment_format_options", "mpegts_flags=+initial_discontinuity:flush_packets=1",
        "-reset_timestamps", "0",
        "-segment_list", "pipe:1",
        "-segment_list_type", "csv",
    ] {
        args.push(s.to_string());
    }
    args.push(dir.join(format!("s{session}_%06d.ts")).to_string_lossy().into_owned());

    let mut cmd = util::ffmpeg_command();
    cmd.args(&args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if cam_geom.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = match util::spawn_in_job(&mut cmd) {
        Ok(c) => c,
        Err(e) => {
            log::error!("failed to start FFmpeg ({}): {e}", util::ffmpeg_path().display());
            rec.set_status(|s| {
                s.state = RecState::Error;
                s.error = Some("FFmpeg is missing or could not start. Reinstall Glint.".into());
            });
            ctl.restart_at = Some(Instant::now() + Duration::from_secs(10));
            return;
        }
    };
    let pid = child.id();
    if let (Some(g), Some(stdin)) = (&cam_geom, child.stdin.take()) {
        rec.webcam.feed(stdin, g.w, g.h);
    }
    log::info!(
        "FFmpeg session {session} started: {} {}x{}@{} via {:?}/{:?} (pid {pid})",
        mon.name, mon.width, mon.height, settings.fps, choice.kind, choice.path
    );
    log::debug!("ffmpeg args: {}", args.join(" "));

    let path_s = match (&cam_geom, choice.path) {
        (Some(g), _) => format!("cam{}x{}+{}+{}", g.w, g.h, g.x, g.y),
        (None, FramePath::Zerocopy) => "zerocopy".into(),
        (None, FramePath::Download) => "download".into(),
    };
    {
        let fmt: Arc<str> =
            Arc::from(format!("{}x{}@{}/{}/{}", mon.width, mon.height, settings.fps, choice.kind.id(), path_s));
        let mut b = rec.buffer.lock();
        b.reset(session, fmt, 1.0 / settings.fps.max(1) as f64, true);
        b.retain_secs = settings.clip_length as f64 + 4.0;
        b.clip_length = settings.clip_length;
    }
    rec.set_status(|s| {
        s.encoder = Some(choice.kind.id().to_string());
        s.encoder_label = Some(choice.kind.label().to_string());
        s.zero_copy = choice.path == FramePath::Zerocopy && cam_geom.is_none();
    });

    ctl.running = Some(Running {
        session,
        pid,
        key: format!(
            "{}#{}/{}",
            run_key(settings),
            choice.kind.id(),
            if choice.path == FramePath::Zerocopy { "zerocopy" } else { "download" }
        ),
    });

    // stdout: one CSV line per finished segment
    let stdout = child.stdout.take().unwrap();
    let buf = rec.buffer.clone();
    std::thread::spawn(move || {
        let mut r = BufReader::new(stdout);
        let mut line = Vec::new();
        loop {
            line.clear();
            match r.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let l = String::from_utf8_lossy(&line);
            let parts: Vec<&str> = l.trim().split(',').collect();
            if parts.len() < 3 {
                continue;
            }
            let (Ok(start), Ok(end)) = (parts[1].parse::<f64>(), parts[2].parse::<f64>()) else {
                continue;
            };
            let mut b = buf.lock();
            if b.session != session {
                break;
            }
            let name = parts[0].rsplit(['\\', '/']).next().unwrap_or(parts[0]).to_string();
            let path = b.dir.join(&name);
            b.complete(path, start, end);
            b.current_start = end;
            b.current_path = next_seg_name(&name).map(|n| b.dir.join(n));
            if end - start > SEGMENT_SECONDS * 1.6 {
                log::debug!("long segment {name}: {start:.3}–{end:.3}");
            }
        }
    });

    // stderr: per-frame timestamps + diagnostics
    let stderr = child.stderr.take().unwrap();
    let rec2 = rec.clone();
    let (tail_tx, tail_rx) = mpsc::channel::<(String, bool)>();
    std::thread::spawn(move || {
        let mut r = BufReader::new(stderr);
        let mut line = Vec::new();
        let mut tail: VecDeque<String> = VecDeque::new();
        let mut frames: u64 = 0;
        let mut capture_lost = false;
        let reader_started = Instant::now();
        let mut last_report = Instant::now();
        loop {
            line.clear();
            match r.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let now = util::qpc_now_100ns();
            let l = String::from_utf8_lossy(&line);
            let l = l.trim_end();
            if let Some(rest) = l.strip_prefix("[Eval @") {
                if let Some(v) = rest.rsplit(' ').next().and_then(|x| x.parse::<f64>().ok()) {
                    frames += 1;
                    let first = {
                        let mut b = rec2.buffer.lock();
                        if b.session != session {
                            continue;
                        }
                        b.observe_frame(now, v)
                    };
                    if first {
                        rec2.set_status(|s| {
                            s.state = RecState::Recording;
                            s.error = None;
                        });
                    }
                    if last_report.elapsed() > Duration::from_secs(60) {
                        last_report = Instant::now();
                        let b = rec2.buffer.lock();
                        let (lo, hi) = b.windows.iter().fold((i64::MAX, i64::MIN), |(lo, hi), w| (lo.min(w.1), hi.max(w.1)));
                        log::info!(
                            "capture: {frames} frames, {} segments buffered, anchor spread {:.3} ms",
                            b.completed.len(),
                            (hi - lo) as f64 / 1e4
                        );
                    }
                    continue;
                }
            }
            if l.is_empty() {
                continue;
            }
            let lower = l.to_lowercase();
            if lower.contains("error") || lower.contains("failed") || lower.contains("invalid") {
                // Startup failures are reported (with this tail) when FFmpeg exits;
                // only errors during a healthy run are worth a warning of their own.
                if reader_started.elapsed() > Duration::from_secs(3) {
                    log::warn!("ffmpeg[{session}]: {l}");
                } else {
                    log::debug!("ffmpeg[{session}]: {l}");
                }
                // DXGI_ERROR_ACCESS_LOST and friends: the desktop went away.
                if lower.contains("ddagrab") || lower.contains("887a00") || lower.contains("duplicat") {
                    capture_lost = true;
                }
            }
            tail.push_back(l.to_string());
            if tail.len() > 12 {
                tail.pop_front();
            }
        }
        let _ = tail_tx.send((tail.into_iter().collect::<Vec<_>>().join("\n"), capture_lost));
    });

    // waiter
    let tx = rec.tx.clone();
    let started = Instant::now();
    std::thread::spawn(move || {
        let _ = child.wait();
        let (tail, capture_lost) = tail_rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
        let _ = tx.send(Cmd::Exited { session, uptime: started.elapsed(), tail, capture_lost });
    });
    ctl.restart_at = None;
}
