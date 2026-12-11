//! Linux counterparts of the Windows `util.rs` helpers: XDG folders, child
//! processes that die with Glint, FFmpeg runs and file-name utilities.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------- folders

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

/// A user folder from `~/.config/user-dirs.dirs` (`XDG_VIDEOS_DIR` and so on).
fn user_dir(key: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(xdg("XDG_CONFIG_HOME", ".config").join("user-dirs.dirs")).ok()?;
    let line = text.lines().find(|l| l.trim_start().starts_with(&format!("{key}=")))?;
    let v = line.split_once('=')?.1.trim().trim_matches('"');
    let p = v.replace("$HOME", &home().to_string_lossy());
    let p = PathBuf::from(p);
    (p.is_absolute() && p != home()).then_some(p)
}

/// The default clips folder: `~/Videos/Glint` (the Windows build uses Downloads).
pub fn downloads_dir() -> PathBuf {
    user_dir("XDG_VIDEOS_DIR").unwrap_or_else(|| home().join("Videos")).join("Glint")
}

/// A separate test profile (`GLINT_PROFILE=name`): its own settings, buffer,
/// logs and control socket, so a dev build can run next to the installed Glint.
pub fn profile() -> Option<String> {
    std::env::var("GLINT_PROFILE")
        .ok()
        .map(|p| p.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
        .filter(|p| !p.is_empty())
}

fn app_dir_name() -> String {
    match profile() {
        Some(p) => format!("glint-{p}"),
        None => "glint".into(),
    }
}

/// `~/.config/glint` (settings, library index).
pub fn roaming_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join(app_dir_name())
}

/// `~/.local/share/glint` (thumbs, logs, tmp).
pub fn local_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join(app_dir_name())
}

/// Where gpu-screen-recorder drops a replay before Glint names and moves it.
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

/// `$XDG_RUNTIME_DIR` (per-user, tmpfs), for the control sockets.
pub fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

/// Glint's own control socket (`glint --save` talks to it).
pub fn control_socket() -> PathBuf {
    runtime_dir().join(format!("{}.sock", app_dir_name()))
}

/// gpu-screen-recorder's IPC socket.
pub fn gsr_socket() -> PathBuf {
    runtime_dir().join(format!("{}-gsr.sock", app_dir_name()))
}

/// The recording's gpu-screen-recorder socket (`longrec.rs`).
pub fn recording_socket() -> PathBuf {
    runtime_dir().join(format!("{}-rec.sock", app_dir_name()))
}

// ---------------------------------------------------------------- processes

/// Spawns a child that gets SIGTERM if Glint dies (the Linux stand-in for the
/// Windows Job Object). Call it from a thread that lives as long as the child:
/// the kernel ties the signal to the spawning thread.
pub fn spawn_in_job(cmd: &mut Command) -> std::io::Result<Child> {
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    cmd.spawn()
}

pub fn signal_pid(pid: u32, sig: i32) {
    unsafe {
        libc::kill(pid as i32, sig);
    }
}

pub fn kill_pid(pid: u32) {
    signal_pid(pid, libc::SIGKILL);
}

/// True when this executable sits in a Cargo `target` folder (not installed).
pub fn running_from_build_dir() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().and_then(|d| d.parent()).map(|t| t.ends_with("target")))
        .unwrap_or(false)
}

/// FFmpeg comes from the system on Linux (`pacman -S ffmpeg`).
pub fn ffmpeg_path() -> PathBuf {
    PathBuf::from("ffmpeg")
}

/// FFmpeg for Glint's own jobs (saving, thumbnails, exports): low CPU and disk
/// priority, so a game in the foreground never waits for it.
pub fn ffmpeg_command() -> Command {
    let mut c = Command::new(ffmpeg_path());
    c.stdin(Stdio::null());
    background_priority(&mut c);
    c
}

