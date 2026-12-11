#!/usr/bin/env bash
# Installs a built Glint for the current user (no root):
#   ~/.local/bin/glint, its icons and ~/.local/share/applications/glint.desktop.
# Build first:  npm install && npx tauri build   (or: cargo tauri build)
# Needs at run time: gpu-screen-recorder, ffmpeg, wl-clipboard, libnotify (notify-send),
# gst-plugins-good + gst-libav to play clips inside Glint, and grim for screenshots.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
bin="$root/src-tauri/target/release/glint"
prefix="${PREFIX:-$HOME/.local}"

[[ -x "$bin" ]] || { echo "No build at $bin; run 'npx tauri build' first." >&2; exit 1; }

# A running Glint keeps the old binary open; ask it to quit first.
if "$prefix/bin/glint" --quit 2>/dev/null; then sleep 1; fi

install -Dm755 "$bin" "$prefix/bin/glint"
for size in 32 128 256; do
  src="$root/src-tauri/icons/${size}x${size}.png"
  [[ $size == 256 ]] && src="$root/src-tauri/icons/128x128@2x.png"
  [[ -f "$src" ]] && install -Dm644 "$src" "$prefix/share/icons/hicolor/${size}x${size}/apps/glint.png"
done

install -Dm644 /dev/stdin "$prefix/share/applications/glint.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Glint
GenericName=Clip recorder
Comment=Keeps the last moments of your screen; press F8 to save them
Exec=$prefix/bin/glint %f
Icon=glint
Terminal=false
Categories=AudioVideo;Video;Recorder;
Keywords=clip;replay;record;screen;trim;edit;video;
MimeType=video/mp4;video/x-m4v;video/quicktime;video/x-matroska;video/webm;video/x-msvideo;video/x-flv;video/mp2t;video/x-ms-wmv;video/mpeg;video/ogg;video/3gpp;
StartupWMClass=glint
Actions=save;quit;

[Desktop Action save]
Name=Save clip
Exec=$prefix/bin/glint --save

[Desktop Action quit]
Name=Quit Glint
Exec=$prefix/bin/glint --quit
EOF

command -v update-desktop-database >/dev/null && update-desktop-database -q "$prefix/share/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -qtf "$prefix/share/icons/hicolor" 2>/dev/null || true

cat <<EOF
Installed Glint to $prefix/bin/glint.

On Hyprland, Glint adds its shortcuts (F8 = save by default) as Hyprland binds while it
runs; change them in Settings > Hotkeys. Elsewhere, bind keys to these commands yourself:
  glint --save (or --save 15 for the last 15 s), --marker, --toggle-record, --toggle-stream,
  --screenshot, --toggle-webcam, --toggle-pause, --toggle-mic, --show, --library, --quit.
EOF
