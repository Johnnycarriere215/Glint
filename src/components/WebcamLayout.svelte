<script lang="ts">
  // A small picture of the recording: the screen, with the camera where it will
  // appear (live when the camera is running). Click a corner to move it there.
  import { api, type WebcamPosition, type WebcamSize } from "../lib/api";
  import Camera from "@lucide/svelte/icons/camera";

  let {
    position,
    size,
    live,
    active,
    onmove,
  }: {
    position: WebcamPosition;
    size: WebcamSize;
    /** Frames are arriving: poll and draw them. */
    live: boolean;
    /** Polling allowed (window visible). */
    active: boolean;
    onmove: (p: WebcamPosition) => void;
  } = $props();

  const FRAC: Record<WebcamSize, number> = { small: 0.16, medium: 0.22, large: 0.3 };
  const CORNERS: { id: WebcamPosition; label: string }[] = [
    { id: "top-left", label: "Top left" },
    { id: "top-right", label: "Top right" },
    { id: "bottom-left", label: "Bottom left" },
    { id: "bottom-right", label: "Bottom right" },
  ];

  let canvas = $state<HTMLCanvasElement>();
  let hasFrame = $state(false);

  $effect(() => {
    if (!live || !active || !canvas) {
      hasFrame = false;
      return;
    }
    const cv = canvas;
    let stop = false;
    let timer = 0;
    const tick = async () => {
      try {
        const buf = await api.webcamPreview();
        if (stop) return;
        if (buf.byteLength > 8) {
          const head = new DataView(buf, 0, 8);
          const w = head.getUint32(0, true);
          const h = head.getUint32(4, true);
          const px = new Uint8ClampedArray(buf, 8, w * h * 4);
          const rgba = new Uint8ClampedArray(px.length);
          for (let i = 0; i < px.length; i += 4) {
            rgba[i] = px[i + 2];
            rgba[i + 1] = px[i + 1];
            rgba[i + 2] = px[i];
            rgba[i + 3] = px[i + 3];
          }
          if (cv.width !== w || cv.height !== h) {
            cv.width = w;
            cv.height = h;
          }
          cv.getContext("2d")?.putImageData(new ImageData(rgba, w, h), 0, 0);
          hasFrame = true;
        } else {
          hasFrame = false;
        }
      } catch {
        hasFrame = false;
      }
      if (!stop) timer = window.setTimeout(tick, 100);
    };
    tick();
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  });
</script>

<div class="screen" role="radiogroup" aria-label="Camera position">
  {#each CORNERS as c (c.id)}
    <button
      class="zone {c.id}"
      role="radio"
      aria-checked={position === c.id}
      aria-label={c.label}
      title={c.label}
      onclick={() => onmove(c.id)}
    ></button>
  {/each}
  <div class="cam {position}" style:--f={FRAC[size]}>
    <canvas bind:this={canvas} class:on={hasFrame}></canvas>
    {#if !hasFrame}<Camera size={14} />{/if}
  </div>
</div>

<style>
  .screen {
    position: relative;
    width: 240px;
    aspect-ratio: 16 / 9;
    border-radius: var(--radius-sm);
    background: var(--field);
    box-shadow: inset 0 0 0 1px var(--border);
    overflow: hidden;
    flex: none;
  }

  .zone {
    position: absolute;
    width: 50%;
    height: 50%;
    border-radius: 0;
    transition: background var(--t-fast) var(--ease);
  }

  .zone:hover {
    background: var(--accent-softer);
  }

  .zone:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }

  .zone.top-left {
    top: 0;
    left: 0;
  }
  .zone.top-right {
    top: 0;
    right: 0;
  }
  .zone.bottom-left {
    bottom: 0;
    left: 0;
  }
  .zone.bottom-right {
    bottom: 0;
    right: 0;
  }

  /* Same proportions as the recording: width is a share of the screen width,
     and (both being 16:9) the height is the same share of the screen height.
     The margin is 2.5% of the screen height, which is 1.4% of its width. */
  .cam {
    position: absolute;
    width: calc(var(--f) * 100%);
    aspect-ratio: 16 / 9;
    display: grid;
    place-items: center;
    border-radius: 2px;
    background: var(--accent);
    color: var(--on-accent);
    pointer-events: none;
    overflow: hidden;
    top: 2.5%;
    left: 1.4%;
    transition:
      top var(--t) var(--ease),
      left var(--t) var(--ease),
      width var(--t) var(--ease);
  }

  .cam.top-right,
  .cam.bottom-right {
    left: calc(100% - var(--f) * 100% - 1.4%);
  }

  .cam.bottom-left,
  .cam.bottom-right {
    top: calc(100% - var(--f) * 100% - 2.5%);
  }

  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    opacity: 0;
  }

  canvas.on {
    opacity: 1;
  }
</style>
