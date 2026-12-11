//! Screenshot key on Linux: one PNG of the recorded display (grim) into the
//! clips folder's Screenshots subfolder, named like a clip. Never touches the
//! replay buffer.

use std::path::PathBuf;
use std::process::{Command, Stdio};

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
                    copy_image(&path);
                }
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                toast::show_message(&app, "Screenshot saved", &name);
            }
            Err(e) => {
                log::warn!("screenshot failed: {e}");
                toast::show_message(&app, "Couldn't take a screenshot", &e);
            }
        }
    });
}

/// Where screenshots go: a "Screenshots" folder next to the clips.
pub fn dir(app: &AppHandle) -> PathBuf {
    app.state::<SettingsStore>().get().output_dir().join("Screenshots")
}

fn take(app: &AppHandle, when: chrono::DateTime<chrono::Local>, game: Option<&str>) -> Result<PathBuf, String> {
    let s = app.state::<SettingsStore>().get();
    let (_, mons) = monitors::enumerate();
    let mon = monitors::resolve(&mons, &s.monitor).ok_or("No display found")?.clone();
    let dir = dir(app);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Screenshots folder unavailable: {e}"))?;
    let out = util::unique_path(&dir, &s.clip_stem(when, game), "png", &|_| false);
    let o = Command::new("grim")
        .args(["-o", &mon.id, "-t", "png", "-l", "3"])
        .arg(&out)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't run grim ({e}). Install it with: sudo pacman -S grim"))?;
    if !o.status.success() || !out.exists() {
        return Err(util::last_lines(&String::from_utf8_lossy(&o.stderr), 2));
    }
    Ok(out)
}

/// Puts the picture itself on the clipboard (pastes into Discord as an image).
fn copy_image(path: &std::path::Path) {
    let Ok(f) = std::fs::File::open(path) else { return };
    match Command::new("wl-copy").args(["--type", "image/png"]).stdin(f).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        Ok(mut c) => {
            std::thread::spawn(move || {
                let _ = c.wait();
            });
        }
        Err(e) => log::debug!("wl-copy: {e}"),
    }
}
