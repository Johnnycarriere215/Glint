<script lang="ts">
  import { app } from "../lib/state.svelte";
  import { api, errText } from "../lib/api";
  import { resLabel, size } from "../lib/format";
  import StatusDot from "../components/StatusDot.svelte";
  import Keycap from "../components/Keycap.svelte";
  import ClipCard from "../components/ClipCard.svelte";
  import Cpu from "@lucide/svelte/icons/cpu";
  import Monitor from "@lucide/svelte/icons/monitor";
  import Volume2 from "@lucide/svelte/icons/volume-2";
  import VolumeX from "@lucide/svelte/icons/volume-x";
  import Mic from "@lucide/svelte/icons/mic";
  import MicOff from "@lucide/svelte/icons/mic-off";
  import Camera from "@lucide/svelte/icons/camera";
  import CameraOff from "@lucide/svelte/icons/camera-off";
  import LoaderCircle from "@lucide/svelte/icons/loader-circle";
  import Download from "@lucide/svelte/icons/download";
  import Play from "@lucide/svelte/icons/play";
  import RotateCcw from "@lucide/svelte/icons/rotate-ccw";
  import TriangleAlert from "@lucide/svelte/icons/triangle-alert";
  import FolderOpen from "@lucide/svelte/icons/folder-open";
  import ArrowRight from "@lucide/svelte/icons/arrow-right";
  import Circle from "@lucide/svelte/icons/circle";
  import Square from "@lucide/svelte/icons/square";
  import Pause from "@lucide/svelte/icons/pause";
  import Radio from "@lucide/svelte/icons/radio";
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import Menu, { type MenuItem } from "../components/ui/Menu.svelte";

  const s = $derived(app.settings!);
  const st = $derived(app.status);
  const recState = $derived(st?.state ?? "starting");
  const len = $derived(s.clipLength);
  // Shorter saves than the whole buffer.
  const lengths = $derived([10, 15, 60, 120, 300].filter((n) => n < len));
  const lengthLabel = (n: number) => (n < 60 ? `${n} seconds` : n === 60 ? "1 minute" : `${n / 60} minutes`);
  let lenMenu = $state<{ x: number; y: number } | null>(null);
  function openLengths(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    lenMenu = { x: r.right - 180, y: r.bottom + 4 };
  }
  const lengthItems = $derived<MenuItem[]>(
    lengths.map((n) => ({ label: `Save the last ${lengthLabel(n)}`, run: () => app.saveNow(n) })),
  );
  const recent = $derived(app.clips.slice(0, 3));
  const clipBytes = $derived(app.clips.reduce((n, c) => n + c.size, 0));

  // Free space on the clips drive, checked when Home is shown and after each new clip.
  let disk = $state<{ free: number; total: number } | null>(null);
  $effect(() => {
    void app.clips.length;
    void app.outputDir;
    if (!app.visible) return;
    api
      .diskSpace()
      .then((d) => (disk = d))
      .catch(() => {});
  });
  /** Under 10 GB free, or under 5% of the drive: worth a warning. */
  const lowDisk = $derived(!!disk && (disk.free < 10e9 || disk.free < disk.total * 0.05));
  const folderName = $derived(
    app.outputDir === app.downloadsDir && app.platform === "windows" ? "Downloads" : (app.outputDir.split(/[\\/]/).filter(Boolean).pop() ?? "your folder"),
  );

  const headline = $derived(
    recState === "recording"
      ? `Recording · last ${len}s`
      : recState === "paused"
        ? app.gaming.waiting
          ? "Waiting for a game"
          : "Paused"
        : recState === "error"
          ? "Recording stopped"
          : st?.detecting
            ? "Finding the best encoder…"
            : "Starting…",
  );

  // `buffered` is computed on request; poll it while the buffer is still filling.
  $effect(() => {
    if (!app.visible || recState !== "recording") return;
    const t = setInterval(async () => {
      if ((app.status?.buffered ?? 0) >= len - 0.05) return;
      try {
        app.status = await api.status();
      } catch {}
    }, 1000);
    return () => clearInterval(t);
  });

  const fill = $derived(st && len ? Math.min(1, st.buffered / len) : 0);

  // ------------------------------------------------------------ record & stream
  const rec = $derived(app.recording);
  const live = $derived(app.stream);
  const clock = (secs: number) => {
    const t = Math.floor(secs);
    const h = Math.floor(t / 3600);
    const m = Math.floor((t % 3600) / 60);
    const ss = String(t % 60).padStart(2, "0");
    return h ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
  };
  // The backend sends the elapsed time every second; tick locally in between.
  let now = $state(Date.now());
  let recAt = $state(Date.now());
  let liveAt = $state(Date.now());
  $effect(() => {
    void app.recording;
    recAt = Date.now();
  });
  $effect(() => {
    void app.stream;
    liveAt = Date.now();
  });
  $effect(() => {
    if (!app.visible || !(rec.active || live.state === "live")) return;
    const t = setInterval(() => (now = Date.now()), 250);
    return () => clearInterval(t);
  });
  // A paused recording's clock stands still.
  const recElapsed = $derived(rec.active ? rec.elapsed + (rec.paused ? 0 : Math.max(0, now - recAt) / 1000) : 0);
  const linuxRec = app.platform === "linux";
  /** Where recordings go (Linux can have its own folder). */
  const recFolder = $derived(
    linuxRec && s.recDir ? (s.recDir.split(/[\\/]/).filter(Boolean).pop() ?? "your folder") : folderName,
  );
  const recWhat = $derived(
    linuxRec
      ? [
          rec.active && rec.height ? `${rec.height}p` : s.recHeight ? `${s.recHeight}p` : "Full size",
          (rec.active ? rec.format : s.recFormat)?.toUpperCase(),
          rec.active && rec.camera ? "with your camera" : "",
        ]
          .filter(Boolean)
          .join(" · ")
      : "",
  );
  const liveElapsed = $derived(live.state === "live" ? live.elapsed + Math.max(0, now - liveAt) / 1000 : 0);
  const recNote = $derived(
    rec.finishing
      ? "Saving your recording…"
      : rec.active
        ? rec.paused
          ? "Nothing is recorded until you resume."
          : rec.downscaled
            ? "Past a minute: it will be saved at 720p."
            : app.platform !== "linux" && s.recordDownscale && (st?.height ?? 0) > 720
              ? "Under a minute it keeps full quality; longer recordings are saved at 720p."
              : linuxRec
                ? `${recWhat}. Clips keep working while you record.`
                : "Clips keep working while you record."
        : linuxRec
          ? `${recWhat}, saved to ${recFolder}. Clips keep working while you record.`
          : "Record for as long as you like. Saved to " + folderName + ".",
  );
  // Stream health: the upload rate against the bitrate it should reach.
  const hist = $derived(app.kbpsHistory);
  const target = $derived(s.streamBitrate || 6000);
  const lastKbps = $derived(hist.slice(-6));
  const struggling = $derived(
    live.state === "live" && lastKbps.length >= 6 && lastKbps.reduce((a, b) => a + b, 0) / lastKbps.length < target * 0.7,
  );
  const spark = $derived.by(() => {
    if (hist.length < 2) return "";
    const max = Math.max(target * 1.25, ...hist);
    const w = 120;
    const h = 28;
    return hist
      .map((v, i) => `${((i / (hist.length - 1)) * w).toFixed(1)},${(h - (v / max) * h).toFixed(1)}`)
      .join(" ");
  });
  const liveNote = $derived(
    live.state === "live"
      ? struggling
        ? `${Math.round(live.kbps)} kbps · your upload can't keep up with ${target} kbps. Lower the bitrate in Settings.`
        : `${Math.round(live.kbps)} kbps · healthy${live.dropped ? ` · ${live.dropped} dropped frames` : ""}`
      : live.state === "connecting"
        ? `Connecting to ${live.service}…`
        : live.state === "reconnecting"
          ? "Connection dropped. Reconnecting…"
          : live.state === "error"
            ? (live.error ?? "The stream stopped.")
            : live.keySet
              ? `Stream to ${s.streamService === "twitch" ? "Twitch" : s.streamService === "youtube" ? "YouTube" : "your server"}. Clips keep working while you're live.`
              : "Add your stream key in Settings to go live.",
  );
  const run = (f: () => Promise<unknown>) => f().catch((e) => app.flash(errText(e), "error"));
