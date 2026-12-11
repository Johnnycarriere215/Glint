//! Glint's control socket. Wayland doesn't let apps grab global keys, so the
//! compositor binds the key and runs `glint --save`, which hands the command
//! to the running Glint over `$XDG_RUNTIME_DIR/glint.sock` and exits at once.
//!
//! Protocol: one line per connection (`save`, `save 15`, `show`, `library`, `open <path>`,
//! `pause`, `quit`), answered with `ok` or `error: …`.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

use tauri::AppHandle;

use crate::util;

/// The command a launch's arguments ask for, if any.
pub fn command_from_args(args: &[String]) -> Option<String> {
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--save" | "save" => {
                let secs = it.next().and_then(|s| s.parse::<u32>().ok());
                return Some(match secs {
                    Some(s) => format!("save {s}"),
                    None => "save".into(),
                });
            }
            "--show" => return Some("show".into()),
            "--library" => return Some("library".into()),
            "--toggle-pause" => return Some("pause".into()),
            "--toggle-mic" => return Some("mic".into()),
            "--toggle-stream" => return Some("stream".into()),
            "--toggle-webcam" => return Some("webcam".into()),
            "--toggle-record" => return Some("record".into()),
            "--pause-record" => return Some("recpause".into()),
            "--screenshot" => return Some("screenshot".into()),
            "--marker" => return Some("marker".into()),
            "--quit" => return Some("quit".into()),
            // `glint video.mkv` (a file manager's "Open with Glint").
            other if !other.starts_with("--") => {
                let p = other.strip_prefix("file://").and_then(crate::media::percent_decode).unwrap_or_else(|| other.to_string());
                let p = std::path::Path::new(&p);
                if p.is_file() {
                    let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                    return Some(format!("open {}", abs.display()));
                }
            }
            _ => {}
        }
    }
    None
}

/// Sends `cmd` to a running Glint. `Err` when none is listening.
pub fn send(cmd: &str) -> std::io::Result<String> {
    let mut s = UnixStream::connect(util::control_socket())?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    writeln!(s, "{cmd}")?;
    let mut reply = String::new();
    let _ = BufReader::new(s).read_line(&mut reply);
    Ok(reply.trim().to_string())
}

/// Listens for commands until Glint exits.
pub fn listen(app: AppHandle) {
    let path = util::control_socket();
    // A socket left by a crashed Glint: nobody answers it, so replace it.
    if UnixStream::connect(&path).is_err() {
        let _ = std::fs::remove_file(&path);
    }
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            log::error!("control socket {}: {e}", path.display());
            return;
        }
    };
    log::info!("control socket at {}", path.display());
    std::thread::Builder::new()
        .name("control".into())
        .spawn(move || {
            for conn in listener.incoming().flatten() {
                let mut line = String::new();
                let mut r = BufReader::new(&conn);
                if r.read_line(&mut line).is_err() {
                    continue;
                }
                let reply = handle(&app, line.trim());
                let _ = (&conn).write_all(format!("{reply}\n").as_bytes());
            }
        })
        .ok();
}

fn handle(app: &AppHandle, cmd: &str) -> String {
    let mut parts = cmd.split_whitespace();
    match parts.next().unwrap_or("") {
        "save" => {
            let secs = parts.next().and_then(|s| s.parse().ok());
            crate::clip::request_save_len(app, secs);
            "ok".into()
        }
        "show" => {
            let a = app.clone();
            let _ = app.run_on_main_thread(move || crate::window::show_main(&a));
            "ok".into()
        }
        "library" => {
            let a = app.clone();
            let _ = app.run_on_main_thread(move || {
                crate::window::show_main_at(&a, Some("library".into()));
            });
            "ok".into()
        }
        "pause" => {
            let a = app.clone();
            std::thread::spawn(move || crate::toggle_pause_with_notice(&a));
            "ok".into()
        }
        "mic" => {
            let a = app.clone();
            std::thread::spawn(move || crate::toggle_mic(&a));
            "ok".into()
        }
        "stream" => {
            let a = app.clone();
            std::thread::spawn(move || crate::stream::toggle(&a));
            "ok".into()
        }
        "webcam" => {
            let a = app.clone();
            std::thread::spawn(move || crate::toggle_webcam(&a));
            "ok".into()
        }
        "record" => {
            let a = app.clone();
            std::thread::spawn(move || {
                if let Err(e) = crate::longrec::toggle(&a) {
                    crate::toast::show_message(&a, "Couldn't start recording", &e);
                }
            });
            "ok".into()
        }
        "recpause" => {
            let a = app.clone();
            std::thread::spawn(move || {
                if let Err(e) = crate::longrec::toggle_pause(&a) {
                    crate::toast::show_message(&a, "Couldn't pause the recording", &e);
                }
            });
            "ok".into()
        }
        "marker" => {
            crate::markers::mark(app);
            "ok".into()
        }
        "screenshot" => {
            crate::screenshot::request(app);
            "ok".into()
        }
        "open" => {
            let path = cmd.strip_prefix("open").unwrap_or("").trim().to_string();
            let a = app.clone();
            let _ = app.run_on_main_thread(move || crate::window::show_main_at(&a, Some(format!("open:{path}"))));
            "ok".into()
        }
        "quit" => {
            log::info!("quit requested over the control socket");
            app.exit(0);
            "ok".into()
        }
        other => format!("error: unknown command {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::command_from_args;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_launch_flags() {
        assert_eq!(command_from_args(&a(&["glint", "--save"])).as_deref(), Some("save"));
        assert_eq!(command_from_args(&a(&["glint", "--save", "15"])).as_deref(), Some("save 15"));
        assert_eq!(command_from_args(&a(&["glint", "--toggle-mic"])).as_deref(), Some("mic"));
        assert_eq!(command_from_args(&a(&["glint", "--pause-record"])).as_deref(), Some("recpause"));
        assert_eq!(command_from_args(&a(&["glint", "--quit"])).as_deref(), Some("quit"));
        assert_eq!(command_from_args(&a(&["glint", "--autostart"])), None);
        assert_eq!(command_from_args(&a(&["glint", "/no/such/video.mp4"])), None);
        let here = std::env::current_dir().unwrap().join("Cargo.toml");
        assert_eq!(command_from_args(&a(&["glint", here.to_str().unwrap()])), Some(format!("open {}", here.display())));
    }
}
