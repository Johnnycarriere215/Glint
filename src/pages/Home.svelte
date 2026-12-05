<script lang="ts">
  import { app } from "../lib/state.svelte";
  import { api } from "../lib/api";
  import { resLabel } from "../lib/format";
  import StatusDot from "../components/StatusDot.svelte";
  import Keycap from "../components/Keycap.svelte";
  import ClipCard from "../components/ClipCard.svelte";
  import Zap from "@lucide/svelte/icons/zap";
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

  const s = $derived(app.settings!);
  const st = $derived(app.status);
  const state = $derived(st?.state ?? "starting");
  const len = $derived(s.clipLength);
  const recent = $derived(app.clips.slice(0, 3));
  const folderName = $derived(
    app.outputDir === app.downloadsDir ? "Downloads" : (app.outputDir.split(/[\\/]/).filter(Boolean).pop() ?? "your folder"),
  );

  const headline = $derived(
    state === "recording"
      ? `Recording · last ${len}s`
      : state === "paused"
        ? "Paused"
        : state === "error"
          ? "Recording stopped"
          : st?.detecting
            ? "Finding the best encoder…"
            : "Starting…",
  );

  // `buffered` is computed on request; poll it while the buffer is still filling.
  $effect(() => {
    if (!app.visible || state !== "recording") return;
    const t = setInterval(async () => {
      if ((app.status?.buffered ?? 0) >= len - 0.05) return;
      try {
        app.status = await api.status();
      } catch {}
    }, 1000);
    return () => clearInterval(t);
  });

  const fill = $derived(st && len ? Math.min(1, st.buffered / len) : 0);
</script>

<div class="home">
  <header class="head">
    <h1 class="title">Home</h1>
  </header>

  <section class="card hero" class:live={state === "recording"}>
    <div class="glow" aria-hidden="true"></div>
    <div class="main">
      <div class="state">
        <StatusDot state={st?.state} size={10} />
        <h2 class="heading">{headline}</h2>
      </div>

      {#if state === "error"}
        <p class="desc">{st?.error ?? "The recorder stopped unexpectedly."}</p>
      {:else if state === "paused"}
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
            <Zap size={12} />{st.encoderLabel}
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
      {#if state === "paused"}
        <button class="btn primary lg" onclick={() => app.togglePause()}>
          <Play size={16} />Resume recording
        </button>
      {:else if state === "error"}
        <button class="btn lg" onclick={() => api.redetect()}>
          <RotateCcw size={16} />Try again
        </button>
      {:else}
        <button class="btn primary lg save" disabled={state !== "recording"} onclick={() => app.saveNow()}>
          {#if app.saving > 0}
            <LoaderCircle size={16} class="spin" />Saving…
          {:else}
            <Download size={16} />Save clip now
          {/if}
        </button>
      {/if}
      <div class="buffer" class:dim={state !== "recording"}>
        <div class="bar"><span style:transform="scaleX({fill})"></span></div>
        <span class="caption num">
          {#if state === "recording"}{Math.floor(st?.buffered ?? 0)}s of {len}s buffered{:else}Buffer empty{/if}
        </span>
      </div>
    </div>
  </section>

  <section class="recent">
    <div class="section-head">
      <h2 class="heading">Recent clips</h2>
      {#if app.clips.length}
        <button class="btn ghost sm" onclick={() => app.go("library")}>View all<ArrowRight size={14} /></button>
      {/if}
    </div>

    {#if recent.length}
      <div class="grid">
        {#each recent as clip (clip.path)}
          <ClipCard {clip} onopen={(c) => (app.playing = c)} oncontext={(e, c) => (app.clipMenu = { x: e.clientX, y: e.clientY, clip: c })} />
        {/each}
      </div>
    {:else if app.clipsLoaded}
      <div class="card empty">
        <div class="empty-art" aria-hidden="true"><Keycap accel={app.hotkey.accelerator} size="lg" /></div>
        <div>
          <p class="heading">No clips yet</p>
          <p class="muted">
            When something great happens, press {app.hotkey.accelerator}. Your clip lands in {folderName} in about a second.
          </p>
        </div>
        <button class="btn sm" onclick={() => api.openFolder()}><FolderOpen size={14} />Open folder</button>
      </div>
    {/if}
  </section>
</div>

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

  .glow {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background:
      radial-gradient(120% 140% at 100% 0%, var(--accent-softer), transparent 55%),
      radial-gradient(60% 90% at 0% 0%, color-mix(in srgb, var(--rec) 7%, transparent), transparent 60%);
    opacity: 0;
    transition: opacity 600ms var(--ease);
    pointer-events: none;
  }

  .hero.live .glow {
    opacity: 1;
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
    background: linear-gradient(90deg, color-mix(in srgb, var(--accent) 70%, transparent), var(--accent));
    transform-origin: left;
    transition: transform 1s linear;
  }

  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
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

  .empty-art {
    display: grid;
    place-items: center;
    width: 72px;
    height: 72px;
    border-radius: 16px;
    background: var(--surface);
    box-shadow: inset 0 0 0 1px var(--border);
  }
</style>
