//! Screenshot key: one PNG of the recorded display into the clips folder,
//! named like a clip (`<game> <date> <time>.png`). A short-lived FFmpeg grabs
//! a single Desktop Duplication frame, so it works in fullscreen games too and
//! never touches the replay buffer.

use std::time::Duration;

use tauri::{AppHandle, Manager};

use crate::recorder::monitors;
use crate::settings::SettingsStore;
use crate::{toast, util};

/// Takes the screenshot on a background thread. Never blocks.
pub fn request(app: &AppHandle) {
    let app = app.clone();
    let when = chrono::Local::now();
    std::thread::spawn(move || {
        let game = crate::game::foreground();
        match take(&app, when, game.as_deref()) {
            Ok(path) => {
                log::info!("screenshot saved: {}", path.display());
                let s = app.state::<SettingsStore>().get();
                if s.save_sound {
                    crate::sound::play_save();
                }
                if s.copy_after_save {
                    if let Some(h) = app.get_webview_window("main").and_then(|w| w.hwnd().ok()) {
                        let _ = util::copy_file_to_clipboard(h, &path);
                    }
                }
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                toast::show_file(&app, "Screenshot saved", &name, &path);
            }
            Err(e) => {
                log::warn!("screenshot failed: {e}");
                toast::show_message(&app, "Couldn't take a screenshot", &e);
            }
        }
    });
}

fn take(app: &AppHandle, when: chrono::DateTime<chrono::Local>, game: Option<&str>) -> Result<std::path::PathBuf, String> {
    let s = app.state::<SettingsStore>().get();
    let (_, mons) = monitors::enumerate();
    let mon = monitors::resolve(&mons, &s.monitor).ok_or("No display found")?.clone();
    let dir = s.output_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Output folder unavailable: {e}"))?;
    let stem = s.clip_stem(when, game);
    let out = util::unique_path(&dir, &stem, "png", &|_| false);
    let args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-init_hw_device".into(),
        format!("d3d11va=shot:{}", mon.adapter_idx),
        "-filter_hw_device".into(),
        "shot".into(),
        "-filter_complex".into(),
        format!("ddagrab=output_idx={}:framerate=10:draw_mouse=0,hwdownload,format=bgra[v]", mon.output_idx),
        "-map".into(),
        "[v]".into(),
        "-frames:v".into(),
        "1".into(),
        "-c:v".into(),
        "png".into(),
        "-pred".into(),
        "mixed".into(),
        "-y".into(),
        out.to_string_lossy().into_owned(),
    ];
    let o = util::run_ffmpeg(&args, Duration::from_secs(15)).map_err(|e| e.to_string())?;
    if !o.ok || !out.exists() {
        return Err(util::last_lines(&o.stderr, 1));
    }
    Ok(out)
}