/// Runs the child at nice 10 with "idle" I/O priority.
pub fn background_priority(c: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: only async-signal-safe syscalls between fork and exec.
    unsafe {
        c.pre_exec(|| {
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            // ioprio_set(IOPRIO_WHO_PROCESS, self, IOPRIO_CLASS_IDLE << 13)
            libc::syscall(libc::SYS_ioprio_set, 1, 0, 3 << 13);
            Ok(())
        });
    }
}

pub struct RunOutput {
    pub ok: bool,
    pub stderr: String,
    #[allow(dead_code)]
    pub timed_out: bool,
}

/// Runs FFmpeg to completion (or until `timeout`), capturing stderr.
pub fn run_ffmpeg(args: &[String], timeout: Duration) -> std::io::Result<RunOutput> {
    let mut cmd = ffmpeg_command();
    cmd.args(args).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let pid = child.id();
    let mut stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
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

/// Runs a small helper (`hyprctl`, `notify-send`…) and returns its stdout.
pub fn output_of(program: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Starts a helper and forgets it (reaped on a thread so no zombie is left).
pub fn spawn_detached(program: &str, args: &[String]) {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    match cmd.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => log::debug!("{program}: {e}"),
    }
}

// ---------------------------------------------------------------- OS

/// The desktop's colour scheme (GNOME/GTK portal setting), dark when unknown.
pub fn system_dark_mode() -> bool {
    match output_of("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"]) {
        Some(s) if s.contains("light") => false,
        Some(s) if s.contains("dark") => true,
        _ => !std::env::var("GTK_THEME").map(|t| !t.to_lowercase().contains("dark")).unwrap_or(false),
    }
}

/// Free and total bytes on the filesystem holding `dir` (or its nearest existing parent).
pub fn disk_space(dir: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let mut d = dir;
    while !d.exists() {
        d = d.parent()?;
    }
    let c = std::ffi::CString::new(d.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let bs = st.f_frsize as u64;
    Some((st.f_bavail as u64 * bs, st.f_blocks as u64 * bs))
}

/// Puts files on the Wayland clipboard as a file list, so pasting into a chat
/// or a file manager pastes the clip itself.
pub fn copy_files_to_clipboard(paths: &[PathBuf]) -> Result<(), String> {
    use std::io::Write;
    let list: String = paths.iter().map(|p| format!("file://{}\r\n", uri_path(p))).collect();
    let mut child = Command::new("wl-copy")
        .args(["--type", "text/uri-list"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Couldn't copy (is wl-clipboard installed?): {e}"))?;
    child.stdin.take().ok_or("Couldn't copy")?.write_all(list.as_bytes()).map_err(|e| e.to_string())?;
    // wl-copy forks to serve the clipboard; the parent exits right away.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn uri_path(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut s = String::new();
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

// ---------------------------------------------------------------- names

/// Monotonic-enough tie breaker for file names.
pub fn qpc_now_100ns() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| (d.as_nanos() / 100) as i64).unwrap_or(0)
}

/// Replaces characters that break file names (kept identical to Windows so
/// clips are named the same everywhere).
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
    if out.is_empty() {
        out = "Glint".into();
    }
    if out.chars().count() > 180 {
        out = out.chars().take(180).collect();
    }
    out
}

/// `dir/stem.ext`, or `dir/stem (2).ext`, `(3)`… if taken (on disk or reserved).
pub fn unique_path(dir: &Path, stem: &str, ext: &str, taken: &dyn Fn(&Path) -> bool) -> PathBuf {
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

/// Paths are case-sensitive on Linux: compare them as they are.
pub fn same_path(a: &Path, b: &Path) -> bool {
    a == b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_escapes_spaces() {
        assert_eq!(uri_path(Path::new("/a b/c(2).mp4")), "/a%20b/c%282%29.mp4");
    }

    #[test]
    fn stems_are_cleaned() {
        assert_eq!(sanitize_file_stem("a/b: c"), "a-b- c");
        assert_eq!(sanitize_file_stem("  "), "Glint");
    }
}
