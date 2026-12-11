<p align="center">
  <img src="assets/logo/icon-256.png" width="112" alt="Glint logo">
</p>

<h1 align="center">Glint</h1>

<p align="center"><b>Press a key. Keep the moment.</b><br>A fast, quiet clip recorder for Windows and Linux.</p>

<p align="center">
  <a href="https://github.com/Johnnycarriere215/Glint/releases/tag/v1.5.0"><b>Download for Windows</b></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/Johnnycarriere215/Glint/releases/latest"><b>Download for Linux</b></a>
</p>

<p align="center">
  <img alt="Windows 10 and 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-1f1f24">
  <img alt="Linux (Wayland)" src="https://img.shields.io/badge/Linux-Wayland-1f1f24">
  <img alt="Version 1.8.0" src="https://img.shields.io/badge/version-1.8.0-1f1f24">
  <img alt="MIT license" src="https://img.shields.io/badge/license-MIT-1f1f24">
</p>

<p align="center">
  <img src="docs/screenshots/home.png" width="820" alt="Glint's Home screen: recording the last 30 seconds, with a Save clip now button">
</p>

---

Something great just happened in your game. With Glint running, you press **F8** and the last
30 seconds are already saved as a video, sound and all. No recording to start beforehand, no
waiting, no editing to find the good part.

Glint sits quietly in your tray, uses almost none of your PC's power, and never asks you to make an
account or upload anything. Your clips stay on your computer. When you want more, it also records
for as long as you like and streams to Twitch or YouTube.

## What you get

- **Instant clips.** Press F8 and the clip is saved in about a second, without interrupting your game.
- **Named after your game.** Clips are named after the game you're playing ("Apex Legends
  2026-12-06 …"), and the library filters by game.
- **Record anything.** Start a recording and stop it whenever you like; clips keep working while you
  record. On Windows, recordings longer than a minute are saved at 720p to keep files small; on Linux
  they keep full quality (see below).
- **Go live.** Stream to Twitch, YouTube or any RTMP server, webcam included, while you keep
  clipping.
- **Your voice and your game.** Records your game audio and your microphone, kept on separate tracks
  so you can adjust either one later.
- **Your face, if you want it.** Add your webcam to your clips, and drag it wherever you want it
  in a live preview of your display, OBS style: any size, rounded, square or round.
- **Light on your PC.** Uses your graphics card to record, so your frame rate stays where it was.
- **Clips at your fingertips.** Browse, play, trim and rename your clips in a built-in library,
  grouped by day. On Linux a trim or edit replaces the clip, and the old version goes to the
  Recycle Bin so you don't have to delete it yourself (on Windows the original is kept). Star your favourites so they're easy to
  find, and select several clips at once to copy, star, join or delete them together.
- **Join clips into one.** Pick a few clips and join them, oldest first, into a single video with
  every audio track kept. The originals stay as they are.
- **A player that keeps up.** Step through your clips with the arrow buttons or `[` `]`, play at
  0.25× to 2×, and press `?` for every shortcut.
- **Made for sharing.** Copy a clip and paste it straight into Discord, or let Glint make a copy
  under Discord's 10 MB limit in a few seconds. New clips can go on the clipboard by themselves.
- **GIFs and stills.** Turn up to 15 seconds of a clip into a GIF, or save the frame on screen as a
  full-size picture. Both land next to your clips and on your clipboard.
- **Catch the whole moment.** A clip can keep recording for a few seconds after you press the key,
  for when the good part is still happening. A screenshot key saves a PNG next to your clips.
- **See how much you play.** The Games page counts the time you spend in each game: today, this
  week and all time, with a jump to that game's clips. It's counted and kept on your PC.
- **Clip only while playing.** Turn it on and Glint pauses clipping when no game is in front, then
  picks up again the moment you start one, so it isn't recording your desktop all day.
- **A crosshair, if your game lacks one.** Pick a cross, a dot, a circle or a T, its colour, size,
  thickness and gap, and Glint draws it in the middle of your screen. It never shows up in your
  clips, screenshots or streams.
- **Your keys, your way.** Change the clip key, or add more: save a shorter clip, start a recording,
  go live, take a screenshot, pause, mute your mic, turn the webcam or the crosshair on or off.
- **Private by design.** No account, no cloud, no tracking, no data collection. Glint never
  connects to the internet, unless you go live: then it sends your stream to the service you
  chose, and nothing else.

## A look around

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/settings.png" alt="Settings, Sources: screen, webcam, desktop audio and microphone"></td>
    <td width="50%"><img src="docs/screenshots/home-light.png" alt="Home screen in the light theme"></td>
  </tr>
  <tr>
    <td align="center"><sub>Choose what gets recorded: screen, webcam, game audio, mic</sub></td>
    <td align="center"><sub>Light or dark, following Windows</sub></td>
  </tr>
</table>

## Get started

