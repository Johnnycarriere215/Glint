//! Glint's shortcuts on Wayland, as Hyprland key binds.
//!
//! Wayland apps can't grab global keys, so Glint asks the compositor instead:
//! each shortcut from Settings becomes a Hyprland bind (`hyprctl eval
//! 'hl.bind(...)'`) that runs `glint --save` (or `--toggle-pause`, ...), which
//! reaches this instance over the control socket. Binds are replaced whenever
//! the shortcuts change, re-added after Hyprland reloads its config (runtime
//! binds don't survive a reload), lifted while the user records a new key, and
//! removed when Glint quits. Binds carry Glint's description, so ones left behind
//! by an instance that didn't quit cleanly are replaced, not mistaken for the
//! user's. A key Hyprland already uses for something else is reported as taken
//! instead of being doubled up.
//!
//! On other compositors nothing is bound and Settings says how to bind the
//! command in the desktop's own keyboard settings.

use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use parking_lot::Mutex;
use tauri::{AppHandle, Emitter, Manager};

use crate::settings::{Settings, SettingsStore};
use crate::util;

/// Actions a shortcut can run on Linux (the rest need Windows-only parts).
pub const ACTIONS: &[&str] = &["save", "marker", "record", "recpause", "stream", "screenshot", "pause", "mic", "webcam", "show", "library"];

#[derive(Default)]
pub struct Hotkeys {
    /// Hyprland key strings this instance has bound ("CTRL + ALT + F8").
    bound: Mutex<Vec<String>>,
    /// Per accelerator: why it couldn't be bound.
    errors: Mutex<Vec<(String, String)>>,
    suspended: Mutex<bool>,
}

fn hyprland() -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let rt = std::env::var("XDG_RUNTIME_DIR").ok()?;
    Some(PathBuf::from(rt).join("hypr").join(sig))
}

pub fn available() -> bool {
    hyprland().is_some()
}

/// Hyprland/xkb name for a `KeyboardEvent.code`-style key from the recorder.
fn key_name(k: &str) -> Option<String> {
    let named = match k {
        "Space" => "space",
        "Enter" | "NumpadEnter" => "Return",
        "Tab" => "Tab",
        "Backspace" => "BackSpace",
        "Insert" => "Insert",
        "Delete" => "Delete",
        "Home" => "Home",
        "End" => "End",
        "PageUp" => "Prior",
        "PageDown" => "Next",
        "ArrowUp" => "Up",
        "ArrowDown" => "Down",
        "ArrowLeft" => "Left",
        "ArrowRight" => "Right",
        "PrintScreen" => "Print",
        "Pause" => "Pause",
        "ScrollLock" => "Scroll_Lock",
        "Backquote" => "grave",
        "Minus" => "minus",
        "Equal" => "equal",
        "BracketLeft" => "bracketleft",
        "BracketRight" => "bracketright",
        "Backslash" => "backslash",
        "Semicolon" => "semicolon",
        "Quote" => "apostrophe",
        "Comma" => "comma",
        "Period" => "period",
        "Slash" => "slash",
        "NumpadAdd" => "KP_Add",
        "NumpadSubtract" => "KP_Subtract",
        "NumpadMultiply" => "KP_Multiply",
        "NumpadDivide" => "KP_Divide",
        "NumpadDecimal" => "KP_Decimal",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.into());
    }
    if let Some(d) = k.strip_prefix("Numpad").filter(|d| d.len() == 1 && d.as_bytes()[0].is_ascii_digit()) {
        return Some(format!("KP_{d}"));
    }
    let f = k.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=24).contains(n));
    if f.is_some() {
        return Some(k.into());
    }
    if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() {
        return Some(k.to_ascii_uppercase());
    }
    None
}

/// "Ctrl+Shift+F8" → ("CTRL + SHIFT + F8", modmask, "F8").
fn to_hypr(accel: &str) -> Option<(String, u32, String)> {
    let mut mods = Vec::new();
    let mut mask = 0u32;
    let mut key = None;
    for part in accel.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => (mods.push("CTRL"), mask |= 4).1,
            "alt" => (mods.push("ALT"), mask |= 8).1,
            "shift" => (mods.push("SHIFT"), mask |= 1).1,
            "super" | "meta" | "win" | "cmd" => (mods.push("SUPER"), mask |= 64).1,
            _ => key = Some(key_name(part)?),
        }
    }
    let key = key?;
    mods.push(&key);
    Some((mods.join(" + "), mask, key))
}

