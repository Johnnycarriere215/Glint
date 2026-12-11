//! Moment markers: a shortcut drops a mark while you play; a clip or recording
//! saved later carries the marks that fall inside it (MP4 metadata key
//! [`crate::library::MARKERS_KEY`], seconds from the start). The Player shows
//! them on the timeline and jumps between them.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tauri::{AppHandle, Manager};

/// Marks older than this can't be in any clip (the longest buffer is 30 min).
const KEEP: Duration = Duration::from_secs(3 * 3600);

#[derive(Default)]
pub struct Markers {
    marks: Mutex<VecDeque<Instant>>,
}

impl Markers {
    pub fn add(&self, at: Instant) {
        let mut m = self.marks.lock();
        m.push_back(at);
        while m.front().is_some_and(|t| at.duration_since(*t) > KEEP) {
            m.pop_front();
        }
    }

    /// Offsets (s) of the marks inside a recording that ran `from`..`to`.
    pub fn between(&self, from: Instant, to: Instant) -> Vec<f64> {
        offsets(&self.marks.lock().iter().copied().collect::<Vec<_>>(), from, to)
    }
}

fn offsets(marks: &[Instant], from: Instant, to: Instant) -> Vec<f64> {
    marks
        .iter()
        .filter(|t| **t >= from && **t <= to)
        .map(|t| (t.duration_since(from).as_secs_f64() * 100.0).round() / 100.0)
        .collect()
}

/// The shortcut: mark this moment.
pub fn mark(app: &AppHandle) {
    app.state::<Markers>().add(Instant::now());
    log::info!("moment marked");
    crate::toast::show_message(app, "Moment marked", "Saved clips that include it show the mark on the timeline.");
}

/// "1.5,12.25" for the metadata, or None without marks.
pub fn encode(marks: &[f64]) -> Option<String> {
    (!marks.is_empty()).then(|| marks.iter().map(|m| format!("{m}")).collect::<Vec<_>>().join(","))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_inside_the_window_become_offsets() {
        let t0 = Instant::now();
        let marks = [t0, t0 + Duration::from_millis(2500), t0 + Duration::from_secs(40)];
        let from = t0 + Duration::from_secs(1);
        assert_eq!(offsets(&marks, from, from + Duration::from_secs(30)), vec![1.5]);
    }

    #[test]
    fn metadata_round_trip() {
        assert_eq!(encode(&[]), None);
        assert_eq!(encode(&[1.5, 12.25]).as_deref(), Some("1.5,12.25"));
    }
}
