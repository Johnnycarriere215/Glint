<script lang="ts">
  import { onMount } from "svelte";
  import { api, fileUrl, type ClipInfo } from "../lib/api";
  import { duration, size, when } from "../lib/format";
  import Film from "@lucide/svelte/icons/film";
  import Star from "@lucide/svelte/icons/star";

  let {
    clip,
    scrub = false,
    onopen,
    oncontext,
  }: {
    clip: ClipInfo;
    scrub?: boolean;
    onopen?: (clip: ClipInfo) => void;
    oncontext?: (e: MouseEvent, clip: ClipInfo) => void;
  } = $props();

  const FRAMES = 12;

  let el: HTMLElement;
  // Writable derived: follows the clip, and is set locally once a thumbnail is generated.
  let thumb = $derived<string | null>(clip.thumb ? fileUrl(clip.thumb) : null);
  let thumbReady = $state(false);
  let sprite = $state<string | null>(null);
  let spriteReady = $state(false);
  let frame = $state(-1);
  let progress = $state(0);
  let spriteRequested = false;

  onMount(() => {
    if (clip.thumb) return;
    // Generate thumbnails only for cards that scroll into view.
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          io.disconnect();
          api
            .thumb(clip.path)
            .then((p) => (thumb = fileUrl(p)))
            .catch(() => {});
        }
      },
      { rootMargin: "200px" },
    );
    io.observe(el);
    return () => io.disconnect();
  });

  // A thumbnail can fail to load if another program (an antivirus scan, say)
  // has the file open for a moment: retry a few times with a fresh URL. The
  // asset protocol ignores the query string.
  let retries = 0;
  function thumbError() {
    if (!thumb || retries >= 3) return;
    retries += 1;
    const base = thumb.split("?")[0];
    setTimeout(() => (thumb = `${base}?retry=${retries}`), 400 * retries);
  }

  function enter() {
    if (!scrub || spriteRequested) return;
    spriteRequested = true;
    api
      .sprite(clip.path)
      .then((p) => {
        sprite = fileUrl(p);
        const img = new Image();
        img.onload = () => (spriteReady = true);
        img.src = sprite;
      })
      .catch(() => {});
  }

  function move(e: PointerEvent) {
    if (!scrub) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const f = Math.min(0.999, Math.max(0, (e.clientX - r.left) / r.width));
    progress = f;
    frame = Math.floor(f * FRAMES);
  }

  function leave() {
    frame = -1;
  }
</script>

<button
  bind:this={el}
  class="clip"
  onclick={() => onopen?.(clip)}
  oncontextmenu={(e) => {
    e.preventDefault();
    oncontext?.(e, clip);
  }}
  title={clip.name}
>
  <div
    class="thumb"
    role="presentation"
    onpointerenter={enter}
    onpointermove={move}
    onpointerleave={leave}
  >
    {#if thumb}
      <img src={thumb} alt="" draggable="false" class:ready={thumbReady} onload={() => (thumbReady = true)} onerror={thumbError} />
    {:else}
      <div class="placeholder"><Film size={20} strokeWidth={1.5} /></div>
    {/if}
    {#if scrub && spriteReady && frame >= 0}
      <div
        class="sprite"
        style:background-image="url({sprite})"
        style:background-position-x="{(frame / (FRAMES - 1)) * 100}%"
      ></div>
      <div class="scrubbar"><span style:width="{progress * 100}%"></span></div>
    {/if}
    <span class="badge num">{duration(clip.duration)}</span>
    {#if clip.favorite}
      <span class="fav" title="Favourite"><Star size={12} fill="currentColor" /></span>
    {/if}
  </div>
  <div class="meta">
    <span class="name">{clip.name.replace(/\.mp4$/i, "")}</span>
    <span class="sub num">{when(clip.modified)} · {size(clip.size)}</span>
  </div>
</button>

<style>
  .clip {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    padding: 6px 6px 10px;
    border-radius: var(--radius);
    text-align: left;
    transition:
      background var(--t) var(--ease),
      box-shadow var(--t) var(--ease);
  }

  .clip:hover {
    background: var(--surface);
    box-shadow: inset 0 0 0 1px var(--border);
  }

  .clip:active .thumb {
    transform: scale(0.99);
  }

  .thumb {
    position: relative;
    aspect-ratio: 16 / 9;
    border-radius: var(--radius-sm);
    overflow: hidden;
    background: var(--thumb-bg);
    box-shadow:
      inset 0 0 0 1px var(--border),
      var(--shadow-sm);
    transition: transform var(--t) var(--ease);
  }

  .thumb img,
  .sprite {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  .thumb img {
    object-fit: cover;
    opacity: 0;
    transition:
      opacity var(--t-slow) var(--ease),
      transform var(--t-slow) var(--ease);
  }

  .thumb img.ready {
    opacity: 1;
  }

  .clip:hover .thumb img {
    transform: scale(1.025);
  }

  .sprite {
    background-size: 1200% 100%;
    background-repeat: no-repeat;
  }

  .scrubbar {
    position: absolute;
    left: 8px;
    right: 8px;
    bottom: 6px;
    height: 3px;
    border-radius: 3px;
    background: rgba(255, 255, 255, 0.25);
    overflow: hidden;
  }

  .scrubbar span {
    display: block;
    height: 100%;
    background: #fff;
  }

  .placeholder {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    color: var(--text-4);
  }

  .badge {
    position: absolute;
    right: 6px;
    bottom: 6px;
    padding: 1px 6px;
    border-radius: 5px;
    font-size: 11px;
    font-weight: 600;
    color: #fff;
    background: rgba(0, 0, 0, 0.62);
    backdrop-filter: blur(6px);
    transition: opacity var(--t-fast) var(--ease);
  }

  .fav {
    position: absolute;
    left: 6px;
    top: 6px;
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 5px;
    color: #ffd34d;
    background: rgba(0, 0, 0, 0.62);
  }

  .scrubbar ~ .badge {
    opacity: 0;
  }

  .meta {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    padding: 0 4px;
  }

  .name {
    font-weight: 550;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sub {
    font-size: 12px;
    color: var(--text-3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
