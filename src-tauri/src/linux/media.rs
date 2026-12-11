//! Streams clips to the Player over loopback HTTP.
//!
//! WebKitGTK's media player can't stream reliably from Tauri's `asset://`
//! protocol (the first full request fails and playback is refused), and a
//! custom scheme would have to hold the whole file in memory. libsoup handles
//! HTTP media perfectly, so the Player gets `http://127.0.0.1:<port>/<token>/<path>`.
//!
//! This is not a network service: it listens on 127.0.0.1 only, on a random
//! port, behind a random per-run token, answers GET/HEAD for Glint clips only
//! (same check as every clip command), and reads files in ranges from disk.

use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use tauri::AppHandle;

static BASE: OnceLock<String> = OnceLock::new();

/// `http://127.0.0.1:<port>/<token>/`, once the server runs.
pub fn base() -> Option<String> {
    BASE.get().cloned()
}

fn token() -> String {
    let mut b = [0u8; 16];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        let t = crate::util::qpc_now_100ns() as u128 ^ ((std::process::id() as u128) << 64);
        b = t.to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn start(app: AppHandle) {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(e) => {
            log::error!("media server: {e}");
            return;
        }
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let tok = token();
    let _ = BASE.set(format!("http://127.0.0.1:{port}/{tok}/"));
    log::info!("media server on 127.0.0.1:{port}");
    std::thread::Builder::new()
        .name("media".into())
        .spawn(move || {
            for conn in listener.incoming().flatten() {
                let app = app.clone();
                let tok = tok.clone();
                std::thread::spawn(move || {
                    if let Err(e) = serve(&app, &tok, conn) {
                        log::debug!("media: {e}");
                    }
                });
            }
        })
        .ok();
}

pub(crate) fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            out.push(u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `bytes=a-b`, `bytes=a-`, `bytes=-n` → inclusive (start, end) within `len`.
fn parse_range(h: &str, len: u64) -> Option<(u64, u64)> {
    let r = h.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = r.split_once('-')?;
    let (start, end) = match (a.trim(), b.trim()) {
        ("", n) => {
            let n: u64 = n.parse().ok()?;
            (len.saturating_sub(n), len.checked_sub(1)?)
        }
        (a, "") => (a.parse().ok()?, len.checked_sub(1)?),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.min(len.checked_sub(1)?)),
    };
    (start <= end && end < len).then_some((start, end))
}

fn status(conn: &mut TcpStream, code: &str) -> std::io::Result<()> {
    write!(conn, "HTTP/1.1 {code}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

fn serve(app: &AppHandle, tok: &str, mut conn: TcpStream) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(conn.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    let mut range = None;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("range") {
                range = Some(v.trim().to_string());
            }
        }
    }
    if method != "GET" && method != "HEAD" {
        return status(&mut conn, "405 Method Not Allowed");
    }
    let Some(rest) = target.strip_prefix('/').and_then(|t| t.strip_prefix(tok)).and_then(|t| t.strip_prefix('/')) else {
        return status(&mut conn, "404 Not Found");
    };
    let Some(path) = percent_decode(rest.split('?').next().unwrap_or("")) else {
        return status(&mut conn, "400 Bad Request");
    };
    let path = match crate::ensure_clip(app, &path) {
        Ok(p) => p,
        Err(_) => return status(&mut conn, "404 Not Found"),
    };
    send_file(&mut conn, &path, method == "HEAD", range.as_deref())
}

fn send_file(conn: &mut TcpStream, path: &PathBuf, head_only: bool, range: Option<&str>) -> std::io::Result<()> {
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return status(conn, "404 Not Found"),
    };
    let len = f.metadata()?.len();
    let (code, start, end) = match range {
        Some(r) => match parse_range(r, len) {
            Some((s, e)) => ("206 Partial Content", s, e),
            None => {
                return write!(conn, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        },
        None => ("200 OK", 0, len.saturating_sub(1)),
    };
    let n = if len == 0 { 0 } else { end - start + 1 };
    let mut head = format!(
        "HTTP/1.1 {code}\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: {n}\r\nCache-Control: no-store\r\nConnection: close\r\n"
    );
    if code.starts_with("206") {
        head.push_str(&format!("Content-Range: bytes {start}-{end}/{len}\r\n"));
    }
    head.push_str("\r\n");
    conn.write_all(head.as_bytes())?;
    if head_only || n == 0 {
        return Ok(());
    }
    f.seek(SeekFrom::Start(start))?;
    // The player cancels and re-requests freely: a closed socket just ends this.
    std::io::copy(&mut f.take(n), conn)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_range("bytes=900-", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=0-5000", 1000), Some((0, 999)));
        assert_eq!(parse_range("bytes=1000-", 1000), None);
        assert_eq!(parse_range("items=0-1", 1000), None);
    }

    #[test]
    fn decodes_paths() {
        assert_eq!(percent_decode("%2Fhome%2Fa%20b.mp4").as_deref(), Some("/home/a b.mp4"));
        assert_eq!(percent_decode("%zz"), None);
    }
}
