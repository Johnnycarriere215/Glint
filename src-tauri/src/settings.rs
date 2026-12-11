//! Settings stored as JSON in `%APPDATA%\Glint\settings.json`.

use std::path::PathBuf;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::recorder::encoder::{EncoderCache, EncoderKind};
use crate::util;

/// Clip length: any whole number of seconds in `MIN_CLIP..=MAX_CLIP`.
pub const MIN_CLIP: u32 = 5;
pub const MAX_CLIP: u32 = 600;
/// Settings schema version. v2: default clip length 60 s → 30 s.
/// v3: webcam corner/size presets → free placement (x, y, width, aspect).
/// v4: the default file name starts with the game ("{game} {date} {time}").
const VERSION: u32 = 4;
/// Old default file name pattern, moved to [`DEFAULT_PATTERN`] in v4.
const OLD_PATTERN: &str = "Glint {date} {time}";
const DEFAULT_PATTERN: &str = "{game} {date} {time}";
/// Stream services with a fixed ingest server; "custom" uses `stream_server`.
#[cfg_attr(not(windows), allow(dead_code))]
pub const STREAM_SERVICES: [(&str, &str); 2] =
    [("twitch", "rtmp://live.twitch.tv/app"), ("youtube", "rtmp://a.rtmp.youtube.com/live2")];
pub const STREAM_HEIGHTS: [u32; 3] = [720, 900, 1080];
pub const FPS_OPTIONS: [u32; 4] = [30, 60, 120, 144];
/// Default camera box (x, y, width): medium, bottom-right on a 16:9 screen.
pub const WEBCAM_DEFAULT: (f64, f64, f64) = (0.766, 0.755, 0.22);

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Performance,
    Balanced,
    Quality,
}

/// An extra global shortcut. `action` is one of [`BIND_ACTIONS`]; `seconds`
/// is the clip length for "save" (0 = the normal clip length).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Keybind {
    pub action: String,
    pub accel: String,
    #[serde(default)]
    pub seconds: u32,
}

pub const BIND_ACTIONS: [&str; 12] =
    ["save", "marker", "record", "recpause", "stream", "screenshot", "pause", "mic", "webcam", "crosshair", "show", "library"];
