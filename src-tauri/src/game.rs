//! Which game (or app) is in front when a clip is saved, so clips can be named
//! and filtered by it. Detection is a few Win32 calls on the foreground window.
//! [`foreground_game`] is the stricter check the play-time tracker polls: it
//! only counts things that look like games.
//!
//! Naming order: the install folder for Steam / Epic / GOG / Xbox games (the
//! exe name is often something like `Game-Win64-Shipping.exe`), then the exe's
//! product name or description, then a cleaned-up exe name. The desktop, the
//! taskbar and Glint itself give no name.

use std::path::Path;

use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId};

/// Processes that are Windows itself rather than something being played.
const IGNORED: [&str; 16] = [
    "explorer",
    "glint",
    "applicationframehost",
    "shellexperiencehost",
    "startmenuexperiencehost",
    "searchhost",
    "searchapp",
    "lockapp",
    "textinputhost",
    "dwm",
    "rundll32",
    "systemsettings",
    "taskmgr",
    "shellhost",
    "widgets",
    "msedgewebview2",
];

/// Folders whose next path part is the game's own folder.
const LIBRARIES: [&str; 6] = [
    "steamapps\\common\\",
    "epic games\\",
    "gog galaxy\\games\\",
    "gog games\\",
    "xboxgames\\",
    "riot games\\",
];

/// Apps that often run full screen but aren't games.
const NOT_GAMES: [&str; 34] = [
    "chrome", "msedge", "firefox", "brave", "opera", "opera_gx", "vivaldi", "arc", "vlc", "mpc-hc64", "mpc-hc",
    "mpc-be64", "potplayermini64", "mpv", "wmplayer", "microsoft.media.player", "video.ui", "photos", "powerpnt",
    "winword", "excel", "acrord32", "acrobat", "obs64", "discord", "spotify", "code", "devenv", "mstsc", "claude",
    "slack", "ms-teams", "zoom", "windowsterminal",
];

/// The game in the foreground, if what's in front looks like one: it lives in
/// a game library folder (Steam, Epic, …), or it fills its whole display and
/// isn't a browser, video player or other everyday app. Names are cached per
/// exe, so polling this costs a few Win32 calls.
pub fn foreground_game() -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static NAMES: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || is_desktop(hwnd) {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let path = process_path(pid)?;
        let stem = Path::new(&path).file_stem()?.to_string_lossy().to_lowercase();
        if IGNORED.contains(&stem.as_str()) || NOT_GAMES.contains(&stem.as_str()) {
            return None;
        }
        if library_folder(&path).is_none() && !fills_display(hwnd) {
            return None;
        }
        let names = NAMES.get_or_init(Default::default);
        if let Some(n) = names.lock().ok()?.get(&path) {
            return n.clone();
        }
        let n = name_for(&path);
        if let Ok(mut m) = names.lock() {
            m.insert(path, n.clone());
        }
        n
    }
}

/// The window covers its whole monitor (borderless or exclusive full screen).
unsafe fn fills_display(hwnd: HWND) -> bool {
    let mut r = Default::default();
    if GetWindowRect(hwnd, &mut r).is_err() {
        return false;
    }
    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(mon, &mut mi).as_bool() {
        return false;
    }
    let m = mi.rcMonitor;
    r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
}

/// Name of the game or app in the foreground, if it's one worth naming.
pub fn foreground() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || is_desktop(hwnd) {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let path = process_path(pid)?;
        name_for(&path)
    }
}

unsafe fn is_desktop(hwnd: HWND) -> bool {
    let mut buf = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut buf) as usize;
    let class = String::from_utf16_lossy(&buf[..n]);
    matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

