//! Live input levels for the Settings page (the bars under the volume sliders).
//!
//! While Settings is open, two small `parec` captures (16 kHz mono) read the
//! desktop mix (the default sink's monitor) and the chosen microphone; a thread
//! sends their peaks to the UI as `levels` about 30 times a second. Nothing is
//! kept and the captures stop as soon as Settings closes.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::settings::SettingsStore;
use crate::util;

#[derive(Default)]
pub struct Meters {
    on: AtomicBool,
    children: Mutex<Vec<Child>>,
    desktop: Arc<AtomicU32>,
    mic: Arc<AtomicU32>,
}

#[derive(Serialize, Clone)]
struct Levels {
    desktop: f32,
    mic: f32,
}

fn take(peak: &AtomicU32) -> f32 {
    f32::from_bits(peak.swap(0f32.to_bits(), Ordering::Relaxed))
}

fn store_max(peak: &AtomicU32, v: f32) {
    let mut old = peak.load(Ordering::Relaxed);
    while v > f32::from_bits(old) {
        match peak.compare_exchange_weak(old, v.to_bits(), Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(o) => old = o,
        }
    }
}

/// Peak of a block of signed 16-bit little-endian samples, 0..1.
fn peak_s16(buf: &[u8]) -> f32 {
    buf.chunks_exact(2).map(|c| (i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).abs()).fold(0.0, f32::max)
}

fn capture(device: &str, peak: Arc<AtomicU32>) -> Option<Child> {
    let mut cmd = Command::new("parec");
    cmd.args(["--raw", "--format=s16le", "--channels=1", "--rate=16000", "--latency-msec=30", "--client-name=Glint meters"])
        .arg(format!("--device={device}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = util::spawn_in_job(&mut cmd).map_err(|e| log::warn!("meters: parec: {e}")).ok()?;
    let mut out = child.stdout.take()?;
    std::thread::spawn(move || {
        let mut buf = [0u8; 1024];
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 {
                break;
            }
            store_max(&peak, peak_s16(&buf[..n]));
        }
    });
    Some(child)
}

impl Meters {
    pub fn set(&self, app: &AppHandle, on: bool) {
        if self.on.swap(on, Ordering::AcqRel) == on {
            return;
        }
        let mut kids = self.children.lock();
        for mut c in kids.drain(..) {
            let _ = c.kill();
            let _ = c.wait();
        }
        if !on {
            return;
        }
        let s = app.state::<SettingsStore>().get();
        let mic = match s.mic_device.as_str() {
            "" | "default" => "@DEFAULT_SOURCE@".to_string(),
            id => id.to_string(),
        };
        kids.extend(capture("@DEFAULT_MONITOR@", self.desktop.clone()));
        kids.extend(capture(&mic, self.mic.clone()));
    }

    /// The emitting loop (runs for the life of the app, idle unless Settings is open).
    pub fn start(app: AppHandle) {
        let _ = std::thread::Builder::new().name("meters".into()).spawn(move || loop {
            let m = app.state::<Arc<Meters>>();
            if m.on.load(Ordering::Relaxed) {
                let _ = app.emit("levels", Levels { desktop: take(&m.desktop), mic: take(&m.mic) });
                std::thread::sleep(Duration::from_millis(33));
            } else {
                std::thread::sleep(Duration::from_millis(200));
            }
        });
    }

    pub fn stop(&self) {
        self.on.store(false, Ordering::Relaxed);
        for mut c in self.children.lock().drain(..) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks() {
        let s: Vec<u8> = [0i16, -16384, 8192].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert!((peak_s16(&s) - 0.5).abs() < 1e-6);
        let p = AtomicU32::new(0);
        store_max(&p, 0.3);
        store_max(&p, 0.1);
        assert_eq!(take(&p), 0.3);
        assert_eq!(take(&p), 0.0);
    }
}
