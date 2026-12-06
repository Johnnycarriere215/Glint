// Draws the live webcam into a canvas by polling the backend's latest frame.
// Frames arrive as RGBA, so they go to the canvas without a per-pixel pass.
import { api } from "./api";

/** Polls every `interval` ms until the returned stop function is called. */
export function pollCamera(
  canvas: HTMLCanvasElement,
  opts: { full?: boolean; interval: number; onframe: (has: boolean) => void },
): () => void {
  const ctx = canvas.getContext("2d");
  let stop = false;
  let timer = 0;
  const tick = async () => {
    let has = false;
    try {
      const buf = await api.webcamPreview(opts.full);
      if (stop) return;
      if (buf.byteLength > 8 && ctx) {
        const head = new DataView(buf, 0, 8);
        const w = head.getUint32(0, true);
        const h = head.getUint32(4, true);
        if (buf.byteLength >= 8 + w * h * 4) {
          if (canvas.width !== w || canvas.height !== h) {
            canvas.width = w;
            canvas.height = h;
          }
          ctx.putImageData(new ImageData(new Uint8ClampedArray(buf, 8, w * h * 4), w, h), 0, 0);
          has = true;
        }
      }
    } catch {
      // No frame this time.
    }
    if (stop) return;
    opts.onframe(has);
    timer = window.setTimeout(tick, opts.interval);
  };
  tick();
  return () => {
    stop = true;
    clearTimeout(timer);
  };
}
