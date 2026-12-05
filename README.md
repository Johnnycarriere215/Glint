<p align="center">
  <img src="assets/logo/icon-256.png" width="112" alt="Glint logo">
</p>

<h1 align="center">Glint</h1>

<p align="center">Press a key. Keep the last 30 seconds. A fast, quiet clip recorder for Windows.</p>

<p align="center">
  <img alt="Platform: Windows 10 / 11" src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-1f1f24">
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-1f1f24">
  <img alt="Version 1.1.0" src="https://img.shields.io/badge/version-1.1.0-1f1f24">
</p>

<!-- Screenshot: docs/hero.png (the Home screen) -->
<!-- GIF: docs/save.gif (press F8 in a game → toast → clip in the Library) -->

Glint keeps a rolling buffer of your screen, desktop audio and microphone. Press **F8** and the
last 30 seconds land in your Downloads folder as an MP4 in under a second, while recording carries on.
No account, no uploads, no network access at all.

## Features

- **Instant replay:** the buffer is stream-copied on save (no re-encode), so a clip is on disk in about 0.3–0.9 s.
- **GPU capture and encoding:** Desktop Duplication capture with NVENC, AMF or Quick Sync, falling back to x264.
- **Three audio tracks:** a mix of desktop and mic (plays everywhere), plus separate Desktop and Microphone tracks for editing.
- **Webcam overlay:** put your camera in any corner of your clips, small, medium or large, with a live preview in Settings.
- **Accurate sync:** audio and video are timestamped on the same clock, and Glint calibrates your output device's delay itself.
- **Your shortcuts:** F8 by default. Add more for "save the last 10 s", pause, mute mic, open Glint or open the Library.
- **Library and trim:** thumbnails, hover scrubbing, search and sort. Trims are lossless when the cut lands on a keyframe and never overwrite the original.
- **Stays out of the way:** lives in the tray, starts with Windows, and its toast never steals focus from a game.

## Install

1. Download `Glint_1.1.0_x64-setup.exe` from Releases and run it. No admin rights needed.
2. Glint starts in the tray and is already recording.
3. Press **F8**. That's it: the clip is in Downloads.

Open Glint from the Start menu or the tray icon. Closing the window (X) keeps it running in the tray;
use **Quit** in the tray menu to exit completely.

## Default hotkeys

| Key | Action |
|---|---|
| **F8** | Save the last 30 s (length set in Settings) |
| *Add your own* | Save the last *N* s · Pause/resume · Mute/unmute mic · Open Glint · Open Library |

