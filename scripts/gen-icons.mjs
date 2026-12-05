// Generates Glint's logo, app icons and tray icons.
//
//   node scripts/gen-icons.mjs            -> assets/logo/* and src-tauri/icons/tray/*
//   node scripts/gen-icons.mjs --ico-only -> rewrites src-tauri/icons/icon.ico with
//                                            the hinted small-size artwork (run after `tauri icon`)
import { Resvg } from "@resvg/resvg-js";
import { mkdirSync, writeFileSync, copyFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { inflateSync } from "node:zlib";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const logoDir = join(root, "assets", "logo");
const trayDir = join(root, "src-tauri", "icons", "tray");
mkdirSync(join(logoDir, "tray"), { recursive: true });
mkdirSync(trayDir, { recursive: true });

const f = (n) => Number(n.toFixed(2));

/** Superellipse ("squircle") path centred in a `size` canvas. */
function squircle(cx, cy, r, n = 5) {
  const pts = [];
  const steps = 256;
  for (let i = 0; i < steps; i++) {
    const t = (i / steps) * Math.PI * 2;
    const c = Math.cos(t), s = Math.sin(t);
    const x = cx + r * Math.sign(c) * Math.pow(Math.abs(c), 2 / n);
    const y = cy + r * Math.sign(s) * Math.pow(Math.abs(s), 2 / n);
    pts.push(`${f(x)},${f(y)}`);
  }
  return `M${pts.join("L")}Z`;
}

const rad = (d) => (d * Math.PI) / 180;
const on = (cx, cy, r, deg) => [cx + r * Math.cos(rad(deg)), cy + r * Math.sin(rad(deg))];

/**
 * The mark: a thick open loop with a blunt arrowhead (rewind, counter-clockwise)
 * around a solid dot. Flat colour, no gradients or effects.
 * Angles are screen degrees (0 = east, 90 = south); the gap is at the upper left.
 */
function loop({ cx, cy, r, stroke, head, headLen, color, gapFrom = 200, gapTo = 250 }) {
  const [sx, sy] = on(cx, cy, r, gapTo);
  const [ex, ey] = on(cx, cy, r, gapFrom);
  const sweep = gapFrom + 360 - gapTo;
  const large = sweep > 180 ? 1 : 0;
  // Tail end is cut square (butt) for a stamped, deliberate look; the head is a blunt wedge.
  const arc = `M${f(sx)},${f(sy)} A${r},${r} 0 ${large} 1 ${f(ex)},${f(ey)}`;
  const bRad = rad(gapTo);
  const nx = Math.cos(bRad), ny = Math.sin(bRad); // radial
  const tx = Math.sin(bRad), ty = -Math.cos(bRad); // counter-clockwise tangent
  const tip = [sx + tx * headLen - nx * headLen * 0.1, sy + ty * headLen - ny * headLen * 0.1];
  const b1 = [sx + (nx * head) / 2 - tx * 2, sy + (ny * head) / 2 - ty * 2];
  const b2 = [sx - (nx * head) / 2 - tx * 2, sy - (ny * head) / 2 - ty * 2];
  const arrow = `M${f(b1[0])},${f(b1[1])} L${f(tip[0])},${f(tip[1])} L${f(b2[0])},${f(b2[1])} Z`;
  return `<path d="${arc}" fill="none" stroke="${color}" stroke-width="${stroke}" stroke-linecap="butt"/>
    <path d="${arrow}" fill="${color}" stroke="${color}" stroke-width="${f(stroke * 0.14)}" stroke-linejoin="round"/>`;
}

const INK = "#17171B";
const PAPER = "#F3EFE7";
const SIGNAL = "#FF5A3C";

function appIcon({ small = false } = {}) {
  const S = 1024, c = S / 2;
  const tile = squircle(c, c, small ? 500 : 484, 5);
  const ring = small
    ? loop({ cx: c, cy: c, r: 282, stroke: 132, head: 300, headLen: 196, color: PAPER })
    : loop({ cx: c, cy: c, r: 262, stroke: 96, head: 226, headLen: 150, color: PAPER });
  const dot = small ? 128 : 104;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${S} ${S}" width="${S}" height="${S}">
  <path d="${tile}" fill="${INK}"/>
  <path d="${tile}" fill="none" stroke="#FFFFFF" stroke-opacity="0.07" stroke-width="${small ? 0 : 6}"/>
  ${ring}
  <circle cx="${c}" cy="${c}" r="${dot}" fill="${SIGNAL}"/>
</svg>`;
}

/** Monochrome tray mark on a 32-unit grid. The centre shows the state. */
function trayIcon({ color, state }) {
  const ring = loop({ cx: 16, cy: 16, r: 10.6, stroke: 4.2, head: 9.6, headLen: 6.4, color });
  const centre =
    state === "rec"
      ? `<circle cx="16" cy="16" r="4.6" fill="#FF453A"/>`
      : state === "paused"
        ? `<rect x="12.6" y="12" width="2.6" height="8" rx="0.8" fill="${color}"/><rect x="16.8" y="12" width="2.6" height="8" rx="0.8" fill="${color}"/>`
        : `<circle cx="16" cy="16" r="3.8" fill="none" stroke="${color}" stroke-width="2"/>`;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="32" height="32">
  <g opacity="${state === "paused" ? 0.6 : 1}">${ring}</g>
  ${centre}
</svg>`;
}

const png = (svg, size) =>
  new Resvg(svg, { fitTo: { mode: "width", value: size }, font: { loadSystemFonts: false }, shapeRendering: 2 })
    .render()
    .asPng();

/** Decodes an 8-bit RGBA, non-interlaced PNG (what resvg writes) to raw RGBA. */
function rgba(pngBuf) {
  const w = pngBuf.readUInt32BE(16), h = pngBuf.readUInt32BE(20);
  const idat = [];
  for (let o = 8; o < pngBuf.length; ) {
    const len = pngBuf.readUInt32BE(o), type = pngBuf.toString("latin1", o + 4, o + 8);
    if (type === "IDAT") idat.push(pngBuf.subarray(o + 8, o + 8 + len));
    o += 12 + len;
  }
  const raw = inflateSync(Buffer.concat(idat));
  const stride = w * 4, out = Buffer.alloc(stride * h);
  for (let y = 0; y < h; y++) {
    const ft = raw[y * (stride + 1)], src = y * (stride + 1) + 1, dst = y * stride;
    for (let x = 0; x < stride; x++) {
      const a = x >= 4 ? out[dst + x - 4] : 0, b = y ? out[dst - stride + x] : 0;
      const c = x >= 4 && y ? out[dst - stride + x - 4] : 0;
      let v = raw[src + x];
      if (ft === 1) v += a;
      else if (ft === 2) v += b;
      else if (ft === 3) v += (a + b) >> 1;
      else if (ft === 4) {
        const p = a + b - c, pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c);
        v += pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
      }
      out[dst + x] = v & 255;
    }
  }
  return { w, h, data: out };
}

