<script lang="ts">
  import { onMount } from "svelte";
  import { api, on, fileUrl, type ToastPayload } from "../lib/api";
  import { applyAccent, applyTheme } from "../lib/theme";
  import { reducedMotion } from "../lib/motion";
  import logo from "../assets/logo.svg";

  const SHOW_MS = 3000;
  const OUT_MS = 180;

  let toast = $state<ToastPayload | null>(null);
  let shown = $state(false);
  let thumbLoaded = $state(false);
  let hovering = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let outTimer: ReturnType<typeof setTimeout> | undefined;

  function schedule(ms = SHOW_MS) {
    clearTimeout(timer);
    timer = setTimeout(() => {
      if (!hovering) dismiss();
    }, ms);
  }

  function dismiss() {
    clearTimeout(timer);
    shown = false;
    clearTimeout(outTimer);
    outTimer = setTimeout(() => api.toastDone(), reducedMotion() ? 0 : OUT_MS);
  }

  function openClip(e: MouseEvent) {
    e.stopPropagation();
    if (toast?.path) api.open(toast.path).catch(() => {});
    dismiss();
  }

  function openApp() {
    api.showMain(toast?.kind === "saved" ? "library" : undefined).catch(() => {});
    dismiss();
  }

  onMount(() => {
    const offs = [
      on("toast", (p) => {
        clearTimeout(outTimer);
        applyTheme(p.dark);
        if (p.accent) applyAccent(p.accent);
        thumbLoaded = false;
        toast = p;
        // Restart the entrance even if a toast is already showing.
        shown = false;
        requestAnimationFrame(() => requestAnimationFrame(() => (shown = true)));
        schedule();
      }),
      on("toast-thumb", ({ id, thumb }) => {
        if (toast && toast.id === id) toast = { ...toast, thumb };
      }),
    ];
    return () => offs.forEach((off) => off());
  });
</script>

{#if toast}
  <div
    class="toast"
    class:shown
    role="status"
    aria-live="polite"
    onpointerenter={() => (hovering = true)}
    onpointerleave={() => {
      hovering = false;
      schedule(1500);
    }}
  >
    <button class="body" onclick={openApp} tabindex="-1">
      {#if toast.kind === "saved"}
        <div class="thumb">
          {#if toast.thumb}
            <img
              src={fileUrl(toast.thumb)}
              alt=""
              class:loaded={thumbLoaded}
              onload={() => (thumbLoaded = true)}
              draggable="false"
            />
          {/if}
        </div>
      {:else}
        <img class="logo" src={logo} alt="" width="36" height="36" draggable="false" />
      {/if}
      <div class="text">
        <span class="title">
          {#if toast.kind === "saved"}<span class="check" aria-hidden="true"></span>{/if}{toast.title}
        </span>
        <span class="sub">{toast.subtitle}</span>
      </div>
    </button>
    {#if toast.kind === "saved" && toast.path}
      <button class="open" onclick={openClip} tabindex="-1">Open</button>
    {/if}
  </div>
{/if}

<style>
  :global(body.toast-body) {
    background: transparent;
  }

  .toast {
    position: fixed;
    right: 10px;
    bottom: 10px;
    width: 364px;
    height: 72px;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 14px 0 12px;
    border-radius: 36px;
    color: var(--text);
    background:
      linear-gradient(to bottom, var(--toast-hi), transparent 60%),
      var(--toast-bg);
    box-shadow:
      inset 0 0 0 1px var(--toast-border),
      inset 0 1px 0 var(--toast-top),
      0 2px 6px rgba(0, 0, 0, 0.18),
      0 10px 24px rgba(0, 0, 0, 0.28);
    opacity: 0;
    transform: translateY(14px) scale(0.97);
    transition:
      opacity 180ms var(--ease),
      transform 180ms var(--ease);
  }

  .toast.shown {
    opacity: 1;
    transform: none;
    transition-duration: 220ms;
  }

  :global(:root[data-theme="dark"]) .toast {
    --toast-bg: rgba(32, 32, 38, 0.9);
    --toast-hi: rgba(255, 255, 255, 0.06);
    --toast-border: rgba(255, 255, 255, 0.1);
    --toast-top: rgba(255, 255, 255, 0.08);
  }

  :global(:root[data-theme="light"]) .toast {
    --toast-bg: rgba(250, 250, 252, 0.94);
    --toast-hi: rgba(255, 255, 255, 0.8);
    --toast-border: rgba(0, 0, 0, 0.08);
    --toast-top: rgba(255, 255, 255, 0.9);
  }

  .body {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 12px;
    height: 100%;
    text-align: left;
  }

  .thumb {
    position: relative;
    flex: none;
    width: 82px;
    height: 46px;
    border-radius: 23px 10px 10px 23px;
    overflow: hidden;
    background: linear-gradient(135deg, #2a2f45, #3a2d5c);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.08);
  }

  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
    transition: opacity 200ms var(--ease);
  }

  .thumb img.loaded {
    opacity: 1;
  }

  .logo {
    flex: none;
    margin-left: 4px;
    filter: drop-shadow(0 2px 6px rgba(0, 0, 0, 0.3));
  }

  .text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    gap: 1px;
  }

  .title {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    font-weight: 650;
    letter-spacing: -0.01em;
    white-space: nowrap;
  }

  .check {
    width: 14px;
    height: 14px;
    flex: none;
    border-radius: 50%;
    background:
      no-repeat center / 10px 10px
        url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='white' stroke-width='3.5' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M20 6 9 17l-5-5'/%3E%3C/svg%3E"),
      var(--success);
  }

  .sub {
    font-size: 12px;
    color: var(--text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .open {
    flex: none;
    height: 30px;
    padding: 0 14px;
    border-radius: 15px;
    font-size: 12px;
    font-weight: 600;
    color: var(--on-accent);
    background: var(--accent);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.22),
      0 1px 2px rgba(0, 0, 0, 0.25);
    transition:
      background var(--t-fast) var(--ease),
      transform var(--t-fast) var(--ease);
  }

  .open:hover {
    background: var(--accent-hover);
  }

  .open:active {
    transform: scale(0.96);
  }
</style>
