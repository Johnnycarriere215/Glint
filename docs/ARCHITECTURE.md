# Glint architecture

How Glint records, saves and shows things, and why it's built that way. Start with
[AGENTS.md](../AGENTS.md) for the rules, commands and testing setup.

## The big picture

```
                    ┌──────────────── Glint (Rust, Tauri) ─────────────────┐
 Desktop ──ddagrab──► recording FFmpeg ──2 s .ts segments──► buffer folder  │
 (GPU texture)      │   ▲ stdin: camera frames @30 fps                      │
                    │   │                                                   │
 Webcam ──dshow───► camera FFmpeg ──BGRA on stdout──► Webcam (latest frame) │
                    │                                                       │
 Speakers ─WASAPI loopback─► desktop ring ┐                                 │
 Microphone ─WASAPI capture─► mic ring    ├─ PCM on the QPC clock           │
                    │                     │                                 │
 F8 ──hotkey──► clip::save: copy segments + AAC from the rings ──► MP4      │
                    │                                                       │
                    │  commands / events                                    │
                    └──────────────────────┬────────────────────────────────┘
                                           │
             WebView2 windows: main (Svelte app), toast, layout editor
```

Everything heavy happens in FFmpeg processes and Rust threads. The WebViews only show state and
send commands. The main window can be closed (hidden) at any time, and recording carries on from
the tray.

## Video: the replay buffer (`recorder/`)

- **One long-running FFmpeg** captures the display with `ddagrab` (Desktop Duplication) and
  encodes on the GPU (NVENC, AMF, Quick Sync or Media Foundation, else libx264). It writes 2 s
  MPEG-TS segments with a keyframe every 2 s into `%LOCALAPPDATA%\Glint\buffer`.
- The segment muxer prints each finished segment on stdout. `recorder/mod.rs` keeps the ones
  covering clip length + 4 s and deletes the rest, so disk use stays flat.
- **Zero-copy:** on the encoder's own GPU, frames stay D3D11 textures from capture to encoder. On
  hybrid laptops where the display and the encoder are on different GPUs, the *download* path
  copies frames through system memory. `encoder.rs` tries each encoder/path pair at startup
  with one real captured frame and caches the winner in settings (`encoderCache`), keyed by a
  GPU/driver fingerprint.
- **Timing:** FFmpeg prints each frame's timestamp to stderr (`setpts='PTS+0*print(T)'`).
  Taking the minimum of (read time − T) over a window recovers the QPC instant of video time 0
  to well under a millisecond. Audio is stamped on the same QPC clock, so A/V sync needs no
  guessing.
- **Supervision:** a control thread owns the FFmpeg session. It restarts on settings that change
  the command line (`run_key`), on display changes and on errors, with backoff. A pair that keeps
  failing is blacklisted for the run and the next encoder is used. Losing the display (a
  fullscreen game changing mode, `887a0026`) just triggers a restart. Status goes to the UI as
  the `status` event.

## Webcam (`recorder/webcam.rs`)

- The camera runs in **its own FFmpeg** (`-f dshow`), scaled and cropped to the exact box size,
  as raw BGRA on stdout. Glint keeps only the latest frame and cuts the shape into its alpha
  channel (rounded corners, square, or an anti-aliased circle/ellipse).
- A feed thread writes that frame into the recording FFmpeg's stdin at a fixed 30 fps (a
  transparent frame when there's no picture). The graph stamps those frames with wall-clock
  time plus a 100 ms lead and overlays them:

  ```
  ddagrab,…,hwdownload,format=bgra[scr];
  [0:v]settb=AVTB,setpts='RTCTIME-RTCSTART+100000'[cam];
  [scr][cam]overlay=x=X:y=Y:eof_action=pass:repeatlast=1:format=rgb[,hwupload | ,format=nv12][v]
  ```

- **Why not open the camera in the recording FFmpeg:** its overlay waits for the next camera
  frame before pulling the next screen frame, so a camera running at 5 fps in a dark room made
  the screen recording 5 fps too. Fed from Glint, the camera input never stalls; an unplugged or
  busy camera just disappears from the picture and the screen keeps recording.
- **What restarts what:**
  - device, mirror, box size or aspect → camera process and recording
  - position only → recording
  - shape → neither: the next camera frame gets the new mask (`Webcam::set_shape`)
- **Cost:** the overlay runs on the CPU, so with the camera on the screen leaves the GPU and
  comes back (`hwdownload` … `hwupload` for NVENC). That's about 2.5% CPU and ~200 MB more for
  the recording FFmpeg at 1080p60, plus ~1% and ~35 MB for the camera process. This FFmpeg
  build has no GPU overlay that works with D3D11 (CUDA/Vulkan mapping and `scale_d3d11` failed).
- Camera modes (`-list_options`) are cached per device; the smallest raw mode at 30 fps that
  covers the box is used.
- Previews: `webcam_preview` returns the latest frame as `[w u32][h u32]` + RGBA (half size
  for the Settings thumbnail, full size for the layout editor), which `src/lib/camfeed.ts` puts
  straight onto a canvas.

