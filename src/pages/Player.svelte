<script lang="ts">
  import { onMount } from "svelte";
  import { app } from "../lib/state.svelte";
  import { api, fileUrl, errText, type ClipInfo, type Mp4Info } from "../lib/api";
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
  const lossless = $derived(
    start <= 0.5 / (info?.fps || 60) || keyframes.some((k) => Math.abs(k - start) <= 0.5 / (info?.fps || 60)),
  );
  const pct = (t: number) => (duration ? (t / duration) * 100 : 0);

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
    if (!video.paused && trimmed && current >= end - 0.02) {
      video.currentTime = start;
    }
  }

  function toggle() {
    if (!video) return;
    if (video.paused) {
      if (current >= end - 0.05 || current < start) video.currentTime = start;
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
    return Math.max(0, Math.min(1, (clientX - r.left) / r.width)) * duration;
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
    if (dragging === "end") seek(start);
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
  }

  async function saveTrim() {
    if (saving || !trimmed) return;
    saving = true;
    try {
      const r = await api.trim(clip.path, start, end, muteDesktop, muteMic);
      app.upsertClip(r.clip);
      app.flash(`Saved “${r.clip.name}”${r.lossless ? " · lossless" : ""}`);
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
    if (video) video.playbackRate = speed;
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
    ["Ctrl + S", "Save the trim"],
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
          saveTrim();
        }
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
        ontimeupdate={timeupdate}
        onclick={toggle}
        ondblclick={() => video?.requestFullscreen?.()}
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
      >
        <div class="strip" style:background-image={sprite ? `url(${sprite})` : "none"}></div>
        <div class="shade" style:left="0" style:width="{pct(start)}%"></div>
        <div class="shade" style:left="{pct(end)}%" style:right="0"></div>
        <div class="sel" style:left="{pct(start)}%" style:width="{pct(end - start)}%"></div>
        {#each keyframes as k (k)}
          <span class="kf" style:left="{pct(k)}%"></span>
        {/each}
        {#each markers as m, i (i)}
          <button
            class="marker"
            style:left="{pct(m)}%"
            title="Marked moment · {preciseTime(m)}"
            aria-label="Jump to marked moment at {preciseTime(m)}"
            onpointerdown={(e) => {
              e.stopPropagation();
              seek(Math.max(0, m - 2));
            }}
          ></button>
        {/each}
        <button
          class="handle h-start"
          class:active={dragging === "start"}
          style:left="{pct(start)}%"
          aria-label="Trim start"
          onpointerdown={(e) => grab(e, "start")}
          onpointermove={drag}
          onpointerup={release}
        ><span></span></button>
        <button
          class="handle h-end"
          class:active={dragging === "end"}
          style:left="{pct(end)}%"
          aria-label="Trim end"
          onpointerdown={(e) => grab(e, "end")}
          onpointermove={drag}
          onpointerup={release}
        ><span></span></button>
        <div class="head" style:left="{pct(current)}%"></div>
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
        <span class="caption">{preciseTime(end - start)} selected</span>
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
        {#if trimmed}
          <span class="mode caption" title={lossless ? "The cut starts on a keyframe, so nothing is re-encoded" : "The start isn't on a keyframe, so the video is re-encoded on your GPU. Drag the start onto a tick mark for a lossless cut"}>
            {#if lossless}<Zap size={12} />Lossless{:else}Re-encode{/if}
          </span>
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
        <button class="btn primary sm" disabled={!trimmed || saving} onclick={saveTrim} title="Saves a new file; the original is kept (Ctrl+S)">
          {#if saving}<LoaderCircle size={14} class="spin" />Saving…{:else}<Scissors size={14} />Save trim{/if}
        </button>
      </div>
    </div>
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
</style>
