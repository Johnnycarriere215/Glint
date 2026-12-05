// Synthesizes Glint's save sound: a soft, short glassy "tick" (~140 ms).
// Writes src-tauri/assets/save.wav (48 kHz, 16-bit, mono).
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const rate = 48000;
const dur = 0.14;
const n = Math.round(rate * dur);
const out = new Float64Array(n);

// partial: [freq Hz, amplitude, decay tau s, start delay s]
const partials = [
  [1568.0, 0.55, 0.030, 0.000], // G6 body
  [2349.3, 0.30, 0.022, 0.000], // D7 shimmer
  [3136.0, 0.16, 0.016, 0.016], // G7 sparkle, slightly delayed
  [784.0, 0.12, 0.040, 0.000],  // G5 warmth
];
for (const [freq, amp, tau, delay] of partials) {
  const d = Math.round(delay * rate);
  for (let i = d; i < n; i++) {
    const t = (i - d) / rate;
    const attack = Math.min(1, t / 0.0025); // 2.5 ms soft attack, no click
    out[i] += amp * attack * Math.exp(-t / tau) * Math.sin(2 * Math.PI * freq * t);
  }
}
// gentle fade-out of the last 20 ms and normalisation to −9 dBFS
const fade = Math.round(0.02 * rate);
for (let i = 0; i < fade; i++) out[n - 1 - i] *= i / fade;
const peak = out.reduce((m, v) => Math.max(m, Math.abs(v)), 0);
const gain = Math.pow(10, -9 / 20) / peak;

const data = Buffer.alloc(n * 2);
for (let i = 0; i < n; i++) data.writeInt16LE(Math.round(Math.max(-1, Math.min(1, out[i] * gain)) * 32767), i * 2);
const h = Buffer.alloc(44);
h.write("RIFF", 0);
h.writeUInt32LE(36 + data.length, 4);
h.write("WAVE", 8);
h.write("fmt ", 12);
h.writeUInt32LE(16, 16);
h.writeUInt16LE(1, 20);
h.writeUInt16LE(1, 22);
h.writeUInt32LE(rate, 24);
h.writeUInt32LE(rate * 2, 28);
h.writeUInt16LE(2, 32);
h.writeUInt16LE(16, 34);
h.write("data", 36);
h.writeUInt32LE(data.length, 40);
const dir = join(root, "src-tauri", "assets");
mkdirSync(dir, { recursive: true });
writeFileSync(join(dir, "save.wav"), Buffer.concat([h, data]));
console.log(`save.wav written (${(dur * 1000).toFixed(0)} ms)`);
