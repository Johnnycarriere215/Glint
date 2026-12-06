//! The layout editor: an OBS-style preview window. It shows a live, scaled-down
//! picture of the recorded display with the camera drawn on top where it will
//! be recorded, and lets the camera be moved and sized there.
//!
//! The screen picture comes from a small FFmpeg (ddagrab → JPEG frames on
//! stdout) that runs only while the editor is open. The editor window is
//! excluded from screen capture, so it never shows up in its own preview (no
//! hall of mirrors) or in the recording.

use std::io::Read;
use std::process::Stdio;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::recorder::monitors;
use crate::settings::SettingsStore;
use crate::{util, window};

const LABEL: &str = "layout";
/// Preview frames per second and width (pixels); enough to see what's on
/// screen while placing the camera, cheap enough to run next to a game.
const PREVIEW_FPS: u32 = 24;
const PREVIEW_W: u32 = 1280;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LayoutInfo {
    /// The recorded display, in physical pixels.
    pub width: u32,
    pub height: u32,
    pub name: String,
}

#[derive(Default)]
struct Inner {
    pid: Option<u32>,
    gen: u64,
    /// Latest JPEG frame of the screen.
    jpeg: Vec<u8>,
    info: Option<LayoutInfo>,
}

/// The editor's screen preview (managed state).
#[derive(Default, Clone)]
pub struct ScreenPreview(Arc<Mutex<Inner>>);

impl ScreenPreview {
    fn start(&self, mon: &monitors::MonitorInfo) {
        self.stop();
        let gen = {
            let mut g = self.0.lock();
            g.gen += 1;
            g.info = Some(LayoutInfo { width: mon.width, height: mon.height, name: mon.name.clone() });
            g.gen
        };
        let w = PREVIEW_W.min(mon.width) & !1;
        let args: Vec<String> = vec![
            "-hide_banner".into(),
            "-nostats".into(),
            "-loglevel".into(),
            "error".into(),
            "-init_hw_device".into(),
            format!("d3d11va=pv:{}", mon.adapter_idx),
            "-filter_hw_device".into(),
            "pv".into(),
            "-filter_complex".into(),
            format!(
                "ddagrab=output_idx={}:framerate={PREVIEW_FPS}:draw_mouse=1,hwdownload,format=bgra,scale={w}:-2:flags=bilinear",
                mon.output_idx
            ),
            "-f".into(),
            "image2pipe".into(),
            "-c:v".into(),
            "mjpeg".into(),
            "-q:v".into(),
            "5".into(),
            "pipe:1".into(),
        ];
        let mut cmd = util::ffmpeg_command();
        cmd.args(&args).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = match util::spawn_in_job(&mut cmd) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("screen preview: could not start FFmpeg: {e}");
                return;
            }
        };
        self.0.lock().pid = Some(child.id());
        let me = self.clone();
        std::thread::Builder::new()
            .name("screen-preview".into())
            .spawn(move || {
                let mut out = child.stdout.take().unwrap();
                let mut buf: Vec<u8> = Vec::with_capacity(512 * 1024);
                let mut chunk = vec![0u8; 64 * 1024];
                while let Ok(n) = out.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    // Frames are back to back: SOI (FF D8) … EOI (FF D9). Inside
                    // the data FF is always followed by 00 or a marker, so the
                    // first FF D9 ends the frame.
                    while let Some(end) = find_eoi(&buf) {
                        let frame: Vec<u8> = buf.drain(..end).collect();
                        let mut g = me.0.lock();
                        if g.gen != gen {
                            return;
                        }
                        g.jpeg = frame;
                    }
                    if buf.len() > 8 * 1024 * 1024 {
                        buf.clear(); // never let a broken stream grow memory
                    }
                }
                let _ = child.wait();
            })
            .ok();
    }

    fn stop(&self) {
        let mut g = self.0.lock();
        g.gen += 1;
        if let Some(pid) = g.pid.take() {
            util::kill_pid(pid);
        }
        g.jpeg = Vec::new();
    }

    pub fn frame(&self) -> Vec<u8> {
        self.0.lock().jpeg.clone()
    }

    pub fn info(&self) -> Option<LayoutInfo> {
        self.0.lock().info.clone()
    }
}

/// Index just past the first JPEG end-of-image marker.
fn find_eoi(b: &[u8]) -> Option<usize> {
    b.windows(2).position(|w| w == [0xFF, 0xD9]).map(|i| i + 2)
}

pub fn open(app: &AppHandle) -> Result<(), String> {
    let wanted = app.state::<SettingsStore>().get().monitor;
    let (_, mons) = monitors::enumerate();
    let mon = monitors::resolve(&mons, &wanted).ok_or("No display found")?.clone();

    let win = match app.get_webview_window(LABEL) {
        Some(w) => w,
        None => {
            let w = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("layout.html".into()))
                .title("Arrange recording")
                .inner_size(1280.0, 800.0)
                .min_inner_size(860.0, 560.0)
                .center()
                .decorations(false)
                .transparent(true)
                .shadow(true)
                .resizable(true)
                .visible(false)
                .drag_and_drop(false)
                .build()
                .map_err(|e| e.to_string())?;
            let a2 = app.clone();
            w.on_window_event(move |e| {
                if let WindowEvent::Destroyed = e {
                    a2.state::<ScreenPreview>().stop();
                }
            });
            w
        }
    };
    window::apply_glass(&win, true);
    window::set_window_icons(&win);
    exclude_from_capture(&win);
    app.state::<ScreenPreview>().start(&mon);
    window::hide_main(app);
    let _ = win.show();
    let _ = win.set_focus();
    log::info!("layout editor open for {} ({}x{})", mon.id, mon.width, mon.height);
    Ok(())
}

pub fn close(app: &AppHandle) {
    app.state::<ScreenPreview>().stop();
    if let Some(w) = app.get_webview_window(LABEL) {
        // Destroyed rather than hidden: it's opened rarely, and a live WebView
        // costs ~30 MB.
        let _ = w.destroy();
    }
    window::show_main(app);
}

/// Keeps the window out of screen capture (Windows 10 2004+): it's invisible
/// to Desktop Duplication, so neither the preview nor the recording shows it.
fn exclude_from_capture(win: &tauri::WebviewWindow) {
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE};
    if let Ok(h) = win.hwnd() {
        unsafe {
            if let Err(e) = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE) {
                log::warn!("couldn't exclude the layout editor from capture: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_jpeg_frames() {
        let b = [0xFF, 0xD8, 1, 0xFF, 0x00, 2, 0xFF, 0xD9, 0xFF, 0xD8, 3];
        assert_eq!(find_eoi(&b), Some(8));
        assert_eq!(find_eoi(&b[8..]), None);
    }
}