/// The `glint` command line a bind runs, for this instance (its profile included).
fn command(args: &str) -> String {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "glint".into());
    let exe = format!("'{}'", exe.replace('\'', r"'\''"));
    match util::profile() {
        Some(p) => format!("env GLINT_PROFILE={p} {exe} {args}"),
        None => format!("{exe} {args}"),
    }
}

/// Description on this instance's binds (per profile, so a dev build doesn't take the installed one's).
fn tag() -> String {
    match util::profile() {
        Some(p) => format!("glint:{p}"),
        None => "glint".into(),
    }
}

fn lua_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn eval(code: &str) -> Result<(), String> {
    let o = std::process::Command::new("hyprctl")
        .args(["eval", code])
        .output()
        .map_err(|e| format!("Couldn't run hyprctl: {e}"))?;
    let out = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if o.status.success() && out == "ok" {
        Ok(())
    } else {
        Err(if out.is_empty() { String::from_utf8_lossy(&o.stderr).trim().to_string() } else { out })
    }
}

/// Keys Hyprland already binds (modmask, lowercase key, description), from `hyprctl binds -j`.
fn existing() -> Vec<(u32, String, String)> {
    let Some(j) = util::output_of("hyprctl", &["binds", "-j"]) else { return Vec::new() };
    let Ok(v) = serde_json::from_str::<Vec<serde_json::Value>>(&j) else { return Vec::new() };
    v.iter()
        .filter(|b| b["submap"].as_str().unwrap_or("").is_empty() && !b["mouse"].as_bool().unwrap_or(false))
        .map(|b| {
            let desc = b["description"].as_str().unwrap_or("").to_string();
            (b["modmask"].as_u64().unwrap_or(0) as u32, b["key"].as_str().unwrap_or("").to_lowercase(), desc)
        })
        .collect()
}

/// (accelerator, glint arguments) for every shortcut in `s`.
fn wanted(s: &Settings) -> Vec<(String, String)> {
    let mut out = vec![(s.hotkey.clone(), "--save".to_string())];
    for b in &s.keybinds {
        let args = match b.action.as_str() {
            "save" if b.seconds > 0 => format!("--save {}", b.seconds),
            "save" => "--save".into(),
            "pause" => "--toggle-pause".into(),
            "mic" => "--toggle-mic".into(),
            "stream" => "--toggle-stream".into(),
            "webcam" => "--toggle-webcam".into(),
            "record" => "--toggle-record".into(),
            "recpause" => "--pause-record".into(),
            "screenshot" => "--screenshot".into(),
            "marker" => "--marker".into(),
            "show" => "--show".into(),
            "library" => "--library".into(),
            _ => continue,
        };
        out.push((b.accel.clone(), args));
    }
    out.retain(|(a, _)| !a.trim().is_empty());
    out
}

impl Hotkeys {
    fn unbind_all(&self) {
        for k in self.bound.lock().drain(..) {
            let _ = eval(&format!("hl.unbind({})", lua_str(&k)));
        }
    }

