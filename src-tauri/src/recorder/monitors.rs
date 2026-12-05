//! Display + GPU enumeration through DXGI, in the same order FFmpeg's
//! `-init_hw_device d3d11va=<adapter>` and `ddagrab=output_idx=<n>` use.

use serde::Serialize;
use windows::core::Interface;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};

pub const VENDOR_NVIDIA: u32 = 0x10DE;
pub const VENDOR_AMD: u32 = 0x1002;
pub const VENDOR_INTEL: u32 = 0x8086;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    /// GDI device name, e.g. `\\.\DISPLAY1`. Stable enough to store in settings.
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub primary: bool,
    pub adapter_idx: u32,
    pub output_idx: u32,
    pub adapter_name: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AdapterInfo {
    pub idx: u32,
    pub name: String,
    pub vendor_id: u32,
    pub driver: String,
}

fn wide(s: &[u16]) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

pub fn enumerate() -> (Vec<AdapterInfo>, Vec<MonitorInfo>) {
    let mut adapters = Vec::new();
    let mut monitors = Vec::new();
    let names = friendly_names();
    unsafe {
        let factory: IDXGIFactory1 = match CreateDXGIFactory1() {
            Ok(f) => f,
            Err(e) => {
                log::error!("CreateDXGIFactory1: {e}");
                return (adapters, monitors);
            }
        };
        let mut ai = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(ai) {
            let desc = match adapter.GetDesc1() {
                Ok(d) => d,
                Err(_) => {
                    ai += 1;
                    continue;
                }
            };
            let software = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0;
            let name = wide(&desc.Description);
            if !software {
                let driver = adapter
                    .CheckInterfaceSupport(&IDXGIDevice::IID)
                    .map(|v| {
                        let v = v as u64;
                        format!(
                            "{}.{}.{}.{}",
                            v >> 48,
                            (v >> 32) & 0xffff,
                            (v >> 16) & 0xffff,
                            v & 0xffff
                        )
                    })
                    .unwrap_or_default();
                adapters.push(AdapterInfo { idx: ai, name: name.clone(), vendor_id: desc.VendorId, driver });
                let mut oi = 0u32;
                while let Ok(output) = adapter.EnumOutputs(oi) {
                    if let Ok(od) = output.GetDesc() {
                        if od.AttachedToDesktop.as_bool() {
                            let r = od.DesktopCoordinates;
                            let mut mi = MONITORINFO {
                                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                                ..Default::default()
                            };
                            let primary = GetMonitorInfoW(od.Monitor, &mut mi).as_bool()
                                && (mi.dwFlags & 1) != 0;
                            let id = wide(&od.DeviceName);
                            let friendly = names
                                .iter()
                                .find(|(gdi, _)| gdi.eq_ignore_ascii_case(&id))
                                .map(|(_, n)| n.clone())
                                .filter(|n| !n.is_empty())
                                .unwrap_or_else(|| format!("Display {}", monitors.len() + 1));
                            monitors.push(MonitorInfo {
                                id,
                                name: friendly,
                                width: (r.right - r.left).max(0) as u32,
                                height: (r.bottom - r.top).max(0) as u32,
                                x: r.left,
                                y: r.top,
                                primary,
                                adapter_idx: ai,
                                output_idx: oi,
                                adapter_name: name.clone(),
                            });
                        }
                    }
                    oi += 1;
                }
            }
            ai += 1;
        }
    }
    if !monitors.iter().any(|m| m.primary) {
        if let Some(m) = monitors.iter_mut().find(|m| m.x == 0 && m.y == 0) {
            m.primary = true;
        }
    }
    (adapters, monitors)
}

/// (GDI device name, monitor friendly name) pairs via the DisplayConfig API.
fn friendly_names() -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let mut np = 0u32;
        let mut nm = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
            return out;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        )
        .is_err()
        {
            return out;
        }
        for p in paths.iter().take(np as usize) {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src.header.adapterId = p.sourceInfo.adapterId;
            src.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                continue;
            }
            let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt.header.adapterId = p.targetInfo.adapterId;
            tgt.header.id = p.targetInfo.id;
            let friendly = if DisplayConfigGetDeviceInfo(&mut tgt.header) == 0 {
                wide(&tgt.monitorFriendlyDeviceName)
            } else {
                String::new()
            };
            out.push((wide(&src.viewGdiDeviceName), friendly));
        }
    }
    out
}

/// Resolves the configured monitor ("primary" or a GDI name) to an entry.
pub fn resolve<'a>(monitors: &'a [MonitorInfo], wanted: &str) -> Option<&'a MonitorInfo> {
    if wanted != "primary" {
        if let Some(m) = monitors.iter().find(|m| m.id.eq_ignore_ascii_case(wanted)) {
            return Some(m);
        }
    }
    monitors.iter().find(|m| m.primary).or_else(|| monitors.first())
}
