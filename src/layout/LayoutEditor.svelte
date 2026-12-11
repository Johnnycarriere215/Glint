<script lang="ts">
  // The layout editor, laid out like OBS Studio: a live preview of what gets
  // recorded on top, Sources and camera Transform docks below. The preview is
  // the real screen (a small capture that runs only while this is open) with
  // the real camera drawn where it will be recorded. Box positions are stored
  // as shares of the screen, the same numbers Settings keeps.
  import { onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { api, on, type LayoutInfo, type Settings, type WebcamShape } from "../lib/api";
  import { applyAccent } from "../lib/theme";
  import { pollCamera } from "../lib/camfeed";
  import Segmented from "../components/ui/Segmented.svelte";
  import Toggle from "../components/ui/Toggle.svelte";
  import Select from "../components/ui/Select.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import logo from "../assets/logo.svg";
  import Camera from "@lucide/svelte/icons/camera";
  import Monitor from "@lucide/svelte/icons/monitor";
  import Eye from "@lucide/svelte/icons/eye";
  import EyeOff from "@lucide/svelte/icons/eye-off";
  import Lock from "@lucide/svelte/icons/lock";
  import Maximize from "@lucide/svelte/icons/maximize";
  import Minimize from "@lucide/svelte/icons/minimize";
  import X from "@lucide/svelte/icons/x";

  type Box = { x: number; y: number; w: number; aspect: number };
  type Source = "webcam" | "display";
  const DEFAULT: Box = { x: 0.766, y: 0.755, w: 0.22, aspect: 16 / 9 };
  const MIN_W = 0.04;
  const SNAP = 8; // px in the preview

  const win = getCurrentWindow();
  /** On Linux gpu-screen-recorder draws the camera: always a rectangle, in the camera's own shape. */
  const linux = navigator.userAgent.includes("Linux");

  let saved = $state<Settings | null>(null);
  let info = $state<LayoutInfo | null>(null);
  let box = $state<Box>({ ...DEFAULT });
  let shape = $state<WebcamShape>("rounded");
  let mirror = $state(false);
  let camOn = $state(true);
  // Linux: pick the camera right here; the preview follows the choice.
  let device = $state("default");
  let cameras = $state<{ value: string; label: string; detail?: string }[]>([]);
  function pickCamera(v: string) {
    device = v;
    hasFrame = false;
    invoke("layout_camera", { device: v }).catch(() => {});
  }
  let selected = $state<Source | null>("webcam");
  let fullscreen = $state(false);
  let saving = $state(false);
  let error = $state<string | null>(null);

  // Screen size (physical px) and the preview rectangle inside the stage (CSS px).
  const SW = $derived(info?.width ?? 1920);
  const SH = $derived(info?.height ?? 1080);
  let stageW = $state(0);
  let stageH = $state(0);
  const view = $derived.by(() => {
    const pad = fullscreen ? 0 : 16;
    const aw = Math.max(0, stageW - pad * 2);
    const ah = Math.max(0, stageH - pad * 2);
    const k = Math.min(aw / SW, ah / SH) || 0;
    const w = SW * k;
    const h = SH * k;
    return { l: (stageW - w) / 2, t: (stageH - h) / 2, w, h };
  });
  const W = $derived(view.w);
  const H = $derived(view.h);

  let guides = $state<{ v: number[]; h: number[] }>({ v: [], h: [] });
  let drag = $state<null | string>(null);

  let screen = $state<HTMLCanvasElement>();
  let hasScreen = $state(false);
  let camCanvas = $state<HTMLCanvasElement>();
  let hasFrame = $state(false);
  let camLive = $state(false);

  // Box in preview pixels.
  const px = $derived({ l: box.x * W, t: box.y * H, w: box.w * W, h: (box.w * W) / box.aspect });
  const margin = $derived(H * 0.025);
  // Box in screen pixels, for the Transform dock.
  const real = $derived({
    x: Math.round(box.x * SW),
    y: Math.round(box.y * SH),
    w: Math.round(box.w * SW),
    h: Math.round((box.w * SW) / box.aspect),
  });

  const ASPECTS = [
    { value: 16 / 9, label: "16:9" },
    { value: 4 / 3, label: "4:3" },
    ...(linux ? [] : [{ value: 1, label: "1:1" }]),
  ];
  const SIZES = [
    { value: 0.15, label: "Small" },
    { value: 0.22, label: "Medium" },
    { value: 0.3, label: "Large" },
  ];
  const sizeValue = $derived(SIZES.find((z) => Math.abs(z.value - box.w) < 0.004)?.value ?? null);
  const drawnShape = $derived<WebcamShape>(linux ? "square" : shape);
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
      camOn = s.webcam;
      device = s.webcamDevice;
    });
    if (linux)
      api
        .devices()
        .then((d) => {
          cameras = [
            { value: "default", label: "First camera", detail: d.cameras[0]?.name },
            ...d.cameras.map((c) => ({ value: c.id, label: c.name })),
          ];
        })
        .catch(() => {});
    const loadInfo = () =>
      api.layoutInfo().then((i) => {
        if (i) info = i;
        else setTimeout(loadInfo, 100);
      });
    loadInfo();
    api.status().then((st) => (camLive = !!st.camera?.live)).catch(() => {});
    const offStatus = on("status", (st) => (camLive = !!st.camera?.live));
    let offResize: (() => void) | undefined;
    win.onResized(async () => (fullscreen = await win.isFullscreen())).then((u) => (offResize = u));
    return () => {
      offStatus();
      offResize?.();
    };
  });

  // Screen preview: poll the latest JPEG and draw it.
  $effect(() => {
    if (!screen) return;
    const cv = screen;
    const ctx = cv.getContext("2d");
    let stop = false;
    let timer = 0;
    const tick = async () => {
      try {
        const buf = await api.screenPreview();
        if (stop) return;
        if (buf.byteLength > 0 && ctx) {
          const bmp = await createImageBitmap(new Blob([buf], { type: "image/jpeg" }));
          if (cv.width !== bmp.width || cv.height !== bmp.height) {
            cv.width = bmp.width;
            cv.height = bmp.height;
          }
          ctx.drawImage(bmp, 0, 0);
          bmp.close();
          hasScreen = true;
        }
      } catch {
        // No frame this time.
      }
      if (!stop) timer = window.setTimeout(tick, 40);
    };
    tick();
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  });

  $effect(() => {
    if (!camLive || !camCanvas) {
      hasFrame = false;
      return;
    }
    return pollCamera(camCanvas, { full: true, interval: 50, onframe: (h) => (hasFrame = h) });
  });

  // ------------------------------------------------------------ geometry
  function clampBox(b: Box): Box {
    let w = Math.min(Math.max(b.w, MIN_W), 1);
    // Linux records the camera width in whole percent of the screen: show exactly that.
    if (linux) w = Math.min(Math.max(Math.round(w * 100) / 100, MIN_W), 1);
    if ((w * SW) / b.aspect > SH) w = (SH * b.aspect) / SW;
    const h = (w * SW) / b.aspect / SH;
    return { x: Math.min(Math.max(b.x, 0), 1 - w), y: Math.min(Math.max(b.y, 0), 1 - h), w, aspect: b.aspect };
  }

  function snap(v: number, targets: number[]): [number, number | null] {
    let best: number | null = null;
    for (const t of targets) if (Math.abs(v - t) <= SNAP && (best === null || Math.abs(v - t) < Math.abs(v - best))) best = t;
    return best === null ? [v, null] : [best, best];
  }

  const xTargets = () => [0, margin, W / 2, W - margin, W];
  const yTargets = () => [0, margin, H / 2, H - margin, H];

  function startDrag(e: PointerEvent, kind: string) {
    if (e.button !== 0 || !camOn) return;
    e.preventDefault();
    e.stopPropagation();
    selected = "webcam";
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    drag = kind;
    const start = { ...px };
    const startAspect = box.aspect;
    const sx = e.clientX;
    const sy = e.clientY;

    const move = (ev: PointerEvent) => {
      const dx = ev.clientX - sx;
      const dy = ev.clientY - sy;
      const free = ev.shiftKey;
      const v: number[] = [];
      const h: number[] = [];

      if (kind === "move") {
        let l = start.l + dx;
        let t = start.t + dy;
        if (!free) {
          for (const off of [0, start.w / 2, start.w]) {
            const [s, hit] = snap(l + off, xTargets());
            if (hit !== null) {
              l = s - off;
              v.push(hit);
              break;
            }
          }
          for (const off of [0, start.h / 2, start.h]) {
            const [s, hit] = snap(t + off, yTargets());
            if (hit !== null) {
              t = s - off;
              h.push(hit);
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
        // Corners (and circles) keep the shape; edges change it (not on Linux,
        // where the camera always keeps its own shape).
        const keep = (horiz && vert) || shape === "circle" || linux;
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
        let aspect = startAspect;
        let w: number;
        let bh: number;
        if (keep) {
          if (horiz) {
            w = Math.max(R - L, MIN_W * W);
            bh = w / aspect;
          } else {
            bh = Math.max(B - T, 12);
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
          bh = Math.max(B - T, 12);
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
    const cx = box.x + box.w / 2;
    const cy = box.y + (box.w * SW) / box.aspect / SH / 2;
    const hFrac = (box.w * SW) / a / SH;
    box = clampBox({ x: cx - box.w / 2, y: cy - hFrac / 2, w: box.w, aspect: a });
  }

  function setShape(s: WebcamShape) {
    shape = s;
    if (s === "circle" && Math.abs(box.aspect - 1) > 0.01) setAspect(1);
  }

  /** A preset size, keeping the corner the camera is nearest to where it is. */
  function setSize(w: number) {
    const hFrac = (b: Box) => (b.w * SW) / b.aspect / SH;
    const right = box.x + box.w / 2 > 0.5;
    const bottom = box.y + hFrac(box) / 2 > 0.5;
    const next = { ...box, w };
    const x = right ? box.x + box.w - w : box.x;
    const y = bottom ? box.y + hFrac(box) - hFrac(next) : box.y;
    box = clampBox({ ...next, x, y });
  }

  function corner(where: "tl" | "tr" | "bl" | "br") {
    const m = SH * 0.025;
    const l = where.endsWith("l") ? m : SW - m - real.w;
    const t = where.startsWith("t") ? m : SH - m - real.h;
    box = clampBox({ ...box, x: l / SW, y: t / SH });
  }

  /** Transform dock: edits in screen pixels. Width keeps the aspect; height changes it. */
  function setReal(key: "x" | "y" | "w" | "h", value: number) {
    if (!Number.isFinite(value)) return;
    if (key === "x") box = clampBox({ ...box, x: value / SW });
    else if (key === "y") box = clampBox({ ...box, y: value / SH });
    else if (key === "w") box = clampBox({ ...box, w: value / SW });
    else if (shape === "circle") box = clampBox({ ...box, w: value / SW, aspect: 1 });
    else if (linux) box = clampBox({ ...box, w: (value * box.aspect) / SW });
    else box = clampBox({ ...box, aspect: Math.min(Math.max(real.w / Math.max(value, 1), 0.25), 4) });
  }

  function reset() {
    box = { ...DEFAULT };
    shape = "rounded";
  }

  async function toggleFullscreen() {
    const next = !(await win.isFullscreen());
    await win.setFullscreen(next);
    fullscreen = next;
  }

  async function save() {
    if (saving) return;
    saving = true;
    try {
      await api.updateSettings({
        webcam: camOn,
        webcamX: box.x,
        webcamY: box.y,
        webcamW: box.w,
        webcamAspect: box.aspect,
        webcamShape: shape,
        webcamMirror: mirror,
        ...(linux ? { webcamDevice: device } : {}),
      });
      await api.closeLayoutEditor();
    } catch (e) {
      error = String(e);
      saving = false;
    }
  }

  const cancel = () => api.closeLayoutEditor();

  function keydown(e: KeyboardEvent) {
    const typing = e.target instanceof HTMLInputElement;
    if (e.key === "F11") {
      e.preventDefault();
      toggleFullscreen();
    } else if (e.key === "Escape") {
      e.preventDefault();
      if (fullscreen) toggleFullscreen();
      else cancel();
    } else if (e.key === "Enter" && !typing && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      save();
    } else if (e.key.startsWith("Arrow") && !typing && selected === "webcam" && camOn) {
      e.preventDefault();
      const step = e.shiftKey ? 10 : 1; // screen pixels
      const dx = e.key === "ArrowLeft" ? -step : e.key === "ArrowRight" ? step : 0;
      const dy = e.key === "ArrowUp" ? -step : e.key === "ArrowDown" ? step : 0;
      box = clampBox({ ...box, x: (real.x + dx) / SW, y: (real.y + dy) / SH });
    }
  }

  const HANDLES = ["nw", "n", "ne", "e", "se", "s", "sw", "w"];
  const CORNERS = [
    ["tl", "Top left"],
    ["tr", "Top right"],
    ["bl", "Bottom left"],
    ["br", "Bottom right"],
  ] as const;
</script>

<svelte:window onkeydown={keydown} />

<div class="editor" class:fs={fullscreen}>
  {#if !fullscreen}
    <header class="titlebar" data-tauri-drag-region>
      <img src={logo} alt="" width="16" height="16" draggable="false" data-tauri-drag-region />
      <span class="wtitle" data-tauri-drag-region>Arrange recording</span>
      {#if info}<span class="sub" data-tauri-drag-region>{info.name} · {info.width}×{info.height}</span>{/if}
      <div class="grow" data-tauri-drag-region></div>
      <button class="wc" title="Fullscreen preview (F11)" aria-label="Fullscreen preview" onclick={toggleFullscreen}>
        <Maximize size={15} strokeWidth={1.6} />
      </button>
      <button class="wc close" title="Cancel" aria-label="Cancel" onclick={cancel}>
        <X size={16} strokeWidth={1.5} />
      </button>
    </header>
  {/if}

  <div class="stage" role="presentation" bind:clientWidth={stageW} bind:clientHeight={stageH} onpointerdown={() => (selected = null)}>
    <div
      class="view"
      class:sel-display={selected === "display"}
      style:left="{view.l}px"
      style:top="{view.t}px"
      style:width="{view.w}px"
      style:height="{view.h}px"
    >
      <canvas bind:this={screen} class="screen" class:on={hasScreen}></canvas>
      {#if !hasScreen}<div class="wait">Starting the preview…</div>{/if}

      {#each guides.v as g (g)}
        <div class="guide v" style:left="{g}px"></div>
      {/each}
      {#each guides.h as g (g)}
        <div class="guide h" style:top="{g}px"></div>
      {/each}

      {#if saved && camOn}
        <div
          class="cam {drawnShape}"
          class:selected={selected === "webcam"}
          style:left="{px.l}px"
          style:top="{px.t}px"
          style:width="{px.w}px"
          style:height="{px.h}px"
          style:--r="{px.h / 18}px"
          role="application"
          aria-label="Webcam: drag to move"
          onpointerdown={(e) => startDrag(e, "move")}
        >
          <div class="clip">
            <canvas bind:this={camCanvas} class:on={hasFrame} class:flip={linux ? mirror : mirror !== saved.webcamMirror}></canvas>
            {#if !hasFrame}
              <div class="empty"><Camera size={Math.max(14, Math.min(28, px.h / 5))} strokeWidth={1.6} /></div>
            {/if}
          </div>
          {#if selected === "webcam"}
            {#each HANDLES as h (h)}
              <span class="handle {h}" role="presentation" onpointerdown={(e) => startDrag(e, h)}></span>
            {/each}
          {/if}
        </div>
      {/if}
    </div>

    {#if fullscreen}
      <button class="exit-fs" onclick={toggleFullscreen}><Minimize size={14} />Exit fullscreen (Esc)</button>
    {/if}
  </div>

  {#if !fullscreen}
    <div class="docks">
      <section class="dock sources">
        <h3>Sources</h3>
        <ul>
          <li class:sel={selected === "webcam"}>
            <button class="src" onclick={() => (selected = "webcam")}>
              <Camera size={14} strokeWidth={1.7} /><span>Webcam</span>
            </button>
            <button
              class="icon"
              title={camOn ? "Hide the webcam" : "Show the webcam"}
              aria-label={camOn ? "Hide the webcam" : "Show the webcam"}
              aria-pressed={camOn}
              onclick={() => (camOn = !camOn)}
            >
              {#if camOn}<Eye size={14} />{:else}<EyeOff size={14} />{/if}
            </button>
          </li>
          <li class:sel={selected === "display"}>
            <button class="src" onclick={() => (selected = "display")}>
              <Monitor size={14} strokeWidth={1.7} /><span>Display</span>
            </button>
            <span class="icon static" title="The display is always recorded, full size"><Lock size={13} /></span>
          </li>
        </ul>
        {#if linux && cameras.length > 1}
          <div class="cam-pick">
            <Select label="Camera" options={cameras} value={device} onchange={pickCamera} width={196} />
          </div>
        {/if}
      </section>

      <section class="dock transform">
        <h3>{selected === "display" ? "Display" : "Webcam"}</h3>
        {#if selected === "display"}
          <p class="note">
            The whole display is always recorded at {SW}×{SH}. Pick a different display in Settings → Sources.
          </p>
        {:else if !camOn}
          <p class="note">The webcam is hidden. Click the eye in Sources to add it back.</p>
        {:else}
          <div class="grid">
            <label>
              <span>X</span>
              <input type="number" value={real.x} onchange={(e) => setReal("x", +e.currentTarget.value)} />
            </label>
            <label>
              <span>Y</span>
              <input type="number" value={real.y} onchange={(e) => setReal("y", +e.currentTarget.value)} />
            </label>
            <label>
              <span>Width</span>
              <input type="number" value={real.w} onchange={(e) => setReal("w", +e.currentTarget.value)} />
            </label>
            <label>
              <span>Height</span>
              <input type="number" value={real.h} onchange={(e) => setReal("h", +e.currentTarget.value)} />
            </label>
          </div>
          <div class="row">
            <span class="label">Size</span>
            <Segmented label="Size" options={SIZES} value={sizeValue} onchange={setSize} />
            {#if !linux}
              <span class="label gap">Shape</span>
              <Segmented label="Shape" options={SHAPES} value={shape} onchange={setShape} />
            {/if}
          </div>
          <div class="row">
            <span class="label">Aspect</span>
            <Segmented label="Aspect" options={ASPECTS} value={aspectValue} onchange={setAspect} />
            <span class="label gap">Corner</span>
            <div class="corners">
              {#each CORNERS as [id, label] (id)}
                <button class="corner {id}" title={label} aria-label={label} onclick={() => corner(id)}><i></i></button>
              {/each}
            </div>
            <label class="mirror">
              <Toggle label="Mirror camera" checked={mirror} onchange={(v) => (mirror = v)} />
              <span class="label">Mirror</span>
            </label>
          </div>
        {/if}
      </section>

      <section class="dock controls">
        <h3>Controls</h3>
        <button class="btn primary" onclick={save} disabled={saving}>Save</button>
        <button class="btn" onclick={cancel}>Cancel</button>
        <button class="btn" onclick={reset} disabled={!camOn}>Reset camera</button>
        <p class="hint">
          {#if error}{error}{:else if linux}Drag to move, handles to resize. Shift skips snapping; arrows nudge. The screen
            is a snapshot.{:else}Drag to move, corners to resize, edges to reshape. Shift skips snapping. F11
            fullscreen.{/if}
        </p>
      </section>
    </div>
  {/if}
</div>

<style>
  :global(body.layout-body) {
    margin: 0;
    overflow: hidden;
    user-select: none;
    font-family: var(--font);
    color: var(--text);
    background: transparent;
  }

  .editor {
    position: fixed;
    inset: 0;
    display: flex;
    flex-direction: column;
    background: #19191c;
    --red: #e5322d;
  }

  .editor.fs {
    background: #000;
  }

  .titlebar {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 40px;
    padding-left: 14px;
    flex: none;
    font-size: 13px;
  }

  .wtitle {
    font-weight: 600;
  }

  .sub {
    color: var(--text-3);
    font-size: 12px;
  }

  .grow {
    flex: 1;
    align-self: stretch;
  }

  .wc {
    width: 46px;
    align-self: stretch;
    display: grid;
    place-items: center;
    color: var(--text-2);
    border-radius: 0;
  }

  .wc:hover {
    background: rgba(255, 255, 255, 0.07);
    color: var(--text);
  }

  .wc.close:hover {
    background: #c42b1c;
    color: #fff;
  }

  /* Preview */
  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    background: #101012;
    overflow: hidden;
  }

  .fs .stage {
    background: #000;
  }

  .view {
    position: absolute;
    background: #000;
  }

  .view.sel-display {
    outline: 2px solid var(--red);
    outline-offset: -1px;
  }

  .screen {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    opacity: 0;
  }

  .screen.on {
    opacity: 1;
  }

  .wait {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    font-size: 12px;
    color: var(--text-3);
  }

  .guide {
    position: absolute;
    background: var(--red);
    pointer-events: none;
    z-index: 2;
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
    cursor: move;
    touch-action: none;
    z-index: 1;
  }

  .clip {
    position: absolute;
    inset: 0;
    overflow: hidden;
    background: #2a2a30;
  }

  .cam.rounded .clip {
    border-radius: var(--r);
  }

  .cam.circle .clip {
    border-radius: 50%;
  }

  /* OBS-style selection: a thin red box with square handles. */
  .cam::after {
    content: "";
    position: absolute;
    inset: 0;
    pointer-events: none;
  }

  .cam:hover::after {
    outline: 1px solid rgba(255, 255, 255, 0.5);
  }

  .cam.selected::after {
    outline: 1px solid var(--red);
  }

  canvas.flip {
    transform: scaleX(-1);
  }

  .clip canvas {
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
    display: block;
  }

  .clip canvas.on {
    opacity: 1;
  }

  .empty {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    color: rgba(255, 255, 255, 0.55);
  }

  .handle {
    position: absolute;
    width: 8px;
    height: 8px;
    margin: -4px 0 0 -4px;
    background: var(--red);
    touch-action: none;
    z-index: 2;
  }

  .handle.nw { left: 0; top: 0; cursor: nwse-resize; }
  .handle.n { left: 50%; top: 0; cursor: ns-resize; }
  .handle.ne { left: 100%; top: 0; cursor: nesw-resize; }
  .handle.e { left: 100%; top: 50%; cursor: ew-resize; }
  .handle.se { left: 100%; top: 100%; cursor: nwse-resize; }
  .handle.s { left: 50%; top: 100%; cursor: ns-resize; }
  .handle.sw { left: 0; top: 100%; cursor: nesw-resize; }
  .handle.w { left: 0; top: 50%; cursor: ew-resize; }

  .exit-fs {
    position: absolute;
    top: 12px;
    right: 12px;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 10px;
    border-radius: 6px;
    font-size: 12px;
    color: rgba(255, 255, 255, 0.75);
    background: rgba(20, 20, 22, 0.8);
    opacity: 0;
    transition: opacity var(--t) var(--ease);
  }

  .stage:hover .exit-fs {
    opacity: 1;
  }

  /* Docks */
  .cam-pick {
    margin-top: auto;
  }

  .docks {
    flex: none;
    display: grid;
    grid-template-columns: 220px minmax(0, 1fr) 200px;
    gap: 1px;
    height: 196px;
    background: #0f0f11;
    border-top: 1px solid #0f0f11;
  }

  .dock {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    padding: 10px 12px 12px;
    background: #1f1f23;
    overflow: hidden;
  }

  h3 {
    margin: 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-2);
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  li {
    display: flex;
    align-items: center;
    border-radius: 5px;
  }

  li:hover {
    background: rgba(255, 255, 255, 0.05);
  }

  li.sel {
    background: color-mix(in srgb, var(--accent) 28%, transparent);
  }

  .src {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 28px;
    padding: 0 8px;
    font-size: 13px;
    color: var(--text);
    text-align: left;
  }

  .icon {
    width: 28px;
    height: 28px;
    display: grid;
    place-items: center;
    color: var(--text-2);
  }

  .icon:hover:not(.static) {
    color: var(--text);
  }

  .icon.static {
    color: var(--text-4);
  }

  .note {
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--text-2);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 96px));
    gap: 10px;
  }

  .grid label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 11px;
    color: var(--text-3);
  }

  input[type="number"] {
    height: 26px;
    padding: 0 8px;
    border-radius: 5px;
    border: 1px solid rgba(255, 255, 255, 0.1);
    background: #141416;
    color: var(--text);
    font: 12px var(--mono);
    width: 100%;
    box-sizing: border-box;
  }

  input[type="number"]:focus {
    outline: none;
    border-color: var(--accent);
  }

  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .label {
    font-size: 12px;
    color: var(--text-3);
    min-width: 42px;
  }

  .label.gap {
    margin-left: 8px;
    min-width: 0;
  }

  .mirror {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: 8px;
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

  .controls .btn {
    width: 100%;
    justify-content: center;
  }

  .btn.primary {
    color: var(--on-accent);
    background: var(--accent);
    box-shadow: none;
  }

  .btn.primary:hover {
    background: var(--accent-hover);
  }

  .hint {
    margin: auto 0 0;
    font-size: 11px;
    line-height: 1.45;
    color: var(--text-3);
  }
</style>
