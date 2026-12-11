// Typed bridge to the Rust backend. Every command and event the UI uses lives here.
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Quality = "performance" | "balanced" | "quality";
export type RecState = "starting" | "recording" | "paused" | "error";
export type Route = "home" | "library" | "games" | "settings";

export type WebcamShape = "rounded" | "square" | "circle";

export interface CameraStatus {
  /** The webcam is on and recording is running. */
  enabled: boolean;
  /** Frames are arriving. */
  live: boolean;
  name: string | null;
  error: string | null;
}

/** The display shown in the layout editor (physical pixels). */
export interface LayoutInfo {
  width: number;
  height: number;
  name: string;
}

export interface CameraInfo {
  id: string;
  name: string;
}

export type BindAction = "save" | "marker" | "record" | "recpause" | "stream" | "screenshot" | "pause" | "mic" | "webcam" | "crosshair" | "show" | "library";
export type CrosshairStyle = "cross" | "crossdot" | "dot" | "circle" | "t";

export type StreamService = "twitch" | "youtube" | "custom";

/** A plain (start/stop) recording. */
export interface RecordingStatus {
  active: boolean;
  /** Seconds since the start. */
  elapsed: number;
  /** It will be saved at 720p (ran past a minute). */
  downscaled: boolean;
  /** Stopped and being written. */
  finishing: boolean;
  /** Linux: paused (the paused time isn't recorded or counted). */
  paused?: boolean;
  /** Linux: the webcam is in this recording. */
  camera?: boolean;
  /** Linux: video size and container of the running recording. */
  width?: number;
  height?: number;
  format?: string;
}

/** Linux recording containers, quality levels and heights (0 = the display's size). */
export type RecFormat = "mp4" | "mkv" | "mov";
export type RecQuality = "clips" | "high" | "very_high" | "ultra";

export type StreamState = "off" | "connecting" | "live" | "reconnecting" | "error";

export interface StreamStatus {
  state: StreamState;
  elapsed: number;
  kbps: number;
  dropped: number;
  error: string | null;
  service: string;
  /** A stream key is saved (the key itself never reaches the UI). */
  keySet: boolean;
}

export interface Keybind {
  action: BindAction;
  accel: string;
  /** Clip length for "save" (0 = the normal clip length). */
  seconds: number;
}

export interface Settings {
  version: number;
  clipLength: number;
  fps: number;
  quality: Quality;
  monitor: string;
  encoder: string;
  webcam: boolean;
  /** "default" (the first camera) or a device id. */
  webcamDevice: string;
  /** Camera box: left/top edge as a share of the screen width/height. */
  webcamX: number;
  webcamY: number;
  /** Camera box width as a share of the screen width. */
  webcamW: number;
  /** Camera box width / height. */
  webcamAspect: number;
  webcamShape: WebcamShape;
  webcamMirror: boolean;
  desktopAudio: boolean;
  desktopVolume: number;
  micAudio: boolean;
  micVolume: number;
  micDevice: string;
  hotkey: string;
  keybinds: Keybind[];
  outputDir: string;
  filenamePattern: string;
  /** Put each new clip and screenshot on the clipboard. */
  copyAfterSave: boolean;
  /** Seconds a save keeps recording after the key (0, 5, 10, 15). */
  clipAfter: number;
  /** Recordings that run past a minute are saved at 720p. */
  recordDownscale: boolean;
  /** Keep clips only while a game is in front. */
  onlyInGames: boolean;
  crosshair: boolean;
  crosshairStyle: CrosshairStyle;
  crosshairColor: string;
  crosshairSize: number;
  crosshairThickness: number;
  crosshairGap: number;
  crosshairOutline: boolean;
  streamService: StreamService;
  /** Server URL for "custom". */
  streamServer: string;
  streamHeight: 720 | 900 | 1080;
  streamFps: 30 | 60;
  /** Video bitrate, kbps. */
  streamBitrate: number;
  startWithWindows: boolean;
  theme: "system" | "dark" | "light";
  accent: string;
  saveSound: boolean;
  /** Linux: record each game session automatically. */
  autoRecordGames: boolean;
  /** Linux recordings (Start / Stop recording): container, folder ("" = clips folder), quality, height (0 = full). */
  recFormat: RecFormat;
  recDir: string;
  recQuality: RecQuality;
  recHeight: number;
  /** Linux storage limits; 0 is off. */
  cleanupGb: number;
  cleanupDays: number;
  showToast: boolean;
}