unsafe fn process_path(pid: u32) -> Option<String> {
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
    let _ = CloseHandle(h);
    ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

/// Picks a display name for the exe at `path`.
pub fn name_for(path: &str) -> Option<String> {
    let p = Path::new(path);
    let stem = p.file_stem()?.to_string_lossy().to_string();
    if IGNORED.contains(&stem.to_lowercase().as_str()) {
        return None;
    }
    let name = library_folder(path)
        .or_else(|| version_string(path, "ProductName").filter(|n| !generic(n)))
        .or_else(|| version_string(path, "FileDescription").filter(|n| !generic(n)))
        .unwrap_or_else(|| clean_exe(&stem));
    let name = tidy(&name);
    (!name.is_empty()).then_some(name)
}

/// `…\steamapps\common\Apex Legends\r5apex.exe` → "Apex Legends".
fn library_folder(path: &str) -> Option<String> {
    let lower = path.to_lowercase();
    for lib in LIBRARIES {
        if let Some(i) = lower.find(lib) {
            let rest = &path[i + lib.len()..];
            let folder = rest.split('\\').next()?;
            if !folder.is_empty() && rest.contains('\\') {
                return Some(folder.to_string());
            }
        }
    }
    None
}

/// Version-resource names that say nothing about the game.
fn generic(n: &str) -> bool {
    let l = n.trim().to_lowercase();
    l.is_empty()
        || l.len() > 60
        || l.contains("unreal engine")
        || l.contains("unity")
        || l == "bootstrapper"
        || l == "launcher"
        || l == "game"
        || l.starts_with("microsoft® windows®")
}

/// `VALORANT-Win64-Shipping` → "VALORANT"; `cs2` stays `cs2`.
fn clean_exe(stem: &str) -> String {
    let mut s = stem.to_string();
    for suf in ["-Win64-Shipping", "-WinGDK-Shipping", "-Shipping", "_x64", "-x64", "_dx12", "_dx11", "64"] {
        if s.len() > suf.len() + 1 && s.to_lowercase().ends_with(&suf.to_lowercase()) {
            s.truncate(s.len() - suf.len());
            break;
        }
    }
    s
}

/// Drops ™/® marks and characters that can't go in a file name.
fn tidy(n: &str) -> String {
    let s: String = n
        .chars()
        .filter(|c| !matches!(c, '™' | '®' | '©'))
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { ' ' } else { c })
        .collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(48).collect::<String>().trim().to_string()
}

fn version_string(path: &str, key: &str) -> Option<String> {
    unsafe {
        let file = HSTRING::from(path);
        let size = GetFileVersionInfoSizeW(PCWSTR(file.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(file.as_ptr()), None, size, data.as_mut_ptr() as *mut _).ok()?;
        // First language/codepage pair.
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let q = HSTRING::from("\\VarFileInfo\\Translation");
        let mut lang = String::from("040904b0");
        if VerQueryValueW(data.as_ptr() as *const _, PCWSTR(q.as_ptr()), &mut ptr, &mut len).as_bool() && len >= 4 {
            let pair = std::slice::from_raw_parts(ptr as *const u16, 2);
            lang = format!("{:04x}{:04x}", pair[0], pair[1]);
        }
        for l in [lang.as_str(), "040904b0", "040904e4"] {
            let q = HSTRING::from(format!("\\StringFileInfo\\{l}\\{key}"));
            if VerQueryValueW(data.as_ptr() as *const _, PCWSTR(q.as_ptr()), &mut ptr, &mut len).as_bool() && len > 1 {
                let s = std::slice::from_raw_parts(ptr as *const u16, len as usize);
                let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
                let v = String::from_utf16_lossy(&s[..end]).trim().to_string();
                if !v.is_empty() {
                    return Some(v);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_paths() {
        assert_eq!(
            library_folder(r"D:\SteamLibrary\steamapps\common\Apex Legends\r5apex.exe").as_deref(),
            Some("Apex Legends")
        );
        assert_eq!(
            library_folder(r"C:\Program Files\Epic Games\Fortnite\FortniteGame\Binaries\Win64\x.exe").as_deref(),
            Some("Fortnite")
        );
        assert_eq!(library_folder(r"C:\Games\foo.exe"), None);
        assert_eq!(clean_exe("VALORANT-Win64-Shipping"), "VALORANT");
        assert_eq!(clean_exe("cs2"), "cs2");
        assert_eq!(tidy("Halo™: Infinite"), "Halo Infinite");
        assert_eq!(name_for(r"C:\Windows\explorer.exe"), None);
    }
}
