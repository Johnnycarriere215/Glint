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
const VERSION: u32 = 2;
pub const FPS_OPTIONS: [u32; 4] = [30, 60, 120, 144];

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

pub const BIND_ACTIONS: [&str; 5] = ["save", "pause", "mic", "show", "library"];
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
    /// "small" | "medium" | "large"
    pub webcam_size: String,
    /// "top-left" | "top-right" | "bottom-left" | "bottom-right"
    pub webcam_position: String,
    pub webcam_mirror: bool,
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
    // General
    pub start_with_windows: bool,
    /// "system" | "dark" | "light"
    pub theme: String,
    pub accent: String,
    pub save_sound: bool,
    pub show_toast: bool,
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
            webcam_size: "medium".into(),
            webcam_position: "bottom-right".into(),
            webcam_mirror: false,
            desktop_audio: true,
            desktop_volume: 1.0,
            mic_audio: true,
            mic_volume: 1.0,
            mic_device: "default".into(),
            hotkey: "F8".into(),
            keybinds: Vec::new(),
            output_dir: String::new(),
            filename_pattern: "Glint {date} {time}".into(),
            start_with_windows: true,
            theme: "system".into(),
            accent: "#4C8DFF".into(),
            save_sound: true,
            show_toast: true,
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
        if self.version < 2 && self.clip_length == 60 {
            // The old default: move to the new one.
            self.clip_length = d.clip_length;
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
        if !matches!(self.webcam_size.as_str(), "small" | "medium" | "large") {
            self.webcam_size = d.webcam_size.clone();
        }
        if !matches!(self.webcam_position.as_str(), "top-left" | "top-right" | "bottom-left" | "bottom-right") {
            self.webcam_position = d.webcam_position.clone();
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

    /// Where clips go: the chosen folder, or the real Downloads folder.
    pub fn output_dir(&self) -> PathBuf {
        let p = self.output_dir.trim();
        if p.is_empty() {
            util::downloads_dir()
        } else {
            PathBuf::from(p)
        }
    }

    /// File stem for a clip saved at `when`.
    pub fn clip_stem(&self, when: chrono::DateTime<chrono::Local>) -> String {
        let s = self
            .filename_pattern
            .replace("{date}", &when.format("%Y-%m-%d").to_string())
            .replace("{time}", &when.format("%H-%M-%S").to_string())
            .replace("{length}", &format!("{}s", self.clip_length));
        util::sanitize_file_stem(&s)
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