export interface RecStatus {
  state: RecState;
  encoder: string | null;
  encoderLabel: string | null;
  zeroCopy: boolean;
  detecting: boolean;
  error: string | null;
  monitor: string | null;
  width: number;
  height: number;
  fps: number;
  buffered: number;
  clipLength: number;
  camera: CameraStatus;
}

export interface BindStatus {
  accel: string;
  ok: boolean;
  error: string | null;
}

export interface HotkeyStatus {
  accelerator: string;
  ok: boolean;
  error: string | null;
  binds: BindStatus[];
}

export interface MonitorInfo {
  id: string;
  name: string;
  width: number;
  height: number;
  x: number;
  y: number;
  primary: boolean;
  adapterIdx: number;
  outputIdx: number;
  adapterName: string;
}

export interface AudioDevice {
  id: string;
  name: string;
  isDefault: boolean;
}

export interface EncoderOption {
  id: string;
  label: string;
  available: boolean;
}

export interface ClipInfo {
  /** How many moments were marked in it. */
  markers?: number;
  path: string;
  name: string;
  size: number;
  modified: number;
  duration: number;
  width: number;
  height: number;
  fps: number;
  audioTracks: string[];
  thumb: string | null;
  /** The game it was made in, if Glint knew. */
  game: string | null;
  favorite: boolean;
}

/** Small edits saved as `<name> (edited).mp4` (Linux). */
export interface EditRequest {
  start: number;
  end: number;
  /** Remove the selection and keep what's around it. */
  cut: boolean;
  speed: number;
  /** 0–3 (1 = unchanged). */
  volume: number;
  fadeIn: number;
  fadeOut: number;
  /** "" (original), "16:9", "9:16", "1:1", "4:5", "4:3", "21:9". */
  crop: string;
  rotate: number;
  flip: boolean;
  muteDesktop: boolean;
  muteMic: boolean;
  reverse: boolean;
}

/** file:// URIs for paths, as other apps expect them in a drag. */
export function fileUris(paths: string[]): string[] {
  return paths.map((p) => "file://" + p.split("/").map(encodeURIComponent).join("/"));
}

/** True while a clip is being dragged out of Glint (so dropping it back is ignored). */
export let draggingOut = false;

/** Fills a drag so the clips can be dropped into any app (chat, folder, editor). */
export function dragClips(e: DragEvent, paths: string[], image?: Element | null) {
  if (!e.dataTransfer || !paths.length) return;
  e.dataTransfer.effectAllowed = "copy";
  e.dataTransfer.setData("text/uri-list", fileUris(paths).join("\r\n"));
  e.dataTransfer.setData("text/plain", paths.join("\n"));
  e.dataTransfer.setData("application/x-glint-clips", JSON.stringify(paths));
  draggingOut = true;
  // dragend reaches the document even if the card was re-rendered meanwhile.
  document.addEventListener("dragend", () => (draggingOut = false), { once: true, capture: true });
  if (image instanceof HTMLImageElement && image.complete && image.naturalWidth) {
    e.dataTransfer.setDragImage(image, image.width / 2, image.height / 2);
  }
}

export interface SocialRequest {
  start: number;
  end: number;
  shape: "vertical" | "square";
  layout: "fill" | "fit" | "facecam";
  speed: number;
}

export interface Mp4Info {
  /** Where a webcam was drawn: [x, y, w, h] pixels. */
  camera?: [number, number, number, number];
  /** Seconds where moments were marked while playing. */
  markers?: number[];
  duration: number;
  width: number;
  height: number;
  fps: number;
  keyframes?: number[];
  audioTracks: string[];
}

/** What the play-time tracker sees. */
export interface PlayingStatus {
  game: string | null;
  /** Clipping is paused until a game is in front. */
  waiting: boolean;
}

/** One game's play time, in seconds. */
export interface GameStat {
  name: string;
  total: number;
  week: number;
  today: number;
  /** Last played, ms since 1970. */
  last: number;
}