/// Recording containers (Linux). MKV keeps what was recorded if the PC crashes;
/// only MP4 recordings show in the Library.
pub const REC_FORMATS: [&str; 3] = ["mp4", "mkv", "mov"];
/// Recording quality: the clip bitrate, or gpu-screen-recorder's constant-quality levels.
pub const REC_QUALITIES: [&str; 4] = ["clips", "high", "very_high", "ultra"];
/// Recording heights; 0 keeps the display's size.
pub const REC_HEIGHTS: [u32; 4] = [0, 1440, 1080, 720];
/// Crosshair shapes the overlay can draw.
pub const CROSSHAIR_STYLES: [&str; 5] = ["cross", "crossdot", "dot", "circle", "t"];
/// Seconds a save keeps recording after the key ("clip the next few seconds too").
pub const CLIP_AFTER_OPTIONS: [u32; 4] = [0, 5, 10, 15];
const MAX_BINDS: usize = 16;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub version: u32,
    // Recording
    pub clip_length: u32,
    pub fps: u32,
    pub quality: Quality,
    /// "primary" or a GDI device name such as `\\.\DISPLAY2`.
    pub monitor: String,
    /// "auto" or one of nvenc / amf / qsv / mf / x264.
    pub encoder: String,
    // Webcam overlay
    pub webcam: bool,
    /// "default" (the first camera) or a DirectShow device id.
    pub webcam_device: String,
    /// Camera box: left/top edge as a share of the screen width/height,
    /// width as a share of the screen width, and its aspect (width / height).
    pub webcam_x: f64,
    pub webcam_y: f64,
    pub webcam_w: f64,
    pub webcam_aspect: f64,
    /// "rounded" | "square" | "circle"
    pub webcam_shape: String,
    pub webcam_mirror: bool,
    /// v1.1 presets, read once to migrate to the fields above.
    #[serde(skip_serializing)]
    pub webcam_size: Option<String>,
    #[serde(skip_serializing)]
    pub webcam_position: Option<String>,
    // Audio
    pub desktop_audio: bool,
    pub desktop_volume: f32,
    pub mic_audio: bool,
    pub mic_volume: f32,
    /// "default" or a WASAPI endpoint id.
    pub mic_device: String,
    // Hotkeys
    pub hotkey: String,
    /// Extra shortcuts the user added.
    pub keybinds: Vec<Keybind>,
    // Output
    /// Empty = the user's Downloads folder.
    pub output_dir: String,
    pub filename_pattern: String,
    /// Put each new clip (and screenshot) on the clipboard, ready to paste.
    pub copy_after_save: bool,
    /// A save waits this many seconds after the key, so the clip ends later.
    pub clip_after: u32,
    /// Recordings that run past a minute are saved at 720p (smaller files).
    pub record_downscale: bool,
    /// Keep clips only while a game is in front; pause the buffer otherwise.
    pub only_in_games: bool,
    // Crosshair overlay (drawn on the recorded display, never in clips)
    pub crosshair: bool,
    /// One of [`CROSSHAIR_STYLES`].
    pub crosshair_style: String,
    pub crosshair_color: String,
    /// Arm length in pixels (or the dot / circle radius).
    pub crosshair_size: u32,
    pub crosshair_thickness: u32,
    /// Space between the centre and each arm.
    pub crosshair_gap: u32,
    /// A thin dark outline so it shows on any background.
    pub crosshair_outline: bool,
    // Streaming
    /// "twitch" | "youtube" | "custom"
    pub stream_service: String,
    /// Server URL for "custom" (rtmp:// or rtmps://).
    pub stream_server: String,
    /// Output height (720 / 900 / 1080), never above the display's.
    pub stream_height: u32,
    pub stream_fps: u32,
    /// Video bitrate in kbps.
    pub stream_bitrate: u32,
    // General
    pub start_with_windows: bool,
    /// "system" | "dark" | "light"
    pub theme: String,
    pub accent: String,
    pub save_sound: bool,
    pub show_toast: bool,
    /// Linux: record each game session from start to finish, automatically.
    pub auto_record_games: bool,
    // Recordings (Linux: Start / Stop recording, like OBS)
    /// Container: one of [`REC_FORMATS`].
    pub rec_format: String,
    /// Empty = the clips folder.
    pub rec_dir: String,
    /// One of [`REC_QUALITIES`]: "clips" is the clip bitrate, the others constant quality.
    pub rec_quality: String,
    /// Output height (one of [`REC_HEIGHTS`]); 0 = the display's own size.
    pub rec_height: u32,
    // Storage (Linux): 0 turns a limit off. Starred clips are never removed.
    /// Keep the clips folder under this many GB (oldest clips go to the Trash).
    pub cleanup_gb: u32,
    /// Move clips older than this many days to the Trash.
    pub cleanup_days: u32,
    // Internal
    pub first_run_done: bool,
    pub encoder_cache: Option<EncoderCache>,
    /// "aac_mf" (Windows Media Foundation, fast) or "aac" (FFmpeg native).
    pub audio_encoder: String,
    /// Measured loopback latency per output device id (100 ns units): how much
    /// later WASAPI stamps loopback audio than the device clock says it played.
    pub loopback_latency: std::collections::BTreeMap<String, i64>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: VERSION,
            clip_length: 30,
            fps: 60,
            quality: Quality::Balanced,
            monitor: "primary".into(),
            encoder: "auto".into(),
            webcam: false,
            webcam_device: "default".into(),
            webcam_x: WEBCAM_DEFAULT.0,
            webcam_y: WEBCAM_DEFAULT.1,
            webcam_w: WEBCAM_DEFAULT.2,
            webcam_aspect: 16.0 / 9.0,
            webcam_shape: "rounded".into(),
            webcam_mirror: false,
            webcam_size: None,
            webcam_position: None,
            desktop_audio: true,
            desktop_volume: 1.0,
            mic_audio: true,
            mic_volume: 1.0,
            mic_device: "default".into(),
            hotkey: "F8".into(),
            keybinds: Vec::new(),
            output_dir: String::new(),
            filename_pattern: DEFAULT_PATTERN.into(),
            copy_after_save: false,
            clip_after: 0,
            record_downscale: true,
            only_in_games: false,
            crosshair: false,
            crosshair_style: "cross".into(),
            crosshair_color: "#00FF66".into(),
            crosshair_size: 8,
            crosshair_thickness: 2,
            crosshair_gap: 4,
            crosshair_outline: true,
            stream_service: "twitch".into(),
            stream_server: String::new(),
            stream_height: 1080,
            stream_fps: 60,
            stream_bitrate: 6000,
            start_with_windows: true,
            theme: "system".into(),
            accent: "#4C8DFF".into(),
            save_sound: true,
            show_toast: true,
            auto_record_games: false,
            rec_format: "mp4".into(),
            rec_dir: String::new(),
            rec_quality: "very_high".into(),
            rec_height: 0,
            cleanup_gb: 0,
            cleanup_days: 0,
            first_run_done: false,
            encoder_cache: None,
            audio_encoder: "aac_mf".into(),
            loopback_latency: Default::default(),
        }
    }
}

