//! "What does recording cost?": CPU and memory of gpu-screen-recorder and of
//! Glint itself, read from /proc (no extra process, nothing to install).

use std::time::Instant;

use parking_lot::Mutex;
use serde::Serialize;

#[derive(Serialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Load {
    /// Percent of one CPU core, since the last reading.
    pub recorder_cpu: f64,
    pub recorder_mb: f64,
    pub glint_cpu: f64,
    /// Glint and its WebView.
    pub glint_mb: f64,
    pub cores: usize,
}

#[derive(Default)]
pub struct LoadMeter {
    last: Mutex<Option<(Instant, u64, u64)>>,
}

/// utime + stime (clock ticks) of a process.
fn ticks(pid: u32) -> Option<u64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let f: Vec<&str> = s.rsplit_once(')')?.1.split_whitespace().collect();
    Some(f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?)
}

/// Proportional memory (shared pages split fairly) in MB.
fn pss_mb(pid: u32) -> f64 {
    std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("Pss:")).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok()))
        .map(|kb| kb / 1024.0)
        .unwrap_or(0.0)
}

fn is_recorder(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).map(|c| c.trim().starts_with("gpu-screen-rec")).unwrap_or(false)
}

fn children(pid: u32) -> Vec<u32> {
    std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect()
}

impl LoadMeter {
    pub fn read(&self, recorder: Option<u32>) -> Load {
        let me = std::process::id();
        // Glint's WebKit helpers are its children. Every gpu-screen-recorder (the
        // replay, and the stream when live) counts as "Recorder".
        let (recs, helpers): (Vec<u32>, Vec<u32>) =
            children(me).into_iter().partition(|p| Some(*p) == recorder || is_recorder(*p));
        let mine: Vec<u32> = std::iter::once(me).chain(helpers).collect();
        let glint_ticks: u64 = mine.iter().filter_map(|p| ticks(*p)).sum();
        let mut recs = recs;
        if let Some(r) = recorder.filter(|r| !recs.contains(r)) {
            recs.push(r);
        }
        let rec_ticks: u64 = recs.iter().filter_map(|p| ticks(*p)).sum();
        let now = Instant::now();
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
        let mut last = self.last.lock();
        let (rec_cpu, glint_cpu) = match *last {
            Some((t, r, g)) if now > t => {
                let secs = now.duration_since(t).as_secs_f64().max(0.001);
                let pct = |a: u64, b: u64| (a.saturating_sub(b) as f64 / hz / secs * 100.0 * 10.0).round() / 10.0;
                (pct(rec_ticks, r), pct(glint_ticks, g))
            }
            _ => (0.0, 0.0),
        };
        *last = Some((now, rec_ticks, glint_ticks));
        Load {
            recorder_cpu: rec_cpu,
            recorder_mb: recs.iter().map(|p| pss_mb(*p)).sum::<f64>().round(),
            glint_cpu,
            glint_mb: mine.iter().map(|p| pss_mb(*p)).sum::<f64>().round(),
            cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        }
    }
}