export interface Bootstrap {
  version: string;
  isWin11: boolean;
  /** Missing on Windows builds before 1.6. */
  platform?: "windows" | "linux";
  /** Linux: why clips can't play inside Glint (missing GStreamer plugins). */
  playbackProblem?: string | null;
  /** Linux: loopback URL prefix the Player streams clips from. */
  mediaBase?: string | null;
  /** Linux: Glint binds its shortcuts in the compositor (Hyprland). */
  compositorBinds?: boolean;
  /** False on window managers without minimize (tiling Hyprland). */
  canMinimize?: boolean;
  /** Shortcut actions this platform supports (all when missing). */
  bindActions?: BindAction[];
  route?: string | null;
  /** Linux: false when no default video player is set up. */
  canOpenExternally?: boolean;
  settings: Settings;
  status: RecStatus;
  hotkey: HotkeyStatus;
  monitors: MonitorInfo[];
  mics: AudioDevice[];
  encoders: EncoderOption[];
  downloadsDir: string;
  outputDir: string;
  desktopDevice: string | null;
  micDevice: string | null;
  /** Loopback latency compensation applied to desktop audio. */
  desktopLatencyMs: number;
  dark: boolean;
  recording: RecordingStatus;
  stream: StreamStatus;
  playing: PlayingStatus;
}

export interface Devices {
  mics: AudioDevice[];
  monitors: MonitorInfo[];
  cameras: CameraInfo[];
  desktopDevice: string | null;
  micDevice: string | null;
}

export interface SavedClip {
  clip: ClipInfo;
  elapsedMs: number;
}

export interface TrimResult {
  clip: ClipInfo;
  lossless: boolean;
}

export interface ToastPayload {
  id: number;
  kind: "saved" | "info";
  title: string;
  subtitle: string;
  path: string | null;
  thumb: string | null;
  dark: boolean;
  accent: string;
}

export interface Levels {
  desktop: number;
  mic: number;
}

