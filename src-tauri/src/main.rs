#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Glint has two app shells that share the settings, library and UI:
// - Windows: DXGI capture + WASAPI audio into a segment buffer (app_windows.rs)
// - Linux: gpu-screen-recorder's replay buffer, driven over its IPC socket (app_linux.rs)
// Both are spliced in at the crate root so `crate::…` paths work the same in each.

#[cfg(windows)]
include!("app_windows.rs");

#[cfg(target_os = "linux")]
include!("app_linux.rs");
