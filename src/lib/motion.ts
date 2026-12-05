// Motion helpers: 150–220 ms ease-out, and nothing at all under reduce-motion.
import { cubicOut } from "svelte/easing";
import type { TransitionConfig } from "svelte/transition";

const mq = typeof matchMedia === "function" ? matchMedia("(prefers-reduced-motion: reduce)") : null;
export const reducedMotion = () => mq?.matches ?? false;

/** Duration in ms, or 0 when the user asked for reduced motion. */
export const ms = (d: number) => (reducedMotion() ? 0 : d);

/** Fade + small rise, the default entrance for pages and popovers. */
export function rise(
  _node: Element,
  { y = 6, duration = 200, delay = 0, scale = 1 }: { y?: number; duration?: number; delay?: number; scale?: number } = {},
): TransitionConfig {
  return {
    duration: ms(duration),
    delay: ms(delay),
    easing: cubicOut,
    css: (t, u) => `opacity:${t};transform:translateY(${u * y}px) scale(${1 - u * (1 - scale)})`,
  };
}

export function fade(_node: Element, { duration = 150, delay = 0 } = {}): TransitionConfig {
  return { duration: ms(duration), delay: ms(delay), easing: cubicOut, css: (t) => `opacity:${t}` };
}
