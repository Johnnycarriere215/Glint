//! Play time per game, and "clip only while playing".
//!
//! Every few seconds a background thread asks [`crate::game::foreground_game`]
//! what's in front (Win32 calls, or Hyprland's active window on Linux) and adds the time
//! to that game. Totals and the last 60 days are kept in `playtime.json` in
//! Glint's own folder; nothing leaves the PC.
//!
//! With "Clip only while playing" on, the same loop pauses the replay buffer
//! once no game has been in front for [`IDLE_PAUSE`] seconds and resumes it
//! as soon as one is. A pause the user made themselves is never undone, and
//! nothing is paused while a recording or a stream is running.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::recorder::Recorder;
use crate::settings::SettingsStore;
use crate::util;

/// Seconds between checks.
const TICK: u64 = 5;
/// Seconds without a game before clipping pauses.
const IDLE_PAUSE: u64 = 30;
/// Daily totals kept for this many days.
const KEEP_DAYS: i64 = 60;

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
struct GameTime {
    /// Seconds, all time.
    total: u64,
    /// Seconds per local day ("2026-12-07").
    days: BTreeMap<String, u64>,
    /// Last played (ms since 1970).
    last: i64,
}

/// One game's numbers for the Games page.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GameStat {
    pub name: String,
    pub total: u64,
    pub week: u64,
    pub today: u64,
    pub last: i64,
}

/// What the tracker sees right now.
#[derive(Serialize, Clone, Default, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PlayingStatus {
    /// The game in front, if any.
    pub game: Option<String>,
    /// Clipping is paused until a game is in front ("Clip only while playing").
    pub waiting: bool,
}

pub struct PlayTime {
    path: PathBuf,
    data: Mutex<BTreeMap<String, GameTime>>,
    dirty: AtomicBool,
    status: Mutex<PlayingStatus>,
    /// The buffer is paused by this loop (not by the user).
    auto_paused: AtomicBool,
    /// Linux: the running recording was started by "Record whole game sessions".
    auto_recording: AtomicBool,
    /// Linux: the user stopped an automatic recording; wait for the next game.
    auto_record_hold: AtomicBool,
}

impl PlayTime {
    pub fn load() -> Self {
        let path = util::roaming_dir().join("playtime.json");
        let data = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            path,
            data: Mutex::new(data),
            dirty: AtomicBool::new(false),
            status: Mutex::new(PlayingStatus::default()),
            auto_paused: AtomicBool::new(false),
            auto_recording: AtomicBool::new(false),
            auto_record_hold: AtomicBool::new(false),
        }
    }

    pub fn status(&self) -> PlayingStatus {
        self.status.lock().clone()
    }

    /// Every game played, most recent first.
    pub fn stats(&self) -> Vec<GameStat> {
        let today = chrono::Local::now().date_naive();
        let week: Vec<String> = (0..7).map(|d| (today - chrono::Duration::days(d)).format("%Y-%m-%d").to_string()).collect();
        let today = week[0].clone();
        let mut out: Vec<GameStat> = self
            .data
            .lock()
            .iter()
            .map(|(name, g)| GameStat {
                name: name.clone(),
                total: g.total,
                week: week.iter().filter_map(|d| g.days.get(d)).sum(),
                today: g.days.get(&today).copied().unwrap_or(0),
                last: g.last,
            })
            .collect();
        out.sort_by(|a, b| b.last.cmp(&a.last));
        out
    }

    /// Clears one game's play time (the user asked).
    pub fn forget(&self, name: &str) {
        if self.data.lock().remove(name).is_some() {
            self.dirty.store(true, Ordering::Relaxed);
            self.save();
        }
    }

    fn add(&self, name: &str, secs: u64) {
        let now = chrono::Local::now();
        let day = now.format("%Y-%m-%d").to_string();
        let oldest = (now.date_naive() - chrono::Duration::days(KEEP_DAYS)).format("%Y-%m-%d").to_string();
        let mut d = self.data.lock();
        let g = d.entry(name.to_string()).or_default();
        g.total += secs;
        *g.days.entry(day).or_default() += secs;
        g.days.retain(|k, _| *k >= oldest);
        g.last = now.timestamp_millis();
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// Writes `playtime.json` if anything changed (write to a temp file, then rename).
    pub fn save(&self) {
        if !self.dirty.swap(false, Ordering::Relaxed) {
            return;
        }
        let json = match serde_json::to_vec_pretty(&*self.data.lock()) {
            Ok(j) => j,
            Err(_) => return,
        };
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_err() || std::fs::rename(&tmp, &self.path).is_err() {
            log::warn!("couldn't save play time");
            self.dirty.store(true, Ordering::Relaxed);
        }
    }
}

