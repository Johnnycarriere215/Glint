# Working on Glint

Notes for anyone, human or AI, changing this code. Read this first, then
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how the pieces fit.

Glint is a Windows clip recorder. It keeps the last N seconds of the screen and audio in a small
rolling buffer and writes an MP4 when the user presses F8. It sits in the tray and has to stay
light: about 1% CPU while recording.

## Stack

Keep this stack. Don't add a framework, a UI kit or a CSS tool.

| Part | What |
|---|---|
| Shell | Tauri 2 (`src-tauri/`) |
| Backend | Rust 2021: `windows` crate (DXGI, WASAPI, Win32), `parking_lot`, `serde` |
| Frontend | Svelte 5 (runes), TypeScript, Vite, plain CSS (`src/`) |
| Capture/encode | FFmpeg 8 sidecar (`src-tauri/binaries/ffmpeg-x86_64-pc-windows-msvc.exe`) with `ddagrab` and the GPU encoders |
| Icons | `@lucide/svelte`, bundled |
| Font | Inter Variable via `@fontsource-variable/inter`, bundled |

## Layout

```
src-tauri/src/
  main.rs            includes app_windows.rs or app_linux.rs at the crate root
  app_windows.rs     Windows app setup, every #[tauri::command], update_settings side effects
  app_linux.rs       Linux app setup and commands (see "Linux" below)
  linux/             Linux recorder (gpu-screen-recorder), util, clip, tray, toast, ipc
  settings.rs        Settings struct, defaults, sanitize/migrate (VERSION), JSON store
  recorder/mod.rs    replay buffer: FFmpeg supervisor, segments, restart logic, status
  recorder/encoder.rs encoder detection, FFmpeg filter graphs and encoder args
  recorder/monitors.rs DXGI display/GPU enumeration
  recorder/webcam.rs camera process, frame feed into the recording, shapes, previews
  audio/             WASAPI loopback + mic into QPC-timestamped rings, latency calibration
  clip.rs            save (stream copy + AAC from the rings) and trim
  library.rs         clip list, metadata, thumbnails, rename, delete
  layout.rs          the OBS-style layout editor window and its live screen preview
  game.rs            names the game/app in the foreground (clip names, library filter)
  record.rs          start/stop recordings: holds buffer segments, spills audio, 720p after 1 min
  stream.rs          live streaming (own FFmpeg → RTMP), DPAPI-encrypted stream key
  hotkey.rs tray.rs toast.rs window.rs   OS-facing bits and windows
  util.rs            QPC clock, folders, Job Object, windowless FFmpeg spawning
src/
  main.ts App.svelte     main window (pages/: Home, Library, Player, Settings)
  toast.ts toast/        save toast window
  layout.ts layout/      layout editor window (preview + Sources/Transform docks)
  lib/api.ts             the only place that calls invoke(): every command, type and event
  lib/state.svelte.ts    app-wide reactive state for the main window
  components/ui/         Section, Row, Toggle, Segmented, Select, Slider, Menu, Dialog, Meter
  styles/app.css         design tokens (colours, radii, motion) and shared classes
scripts/                 ffmpeg download, icon/sound generation, perf measurement
```

Each window is its own Vite entry (`index.html`, `toast.html`, `layout.html`, listed in
`vite.config.ts`). A new window also needs its label in `src-tauri/capabilities/default.json`.

## Build and run

```powershell
npm install
npm run ffmpeg                  # once: downloads the FFmpeg sidecar into src-tauri/binaries
npm run check                   # svelte-check, must be 0 errors and 0 warnings
cd src-tauri; cargo test --release; cd ..
npx tauri build --no-bundle     # release exe only: src-tauri/target/release/glint.exe
npx tauri build                 # exe + NSIS installer in src-tauri/target/release/bundle/nsis
```

- Test release builds with `tauri build --no-bundle`, not `cargo build --release`. Without
  Tauri's custom-protocol feature the exe loads the UI from the dev server URL and shows an
  error page.
- Close the test exe before rebuilding; a running exe locks `glint.exe`.
- Keep `cargo test` green. Tests live next to the code (`#[cfg(test)] mod tests`).

## Testing next to an installed Glint

The person using this machine may have Glint installed and running. Don't stop or replace it
for a test.

- Run the build-dir exe with `GLINT_PROFILE=dev`. It gets its own settings
  (`%APPDATA%\Glint-dev`), buffer, logs and WebView2 data (`%LOCALAPPDATA%\Glint-dev`), and no
  single-instance lock or autostart.
