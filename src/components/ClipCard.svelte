<script lang="ts">
  import { onMount } from "svelte";
  import { api, dragClips, fileUrl, type ClipInfo } from "../lib/api";
  import { duration, size, when, clock } from "../lib/format";
  import Film from "@lucide/svelte/icons/film";
  import Star from "@lucide/svelte/icons/star";
  import Check from "@lucide/svelte/icons/check";

  let {
    clip,
    scrub = false,
    selected = false,
    selecting = false,
    timeOnly = false,
    onopen,
    oncontext,
    onselect,
    dragPaths,
  }: {
    clip: ClipInfo;
    scrub?: boolean;
    /** Ticked in a multi-selection. */
    selected?: boolean;
    /** A selection is in progress: a click ticks instead of opening. */
    selecting?: boolean;
    /** Under a day heading the date is already shown: just the time. */
    timeOnly?: boolean;
    onopen?: (clip: ClipInfo) => void;
    oncontext?: (e: MouseEvent, clip: ClipInfo) => void;
    /** Ctrl/Shift-click, the tick box, or any click while selecting. */
    onselect?: (clip: ClipInfo, e: MouseEvent) => void;
    /** The files a drag out of this card carries (drop into any app). */
    dragPaths?: () => string[];
  } = $props();

  function click(e: MouseEvent) {
    if (onselect && (selecting || e.ctrlKey || e.shiftKey)) onselect(clip, e);
    else onopen?.(clip);
  }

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

  // A thumbnail can fail to load: another program (an antivirus scan, say)
  // has it open, the cached file was cleaned up, or the app was still starting.
  // Ask for it again (that recreates a missing one), then retry with a fresh
  // URL a few times. The asset protocol ignores the query string.
  let retries = 0;
  function thumbError() {
    if (!thumb || retries >= 6) return;
    retries += 1;
    const n = retries;
    setTimeout(() => {
      api
        .thumb(clip.path)
        .then((p) => (thumb = `${fileUrl(p)}?retry=${n}`))
        .catch(() => (thumb = `${thumb!.split("?")[0]}?retry=${n}`));
    }, 400 * n);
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
  class:selected
  class:selecting
  aria-pressed={onselect ? selected : undefined}
  onclick={click}
  oncontextmenu={(e) => {
    e.preventDefault();
    oncontext?.(e, clip);
  }}
  draggable={dragPaths ? "true" : undefined}
  ondragstart={(e) => {
    frame = -1;
    dragClips(e, dragPaths?.() ?? [clip.path], el.querySelector(".thumb img"));
  }}
  title="{clip.name}{dragPaths ? ' · drag it into any app' : ''}"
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
    <span class="badge num">
      {#if clip.markers}<span class="marks" title="{clip.markers} marked moment{clip.markers === 1 ? '' : 's'}"><i></i>{clip.markers}</span>{/if}
      {duration(clip.duration)}
    </span>
    {#if clip.favorite}
      <span class="fav" title="Favourite"><Star size={12} fill="currentColor" /></span>
    {/if}
    {#if onselect}
      <span
        class="tick"
        role="checkbox"
        tabindex="-1"
        aria-checked={selected}
        aria-label="Select"
        title={selected ? "Unselect" : "Select"}
        onclick={(e) => {
          e.stopPropagation();
          onselect(clip, e);
        }}
        onkeydown={() => {}}
      >
        {#if selected}<Check size={13} strokeWidth={3} />{/if}
      </span>
    {/if}
  </div>
  <div class="meta">
    <span class="name">{clip.name.replace(/\.mp4$/i, "")}</span>
    <span class="sub num">{timeOnly ? clock(clip.modified) : when(clip.modified)} · {size(clip.size)}</span>
  </div>
</button>

<style>
  .clip {
    display: flex;
    flex-direction: column;
    gap: 10px;
    /* A button sizes to its text otherwise: long names made wider cards. */
    width: 100%;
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

  .tick {
    position: absolute;
    left: 7px;
    top: 7px;
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    color: #fff;
    background: rgba(0, 0, 0, 0.45);
    box-shadow: inset 0 0 0 1.5px rgba(255, 255, 255, 0.85);
    opacity: 0;
    transition: opacity var(--t) var(--ease);
  }

  .clip:hover .tick,
  .clip.selecting .tick,
  .clip.selected .tick {
    opacity: 1;
  }

  .clip.selected .tick {
    background: var(--accent);
    box-shadow: none;
  }

  .clip.selected .thumb {
    box-shadow:
      0 0 0 2px var(--accent),
      var(--shadow-sm);
  }

  .marks {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-right: 6px;
    color: #ffc53d;
  }

  .marks i {
    width: 6px;
    height: 6px;
    background: currentColor;
    transform: rotate(45deg);
  }

  .fav {
    position: absolute;
    right: 6px;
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
