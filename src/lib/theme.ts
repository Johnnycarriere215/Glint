// Theme and accent: applied as attributes / CSS variables on <html>.

import { reducedMotion } from "./motion";

let fadeTimer: ReturnType<typeof setTimeout> | undefined;
let first = true; // the HTML ships data-theme="dark": the first apply never fades

/** Switches the theme; a change after first paint cross-fades colours (200 ms). */
export function applyTheme(dark: boolean) {
  const root = document.documentElement;
  const next = dark ? "dark" : "light";
  const wasFirst = first;
  first = false;
  if (root.dataset.theme === next) return;
  if (!wasFirst && !reducedMotion()) {
    root.classList.add("theme-fade");
    clearTimeout(fadeTimer);
    fadeTimer = setTimeout(() => root.classList.remove("theme-fade"), 260);
  }
  root.dataset.theme = next;
}

const HEX = /^#([0-9a-f]{6})$/i;

/** Sets --accent and a readable text colour for content placed on it. */
export function applyAccent(accent: string) {
  const hex = HEX.test(accent) ? accent : "#4C8DFF";
  const root = document.documentElement.style;
  root.setProperty("--accent", hex);
  root.setProperty("--on-accent", luminance(hex) > 0.6 ? "#0B0B0F" : "#FFFFFF");
}

function luminance(hex: string): number {
  const n = parseInt(hex.slice(1), 16);
  const c = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => {
    const s = v / 255;
    return s <= 0.04045 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  });
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}

export const ACCENTS = ["#4C8DFF", "#7C5CFF", "#E356A8", "#FF6B4A", "#F5A524", "#2FBF71", "#14B8C4", "#8E8E93"];