impl Settings {
    /// Clamps every field to a valid value.
    pub fn sanitized(mut self) -> Self {
        let d = Settings::default();
        self.cleanup_gb = self.cleanup_gb.min(10_000);
        self.cleanup_days = self.cleanup_days.min(3650);
        if self.version < 2 && self.clip_length == 60 {
            // The old default: move to the new one.
            self.clip_length = d.clip_length;
        }
        if self.version < 4 && self.filename_pattern == OLD_PATTERN {
            self.filename_pattern = DEFAULT_PATTERN.into();
        }
        self.version = VERSION;
        if self.clip_length == 0 {
            self.clip_length = d.clip_length;
        }
        self.clip_length = self.clip_length.clamp(MIN_CLIP, MAX_CLIP);
        if !FPS_OPTIONS.contains(&self.fps) {
            self.fps = d.fps;
        }
        if self.monitor.trim().is_empty() {
            self.monitor = d.monitor.clone();
        }
        if self.encoder != "auto" && EncoderKind::from_id(&self.encoder).is_none() {
            self.encoder = "auto".into();
        }
        if self.webcam_device.trim().is_empty() {
            self.webcam_device = d.webcam_device.clone();
        }
        if let (Some(size), Some(pos)) = (self.webcam_size.take(), self.webcam_position.take()) {
            // v1.1: corner + size preset, laid out for a 16:9 screen.
            let w = match size.as_str() {
                "small" => 0.16,
                "large" => 0.30,
                _ => 0.22,
            };
            let (mx, my) = (0.025 * 9.0 / 16.0, 0.025);
            self.webcam_w = w;
            self.webcam_aspect = 16.0 / 9.0;
            self.webcam_x = if pos.ends_with("left") { mx } else { 1.0 - w - mx };
            self.webcam_y = if pos.starts_with("top") { my } else { 1.0 - w - my };
        }
        let clamp64 = |v: f64, lo: f64, hi: f64, fb: f64| if v.is_finite() { v.clamp(lo, hi) } else { fb };
        self.webcam_w = clamp64(self.webcam_w, 0.04, 1.0, WEBCAM_DEFAULT.2);
        self.webcam_aspect = clamp64(self.webcam_aspect, 0.25, 4.0, 16.0 / 9.0);
        self.webcam_x = clamp64(self.webcam_x, 0.0, 1.0, WEBCAM_DEFAULT.0);
        self.webcam_y = clamp64(self.webcam_y, 0.0, 1.0, WEBCAM_DEFAULT.1);
        if !matches!(self.webcam_shape.as_str(), "rounded" | "square" | "circle") {
            self.webcam_shape = d.webcam_shape.clone();
        }
        self.desktop_volume = finite_clamp(self.desktop_volume, 0.0, 2.0, 1.0);
        self.mic_volume = finite_clamp(self.mic_volume, 0.0, 2.0, 1.0);
        if self.mic_device.trim().is_empty() {
            self.mic_device = "default".into();
        }
        if self.hotkey.trim().is_empty() {
            self.hotkey = d.hotkey.clone();
        }
        let mut seen: Vec<String> = vec![self.hotkey.to_lowercase()];
        self.keybinds.retain_mut(|b| {
            b.accel = b.accel.trim().to_string();
            let key = b.accel.to_lowercase();
            let ok = BIND_ACTIONS.contains(&b.action.as_str()) && !b.accel.is_empty() && !seen.contains(&key);
            seen.push(key);
            if b.action != "save" {
                b.seconds = 0;
            } else if b.seconds != 0 {
                b.seconds = b.seconds.clamp(MIN_CLIP, MAX_CLIP);
            }
            ok
        });
        self.keybinds.truncate(MAX_BINDS);
        if self.filename_pattern.trim().is_empty() {
            self.filename_pattern = d.filename_pattern.clone();
        }
        if !matches!(self.stream_service.as_str(), "twitch" | "youtube" | "custom") {
            self.stream_service = d.stream_service.clone();
        }
        self.stream_server = self.stream_server.trim().to_string();
        if !STREAM_HEIGHTS.contains(&self.stream_height) {
            self.stream_height = d.stream_height;
        }
        if !matches!(self.stream_fps, 30 | 60) {
            self.stream_fps = d.stream_fps;
        }
        self.stream_bitrate = self.stream_bitrate.clamp(1000, 20000);
        if !REC_FORMATS.contains(&self.rec_format.as_str()) {
            self.rec_format = d.rec_format.clone();
        }
        if !REC_QUALITIES.contains(&self.rec_quality.as_str()) {
            self.rec_quality = d.rec_quality.clone();
        }
        if !REC_HEIGHTS.contains(&self.rec_height) {
            self.rec_height = d.rec_height;
        }
        self.rec_dir = self.rec_dir.trim().to_string();
        if !CLIP_AFTER_OPTIONS.contains(&self.clip_after) {
            self.clip_after = 0;
        }
        if !CROSSHAIR_STYLES.contains(&self.crosshair_style.as_str()) {
            self.crosshair_style = d.crosshair_style.clone();
        }
        if !is_hex_color(&self.crosshair_color) {
            self.crosshair_color = d.crosshair_color.clone();
        }
        self.crosshair_size = self.crosshair_size.clamp(1, 40);
        self.crosshair_thickness = self.crosshair_thickness.clamp(1, 8);
        self.crosshair_gap = self.crosshair_gap.clamp(0, 20);
        if !matches!(self.theme.as_str(), "system" | "dark" | "light") {
            self.theme = d.theme.clone();
        }
        if !is_hex_color(&self.accent) {
            self.accent = d.accent.clone();
        }
        if !matches!(self.audio_encoder.as_str(), "aac_mf" | "aac") {
            self.audio_encoder = d.audio_encoder.clone();
        }
        self
    }

