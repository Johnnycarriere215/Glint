<script lang="ts">
  import { onMount } from "svelte";
  import { app } from "../lib/state.svelte";
  import { api, fileUrl, errText, dragClips, type ClipInfo, type Mp4Info } from "../lib/api";
  import { preciseTime, size, when, resLabel } from "../lib/format";
  import { fade } from "../lib/motion";
  import ArrowLeft from "@lucide/svelte/icons/arrow-left";
  import Play from "@lucide/svelte/icons/play";
  import Pause from "@lucide/svelte/icons/pause";
  import Volume2 from "@lucide/svelte/icons/volume-2";
  import VolumeX from "@lucide/svelte/icons/volume-x";
  import Mic from "@lucide/svelte/icons/mic";
  import MicOff from "@lucide/svelte/icons/mic-off";
  import Scissors from "@lucide/svelte/icons/scissors";
  import RotateCcw from "@lucide/svelte/icons/rotate-ccw";
  import ExternalLink from "@lucide/svelte/icons/external-link";
  import FolderSearch from "@lucide/svelte/icons/folder-search";
  import Copy from "@lucide/svelte/icons/copy";
  import PenLine from "@lucide/svelte/icons/pen-line";
  import Trash2 from "@lucide/svelte/icons/trash-2";
  import LoaderCircle from "@lucide/svelte/icons/loader-circle";
  import Zap from "@lucide/svelte/icons/zap";
  import Maximize from "@lucide/svelte/icons/maximize";
  import Star from "@lucide/svelte/icons/star";
  import Minimize2 from "@lucide/svelte/icons/minimize-2";
  import ChevronLeft from "@lucide/svelte/icons/chevron-left";
  import ChevronRight from "@lucide/svelte/icons/chevron-right";
  import Keyboard from "@lucide/svelte/icons/keyboard";
  import ImageDown from "@lucide/svelte/icons/image-down";
  import Gauge from "@lucide/svelte/icons/gauge";
  import Smartphone from "@lucide/svelte/icons/smartphone";
  import SlidersHorizontal from "@lucide/svelte/icons/sliders-horizontal";
  import ScissorsLineDashed from "@lucide/svelte/icons/scissors-line-dashed";
  import Split from "@lucide/svelte/icons/split";
  import ZoomIn from "@lucide/svelte/icons/zoom-in";
  import ZoomOut from "@lucide/svelte/icons/zoom-out";
  import RotateCw from "@lucide/svelte/icons/rotate-cw";
  import RotateCcwIcon from "@lucide/svelte/icons/rotate-ccw-square";
  import FlipHorizontal from "@lucide/svelte/icons/flip-horizontal";
  import Grip from "@lucide/svelte/icons/grip";
  import Undo2 from "@lucide/svelte/icons/undo-2";
  import Segmented from "../components/ui/Segmented.svelte";
  import Dialog from "../components/ui/Dialog.svelte";

  let { clip }: { clip: ClipInfo } = $props();

  let video = $state<HTMLVideoElement>();
  let track = $state<HTMLDivElement>();
  let info = $state<Mp4Info | null>(null);
  let src = $state<string | null>(null);
  let sprite = $state<string | null>(null);
  let loadErr = $state<string | null>(null);

  let duration = $state(0);
  let current = $state(0);
  let paused = $state(true);
  let muted = $state(false);

  // Trim selection (seconds).
  let start = $state(0);
  let end = $state(0);
  let muteDesktop = $state(false);
  let muteMic = $state(false);
  let saving = $state(false);

  const MIN_SEL = 0.5;
  const SNAP = 0.2; // seconds: start handle snaps to a keyframe this close (lossless cut)

  const keyframes = $derived(info?.keyframes ?? []);
  // Moments marked while playing (the marker shortcut).
  const markers = $derived(info?.markers ?? []);
  function jumpMarker(dir: 1 | -1) {
    const eps = 0.25;
    const t =
      dir > 0
        ? markers.find((m) => m > current + eps)
        : [...markers].reverse().find((m) => m < current - eps);
    // Land a little before the moment, like a replay.
    if (t !== undefined) seek(Math.max(0, t - 2));
  }
  const hasTracks = $derived((info?.audioTracks ?? []).some((t) => /^(desktop|microphone)$/i.test(t)));
  const trimmed = $derived(duration > 0 && (start > 0.01 || end < duration - 0.01 || muteDesktop || muteMic));

  // ------------------------------------------------------------ edits (Linux)
  const canEdit = app.platform === "linux";
  /** Remove the selection instead of keeping it. */
  let cutMode = $state(false);
  let editing = $state(false);
  const NO_EDIT = { speed: "1", volume: 100, fadeIn: "0", fadeOut: "0", crop: "", rotate: 0, flip: false, reverse: false };
  let ed = $state({ ...NO_EDIT });
  const edited = $derived(
    cutMode ||
      ed.speed !== "1" ||
      ed.volume !== 100 ||
      ed.fadeIn !== "0" ||
      ed.fadeOut !== "0" ||
      ed.crop !== "" ||
      ed.rotate !== 0 ||
      ed.flip ||
      ed.reverse,
  );
  const changed = $derived(trimmed || edited);
  const REVERSE_MAX = 30;
  const selLen = $derived(end - start);
  const outLen = $derived((cutMode ? duration - selLen : selLen) / Number(ed.speed));

  // Live preview of rotate / flip / crop on the video itself.
  const vw = $derived(info?.width || 16);
  const vh = $derived(info?.height || 9);
  const previewTransform = $derived.by(() => {
    const parts: string[] = [];
    if (ed.rotate) parts.push(`rotate(${ed.rotate}deg)`);
    if (ed.rotate % 180) parts.push(`scale(${Math.min(vw, vh) / Math.max(vw, vh)})`);
    if (ed.flip) parts.push("scaleX(-1)");
    return parts.join(" ") || "none";
  });
  const previewClip = $derived.by(() => {
    if (!ed.crop) return "none";
    const [a, b] = ed.crop.split(":").map(Number);
    const want = a / b;
    if (vw / vh > want) {
      const side = ((1 - (vh * want) / vw) / 2) * 100;
      return `inset(0 ${side}% 0 ${side}%)`;
    }
    const side = ((1 - vw / want / vh) / 2) * 100;
    return `inset(${side}% 0 ${side}% 0)`;
  });
  const previewVolume = $derived(Math.min(1, ed.volume / 100));
  $effect(() => {
    if (video) video.volume = previewVolume;
  });
  // PipeWire/PulseAudio restores the last volume saved for Glint when a stream opens,
  // and WebKitGTK copies it into the element. A saved 0 would silence every video.
  function restoreVolume() {
    if (video && Math.abs(video.volume - previewVolume) > 0.01) video.volume = previewVolume;
  }
  function rotateBy(d: number) {
    ed.rotate = (ed.rotate + d + 360) % 360;
  }
  function resetEdits() {
    ed = { ...NO_EDIT };
    cutMode = false;
  }

  let savingEdit = $state(false);
  async function saveEdit() {
    if (savingEdit) return;
    if (ed.reverse && (cutMode || selLen > REVERSE_MAX)) {
      app.flash(`Reverse works on a selection of ${REVERSE_MAX} seconds or less`, "error");
      return;
    }
    savingEdit = true;
    app.flash("Saving your edit…");
    try {
      const c = await api.editClip(clip.path, {
        start,
        end,
        cut: cutMode,
        speed: Number(ed.speed),
        volume: ed.volume / 100,
        fadeIn: Number(ed.fadeIn),
        fadeOut: Number(ed.fadeOut),
        crop: ed.crop,
        rotate: ed.rotate,
        flip: ed.flip,
        muteDesktop,
        muteMic,
        reverse: ed.reverse,
      });
      app.clipSaved(clip.path, c);
      app.flash(c.path === clip.path ? `Saved your edit to “${c.name}”` : `Saved “${c.name}”`);
    } catch (e) {
      app.flash(errText(e), "error");
    } finally {
      savingEdit = false;
    }
  }
  function save() {
    if (edited) saveEdit();
    else saveTrim();
  }

  // Split at the playhead: two files, before and after.
  let splitting = $state(false);
  async function split() {
    if (splitting || current < 0.5 || current > duration - 0.5) {
      app.flash("Move the playhead away from the ends to split there", "error");
      return;
    }
    splitting = true;
    const at = current;
    try {
      const a = await api.trim(clip.path, 0, at, muteDesktop, muteMic, true);
      app.upsertClip(a.clip);
      const b = await api.trim(clip.path, at, duration, muteDesktop, muteMic, true);
      app.upsertClip(b.clip);
      const orig = clip.path;
      const dir = (p: string) => p.slice(0, p.lastIndexOf("/"));
      if (app.platform === "linux" && dir(a.clip.path) === dir(orig)) {
        // The two halves replace the original, which goes to the Recycle Bin
        // (a video opened from elsewhere is left where it was).
        await api.remove(orig).catch(() => {});
        app.clipDeleted(orig);
        app.playing = a.clip;
      }
      app.flash(`Split at ${preciseTime(at)} into “${a.clip.name}” and “${b.clip.name}”`);
    } catch (e) {
      app.flash(errText(e), "error");
    } finally {
      splitting = false;
    }
  }

  // ------------------------------------------------------------ timeline zoom
  let v0 = $state(0);
  let v1 = $state(0);
  const zoomed = $derived(v1 > v0);
  const vs = $derived(zoomed ? v0 : 0);
  const ve = $derived(zoomed ? v1 : duration);
  const zoomLevel = $derived(zoomed && ve > vs ? duration / (ve - vs) : 1);
  function setView(a: number, span: number) {
    if (span >= duration - 0.01 || duration <= 0) {
      v0 = 0;
      v1 = 0;
      return;
    }
    a = Math.max(0, Math.min(duration - span, a));
    v0 = a;
    v1 = a + span;
  }
  function zoomBy(f: number, around = current) {
    if (duration <= 0) return;
    const span = Math.max(Math.min(2, duration), Math.min(duration, (ve - vs) / f));
    const frac = ve > vs ? (around - vs) / (ve - vs) : 0.5;
    setView(around - frac * span, span);
  }
  function wheel(e: WheelEvent) {
    if (e.ctrlKey) {
      e.preventDefault();
      zoomBy(e.deltaY < 0 ? 1.5 : 1 / 1.5, timeAt(e.clientX));
    } else if (zoomed) {
      e.preventDefault();
      const d = (Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY) / 400;
      setView(vs + d * (ve - vs), ve - vs);
    }
  }
  // Follow the playhead while zoomed in.
  $effect(() => {
    if (zoomed && !dragging && (current < vs || current > ve)) setView(current - (ve - vs) * 0.1, ve - vs);
  });
  const stripSize = $derived(`${zoomLevel * 100}% 100%`);
  const stripPos = $derived(zoomed && duration - (ve - vs) > 0 ? `${(vs / (duration - (ve - vs))) * 100}% 0` : "0 0");
  const lossless = $derived(
    start <= 0.5 / (info?.fps || 60) || keyframes.some((k) => Math.abs(k - start) <= 0.5 / (info?.fps || 60)),
  );
  const pct = (t: number) => (ve > vs ? ((t - vs) / (ve - vs)) * 100 : 0);
  /** pct() kept inside the track, for shading that may start off-screen. */
  const cpct = (t: number) => Math.max(0, Math.min(100, pct(t)));
  const inView = (t: number) => t >= vs - 1e-6 && t <= ve + 1e-6;

  onMount(() => {
    // Details first: it also grants the player access to the clip's folder.
    api
      .details(clip.path)
      .then((d) => {
        info = d;
        src = app.mediaBase ? app.mediaBase + encodeURIComponent(clip.path) : fileUrl(clip.path);
      })
      .catch((e) => (loadErr = errText(e)));
    api
      .sprite(clip.path)
      .then((p) => (sprite = fileUrl(p)))
      .catch(() => {});
  });

  function loaded() {
    if (!video) return;
    duration = video.duration || info?.duration || clip.duration;
    start = 0;
    end = duration;
    video.play().catch(() => {});
  }

  // Loop inside the selection while playing.
  function timeupdate() {
    if (!video) return;
    current = video.currentTime;
    if (video.paused) return;
    if (cutMode) {
      // Preview the cut: jump over the part that will be removed.
      if (current >= start && current < end - 0.05) video.currentTime = end;
    } else if (trimmed && current >= end - 0.02) {
      video.currentTime = start;
    }
  }

  function toggle() {
    if (!video) return;
    if (video.paused) {
      if (!cutMode && (current >= end - 0.05 || current < start)) video.currentTime = start;
      video.play().catch(() => {});
    } else video.pause();
  }

  function seek(t: number) {
    if (!video) return;
    video.currentTime = Math.max(0, Math.min(duration, t));
    current = video.currentTime;
  }

  function timeAt(clientX: number) {
    const r = track!.getBoundingClientRect();
    return vs + Math.max(0, Math.min(1, (clientX - r.left) / r.width)) * (ve - vs);
  }

  function snapStart(t: number, free: boolean) {
    if (free) return t;
    let best = t;
    let dist = SNAP;
    for (const k of keyframes) {
      const d = Math.abs(k - t);
      if (d < dist) {
        dist = d;
        best = k;
      }
    }
    return best;
  }

  // ------------------------------------------------------------ dragging
  let dragging = $state<"start" | "end" | "head" | null>(null);
  let wasPlaying = false;

  function grab(e: PointerEvent, what: "start" | "end" | "head") {
    e.preventDefault();
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    dragging = what;
    wasPlaying = !!video && !video.paused;
    video?.pause();
    drag(e);
  }

  function drag(e: PointerEvent) {
    if (!dragging) return;
    const t = timeAt(e.clientX);
    if (dragging === "start") {
      start = Math.min(snapStart(t, e.altKey), end - MIN_SEL);
      start = Math.max(0, start);
      seek(start);
    } else if (dragging === "end") {
      end = Math.max(Math.min(duration, t), start + MIN_SEL);
      seek(end);
    } else {
      seek(t);
    }
  }

  function release() {
    if (dragging === "end" && !cutMode) seek(start);
    dragging = null;
    if (wasPlaying) video?.play().catch(() => {});
  }

  function setIn() {
    start = Math.max(0, Math.min(snapStart(current, false), end - MIN_SEL));
  }

  function setOut() {
    end = Math.min(duration, Math.max(current, start + MIN_SEL));
  }

  function reset() {
    start = 0;
    end = duration;
    muteDesktop = false;
    muteMic = false;
    resetEdits();
  }

  async function saveTrim() {
    if (saving || !trimmed) return;
    saving = true;
    try {
      const r = await api.trim(clip.path, start, end, muteDesktop, muteMic);
      app.clipSaved(clip.path, r.clip);
      app.flash(`${r.clip.path === clip.path ? "Trimmed" : "Saved"} “${r.clip.name}”${r.lossless ? " · lossless" : ""}`);
    } catch (e) {
      app.flash(errText(e), "error");
    } finally {
      saving = false;
    }
  }

  function close() {
    video?.pause();
    app.playing = null;
    app.queue = null;
  }

  // Next / previous clip, in the order the Library showed them.
  const order = $derived.by(() => {
    const byPath = new Map(app.clips.map((c) => [c.path, c]));
    const q = app.queue?.map((p) => byPath.get(p)).filter((c): c is ClipInfo => !!c);
    return q?.length ? q : app.clips;
  });
  const at = $derived(order.findIndex((c) => c.path === clip.path));
  const prevClip = $derived(at > 0 ? order[at - 1] : null);
  const nextClip = $derived(at >= 0 && at < order.length - 1 ? order[at + 1] : null);
  function go(c: ClipInfo | null) {
    if (!c) return;
    video?.pause();
    app.playing = c;
  }

  // Playback speed: cycles through these; resets for each clip.
  const SPEEDS = [1, 1.5, 2, 0.25, 0.5];
  let speed = $state(1);
  $effect(() => {
    if (video) video.playbackRate = speed * Number(ed.speed);
  });
  function nextSpeed() {
    speed = SPEEDS[(SPEEDS.indexOf(speed) + 1) % SPEEDS.length];
  }

  const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p;
  let framing = $state(false);
  async function saveFrame() {
    if (framing) return;
    framing = true;
    try {
      const out = await api.frame(clip.path, current);
      app.flash(`Saved and copied ${fileName(out)}`);
    } catch (e) {
      app.flash(errText(e), "error");
    } finally {
      framing = false;
    }
  }

  const GIF_MAX = 15;
  let gifing = $state(false);
  const gifLen = $derived(end - start);
  async function makeGif() {
    if (gifing) return;
    gifing = true;
    app.flash("Making a GIF…");
    try {
      const out = await api.gif(clip.path, start, end);
      app.flash(`Saved and copied ${fileName(out)}. Paste it into a chat.`);
    } catch (e) {
      app.flash(errText(e), "error");
    } finally {
      gifing = false;
    }
  }

  // Export for Shorts / TikTok / Reels (Linux).
  let social = $state(false);
  let socialBusy = $state(false);
  let shape = $state<"vertical" | "square">("vertical");
  let layout = $state<"fill" | "fit" | "facecam">("fill");
  let socialSpeed = $state("1");
  const hasCam = $derived(!!info?.camera);
  $effect(() => {
    // Facecam needs a vertical frame and a clip with the camera in it.
    if (layout === "facecam" && (shape !== "vertical" || !hasCam)) layout = "fill";
  });
  function openSocial() {
    if (hasCam && shape === "vertical") layout = "facecam";
    social = true;
  }
  const socialLen = $derived((end - start) / Number(socialSpeed));
  async function exportSocial() {
    if (socialBusy) return;
    socialBusy = true;
    app.flash("Exporting… this takes a moment");
    try {
      const c = await api.exportSocial(clip.path, { start, end, shape, layout, speed: Number(socialSpeed) });
      social = false;
      app.flash(`Saved ${c.name}`);
    } catch (e) {
      app.flash(errText(e), "error");
    } finally {
      socialBusy = false;
    }
  }

  let help = $state(false);
  const SHORTCUTS: [string, string][] = [
    ["Space or K", "Play / pause"],
    ["← →", "Back / forward 1 second (Shift: 5 s)"],
    ["Ctrl + ← →", "One frame"],
    ["I / O", "Start / end of the trim"],
    ["Shift + I / O", "Go to the start / end of the trim"],
    ["Ctrl + S", "Save the trim or edit"],
    ["X", "Cut out the selection instead of keeping it"],
    ["S", "Split into two clips at the playhead"],
    ["E", "Show the edit tools"],
    ["Ctrl + scroll", "Zoom the timeline (Z: zoom in, Shift + Z: fit)"],
    ["M", "Mute"],
    ["- / =", "Slower / faster"],
    ["P", "Save this frame as a picture"],
    ["F", "Full screen"],
    ["[ ]  or  Page Up / Down", "Previous / next clip"],
    ["?", "This list"],
    [", .", "Previous / next marked moment"],
    ["Esc", "Back to your clips"],
  ];

  function key(e: KeyboardEvent) {
    if (app.renaming || app.deleting || app.clipMenu || help) return;
    const t = e.target as HTMLElement;
    if (t.tagName === "INPUT") return;
    const step = e.shiftKey ? 5 : 1;
    switch (e.key) {
      case " ":
      case "k":
        e.preventDefault();
        toggle();
        break;
      case "ArrowLeft":
        e.preventDefault();
        seek(current - (e.ctrlKey ? 1 / (info?.fps || 60) : step));
        break;
      case "ArrowRight":
        e.preventDefault();
        seek(current + (e.ctrlKey ? 1 / (info?.fps || 60) : step));
        break;
      case "i":
        setIn();
        break;
      case "o":
        setOut();
        break;
      case "I":
        seek(start);
        break;
      case "O":
        seek(end);
        break;
      case "x":
        if (canEdit) cutMode = !cutMode;
        break;
      case "e":
        if (canEdit) editing = !editing;
        break;
      case "z":
        zoomBy(2);
        break;
      case "Z":
        setView(0, duration);
        break;
      case "m":
        muted = !muted;
        break;
      case "=":
      case "+":
        speed = SPEEDS.filter((s) => s > speed).sort((a, b) => a - b)[0] ?? speed;
        break;
      case "-":
        speed = SPEEDS.filter((s) => s < speed).sort((a, b) => b - a)[0] ?? speed;
        break;
      case "p":
        saveFrame();
        break;
      case "f":
        video?.requestFullscreen?.();
        break;
      case "Escape":
        if (!document.fullscreenElement) close();
        break;
      case "[":
      case "PageUp":
        e.preventDefault();
        go(prevClip);
        break;
      case "]":
      case "PageDown":
        e.preventDefault();
        go(nextClip);
        break;
      case "?":
        help = true;
        break;
      case ".":
        jumpMarker(1);
        break;
      case ",":
        jumpMarker(-1);
        break;
      case "s":
        if (e.ctrlKey) {
          e.preventDefault();
          save();
        } else if (canEdit) split();
        break;
    }
  }