</script>

<div class="home">
  <header class="head">
    <h1 class="title">Home</h1>
  </header>

  <section class="card hero" class:live={recState === "recording"}>
    <div class="main">
      <div class="state">
        <StatusDot state={st?.state} size={10} />
        <h2 class="heading">{headline}</h2>
      </div>

      {#if recState === "error"}
        <p class="desc">{st?.error ?? "The recorder stopped unexpectedly."}</p>
      {:else if recState === "paused" && app.gaming.waiting}
        <p class="desc">
          "Clip only while playing" is on. Glint starts keeping the last {len} seconds as soon as a game is in front.
        </p>
      {:else if recState === "paused"}
        <p class="desc">Nothing is being recorded. Resume to keep the last {len} seconds ready to save.</p>
      {:else}
        <p class="desc">
          Press <Keycap accel={app.hotkey.accelerator} size="sm" /> anytime to save the last {len} seconds to {folderName}.
        </p>
      {/if}

      {#if !app.hotkey.ok}
        <p class="warn">
          <TriangleAlert size={14} />
          {app.hotkey.error ?? `${app.hotkey.accelerator} is taken by another app.`}
          <button class="link" onclick={() => app.go("settings")}>Choose another key</button>
        </p>
      {/if}

      <div class="chips">
        {#if st?.encoderLabel}
          <span class="chip" title={st.zeroCopy ? "GPU zero-copy capture" : "Hardware encoder"}>
            <Cpu size={12} />{st.encoderLabel}
          </span>
        {/if}
        {#if st?.width}
          <span class="chip"><Monitor size={12} />{resLabel(st.width, st.height, st.fps)}</span>
        {/if}
        <button
          class="chip toggle"
          class:off={!s.desktopAudio}
          aria-pressed={s.desktopAudio}
          title={s.desktopAudio ? "Desktop audio is recorded. Click to turn it off." : "Desktop audio is off. Click to record it."}
          onclick={() => app.update({ desktopAudio: !s.desktopAudio })}
        >
          {#if s.desktopAudio}<Volume2 size={12} />{:else}<VolumeX size={12} />{/if}Desktop
        </button>
        <button
          class="chip toggle"
          class:off={!s.micAudio}
          aria-pressed={s.micAudio}
          title={s.micAudio ? "Your mic is recorded. Click to mute it." : "Your mic is off. Click to record it."}
          onclick={() => app.update({ micAudio: !s.micAudio })}
        >
          {#if s.micAudio}<Mic size={12} />{:else}<MicOff size={12} />{/if}Mic
        </button>
        <button
          class="chip toggle"
          class:off={!s.webcam}
          class:problem={s.webcam && !!st?.camera?.error}
          aria-pressed={s.webcam}
          title={s.webcam
            ? (st?.camera?.error ?? "Your webcam is in the recording. Click to turn it off.")
            : "Click to add your webcam to the recording."}
          onclick={() => app.update({ webcam: !s.webcam })}
        >
          {#if s.webcam}<Camera size={12} />{:else}<CameraOff size={12} />{/if}Webcam
        </button>
      </div>
    </div>

    <div class="side">
      {#if recState === "paused"}
        <button class="btn primary lg" onclick={() => app.togglePause()}>
          <Play size={16} />Resume clipping
        </button>
      {:else if recState === "error"}
        <button class="btn lg" onclick={() => api.redetect()}>
          <RotateCcw size={16} />Try again
        </button>
      {:else}
        <div class="save-split">
          <button class="btn primary lg save" disabled={recState !== "recording"} onclick={() => app.saveNow()}>
            {#if app.saving > 0}
              <LoaderCircle size={16} class="spin" />Saving…
            {:else}
              <Download size={16} />Save clip now
            {/if}
          </button>
          {#if app.platform === "linux" && lengths.length}
            <button
              class="btn primary lg more"
              aria-label="Save a shorter clip"
              title="Save a shorter clip"
              disabled={recState !== "recording" || app.saving > 0}
              onclick={openLengths}
            >
              <ChevronDown size={16} />
            </button>
          {/if}
        </div>
      {/if}
      <div class="buffer" class:dim={recState !== "recording"}>
        <div class="bar"><span style:transform="scaleX({fill})"></span></div>
        <span class="caption num">
          {#if recState === "recording"}{Math.floor(st?.buffered ?? 0)}s of {len}s buffered{:else}Buffer empty{/if}
        </span>
      </div>
    </div>
  </section>

  <section class="card actions">
    <div class="act">
      <div class="act-text">
        <p class="act-title">
          {#if rec.active}<span class="rec-dot" class:held={rec.paused} aria-hidden="true"></span>{rec.paused ? "Paused" : "Recording"}
            <span class="num">{clock(recElapsed)}</span>
          {:else}Record{/if}
        </p>
        <p class="caption">{recNote}</p>
      </div>
      <div class="rec-btns">
        {#if linuxRec && rec.active && !rec.finishing}
          <button class="btn" onclick={() => run(api.recordPause)} title={rec.paused ? "Resume recording" : "Pause recording"}>
            {#if rec.paused}<Circle size={14} />Resume{:else}<Pause size={14} />Pause{/if}
          </button>
        {/if}
        <button
          class="btn"
          class:danger={rec.active}
          disabled={rec.finishing || (!linuxRec && !rec.active && recState !== "recording")}
          onclick={() => run(api.record)}
        >
          {#if rec.finishing}<LoaderCircle size={15} class="spin" />Saving…
          {:else if rec.active}<Square size={14} />Stop recording
          {:else}<Circle size={14} />Start recording{/if}
        </button>
      </div>
    </div>
    <div class="act">
      <div class="act-text">
        <p class="act-title">
          {#if live.state === "live"}<span class="live-tag">Live</span><span class="num">{clock(liveElapsed)}</span>
          {:else}Stream{/if}
        </p>
        <p class="caption" class:err={live.state === "error" || struggling}>{liveNote}</p>
      </div>
      {#if live.state === "live" && spark}
        <svg class="spark" class:bad={struggling} viewBox="0 0 120 28" preserveAspectRatio="none" aria-label="Upload rate over the last minute">
          <polyline points={spark} fill="none" stroke-width="1.5" vector-effect="non-scaling-stroke" />
        </svg>
      {/if}
      {#if !live.keySet && live.state === "off"}
        <button class="btn" onclick={() => app.go("settings")}>Set up</button>
      {:else}
        <button
          class="btn"
          class:danger={live.state !== "off" && live.state !== "error"}
          onclick={() => run(api.stream)}
        >
          {#if live.state === "off" || live.state === "error"}<Radio size={15} />Go live{:else}<Square size={14} />End stream{/if}
        </button>
      {/if}
    </div>
  </section>

  {#if lowDisk && disk}
    <div class="card low-disk" role="status">
      <TriangleAlert size={16} />
      <p>
        Only <strong class="num">{size(disk.free)}</strong> free on the drive your clips are saved to. Clips and recordings
        stop saving when it's full.
      </p>
      <button class="btn sm" onclick={() => app.go("library")}>Review clips</button>
    </div>
  {/if}

  <section class="recent">
    <div class="section-head">
      <h2 class="heading">Recent clips</h2>
      {#if app.clips.length}
        <span class="usage num">
          {size(clipBytes)} of clips{#if disk && !lowDisk}{` · ${size(disk.free)} free`}{/if}
        </span>
        <button class="btn ghost sm" onclick={() => app.go("library")}>View all<ArrowRight size={14} /></button>
      {/if}
    </div>

    {#if recent.length}
      <div class="grid">
        {#each recent as clip (clip.path)}
          <ClipCard
            {clip}
            onopen={(c) => (app.playing = c)}
            oncontext={(e, c) => (app.clipMenu = { x: e.clientX, y: e.clientY, clip: c })}
            dragPaths={app.platform === "linux" ? () => [clip.path] : undefined}
          />
        {/each}
      </div>
    {:else if app.clipsLoaded}
      <div class="card empty">
        <div class="empty-art" aria-hidden="true"><Keycap accel={app.hotkey.accelerator} size="lg" /></div>
        <div>
          <p class="heading">No clips yet</p>
          <p class="muted">
            When something great happens, press your shortcut and the clip lands in {folderName} in about a second.
          </p>
        </div>
        <button class="btn sm" onclick={() => api.openFolder()}><FolderOpen size={14} />Open folder</button>
      </div>
    {/if}
  </section>
</div>

{#if lenMenu}
  <Menu x={lenMenu.x} y={lenMenu.y} items={lengthItems} onclose={() => (lenMenu = null)} />
{/if}

<style>
  .home {
    max-width: 960px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 32px;
  }

  .hero {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 32px;
    align-items: center;
    padding: 24px 24px 24px 28px;
    overflow: hidden;
  }

  .main,
  .side {
    position: relative;
  }

  .state {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .state .heading {
    font-size: 17px;
    line-height: 24px;
  }

  .desc {
    margin-top: 8px;
    color: var(--text-2);
    line-height: 24px;
  }

  .desc :global(.keys) {
    vertical-align: -5px;
    margin: 0 2px;
  }

  .warn {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 8px;
    color: var(--warning);
    font-weight: 500;
  }

  .link {
    color: var(--accent);
    font-weight: 550;
    margin-left: 4px;
  }

  .link:hover {
    text-decoration: underline;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 16px;
  }

  .chip.off {
    color: var(--text-3);
  }

  .chip.toggle {
    cursor: pointer;
    transition:
      background var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  .chip.toggle:hover {
    background: var(--surface-hover);
    color: var(--text);
  }

  .chip.toggle:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .chip.problem {
    color: var(--warning);
  }

  .side {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 12px;
    width: 200px;
  }

  .save-split {
    display: flex;
    gap: 1px;
  }

  .save-split .save {
    flex: 1;
    min-width: 0;
  }

  .save-split:has(.more) .save {
    border-top-right-radius: 0;
    border-bottom-right-radius: 0;
  }

  .save-split .more {
    flex: none;
    width: 34px;
    padding: 0;
    justify-content: center;
    border-top-left-radius: 0;
    border-bottom-left-radius: 0;
  }

  .side :global(.spin) {
    animation: spin 0.9s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .buffer {
    display: flex;
    flex-direction: column;
    gap: 6px;
    align-items: center;
    transition: opacity var(--t) var(--ease);
  }

  .buffer.dim {
    opacity: 0.5;
  }

  .bar {
    width: 100%;
    height: 4px;
    border-radius: 4px;
    background: var(--surface-strong);
    overflow: hidden;
  }

  .bar span {
    display: block;
    height: 100%;
    background: var(--accent);
    transform-origin: left;
    transition: transform 1s linear;
  }

  .actions {
    display: grid;
    grid-template-columns: 1fr 1fr;
    padding: 0;
    margin-top: -16px;
  }

  .act {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 16px 20px 16px 24px;
    min-width: 0;
  }


  .act + .act {
    border-left: 1px solid var(--border);
  }

  .act-text {
    min-width: 0;
  }

  .act-title {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
  }

  .act .caption {
    margin-top: 2px;
  }

  .act .caption.err {
    color: var(--danger);
  }

  .act .btn {
    flex-shrink: 0;
  }

  .act :global(.spin) {
    animation: spin 0.9s linear infinite;
  }

  .rec-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--danger);
  }

  .rec-dot.held {
    background: var(--text-3);
  }

  .rec-btns {
    display: flex;
    gap: 8px;
    flex-shrink: 0;
  }

  .spark {
    flex: none;
    width: 96px;
    height: 28px;
    stroke: var(--success, #3ecf8e);
  }

  .spark.bad {
    stroke: var(--danger);
  }

  .live-tag {
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--danger);
    color: #fff;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  .usage {
    margin-left: auto;
    font-size: 12px;
    color: var(--text-3);
  }

  .low-disk {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 16px;
    margin-bottom: 24px;
    color: var(--warning);
  }

  .low-disk p {
    flex: 1;
    margin: 0;
    font-size: 13px;
    color: var(--text);
  }

  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 12px;
    min-height: 28px;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px;
    margin: 0 -6px;
  }

  .empty {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    gap: 24px;
    align-items: center;
    padding: 24px 28px;
  }

  .empty .muted {
    margin-top: 4px;
  }

  /* Grows with the shortcut: "Ctrl Shift F12" is three keycaps wide. */
  .empty-art {
    display: grid;
    place-items: center;
    min-width: 72px;
    height: 72px;
    padding: 0 16px;
    border-radius: 16px;
    background: var(--surface);
    box-shadow: inset 0 0 0 1px var(--border);
  }

  @media (max-width: 820px) {
    .hero {
      grid-template-columns: minmax(0, 1fr);
      gap: 20px;
    }
    .grid {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }

  @media (max-width: 640px) {
    .empty {
      grid-template-columns: minmax(0, 1fr);
      justify-items: start;
      gap: 16px;
    }
  }

  @media (max-width: 560px) {
    .grid,
    .actions {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