    /// Where recordings go: their own folder, or the clips folder.
    pub fn rec_dir(&self) -> PathBuf {
        if self.rec_dir.is_empty() {
            self.output_dir()
        } else {
            PathBuf::from(&self.rec_dir)
        }
    }

    /// Where clips go: the chosen folder, or the real Downloads folder.
    pub fn output_dir(&self) -> PathBuf {
        let p = self.output_dir.trim();
        if p.is_empty() {
            util::downloads_dir()
        } else {
            PathBuf::from(p)
        }
    }

    /// File stem for a clip saved at `when` while `game` was in front.
    pub fn clip_stem(&self, when: chrono::DateTime<chrono::Local>, game: Option<&str>) -> String {
        let s = self
            .filename_pattern
            .replace("{game}", game.unwrap_or("Glint"))
            .replace("{date}", &when.format("%Y-%m-%d").to_string())
            .replace("{time}", &when.format("%H-%M-%S").to_string())
            .replace("{length}", &format!("{}s", self.clip_length));
        util::sanitize_file_stem(&s.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

fn finite_clamp(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

pub struct SettingsStore {
    path: PathBuf,
    inner: RwLock<Settings>,
}

impl SettingsStore {
    pub fn load() -> Self {
        let dir = util::roaming_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("settings.json");
        let settings = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Settings>(&text) {
                Ok(s) => s.sanitized(),
                Err(e) => {
                    log::warn!("settings.json is invalid ({e}); keeping a backup and using defaults");
                    let _ = std::fs::copy(&path, dir.join("settings.invalid.json"));
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        };
        let store = SettingsStore { path, inner: RwLock::new(settings) };
        store.persist();
        store
    }

    pub fn get(&self) -> Settings {
        self.inner.read().clone()
    }

    /// Applies `f` to the settings, sanitizes, persists, and returns (old, new).
    pub fn update(&self, f: impl FnOnce(&mut Settings)) -> (Settings, Settings) {
        let (old, new) = {
            let mut g = self.inner.write();
            let old = g.clone();
            f(&mut g);
            *g = g.clone().sanitized();
            (old, g.clone())
        };
        if old != new {
            self.persist();
        }
        (old, new)
    }

    fn persist(&self) {
        let json = match serde_json::to_string_pretty(&*self.inner.read()) {
            Ok(j) => j,
            Err(e) => {
                log::error!("serialize settings: {e}");
                return;
            }
        };
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            if let Err(e) = std::fs::rename(&tmp, &self.path) {
                log::error!("save settings: {e}");
            }
        }
    }
}

impl Settings {
    /// The RTMP server for the chosen service.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn stream_url(&self) -> String {
        STREAM_SERVICES
            .iter()
            .find(|(id, _)| *id == self.stream_service)
            .map(|(_, url)| url.to_string())
            .unwrap_or_else(|| self.stream_server.clone())
    }
}
