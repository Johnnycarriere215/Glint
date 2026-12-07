//! Crosshair overlay: a small click-through window in the middle of the
//! recorded display, for games that don't have a crosshair (or a good one).
//!
//! It's a native layered window, not a WebView: a few kilobytes of pixels
//! drawn once, so it costs next to nothing. It never takes focus or clicks,
//! stays on top (re-asserted every two seconds, as games like to claim the
//! top), and is excluded from screen capture, so it never shows up in clips,
//! recordings or streams. Windows can't draw over exclusive-fullscreen games;
//! borderless and windowed games work.

use std::sync::Mutex;

use tauri::{AppHandle, Manager};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer, PostMessageW,
    PostQuitMessage, RegisterClassW, SetTimer, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
    TranslateMessage, UpdateLayeredWindow, HWND_TOPMOST, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WDA_EXCLUDEFROMCAPTURE, WM_CLOSE, WM_DESTROY, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::recorder::monitors;
use crate::settings::{Settings, SettingsStore};

/// The open overlay window (as an integer: HWND isn't Send).
static WINDOW: Mutex<Option<isize>> = Mutex::new(None);

/// What to draw; taken from the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub style: String,
    /// 0xRRGGBB
    pub rgb: u32,
    pub size: u32,
    pub thickness: u32,
    pub gap: u32,
    pub outline: bool,
}

impl Look {
    pub fn from(s: &Settings) -> Self {
        let rgb = u32::from_str_radix(s.crosshair_color.trim_start_matches('#'), 16).unwrap_or(0x00FF66);
        Look {
            style: s.crosshair_style.clone(),
            rgb,
            size: s.crosshair_size,
            thickness: s.crosshair_thickness,
            gap: s.crosshair_gap,
            outline: s.crosshair_outline,
        }
    }
}

/// Shows the crosshair, hides it, or redraws it to match the settings.
pub fn apply(app: &AppHandle) {
    hide();
    let s = app.state::<SettingsStore>().get();
    if !s.crosshair {
        return;
    }
    let (_, mons) = monitors::enumerate();
    let Some(mon) = monitors::resolve(&mons, &s.monitor).cloned() else { return };
    let look = Look::from(&s);
    let (side, pixels) = draw(&look);
    let x = mon.x + (mon.width as i32 - side as i32) / 2;
    let y = mon.y + (mon.height as i32 - side as i32) / 2;
    let _ = std::thread::Builder::new().name("crosshair".into()).spawn(move || unsafe { run(x, y, side, &pixels) });
}

/// The crosshair shortcut: turn it on or off (a saved setting).
pub fn toggle(app: &AppHandle) {
    let on = !app.state::<SettingsStore>().get().crosshair;
    let _ = crate::update_settings(app.clone(), serde_json::json!({ "crosshair": on }));
    crate::toast::show_message(
        app,
        if on { "Crosshair on" } else { "Crosshair off" },
        if on { "Shown in the middle of your screen. It never appears in clips." } else { "Press the shortcut again to bring it back." },
    );
}

pub fn hide() {
    if let Some(h) = WINDOW.lock().unwrap().take() {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Draws `look` into a square of premultiplied BGRA pixels; returns its side.
pub fn draw(look: &Look) -> (u32, Vec<u32>) {
    let t = look.thickness.max(1) as f32;
    let reach = look.gap + look.size + look.thickness + 3;
    let side = 2 * reach + 1;
    let c = reach as f32 + 0.5; // centre of the middle pixel
    let n = side as usize;
    // Coverage of the shape per pixel, 0..1.
    let mut cov = vec![0f32; n * n];
    let mut rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
        for y in 0..n {
            for x in 0..n {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                if px > x0 && px < x1 && py > y0 && py < y1 {
                    cov[y * n + x] = 1.0;
                }
            }
        }
    };
    let (g, s) = (look.gap as f32, look.size as f32);
    let half = t / 2.0;
    let arms = |rect: &mut dyn FnMut(f32, f32, f32, f32), top: bool| {
        rect(c + half + g, c - half, c + half + g + s, c + half); // right
        rect(c - half - g - s, c - half, c - half - g, c + half); // left
        rect(c - half, c + half + g, c + half, c + half + g + s); // down
        if top {
            rect(c - half, c - half - g - s, c + half, c - half - g); // up
        }
    };
    match look.style.as_str() {
        "dot" => ring(&mut cov, n, c, 0.0, (s / 2.0).max(1.5)),
        "circle" => {
            ring(&mut cov, n, c, (g + s).max(2.0), half.max(0.75));
            ring(&mut cov, n, c, 0.0, 1.0);
        }
        "t" => arms(&mut rect, false),
        "crossdot" => {
            arms(&mut rect, true);
            rect(c - half, c - half, c + half, c + half);
        }
        _ => arms(&mut rect, true),
    }
    // A one-pixel dark outline around whatever was drawn.
    let mut edge = vec![0f32; n * n];
    if look.outline {
        for y in 0..n {
            for x in 0..n {
                let mut m = 0f32;
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                        if xx >= 0 && yy >= 0 && (xx as usize) < n && (yy as usize) < n {
                            m = m.max(cov[yy as usize * n + xx as usize]);
                        }
                    }
                }
                edge[y * n + x] = m;
            }
        }
    }
    let (r, gr, b) = ((look.rgb >> 16) & 255, (look.rgb >> 8) & 255, look.rgb & 255);
    let px = cov
        .iter()
        .zip(&edge)
        .map(|(&a, &e)| {
            // Colour over a 70% black outline, premultiplied.
            let oa = e * 0.7 * (1.0 - a);
            let alpha = a + oa;
            let ch = |v: u32| (v as f32 * a).round() as u32;
            ((alpha * 255.0).round() as u32) << 24 | ch(r) << 16 | ch(gr) << 8 | ch(b)
        })
        .collect();
    (side, px)
}

