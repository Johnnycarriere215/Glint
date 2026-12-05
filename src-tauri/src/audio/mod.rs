//! WASAPI capture: system loopback (desktop) and microphone, each on its own
//! thread, each into its own timestamped ring buffer.

mod calibrate;
pub mod ring;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

use crate::settings::{Settings, SettingsStore};
use ring::{AudioRing, CH, RATE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Desktop,
    Mic,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

struct Worker {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<()>,
    device_pref: String,
}

pub struct Source {
    kind: SourceKind,
    ring: Mutex<AudioRing>,
    level: AtomicU32,
    worker: Mutex<Option<Worker>>,
    device_name: Mutex<Option<String>>,
    /// Endpoint id currently being captured.
    current_device: Mutex<Option<String>>,
    /// Loopback latency (100 ns) subtracted from packet stamps (desktop only).
    latency: AtomicI64,
    /// Measured latencies per device (from settings and this run's calibrations).
    known: Mutex<HashMap<String, i64>>,
    calibrated: Mutex<HashSet<String>>,
    /// While calibrating: full-precision copies of incoming packets (stamp, stereo frames).
    tap: Mutex<Option<Vec<(Option<i64>, Vec<f32>)>>>,
    app: Option<AppHandle>,
}

impl Source {
    fn new(kind: SourceKind, app: Option<AppHandle>, known: HashMap<String, i64>) -> Arc<Self> {
        Arc::new(Source {
            kind,
            ring: Mutex::new(AudioRing::new(70.0)),
            level: AtomicU32::new(0f32.to_bits()),
            worker: Mutex::new(None),
            device_name: Mutex::new(None),
            current_device: Mutex::new(None),
            latency: AtomicI64::new(0),
            known: Mutex::new(known),
            calibrated: Mutex::new(HashSet::new()),
            tap: Mutex::new(None),
            app,
        })
    }

    /// Applies the known loopback latency for `dev_id` and, once per run and
    /// device, measures it again in the background.
    fn begin_device(self: &Arc<Self>, dev_id: &str) {
        *self.current_device.lock() = Some(dev_id.to_string());
        if self.kind != SourceKind::Desktop {
            return;
        }
        let known = self.known.lock().get(dev_id).copied().unwrap_or(0);
        self.latency.store(known, Ordering::Relaxed);
        if !self.calibrated.lock().insert(dev_id.to_string()) {
            return;
        }
        let me = self.clone();
        let id = dev_id.to_string();
        let _ = std::thread::Builder::new().name("audio-calibrate".into()).spawn(move || {
            let Some(l) = calibrate::run(me.clone(), id.clone()) else { return };
            if me.current_device.lock().as_deref() == Some(id.as_str()) {
                me.latency.store(l, Ordering::Relaxed);
            }
            me.known.lock().insert(id.clone(), l);
            if let Some(app) = &me.app {
                app.state::<SettingsStore>().update(|s| {
                    s.loopback_latency.insert(id.clone(), l);
                });
            }
            log::info!("desktop audio: compensating {:.1} ms of loopback latency", l as f64 / 1e4);
        });
    }

    /// The loopback latency currently applied, in milliseconds.
    pub fn latency_ms(&self) -> f64 {
        self.latency.load(Ordering::Relaxed) as f64 / 1e4
    }

    fn ensure(self: &Arc<Self>, enabled: bool, device_pref: &str) {
        let mut w = self.worker.lock();
        let matches = w.as_ref().map(|x| x.device_pref == device_pref).unwrap_or(false);
        if enabled && matches {
            return;
        }
        if let Some(old) = w.take() {
            old.stop.store(true, Ordering::SeqCst);
            let _ = old.handle.join();
        }
        if !enabled {
            self.ring.lock().clear();
            self.level.store(0f32.to_bits(), Ordering::Relaxed);
            *self.device_name.lock() = None;
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let me = self.clone();
        let st = stop.clone();
        let pref = device_pref.to_string();
        let handle = std::thread::Builder::new()
            .name(format!("audio-{:?}", self.kind).to_lowercase())
            .spawn(move || capture_thread(me, pref, st))
            .expect("spawn audio thread");
        *w = Some(Worker { stop, handle, device_pref: device_pref.to_string() });
    }

    pub fn is_running(&self) -> bool {
        self.worker.lock().is_some()
    }

    pub fn slice(&self, start_qpc: i64, end_qpc: i64, gain: f32) -> Vec<f32> {
        self.ring.lock().read(start_qpc, end_qpc, gain)
    }

    pub fn covered_until(&self) -> Option<i64> {
        self.ring.lock().covered_until()
    }

    fn push_level(&self, peak: f32) {
        let cur = f32::from_bits(self.level.load(Ordering::Relaxed));
        if peak > cur {
            self.level.store(peak.to_bits(), Ordering::Relaxed);
        }
    }

    fn take_level(&self) -> f32 {
        let cur = f32::from_bits(self.level.load(Ordering::Relaxed));
        self.level.store((cur * 0.82).to_bits(), Ordering::Relaxed);
        cur
    }
}

pub struct AudioEngine {
    pub desktop: Arc<Source>,
    pub mic: Arc<Source>,
    meters: AtomicBool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Levels {
    desktop: f32,
    mic: f32,
}

impl AudioEngine {
    pub fn new(app: AppHandle) -> Arc<Self> {
        let known: HashMap<String, i64> =
            app.state::<SettingsStore>().get().loopback_latency.into_iter().collect();
        let e = Arc::new(AudioEngine {
            desktop: Source::new(SourceKind::Desktop, Some(app.clone()), known),
            mic: Source::new(SourceKind::Mic, None, HashMap::new()),
            meters: AtomicBool::new(false),
        });
        let e2 = e.clone();
        std::thread::Builder::new()
            .name("audio-meters".into())
            .spawn(move || loop {
                if e2.meters.load(Ordering::Relaxed) {
                    let lv = Levels { desktop: e2.desktop.take_level(), mic: e2.mic.take_level() };
                    let _ = app.emit("levels", lv);
                    std::thread::sleep(Duration::from_millis(33));
                } else {
                    std::thread::sleep(Duration::from_millis(200));
                }
            })
            .expect("spawn meter thread");
        e
    }

    /// Starts/stops sources and sizes buffers to clip length + headroom.
    pub fn apply(&self, s: &Settings, paused: bool) {
        let secs = s.clip_length as f64 + 6.0;
        self.desktop.ring.lock().resize(secs);
        self.mic.ring.lock().resize(secs);
        self.desktop.ensure(s.desktop_audio && !paused, "default");
        self.mic.ensure(s.mic_audio && !paused, &s.mic_device);
    }

    pub fn stop_all(&self) {
        self.desktop.ensure(false, "");
        self.mic.ensure(false, "");
    }

    pub fn set_meters(&self, on: bool) {
        self.meters.store(on, Ordering::Relaxed);
    }

    pub fn device_names(&self) -> (Option<String>, Option<String>) {
        (self.desktop.device_name.lock().clone(), self.mic.device_name.lock().clone())
    }

    /// Waits (briefly) until both running sources have delivered audio up to
    /// `qpc`. Loopback is silent when nothing plays, so this never waits long.
    pub fn wait_covered(&self, qpc: i64, timeout: Duration) {
        let t = Instant::now();
        while t.elapsed() < timeout {
            let ok = [&self.desktop, &self.mic].iter().all(|s| {
                !s.is_running() || s.covered_until().map(|c| c >= qpc).unwrap_or(true)
            });
            if ok {
                return;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    }
}

/// Lists capture endpoints (microphones). Runs COM on a private MTA thread.
pub fn list_inputs() -> Vec<AudioDevice> {
    std::thread::spawn(|| {
        let _ = wasapi::initialize_mta();
        let mut out = Vec::new();
        let Ok(en) = DeviceEnumerator::new() else { return out };
        let default_id = en.get_default_device(Direction::Capture).ok().and_then(|d| d.get_id().ok());
        if let Ok(coll) = en.get_device_collection(Direction::Capture) {
            let n = coll.get_nbr_devices().unwrap_or(0);
            for i in 0..n {
                if let Ok(d) = coll.get_device_at_index(i) {
                    let id = d.get_id().unwrap_or_default();
                    let name = d.get_friendlyname().unwrap_or_else(|_| "Microphone".into());
                    out.push(AudioDevice { is_default: Some(&id) == default_id.as_ref(), id, name });
                }
            }
        }
        out
    })
    .join()
    .unwrap_or_default()
}

// ------------------------------------------------------------------ capture

enum StreamEnd {
    Stopped,
    Restart,
}

fn capture_thread(src: Arc<Source>, pref: String, stop: Arc<AtomicBool>) {
    let _ = wasapi::initialize_mta();
    let mut backoff = Duration::from_millis(500);
    while !stop.load(Ordering::SeqCst) {
        match run_stream(&src, &pref, &stop) {
            Ok(StreamEnd::Stopped) => break,
            Ok(StreamEnd::Restart) => {
                backoff = Duration::from_millis(500);
                continue;
            }
            Err(e) => {
                log::warn!("{:?} audio: {e}; retrying in {:?}", src.kind, backoff);
                *src.device_name.lock() = None;
                let until = Instant::now() + backoff;
                while Instant::now() < until && !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                backoff = (backoff * 2).min(Duration::from_secs(5));
            }
        }
    }
    log::info!("{:?} audio capture stopped", src.kind);
}

fn run_stream(src: &Arc<Source>, pref: &str, stop: &AtomicBool) -> Result<StreamEnd, Box<dyn std::error::Error>> {
    let r = run_stream_inner(src, pref, stop);
    *src.current_device.lock() = None;
    r
}

fn run_stream_inner(src: &Arc<Source>, pref: &str, stop: &AtomicBool) -> Result<StreamEnd, Box<dyn std::error::Error>> {
    let en = DeviceEnumerator::new()?;
    let dir = match src.kind {
        SourceKind::Desktop => Direction::Render,
        SourceKind::Mic => Direction::Capture,
    };
    let follow_default = src.kind == SourceKind::Desktop || pref == "default";
    let device = if follow_default {
        en.get_default_device(dir)?
    } else {
        match en.get_device(pref) {
            Ok(d) => d,
            Err(e) => {
                log::warn!("selected microphone unavailable ({e}); using the default one");
                en.get_default_device(dir)?
            }
        }
    };
    let dev_id = device.get_id()?;
    let name = device.get_friendlyname().unwrap_or_default();
    let mut client = device.get_iaudioclient()?;

    // Ask the shared-mode engine for 48 kHz stereo float (it converts for us).
    let want = WaveFormat::new(32, 32, SampleType::Float, RATE as usize, CH, None);
    let mode = StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: 2_000_000 };
    let mut conv: Option<Converter> = None;
    if let Err(e) = client.initialize_client(&want, Direction::Capture, mode, None) {
        // Fall back to the device mix format and convert ourselves.
        log::warn!("{:?}: autoconvert init failed ({e}); using mix format", src.kind);
        client = device.get_iaudioclient()?;
        let mix = client.get_mixformat()?;
        if mix.get_subformat()? != SampleType::Float || mix.get_bitspersample() != 32 {
            return Err("unsupported device mix format".into());
        }
        let m = StreamMode::PollingShared { autoconvert: false, buffer_duration_hns: 2_000_000 };
        client.initialize_client(&mix, Direction::Capture, m, None)?;
        conv = Some(Converter::new(mix.get_nchannels() as usize, mix.get_samplespersec() as f64));
    }
    let capture = client.get_audiocaptureclient()?;
    client.start_stream()?;
    log::info!("{:?} audio capturing from \"{name}\"", src.kind);
    *src.device_name.lock() = Some(name);
    {
        // A new device has a new clock: start the ring timeline fresh.
        let mut r = src.ring.lock();
        r.clear();
    }
    src.begin_device(&dev_id);

    let in_ch = conv.as_ref().map(|c| c.in_ch).unwrap_or(CH);
    let mut bytes = vec![0u8; 4 * in_ch * 48_000];
    let mut samples: Vec<f32> = Vec::with_capacity(CH * 48_000);
    let mut last_check = Instant::now();
    let result = loop {
        if stop.load(Ordering::SeqCst) {
            break Ok(StreamEnd::Stopped);
        }
        loop {
            let next = capture.get_next_packet_size()?.unwrap_or(0);
            if next == 0 {
                break;
            }
            let need = next as usize * 4 * in_ch;
            if bytes.len() < need {
                bytes.resize(need, 0);
            }
            let (frames, info) = capture.read_from_device(&mut bytes)?;
            if frames == 0 {
                break;
            }
            let n = frames as usize * in_ch;
            samples.clear();
            samples.extend(bytes[..n * 4].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
            let ts = if info.flags.timestamp_error || info.timestamp == 0 {
                None
            } else {
                // Loopback stamps trail the render clock by the measured latency.
                Some(info.timestamp as i64 - src.latency.load(Ordering::Relaxed))
            };
            let out: &[f32] = match conv.as_mut() {
                Some(c) => c.process(&samples),
                None => &samples,
            };
            let peak = out.iter().fold(0f32, |m, &x| m.max(x.abs()));
            src.push_level(peak.min(1.5));
            src.ring.lock().write(out, ts);
            if let Some(t) = src.tap.lock().as_mut() {
                t.push((ts, out.to_vec()));
            }
        }
        if follow_default && last_check.elapsed() > Duration::from_millis(1500) {
            last_check = Instant::now();
            if let Ok(d) = en.get_default_device(dir) {
                if d.get_id().map(|id| id != dev_id).unwrap_or(false) {
                    log::info!("{:?}: default device changed; switching", src.kind);
                    break Ok(StreamEnd::Restart);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let _ = client.stop_stream();
    result
}

/// Mix-format fallback: any channel count / rate → 48 kHz stereo (linear).
struct Converter {
    in_ch: usize,
    step: f64,
    pos: f64,
    prev: [f32; 2],
    out: Vec<f32>,
}

impl Converter {
    fn new(in_ch: usize, rate: f64) -> Self {
        Converter { in_ch: in_ch.max(1), step: rate / RATE as f64, pos: 0.0, prev: [0.0; 2], out: Vec::new() }
    }
    fn process(&mut self, input: &[f32]) -> &[f32] {
        let frames = input.len() / self.in_ch;
        let stereo = |f: usize| -> [f32; 2] {
            let b = f * self.in_ch;
            if self.in_ch == 1 {
                [input[b], input[b]]
            } else {
                [input[b], input[b + 1]]
            }
        };
        self.out.clear();
        if (self.step - 1.0).abs() < 1e-9 {
            for f in 0..frames {
                self.out.extend_from_slice(&stereo(f));
            }
            return &self.out;
        }
        // pos is measured in input frames relative to this packet; -1 = prev.
        while self.pos < frames as f64 {
            let i = self.pos.floor() as isize;
            let t = (self.pos - i as f64) as f32;
            let a = if i < 0 { self.prev } else { stereo(i as usize) };
            let b = if i + 1 < frames as isize { stereo((i + 1) as usize) } else { a };
            self.out.push(a[0] + (b[0] - a[0]) * t);
            self.out.push(a[1] + (b[1] - a[1]) * t);
            self.pos += self.step;
        }
        self.pos -= frames as f64;
        if frames > 0 {
            self.prev = stereo(frames - 1);
        }
        &self.out
    }
}
