//! Storage limits: keeps the clips folder under a size and/or age limit by
//! moving the oldest clips to the Trash. Starred clips are never touched, and
//! clips from the last hour are left alone by the size limit (so a tiny limit
//! can't eat the clip you just saved). Runs a minute after start, hourly, and
//! after every save.

use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::library::{ClipInfo, Library};
use crate::settings::{Settings, SettingsStore};
use crate::toast;

const DAY_MS: i64 = 86_400_000;
const RECENT_MS: i64 = 3_600_000;

#[derive(Serialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// Clips that would go to the Trash, oldest first.
    pub paths: Vec<String>,
    pub bytes: u64,
}

/// Which clips the limits in `s` remove right now.
pub fn plan(clips: &[ClipInfo], s: &Settings, now_ms: i64) -> Plan {
    let mut out = Plan::default();
    if s.cleanup_gb == 0 && s.cleanup_days == 0 {
        return out;
    }
    let mut sorted: Vec<&ClipInfo> = clips.iter().collect();
    sorted.sort_by_key(|c| c.modified);
    let mut total: u64 = clips.iter().map(|c| c.size).sum();
    let limit = s.cleanup_gb as u64 * 1_000_000_000;
    for c in sorted {
        if c.favorite {
            continue;
        }
        let too_old = s.cleanup_days > 0 && now_ms - c.modified > s.cleanup_days as i64 * DAY_MS;
        let too_big = s.cleanup_gb > 0 && total > limit && now_ms - c.modified > RECENT_MS;
        if too_old || too_big {
            total = total.saturating_sub(c.size);
            out.bytes += c.size;
            out.paths.push(c.path.clone());
        }
    }
    out
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// What the current limits would remove (for Settings).
pub fn preview(app: &AppHandle) -> Plan {
    let s = app.state::<SettingsStore>().get();
    let clips = app.state::<Library>().list(&s.output_dir());
    plan(&clips, &s, now_ms())
}

/// Applies the limits; returns what was moved to the Trash.
pub fn run(app: &AppHandle) -> Plan {
    let p = preview(app);
    if p.paths.is_empty() {
        return p;
    }
    let lib = app.state::<Library>();
    let mut done = Plan::default();
    for path in &p.paths {
        let pb = std::path::PathBuf::from(path);
        let size = std::fs::metadata(&pb).map(|m| m.len()).unwrap_or(0);
        match lib.delete(&pb) {
            Ok(()) => {
                done.bytes += size;
                done.paths.push(path.clone());
            }
            Err(e) => log::warn!("cleanup: couldn't remove {path}: {e}"),
        }
    }
    if !done.paths.is_empty() {
        log::info!("cleanup: moved {} clips ({} MB) to the Trash", done.paths.len(), done.bytes / 1_000_000);
        let _ = app.emit("clips-changed", ());
        let n = done.paths.len();
        toast::show_message(
            app,
            &format!("Cleaned up {n} old clip{}", if n == 1 { "" } else { "s" }),
            &format!("{:.1} GB moved to the Trash (storage limits in Settings)", done.bytes as f64 / 1e9),
        );
    }
    done
}

/// Applies the limits in the background, now and then hourly.
pub fn start(app: AppHandle) {
    std::thread::Builder::new()
        .name("cleanup".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(60));
            loop {
                run(&app);
                std::thread::sleep(Duration::from_secs(3600));
            }
        })
        .ok();
}

/// After a save: apply the limits off the saving thread.
pub fn after_save(app: &AppHandle) {
    let s = app.state::<SettingsStore>().get();
    if s.cleanup_gb == 0 && s.cleanup_days == 0 {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        run(&app);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(name: &str, gb: f64, age_days: f64, fav: bool) -> ClipInfo {
        ClipInfo {
            path: name.into(),
            name: name.into(),
            size: (gb * 1e9) as u64,
            modified: NOW - (age_days * DAY_MS as f64) as i64,
            duration: 30.0,
            width: 1920,
            height: 1080,
            fps: 60.0,
            audio_tracks: vec![],
            thumb: None,
            game: None,
            favorite: fav,
            markers: 0,
        }
    }
    const NOW: i64 = 1_800_000_000_000;

    #[test]
    fn limits_off_removes_nothing() {
        let c = vec![clip("a", 50.0, 400.0, false)];
        assert!(plan(&c, &Settings::default(), NOW).paths.is_empty());
    }

    #[test]
    fn age_limit_skips_favorites() {
        let s = Settings { cleanup_days: 30, ..Settings::default() };
        let c = vec![clip("old", 1.0, 40.0, false), clip("old-fav", 1.0, 40.0, true), clip("new", 1.0, 2.0, false)];
        assert_eq!(plan(&c, &s, NOW).paths, vec!["old"]);
    }

    #[test]
    fn size_limit_removes_oldest_first_and_spares_recent() {
        let s = Settings { cleanup_gb: 3, ..Settings::default() };
        let c = vec![
            clip("d", 1.0, 0.01, false), // saved minutes ago
            clip("a", 1.0, 10.0, false),
            clip("fav", 1.0, 20.0, true),
            clip("b", 1.0, 5.0, false),
            clip("c", 1.0, 1.0, false),
        ];
        // 5 GB total, limit 3: the two oldest non-starred go.
        let p = plan(&c, &s, NOW);
        assert_eq!(p.paths, vec!["a", "b"]);
        assert_eq!(p.bytes, 2_000_000_000);
    }
}