</script>

<svelte:window onkeydown={key} />

<div class="player" transition:fade={{ duration: 180 }}>
  <header class="bar">
    <button class="btn ghost sm" onclick={close}><ArrowLeft size={15} />Back</button>
    <div class="step">
      <button class="icon-btn" title="Previous clip  [" aria-label="Previous clip" disabled={!prevClip} onclick={() => go(prevClip)}>
        <ChevronLeft size={16} />
      </button>
      {#if at >= 0}<span class="pos num">{at + 1} / {order.length}</span>{/if}
      <button class="icon-btn" title="Next clip  ]" aria-label="Next clip" disabled={!nextClip} onclick={() => go(nextClip)}>
        <ChevronRight size={16} />
      </button>
    </div>
    <div class="title-block">
      <span class="name" title={clip.name}>{clip.name.replace(/\.mp4$/i, "")}</span>
      <span class="sub num">
        {when(clip.modified)} · {size(clip.size)}{#if info}{` · ${resLabel(info.width, info.height, info.fps)}`}{/if}
      </span>
    </div>
    <div class="acts">
      {#if canEdit}
        <span
          class="icon-btn grip"
          role="button"
          tabindex="-1"
          draggable="true"
          title="Drag this video into any app: a chat, a folder, an editor"
          aria-label="Drag the video out"
          ondragstart={(e) => dragClips(e, [clip.path])}><Grip size={16} /></span
        >
      {/if}
      {#if app.canOpenExternally}<button class="icon-btn" title="Open in your video player" aria-label="Open" onclick={() => api.open(clip.path)}><ExternalLink size={16} /></button>{/if}
      <button
        class="icon-btn"
        title="Copy the clip, then paste it into a chat or folder"
        aria-label="Copy"
        onclick={() =>
          api
            .copy(clip.path)
            .then(() => app.flash("Copied. Paste it into a chat or a folder."))
            .catch((e) => app.flash(errText(e), "error"))}><Copy size={16} /></button>
      <button
        class="icon-btn"
        title="Shrink for Discord: a copy under 10 MB, put on the clipboard"
        aria-label="Shrink for Discord"
        disabled={app.shrinking.includes(clip.path)}
        onclick={() => app.shrinkForDiscord(clip)}
        >{#if app.shrinking.includes(clip.path)}<LoaderCircle size={16} class="spin" />{:else}<Minimize2 size={16} />{/if}</button>
      <button
        class="icon-btn"
        class:on={clip.favorite}
        title={clip.favorite ? "Remove from favourites" : "Add to favourites"}
        aria-label="Favourite"
        aria-pressed={clip.favorite}
        onclick={() => app.toggleFavorite(clip)}><Star size={16} fill={clip.favorite ? "currentColor" : "none"} /></button>
      <button class="icon-btn" title="Show in folder" aria-label="Show in folder" onclick={() => api.reveal(clip.path)}><FolderSearch size={16} /></button>
      <button class="icon-btn" title="Rename" aria-label="Rename" onclick={() => (app.renaming = clip)}><PenLine size={16} /></button>
      <button class="icon-btn danger" title="Delete" aria-label="Delete" onclick={() => (app.deleting = clip)}><Trash2 size={16} /></button>
      <button class="icon-btn" title="Keyboard shortcuts  ?" aria-label="Keyboard shortcuts" onclick={() => (help = true)}><Keyboard size={16} /></button>
    </div>
  </header>

  <div class="stage">
    {#if loadErr}
      <p class="muted">{loadErr}</p>
    {:else if app.playbackProblem}
      <!-- Opening a <video> without the GStreamer parts crashes the webview. -->
      <div class="noplay">
        <p class="muted">{app.playbackProblem}</p>
        {#if app.canOpenExternally}
          <button class="btn" onclick={() => api.open(clip.path)}><ExternalLink size={14} />Open in video player</button>
        {:else}
          <p class="caption faint">No video player is installed to open it outside Glint either.</p>
        {/if}
      </div>
    {:else if src}
      <!-- svelte-ignore a11y_media_has_caption -->
      <video
        bind:this={video}
        {src}
        bind:paused
        bind:muted
        onloadedmetadata={loaded}
        onplaying={restoreVolume}
        ontimeupdate={timeupdate}
        onclick={toggle}
        ondblclick={() => video?.requestFullscreen?.()}
        style:transform={previewTransform}
        style:clip-path={previewClip}
        oncontextmenu={(e) => {
          e.preventDefault();
          app.clipMenu = { x: e.clientX, y: e.clientY, clip };
        }}
        preload="auto"
      ></video>
    {/if}
  </div>

  <div class="controls card">
    <div class="row1">
      <button class="play" aria-label={paused ? "Play" : "Pause"} onclick={toggle}>
        {#if paused}<Play size={16} fill="currentColor" />{:else}<Pause size={16} fill="currentColor" />{/if}
      </button>
      <span class="time num">{preciseTime(current)} <span class="faint">/ {preciseTime(duration)}</span></span>

      <!-- Timeline: filmstrip, selection, handles, playhead -->
      <div
        class="track"
        bind:this={track}
        role="slider"
        tabindex="-1"
        aria-label="Seek"
        aria-valuemin={0}
        aria-valuemax={duration}
        aria-valuenow={current}
        onpointerdown={(e) => grab(e, "head")}
        onpointermove={drag}
        onpointerup={release}
        onpointercancel={release}
        onwheel={wheel}
      >
        <div class="strip" style:background-image={sprite ? `url(${sprite})` : "none"} style:background-size={stripSize} style:background-position={stripPos}></div>
        {#if cutMode}
          <div class="shade cut" style:left="{cpct(start)}%" style:width="{cpct(end) - cpct(start)}%"></div>
        {:else}
          <div class="shade" style:left="0" style:width="{cpct(start)}%"></div>
          <div class="shade" style:left="{cpct(end)}%" style:right="0"></div>
        {/if}
        <div class="sel" class:cut={cutMode} style:left="{cpct(start)}%" style:width="{cpct(end) - cpct(start)}%"></div>
        {#each keyframes as k (k)}
          {#if inView(k)}<span class="kf" style:left="{pct(k)}%"></span>{/if}
        {/each}
        {#each markers as m, i (i)}
          {#if inView(m)}<button
            class="marker"
            style:left="{pct(m)}%"
            title="Marked moment · {preciseTime(m)}"
            aria-label="Jump to marked moment at {preciseTime(m)}"
            onpointerdown={(e) => {
              e.stopPropagation();
              seek(Math.max(0, m - 2));
            }}
          ></button>{/if}
        {/each}
        {#if inView(start)}<button
          class="handle h-start"
          class:active={dragging === "start"}
          style:left="{pct(start)}%"
          aria-label="Trim start"
          onpointerdown={(e) => grab(e, "start")}
          onpointermove={drag}
          onpointerup={release}
        ><span></span></button>{/if}
        {#if inView(end)}<button
          class="handle h-end"
          class:active={dragging === "end"}
          style:left="{pct(end)}%"
          aria-label="Trim end"
          onpointerdown={(e) => grab(e, "end")}
          onpointermove={drag}
          onpointerup={release}
        ><span></span></button>{/if}
        {#if inView(current)}<div class="head" style:left="{pct(current)}%"></div>{/if}
      </div>

      <button class="speed num" class:on={speed !== 1} title="Playback speed (- / =)" aria-label="Playback speed" onclick={nextSpeed}>
        <Gauge size={14} />{speed}×
      </button>
      <button class="icon-btn" title="Save this frame as a picture (P)" aria-label="Save frame" disabled={framing} onclick={saveFrame}>
        <ImageDown size={16} />
      </button>
      <button class="icon-btn" aria-label={muted ? "Unmute" : "Mute"} onclick={() => (muted = !muted)}>
        {#if muted}<VolumeX size={16} />{:else}<Volume2 size={16} />{/if}
      </button>
      <button class="icon-btn" aria-label="Fullscreen" onclick={() => video?.requestFullscreen?.()}><Maximize size={15} /></button>
    </div>

    <div class="row2">
      <div class="range num">
        <button class="chip" title="Set start to playhead (I)" onclick={setIn}>In {preciseTime(start)}</button>
        <button class="chip" title="Set end to playhead (O)" onclick={setOut}>Out {preciseTime(end)}</button>
        <span class="caption">
          {#if cutMode}{preciseTime(end - start)} cut out · {preciseTime(outLen)} left{:else}{preciseTime(end - start)} selected{/if}
        </span>
        <span class="zoom">
          <button class="icon-btn sm" title="Zoom out the timeline (Ctrl + scroll)" aria-label="Zoom out" disabled={!zoomed} onclick={() => zoomBy(1 / 2)}><ZoomOut size={14} /></button>
          {#if zoomed}<button class="zl num" title="Show the whole clip (Shift + Z)" onclick={() => setView(0, duration)}>{zoomLevel.toFixed(zoomLevel < 10 ? 1 : 0)}×</button>{/if}
          <button class="icon-btn sm" title="Zoom in the timeline (Z, or Ctrl + scroll)" aria-label="Zoom in" disabled={duration <= 2 || zoomLevel >= duration / 2} onclick={() => zoomBy(2)}><ZoomIn size={14} /></button>
        </span>
      </div>

      {#if hasTracks}
        <div class="mutes" role="group" aria-label="Audio in the trimmed clip">
          <button class="chip toggle" class:off={muteDesktop} aria-pressed={muteDesktop} onclick={() => (muteDesktop = !muteDesktop)}>
            {#if muteDesktop}<VolumeX size={13} />{:else}<Volume2 size={13} />{/if}Desktop
          </button>
          <button class="chip toggle" class:off={muteMic} aria-pressed={muteMic} onclick={() => (muteMic = !muteMic)}>
            {#if muteMic}<MicOff size={13} />{:else}<Mic size={13} />{/if}Mic
          </button>
        </div>
      {/if}

      <div class="save">
        {#if canEdit}
          <button class="btn sm" class:on={editing} aria-pressed={editing} onclick={() => (editing = !editing)} title="Speed, volume, fades, crop, rotate (E)">
            <SlidersHorizontal size={14} />Edit
          </button>
          <button class="icon-btn" title="Split into two clips at the playhead (S)" aria-label="Split at playhead" disabled={splitting} onclick={split}>
            {#if splitting}<LoaderCircle size={16} class="spin" />{:else}<Split size={16} />{/if}
          </button>
        {/if}
        {#if changed && !edited}
          <span class="mode caption" title={lossless ? "The cut starts on a keyframe, so nothing is re-encoded" : "The start isn't on a keyframe, so the video is re-encoded on your GPU. Drag the start onto a tick mark for a lossless cut"}>
            {#if lossless}<Zap size={12} />Lossless{:else}Re-encode{/if}
          </span>
        {/if}
        {#if changed}
          <button class="btn ghost sm" onclick={reset}><RotateCcw size={13} />Reset</button>
        {/if}
        {#if app.platform === "linux"}
          <button class="btn sm" onclick={openSocial} title="A vertical or square copy of the selection, for Shorts, TikTok and Reels">
            <Smartphone size={14} />Vertical
          </button>
        {/if}
        <button
          class="btn sm"
          disabled={gifing || gifLen <= 0.05 || gifLen > GIF_MAX}
          onclick={makeGif}
          title={gifLen > GIF_MAX
            ? `Set In and Out to ${GIF_MAX} seconds or less to make a GIF`
            : "A GIF of the selected part, saved next to the clip and copied"}
        >
          {#if gifing}<LoaderCircle size={14} class="spin" />{/if}GIF
        </button>
        <button class="btn primary sm" disabled={!changed || saving || savingEdit} onclick={save} title={app.platform === "linux" ? "Replaces the clip; the original goes to the Recycle Bin (Ctrl+S)" : "Saves a new file; the original is kept (Ctrl+S)"}>
          {#if saving || savingEdit}<LoaderCircle size={14} class="spin" />Saving…{:else if edited}<SlidersHorizontal size={14} />Save edit{:else}<Scissors size={14} />Save trim{/if}
        </button>
      </div>
    </div>

    {#if editing && canEdit}
      <div class="edits" transition:fade={{ duration: 120 }}>
        <div class="tool">
          <p class="label">Selection</p>
          <Segmented
            label="Selection"
            options={[
              { value: "keep", label: "Keep it", hint: "Save only the selected part" },
              { value: "cut", label: "Cut it out", hint: "Remove the selected part and join what's around it (X)" },
            ]}
            value={cutMode ? "cut" : "keep"}
            onchange={(v) => (cutMode = v === "cut")}
          />
        </div>
        <div class="tool">
          <p class="label">Speed</p>
          <Segmented
            label="Speed"
            options={["0.25", "0.5", "1", "1.5", "2", "4"].map((v) => ({ value: v, label: `${v}×` }))}
            value={ed.speed}
            onchange={(v) => (ed.speed = v)}
          />
        </div>
        <div class="tool">
          <p class="label">Volume <span class="num faint">{ed.volume}%</span></p>
          <input
            class="vol"
            type="range"
            min="0"
            max="300"
            step="10"
            bind:value={ed.volume}
            aria-label="Volume"
            ondblclick={() => (ed.volume = 100)}
            title="0 removes the sound. Above 100% is louder than the original (preview plays at most 100%). Double-click: 100%"
          />
        </div>
        <div class="tool">
          <p class="label">Fade in</p>
          <Segmented label="Fade in" options={["0", "0.5", "1", "2"].map((v) => ({ value: v, label: v === "0" ? "Off" : `${v}s` }))} value={ed.fadeIn} onchange={(v) => (ed.fadeIn = v)} />
        </div>
        <div class="tool">
          <p class="label">Fade out</p>
          <Segmented label="Fade out" options={["0", "0.5", "1", "2"].map((v) => ({ value: v, label: v === "0" ? "Off" : `${v}s` }))} value={ed.fadeOut} onchange={(v) => (ed.fadeOut = v)} />
        </div>
        <div class="tool">
          <p class="label">Crop</p>
          <Segmented
            label="Crop"
            options={[
              { value: "", label: "Off" },
              { value: "16:9", label: "16:9" },
              { value: "21:9", label: "21:9" },
              { value: "4:3", label: "4:3" },
              { value: "1:1", label: "1:1" },
              { value: "4:5", label: "4:5" },
              { value: "9:16", label: "9:16" },
            ]}
            value={ed.crop}
            onchange={(v) => (ed.crop = v)}
          />
        </div>
        <div class="tool">
          <p class="label">Turn</p>
          <div class="row-btns">
            <button class="icon-btn" title="Rotate left" aria-label="Rotate left" onclick={() => rotateBy(-90)}><RotateCcwIcon size={16} /></button>
            <button class="icon-btn" title="Rotate right" aria-label="Rotate right" onclick={() => rotateBy(90)}><RotateCw size={16} /></button>
            <button class="icon-btn" class:on={ed.flip} aria-pressed={ed.flip} title="Mirror" aria-label="Mirror" onclick={() => (ed.flip = !ed.flip)}><FlipHorizontal size={16} /></button>
            <button
              class="chip toggle"
              class:on={ed.reverse}
              aria-pressed={ed.reverse}
              disabled={cutMode || selLen > REVERSE_MAX}
              title={selLen > REVERSE_MAX ? `Select ${REVERSE_MAX} seconds or less to play it backwards` : "Play the selection backwards"}
              onclick={() => (ed.reverse = !ed.reverse)}><Undo2 size={13} />Reverse</button
            >
          </div>
        </div>
        <p class="caption edit-note">
          {#if edited}
            Saves a new {preciseTime(outLen)} video{" "}{#if ed.crop || ed.rotate % 180} ({ed.crop || "original"}{ed.rotate ? `, turned ${ed.rotate}°` : ""}){/if}. The original is kept.
          {:else}
            Pick any of these; the preview shows speed, volume, crop and turns.
          {/if}
        </p>
      </div>
    {/if}
  </div>
</div>

{#if social}
  <Dialog title="Export for Shorts, TikTok and Reels" onclose={() => !socialBusy && (social = false)}>
    <div class="social">
      <div class="mock-wrap" aria-hidden="true">
        <div class="mock" class:square={shape === "square"}>
          {#if layout === "facecam"}
            <div class="m-cam">Facecam</div>
            <div class="m-game">Gameplay</div>
          {:else if layout === "fit"}
            <div class="m-blur"></div>
            <div class="m-fit">Gameplay</div>
          {:else}
            <div class="m-game full">Gameplay</div>
          {/if}
        </div>
      </div>
      <div class="social-opts">
        <p class="label">Shape</p>
        <Segmented
          label="Shape"
          options={[
            { value: "vertical", label: "9:16" },
            { value: "square", label: "1:1" },
          ]}
          value={shape}
          onchange={(v) => (shape = v)}
        />
        <p class="label">Layout</p>
        <Segmented
          label="Layout"
          options={[
            { value: "fill", label: "Fill", hint: "The middle of the gameplay, cropped" },
            { value: "fit", label: "Fit", hint: "The whole picture over a blurred copy" },
            ...(shape === "vertical" && hasCam ? [{ value: "facecam" as const, label: "Facecam", hint: "Your webcam on top, gameplay below" }] : []),
          ]}
          value={layout}
          onchange={(v) => (layout = v)}
        />
        {#if shape === "vertical" && !hasCam}
          <p class="caption faint">Clips saved with the webcam on also get a Facecam layout.</p>
        {/if}
        <p class="label">Speed</p>
        <Segmented
          label="Speed"
          options={[
            { value: "0.25", label: "0.25×" },
            { value: "0.5", label: "0.5×" },
            { value: "1", label: "1×" },
            { value: "1.5", label: "1.5×" },
            { value: "2", label: "2×" },
          ]}
          value={socialSpeed}
          onchange={(v) => (socialSpeed = v)}
        />
        <p class="caption">
          The selection ({preciseTime(end - start)}) becomes a {preciseTime(socialLen)} video, 1080 × {shape === "vertical" ? 1920 : 1080},
          saved next to this clip. The original isn't changed.
        </p>
      </div>
    </div>
    {#snippet actions()}
      <button class="btn" onclick={() => (social = false)} disabled={socialBusy}>Cancel</button>
      <button class="btn primary" onclick={exportSocial} disabled={socialBusy} data-autofocus>
        {#if socialBusy}<LoaderCircle size={14} class="spin" />Exporting…{:else}<Smartphone size={14} />Export{/if}
      </button>
    {/snippet}
  </Dialog>
{/if}

{#if help}
  <Dialog title="Keyboard shortcuts" onclose={() => (help = false)}>
    <dl class="keys">
      {#each SHORTCUTS as [k, what]}
        <dt>{k}</dt>
        <dd>{what}</dd>
      {/each}
    </dl>
    {#snippet actions()}
      <button class="btn" onclick={() => (help = false)} data-autofocus>Close</button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .player {
    position: absolute;
    inset: 0;
    z-index: 20;
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 16px 24px 24px;
    background: var(--pane);
    backdrop-filter: blur(40px) saturate(1.3);
  }

  :global([data-theme="dark"]) .player {
    background: color-mix(in srgb, #101014 82%, transparent);
  }

  :global([data-theme="light"]) .player {
    background: color-mix(in srgb, #f4f4f7 88%, transparent);
  }

  .bar {
    display: flex;
    align-items: center;
    gap: 16px;
  }

  .title-block {
    display: flex;
    flex-direction: column;
    min-width: 0;
    flex: 1;
  }

  .name {
    font-weight: 600;
    font-size: 15px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sub {
    font-size: 12px;
    color: var(--text-3);
  }

  .acts {
    display: flex;
    gap: 2px;
  }

  .icon-btn.danger:hover {
    color: var(--danger);
  }

  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    display: grid;
    place-items: center;
  }

  .noplay {
    display: grid;
    justify-items: center;
    gap: 12px;
    max-width: 420px;
    text-align: center;
  }

  video {
    /* Absolute + margin auto: the video always fits the stage, however tall the controls get. */
    position: absolute;
    inset: 0;
    margin: auto;
    max-width: 100%;
    max-height: 100%;
    border-radius: var(--radius);
    background: #000;
    box-shadow:
      0 0 0 1px var(--border),
      var(--shadow-lg);
  }

  .controls {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 12px 12px 12px 12px;
  }

  .row1 {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .play {
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    flex: none;
    border-radius: 50%;
    color: var(--on-accent);
    background: var(--accent);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.2),
      0 4px 12px color-mix(in srgb, var(--accent) 35%, transparent);
    transition: transform var(--t-fast) var(--ease);
  }

  .play:active {
    transform: scale(0.94);
  }

  .time {
    flex: none;
    width: 112px;
    font-size: 12px;
  }

  .track {
    position: relative;
    flex: 1;
    height: 44px;
    border-radius: var(--radius-sm);
    background: var(--thumb-bg);
    touch-action: none;
  }

  .strip {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background-size: 100% 100%;
    opacity: 0.85;
  }

  .shade {
    position: absolute;
    top: 0;
    bottom: 0;
    background: rgba(0, 0, 0, 0.6);
  }

  .shade:first-of-type {
    border-radius: var(--radius-sm) 0 0 var(--radius-sm);
  }

  .sel {
    position: absolute;
    top: -2px;
    bottom: -2px;
    border-radius: 6px;
    box-shadow: inset 0 0 0 2px var(--accent);
    pointer-events: none;
  }

  .social {
    display: flex;
    gap: 20px;
    width: 520px;
    max-width: 100%;
  }

  .mock-wrap {
    flex: none;
    display: grid;
    place-items: center;
    width: 150px;
    height: 240px;
  }

  .mock {
    position: relative;
    display: flex;
    flex-direction: column;
    width: 126px;
    height: 224px;
    overflow: hidden;
    border-radius: 12px;
    background: #0e0e10;
    box-shadow:
      0 0 0 2px var(--hairline-strong, rgba(255, 255, 255, 0.16)),
      0 10px 30px rgba(0, 0, 0, 0.4);
    font-size: 11px;
    font-weight: 600;
    color: rgba(255, 255, 255, 0.85);
    transition:
      height var(--t-slow) var(--ease),
      width var(--t-slow) var(--ease);
  }

  .mock.square {
    width: 150px;
    height: 150px;
  }

  .mock > div {
    display: grid;
    place-items: center;
  }

  .m-cam {
    flex: 1;
    background: linear-gradient(135deg, #3d5a80, #293241);
  }

  .m-game {
    flex: 2;
    background: linear-gradient(135deg, #2a9d8f, #264653);
  }

  .m-game.full {
    flex: 1;
  }

  .m-blur {
    position: absolute;
    inset: 0;
    background: linear-gradient(135deg, #2a9d8f, #264653);
    filter: blur(6px) brightness(0.6);
  }

  .m-fit {
    position: absolute;
    left: 0;
    right: 0;
    top: 50%;
    aspect-ratio: 16 / 9;
    transform: translateY(-50%);
    background: linear-gradient(135deg, #2a9d8f, #264653);
  }

  .social-opts {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .social-opts .label {
    margin-top: 4px;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-2);
  }

  .marker {
    position: absolute;
    top: -5px;
    width: 10px;
    height: 10px;
    margin-left: -5px;
    padding: 0;
    border: 2px solid var(--surface-strong, #1f1f23);
    border-radius: 2px;
    background: #ffc53d;
    transform: rotate(45deg);
    z-index: 3;
    cursor: pointer;
    transition: transform var(--t-fast) var(--ease);
  }

  .marker:hover {
    transform: rotate(45deg) scale(1.3);
  }

  .kf {
    position: absolute;
    bottom: 0;
    width: 1px;
    height: 6px;
    background: rgba(255, 255, 255, 0.55);
    pointer-events: none;
  }

  .handle {
    position: absolute;
    top: -2px;
    bottom: -2px;
    width: 14px;
    z-index: 2;
    display: grid;
    place-items: center;
    background: var(--accent);
    cursor: ew-resize;
    transition: filter var(--t-fast) var(--ease);
  }

  .h-start {
    transform: translateX(-100%);
    border-radius: 6px 0 0 6px;
  }

  .h-end {
    border-radius: 0 6px 6px 0;
  }

  .handle span {
    width: 2px;
    height: 14px;
    border-radius: 1px;
    background: var(--on-accent);
    opacity: 0.8;
  }

  .handle:hover,
  .handle.active {
    filter: brightness(1.12);
  }

  .head {
    position: absolute;
    top: -6px;
    bottom: -6px;
    width: 2px;
    margin-left: -1px;
    z-index: 3;
    border-radius: 1px;
    background: #fff;
    box-shadow: 0 0 0 1px rgba(0, 0, 0, 0.35);
    pointer-events: none;
  }

  .row2 {
    display: flex;
    align-items: center;
    gap: 16px;
    flex-wrap: wrap;
  }

  .range {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .range .chip {
    transition: background var(--t-fast) var(--ease);
  }

  .range .chip:hover,
  .toggle:hover {
    background: var(--surface-hover);
    color: var(--text);
  }

  .mutes {
    display: flex;
    gap: 6px;
  }

  .toggle {
    color: var(--text);
  }

  .toggle.off {
    color: var(--text-3);
    text-decoration: line-through;
  }

  .speed {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-width: 58px;
    height: 30px;
    padding: 0 8px;
    border-radius: var(--radius-sm);
    font-size: 12px;
    font-weight: 600;
    color: var(--text-2);
  }

  .speed:hover {
    color: var(--text);
    background: var(--surface-hover);
  }

  .speed.on {
    color: var(--accent);
  }

  .save :global(.spin) {
    margin-right: 4px;
  }

  .save {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }

  .mode {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .step {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .pos {
    min-width: 44px;
    font-size: 12px;
    text-align: center;
    color: var(--text-3);
  }

  .keys {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 8px 20px;
    margin: 4px 0 0;
    font-size: 13px;
  }

  .keys dt {
    font-weight: 600;
    white-space: nowrap;
  }

  .keys dd {
    margin: 0;
    color: var(--text-2);
  }

  .icon-btn.on {
    color: #ffd34d;
  }

  .save :global(.spin),
  .acts :global(.spin) {
    animation: spin 0.9s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  /* ---------------------------------------------------------- edit tools */
  video {
    transition:
      transform 0.25s var(--ease),
      clip-path 0.25s var(--ease);
  }

  .grip {
    cursor: grab;
  }

  .grip:active {
    cursor: grabbing;
  }

  .shade.cut {
    background: repeating-linear-gradient(135deg, rgba(255, 70, 70, 0.55) 0 6px, rgba(120, 0, 0, 0.6) 6px 12px);
    border-radius: 0;
  }

  .sel.cut {
    box-shadow: inset 0 0 0 2px #ff5a5a;
  }

  .zoom {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    margin-left: 6px;
  }

  .icon-btn.sm {
    width: 26px;
    height: 26px;
  }

  .zl {
    font-size: 11px;
    font-weight: 600;
    color: var(--accent);
    padding: 2px 4px;
    border-radius: 6px;
  }

  .zl:hover {
    background: var(--surface-hover);
  }

  .btn.on {
    color: var(--accent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 60%, transparent);
  }

  .edits {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: 10px 18px;
    padding-top: 12px;
    border-top: 1px solid var(--border);
  }

  .tool {
    display: grid;
    gap: 5px;
    align-content: start;
    flex: 0 0 auto;
  }

  .edits :global(.seg) {
    min-width: calc(var(--n) * 42px);
    height: 28px;
  }

  .edits :global(.seg button) {
    font-size: 12px;
  }

  .tool .label {
    font-size: 12px;
    font-weight: 600;
    color: var(--text-2);
    display: flex;
    justify-content: space-between;
  }

  .row-btns {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .edits .icon-btn.on,
  .edits .chip.on {
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 16%, transparent);
  }

  .edits .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-left: 6px;
  }

  .vol {
    width: 180px;
    accent-color: var(--accent);
    height: 30px;
  }

  .edit-note {
    flex: 1 0 100%;
    margin: 0;
  }
</style>
