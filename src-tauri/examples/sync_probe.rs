//! Sync probe: plays Glint's save tick through the default output device and
//! prints the QPC instant (100 ns) at which the device clock says it played.
//! It also captures the same device in loopback (with Glint's settings) and
//! reports where the packet timestamps put the tick, isolating WASAPI's
//! timestamp behaviour from Glint's save pipeline.
//!
//!   cargo run --release --example sync_probe
//!
//! Saving a clip with Glint a few seconds later and finding the tick in its
//! Desktop track measures the whole pipeline the same way.

#[cfg(not(windows))]
fn main() {
    eprintln!("sync_probe measures WASAPI timing and only runs on Windows.");
}

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::{Duration, Instant};

#[cfg(windows)]
use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};
#[cfg(windows)]
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

#[cfg(windows)]
const RATE: usize = 48_000;
#[cfg(windows)]
const LEAD_FRAMES: u64 = 24_000; // 0.5 s of silence before the tick

#[cfg(windows)]
fn qpc_100ns() -> i64 {
    let (mut c, mut f) = (0i64, 0i64);
    unsafe {
        let _ = QueryPerformanceCounter(&mut c);
        let _ = QueryPerformanceFrequency(&mut f);
    }
    ((c as i128 * 10_000_000) / f as i128) as i64
}

#[cfg(windows)]
struct Packet {
    qpc: Option<i64>,
    read_qpc: i64,
    samples: Vec<f32>, // stereo interleaved
}