- Seed `%APPDATA%\Glint-dev\settings.json` before launch: an unused hotkey (e.g.
  `Ctrl+Alt+Shift+F11`), `firstRunDone: true`, `showToast: false`, `saveSound: false`, and an
  `outputDir` that isn't the real Downloads. Write it as UTF-8 **without** BOM, with forward
  slashes in paths. Keys are camelCase.
- `glint.exe --quit` doesn't reach a profile instance; stop it by its process id.
- To drive the UI, set `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333`
  and talk to the page over the Chrome DevTools Protocol (`http://127.0.0.1:9333/json`). Call
  commands with `window.__TAURI_INTERNALS__.invoke(name, args)`.
- The hidden main window's WebView is suspended, so a CDP call on it hangs. Run commands
  through the toast page (`toast.html`) or show the main window first
  (`invoke('show_main_window', {route: 'settings'})`). Screenshots of a hidden or locked
  screen hang too.
- While the display is asleep or locked, `ddagrab` gets "access denied" and Glint shows
  "Reconnecting to the display…". Saves can't be tested then.
- Logs: `%LOCALAPPDATA%\Glint[-profile]\logs\glint.log`. `GLINT_LOG=debug` raises the level.
- `scripts/perf.ps1` samples CPU and memory of Glint and its FFmpeg children.
- [ACCEPTANCE.md](ACCEPTANCE.md) is the release checklist. Run through it before a release
  and update the evidence column.

## Linux

The Linux build (`app_linux.rs`, `linux/`) shares settings, the library, exports and the UI
with Windows. Everything Windows-only is behind `cfg`: `main.rs` includes one app shell or
the other, and the Windows crates are target-specific in `Cargo.toml`.

- **Replay buffer:** `gpu-screen-recorder -r <clip length> -replay-storage ram` (GPU encode,
  CBR). A save sends `save-replay` (with `seconds` for shorter keybinds) over its `-ipc`
  socket; the reply is the file it wrote. `linux/clip.rs` stream-copies that into the clips
  folder with Glint's name, track titles (Mixed / Desktop / Microphone) and game tag.
- **Shortcuts:** Wayland has no global key grabs. `linux/hotkeys.rs` turns the Settings
  shortcuts into Hyprland binds (`hyprctl eval 'hl.bind(...)'`) that run `glint --save` (or
  `--toggle-pause`, `--toggle-mic`, `--show`, `--library`); those write to
  `$XDG_RUNTIME_DIR/glint.sock` and exit. Binds are replaced when shortcuts change, lifted
  while a new key is recorded, re-added after a Hyprland config reload (socket2
  `configreloaded`), removed on quit. A key Hyprland already binds is reported as taken.
  Other compositors: Settings says to bind the commands in the desktop's own settings.
- **Folders:** settings in `~/.config/glint`, data/logs in `~/.local/share/glint`, clips in
  `~/Videos/Glint` by default. `GLINT_PROFILE=dev` gives separate folders and sockets.
- **Also on Linux:** play time and "Clip only while playing" (shared `playtime.rs`, game =
  Steam app or fullscreen window from `hyprctl activewindow`), Settings level meters
  (`linux/meters.rs`, two `parec` captures while Settings is open), and the volume sliders
  (applied when a clip is saved: the audio is re-encoded and "Mixed" re-mixed, `clip.rs`).
- **Webcam** (`linux/camera.rs`): gpu-screen-recorder composites the camera itself
  (`-w "eDP-1|/dev/video2;x=..;y=..;width=22%;height=237;halign=start;valign=start"`).
  Give the camera's width in **percent**: a camera size in pixels counts toward the video
  size at the camera's full capture size, so a camera near an edge made 1920×1080 clips
  2112×1176. x/y/height stay pixels. A V4L2 camera opens in one process only: the stream
  holds it while live, then the layout editor's preview, then the replay buffer
  (`Camera::for_replay`); a busy/missing camera restarts the replay without it. Clips store
  the camera's box (`glint_cam` metadata) for the vertical export's facecam layout.
- **Layout editor** (`linux/layout.rs`, `src/layout/`): a screen snapshot (grim) plus a live
  camera preview (ffmpeg → RGBA frames); the replay releases the camera while it's open.
- **Streaming** (`linux/stream.rs`): its own gpu-screen-recorder (`-c flv`, CBR, `-s WxH`
  with the camera placed in those pixels). Live = bytes acked on its socket (`ss -tinpH`).
  The key is in `stream-key` (0600). Retries 5 times, then gives up with a reason.
