<script lang="ts">
  import { onDestroy } from "svelte";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { app } from "../lib/state.svelte";
  import { api, on, errText, type BindAction, type Keybind, type Quality, type RecFormat, type RecQuality, type Settings } from "../lib/api";
  import { ACCENTS } from "../lib/theme";
  import { slide } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { ms } from "../lib/motion";
  import { resLabel, size } from "../lib/format";
  import Section from "../components/ui/Section.svelte";
  import Row from "../components/ui/Row.svelte";
  import Toggle from "../components/ui/Toggle.svelte";
  import Segmented from "../components/ui/Segmented.svelte";
  import Slider from "../components/ui/Slider.svelte";
  import Select from "../components/ui/Select.svelte";
  import Meter from "../components/ui/Meter.svelte";
  import ShortcutRecorder from "../components/ShortcutRecorder.svelte";
  import WebcamLayout from "../components/WebcamLayout.svelte";
  import Plus from "@lucide/svelte/icons/plus";
  import X from "@lucide/svelte/icons/x";
  import Video from "@lucide/svelte/icons/video";
  import Layers from "@lucide/svelte/icons/layers";
  import Keyboard from "@lucide/svelte/icons/keyboard";
  import FolderOutput from "@lucide/svelte/icons/folder-output";
  import Settings2 from "@lucide/svelte/icons/settings-2";
  import FolderOpen from "@lucide/svelte/icons/folder-open";
  import RotateCcw from "@lucide/svelte/icons/rotate-ccw";
  import Check from "@lucide/svelte/icons/check";
  import TriangleAlert from "@lucide/svelte/icons/triangle-alert";
  import Pipette from "@lucide/svelte/icons/pipette";
  import Radio from "@lucide/svelte/icons/radio";
  import Lock from "@lucide/svelte/icons/lock";
  import CrosshairIcon from "@lucide/svelte/icons/crosshair";
  import CircleDot from "@lucide/svelte/icons/circle-dot";

  const s = $derived(app.settings!);

  // ------------------------------------------------------------ helpers
  /** Saves a change; shows the backend's message if it was refused. */
  async function set(patch: Partial<Settings>) {
    const err = await app.update(patch);
    if (err) app.flash(err, "error");
  }

  // The crosshair overlay is Windows-only for now; recording settings are Linux-only.
  const linux = app.platform === "linux";
  const NAV = [
    { id: "sources", label: "Sources" },
    { id: "recording", label: "Recording" },
    ...(linux ? [{ id: "recordings", label: "Recordings" }] : []),
    { id: "streaming", label: "Streaming" },
    { id: "hotkeys", label: "Hotkeys" },
    ...(linux ? [] : [{ id: "crosshair", label: "Crosshair" }]),
    { id: "output", label: "Output" },
    { id: "general", label: "General" },
  ];

  // ------------------------------------------------------------ recordings (Linux)
  const REC_FORMATS: { value: RecFormat; label: string; detail: string }[] = [
    { value: "mp4", label: "MP4", detail: "Plays everywhere, shows in the Library" },
    { value: "mkv", label: "MKV", detail: "Like OBS: safest if the PC crashes" },
    { value: "mov", label: "MOV", detail: "For editors that prefer it" },
  ];
  const REC_QUALITIES: { value: RecQuality; label: string; detail: string }[] = [
    { value: "clips", label: "Same as clips", detail: "The clip bitrate: smallest files" },
    { value: "high", label: "High", detail: "Constant quality, medium files" },
    { value: "very_high", label: "Very high", detail: "Hard to tell from the screen" },
    { value: "ultra", label: "Ultra", detail: "Near lossless, very large files" },
  ];
  const displayH = $derived(app.status?.height || Math.max(0, ...app.monitors.map((m) => m.height)) || 1080);
  const REC_HEIGHTS = $derived(
    [0, 1440, 1080, 720]
      .filter((h) => h === 0 || h < displayH)
      .map((h) => ({ value: h, label: h ? `${h}p` : "Full" })),
  );
  async function chooseRecFolder() {
    const dir = await openDialog({ directory: true, defaultPath: s.recDir || app.outputDir, title: "Choose where recordings are saved" }).catch(
      () => null,
    );
    if (typeof dir === "string" && dir) set({ recDir: dir });
  }

  // ------------------------------------------------------------ streaming
  const SERVICES = [
    { value: "twitch" as const, label: "Twitch" },
    { value: "youtube" as const, label: "YouTube" },
    { value: "custom" as const, label: "Custom" },
  ];
  const KEY_HELP: Record<string, string> = {
    twitch: "Find it in your Twitch Creator Dashboard under Settings → Stream.",
    youtube: "Find it in YouTube Studio under Create → Go live → Stream key.",
    custom: "The key or stream name your server gave you.",
  };
  const live = $derived(app.stream);
  let keyText = $state("");
  let replacingKey = $state(false);
  let keyBusy = $state(false);
  async function saveKey(key: string) {
    keyBusy = true;
    try {
      app.stream = await api.setStreamKey(key);
      keyText = "";
      replacingKey = false;
    } catch (e) {
      app.flash(errText(e), "error");
    } finally {
      keyBusy = false;
    }
  }
  let server = $derived(s.streamServer);
  function commitServer() {
    const v = server.trim();
    if (v !== s.streamServer) set({ streamServer: v });
  }
  const goLive = () => api.stream().then((st) => (app.stream = st)).catch((e) => app.flash(errText(e), "error"));

  // ------------------------------------------------------------ recording
  const MIN_CLIP = 5;
  const MAX_CLIP = 600;
  const PRESETS = [15, 30, 60, 120, 300];
  const presetLabel = (v: number) => (v < 60 ? `${v}s` : `${v / 60}m`);
  let customMode = $state(false);
  const isCustom = $derived(customMode || !PRESETS.includes(s.clipLength));
  let customText = $derived(String(s.clipLength));
  let customField = $state<HTMLInputElement>();

  function pickLength(v: number | "custom") {
    if (v === "custom") {
      customMode = true;
      queueMicrotask(() => customField?.select());
      return;
    }
    customMode = false;
    set({ clipLength: v });
  }

  function commitCustom() {
    const n = Math.round(Number(customText.replace(/[^\d.]/g, "")));
    if (!Number.isFinite(n) || n <= 0) {
      customText = String(s.clipLength);
      return;
    }
    const v = Math.min(MAX_CLIP, Math.max(MIN_CLIP, n));
    customText = String(v);
    if (v !== s.clipLength) set({ clipLength: v });
  }

  const lengthWords = (v: number) => {
    const m = Math.floor(v / 60);
    const r = v % 60;
    if (!m) return `${v} seconds`;
    return `${m} minute${m > 1 ? "s" : ""}${r ? ` ${r} seconds` : ""}`;
  };

  // Rough buffer cost so long lengths are a conscious choice.
  const cost = $derived.by(() => {
    const sources = (s.desktopAudio ? 1 : 0) + (s.micAudio ? 1 : 0);
    const ram = ((s.clipLength + 6) * 48000 * 2 * 2 * sources) / 1048576;
    const w = app.status?.width || 1920;
    const h = app.status?.height || 1080;
    const mbps = { performance: 12, balanced: 20, quality: 35 }[s.quality] * ((w * h) / (1920 * 1080)) * Math.sqrt(s.fps / 60);
    const disk = ((s.clipLength + 4) * mbps) / 8;
    return { ram: Math.max(1, Math.round(ram)), disk: Math.round(disk) };
  });

  const QUALITY: { value: Quality; label: string; hint: string }[] = [
    { value: "performance", label: "Performance", hint: "Smallest files, lightest on the GPU" },
    { value: "balanced", label: "Balanced", hint: "Great quality at a sensible size" },
    { value: "quality", label: "Quality", hint: "Sharpest picture, larger files" },
  ];
  const qualityHint = $derived(QUALITY.find((q) => q.value === s.quality)?.hint ?? "");

  const encoderOptions = $derived([
    { value: "auto", label: "Automatic", detail: app.status?.encoderLabel ? `Using ${app.status.encoderLabel}` : "Fastest available" },
    ...app.encoders.map((e) => ({ value: e.id, label: e.label, detail: e.available ? undefined : "Not available on this PC", disabled: !e.available })),
  ]);

  const monitorOptions = $derived([
    { value: "primary", label: "Primary display" },
    ...app.monitors.map((m, i) => ({
      value: m.id,
      label: `Display ${i + 1}${m.primary ? " (primary)" : ""}`,
      detail: `${m.width}×${m.height} · ${m.adapterName}`,
    })),
  ]);

  let redetecting = $state(false);
  async function redetect() {
    redetecting = true;
    try {
      await api.redetect();
      app.flash("Testing encoders… recording restarts in a moment.");
    } catch (e) {
      app.flash(errText(e), "error");
    } finally {
      setTimeout(() => (redetecting = false), 1500);
    }
  }

  // ------------------------------------------------------------ audio
  let levels = $state({ desktop: 0, mic: 0 });
  const offLevels = on("levels", (l) => (levels = l));
  $effect(() => {
    api.setMeters(app.visible);
    return () => api.setMeters(false);
  });
  onDestroy(offLevels);
  app.refreshDevices();

  const micOptions = $derived([
    { value: "default", label: app.platform === "linux" ? "System default" : "Windows default", detail: app.mics.find((m) => m.isDefault)?.name },
    ...app.mics.map((m) => ({ value: m.id, label: m.name })),
  ]);
  const pct = (v: number) => `${Math.round(v * 100)}%`;

  // ------------------------------------------------------------ webcam
  const cam = $derived(app.status?.camera);
  const cameraOptions = $derived([
    { value: "default", label: "First available camera", detail: app.cameras[0]?.name },
    ...app.cameras.map((c) => ({ value: c.id, label: c.name })),
    // Keep a chosen camera that's unplugged right now selectable.
    ...(s.webcamDevice !== "default" && app.camerasLoaded && !app.cameras.some((c) => c.id === s.webcamDevice)
      ? [{ value: s.webcamDevice, label: "Disconnected camera", detail: "Plug it back in to use it" }]
      : []),
  ]);
  const camDescription = $derived.by(() => {
    if (!s.webcam) return "Adds your camera to a corner of every clip.";
    if (app.status?.state === "paused") return "The camera is off while recording is paused.";
    if (cam?.error) return cam.error;
    if (linux && app.stream.state !== "off" && app.stream.state !== "error")
      return "Your camera is in the stream. Clips get it back when you end the stream.";
    if (cam?.live || (linux && cam?.name)) return `Recording ${cam.name ?? "your camera"} · the camera stays on while Glint records`;
    return app.camerasLoaded && !app.cameras.length ? "No camera found. Plug one in and it's picked up automatically." : "Starting the camera…";
  });
  const SHAPES = [
    { value: "rounded" as const, label: "Rounded" },
    { value: "square" as const, label: "Square" },
    { value: "circle" as const, label: "Circle" },
  ];
  const arrange = () => api.openLayoutEditor().catch((e) => api.log("error", `layout editor: ${e}`));

  // ------------------------------------------------------------ crosshair
  const CROSS_STYLES = [
    { value: "cross" as const, label: "Cross" },
    { value: "crossdot" as const, label: "Cross + dot" },
    { value: "dot" as const, label: "Dot" },
    { value: "circle" as const, label: "Circle" },
    { value: "t" as const, label: "T" },
  ];
  const CROSS_COLORS = ["#00FF66", "#FF3B3B", "#00E5FF", "#FFE600", "#FF4DFF", "#FFFFFF"];
  let customCross = $state<HTMLInputElement>();
  const isPresetCross = $derived(CROSS_COLORS.some((c) => c.toLowerCase() === s.crosshairColor.toLowerCase()));
  const px = (v: number) => `${v} px`;
  /** Rectangles for the preview, matching how crosshair.rs draws (centre at 0,0). */
  const crossRects = $derived.by(() => {
    const t = s.crosshairThickness, g = s.crosshairGap, l = s.crosshairSize, h = t / 2;
    const r: [number, number, number, number][] = [];
    if (s.crosshairStyle === "cross" || s.crosshairStyle === "crossdot" || s.crosshairStyle === "t") {
      r.push([h + g, -h, l, t], [-h - g - l, -h, l, t], [-h, h + g, t, l]);
      if (s.crosshairStyle !== "t") r.push([-h, -h - g - l, t, l]);
      if (s.crosshairStyle === "crossdot") r.push([-h, -h, t, t]);
    }
    return r;
  });
  const crossReach = $derived(s.crosshairGap + s.crosshairSize + s.crosshairThickness + 3);

  // ------------------------------------------------------------ hotkeys
  const ALL_ACTIONS: { value: BindAction; label: string; detail: string }[] = [
    { value: "save", label: "Save a clip", detail: "Any length up to your clip length" },
    { value: "marker", label: "Mark a moment", detail: "Flags it on the timeline of clips that include it" },
    { value: "record", label: "Start / stop recording", detail: "Records until you press it again" },
    { value: "recpause", label: "Pause / resume the recording", detail: "Holds a running recording without ending it" },
    { value: "stream", label: "Go live / end stream", detail: "Uses your Streaming settings" },
    { value: "screenshot", label: "Take a screenshot", detail: "A PNG of your display, next to your clips" },
    { value: "pause", label: "Pause / resume clipping", detail: "Stops buffering until pressed again" },
    { value: "mic", label: "Mute / unmute microphone", detail: "Turns the mic track off or on" },
    { value: "webcam", label: "Webcam on / off", detail: "Shows or hides your camera in new clips" },
    { value: "crosshair", label: "Crosshair on / off", detail: "Shows or hides the crosshair overlay" },
    { value: "show", label: "Open Glint", detail: "Brings this window to the front" },
    { value: "library", label: "Open Library", detail: "Jumps straight to your clips" },
  ];
  // Actions this platform can't run stay listed (an old shortcut may use one) but can't be picked.
  const ACTIONS: { value: BindAction; label: string; detail: string; disabled?: boolean }[] = ALL_ACTIONS.map((a) =>
    (a.value === "marker" || a.value === "recpause") && !linux
      ? { ...a, detail: "Not available on Windows yet", disabled: true }
      : !app.bindActions || app.bindActions.includes(a.value)
        ? a
        : { ...a, detail: "Not available on Linux yet", disabled: true },
  );
  const binds = $derived(s.keybinds ?? []);
  let draft = $state<{ action: BindAction; seconds: number } | null>(null);

  /** Glint's other shortcuts, to refuse duplicates while recording. */
  function takenBy(except: number | "main" | "draft") {
    return (accel: string) => {
      const a = accel.toLowerCase();
      if (except !== "main" && s.hotkey.toLowerCase() === a) return `${accel} already saves clips.`;
      const i = binds.findIndex((b, j) => j !== except && b.accel.toLowerCase() === a);
      if (i >= 0) return `${accel} is already used by "${ACTIONS.find((x) => x.value === binds[i].action)?.label}".`;
      return null;
    };
  }

  async function saveBinds(next: Keybind[]) {
    await set({ keybinds: next });
  }

  function patchBind(i: number, patch: Partial<Keybind>) {
    saveBinds(binds.map((b, j) => (j === i ? { ...b, ...patch } : b)));
  }

  function addDraft() {
    const used = new Set(binds.map((b) => b.action));
    const first = ACTIONS.find((a) => a.value !== "save" && !a.disabled && !used.has(a.value))?.value ?? "save";
    draft = { action: first, seconds: Math.min(15, s.clipLength) };
  }

  function secondsField(v: string) {
    const n = Math.round(Number(v));
    return Number.isFinite(n) && n > 0 ? Math.min(MAX_CLIP, Math.max(MIN_CLIP, n)) : 0;
  }

  const bindError = (i: number) => {
    const st = app.hotkey.binds?.[i];
    return st && st.accel.toLowerCase() === binds[i]?.accel.toLowerCase() && !st.ok ? st.error : null;
  };

  // ------------------------------------------------------------ output
  const usingDownloads = $derived(!s.outputDir.trim());

  // Live cost of recording (Linux).
  let load = $state<{ recorderCpu: number; recorderMb: number; glintCpu: number; glintMb: number; cores: number } | null>(null);
  $effect(() => {
    if (!linux || !app.visible) return;
    const tick = () => api.recorderLoad().then((l) => (load = l)).catch(() => {});
    tick();
    const t = setInterval(tick, 2000);
    return () => clearInterval(t);
  });
  const loadNote = $derived(
    !load
      ? ""
      : load.recorderCpu > 40
        ? "The recorder is working hard. A lower frame rate or quality above makes it lighter."
        : "The replay buffer runs on your GPU's video encoder, so games keep their frame rate. Glint frees its window's memory when it sits in the tray.",
  );

  // Storage limits (Linux).
  const GB_OPTIONS = [
    { value: "0", label: "No limit" },
    ...[10, 25, 50, 100, 250, 500].map((n) => ({ value: String(n), label: `${n} GB` })),
  ];
  const DAY_OPTIONS = [
    { value: "0", label: "Never" },
    { value: "7", label: "1 week" },
    { value: "14", label: "2 weeks" },
    { value: "30", label: "1 month" },
    { value: "90", label: "3 months" },
    { value: "365", label: "1 year" },
  ];
  let cleanup = $state<{ paths: string[]; bytes: number } | null>(null);
  $effect(() => {
    if (!linux) return;
    void s.cleanupGb;
    void s.cleanupDays;
    void app.clips.length;
    api
      .cleanupPreview()
      .then((p) => (cleanup = p))
      .catch(() => {});
  });
  const cleanupNote = $derived(
    !s.cleanupGb && !s.cleanupDays
      ? "Glint never deletes clips on its own unless you set a limit."
      : cleanup && cleanup.paths.length
        ? `Right now that moves ${cleanup.paths.length} clip${cleanup.paths.length === 1 ? "" : "s"} (${size(cleanup.bytes)}) to the Trash. Starred clips always stay.`
        : "Nothing to clean up right now. Starred clips always stay.",
  );
  async function cleanNow() {
    try {
      const done = await api.cleanupNow();
      cleanup = { paths: [], bytes: 0 };
      app.flash(`Moved ${done.paths.length} clips (${size(done.bytes)}) to the Trash`);
    } catch (e) {
      app.flash(errText(e), "error");
    }
  }
  async function chooseFolder() {
    const dir = await openDialog({ directory: true, defaultPath: app.outputDir, title: "Choose where clips are saved" }).catch(() => null);
    if (typeof dir === "string" && dir) set({ outputDir: dir });
  }

  let pattern = $derived(s.filenamePattern);
  const preview = $derived.by(() => {
    const d = new Date();
    const p2 = (n: number) => String(n).padStart(2, "0");
    const date = `${d.getFullYear()}-${p2(d.getMonth() + 1)}-${p2(d.getDate())}`;
    const time = `${p2(d.getHours())}-${p2(d.getMinutes())}-${p2(d.getSeconds())}`;
    const stem = (pattern.trim() || "{game} {date} {time}")
      .replaceAll("{game}", "Apex Legends")
      .replaceAll("{date}", date)
      .replaceAll("{time}", time)
      .replaceAll("{length}", `${s.clipLength}s`)
      .replace(/[<>:"/\\|?*\x00-\x1f]/g, "-")
      .trim();
    return `${stem || "Glint"}.mp4`;
  });
  let patternField = $state<HTMLInputElement>();
  function commitPattern() {
    const v = pattern.trim();
    if (!v) pattern = s.filenamePattern;
    else if (v !== s.filenamePattern) set({ filenamePattern: v });
  }
  function insertToken(t: string) {
    const el = patternField;
    if (!el) return;
    const a = el.selectionStart ?? pattern.length;
    const b = el.selectionEnd ?? pattern.length;
    pattern = pattern.slice(0, a) + t + pattern.slice(b);
    queueMicrotask(() => {
      el.focus();
      el.setSelectionRange(a + t.length, a + t.length);
    });
  }

  // ------------------------------------------------------------ general
  let customAccent = $state<HTMLInputElement>();
  const isPresetAccent = $derived(ACCENTS.some((a) => a.toLowerCase() === s.accent.toLowerCase()));
</script>

<div class="settings">
  <header class="head">
    <h1 class="title">Settings</h1>
    <nav class="jump" aria-label="Sections">
      {#each NAV as n (n.id)}
        <button class="btn ghost sm" onclick={() => document.getElementById(n.id)?.scrollIntoView({ behavior: "smooth" })}>{n.label}</button>
      {/each}
    </nav>
  </header>

  <!-- ====================================================== Sources -->
  <Section id="sources" title="Sources" icon={Layers}>
    <Row
      label="Screen"
      description={app.monitors.length > 1
        ? "Which display is recorded."
        : app.status?.width
          ? `Your display · ${app.status.width}×${app.status.height}`
          : "Your display"}
    >
      {#if app.monitors.length > 1}
        <Select label="Display" options={monitorOptions} value={s.monitor} onchange={(v) => set({ monitor: v })} />
      {:else}
        <span class="chip">Always on</span>
      {/if}
    </Row>

    <Row label="Webcam" description={camDescription}>
      <Toggle label="Record webcam" checked={s.webcam} onchange={(v) => set({ webcam: v })} />
      {#snippet below()}
        {#if s.webcam}
          <div class="webcam" transition:slide={{ duration: ms(180), easing: cubicOut }}>
            <WebcamLayout
              x={s.webcamX}
              y={s.webcamY}
              w={s.webcamW}
              aspect={s.webcamAspect}
              shape={s.webcamShape}
              live={!!cam?.live}
              active={app.visible}
              onopen={arrange}
            />
            <div class="webcam-controls">
              <Select label="Camera" options={cameraOptions} value={s.webcamDevice} onchange={(v) => set({ webcamDevice: v })} width={260} />
              <div class="cam-row">
                {#if !linux}
                  <Segmented label="Camera shape" options={SHAPES} value={s.webcamShape} onchange={(v) => set({ webcamShape: v })} />
                {/if}
                <label class="mirror">
                  <Toggle label="Mirror camera" checked={s.webcamMirror} onchange={(v) => set({ webcamMirror: v })} />
                  <span class="caption">Mirror</span>
                </label>
              </div>
              <button class="btn sm" onclick={arrange}>Arrange on screen</button>
              <p class="caption faint">
                {#if linux}
                  Opens a preview of your display to drag and size the camera where it'll be recorded. Opening it or
                  moving the camera restarts the buffer.
                {:else}
                  Opens a live preview of your display to drag and size the camera where it'll be recorded. Moving or
                  resizing restarts the buffer. The camera adds about 2–3% CPU.
                {/if}
              </p>
            </div>
          </div>
        {/if}
      {/snippet}
    </Row>

    <Row
      label="Desktop audio"
      description={app.desktopDevice ? `${app.desktopDevice} · follows your ${app.platform === "linux" ? "default" : "Windows"} output` : "Everything you hear, from your default output"}
    >
      <Slider
        label="Desktop volume"
        value={s.desktopVolume}
        min={0}
        max={2}
        step={0.05}
        format={pct}
        disabled={!s.desktopAudio}
        onchange={(v) => set({ desktopVolume: v })}
      />
      <Toggle label="Record desktop audio" checked={s.desktopAudio} onchange={(v) => set({ desktopAudio: v })} />
      {#snippet below()}
        <Meter level={levels.desktop} muted={!s.desktopAudio} />
      {/snippet}
    </Row>

    <Row label="Microphone" description={app.micDevice && s.micAudio ? `Recording from ${app.micDevice}` : "Your voice, on its own track"}>
      <Slider
        label="Microphone volume"
        value={s.micVolume}
        min={0}
        max={2}
        step={0.05}
        format={pct}
        disabled={!s.micAudio}
        onchange={(v) => set({ micVolume: v })}
      />
      <Toggle label="Record microphone" checked={s.micAudio} onchange={(v) => set({ micAudio: v })} />
      {#snippet below()}
        <Meter level={levels.mic} muted={!s.micAudio} />
      {/snippet}
    </Row>

    <Row label="Microphone device">
      <Select label="Microphone device" options={micOptions} value={s.micDevice} onchange={(v) => set({ micDevice: v })} width={300} disabled={!s.micAudio} />
    </Row>
    <p class="note caption faint">
      Clips get three audio tracks: a mix (plays by default), desktop only, and microphone only. Volume applies to clips you save
      from now on.
    </p>
    </Section>

  <!-- ====================================================== Recording -->
  <Section id="recording" title="Recording" icon={Video}>
    <Row label="Clip length" description="How much is kept when you save. Saves the last {lengthWords(s.clipLength)}.">
      <Segmented
        label="Clip length"
        options={[...PRESETS.map((v) => ({ value: v as number | "custom", label: presetLabel(v) })), { value: "custom", label: "Custom" }]}
        value={isCustom ? "custom" : s.clipLength}
        onchange={pickLength}
      />
      {#snippet below()}
        {#if isCustom}
          <div class="custom">
            <label class="custom-field">
              <input
                bind:this={customField}
                class="field num"
                inputmode="numeric"
                aria-label="Custom clip length in seconds"
                bind:value={customText}
                onblur={commitCustom}
                onchange={commitCustom}
                onkeydown={(e) => {
                  if (e.key === "Enter") (e.currentTarget as HTMLInputElement).blur();
                  if (e.key === "ArrowUp" || e.key === "ArrowDown") {
                    e.preventDefault();
                    const n = (Number(customText) || s.clipLength) + (e.key === "ArrowUp" ? 1 : -1) * (e.shiftKey ? 10 : 1);
                    customText = String(Math.min(MAX_CLIP, Math.max(MIN_CLIP, n)));
                  }
                }}
              />
              <span class="unit">seconds</span>
            </label>
            <span class="caption">Any length from {MIN_CLIP} seconds to {MAX_CLIP / 60} minutes.</span>
          </div>
        {/if}
        <p class="caption faint cost">
          {#if linux}
            Buffer keeps about {cost.disk + cost.ram} MB in memory (gpu-screen-recorder holds the video in RAM).
          {:else}
            Buffer uses about {cost.ram} MB of memory for audio and up to {cost.disk} MB of temporary disk space.
          {/if}
        </p>
      {/snippet}
    </Row>

    <Row label="Frame rate" description="Higher is smoother; your display's refresh rate is the useful maximum.">
      <Segmented
        label="Frame rate"
        options={[30, 60, 120, 144].map((v) => ({ value: v, label: `${v}` }))}
        value={s.fps}
        onchange={(v) => set({ fps: v })}
      />
    </Row>

    <Row label="Quality" description={qualityHint}>
      <Segmented label="Quality" options={QUALITY} value={s.quality} onchange={(v) => set({ quality: v })} />
    </Row>

    <Row
      label="Encoder"
      description={app.status?.width
        ? `Recording ${resLabel(app.status.width, app.status.height, app.status.fps)}${app.status.zeroCopy ? " · GPU zero-copy" : ""}`
        : "Glint tests your GPU's encoders and picks the fastest."}
    >
      <button class="btn ghost sm" onclick={redetect} disabled={redetecting} title="Test every encoder again">
        <RotateCcw size={14} />Re-test
      </button>
      <Select label="Encoder" options={encoderOptions} value={s.encoder} onchange={(v) => set({ encoder: v })} width={220} />
    </Row>

  {#if !linux}
    <Row
      label="Long recordings at 720p"
      description="Recordings (Start recording on Home, the tray or a shortcut) that run past a minute are saved at 720p for smaller files. Shorter ones keep full quality."
    >
      <Toggle label="Long recordings at 720p" checked={s.recordDownscale} onchange={(v) => set({ recordDownscale: v })} />
    </Row>
  {/if}

    <Row
      label="Clip only while playing"
      description={linux
        ? "Clipping pauses after 30 seconds with no game in front (a Steam game, or any fullscreen app) and picks up again when one is. Recordings and streams are never paused."
        : "Clipping pauses after 30 seconds with no game in front and picks up again when one is. Recordings and streams are never paused."}
    >
      <Toggle label="Clip only while playing" checked={s.onlyInGames} onchange={(v) => set({ onlyInGames: v })} />
    </Row>

    {#if linux}
      <Row
        label="Record whole game sessions"
        description="A recording starts when a game comes to the front and is saved a minute after you stop playing, named after the game. Clips keep working the whole time."
      >
        <Toggle label="Record whole game sessions" checked={s.autoRecordGames} onchange={(v) => set({ autoRecordGames: v })} />
      </Row>
    {/if}

    <Row
      label="Keep going after the key"
      description="A clip also takes in the next few seconds after you press save, for when the good part is still happening."
    >
      <Segmented
        label="Keep going after the key"
        options={[0, 5, 10, 15].map((v) => ({ value: v, label: v ? `${v}s` : "Off" }))}
        value={s.clipAfter}
        onchange={(v) => set({ clipAfter: v })}
      />
    </Row>
  {#if linux && load}
      <Row label="What recording costs" description={loadNote}>
        <div class="load num" aria-live="off">
          <span class="chip" title="gpu-screen-recorder: CPU (of one core) and memory">Recorder {load.recorderCpu.toFixed(0)}% · {load.recorderMb} MB</span>
          <span class="chip" title="Glint's app and window: CPU and memory">Glint {load.glintCpu.toFixed(0)}% · {load.glintMb} MB</span>
        </div>
      </Row>
    {/if}
  </Section>

  <!-- ====================================================== Recordings (Linux) -->
  {#if linux}
    <Section id="recordings" title="Recordings" icon={CircleDot}>
      <Row
        label="Quality"
        description="Start recording (Home, the tray or a shortcut) records on its own, next to the clip buffer, with these settings. It can be paused and resumed."
      >
        <Select label="Recording quality" options={REC_QUALITIES} value={s.recQuality} onchange={(v) => set({ recQuality: v })} width={220} />
      </Row>
      <Row label="Resolution" description="Full keeps your display's size. A smaller size scales the whole picture, camera included.">
        <Segmented label="Recording resolution" options={REC_HEIGHTS} value={s.recHeight} onchange={(v) => set({ recHeight: v })} />
      </Row>
      <Row
        label="Format"
        description={s.recFormat === "mp4"
          ? "MP4 recordings show in the Library next to your clips."
          : "MKV and MOV recordings are saved to the folder but don't show in the Library."}
      >
        <Select label="Recording format" options={REC_FORMATS} value={s.recFormat} onchange={(v) => set({ recFormat: v })} width={220} />
      </Row>
      <Row label="Save recordings to" description={s.recDir || `${app.outputDir} (with your clips)`}>
        {#if s.recDir}
          <button class="btn ghost sm" onclick={() => set({ recDir: "" })}>Use clips folder</button>
        {/if}
        <button class="btn sm" onclick={chooseRecFolder}>Change…</button>
      </Row>
    </Section>
  {/if}

  <!-- ====================================================== Streaming -->
  <Section id="streaming" title="Streaming" icon={Radio}>
    <Row label="Service">
      <Segmented label="Service" options={SERVICES} value={s.streamService} onchange={(v) => set({ streamService: v })} />
    </Row>
    {#if s.streamService === "custom"}
      <Row label="Server" description="An RTMP or RTMPS address, without the key.">
        <input
          class="field server"
          spellcheck="false"
          placeholder="rtmp://server/app"
          aria-label="Server address"
          bind:value={server}
          onblur={commitServer}
          onkeydown={(e) => e.key === "Enter" && (e.currentTarget as HTMLInputElement).blur()}
        />
      </Row>
    {/if}
    <Row label="Stream key" description={KEY_HELP[s.streamService]}>
      {#if live.keySet && !replacingKey}
        <span class="key-saved"><Lock size={13} />{linux ? "Saved, readable only by you" : "Saved, encrypted on this PC"}</span>
        <button class="btn ghost sm" onclick={() => saveKey("")} disabled={keyBusy}>Remove</button>
        <button class="btn sm" onclick={() => (replacingKey = true)}>Replace</button>
      {:else}
        <form
          class="key-form"
          onsubmit={(e) => {
            e.preventDefault();
            if (keyText.trim()) saveKey(keyText);
          }}
        >
          <input
            class="field key"
            type="password"
            autocomplete="off"
            spellcheck="false"
            placeholder="Paste your stream key"
            aria-label="Stream key"
            bind:value={keyText}
          />
          {#if replacingKey}
            <button type="button" class="btn ghost sm" onclick={() => ((replacingKey = false), (keyText = ""))}>Cancel</button>
          {/if}
          <button class="btn sm" type="submit" disabled={keyBusy || !keyText.trim()}>Save</button>
        </form>
      {/if}
    </Row>
    <Row label="Resolution" description="Never above your display's. 1080p needs a fast upload.">
      <Segmented
        label="Resolution"
        options={[720, 900, 1080].map((v) => ({ value: v as 720 | 900 | 1080, label: `${v}p` }))}
        value={s.streamHeight}
        onchange={(v) => set({ streamHeight: v })}
      />
    </Row>
    <Row label="Frame rate">
      <Segmented
        label="Stream frame rate"
        options={[30, 60].map((v) => ({ value: v as 30 | 60, label: `${v}` }))}
        value={s.streamFps}
        onchange={(v) => set({ streamFps: v })}
      />
    </Row>
    <Row label="Bitrate" description="Twitch recommends up to 6000 kbps; YouTube takes more. Keep it under about 75% of your upload speed.">
      <Segmented
        label="Bitrate"
        options={[3000, 4500, 6000, 8000, 12000].map((v) => ({ value: v, label: `${v / 1000}k` }))}
        value={s.streamBitrate}
        onchange={(v) => set({ streamBitrate: v })}
      />
    </Row>
    <Row
      label={live.state === "live" ? `Live on ${live.service}` : "Go live"}
      description={linux
        ? "Glint connects to the internet only while you're live, to send your stream to the service you chose. It never collects or sends anything else. Clips keep working while you stream; your camera moves to the stream until you end it."
        : "Glint connects to the internet only while you're live, to send your stream to the service you chose. It never collects or sends anything else. Clips and recordings keep working while you stream."}
    >
      <button
        class="btn sm"
        class:primary={live.state === "off" || live.state === "error"}
        class:danger={live.state !== "off" && live.state !== "error"}
        disabled={!live.keySet && (live.state === "off" || live.state === "error")}
        onclick={goLive}
      >
        {live.state === "off" || live.state === "error" ? "Go live" : "End stream"}
      </button>
    </Row>
  </Section>

  <!-- ====================================================== Hotkeys -->
  <Section id="hotkeys" title="Hotkeys" icon={Keyboard}>
    {#if linux}
      <p class="caption faint binds-note">
        {app.compositorBinds
          ? "Wayland apps can't listen for keys themselves, so Glint adds these shortcuts to Hyprland while it runs."
          : "Wayland apps can't listen for keys themselves. Bind each key to the glint command shown below in your desktop's keyboard settings."}
      </p>
    {/if}
    <Row label="Save clip" description="Saves the last {lengthWords(s.clipLength)}. Works everywhere, even in fullscreen games.">
      <ShortcutRecorder accel={app.hotkey.accelerator} taken={takenBy("main")} onrecord={(a) => set({ hotkey: a })} />
      {#snippet below()}
        {#if !app.hotkey.ok && app.hotkey.error}
          <p class="msg error"><TriangleAlert size={14} />{app.hotkey.error}</p>
        {/if}
      {/snippet}
    </Row>

    {#each binds as b, i (b.accel.toLowerCase())}
      <div class="bind row-like" transition:slide={{ duration: ms(180), easing: cubicOut }}>
        <div class="bind-main">
          <Select
            label="Action"
            options={ACTIONS}
            value={b.action}
            width={232}
            onchange={(v) => patchBind(i, { action: v, seconds: v === "save" ? b.seconds || Math.min(15, s.clipLength) : 0 })}
          />
          {#if b.action === "save"}
            <label class="secs">
              <span class="caption">last</span>
              <input
                class="field num"
                inputmode="numeric"
                aria-label="Seconds to save"
                value={b.seconds || s.clipLength}
                onchange={(e) => patchBind(i, { seconds: secondsField(e.currentTarget.value) })}
                onkeydown={(e) => e.key === "Enter" && (e.currentTarget as HTMLInputElement).blur()}
              />
              <span class="caption">s</span>
            </label>
          {/if}
          <div class="spacer"></div>
          <ShortcutRecorder accel={b.accel} taken={takenBy(i)} onrecord={(a) => patchBind(i, { accel: a })} />
          <button class="icon-btn remove" title="Remove shortcut" aria-label="Remove shortcut" onclick={() => saveBinds(binds.filter((_, j) => j !== i))}>
            <X size={15} />
          </button>
        </div>
        {#if bindError(i)}
          <p class="msg error"><TriangleAlert size={14} />{bindError(i)}</p>
        {:else if b.action === "save" && b.seconds > s.clipLength}
          <p class="msg warn"><TriangleAlert size={14} />Glint only keeps the last {s.clipLength} seconds, so this saves {s.clipLength}s. Raise the clip length to save more.</p>
        {/if}
      </div>
    {/each}

    {#if draft}
      <div class="bind row-like" transition:slide={{ duration: ms(180), easing: cubicOut }}>
        <div class="bind-main">
          <Select label="Action" options={ACTIONS} value={draft.action} width={232} onchange={(v) => draft && (draft.action = v)} />
          {#if draft.action === "save"}
            <label class="secs">
              <span class="caption">last</span>
              <input
                class="field num"
                inputmode="numeric"
                aria-label="Seconds to save"
                value={draft.seconds}
                onchange={(e) => draft && (draft.seconds = secondsField(e.currentTarget.value))}
              />
              <span class="caption">s</span>
            </label>
          {/if}
          <div class="spacer"></div>
          <ShortcutRecorder
            accel={null}
            autostart
            changeLabel="Set shortcut"
            taken={takenBy("draft")}
            oncancel={() => {}}
            onrecord={async (a) => {
              const d = draft;
              draft = null;
              if (d) await saveBinds([...binds, { action: d.action, accel: a, seconds: d.action === "save" ? d.seconds : 0 }]);
            }}
          />
          <button class="icon-btn remove" title="Cancel" aria-label="Cancel" onclick={() => (draft = null)}><X size={15} /></button>
        </div>
      </div>
    {/if}

    <div class="add row-like">
      <button class="btn ghost sm" onclick={addDraft} disabled={!!draft || binds.length >= 16}><Plus size={14} />Add shortcut</button>
      <span class="caption faint">Save a shorter clip, pause recording, mute your mic, or open Glint, each with its own key.</span>
    </div>
  </Section>

  <!-- ====================================================== Output -->
  <Section id="output" title="Output" icon={FolderOutput}>
    <Row label="Save clips to" description={app.outputDir}>
      {#if !usingDownloads}
        <button class="btn ghost sm" onclick={() => set({ outputDir: "" })}>{linux ? "Use default" : "Use Downloads"}</button>
      {/if}
      <button class="btn sm" onclick={() => api.openFolder()} title={linux ? "Open in your file manager" : "Open in Explorer"}><FolderOpen size={14} />Open</button>
      <button class="btn sm" onclick={chooseFolder}>Change…</button>
    </Row>
    <Row label="File name" stacked>
      <input
        bind:this={patternField}
        class="field pattern"
        spellcheck="false"
        aria-label="File name pattern"
        bind:value={pattern}
        onblur={commitPattern}
        onkeydown={(e) => e.key === "Enter" && (e.currentTarget as HTMLInputElement).blur()}
      />
      {#snippet below()}
        <div class="tokens">
          {#each ["{game}", "{date}", "{time}", "{length}"] as t (t)}
            <button class="chip token" onmousedown={(e) => e.preventDefault()} onclick={() => insertToken(t)}>{t}</button>
          {/each}
          <span class="caption preview">→ <span class="num">{preview}</span></span>
        </div>
        <p class="caption faint">
          {"{game}"} is the game or app in front when you save, or "Glint" on the desktop. Clips never overwrite each other: a
          number is added if a name is taken.
        </p>
      {/snippet}
    </Row>
    {#if linux}
      <Row label="Keep clips under" description="The oldest clips go to the Trash when the folder grows past this. Starred clips always stay.">
        <Select
          label="Storage limit"
          options={GB_OPTIONS}
          value={String(s.cleanupGb)}
          onchange={(v) => set({ cleanupGb: Number(v) })}
          width={160}
        />
      </Row>
      <Row label="Remove clips older than" description={cleanupNote}>
        <Select
          label="Age limit"
          options={DAY_OPTIONS}
          value={String(s.cleanupDays)}
          onchange={(v) => set({ cleanupDays: Number(v) })}
          width={160}
        />
        {#if cleanup && cleanup.paths.length}
          <button class="btn sm" onclick={cleanNow}>Clean up now</button>
        {/if}
      </Row>
    {/if}
  </Section>

  <!-- ====================================================== Crosshair -->
  {#if !linux}
  <Section id="crosshair" title="Crosshair" icon={CrosshairIcon}>
    <Row
      label="Show a crosshair"
      description="Draws a crosshair in the middle of the recorded display, over borderless and windowed games. It never shows up in clips, screenshots or streams. Games in exclusive full screen hide it."
    >
      <Toggle label="Show a crosshair" checked={s.crosshair} onchange={(v) => set({ crosshair: v })} />
    </Row>

    <Row label="Style">
      <Segmented label="Crosshair style" options={CROSS_STYLES} value={s.crosshairStyle} onchange={(v) => set({ crosshairStyle: v })} />
    </Row>

    <Row label="Color">
      <div class="swatches" role="radiogroup" aria-label="Crosshair color">
        {#each CROSS_COLORS as c (c)}
          <button
            class="swatch"
            role="radio"
            aria-checked={c.toLowerCase() === s.crosshairColor.toLowerCase()}
            aria-label={c}
            style:--c={c}
            onclick={() => set({ crosshairColor: c })}
          >
            {#if c.toLowerCase() === s.crosshairColor.toLowerCase()}<Check size={12} strokeWidth={3} color="#000" />{/if}
          </button>
        {/each}
        <button
          class="swatch custom-swatch"
          class:on={!isPresetCross}
          style:--c={isPresetCross ? "transparent" : s.crosshairColor}
          aria-label="Custom color"
          title="Custom color"
          onclick={() => customCross?.click()}
        >
          {#if isPresetCross}<Pipette size={12} />{:else}<Check size={12} strokeWidth={3} />{/if}
        </button>
        <input
          bind:this={customCross}
          class="color-input"
          type="color"
          tabindex="-1"
          aria-hidden="true"
          value={s.crosshairColor}
          onchange={(e) => set({ crosshairColor: e.currentTarget.value.toUpperCase() })}
        />
      </div>
    </Row>

    <Row label="Shape" stacked>
      <div class="cross-edit">
        <div class="cross-sliders">
          <span class="caption">Length</span>
          <Slider label="Length" value={s.crosshairSize} min={1} max={40} step={1} format={px} onchange={(v) => set({ crosshairSize: v })} />
          <span class="caption">Thickness</span>
          <Slider label="Thickness" value={s.crosshairThickness} min={1} max={8} step={1} format={px} onchange={(v) => set({ crosshairThickness: v })} />
          <span class="caption">Gap</span>
          <Slider label="Gap" value={s.crosshairGap} min={0} max={20} step={1} format={px} onchange={(v) => set({ crosshairGap: v })} />
          <span class="caption">Dark outline</span>
          <Toggle label="Dark outline" checked={s.crosshairOutline} onchange={(v) => set({ crosshairOutline: v })} />
        </div>
        <div class="cross-preview" aria-label="Preview" role="img">
          <svg viewBox="{-crossReach} {-crossReach} {crossReach * 2} {crossReach * 2}" width={crossReach * 2 * 3} height={crossReach * 2 * 3} shape-rendering="crispEdges">
            <g
              fill={s.crosshairColor}
              stroke={s.crosshairOutline ? "rgba(0,0,0,0.7)" : "none"}
              stroke-width="2"
              paint-order="stroke"
            >
              {#each crossRects as [x, y, w, h], i (i)}
                <rect {x} {y} width={w} height={h} />
              {/each}
              {#if s.crosshairStyle === "dot"}
                <circle r={Math.max(s.crosshairSize / 2, 1.5)} />
              {:else if s.crosshairStyle === "circle"}
                <circle r={Math.max(s.crosshairGap + s.crosshairSize, 2)} fill="none" stroke={s.crosshairColor} stroke-width={Math.max(s.crosshairThickness, 1.5)} />
                <circle r="1" />
              {/if}
            </g>
          </svg>
        </div>
      </div>
    </Row>
  </Section>
  {/if}

  <!-- ====================================================== General -->
  <Section id="general" title="General" icon={Settings2}>
    <Row label={app.platform === "linux" ? "Start on login" : "Start with Windows"} description="Glint starts in the tray and records right away.">
      <Toggle label={app.platform === "linux" ? "Start on login" : "Start with Windows"} checked={s.startWithWindows} onchange={(v) => set({ startWithWindows: v })} />
    </Row>
    <Row label="Copy new clips" description="Each new clip and screenshot goes on the clipboard, ready to paste into a chat.">
      <Toggle label="Copy new clips" checked={s.copyAfterSave} onchange={(v) => set({ copyAfterSave: v })} />
    </Row>
    <Row label="Save sound" description="A short tick when a clip is saved.">
      <Toggle label="Save sound" checked={s.saveSound} onchange={(v) => set({ saveSound: v })} />
    </Row>
    <Row label="Save notification" description="A small preview in the corner. Hidden in exclusive-fullscreen games.">
      <Toggle label="Save notification" checked={s.showToast} onchange={(v) => set({ showToast: v })} />
    </Row>
    <Row label="Appearance">
      <Segmented
        label="Appearance"
        options={[
          { value: "system", label: "System" },
          { value: "dark", label: "Dark" },
          { value: "light", label: "Light" },
        ]}
        value={s.theme}
        onchange={(v) => set({ theme: v })}
      />
    </Row>
    <Row label="Accent color">
      <div class="swatches" role="radiogroup" aria-label="Accent color">
        {#each ACCENTS as a (a)}
          <button
            class="swatch"
            role="radio"
            aria-checked={a.toLowerCase() === s.accent.toLowerCase()}
            aria-label={a}
            style:--c={a}
            onclick={() => set({ accent: a })}
          >
            {#if a.toLowerCase() === s.accent.toLowerCase()}<Check size={12} strokeWidth={3} />{/if}
          </button>
        {/each}
        <button
          class="swatch custom-swatch"
          class:on={!isPresetAccent}
          style:--c={isPresetAccent ? "transparent" : s.accent}
          aria-label="Custom color"
          title="Custom color"
          onclick={() => customAccent?.click()}
        >
          {#if isPresetAccent}<Pipette size={12} />{:else}<Check size={12} strokeWidth={3} />{/if}
        </button>
        <input
          bind:this={customAccent}
          class="color-input"
          type="color"
          tabindex="-1"
          aria-hidden="true"
          value={s.accent}
          onchange={(e) => set({ accent: e.currentTarget.value.toUpperCase() })}
        />
      </div>
    </Row>
  </Section>

  <footer class="about caption faint">
    Glint {app.version} · Uses FFmpeg (GPL). Settings are saved automatically.
  </footer>
</div>

<style>
  .settings {
    max-width: 760px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 32px;
  }

  .head {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
  }

  .binds-note {
    margin: 0 4px 12px;
  }

  .jump {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
  }

  .custom {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-bottom: 8px;
  }

  .custom-field {
    position: relative;
    display: flex;
    align-items: center;
  }

  .custom-field input {
    width: 132px;
    padding-right: 64px;
  }

  .unit {
    position: absolute;
    right: 10px;
    font-size: 12px;
    color: var(--text-3);
    pointer-events: none;
  }

  .cost {
    margin: 0;
  }

  .webcam {
    display: flex;
    gap: 20px;
    align-items: flex-start;
    padding: 4px 0 6px;
  }

  .webcam-controls {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 10px;
    min-width: 0;
  }

  .cam-row {
    display: flex;
    align-items: center;
    gap: 16px;
  }

  .mirror {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .note {
    padding: 0 16px 14px;
  }

  .msg {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
  }

  .msg :global(svg) {
    flex: none;
  }

  .msg.error {
    color: var(--danger);
  }

  .msg.warn {
    color: var(--warning);
  }

  .row-like {
    padding: 12px 16px;
    box-shadow: inset 0 1px 0 var(--hairline);
  }

  .bind-main {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .bind .msg {
    margin-top: 8px;
  }

  .spacer {
    flex: 1;
  }

  .secs {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .secs input {
    width: 56px;
    text-align: center;
  }

  .remove:hover {
    color: var(--danger);
  }

  .add {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .server {
    width: 260px;
    font-family: var(--mono);
    font-size: 12px;
  }

  .key-form {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .key {
    width: 220px;
  }

  .key-saved {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text-2);
    margin-right: 4px;
  }

  .pattern {
    width: 100%;
    font-family: var(--mono);
    font-size: 12px;
  }

  .load {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .tokens {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    margin-bottom: 6px;
  }

  .token {
    font-family: var(--mono);
    font-size: 11px;
    transition: background var(--t-fast) var(--ease);
  }

  .token:hover {
    background: var(--surface-hover);
    color: var(--text);
  }

  .preview {
    margin-left: 6px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .cross-edit {
    display: flex;
    gap: 24px;
    align-items: center;
  }

  .cross-sliders {
    flex: 1;
    display: grid;
    grid-template-columns: auto 1fr;
    align-items: center;
    gap: 12px 16px;
  }

  .cross-sliders :global(.toggle) {
    justify-self: start;
  }

  .cross-preview {
    display: grid;
    place-items: center;
    width: 200px;
    height: 200px;
    flex-shrink: 0;
    border-radius: 8px;
    background: #6b7a66;
    overflow: hidden;
  }

  .cross-preview svg {
    max-width: 190px;
    max-height: 190px;
  }

  .swatches {
    position: relative;
    display: flex;
    gap: 8px;
  }

  .swatch {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    color: #fff;
    background: var(--c);
    box-shadow:
      inset 0 0 0 1px rgba(0, 0, 0, 0.15),
      inset 0 1px 0 rgba(255, 255, 255, 0.25);
    transition: transform var(--t-fast) var(--ease);
  }

  .swatch:hover {
    transform: scale(1.1);
  }

  .swatch[aria-checked="true"],
  .custom-swatch.on {
    box-shadow:
      0 0 0 2px var(--pane),
      0 0 0 4px var(--c);
  }

  .custom-swatch:not(.on) {
    color: var(--text-2);
    background: conic-gradient(from 0deg, #ff5a52, #f5a524, #2fbf71, #14b8c4, #4c8dff, #7c5cff, #e356a8, #ff5a52);
  }

  .custom-swatch:not(.on) :global(svg) {
    color: #fff;
    filter: drop-shadow(0 1px 1px rgba(0, 0, 0, 0.5));
  }

  .color-input {
    position: absolute;
    right: 0;
    bottom: 0;
    width: 22px;
    height: 22px;
    opacity: 0;
    pointer-events: none;
  }

  .about {
    text-align: center;
  }
</style>