/// Loopback capture exactly as Glint does it (48 kHz stereo f32, autoconvert, 10 ms polling).
#[cfg(windows)]
fn capture(stop: Arc<AtomicBool>) -> Result<Vec<Packet>, String> {
    let _ = wasapi::initialize_mta();
    let device = DeviceEnumerator::new().map_err(|e| e.to_string())?.get_default_device(Direction::Render).map_err(|e| e.to_string())?;
    let mut client = device.get_iaudioclient().map_err(|e| e.to_string())?;
    let fmt = WaveFormat::new(32, 32, SampleType::Float, RATE, 2, None);
    let cap_ms: i64 = std::env::var("PROBE_CAP_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(200);
    if let Ok(m) = client.get_mixformat() {
        println!("mix format: {} Hz, {} ch, {} bit", m.get_samplespersec(), m.get_nchannels(), m.get_bitspersample());
    }
    let noconv = std::env::var("PROBE_NOCONV").is_ok();
    let mode = StreamMode::PollingShared { autoconvert: !noconv, buffer_duration_hns: cap_ms * 10_000 };
    let cfmt = if noconv { client.get_mixformat().map_err(|e| e.to_string())? } else { fmt };
    println!("loopback autoconvert: {}", !noconv);
    client.initialize_client(&cfmt, Direction::Capture, mode, None).map_err(|e| e.to_string())?;
    println!(
        "loopback buffer {cap_ms} ms, reported stream latency {:?} ms",
        client.get_stream_latency().ok().map(|l| l as f64 / 1e4)
    );
    let cap = client.get_audiocaptureclient().map_err(|e| e.to_string())?;
    client.start_stream().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut bytes = vec![0u8; 8 * RATE];
    while !stop.load(Ordering::SeqCst) {
        loop {
            let next = cap.get_next_packet_size().map_err(|e| e.to_string())?.unwrap_or(0);
            if next == 0 {
                break;
            }
            let (frames, info) = cap.read_from_device(&mut bytes).map_err(|e| e.to_string())?;
            if frames == 0 {
                break;
            }
            let n = frames as usize * 2;
            let samples = bytes[..n * 4].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
            let qpc = if info.flags.timestamp_error || info.timestamp == 0 { None } else { Some(info.timestamp as i64) };
            out.push(Packet { qpc, read_qpc: qpc_100ns(), samples });
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = client.stop_stream();
    Ok(out)
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _ = wasapi::initialize_mta();

    // The tick: 16-bit mono WAV → interleaved stereo f32. PROBE_NOISE=<wav path>
    // plays a 50 ms noise burst instead (a sharp, unambiguous correlation peak
    // even over game audio) and writes it to that path for the clip check.
    let tick: Vec<f32> = match std::env::var("PROBE_NOISE") {
        Ok(path) => {
            let amp: f32 = std::env::var("PROBE_AMP").ok().and_then(|v| v.parse().ok()).unwrap_or(0.1);
            let mut x: u32 = 0x1234_5678;
            let noise: Vec<f32> = (0..8_191)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    if x & 1 == 0 { amp } else { -amp }
                })
                .collect();
            let mut out = Vec::with_capacity(44 + noise.len() * 2);
            let data_len = (noise.len() * 2) as u32;
            out.extend_from_slice(b"RIFF");
            out.extend_from_slice(&(36 + data_len).to_le_bytes());
            out.extend_from_slice(b"WAVEfmt ");
            out.extend_from_slice(&16u32.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&(RATE as u32).to_le_bytes());
            out.extend_from_slice(&(RATE as u32 * 2).to_le_bytes());
            out.extend_from_slice(&2u16.to_le_bytes());
            out.extend_from_slice(&16u16.to_le_bytes());
            out.extend_from_slice(b"data");
            out.extend_from_slice(&data_len.to_le_bytes());
            for s in &noise {
                out.extend_from_slice(&((s / amp * 16000.0) as i16).to_le_bytes());
            }
            std::fs::write(&path, out)?;
            noise
        }
        Err(_) => {
            let wav = include_bytes!("../assets/save.wav");
            wav[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect()
        }
    };
    let mut stream: Vec<f32> = vec![0.0; LEAD_FRAMES as usize * 2];
    for s in &tick {
        stream.push(*s);
        stream.push(*s);
    }
    stream.extend(std::iter::repeat(0.0).take(RATE)); // trailing silence
    let bytes: Vec<u8> = stream.iter().flat_map(|s| s.to_le_bytes()).collect();
    let total_frames = stream.len() / 2;

    let stop = Arc::new(AtomicBool::new(false));
    let cap_thread = {
        let stop = stop.clone();
        std::thread::spawn(move || capture(stop))
    };
    std::thread::sleep(Duration::from_millis(300));

    let device = DeviceEnumerator::new()?.get_default_device(Direction::Render)?;
    let mut client = device.get_iaudioclient()?;
    let fmt = WaveFormat::new(32, 32, SampleType::Float, RATE, 2, None);
    // Render buffer length (ms) can be varied to test the clock: PROBE_BUF_MS.
    let buf_ms: i64 = std::env::var("PROBE_BUF_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(100);
    println!("render buffer {buf_ms} ms");
    let mode = StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: buf_ms * 10_000 };
    client.initialize_client(&fmt, Direction::Render, mode, None)?;
    let render = client.get_audiorenderclient()?;
    let clock = client.get_audioclock()?;
    let freq = clock.get_frequency()? as f64;
    println!("render stream latency {:?} ms", client.get_stream_latency().ok().map(|l| l as f64 / 1e4));
    let (def_period, min_period) = client.get_device_period()?;
    println!("device period: default {:.1} ms, min {:.1} ms", def_period as f64 / 1e4, min_period as f64 / 1e4);

    let mut written = 0usize;
    let write_some = |client: &mut wasapi::AudioClient, written: &mut usize| -> Result<(), Box<dyn std::error::Error>> {
        let space = client.get_available_space_in_frames()? as usize;
        let n = space.min(total_frames - *written);
        if n > 0 {
            render.write_to_device(&bytes[*written * 8..(*written + n) * 8], None)?;
            *written += n;
        }
        Ok(())
    };
    write_some(&mut client, &mut written)?;
    client.start_stream()?;

    // Device position (in frames) and its QPC, sampled until the tick has played.
    let mut played: Option<i64> = None;
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        write_some(&mut client, &mut written)?;
        let (pos, qpc) = clock.get_position()?;
        let pos_frames = pos as f64 / freq * RATE as f64;
        if pos_frames < LEAD_FRAMES as f64 {
            // Latest sample before the tick: extrapolate to the tick's frame.
            let q = qpc as f64 + (LEAD_FRAMES as f64 - pos_frames) / RATE as f64 * 1e7;
            played = Some(q.round() as i64);
        } else if written >= total_frames {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    std::thread::sleep(Duration::from_millis(400));
    client.stop_stream()?;
    stop.store(true, Ordering::SeqCst);
    let packets = cap_thread.join().unwrap()?;

    let Some(played) = played else {
        println!("couldn't read the device clock");
        return Ok(());
    };
    println!("tick played (device clock) at qpc={played}");

    // Find the tick in the loopback capture by normalised cross-correlation (left channel).
    let mut mono = Vec::new();
    let mut stamp = Vec::new(); // (sample index, packet qpc, read qpc)
    for p in &packets {
        stamp.push((mono.len(), p.qpc, p.read_qpc));
        mono.extend(p.samples.chunks_exact(2).map(|c| c[0]));
    }
    let n = tick.len();
    let te: f32 = tick.iter().map(|v| v * v).sum::<f32>().sqrt();
    let (mut best, mut at) = (-1f32, 0usize);
    for lag in 0..mono.len().saturating_sub(n) {
        let (mut dot, mut e) = (0f32, 0f32);
        for i in 0..n {
            let v = mono[lag + i];
            dot += v * tick[i];
            e += v * v;
        }
        let c = dot / (te * e.sqrt() + 1e-12);
        if c > best {
            best = c;
            at = lag;
        }
    }
    // The packet holding that sample, and the QPC its timestamp implies.
    let (start, qpc, read) = *stamp.iter().rev().find(|s| s.0 <= at).unwrap();
    let offset = (at - start) as f64 / RATE as f64 * 1e7;
    match qpc {
        Some(q) => {
            let lb = q as f64 + offset;
            println!(
                "loopback: tick at qpc={:.0} (packet stamp) → {:+.1} ms vs device clock; packet read {:+.1} ms after its stamp; correlation {best:.3}",
                lb,
                (lb - played as f64) / 1e4,
                (read - q) as f64 / 1e4
            );
        }
        None => println!("loopback packet had no timestamp"),
    }
    let sizes: Vec<usize> = packets.iter().take(8).map(|p| p.samples.len() / 2).collect();
    println!("{} packets, first sizes {:?}", packets.len(), sizes);
    // Timestamp continuity: stamp gaps vs. sample counts.
    let mut worst = 0f64;
    for w in packets.windows(2) {
        if let (Some(a), Some(b)) = (w[0].qpc, w[1].qpc) {
            let exp = (w[0].samples.len() / 2) as f64 / RATE as f64 * 1e7;
            worst = worst.max(((b - a) as f64 - exp).abs());
        }
    }
    println!("worst stamp discontinuity: {:.2} ms (now={})", worst / 1e4, qpc_100ns());
    Ok(())
}