- **Recordings** (`linux/longrec.rs`), OBS-style Start / Stop / Pause: a recording is its
  own gpu-screen-recorder (like the stream), not the replay's `-ro` recording, because replay
  mode can't pause and shares the replay's bitrate, size and container. Settings >
  Recordings: `recQuality` ("clips" = the clip CBR bitrate, else `-bm qp -q high|very_high|ultra`,
  default very_high), `recHeight` (0 = the display's size, else `-s`), `recFormat`
  (mp4/mkv/mov, from the `-o` extension) and `recDir` ("" = the clips folder). Pause is
  `set-paused` on its own `-ipc` socket (`<app>-rec.sock`); paused time isn't counted. The file
  is written straight into the folder as `Recording … (in progress).<ext>`, then remuxed
  (stream copy, volume sliders applied to audio only) to the clip name with track titles and
  metadata; if the remux fails the raw file is kept under the final name. Only MP4 recordings
  show in the Library (it reads MP4 only). The camera moves to the recording while it runs
  (holder order in `camera.rs`: stream > recording > layout editor > replay); a camera error
  right after the start restarts it once without the camera. It keeps running while clipping
  is paused; quit saves it first. The tray shows the timer and Pause / Resume; keybind
  `recpause` runs `glint --pause-record`. "Record whole game sessions" (`playtime.rs`) starts
  one when a game is in front and saves it a minute after, without the idle tail.
- **More on Linux only:** screenshots (grim → `<clips>/Screenshots`), moment markers
  (`linux/markers.rs`, `glint_markers` metadata; the Player shows them and jumps with `,`
  `.`), "save the last N seconds" (Home menu, tray, keybinds), vertical/square export with
  facecam (`linux/social.rs`), storage limits (`linux/cleanup.rs`, to the Trash, starred
  kept), and a CPU/memory readout (`linux/load.rs`).
- **Editing** (`linux/edit.rs`): the Player's Edit panel (keep or cut out the selection,
  speed, volume, fades, crop, rotate, mirror, reverse) re-encodes to `<name> (edited).mp4`;
  plain trims still go through `clip::trim` (lossless on a keyframe). Split = two trims.
  On Linux a trim or edit replaces the original (`replace_original` in `app_linux.rs`: the original
  goes to the trash, the new file takes its name and star); `trim_clip`'s `keep` skips that. Split
  makes two halves with `keep` and then trashes the original. Videos opened from outside the
  clips folder are never replaced.
  Timeline zoom is front-end only (`vs`/`ve` view window in `Player.svelte`).
- **Any video:** `open_video` (Library "Open video", a file dropped on the window, or
  `glint <file>` / the .desktop `MimeType` Open With). MP4/MOV play in place
  (`Library::open_external` lets `ensure_clip` accept them for this run; edits land in the
  clips folder); other containers are copied into an MP4 there first. The Linux main window
  has `dragDropEnabled: true` (wry only takes uri-list drops, so in-page HTML5 drags still
  work). Dragging clips *out* is HTML5 `text/uri-list` (`dragClips` in `api.ts`).
- **Light in the background:** the hidden window's WebView is destroyed after 2 minutes in
  the tray (10 s after an autostart) and rebuilt on show (`window.rs`; a page to open is
  handed over through `bootstrap.route`). Glint's FFmpeg jobs run at nice 10 / idle I/O.
  Measured replay cost at 1080p60: ~11% of one core and ~400 MB for gpu-screen-recorder.
- **Not on Linux yet:** the crosshair overlay.
- **Testing without a game:** debug builds read "the game in front" from the file named by
  `GLINT_FAKE_GAME_FILE` (an empty file means none).
- **Rendering:** don't set `WEBKIT_DISABLE_DMABUF_RENDERER`. It forces CPU copies of every
  frame: the Player dropped to ~4 fps (60 fps clip, one core busy) until it was removed.
- **Window manager:** no minimize button on Hyprland (`canMinimize`); "Open" is hidden when
  no default video player is set up (`canOpenExternally`).
- **Build:** needs `webkit2gtk-4.1`, `gpu-screen-recorder`, `ffmpeg`, `wl-clipboard` and
  `libnotify`. The Player needs `gst-plugins-good` + `gst-libav`: without an audio sink and
  `qtdemux`, WebKit's web process crashes when a `<video>` loads and the window stops
  responding, so `playback_problem()` checks for them and the Player offers the external
  player instead. `npx tauri build` (bundling is off in
  `tauri.linux.conf.json`), then `scripts/install-linux.sh` installs to `~/.local`.

