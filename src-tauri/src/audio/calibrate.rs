//! Loopback latency calibration.
//!
//! WASAPI stamps loopback packets with the time they leave the device's
//! processing chain, which on some drivers (audio enhancements, effects APOs)
//! is ~100 ms after the audio engine took the samples from the app. Players
//! sync their picture to the render clock, and games submit audio for the
//! frame they show, so desktop audio is placed by that clock instead.
//!
//! Once per output device (cached in settings) Glint waits for a quiet moment,
//! plays 0.17 s of pseudo-random noise at −76 dBFS (inaudible in practice),
//! reads from the render clock exactly when it played, finds it in its own
//! loopback ring by correlation, and stores the difference.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

use super::ring::RATE;
use super::Source;
use crate::util;

const LEAD: usize = 4_800; // 100 ms of silence before the probe
const LEN: usize = 8_191; // probe length (~170 ms)
const TAIL: usize = 14_400; // 300 ms after it
const AMP: f32 = 1.6e-4; // −76 dBFS at the output
/// Loudest the probe is ever written (−50 dBFS), whatever the output volume.
const MAX_AMP: f32 = 3.2e-3;
/// Accepted range for the measured latency (100 ns).
const MAX_LATENCY: i64 = 5_000_000; // 500 ms

fn probe_signal() -> Vec<f32> {
    // xorshift32 → ±1, deterministic so the correlation reference is known.
    let mut x: u32 = 0x9E37_79B9;
    (0..LEN)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            if x & 1 == 0 { 1.0 } else { -1.0 }
        })
        .collect()
}

/// Waits for a quiet moment on `dev_id`, measures, and returns the latency (100 ns).
pub fn run(src: Arc<Source>, dev_id: String) -> Option<i64> {
    let _ = wasapi::initialize_mta();
    let started = Instant::now();
    // The capture has just started: until a full second of audio has been
    // captured, the quiet check below would read the empty ring as silence.
    std::thread::sleep(Duration::from_millis(1500));
    let mut attempt = 0;
    loop {
        // Calibrate only while this device is still being captured and nothing
        // loud is playing (the probe would drown in it).
        loop {
            if src.current_device.lock().as_deref() != Some(dev_id.as_str()) {
                return None;
            }
            if started.elapsed() > Duration::from_secs(30 * 60) {
                log::info!("loopback calibration skipped: the output was never quiet");
                return None;
            }
            let now = util::qpc_now_100ns();
            let peak = src.slice(now - 10_000_000, now, 1.0).iter().fold(0f32, |m, v| m.max(v.abs()));
            if peak < 0.003 {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        attempt += 1;
        match measure(&src, &dev_id) {
            Ok(l) => return Some(l),
            // Something started playing over the probe: try again later.
            Err(e) if attempt < 5 => {
                log::debug!("loopback calibration attempt {attempt} failed: {e}");
                std::thread::sleep(Duration::from_secs(20));
            }
            Err(e) => {
                log::info!("loopback calibration failed: {e}");
                return None;
            }
        }
    }
}

/// Mono audio for `[from, to)` (QPC) from tapped packets. Like the ring,
/// packets are written back to back and only re-placed by their stamp when it
/// disagrees by more than 5 ms: stamp jitter of a few samples would scramble the
/// noise probe. (The ring stores 16-bit samples, too coarse for a −76 dBFS probe.)
fn tap_mono(packets: &[(Option<i64>, Vec<f32>)], from: i64, to: i64) -> (Vec<f32>, i64) {
    let n = ((to - from) as i128 * RATE as i128 / 10_000_000) as usize;
    let mut out = vec![0f32; n];
    let mut pos: Option<i64> = None; // sample index (from `from`) of the next frame
    for (stamp, frames) in packets {
        let at = stamp.map(|q| ((q - from) as i128 * RATE as i128).div_euclid(10_000_000) as i64);
        let p = match (pos, at) {
            (Some(p), Some(a)) if (a - p).abs() <= RATE / 200 => p,
            (_, Some(a)) => a,
            (Some(p), None) => p,
            (None, None) => continue,
        };
        for (i, c) in frames.chunks_exact(2).enumerate() {
            let k = p + i as i64;
            if k >= 0 && (k as usize) < n {
                out[k as usize] = 0.5 * (c[0] + c[1]);
            }
        }
        pos = Some(p + (frames.len() / 2) as i64);
    }
    let covered = pos.map(|p| from + (p as i128 * 10_000_000 / RATE as i128) as i64).unwrap_or(i64::MIN);
    (out, covered)
}

fn measure(src: &Source, dev_id: &str) -> Result<i64, String> {
    *src.tap.lock() = Some(Vec::new());
    let r = measure_inner(src, dev_id);
    *src.tap.lock() = None;
    r
}

/// The output's master volume as a linear gain, and whether it's muted.
fn endpoint_volume(dev_id: &str) -> Option<(f32, bool)> {
    use windows::core::HSTRING;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDevice(&HSTRING::from(dev_id)).ok()?;
        let vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None).ok()?;
        let db = vol.GetMasterVolumeLevel().ok()?;
        let muted = vol.GetMute().ok()?.as_bool();
        Some((10f32.powf(db / 20.0), muted))
    }
}