In the Player: **Space/K** play/pause · **←/→** seek 1 s (Shift 5 s, Ctrl 1 frame) · **I/O** set in/out ·
**M** mute · **F** fullscreen · **Ctrl+S** save trim · **Esc** close.
In the Library: **Ctrl+F** or **/** to search.

## Settings explained

| Group | Setting | What it does |
|---|---|---|
| Sources | Screen | Which monitor to record (a picker appears with more than one). |
| | Webcam | On/off, camera, corner (click it in the preview), size, mirror. The camera stays on while Glint records. |
| | Desktop / Microphone | On/off, 0–200 % volume, live level meters, microphone picker. Desktop, Mic and Webcam can also be toggled from Home. |
| Recording | Clip length | 15 s – 5 min presets or any value from 5 to 600 s. |
| | Frame rate | 30 / 60 / 120 / 144 fps. |
| | Quality | Performance / Balanced / Quality (bitrate scales with resolution). |
| | Encoder | Automatic (fastest working GPU encoder) or a fixed choice; *Re-test* re-runs detection. |
| Hotkeys | Save clip + custom shortcuts | Click a field and press the keys. Conflicts are refused with a reason. |
| Output | Folder | Downloads by default; clips are only ever written here. |
| | File name | Pattern with `{date}`, `{time}` and `{length}`, with a live preview. |
| General | Start with Windows, save sound, save notification, theme (System/Dark/Light), accent colour. | |

Settings live in `%APPDATA%\Glint\settings.json`; logs in `%LOCALAPPDATA%\Glint\logs` (rotating, 5 MB max).

## How it works

```
 screen ──ddagrab (GPU)──► NVENC ──► 2 s .ts segments ──► %LOCALAPPDATA%\Glint\buffer
                                       (oldest deleted: only clip length + 4 s kept)

 desktop audio ─WASAPI loopback─► RAM ring ┐  every sample stamped with QPC,
 microphone ────WASAPI capture──► RAM ring ┘  the same clock as the video frames

 F8 ──► newest segments joined with -c copy ─┐
        audio sliced by timestamp → AAC ─────┴─► mux (Mixed, Desktop, Mic) ──► Downloads\Glint 2026-12-05 21-14-03.mp4
```

With the webcam on, the camera runs in its own FFmpeg process and Glint feeds its latest frame into
the capture at a steady 30 fps, where it's overlaid on the screen before encoding. A camera that is
slow, busy or unplugged can't stall the screen recording; it just drops out of the picture until it's back.

Nothing grows: the buffer is a fixed handful of small segment files and two fixed-size RAM rings.
FFmpeg runs inside a Windows Job Object, so it can never outlive Glint, even after a crash.

## Performance

Measured on a laptop with an RTX 4050 (driver 591.66), recording 1080p60 with NVENC, Balanced quality.

| Measure | Target | Measured |
|---|---|---|
| CPU while recording, window in tray | < 3 % | **0.8–1.0 %** of 8 logical cores (60 s average) |
| Memory, app + WebView2 + FFmpeg | < 200 MB | **108 MB** private working set in the tray, ~150 MB with the window open |
| Hotkey → file on disk, 30 s clip | < 1.5 s | **0.62 s** |
| Hotkey → file on disk, 60 s clip | < 1.5 s | **0.80–0.88 s** |
| Cold start → recording, hotkey live | < 1 s | **0.65 s** |
| Open window from tray | < 150 ms | **34 ms** |
| Game FPS while recording | no drop | no measurable drop (Geometry Dash held 239 FPS) |

With the webcam overlay on, the screen frames are composited in system memory instead of going
straight from capture to the encoder: expect about 2–3 % more CPU and ~80 MB more memory.

Measure on your own machine with `powershell -ExecutionPolicy Bypass -File scripts/perf.ps1`.
While the window is hidden its WebView is suspended and asked to drop to its low memory target,
which is what keeps memory down; reopening resumes it in a few milliseconds.

## Build from source

Prerequisites: Windows 10/11, [Node.js 20+](https://nodejs.org), [Rust (stable, MSVC)](https://rustup.rs),
and the Visual Studio C++ Build Tools. WebView2 ships with Windows 11 (the installer bootstraps it on Windows 10).

```powershell
git clone <this repo>
cd Medal-Replacement-Tool
npm i
npm run ffmpeg          # downloads the FFmpeg sidecar into src-tauri/binaries/
npm run tauri dev       # run with hot reload
npm run tauri build     # installer → src-tauri/target/release/bundle/nsis/
```

FFmpeg goes in `src-tauri/binaries/ffmpeg-x86_64-pc-windows-msvc.exe` (the script puts it there; any
recent GPL build with `ddagrab` works). Other scripts: `npm run icons` regenerates every icon from
`scripts/gen-icons.mjs`; `npm run sound` regenerates the save tick.

To run a dev build next to an installed Glint, set `GLINT_PROFILE=dev`: it gets its own settings,
buffer, logs and WebView data, and doesn't touch the installed copy.

## Troubleshooting

**Black or frozen capture.** Desktop Duplication pauses while the display is off, locked, or showing a
UAC/secure prompt; Glint reconnects by itself within ~2 s when it's back. If it stays black, set Encoder
to a different option in Settings, or update your GPU driver (NVENC needs NVIDIA driver 570+).

**The hotkey does nothing.** Another app has already registered that key (Settings → Hotkeys shows an
error under the field). Pick a different key, or close the other app.

**No audio in clips.** Check that Desktop audio / Microphone are on in Settings and that the meters move.
Glint follows the Windows *default* output; if you switched devices, it picks the new one up automatically.

**Antivirus warning.** Glint is unsigned and bundles `ffmpeg.exe`, which some scanners flag heuristically.
Both are built from public sources (see *Build from source*); allow-list the install folder
(`%LOCALAPPDATA%\Programs\Glint`) if needed.

**No toast in a game.** The toast is skipped while a game runs in exclusive fullscreen (it would
minimise the game). The save sound still plays.

## FAQ

**Does Glint upload anything or need an account?** No. It makes no network requests at all.

**Where are my clips?** Downloads (or the folder you chose), named `Glint 2026-12-05 21-14-03.mp4`.

**Why three audio tracks?** Most players play the first (the mix). Editors like Premiere, Resolve
or Shotcut see Desktop and Microphone separately, so you can adjust or drop either one.

**How much disk does the buffer use?** Roughly clip length + 4 s of video: about 85 MB for 30 s at 1080p60.

**Does it lower my FPS?** Capture and encoding run on the GPU's dedicated video engine; in testing the
game frame rate was unchanged.

**How do I uninstall?** Windows Settings → Apps → Glint → Uninstall.

## License

Glint is MIT licensed (see [LICENSE](LICENSE)).

Glint bundles [FFmpeg](https://ffmpeg.org), a separate program under the GNU GPL v3 (this build includes
libx264), from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds). It runs as an independent
process, and its license is installed as `licenses\FFMPEG-LICENSE.txt`.
