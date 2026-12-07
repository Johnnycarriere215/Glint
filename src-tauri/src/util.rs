//! Small platform helpers: QPC clock, known folders, the FFmpeg Job Object,
//! windowless process spawning and file-name utilities.

use std::ffi::c_void;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::OnceLock;
use std::time::Duration;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Registry::{RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::Shell::{
    FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_RoamingAppData, SHGetKnownFolderPath,
    KF_FLAG_DEFAULT,
};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ---------------------------------------------------------------- clock

fn qpc_freq() -> i64 {
    static FREQ: OnceLock<i64> = OnceLock::new();
    *FREQ.get_or_init(|| {
        let mut f = 0i64;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut f);
        }
        f.max(1)
    })
}

/// The QPC clock in 100 ns units. This is the same timeline WASAPI uses for
/// packet timestamps and that FFmpeg's `av_gettime_relative` is built on.
pub fn qpc_now_100ns() -> i64 {
    let mut c = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut c);
    }
    ((c as i128 * 10_000_000) / qpc_freq() as i128) as i64
}

// ---------------------------------------------------------------- folders

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }
}

/// The real Downloads folder (honours folder redirection / moved Downloads).
pub fn downloads_dir() -> PathBuf {
    known_folder(&FOLDERID_Downloads).unwrap_or_else(|| {
        PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into())).join("Downloads")
    })
}

/// A separate test profile (`GLINT_PROFILE=name`): its own settings, buffer,
/// logs and WebView2 data, no single-instance lock and no autostart, so a dev
/// build can run next to the installed Glint without touching it.
pub fn profile() -> Option<String> {
    std::env::var("GLINT_PROFILE")
        .ok()
        .map(|p| p.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
        .filter(|p| !p.is_empty())
}

fn app_dir_name() -> String {
    match profile() {
        Some(p) => format!("Glint-{p}"),
        None => "Glint".into(),
    }
}

/// `%APPDATA%\Glint` (settings, library index).
pub fn roaming_dir() -> PathBuf {
    let base = known_folder(&FOLDERID_RoamingAppData)
        .unwrap_or_else(|| PathBuf::from(std::env::var("APPDATA").unwrap_or_default()));
    base.join(app_dir_name())
}

/// `%LOCALAPPDATA%\Glint` (buffer, thumbs, logs, tmp).
pub fn local_dir() -> PathBuf {
    let base = known_folder(&FOLDERID_LocalAppData)
        .unwrap_or_else(|| PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()));
    base.join(app_dir_name())
}

pub fn buffer_dir() -> PathBuf {
    local_dir().join("buffer")
}
pub fn thumbs_dir() -> PathBuf {
    local_dir().join("thumbs")
}
pub fn logs_dir() -> PathBuf {
    local_dir().join("logs")
}
pub fn tmp_dir() -> PathBuf {
    local_dir().join("tmp")
}

// ---------------------------------------------------------------- job object

struct Job(HANDLE);
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

fn job() -> Option<&'static Job> {
    static JOB: OnceLock<Option<Job>> = OnceLock::new();
    JOB.get_or_init(|| unsafe {
        let h = CreateJobObjectW(None, PCWSTR::null()).ok()?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            h,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
        .is_err()
        {
            let _ = CloseHandle(h);
            log::warn!("could not configure job object");
            return None;
        }
        // The handle is intentionally never closed: when Glint exits (or crashes)
        // the OS closes it and every FFmpeg in the job is killed.
        Some(Job(h))
    })
    .as_ref()
}

/// Spawns a process that dies with Glint (Job Object, kill-on-close) and never
/// shows a console window.
pub fn spawn_in_job(cmd: &mut Command) -> std::io::Result<Child> {
    cmd.creation_flags(CREATE_NO_WINDOW);
    let child = cmd.spawn()?;
    if let Some(job) = job() {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            if let Err(e) = AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle())) {
                log::warn!("AssignProcessToJobObject failed: {e}");
            }
        }
    }
    Ok(child)
}

pub fn kill_pid(pid: u32) {
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(h, 1);
            let _ = CloseHandle(h);
        }
    }
}

