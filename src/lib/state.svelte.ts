// App-wide reactive state, fed by `bootstrap` and kept current by backend events.
import {
  api,
  on,
  errText,
  type AudioDevice,
  type BindAction,
  type CameraInfo,
  type ClipInfo,
  type EncoderOption,
  type HotkeyStatus,
  type MonitorInfo,
  type RecStatus,
  type RecordingStatus,
  type StreamStatus,
  type PlayingStatus,
  type Route,
  type Settings,
} from "./api";
import { applyAccent, applyTheme } from "./theme";

class AppState {
  ready = $state(false);
  version = $state("");
  isWin11 = $state(true);
  platform = $state<"windows" | "linux">("windows");
  /** Set when the webview can't play clips (Linux without GStreamer plugins). */
  playbackProblem = $state<string | null>(null);
  /** Linux: clips play from this loopback prefix (WebKitGTK can't stream asset://). */
  mediaBase = $state<string | null>(null);
  compositorBinds = $state(false);
  canMinimize = $state(true);
  canOpenExternally = $state(true);
  bindActions = $state<BindAction[] | null>(null);
  settings = $state<Settings | null>(null);
  status = $state<RecStatus | null>(null);
  recording = $state<RecordingStatus>({ active: false, elapsed: 0, downscaled: false, finishing: false });
  /** The game in front, and whether clipping waits for one. */
  gaming = $state<PlayingStatus>({ game: null, waiting: false });
  /** The Library opens filtered to this game (set by the Games page). */
  libraryGame = $state<string | null>(null);
  stream = $state<StreamStatus>({ state: "off", elapsed: 0, kbps: 0, dropped: 0, error: null, service: "", keySet: false });
  hotkey = $state<HotkeyStatus>({ accelerator: "F8", ok: true, error: null, binds: [] });
  monitors = $state<MonitorInfo[]>([]);
  mics = $state<AudioDevice[]>([]);
  cameras = $state<CameraInfo[]>([]);
  /** False until the first device refresh (the camera list isn't in bootstrap). */
  camerasLoaded = $state(false);
  desktopDevice = $state<string | null>(null);
  micDevice = $state<string | null>(null);
  encoders = $state<EncoderOption[]>([]);
  outputDir = $state("");
  downloadsDir = $state("");
  dark = $state(true);
  visible = $state(true);

  route = $state<Route>("home");
  kbpsHistory = $state<number[]>([]);
  /** Clip open in the player, if any (overlays the current page). */
  playing = $state<ClipInfo | null>(null);
  /** The order the player steps through with next/previous (paths); all clips if null. */
  queue = $state<string[] | null>(null);

  clips = $state<ClipInfo[]>([]);
  clipsLoaded = $state(false);
  /** Saves in flight started from the UI. */
  saving = $state(0);
  /** Right-click menu, rename and delete dialogs for a clip (shared by every page). */
  clipMenu = $state<{ x: number; y: number; clip: ClipInfo } | null>(null);
  renaming = $state<ClipInfo | null>(null);
  deleting = $state<ClipInfo | null>(null);
  /** Short-lived banner text for errors that don't belong to a field. */
  notice = $state<{ text: string; tone: "error" | "info" } | null>(null);

  #noticeTimer: ReturnType<typeof setTimeout> | undefined;

  async init() {
    const b = await api.bootstrap();
    this.version = b.version;
    this.isWin11 = b.isWin11;
    this.platform = b.platform ?? "windows";
    this.playbackProblem = b.playbackProblem ?? null;
    this.mediaBase = b.mediaBase ?? null;
    this.compositorBinds = b.compositorBinds ?? false;
    this.canMinimize = b.canMinimize ?? true;
    this.canOpenExternally = b.canOpenExternally ?? true;
    this.bindActions = b.bindActions ?? null;
    document.documentElement.dataset.platform = this.platform;
    this.settings = b.settings;
    this.status = b.status;
    this.recording = b.recording;
    this.stream = b.stream;
    this.gaming = b.playing;
    this.hotkey = b.hotkey;
    this.monitors = b.monitors;
    this.mics = b.mics;
    this.encoders = b.encoders;
    this.outputDir = b.outputDir;
    this.downloadsDir = b.downloadsDir;
    this.desktopDevice = b.desktopDevice;
    this.micDevice = b.micDevice;
    this.dark = b.dark;
    applyTheme(b.dark);
    applyAccent(b.settings.accent);
    if (b.route) this.navigate(b.route);

    on("status", (s) => (this.status = s));
    on("recording", (r) => (this.recording = r));
    on("stream", (s) => {
      this.stream = s;
      // The last ~90 s of upload rate, for the Home graph.
      if (s.state === "live") this.kbpsHistory = [...this.kbpsHistory.slice(-89), s.kbps];
      else if (s.state === "off" || s.state === "error") this.kbpsHistory = [];
    });
    on("playing", (p) => (this.gaming = p));
    on("hotkey", (h) => (this.hotkey = h));
    on("settings", (s) => {
      this.settings = s;
      applyAccent(s.accent);
    });
    on("theme", (t) => {
      this.dark = t === "dark";
      applyTheme(this.dark);
    });
    on("window-visibility", (v) => {
      this.visible = v;
      // The hidden window's WebView is suspended: catch up on anything missed.
      if (v) this.resync();
    });
    on("navigate", (r) => this.navigate(r));
    on("encoders-changed", async () => (this.encoders = await api.encoders()));
    on("clips-changed", () => this.loadClips());
    on("clip-saved", ({ clip }) => {
      this.saving = Math.max(0, this.saving - 1);
      this.upsertClip(clip);
    });
    on("save-error", (e) => {
      this.saving = Math.max(0, this.saving - 1);
      this.flash(e, "error");
    });

    this.ready = true;
    this.loadClips();
  }