### Layout editor (`layout.rs`, `src/layout/`)

"Arrange on screen" opens an OBS-style editor window and hides the main window:

- **Preview:** a live, scaled picture of the recorded display. A small FFmpeg
  (`ddagrab` → 1280 px wide → MJPEG at 24 fps on stdout) runs only while the editor is open;
  `layout::ScreenPreview` keeps the latest JPEG and the page polls it (`screen_preview`) and
  draws it on a canvas. The real camera frame is drawn on top where it will be recorded.
- The editor window is excluded from screen capture (`WDA_EXCLUDEFROMCAPTURE`), so it doesn't
  show up in its own preview or in the recording.
- **Docks:** Sources (Webcam with show/hide, Display locked), the camera's Transform (X, Y,
  width, height in screen pixels; shape; aspect; corner presets; mirror) and Controls
  (Save, Cancel, Reset).
- **Editing:** the selected camera gets a red box with handles. Drag to move; corners resize,
  edges change the aspect; snapping to edges, the 2.5% margin and centre lines (Shift to skip);
  arrow keys nudge by 1 px (Shift: 10). F11 toggles a fullscreen preview.
- Save writes `webcam`, `webcamX/Y/W/Aspect/Shape/Mirror` through `update_settings` and closes
  the window (`close_layout_editor`), which stops the preview capture and brings the main
  window back. Positions are shares of the screen, so they survive resolution changes.

## Audio (`audio/`)

- Two WASAPI capture threads (desktop loopback, microphone) write into in-memory rings of 16-bit
  PCM placed on the QPC timeline (`ring.rs`). Silence gaps (loopback sends nothing while the PC
  is silent) become silence; small jitter is ignored.
- Some drivers stamp loopback packets ~110 ms late against the render clock. `calibrate.rs`
  measures this once per output device with an inaudible noise burst and stores it in settings.
- Audio is never in the video buffer; it's encoded only when a clip is saved.

## Saving a clip (`clip.rs`)

1. The hotkey thread records the press time (QPC) and hands off to a worker. The hotkey
   handler never waits.
2. The worker picks the segments covering `[press − length, press]`, joins them with
   `-c copy` (no video re-encode) and sets the exact start with an MP4 edit list.
3. Audio for the same QPC range is cut from the rings and encoded to AAC: track 1 mixed
   (default), track 2 desktop, track 3 microphone (one track if only one source is on).
4. Written as `Glint <date> <time>.mp4` (`(2)`, `(3)` … if taken) in the output folder with
   `faststart`; the toast shows a thumbnail; `clip-saved` goes to the UI.

Trims (`trim_clip`) stream-copy when the start lands on a keyframe (muting a track just leaves it out);
otherwise they re-encode for a frame-exact start. They always write a new file.

## Windows and frontend

| Window | Entry | Notes |
|---|---|---|
| `main` | `index.html` → `src/main.ts` → `App.svelte` | Created once, hidden on close. While hidden, its WebView is suspended and set to low memory (`window::set_webview_active`). Mica on 11, Acrylic on 10. |
| `toast` | `toast.html` → `src/toast.ts` | Created once; shown without taking focus (`WS_EX_NOACTIVATE`). |
| `layout` | `layout.html` → `src/layout.ts` | Created on demand, destroyed on close; excluded from capture. |

- `src/lib/api.ts` is the whole bridge: every command with its types, and the `EventMap` of
  backend events (`status`, `settings`, `hotkey`, `levels`, `clip-saved`, `save-error`,
  `clips-changed`, `encoders-changed`, `navigate`, `theme`, `window-visibility`, `toast`).
  Add new commands and events there first.
- `src/lib/state.svelte.ts` holds the main window's state (settings, status, devices) as Svelte
  5 runes and calls `update_settings` with partial patches.
- Settings are one JSON file (`%APPDATA%\Glint\settings.json`, camelCase). The backend merges a
  patch, sanitizes it (`Settings::sanitized`, which also migrates older versions), saves it,
  and applies only what changed (`update_settings` in `main.rs`).

## Processes and cleanup

Every FFmpeg is started through `util::spawn_in_job`: inside a Job Object with
`KILL_ON_JOB_CLOSE` and `CREATE_NO_WINDOW`. If Glint exits or crashes, Windows kills them all.
Quit stops the recorder, the camera and audio, and empties the buffer folder.

## Files on disk

| Path | What |
|---|---|
| `%LOCALAPPDATA%\Programs\Glint` | app (installer, per user) |
| `%APPDATA%\Glint\settings.json`, `library.json` | settings, renamed/created clip list |
| `%LOCALAPPDATA%\Glint\buffer` | the rolling segments |
| `%LOCALAPPDATA%\Glint\thumbs`, `logs`, `webview` | thumbnail cache, logs (≤ ~5 MB), WebView2 data |
| Downloads (or the chosen folder) | clips |

A `GLINT_PROFILE=name` run uses `Glint-name` for each of these.