fn measure_inner(src: &Source, dev_id: &str) -> Result<i64, String> {
    // On many drivers loopback audio has the output volume applied, so a probe
    // at a fixed level vanishes when the volume is turned down. Scale it so it
    // reaches the loopback (and the speakers) at −76 dBFS either way.
    let amp = match endpoint_volume(dev_id) {
        Some((_, true)) => return Err("the output is muted".into()),
        Some((g, false)) if g > 0.0 => (AMP / g).min(MAX_AMP),
        _ => AMP,
    };
    let probe = probe_signal();
    let mut frames: Vec<f32> = vec![0.0; LEAD * 2];
    for p in &probe {
        frames.push(p * amp);
        frames.push(p * amp);
    }
    frames.extend(std::iter::repeat(0.0).take(TAIL * 2));
    let bytes: Vec<u8> = frames.iter().flat_map(|s| s.to_le_bytes()).collect();
    let total = frames.len() / 2;

    let e = |x: wasapi::WasapiError| x.to_string();
    let device = DeviceEnumerator::new().map_err(e)?.get_device(dev_id).map_err(e)?;
    let mut client = device.get_iaudioclient().map_err(e)?;
    let fmt = WaveFormat::new(32, 32, SampleType::Float, RATE as usize, 2, None);
    let mode = StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: 500_000 };
    client.initialize_client(&fmt, Direction::Render, mode, None).map_err(e)?;
    let render = client.get_audiorenderclient().map_err(e)?;
    let clock = client.get_audioclock().map_err(e)?;
    let freq = clock.get_frequency().map_err(e)? as f64;

    let mut written = 0usize;
    let mut feed = |client: &mut wasapi::AudioClient| -> Result<(), String> {
        let space = client.get_available_space_in_frames().map_err(e)? as usize;
        let n = space.min(total - written);
        if n > 0 {
            render.write_to_device(&bytes[written * 8..(written + n) * 8], None).map_err(e)?;
            written += n;
        }
        Ok(())
    };
    feed(&mut client)?;
    client.start_stream().map_err(e)?;
    // The render clock: device position (frames) and the QPC it was taken at.
    // The latest reading before the probe starts, extrapolated, gives its play time.
    let mut played: Option<i64> = None;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        feed(&mut client)?;
        let (pos, qpc) = clock.get_position().map_err(e)?;
        let pos_frames = pos as f64 / freq * RATE as f64;
        if pos_frames < LEAD as f64 {
            played = Some((qpc as f64 + (LEAD as f64 - pos_frames) / RATE as f64 * 1e7).round() as i64);
        } else if pos_frames >= total as f64 || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = client.stop_stream();
    let played = played.ok_or("the render clock never reported a position")?;

    // Let the loopback capture catch up, then search [−50 ms, +700 ms] around it.
    let from = played - 500_000;
    let to = played + 7_000_000 + (LEN as i64 * 10_000_000 / RATE);
    let wait = Instant::now();
    let mono = loop {
        let (mono, covered) = {
            let tap = src.tap.lock();
            tap_mono(tap.as_deref().unwrap_or(&[]), from, to)
        };
        if covered >= to || wait.elapsed() > Duration::from_secs(2) {
            break mono;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let applied = src.latency.load(Ordering::Relaxed);
    if log::log_enabled!(log::Level::Debug) {
        let tap = src.tap.lock();
        let pk = tap.as_deref().unwrap_or(&[]);
        let stamped = pk.iter().filter(|p| p.0.is_some()).count();
        let first = pk.iter().find_map(|p| p.0).map(|q| (q - from) as f64 / 1e4);
        let last = pk.iter().rev().find_map(|p| p.0).map(|q| (q - from) as f64 / 1e4);
        let peak = mono.iter().fold(0f32, |m, v| m.max(v.abs()));
        log::debug!(
            "calibration tap: {} packets ({stamped} stamped), first {first:?} ms / last {last:?} ms after window start, window {} samples, peak {peak:.6}, probe amp {amp:.6}, played-now {:.0} ms",
            pk.len(),
            mono.len(),
            (util::qpc_now_100ns() - played) as f64 / 1e4
        );
    }
    if mono.len() < LEN * 2 {
        return Err("not enough loopback audio".into());
    }

    // Normalised cross-correlation; the peak must stand well above the rest.
    let mut scores = Vec::with_capacity(mono.len() - LEN);
    let mut energy: f32 = mono[..LEN].iter().map(|v| v * v).sum();
    for lag in 0..mono.len() - LEN {
        if lag > 0 {
            let out = mono[lag - 1];
            let inn = mono[lag + LEN - 1];
            energy = (energy - out * out + inn * inn).max(0.0);
        }
        let dot: f32 = mono[lag..lag + LEN].iter().zip(&probe).map(|(a, b)| a * b).sum();
        scores.push(dot / ((energy * LEN as f32).sqrt() + 1e-12));
    }
    let (best_lag, best) = scores
        .iter()
        .enumerate()
        .fold((0, 0f32), |(bl, bv), (i, &v)| if v.abs() > bv { (i, v.abs()) } else { (bl, bv) });
    let side = scores
        .iter()
        .enumerate()
        .filter(|(i, _)| i.abs_diff(best_lag) > 96)
        .fold(0f32, |m, (_, v)| m.max(v.abs()));
    if best < 0.25 || best < side * 3.0 {
        return Err(format!("probe not found (peak {best:.2}, sidelobe {side:.2})"));
    }
    // Ring times already have `applied` subtracted; add it back for the raw stamp.
    let seen = from + (best_lag as i64 * 10_000_000 / RATE) + applied;
    let latency = seen - played;
    log::info!(
        "loopback calibration: stamps are {:+.1} ms vs the render clock (peak {best:.2}, sidelobe {side:.2})",
        latency as f64 / 1e4
    );
    if latency > MAX_LATENCY {
        return Err("implausible latency".into());
    }
    // Never move audio later than its stamp (Bluetooth clocks run ahead of loopback).
    Ok(latency.max(0))
}
