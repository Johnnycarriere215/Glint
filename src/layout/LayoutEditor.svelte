<script lang="ts">
  // Full-screen layout editor. This window covers the recorded display exactly
  // and is see-through, so the camera box is placed over the live screen at the
  // size it will be recorded. Positions are kept as shares of the screen, the
  // same numbers Settings stores.
  import { onMount } from "svelte";
  import { api, on, type Settings, type WebcamShape } from "../lib/api";
  import { applyAccent } from "../lib/theme";
  import { pollCamera } from "../lib/camfeed";
  import Segmented from "../components/ui/Segmented.svelte";
  import Toggle from "../components/ui/Toggle.svelte";
  import Camera from "@lucide/svelte/icons/camera";

  type Box = { x: number; y: number; w: number; aspect: number };
  const DEFAULT: Box = { x: 0.766, y: 0.755, w: 0.22, aspect: 16 / 9 };
  const MIN_W = 0.04;
  const SNAP = 8; // px

  let saved = $state<Settings | null>(null);
  let box = $state<Box>({ ...DEFAULT });
  let shape = $state<WebcamShape>("rounded");
  let mirror = $state(false);
  let W = $state(window.innerWidth);
  let H = $state(window.innerHeight);
  let guides = $state<{ v: number[]; h: number[] }>({ v: [], h: [] });
  let drag = $state<null | "move" | string>(null);
  let saving = $state(false);
  let error = $state<string | null>(null);

  let canvas = $state<HTMLCanvasElement>();
  let hasFrame = $state(false);
  let camLive = $state(false);

  // Box in CSS pixels.
  const px = $derived({
    l: box.x * W,
    t: box.y * H,
    w: box.w * W,
    h: (box.w * W) / box.aspect,
  });
  // The margin used by the corner presets: 2.5% of the screen height.
  const margin = $derived(H * 0.025);
  const dpr = window.devicePixelRatio || 1;
  const readout = $derived(
    `${Math.round(px.w * dpr)} × ${Math.round(px.h * dpr)} at ${Math.round(px.l * dpr)}, ${Math.round(px.t * dpr)}`,
  );
  // Keep the toolbar out of the way of the camera.
  const toolbarLow = $derived(px.t < 120 && px.l < W / 2 + 330 && px.l + px.w > W / 2 - 330);
  // The hint sits bottom-centre; if the camera is there, it moves next to the toolbar.
  const hintHigh = $derived(px.t + px.h > H - 70 && px.l < W / 2 + 420 && px.l + px.w > W / 2 - 420);

  const ASPECTS = [
    { value: 16 / 9, label: "16:9" },
    { value: 4 / 3, label: "4:3" },
    { value: 1, label: "1:1" },
  ];
  const aspectValue = $derived(ASPECTS.find((a) => Math.abs(a.value - box.aspect) < 0.01)?.value ?? null);
  const SHAPES: { value: WebcamShape; label: string }[] = [
    { value: "rounded", label: "Rounded" },
    { value: "square", label: "Square" },
    { value: "circle", label: "Circle" },
  ];

  onMount(() => {
    document.documentElement.dataset.theme = "dark";
    api.settings().then((s) => {
      saved = s;
      applyAccent(s.accent);
      box = { x: s.webcamX, y: s.webcamY, w: s.webcamW, aspect: s.webcamAspect };
      shape = s.webcamShape;
      mirror = s.webcamMirror;
    });
    api.status().then((st) => (camLive = !!st.camera?.live)).catch(() => {});
    const offStatus = on("status", (st) => (camLive = !!st.camera?.live));
    const resize = () => {
      W = window.innerWidth;
      H = window.innerHeight;
    };
    window.addEventListener("resize", resize);
    return () => {
      offStatus();
      window.removeEventListener("resize", resize);
    };
  });

  $effect(() => {
    if (!camLive || !canvas) {
      hasFrame = false;
      return;
    }
    return pollCamera(canvas, { full: true, interval: 66, onframe: (h) => (hasFrame = h) });
  });

  // ------------------------------------------------------------ geometry
  function clampBox(b: Box): Box {
    let w = Math.min(Math.max(b.w, MIN_W), 1);
    if ((w * W) / b.aspect > H) w = (H * b.aspect) / W;
    const h = (w * W) / b.aspect / H;
    return { x: Math.min(Math.max(b.x, 0), 1 - w), y: Math.min(Math.max(b.y, 0), 1 - h), w, aspect: b.aspect };
  }

  /** Snaps a value (px) to the nearest target within SNAP; returns [value, target|null]. */
  function snap(v: number, targets: number[]): [number, number | null] {
    let best: number | null = null;
    for (const t of targets) if (Math.abs(v - t) <= SNAP && (best === null || Math.abs(v - t) < Math.abs(v - best))) best = t;
    return best === null ? [v, null] : [best, best];
  }

  const xTargets = () => [0, margin, W / 2, W - margin, W];
  const yTargets = () => [0, margin, H / 2, H - margin, H];

  function startDrag(e: PointerEvent, kind: string) {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    drag = kind;
    const start = { ...px };
    const sx = e.clientX;
    const sy = e.clientY;

    const move = (ev: PointerEvent) => {
      const dx = ev.clientX - sx;
      const dy = ev.clientY - sy;
      const free = ev.shiftKey;
      const v: number[] = [];
      const h: number[] = [];
      let { l, t, w, h: bh } = start;

      if (kind === "move") {
        l += dx;
        t += dy;
        if (!free) {
          // Try each edge and the centre; keep whichever snaps.
          for (const [off, list] of [[0, v], [w / 2, v], [w, v]] as const) {
            const [s, hit] = snap(l + off, xTargets());
            if (hit !== null) {
              l = s - off;
              list.push(hit);
              break;
            }
          }
          for (const [off, list] of [[0, h], [bh / 2, h], [bh, h]] as const) {
            const [s, hit] = snap(t + off, yTargets());
            if (hit !== null) {
              t = s - off;
              list.push(hit);
              break;
            }
          }
        }
        box = clampBox({ x: l / W, y: t / H, w: box.w, aspect: box.aspect });
      } else {
        // Resize: kind is the handle, e.g. "nw", "e", "s".
        const west = kind.includes("w");
        const east = kind.includes("e");
        const north = kind.includes("n");
        const south = kind.includes("s");
        const horiz = west || east;
        const vert = north || south;
        // Corners (and circles) keep the shape; edges change it.
        const keep = (horiz && vert) || shape === "circle";
        const r0 = start.l + start.w;
        const b0 = start.t + start.h;
        const snapX = (x: number) => {
          if (free) return x;
          const [s, hit] = snap(x, xTargets());
          if (hit !== null) v.push(hit);
          return s;
        };
        const snapY = (y: number) => {
          if (free) return y;
          const [s, hit] = snap(y, yTargets());
          if (hit !== null) h.push(hit);
          return s;
        };
        let L = west ? snapX(start.l + dx) : start.l;
        let R = east ? snapX(r0 + dx) : r0;
        let T = north && !(keep && horiz) ? snapY(start.t + dy) : start.t;
        let B = south && !(keep && horiz) ? snapY(b0 + dy) : b0;
        let aspect = box.aspect;
        if (keep) {
          if (horiz) {
            w = Math.max(R - L, MIN_W * W);
            bh = w / aspect;
          } else {
            bh = Math.max(B - T, 24);
            w = Math.max(bh * aspect, MIN_W * W);
            bh = w / aspect;
          }
          if (west) L = R - w;
          else if (horiz) R = L + w;
          else L = start.l + start.w / 2 - w / 2;
          if (north) T = B - bh;
          else if (vert) B = T + bh;
          else T = start.t + start.h / 2 - bh / 2;
        } else {
          w = Math.max(R - L, MIN_W * W);
          bh = Math.max(B - T, 24);
          if (west) L = R - w;
          if (north) T = B - bh;
          aspect = Math.min(Math.max(w / bh, 0.25), 4);
        }
        box = clampBox({ x: L / W, y: T / H, w: w / W, aspect });
      }
      guides = { v, h };
    };
    const up = () => {
      drag = null;
      guides = { v: [], h: [] };
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", up);
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
  }

  // ------------------------------------------------------------ actions
  function setAspect(a: number) {
    // Keep the centre where it is.
    const cx = px.l + px.w / 2;
    const cy = px.t + px.h / 2;
    const h = px.w / a;
    box = clampBox({ x: (cx - px.w / 2) / W, y: (cy - h / 2) / H, w: box.w, aspect: a });
  }

  function setShape(s: WebcamShape) {
    shape = s;
    if (s === "circle" && Math.abs(box.aspect - 1) > 0.01) setAspect(1);
  }

  function corner(where: "tl" | "tr" | "bl" | "br") {
    const l = where.endsWith("l") ? margin : W - margin - px.w;
    const t = where.startsWith("t") ? margin : H - margin - px.h;
    box = clampBox({ ...box, x: l / W, y: t / H });
  }

  function reset() {
    box = { ...DEFAULT };
    shape = "rounded";
  }

  async function save() {
    if (saving) return;
    saving = true;
    try {
      await api.updateSettings({
        webcamX: box.x,
        webcamY: box.y,
        webcamW: box.w,
        webcamAspect: box.aspect,
        webcamShape: shape,
        webcamMirror: mirror,
      });
      await api.closeLayoutEditor();
    } catch (e) {
      error = String(e);
      saving = false;
    }
  }

  const cancel = () => api.closeLayoutEditor();

  function keydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      cancel();
    } else if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      save();
    } else if (e.key.startsWith("Arrow")) {
      e.preventDefault();
      const step = e.shiftKey ? 10 : 1;
      const dx = e.key === "ArrowLeft" ? -step : e.key === "ArrowRight" ? step : 0;
      const dy = e.key === "ArrowUp" ? -step : e.key === "ArrowDown" ? step : 0;
      box = clampBox({ ...box, x: (px.l + dx) / W, y: (px.t + dy) / H });
    }
  }

  const HANDLES = ["nw", "n", "ne", "e", "se", "s", "sw", "w"];
