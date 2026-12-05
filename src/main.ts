import "@fontsource-variable/inter";
import "./styles/app.css";
import { mount } from "svelte";
import App from "./App.svelte";
import { api } from "./lib/api";

window.addEventListener("error", (e) => api.log("error", `${e.message} @ ${e.filename}:${e.lineno}`));
window.addEventListener("unhandledrejection", (e) => api.log("error", `unhandled: ${String(e.reason)}`));

// Feel like a native app: no browser context menu, reload, find or print.
document.addEventListener("contextmenu", (e) => {
  if (!(e.target as HTMLElement).closest("input, textarea")) e.preventDefault();
});
if (import.meta.env.PROD) {
  document.addEventListener("keydown", (e) => {
    const k = e.key.toLowerCase();
    if (k === "f5" || k === "f7" || (e.ctrlKey && ["r", "f", "p", "g", "j", "u", "s"].includes(k))) e.preventDefault();
  });
}

mount(App, { target: document.getElementById("app")! });