    /// Makes Hyprland's binds match the settings. Returns per-accelerator errors.
    pub fn apply(&self, s: &Settings) {
        self.unbind_all();
        // Shortcuts carried over from Windows (or picked before) whose action Linux can't run.
        let mut errors: Vec<(String, String)> = s
            .keybinds
            .iter()
            .filter(|b| !ACTIONS.contains(&b.action.as_str()))
            .map(|b| (b.accel.clone(), "This action isn't available on Linux yet. Pick another one.".to_string()))
            .collect();
        if *self.suspended.lock() {
            *self.errors.lock() = errors;
            return;
        }
        if !available() {
            for (accel, args) in wanted(s) {
                errors.push((accel, format!("Glint can only set shortcuts itself on Hyprland. Bind this key to \"glint {args}\" in your desktop's keyboard settings.")));
            }
            *self.errors.lock() = errors;
            return;
        }
        let taken = existing();
        let tag = tag();
        let mut bound = Vec::new();
        for (accel, args) in wanted(s) {
            let Some((keys, mask, key)) = to_hypr(&accel) else {
                errors.push((accel.clone(), format!("Hyprland can't bind {accel}. Pick another key.")));
                continue;
            };
            if bound.contains(&keys) {
                continue;
            }
            match taken.iter().find(|(m, k, _)| *m == mask && *k == key.to_lowercase()) {
                // Left behind by an earlier run of this Glint: replace it.
                Some((_, _, d)) if *d == tag => {
                    let _ = eval(&format!("hl.unbind({})", lua_str(&keys)));
                }
                Some(_) => {
                    errors.push((accel.clone(), format!("{accel} is already used by a Hyprland key bind.")));
                    continue;
                }
                None => {}
            }
            let code = format!(
                "hl.bind({}, hl.dsp.exec_cmd({}), {{ description = {} }})",
                lua_str(&keys),
                lua_str(&command(&args)),
                lua_str(&tag)
            );
            match eval(&code) {
                Ok(()) => bound.push(keys),
                Err(e) => errors.push((accel.clone(), format!("Hyprland refused {accel}: {e}"))),
            }
        }
        log::info!("hyprland binds: {}", bound.join(", "));
        *self.bound.lock() = bound;
        *self.errors.lock() = errors;
    }

    pub fn error_for(&self, accel: &str) -> Option<String> {
        self.errors.lock().iter().find(|(a, _)| a.eq_ignore_ascii_case(accel)).map(|(_, e)| e.clone())
    }

    /// Lifts the binds while the user presses a new shortcut in Settings.
    pub fn suspend(&self, app: &AppHandle, on: bool) {
        if std::mem::replace(&mut *self.suspended.lock(), on) == on {
            return;
        }
        if on {
            self.unbind_all();
        } else {
            // A key recorded meanwhile was saved while binds were lifted: report its real status now.
            self.apply(&app.state::<SettingsStore>().get());
            let _ = app.emit("hotkey", crate::hotkey_status(app));
        }
    }

    pub fn shutdown(&self) {
        self.unbind_all();
    }
}

/// Binds the shortcuts now and again whenever Hyprland reloads its config.
pub fn start(app: AppHandle) {
    let a = app.clone();
    std::thread::spawn(move || {
        a.state::<Hotkeys>().apply(&a.state::<SettingsStore>().get());
        let _ = a.emit("hotkey", crate::hotkey_status(&a));
    });
    let Some(dir) = hyprland() else { return };
    let _ = std::thread::Builder::new().name("hypr-events".into()).spawn(move || loop {
        if let Ok(s) = UnixStream::connect(dir.join(".socket2.sock")) {
            for line in BufReader::new(s).lines() {
                let Ok(line) = line else { break };
                if line.starts_with("configreloaded>>") {
                    // The reload dropped our binds (and may have added one on the same key).
                    let hk = app.state::<Hotkeys>();
                    hk.bound.lock().clear();
                    std::thread::sleep(Duration::from_millis(300));
                    hk.apply(&app.state::<SettingsStore>().get());
                    let _ = app.emit("hotkey", crate::hotkey_status(&app));
                }
            }
        }
        std::thread::sleep(Duration::from_secs(5));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accelerators() {
        assert_eq!(to_hypr("F8"), Some(("F8".into(), 0, "F8".into())));
        assert_eq!(to_hypr("Ctrl+Alt+Shift+F11"), Some(("CTRL + ALT + SHIFT + F11".into(), 13, "F11".into())));
        assert_eq!(to_hypr("Super+a").map(|t| t.0), Some("SUPER + A".into()));
        assert_eq!(to_hypr("Alt+PageUp").map(|t| t.0), Some("ALT + Prior".into()));
        assert_eq!(to_hypr("Ctrl+Numpad5").map(|t| t.0), Some("CTRL + KP_5".into()));
        assert_eq!(to_hypr("Ctrl+Backquote").map(|t| t.0), Some("CTRL + grave".into()));
        assert_eq!(to_hypr("Ctrl+Shift"), None);
        assert_eq!(to_hypr("Ctrl+Fn"), None);
    }

    #[test]
    fn lua_quoting() {
        assert_eq!(lua_str(r#"a "b" \c"#), r#""a \"b\" \\c""#);
    }
}