1. [Download the Glint installer for Windows](https://github.com/Johnnycarriere215/Glint/releases/tag/v1.5.0)
   (`Glint_1.5.0_x64-setup.exe`) and run it. No admin rights needed.
2. Glint appears in your system tray and starts recording right away.
3. Play. When something happens worth keeping, press **F8**. The clip lands in your **Downloads** folder.

Open Glint from the Start menu to see your clips or change settings: clip length (15 seconds to
5 minutes), frame rate, quality, where clips are saved, and what gets recorded.

**On Linux:** [download the latest release](https://github.com/Johnnycarriere215/Glint/releases/latest)
(`glint-<version>-linux-x86_64.tar.gz`), unpack it and run `scripts/install-linux.sh` inside it. It
installs for your user, no root needed. You'll need `gpu-screen-recorder ffmpeg wl-clipboard libnotify
webkit2gtk-4.1 gst-plugins-good gst-libav grim` from your package manager.

> Windows may show a SmartScreen warning the first time, because Glint is a new app without a
> paid code-signing certificate. Click **More info → Run anyway**.

## Questions

**Is it really free?** Yes. Glint is free and open source.

**Does it slow down my games?** In testing, no. Glint records with the video engine built into your
graphics card (NVIDIA, AMD or Intel), so your game keeps its frame rate. Glint itself typically uses
around 1% of your CPU.

**Where do my clips go?** Your Downloads folder by default, as standard MP4 files that play anywhere:
Windows Media Player, VLC, Discord, phones. You can choose another folder in Settings.

**Can I share clips?** Clips are regular video files, so drag them into Discord, a chat or any upload
site you like. Or use **Copy** and paste. Too big for Discord? **Shrink for Discord** makes a copy
under 10 MB. Want a GIF? Set In and Out in the player (15 seconds or less) and press **GIF**.

**How do I stream?** In Settings → Streaming, pick Twitch, YouTube or a custom server and paste your
stream key (it's stored encrypted on your PC). Then press **Go live** on Home, in the tray or with a
shortcut.

**How does Glint know I'm playing?** Every few seconds it checks what's in front: something
installed by Steam, Epic, GOG, Xbox or Riot, or anything else that fills the whole
screen and isn't a browser or video player. Nothing is sent anywhere; play time stays in Glint's
folder on your PC, and you can reset any game on the Games page.

**Why can't I see the crosshair in my game?** It's drawn over borderless and windowed games. A game
in exclusive full screen covers it; switch the game to borderless (often called "windowed full
screen") in its video settings.

**How do I close it?** Closing the window keeps Glint running in the tray so F8 keeps working.
To exit completely, right-click the tray icon and choose **Quit**.

**How do I uninstall it?** Windows Settings → Apps → Glint → Uninstall.

## Build it yourself

Glint is built with [Tauri](https://tauri.app), Rust and Svelte, and records with [FFmpeg](https://ffmpeg.org).
You'll need Node.js 20+, Rust and the Visual Studio C++ Build Tools. If you want to change something,
[AGENTS.md](AGENTS.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explain how it fits together.

```powershell
npm install
npm run ffmpeg       # downloads FFmpeg
npm run tauri dev    # run it
npm run tauri build  # make the installer
```

On Linux (Wayland), Glint records with [gpu-screen-recorder](https://git.dec05eba.com/gpu-screen-recorder/about/)'s
replay buffer. Install `webkit2gtk-4.1 gst-plugins-good gst-libav gpu-screen-recorder ffmpeg wl-clipboard libnotify grim`, then:

```bash
npm install
npx tauri build
scripts/install-linux.sh   # ~/.local/bin/glint + a .desktop entry
```

On Hyprland, Glint adds its shortcuts itself while it runs (F8 saves by default; change it in
Settings > Hotkeys). On other Wayland desktops, bind a key to `glint --save` in the desktop's settings.

On Linux Glint also does:

- **Webcam overlay** with an OBS-style editor (drag, snap, size presets, corner buttons, live preview).
- **Streaming** to Twitch, YouTube or any RTMP server, with a live bitrate graph and health check.
- **Recordings like OBS:** Start / Stop recording on Home, in the tray or with a key, with a running
  timer and **Pause / Resume**. Recordings keep your display's full size and quality by default, include
  your webcam where you placed it, and have their own settings (Settings > Recordings): quality (same
  as clips, High, Very high, Ultra), resolution, format (MP4, MKV, MOV) and folder. Clips keep working
  while you record, even with clipping paused. Optional automatic recording of each game session.
- **Moment markers**: press a key while playing; the moment shows on the clip's timeline.
- **Save the last 10 s to 5 min** on demand, screenshots, and **vertical / square exports** for Shorts,
  TikTok and Reels (with your facecam on top, and slow motion).
- **Storage limits** that move old clips to the Trash (starred clips stay), and a readout of what
  recording costs.
- **Editing:** cut a part out of the middle, split at the playhead, zoom the timeline, and change
  speed, volume, fades, crop, rotation, mirror or play backwards. Edits save as a new file.
- **Any video**, not just clips: click Open video, drop a file onto Glint, or choose Open With > Glint
  in your file manager. MKV, WebM, AVI and others are copied into an MP4 first.
- **Drag clips out** of the Library or Player straight into Discord, a browser, a folder or an editor.

Each action can have its own shortcut: `glint --save [seconds]`, `--marker`, `--toggle-record`,
`--pause-record`, `--toggle-stream`, `--screenshot`, `--toggle-webcam`, `--toggle-mic`, `--toggle-pause`, `--show`,
`--library`. Screenshots need `grim`.

## License

Glint is released under the [MIT license](LICENSE). It includes FFmpeg, which is licensed separately
under the GPL; its license is installed alongside Glint.