  /** Re-reads live state after the window was hidden (and its page suspended). */
  async resync() {
    try {
      const [st, b] = await Promise.all([api.status(), api.bootstrap()]);
      this.status = st;
      this.recording = b.recording;
      this.stream = b.stream;
      this.gaming = b.playing;
      this.settings = b.settings;
      this.hotkey = b.hotkey;
      applyAccent(b.settings.accent);
      if (b.dark !== this.dark) {
        this.dark = b.dark;
        applyTheme(b.dark);
      }
    } catch {
      /* the next event brings it up to date */
    }
    this.loadClips();
  }

  async loadClips() {
    try {
      this.clips = (await api.listClips()).sort((a, b) => b.modified - a.modified);
    } catch (e) {
      api.log("warn", `list clips: ${errText(e)}`);
    } finally {
      this.clipsLoaded = true;
    }
  }

  upsertClip(clip: ClipInfo) {
    const rest = this.clips.filter((c) => c.path !== clip.path);
    this.clips = [clip, ...rest].sort((a, b) => b.modified - a.modified);
  }

  async refreshDevices() {
    try {
      const d = await api.devices();
      this.mics = d.mics;
      this.monitors = d.monitors;
      this.cameras = d.cameras;
      this.camerasLoaded = true;
      this.desktopDevice = d.desktopDevice;
      this.micDevice = d.micDevice;
    } catch (e) {
      api.log("warn", `devices: ${errText(e)}`);
    }
  }

  /** Applies a settings change optimistically; the backend's reply is authoritative. */
  async update(patch: Partial<Settings>): Promise<string | null> {
    if (this.settings) this.settings = { ...this.settings, ...patch };
    try {
      this.settings = await api.updateSettings(patch);
      if (patch.outputDir !== undefined) {
        const b = await api.bootstrap();
        this.outputDir = b.outputDir;
      }
      return null;
    } catch (e) {
      // Reload the real values (e.g. a hotkey that couldn't be registered is reverted).
      const b = await api.bootstrap();
      this.settings = b.settings;
      this.hotkey = b.hotkey;
      return errText(e);
    }
  }

  #lastSaveStart = 0;

  async saveNow(secs?: number) {
    this.saving += 1;
    this.#lastSaveStart = Date.now();
    try {
      await (secs ? api.saveClipLen(secs) : api.saveClip());
    } catch (e) {
      this.saving = Math.max(0, this.saving - 1);
      this.flash(errText(e), "error");
    }
    // Safety: never leave the button spinning if an event is missed.
    setTimeout(() => {
      if (Date.now() - this.#lastSaveStart >= 15000) this.saving = 0;
    }, 15000);
  }

  async togglePause() {
    try {
      await api.toggleRecording();
    } catch (e) {
      this.flash(errText(e), "error");
    }
  }

  /** Called after a clip was renamed or deleted, so open views follow along. */
  clipRenamed(from: string, to: ClipInfo) {
    this.clips = this.clips.map((c) => (c.path === from ? to : c));
    if (this.playing?.path === from) this.playing = to;
  }

  /** Stars or unstars a clip, updating the list in place. */
  async toggleFavorite(clip: ClipInfo) {
    try {
      const next = await api.setFavorite(clip.path, !clip.favorite);
      this.clipRenamed(clip.path, next);
    } catch (e) {
      this.flash(errText(e), "error");
    }
  }

  /** Running "Shrink for Discord" jobs, by clip path. */
  shrinking = $state<string[]>([]);

  async shrinkForDiscord(clip: ClipInfo) {
    if (this.shrinking.includes(clip.path)) return;
    this.shrinking = [...this.shrinking, clip.path];
    this.flash("Making a copy for Discord…");
    try {
      const out = await api.shrink(clip.path);
      this.upsertClip(out);
      this.flash(`Copied ${out.name} (${(out.size / 1e6).toFixed(1)} MB). Paste it into Discord.`);
    } catch (e) {
      this.flash(errText(e), "error");
    } finally {
      this.shrinking = this.shrinking.filter((p) => p !== clip.path);
    }
  }

  /** A trim or edit finished: it either replaced `from` (same path, new file) or is a new clip. */
  clipSaved(from: string, clip: ClipInfo) {
    if (clip.path === from) this.clipRenamed(from, clip);
    else this.upsertClip(clip);
  }

  clipDeleted(path: string) {
    this.clips = this.clips.filter((c) => c.path !== path);
    if (this.playing?.path === path) this.playing = null;
  }

  /** A route from the backend: a page, or "open:<path>" to play a video. */
  navigate(r: string) {
    if (r.startsWith("open:")) {
      this.openVideo(r.slice(5));
      return;
    }
    this.playing = null;
    this.route = r as Route;
  }

  /** Opens any video file in the Player (picked, dropped, or `glint <file>`). */
  async openVideo(path: string) {
    const other = !/\.(mp4|m4v|mov)$/i.test(path.split("?")[0]);
    if (other) this.flash("Opening… other formats are copied into an MP4 first");
    try {
      const clip = await api.openVideo(path);
      this.queue = null;
      this.playing = clip;
      if (other) this.flash(`Copied into your clips as “${clip.name}”`);
    } catch (e) {
      this.flash(errText(e), "error");
    }
  }

  go(route: Route) {
    this.playing = null;
    this.route = route;
  }

  flash(text: string, tone: "error" | "info" = "info") {
    this.notice = { text, tone };
    clearTimeout(this.#noticeTimer);
    this.#noticeTimer = setTimeout(() => (this.notice = null), 5000);
  }
}

export const app = new AppState();