// ---------------------------------------------------------------- ffmpeg

/// True when this executable sits in a Cargo `target` folder (not installed).
pub fn running_from_build_dir() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().and_then(|d| d.parent()).map(|t| t.ends_with("target")))
        .unwrap_or(false)
}

pub fn ffmpeg_path() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let bundled = exe_dir.join("ffmpeg.exe");
    if bundled.exists() {
        return bundled;
    }
    // `tauri dev` fallback: the sidecar in src-tauri/binaries
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("binaries")
        .join("ffmpeg-x86_64-pc-windows-msvc.exe");
    if dev.exists() {
        return dev;
    }
    bundled
}

pub fn ffmpeg_command() -> Command {
    let mut c = Command::new(ffmpeg_path());
    c.stdin(Stdio::null());
    c
}

pub struct RunOutput {
    pub ok: bool,
    pub stderr: String,
    pub timed_out: bool,
}

/// Runs FFmpeg to completion (or until `timeout`), capturing stderr.
pub fn run_ffmpeg(args: &[String], timeout: Duration) -> std::io::Result<RunOutput> {
    let mut cmd = ffmpeg_command();
    cmd.args(args).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = spawn_in_job(&mut cmd)?;
    let pid = child.id();
    let mut stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = stderr.as_mut() {
            let mut buf = Vec::new();
            let _ = e.read_to_end(&mut buf);
            s = String::from_utf8_lossy(&buf).into_owned();
        }
        s
    });
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let st = child.wait();
        let _ = tx.send(st);
    });
    let (ok, timed_out) = match rx.recv_timeout(timeout) {
        Ok(Ok(st)) => (st.success(), false),
        Ok(Err(_)) => (false, false),
        Err(_) => {
            kill_pid(pid);
            let _ = rx.recv_timeout(Duration::from_secs(2));
            (false, true)
        }
    };
    let stderr = reader.join().unwrap_or_default();
    Ok(RunOutput { ok, stderr, timed_out })
}

pub fn last_lines(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

// ---------------------------------------------------------------- registry / OS

fn reg_dword(root: HKEY, key: &str, value: &str) -> Option<u32> {
    let k: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
    let v: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let mut data: u32 = 0;
    let mut size = 4u32;
    unsafe {
        let r = RegGetValueW(
            root,
            PCWSTR(k.as_ptr()),
            PCWSTR(v.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut c_void),
            Some(&mut size),
        );
        if r.is_ok() {
            Some(data)
        } else {
            None
        }
    }
}

fn reg_string(root: HKEY, key: &str, value: &str) -> Option<String> {
    let k: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
    let v: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let mut buf = vec![0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    unsafe {
        let r = RegGetValueW(
            root,
            PCWSTR(k.as_ptr()),
            PCWSTR(v.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        );
        if r.is_ok() {
            let len = (size as usize / 2).saturating_sub(1);
            Some(String::from_utf16_lossy(&buf[..len.min(buf.len())]))
        } else {
            None
        }
    }
}

pub fn windows_build() -> u32 {
    static B: OnceLock<u32> = OnceLock::new();
    *B.get_or_init(|| {
        reg_string(
            HKEY_LOCAL_MACHINE,
            "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion",
            "CurrentBuildNumber",
        )
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(19045)
    })
}

pub fn is_windows_11() -> bool {
    windows_build() >= 22000
}

/// Apps theme (AppsUseLightTheme): true when Windows apps use dark mode.
pub fn system_dark_mode() -> bool {
    reg_dword(
        HKEY_CURRENT_USER,
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "AppsUseLightTheme",
    )
    .map(|v| v == 0)
    .unwrap_or(true)
}

/// Taskbar theme (SystemUsesLightTheme): decides white vs dark tray glyph.
pub fn taskbar_is_light() -> bool {
    reg_dword(
        HKEY_CURRENT_USER,
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "SystemUsesLightTheme",
    )
    .map(|v| v == 1)
    .unwrap_or(false)
}

/// True while an exclusive-fullscreen D3D app owns the screen. Showing a
/// topmost window would knock it out of exclusive mode, so the toast is skipped.
pub fn exclusive_fullscreen_running() -> bool {
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
    unsafe {
        matches!(SHQueryUserNotificationState(), Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN)
    }
}

// ---------------------------------------------------------------- names

/// Replaces characters Windows does not allow in file names.
pub fn sanitize_file_stem(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if (c as u32) < 32 => ' ',
            c => c,
        })
        .collect();
    out = out.trim().trim_end_matches('.').trim().to_string();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if out.is_empty() || RESERVED.contains(&out.to_uppercase().as_str()) {
        out = format!("Glint {out}").trim().to_string();
    }
    if out.chars().count() > 180 {
        out = out.chars().take(180).collect();
    }
    out
}

/// `dir/stem.ext`, or `dir/stem (2).ext`, `(3)`… if taken (on disk or reserved).
pub fn unique_path(
    dir: &Path,
    stem: &str,
    ext: &str,
    taken: &dyn Fn(&Path) -> bool,
) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() && !taken(&first) {
        return first;
    }
    for n in 2..10_000 {
        let p = dir.join(format!("{stem} ({n}).{ext}"));
        if !p.exists() && !taken(&p) {
            return p;
        }
    }
    dir.join(format!("{stem} ({}).{ext}", qpc_now_100ns()))
}

pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase().replace('/', "\\")
        == b.to_string_lossy().to_lowercase().replace('/', "\\")
}

/// Puts a file on the clipboard the way Explorer's Copy does (CF_HDROP), so
/// Ctrl+V pastes the clip itself into Discord, a chat or a folder.
pub fn copy_file_to_clipboard(owner: windows::Win32::Foundation::HWND, path: &std::path::Path) -> Result<(), String> {
    copy_files_to_clipboard(owner, &[path.to_path_buf()])
}

/// Puts several files on the clipboard at once.
pub fn copy_files_to_clipboard(owner: windows::Win32::Foundation::HWND, paths: &[std::path::PathBuf]) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
    use windows::Win32::UI::Shell::DROPFILES;
    const CF_HDROP: u32 = 15;

    // DROPFILES header, then each wide path with its NUL, then one more NUL.
    // Backslashes only: some paste targets don't accept forward slashes.
    let mut wide: Vec<u16> = Vec::new();
    for path in paths {
        wide.extend(path.as_os_str().encode_wide().map(|c| if c == u16::from(b'/') { u16::from(b'\\') } else { c }));
        wide.push(0);
    }
    wide.push(0);
    let head = std::mem::size_of::<DROPFILES>();
    let bytes = head + wide.len() * 2;
    unsafe {
        let mem: HGLOBAL = GlobalAlloc(GHND, bytes).map_err(|e| e.to_string())?;
        let p = GlobalLock(mem) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(mem));
            return Err("Couldn't copy the clip".into());
        }
        let df = p as *mut DROPFILES;
        (*df).pFiles = head as u32;
        (*df).fWide = true.into();
        std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, p.add(head), wide.len() * 2);
        let _ = GlobalUnlock(mem);

        // Another app may hold the clipboard for a moment.
        let mut opened = false;
        for _ in 0..10 {
            if OpenClipboard(Some(owner)).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !opened {
            let _ = GlobalFree(Some(mem));
            return Err("The clipboard is busy. Try again.".into());
        }
        let _ = EmptyClipboard();
        let res = SetClipboardData(CF_HDROP, Some(HANDLE(mem.0)));
        let _ = CloseClipboard();
        match res {
            // The clipboard owns the memory now.
            Ok(_) => Ok(()),
            Err(e) => {
                let _ = GlobalFree(Some(mem));
                Err(format!("Couldn't copy the clip: {e}"))
            }
        }
    }
}

/// Free and total bytes on the drive holding `dir` (or its nearest existing parent).
pub fn disk_space(dir: &std::path::Path) -> Option<(u64, u64)> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut d = dir;
    while !d.exists() {
        d = d.parent()?;
    }
    let (mut free, mut total) = (0u64, 0u64);
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(d.as_os_str()), Some(&mut free), Some(&mut total), None) }.ok()?;
    Some((free, total))
}