export const api = {
  bootstrap: () => invoke<Bootstrap>("bootstrap"),
  status: () => invoke<RecStatus>("get_status"),
  encoders: () => invoke<EncoderOption[]>("get_encoders"),
  devices: () => invoke<Devices>("list_devices"),
  /** The webcam's latest frame: `[w u32][h u32]` + RGBA, half size unless `full`; empty when there's none. */
  webcamPreview: (full = false) => invoke<ArrayBuffer>("webcam_preview", { full }),
  settings: () => invoke<Settings>("get_settings"),
  openLayoutEditor: () => invoke<void>("open_layout_editor"),
  closeLayoutEditor: () => invoke<void>("close_layout_editor"),
  /** The layout editor's latest screen picture (JPEG bytes; empty until the first frame). */
  screenPreview: () => invoke<ArrayBuffer>("screen_preview"),
  layoutInfo: () => invoke<LayoutInfo | null>("layout_info"),
  updateSettings: (patch: Partial<Settings>) => invoke<Settings>("update_settings", { patch }),
  saveClip: () => invoke<void>("save_clip"),
  /** Linux: a vertical / square copy of a clip's selection. */
  exportSocial: (path: string, req: SocialRequest) => invoke<ClipInfo>("export_social", { path, req }),
  editClip: (path: string, req: EditRequest) => invoke<ClipInfo>("edit_clip", { path, req }),
  /** Opens any video (path or file:// URI) for playing and editing. */
  openVideo: (path: string) => invoke<ClipInfo>("open_video", { path }),
  /** Linux: CPU (% of one core) and memory (MB) of the recorder and of Glint. */
  recorderLoad: () =>
    invoke<{ recorderCpu: number; recorderMb: number; glintCpu: number; glintMb: number; cores: number }>("recorder_load"),
  /** Linux: save only the last `secs` seconds. */
  saveClipLen: (secs: number) => invoke<void>("save_clip_len", { secs }),
  /** Linux: what the storage limits would move to the Trash now, and doing it. */
  cleanupPreview: () => invoke<{ paths: string[]; bytes: number }>("cleanup_preview"),
  cleanupNow: () => invoke<{ paths: string[]; bytes: number }>("cleanup_now"),
  /** Pauses or resumes the replay buffer (clipping). */
  toggleRecording: () => invoke<boolean>("toggle_recording"),
  /** Starts or stops a plain recording. */
  record: () => invoke<RecordingStatus>("record_toggle"),
  recordingStatus: () => invoke<RecordingStatus>("recording_status"),
  /** Linux: pauses or resumes the running recording. */
  recordPause: () => invoke<RecordingStatus>("record_pause"),
  /** Goes live or ends the stream. */
  stream: () => invoke<StreamStatus>("stream_toggle"),
  streamStatus: () => invoke<StreamStatus>("stream_status"),
  /** Saves the stream key encrypted; an empty key removes it. */
  setStreamKey: (key: string) => invoke<StreamStatus>("set_stream_key", { key }),
  redetect: () => invoke<void>("redetect_encoders"),
  listClips: () => invoke<ClipInfo[]>("list_clips"),
  thumb: (path: string) => invoke<string>("clip_thumb", { path }),
  sprite: (path: string) => invoke<string>("clip_sprite", { path }),
  details: (path: string) => invoke<Mp4Info>("clip_details", { path }),
  open: (path: string) => invoke<void>("open_clip", { path }),
  reveal: (path: string) => invoke<void>("reveal_clip", { path }),
  /** Puts the clip file on the clipboard, for pasting into a chat or folder. */
  copy: (path: string) => invoke<void>("copy_clip", { path }),
  copyMany: (paths: string[]) => invoke<void>("copy_clips", { paths }),
  /** Joins clips end to end into a new clip, in the order given. */
  join: (paths: string[]) => invoke<ClipInfo>("join_clips", { paths }),
  /** A GIF of start..end seconds next to the clip (on the clipboard too); returns its path. */
  gif: (path: string, start: number, end: number) => invoke<string>("make_gif", { path, start, end }),
  /** The frame at `t` seconds as a PNG next to the clip (on the clipboard too); returns its path. */
  frame: (path: string, t: number) => invoke<string>("save_frame", { path, t }),
  /** Free and total bytes on the clips folder's drive. */
  playStats: () => invoke<GameStat[]>("play_stats"),
  forgetGame: (name: string) => invoke<GameStat[]>("forget_game", { name }),
  diskSpace: () => invoke<{ free: number; total: number } | null>("disk_space"),
  openFolder: () => invoke<void>("open_folder"),
  /** A copy under Discord's 10 MB limit (re-encoded), also put on the clipboard. */
  shrink: (path: string) => invoke<ClipInfo>("shrink_clip", { path }),
  setFavorite: (path: string, on: boolean) => invoke<ClipInfo>("set_favorite", { path, on }),
  screenshot: () => invoke<void>("take_screenshot"),
  rename: (path: string, name: string) => invoke<ClipInfo>("rename_clip", { path, name }),
  remove: (path: string) => invoke<void>("delete_clip", { path }),
  /** On Linux the trimmed file replaces the original (sent to the Recycle Bin) unless `keep`. */
  trim: (path: string, start: number, end: number, muteDesktop: boolean, muteMic: boolean, keep = false) =>
    invoke<TrimResult>("trim_clip", { path, start, end, muteDesktop, muteMic, keep }),
  setMeters: (active: boolean) => invoke<void>("set_meters", { active }),
  suspendHotkey: (suspended: boolean) => invoke<void>("suspend_hotkey", { suspended }),
  toastDone: () => invoke<void>("toast_done"),
  minimize: () => invoke<void>("window_minimize"),
  hide: () => invoke<void>("window_hide"),
  showMain: (route?: Route) => invoke<void>("show_main_window", { route: route ?? null }),
  log: (level: "info" | "warn" | "error", message: string) =>
    invoke<void>("log_from_ui", { level, message }).catch(() => {}),
};

export interface EventMap {
  status: RecStatus;
  settings: Settings;
  hotkey: HotkeyStatus;
  levels: Levels;
  "clip-saved": SavedClip;
  "save-error": string;
  "clips-changed": null;
  "encoders-changed": null;
  navigate: Route;
  theme: "dark" | "light";
  "window-visibility": boolean;
  toast: ToastPayload;
  "toast-thumb": { id: number; thumb: string };
  recording: RecordingStatus;
  stream: StreamStatus;
  playing: PlayingStatus;
}

/** Subscribes to a backend event; returns an unsubscribe function. */
export function on<K extends keyof EventMap>(event: K, handler: (payload: EventMap[K]) => void): () => void {
  let un: UnlistenFn | null = null;
  let dead = false;
  listen<EventMap[K]>(event, (e) => handler(e.payload)).then((u) => {
    if (dead) u();
    else un = u;
  });
  return () => {
    dead = true;
    un?.();
  };
}

/** A local file (clip or cached thumbnail) as a URL the webview can load. */
export const fileUrl = (path: string) => convertFileSrc(path);

/** Turns an invoke rejection into a readable message. */
export function errText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e && typeof e === "object" && "message" in e) return String((e as { message: unknown }).message);
  return "Something went wrong";
}