/** 32-bit BMP icon frame (BITMAPINFOHEADER + bottom-up BGRA + AND mask). Explorer reads these
 *  everywhere; PNG frames below 256 px show up as a blank icon in some shell views. */
function dib(pngBuf) {
  const { w, h, data } = rgba(pngBuf);
  const hdr = Buffer.alloc(40);
  hdr.writeUInt32LE(40, 0);
  hdr.writeInt32LE(w, 4);
  hdr.writeInt32LE(h * 2, 8);
  hdr.writeUInt16LE(1, 12);
  hdr.writeUInt16LE(32, 14);
  const px = Buffer.alloc(w * h * 4);
  const maskStride = Math.ceil(w / 32) * 4, mask = Buffer.alloc(maskStride * h);
  for (let y = 0; y < h; y++) {
    const row = h - 1 - y;
    for (let x = 0; x < w; x++) {
      const s = (y * w + x) * 4, d = (row * w + x) * 4;
      px[d] = data[s + 2]; px[d + 1] = data[s + 1]; px[d + 2] = data[s]; px[d + 3] = data[s + 3];
      if (data[s + 3] === 0) mask[row * maskStride + (x >> 3)] |= 0x80 >> (x & 7);
    }
  }
  hdr.writeUInt32LE(px.length + mask.length, 20);
  return Buffer.concat([hdr, px, mask]);
}

/** Multi-size ICO: BMP frames below 256 px, PNG for 256. */
function ico(entries) {
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(entries.length, 4);
  const dir = Buffer.alloc(16 * entries.length);
  let offset = 6 + dir.length;
  entries.forEach(({ size, data }, i) => {
    const o = i * 16;
    dir.writeUInt8(size >= 256 ? 0 : size, o);
    dir.writeUInt8(size >= 256 ? 0 : size, o + 1);
    dir.writeUInt8(0, o + 2);
    dir.writeUInt8(0, o + 3);
    dir.writeUInt16LE(1, o + 4);
    dir.writeUInt16LE(32, o + 6);
    dir.writeUInt32LE(data.length, o + 8);
    dir.writeUInt32LE(offset, o + 12);
    offset += data.length;
  });
  return Buffer.concat([header, dir, ...entries.map((e) => e.data)]);
}

const big = appIcon();
const small = appIcon({ small: true });
const art = (size) => (size <= 32 ? small : big);

function writeIco(target) {
  const sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256];
  writeFileSync(
    target,
    ico(sizes.map((s) => ({ size: s, data: s >= 256 ? png(art(s), s) : dib(png(art(s), s)) }))),
  );
}

if (process.argv.includes("--ico-only")) {
  writeIco(join(root, "src-tauri", "icons", "icon.ico"));
  console.log("src-tauri/icons/icon.ico rewritten with hinted small sizes");
  process.exit(0);
}

writeFileSync(join(logoDir, "icon.svg"), big);
writeFileSync(join(logoDir, "icon-small.svg"), small);
for (const s of [16, 24, 32, 48, 64, 128, 256, 512, 1024]) {
  writeFileSync(join(logoDir, `icon-${s}.png`), png(art(s), s));
}
writeIco(join(logoDir, "icon.ico"));

const states = { idle: { state: "idle" }, rec: { state: "rec" }, paused: { state: "paused" } };
const themes = { white: "#FFFFFF", dark: "#1C1C21" };
for (const [state, opt] of Object.entries(states)) {
  for (const [theme, color] of Object.entries(themes)) {
    const svg = trayIcon({ color, ...opt });
    writeFileSync(join(logoDir, "tray", `tray-${state}-${theme}.svg`), svg);
    for (const s of [16, 20, 24, 32]) {
      writeFileSync(join(trayDir, `tray-${state}-${theme}-${s}.png`), png(svg, s));
    }
  }
}
copyFileSync(join(logoDir, "tray", "tray-rec-white.svg"), join(logoDir, "tray-recording.svg"));
writeFileSync(join(root, "src", "assets", "logo.svg"), big);
console.log("logo, icons and tray icons generated");