/// Fills an anti-aliased ring (or disc when `radius` is 0) into `cov`.
fn ring(cov: &mut [f32], n: usize, c: f32, radius: f32, half: f32) {
    for y in 0..n {
        for x in 0..n {
            let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
            let a = (half + 0.5 - (d - radius).abs()).clamp(0.0, 1.0);
            let i = y * n + x;
            cov[i] = cov[i].max(a);
        }
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            // Games push themselves to the top; take it back.
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = KillTimer(Some(h), 1);
            let _ = DestroyWindow(h);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}

/// Creates the window, shows the pixels and runs its message loop until closed.
unsafe fn run(x: i32, y: i32, side: u32, pixels: &[u32]) {
    let Ok(inst) = GetModuleHandleW(None) else { return };
    let class = w!("GlintCrosshair");
    let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst.into(), lpszClassName: class, ..Default::default() };
    RegisterClassW(&wc); // fails harmlessly when already registered
    let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let Ok(hwnd) = CreateWindowExW(ex, class, w!(""), WS_POPUP, x, y, side as i32, side as i32, None, None, Some(inst.into()), None)
    else {
        log::warn!("couldn't create the crosshair window");
        return;
    };
    if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_err() {
        log::warn!("couldn't keep the crosshair out of screen capture");
    }

    // Pixels into a top-down 32-bit DIB, then onto the layered window.
    let screen = GetDC(None);
    let mem = CreateCompatibleDC(Some(screen));
    let bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side as i32,
            biHeight: -(side as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    if let Ok(bmp) = CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        let old = SelectObject(mem, bmp.into());
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let pos = POINT { x, y };
        let size = SIZE { cx: side as i32, cy: side as i32 };
        let src = POINT { x: 0, y: 0 };
        if UpdateLayeredWindow(hwnd, Some(screen), Some(&pos), Some(&size), Some(mem), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA)
            .is_err()
        {
            log::warn!("couldn't draw the crosshair");
        }
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
    }
    let _ = DeleteDC(mem);
    ReleaseDC(None, screen);

    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    SetTimer(Some(hwnd), 1, 2000, None);
    *WINDOW.lock().unwrap() = Some(hwnd.0 as isize);
    log::info!("crosshair shown at {x},{y} ({side} px)");

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(style: &str) -> Look {
        Look { style: style.into(), rgb: 0x00FF66, size: 8, thickness: 2, gap: 4, outline: true }
    }

    #[test]
    fn draws_each_style() {
        for st in crate::settings::CROSSHAIR_STYLES {
            let (side, px) = draw(&look(st));
            assert_eq!(px.len(), (side * side) as usize);
            let solid = px.iter().filter(|p| **p >> 24 == 255).count();
            assert!(solid > 0, "{st} drew nothing");
            // Corners stay clear.
            assert_eq!(px[0] >> 24, 0, "{st}");
        }
        // A cross with a gap leaves the centre clear; a dot fills it.
        let (side, px) = draw(&look("cross"));
        let mid = (side / 2 * side + side / 2) as usize;
        assert_eq!(px[mid] >> 24, 0);
        let (side, px) = draw(&look("dot"));
        assert_eq!(px[(side / 2 * side + side / 2) as usize] >> 24, 255);
    }
}