## Rules (never break these)

- **No video re-encode on a normal save.** Saves stream-copy the buffered segments; only audio
  is encoded. Trimming, "Shrink for Discord", joining and GIFs may re-encode only when the user
  asks for it, and always into a new file.
- **No growing buffer.** 2 s segments; anything older than clip length + 4 s is deleted.
- **Never block the UI thread or the hotkey handler.** Saves, trims, device listing and FFmpeg
  probes run on background threads or `spawn_blocking`. A command that creates a window must
  be `async` (a sync command that builds a window deadlocks on Windows).
- **No network, except a stream the user starts.** No CDN, no telemetry, no update checks, no
  data collection. The only connection Glint ever makes is the stream FFmpeg sends to the
  user's chosen RTMP(S) server between Go live and End stream (`stream.rs`). The CSP in
  `tauri.conf.json` allows only local sources; keep it that way.
- **Never keep the stream key in plain text.** It's DPAPI-encrypted in `stream.key`, never in
  settings.json, never sent to the UI or written to the log.
- **Never overwrite or delete a user's clip without asking.** New files get ` (2)`, ` (3)`…;
  delete goes to the Recycle Bin after a confirm dialog.
- **Write clips only to the chosen output folder.**
- **Every FFmpeg runs inside the Job Object** (`util::spawn_in_job`) with `CREATE_NO_WINDOW`,
  so none is ever orphaned and no console flashes.
- **Don't skip the acceptance checklist** for a release.

## Gotchas that cost time before

- The segment writer needs `flush_packets=1`, or a quiet screen saves clips up to 1.2 s short.
- Loopback audio on some drivers is ~110 ms late against the render clock; `audio/calibrate.rs`
  measures it once per device with an inaudible noise probe. Measure A/V sync with a noise
  probe, not the save tick (its ringing gives false correlation peaks).
- Webcam: never open the camera inside the recording FFmpeg. Its overlay waits for camera
  frames, so a slow camera slows the screen capture. The camera runs in its own process and
  `Webcam::feed` writes frames into the recording's stdin at a fixed 30 fps (see
  ARCHITECTURE.md). With the camera on, the screen is downloaded from the GPU (no zero-copy):
  about +2.5% CPU. This FFmpeg build has no usable GPU overlay (CUDA/Vulkan mapping from D3D11
  and `scale_d3d11` all failed).
- Fullscreen games changing mode make `ddagrab` lose access (`887a0026`); the recorder
  restarts itself. Don't treat that as fatal.
- Install dir is `%LOCALAPPDATA%\Programs\Glint` (set by `src-tauri/installer-hooks.nsh`). On
  at least one PC the shell shows blank icons for files under `%LOCALAPPDATA%\Glint`, which is
  now only the data folder.
- Settings changes: add the field with a default, validate it in `sanitized()`, bump `VERSION`
  and migrate if the meaning of stored data changes, mirror it in `src/lib/api.ts`, and decide
  in `update_settings` (main.rs) what has to restart. `run_key` in `recorder/mod.rs` decides
  whether the recording FFmpeg restarts; anything that doesn't change the FFmpeg command line
  should stay out of it.

## Style

- **UI:** quiet and flat. No gradients, glows, coloured halos, tinted icon tiles or
  sparkle-style decoration; they read as generic AI design to the owner. Solid surfaces, thin
  borders, one accent colour (user-selectable). The window itself uses Mica/Acrylic. Use the
  tokens in `src/styles/app.css` and the components in `src/components/ui/` before adding new
  ones. Respect `prefers-reduced-motion` (see `src/lib/motion.ts`).
- **Copy:** plain, short, second person, sentence case. Say what happens ("Moving or resizing
  restarts the buffer"), not marketing. No emoji.
- **Rust:** small modules with a `//!` header that explains *why*, not just what. Log with
  `log::info!/warn!`; user-facing errors are short sentences.
- **Commits:** one subject line in the imperative or "Glint x.y.z: summary", body explaining
  why. Author with the GitHub noreply address set in the repo config.

## Releasing

1. Bump the version in `package.json`, `package-lock.json`, `src-tauri/Cargo.toml` and
   `src-tauri/tauri.conf.json` (and the README badge).
2. `npx tauri build`, then run [ACCEPTANCE.md](ACCEPTANCE.md).
3. Tag `vX.Y.Z` and attach `Glint_X.Y.Z_x64-setup.exe` to a GitHub release.
