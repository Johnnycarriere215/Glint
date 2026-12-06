<script lang="ts">
  // A small picture of the recording: the screen, with the camera where it will
  // appear (live when the camera is running). Clicking it opens the full-screen
  // editor.
  import { type WebcamShape } from "../lib/api";
  import { pollCamera } from "../lib/camfeed";
  import Camera from "@lucide/svelte/icons/camera";

  let {
    x,
    y,
    w,
    aspect,
    shape,
    live,
    active,
    onopen,
  }: {
    x: number;
    y: number;
    w: number;
    aspect: number;
    shape: WebcamShape;
    /** Frames are arriving: poll and draw them. */
    live: boolean;
    /** Polling allowed (window visible). */
    active: boolean;
    onopen: () => void;
  } = $props();

  // The picture is 16:9, so the box's height as a share of it is w·16/9/aspect.
  const hFrac = $derived((w * 16) / 9 / aspect);

  let canvas = $state<HTMLCanvasElement>();
  let hasFrame = $state(false);

  $effect(() => {
    if (!live || !active || !canvas) {
      hasFrame = false;
      return;
    }
    return pollCamera(canvas, { interval: 100, onframe: (h) => (hasFrame = h) });
  });
</script>

<button class="screen" aria-label="Arrange the camera on screen" title="Arrange on screen" onclick={onopen}>
  <span
    class="cam {shape}"
    style:left="{x * 100}%"
    style:top="{y * 100}%"
    style:width="{w * 100}%"
    style:height="{hFrac * 100}%"
  >
    <canvas bind:this={canvas} class:on={hasFrame}></canvas>
    {#if !hasFrame}<Camera size={14} />{/if}
  </span>
</button>

<style>
  .screen {
    position: relative;
    display: block;
    width: 240px;
    aspect-ratio: 16 / 9;
    padding: 0;
    border-radius: var(--radius-sm);
    background: var(--field);
    box-shadow: inset 0 0 0 1px var(--border);
    overflow: hidden;
    flex: none;
    cursor: pointer;
    transition: box-shadow var(--t-fast) var(--ease);
  }

  .screen:hover {
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .screen:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .cam {
    position: absolute;
    display: grid;
    place-items: center;
    background: var(--accent);
    color: var(--on-accent);
    overflow: hidden;
    border-radius: 2px;
    transition:
      top var(--t) var(--ease),
      left var(--t) var(--ease),
      width var(--t) var(--ease),
      height var(--t) var(--ease);
  }

  .cam.square {
    border-radius: 0;
  }

  .cam.circle {
    border-radius: 50%;
  }

  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
  }

  canvas.on {
    opacity: 1;
  }
</style>