</script>

<svelte:window onkeydown={keydown} />

<div class="stage" class:dragging={drag !== null}>
  {#each guides.v as g (g)}
    <div class="guide v" style:left="{g}px"></div>
  {/each}
  {#each guides.h as g (g)}
    <div class="guide h" style:top="{g}px"></div>
  {/each}

  {#if saved}
    <div
      class="cam {shape}"
      class:active={drag !== null}
      style:left="{px.l}px"
      style:top="{px.t}px"
      style:width="{px.w}px"
      style:height="{px.h}px"
      style:--r="{px.h / 18}px"
      role="application"
      aria-label="Camera box: drag to move"
      onpointerdown={(e) => startDrag(e, "move")}
    >
      <div class="clip">
        <canvas bind:this={canvas} class:on={hasFrame} class:flip={mirror !== saved.webcamMirror}></canvas>
        {#if !hasFrame}
          <div class="empty">
            <Camera size={22} strokeWidth={1.6} />
            <span>{camLive ? "Waiting for the camera" : "The camera shows here while Glint records"}</span>
          </div>
        {/if}
      </div>
      <div class="frame"></div>
      {#each HANDLES as h (h)}
        <span class="handle {h}" role="presentation" onpointerdown={(e) => startDrag(e, h)}></span>
      {/each}
      <span class="size">{readout}</span>
    </div>
  {/if}

  <div class="bar" class:low={toolbarLow}>
    <div class="group">
      <span class="label">Shape</span>
      <Segmented label="Shape" options={SHAPES} value={shape} onchange={setShape} />
    </div>
    <div class="group">
      <span class="label">Aspect</span>
      <Segmented label="Aspect" options={ASPECTS} value={aspectValue} onchange={setAspect} />
    </div>
    <div class="group">
      <span class="label">Corner</span>
      <div class="corners">
        {#each [["tl", "Top left"], ["tr", "Top right"], ["bl", "Bottom left"], ["br", "Bottom right"]] as const as [id, label] (id)}
          <button class="corner {id}" title={label} aria-label={label} onclick={() => corner(id)}><i></i></button>
        {/each}
      </div>
    </div>
    <label class="group mirror">
      <Toggle label="Mirror camera" checked={mirror} onchange={(v) => (mirror = v)} />
      <span class="label">Mirror</span>
    </label>
    <span class="sep"></span>
    <button class="btn ghost" onclick={reset}>Reset</button>
    <button class="btn ghost" onclick={cancel}>Cancel</button>
    <button class="btn primary" onclick={save} disabled={saving}>Save</button>
  </div>

  <p class="hint" class:high={hintHigh && !toolbarLow} class:hidden={drag !== null || (hintHigh && toolbarLow)}>
    {#if error}
      {error}
    {:else}
      Drag to move. Pull a corner to resize, an edge to change the shape. Hold Shift to skip snapping. Arrow keys nudge.
      Esc cancels, Enter saves.
    {/if}
  </p>
</div>

<style>
  :global(body.layout-body) {
    margin: 0;
    background: transparent;
    overflow: hidden;
    user-select: none;
    font-family: var(--font);
    color: var(--text);
  }

  /* A light dim over the screen and a hairline around the recorded area. */
  .stage {
    position: fixed;
    inset: 0;
    background: rgba(8, 8, 10, 0.32);
    box-shadow: inset 0 0 0 2px var(--accent);
    cursor: default;
  }

  .stage.dragging {
    cursor: grabbing;
  }

  .guide {
    position: absolute;
    background: var(--accent);
    pointer-events: none;
  }

  .guide.v {
    top: 0;
    bottom: 0;
    width: 1px;
  }

  .guide.h {
    left: 0;
    right: 0;
    height: 1px;
  }

  .cam {
    position: absolute;
    cursor: grab;
    touch-action: none;
  }

  .cam.active {
    cursor: grabbing;
  }

  .clip {
    position: absolute;
    inset: 0;
    overflow: hidden;
    background: #222228;
  }

  /* Same radius as the recording: an 18th of the height. */
  .cam.rounded .clip,
  .cam.rounded .frame {
    border-radius: var(--r);
  }

  .cam.circle .clip,
  .cam.circle .frame {
    border-radius: 50%;
  }

  .frame {
    position: absolute;
    inset: -1px;
    border: 1px solid var(--accent);
    pointer-events: none;
  }

  canvas {
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
    display: block;
  }

  canvas.on {
    opacity: 1;
  }

  canvas.flip {
    transform: scaleX(-1);
  }

  .empty {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 12px;
    text-align: center;
    color: rgba(255, 255, 255, 0.6);
    font-size: 12px;
    line-height: 1.35;
  }

  .handle {
    position: absolute;
    width: 10px;
    height: 10px;
    margin: -5px 0 0 -5px;
    background: #fff;
    border: 1px solid var(--accent);
    border-radius: 2px;
    touch-action: none;
  }

  .handle.nw { left: 0; top: 0; cursor: nwse-resize; }
  .handle.n { left: 50%; top: 0; cursor: ns-resize; }
  .handle.ne { left: 100%; top: 0; cursor: nesw-resize; }
  .handle.e { left: 100%; top: 50%; cursor: ew-resize; }
  .handle.se { left: 100%; top: 100%; cursor: nwse-resize; }
  .handle.s { left: 50%; top: 100%; cursor: ns-resize; }
  .handle.sw { left: 0; top: 100%; cursor: nesw-resize; }
  .handle.w { left: 0; top: 50%; cursor: ew-resize; }

  .size {
    position: absolute;
    left: 0;
    top: calc(100% + 10px);
    padding: 3px 7px;
    border-radius: 4px;
    background: rgba(16, 16, 19, 0.9);
    color: rgba(255, 255, 255, 0.8);
    font: 11px/1.3 var(--mono);
    white-space: nowrap;
    pointer-events: none;
  }

  /* Toolbar: a plain solid panel. */
  .bar {
    position: absolute;
    left: 50%;
    top: 24px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 18px;
    padding: 10px 12px 10px 16px;
    border-radius: 10px;
    background: #18181c;
    border: 1px solid rgba(255, 255, 255, 0.1);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.35);
    white-space: nowrap;
  }

  .bar.low {
    top: auto;
    bottom: 56px;
  }

  .group {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .label {
    font-size: 12px;
    color: rgba(255, 255, 255, 0.55);
  }

  .sep {
    width: 1px;
    align-self: stretch;
    background: rgba(255, 255, 255, 0.1);
  }

  .corners {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 2px;
  }

  .corner {
    width: 22px;
    height: 14px;
    padding: 2px;
    display: grid;
    border-radius: 3px;
    background: rgba(255, 255, 255, 0.06);
  }

  .corner:hover {
    background: rgba(255, 255, 255, 0.12);
  }

  .corner i {
    width: 7px;
    height: 4px;
    border-radius: 1px;
    background: rgba(255, 255, 255, 0.7);
  }

  .corner.tr i,
  .corner.br i {
    justify-self: end;
  }

  .corner.bl i,
  .corner.br i {
    align-self: end;
  }

  .btn {
    height: 30px;
    padding: 0 14px;
    border-radius: 7px;
    font-size: 13px;
    font-weight: 500;
  }

  .btn.ghost {
    color: rgba(255, 255, 255, 0.85);
    background: rgba(255, 255, 255, 0.06);
  }

  .btn.ghost:hover {
    background: rgba(255, 255, 255, 0.11);
  }

  .btn.primary {
    color: var(--on-accent);
    background: var(--accent);
  }

  .btn.primary:hover {
    background: var(--accent-hover);
  }

  .hint {
    position: absolute;
    left: 50%;
    bottom: 20px;
    transform: translateX(-50%);
    margin: 0;
    padding: 5px 10px;
    border-radius: 6px;
    background: rgba(16, 16, 19, 0.85);
    font-size: 12px;
    color: rgba(255, 255, 255, 0.7);
    white-space: nowrap;
  }

  .hint.high {
    bottom: auto;
    top: 88px;
  }

  .hint.hidden {
    opacity: 0;
  }
</style>
