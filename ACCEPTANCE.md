# Glint 1.0.0: acceptance checklist

Tested on 2026-12-04/05 on the build machine: Windows 11 (build 26300), RTX 4050 Laptop GPU
(driver 591.66), Realtek audio, one 1920×1080 display. "Not verified" means the hardware or
setup wasn't available here, not that it failed.

| # | Criterion | Result | Evidence |
|---|---|---|---|
| 1 | Installer → launches to tray → recording starts → F8 → MP4 in Downloads, no config | **Pass** (on this PC; not on a clean machine) | NSIS installer (`/S`, per-user, no UAC) installed to `%LOCALAPPDATA%\Programs\Glint`; first launch went to the tray recording NVENC 1080p60; F8 saved `Downloads\Glint 2026-12-05 09-10-18.mp4` in 617 ms. Settings from earlier builds were present, so a truly fresh profile wasn't exercised. |
| 2 | Clip is the selected length (±0.5 s); plays in Media Player, VLC, Discord | **Pass** for length; players **not verified** | 30 s → 30.00–30.02 s (6 clips), 15 s → 15.01–15.02 s, 60 s → 60.00–60.02 s, video and audio streams equal length. A static-screen bug (video up to 1.2 s short) was found and fixed (`flush_packets` on the segment writer, NVENC `-delay 0`). Files are H.264 + AAC MP4 with `faststart`, the format all three accept, but they weren't opened in each player. |
| 3 | Desktop and mic audio present and in sync with video (< 50 ms) | **Pass** | Noise-probe measurement: desktop audio −2.7 ms vs video. Loopback delay (+109.5 ms on this Realtek output) is self-calibrated per device. Confirmed by the user ("sound is synced"). |
| 4 | Turning mic or desktop audio off removes it from the next clip | **Pass** | Mic off → clip had only a *Desktop* track; desktop off + mic on → only *Microphone*; both off → video only. |
| 5 | Clip length / hotkey / fps changes apply without restart | **Pass** | Changed to 15 s + 30 fps live → next clip 15.02 s at 30 fps. Hotkey changed to Ctrl+Shift+S and custom shortcuts added, all live. |
| 6 | Spamming F8 5× saves 5 valid files with unique names | **Pass** | 5 saves 120 ms apart → `…08-48-18.mp4` and `(2)`…`(5)`, each 30.00–30.02 s, 4 streams, zero decode errors. |
| 7 | Library shows clips, thumbnails load fast, trim saves a correct new file | **Pass** | Library: search, sort, thumbnails, hover scrub, rename, delete-to-Recycle-Bin with confirm. Lossless trim of 10 s in 0.19 s starting exactly on frame 360 (6.000 s); re-encode trim with mic muted kept only the desktop track; names `(trimmed)`, `(trimmed) (2)`, never overwriting. |
| 8 | Closing hides to tray; Quit kills FFmpeg and cleans the temp buffer | **Pass** | Close → window hidden, process and recording continue. Quit (`glint.exe --quit`, the same exit path as the tray's Quit) → Glint and FFmpeg gone in < 1 s, buffer 3 files → 0. Force-killing Glint also leaves no FFmpeg (Job Object). |
| 9 | Works on Windows 10 (Acrylic) and Windows 11 (Mica) | Windows 11 **Pass**; Windows 10 **not verified** | Mica applied on Windows 11. The Acrylic fallback is implemented (build < 22000 or Mica failure) but no Windows 10 machine was available. |
| 10 | Works with NVIDIA, AMD, Intel and no-GPU-encoder machines | NVIDIA **Pass**; x264 **partly verified**; AMD / Intel **not verified** | NVENC zero-copy in daily use. x264 passes the startup 1-frame test and is selected when forced in Settings (`libx264 -preset ultrafast`), but a full-length x264 recording wasn't checked here, because it would load the CPU while the PC was in use. Each encoder is probed at startup and failures fall through to the next; no AMD or Intel GPU was available. |
| 11 | Performance targets met and reported | **Pass** | 0.8–1.0 % CPU, 108 MB (tray) / ~150 MB (window open), save 0.62 s (30 s) / 0.80–0.88 s (60 s), cold start 0.65 s, window open 34 ms. See README → Performance. |
| 12 | No console windows ever flash | **Pass** | Every FFmpeg process (recorder, saves, trims, thumbnails, encoder tests) is spawned with `CREATE_NO_WINDOW` inside the Job Object; its console host runs with no window. |

## 1.2.0 additions (2026-12-06, same machine)

| Change | Result | Evidence |
|---|---|---|
| Webcam placed anywhere (x, y, width, aspect) and shaped (rounded, square, circle) | **Pass** | Editor save → clip has a 528 px circle at exactly (1250, 552) as shown; default box gives the rounded 422×238 overlay bottom-right. 1.1 corner/size settings migrate (small + top-left → x 0.014, y 0.025, w 0.16). |
| Full-screen layout editor | **Pass** | Window covers the recorded display exactly (1920×1080 physical); drag, corner resize, circle aspect lock and Enter-to-save driven over CDP; main window returns after save. |
| Shape change needs no restart | **Pass** | Mask rebuilt on the next camera frame; position/size changes restart only what they must. |
| Clip length and validity with the camera on | **Pass** | 30.02 s, 60 fps, 3 audio tracks, decodes with zero errors. |
| Cost with the camera on | **Measured** | Recording FFmpeg 2.6% CPU / 255 MB (was 311 MB before uploading frames back for NVENC), camera FFmpeg ~0.5–1% / 33 MB, Glint 0.15% in the tray. |

## 1.2.1 additions (2026-12-06, same machine)

| Change | Result | Evidence |
|---|---|---|
| OBS-style layout editor (live screen preview, Sources/Transform docks) | **Pass** | Live screen shown at 1280 px / 24 fps; the editor window is excluded from capture, so it isn't in its own preview or in clips. Drag snapped to (220, 44); Circle gave 422×422; Esc closed it and stopped the preview FFmpeg. Costs ~5% CPU / 300 MB only while open. |
| Copy a clip (menu, player) | **Pass** | `copy_clip` puts the file on the clipboard as CF_HDROP; Windows reports one file drop with a backslash path. |
| Webcam on/off shortcut | **Pass** | Bound Ctrl+Alt+Shift+F10, pressed it: `webcam` went true → false. |
| Tray "Arrange webcam…" | **Not verified** | Calls the same `layout::open` as Settings, off the event loop; not clicked in the tray here. |
| Thumbnail retry | **Pass** | With the clip file exclusively locked the thumbnail failed, then loaded on the third retry once unlocked. |
| Installer | **Pass** | `Glint_1.2.1_x64-setup.exe /S` over 1.2.0 → 1.2.1 running, recording with the camera. |

## 1.3.0 additions (2026-12-06, same machine)

| Change | Result | Evidence |
|---|---|---|
| Game-aware clip names (`{game} {date} {time}`) | **Pass** | Notepad in front → "Notepad 2026-12-06 17-28-47.mp4"; the game is stored as `glint_game` MP4 metadata, survives lossless and re-encoded trims, and fills the Library's game filter. Old default pattern migrated (settings v4). |
| Recording (start / stop) | **Pass** | 15.41 s at 1080p60 with 3 audio tracks; audio−video offset 277.8 ms vs 288.9 ms for a clip of the same moment (the offset is the test sound's own playback latency). |
| Long recordings switch to 720p after a minute | **Pass** | 77.4 s at 1280x720 60 fps, decodes with zero errors. Conversion runs on its own thread; the buffer went 32 → 18 segments mid-recording as batches finished, so it stays bounded. 720p sync 274.6 ms (same as a clip). |
| Streaming (RTMP) | **Pass** | Local RTMP server received 27.5 s of 1080p60 H.264 + AAC at 6421 kbps, 0 dropped, decodes cleanly; stream FFmpeg 6.8% CPU / 222 MB; clips keep working while live; sync 308.8 ms vs 308.9 ms for a clip during the stream. |
| Stream key never in plain text | **Pass** | Stored DPAPI-encrypted in `stream.key` (246 bytes); not in settings.json, never sent to the UI or logged. |
| Shrink for Discord | **Pass** | 63.3 MB 30 s 1080p60 clip → "… (Discord).mp4", 9.23 MB at 720p in 5.9 s, put on the clipboard; original untouched. |
| Screenshot key | **Pass** | `take_screenshot` → 1920x1080 PNG named like a clip, in the clips folder. |
| Copy new clips | **Pass** | With the setting on, the saved clip was on the clipboard as a file drop (CF_HDROP) right after saving. |
| Keep going after the key (5 s) | **Pass** | Pressed at 17:54:00.7; the clip finished at 17:54:06.3 and holds the 30 s up to 5 s after the press. |
| Favourites | **Pass** | Star saved in `favorites.json`, shown on the card and in the player; the Library's "Favourites (1)" filter showed exactly that clip. Renames carry the star; deletes drop it. |

## 1.3.1 additions (2026-12-06, same machine)

| Change | Result | Evidence |
|---|---|---|
| Library cards all the same width | **Pass** | Cards are `<button>`s and sized to their names, so long names made wider cards that overlapped; now `width: 100%`. Checked on screen with 16 clips. |
| Newest clips first everywhere | **Pass** | Home's "Recent clips" showed the oldest three because the list wasn't sorted on load; now the newest three. |
| Library grouped by day | **Pass** | "Today · 16 clips · 336 MB" heading when sorted by date; cards under it show only the time. Size sorts stay ungrouped. |
| Select several clips | **Pass** | Ctrl+click then Shift+click selected 4; "4 selected · 99.5 MB"; Copy put all 4 files on the clipboard (CF_HDROP); Esc cleared it. Ctrl+A selects all shown. |
| Delete several clips | **Pass** | 2 selected → "Delete 2 clips?" dialog → both moved to the Recycle Bin, 16 → 14 in the Library. |
| Player next / previous clip | **Pass** | Opened the first clip (1 / 14), pressed `]` → the second (2 / 14), in the Library's order. |
| Player shortcuts sheet | **Pass** | `?` and the keyboard button open the list; Close returns to the player. |
| Free space on Home | **Pass** | "336 MB of clips · 214 GB free"; under 10 GB (or 5%) free a warning card replaces it. The warning itself was not triggered here. |
| Tray "Take screenshot" | **Not verified** | Calls the same `screenshot::request` as the key; not clicked in the tray here. |

## 1.4.0 additions (2026-12-06, same machine)

| Change | Result | Evidence |
|---|---|---|
| Join clips | **Pass** | Two 30 s 1080p60 clips → "… (joined).mp4", 60.0 s, 1920x1080, three audio tracks named Mixed / Desktop / Microphone, game name kept, decodes with zero errors, 18 s on NVENC. A 720p + 1080p pair → 107.4 s at 1280x720 (the first clip's size), zero errors. Originals untouched. |
| Join is always re-encoded | **Decided** | A stream-copy join was tried first: Glint clips start on a keyframe up to ~1 s before the saved moment and hide that lead-in with an edit list, which concat can't carry, so 64 frames overlapped at the seam (non-monotonic timestamps). Re-encoding on the GPU fixes it. |
| GIF from a clip | **Pass** | 4 s of a 1080p clip → 480x270, 15 fps, 60 frames, looping, 1.5 MB in 2 s, put on the clipboard. Over 15 s is refused with a message. |
| Save frame as a picture | **Pass** | 1920x1080 PNG named "<clip> at 0m12s.png" next to the clip in 0.5 s, put on the clipboard. A time past the end is pulled back inside the clip. |
| Playback speed | **Pass** | `=` twice → 2×, `video.playbackRate` 2; the button cycles 1 / 1.5 / 2 / 0.25 / 0.5×. |
| Thumbnail retry / startup order | **Partial** | The asset folders are now allowed before anything else at startup, and a thumbnail that fails to load is regenerated and retried (up to 6 times); the test copy logs no asset errors. But the installed copy still logs "asset protocol not configured" for one cached thumbnail of an older clip (7 times per start, as in every version since 1.0.0). The file exists, isn't locked and loads fine in the test copy; the cause is not found yet. |

## 1.5.0 additions (2026-12-07, same machine)

| Change | Result | Evidence |
|---|---|---|
| Play time / Games page | **Pass** | A window run from `steamapps\common\Glint Test Game` was detected as "Glint Test Game" within one 5 s tick; after it closed the Games page showed 20 s today / this week / all time and "last played". Reset cleared it (`play_stats` → `[]`). |
| Clip only while playing | **Pass** | Turned on with no game in front: after ~30 s the buffer paused and Home / the sidebar said "Waiting for a game". When the test game came to the front, recording resumed by itself (`state: recording`, `waiting: false`). |
| Crosshair overlay | **Pass** | Turning it on opened a 35 px (at 125%: 28 px) layered window centred on the display, visible, display affinity 0x11 (excluded from capture). A Glint screenshot taken while it was up has no crosshair in the centre. Turning it off closed the window. Every style draws, with corners clear (`draws_each_style`). |
| Crosshair settings | **Pass** | Style, colour (six presets + custom), length / thickness / gap and outline, with a live preview; "Crosshair on / off" is a shortcut action. |

## NEVER-DO list

| Rule | Status |
|---|---|
| No video re-encode on normal save | Kept: segments joined with `-c copy`; only audio is encoded. Re-encoding happens only when asked (trim, Shrink for Discord, join, GIF) into a new file, or for recordings past a minute when "Long recordings at 720p" is on. |
| No growing buffer file / unlimited segments | Kept: 2 s segments, older than clip length + 4 s deleted. |
| Never block the UI or the hotkey handler | Kept: saves, trims and shortcut actions run on background threads. |
| No Electron / OBS / web capture | Kept: Tauri + FFmpeg `ddagrab` + WASAPI. |
| No CDN | Kept: Inter, Lucide and all assets are bundled; CSP allows only local sources. |
| Never overwrite or delete a clip without confirmation | Kept: trims and renames use unique names; delete asks first and uses the Recycle Bin. |
| Save only into the chosen folder | Kept: clips are written only to the output folder (recreated if it was deleted). |
| No telemetry, accounts, uploads or network calls | Kept, with one user-started exception since 1.3.0: while the user is live, FFmpeg sends the stream to the RTMP(S) server they chose. Nothing else is ever sent. (Building from source downloads FFmpeg once.) |
| No stock-looking UI | Kept: custom controls throughout (select, segmented, slider, meters, dialogs, menus). |
| No orphan FFmpeg | Kept: Job Object with kill-on-close. |
| Don't skip the checklist | This file. |