/// Starts the tracking loop (runs for the life of the app).
pub fn start(app: AppHandle) {
    let _ = std::thread::Builder::new().name("playtime".into()).spawn(move || {
        let pt = app.state::<Arc<PlayTime>>().inner().clone();
        let mut idle = 0u64;
        let mut ticks = 0u64;
        loop {
            std::thread::sleep(Duration::from_secs(TICK));
            ticks += 1;
            let game = crate::game::foreground_game();
            if let Some(g) = &game {
                pt.add(g, TICK);
                idle = 0;
            } else {
                idle += TICK;
            }
            game_mode(&app, &pt, game.is_some(), idle);
            #[cfg(not(windows))]
            auto_record(&app, &pt, game.is_some(), idle);

            let next = PlayingStatus { game, waiting: pt.auto_paused.load(Ordering::Relaxed) };
            let changed = {
                let mut s = pt.status.lock();
                let c = *s != next;
                *s = next.clone();
                c
            };
            if changed {
                let _ = app.emit("playing", &next);
            }
            if ticks % 12 == 0 {
                pt.save();
            }
        }
    });
}

fn game_mode(app: &AppHandle, pt: &PlayTime, playing: bool, idle: u64) {
    let on = app.state::<SettingsStore>().get().only_in_games;
    let rec = app.state::<Arc<Recorder>>();
    let auto = pt.auto_paused.load(Ordering::Relaxed);
    if auto && !rec.is_paused() {
        // The user resumed by hand: hand control back to them.
        pt.auto_paused.store(false, Ordering::Relaxed);
        return;
    }
    if auto && (playing || !on) {
        log::info!("{}: clipping resumed", if playing { "game in front" } else { "clip only while playing turned off" });
        pt.auto_paused.store(false, Ordering::Relaxed);
        crate::set_paused(app, false);
        return;
    }
    if on && !auto && !playing && idle >= IDLE_PAUSE && !rec.is_paused() && !busy(app) {
        log::info!("no game for {idle} s: clipping paused until one is in front");
        pt.auto_paused.store(true, Ordering::Relaxed);
        crate::set_paused(app, true);
    }
}

/// A recording or a stream needs the capture running.
#[cfg(not(windows))]
fn busy(app: &AppHandle) -> bool {
    app.try_state::<crate::longrec::LongRecording>().map(|r| r.active()).unwrap_or(false)
        || app.try_state::<crate::stream::Streaming>().map(|s| s.is_on()).unwrap_or(false)
}

/// Linux, "Record whole game sessions": a recording starts when a game comes to
/// the front and ends once none has been for [`AUTO_RECORD_GRACE`] seconds.
/// A recording the user started (or stopped) by hand is left alone.
#[cfg(not(windows))]
fn auto_record(app: &AppHandle, pt: &PlayTime, playing: bool, idle: u64) {
    let lr = app.state::<crate::longrec::LongRecording>();
    let ours = pt.auto_recording.load(Ordering::Relaxed);
    if ours && !lr.active() {
        // Stopped by hand (or the recorder stopped): don't start again until the next game.
        pt.auto_recording.store(false, Ordering::Relaxed);
        pt.auto_record_hold.store(playing, Ordering::Relaxed);
        return;
    }
    if !playing && idle >= AUTO_RECORD_GRACE {
        pt.auto_record_hold.store(false, Ordering::Relaxed);
    }
    let on = app.state::<SettingsStore>().get().auto_record_games;
    if ours && (!on || (!playing && idle >= AUTO_RECORD_GRACE)) {
        log::info!("auto-record: game session over, saving the recording");
        pt.auto_recording.store(false, Ordering::Relaxed);
        // Leave out the wait after the game closed.
        crate::longrec::stop_trimmed(app, false, if on { idle.saturating_sub(TICK) } else { 0 });
        return;
    }
    if on && playing && !ours && !lr.active() && !pt.auto_record_hold.load(Ordering::Relaxed) {
        match crate::longrec::start(app) {
            Ok(()) => {
                log::info!("auto-record: game in front, recording the session");
                pt.auto_recording.store(true, Ordering::Relaxed);
            }
            Err(e) => log::debug!("auto-record: not yet ({e})"),
        }
    }
}

#[cfg(not(windows))]
const AUTO_RECORD_GRACE: u64 = 60;

/// A recording or a stream needs the capture running.
#[cfg(windows)]
fn busy(app: &AppHandle) -> bool {
    app.try_state::<crate::record::Recording>().map(|r| r.is_active()).unwrap_or(false)
        || app.try_state::<crate::stream::Streaming>().map(|s| s.is_on()).unwrap_or(false)
}
